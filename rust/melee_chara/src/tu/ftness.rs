//! src/melee/ft/kinds/ftNess/ftness.c: Ness's init callbacks.
//! No fused sites (tools/rust-port/fma_sites.py), no float math. Smoke-tested through recording
//! hooks by tests/tu_ftness.rs.
//!
//! Data: the file-name strings are below. `ftNs_Init_MotionStateTable` (41 rows from motion 341:
//! SM/MF/move-id words and Anim/IASA/Phys/Coll pointers into the other ftNess TUs) belongs to the
//! motion-state dispatcher and is TODO until those callbacks are native `extern "C"` entries, and
//! `ftNs_CostumeList` is an uninitialised 4-entry BSS array filled at load.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use crate::stubs as st;
#[allow(unused_imports)]
use melee_types::{Fighter, HSD_GObj};
#[allow(unused_imports)]
use crate::chars::da;
#[allow(unused_imports)]
use melee_types::{ftNessAttributes};
use melee_types::*;

/// Already ported (rounds 2/5/6): re-exported under this TU.




pub const ftNs_Init_DatFilename: &str = "PlNs.dat";
pub const ftNs_Init_DataName: &str = "ftDataNess";
pub const ftNs_Init_AnimDatFilename: &str = "PlNsAJ.dat";
/// `ftNs_Init_DemoMotionFilenames` (result, intro, ending, vi-wait).
pub const ftNs_Init_DemoMotionFilenames: [&str; 4] = [
    "ftDemoResultMotionFileNess",
    "ftDemoIntroMotionFileNess",
    "ftDemoEndingMotionFileNess",
    "ftDemoViWaitMotionFileNess",
];
/// `ftNs_Init_CostumeStrings`: (dat, joint, matanim joint) per costume.
pub const ftNs_Init_CostumeStrings: [[&str; 3]; 4] = [
    ["PlNsNr.dat", "PlyNess5K_Share_joint", "PlyNess5K_Share_matanim_joint"],
    ["PlNsYe.dat", "PlyNess5KYe_Share_joint", "PlyNess5KYe_Share_matanim_joint"],
    ["PlNsBu.dat", "PlyNess5KBu_Share_joint", "PlyNess5KBu_Share_matanim_joint"],
    ["PlNsGr.dat", "PlyNess5KGr_Share_joint", "PlyNess5KGr_Share_matanim_joint"],
];

/// Calls into TUs that are not ported yet. Each is a settable hook; unset it panics.
pub mod ext {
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
    pub static mut IT_8026B3F8: Option<fn(*mut core::ffi::c_void, i32) > = None;
            #[allow(non_snake_case)]
            pub fn it_8026B3F8(article: *mut core::ffi::c_void, kind: i32)  {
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

pub use crate::tu::ftfox::{copy_attrs, push_attrs};

pub fn ftNs_Init_OnLoad(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftNs_Init_OnLoad");
    melee_core::referee_native!(ftNs_Init_OnLoad, [R(gobj, "HSD_GObj")], v, ftNs_Init_OnLoad(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let item_list = (*(*fp).ft_data).x48_items;
        push_attrs::<ftNessAttributes>(fp);
        ext::it_8026B3F8((*item_list.add(0)).article as *mut ::core::ffi::c_void, It_Kind_Ness_PKFire as i32);
        ext::it_8026B3F8((*item_list.add(1)).article as *mut ::core::ffi::c_void, It_Kind_Ness_PKFire_Flame as i32);
        ext::it_8026B3F8((*item_list.add(2)).article as *mut ::core::ffi::c_void, It_Kind_Ness_PKFlush as i32);
        ext::it_8026B3F8((*item_list.add(8)).article as *mut ::core::ffi::c_void, It_Kind_Ness_PKFlush_Explode as i32);
        ext::it_8026B3F8((*item_list.add(3)).article as *mut ::core::ffi::c_void, It_Kind_Ness_PKThunder as i32);
        ext::it_8026B3F8((*item_list.add(4)).article as *mut ::core::ffi::c_void, It_Kind_Ness_PKThunder1 as i32);
        ext::it_8026B3F8((*item_list.add(5)).article as *mut ::core::ffi::c_void, It_Kind_Ness_PKThunder2 as i32);
        ext::it_8026B3F8((*item_list.add(6)).article as *mut ::core::ffi::c_void, It_Kind_Ness_PKThunder3 as i32);
        ext::it_8026B3F8((*item_list.add(7)).article as *mut ::core::ffi::c_void, It_Kind_Ness_PKThunder4 as i32);
        ext::it_8026B3F8((*item_list.add(9)).article as *mut ::core::ffi::c_void, It_Kind_Ness_Bat as i32);
        ext::it_8026B3F8((*item_list.add(10)).article as *mut ::core::ffi::c_void, It_Kind_Ness_Yoyo as i32);
    }
}

pub fn ftNs_Init_OnDamage(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftNs_Init_OnDamage");
    melee_core::referee_native!(ftNs_Init_OnDamage, [R(gobj, "HSD_GObj")], v, ftNs_Init_OnDamage(gobj)); // referee: entry hook (gen_entry_hooks.py)
    crate::tu::ftnessattackhi4::ftNs_AttackHi4_YoyoItemDespawn(gobj);
    crate::tu::ftnessspecialn::ftNs_SpecialN_ItemPKFlushSetNULL(gobj);
    crate::tu::ftnessspecialhi::ftNs_SpecialHi_TakeDamage(gobj);
    crate::tu::ftnessattacks4::ftNs_AttackS4_ItemNessBatRemove(gobj);
}

pub fn ftNs_Init_OnAbsorb(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftNs_Init_OnAbsorb");
    melee_core::referee_native!(ftNs_Init_OnAbsorb, [R(gobj, "HSD_GObj")], v, ftNs_Init_OnAbsorb(gobj)); // referee: entry hook (gen_entry_hooks.py)
    crate::tu::ftnessspeciallw::ftNs_AbsorbThink_DecideAction(gobj);
}

pub fn ftNs_Init_OnItemPickup(gobj: *mut HSD_GObj, catch_item: i32) {
    melee_core::ct!("ftNs_Init_OnItemPickup");
    melee_core::referee_native!(ftNs_Init_OnItemPickup, [R(gobj, "HSD_GObj"), I(catch_item)], v, ftNs_Init_OnItemPickup(gobj, catch_item)); // referee: entry hook (gen_entry_hooks.py)
    crate::tu::ftclink::Fighter_OnItemPickup(gobj, catch_item, 1, 1);
}

pub fn ftNs_Init_OnItemDrop(gobj: *mut HSD_GObj, drop_item: i32) {
    melee_core::ct!("ftNs_Init_OnItemDrop");
    melee_core::referee_native!(ftNs_Init_OnItemDrop, [R(gobj, "HSD_GObj"), I(drop_item)], v, ftNs_Init_OnItemDrop(gobj, drop_item)); // referee: entry hook (gen_entry_hooks.py)
    crate::tu::ftclink::Fighter_OnItemDrop(gobj, drop_item, 1, 1);
}

pub fn ftNs_Init_LoadSpecialAttrs(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftNs_Init_LoadSpecialAttrs");
    melee_core::referee_native!(ftNs_Init_LoadSpecialAttrs, [R(gobj, "HSD_GObj")], v, ftNs_Init_LoadSpecialAttrs(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { copy_attrs::<ftNessAttributes>(gobj) }
}

/// `ftNs_CostumeList`: zero-initialised BSS array of the C (`UnkCostumeStruct ftNs_CostumeList[4]`), filled when the costumes load.
pub static mut ftNs_CostumeList: [melee_types::UnkCostumeStruct; 4] = unsafe { core::mem::zeroed() };

// ---- folded from chars (consolidation step 20/21) ----
/// `ftNs_Init_OnDeath` (src/melee/ft/kinds/ftNess/ftness.c).
pub fn ftNs_Init_OnDeath(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftNs_Init_OnDeath");
    melee_core::referee_native!(ftNs_Init_OnDeath, [R(gobj, "HSD_GObj")], v, ftNs_Init_OnDeath(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftParts_80074A4C(gobj, 0, 0);
        (*fp).u.ns.pkflash_gobj = core::mem::zeroed(); /* NULL */
        (*fp).u.ns.pkthunder_gobj = core::mem::zeroed(); /* NULL */
        (*fp).u.ns.bat_gobj = core::mem::zeroed(); /* NULL */
        (*fp).u.ns.yoyo_gobj = core::mem::zeroed(); /* NULL */
        (*fp).u.ns.pkthunder_gfx = (0_u32 /* false */);
    }
}

/// `ftNs_Init_OnKnockbackEnter` (src/melee/ft/kinds/ftNess/ftness.c).
pub fn ftNs_Init_OnKnockbackEnter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftNs_Init_OnKnockbackEnter");
    melee_core::referee_native!(ftNs_Init_OnKnockbackEnter, [R(gobj, "HSD_GObj")], v, ftNs_Init_OnKnockbackEnter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_OnKnockbackEnter(gobj, 1);
    }
}

/// `ftNs_Init_OnKnockbackExit` (src/melee/ft/kinds/ftNess/ftness.c).
pub fn ftNs_Init_OnKnockbackExit(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftNs_Init_OnKnockbackExit");
    melee_core::referee_native!(ftNs_Init_OnKnockbackExit, [R(gobj, "HSD_GObj")], v, ftNs_Init_OnKnockbackExit(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_OnKnockbackExit(gobj, 1);
    }
}

/// `ftNs_Init_OnItemInvisible` (src/melee/ft/kinds/ftNess/ftness.c).
pub fn ftNs_Init_OnItemInvisible(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftNs_Init_OnItemInvisible");
    melee_core::referee_native!(ftNs_Init_OnItemInvisible, [R(gobj, "HSD_GObj")], v, ftNs_Init_OnItemInvisible(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_OnItemInvisible(gobj, 1);
    }
}

/// `ftNs_Init_OnItemVisible` (src/melee/ft/kinds/ftNess/ftness.c).
pub fn ftNs_Init_OnItemVisible(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftNs_Init_OnItemVisible");
    melee_core::referee_native!(ftNs_Init_OnItemVisible, [R(gobj, "HSD_GObj")], v, ftNs_Init_OnItemVisible(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_OnItemVisible(gobj, 1);
    }
}

pub fn ftNs_Init_GetAbsorbHeal(fp: &Fighter) -> f32 {
    melee_core::ct!("ftNs_Init_GetAbsorbHeal");
    melee_core::referee_native!(ftNs_Init_GetAbsorbHeal, [R(fp as *const _ as *mut u8, "Fighter")], f, ftNs_Init_GetAbsorbHeal(fp)); // referee: entry hook (gen_entry_hooks.py)
    da::<ftNessAttributes>(fp).x94_PSI_MAGNET_HEAL_MUL
}
