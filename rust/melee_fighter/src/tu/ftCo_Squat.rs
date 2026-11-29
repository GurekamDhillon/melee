#![allow(non_snake_case, non_upper_case_globals)]
//! Native port of src/melee/ft/kinds/ftCommon/ftCo_Squat.c (crouch entry and the Squat state).
//! No fused sites. Calls out of the TU go through `ext` (unported ones panic until rewired;
//! ported ones default to the port). Checked against the C (whole TU, shipping contraction) by
//! tests/tu_ftCo_Squat.rs.
use crate::types::*;

pub type G = *mut HSD_GObj;

#[inline(always)]
fn fp<'a>(g: G) -> &'a mut Fighter {
    unsafe { &mut *((*g).user_data as *mut Fighter) }
}
#[inline(always)]
fn cd() -> &'static ftCommonData {
    crate::hooks::common_data()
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
        Fighter_ChangeMotionState(g: G, msid: i32, flags: u32, start: f32, speed: f32, blend: f32, other: G) = |g: G, msid: i32, flags: u32, start: f32, speed: f32, blend: f32, other: G| { unsafe { crate::tu::fighter::Fighter_ChangeMotionState(g as _, msid as _, flags as _, start as _, speed as _, blend as _, other as _); } };
        ftAnim_8006EBA4(g: G) = |g: G| { unsafe { crate::tu::ftanim::ftAnim_8006EBA4(g as _); } };
        ftCommon_8007EFC0(f: &mut Fighter, val: u32) = |a0, a1| crate::tu::ftcommon::ftcommon_8007efc0(a0, a1);
        ftAnim_IsFramesRemaining(g: G) -> bool = crate::hooks::ftanim_is_frames_remaining;
        ftCo_800D638C(g: G) = crate::tu::ftCo_SquatWait::ftCo_800D638C;
        mpColl_IsOnPlatform(coll: &mut CollData) -> bool = |coll: &mut CollData| -> bool { unsafe { (melee_world::tu::mpcoll::mpColl_IsOnPlatform(coll as *mut _ as *mut _) != 0 as _) } };
        ftCo_8009A228(g: G) = |g: G| { unsafe { crate::tu::ftCo_Pass::ftCo_8009A228(g as _); } };
        ftCo_SpecialS_CheckInput(g: G) -> bool = crate::tu::ftCo_SpecialS::ftCo_SpecialS_CheckInput;
        ftCo_Attack100_CheckInput(g: G) -> bool = crate::tu::ftCo_Attack100::ftCo_Attack100_CheckInput;
        ftCo_800D6824(g: G) -> bool = crate::tu::ftCo_Attack100::ftCo_800D6824;
        ftCo_800D68C0(g: G) -> bool = crate::tu::ftCo_Attack100::ftCo_800D68C0;
        ftCo_Catch_CheckInput(g: G) -> bool = crate::tu::ftCo_Catch::ftCo_Catch_CheckInput;
        ftCo_AttackS4_CheckInput(g: G) -> bool = crate::tu::ftCo_AttackS4::ftCo_AttackS4_CheckInput;
        ftCo_AttackHi4_CheckInput(g: G) -> bool = crate::tu::ftCo_AttackHi4::ftCo_AttackHi4_CheckInput;
        ftCo_AttackLw4_CheckInput(g: G) -> bool = crate::tu::ftCo_AttackLw4::ftCo_AttackLw4_CheckInput;
        ftCo_AttackS3_CheckInput(g: G) -> bool = crate::tu::ftCo_AttackS3::ftCo_AttackS3_CheckInput;
        ftCo_AttackHi3_CheckInput(g: G) -> bool = crate::tu::ftCo_AttackHi3::ftCo_AttackHi3_CheckInput;
        ftCo_AttackLw3_CheckInput(g: G) -> bool = crate::tu::ftCo_AttackLw3::ftCo_AttackLw3_CheckInput;
        ftCo_Attack1_CheckInput(g: G) -> bool = crate::tu::ftCo_Attack1::ftCo_Attack1_CheckInput;
        ftCo_80091A4C(g: G) -> bool = |g: G| -> bool { unsafe { crate::tu::ftCo_Guard::ftCo_80091A4C(g as _) as _ } };
        ftCo_800DE9D8(g: G) -> bool = crate::tu::ftCo_AppealS::ftCo_800DE9D8;
        ftCo_Jump_CheckInput(g: G) -> bool = crate::tu::ftCo_Jump::ftCo_Jump_CheckInput;
        ftCo_80099F9C(g: G) -> bool = |g: G| -> bool { unsafe { crate::tu::ftCo_Pass::ftCo_80099F9C(g as _) as _ } };
        ft_80084F3C(g: G) = |a0| crate::tu::ft_084e::ft_80084f3c(a0);
        ft_80083F88(g: G) = |g: G| { unsafe { crate::tu::ft_081b::ft_80083f88(g as _); } };
    }
}

pub fn ftCo_Squat_CheckInput(g: G) -> bool {
    melee_core::ct!("ftCo_Squat_CheckInput");
    melee_core::referee_native!(ftCo_Squat_CheckInput, [R(g, "HSD_GObj")], i, ftCo_Squat_CheckInput(g)); // referee: entry hook (gen_entry_hooks.py)
    fp(g).input.lstick[0].y < -cd().x90
}

pub fn fn_800D5F84(g: G) -> bool {
    melee_core::ct!("fn_800D5F84");
    melee_core::referee_native!(fn_800D5F84, [R(g, "HSD_GObj")], i, fn_800D5F84(g)); // referee: entry hook (gen_entry_hooks.py)
    ftCo_Squat_CheckInput(g)
}

pub fn ftCo_800D5FB0(g: G) -> bool {
    melee_core::ct!("ftCo_800D5FB0");
    melee_core::referee_native!(ftCo_800D5FB0, [R(g, "HSD_GObj")], i, ftCo_800D5FB0(g)); // referee: entry hook (gen_entry_hooks.py)
    if ftCo_Squat_CheckInput(g) {
        ftCo_Squat_Enter(g);
        return true;
    }
    false
}

/// static `ftCo_Squat_Enter`.
pub fn ftCo_Squat_Enter(g: G) {
    melee_core::ct!("ftCo_Squat_Enter");
    melee_core::referee_native!(ftCo_Squat_Enter, [R(g, "HSD_GObj")], v, ftCo_Squat_Enter(g)); // referee: entry hook (gen_entry_hooks.py)
    // mod host site (hooks-v1 0x800D600C, melee_core::modhook): one None check when no mod hooks it
    melee_core::mod_hook!(0x800D600C, [melee_core::modhook::Arg::Fighter(g as _)], ftCo_Squat_Enter__orig(g));
    #[allow(unused_unsafe)] unsafe { ftCo_Squat_Enter__orig(g) }
}

fn ftCo_Squat_Enter__orig(g: G) {
    ext::Fighter_ChangeMotionState(g, ftCo_MS_Squat as i32, Ft_MF_None as u32, 0.0, 1.0, 0.0, core::ptr::null_mut());
    ext::ftAnim_8006EBA4(g);
    let f = fp(g);
    f.mv.co.squat.x0 = 0;
    ext::ftCommon_8007EFC0(f, cd().x5F0);
}

pub fn ftCo_Squat_Anim(g: G) {
    melee_core::ct!("ftCo_Squat_Anim");
    if !ext::ftAnim_IsFramesRemaining(g) {
        ext::ftCo_800D638C(g);
    }
}

/// static inline `ftCo_Squat_IASA_inline`.
fn ftCo_Squat_IASA_inline(g: G) -> bool {
    let f = fp(g);
    unsafe {
        if f.mv.co.squat.x0 != 0 && f.mv.co.squat.x4 != 0.0 {
            f.mv.co.squat.x4 -= 1.0;
            if f.mv.co.squat.x4 == 0.0 && ext::mpColl_IsOnPlatform(&mut f.coll_data) {
                ext::ftCo_8009A228(g);
                return true;
            }
        }
    }
    false
}

pub fn ftCo_Squat_IASA(g: G) {
    melee_core::ct!("ftCo_Squat_IASA");
    melee_core::referee_native!(ftCo_Squat_IASA, [R(g, "HSD_GObj")], v, ftCo_Squat_IASA(g));
    let _ = ext::ftCo_SpecialS_CheckInput(g)
        || ext::ftCo_Attack100_CheckInput(g)
        || ext::ftCo_800D6824(g)
        || ext::ftCo_800D68C0(g)
        || ext::ftCo_Catch_CheckInput(g)
        || ext::ftCo_AttackS4_CheckInput(g)
        || ext::ftCo_AttackHi4_CheckInput(g)
        || ext::ftCo_AttackLw4_CheckInput(g)
        || ext::ftCo_AttackS3_CheckInput(g)
        || ext::ftCo_AttackHi3_CheckInput(g)
        || ext::ftCo_AttackLw3_CheckInput(g)
        || ext::ftCo_Attack1_CheckInput(g)
        || ext::ftCo_80091A4C(g)
        || ext::ftCo_800DE9D8(g)
        || ext::ftCo_Jump_CheckInput(g)
        || ext::ftCo_80099F9C(g)
        || ftCo_Squat_IASA_inline(g);
}

pub fn ftCo_Squat_Phys(g: G) {
    melee_core::ct!("ftCo_Squat_Phys");
    ext::ft_80084F3C(g);
}

pub fn ftCo_Squat_Coll(g: G) {
    melee_core::ct!("ftCo_Squat_Coll");
    ext::ft_80083F88(g);
}
