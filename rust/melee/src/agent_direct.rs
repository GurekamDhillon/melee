//! The one opt-in for an agent-piloted run (pad script / hidden window) to use the real Slippi login
//! (`YOUGAME_SLIPPI_USER_JSON`): Slippi **Direct only, to one named opponent code** (owner, Dec 7: the laptop agent
//! pilots his alt account in a bracket test against him on the staging site).
//!
//! `MELEE_AGENT_SLIPPI_DIRECT=<CODE#123>` turns it on, and only when ALL hold:
//! * the build has the `real-net` feature;
//! * the value is a valid connect code (`ladder_client::code_ok`);
//! * `MELEE_SLIPPI_MM_URL` is not set (a mock run stays a mock run).
//!
//! Then the grant is used for a Direct connect whose opponent code equals that code (case-insensitive) and for
//! nothing else: Unranked / Ranked / any other mode and any other Direct code are refused (logged, back to the menu).
//! Without the variable nothing changes: an agent run never uses the grant (browser.rs `slippi_online_pick`).
//! The check runs where the online menu picks a mode (browser.rs `slippi_online_pick` through [`grant_use`], which a
//! ladder / bracket set's connect reaches too: ladder_ranked.rs `set_direct_code` + `repick(MODE_DIRECT)`), again at
//! every search of the online select (slippi_css_host `run_one`: Start again, a relaunched process's inherited
//! search) and at the launcher's Direct (launcher_compat `lobby_direct_args`). The `slippi-netplay` /
//! `play --slippi-mm-real` CLI is not gated (owner-run real-net test scripts use it; unchanged).

/// The variable naming the one opponent an agent run may reach over real Slippi Direct.
pub const ENV: &str = "MELEE_AGENT_SLIPPI_DIRECT";

/// What an agent run may do with the real Slippi login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Optin {
    /// No opt-in (unset): the default, the grant is never used.
    Off,
    /// Set, but not in force (the reason: not real-net, a bad code, a mock named).
    Inactive(&'static str),
    /// In force: Direct to this code (upper-cased) only.
    Active(String),
}

/// The opt-in from `env` (pure; `real_net` = the build's `real-net` feature).
pub fn optin(env: &dyn Fn(&str) -> Option<String>, real_net: bool) -> Optin {
    let Some(v) = env(ENV).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) else { return Optin::Off };
    if !real_net {
        return Optin::Inactive("this build has no real-net");
    }
    if !crate::ladder_client::code_ok(&v) {
        return Optin::Inactive("not a connect code (TAG#123)");
    }
    if env("MELEE_SLIPPI_MM_URL").is_some_and(|u| !u.is_empty()) {
        return Optin::Inactive("MELEE_SLIPPI_MM_URL is set (a mock run)");
    }
    Optin::Active(v.to_ascii_uppercase())
}

/// May an agent run use the real login for `mode` (online menu mode) against `opp` (the Direct code)? `Ok` with the
/// opt-in's code, else the refusal to log (pure).
pub fn allow(o: &Optin, mode: i32, opp: Option<&str>) -> Result<String, String> {
    let Optin::Active(code) = o else {
        return Err("an agent run never uses the real Slippi login (no MELEE_AGENT_SLIPPI_DIRECT in force)".into());
    };
    if mode != melee_modes::tu::slippi_online::MODE_DIRECT {
        return Err(format!("agent real Slippi: {} refused (Direct to {code} only)", melee_modes::tu::slippi_online::mode_name(mode)));
    }
    match opp.map(|c| c.trim().to_ascii_uppercase()) {
        Some(c) if c == *code => Ok(code.clone()),
        Some(c) => Err(format!("agent real Slippi: Direct to {c} refused (Direct to {code} only)")),
        None => Err(format!("agent real Slippi: Direct with no opponent code refused (Direct to {code} only)")),
    }
}

/// The online menu's use of the granted login (`YOUGAME_SLIPPI_USER_JSON`) for a pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantUse {
    /// Use it (a player's run, or the opt-in's one Direct code: `Some(code)` then, to log).
    Use(Option<String>),
    /// Not used (no grant, or an agent run without the opt-in in force): the menu goes on as before.
    No,
    /// Refused: log it, back to the menu.
    Refuse(String),
}

/// The online menu's decision (pure): `agent` as browser.rs counts it, `has_grant` = the login is named.
pub fn grant_use(agent: bool, has_grant: bool, o: &Optin, mode: i32, opp: Option<&str>) -> GrantUse {
    if !has_grant {
        return GrantUse::No;
    }
    if !agent {
        return GrantUse::Use(None);
    }
    if !matches!(o, Optin::Active(_)) {
        return GrantUse::No;
    }
    match allow(o, mode, opp) {
        Ok(c) => GrantUse::Use(Some(c)),
        Err(e) => GrantUse::Refuse(e),
    }
}

/// The online-menu mode of a search's `--slippi-mm-mode` (missing: Direct, as slippi_np reads it; anything not
/// Direct or Unranked counts as a queue, Ranked).
pub fn mm_mode(v: Option<&str>) -> i32 {
    use melee_modes::tu::slippi_online as so;
    match v {
        None | Some("direct") => so::MODE_DIRECT,
        Some("unranked") => so::MODE_UNRANKED,
        Some(_) => so::MODE_RANKED,
    }
}

/// This process's environment, as `optin` reads it.
fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

/// This process's opt-in.
pub fn current() -> Optin {
    optin(&env, cfg!(feature = "real-net"))
}

/// An agent or scripted run, as the online menu counts it: a pad script, a hidden window, or this opt-in's variable
/// set at all (a relaunched match or menu process drops the pad script but inherits the variable, so it stays an agent
/// run held to the one code; the mock URL is checked by the menu and `optin`).
pub fn agent_run() -> bool {
    // var_os, as the menu's check always was: an empty or non-Unicode pad script path still counts
    std::env::var_os("MELEE_PAD_SCRIPT").is_some() || env("MELEE_WINDOW_HIDDEN").is_some_and(|v| v == "1") || std::env::var_os(ENV).is_some()
}

/// `agent_run` over `env` (pure; `env` answering `Some("")` for a variable set empty).
pub fn agent_run_in(env: &dyn Fn(&str) -> Option<String>) -> bool {
    env("MELEE_PAD_SCRIPT").is_some() || env("MELEE_WINDOW_HIDDEN").is_some_and(|v| v == "1") || env(ENV).is_some()
}

/// At process start: one line when the opt-in is in force (or set but not in force) in an agent run.
pub fn log_startup() {
    if !agent_run() {
        return;
    }
    match current() {
        Optin::Off => {}
        Optin::Active(c) => eprintln!("melee: agent real Slippi: Direct to {c} only"),
        Optin::Inactive(why) => eprintln!("melee: agent real Slippi: {ENV} ignored: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_modes::tu::slippi_online::{MODE_DIRECT, MODE_UNRANKED};

    fn envs<'a>(kv: &'a [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k: &str| kv.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn no_env_is_off_and_refuses_everything() {
        let o = optin(&envs(&[]), true);
        assert_eq!(o, Optin::Off);
        assert!(allow(&o, MODE_DIRECT, Some("ABC#123")).is_err());
        assert!(allow(&o, MODE_UNRANKED, None).is_err());
        assert_eq!(optin(&envs(&[(ENV, "")]), true), Optin::Off);
    }

    #[test]
    fn bad_codes_are_inactive() {
        for bad in ["ABC", "ABC#", "#123", "ABCDE#1", "AB C#1", "ABC#12a", "-x#1", "ABC#123;rm"] {
            let o = optin(&envs(&[(ENV, bad)]), true);
            assert!(matches!(o, Optin::Inactive(_)), "{bad}: {o:?}");
            assert!(allow(&o, MODE_DIRECT, Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn mock_url_set_is_inactive() {
        let o = optin(&envs(&[(ENV, "ABC#123"), ("MELEE_SLIPPI_MM_URL", "ws://127.0.0.1:1/v1/queue")]), true);
        assert!(matches!(o, Optin::Inactive(_)));
        assert!(allow(&o, MODE_DIRECT, Some("ABC#123")).is_err());
    }

    #[test]
    fn without_real_net_is_inactive() {
        let o = optin(&envs(&[(ENV, "ABC#123")]), false);
        assert!(matches!(o, Optin::Inactive(_)));
        assert!(allow(&o, MODE_DIRECT, Some("ABC#123")).is_err());
    }

    #[test]
    fn matching_direct_code_only() {
        let o = optin(&envs(&[(ENV, " abc#123 ")]), true);
        assert_eq!(o, Optin::Active("ABC#123".into()));
        assert_eq!(allow(&o, MODE_DIRECT, Some("ABC#123")), Ok("ABC#123".into()));
        assert_eq!(allow(&o, MODE_DIRECT, Some("abc#123")), Ok("ABC#123".into()));
        assert!(allow(&o, MODE_DIRECT, Some("ABC#124")).is_err());
        assert!(allow(&o, MODE_DIRECT, Some("XYZ#123")).is_err());
        assert!(allow(&o, MODE_DIRECT, Some("")).is_err());
        assert!(allow(&o, MODE_DIRECT, None).is_err());
    }

    #[test]
    fn the_variable_alone_marks_an_agent_run() {
        assert!(!agent_run_in(&envs(&[])));
        assert!(!agent_run_in(&envs(&[("MELEE_WINDOW_HIDDEN", "0")])));
        // a pad script set empty still counts (the menu's old var_os check)
        assert!(agent_run_in(&envs(&[("MELEE_PAD_SCRIPT", "")])));
        assert!(agent_run_in(&envs(&[("MELEE_PAD_SCRIPT", "p.txt")])));
        assert!(agent_run_in(&envs(&[("MELEE_WINDOW_HIDDEN", "1")])));
        // a relaunched match / menu process: no pad script, the variable inherited (even a bad one)
        assert!(agent_run_in(&envs(&[(ENV, "ABC#123")])));
        assert!(agent_run_in(&envs(&[(ENV, "nonsense")])));
    }

    #[test]
    fn the_menu_decision() {
        let active = Optin::Active("ABC#123".into());
        // a player's run: as before, whatever the opt-in
        assert_eq!(grant_use(false, true, &Optin::Off, MODE_UNRANKED, None), GrantUse::Use(None));
        assert_eq!(grant_use(false, true, &active, MODE_UNRANKED, None), GrantUse::Use(None));
        // no grant: nothing to use
        assert_eq!(grant_use(true, false, &active, MODE_DIRECT, Some("ABC#123")), GrantUse::No);
        // an agent run without the opt-in in force: as before, the grant unused
        assert_eq!(grant_use(true, true, &Optin::Off, MODE_DIRECT, Some("ABC#123")), GrantUse::No);
        assert_eq!(grant_use(true, true, &Optin::Inactive("x"), MODE_DIRECT, Some("ABC#123")), GrantUse::No);
        // in force: the one Direct code, everything else refused
        assert_eq!(grant_use(true, true, &active, MODE_DIRECT, Some("abc#123")), GrantUse::Use(Some("ABC#123".into())));
        assert!(matches!(grant_use(true, true, &active, MODE_DIRECT, Some("XYZ#1")), GrantUse::Refuse(_)));
        assert!(matches!(grant_use(true, true, &active, MODE_DIRECT, None), GrantUse::Refuse(_)));
        assert!(matches!(grant_use(true, true, &active, MODE_UNRANKED, Some("ABC#123")), GrantUse::Refuse(_)));
    }

    #[test]
    fn search_modes_map_queues_to_refusals() {
        let o = Optin::Active("ABC#123".into());
        assert_eq!(mm_mode(None), MODE_DIRECT);
        assert_eq!(mm_mode(Some("direct")), MODE_DIRECT);
        assert_eq!(mm_mode(Some("unranked")), MODE_UNRANKED);
        assert_eq!(mm_mode(Some("ranked")), melee_modes::tu::slippi_online::MODE_RANKED);
        assert!(allow(&o, mm_mode(Some("unranked")), Some("ABC#123")).is_err());
        assert!(allow(&o, mm_mode(Some("teams")), Some("ABC#123")).is_err());
        assert!(allow(&o, mm_mode(Some("direct")), None).is_err());
        assert!(allow(&o, mm_mode(Some("direct")), Some("ABC#124")).is_err());
        assert!(allow(&o, mm_mode(None), Some("ABC#123")).is_ok());
    }

    #[test]
    fn queues_are_refused() {
        let o = optin(&envs(&[(ENV, "ABC#123")]), true);
        for mode in [MODE_UNRANKED, melee_modes::tu::slippi_online::MODE_RANKED, -1, 99] {
            let e = allow(&o, mode, Some("ABC#123")).unwrap_err();
            assert!(e.contains("refused"), "{mode}: {e}");
        }
    }
}
