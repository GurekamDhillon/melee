//! `--slippi-menus on|off` (Hero's switch, Melee Unlocked `port/app/main.cpp` / `source_host.h`): serve Slippi's
//! patched menu files over the disc so the main menu has Slippi's Online rows. Default ON for play runs (owner,
//! Dec 9): `--slippi-menus off` or `MELEE_SLIPPI_MENUS=off` opts out. A headless run (golden, gate, checks) and every
//! other command keep the disc's own menus unless they ask for the layer by name. Off, or any failure, boots the disc's own menus exactly as before:
//! the layer is all or nothing.
//!
//! The files come from `melee_data::sysfiles` (fetched Slippi files, hash-checked, plus the player's disc). Forced
//! off for replays, like Hero's `--replay`.

use std::sync::{Arc, OnceLock};

use melee_data::sysfiles::SysFiles;

static LAYER: OnceLock<Option<Arc<SysFiles>>> = OnceLock::new();

/// This process is a player's `play` run (main, once the command line is final: a double-click's and the launcher's
/// included; not an agent or test run, `data_home::agent_run`).
/// The default-on applies to play runs only: tools and checks that boot an engine keep the disc's own menus.
static PLAY_RUN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Settle that, and whether the menus have our rows, from the command line that is played (main's, or a melee:// link's).
pub fn settle(args: &[String]) {
    let play = args.first().is_some_and(|a| a == "play") && !crate::data_home::agent_run(args, &|k| std::env::var(k).ok());
    PLAY_RUN.store(play, std::sync::atomic::Ordering::Relaxed);
    melee_modes::tu::menu_rows::PLAYER.store(ours(play, args), std::sync::atomic::Ordering::Relaxed);
}

/// The run has the layer: on by default in a play run ([`default_for`]), `--slippi-menus off` (or
/// `MELEE_SLIPPI_MENUS=off`) opts out, `--slippi-menus on` asks for it anywhere, and `--replay`, `--vanilla-only` and
/// `--online-test` force it off.
pub fn requested(args: &[String]) -> Result<bool, &'static str> {
    // the boot paths pass only part of the command line (the mods args): the process's own args count too
    let all: Vec<String> = args.iter().cloned().chain(std::env::args()).collect();
    let args = &all[..];
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let asked = get("--slippi-menus").or_else(|| std::env::var("MELEE_SLIPPI_MENUS").ok().filter(|v| !v.trim().is_empty()));
    // the default: on, except in a headless run (its hashes and goldens are of the disc's own menus)
    let v = asked.unwrap_or_else(|| default_for(PLAY_RUN.load(std::sync::atomic::Ordering::Relaxed), args).into());
    if !matches!(v.as_str(), "on" | "1" | "true") {
        return Ok(false);
    }
    match DISC_ONLY.into_iter().find(|f| args.iter().any(|a| a == f)) {
        Some(f) => Err(f),
        None => Ok(true),
    }
}

/// The runs with the disc's own menus, whatever else is asked for.
const DISC_ONLY: [&str; 3] = ["--replay", "--vanilla-only", "--online-test"];

/// Whether the menus of this run have our rows by default: a player's play run that is not a replay's, a check's or a
/// netplay session's.
fn ours(play: bool, args: &[String]) -> bool {
    play && !args.iter().any(|a| ["--headless", "--netplay", "--spectate"].into_iter().chain(DISC_ONLY).any(|f| a == f))
}

/// The layer when nothing asks either way: on for a windowed play run, off for a headless one (its hashes and goldens
/// are of the disc's own menus) and for every other command.
fn default_for(play: bool, args: &[String]) -> &'static str {
    if play && !args.iter().any(|a| a == "--headless") {
        "on"
    } else {
        "off"
    }
}

/// Whether the layer is loaded for this run (the online menu code checks this).
pub fn active() -> bool {
    LAYER.get().is_some_and(Option::is_some)
}

/// The layer answers for this file.
pub fn owns(name: &str) -> bool {
    LAYER.get().and_then(Option::as_ref).is_some_and(|s| s.get(name).is_some())
}

/// Build the layer once (first call wins) and return it. Logs one line per file; never logs a disc path.
pub fn load(args: &[String], iso: Option<&str>) -> Option<Arc<SysFiles>> {
    LAYER
        .get_or_init(|| {
            match requested(args) {
                Ok(false) => {
                    eprintln!("slippi menus: off");
                    return None;
                }
                Err(by) => {
                    eprintln!("slippi menus: off ({by})");
                    return None;
                }
                Ok(true) => {}
            }
            let Some(iso) = iso else {
                eprintln!("slippi menus: off (no disc)");
                return None;
            };
            let mut gcm = match melee_engine::gcm::Gcm::open(iso) {
                Ok(g) => g,
                Err(_) => {
                    eprintln!("slippi menus: off (cannot open the disc)");
                    return None;
                }
            };
            let cache = melee_data::sysfiles::default_cache_dir();
            let mut disc = |n: &str| gcm.read_vanilla(n).map_err(|_| format!("{n}: not on the disc"));
            let mut fetch = |u: &str| crate::nucleus::http::get_slippi_sys(u, &melee_core::inlimits::HTTP_SLIPPI_SYS);
            match SysFiles::build(&cache, &mut disc, &mut fetch) {
                Ok(s) => {
                    for (n, size, h) in &s.built {
                        eprintln!("slippi menus: /{} {size} {h:08x}", n.to_ascii_lowercase());
                    }
                    eprintln!("slippi menus: on ({} files)", s.len());
                    melee_modes::tu::slippi_online::ENABLED.store(true, std::sync::atomic::Ordering::Relaxed);
                    Some(Arc::new(s))
                }
                Err(e) => {
                    eprintln!("slippi menus: off ({e})");
                    None
                }
            }
        })
        .clone()
}

/// Put the layer over `under` (the mods overlay): Slippi's copy answers first, as in Hero's build (a pack's own copy
/// of a menu file is replaced by Slippi's).
pub fn wrap(s: Arc<SysFiles>, under: Option<melee_engine::gcm::Overlay>) -> melee_engine::gcm::Overlay {
    Box::new(move |p: &str| s.get(p).map(<[u8]>::to_vec).or_else(|| under.as_ref().and_then(|u| u(p))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn default_is_on_in_play_runs() {
        assert_eq!(default_for(true, &a(&["play"])), "on", "on by default (owner, Dec 9)");
        assert_eq!(default_for(true, &a(&["play", "--headless"])), "off", "a headless run keeps the disc's menus");
        assert_eq!(default_for(false, &a(&["golden"])), "off", "other commands too");
    }

    #[test]
    fn whose_menus_have_our_rows() {
        assert!(ours(true, &a(&["play", "--iso", "x"])));
        assert!(!ours(false, &a(&["play"])), "an agent's or a test's run, another command");
        for f in ["--headless", "--replay", "--vanilla-only", "--online-test", "--netplay", "--spectate"] {
            assert!(!ours(true, &a(&["play", f, "x"])), "{f}");
        }
    }

    #[test]
    fn explicit_and_forced_off() {
        if std::env::var_os("MELEE_SLIPPI_MENUS").is_some() || std::env::args().any(|a| a == "--slippi-menus") {
            return;
        }
        assert_eq!(requested(&a(&["play", "--slippi-menus", "off"])), Ok(false));
        assert_eq!(requested(&a(&["play", "--slippi-menus", "on"])), Ok(true));
        assert_eq!(requested(&a(&["play", "--headless", "--slippi-menus", "on"])), Ok(true));
        assert_eq!(requested(&a(&["play", "--slippi-menus", "on", "--replay", "x.slp"])), Err("--replay"));
        assert_eq!(requested(&a(&["play", "--slippi-menus", "on", "--vanilla-only"])), Err("--vanilla-only"));
        assert_eq!(requested(&a(&["play", "--slippi-menus", "on", "--online-test"])), Err("--online-test"));
    }

    #[test]
    fn wrap_prefers_slippi_then_mods() {
        let mut s = SysFiles::default();
        s.insert("MnMaAll.usd", vec![7]);
        let under: melee_engine::gcm::Overlay = Box::new(|p: &str| (p == "/PlFx.dat").then(|| vec![9]));
        let o = wrap(Arc::new(s), Some(under));
        assert_eq!(o("/MnMaAll.usd"), Some(vec![7]));
        assert_eq!(o("/PlFx.dat"), Some(vec![9]));
        assert_eq!(o("/MnMaAll.dat"), None);
    }
}
