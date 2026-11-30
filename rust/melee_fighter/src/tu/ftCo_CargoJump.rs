#![allow(non_snake_case, non_upper_case_globals)]
//! Native port of src/melee/ft/kinds/ftCommon/ftCo_CargoJump.c. Every function of the TU; calls out of it go
//! through `ext` (unported ones panic until rewired). Checked against the C (whole TU, shipping
//! contraction) by tests/tu_ftCo_CargoJump.rs.
use crate::types::*;

pub type G = *mut HSD_GObj;

#[inline(always)]
fn fp<'a>(g: G) -> &'a mut Fighter {
    unsafe { &mut *((*g).user_data as *mut Fighter) }
}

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

#[inline(always)]
fn x2cc<'a>(f: &Fighter) -> &'a _ftDonkeyAttributes {
    unsafe { &*f.x2CC }
}

/// Calls out of the TU. `hook::<name>` overrides; unset = the port, or a TODO panic.
pub mod ext {
    use super::*;
    ext_fns! {
        ftCo_Jump_GetInput(g: G) -> u32 = |g: G| -> u32 { unsafe { crate::tu::ftCo_Jump::ftCo_Jump_GetInput(g as _) as _ } };
        ftCo_8009B9C8(g: G, a: i32) = crate::tu::ftCo_CargoKneebend::ftCo_8009B9C8;
        ftCommon_8007D5D4(f: &mut Fighter) = crate::ftcommon2::ftcommon_8007d5d4;
        Fighter_ChangeMotionState(g: G, msid: i32, flags: u32, start: f32, speed: f32, blend: f32, other: G) = |g: G, msid: i32, flags: u32, start: f32, speed: f32, blend: f32, other: G| { unsafe { crate::tu::fighter::Fighter_ChangeMotionState(g as _, msid as _, flags as _, start as _, speed as _, blend as _, other as _); } };
        ftAnim_SetAnimRate(g: G, r: f32) = |g: G, r: f32| { unsafe { crate::tu::ftanim::ftAnim_SetAnimRate(g as _, r as _); } };
        ftCo_800CB110(g: G, b: bool, f: f32) = |g: G, b: bool, f: f32| { unsafe { crate::tu::ftCo_Jump::ftCo_800CB110(g as _, b as _, f as _); } };
        ftCo_8009C5A4(g: G, msid: i32) = |g: G, msid: i32| { unsafe { crate::tu::ftCo_Shouldered::ftCo_8009C5A4(g as _, msid as _); } };
        ftCo_8009BF3C(g: G) -> bool = crate::tu::ftCo_CargoThrow::ftCo_8009BF3C;
        ftCo_Jump_Phys_Inner(g: G) = |g: G| { unsafe { crate::tu::ftCo_Jump::ftCo_Jump_Phys_Inner(g as _); } };
        ftCo_CargoFall_Coll(g: G) = crate::tu::ftCo_CargoFall::ftCo_CargoFall_Coll;
    }
}

pub fn ftCo_8009BB1C(g: G) -> bool {
    melee_core::ct!("ftCo_8009BB1C");
    melee_core::referee_native!(ftCo_8009BB1C, [R(g, "HSD_GObj")], i, ftCo_8009BB1C(g)); // referee: entry hook (gen_entry_hooks.py)
    let b = ext::ftCo_Jump_GetInput(g);
    if b != 0 {
        ext::ftCo_8009B9C8(g, b as i32);
        return true;
    }
    false
}

pub fn ftCo_8009BB64(g: G) {
    melee_core::ct!("ftCo_8009BB64");
    melee_core::referee_native!(ftCo_8009BB64, [R(g, "HSD_GObj")], v, ftCo_8009BB64(g)); // referee: entry hook (gen_entry_hooks.py)
    ext::ftCommon_8007D5D4(fp(g));
    let ms = x2cc(fp(g)).x4_motion_state;
    ext::Fighter_ChangeMotionState(g, ms + 7, Ft_MF_None, 0.0, 1.0, 0.0, core::ptr::null_mut());
    ext::ftAnim_SetAnimRate(g, 0.0);
    ext::ftCo_800CB110(g, true, 1.0);
    ext::ftCo_8009C5A4(fp(g).victim_gobj, ftCo_MS_ShoulderedWait as i32);
}

pub fn ftCo_CargoJump_Anim(_g: G) { melee_core::ct!("ftCo_CargoJump_Anim");}

pub fn ftCo_CargoJump_IASA(g: G) {
    melee_core::ct!("ftCo_CargoJump_IASA");
    if ext::ftCo_8009BF3C(g) {
        return;
    }
}

pub fn ftCo_CargoJump_Phys(g: G) {
    melee_core::ct!("ftCo_CargoJump_Phys");
    ext::ftCo_Jump_Phys_Inner(g);
}

pub fn ftCo_CargoJump_Coll(g: G) {
    melee_core::ct!("ftCo_CargoJump_Coll");
    ext::ftCo_CargoFall_Coll(g);
}
