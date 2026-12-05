//! src/melee/ft/kinds/ftMario/ftmario.c: Mario / Dr. Mario init callbacks. No float arithmetic,
//! so no fused sites (tools/rust-port/fma_sites.py). Smoke-tested by tests/tu_ftmario.rs.
//!
//! Data: file-name strings below; `ftMr_Init_MotionStateTable` (10 rows of callbacks into the
//! ftMario special TUs) and `ftMr_Init_UnkMotionStates0` belong to the motion-state dispatcher
//! and are TODO until those callbacks are all native. `ftMr_CostumeList` is zero-initialised BSS.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use crate::stubs as st;
#[allow(unused_imports)]
use melee_types::{Fighter, HSD_GObj};
use melee_types::*;

/// Already ported (rounds 5/6 and the pure helper): re-exported under this TU.



use crate::tu::ftclink::{Fighter_OnItemDrop, Fighter_OnItemPickup};

pub use super::ftmariostrings::{
    ftMr_Init_AnimDatFilename, ftMr_Init_CostumeStrings, ftMr_Init_DataName, ftMr_Init_DatFilename, ftMr_Init_DemoMotionFilenames,
    ftMr_Init_DemoViMotionFilenames,
};

/// Calls into TUs that are not ported yet. Each is a settable hook; unset it panics.
pub mod ext {
    use core::ffi::c_void;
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
    pub static mut IT_8026B3F8: Option<fn(*mut c_void, i32) > = None;
            #[allow(non_snake_case)]
            pub fn it_8026B3F8(article: *mut c_void, kind: i32)  {
                match unsafe { IT_8026B3F8 } {
                    Some(f) => f(article, kind),
                    None => { unsafe { melee_items::tu::it_26B1::it_8026B3F8(article as _, kind as _); } return; },
                }
            }
}

#[inline(always)]
unsafe fn fpp(gobj: *mut HSD_GObj) -> *mut Fighter {
    (*gobj).user_data as *mut Fighter
}

/// `PUSH_ATTRS(fp, ftMario_DatAttrs)`: copy ext_attr into the backup, point dat_attrs at it.
pub fn ftMr_Init_OnLoadForDrMario(fp: *mut Fighter) {
    melee_core::ct!("ftMr_Init_OnLoadForDrMario");
    melee_core::referee_native!(ftMr_Init_OnLoadForDrMario, [R(fp, "Fighter")], v, ftMr_Init_OnLoadForDrMario(fp)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let backup = (*fp).dat_attrs_backup;
        let src = (*(*fp).ft_data).ext_attr as *const ftMario_DatAttrs;
        *((*fp).dat_attrs_backup as *mut ftMario_DatAttrs) = *src;
        (*fp).dat_attrs = backup;
    }
}

pub fn ftMr_Init_OnLoad(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftMr_Init_OnLoad");
    melee_core::referee_native!(ftMr_Init_OnLoad, [R(gobj, "HSD_GObj")], v, ftMr_Init_OnLoad(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let items = (*(*fp).ft_data).x48_items;
        (*fp).set_can_walljump(1);
        ftMr_Init_OnLoadForDrMario(fp);
        let sa = (*fp).dat_attrs as *const ftMario_DatAttrs;
        ext::it_8026B3F8((*items.add(0)).article as *mut ::core::ffi::c_void, It_Kind_Mario_Fire);
        ext::it_8026B3F8((*items.add(2)).article as *mut ::core::ffi::c_void, (*sa).specials.cape_kind);
    }
}

pub fn ftMr_Init_OnTakeDamage(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftMr_Init_OnTakeDamage");
    melee_core::referee_native!(ftMr_Init_OnTakeDamage, [R(gobj, "HSD_GObj")], v, ftMr_Init_OnTakeDamage(gobj)); // referee: entry hook (gen_entry_hooks.py)
    crate::tu::ftmariospecials::ftMr_SpecialS_RemoveCape(gobj);
}

pub fn ftMr_Init_OnItemPickup(gobj: *mut HSD_GObj, flag: i32) {
    melee_core::ct!("ftMr_Init_OnItemPickup");
    melee_core::referee_native!(ftMr_Init_OnItemPickup, [R(gobj, "HSD_GObj"), I(flag)], v, ftMr_Init_OnItemPickup(gobj, flag)); // referee: entry hook (gen_entry_hooks.py)
    Fighter_OnItemPickup(gobj, flag, 1, 1);
}

pub fn ftMr_Init_OnItemDrop(gobj: *mut HSD_GObj, flag: i32) {
    melee_core::ct!("ftMr_Init_OnItemDrop");
    melee_core::referee_native!(ftMr_Init_OnItemDrop, [R(gobj, "HSD_GObj"), I(flag)], v, ftMr_Init_OnItemDrop(gobj, flag)); // referee: entry hook (gen_entry_hooks.py)
    Fighter_OnItemDrop(gobj, flag, 1, 1);
}

/// `COPY_ATTRS(gobj, ftMario_DatAttrs)`.
pub fn ftMr_Init_LoadSpecialAttrs(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftMr_Init_LoadSpecialAttrs");
    melee_core::referee_native!(ftMr_Init_LoadSpecialAttrs, [R(gobj, "HSD_GObj")], v, ftMr_Init_LoadSpecialAttrs(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        *((*fp).dat_attrs as *mut ftMario_DatAttrs) = *((*(*fp).ft_data).ext_attr as *const ftMario_DatAttrs);
    }
}

/// `ftMr_Init_GetMotionFileString`: the Vi demo motion file for demo kind 9 / 10. The C leaves
/// `offset` uninitialised for any other argument; this returns the first entry then.
pub fn ftMr_Init_GetMotionFileString(arg0: u32) -> &'static str {
    melee_core::ct!("ftMr_Init_GetMotionFileString");
    let offset = match arg0 {
        9 => 14,
        10 => 15,
        _ => 14,
    };
    ftMr_Init_DemoViMotionFilenames[offset - 14]
}

// ---- folded from chars (consolidation step 20/21) ----
pub fn ftMr_Init_UnkDemoCallbacks0(arg0: i32, arg1: &mut i32, arg2: &mut i32) {
    melee_core::ct!("ftMr_Init_UnkDemoCallbacks0");
    melee_core::referee_native!(ftMr_Init_UnkDemoCallbacks0, [I(arg0), P(arg1 as *const _ as *const u8, 4), P(arg2 as *const _ as *const u8, 4)], v, ftMr_Init_UnkDemoCallbacks0(arg0, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    if arg0 != 10 {
        if arg0 >= 10 {
            return;
        }
        if arg0 < 9 {
            return;
        }
        *arg2 = 14;
        *arg1 = 14;
    } else {
        *arg2 = 15;
        *arg1 = 15;
    }
}

/// `ftMr_Init_OnDeath` (src/melee/ft/kinds/ftMario/ftmario.c).
pub fn ftMr_Init_OnDeath(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftMr_Init_OnDeath");
    melee_core::referee_native!(ftMr_Init_OnDeath, [R(gobj, "HSD_GObj")], v, ftMr_Init_OnDeath(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftParts_80074A4C(gobj, 0, 0);
        (*fp).u.mr.x222C_vitaminCurr = 9_i32;
        (*fp).u.mr.x2230_vitaminPrev = 9_i32;
        (*fp).u.mr.x2234_tornadoCharge = (0_i32 /* false */);
        (*fp).u.mr.x2238_isCapeBoost = (0_i32 /* false */);
        (*fp).u.mr.x223C_capeGObj = core::mem::zeroed(); /* NULL */
        (*fp).u.mr.x2240 = core::mem::zeroed(); /* 0 */
    }
}

/// `ftMr_Init_OnKnockbackEnter` (src/melee/ft/kinds/ftMario/ftmario.c).
pub fn ftMr_Init_OnKnockbackEnter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftMr_Init_OnKnockbackEnter");
    melee_core::referee_native!(ftMr_Init_OnKnockbackEnter, [R(gobj, "HSD_GObj")], v, ftMr_Init_OnKnockbackEnter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_OnKnockbackEnter(gobj, 1);
    }
}

/// `ftMr_Init_OnKnockbackExit` (src/melee/ft/kinds/ftMario/ftmario.c).
pub fn ftMr_Init_OnKnockbackExit(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftMr_Init_OnKnockbackExit");
    melee_core::referee_native!(ftMr_Init_OnKnockbackExit, [R(gobj, "HSD_GObj")], v, ftMr_Init_OnKnockbackExit(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_OnKnockbackExit(gobj, 1);
    }
}

/// `ftMr_Init_OnItemInvisible` (src/melee/ft/kinds/ftMario/ftmario.c).
pub fn ftMr_Init_OnItemInvisible(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftMr_Init_OnItemInvisible");
    melee_core::referee_native!(ftMr_Init_OnItemInvisible, [R(gobj, "HSD_GObj")], v, ftMr_Init_OnItemInvisible(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_OnItemInvisible(gobj, 1);
    }
}

/// `ftMr_Init_OnItemVisible` (src/melee/ft/kinds/ftMario/ftmario.c).
pub fn ftMr_Init_OnItemVisible(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftMr_Init_OnItemVisible");
    melee_core::referee_native!(ftMr_Init_OnItemVisible, [R(gobj, "HSD_GObj")], v, ftMr_Init_OnItemVisible(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_OnItemVisible(gobj, 1);
    }
}
