//! `melee replays [DIR] [--json] [--play N [play options]]`: the replay browser (docs/rust-port/notes/spectate-replay.md).
//!
//! Lists the `.slp` / `.slpz` (Slippi, read with melee_data::slp) and `.mrpl` (this engine's replay, play_net::Replay) files of a
//! folder (default `MELEE_SLP_DIR`, else `Replays`), newest first, with characters, stage, date and duration. `--play N`
//! plays entry N through `melee play --replay` in the window: a `.mrpl` (pause / step / seek / speed / camera:
//! replay_ctl.rs), a `.slp` through the sim's Slippi player (slp_play.rs; it plays only what the sim covers). A `.slp`
//! with `--headless` runs `melee golden --slp` instead (hash per frame, no window).
//!
//! The Replays page of the Data menu (melee_modes/src/tu/mnreplays.rs) has its rows from here too: [`read`], [`rows`].
use melee_engine::arena::{mark_foreign_thread, SysStatic};
use melee_modes::tu::{mnrows::Line, nucleus_page::fit};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::sync::Arc;

const CHARS: [&str; 26] = [
    "Falcon", "DK", "Fox", "G&W", "Kirby", "Bowser", "Link", "Luigi", "Mario", "Marth", "Mewtwo", "Ness", "Peach", "Pikachu", "ICs", "Puff", "Samus", "Yoshi", "Zelda", "Sheik", "Falco", "YLink", "Doc", "Roy", "Pichu", "Ganon",
];

pub struct Entry {
    pub path: PathBuf,
    pub kind: &'static str,
    pub chars: Vec<String>,
    pub stage: String,
    pub date: String,
    pub secs: f64,
    pub note: String,
    /// A Slippi file this game can play.
    plays: bool,
    mtime: u64,
}

fn stage_name(ext: i32) -> String {
    crate::play::STAGES.iter().find(|s| s.0 == ext).map_or(format!("stage {ext}"), |s| s.1.to_string())
}

fn char_name(ck: i32) -> String {
    CHARS.get(ck as usize).map_or(format!("ck{ck}"), |s| s.to_string())
}

/// Seconds since 1970 as `YYYY-MM-DD HH:MM`, by the computer's own clock.
fn date_of(t: i64) -> String {
    let mut c = melee_types::OSCalendarTime::zeroed();
    melee_engine::seams::os_ticks_to_calendar_time((t - 946_684_800).saturating_mul(40_500_000), &mut c);
    format!("{:04}-{:02}-{:02} {:02}:{:02}", c.year, c.mon + 1, c.mday, c.hour, c.min)
}

/// The UBJSON metadata's `startAt` (`S U <len> text`), if there is one of the years 1970 to 3000: UTC with a Z, else by the
/// console's own clock.
fn slp_start_at(d: &[u8]) -> Option<String> {
    let k = d.windows(7).rposition(|w| w == b"startAt")?;
    let r = d.get(k + 7..)?;
    if r.first() != Some(&b'S') || r.get(1) != Some(&b'U') {
        return None;
    }
    let n = *r.get(2)? as usize;
    let s = std::str::from_utf8(r.get(3..3 + n)?).ok()?;
    let t = crate::nucleus::catalog::parse_iso(s).filter(|t| (0..32_503_680_000).contains(t))?;
    Some(if s.ends_with('Z') { date_of(t) } else { crate::nucleus::catalog::iso(t)[..16].replace('T', " ") })
}

/// An m-ex disc's own fighters and stages need that disc.
fn plays(s: &melee_data::slp::Slp) -> bool {
    use melee_engine::mex_host::{ExtToPortCKind, GrKindForExt};
    crate::slpcheck::playable(s).is_ok_and(|g| {
        (g.stage() <= 32 || GrKindForExt(g.stage() as i32) >= 0) && (0..4).map(|i| g.player(i)).all(|p| p.ptype > 1 || ExtToPortCKind(p.ckind as i32) >= 0)
    })
}

pub fn read_entry(path: &Path) -> Option<Entry> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let mtime = std::fs::metadata(path).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let mut e = Entry { path: path.to_path_buf(), kind: "", chars: Vec::new(), stage: "?".into(), date: date_of(mtime as i64), secs: 0.0, note: String::new(), plays: false, mtime };
    match ext.as_str() {
        // an .slpz is listed as the .slp it decompresses to
        "slp" | "slpz" => {
            let d = crate::links::slp_bytes(path)?;
            e.kind = "slp";
            match melee_data::slp::parse(&d, false) {
                Ok(s) => {
                    if let Some(g) = &s.info {
                        e.stage = stage_name(g.stage() as i32);
                        for i in 0..4 {
                            let p = g.player(i);
                            if p.ptype < 3 {
                                e.chars.push(format!("P{} {}{}", i + 1, char_name(p.ckind as i32), if p.ptype == 1 { " (CPU)" } else { "" }));
                            }
                        }
                    }
                    e.secs = (s.last_frame - s.first_frame + 1).max(0) as f64 / 60.0;
                    e.plays = plays(&s);
                    if let Some(date) = slp_start_at(&d) {
                        e.date = date;
                    }
                    e.note = format!("Slippi {}{}", s.version_str(), if s.truncated { ", cut short" } else { "" });
                }
                Err(er) => e.note = format!("unreadable: {er}"),
            }
        }
        "mrpl" => {
            e.kind = "mrpl";
            match crate::play_net::Replay::parse(&std::fs::read(path).ok()?) {
                Ok(r) => {
                    let frames = r.ticks.iter().filter(|t| t.1 != 0).count();
                    e.secs = frames as f64 / 60.0;
                    if let Some(sc) = r.meta("np_scene").and_then(melee_net::app::scene::parse_scene) {
                        use melee_net::app::room::RoomEnv;
                        let env = crate::play_net::PlayEnv::default();
                        e.chars = vec![format!("P1 {}", char_name(env.ck_for_token(&sc.host_tok))), format!("P2 {}", char_name(env.ck_for_token(&sc.guest_tok)))];
                        e.stage = stage_name(melee_net::app::lobby::LobbyEnv::ext_for_token(&env, &sc.stage_tok));
                    } else if let Some(i) = r.args.iter().position(|a| a == "--match") {
                        let spec = r.args.get(i + 1).cloned().unwrap_or_default();
                        for (k, part) in spec.split(',').enumerate() {
                            match crate::play::STAGES.iter().find(|s| s.0.to_string() == part || s.1.eq_ignore_ascii_case(part)) {
                                Some(s) => e.stage = s.1.to_string(),
                                None => e.chars.push(format!("P{} {part}", k + 1)),
                            }
                        }
                    } else if r.meta("np_css").is_some() {
                        e.stage = "picked on the CSS".into();
                    } else {
                        e.stage = "menus".into();
                    }
                    if let Some(t) = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix("melee-")).and_then(|s| s.parse().ok()) {
                        e.date = date_of(t);
                    }
                    e.note = format!("{} ticks{}{}", r.ticks.len(), r.meta("np_role").map_or(String::new(), |x| format!(", netplay {x}")), if r.flags & 1 != 0 { ", seekable" } else { "" });
                }
                Err(er) => e.note = format!("unreadable: {er}"),
            }
        }
        _ => return None,
    }
    Some(e)
}

pub fn list(dir: &Path) -> Vec<Entry> {
    let mut v: Vec<Entry> = std::fs::read_dir(dir).into_iter().flatten().filter_map(|x| x.ok()).filter_map(|x| read_entry(&x.path())).collect();
    v.sort_by(|a, b| b.mtime.cmp(&a.mtime).then(a.path.cmp(&b.path)));
    v
}

/// A replay as the page shows it: who played and the day, and in the bar where, how long and when, and what A does (`a`).
fn row(e: &Entry, a: &str) -> Line {
    // there is room for who is a CPU beside two names, and for the day beside three
    let cpu = if e.chars.len() > 2 { "" } else { " CPU" };
    let names: Vec<_> = e.chars.iter().map(|c| c[3..].replace(" (CPU)", cpu)).collect();
    let stage: Vec<_> = e.stage.split(' ').map(|w| w[..1].to_string() + &w[1..].to_ascii_lowercase()).collect();
    let stage = stage.join(" ").replace(" Of ", " of ").replace(" Ii", " II");
    let month = "- Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split(' ').nth(e.date[5..7].parse().unwrap_or(0));
    let day = format!("{} {}", month.unwrap_or("-"), e.date[8..10].trim_start_matches('0'));
    // a name the player gave stands in place of the day: not `Game_...`, and not the hash of a file a link brought
    let file = e.path.file_stem().unwrap_or_default().to_string_lossy();
    let name = fit(&file, 16);
    let named = !file.starts_with("Game_") && file.len() != 64 && name != "Untitled";
    Line {
        key: e.path.to_string_lossy().into_owned(),
        label: fit(&names.join(", "), 99),
        help: format!("{stage}\n{}:{:02}, {day}, {} {}\n{a}", e.secs as u64 / 60, e.secs as u64 % 60, &e.date[..4], &e.date[11..]),
        value: if named { name } else if e.chars.len() > 3 { String::new() } else { day },
        ..Line::default()
    }
}

/// How many the page shows.
const NEWEST: usize = 200;

/// The newest replays under `dirs` that this game can play, one by one, until nobody listens any more.
fn read_newest(dirs: &[PathBuf], a: &str, to: SyncSender<Line>) {
    let files = crate::links::replay_files(dirs);
    let _ = files.iter().filter_map(|p| read_entry(p)).filter(|e| e.plays).take(NEWEST).try_for_each(|e| to.send(row(&e, a)));
}

/// The page's last visit: its worker, and the rows that have come from it.
#[derive(Default)]
struct Visit {
    worker: Option<Receiver<Line>>,
    rows: Arc<Vec<Line>>,
}
static VISIT: SysStatic<Visit> = SysStatic::new(Visit::default);

/// The page opens. `a`: what A does there, for the bar.
pub fn read(a: &'static str) {
    visit(move |to| read_newest(&crate::links::replay_dirs(), a, to));
}

/// This file is gone, so its row goes too.
pub fn gone(p: &Path) {
    VISIT.with(|v| Arc::make_mut(&mut v.rows).retain(|l| Path::new(&l.key) != p));
}

/// Nobody hears the worker of the visit before. This one waits when nobody takes its rows: the page was left.
fn visit(read: impl FnOnce(SyncSender<Line>) + Send + 'static) -> std::thread::JoinHandle<()> {
    VISIT.with(|v| {
        let (to, worker) = sync_channel(8);
        *v = Visit { worker: Some(worker), ..Visit::default() };
        std::thread::spawn(move || {
            mark_foreign_thread();
            read(to);
        })
    })
}

/// The rows so far. None: not one yet, and there may be some.
pub fn rows() -> Option<Arc<Vec<Line>>> {
    VISIT.with(|v| {
        let over = loop {
            match v.worker.as_ref()?.try_recv() {
                Ok(l) => Arc::make_mut(&mut v.rows).push(l),
                Err(e) => break e == TryRecvError::Disconnected,
            }
        };
        (over || !v.rows.is_empty()).then(|| v.rows.clone())
    })
}

fn json_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn replays(args: &[String]) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let dir = args.get(1).filter(|a| !a.starts_with("--")).cloned().or_else(|| std::env::var("MELEE_SLP_DIR").ok()).unwrap_or_else(|| "Replays".into());
    let v = list(Path::new(&dir));
    if let Some(n) = get("--play") {
        let Some(e) = n.parse::<usize>().ok().and_then(|i| v.get(i.wrapping_sub(1))) else {
            eprintln!("replays: --play {n}: {} entries in {dir}", v.len());
            return ExitCode::from(2);
        };
        let pos = args.iter().position(|a| a == "--play").unwrap();
        let rest: Vec<String> = args[pos + 2..].to_vec();
        let exe = std::env::current_exe().unwrap_or_else(|_| "melee".into());
        let p = e.path.to_string_lossy().to_string();
        let mut cmd = std::process::Command::new(exe);
        if e.kind == "mrpl" || !rest.iter().any(|a| a == "--headless") {
            // a .slp plays in the window too (slp_play.rs: the sim's Slippi player, golden's setup)
            cmd.args(["play", "--replay", &p]).args(&rest);
        } else {
            eprintln!("replays: {p}: Slippi playback through the sim's player (headless, `golden --slp`)");
            cmd.args(["golden", "--slp", &p]).args(rest.iter().filter(|a| *a != "--headless"));
        }
        return match cmd.status() {
            Ok(s) if s.success() => ExitCode::SUCCESS,
            _ => ExitCode::FAILURE,
        };
    }
    if args.iter().any(|a| a == "--json") {
        let items: Vec<String> = v
            .iter()
            .map(|e| {
                format!(
                    "{{\"path\":{},\"kind\":\"{}\",\"chars\":[{}],\"stage\":{},\"date\":{},\"seconds\":{:.2},\"note\":{}}}",
                    json_str(&e.path.to_string_lossy()),
                    e.kind,
                    e.chars.iter().map(|c| json_str(c)).collect::<Vec<_>>().join(","),
                    json_str(&e.stage),
                    json_str(&e.date),
                    e.secs,
                    json_str(&e.note)
                )
            })
            .collect();
        println!("[{}]", items.join(",\n "));
        return ExitCode::SUCCESS;
    }
    println!("{} replays in {dir}", v.len());
    for (i, e) in v.iter().enumerate() {
        let (m, s) = ((e.secs as u64) / 60, (e.secs as u64) % 60);
        println!(
            "{:3}  {:4}  {}  {:>2}:{:02}  {:<22}  {:<28}  {}  ({})",
            i + 1,
            e.kind,
            e.date,
            m,
            s,
            e.stage,
            e.chars.join(" vs "),
            e.path.file_name().map_or(String::new(), |f| f.to_string_lossy().to_string()),
            e.note
        );
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn entry(file: &str, chars: &[&str], stage: &str) -> Entry {
        let chars = chars.iter().map(|c| c.to_string()).collect();
        Entry { path: file.into(), kind: "slp", chars, stage: stage.into(), date: "2026-12-04 21:03".into(), secs: 222.9, note: String::new(), plays: true, mtime: 0 }
    }
    fn row(e: &Entry) -> Line {
        super::row(e, "A: watch.")
    }

    #[test]
    fn a_replay_reads_on_one_line() {
        let l = row(&entry("Replays/Game_20261204T210305-2.slp", &["P1 Fox", "P2 G&W (CPU)"], "FOUNTAIN OF DREAMS"));
        assert_eq!((&*l.key, &*l.label, &*l.value), ("Replays/Game_20261204T210305-2.slp", "Fox, G and W CPU", "Dec 4"));
        assert_eq!(l.help, "Fountain of Dreams\n3:42, Dec 4, 2026 21:03\nA: watch.");
        // more names leave less room (menu_list.rs has the measure)
        let l = [3, 4].map(|n| row(&entry("Game_1.slp", &["P1 Mewtwo", "P2 Pikachu (CPU)", "P3 Roy", "P4 Sheik"][..n], "ONETT")));
        assert_eq!((&*l[0].label, &*l[0].value), ("Mewtwo, Pikachu, Roy", "Dec 4"));
        assert_eq!((&*l[1].label, &*l[1].value), ("Mewtwo, Pikachu, Roy, Sheik", ""));
        for (n, stage) in crate::play::STAGES.iter().enumerate() {
            let l = row(&entry("Replays/f\u{fc}r_100%.slp", &[&format!("P1 {}", char_name(n as i32))], stage.1));
            for t in [&l.label, &l.value].into_iter().map(String::as_str).chain(l.help.lines()) {
                assert_eq!(fit(t, 99), t, "the disc's font has all of it");
            }
        }
    }

    #[test]
    fn a_renamed_file_shows_its_name() {
        let value = |file: &str| row(&entry(file, &["P1 Fox", "P2 Falco"], "ONETT")).value;
        assert_eq!(value("Replays/Set 3 against Bob.slp"), "Set 3 against...");
        assert_eq!(value("Replays/Game_8C56C529AEAA_20261204T210305.slp"), "Dec 4");
        assert_eq!(value(&format!("Replays/links/{}.slp", "5e".repeat(32))), "Dec 4");
        assert_eq!(value("Replays/\u{5bfe}\u{6226}.slp"), "Dec 4", "the disc's font has none of it");
    }

    /// A stock match of two, with these bytes of its Game Info Block changed and `end` after it, saved `minutes` after 1970.
    fn save(file: &Path, changed: &[(usize, u8)], end: &str, minutes: u64) {
        let mut d = include_bytes!("../../melee_data/tests/data/slp/oneframe.slp").to_vec();
        let sizes = d.windows(8).position(|w| w == b"raw[$U#l").unwrap() + 12;
        let info = sizes + 1 + d[sizes + 1] as usize + 5;
        for &(at, to) in [(0, 1 << 5), (8, 0)].iter().chain(changed) {
            d[info + at] = to;
        }
        d.extend(end.bytes());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, d).unwrap();
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(minutes * 60);
        std::fs::File::options().write(true).open(file).unwrap().set_modified(time).unwrap();
    }

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("melee-replays-{}-{name}", std::process::id()))
    }

    fn listed(dirs: &[PathBuf]) -> Vec<String> {
        let (to, rows) = sync_channel(NEWEST);
        read_newest(dirs, "", to);
        std::fs::remove_dir_all(&dirs[0]).unwrap();
        rows.iter().map(|l| l.key).collect()
    }

    #[test]
    fn newest_first_and_two_hundred() {
        let dir = folder("many");
        let sub = dir.join("2026-12"); // a folder of its own too, but no file comes twice
        // the names are in another order than the times
        let file = |n: u64| sub.join(format!("{}.slp", n * 97 % 251));
        (0..=250).for_each(|n| save(&file(n), &[], "", n));
        let want: Vec<_> = (51..=250).rev().map(|n| file(n).to_string_lossy().into_owned()).collect();
        assert_eq!(listed(&[dir, sub.clone()]), want);
    }

    /// The game records these too, or an Akaneia disc did, but A on one could only close it.
    #[test]
    fn only_what_the_game_can_play() {
        let dir = folder("kinds");
        let second = 0x60 + 0x24 + 1;
        for (file, changed) in [("match.slp", &[][..]), ("target_test.slp", &[(0xf, 40), (second, 3)]), ("alone.slp", &[(second, 3)]), ("coins.slp", &[(0, 2 << 5)]), ("added.slp", &[(0x60, 40)])] {
            save(&dir.join(file), changed, "", 0);
        }
        std::fs::write(dir.join("text.slp"), "text").unwrap();
        // an Akaneia recording names Akaneia's fighters and stages, and this is no Akaneia disc
        let mut s = melee_data::slp::parse(&std::fs::read(dir.join("match.slp")).unwrap(), false).unwrap();
        assert!(plays(&s));
        s.gecko = vec![0xc2, 0x3d, 0x70, 0x60, 0, 0, 0, 0];
        for (at, to) in [(0x60, 40), (0xf, 40)] {
            let mut added = s.clone();
            added.info.as_mut().unwrap().0[at] = to;
            assert!(crate::slpcheck::playable(&added).is_ok() && !plays(&added));
        }
        assert_eq!(listed(&[dir.clone()]), [dir.join("match.slp").to_string_lossy()]);
    }

    #[test]
    fn when_it_was_played() {
        let dir = folder("dates");
        let date = |start: &str| {
            save(&dir.join("a.slp"), &[], &format!("startAtSU{}{start}", start.len() as u8 as char), 1);
            read_entry(&dir.join("a.slp")).unwrap().date
        };
        assert_eq!(date("2026-12-04T21:03:05Z"), date_of(1_796_418_185));
        assert_eq!(date("2018-06-22T07:52:59"), "2018-06-22 07:52", "without a Z it is the console's own clock");
        assert_eq!(date("2018-06-22T07%+9:59"), "2018-06-22 07:09", "none of the file's own letters");
        for no_date in ["1899-12-30T00:00:00Z", "4000-01-01T00:00:00Z", "soon"] {
            assert_eq!(date(no_date), date_of(60), "the file's own time");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_answer_for_an_old_visit_is_dropped() {
        let say = |to: SyncSender<Line>, key: &str| to.send(Line { key: key.into(), ..Line::default() });
        let keys = || rows().map(|r| r.iter().map(|l| l.key.clone()).collect::<Vec<_>>().join(" "));
        let (go, wait) = channel();
        let old = visit(move |to| {
            say(to.clone(), "old").unwrap();
            wait.recv().unwrap();
            assert!(say(to, "late").is_err());
        });
        while keys().is_none() {} // the first rows are there before the last ones are read
        assert_eq!(keys().as_deref(), Some("old"));
        let new = visit(move |to| {
            let _ = say(to.clone(), "new").and_then(|_| say(to, "gone"));
        });
        go.send(()).unwrap();
        (old.join().unwrap(), new.join().unwrap());
        assert_eq!(keys().as_deref(), Some("new gone"));
        gone(Path::new("gone"));
        assert_eq!(keys().as_deref(), Some("new"), "a file that is gone takes only its own row along");
        let (go, wait) = channel::<()>();
        let empty = visit(move |_| drop(wait.recv()));
        assert_eq!(keys(), None, "still reading");
        drop(go);
        empty.join().unwrap();
        assert_eq!(keys().as_deref(), Some(""), "none yet");
    }
}
