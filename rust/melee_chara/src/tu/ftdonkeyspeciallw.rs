//! src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c: Hand Slap (down B).
//! No fused sites (tools/rust-port/fma_sites.py: 0 fmuladd in every function). Smoke-tested
//! through recording hooks by tests/tu_ftdonkeyspeciallw.rs.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_imports)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use melee_types::{Fighter, HSD_GObj};
use crate::stubs as st;
use melee_types::*;

/// Already ported (rounds 2, 3 and the hand-written module): re-exported under this TU.



/// Calls into TUs that are not ported yet (settable hooks; unset they panic, except
/// `ft_80089824` which falls back to the verified group 3 port).
pub mod ext {
    use melee_types::*;
    type G = *mut HSD_GObj;
    macro_rules! hook {
        ($hook:ident, $name:ident, ($($a:ident: $t:ty),*) $(-> $r:ty)?) => {
            pub static mut $hook: Option<fn($($t),*) $(-> $r)?> = None;
            #[allow(non_snake_case)]
            pub fn $name($($a: $t),*) $(-> $r)? {
                match unsafe { $hook } {
                    Some(f) => f($($a),*),
                    None => melee_core::unported!(concat!("TODO: ", stringify!($name), " is not ported")),
                }
            }
        };
    }
    pub static mut EFSYNC_SPAWN: Option<fn(i32, G, *mut HSD_JObj)> = None;
    #[allow(non_snake_case)]
    pub fn efSync_Spawn(id: i32, g: G, jobj: *mut HSD_JObj) {
        match unsafe { EFSYNC_SPAWN } {
            Some(f) => f(id, g, jobj),
            None => { unsafe { melee_world::tu::efsync::efSync_Spawn(id as _, g, &[jobj as *const core::ffi::c_void]); } },
        }
    }
    crate::port_hook!(EFASYNC_SPAWN, efAsync_Spawn, crate::adapt::efAsync_Spawn_plain, (g: G, q: *mut core::ffi::c_void, kind: u32, gfx: u32, jobj: *mut HSD_JObj));
    crate::port_hook!(FT_800892A0, ft_800892A0, crate::adapt::ft_800892A0, (g: G));
    // TODO: ftdonkey.c (`ftDk_Init_8010DB3C`) is not ported.
    pub static mut FTDK_INIT_8010DB3C: Option<fn(G) > = None;
            #[allow(non_snake_case)]
            pub fn ftDk_Init_8010DB3C(g: G)  {
                match unsafe { FTDK_INIT_8010DB3C } {
                    Some(f) => f(g),
                    None => { unsafe { crate::tu::ftdonkey::ftDk_Init_8010DB3C(g as _); } return; },
                }
            }

    pub static mut FT_80089824: Option<fn(G)> = None;
    pub fn ft_80089824(g: G) {
        match unsafe { FT_80089824 } {
            Some(f) => f(g),
            None => melee_fighter::ft0892::ft_80089824(g),
        }
    }
}

#[inline(always)]
unsafe fn fpp(gobj: *mut HSD_GObj) -> *mut Fighter {
    (*gobj).user_data as *mut Fighter
}
#[inline(always)]
unsafe fn set_effect_hitlag_callbacks(fp: *mut Fighter) {
    (*fp).pre_hitlag_cb = Some(crate::chars::cb::ext__efLib_PauseAll);
    (*fp).post_hitlag_cb = Some(crate::chars::cb::ext__efLib_ResumeAll);
}

/// `callback` (static): the x21EC hook of the loop.
pub fn callback(gobj: *mut HSD_GObj) {
    melee_core::ct!("callback");
    melee_core::referee_native!(callback, [R(gobj, "HSD_GObj")], v, callback(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::ft_80089824(gobj);
    ext::ft_800892A0(gobj);
}
unsafe extern "C" fn callback_cb(gobj: *mut HSD_GObj) {
    callback(gobj);
}

/// `ftDk_Init_8010DB3C` as a Fighter callback entry (`accessory4_cb`).
unsafe extern "C" fn cb_ftDk_Init_8010DB3C(gobj: *mut HSD_GObj) {
    ext::ftDk_Init_8010DB3C(gobj);
}

/// `ftDonkey_8010DE88_inner` (static).
pub fn ftDonkey_8010DE88_inner(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDonkey_8010DE88_inner");
    unsafe {
        let fp = fpp(gobj);
        if (*fp).x2219_b0() == 0 {
            let q = &mut (*fp).x60C as *mut _ as *mut core::ffi::c_void;
            ext::efAsync_Spawn(gobj, q, 1, 1228, (*(*fp).parts.offset(FtPart_TopN as isize)).joint);
            (*fp).set_x2219_b0(1);
        }
        set_effect_hitlag_callbacks(fp);
    }
}

/// `doAnim` (static): enter the loop.
pub fn doAnim(gobj: *mut HSD_GObj) {
    melee_core::ct!("doAnim");
    melee_core::referee_native!(doAnim, [R(gobj, "HSD_GObj")], v, doAnim(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        (*fp).x21EC = Some(callback_cb);
        (*fp).x2210.throw_flags = 0;
        st::Fighter_ChangeMotionState(gobj, ftDk_MS_SpecialLwLoop as i32, 0, 0.0, 1.0, 0.0, core::ptr::null_mut());
        ftDonkey_8010DE88_inner(gobj);
        (*fp).accessory4_cb = Some(cb_ftDk_Init_8010DB3C);
    }
}

pub fn ftDk_SpecialLwStart_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwStart_Anim");
    if st::ftAnim_IsFramesRemaining(gobj) == 0 {
        doAnim(gobj);
    }
}

pub fn ftDk_SpecialLwStart_IASA(_gobj: *mut HSD_GObj) { melee_core::ct!("ftDk_SpecialLwStart_IASA");}

pub fn ftDk_SpecialLwLoop_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwLoop_Anim");
    unsafe {
        let fp = fpp(gobj);
        if st::ftAnim_IsFramesRemaining(gobj) == 0 {
            if (*fp).mv.dk.speciallw.x0 != 0 {
                (*fp).mv.dk.speciallw.x0 = 0;
                doAnim(gobj);
            } else {
                doTransition(gobj);
            }
        }
    }
}

pub fn ftDk_SpecialLwEnd0_IASA(_gobj: *mut HSD_GObj) { melee_core::ct!("ftDk_SpecialLwEnd0_IASA");}

pub fn ftDk_SpecialLwEnd1_IASA(_gobj: *mut HSD_GObj) { melee_core::ct!("ftDk_SpecialLwEnd1_IASA");}

pub fn ftDk_SpecialLw_8010E0CC(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLw_8010E0CC");
    melee_core::referee_native!(ftDk_SpecialLw_8010E0CC, [R(gobj, "HSD_GObj")], v, ftDk_SpecialLw_8010E0CC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        if (*fp).x2219_b0() == 0 {
            ext::efSync_Spawn(1222, gobj, (*(*fp).parts.offset(FtPart_TransN as isize)).joint);
            (*fp).set_x2219_b0(1);
        }
        set_effect_hitlag_callbacks(fp);
        (*fp).accessory4_cb = None;
    }
}

pub fn ftDk_SpecialLw_8010E148(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLw_8010E148");
    melee_core::referee_native!(ftDk_SpecialLw_8010E148, [R(gobj, "HSD_GObj")], v, ftDk_SpecialLw_8010E148(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        if (*fp).x2219_b0() == 0 {
            ext::efSync_Spawn(1223, gobj, (*(*fp).parts.offset(FtPart_TransN as isize)).joint);
            (*fp).set_x2219_b0(1);
        }
        set_effect_hitlag_callbacks(fp);
        (*fp).accessory4_cb = None;
    }
}

/// `ftDk_SpecialLw_8010E0CC` as a Fighter callback entry (what `chars::cb` points at).
#[inline(never)]
pub unsafe extern "C" fn cb_ftDk_SpecialLw_8010E0CC(g: *mut HSD_GObj) {
    core::hint::black_box(0x314C4CD1u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("cb_ftDk_SpecialLw_8010E0CC");
    ftDk_SpecialLw_8010E0CC(g);
}

/// `ftDk_SpecialLwLoop_IASA(gobj)`: the retail motion-state callback; the body is the fighter-only port `chars::ftDonkey::ftdonkeyspeciallw::ftDk_SpecialLwLoop_IASA_fp`.
pub fn ftDk_SpecialLwLoop_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwLoop_IASA");
    unsafe { crate::chars::ftDonkey::ftdonkeyspeciallw::ftDk_SpecialLwLoop_IASA_fp(&mut *((*gobj).user_data as *mut Fighter)) }
}

// ---- folded from chars (consolidation step 20/21) ----
/// `ftDk_SpecialLwStart_Phys` (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn ftDk_SpecialLwStart_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwStart_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftDk_SpecialLwStart_Coll` (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn ftDk_SpecialLwStart_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwStart_Coll");
    if st::ft_80082708(gobj) == 0 {
        st::ftCo_Fall_Enter(gobj);
    }
}

/// `ftDk_SpecialLwLoop_Phys` (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn ftDk_SpecialLwLoop_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwLoop_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftDk_SpecialLwLoop_Coll` (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn ftDk_SpecialLwLoop_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwLoop_Coll");
    if st::ft_80082708(gobj) == 0 {
        st::ftCo_Fall_Enter(gobj);
    }
}

/// `ftDk_SpecialLwEnd0_Anim` (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn ftDk_SpecialLwEnd0_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwEnd0_Anim");
    if st::ftAnim_IsFramesRemaining(gobj) == 0 {
        st::ft_8008A2BC(gobj);
    }
}

/// `ftDk_SpecialLwEnd0_Phys` (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn ftDk_SpecialLwEnd0_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwEnd0_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftDk_SpecialLwEnd0_Coll` (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn ftDk_SpecialLwEnd0_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwEnd0_Coll");
    if st::ft_80082708(gobj) == 0 {
        st::ftCo_Fall_Enter(gobj);
    }
}

/// `doTransition` (static) (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn doTransition(gobj: *mut HSD_GObj) {
    melee_core::ct!("doTransition");
    melee_core::referee_native!(doTransition, [R(gobj, "HSD_GObj")], v, doTransition(gobj)); // referee: entry hook (gen_entry_hooks.py)
    st::Fighter_ChangeMotionState(gobj, 385 /* ftDk_MS_SpecialLwEnd0 */, 0u32, 0.0_f32, 1.0_f32, 0.0_f32, core::ptr::null_mut());
}

/// `ftDk_SpecialLwEnd1_Anim` (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn ftDk_SpecialLwEnd1_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwEnd1_Anim");
    if st::ftAnim_IsFramesRemaining(gobj) == 0 {
        st::ftCo_Fall_Enter(gobj);
    }
}

/// `ftDk_SpecialLwEnd1_Phys` (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn ftDk_SpecialLwEnd1_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwEnd1_Phys");
    st::ft_80084DB0(gobj);
}

/// `ftDk_SpecialLwEnd1_Coll` (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn ftDk_SpecialLwEnd1_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLwEnd1_Coll");
    if st::ft_80081D0C(gobj) != 0 {
        st::ft_8008A2BC(gobj);
    }
}

/// `ftDk_SpecialLw_Enter` (src/melee/ft/kinds/ftDonkey/ftdonkeyspeciallw.c).
pub fn ftDk_SpecialLw_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftDk_SpecialLw_Enter");
    melee_core::referee_native!(ftDk_SpecialLw_Enter, [R(gobj, "HSD_GObj")], v, ftDk_SpecialLw_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        (*fp).mv.dk.speciallw.x0 = 0_i32;
        st::Fighter_ChangeMotionState(gobj, 383 /* ftDk_MS_SpecialLwStart */, 0u32, 0.0_f32, 1.0_f32, 0.0_f32, core::ptr::null_mut());
        st::ftAnim_8006EBA4(gobj);
    }
}

// ---- folded from chars blocks (consolidation step 20) ----
pub fn ftDk_SpecialLwLoop_IASA_fp(fp: &mut Fighter) {
    melee_core::ct!("ftDk_SpecialLwLoop_IASA_fp");
    if fp.input.pressed_buttons & 512 != 0 {
        unsafe { fp.mv.dk.speciallw.x0 = 1 };
    }
}
