//! One data home for every build (Dec 9 live test: each build had its own card, settings and login next to its exe).
//!
//! A play run (and the launcher's Settings window) keeps the memory card, settings.cfg and the ladder account in the
//! per-user config dir, `%APPDATA%\melee-rs` on Windows (`$XDG_CONFIG_HOME/melee-rs` or `~/.config/melee-rs` on Linux,
//! `~/Library/Application Support/melee-rs` on macOS), and signs in to Slippi with the Slippi Launcher's `user.json`
//! (as a double-click always did), found where the Launcher keeps it on each OS ([`login_candidates`]; A29).
//! Each default applies only where its variable is not set already, so launchers,
//! YouGame (`YOUGAME_DATA`) and tests that set them keep their own.
//!
//! Not applied (the files stay next to the exe, as before):
//! - a portable install: `portable.txt` next to the exe, or `MELEE_PORTABLE=1`;
//! - the YouGame sandbox (its data folder is the app's);
//! - agent and test runs (`MELEE_INPUT=n`, a hidden window, a pad script, `--headless`): never the owner's card,
//!   settings or Slippi login; and a player's settings.cfg beside the exe and mods folder are read, never changed
//!   ([`may_save_settings`], [`settle_mods`]).
//!
//! Nothing is moved or copied: an existing card or settings file next to an exe stays where it is.
use std::path::{Path, PathBuf};

/// The file next to the exe that keeps a build portable.
pub const PORTABLE_FILE: &str = "portable.txt";

/// The per-user config dir: `%APPDATA%` (Windows), `$XDG_CONFIG_HOME` or `~/.config` (Linux), `~/Library/Application
/// Support` (macOS).
pub fn config_base() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    #[cfg(windows)]
    let base = var("APPDATA");
    #[cfg(target_os = "macos")]
    let base = var("HOME").map(|h| h.join("Library/Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")));
    base
}

/// The per-user config dir's `melee-rs` folder (no folder is made here).
pub fn dir() -> Option<PathBuf> {
    config_base().map(|d| d.join("melee-rs"))
}

/// Which OS's Slippi Launcher layout [`login_candidates`] lists (a parameter, so every layout is tested on any host).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

/// This build's OS.
pub const HOST_OS: Os = if cfg!(windows) {
    Os::Windows
} else if cfg!(target_os = "macos") {
    Os::Mac
} else {
    Os::Linux
};

/// The largest login or Launcher `Settings` file read.
const MAX_FILE_BYTES: u64 = 1 << 20;

/// Where the Slippi Launcher's Dolphin builds keep the login (`user.json`), in the order tried (pure over `env` and
/// `settings`, the reader of a Launcher `Settings` file; nothing is checked here). After Hero's `slippi::account::resolve`
/// (Windows: `netplay`, `netplay-beta`, `playback` under `%APPDATA%` / `%LOCALAPPDATA%\Slippi Launcher`, then the builds
/// the Launcher's `Settings` names; not its deep folder search) and the Launcher's own `userFolder` on Linux (`~/.config/SlippiOnline`, the
/// netplay Dolphin's user dir) and macOS (`~/Library/Application Support/com.project-slippi.dolphin/netplay/User`).
pub fn login_candidates(os: Os, env: &dyn Fn(&str) -> Option<String>, settings: &dyn Fn(&Path) -> Option<String>) -> Vec<PathBuf> {
    let var = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let user_json = |d: PathBuf| d.join("Slippi").join("user.json");
    let build = |d: PathBuf| user_json(d.join("User"));
    let mut roots = Vec::new(); // the Launcher's own folders (its `Settings` file and default builds)
    let mut v = Vec::new();
    match os {
        Os::Windows => {
            roots.extend(["APPDATA", "LOCALAPPDATA"].iter().filter_map(|k| var(k)).map(|d| d.join("Slippi Launcher")));
        }
        Os::Mac => {
            if let Some(h) = var("HOME") {
                let support = h.join("Library").join("Application Support");
                v.push(build(support.join("com.project-slippi.dolphin").join("netplay")));
                v.push(build(support.join("com.project-slippi.dolphin").join("playback")));
                roots.push(support.join("Slippi Launcher"));
            }
        }
        Os::Linux => {
            // XDG_CONFIG_HOME (absolute only, as the XDG spec says) for the Dolphins, ~/.config as the Launcher names
            let home_config = var("HOME").map(|h| h.join(".config"));
            let xdg = var("XDG_CONFIG_HOME").filter(|p| p.is_absolute());
            let mut configs: Vec<PathBuf> = xdg.into_iter().chain(home_config).collect();
            configs.dedup();
            for c in &configs {
                v.push(user_json(c.join("SlippiOnline")));
            }
            for c in &configs {
                v.push(user_json(c.join("SlippiPlayback")));
            }
            roots.extend(configs.iter().map(|c| c.join("Slippi Launcher")));
        }
    }
    for r in &roots {
        for b in ["netplay", "netplay-beta", "playback"] {
            v.push(build(r.join(b)));
        }
    }
    for r in &roots {
        if let Some(t) = settings(&r.join("Settings")) {
            v.extend(settings_builds(&t).into_iter().map(build));
        }
    }
    let mut seen = std::collections::HashSet::new();
    v.retain(|p| seen.insert(p.clone()));
    v
}

/// The Dolphin build folders a Launcher `Settings` file names (`netplayDolphinPath`, `playbackDolphinPath`, under
/// `settings` or at the top level in older files): a moved build can be anywhere.
fn settings_builds(text: &str) -> Vec<PathBuf> {
    let Some(j) = melee_net::slippi_mm::Json::parse(text) else { return Vec::new() };
    let s = j.get("settings").filter(|s| matches!(s, melee_net::slippi_mm::Json::Obj(_))).unwrap_or(&j);
    ["netplayDolphinPath", "playbackDolphinPath"].iter().filter_map(|k| s.get(k).and_then(|v| v.str()).map(str::trim).filter(|v| !v.is_empty()).map(PathBuf::from)).collect()
}

/// Is this `user.json` text a finished sign-in (`uid`, `playKey` and `connectCode` all nonempty strings, as Hero's
/// `account::read`)? Its values are never kept or printed.
pub fn signed_in(text: &str) -> bool {
    let Some(j) = melee_net::slippi_mm::Json::parse(text) else { return false };
    ["uid", "playKey", "connectCode"].iter().all(|k| j.get(k).and_then(|v| v.str()).is_some_and(|v| !v.is_empty()))
}

/// A login file that is there and [`signed_in`].
pub fn login_ok(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE_BYTES) && std::fs::read_to_string(p).is_ok_and(|t| signed_in(&t))
}

/// The first candidate `ok` accepts (a stale or unfinished file is passed over for a good one further down).
pub fn find_login(candidates: &[PathBuf], ok: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    candidates.iter().find(|p| ok(p)).cloned()
}

/// The Slippi Launcher's login on this machine, if any (A29: found by the game itself, as Hero's and Slippi Dolphin).
pub fn slippi_login() -> Option<PathBuf> {
    let env = |k: &str| std::env::var(k).ok();
    let settings = |p: &Path| std::fs::metadata(p).ok().filter(|m| m.len() <= MAX_FILE_BYTES).and_then(|_| std::fs::read_to_string(p).ok());
    find_login(&login_candidates(HOST_OS, &env, &settings), &login_ok)
}

/// A portable install (`portable.txt` next to the exe, or `MELEE_PORTABLE=1`): it keeps away from per-user files.
pub fn portable(exe_dir: Option<&Path>, env: &dyn Fn(&str) -> Option<String>) -> bool {
    exe_dir.is_some_and(|d| d.join(PORTABLE_FILE).is_file()) || env("MELEE_PORTABLE").is_some_and(|v| !v.is_empty() && !v.starts_with('0'))
}

/// This process's discovered login ([`discovered_login`] over its environment; none in a portable install).
pub fn player_login(args: &[String]) -> Option<PathBuf> {
    let env = |k: &str| std::env::var(k).ok();
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    if portable(exe_dir.as_deref(), &env) {
        return None;
    }
    discovered_login(args, &env, &slippi_login)
}

/// The discovered login a run may use (pure over its inputs; `find`: [`slippi_login`]). `YOUGAME_SLIPPI_USER_JSON`
/// already set (the YouGame grant, a launcher, the player) wins: nothing is discovered. An agent or test run
/// ([`agent_run`], `MELEE_AGENT_SLIPPI_DIRECT` included: that opt-in uses only a login named in the variable) never
/// gets one.
pub fn discovered_login(args: &[String], env: &dyn Fn(&str) -> Option<String>, find: &dyn Fn() -> Option<PathBuf>) -> Option<PathBuf> {
    if env("YOUGAME_SLIPPI_USER_JSON").is_some_and(|v| !v.is_empty()) || agent_run(args, env) {
        return None;
    }
    find()
}

/// Why the shared home is not used for this run (None: it is). Pure over its inputs (tested).
pub fn skip_reason(args: &[String], env: &dyn Fn(&str) -> Option<String>, portable_file: bool, sandboxed: bool) -> Option<&'static str> {
    let on = |k: &str| env(k).is_some_and(|v| !v.is_empty() && !v.starts_with('0'));
    if portable_file || on("MELEE_PORTABLE") {
        return Some("portable");
    }
    if sandboxed {
        return Some("YouGame");
    }
    if agent_run(args, env) {
        return Some("agent or test run");
    }
    None
}

/// An agent's or a test's run (gdws: `MELEE_INPUT=n`, a hidden window; a pad script; `--headless`): no player is at
/// it, so it never gets the player's files or the play defaults.
pub fn agent_run(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> bool {
    let on = |k: &str| env(k).is_some_and(|v| !v.is_empty() && !v.starts_with('0'));
    let input_none = env("MELEE_INPUT").is_some_and(|v| matches!(v.bytes().next(), Some(b'n' | b'N')));
    // the markers the other agent checks use too (agent_direct, live_out, warm_pass; agy rv53 #2): any of them set
    // (a pad script even empty, a relaunched child of a scripted run), or a run with a frame limit
    let marker = ["MELEE_WINDOW_HIDDEN", "MELEE_WINDOW_UNFOCUSED", "MELEE_LAUNCHER_TEST", "MELEE_POSE_RIG", "MELEE_TURBO"].iter().any(|k| on(k))
        || ["MELEE_PAD_SCRIPT", "MELEE_SLIPPI_MM_URL", "MELEE_AGENT_SLIPPI_DIRECT"].iter().any(|k| env(k).is_some());
    input_none || marker || args.iter().any(|a| a == "--headless" || a == "--max-frames")
}

/// Whether a run may change its mods folder. A player's game may (`game`: tools, checks and what runs unattended are none), and
/// any run its own: one it was given, by `--mods` or `MELEE_MODS_DIR`.
fn may_change_mods(args: &[String], env: &dyn Fn(&str) -> Option<String>, game: bool) -> bool {
    args.iter().any(|a| a == "--mods") || env("MELEE_MODS_DIR").is_some_and(|v| !v.is_empty()) || game && !agent_run(args, env)
}

/// The player's mods folder in a run that may not change it.
static READ_ONLY: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

/// Settle that for this run and its mods folder. The first call counts: a start comes before anything mounts.
pub fn settle_mods(mods: &Path, args: &[String], game: bool) {
    READ_ONLY.get_or_init(|| (!may_change_mods(args, &|k| std::env::var(k).ok(), game)).then(|| mods.to_path_buf()));
}

/// For the log.
pub const READS_ONLY: &str = "this run only reads the mods folder (MELEE_MODS_DIR gives it one of its own)";

pub fn may_write(p: &Path) -> bool {
    !matches!(READ_ONLY.get(), Some(Some(d)) if p.starts_with(d))
}

/// Whether this run may save settings: a player's may, any other one only into a file it was given.
pub fn may_save_settings() -> bool {
    let env = |k: &str| std::env::var(k).ok();
    cfg!(test) || env("MELEE_SETTINGS_CFG").is_some_and(|v| !v.is_empty()) || !agent_run(&std::env::args().skip(1).collect::<Vec<_>>(), &env)
}

/// The defaults for a run under `home` (`login`: the Slippi Launcher's user.json when it exists), as (name, value).
pub fn defaults(home: &Path, login: Option<&Path>) -> Vec<(&'static str, String)> {
    let mut v = vec![
        ("MELEE_CARD_PATH", home.join("card").display().to_string()),
        ("MELEE_SETTINGS_CFG", home.join("settings.cfg").display().to_string()),
        ("MELEE_LADDER_ACCOUNT", home.join("ladder-account.json").display().to_string()),
    ];
    if let Some(l) = login {
        v.push(("YOUGAME_SLIPPI_USER_JSON", l.display().to_string()));
    }
    v
}

/// Apply the shared home for this run (`args`: the command line after the exe). Logs one line either way.
pub fn apply(args: &[String]) {
    // the play runs and the launcher's Settings window; tools and checks keep their files where they were
    let cmd = args.first().map(String::as_str);
    if !matches!(cmd, Some("play") | Some(crate::launcher_compat::SETTINGS_WINDOW)) {
        return;
    }
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let portable_file = exe_dir.as_ref().is_some_and(|d| d.join(PORTABLE_FILE).is_file());
    let env = |k: &str| std::env::var(k).ok();
    if let Some(why) = skip_reason(args, &env, portable_file, melee_platform::yougame::sandboxed()) {
        eprintln!("data home: next to the exe ({why})");
        return;
    }
    let Some(home) = dir() else {
        eprintln!("data home: next to the exe (no per-user config dir)");
        return;
    };
    if let Err(e) = std::fs::create_dir_all(&home) {
        eprintln!("data home: next to the exe (the per-user folder could not be made: {e})");
        return;
    }
    let login = discovered_login(args, &env, &slippi_login);
    // only whether it was found: never its path (the user name) or anything in it
    let note = match (&login, env("YOUGAME_SLIPPI_USER_JSON").is_some_and(|v| !v.is_empty())) {
        (Some(_), _) => "; found the Slippi Launcher's login",
        (None, true) => "", // named already (the YouGame grant, a launcher): that one is used
        (None, false) => "; no Slippi Launcher login found",
    };
    let mut set = Vec::new();
    for (k, v) in defaults(&home, login.as_deref()) {
        if !std::env::var_os(k).is_some_and(|x| !x.is_empty()) {
            std::env::set_var(k, &v);
        }
        // now, or before the log was open (dblclick.rs)
        if std::env::var(k).is_ok_and(|x| x == v) {
            set.push(k);
        }
    }
    // the folder is the player's own config dir: logged as such, never the full path (it carries the user name)
    eprintln!("data home: the per-user melee-rs folder ({}){}", if set.is_empty() { "nothing to set: all given".to_string() } else { set.join(", ") }, note);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn who_may_change_the_mods_folder() {
        let none = |_: &str| None::<String>;
        let given = |k: &str| (k == "MELEE_MODS_DIR").then(|| "x".to_string());
        let empty = |k: &str| (k == "MELEE_MODS_DIR").then(String::new);
        let script = |k: &str| (k == "MELEE_PAD_SCRIPT").then(|| "p.txt".to_string());
        for (args, env, game, may) in [
            (&["play"][..], &none as &dyn Fn(&str) -> Option<String>, true, true),
            (&["play", "--headless"], &none, true, false),
            (&["play"], &script, true, false),
            (&["golden"], &none, false, false),
            (&["clip"], &none, false, false),
            (&["play", "--headless"], &empty, true, false),
            (&["play", "--headless"], &given, true, true),
            (&["golden", "--mods", "x"], &none, false, true),
        ] {
            assert_eq!(may_change_mods(&a(args), env, game), may, "{args:?}");
        }
    }

    #[test]
    fn who_gets_the_shared_home() {
        let none = |_: &str| None::<String>;
        assert_eq!(skip_reason(&a(&["play"]), &none, false, false), None, "a plain play run");
        assert_eq!(skip_reason(&a(&["play"]), &none, true, false), Some("portable"));
        let port = |k: &str| (k == "MELEE_PORTABLE").then(|| "1".to_string());
        assert_eq!(skip_reason(&a(&["play"]), &port, false, false), Some("portable"));
        let port0 = |k: &str| (k == "MELEE_PORTABLE").then(|| "0".to_string());
        assert_eq!(skip_reason(&a(&["play"]), &port0, false, false), None);
        assert_eq!(skip_reason(&a(&["play"]), &none, false, true), Some("YouGame"));
        // agent runs (gdws: MELEE_INPUT=n, hidden window), scripted and headless runs: never the owner's files
        for (k, v) in [("MELEE_INPUT", "n"), ("MELEE_WINDOW_HIDDEN", "1"), ("MELEE_PAD_SCRIPT", "x.lua"), ("MELEE_PAD_SCRIPT", ""), ("MELEE_WINDOW_UNFOCUSED", "1"), ("MELEE_AGENT_SLIPPI_DIRECT", "PEAC#1"), ("MELEE_SLIPPI_MM_URL", "http://127.0.0.1:1")] {
            let e = move |q: &str| (q == k).then(|| v.to_string());
            assert_eq!(skip_reason(&a(&["play"]), &e, false, false), Some("agent or test run"), "{k}");
        }
        assert_eq!(skip_reason(&a(&["play", "--headless"]), &none, false, false), Some("agent or test run"));
        assert_eq!(skip_reason(&a(&["play", "--max-frames", "300"]), &none, false, false), Some("agent or test run"));
    }

    #[test]
    fn defaults_live_in_the_home() {
        let h = Path::new("C:/u/AppData/Roaming/melee-rs");
        let d = defaults(h, None);
        let get = |k: &str| d.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone());
        assert_eq!(get("MELEE_CARD_PATH"), Some(h.join("card").display().to_string()));
        assert_eq!(get("MELEE_SETTINGS_CFG"), Some(h.join("settings.cfg").display().to_string()));
        assert_eq!(get("MELEE_LADDER_ACCOUNT"), Some(h.join("ladder-account.json").display().to_string()));
        assert_eq!(get("YOUGAME_SLIPPI_USER_JSON"), None, "no login file: nothing");
        let l = Path::new("C:/u/AppData/Roaming/Slippi Launcher/netplay/User/Slippi/user.json");
        assert!(defaults(h, Some(l)).iter().any(|(k, v)| *k == "YOUGAME_SLIPPI_USER_JSON" && v.ends_with("user.json")));
    }

    /// A fixture tree in a temp dir (never the real home): invented logins only.
    struct Fixture(PathBuf);
    impl Fixture {
        fn new(tag: &str) -> Fixture {
            let d = std::env::temp_dir().join(format!("melee-a29-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Fixture(d)
        }
        fn put(&self, rel: &str, text: &str) -> PathBuf {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            p
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    const FAKE: &str = r#"{"uid":"fake-uid","playKey":"fake-key","displayName":"Test","connectCode":"TEST#000","latestVersion":"3.4.0"}"#;

    fn vars(v: Vec<(&'static str, String)>) -> impl Fn(&str) -> Option<String> {
        move |k: &str| v.iter().find(|(n, _)| *n == k).map(|(_, x)| x.clone())
    }
    fn no_settings(_: &Path) -> Option<String> {
        None
    }

    #[test]
    fn a_portable_install_keeps_away() {
        let f = Fixture::new("portable");
        let none = |_: &str| None::<String>;
        assert!(!portable(Some(&f.0), &none));
        assert!(portable(None, &|k: &str| (k == "MELEE_PORTABLE").then(|| "1".to_string())));
        assert!(!portable(None, &|k: &str| (k == "MELEE_PORTABLE").then(|| "0".to_string())));
        f.put(PORTABLE_FILE, "");
        assert!(portable(Some(&f.0), &none));
    }

    #[test]
    fn a_login_needs_uid_play_key_and_code() {
        assert!(signed_in(FAKE));
        assert!(!signed_in("{}"));
        assert!(!signed_in("{broken"));
        assert!(!signed_in(r#"{"uid":"u","playKey":"k","connectCode":""}"#), "an account never finished");
        assert!(!signed_in(r#"{"uid":"u","connectCode":"A#1"}"#));
        assert!(!signed_in(r#"{"uid":1,"playKey":"k","connectCode":"A#1"}"#));
    }

    #[test]
    fn linux_finds_the_launchers_slippi_online_login() {
        let f = Fixture::new("linux");
        let home = f.0.join("home");
        let env = vars(vec![("HOME", home.display().to_string())]);
        let c = login_candidates(Os::Linux, &env, &no_settings);
        assert_eq!(c[0], home.join(".config/SlippiOnline/Slippi/user.json"), "the Launcher's netplay Dolphin first");
        assert!(c.contains(&home.join(".config/Slippi Launcher/netplay/User/Slippi/user.json")), "the older layout too");
        assert_eq!(find_login(&c, &login_ok), None, "nothing there yet");
        // a stale or half-made file is passed over for a good one further down
        f.put("home/.config/SlippiOnline/Slippi/user.json", "{broken");
        let good = f.put("home/.config/SlippiPlayback/Slippi/user.json", FAKE);
        assert_eq!(find_login(&c, &login_ok), Some(good));
        let best = f.put("home/.config/SlippiOnline/Slippi/user.json", FAKE);
        assert_eq!(find_login(&c, &login_ok), Some(best));
        // XDG_CONFIG_HOME first, then ~/.config (the Launcher itself always uses ~/.config)
        let xdg = f.0.join("xdg");
        let env = vars(vec![("HOME", home.display().to_string()), ("XDG_CONFIG_HOME", xdg.display().to_string())]);
        let c = login_candidates(Os::Linux, &env, &no_settings);
        assert_eq!(c[0], xdg.join("SlippiOnline/Slippi/user.json"));
        assert!(c.contains(&home.join(".config/SlippiOnline/Slippi/user.json")));
        // a relative XDG_CONFIG_HOME is ignored (XDG spec)
        let env = vars(vec![("HOME", home.display().to_string()), ("XDG_CONFIG_HOME", "rel".into())]);
        assert_eq!(login_candidates(Os::Linux, &env, &no_settings)[0], home.join(".config/SlippiOnline/Slippi/user.json"));
        // no home at all: nothing
        assert!(login_candidates(Os::Linux, &vars(vec![]), &no_settings).is_empty());
    }

    #[test]
    fn windows_and_mac_layouts() {
        let env = vars(vec![("APPDATA", "C:/u/Roaming".into()), ("LOCALAPPDATA", "C:/u/Local".into()), ("HOME", "/Users/u".into())]);
        let c = login_candidates(Os::Windows, &env, &no_settings);
        let r = Path::new("C:/u/Roaming/Slippi Launcher");
        assert_eq!(c[0], r.join("netplay").join("User").join("Slippi").join("user.json"));
        assert!(c.contains(&r.join("netplay-beta").join("User").join("Slippi").join("user.json")));
        assert!(c.contains(&r.join("playback").join("User").join("Slippi").join("user.json")));
        assert!(c.contains(&Path::new("C:/u/Local/Slippi Launcher").join("netplay").join("User").join("Slippi").join("user.json")));
        assert!(!c.iter().any(|p| p.starts_with("/Users")), "no HOME paths on Windows");
        // a netplay build the player moved: the Launcher's Settings names it
        let settings = |p: &Path| (p == r.join("Settings")).then(|| r#"{"settings":{"netplayDolphinPath":"D:/Slippi/netplay","playbackDolphinPath":""}}"#.to_string());
        let c = login_candidates(Os::Windows, &env, &settings);
        assert!(c.contains(&Path::new("D:/Slippi/netplay").join("User").join("Slippi").join("user.json")));
        // an older Settings file keeps the keys at the top level
        let flat = |p: &Path| (p == r.join("Settings")).then(|| r#"{"playbackDolphinPath":"E:/pb"}"#.to_string());
        assert!(login_candidates(Os::Windows, &env, &flat).contains(&Path::new("E:/pb").join("User").join("Slippi").join("user.json")));
        let c = login_candidates(Os::Mac, &env, &no_settings);
        assert_eq!(c[0], Path::new("/Users/u/Library/Application Support/com.project-slippi.dolphin/netplay/User/Slippi/user.json"));
        assert!(!c.iter().any(|p| p.starts_with("C:")), "no APPDATA paths on a Mac");
    }

    #[test]
    fn the_override_wins_and_agent_runs_never_discover() {
        let f = Fixture::new("guard");
        let found = f.put("SlippiOnline/Slippi/user.json", FAKE);
        let find = || Some(found.clone());
        let none = |_: &str| None::<String>;
        // a player's run: the Launcher's login
        assert_eq!(discovered_login(&a(&["play"]), &none, &find), Some(found.clone()));
        // YOUGAME_SLIPPI_USER_JSON set (the YouGame grant, a launcher, the player): it wins, nothing is discovered
        let grant = |k: &str| (k == "YOUGAME_SLIPPI_USER_JSON").then(|| "granted/user.json".to_string());
        assert_eq!(discovered_login(&a(&["play"]), &grant, &find), None);
        let empty = |k: &str| (k == "YOUGAME_SLIPPI_USER_JSON").then(String::new);
        assert_eq!(discovered_login(&a(&["play"]), &empty, &find), Some(found.clone()), "an empty override is none");
        // agent and scripted runs never get it, MELEE_AGENT_SLIPPI_DIRECT included (that opt-in uses only a login named
        // in YOUGAME_SLIPPI_USER_JSON, agent_direct.rs)
        for (k, v) in [("MELEE_INPUT", "n"), ("MELEE_WINDOW_HIDDEN", "1"), ("MELEE_PAD_SCRIPT", "x.lua"), ("MELEE_PAD_SCRIPT", ""), ("MELEE_SLIPPI_MM_URL", "http://127.0.0.1:1"), ("MELEE_AGENT_SLIPPI_DIRECT", "PEAC#1"), ("MELEE_LAUNCHER_TEST", "1")] {
            let e = move |q: &str| (q == k).then(|| v.to_string());
            assert_eq!(discovered_login(&a(&["play"]), &e, &find), None, "{k}");
        }
        assert_eq!(discovered_login(&a(&["play", "--headless"]), &none, &find), None);
        assert_eq!(discovered_login(&a(&[]), &|k: &str| (k == "MELEE_INPUT").then(|| "none".to_string()), &find), None, "a double-click under an agent");
    }
}
