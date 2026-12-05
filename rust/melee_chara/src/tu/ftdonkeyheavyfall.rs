//! src/melee/ft/kinds/ftDonkey/ftdonkeyheavyfall.c: DK carrying a heavy item, falling. No float
//! arithmetic (the animation rate argument is the constant 0). Smoke-tested by
//! tests/tu_ftdonkeyheavyfall.rs.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use melee_types::{Fighter, HSD_GObj};
use crate::stubs as st;
use melee_types::*;

/// Already ported (rounds 2/5): re-exported under this TU.



pub fn ftDk_HeavyFall_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_HeavyFall_IASA");
    if melee_fighter::tu::ftCo_ItemThrow::ftCo_80094EA4(gobj) {
        return;
    }
}

/// `ftDk_MS_347_800E0378(gobj)`: jump input check; returns the C `bool` (0/1).
pub fn ftDk_MS_347_800E0378(gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("ftDk_MS_347_800E0378");
    melee_core::referee_native!(ftDk_MS_347_800E0378, [R(gobj, "HSD_GObj")], i, ftDk_MS_347_800E0378(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let result = melee_fighter::tu::ftCo_Jump::ftCo_Jump_GetInput(gobj);
    if result != 0 {
        crate::tu::ftdonkeyheavyjump::ftDk_MS_348_800E04A4(gobj, result as i32);
        1
    } else {
        0
    }
}

pub fn ftDk_MS_347_800E03C0(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_MS_347_800E03C0");
    melee_core::referee_native!(ftDk_MS_347_800E03C0, [R(gobj, "HSD_GObj")], v, ftDk_MS_347_800E03C0(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = (*gobj).user_data as *mut Fighter;
        st::ftCommon_8007D5D4(&mut *fp);
        let donkey_attr = (*fp).x2CC;
        st::Fighter_ChangeMotionState(gobj, (*donkey_attr).motion_state + 7, 0, 0.0, 1.0, 0.0, core::ptr::null_mut());
        st::ftAnim_SetAnimRate(gobj, 0.0);
        melee_fighter::tu::ftCo_Jump::ftCo_800CB110(gobj, true, 1.0);
    }
}

// ---- folded from chars (consolidation step 20/21) ----
/// `ftDk_HeavyFall_Phys` (src/melee/ft/kinds/ftDonkey/ftdonkeyheavyfall.c).
pub fn ftDk_HeavyFall_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_HeavyFall_Phys");
    st::ft_80084DB0(gobj);
}

/// `ftDk_HeavyFall_Coll` (src/melee/ft/kinds/ftDonkey/ftdonkeyheavyfall.c).
pub fn ftDk_HeavyFall_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_HeavyFall_Coll");
    unsafe {
        st::ft_80082C74(gobj, Some(crate::chars::cb::ftdonkeyheavywait1__ftDk_MS_346_800E05E4));
    }
}
