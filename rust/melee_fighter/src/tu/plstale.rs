//! Native port of src/melee/pl/plstale.c: the global attack-instance counter and the per-player
//! staling move queue.
//!
//! `plStale_InitAttackInstance`, `plStale_ResetStaleMoveTableForPlayer`,
//! `plStale_IncrementAttackInstance` and the global `staleAttackInstance` already have a port in
//! `crate::stale` and are re-exported under the C names. The two `UpdateStaleMovesFrom*` take the
//! gobjs as the C does and forward to the shared queue push there.
#![allow(non_snake_case, non_upper_case_globals, static_mut_refs, clippy::missing_safety_doc, unused_unsafe)]

use crate::types::*;

pub use crate::stale::STALE_ATTACK_INSTANCE as staleAttackInstance;

/// `plStale_InitAttackInstance`
pub fn plStale_InitAttackInstance() {
    melee_core::ct!("plStale_InitAttackInstance");
    melee_core::referee_native!(plStale_InitAttackInstance, [], v, plStale_InitAttackInstance()); // referee: entry hook (gen_entry_hooks.py)
    crate::stale::init_attack_instance()
}
/// `plStale_ResetStaleMoveTableForPlayer`
pub fn plStale_ResetStaleMoveTableForPlayer(slot: i32) {
    melee_core::ct!("plStale_ResetStaleMoveTableForPlayer");
    melee_core::referee_native!(plStale_ResetStaleMoveTableForPlayer, [I(slot)], v, plStale_ResetStaleMoveTableForPlayer(slot)); // referee: entry hook (gen_entry_hooks.py)
    crate::stale::reset_stale_move_table(slot)
}
/// `plStale_IncrementAttackInstance`: the old counter; 0 is skipped on wrap.
pub fn plStale_IncrementAttackInstance() -> u16 {
    melee_core::ct!("plStale_IncrementAttackInstance");
    melee_core::referee_native!(plStale_IncrementAttackInstance, [], i, plStale_IncrementAttackInstance()); // referee: entry hook (gen_entry_hooks.py)
    crate::stale::increment_attack_instance()
}

type G = *mut HSD_GObj;

/// `plStale_UpdateStaleMovesFromFighter(gobj, gobj_2)`.
pub unsafe fn plStale_UpdateStaleMovesFromFighter(gobj: G, gobj_2: G) {
    melee_core::ct!("plStale_UpdateStaleMovesFromFighter");
    melee_core::referee_native!(plStale_UpdateStaleMovesFromFighter, [R(gobj, "HSD_GObj"), R(gobj_2, "HSD_GObj")], v, plStale_UpdateStaleMovesFromFighter(gobj, gobj_2)); // referee: entry hook (gen_entry_hooks.py)
    if gobj != gobj_2 {
        let ft = (*gobj).user_data as *mut Fighter;
        crate::stale::update_stale_moves_from_fighter(&*ft, false);
    }
}

/// `plStale_UpdateStaleMovesFromItem(gobj, gobj_2)`.
pub unsafe fn plStale_UpdateStaleMovesFromItem(gobj: G, gobj_2: G) {
    melee_core::ct!("plStale_UpdateStaleMovesFromItem");
    melee_core::referee_native!(plStale_UpdateStaleMovesFromItem, [R(gobj, "HSD_GObj"), R(gobj_2, "HSD_GObj")], v, plStale_UpdateStaleMovesFromItem(gobj, gobj_2)); // referee: entry hook (gen_entry_hooks.py)
    let it = (*gobj).user_data as *mut Item;
    let owner = (*it).owner;
    if crate::ftlib::ftlib_isfighter(owner) && owner != gobj_2 {
        let owner_fp = (*owner).user_data as *const Fighter;
        crate::stale::update_stale_moves_from_item(Some(&*owner_fp), (*it).xD88_attackID, (*it).xD8C_attack_instance);
    }
}
