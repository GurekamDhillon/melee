//! src/melee/ft/kinds/ftDonkey/ftdonkeyheavyjump.c: DK carrying a heavy item, jump squat. No
//! float arithmetic (a copy of the startup-lag attribute). Smoke-tested by
//! tests/tu_ftdonkeyheavyjump.rs.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use melee_types::{Fighter, HSD_GObj};
use crate::stubs as st;
use melee_types::*;

/// Already ported (round 5): re-exported under this TU.


pub fn ftDk_HeavyJump_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_HeavyJump_IASA");
    if melee_fighter::tu::ftCo_ItemThrow::ftCo_80094EA4(gobj) {
        return;
    }
}

pub fn ftDk_HeavyJump_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_HeavyJump_Phys");
    melee_fighter::tu::ftCo_Jump::ftCo_Jump_Phys_Inner(gobj);
}

pub fn ftDk_MS_348_800E04A4(gobj: *mut HSD_GObj, arg1: i32) {
    melee_core::ct!("ftDk_MS_348_800E04A4");
    melee_core::referee_native!(ftDk_MS_348_800E04A4, [R(gobj, "HSD_GObj"), I(arg1)], v, ftDk_MS_348_800E04A4(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = (*gobj).user_data as *mut Fighter;
        let donkey_attr = (*fp).x2CC;
        (*fp).mv.dk.unk7.x4 = arg1;
        (*fp).mv.dk.unk7.x0 = 0;
        (*fp).mv.dk.unk7.x8 = (*donkey_attr).cargo_hold.x24_JUMP_STARTUP_LAG;
        let donkey_attr2 = (*fp).x2CC;
        st::Fighter_ChangeMotionState(gobj, (*donkey_attr2).motion_state + 5, 0, 0.0, 1.0, 0.0, core::ptr::null_mut());
        st::ftAnim_SetAnimRate(gobj, 0.0);
    }
}

pub fn ftDk_HeavyWait1_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_HeavyWait1_Anim");
    unsafe {
        let fp = (*gobj).user_data as *mut Fighter;
        if (*fp).mv.dk.unk7.x8 <= 0.0 {
            crate::tu::ftdonkeyheavyfall::ftDk_MS_347_800E03C0(gobj);
        }
        (*fp).mv.dk.unk7.x8 -= 1.0;
    }
}

// ---- folded from chars (consolidation step 20/21) ----
/// `ftDk_HeavyJump_Coll` (src/melee/ft/kinds/ftDonkey/ftdonkeyheavyjump.c).
pub fn ftDk_HeavyJump_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_HeavyJump_Coll");
    unsafe {
        crate::chars::r5::ftDonkey::ftdonkeyheavyfall::ftDk_HeavyFall_Coll(gobj);
    }
}
