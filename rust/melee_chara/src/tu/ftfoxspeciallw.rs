//! src/melee/ft/kinds/ftFox/ftfoxspeciallw.c: Fox / Falco Reflector / Fire Wing (down B).
//! One fused site, in `ftFx_SpecialLw_Turn` and `ftFox_SpecialLw_Turn_Inline`
//! (tools/rust-port/fma_sites.py): `-(MTXDegToRad(180 / x9C) - ftPartGetRotZ(fp, 0))` is
//! `-fmadds(180 / x9C, 0.01745329252f, -rotz)` (`melee_core::fp::fmadds`). Smoke-tested by
//! tests/tu_ftfoxspeciallw.rs.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use melee_types::{Fighter, HSD_GObj};
use crate::stubs as st;
use melee_core::fp::fmadds;
use melee_fighter::ftcommon as fc;
use melee_types::*;

/// Already ported (rounds 2/3/5/6/12): re-exported under this TU.






/// Calls into TUs that are not ported yet. Each is a settable hook; unset it panics.
pub mod ext {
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
    /// Like `hook!`, but an unset hook runs the native port `$port` (a ported TU elsewhere).
    macro_rules! hook_or {
        ($hook:ident, $name:ident, ($($a:ident: $t:ty),*) $(-> $r:ty)?, $port:expr) => {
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
    crate::port_hook!(EFSYNC_SPAWN, efSync_Spawn, crate::adapt::efSync_Spawn, (gfx_id: i32, gobj: *mut HSD_GObj, args: &[*mut core::ffi::c_void]) -> *mut core::ffi::c_void);
    pub static mut LB_8000B1CC: Option<fn(*mut HSD_JObj, *const Vec3, *mut Vec3) > = None;
            #[allow(non_snake_case)]
            pub fn lb_8000B1CC(joint: *mut HSD_JObj, off: *const Vec3, out: *mut Vec3)  {
                match unsafe { LB_8000B1CC } {
                    Some(f) => f(joint, off, out),
                    None => { unsafe { melee_runtime::tu::lb_00B0::lb_8000B1CC(joint as _, off as _, out as _); } return; },
                }
            }
    pub static mut LB_800119DC: Option<fn(*mut Vec3, i32, f32, f32, f32) > = None;
            #[allow(non_snake_case)]
            pub fn lb_800119DC(pos: *mut Vec3, a: i32, b: f32, c: f32, d: f32)  {
                match unsafe { LB_800119DC } {
                    Some(f) => f(pos, a, b, c, d),
                    None => { unsafe { melee_runtime::tu::lb_00F9::lb_800119DC(pos as _, a as _, b as _, c as _, d as _); } return; },
                }
            }
    crate::port_hook!(FTCOLL_CREATEREFLECTHIT, ftColl_CreateReflectHit, crate::adapt::ftColl_CreateReflectHit, (gobj: *mut HSD_GObj, desc: *mut ReflectDesc, cb: HSD_GObjEvent));
    hook_or!(FIGHTER_SETEFFECTHITLAGCALLBACKS, Fighter_SetEffectHitlagCallbacks, (fp: *mut Fighter),
        |fp: *mut Fighter| unsafe { melee_fighter::tu::ftCo_AttackS4::Fighter_SetEffectHitlagCallbacks(&mut *fp) });
    hook_or!(FTPARTS_GETBONEINDEX, ftParts_GetBoneIndex, (fp: *mut Fighter, part: i32) -> i32,
        |fp: *mut Fighter, part: i32| unsafe { melee_fighter::hooks::ftparts_get_bone_index(&*fp, part) });
    hook_or!(FTPARTSETROTY, ftPartSetRotY, (fp: *mut Fighter, part: i32, v: f32),
        |fp: *mut Fighter, part: i32, v: f32| unsafe { melee_fighter::tu::ftparts::ftPartSetRotY(&*fp, part, v) });
    hook_or!(FTPARTGETROTZ, ftPartGetRotZ, (fp: *mut Fighter, part: i32) -> f32,
        |fp: *mut Fighter, part: i32| unsafe { melee_fighter::tu::ftparts::ftPartGetRotZ(&*fp, part) });
    hook_or!(FTCO_80099F1C, ftCo_80099F1C, (gobj: *mut HSD_GObj) -> bool, melee_fighter::tu::ftCo_Pass::ftCo_80099F1C);
    hook_or!(FTCO_8009A184, ftCo_8009A184, (gobj: *mut HSD_GObj, msid: i32, flags: u32, anim_start: f32),
        melee_fighter::tu::ftCo_Pass::ftCo_8009A184);
    hook_or!(FTCO_JUMP_CHECKINPUT, ftCo_Jump_CheckInput, (gobj: *mut HSD_GObj) -> bool, melee_fighter::tu::ftCo_Jump::ftCo_Jump_CheckInput);
    hook_or!(FTCO_800CB870, ftCo_800CB870, (gobj: *mut HSD_GObj) -> bool, melee_fighter::tu::ftCo_JumpAerial::ftCo_800CB870);
    hook_or!(FTCO_800C97A8, ftCo_800C97A8, (gobj: *mut HSD_GObj) -> bool, melee_fighter::tu::ftCo_Turn::ftCo_800C97A8);
}

/// `ftCommon_GroundAirColl_MF` (ftCommon/forward.h).
const ftCommon_GroundAirColl_MF: u32 = (Ft_MF_SkipMatAnim
    | Ft_MF_SkipColAnim
    | Ft_MF_UpdateCmd
    | Ft_MF_SkipItemVis
    | Ft_MF_Unk19
    | Ft_MF_SkipModelPartVis
    | Ft_MF_SkipModelFlags
    | Ft_MF_Unk27) as u32;
const ftFx_MF_SpecialLw_Coll: u32 = ftCommon_GroundAirColl_MF | Ft_MF_KeepGfx as u32;

#[inline(always)]
unsafe fn fpp(gobj: *mut HSD_GObj) -> *mut Fighter {
    (*gobj).user_data as *mut Fighter
}
#[inline(always)]
unsafe fn da(fp: *mut Fighter) -> *const ftFox_DatAttrs {
    (*fp).dat_attrs as *const ftFox_DatAttrs
}

/// `fp->input.held_buttons[0] & HSD_PAD_B`.
#[inline(always)]
unsafe fn held_b(fp: *mut Fighter) -> bool {
    (*fp).input.held_buttons[0] as i32 & HSD_PAD_B != 0
}

#[inline(never)]
pub unsafe extern "C" fn cb_ftFx_SpecialLw_CreateLoopGFX(g: *mut HSD_GObj) {
    core::hint::black_box(0xB2E8EC8Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("cb_ftFx_SpecialLw_CreateLoopGFX");
    ftFx_SpecialLw_CreateLoopGFX(g);
}
#[inline(never)]
pub unsafe extern "C" fn cb_ftFx_SpecialLw_CreateStartGFX(g: *mut HSD_GObj) {
    core::hint::black_box(0xED31F92Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("cb_ftFx_SpecialLw_CreateStartGFX");
    ftFx_SpecialLw_CreateStartGFX(g);
}
#[inline(never)]
pub unsafe extern "C" fn cb_ftFx_SpecialLw_CreateReflectGFX(g: *mut HSD_GObj) {
    core::hint::black_box(0x92F9567Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("cb_ftFx_SpecialLw_CreateReflectGFX");
    ftFx_SpecialLw_CreateReflectGFX(g);
}
#[inline(never)]
pub unsafe extern "C" fn cb_ftFx_SpecialLwHit_Enter(g: *mut HSD_GObj) {
    core::hint::black_box(0x7E0E5BBCu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("cb_ftFx_SpecialLwHit_Enter");
    ftFx_SpecialLwHit_Enter(g);
}

/// Shared body of the three effect-spawning accessory callbacks.
unsafe fn create_gfx(gobj: *mut HSD_GObj, gfx_id: i32) {
    let fp = fpp(gobj);
    if (*fp).x2219_b0() == 0 {
        // fp->parts[FtPart_HipN].joint (no ftParts_GetBoneIndex remap in this TU)
        let joint = (*(*fp).parts.add(FtPart_HipN as usize)).joint;
        ext::efSync_Spawn(gfx_id, gobj, &[joint as *mut core::ffi::c_void]);
        (*fp).set_x2219_b0(1);
    }
    ext::Fighter_SetEffectHitlagCallbacks(fp);
    (*fp).accessory4_cb = None;
}

pub fn ftFx_SpecialLw_CreateLoopGFX(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLw_CreateLoopGFX");
    melee_core::referee_native!(ftFx_SpecialLw_CreateLoopGFX, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLw_CreateLoopGFX(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { create_gfx(gobj, 1160) }
}

/// Create Reflector Start GFX.
pub fn ftFx_SpecialLw_CreateStartGFX(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLw_CreateStartGFX");
    melee_core::referee_native!(ftFx_SpecialLw_CreateStartGFX, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLw_CreateStartGFX(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { create_gfx(gobj, 1161) }
}

pub fn ftFx_SpecialLw_CreateReflectGFX(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLw_CreateReflectGFX");
    melee_core::referee_native!(ftFx_SpecialLw_CreateReflectGFX, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLw_CreateReflectGFX(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { create_gfx(gobj, 1162) }
}

/// `ftFox_SpecialLw_SetVars` (static inline).
pub fn ftFox_SpecialLw_SetVars(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFox_SpecialLw_SetVars");
    unsafe {
        let fp = fpp(gobj);
        let da = da(fp);

        (*fp).mv.fx.SpecialLw.releaseLag = melee_core::ppc::fctiwz_f32((*da).x98_FOX_REFLECTOR_RELEASE_LAG);
        (*fp).mv.fx.SpecialLw.isRelease = 0;
        (*fp).cmd_vars[1] = 4;
        (*fp).mv.fx.SpecialLw.gravityDelay = (*da).xA4_FOX_REFLECTOR_GRAVITY_DELAY;
        (*fp).accessory4_cb = Some(cb_ftFx_SpecialLw_CreateStartGFX);
    }
}

pub fn ftFx_SpecialLw_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLw_Enter");
    melee_core::referee_native!(ftFx_SpecialLw_Enter, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLw_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    st::Fighter_ChangeMotionState(gobj, ftFx_MS_SpecialLwStart as i32, 0, 0.0, 1.0, 0.0, core::ptr::null_mut());
    st::ftAnim_8006EBA4(gobj);
    ftFox_SpecialLw_SetVars(gobj);
}

pub fn ftFx_SpecialAirLw_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLw_Enter");
    melee_core::referee_native!(ftFx_SpecialAirLw_Enter, [R(gobj, "HSD_GObj")], v, ftFx_SpecialAirLw_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let da = da(fp);

        (*fp).self_vel.y = 0.0;
        (*fp).self_vel.x /= (*da).xA8_FOX_REFLECTOR_MOMENTUM_PRESERVE_X;

        st::Fighter_ChangeMotionState(gobj, ftFx_MS_SpecialAirLwStart as i32, 0, 0.0, 1.0, 0.0, core::ptr::null_mut());
        st::ftAnim_8006EBA4(gobj);
        ftFox_SpecialLw_SetVars(gobj);
    }
}

/// `ftFx_SpecialLwLoop_Enter` (static): grounded Reflector Loop.
pub fn ftFx_SpecialLwLoop_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwLoop_Enter");
    melee_core::referee_native!(ftFx_SpecialLwLoop_Enter, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLwLoop_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    st::Fighter_ChangeMotionState(gobj, ftFx_MS_SpecialLwLoop as i32, Ft_MF_KeepGfx as u32, 0.0, 1.0, 0.0, core::ptr::null_mut());
    ftFx_SpecialLw_CreateReflectHit(gobj);
}

/// `ftFx_SpecialAirLwLoop_Enter` (static): aerial Reflector Loop.
pub fn ftFx_SpecialAirLwLoop_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwLoop_Enter");
    melee_core::referee_native!(ftFx_SpecialAirLwLoop_Enter, [R(gobj, "HSD_GObj")], v, ftFx_SpecialAirLwLoop_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    st::Fighter_ChangeMotionState(gobj, ftFx_MS_SpecialAirLwLoop as i32, Ft_MF_KeepGfx as u32, 0.0, 1.0, 0.0, core::ptr::null_mut());
    ftFx_SpecialLw_CreateReflectHit(gobj);
}

/// Start Anim (grounded and aerial are the same code in the C).
unsafe fn start_anim(gobj: *mut HSD_GObj) {
    let fp = fpp(gobj);
    if !held_b(fp) {
        (*fp).mv.fx.SpecialLw.isRelease = 1;
    }
    if st::ftAnim_IsFramesRemaining(gobj) == 0 {
        if (*fp).ground_or_air == GA_Ground {
            ftFx_SpecialLwLoop_Enter(gobj);
        } else {
            ftFx_SpecialAirLwLoop_Enter(gobj);
        }
        st::ftCommon_8007DB24(gobj);
        (*fp).accessory4_cb = Some(cb_ftFx_SpecialLw_CreateLoopGFX);
    }
}

pub fn ftFx_SpecialLwStart_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwStart_Anim");
    unsafe { start_anim(gobj) }
}

pub fn ftFx_SpecialAirLwStart_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwStart_Anim");
    unsafe { start_anim(gobj) }
}

pub fn ftFx_SpecialLwStart_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwStart_IASA");
    if ftFx_SpecialLwStart_CheckPass(gobj) {
        return;
    }
}

pub fn ftFx_SpecialLwStart_CheckPass(gobj: *mut HSD_GObj) -> bool {
    melee_core::ct!("ftFx_SpecialLwStart_CheckPass");
    melee_core::referee_native!(ftFx_SpecialLwStart_CheckPass, [R(gobj, "HSD_GObj")], i, ftFx_SpecialLwStart_CheckPass(gobj)); // referee: entry hook (gen_entry_hooks.py)
    if ext::ftCo_80099F1C(gobj) {
        ftFx_SpecialLwStart_Pass(gobj);
        return true;
    }
    false
}

pub fn ftFx_SpecialLwStart_Pass(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwStart_Pass");
    melee_core::referee_native!(ftFx_SpecialLwStart_Pass, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLwStart_Pass(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        ext::ftCo_8009A184(gobj, ftFx_MS_SpecialAirLwStart as i32, ftFx_MF_SpecialLw_Coll, (*fpp(gobj)).cur_anim_frame);
        ftFx_SpecialLw_CreateReflectHit(gobj);
    }
}

/// Gravity (after the delay) and quick air deceleration, shared by every aerial Reflector Phys.
unsafe fn air_lw_phys(fp: *mut Fighter) {
    let da = da(fp);
    if (*fp).mv.fx.SpecialLw.gravityDelay != 0 {
        (*fp).mv.fx.SpecialLw.gravityDelay -= 1;
    } else {
        fc::fall(&mut *fp, (*da).xAC_FOX_REFLECTOR_FALL_ACCEL, (*fp).co_attrs.terminal_velocity);
    }
    fc::calc_self_accel_deaccel_quick_air(&mut *fp);
}

pub fn ftFx_SpecialAirLwStart_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwStart_Phys");
    unsafe { air_lw_phys(fpp(gobj)) }
}

/// Loop Anim (grounded and aerial are the same code in the C).
unsafe fn loop_anim(gobj: *mut HSD_GObj) {
    let fp = fpp(gobj);
    if !held_b(fp) {
        (*fp).mv.fx.SpecialLw.isRelease = 1;
    }
    if (*fp).mv.fx.SpecialLw.releaseLag > 0 {
        (*fp).mv.fx.SpecialLw.releaseLag -= 1;
    }
    if (*fp).mv.fx.SpecialLw.releaseLag <= 0 && (*fp).mv.fx.SpecialLw.isRelease != 0 {
        if (*fp).ground_or_air == GA_Ground {
            ftFx_SpecialLwEnd_Enter(gobj);
            return;
        }
        ftFx_SpecialAirLwEnd_Enter(gobj);
    }
}

pub fn ftFx_SpecialLwLoop_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwLoop_Anim");
    unsafe { loop_anim(gobj) }
}

pub fn ftFx_SpecialAirLwLoop_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwLoop_Anim");
    unsafe { loop_anim(gobj) }
}

pub fn ftFx_SpecialLwLoop_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwLoop_IASA");
    if !ftFx_SpecialLwTurn_Check(gobj) && !ext::ftCo_Jump_CheckInput(gobj) {
        if ftFx_SpecialLwLoop_CheckPass(gobj) {
            return;
        }
    }
}

pub fn ftFx_SpecialAirLwLoop_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwLoop_IASA");
    if !ftFx_SpecialLwTurn_Check(gobj) && ext::ftCo_800CB870(gobj) {
        return;
    }
}

/// `ftFx_SpecialLwLoop_CheckPass` (static): drop through a platform during the loop.
pub fn ftFx_SpecialLwLoop_CheckPass(gobj: *mut HSD_GObj) -> bool {
    melee_core::ct!("ftFx_SpecialLwLoop_CheckPass");
    melee_core::referee_native!(ftFx_SpecialLwLoop_CheckPass, [R(gobj, "HSD_GObj")], i, ftFx_SpecialLwLoop_CheckPass(gobj)); // referee: entry hook (gen_entry_hooks.py)
    if ext::ftCo_80099F1C(gobj) {
        ftFx_SpecialLwLoop_Pass(gobj);
        return true;
    }
    false
}

/// `ftFx_SpecialLwLoop_Pass` (static).
pub fn ftFx_SpecialLwLoop_Pass(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwLoop_Pass");
    melee_core::referee_native!(ftFx_SpecialLwLoop_Pass, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLwLoop_Pass(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        ext::ftCo_8009A184(gobj, ftFx_MS_SpecialAirLwLoop as i32, ftFx_MF_SpecialLw_Coll, (*fpp(gobj)).cur_anim_frame);
        ftFx_SpecialLw_CreateReflectHit(gobj);
    }
}

/// `ftFox_SpecialLw_InlinePhys` (static inline).
pub fn ftFox_SpecialLw_InlinePhys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFox_SpecialLw_InlinePhys");
    unsafe { air_lw_phys(fpp(gobj)) }
}

pub fn ftFx_SpecialAirLwLoop_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwLoop_Phys");
    ftFox_SpecialLw_InlinePhys(gobj);
    st::ftColl_8007AEF8(gobj);
}

pub fn ftFx_SpecialLwLoop_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwLoop_Coll");
    if st::ft_80082708(gobj) == 0 {
        ftFx_SpecialLwLoop_GroundToAir(gobj);
    }
}

pub fn ftFx_SpecialAirLwLoop_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwLoop_Coll");
    if st::ft_80081D0C(gobj) != 0 {
        ftFx_SpecialAirLwLoop_AirToGround(gobj);
    }
}

/// `ftFx_SpecialLwLoop_GroundToAir` (static).
pub fn ftFx_SpecialLwLoop_GroundToAir(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwLoop_GroundToAir");
    melee_core::referee_native!(ftFx_SpecialLwLoop_GroundToAir, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLwLoop_GroundToAir(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        st::ftCommon_GroundToAirStateChange(gobj, &mut *fp, ftFx_MS_SpecialAirLwLoop as i32, ftFx_MF_SpecialLw_Coll);
        ftFx_SpecialLw_CreateReflectHit(gobj);
    }
}

/// `ftFx_SpecialAirLwLoop_AirToGround` (static).
pub fn ftFx_SpecialAirLwLoop_AirToGround(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwLoop_AirToGround");
    melee_core::referee_native!(ftFx_SpecialAirLwLoop_AirToGround, [R(gobj, "HSD_GObj")], v, ftFx_SpecialAirLwLoop_AirToGround(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        st::ftCommon_AirToGroundStateChange(gobj, &mut *fp, ftFx_MS_SpecialLwLoop as i32, ftFx_MF_SpecialLw_Coll);
        st::ftCommon_ClampAirDrift(&mut *fp);
        ftFx_SpecialLw_CreateReflectHit(gobj);
    }
}

/// `ftFx_SpecialLw_CreateReflectHit` (static): create the reflect bubble.
pub fn ftFx_SpecialLw_CreateReflectHit(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLw_CreateReflectHit");
    melee_core::referee_native!(ftFx_SpecialLw_CreateReflectHit, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLw_CreateReflectHit(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let da = (*fp).dat_attrs as *mut ftFox_DatAttrs;
        ext::ftColl_CreateReflectHit(gobj, &mut (*da).xB0_FOX_REFLECTOR_REFLECTION, Some(cb_ftFx_SpecialLwHit_Enter));
    }
}

/// Turn body shared by `ftFx_SpecialLw_Turn` and `ftFox_SpecialLw_Turn_Inline`.
unsafe fn turn_body(gobj: *mut HSD_GObj) {
    let fp = fpp(gobj);
    let da = da(fp);

    (*fp).mv.fx.SpecialLw.turnFrames -= 1;
    if (*fp).cmd_vars[0] == 0 && (*fp).mv.fx.SpecialLw.turnFrames as f32 <= (*da).x9C_FOX_REFLECTOR_TURN_FRAMES {
        (*fp).cmd_vars[0] = 1;
        (*fp).facing_dir = -(*fp).facing_dir;
    }
    // -(MTXDegToRad(180 / x9C) - ftPartGetRotZ(fp, 0)): the multiply-subtract is one fmadds.
    let deg = 180.0_f32 / (*da).x9C_FOX_REFLECTOR_TURN_FRAMES;
    let rz = ext::ftPartGetRotZ(fp, 0);
    ext::ftPartSetRotY(fp, 0, -fmadds(deg, 0.01745329252_f32, -rz));
}

/// `ftFx_SpecialLw_Turn` (static): Reflector Turn function.
pub fn ftFx_SpecialLw_Turn(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLw_Turn");
    melee_core::referee_native!(ftFx_SpecialLw_Turn, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLw_Turn(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { turn_body(gobj) }
}

/// `ftFox_SpecialLw_Turn_Inline` (static inline).
pub fn ftFox_SpecialLw_Turn_Inline(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFox_SpecialLw_Turn_Inline");
    unsafe { turn_body(gobj) }
}

/// Turn Anim (grounded and aerial are the same code in the C).
unsafe fn turn_anim(gobj: *mut HSD_GObj) {
    let fp = fpp(gobj);
    if !held_b(fp) {
        (*fp).mv.fx.SpecialLw.isRelease = 1;
    }
    if (*fp).mv.fx.SpecialLw.releaseLag > 0 {
        (*fp).mv.fx.SpecialLw.releaseLag -= 1;
    }
    ftFox_SpecialLw_Turn_Inline(gobj);
    if (*fp).mv.fx.SpecialLw.turnFrames <= 0 {
        ftFx_SpecialLwHit_Check(gobj);
    }
}

pub fn ftFx_SpecialLwTurn_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwTurn_Anim");
    unsafe { turn_anim(gobj) }
}

pub fn ftFx_SpecialAirLwTurn_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwTurn_Anim");
    unsafe { turn_anim(gobj) }
}

pub fn ftFx_SpecialAirLwTurn_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwTurn_Phys");
    unsafe { air_lw_phys(fpp(gobj)) };
    st::ftColl_8007AEF8(gobj);
}

/// `ftFox_SpecialLwTurn_SetVarAll` (static inline).
pub fn ftFox_SpecialLwTurn_SetVarAll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFox_SpecialLwTurn_SetVarAll");
    unsafe {
        let fp = fpp(gobj);
        let da = da(fp);
        (*fp).set_reflecting(1);
        (*fp).reflect_hit_cb = Some(cb_ftFx_SpecialLwHit_Enter);
        (*fp).mv.fx.SpecialLw.turnFrames = melee_core::ppc::fctiwz_f32((*da).x9C_FOX_REFLECTOR_TURN_FRAMES);
        (*fp).cmd_vars[0] = 0;
        ftFx_SpecialLw_Turn(gobj);
    }
}

/// Start a Reflector turn when the stick flips; true if it did.
pub fn ftFx_SpecialLwTurn_Check(gobj: *mut HSD_GObj) -> bool {
    melee_core::ct!("ftFx_SpecialLwTurn_Check");
    melee_core::referee_native!(ftFx_SpecialLwTurn_Check, [R(gobj, "HSD_GObj")], i, ftFx_SpecialLwTurn_Check(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        if ext::ftCo_800C97A8(gobj) {
            if (*fp).ground_or_air == GA_Ground {
                st::Fighter_ChangeMotionState(gobj, ftFx_MS_SpecialLwTurn as i32, Ft_MF_KeepGfx as u32, 0.0, 1.0, 0.0, core::ptr::null_mut());
                ftFox_SpecialLwTurn_SetVarAll(gobj);
            } else {
                st::Fighter_ChangeMotionState(gobj, ftFx_MS_SpecialAirLwTurn as i32, Ft_MF_KeepGfx as u32, 0.0, 1.0, 0.0, core::ptr::null_mut());
                ftFox_SpecialLwTurn_SetVarAll(gobj);
            }
            (*fp).accessory4_cb = Some(cb_ftFx_SpecialLw_CreateLoopGFX);
            return true;
        }
        false
    }
}

/// `ftFox_SpecialLwHit_CreateReflectInline` (static inline).
pub fn ftFox_SpecialLwHit_CreateReflectInline(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFox_SpecialLwHit_CreateReflectInline");
    ftFx_SpecialLw_CreateReflectHit(gobj);
}

/// After a hit: end the move if the button was released, else back to the loop.
pub fn ftFx_SpecialLwHit_Check(gobj: *mut HSD_GObj) -> bool {
    melee_core::ct!("ftFx_SpecialLwHit_Check");
    melee_core::referee_native!(ftFx_SpecialLwHit_Check, [R(gobj, "HSD_GObj")], i, ftFx_SpecialLwHit_Check(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        if (*fp).mv.fx.SpecialLw.releaseLag <= 0 && (*fp).mv.fx.SpecialLw.isRelease != 0 {
            if (*fp).ground_or_air == GA_Ground {
                ftFx_SpecialLwEnd_Enter(gobj);
            } else {
                ftFx_SpecialAirLwEnd_Enter(gobj);
            }
            return false;
        }
        if (*fp).ground_or_air == GA_Ground {
            st::Fighter_ChangeMotionState(gobj, ftFx_MS_SpecialLwLoop as i32, Ft_MF_KeepGfx as u32, 0.0, 1.0, 0.0, core::ptr::null_mut());
            ftFox_SpecialLwHit_CreateReflectInline(gobj);
        } else {
            st::Fighter_ChangeMotionState(gobj, ftFx_MS_SpecialAirLwLoop as i32, Ft_MF_KeepGfx as u32, 0.0, 1.0, 0.0, core::ptr::null_mut());
            ftFox_SpecialLwHit_CreateReflectInline(gobj);
        }
        true
    }
}

/// Hit Anim (grounded and aerial are the same code in the C).
unsafe fn hit_anim(gobj: *mut HSD_GObj) {
    let fp = fpp(gobj);
    if !held_b(fp) {
        (*fp).mv.fx.SpecialLw.isRelease = 1;
    }
    if (*fp).mv.fx.SpecialLw.releaseLag > 0 {
        (*fp).mv.fx.SpecialLw.releaseLag -= 1;
    }
    if st::ftAnim_IsFramesRemaining(gobj) == 0 && ftFx_SpecialLwHit_Check(gobj) {
        st::ftCommon_8007DB24(gobj);
        (*fp).accessory4_cb = Some(cb_ftFx_SpecialLw_CreateLoopGFX);
    }
}

pub fn ftFx_SpecialLwHit_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwHit_Anim");
    unsafe { hit_anim(gobj) }
}

pub fn ftFx_SpecialAirLwHit_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwHit_Anim");
    unsafe { hit_anim(gobj) }
}

pub fn ftFx_SpecialAirLwHit_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwHit_Phys");
    unsafe { air_lw_phys(fpp(gobj)) };
    st::ftColl_8007AEF8(gobj);
}

/// Reflect Hit motion state handler (the `reflect_hit_cb`).
pub fn ftFx_SpecialLwHit_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwHit_Enter");
    melee_core::referee_native!(ftFx_SpecialLwHit_Enter, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLwHit_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let mut sp14 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };

        (*fp).facing_dir = (*fp).ReflectAttr.x1A2C_reflectHitDirection;

        let bone = ext::ftParts_GetBoneIndex(fp, FtPart_HipN as i32);
        ext::lb_8000B1CC((*(*fp).parts.add(bone as usize)).joint, core::ptr::null(), &mut sp14);

        ext::lb_800119DC(&mut sp14, 120, 3.0, 0.1_f64 as f32, (core::f64::consts::PI / 3.0) as f32);

        let msid = if (*fp).ground_or_air == GA_Ground {
            ftFx_MS_SpecialLwHit
        } else {
            ftFx_MS_SpecialAirLwHit
        };

        st::Fighter_ChangeMotionState(gobj, msid as i32, 0, 0.0, 1.0, 0.0, core::ptr::null_mut());
        ftFx_SpecialLwHit_SetCall(gobj);

        (*fp).accessory4_cb = Some(cb_ftFx_SpecialLw_CreateReflectGFX);
    }
}

pub fn ftFx_SpecialAirLwEnd_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwEnd_Phys");
    unsafe { air_lw_phys(fpp(gobj)) }
}

// ---- folded from chars (consolidation step 20/21) ----
/// `ftFx_SpecialAirLwStart_IASA` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwStart_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwStart_IASA");
    unsafe {
        return;
    }
}

/// `ftFx_SpecialLwTurn_IASA` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwTurn_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwTurn_IASA");
    unsafe {
        return;
    }
}

/// `ftFx_SpecialAirLwTurn_IASA` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwTurn_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwTurn_IASA");
    unsafe {
        return;
    }
}

/// `ftFx_SpecialLwHit_IASA` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwHit_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwHit_IASA");
    unsafe {
        return;
    }
}

/// `ftFx_SpecialAirLwHit_IASA` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwHit_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwHit_IASA");
    unsafe {
        return;
    }
}

/// `ftFx_SpecialLwEnd_IASA` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwEnd_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwEnd_IASA");
    unsafe {
        return;
    }
}

/// `ftFx_SpecialAirLwEnd_IASA` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwEnd_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwEnd_IASA");
    unsafe {
        return;
    }
}

/// `ftFx_SpecialLwStart_Phys` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwStart_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwStart_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftFx_SpecialLwStart_GroundToAir` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwStart_GroundToAir(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwStart_GroundToAir");
    melee_core::referee_native!(ftFx_SpecialLwStart_GroundToAir, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLwStart_GroundToAir(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let fp = unsafe { &mut *((*gobj).user_data as *mut Fighter) };
    st::ftCommon_GroundToAirStateChange(gobj, fp, 365 /* ftFx_MS_SpecialAirLwStart */, 0xC4C5082u32 /* ftFx_MF_SpecialLw_Coll */);
}

/// `ftFx_SpecialLwEnd_Phys` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwEnd_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwEnd_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftFx_SpecialLwEnd_GroundToAir` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwEnd_GroundToAir(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwEnd_GroundToAir");
    melee_core::referee_native!(ftFx_SpecialLwEnd_GroundToAir, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLwEnd_GroundToAir(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let fp = unsafe { &mut *((*gobj).user_data as *mut Fighter) };
    st::ftCommon_GroundToAirStateChange(gobj, fp, 368 /* ftFx_MS_SpecialAirLwEnd */, 0x5000u32 /* ftFx_MF_SpecialLwEnd_Coll */);
}

/// `ftFx_SpecialLwEnd_Enter` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwEnd_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwEnd_Enter");
    melee_core::referee_native!(ftFx_SpecialLwEnd_Enter, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLwEnd_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    st::Fighter_ChangeMotionState(gobj, 363 /* ftFx_MS_SpecialLwEnd */, 0u32, 0.0_f32, 1.0_f32, 0.0_f32, core::ptr::null_mut());
}

/// `ftFx_SpecialAirLwEnd_Enter` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwEnd_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwEnd_Enter");
    melee_core::referee_native!(ftFx_SpecialAirLwEnd_Enter, [R(gobj, "HSD_GObj")], v, ftFx_SpecialAirLwEnd_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    st::Fighter_ChangeMotionState(gobj, 368 /* ftFx_MS_SpecialAirLwEnd */, 0u32, 0.0_f32, 1.0_f32, 0.0_f32, core::ptr::null_mut());
}

/// `ftFx_SpecialLwStart_Coll` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwStart_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwStart_Coll");
    unsafe {
        if st::ft_80082708(gobj) == 0 /* false */ {
            crate::chars::r2::ftFox::ftfoxspeciallw::ftFx_SpecialLwStart_GroundToAir(gobj);
        }
    }
}

/// `ftFx_SpecialLwTurn_Coll` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwTurn_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwTurn_Coll");
    unsafe {
        if st::ft_80082708(gobj) == 0 /* false */ {
            crate::chars::r3::ftFox::ftfoxspeciallw::ftFx_SpecialLwTurn_GroundToAir(gobj);
        }
    }
}

/// `ftFox_SpecialLw_SetReflectVars` (static) (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFox_SpecialLw_SetReflectVars(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFox_SpecialLw_SetReflectVars");
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        (*fp).set_reflecting(1);
        (*fp).reflect_hit_cb = Some(crate::chars::cb::ftfoxspeciallw__ftFx_SpecialLwHit_Enter);
    }
}

/// `ftFx_SpecialLwTurn_GroundToAir` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwTurn_GroundToAir(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwTurn_GroundToAir");
    melee_core::referee_native!(ftFx_SpecialLwTurn_GroundToAir, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLwTurn_GroundToAir(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftCommon_GroundToAirStateChange(gobj, &mut *fp, 369 /* ftFx_MS_SpecialAirLwTurn */, 0xC4C5082u32 /* ftFx_MF_SpecialLw_Coll */);
        crate::chars::r3::ftFox::ftfoxspeciallw::ftFox_SpecialLw_SetReflectVars(gobj);
    }
}

/// `ftFx_SpecialLwHit_Coll` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwHit_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwHit_Coll");
    unsafe {
        if st::ft_80082708(gobj) == 0 {
            crate::chars::r3::ftFox::ftfoxspeciallw::ftFx_SpecialLwHit_GroundToAir(gobj);
        }
    }
}

/// `ftFx_SpecialLwHit_GroundToAir` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwHit_GroundToAir(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwHit_GroundToAir");
    melee_core::referee_native!(ftFx_SpecialLwHit_GroundToAir, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLwHit_GroundToAir(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftCommon_GroundToAirStateChange(gobj, &mut *fp, 367 /* ftFx_MS_SpecialAirLwHit */, 0xC4C5082u32 /* ftFx_MF_SpecialLw_Coll */);
        crate::chars::r3::ftFox::ftfoxspeciallw::ftFx_SpecialLwHit_SetCall(gobj);
    }
}

/// `ftFx_SpecialLwHit_SetCall` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwHit_SetCall(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwHit_SetCall");
    melee_core::referee_native!(ftFx_SpecialLwHit_SetCall, [R(gobj, "HSD_GObj")], v, ftFx_SpecialLwHit_SetCall(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        (*fp).set_reflecting(1);
        (*fp).reflect_hit_cb = Some(crate::chars::cb::ftfoxspeciallw__ftFx_SpecialLwHit_Enter);
    }
}

/// `ftFx_SpecialLwEnd_Coll` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwEnd_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwEnd_Coll");
    unsafe {
        if st::ft_80082708(gobj) == 0 /* false */ {
            crate::chars::r2::ftFox::ftfoxspeciallw::ftFx_SpecialLwEnd_GroundToAir(gobj);
        }
    }
}

/// `ftFx_SpecialLwEnd_Anim` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwEnd_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwEnd_Anim");
    unsafe {
        if (st::ftAnim_IsFramesRemaining(gobj) == 0) {
            st::ftCommon_8007DB24(gobj);
            st::ftCommon_8007D92C(gobj);
        }
    }
}

/// `ftFx_SpecialAirLwEnd_Anim` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwEnd_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwEnd_Anim");
    unsafe {
        if (st::ftAnim_IsFramesRemaining(gobj) == 0) {
            st::ftCommon_8007DB24(gobj);
            st::ftCommon_8007D92C(gobj);
        }
    }
}

/// `ftFx_SpecialAirLwStart_Coll` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwStart_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwStart_Coll");
    unsafe {
        if (st::ft_80081D0C(gobj) != 0 /* false */) {
            crate::chars::r6::ftFox::ftfoxspeciallw::ftFx_SpecialAirLwStart_AirToGround(gobj);
        }
    }
}

/// `ftFx_SpecialAirLwStart_AirToGround` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwStart_AirToGround(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwStart_AirToGround");
    melee_core::referee_native!(ftFx_SpecialAirLwStart_AirToGround, [R(gobj, "HSD_GObj")], v, ftFx_SpecialAirLwStart_AirToGround(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftCommon_AirToGroundStateChange(gobj, &mut *fp, 360 /* ftFx_MS_SpecialLwStart */, 0xC4C5082u32 /* ftFx_MF_SpecialLw_Coll */);
        st::ftCommon_ClampAirDrift(&mut *fp);
    }
}

/// `ftFx_SpecialLwLoop_Phys` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwLoop_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwLoop_Phys");
    unsafe {
        st::ft_80084F3C(gobj);
        st::ftColl_8007AEF8(gobj);
    }
}

/// `ftFx_SpecialLwTurn_Phys` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwTurn_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwTurn_Phys");
    unsafe {
        st::ft_80084F3C(gobj);
        st::ftColl_8007AEF8(gobj);
    }
}

/// `ftFx_SpecialAirLwTurn_Coll` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwTurn_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwTurn_Coll");
    unsafe {
        if (st::ft_80081D0C(gobj) != 0 /* false */) {
            crate::chars::r6::ftFox::ftfoxspeciallw::ftFx_SpecialAirLwTurn_GroundToAir(gobj);
        }
    }
}

/// `ftFx_SpecialAirLwTurn_GroundToAir` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwTurn_GroundToAir(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwTurn_GroundToAir");
    melee_core::referee_native!(ftFx_SpecialAirLwTurn_GroundToAir, [R(gobj, "HSD_GObj")], v, ftFx_SpecialAirLwTurn_GroundToAir(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftCommon_AirToGroundStateChange(gobj, &mut *fp, 364 /* ftFx_MS_SpecialLwTurn */, 0xC4C5082u32 /* ftFx_MF_SpecialLw_Coll */);
        st::ftCommon_ClampAirDrift(&mut *fp);
        crate::chars::r3::ftFox::ftfoxspeciallw::ftFox_SpecialLw_SetReflectVars(gobj);
    }
}

/// `ftFx_SpecialLwHit_Phys` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialLwHit_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialLwHit_Phys");
    unsafe {
        st::ft_80084F3C(gobj);
        st::ftColl_8007AEF8(gobj);
    }
}

/// `ftFx_SpecialAirLwHit_Coll` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwHit_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwHit_Coll");
    unsafe {
        if (st::ft_80081D0C(gobj) != 0) {
            crate::chars::r6::ftFox::ftfoxspeciallw::ftFx_SpecialAirLwHit_AirToGround(gobj);
        }
    }
}

/// `ftFx_SpecialAirLwHit_AirToGround` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwHit_AirToGround(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwHit_AirToGround");
    melee_core::referee_native!(ftFx_SpecialAirLwHit_AirToGround, [R(gobj, "HSD_GObj")], v, ftFx_SpecialAirLwHit_AirToGround(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftCommon_AirToGroundStateChange(gobj, &mut *fp, 362 /* ftFx_MS_SpecialLwHit */, 0xC4C5082u32 /* ftFx_MF_SpecialLw_Coll */);
        st::ftCommon_ClampAirDrift(&mut *fp);
        crate::chars::r3::ftFox::ftfoxspeciallw::ftFx_SpecialLwHit_SetCall(gobj);
    }
}

/// `ftFx_SpecialAirLwEnd_Coll` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwEnd_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwEnd_Coll");
    unsafe {
        if (st::ft_80081D0C(gobj) != 0 /* false */) {
            crate::chars::r6::ftFox::ftfoxspeciallw::ftFx_SpecialAirLwEnd_AirToGround(gobj);
        }
    }
}

/// `ftFx_SpecialAirLwEnd_AirToGround` (src/melee/ft/kinds/ftFox/ftfoxspeciallw.c).
pub fn ftFx_SpecialAirLwEnd_AirToGround(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftFx_SpecialAirLwEnd_AirToGround");
    melee_core::referee_native!(ftFx_SpecialAirLwEnd_AirToGround, [R(gobj, "HSD_GObj")], v, ftFx_SpecialAirLwEnd_AirToGround(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftCommon_AirToGroundStateChange(gobj, &mut *fp, 363 /* ftFx_MS_SpecialLwEnd */, 0x5000u32 /* ftFx_MF_SpecialLwEnd_Coll */);
        st::ftCommon_ClampAirDrift(&mut *fp);
    }
}
