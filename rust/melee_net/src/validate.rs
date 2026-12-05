//! Range checks for match settings that come from outside this process: a Slippi peer's selections, our netplay
//! host's rules, the options a replay file or a spectate stream carries. Each check answers Err with a short reason;
//! the caller refuses the match (or the file) and logs it. Pure functions: `melee hardening-check` and the unit tests
//! below run the same cases.

use crate::slippi::Selections;

/// The stages of Slippi's online modes (external ids): Fountain of Dreams, Pokemon Stadium, Yoshi's Story, Dreamland,
/// Battlefield, Final Destination.
pub const SLIPPI_LEGAL_STAGES: [u16; 6] = [0x02, 0x03, 0x08, 0x1C, 0x1F, 0x20];

/// The last VS fighter's external id (Ganondorf); 0..=25 is the character select's roster.
pub const MAX_VS_CKIND: u8 = 25;

/// Costumes per VS fighter on the retail disc, by external id (the character select's colour count).
const COSTUMES: [u8; 26] = [6, 5, 4, 4, 6, 4, 5, 4, 5, 5, 4, 4, 5, 4, 4, 5, 5, 6, 5, 5, 4, 5, 5, 5, 4, 5];

/// The retail costume count of VS fighter `ck` (external id), None for anything else.
pub fn costume_count(ck: i32) -> Option<u8> {
    usize::try_from(ck).ok().and_then(|i| COSTUMES.get(i)).copied()
}

/// Teams: red, blue, green.
pub const MAX_TEAM: u8 = 2;

/// One player's MATCH_SELECTIONS from the online select: a VS fighter, one of its costumes, a port of a 1v1 or
/// doubles match, a team, and (when it picks one) a stage of the online set.
pub fn validate_selections(s: &Selections) -> Result<(), String> {
    if s.character_id > MAX_VS_CKIND {
        return Err(format!("fighter {} is not a VS fighter", s.character_id));
    }
    let n = costume_count(s.character_id as i32).unwrap_or(0);
    if s.character_color >= n {
        return Err(format!("colour {} of fighter {} (it has {n})", s.character_color, s.character_id));
    }
    if s.player_idx > 3 {
        return Err(format!("port {}", s.player_idx));
    }
    if s.team_id > MAX_TEAM {
        return Err(format!("team {}", s.team_id));
    }
    if s.is_stage_selected && !SLIPPI_LEGAL_STAGES.contains(&s.stage_id) {
        return Err(format!("stage {:#x} is not an online stage", s.stage_id));
    }
    Ok(())
}

/// Both players of a Slippi match (port order), as the scene is built from them.
pub fn validate_pair(sel: &[Selections; 2]) -> Result<(), String> {
    for (i, s) in sel.iter().enumerate() {
        validate_selections(s).map_err(|e| format!("player {}: {e}", i + 1))?;
    }
    Ok(())
}

/// Stock count of a match (the rules menu's range).
pub const STOCKS: core::ops::RangeInclusive<i32> = 1..=99;
/// A match timer in seconds: up to the rules menu's 99 minutes.
pub const TIME_SECS: core::ops::RangeInclusive<i32> = 1..=99 * 60;
/// Item frequency names (`--items`, `_` for spaces), the play menu's order.
pub const ITEM_NAMES: [&str; 6] = ["OFF", "VERY LOW", "LOW", "MEDIUM", "HIGH", "VERY HIGH"];
/// CPU level 1..=9.
pub const CPU_LEVELS: core::ops::RangeInclusive<i32> = 1..=9;

pub fn item_name_ok(v: &str) -> bool {
    let v = v.replace('_', " ");
    ITEM_NAMES.iter().any(|n| n.eq_ignore_ascii_case(&v))
}

/// A host's rules as the agreed scene carries them. `fighter_ok` is the scene's own fighter rule (retail VS fighters
/// plus whatever content both peers mounted).
pub fn check_rules(stocks: Option<i32>, time_secs: Option<i32>, items: Option<&str>, cpus: &[(i32, i32)], fighter_ok: &dyn Fn(i32) -> bool) -> Result<(), String> {
    if let Some(s) = stocks.filter(|s| !STOCKS.contains(s)) {
        return Err(format!("stocks {s}"));
    }
    if let Some(t) = time_secs.filter(|t| !TIME_SECS.contains(t)) {
        return Err(format!("time {t} s"));
    }
    if let Some(i) = items.filter(|i| !item_name_ok(i)) {
        return Err(format!("items {i}"));
    }
    if cpus.len() > 2 {
        return Err(format!("{} CPU seats (at most 2)", cpus.len()));
    }
    for &(ck, level) in cpus {
        if !fighter_ok(ck) || !CPU_LEVELS.contains(&level) {
            return Err(format!("CPU seat ck {ck} level {level}"));
        }
    }
    Ok(())
}

/// `--match NAME,NAME[,..][,STAGE]` as a replay may carry it: short, names and numbers only (the play command then
/// looks each part up in its roster and stage tables).
pub fn match_spec_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 128 && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b',' | b'/' | b'.' | b'_' | b'-'))
}

/// The options a replay file or a spectate stream may set for its playback: the ones a recording writes that change
/// the match (`play_net::replay_args`), each with a checked value. Everything else (paths, addresses, mods, output
/// files, other switches) is dropped. Returns (kept, dropped).
pub fn replay_args_allowed(args: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut keep, mut drop) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let v = args.get(i + 1).map(String::as_str);
        let ok_value = match a {
            "--skip-intro" | "--teams" => {
                keep.push(a.to_string());
                i += 1;
                continue;
            }
            "--stocks" => v.and_then(|v| v.parse::<i32>().ok()).is_some_and(|n| STOCKS.contains(&n)),
            "--time-secs" => v.and_then(|v| v.parse::<i32>().ok()).is_some_and(|n| TIME_SECS.contains(&n)),
            "--items" => v.is_some_and(item_name_ok),
            "--match" => v.is_some_and(match_spec_ok),
            // anything else, with its value (the next word when it is not an option itself)
            _ => {
                match v.filter(|v| !v.starts_with("--")) {
                    Some(v) => {
                        drop.push(format!("{a} {v}"));
                        i += 2;
                    }
                    None => {
                        drop.push(a.to_string());
                        i += 1;
                    }
                }
                continue;
            }
        };
        if ok_value {
            keep.push(a.to_string());
            keep.push(v.unwrap().to_string());
        } else {
            drop.push(format!("{a} {}", v.unwrap_or("")));
        }
        i += 2;
    }
    (keep, drop)
}

/// The cases the unit tests and `melee hardening-check` run. Err names the first case that failed.
pub fn self_check() -> Result<usize, String> {
    let mut n = 0;
    let mut t = |ok: bool, what: &str| -> Result<(), String> {
        n += 1;
        if ok { Ok(()) } else { Err(what.to_string()) }
    };
    let good = Selections { character_id: 2, character_color: 3, is_character_selected: true, player_idx: 1, stage_id: 0x20, is_stage_selected: true, rng_offset: 7, team_id: 0, alt_stage_mode: 0 };
    t(validate_selections(&good).is_ok(), "a legal selection is accepted")?;
    t(validate_selections(&Selections { character_id: 25, character_color: 4, ..good }).is_ok(), "Ganondorf's last colour")?;
    t(validate_selections(&Selections { is_stage_selected: false, stage_id: 0xFFFF, ..good }).is_ok(), "an unpicked stage is ignored")?;
    for bad in [
        Selections { character_id: 26, character_color: 0, ..good },
        Selections { character_id: 200, character_color: 0, ..good },
        Selections { character_id: 255, character_color: 0, ..good },
        Selections { character_color: 4, ..good },
        Selections { character_id: 0, character_color: 6, ..good },
        Selections { character_color: 255, ..good },
        Selections { player_idx: 4, ..good },
        Selections { team_id: 3, ..good },
        Selections { stage_id: 0x21, ..good },
        Selections { stage_id: 0x1E, ..good },
        Selections { stage_id: 0xFFFF, ..good },
    ] {
        t(validate_selections(&bad).is_err(), &format!("refused: {bad:?}"))?;
    }
    t(validate_pair(&[good, Selections { character_id: 99, ..good }]).is_err(), "a bad second player refuses the pair")?;
    let vs = |ck: i32| (0..=25).contains(&ck);
    t(check_rules(Some(4), Some(480), Some("off"), &[(9, 9)], &vs).is_ok(), "legal host rules")?;
    t(check_rules(Some(0), None, None, &[], &vs).is_err(), "0 stocks")?;
    t(check_rules(Some(100), None, None, &[], &vs).is_err(), "100 stocks")?;
    t(check_rules(None, Some(i32::MAX), None, &[], &vs).is_err(), "huge timer")?;
    t(check_rules(None, Some(0), None, &[], &vs).is_err(), "0 s timer")?;
    t(check_rules(None, None, Some("lots"), &[], &vs).is_err(), "unknown items")?;
    t(check_rules(None, None, Some("very_high"), &[], &vs).is_ok(), "items with _")?;
    t(check_rules(None, None, None, &[(200, 9)], &vs).is_err(), "CPU ck 200")?;
    t(check_rules(None, None, None, &[(30, 9)], &vs).is_err(), "CPU ck 30")?;
    t(check_rules(None, None, None, &[(5, 0)], &vs).is_err(), "CPU level 0")?;
    t(check_rules(None, None, None, &[(5, 9), (5, 9), (5, 9)], &vs).is_err(), "3 CPU seats")?;
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let (k, d) = replay_args_allowed(&s(&[
        "--skip-intro", "--stocks", "4", "--time-secs", "480", "--items", "VERY_LOW", "--match", "falcon,fox/cpu9,32", "--teams",
        "--audio-wav", "C:/x.wav", "--mods", "\\\\host\\share", "--iso", "x.iso", "--slippi-mm", "wss://example", "--relay-url", "x",
        "--spectate-bind", "0.0.0.0:1", "--record", "y.mrpl", "--shot-dir", "z", "--slp", "w.slp", "--stocks", "1000", "--match", "a;b=c",
    ]));
    t(k == s(&["--skip-intro", "--stocks", "4", "--time-secs", "480", "--items", "VERY_LOW", "--match", "falcon,fox/cpu9,32", "--teams"]), &format!("kept {k:?}"))?;
    t(d.len() == 11, &format!("dropped {d:?}"))?;
    t(!k.iter().any(|a| a.contains(':') || a.contains('\\') || a.contains(';')), "no path, address or scene text kept")?;
    let mut st = melee_core::slippi_online::SyncedState { seconds: u32::MAX, ..Default::default() };
    st.fighters[0] = melee_core::slippi_online::SyncedFighter { stocks: 255, percent: u16::MAX };
    let c = st.clamped();
    t(c.seconds <= 8 * 60 && c.fighters[0].stocks <= 4 && c.fighters[0].percent <= 999, "synced state clamps")?;
    let ok = melee_core::slippi_online::SyncedState { seconds: 301, ..Default::default() };
    t(ok.clamped() == ok, "a legal synced state is unchanged")?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    #[test]
    fn hardening_cases() {
        let n = super::self_check().unwrap();
        assert!(n > 20);
    }
}
