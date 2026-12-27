//! What is in the mods folder and what state it is in; on, off and remove. A mounted mod is read from its folder while
//! the game runs, so nothing here moves one: a removal is noted in `.removed/pending.txt` and done at the next launch.
use super::catalog;
use super::install::{enabled_edit, enabled_query, io_reason, lock, meta, turn_on};
use super::queue::{self, St};
use crate::cosmetics_import::Json;
use melee_engine::skins_host::Verdict;
use melee_modes::tu::nucleus_page::{State, Status};
use std::io;
use std::path::{Path, PathBuf};

/// What the running game uses: the mods it mounted at boot, and what became of each skin it was offered.
#[derive(Default, Clone, PartialEq)]
pub struct Loaded {
    pub boot: Vec<String>,
    pub skins: Vec<(String, Verdict)>,
}

/// One post's mods, or one mod that is not from the site.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Installed {
    /// The post, or a number below zero.
    pub post: i64,
    /// Its folders.
    pub ids: Vec<String>,
    pub name: String,
    pub author: String,
    pub kind: &'static str,
    /// In use by the running game; mounted at the next launch.
    pub now: bool,
    pub next: bool,
    /// The game would not load it.
    pub refused: bool,
    /// A skin other players cannot be shown.
    pub offline: bool,
    pub removing: bool,
    /// Why it is not mounted although it is on.
    pub note: String,
}

/// The post a mod came from, by its mod.json or the marker a GD mod zip leaves.
fn post_of(dir: &Path, j: Option<&Json>) -> Option<i64> {
    let num = |v: Option<&Json>| if let Some(Json::Num(n)) = v { Some(*n as i64) } else { None };
    let loose = j.and_then(|j| num(j.get("nucleus")?.get("id")));
    let skin = || match j?.get("skin")?.get("costumes")? {
        Json::Arr(c) => num(c.first()?.get("source")?.get("nucleus_mod")),
        _ => None,
    };
    let zip = || std::fs::read_to_string(dir.join(".nucleus-bundle")).ok()?.lines().next()?.strip_prefix("post:")?.parse().ok();
    loose.or_else(skin).or_else(zip).filter(|&p| p > 0)
}

pub fn scan(mods: &Path, loaded: &Loaded) -> Vec<Installed> {
    let set = melee_data::modreg::ModSet::load(mods, false);
    let pending = pending(mods);
    let has = |v: &[String], id: &str| v.iter().any(|x| x.eq_ignore_ascii_case(id));
    let mut out: Vec<Installed> = Vec::new();
    for (i, m) in set.mods.iter().enumerate() {
        let id = m.id_str();
        let j = meta(mods, &id);
        let text = |k: &str| j.as_ref().and_then(|j| j.get(k)).and_then(Json::str).unwrap_or("").to_string();
        let kind = m.kind_str();
        let verdict = loaded.skins.iter().find(|s| s.0.eq_ignore_ascii_case(&id)).map(|s| s.1);
        let boot = has(&loaded.boot, &id);
        // a skin counts only with a row in the game's registry, mounted or not
        let (now, refused) = if kind == "skin" { (verdict.is_some_and(|v| v != Verdict::Refused), verdict == Some(Verdict::Refused) || (boot && verdict.is_none())) } else { (boot, false) };
        let next = set.order.contains(&i);
        let one = Installed {
            post: post_of(&mods.join(&id), j.as_ref()).unwrap_or_else(|| -(super::fnv32(&id.to_ascii_lowercase()) as i64)),
            name: String::from_utf8_lossy(&m.name).into_owned(),
            author: [text("author"), text("authors")].into_iter().find(|a| !a.is_empty()).unwrap_or_default(),
            kind: match kind.as_str() {
                "skin" => "Costume",
                "stage" => "Stage skin",
                _ => "Mod",
            },
            now,
            next,
            refused,
            offline: verdict == Some(Verdict::Offline),
            // turned on again since, by another menu: then it stays
            removing: has(&pending, &id) && !m.enabled_boot,
            note: if m.enabled_boot && !next { format!("It {}.", m.status_str()) } else { String::new() },
            ids: vec![id],
        };
        match out.iter_mut().find(|o| o.post == one.post) {
            Some(o) => {
                o.refused = (o.refused || one.refused) && !o.now && !one.now;
                o.now |= one.now;
                o.next |= one.next;
                o.offline |= one.offline;
                o.removing |= one.removing;
                o.ids.extend(one.ids);
            }
            None => out.push(one),
        }
    }
    out
}

/// What the page says about a mod: its place in the queue while it has one, else its folder. None: not installed.
pub fn status(q: Option<&queue::Item>, m: Option<&Installed>) -> Option<Status> {
    let state = match (q.map(|t| t.state), m) {
        (Some(St::Queued), _) => State::Waiting,
        (Some(St::Running), _) => State::Running(q?.pct as u8),
        (_, Some(m)) if m.removing => State::Removing,
        (_, Some(m)) if m.refused && m.next => State::Refused,
        (_, Some(m)) => match (m.now, m.next) {
            (true, true) if m.offline => State::Offline,
            (true, true) => State::On,
            (false, true) => State::OnNext,
            (true, false) => State::OffNext,
            (false, false) => State::Off,
        },
        (Some(St::Failed), None) => State::Failed,
        _ => return None,
    };
    let said = q.map(|t| t.reason.as_str()).filter(|r| !r.is_empty());
    Some(Status { state, note: said.or(m.map(|m| m.note.as_str())).unwrap_or_default().to_string() })
}

/// On or off from the next launch. Ok: something to tell the player, or "".
pub fn set_on(mods: &Path, ids: &[String], on: bool) -> Result<String, String> {
    let _lock = lock(mods);
    let mut off = Vec::new();
    for id in ids {
        if on { turn_on(mods, id).map(|names| off.extend(names)) } else { enabled_edit(mods, id, false, &[]) }.map_err(|e| io_reason(&e))?;
    }
    Ok(off.first().map_or(String::new(), |n| turned_off(n)))
}

pub fn turned_off(name: &str) -> String {
    format!("Turned off {}: it replaces the same file.", melee_modes::tu::nucleus_page::fit(name, 24))
}

// ---- removals

fn pending_file(mods: &Path) -> PathBuf {
    mods.join(".removed").join("pending.txt")
}

fn pending(mods: &Path) -> Vec<String> {
    std::fs::read_to_string(pending_file(mods)).map(|t| t.lines().map(str::to_string).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
}

fn set_pending(mods: &Path, ids: &[String]) -> io::Result<()> {
    std::fs::create_dir_all(mods.join(".removed"))?;
    queue::write_atomic(&pending_file(mods), ids.iter().map(|i| format!("{i}\n")).collect::<String>().as_bytes())
}

/// A mod that is turned on is not to be removed any more. The caller holds the lock.
pub fn keep(mods: &Path, id: &str) -> io::Result<()> {
    let (mut p, was) = (pending(mods), pending(mods).len());
    p.retain(|x| !x.eq_ignore_ascii_case(id));
    if p.len() == was { Ok(()) } else { set_pending(mods, &p) }
}

/// Off now, and moved to `.removed` at the next launch; [`set_on`] takes it back.
pub fn mark_removed(mods: &Path, ids: &[String]) -> Result<(), String> {
    let _lock = lock(mods);
    let mark = || {
        for id in ids {
            enabled_edit(mods, id, false, &[])?;
        }
        let mut p = pending(mods);
        p.extend(ids.iter().filter(|i| !pending(mods).contains(i)).cloned());
        set_pending(mods, &p)
    };
    mark().map_err(|e| io_reason(&e).to_string())
}

/// Move the removed mods to `.removed/<id>-<time>`; what cannot be moved stays pending. The caller holds the lock.
fn finish_removals(mods: &Path) -> usize {
    let (mut left, mut n) = (Vec::new(), 0);
    let p = pending(mods);
    for id in &p {
        // only a mod's own folder, whatever the file says
        if !super::install::subdirs(mods).iter().any(|d| d.eq_ignore_ascii_case(id)) || enabled_query(mods, id) {
            continue;
        }
        let to = (catalog::now()..).map(|t| mods.join(".removed").join(format!("{id}-{t}"))).find(|p| !p.exists()).unwrap();
        // a link is moved, not what it points to
        match std::fs::rename(mods.join(id), to) {
            Ok(()) => n += 1,
            Err(e) => {
                eprintln!("mods: {id} could not be moved to .removed yet: {e}");
                left.push(id.clone());
            }
        }
    }
    if left != p {
        let _ = set_pending(mods, &left);
    }
    n
}

/// Before the mods mount: finish the removals and tidy up after a crash. Not while another game has this folder's mods
/// mounted: every game that plays holds `.in-use`, shared, until it closes.
pub fn at_launch(mods: &Path) {
    if !mods.is_dir() {
        return;
    }
    let Ok(f) = std::fs::File::options().create(true).truncate(false).write(true).open(mods.join(".in-use")) else { return };
    if f.try_lock().is_ok() {
        let _lock = lock(mods);
        let (moved, tidied) = (finish_removals(mods), super::install::clean_staging(mods));
        if moved + tidied > 0 {
            eprintln!("mods: {moved} removed (in .removed), {tidied} unfinished install folder(s) cleared");
        }
        let _ = f.unlock();
    }
    let _ = f.lock_shared();
    std::mem::forget(f);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A mods folder that goes away with the test.
    pub struct Tmp(pub PathBuf);
    impl Tmp {
        pub fn new(tag: &str) -> Tmp {
            let d = std::env::temp_dir().join(format!("nc-installed-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
        pub fn put(&self, file: &str, text: &str) {
            let p = self.0.join(file);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        pub fn on(&self) -> Vec<String> {
            std::fs::read_to_string(self.0.join("enabled.txt")).unwrap_or_default().lines().map(str::to_string).collect()
        }
        /// The folders in `.removed`.
        fn removed(&self) -> Vec<PathBuf> {
            std::fs::read_dir(self.0.join(".removed")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
        }
        fn one(&self, post: i64) -> Installed {
            scan(&self.0, &Loaded::default()).into_iter().find(|m| m.post == post).expect("listed")
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    fn item(state: St, pct: u32) -> queue::Item {
        queue::Item { id: 1, state, pct, attempts: 0, added: 0, title: String::new(), author: String::new(), reason: String::new() }
    }

    #[test]
    fn state_table() {
        let m = |now, next| Installed { now, next, ..Default::default() };
        let s = |m: Installed| status(None, Some(&m)).unwrap().state;
        assert_eq!([s(m(true, true)), s(m(false, true)), s(m(false, false)), s(m(true, false))], [State::On, State::OnNext, State::Off, State::OffNext]);
        assert_eq!(s(Installed { removing: true, ..m(true, false) }), State::Removing);
        assert_eq!(s(Installed { refused: true, ..m(false, true) }), State::Refused);
        assert_eq!(s(Installed { offline: true, ..m(true, true) }), State::Offline);
        assert!(status(None, None).is_none() && status(Some(&item(St::Done, 100)), None).is_none());
        // the queue speaks first, except about an install that is over
        let q = |st, pct, m: Option<&Installed>| status(Some(&item(st, pct)), m).unwrap().state;
        assert_eq!([q(St::Running, 45, None), q(St::Queued, 0, None), q(St::Failed, 0, None)], [State::Running(45), State::Waiting, State::Failed]);
        assert_eq!([q(St::Done, 100, Some(&m(false, true))), q(St::Failed, 0, Some(&m(true, true)))], [State::OnNext, State::On]);
    }

    #[test]
    fn every_source_is_found_and_named_for_what_the_game_uses() {
        let t = Tmp::new("sources");
        let skin = |f: i64| format!(r#"{{"kind":"skin","name":"S","author":"Ann","skin":{{"costumes":[{{"source":{{"nucleus_mod":8,"nucleus_file":{f}}}}}]}}}}"#);
        t.put("nucleus-7-audio/mod.json", r#"{"name":"Slow Waltz","authors":"Bo","nucleus":{"id":7,"targets":["audio/x.hps"]}}"#);
        t.put("skins-nucleus-a/mod.json", &skin(1));
        t.put("skins-nucleus-b/mod.json", &skin(2));
        t.put("zipped/mod.json", r#"{"name":"Zipped","requires":["missing"]}"#);
        t.put("zipped/.nucleus-bundle", "post:9");
        t.put("by-hand/files/x.dat", "x");
        t.put("by-hand-2/files/y.dat", "y");
        for dot in [".removed/x/mod.json", ".staging-x/mod.json", ".nucleus/mod.json", "_incoming/mod.json"] {
            t.put(dot, "{}");
        }
        let l = Loaded { boot: ids(&["NUCLEUS-7-audio", "skins-nucleus-a", "skins-nucleus-b"]), skins: vec![("skins-nucleus-a".into(), Verdict::Refused), ("skins-nucleus-b".into(), Verdict::Offline)] };
        let v = scan(&t.0, &l);
        let get = |p: i64| v.iter().find(|m| m.post == p).unwrap();
        assert_eq!((v.len(), get(7).name.as_str(), get(7).author.as_str(), get(7).now, get(7).next), (5, "Slow Waltz", "Bo", true, true));
        assert_eq!((get(8).ids.len(), get(8).now, get(8).refused, get(8).offline), (2, true, false, true));
        assert_eq!((get(9).next, get(9).note.as_str()), (false, "It needs missing (not installed)."));
        let hand: Vec<_> = v.iter().filter(|m| m.post < 0).collect();
        assert!(hand.len() == 2 && hand[0].post != hand[1].post && hand[0].name == "by-hand" && !hand[0].now);
        assert!(scan(&t.0, &l) == v);
        // mounted, but no skin of it is in the game
        for skins in [vec![("skins-nucleus-a".to_string(), Verdict::Refused)], vec![]] {
            let v = scan(&t.0, &Loaded { skins, ..l.clone() });
            assert!(v.iter().any(|m| m.post == 8 && m.refused && !m.now));
        }
    }

    #[test]
    fn removal_waits_and_can_be_taken_back() {
        let t = Tmp::new("removal");
        t.put("nucleus-7-audio/mod.json", r#"{"name":"A","nucleus":{"id":7}}"#);
        t.put("nucleus-7-audio/files/audio/x.hps", "tune");
        t.put("other/files/y.dat", "y");
        let id = ids(&["nucleus-7-audio"]);
        mark_removed(&t.0, &id).unwrap();
        assert!(t.one(7).removing && !t.one(7).next && t.on() == ["other"]);
        assert!(t.0.join("nucleus-7-audio/files/audio/x.hps").is_file());
        set_on(&t.0, &id, true).unwrap();
        assert!(!t.one(7).removing && t.one(7).next);
        assert_eq!((finish_removals(&t.0), t.removed().len()), (0, 0));
        // twice in the same second: both copies are kept
        for n in 1..=2 {
            t.put("nucleus-7-audio/mod.json", r#"{"nucleus":{"id":7}}"#);
            t.put("nucleus-7-audio/files/audio/x.hps", "tune");
            mark_removed(&t.0, &id).unwrap();
            assert_eq!((finish_removals(&t.0), t.removed().len(), pending(&t.0).len()), (1, n, 0));
            assert!(t.removed().iter().all(|d| std::fs::read(d.join("files/audio/x.hps")).unwrap() == b"tune"));
            assert!(!t.0.join(&id[0]).exists() && t.0.join("other").is_dir());
        }
        // turned on by another menu since: it stays
        t.put("nucleus-7-audio/mod.json", "{}");
        mark_removed(&t.0, &id).unwrap();
        t.put("enabled.txt", "nucleus-7-audio\n");
        assert!(finish_removals(&t.0) == 0 && t.0.join(&id[0]).is_dir());
        // the list cannot name anything but a mod's folder
        t.put(".removed/pending.txt", "../x\n.nucleus\n\nother/files\n");
        assert_eq!((finish_removals(&t.0), pending(&t.0).len()), (0, 0));
    }

    #[test]
    fn a_removal_that_fails_or_would_pull_a_mounted_mod_stays_pending() {
        let t = Tmp::new("held");
        t.put("a/files/x.dat", "x");
        mark_removed(&t.0, &ids(&["a"])).unwrap();
        // another game has the mods mounted
        let other = std::fs::File::create(t.0.join(".in-use")).unwrap();
        other.lock_shared().unwrap();
        at_launch(&t.0);
        assert!(t.0.join("a").is_dir() && pending(&t.0) == ["a"]);
        #[cfg(windows)]
        {
            let held = std::fs::File::open(t.0.join("a/files/x.dat")).unwrap();
            assert_eq!((finish_removals(&t.0), pending(&t.0)), (0, ids(&["a"])));
            assert!(!t.one(-(super::super::fnv32("a") as i64)).next);
            drop(held);
        }
        assert_eq!(finish_removals(&t.0), 1);
    }

    #[test]
    fn newest_wins_when_turned_on() {
        let t = Tmp::new("newest");
        t.put("a/mod.json", r#"{"name":"Slow Waltz","nucleus":{"id":1,"targets":["audio/x.hps"]}}"#);
        t.put("b/files/audio/X.hps", "by hand");
        t.put("c/files/audio/z.hps", "another file");
        assert_eq!(set_on(&t.0, &ids(&["b"]), true).unwrap(), "Turned off Slow Waltz: it replaces the same file.");
        assert_eq!(t.on(), ["b", "c"]);
        // the other way round, and an off one is not named
        assert_eq!(set_on(&t.0, &ids(&["a"]), true).unwrap(), "Turned off b: it replaces the same file.");
        assert_eq!(t.on(), ["c", "a"]);
        assert_eq!(set_on(&t.0, &ids(&["a"]), true).unwrap(), "");
    }

    #[test]
    fn writers_do_not_lose_lines() {
        let t = Tmp::new("writers");
        t.put("enabled.txt", "");
        std::thread::scope(|s| {
            for w in 0..8 {
                let dir = &t.0;
                s.spawn(move || (0..20).for_each(|n| assert!(set_on(dir, &[format!("m{w}-{n}")], true).is_ok())));
            }
        });
        assert_eq!(t.on().iter().filter(|l| !l.is_empty()).count(), 160);
    }
}
