//! One data home for every build (Dec 9 live test: each build had its own card, settings and login next to its exe).
//!
//! A play run (and the launcher's Settings window) keeps the memory card, settings.cfg and the ladder account in the
//! per-user config dir, `%APPDATA%\melee-rs` on Windows (`$XDG_CONFIG_HOME/melee-rs` or `~/.config/melee-rs` on Linux,
//! `~/Library/Application Support/melee-rs` on macOS), and signs in to Slippi with the Slippi Launcher's `user.json`
//! (as a double-click always did). Each default applies only where its variable is not set already, so launchers,
//! YouGame (`YOUGAME_DATA`) and tests that set them keep their own.
//!
//! Not applied (the files stay next to the exe, as before):
//! - a portable install: `portable.txt` next to the exe, or `MELEE_PORTABLE=1`;
//! - the YouGame sandbox (its data folder is the app's);
//! - agent and test runs (`MELEE_INPUT=n`, a hidden window, a pad script, `--headless`): never the owner's card,
//!   settings or Slippi login.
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

/// The Slippi Launcher's login file (`user.json`; only its existence is checked here, never its contents).
pub fn slippi_login() -> Option<PathBuf> {
    config_base().map(|d| d.join("Slippi Launcher").join("netplay").join("User").join("Slippi").join("user.json"))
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
    let login = slippi_login().filter(|p| p.is_file());
    let mut set = Vec::new();
    for (k, v) in defaults(&home, login.as_deref()) {
        if std::env::var_os(k).is_some_and(|x| !x.is_empty()) {
            continue;
        }
        std::env::set_var(k, v);
        set.push(k);
    }
    // the folder is the player's own config dir: logged as such, never the full path (it carries the user name)
    eprintln!("data home: the per-user melee-rs folder ({}){}", if set.is_empty() { "nothing to set: all given".to_string() } else { set.join(", ") }, if login.is_none() { "; no Slippi Launcher login found" } else { "" });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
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
}
