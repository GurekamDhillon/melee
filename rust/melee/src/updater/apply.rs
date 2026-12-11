//! Putting a staged update in place, the watcher that rolls a broken one back, and recovery from a killed swap
//! (design §1 #17-18, §4).
//!
//! Layout under the install dir (the exe's folder):
//!   .update/state.json      highest seq seen per channel, a version that failed to start here
//!   .update/staged/         a verified, unpacked release + staged.json (its version)
//!   .update/rollback/       the previous version's files (exactly one previous version)
//!   .update/journal.json    {"state":"swapping"|"applied","from","to","old":[..],"new":[..]}
//!   .update/boot-ok         written by the new version on reaching the main menu
//!
//! Windows can rename a running exe (not delete or overwrite it), so the swap is renames only: our files aside into
//! rollback/, the staged files in. The previous exe (now rollback/melee.exe) runs headless as `melee update-watch`,
//! starts the new one and restores the rollback if it exits with an error before reaching the menu.
use super::archive::{parse_manifest, sha256_hex, EXE};
use super::manifest::Version;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn upd(dir: &Path) -> PathBuf {
    dir.join(".update")
}

fn log(m: &str) {
    eprintln!("updater: {m}");
}

// ---- state.json ----

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub seen_stable: u64,
    pub seen_test: u64,
    pub bad: Option<Version>,
}

impl State {
    pub fn load(dir: &Path) -> State {
        let Ok(t) = std::fs::read_to_string(upd(dir).join("state.json")) else { return State::default() };
        let Some(j) = melee_net::slippi_mm::Json::parse(&t) else { return State::default() };
        let n = |k: &str| j.get(k).and_then(|x| x.num()).unwrap_or(0.0).max(0.0) as u64;
        State { seen_stable: n("seen_stable"), seen_test: n("seen_test"), bad: j.get("bad").and_then(|x| x.str()).and_then(Version::parse) }
    }
    pub fn save(&self, dir: &Path) {
        let bad = self.bad.map_or("null".to_string(), |v| format!("\"{v}\""));
        let t = format!("{{\"seen_stable\":{},\"seen_test\":{},\"bad\":{bad}}}\n", self.seen_stable, self.seen_test);
        let _ = std::fs::create_dir_all(upd(dir));
        write_atomic(&upd(dir).join("state.json"), t.as_bytes());
    }
    pub fn seen(&self, channel: &str) -> u64 {
        if channel == "test" { self.seen_test } else { self.seen_stable }
    }
    pub fn see(&mut self, channel: &str, seq: u64) {
        let s = if channel == "test" { &mut self.seen_test } else { &mut self.seen_stable };
        *s = (*s).max(seq);
    }
}

fn write_atomic(p: &Path, d: &[u8]) {
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, d).is_ok() {
        let _ = std::fs::rename(&tmp, p);
    }
}

/// Whether the folder takes a file (Program Files without elevation does not).
pub fn writable(dir: &Path) -> bool {
    let p = upd(dir);
    if std::fs::create_dir_all(&p).is_err() {
        return false;
    }
    let t = p.join(format!("probe-{}", std::process::id()));
    let ok = std::fs::write(&t, b"x").is_ok();
    let _ = std::fs::remove_file(&t);
    ok
}

// ---- the staged release ----

pub fn staged_dir(dir: &Path) -> PathBuf {
    upd(dir).join("staged")
}

/// The version of a complete staged release, re-checked against its own MANIFEST (a half-written stage is no stage).
pub fn staged_version(dir: &Path) -> Option<Version> {
    let s = staged_dir(dir);
    let v = Version::parse(&std::fs::read_to_string(s.join("staged.txt")).ok()?)?;
    let man = parse_manifest(&std::fs::read_to_string(s.join("MANIFEST.sha256")).ok()?).ok()?;
    for (rel, h) in &man {
        if sha256_hex(&std::fs::read(s.join(rel)).ok()?) != *h {
            return None;
        }
    }
    Some(v)
}

pub fn mark_staged(dir: &Path, v: Version) {
    write_atomic(&staged_dir(dir).join("staged.txt"), v.to_string().as_bytes());
}

// ---- journal ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Journal {
    pub state: String,
    pub from: Version,
    pub to: Version,
    /// files moved aside (relative), the new files moved in
    pub old: Vec<String>,
    pub new: Vec<String>,
}

fn jlist(v: &[String]) -> String {
    v.iter().map(|s| format!("\"{}\"", s.replace('\\', "/").replace('"', ""))).collect::<Vec<_>>().join(",")
}

impl Journal {
    pub fn path(dir: &Path) -> PathBuf {
        upd(dir).join("journal.json")
    }
    pub fn save(&self, dir: &Path) {
        let t = format!("{{\"state\":\"{}\",\"from\":\"{}\",\"to\":\"{}\",\"old\":[{}],\"new\":[{}]}}\n", self.state, self.from, self.to, jlist(&self.old), jlist(&self.new));
        write_atomic(&Self::path(dir), t.as_bytes());
    }
    pub fn load(dir: &Path) -> Option<Journal> {
        let j = melee_net::slippi_mm::Json::parse(&std::fs::read_to_string(Self::path(dir)).ok()?)?;
        let list = |k: &str| j.get(k).map(|a| a.arr().iter().filter_map(|x| x.str()).filter(|s| super::archive::safe_rel(&format!("melee-rs/{s}")).is_ok() || *s == "MANIFEST.sha256").map(str::to_string).collect()).unwrap_or_default();
        Some(Journal {
            state: j.get("state")?.str()?.into(),
            from: Version::parse(j.get("from")?.str()?)?,
            to: Version::parse(j.get("to")?.str()?)?,
            old: list("old"),
            new: list("new"),
        })
    }
    pub fn clear(dir: &Path) {
        let _ = std::fs::remove_file(Self::path(dir));
    }
}

/// Rename with a few retries (a scanner may hold a fresh file for a moment).
fn mv(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut last = None;
    for _ in 0..25 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(last.unwrap())
}

/// Our installed files: the installed MANIFEST.sha256's entries whose bytes still match (anything else in the folder
/// is the player's and is never moved).
fn ours(dir: &Path) -> Vec<String> {
    let Ok(t) = std::fs::read_to_string(dir.join("MANIFEST.sha256")) else { return Vec::new() };
    let Ok(m) = parse_manifest(&t) else { return Vec::new() };
    let mut v: Vec<String> = m.into_iter().filter(|(rel, h)| std::fs::read(dir.join(rel)).is_ok_and(|d| sha256_hex(&d) == *h)).map(|(r, _)| r).collect();
    v.push("MANIFEST.sha256".into());
    v
}

/// Put the staged release in place. On any failure before the commit point the moves made so far are undone.
pub fn swap(dir: &Path, from: Version) -> Result<Journal, String> {
    let to = staged_version(dir).ok_or("no complete staged update")?;
    let st = staged_dir(dir);
    let man = parse_manifest(&std::fs::read_to_string(st.join("MANIFEST.sha256")).map_err(|e| e.to_string())?)?;
    let mut new: Vec<String> = man.keys().cloned().collect();
    new.push("MANIFEST.sha256".into());
    let mut old = ours(dir);
    // files the new release brings that exist here must move aside too, whoever made them
    for n in &new {
        if !old.contains(n) && dir.join(n).exists() {
            old.push(n.clone());
        }
    }
    old.retain(|r| dir.join(r).exists());
    let rb = upd(dir).join("rollback");
    let _ = std::fs::remove_dir_all(&rb);
    std::fs::create_dir_all(&rb).map_err(|e| e.to_string())?;
    let mut j = Journal { state: "swapping".into(), from, to, old: old.clone(), new: new.clone() };
    j.save(dir);
    let mut moved_old = Vec::new();
    let mut moved_new = Vec::new();
    let undo = |mo: &[String], mn: &[String]| {
        for r in mn {
            let _ = std::fs::rename(dir.join(r), st.join(r));
        }
        for r in mo {
            let _ = std::fs::rename(rb.join(r), dir.join(r));
        }
        Journal::clear(dir);
    };
    for r in &old {
        if let Err(e) = mv(&dir.join(r), &rb.join(r)) {
            undo(&moved_old, &moved_new);
            return Err(format!("{r}: {e}"));
        }
        moved_old.push(r.clone());
    }
    for r in &new {
        if let Err(e) = mv(&st.join(r), &dir.join(r)) {
            undo(&moved_old, &moved_new);
            return Err(format!("{r}: {e}"));
        }
        moved_new.push(r.clone());
    }
    j.state = "applied".into();
    j.save(dir);
    let _ = std::fs::remove_dir_all(&st);
    let _ = std::fs::remove_file(upd(dir).join("boot-ok"));
    log(&format!("{from} -> {to}: {} files in, {} aside", new.len(), old.len()));
    Ok(j)
}

/// Undo a swap: the new files out (into .update/bad/), the previous ones back.
pub fn roll_back(dir: &Path, j: &Journal) {
    let rb = upd(dir).join("rollback");
    let bad = upd(dir).join("bad");
    let _ = std::fs::remove_dir_all(&bad);
    for r in &j.new {
        if dir.join(r).exists() {
            let _ = mv(&dir.join(r), &bad.join(r));
        }
    }
    for r in &j.old {
        if rb.join(r).exists() {
            let _ = mv(&rb.join(r), &dir.join(r));
        }
    }
    let mut s = State::load(dir);
    s.bad = Some(j.to);
    s.save(dir);
    Journal::clear(dir);
    log(&format!("rolled back {} -> {}", j.to, j.from));
}

/// At start: a swap that was killed half way ("swapping") is rolled back.
pub fn recover(dir: &Path) {
    if let Some(j) = Journal::load(dir) {
        if j.state == "swapping" {
            log("a swap was interrupted: restoring the previous version");
            roll_back(dir, &j);
        }
    }
}

/// The new version reached the main menu: the update is confirmed (the rollback stays as the one previous version).
pub fn boot_ok(dir: &Path, running: Version) {
    if let Some(j) = Journal::load(dir) {
        if j.state == "applied" && j.to == running {
            let _ = std::fs::write(upd(dir).join("boot-ok"), running.to_string());
            Journal::clear(dir);
            log(&format!("{running} reached the menu: update confirmed"));
        }
    }
}

/// Start the watcher (the previous exe, in rollback/) for the freshly swapped folder, passing `args` on to the new
/// version. The caller exits right after.
pub fn spawn_watcher(dir: &Path, args: &[String]) -> Result<(), String> {
    let w = upd(dir).join("rollback").join(EXE);
    let w = if w.is_file() { w } else { std::env::current_exe().map_err(|e| e.to_string())? };
    let mut c = std::process::Command::new(&w);
    c.arg("update-watch").arg("--dir").arg(dir).arg("--").args(args);
    c.spawn().map_err(|e| format!("watcher: {e}"))?;
    Ok(())
}

/// `melee update-watch --dir <install> -- <args>`: start the new version; roll back if it fails before the menu.
pub fn watch(args: &[String]) -> std::process::ExitCode {
    let dir = args.iter().position(|a| a == "--dir").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let pass: Vec<String> = args.iter().position(|a| a == "--").map(|i| args[i + 1..].to_vec()).unwrap_or_default();
    let Some(dir) = dir else { return std::process::ExitCode::from(2) };
    // let the previous game close its window and devices first
    std::thread::sleep(Duration::from_millis(1500));
    let Some(j) = Journal::load(&dir) else {
        log("watch: no journal; nothing to watch");
        return std::process::ExitCode::SUCCESS;
    };
    let exe = dir.join(EXE);
    let failed = match std::process::Command::new(&exe).args(&pass).env("MELEE_UPDATE_WATCHED", "1").spawn() {
        Err(e) => {
            log(&format!("watch: {} did not start: {e}", j.to));
            true
        }
        Ok(mut ch) => loop {
            if upd(&dir).join("boot-ok").is_file() {
                log(&format!("watch: {} reached the menu", j.to));
                break false;
            }
            match ch.try_wait() {
                Ok(Some(st)) => {
                    let ok_now = upd(&dir).join("boot-ok").is_file();
                    log(&format!("watch: {} exited ({st}) before the menu", j.to));
                    // a clean exit (the player closed it) keeps the version; an error exit or a crash rolls back
                    break !ok_now && !st.success();
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(250)),
                Err(_) => break false,
            }
        },
    };
    if !failed {
        if Journal::load(&dir).is_some_and(|x| x.state == "applied") {
            Journal::clear(&dir);
        }
        return std::process::ExitCode::SUCCESS;
    }
    roll_back(&dir, &j);
    // the previous version again, told what happened
    let _ = std::process::Command::new(dir.join(EXE)).args(&pass).env("MELEE_UPDATE_ROLLED_BACK", j.to.to_string()).spawn();
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("upd_apply_{n}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn install(dir: &Path, exe: &[u8]) {
        std::fs::write(dir.join(EXE), exe).unwrap();
        std::fs::write(dir.join("MANIFEST.sha256"), format!("{}  {EXE}\n", sha256_hex(exe))).unwrap();
    }

    fn stage(dir: &Path, exe: &[u8], v: Version) {
        let files = super::super::archive::tests::release(exe);
        super::super::archive::stage(files, &staged_dir(dir)).unwrap();
        mark_staged(dir, v);
    }

    #[test]
    fn swap_keeps_player_files_and_rolls_back() {
        let d = tmp("swap");
        install(&d, b"OLD");
        // the player's files: a card, settings, an edited copy of nothing we ship
        std::fs::write(d.join("settings.cfg"), b"mine").unwrap();
        std::fs::create_dir_all(d.join("card")).unwrap();
        std::fs::write(d.join("card/save.gci"), b"card").unwrap();
        stage(&d, b"NEW", Version(0, 1, 1));
        assert_eq!(staged_version(&d), Some(Version(0, 1, 1)));
        let j = swap(&d, Version(0, 1, 0)).unwrap();
        assert_eq!(std::fs::read(d.join(EXE)).unwrap(), b"NEW");
        assert_eq!(std::fs::read(d.join("settings.cfg")).unwrap(), b"mine");
        assert_eq!(std::fs::read(d.join("card/save.gci")).unwrap(), b"card");
        assert_eq!(std::fs::read(upd(&d).join("rollback").join(EXE)).unwrap(), b"OLD");
        assert_eq!(Journal::load(&d).unwrap().state, "applied");
        roll_back(&d, &j);
        assert_eq!(std::fs::read(d.join(EXE)).unwrap(), b"OLD");
        assert_eq!(std::fs::read(d.join("settings.cfg")).unwrap(), b"mine");
        assert_eq!(State::load(&d).bad, Some(Version(0, 1, 1)));
        assert!(Journal::load(&d).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn interrupted_swap_recovers() {
        let d = tmp("kill");
        install(&d, b"OLD");
        stage(&d, b"NEW", Version(0, 1, 1));
        // killed after moving the old exe aside, before the new one went in
        let rb = upd(&d).join("rollback");
        std::fs::create_dir_all(&rb).unwrap();
        Journal { state: "swapping".into(), from: Version(0, 1, 0), to: Version(0, 1, 1), old: vec![EXE.into(), "MANIFEST.sha256".into()], new: vec![EXE.into(), "MANIFEST.sha256".into()] }.save(&d);
        std::fs::rename(d.join(EXE), rb.join(EXE)).unwrap();
        assert!(!d.join(EXE).exists());
        recover(&d);
        assert_eq!(std::fs::read(d.join(EXE)).unwrap(), b"OLD");
        assert!(Journal::load(&d).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn half_written_stage_is_no_stage() {
        let d = tmp("half");
        stage(&d, b"NEW", Version(0, 1, 1));
        std::fs::write(staged_dir(&d).join(EXE), b"NE").unwrap();
        assert_eq!(staged_version(&d), None);
        assert!(swap(&d, Version(0, 1, 0)).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
