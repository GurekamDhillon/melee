//! Clean-footage playback options (owner request Dec 11; the masks are melee_engine/src/present_mask.rs):
//!
//! * `--hide-names` / `MELEE_HIDE_NAMES=1` (settings.cfg `hide_names=1`): no player identity. The overhead plates
//!   (P1..P4 / CPU pointers, name tags, Slippi online's display names) and, in a spectated match, our own window
//!   layers (set-flow plates, the ladder ticker, the mods' layer with chat) are not drawn.
//! * `--hide-hud` / `MELEE_HIDE_HUD=1` (`hide_hud=1`): no HUD at all (percent, stock icons, timer and countdown,
//!   GO! / GAME! banners, magnifier bubbles, coin / prize / hazard HUD, the performance HUD and online notices), plus
//!   everything hide-names hides.
//!
//! They apply to playback only: `melee clip`, `melee play --replay FILE.slp`, a `.mrpl` replay and `--spectate`
//! (never a match being played). Presentation only: the simulation, its hashes and the replay check are the same with
//! them on or off.

/// The options from the command line, then the environment / settings.cfg.
pub fn from_args(args: &[String]) -> (bool, bool) {
    let has = |k: &str| args.iter().any(|a| a == k);
    let hud = has("--hide-hud") || crate::cfg::flag("hide_hud", false);
    let names = hud || has("--hide-names") || crate::cfg::flag("hide_names", false);
    (names, hud)
}

/// Turn them on for this playback (`what` names it in the log).
pub fn apply(args: &[String], what: &str) {
    let (names, hud) = from_args(args);
    melee_engine::present_mask::set(names, hud);
    if names || hud {
        eprintln!("melee: {what}: {} (presentation only)", if hud { "HUD and player names hidden" } else { "player names hidden" });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hud_implies_names() {
        let a = |v: &[&str]| super::from_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        if std::env::var_os("MELEE_HIDE_HUD").is_some() || std::env::var_os("MELEE_HIDE_NAMES").is_some() {
            return; // the environment decides then
        }
        assert_eq!(a(&["--hide-hud"]), (true, true));
        assert_eq!(a(&["--hide-names"]).0, true);
    }
}
