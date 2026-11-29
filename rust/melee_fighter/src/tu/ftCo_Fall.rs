#![allow(non_snake_case, unused_unsafe)]
//! Native port of src/melee/ft/kinds/ftCommon/ftCo_Fall.c. Every function of the TU (the static
//! inline `ftCo_Fall_inline` too); calls out of it go through `ext`.
//! One fused site: ftCo_Fall_Anim_Inner `*mv_x4 += x448 * (var_f0 - *mv_x4)` -> `fmadds`.
//! Checked against the C (whole TU, shipping contraction) by tests/tu_ftCo_Fall.rs.
use crate::types::*;
use melee_core::fp::fmadds;

pub type G = *mut HSD_GObj;

#[inline(always)]
fn fp<'a>(g: G) -> &'a mut Fighter {
    unsafe { &mut *((*g).user_data as *mut Fighter) }
}
#[inline(always)]
fn cd() -> &'static ftCommonData {
    crate::hooks::common_data()
}
#[inline(always)]
fn abs_c(x: f32) -> f32 {
    if x < 0.0 { -x } else { x }
}

/// Calls out of the TU. `hook::<name>` overrides; unset = the port, or a TODO panic.
pub mod ext {
    #[allow(unused_imports)]
    use super::*;
    macro_rules! ext_fns {
        ($($name:ident($($a:ident: $t:ty),*) $(-> $r:ty)? = $def:expr;)*) => {
            pub mod hook {
                #[allow(unused_imports)] use super::*;
                $( #[allow(non_upper_case_globals)] pub static mut $name: Option<fn($($t),*) $(-> $r)?> = None; )*
            }
            $( #[allow(non_snake_case)] pub fn $name($($a: $t),*) $(-> $r)? {
                match unsafe { hook::$name } { Some(f) => f($($a),*), None => ($def)($($a),*) }
            } )*
        };
    }
    ext_fns! {
        ftCo_80090780(g: G) = |g: G| { unsafe { crate::tu::ftCo_DamageFall::ftCo_80090780(g as _); } };
        ftCo_800C5240(g: G) -> bool = |g: G| -> bool { unsafe { crate::tu::ftCo_HammerWait::ftCo_800C5240(g as _) as _ } };
        ftCo_800C5D34(g: G) = |g: G| { unsafe { crate::tu::ftCo_HammerFall::ftCo_800C5D34(g as _); } };
        ftLib_GetKind(g: G) -> u32 = |_| todo!("ftLib_GetKind: installed by melee_link");
        ftMh_MS_389_80151018(g: G) = |_| todo!("TODO(port) ftMh_MS_389_80151018 (ftmasterhand)");
        ftCh_GrabUnk1_8015BC88(g: G) = |_| todo!("TODO(port) ftCh_GrabUnk1_8015BC88 (ftcrazyhand)");
        Fighter_ChangeMotionState(g: G, msid: i32, flags: u32, start: f32, speed: f32, blend: f32, other: G) = |g: G, msid: i32, flags: u32, start: f32, speed: f32, blend: f32, other: G| { unsafe { crate::tu::fighter::Fighter_ChangeMotionState(g as _, msid as _, flags as _, start as _, speed as _, blend as _, other as _); } };
        ftCommon_ClampAirDrift(fp: &mut Fighter) = crate::ftcommon::clamp_air_drift;
        ftCommon_8007D5D4(fp: &mut Fighter) = crate::ftcommon2::ftcommon_8007d5d4;
        HSD_JObjAnimAll(j: *mut HSD_JObj) = |a0| unsafe { melee_runtime::tu::jobj_ptr::HSD_JObjAnimAll(a0 as _) };
        ftAnim_8006FE9C(fp: &mut Fighter, part: u32, a: f32, b: f32) = |fp: &mut Fighter, part: u32, a: f32, b: f32| { unsafe { crate::tu::ftanim::ftAnim_8006FE9C(fp as _, part as _, a as _, b as _); } };
        ftAnim_8006FF74(fp: &mut Fighter, part: u32) = |fp: &mut Fighter, part: u32| { unsafe { crate::tu::ftanim::ftAnim_8006FF74(fp as _, part as _); } };
        ftAnim_8006EDD0(fp: &mut Fighter, smid: i32, frame: f32, rate: f32) = |fp: &mut Fighter, smid: i32, frame: f32, rate: f32| { unsafe { crate::tu::ftanim::ftAnim_8006EDD0(fp as _, smid as _, frame as _, rate as _); } };
        ftCo_SpecialAir_CheckInput(g: G) -> bool = |g: G| -> bool { unsafe { crate::tu::ftCo_SpecialAir::ftCo_SpecialAir_CheckInput(g as _) as _ } };
        ftCo_80095328(g: G, b: *mut bool) -> bool = |g: G, b: *mut bool| -> bool { unsafe { crate::tu::ftCo_ItemThrow::ftCo_80095328(g as _, b as _) as _ } };
        ftCo_800D7100(g: G) -> bool = crate::tu::ftCo_Attack100::ftCo_800D7100;
        ftCo_800C3B10(g: G) -> bool = |g: G| -> bool { unsafe { crate::tu::ftco_aircatch::ftco_800c3b10(g as _) as _ } };
        ftCo_80099A58(g: G) -> bool = crate::tu::ftCo_EscapeAir::ftCo_80099A58;
        ftCo_AttackAir_CheckItemThrowInput(g: G) -> bool = |g: G| -> bool { unsafe { crate::tu::ftCo_AttackAir::ftCo_AttackAir_CheckItemThrowInput(g as _) as _ } };
        ftCo_800D705C(g: G) -> bool = crate::tu::ftCo_Attack100::ftCo_800D705C;
        ftCo_800CEE70(g: G) -> bool = |g: G| -> bool { unsafe { crate::tu::ftCo_ItemParasolOpen::ftCo_800CEE70(g as _) as _ } };
        ftPe_8011BA54(g: G) -> bool = |_| todo!("TODO(port) ftPe_8011BA54 (ftpeachfloat.c)");
        ftCo_800CB870(g: G) -> bool = |g: G| -> bool { unsafe { crate::tu::ftCo_JumpAerial::ftCo_800CB870(g as _) as _ } };
        ftPe_8011BAD8(g: G) -> bool = |_| todo!("TODO(port) ftPe_8011BAD8 (ftpeachfloat.c)");
        ft_80084DB0(g: G) = crate::ft084e::ft_80084db0;
        ft_800831CC(g: G, a: unsafe extern "C" fn(G, isize) -> bool, b: HSD_GObjEvent) = |g: G, a: unsafe extern "C" fn(G, isize) -> bool, b: HSD_GObjEvent| { unsafe { let _ = crate::bridge::with_coll_ev(a, b, |a, b| crate::tu::ft_081b::ft_800831cc(g as _, a, b)); } };
    }
    /// Address-taken only (passed to `ft_800831CC`); not called from this TU.
    pub extern "C" fn ft_80082B1C(_g: G) {
        { unsafe { crate::tu::ft_081b::ft_80082b1c(_g as _); } return; }
    }
}

/// static inline `ftCo_Fall_inline`.
pub fn ftCo_Fall_inline(g: G) -> bool {
    melee_core::ct!("ftCo_Fall_inline");
    if fp(g).stamina_dead() != 0 {
        ext::ftCo_80090780(g);
        return true;
    }
    if ext::ftCo_800C5240(g) {
        ext::ftCo_800C5D34(g);
        return true;
    }
    false
}

pub fn ftCo_Fall_Enter(g: G) {
    melee_core::ct!("ftCo_Fall_Enter");
    melee_core::referee_native!(ftCo_Fall_Enter, [R(g, "HSD_GObj")], v, ftCo_Fall_Enter(g)); // referee: entry hook (gen_entry_hooks.py)
    // mod host site (hooks-v1 0x800CC730, melee_core::modhook): one None check when no mod hooks it
    melee_core::mod_hook!(0x800CC730, [melee_core::modhook::Arg::Fighter(g as _)], ftCo_Fall_Enter__orig(g));
    #[allow(unused_unsafe)] unsafe { ftCo_Fall_Enter__orig(g) }
}

fn ftCo_Fall_Enter__orig(g: G) {
    if ext::ftLib_GetKind(g) == Ft_Kind_MasterH {
        ext::ftMh_MS_389_80151018(g);
        return;
    }
    if ext::ftLib_GetKind(g) == Ft_Kind_CrezyH {
        ext::ftCh_GrabUnk1_8015BC88(g);
        return;
    }
    if !ftCo_Fall_inline(g) {
        ext::Fighter_ChangeMotionState(g, ftCo_MS_Fall, Ft_MF_KeepFastFall, 0.0, 1.0, 0.0, core::ptr::null_mut());
        ext::ftCommon_ClampAirDrift(fp(g));
        let f = fp(g);
        unsafe {
            f.mv.co.fall.smid = ftCo_SM_Fall;
            f.mv.co.fall.x4 = 0.0;
        }
        if f.ground_or_air == GA_Ground {
            ext::ftCommon_8007D5D4(f);
        }
    }
}

pub fn ftCo_Fall_Enter_YoshiEgg(g: G) {
    melee_core::ct!("ftCo_Fall_Enter_YoshiEgg");
    melee_core::referee_native!(ftCo_Fall_Enter_YoshiEgg, [R(g, "HSD_GObj")], v, ftCo_Fall_Enter_YoshiEgg(g)); // referee: entry hook (gen_entry_hooks.py)
    if !ftCo_Fall_inline(g) {
        ext::Fighter_ChangeMotionState(g, ftCo_MS_Fall, Ft_MF_Unk06, 0.0, 1.0, -1.0, core::ptr::null_mut());
        let f = fp(g);
        unsafe {
            f.mv.co.fall.smid = ftCo_SM_Fall;
            f.mv.co.fall.x4 = 0.0;
        }
    }
}

pub fn ftCo_Fall_Enter_YoshiEgg_Kirby(g: G) {
    melee_core::ct!("ftCo_Fall_Enter_YoshiEgg_Kirby");
    melee_core::referee_native!(ftCo_Fall_Enter_YoshiEgg_Kirby, [R(g, "HSD_GObj")], v, ftCo_Fall_Enter_YoshiEgg_Kirby(g)); // referee: entry hook (gen_entry_hooks.py)
    ftCo_Fall_Enter_YoshiEgg(g);
}

pub fn ftCo_800CC988(g: G, arg1: f32) {
    melee_core::ct!("ftCo_800CC988");
    melee_core::referee_native!(ftCo_800CC988, [R(g, "HSD_GObj"), F(arg1)], v, ftCo_800CC988(g, arg1)); // referee: entry hook (gen_entry_hooks.py)
    if arg1 != 0.0 {
        ext::HSD_JObjAnimAll(fp(g).x8AC_animSkeleton);
        if arg1 != 1.0 {
            ext::ftAnim_8006FE9C(fp(g), FtPart_TransN, arg1, 1.0 - arg1);
        } else {
            ext::ftAnim_8006FF74(fp(g), FtPart_TransN);
        }
    }
}

pub fn ftCo_Fall_Anim(g: G) {
    melee_core::ct!("ftCo_Fall_Anim");
    let f = fp(g);
    if f.is_sandbag() == 0 {
        let p = unsafe { core::ptr::addr_of_mut!(f.mv.co.fall.x4) };
        ftCo_Fall_Anim_Inner(g, p, ftCo_SM_Fall, ftCo_SM_FallF, ftCo_SM_FallB);
        ftCo_800CC988(g, unsafe { fp(g).mv.co.fall.x4 });
    }
}

pub fn ftCo_Fall_IASA_Inner(g: G) -> bool {
    melee_core::ct!("ftCo_Fall_IASA_Inner");
    melee_core::referee_native!(ftCo_Fall_IASA_Inner, [R(g, "HSD_GObj")], i, ftCo_Fall_IASA_Inner(g)); // referee: entry hook (gen_entry_hooks.py)
    ext::ftCo_SpecialAir_CheckInput(g)
        || ext::ftCo_80095328(g, core::ptr::null_mut())
        || ext::ftCo_800D7100(g)
        || ext::ftCo_800C3B10(g)
        || ext::ftCo_80099A58(g)
        || ext::ftCo_AttackAir_CheckItemThrowInput(g)
        || ext::ftCo_800D705C(g)
        || ext::ftCo_800CEE70(g)
        || ext::ftPe_8011BA54(g)
        || ext::ftCo_800CB870(g)
        || ext::ftPe_8011BAD8(g)
}

/// `mv_x4` points into the fighter's motion vars (raw: it aliases `fp->mv`).
pub fn ftCo_Fall_Anim_Inner(g: G, mv_x4: *mut f32, neutral_smid: i32, forwards_smid: i32, backwards_smid: i32) {
    melee_core::ct!("ftCo_Fall_Anim_Inner");
    melee_core::referee_native!(ftCo_Fall_Anim_Inner, [R(g, "HSD_GObj"), P(mv_x4, 4), I(neutral_smid), I(forwards_smid), I(backwards_smid)], v, ftCo_Fall_Anim_Inner(g, mv_x4, neutral_smid, forwards_smid, backwards_smid)); // referee: entry hook (gen_entry_hooks.py)
    let f = fp(g);
    let c = cd();
    let mut frac = f.self_vel.x / f.co_attrs.air_drift_max;
    if frac > 1.0 {
        frac = 1.0;
    } else if frac < -1.0 {
        frac = -1.0;
    }
    let frac_abs = abs_c(frac);
    let (smid, var_f0) = if frac_abs > c.x444 {
        let s = if frac * f.facing_dir > 0.0 { forwards_smid } else { backwards_smid };
        (s, (frac_abs - c.x444) / (1.0 - c.x444))
    } else {
        (neutral_smid, 0.0)
    };
    unsafe {
        *mv_x4 = fmadds(c.x448, var_f0 - *mv_x4, *mv_x4);
        if *mv_x4 != 0.0 && smid != fp(g).mv.co.fall.smid {
            let f = fp(g);
            let frame = f.cur_anim_frame;
            ext::ftAnim_8006EDD0(f, smid, frame, 1.0);
            ext::HSD_JObjAnimAll(fp(g).x8AC_animSkeleton);
            let v = *mv_x4;
            if v != 1.0 {
                ext::ftAnim_8006FE9C(fp(g), FtPart_TransN, v, 1.0 - v);
            } else {
                ext::ftAnim_8006FF74(fp(g), FtPart_TransN);
            }
            fp(g).mv.co.fall.smid = smid;
        }
    }
}

pub fn ftCo_Fall_IASA(g: G) {
    melee_core::ct!("ftCo_Fall_IASA");
    melee_core::referee_native!(ftCo_Fall_IASA, [R(g, "HSD_GObj")], v, ftCo_Fall_IASA(g));
    ftCo_Fall_IASA_Inner(g);
}

pub fn ftCo_Fall_Phys(g: G) {
    melee_core::ct!("ftCo_Fall_Phys");
    melee_core::referee_native!(ftCo_Fall_Phys, [R(g, "HSD_GObj")], v, ftCo_Fall_Phys(g));
    ext::ft_80084DB0(g);
}

pub fn ftCo_Fall_Coll(g: G) {
    melee_core::ct!("ftCo_Fall_Coll");
    ext::ft_800831CC(g, crate::tu::ftCo_FallSpecial::ftCo_80096CC8, Some(ext::ft_80082B1C));
}
