//! What is in the mods folder and what state it is in; on, off and remove. A mounted mod is read from its folder while
//! the game runs, so nothing here moves one: a removal is noted in `.removed/pending.txt` and done at the next launch.
use super::catalog;
use super::install::{list_files, conflicts, enabled_edit, enabled_query, has, io_reason, lock, meta, try_lock};
use super::queue::{self, St};
use crate::cosmetics_import::Json;
use crate::cosmetics::Archive;
use crate::stage_check::{mod_is_looks_only, same_graph};
use crate::live_mods::{self, Kind};
use crate::stage_looks;
use melee_data::modreg::{Mod, ModSet};
use melee_engine::skins_host::Verdict;
use melee_modes::tu::nucleus_page::{fit, State, Status};
use std::collections::HashMap;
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
    /// In use by the running game; on in enabled.txt.
    pub now: bool,
    pub on: bool,
    /// The game does not take it although it is on, and why, or "".
    pub refused: Option<String>,
    /// Not used online: a skin other players cannot be shown, a stage's look that changes more than looks.
    pub offline: bool,
    /// For one that needs no launch and is on: when it shows, or why not online.
    pub note: String,
    pub removing: bool,
    pub mode: bool,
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

pub fn scan(mods: &Path, loaded: &Loaded, iso: &str) -> Vec<Installed> {
    let set = ModSet::load(mods, false);
    let mut disc = stage_looks::disc_of(set.mods.iter().any(|m| live_mods::kind(m) == Some(Kind::Stage)).then_some(iso));
    let pending = pending(mods);
    let mut out: Vec<Installed> = Vec::new();
    // the reason of a post's first refused part, which its row says while another part is in use
    let mut why: HashMap<i64, String> = HashMap::new();
    for (i, m) in set.mods.iter().enumerate() {
        let id = m.id_str();
        let j = meta(mods, &id);
        let text = |k: &str| j.as_ref().and_then(|j| j.get(k)).and_then(Json::str).unwrap_or("").to_string();
        let kind = m.kind_str();
        let verdict = loaded.skins.iter().find(|s| s.0.eq_ignore_ascii_case(&id)).map(|s| s.1);
        let boot = has(&loaded.boot, &id);
        let live = live_mods::kind(m);
        let offline = if live == Some(Kind::Stage) { stage_looks::why_not(mods, m, &mut disc) } else { None };
        // a skin counts only with a row in the game's registry, mounted or not
        let taken = verdict.is_some_and(|v| v != Verdict::Refused);
        let hidden = live_mods::hidden(m);
        let refused = match () {
            _ if m.enabled_boot && !set.order.contains(&i) => Some(format!("It {}.", m.status_str().replace(" (", ", ").replace(')', ""))), // the menu font has no brackets
            _ if hidden => Some(live_mods::HIDDEN.into()),
            _ if kind == "skin" && !taken && (boot || verdict.is_some()) => Some(String::new()),
            _ => None,
        };
        let one = Installed {
            post: post_of(&mods.join(&id), j.as_ref()).unwrap_or_else(|| -(super::fnv32(&id.to_ascii_lowercase()) as i64)),
            name: String::from_utf8_lossy(&m.name).into_owned(),
            author: [text("author"), text("authors")].into_iter().find(|a| !a.is_empty()).unwrap_or_default(),
            kind: match kind.as_str() {
                "skin" => "Costume",
                "stage" => "Stage skin",
                _ => "Mod",
            },
            now: if kind == "skin" { taken } else { boot || live.is_some() && set.order.contains(&i) && !hidden },
            on: m.enabled_boot,
            refused,
            offline: verdict == Some(Verdict::Offline) || offline.is_some(),
            note: match offline {
                Some(why) => format!("Offline only: {why}."),
                None => live.map(live_mods::when).unwrap_or_default().into(),
            },
            // turned on again since, by another menu: then it stays
            removing: has(&pending, &id) && !m.enabled_boot,
            mode: m.mode,
            ids: vec![id],
        };
        if let Some(r) = one.refused.clone().filter(|r| !r.is_empty()) {
            why.entry(one.post).or_insert(r);
        }
        match out.iter_mut().find(|o| o.post == one.post) {
            Some(o) => {
                // a post is live only if every part of it is
                let waits = |m: &Installed| m.on && !m.now && m.refused.is_none();
                let wait = waits(o) || waits(&one);
                if o.note != one.note {
                    o.note.clear();
                }
                o.refused = o.refused.take().and(one.refused);
                o.now = (o.now || one.now) && !wait;
                o.on |= one.on;
                o.offline |= one.offline;
                o.removing |= one.removing;
                o.mode |= one.mode;
                o.ids.extend(one.ids);
            }
            None => out.push(one),
        }
    }
    for o in &mut out {
        o.note = why.remove(&o.post).filter(|_| o.refused.is_none()).unwrap_or(std::mem::take(&mut o.note));
    }
    out
}

/// What the page says about a mod: its place in the queue while it has one, else its folder. None: not installed.
pub fn status(q: Option<&queue::Item>, m: Option<&Installed>) -> Option<Status> {
    let state = match (q.map(|t| t.state), m) {
        (Some(St::Queued), _) => State::Waiting,
        (Some(St::Running), _) => State::Running(q?.pct as u8),
        (_, Some(m)) if m.removing => State::Removing,
        (_, Some(m)) if m.refused.is_some() && m.on && !m.now => State::Refused,
        (_, Some(m)) => match (m.now, m.on && m.refused.is_none()) {
            (true, true) if m.offline => State::Offline,
            (true, true) => State::On,
            (false, true) => State::OnNext,
            (true, false) => State::OffNext,
            (false, false) => State::Off,
        },
        (Some(St::Failed), None) => State::Failed,
        _ => return None,
    };
    let failed = q.map(|t| t.reason.clone()).filter(|r| !r.is_empty());
    let when = m.filter(|_| matches!(state, State::On | State::Offline)).map(|m| m.note.clone());
    Some(Status { state, note: failed.or(m.and_then(|m| m.refused.clone())).or(when).unwrap_or_default(), mode: m.is_some_and(|m| m.mode) })
}

/// On or off from the next launch. Ok: something to tell the player, or "".
pub fn set_on(mods: &Path, ids: &[String], on: bool) -> Result<String, String> {
    let _lock = lock(mods);
    turn(mods, ids, on).map(|[up, down]| came_along(on, &up, &down)).map_err(|e| io_reason(&e).to_string())
}

/// A mod and all it needs.
fn with_needs(set: &ModSet, m: usize) -> Vec<usize> {
    let (mut all, mut at) = (vec![m], 0);
    while let Some(&m) = all.get(at) {
        for r in set.mods[m].req.iter().filter_map(|r| set.find(r)) {
            if !all.contains(&r) {
                all.push(r);
            }
        }
        at += 1;
    }
    all
}

/// What replaces the same files as a mod, unless it needs that one.
fn rivals(mods: &Path, set: &ModSet, m: usize) -> Vec<usize> {
    let all = conflicts(mods, &set.mods[m].id_str());
    all.iter().filter_map(|r| set.find(r.as_bytes())).filter(|&r| !with_needs(set, r).contains(&m)).collect()
}

/// Mods on, with all they need, or off, with all that needs them, in one edit of enabled.txt. The newest wins: the
/// [`rivals`] of one that goes on go off. Of rivals given together only the first goes on, unless one before them needs
/// both. Returns the names of the others that went on and off. The caller holds the lock.
pub fn turn(mods: &Path, ids: &[String], on: bool) -> io::Result<[Vec<String>; 2]> {
    if on {
        ids.iter().try_for_each(|id| keep(mods, id).map(|_| ()))?; // also one that stays off is not to be removed any more
    }
    let mut set = ModSet::load(mods, false);
    let mut first = Vec::new();
    for at in ids.iter().filter_map(|id| set.find(id.as_bytes())).collect::<Vec<_>>() {
        if on && first.contains(&at) { continue; }
        let new = with_needs(&set, at);
        let over: Vec<usize> = new.iter().filter(|_| on).flat_map(|&m| rivals(mods, &set, m)).filter(|r| !new.contains(r)).collect();
        if !on || over.iter().any(|r| first.contains(r)) {
            set.set_enable(at, false);
            continue;
        }
        for r in over {
            set.set_enable(r, false);
        }
        for m in new {
            set.mods[m].enabled = true; // not `set_enable`: that one turns looks off, too
            first.push(m);
        }
    }
    let along: Vec<&Mod> = set.mods.iter().filter(|m| m.enabled != m.enabled_boot && !has(ids, &m.id_str())).collect();
    let goes_on = |id: &String| set.find(id.as_bytes()).map_or(on, |i| set.mods[i].enabled);
    let (up, down): (Vec<_>, Vec<_>) = ids.iter().cloned().chain(along.iter().map(|m| m.id_str())).partition(goes_on);
    enabled_edit(mods, &up, &down)?;
    Ok([true, false].map(|on| along.iter().filter(|m| m.enabled == on).map(|m| String::from_utf8_lossy(&m.name).into_owned()).collect()))
}

/// For the player: the mods that went on and off with those they turned on, or off (`on`).
pub fn came_along(on: bool, up: &[String], down: &[String]) -> String {
    let some = |names: &[String]| if let [one] = names { fit(one, 20) } else { format!("{} mods", names.len()) };
    match (up, down) {
        ([], []) => String::new(),
        ([], _) if on => format!("Turned off {}: not usable with this mod.", some(down)),
        ([], _) => format!("Turned off {} too: not usable without it.", some(down)),
        (_, []) => format!("Turned on {} too: needed by this mod.", some(up)),
        _ => format!("Turned on {} and off {}.", some(up), some(down)),
    }
}

/// The Z panel's switch, which takes a mod's requirements along. `set` is read again first: others write enabled.txt
/// too. None: one of them is at it now.
pub fn switch(set: &mut ModSet, id: &str, on: bool) -> Option<Result<(), String>> {
    let _lock = try_lock(&set.dir)?;
    let mut new = ModSet::load(&set.dir, false);
    let i = match new.find(id.as_bytes()) {
        Some(i) => i,
        None => return Some(Err(format!("no mod {id} (mods folder: mods_dir= in settings.cfg)"))),
    };
    new.set_enabled(i, on);
    let pick = |on: bool| new.mods.iter().filter(|m| m.enabled == on && m.enabled_boot != on).map(|m| m.id_str()).collect::<Vec<_>>();
    if let Err(e) = enabled_edit(&new.dir, &pick(true), &pick(false)) {
        return Some(Err(io_reason(&e).into()));
    }
    // "from the next launch" is still about this one
    for m in &mut new.mods {
        m.enabled_boot = set.find(&m.id).map_or(m.enabled_boot, |i| set.mods[i].enabled_boot);
    }
    *set = new;
    Some(Ok(()))
}

/// The match starts and ends with the animations of these models in IfAll (Ready, Go, Game): the fighters take input when
/// they are over (`if_802F73C4`). The rest of the file is only drawn.
fn same_countdown(disc: &[u8], file: &[u8]) -> bool {
    let (Ok(a), Ok(b)) = (Archive::parse(disc), Archive::parse(file)) else { return false };
    let at = |x: &Archive| x.roots.iter().find(|r| r.0 == "ScInfCnt_scene_models").map(|r| r.1);
    matches!((at(&a), at(&b)), (Some(i), Some(j)) if same_graph(&a, i, &b, j))
}

/// Why this run cannot play on Slippi, for the select's panel. Both games have to run on the same data, and only what was
/// mounted at boot can change it. None: every mounted mod only shows or sounds. Reads and hashes files: never on the
/// game thread.
pub fn slippi_block(mods: &Path, boot: &[String], disc: live_mods::Disc) -> Option<String> {
    let set = ModSet::load(mods, false);
    let mut harmless = |m: &Mod| {
        let mut files = Vec::new();
        list_files(&m.payload, "", 0, &mut files);
        !live_mods::scripted(mods, m)
            && match m.kind_str().as_str() {
                "stage" => mod_is_looks_only(mods, &m.id_str(), disc),
                "skin" => files.iter().all(|f| f == "mod.json" || f.starts_with("skins/")),
                _ => files.iter().all(|f| match f.strip_prefix("IfAll.") {
                    Some(_) => std::fs::read(m.payload.join(f)).is_ok_and(|b| disc(f).is_some_and(|d| same_countdown(&d, &b))),
                    None => f == "mod.json" || f.starts_with('.') || catalog::shows_or_sounds(f),
                }),
            }
    };
    // one whose folder is gone is still mounted
    let found = boot.iter().map(|id| set.find(id.as_bytes()).map(|i| &set.mods[i]));
    let mut blocking = found.filter(|m| !m.is_some_and(&mut harmless)).peekable();
    blocking.peek()?;
    Some(match blocking.flatten().find(|m| m.enabled_boot) {
        Some(m) => format!("Turn off {} to play on Slippi.", fit(&String::from_utf8_lossy(&m.name), 24)),
        None => "Restart the game to play on Slippi.".into(),
    })
}

// ---- removals

fn pending_file(mods: &Path) -> PathBuf {
    mods.join(".removed").join("pending.txt")
}

/// A line of the list: a mod, and whether it was off before.
const WAS_OFF: &str = "\toff";

fn pending_lines(mods: &Path) -> Vec<String> {
    std::fs::read_to_string(pending_file(mods)).map(|t| t.lines().map(str::to_string).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
}

/// The mods that are to be removed.
pub fn pending(mods: &Path) -> Vec<String> {
    pending_lines(mods).iter().map(|l| l.trim_end_matches(WAS_OFF).to_string()).collect()
}

fn set_pending(mods: &Path, lines: &[String]) -> io::Result<()> {
    queue::write_atomic(&pending_file(mods), lines.iter().map(|l| format!("{l}\n")).collect::<String>().as_bytes())
}

/// The mod is not to be removed any more. Whether it was off when it was. The caller holds the lock.
pub fn keep(mods: &Path, id: &str) -> io::Result<bool> {
    let all = pending_lines(mods);
    let (gone, left): (Vec<_>, Vec<_>) = all.into_iter().partition(|l| l.trim_end_matches(WAS_OFF).eq_ignore_ascii_case(id));
    if !gone.is_empty() {
        set_pending(mods, &left)?;
    }
    Ok(gone.iter().any(|l| l.ends_with(WAS_OFF)))
}

/// Off now, and moved to `.removed` at the next launch; [`take_back`] and [`set_on`] undo it.
pub fn mark_removed(mods: &Path, ids: &[String]) -> Result<(), String> {
    let _lock = lock(mods);
    let mark = || {
        let mut p = pending_lines(mods);
        for id in ids {
            if !p.iter().any(|l| l.trim_end_matches(WAS_OFF) == id) {
                p.push(if enabled_query(mods, id)? { id.clone() } else { format!("{id}{WAS_OFF}") });
            }
        }
        enabled_edit(mods, &[], ids)?;
        set_pending(mods, &p)
    };
    mark().map_err(|e| io_reason(&e).to_string())
}

/// Not removed after all: on or off as before. Ok as for [`set_on`].
pub fn take_back(mods: &Path, ids: &[String]) -> Result<String, String> {
    let _lock = lock(mods);
    let back = || {
        let mut on = Vec::new();
        for id in ids {
            if !keep(mods, id)? {
                on.push(id.clone());
            }
        }
        turn(mods, &on, true)
    };
    back().map(|[up, down]| came_along(true, &up, &down)).map_err(|e| io_reason(&e).to_string())
}

/// Move the removed mods to `.removed/<id>-<time>`; what cannot be moved stays pending. The caller holds the lock.
fn finish_removals(mods: &Path) -> usize {
    let (mut left, mut n) = (Vec::new(), 0);
    let p = pending_lines(mods);
    for line in &p {
        let id = line.trim_end_matches(WAS_OFF);
        // only a mod's own folder, whatever the file says
        if !super::install::subdirs(mods).iter().any(|d| d.eq_ignore_ascii_case(id)) {
            continue;
        }
        let off = match enabled_query(mods, id) {
            Ok(true) => continue,
            r => r.map(|_| ()),
        };
        let to = (catalog::now()..).map(|t| mods.join(".removed").join(format!("{id}-{t}"))).find(|p| !p.exists()).unwrap();
        // a link is moved, not what it points to
        match off.and_then(|_| std::fs::rename(mods.join(id), to)) {
            Ok(()) => n += 1,
            Err(e) => {
                eprintln!("mods: {id} could not be moved to .removed yet: {e}");
                left.push(line.clone());
            }
        }
    }
    if left != p {
        let _ = set_pending(mods, &left);
    }
    n
}

/// Every start that mounts mods, before anything else reads them: [`at_launch`] for the folder they are in, if this run may
/// change it. `game`: a player's, not one that runs unattended.
pub fn start(args: &[String], game: bool) {
    let given = args.iter().position(|a| a == "--mods").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    // the page's installs go there even when nothing mounts
    let Some(dir) = given.clone().or_else(crate::skin_store::mods_dir).or_else(crate::skin_store::exe_mods_dir) else { return };
    crate::data_home::settle_mods(&dir, args, game);
    if given.is_none() && crate::skin_store::player_mods_dir().is_none() {
        return;
    }
    if crate::data_home::may_write(&dir) {
        at_launch(&dir);
    } else if let Ok(f) = std::fs::File::open(dir.join(IN_USE)) {
        let _ = f.lock_shared();
        std::mem::forget(f);
    }
}

/// Every game that has the folder's mods mounted holds this file, shared, until it closes.
const IN_USE: &str = ".in-use";

/// Before the mods mount: finish the removals and tidy up after a crash. Not while another game has this folder's mods
/// mounted ([`IN_USE`]). A game that restarts itself is still closing when the new one is here, so a removal waits for it a
/// moment. The very first start makes the folder: skins get used from it during the run.
pub fn at_launch(mods: &Path) {
    if std::fs::create_dir_all(mods).is_err() {
        return;
    }
    let Ok(f) = std::fs::File::options().create(true).truncate(false).write(true).open(mods.join(IN_USE)) else { return };
    let tries = if pending(mods).is_empty() { 1 } else { 20 };
    if (0..tries).any(|n| {
        std::thread::sleep(std::time::Duration::from_millis(100 * n.min(1)));
        f.try_lock().is_ok()
    }) {
        let _lock = lock(mods);
        // in this order: an old copy whose new one is gone would come back
        let (tidied, moved) = (super::install::clean_staging(mods), finish_removals(mods));
        if moved + tidied > 0 {
            eprintln!("mods: {moved} removed (in .removed), {tidied} unfinished install folder(s) cleared");
        }
        let _ = f.unlock();
    }
    let _ = f.lock_shared();
    std::mem::forget(f);
}

#[cfg(test)]
pub(crate) mod tests {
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
            scan(&self.0, &Loaded::default(), "").into_iter().find(|m| m.post == post).expect("listed")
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
        let m = |now, on| Installed { now, on, ..Default::default() };
        let s = |m: Installed| status(None, Some(&m)).unwrap().state;
        assert_eq!([s(m(true, true)), s(m(false, true)), s(m(false, false)), s(m(true, false))], [State::On, State::OnNext, State::Off, State::OffNext]);
        assert_eq!(s(Installed { removing: true, ..m(true, false) }), State::Removing);
        assert_eq!(s(Installed { refused: Some(String::new()), ..m(false, true) }), State::Refused);
        // on but blocked from the next launch, and off
        assert_eq!([s(Installed { refused: Some("It needs x.".into()), ..m(true, true) }), s(Installed { refused: Some(String::new()), ..m(false, false) })], [State::OffNext, State::Off]);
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
        let v = scan(&t.0, &l, "");
        let get = |p: i64| v.iter().find(|m| m.post == p).unwrap();
        assert_eq!((v.len(), get(7).name.as_str(), get(7).author.as_str(), get(7).now, get(7).on), (5, "Slow Waltz", "Bo", true, true));
        assert_eq!((get(8).ids.len(), get(8).now, get(8).refused.is_none(), get(8).offline), (2, true, true, true));
        assert_eq!((get(9).on, get(9).refused.as_deref()), (true, Some("It needs missing, not installed.")));
        assert_eq!(status(None, Some(get(9))).unwrap(), Status { state: State::Refused, note: "It needs missing, not installed.".into(), mode: false });
        let hand: Vec<_> = v.iter().filter(|m| m.post < 0).collect();
        assert!(hand.len() == 2 && hand[0].post != hand[1].post && hand[0].name == "by-hand" && !hand[0].now);
        assert!(scan(&t.0, &l, "") == v);
        // mounted, but no skin of it is in the game
        for skins in [vec![("skins-nucleus-a".to_string(), Verdict::Refused)], vec![]] {
            let v = scan(&t.0, &Loaded { skins, ..l.clone() }, "");
            assert!(v.iter().any(|m| m.post == 8 && m.refused.is_some() && !m.now));
        }
    }

    #[test]
    fn only_looks_go_on_slippi() {
        use crate::stage_check::tests::Stage;
        let t = Tmp::new("slippi");
        let block = |id: &str| slippi_block(&t.0, &ids(&[id]), &mut |_| None);
        let name = |id: &str| Some(format!("Turn off {id} to play on Slippi."));
        t.put("skin/mod.json", r#"{"kind":"skin"}"#);
        t.put("skin/files/skins/a/skin.dat", "x");
        t.put("song/files/audio/hyaku.hps", "x");
        t.put("menu/files/MnSlChr.usd", "x");
        t.put("menu/files/readme.txt", "x");
        t.put("menu/files/GmPause.usd", "x");
        assert_eq!([block("skin"), block("song"), block("menu")], [None, None, None]);
        // a folder that is named like a sound
        t.put("deep/files/1/2/3/4/5/6/7/8/x.hps/PlFx.dat", "x");
        assert_eq!(block("deep"), name("deep"));
        // a stage that passes, if there is a disc to compare it with
        t.put("stage/mod.json", r#"{"kind":"stage"}"#);
        std::fs::create_dir_all(t.0.join("stage/files")).unwrap();
        std::fs::write(t.0.join("stage/files/GrZe.dat"), Stage::new().dat()).unwrap();
        assert_eq!(block("stage"), name("stage"));
        assert_eq!(slippi_block(&t.0, &ids(&["stage"]), &mut |_| Some(Stage::new().dat())), None);
        // game data, whoever put it there
        t.put("nucleus-3-fx/files/EfFxData.dat", "x");
        t.put("nucleus-3-fx/mod.json", r#"{"name":"Blue Lasers"}"#);
        t.put("zip/mod.json", "{}");
        t.put("zip/.nucleus-bundle", "post:9");
        t.put("zip/PlFx.dat", "x");
        t.put("script/mod.json", r#"{"kind":"skin","script_overrides":[{"fighter":"fox","clip":{"row":1},"file":"a.txt"}]}"#);
        t.put("costume/mod.json", r#"{"kind":"skin"}"#);
        t.put("costume/files/PlFxNr.dat", "x");
        assert_eq!(block("nucleus-3-fx"), name("Blue Lasers"));
        assert_eq!([block("zip"), block("script"), block("costume")], ["zip", "script", "costume"].map(name));
        // off, or its folder gone, but still in use; and one that is on is named first
        t.put("enabled.txt", "skin\nzip\n");
        assert_eq!([block("nucleus-3-fx"), block("gone")], [(); 2].map(|_| Some("Restart the game to play on Slippi.".into())));
        assert_eq!(slippi_block(&t.0, &ids(&["nucleus-3-fx", "skin", "zip"]), &mut |_| None), name("zip"));
        // on, but not mounted: this run does not use it
        assert_eq!(slippi_block(&t.0, &[], &mut |_| None), None);
    }

    #[test]
    fn the_countdown_is_the_discs() {
        let file = |count: u8, percent: u8| {
            let mut b = melee_runtime::dat::DatBuilder::new();
            for (name, v) in [("ScInfCnt_scene_models", count), ("ScInfDmg_scene_data", percent)] {
                let (at, to) = (b.alloc(8, 4), b.alloc(0x10, 4));
                b.put_ptr(at, to);
                b.put_u8(to + 5, v);
                b.public(name, at);
            }
            b.finish()
        };
        assert!(same_countdown(&file(1, 1), &file(1, 2)));
        assert!(!same_countdown(&file(1, 1), &file(2, 1)) && !same_countdown(&file(1, 1), b"x"));
    }

    /// A stage's look needs no launch: it is on when it is ticked.
    #[test]
    fn a_live_mod_never_says_next_launch() {
        let t = Tmp::new("look-state");
        t.put("nucleus-7-stage-grnba/mod.json", r#"{"kind":"stage","nucleus":{"id":7}}"#);
        t.put("nucleus-7-stage-grnba/files/GrNBa.dat", "x");
        let id = ids(&["nucleus-7-stage-grnba"]);
        // nothing vouches for this file: offline only
        assert_eq!(status(None, Some(&t.one(7))).unwrap(), Status { state: State::Offline, note: "Offline only: the game could not check it.".into(), mode: false });
        let checked = Installed { offline: false, note: live_mods::when(Kind::Stage).into(), ..t.one(7) };
        assert_eq!(status(None, Some(&checked)).unwrap(), Status { state: State::On, note: live_mods::when(Kind::Stage).into(), mode: false });
        set_on(&t.0, &id, false).unwrap();
        assert_eq!(status(None, Some(&t.one(7))).unwrap(), Status { state: State::Off, note: String::new(), mode: false });
        for (n, group, file, kind) in [(8, "audio", "audio/x.hps", Kind::Song), (9, "fx", "EfFxData.dat", Kind::Bank), (10, "menu", "MnSlChr.usd", Kind::Menu)] {
            t.put(&format!("nucleus-{n}-{group}/files/{file}"), "x");
            t.put(&format!("nucleus-{n}-{group}/mod.json"), &format!(r#"{{"nucleus":{{"id":{n}}}}}"#));
            set_on(&t.0, &ids(&[&format!("nucleus-{n}-{group}")]), true).unwrap();
            assert_eq!(status(None, Some(&t.one(n))).unwrap(), Status { state: State::On, note: live_mods::when(kind).into(), mode: false });
        }
    }

    #[test]
    fn a_post_is_live_only_if_every_part_is() {
        let t = Tmp::new("parts");
        for (part, file) in [("audio", "audio/x.hps"), ("menu", "MnSlChr.usd")] {
            t.put(&format!("nucleus-7-{part}/mod.json"), r#"{"nucleus":{"id":7}}"#);
            t.put(&format!("nucleus-7-{part}/files/{file}"), "x");
        }
        let s = || status(None, Some(&t.one(7))).unwrap();
        assert_eq!(s(), Status { state: State::On, note: String::new(), mode: false });
        t.put("nucleus-7-audio/files/audio/us/fox.ssm", "x");
        assert_eq!(s().state, State::OnNext);
    }

    #[test]
    fn a_refused_part_says_why_beside_any_number_of_good_ones() {
        let t = Tmp::new("refused-part");
        t.put("nucleus-7-audio/mod.json", r#"{"nucleus":{"id":7},"requires":["missing"]}"#);
        for part in ["fx", "menu"] {
            t.put(&format!("nucleus-7-{part}/mod.json"), r#"{"nucleus":{"id":7}}"#);
            t.put(&format!("nucleus-7-{part}/files/{}", if part == "fx" { "EfFxData.dat" } else { "MnSlChr.usd" }), "x");
            assert_eq!(status(None, Some(&t.one(7))).unwrap(), Status { state: State::On, note: "It needs missing, not installed.".into(), mode: false });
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
        assert!(t.one(7).removing && !t.one(7).on && t.on() == ["other"]);
        assert!(t.0.join("nucleus-7-audio/files/audio/x.hps").is_file());
        set_on(&t.0, &id, true).unwrap();
        assert!(!t.one(7).removing && t.one(7).on);
        assert_eq!((finish_removals(&t.0), t.removed().len()), (0, 0));
        // taken back: on or off, as it was
        for on in [true, false] {
            set_on(&t.0, &id, on).unwrap();
            (0..2).for_each(|_| mark_removed(&t.0, &id).unwrap());
            take_back(&t.0, &id).unwrap();
            assert_eq!((t.one(7).removing, t.one(7).on, pending(&t.0).len()), (false, on, 0));
        }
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
            assert!(!t.one(-(super::super::fnv32("a") as i64)).on);
            drop(held);
        }
        assert_eq!(finish_removals(&t.0), 1);
    }

    /// What was removed goes, and what an install left beside it does not come back as it. The folder is held, also by
    /// the first start, which makes it.
    #[test]
    fn a_start_tidies_and_holds_the_folder() {
        let t = Tmp::new("start");
        let go = |d: &str| start(&ids(&["play", "--mods", t.0.join(d).to_str().unwrap()]), true);
        let held = |d: &str| std::fs::File::options().write(true).open(t.0.join(d).join(".in-use")).is_ok_and(|f| f.try_lock().is_err());
        t.put("one/x/files/a", "new");
        t.put("one/.staging-old-x/files/a", "old");
        mark_removed(&t.0.join("one"), &ids(&["x"])).unwrap();
        go("one");
        assert!(held("one") && !t.0.join("one/x").exists());
        assert!(!t.0.join("two").exists());
        go("two");
        assert!(held("two"));
    }

    #[test]
    fn newest_wins_when_turned_on() {
        let t = Tmp::new("newest");
        t.put("a/mod.json", r#"{"name":"Slow Waltz","nucleus":{"id":1,"targets":["audio/x.hps"]}}"#);
        t.put("b/files/audio/X.hps", "by hand");
        t.put("c/files/audio/z.hps", "another file");
        assert_eq!(set_on(&t.0, &ids(&["b"]), true).unwrap(), "Turned off Slow Waltz: not usable with this mod.");
        assert_eq!(t.on(), ["b", "c"]);
        // the other way round, and an off one is not named
        assert_eq!(set_on(&t.0, &ids(&["a"]), true).unwrap(), "Turned off b: not usable with this mod.");
        assert_eq!(t.on(), ["c", "a"]);
        assert_eq!(set_on(&t.0, &ids(&["a"]), true).unwrap(), "");
        t.put("d/files/audio/x.hps", "a third");
        t.put("enabled.txt", "a\nb\n");
        assert_eq!(set_on(&t.0, &ids(&["d"]), true).unwrap(), "Turned off 2 mods: not usable with this mod.");
        // of two given together the first goes on, and the other is not named; it stays, too
        mark_removed(&t.0, &ids(&["a"])).unwrap();
        assert_eq!(set_on(&t.0, &ids(&["b", "a"]), true).unwrap(), "Turned off d: not usable with this mod.");
        assert_eq!((t.on(), pending_lines(&t.0)), (ids(&["b"]), ids(&[])));
    }

    #[test]
    fn what_it_needs_comes_along() {
        let t = Tmp::new("needs");
        t.put("a/mod.json", r#"{"requires":["b"]}"#);
        t.put("b/mod.json", r#"{"name":"Big Blue","requires":["c"]}"#);
        t.put("e/mod.json", r#"{"requires":["f"]}"#);
        t.put("f/mod.json", r#"{"requires":["e"]}"#);
        // a changes a file of b, which stays; d and c have the same one
        for file in ["a/files/x.dat", "b/files/x.dat", "c/files/y.dat", "d/files/y.dat"] {
            t.put(file, "x");
        }
        t.put("enabled.txt", "# mine\nd\n");
        for (id, on, note, now) in [
            ("a", true, "Turned on 2 mods and off d.", &["# mine", "a", "b", "c"][..]),
            ("a", false, "", &["# mine", "b", "c"]),
            ("c", false, "Turned off Big Blue too: not usable without it.", &["# mine"]),
            ("a", true, "Turned on 2 mods too: needed by this mod.", &["# mine", "a", "b", "c"]),
            ("d", true, "Turned off 3 mods: not usable with this mod.", &["# mine", "d"]),
            ("e", true, "Turned on f too: needed by this mod.", &["# mine", "d", "e", "f"]),
            ("f", false, "Turned off e too: not usable without it.", &["# mine", "d"]),
        ] {
            assert_eq!(set_on(&t.0, &ids(&[id]), on).unwrap(), note);
            assert_eq!(t.on(), now);
        }
    }

    /// `two` replaces a file of `base` and needs it: turned on after it, and on before it is there.
    #[test]
    fn add_ons_stay_on_together() {
        let t = Tmp::new("add-ons");
        t.put("base/files/x.dat", "x");
        for (id, file) in [("one", "y"), ("two", "x")] {
            t.put(&format!("{id}/mod.json"), r#"{"requires":["base"]}"#);
            t.put(&format!("{id}/files/{file}.dat"), "x");
        }
        for (before, id) in [("base\none\n", "two"), ("one\ntwo\n", "base")] {
            t.put("enabled.txt", before);
            assert_eq!((set_on(&t.0, &ids(&[id]), true).unwrap().as_str(), t.on().len()), ("", 3));
        }
        // one post's three parts: the first needs the two others, which have the same file
        t.put("a/mod.json", r#"{"requires":["b","c"]}"#);
        t.put("b/files/z.dat", "x");
        t.put("c/files/z.dat", "x");
        assert_eq!((set_on(&t.0, &ids(&["a", "b", "c"]), true).unwrap().as_str(), t.on().len()), ("", 6));
    }

    #[test]
    fn the_panels_switch() {
        let t = Tmp::new("switch");
        t.put("a/mod.json", r#"{"requires":["b"]}"#);
        t.put("b/files/y.dat", "y");
        t.put("enabled.txt", "# mine\n");
        let mut set = ModSet::load(&t.0, false);
        // another writer, since the panel read the folder
        t.put("c/files/z.dat", "z");
        t.put("enabled.txt", "# mine\nc\n");
        let busy = lock(&t.0);
        assert!(switch(&mut set, "a", true).is_none() && t.on() == ["# mine", "c"]);
        drop(busy);
        assert!(switch(&mut set, "a", true).unwrap().is_ok() && set.restart_needed());
        assert_eq!(t.on(), ["# mine", "c", "a", "b"]);
        assert!(switch(&mut set, "a", false).unwrap().is_ok() && t.on() == ["# mine", "c", "b"]);
        assert!(switch(&mut set, "zzz", true).unwrap().is_err());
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
