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
//! The check runs where the online menu picks a mode (browser.rs, which a ladder / bracket set's connect reaches too:
//! ladder_ranked.rs `set_direct_code` + `repick(MODE_DIRECT)`) and again where a real matchmaking join is made
//! (slippi_np `pair_with`), so a path that skips the menu is refused as well.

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
    agent_run_in(&env)
}

/// `agent_run` over `env` (pure).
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

    fn envs(kv: &[(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> + '_ {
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
        assert!(agent_run_in(&envs(&[("MELEE_PAD_SCRIPT", "p.txt")])));
        assert!(agent_run_in(&envs(&[("MELEE_WINDOW_HIDDEN", "1")])));
        // a relaunched match / menu process: no pad script, the variable inherited (even a bad one)
        assert!(agent_run_in(&envs(&[(ENV, "ABC#123")])));
        assert!(agent_run_in(&envs(&[(ENV, "nonsense")])));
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
