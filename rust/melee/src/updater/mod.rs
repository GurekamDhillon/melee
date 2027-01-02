//! The in-game updater (design: _research/melee-rs-download-and-updater-2026-12-10.md).
//!
//! A play run checks the signed manifest in the background at start and at most every [`INTERVAL`], never while a
//! match runs. A newer version is downloaded, checked (signature, size, sha256, each file against its MANIFEST) and
//! staged under `<exe dir>/.update/`; the main menu shows a notice in the disc's font (melee_modes update_notice):
//! X updates now (swap + restart under the watcher), Y waits until the next start, which applies it before the window
//! opens. The game thread only stores an atomic and reads the player's pick: nothing here can hold a frame.
pub mod apply;
pub mod archive;
pub mod fetch;
pub mod keys;
pub mod manifest;
pub mod mods;

use manifest::{Offer, Version};
use melee_modes::tu::update_notice::{self as notice, Notice};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The default manifest (the ladder's host, ladder_api::HOST: nothing changes when melee.rs goes live).
pub const DEFAULT_URL: &str = "https://melee.rs/download/stable/latest.json";
pub const INTERVAL: Duration = Duration::from_secs(6 * 3600);

static IN_MATCH: AtomicBool = AtomicBool::new(false);
static BOOTED: AtomicBool = AtomicBool::new(false);
/// How often to look whether the game has mounted its mods yet.
const SOON: Duration = Duration::from_secs(5);

static CTX: OnceLock<Ctx> = OnceLock::new();
static WAKE: (std::sync::Mutex<bool>, std::sync::Condvar) = (std::sync::Mutex::new(false), std::sync::Condvar::new());
/// The "check for updates" row's text. Off the rollback image (SysStatic): a check that ends in an online match replaces it.
static STATUS: melee_engine::arena::SysStatic<String> = melee_engine::arena::SysStatic::new(String::new);

fn set_status(s: impl Into<String>) {
    STATUS.with(|t| *t = s.into());
}

pub fn status_line() -> String {
    STATUS.with(|t| t.clone())
}

pub fn check_now() {
    set_status("Checking for updates...");
    if CTX.get().is_none() {
        let Some(dir) = install_dir() else {
            set_status("Update check unavailable (no install dir).");
            return;
        };
        let channel = std::env::var("MELEE_UPDATE_CHANNEL").ok().filter(|c| c == "test").unwrap_or_else(|| "stable".into());
        let args: Vec<String> = std::env::args().collect();
        let _ = CTX.set(Ctx { dir, args, channel });
        let _ = std::thread::Builder::new().name("updater".into()).spawn(worker);
    }
    let (m, cv) = &WAKE;
    if let Ok(mut g) = m.lock() {
        *g = true;
        cv.notify_all();
    }
}

struct Ctx {
    dir: PathBuf,
    args: Vec<String>,
    channel: String,
}

fn log(m: &str) {
    eprintln!("updater: {m}");
}

// ---- strings (owner-approved Dec 11) ----
pub fn s_ready(v: Version) -> String {
    format!("Update {v} ready")
}
pub fn s_required(v: Version) -> String {
    format!("Update {v} required")
}
pub const S_KEYS: &str = "X: Update now   Y: Later";
pub const S_KEYS_REQUIRED: &str = "X: Update now";
pub const S_SITE: &str = "melee.rs/download";
pub fn s_rolled_back(v: &str) -> String {
    format!("Update {v} did not start")
}
pub const S_ROLLED_BACK_2: &str = "Back on the previous version";

/// Why this run does not check (None: it does). Pure over its inputs.
pub fn off_reason(args: &[String], env: &dyn Fn(&str) -> Option<String>, sandboxed: bool, setting_on: bool) -> Option<&'static str> {
    let on = |k: &str| env(k).is_some_and(|v| !v.is_empty() && !v.starts_with('0'));
    if args.first().map(String::as_str) != Some("play") {
        return Some("not a play run");
    }
    if sandboxed {
        return Some("YouGame copy (YouGame updates it)");
    }
    if !setting_on {
        return Some("Check for updates is off");
    }
    if on("MELEE_UPDATE_TEST") && !cfg!(feature = "real-net") {
        return None;
    }
    // an agent's or a test's run (data_home.rs agent_run's markers)
    let input_none = env("MELEE_INPUT").is_some_and(|v| matches!(v.bytes().next(), Some(b'n' | b'N')));
    let marker = ["MELEE_WINDOW_HIDDEN", "MELEE_WINDOW_UNFOCUSED", "MELEE_LAUNCHER_TEST", "MELEE_POSE_RIG", "MELEE_TURBO", "MELEE_UPDATE_TEST"].iter().any(|k| on(k))
        || ["MELEE_PAD_SCRIPT", "MELEE_SLIPPI_MM_URL", "MELEE_AGENT_SLIPPI_DIRECT"].iter().any(|k| env(k).is_some());
    if input_none || marker || args.iter().any(|a| a == "--headless" || a == "--max-frames") {
        return Some("agent or test run");
    }
    None
}

fn install_dir() -> Option<PathBuf> {
    if !cfg!(feature = "real-net") {
        if let Some(d) = std::env::var_os("MELEE_UPDATE_TEST_INSTALL_DIR").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(d));
        }
    }
    std::env::current_exe().ok()?.parent().map(PathBuf::from)
}

/// At the start of a play run, before the window: recover an interrupted swap, apply a staged update (then the
/// caller exits and the watcher starts the new version), and start the background check. Returns true when the
/// process must exit now (an update was applied).
pub fn start(args: &[String]) -> bool {
    let env = |k: &str| std::env::var(k).ok();
    let setting = crate::cfg::flag("check_updates", true);
    if let Some(why) = off_reason(args, &env, melee_platform::yougame::sandboxed(), setting) {
        log(&format!("off ({why})"));
        return false;
    }
    let Some(dir) = install_dir() else { return false };
    let channel = std::env::var("MELEE_UPDATE_CHANNEL").ok().filter(|c| c == "test").unwrap_or_else(|| "stable".into());
    let running = manifest::current();
    apply::recover(&dir);
    if let Ok(v) = std::env::var("MELEE_UPDATE_ROLLED_BACK") {
        if let Some(v) = Version::parse(&v) {
            notice::set(Some(Notice { line1: s_rolled_back(&v.to_string()), line2: S_ROLLED_BACK_2.into(), can_update: false, can_later: true }));
        }
    }
    // a test hook: this exact version fails at start (the rollback check). Never in a player build.
    if !cfg!(feature = "real-net") && std::env::var("MELEE_UPDATE_TEST_BREAK").ok().as_deref() == Some(running.to_string().as_str()) {
        log(&format!("test: {running} fails at start"));
        std::process::exit(3);
    }
    // staged earlier and the player picked Later: apply now, before anything opens
    if let Some(v) = apply::staged_version(&dir) {
        let st = apply::State::load(&dir);
        if v > running && st.bad != Some(v) && std::env::var_os("MELEE_UPDATE_WATCHED").is_none() {
            match apply::swap(&dir, running).and_then(|_| apply::spawn_watcher(&dir, args)) {
                Ok(()) => {
                    log(&format!("applied staged {v} at start; restarting"));
                    return true;
                }
                Err(e) => log(&format!("staged {v} not applied: {e}")),
            }
        } else if v <= running || st.bad == Some(v) {
            let _ = std::fs::remove_dir_all(apply::staged_dir(&dir));
        }
    }
    let _ = CTX.set(Ctx { dir: dir.clone(), args: args.to_vec(), channel });
    let _ = std::thread::Builder::new().name("updater".into()).spawn(worker);
    false
}

/// Every game tick (cheap: atomics only). `in_match`: a match is running; `on_menu`: the main menu scene. Returns
/// true when the game must quit for an update.
pub fn tick(in_match: bool, on_menu: bool) -> bool {
    IN_MATCH.store(in_match, Ordering::Relaxed);
    let Some(c) = CTX.get() else { return false };
    if on_menu && !BOOTED.swap(true, Ordering::Relaxed) {
        apply::boot_ok(&c.dir, manifest::current());
    }
    match notice::take_pick() {
        notice::PICK_NOW => {
            log("Update now");
            match apply::swap(&c.dir, manifest::current()).and_then(|_| apply::spawn_watcher(&c.dir, &c.args)) {
                Ok(()) => return true,
                Err(e) => {
                    log(&format!("update not applied: {e}"));
                    notice::set(None);
                }
            }
        }
        notice::PICK_LATER => {
            log("Later: applied at the next start");
            notice::set(None);
        }
        _ => {}
    }
    false
}

fn wait_out_of_match() {
    while IN_MATCH.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn worker() {
    let Some(c) = CTX.get() else { return };
    let url = std::env::var("MELEE_UPDATE_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| {
        if c.channel == "test" { DEFAULT_URL.replace("/stable/", "/test/") } else { DEFAULT_URL.into() }
    });
    // a little after start, so the first frames have the machine
    let (m, cv) = &WAKE;
    if let Ok(g) = m.lock() {
        let _ = cv.wait_timeout_while(g, Duration::from_secs(3), |w| !*w);
    }
    loop {
        if let Ok(mut g) = m.lock() {
            *g = false;
        }
        wait_out_of_match();
        set_status("Checking for updates...");
        match check_once(c, &url) {
            Ok(m) => {
                log(&m);
                set_status(m);
            }
            Err(e) => {
                let msg = format!("Check failed: {e}");
                log(&msg);
                set_status(msg);
            }
        }
        // our mods, as soon as the game has a mods folder
        let (next, mut due) = (Instant::now() + INTERVAL, true);
        while let Some(left) = next.checked_duration_since(Instant::now()) {
            if let Some((dir, iso)) = crate::stage_looks::run_mods().filter(|_| due) {
                due = false;
                match mods::check(&dir, iso.as_deref(), &c.channel) {
                    Ok(did) if did.is_empty() => {}
                    Ok(did) => STATUS.with(|t| *t = format!("{t}. {did}")),
                    Err(e) => log(&format!("our mods: {e}")),
                }
            }
            let Ok(g) = m.lock() else { return };
            if cv.wait_timeout_while(g, if due { SOON.min(left) } else { left }, |w| !*w).is_ok_and(|(g, _)| *g) {
                break;
            }
        }
    }
}

/// One check: fetch + verify the manifest, then download and stage a newer version. Returns what happened.
fn check_once(c: &Ctx, url: &str) -> Result<String, String> {
    let running = manifest::current();
    let body = fetch::get(url, &melee_core::inlimits::HttpCaps::new(manifest::MAX_ENVELOPE, 30), &mut |_, _| false)?;
    let m = manifest::verify(&body, &keys::trusted(), &c.channel)?;
    let mut st = apply::State::load(&c.dir);
    let offer = manifest::decide(&m, running, st.seen(&c.channel), st.bad);
    if offer != Offer::Stale {
        st.see(&c.channel, m.seq);
        st.save(&c.dir);
    }
    let Offer::Update { required } = offer else {
        return Ok(format!("Up to date ({running})"));
    };
    let line1 = if required { s_required(m.version) } else { s_ready(m.version) };
    if !apply::writable(&c.dir) {
        notice::set(Some(Notice { line1, line2: S_SITE.into(), can_update: false, can_later: !required }));
        return Ok(format!("{} available; this folder is not writable", m.version));
    }
    if apply::staged_version(&c.dir) != Some(m.version) {
        let a = m.archive.as_ref().ok_or("no build for this platform")?;
        wait_out_of_match();
        let caps = melee_core::inlimits::HttpCaps::new(a.size as usize, 1800);
        let data = fetch::get(&a.url, &caps, &mut |_, _| IN_MATCH.load(Ordering::Relaxed))?;
        if data.len() as u64 != a.size {
            return Err(format!("size {} != {}", data.len(), a.size));
        }
        if archive::sha256_hex(&data) != a.sha256 {
            return Err("archive sha256 differs from the signed manifest".into());
        }
        let files = if a.file.ends_with(".zip") { archive::read_zip(&data)? } else { archive::read_targz(&data)? };
        drop(data);
        archive::stage(files, &apply::staged_dir(&c.dir))?;
        apply::mark_staged(&c.dir, m.version);
        if apply::staged_version(&c.dir) != Some(m.version) {
            return Err("staged files did not check out".into());
        }
    }
    let keys_line = if required { S_KEYS_REQUIRED } else { S_KEYS };
    notice::set(Some(Notice { line1, line2: keys_line.into(), can_update: true, can_later: !required }));
    Ok(format!("{} staged{}", m.version, if required { " (required)" } else { "" }))
}

/// `melee update-check`: one check now, printed (agent tests; players never see a command line).
pub fn check_cmd(args: &[String]) -> std::process::ExitCode {
    let dir = install_dir().unwrap_or_default();
    let channel = std::env::var("MELEE_UPDATE_CHANNEL").ok().filter(|c| c == "test").unwrap_or_else(|| "stable".into());
    let url = args.iter().position(|a| a == "--url").and_then(|i| args.get(i + 1)).cloned().or_else(|| std::env::var("MELEE_UPDATE_URL").ok()).unwrap_or_else(|| DEFAULT_URL.into());
    let c = Ctx { dir, args: Vec::new(), channel };
    match check_once(&c, &url) {
        Ok(m) => {
            println!("update-check: {m}");
            if let Some(n) = notice::current() {
                println!("update-check: notice '{}' / '{}'", n.line1, n.line2);
            }
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            println!("update-check: refused: {e}");
            std::process::ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn who_checks() {
        let none = |_: &str| None;
        let play = vec!["play".to_string()];
        assert_eq!(off_reason(&play, &none, false, true), None);
        assert!(off_reason(&play, &none, true, true).unwrap().contains("YouGame"));
        assert!(off_reason(&play, &none, false, false).is_some());
        assert!(off_reason(&["golden".into()], &none, false, true).is_some());
        let agent = |k: &str| (k == "MELEE_INPUT").then(|| "n".to_string());
        assert_eq!(off_reason(&play, &agent, false, true), Some("agent or test run"));
        let test = |k: &str| match k { "MELEE_INPUT" => Some("n".into()), "MELEE_UPDATE_TEST" => Some("1".into()), _ => None };
        assert_eq!(off_reason(&play, &test, false, true).is_none(), !cfg!(feature = "real-net"));
    }
}
