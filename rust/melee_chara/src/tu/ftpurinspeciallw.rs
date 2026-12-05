//! src/melee/ft/kinds/ftPurin/ftpurinspeciallw.c: Jigglypuff's down-B (Rest). No float arithmetic,
//! so no fused sites (tools/rust-port/fma_sites.py). Smoke-tested by tests/tu_ftpurinspeciallw.rs.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use melee_types::{Fighter, HSD_GObj};
use crate::stubs as st;
use melee_types::*;

/// Already ported (round 2): re-exported under this TU.


type G = *mut HSD_GObj;

#[inline(always)]
unsafe fn fpp(gobj: G) -> *mut Fighter {
    (*gobj).user_data as *mut Fighter
}

/// The Enter body shared by the ground and air states.
unsafe fn enter(gobj: G, left_id: u32, right_id: u32) {
    let mut fp = fpp(gobj);
    if -1.0 == (*fp).facing_dir {
        st::Fighter_ChangeMotionState(gobj, left_id as i32, 0, 0.0, 1.0, 0.0, core::ptr::null_mut());
    } else {
        st::Fighter_ChangeMotionState(gobj, right_id as i32, 0, 0.0, 1.0, 0.0, core::ptr::null_mut());
    }
    st::ftAnim_8006EBA4(gobj);
    fp = fpp(gobj);
    (*fp).cmd_vars[0] = 0;
    (*fp).accessory4_cb = Some(crate::chars::cb::ftpurinspecialhi__ftPr_SpecialHi_8013CE7C);
}

pub fn ftPr_SpecialLw_Enter(gobj: G) {
    melee_core::ct!("ftPr_SpecialLw_Enter");
    melee_core::referee_native!(ftPr_SpecialLw_Enter, [R(gobj, "HSD_GObj")], v, ftPr_SpecialLw_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { enter(gobj, ftPr_MS_SpecialLwL as u32, ftPr_MS_SpecialLwR as u32) }
}

pub fn ftPr_SpecialAirLw_Enter(gobj: G) {
    melee_core::ct!("ftPr_SpecialAirLw_Enter");
    melee_core::referee_native!(ftPr_SpecialAirLw_Enter, [R(gobj, "HSD_GObj")], v, ftPr_SpecialAirLw_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { enter(gobj, ftPr_MS_SpecialAirLwL as u32, ftPr_MS_SpecialAirLwR as u32) }
}

pub fn ftPr_SpecialLw_Anim(fighter_gobj: G) {
    melee_core::ct!("ftPr_SpecialLw_Anim");
    if st::ftAnim_IsFramesRemaining(fighter_gobj) == 0 {
        st::ft_8008A2BC(fighter_gobj);
    }
}

pub fn ftPr_SpecialAirLw_Anim(fighter_gobj: G) {
    melee_core::ct!("ftPr_SpecialAirLw_Anim");
    if st::ftAnim_IsFramesRemaining(fighter_gobj) == 0 {
        st::ftCo_Fall_Enter(fighter_gobj);
    }
}

pub fn ftPr_SpecialLw_IASA(_gobj: G) { melee_core::ct!("ftPr_SpecialLw_IASA");}
pub fn ftPr_SpecialAirLw_IASA(_gobj: G) { melee_core::ct!("ftPr_SpecialAirLw_IASA");}

pub fn ftPr_SpecialLw_Coll(gobj: G) {
    melee_core::ct!("ftPr_SpecialLw_Coll");
    if st::ft_800827A0(gobj) == 0 {
        ftPr_SpecialLw_8013D104(gobj);
    }
}

pub fn ftPr_SpecialAirLw_Coll(gobj: G) {
    melee_core::ct!("ftPr_SpecialAirLw_Coll");
    if st::ft_80081D0C(gobj) != GA_Ground as i32 {
        ftPr_SpecialLw_8013D19C(gobj);
    }
}

pub fn ftPr_SpecialLw_8013D104(gobj: G) {
    melee_core::ct!("ftPr_SpecialLw_8013D104");
    melee_core::referee_native!(ftPr_SpecialLw_8013D104, [R(gobj, "HSD_GObj")], v, ftPr_SpecialLw_8013D104(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        st::ftCommon_8007D5D4(&mut *fp);
        let msid = if -1.0 == (*fp).facing_dir { ftPr_MS_SpecialAirLwL } else { ftPr_MS_SpecialAirLwR };
        st::Fighter_ChangeMotionState(gobj, msid as i32, 0x0C4C508E, (*fp).cur_anim_frame, 1.0, 0.0, core::ptr::null_mut());
    }
}

pub fn ftPr_SpecialLw_8013D19C(gobj: G) {
    melee_core::ct!("ftPr_SpecialLw_8013D19C");
    melee_core::referee_native!(ftPr_SpecialLw_8013D19C, [R(gobj, "HSD_GObj")], v, ftPr_SpecialLw_8013D19C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        st::ftCommon_8007D7FC(&mut *fp);
        let msid = if -1.0 == (*fp).facing_dir { ftPr_MS_SpecialLwL } else { ftPr_MS_SpecialLwR };
        st::Fighter_ChangeMotionState(gobj, msid as i32, 0x0C4C508E, (*fp).cur_anim_frame, 1.0, 0.0, core::ptr::null_mut());
    }
}

// ---- folded from chars (consolidation step 20/21) ----
/// `ftPr_SpecialLw_Phys` (src/melee/ft/kinds/ftPurin/ftpurinspeciallw.c).
pub fn ftPr_SpecialLw_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftPr_SpecialLw_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftPr_SpecialAirLw_Phys` (src/melee/ft/kinds/ftPurin/ftpurinspeciallw.c).
pub fn ftPr_SpecialAirLw_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftPr_SpecialAirLw_Phys");
    st::ft_80084EEC(gobj);
}
