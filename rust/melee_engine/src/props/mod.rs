//! Toy Box Props construction system: consolidated `FighterProfile`s, calibrated 27-fighter sockets,
//! universal prop catalog, recipe persistence, and live render-only drawing in matches and Toy Box.

pub mod assembly;
pub mod disc_mesh;
pub mod glb_import;
mod measure;
pub mod model;
pub mod profile;
pub mod registry;
pub mod render;
pub mod save;
pub mod snap;

use crate::arena::SysStatic;
use model::{PropInstance, MAX_PROPS_PER_FIGHTER};
use profile::FIGHTER_COUNT;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

/// Fast-path gate: when no fighter has any props equipped, the match draw hook does one relaxed load and returns.
pub(crate) static PROPS_ENABLED: AtomicBool = AtomicBool::new(false);

/// Live render-only toggle: when false, remote opponents' props are hidden during online matches
/// while the local player's own props remain visible.
static OPPONENT_PROPS_VISIBLE: AtomicBool = AtomicBool::new(true);

/// Local Toy Box prop loadouts indexed by internal `FighterKind` (`0..27`), on the system heap (rollback-safe).
static TOY_BOX_PROPS: SysStatic<Vec<Vec<PropInstance>>> = SysStatic::new(Vec::new);

/// Per-port match/replay override loadouts (outside rollback state, mirroring `own_fx`).
struct MatchPort {
    fk: usize,
    props: Vec<PropInstance>,
    remote: bool,
    recipe: String,
}
struct MatchProps {
    ports: [Option<MatchPort>; 4],
}
static MATCH_PROPS: SysStatic<Option<MatchProps>> = SysStatic::new(|| None);

pub fn set_opponent_props_visible(visible: bool) {
    OPPONENT_PROPS_VISIBLE.store(visible, Ordering::Relaxed);
}

pub fn opponent_props_visible() -> bool {
    OPPONENT_PROPS_VISIBLE.load(Ordering::Relaxed)
}

fn refresh_enabled() {
    let any_local = TOY_BOX_PROPS.with(|v| v.iter().any(|p| !p.is_empty()));
    let any_match = MATCH_PROPS.with(|m| m.as_ref().is_some_and(|mp| mp.ports.iter().any(|p| p.as_ref().is_some_and(|e| !e.props.is_empty()))));
    PROPS_ENABLED.store(any_local || any_match, Ordering::Relaxed);
}

/// Set one fighter's local Toy Box prop loadout (by internal `fk`, `0..27`).
pub fn set_toy_box_props(fk: usize, mut props: Vec<PropInstance>) {
    if fk >= FIGHTER_COUNT {
        return;
    }
    props.truncate(MAX_PROPS_PER_FIGHTER);
    let clamped: Vec<PropInstance> = props.into_iter().map(PropInstance::clamped).collect();
    TOY_BOX_PROPS.with(|tbl| {
        if tbl.len() < FIGHTER_COUNT {
            tbl.resize_with(FIGHTER_COUNT, Vec::new);
        }
        tbl[fk] = clamped;
    });
    refresh_enabled();
}

/// Replace all local Toy Box prop loadouts (typically on startup after reading `props.txt`).
pub fn load_toy_box_store(store: &BTreeMap<usize, Vec<PropInstance>>) {
    TOY_BOX_PROPS.with(|tbl| {
        if tbl.len() < FIGHTER_COUNT {
            tbl.resize_with(FIGHTER_COUNT, Vec::new);
        }
        for slot in tbl.iter_mut() {
            slot.clear();
        }
        for (&fk, props) in store {
            if fk < FIGHTER_COUNT {
                tbl[fk] = props.iter().take(MAX_PROPS_PER_FIGHTER).cloned().map(PropInstance::clamped).collect();
            }
        }
    });
    refresh_enabled();
}

fn sanitize_online_recipe(recipe: &str) -> Option<(Vec<PropInstance>, String)> {
    let decoded = save::decode_recipe(recipe)?;
    let cleaned: Vec<PropInstance> = decoded
        .into_iter()
        .filter(|p| registry::by_id(&p.prop).is_some())
        .take(MAX_PROPS_PER_FIGHTER)
        .map(PropInstance::clamp_online)
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    let normalized = save::encode_recipe(&cleaned);
    Some((cleaned, normalized))
}

/// Encode the local player's saved Toy Box props for external character `ck` as an online-clamped
/// `PROP1;...` recipe string for netplay exchange (`SkinsMsg.props`).
pub fn saved_props_recipe(ck: u8) -> Option<String> {
    let &fk = profile::CK_TO_FK.get(ck as usize)?;
    TOY_BOX_PROPS.with(|tbl| {
        let props = tbl.get(fk)?;
        if props.is_empty() {
            return None;
        }
        let online: Vec<PropInstance> = props
            .iter()
            .filter(|p| registry::by_id(&p.prop).is_some())
            .take(MAX_PROPS_PER_FIGHTER)
            .cloned()
            .map(PropInstance::clamp_online)
            .collect();
        (!online.is_empty()).then(|| save::encode_recipe(&online))
    })
}

/// Install match-specific per-port prop loadouts directly (e.g. local tests).
pub fn begin_match(ports: [Option<(usize, Vec<PropInstance>)>; 4]) {
    let mapped = ports.map(|entry| {
        entry.and_then(|(fk, props)| {
            let clamped: Vec<PropInstance> = props.into_iter().take(MAX_PROPS_PER_FIGHTER).map(PropInstance::clamped).collect();
            let recipe = save::encode_recipe(&clamped);
            (!clamped.is_empty() && fk < FIGHTER_COUNT).then_some(MatchPort { fk, props: clamped, remote: false, recipe })
        })
    });
    MATCH_PROPS.with(|m| *m = Some(MatchProps { ports: mapped }));
    refresh_enabled();
}

/// Freeze per-port online/replay prop recipes at match launch (`(external_ck, recipe, is_remote)`).
/// Remote ports are strictly validated against known built-in prop IDs and clamped with `clamp_online()`,
/// and respond immediately to [`set_opponent_props_visible`]. When `local` is `Some((port, ck))` and its
/// wire slot is `None` (e.g. against a legacy Slippi peer), local Toy Box props still show on that port.
pub fn begin_match_recipes(ports: [Option<(u8, &str, bool)>; 4], local: Option<(u8, u8)>) {
    let mut built: [Option<MatchPort>; 4] = [None, None, None, None];
    for (i, entry) in ports.into_iter().enumerate() {
        if let Some((ck, recipe, remote)) = entry {
            if let (Some(&fk), Some((props, normalized))) = (profile::CK_TO_FK.get(ck as usize), sanitize_online_recipe(recipe)) {
                built[i] = Some(MatchPort { fk, props, remote, recipe: normalized });
            }
        }
    }
    if let Some((lp, lck)) = local {
        let li = lp as usize;
        if li < 4 && built[li].is_none() {
            if let Some(recipe) = saved_props_recipe(lck) {
                if let (Some(&fk), Some((props, normalized))) = (profile::CK_TO_FK.get(lck as usize), sanitize_online_recipe(&recipe)) {
                    built[li] = Some(MatchPort { fk, props, remote: false, recipe: normalized });
                }
            }
        }
    }
    MATCH_PROPS.with(|m| *m = Some(MatchProps { ports: built }));
    refresh_enabled();
}

pub fn clear_match() {
    MATCH_PROPS.with(|m| *m = None);
    refresh_enabled();
}

/// Return the normalized `PROP1;...` recipe recorded for `(port, external_ck)` in the active match (or local port 0).
pub fn recorded_props_recipe(port: u8, ck: u8) -> Option<String> {
    let &fk = profile::CK_TO_FK.get(ck as usize)?;
    let from_match = MATCH_PROPS.with(|m| {
        m.as_ref().map(|mp| {
            mp.ports
                .get(port as usize)
                .and_then(|entry| entry.as_ref())
                .filter(|e| e.fk == fk)
                .map(|e| e.recipe.clone())
        })
    });
    match from_match {
        Some(res) => res,
        None => (port == 0).then(|| saved_props_recipe(ck)).flatten(),
    }
}

/// Fetch a clone of the active props to render for `(port, fk)` in a live match.
pub(crate) fn active_props_for_fighter(port: u8, fk: usize) -> Option<Vec<PropInstance>> {
    if fk >= FIGHTER_COUNT {
        return None;
    }
    let show_opponents = OPPONENT_PROPS_VISIBLE.load(Ordering::Relaxed);
    let from_match = MATCH_PROPS.with(|m| {
        m.as_ref().map(|mp| {
            mp.ports
                .get(port as usize)
                .and_then(|entry| entry.as_ref())
                .filter(|e| e.fk == fk && (!e.remote || show_opponents))
                .map(|e| e.props.clone())
        })
    });
    if let Some(res) = from_match {
        return res;
    }
    // Offline/local default: Port 1 (player_idx == 0) wears the local Toy Box props.
    if port != 0 {
        return None;
    }
    TOY_BOX_PROPS.with(|tbl| {
        let props = tbl.get(fk)?;
        (!props.is_empty()).then(|| props.clone())
    })
}

/// Install the render-only prop draw hook into `melee_fighter::tu::ftdrawcommon`.
pub fn install() {
    unsafe {
        melee_fighter::tu::ftdrawcommon::PROP_DRAW = Some(render::draw_in_match);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{SocketId, ONLINE_MAX_POS, ONLINE_MAX_SCALE};

    #[test]
    fn match_recipes_sanitize_remote_and_respect_opponent_toggle() {
        let mut giant = PropInstance::new(1, "crown", SocketId::Head);
        giant.position = [19.0, 2.0, 0.0];
        giant.scale = [5.0, 5.0, 5.0];
        let bogus = PropInstance::new(2, "unknown_hacked_prop", SocketId::Head);
        let p2_wire = save::encode_recipe(&[giant, bogus]);
        let p1_wire = save::encode_recipe(&[PropInstance::new(1, "sunglasses", SocketId::Face)]);

        // ck 20 = Falco (fk 22), ck 6 = Kirby (fk 4)
        let falco_fk = profile::CK_TO_FK[20];
        let kirby_fk = profile::CK_TO_FK[6];
        set_opponent_props_visible(true);
        begin_match_recipes([Some((20, &p1_wire, false)), Some((6, &p2_wire, true)), None, None], Some((0, 20)));

        let p1 = active_props_for_fighter(0, falco_fk).unwrap();
        assert_eq!(p1.len(), 1);
        assert_eq!(p1[0].prop, "sunglasses");

        let p2 = active_props_for_fighter(1, kirby_fk).unwrap();
        assert_eq!(p2.len(), 1, "unknown prop must be stripped");
        assert!((p2[0].position[0] - ONLINE_MAX_POS).abs() < 1e-4);
        assert!((p2[0].scale[0] - ONLINE_MAX_SCALE).abs() < 1e-4);

        // Hide opponent props live: P2 disappears immediately, P1 stays visible!
        set_opponent_props_visible(false);
        assert!(active_props_for_fighter(0, falco_fk).is_some());
        assert!(active_props_for_fighter(1, kirby_fk).is_none());

        // Restore toggle & clean up match state.
        set_opponent_props_visible(true);
        assert!(active_props_for_fighter(1, kirby_fk).is_some());
        clear_match();
    }
}
