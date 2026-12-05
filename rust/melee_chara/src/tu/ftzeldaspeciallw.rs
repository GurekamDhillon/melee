//! src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c: Zelda's down B (Transform, 8013ADB4..8013B5EC).
//! The functions not ported elsewhere are checked bit for bit against the C by a state oracle
//! (tests/tu_ftzeldaspeciallw.rs over gen/turef/tu_ftzeldaspeciallw_ref.c, shipping contraction).
//! Fused sites: none (tools/rust-port/fma_sites.py).
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, dead_code)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use crate::chars::da;
#[allow(unused_imports)]
use melee_fighter::ftcommon as co;
#[allow(unused_imports)]
use melee_types::{ftZelda_DatAttrs};
#[allow(unused_imports)]
use melee_types::{Fighter, HSD_GObj};
use crate::stubs as st;
use melee_types::*;

/// Already ported (rounds 2/4/12 and the r-round callbacks): re-exported under this TU.



/// Calls into TUs that are not ported yet (or into group 3, via the same fallback as `stubs`).
/// Each is a settable hook; an unset hook without a fallback panics.
pub mod ext {
    use core::ffi::c_void;
    use melee_types::*;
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
    /// Like `hook!`, but an unset hook runs the native port `$port` (group 3, already ported).
    macro_rules! hook_or {
        ($hook:ident, $name:ident, ($($a:ident: $t:ty),*) $(-> $r:ty)?, $port:path) => {
            pub static mut $hook: Option<fn($($t),*) $(-> $r)?> = None;
            #[allow(non_snake_case)]
            pub fn $name($($a: $t),*) $(-> $r)? {
                match unsafe { $hook } {
                    Some(f) => f($($a),*),
                    None => $port($($a),*),
                }
            }
        };
    }
    // `efSync_Spawn(gfx_id, gobj, joint)` (ef/efsync.c, variadic; the port passes the one joint).
    pub static mut EFSYNC_SPAWN: Option<fn(i32, *mut HSD_GObj, *mut c_void) -> *mut c_void> = None;
    #[allow(non_snake_case)]
    pub fn efSync_Spawn(gfx_id: i32, gobj: *mut HSD_GObj, joint: *mut c_void) -> *mut c_void {
        match unsafe { EFSYNC_SPAWN } {
            Some(f) => f(gfx_id, gobj, joint),
            None => { unsafe { melee_world::tu::efsync::efSync_Spawn(gfx_id as _, gobj as _, &[joint as *const core::ffi::c_void]) as _ } },
        }
    }
    // `lb_8000B1CC(jobj, pos0, pos1)` and `lb_800119DC(v, n, a, b, c)` (lb/lb_00B0.c, lb_00F9.c).
    pub static mut LB_8000B1CC: Option<fn(*mut HSD_JObj, *const Vec3, *mut Vec3) > = None;
            #[allow(non_snake_case)]
            pub fn lb_8000B1CC(j: *mut HSD_JObj, pos0: *const Vec3, pos1: *mut Vec3)  {
                match unsafe { LB_8000B1CC } {
                    Some(f) => f(j, pos0, pos1),
                    None => { unsafe { melee_runtime::tu::lb_00B0::lb_8000B1CC(j as _, pos0 as _, pos1 as _); } return; },
                }
            }
    pub static mut LB_800119DC: Option<fn(*mut Vec3, i32, f32, f32, f32) > = None;
            #[allow(non_snake_case)]
            pub fn lb_800119DC(v: *mut Vec3, n: i32, a: f32, b: f32, c: f32)  {
                match unsafe { LB_800119DC } {
                    Some(f) => f(v, n, a, b, c),
                    None => { unsafe { melee_runtime::tu::lb_00F9::lb_800119DC(v as _, n as _, a as _, b as _, c as _); } return; },
                }
            }
    // `it_802C3D44(item)` (it/kinds/itzeldadinfire.c).
    pub static mut IT_802C3D44: Option<fn(*mut HSD_GObj) > = None;
            #[allow(non_snake_case)]
            pub fn it_802C3D44(item: *mut HSD_GObj)  {
                match unsafe { IT_802C3D44 } {
                    Some(f) => f(item),
                    None => { unsafe { melee_items::tu::itzeldadinfire::it_802C3D44(item as _); } return; },
                }
            }
    // `ftCommon_8007EFC8(gobj, cb)` (ft/ftcommon.c): group 3's verified port when unset.
    hook_or!(FTCOMMON_8007EFC8, ftCommon_8007EFC8, (g: *mut HSD_GObj, cb: fn(*mut HSD_GObj)),
        super::ftcommon_8007efc8_port);
    /// `ftSk_SpecialLw_80114758` (ft/kinds/ftSeak/ftseakspeciallw.c): not ported yet.
    pub fn ftSk_SpecialLw_80114758(_g: *mut HSD_GObj) {
        { unsafe { crate::tu::ftseakspeciallw::ftSk_SpecialLw_80114758(_g as _); } return; };
    }
}

/// Group 3's port of `ftCommon_8007EFC8` (melee_fighter), the unset-hook default above.
fn ftcommon_8007efc8_port(g: *mut HSD_GObj, cb: fn(*mut HSD_GObj)) {
    melee_fighter::tu::ftcommon::ftcommon_8007efc8(g, cb)
}

/// `ftZelda_DatAttrs` of a fighter (`fp->dat_attrs`).
#[inline(always)]
unsafe fn da_of(fp: *mut Fighter) -> *mut ftZelda_DatAttrs {
    (*fp).dat_attrs as *mut ftZelda_DatAttrs
}

/// `GET_FIGHTER(gobj)`.
#[inline(always)]
unsafe fn fpp(gobj: *mut HSD_GObj) -> *mut Fighter {
    (*gobj).user_data as *mut Fighter
}

/// `fp->parts[part].joint`.
#[inline(always)]
unsafe fn joint(fp: *mut Fighter, part: usize) -> *mut core::ffi::c_void {
    (*(*fp).parts.add(part)).joint as *mut core::ffi::c_void
}

/// `Fighter_SetEffectHitlagCallbacks(fp)` (ft/inlines.h).
#[inline(always)]
unsafe fn set_effect_hitlag_cbs(fp: *mut Fighter) {
    (*fp).pre_hitlag_cb = Some(crate::chars::cb::ext__efLib_PauseAll);
    (*fp).post_hitlag_cb = Some(crate::chars::cb::ext__efLib_ResumeAll);
}

/// `ftZd_Init_801393AC` (ft/kinds/ftZelda/ftzelda.c): not ported yet (a callback address only here).
pub unsafe extern "C" fn ftZd_Init_801393AC(_gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_Init_801393AC");
    melee_core::referee_native!(ftZd_Init_801393AC, [R(_gobj, "HSD_GObj")], v, ftZd_Init_801393AC(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    { unsafe { crate::tu::ftzelda::ftZd_Init_801393AC(_gobj as _); } return; };
}

/// `ftZd_SpecialLw_8013ADB4` (accessory callback: the transform's spark on the top joint).
pub unsafe extern "C" fn ftZd_SpecialLw_8013ADB4(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_8013ADB4");
    melee_core::referee_native!(ftZd_SpecialLw_8013ADB4, [R(gobj, "HSD_GObj")], v, ftZd_SpecialLw_8013ADB4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let fp = fpp(gobj);
    if (*fp).x2219_b0() == 0 {
        ext::efSync_Spawn(1276, gobj, joint(fp, 104));
        (*fp).set_x2219_b0(1);
    }
    set_effect_hitlag_cbs(fp);
    (*fp).accessory4_cb = None;
}

/// `ftZd_SpecialLw_8013AE30` (accessory callback: the transform's spark on the hips).
pub unsafe extern "C" fn ftZd_SpecialLw_8013AE30(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_8013AE30");
    melee_core::referee_native!(ftZd_SpecialLw_8013AE30, [R(gobj, "HSD_GObj")], v, ftZd_SpecialLw_8013AE30(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let fp = fpp(gobj);
    if (*fp).x2219_b0() == 0 {
        ext::efSync_Spawn(1277, gobj, joint(fp, FtPart_HipN as usize));
        (*fp).set_x2219_b0(1);
    }
    set_effect_hitlag_cbs(fp);
    (*fp).accessory4_cb = None;
}

/// `ftZd_SpecialLw_8013AEAC` (accessory callback: Zelda_TransformToSubcharacter).
pub unsafe extern "C" fn ftZd_SpecialLw_8013AEAC(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_8013AEAC");
    melee_core::referee_native!(ftZd_SpecialLw_8013AEAC, [R(gobj, "HSD_GObj")], v, ftZd_SpecialLw_8013AEAC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let fp = fpp(gobj);
    (*fp).accessory4_cb = None;
    ext::ftCommon_8007EFC8(gobj, ext::ftSk_SpecialLw_80114758);
}

/// `ftZelda_SpecialLw_StartAction_Helper(gobj)` (static, ftzeldaspeciallw.c).
unsafe fn start_action_helper(gobj: *mut HSD_GObj) {
    let fp = fpp(gobj);
    let attributes = da_of(fp);
    (*fp).cmd_vars[0] = 0;
    (*fp).self_vel.x = (*fp).self_vel.x / (*attributes).x70;
    (*fp).self_vel.y = (*fp).self_vel.y / (*attributes).x74;
    (*fp).gr_vel = (*fp).gr_vel / (*attributes).x70;

    let mut sp20 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    ext::lb_8000B1CC((*(*fp).parts.add(FtPart_TopN as usize)).joint, core::ptr::null(), &mut sp20);
    // MTXDegToRad(60) = (60) * 0.01745329252f.
    ext::lb_800119DC(&mut sp20, 120, 0.4, 0.003, 60.0_f32 * 0.01745329252_f32);

    (*fp).accessory4_cb = Some(ftZd_SpecialLw_8013ADB4);
}

/// `ftZd_SpecialLw_Enter` (AS 355, Zelda_AS_355_Transform_Grounded).
pub fn ftZd_SpecialLw_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_Enter");
    melee_core::referee_native!(ftZd_SpecialLw_Enter, [R(gobj, "HSD_GObj")], v, ftZd_SpecialLw_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_ChangeMotionState(gobj, 355, 0, 0.0, 1.0, 0.0, core::ptr::null_mut());
        st::ftAnim_8006EBA4(gobj);
        start_action_helper(gobj);
    }
}

/// `ftZd_SpecialAirLw_Enter` (AS 357, Zelda_AS_357_Transform_Aerial).
pub fn ftZd_SpecialAirLw_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialAirLw_Enter");
    melee_core::referee_native!(ftZd_SpecialAirLw_Enter, [R(gobj, "HSD_GObj")], v, ftZd_SpecialAirLw_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_ChangeMotionState(gobj, 357, 0, 0.0, 1.0, 0.0, core::ptr::null_mut());
        st::ftAnim_8006EBA4(gobj);
        start_action_helper(gobj);
    }
}

/// `ftZd_SpecialLw_8013B4D8` (AS_ZeldaFinishTransformation): AS 356 grounded, 358 aerial.
pub fn ftZd_SpecialLw_8013B4D8(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_8013B4D8");
    melee_core::referee_native!(ftZd_SpecialLw_8013B4D8, [R(gobj, "HSD_GObj")], v, ftZd_SpecialLw_8013B4D8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let sa = da_of(fp);
        let msid = if (*fp).ground_or_air == 0 { 356 } else { 358 };
        st::Fighter_ChangeMotionState(gobj, msid, 0, (*sa).x80, 1.0, 0.0, core::ptr::null_mut());
        (*fp).accessory4_cb = Some(ftZd_SpecialLw_8013AE30);
    }
}

/// `ftZd_SpecialLw_8013B540`: 1 while the transform's motion is one of the two that may hand off.
pub fn ftZd_SpecialLw_8013B540(gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("ftZd_SpecialLw_8013B540");
    melee_core::referee_native!(ftZd_SpecialLw_8013B540, [R(gobj, "HSD_GObj")], i, ftZd_SpecialLw_8013B540(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let action_state_index = (*fp).motion_id;
        if (action_state_index == 344 || action_state_index == 347) && !(*fp).u.zd.x222C.is_null() {
            return 1;
        }
        0
    }
}

/// `ftZd_SpecialLw_8013B574`: consume the cmd_vars[1] pulse while the item is out (motions 345, 348).
pub fn ftZd_SpecialLw_8013B574(gobj: *mut HSD_GObj) -> bool {
    melee_core::ct!("ftZd_SpecialLw_8013B574");
    melee_core::referee_native!(ftZd_SpecialLw_8013B574, [R(gobj, "HSD_GObj")], i, ftZd_SpecialLw_8013B574(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        if !(*fp).u.zd.x222C.is_null() {
            match (*fp).motion_id {
                348 | 345 => {
                    if (*fp).cmd_vars[1] == 1 {
                        (*fp).cmd_vars[1] = 0;
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }
}

/// `ftZd_SpecialLw_8013B5EC`: destroy the transform's item (if any) and clear the damage hooks.
pub fn ftZd_SpecialLw_8013B5EC(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_8013B5EC");
    melee_core::referee_native!(ftZd_SpecialLw_8013B5EC, [R(gobj, "HSD_GObj")], v, ftZd_SpecialLw_8013B5EC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        if !(*fp).u.zd.x222C.is_null() {
            ext::it_802C3D44((*fp).u.zd.x222C);
            (*fp).u.zd.x222C = core::ptr::null_mut();
        }
        (*fp).death2_cb = None;
        (*fp).take_dmg_cb = None;
    }
}

/// `ftZd_SpecialAirLw2_Phys(gobj)`: the retail motion-state callback; the body is the fighter-only port `chars::ftZelda::ftzeldaspeciallw::ftZd_SpecialAirLw2_Phys_fp`.
pub fn ftZd_SpecialAirLw2_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialAirLw2_Phys");
    unsafe { crate::chars::ftZelda::ftzeldaspeciallw::ftZd_SpecialAirLw2_Phys_fp(&mut *((*gobj).user_data as *mut Fighter)) }
}

/// `ftZd_SpecialAirLw_Phys(gobj)`: the retail motion-state callback; the body is the fighter-only port `chars::ftZelda::ftzeldaspeciallw::ftZd_SpecialAirLw_Phys_fp`.
pub fn ftZd_SpecialAirLw_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialAirLw_Phys");
    unsafe { crate::chars::ftZelda::ftzeldaspeciallw::ftZd_SpecialAirLw_Phys_fp(&mut *((*gobj).user_data as *mut Fighter)) }
}

// ---- folded from chars (consolidation step 20/21) ----
/// `ftZd_SpecialLw_IASA` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_IASA");
    unsafe {
        return;
    }
}

/// `ftZd_SpecialAirLw_IASA` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialAirLw_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialAirLw_IASA");
    unsafe {
        return;
    }
}

/// `ftZd_SpecialLw2_IASA` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw2_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw2_IASA");
    unsafe {
        return;
    }
}

/// `ftZd_SpecialAirLw2_IASA` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialAirLw2_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialAirLw2_IASA");
    unsafe {
        return;
    }
}

/// `ftZd_SpecialLw_Phys` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftZd_SpecialLw2_Anim` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw2_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw2_Anim");
    if st::ftAnim_IsFramesRemaining(gobj) == 0 {
        st::ft_8008A2BC(gobj);
    }
}

/// `ftZd_SpecialAirLw2_Anim` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialAirLw2_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialAirLw2_Anim");
    if st::ftAnim_IsFramesRemaining(gobj) == 0 {
        st::ftCo_Fall_Enter(gobj);
    }
}

/// `ftZd_SpecialLw2_Phys` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw2_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw2_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftZd_SpecialLw_Anim` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_Anim");
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        if (st::ftAnim_IsFramesRemaining(gobj) == 0) {
            (*fp).accessory4_cb = Some(crate::chars::cb::ftzeldaspeciallw__ftZd_SpecialLw_8013AEAC);
        }
    }
}

/// `ftZd_SpecialAirLw_Anim` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialAirLw_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialAirLw_Anim");
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        if (st::ftAnim_IsFramesRemaining(gobj) == 0) {
            (*fp).accessory4_cb = Some(crate::chars::cb::ftzeldaspeciallw__ftZd_SpecialLw_8013AEAC);
        }
    }
}

/// `ftZd_SpecialLw_Coll` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_Coll");
    unsafe {
        if (st::ft_80082708(gobj) == 0) {
            crate::chars::r4::ftZelda::ftzeldaspeciallw::ftZd_SpecialLw_8013B1CC(gobj);
        }
    }
}

/// `ftZd_SpecialAirLw_Coll` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialAirLw_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialAirLw_Coll");
    unsafe {
        if (st::ft_80081D0C(gobj) != 0) {
            crate::chars::r4::ftZelda::ftzeldaspeciallw::ftZd_SpecialLw_8013B238(gobj);
        }
    }
}

/// `ftZd_SpecialLw_8013B1CC` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw_8013B1CC(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_8013B1CC");
    melee_core::referee_native!(ftZd_SpecialLw_8013B1CC, [R(gobj, "HSD_GObj")], v, ftZd_SpecialLw_8013B1CC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftCommon_GroundToAirStateChange(gobj, &mut *fp, 357, 0xC4C508Eu32 /* ftZd_MF_SpecialLw_Coll */);
        (*fp).accessory4_cb = Some(crate::chars::cb::ftzeldaspeciallw__ftZd_SpecialLw_8013ADB4);
    }
}

/// `ftZd_SpecialLw_8013B238` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw_8013B238(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_8013B238");
    melee_core::referee_native!(ftZd_SpecialLw_8013B238, [R(gobj, "HSD_GObj")], v, ftZd_SpecialLw_8013B238(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftCommon_AirToGroundStateChange(gobj, &mut *fp, 355, 0xC4C508Eu32 /* ftZd_MF_SpecialLw_Coll */);
        (*fp).accessory4_cb = Some(crate::chars::cb::ftzeldaspeciallw__ftZd_SpecialLw_8013ADB4);
    }
}

/// `ftZd_SpecialLw2_Coll` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw2_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw2_Coll");
    unsafe {
        if (st::ft_80082708(gobj) == 0) {
            crate::chars::r4::ftZelda::ftzeldaspeciallw::ftZd_SpecialLw_8013B400(gobj);
        }
    }
}

/// `ftZd_SpecialAirLw2_Coll` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialAirLw2_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialAirLw2_Coll");
    unsafe {
        if (st::ft_80081D0C(gobj) != 0) {
            crate::chars::r4::ftZelda::ftzeldaspeciallw::ftZd_SpecialLw_8013B46C(gobj);
        }
    }
}

/// `ftZd_SpecialLw_8013B400` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw_8013B400(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_8013B400");
    melee_core::referee_native!(ftZd_SpecialLw_8013B400, [R(gobj, "HSD_GObj")], v, ftZd_SpecialLw_8013B400(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftCommon_GroundToAirStateChange(gobj, &mut *fp, 358, 0xC4C508Eu32 /* ftZd_MF_SpecialLw_Coll */);
        (*fp).accessory4_cb = Some(crate::chars::cb::ftzeldaspeciallw__ftZd_SpecialLw_8013AE30);
    }
}

/// `ftZd_SpecialLw_8013B46C` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw_8013B46C(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_8013B46C");
    melee_core::referee_native!(ftZd_SpecialLw_8013B46C, [R(gobj, "HSD_GObj")], v, ftZd_SpecialLw_8013B46C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftCommon_AirToGroundStateChange(gobj, &mut *fp, 356, 0xC4C508Eu32 /* ftZd_MF_SpecialLw_Coll */);
        (*fp).accessory4_cb = Some(crate::chars::cb::ftzeldaspeciallw__ftZd_SpecialLw_8013AE30);
    }
}

/// `ftZd_SpecialLw_8013B5C4` (src/melee/ft/kinds/ftZelda/ftzeldaspeciallw.c).
pub fn ftZd_SpecialLw_8013B5C4(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftZd_SpecialLw_8013B5C4");
    melee_core::referee_native!(ftZd_SpecialLw_8013B5C4, [R(gobj, "HSD_GObj")], v, ftZd_SpecialLw_8013B5C4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        if (!(*fp).u.zd.x222C.is_null()) {
            (*fp).u.zd.x222C = core::mem::zeroed(); /* 0 */
        }
        (*fp).death2_cb = core::mem::zeroed(); /* 0 */
        (*fp).take_dmg_cb = core::mem::zeroed(); /* 0 */
    }
}

// ---- folded from chars blocks (consolidation step 20) ----
pub fn ftZd_SpecialAirLw2_Phys_fp(fp: &mut Fighter) {
    melee_core::ct!("ftZd_SpecialAirLw2_Phys_fp");
    let a: &ftZelda_DatAttrs = da(fp);
    co::fall(fp, a.x78, a.x7C);
    co::calc_self_accel_deaccel_air(fp);
}

pub fn ftZd_SpecialAirLw_Phys_fp(fp: &mut Fighter) {
    melee_core::ct!("ftZd_SpecialAirLw_Phys_fp");
    let a: &ftZelda_DatAttrs = da(fp);
    co::fall(fp, a.x78, a.x7C);
    co::calc_self_accel_deaccel_air(fp);
}
