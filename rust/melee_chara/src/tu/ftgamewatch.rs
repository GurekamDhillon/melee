//! src/melee/ft/kinds/ftGameWatch/ftgamewatch.c: Mr. Game & Watch's init callbacks.
//! No fused sites (tools/rust-port/fma_sites.py). Smoke-tested by tests/tu_ftgamewatch.rs.
//!
//! Data: file-name strings below; `ftGw_Init_MotionStateTable` (40 rows of callbacks into the
//! ftGameWatch / ftCommon TUs) belongs to the motion-state dispatcher and is TODO until those
//! callbacks are all native. `ftGw_CostumeList` is zero-initialised BSS.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use crate::stubs as st;
#[allow(unused_imports)]
use melee_types::{Fighter, HSD_GObj};
use crate::tu::{
    ftgamewatchattack11 as a11, ftgamewatchattackair as aair, ftgamewatchattacklw3 as alw3,
    ftgamewatchattacks4 as as4, ftgamewatchspecialhi as shi, ftgamewatchspeciallw as slw,
    ftgamewatchspecials as ss,
};
use melee_types::*;

/// Already ported (rounds 5/6): re-exported under this TU.


use crate::tu::ftclink::{Fighter_OnItemDrop, Fighter_OnItemPickup};

pub const ftGw_Init_DatFilename: &str = "PlGw.dat";
pub const ftGw_Init_DataName: &str = "ftDataGamewatch";
pub const ftGw_Init_803D2904: &str = "PlGwNr.dat";
pub const ftGw_Init_803D2910: &str = "PlyGamewatch5K_Share_joint";
pub const ftGw_Init_AnimDatFilename: &str = "PlGwAJ.dat";
/// `ftGw_Init_DemoMotionFilenames` (result, intro, ending, vi-wait).
pub const ftGw_Init_DemoMotionFilenames: [&str; 4] = [
    "ftDemoResultMotionFileGamewatch",
    "ftDemoIntroMotionFileGamewatch",
    "ftDemoEndingMotionFileGamewatch",
    "ftDemoViWaitMotionFileGamewatch",
];
/// `ftGw_Init_CostumeStrings`: (dat, joint) per costume; no matanim joint.
pub const ftGw_Init_CostumeStrings: [[&str; 2]; 4] = [
    [ftGw_Init_803D2904, ftGw_Init_803D2910],
    [ftGw_Init_803D2904, ftGw_Init_803D2910],
    [ftGw_Init_803D2904, ftGw_Init_803D2910],
    [ftGw_Init_803D2904, ftGw_Init_803D2910],
];

/// Calls into TUs that are not ported yet. Each is a settable hook; unset it panics.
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
    macro_rules! hook_or {
        ($hook:ident, $name:ident, $port:path, ($($a:ident: $t:ty),*) $(-> $r:ty)?) => {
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
    // Ported elsewhere; hooks so the TU tests can install recording stand-ins.
    hook_or!(FTPARTS_GETBONEINDEX, ftParts_GetBoneIndex, melee_fighter::ftdmgfall::ftparts_get_bone_index,
        (fp: &Fighter, part: i32) -> i32);
    hook_or!(FTCOMMON_GETMODELSCALE, ftCommon_GetModelScale, melee_fighter::ftcommon2::get_model_scale,
        (fp: &Fighter) -> f32);
    hook_or!(FTPARTSETROTY, ftPartSetRotY, melee_fighter::tu::ftparts::ftPartSetRotY,
        (fp: &Fighter, part: i32, rot: f32));
    hook_or!(FTCOMMON_UPDATEFACING, ftCommon_UpdateFacing, crate::stubs::ftCommon_UpdateFacing,
        (fp: &mut Fighter));
    pub static mut LB_8000B1CC: Option<fn(*mut HSD_JObj, *const Vec3, *mut Vec3) > = None;
            #[allow(non_snake_case)]
            pub fn lb_8000B1CC(jobj: *mut HSD_JObj, off: *const Vec3, out: *mut Vec3)  {
                match unsafe { LB_8000B1CC } {
                    Some(f) => f(jobj, off, out),
                    None => { unsafe { melee_runtime::tu::lb_00B0::lb_8000B1CC(jobj as _, off as _, out as _); } return; },
                }
            }
    crate::port_hook!(FTMATERIAL_800BFB4C, ftMaterial_800BFB4C, crate::adapt::ftMaterial_800BFB4C, (gobj: *mut HSD_GObj, color: *const _GXColor));
    pub static mut IT_8026B3F8: Option<fn(*mut c_void, i32) > = None;
            #[allow(non_snake_case)]
            pub fn it_8026B3F8(article: *mut c_void, kind: i32)  {
                match unsafe { IT_8026B3F8 } {
                    Some(f) => f(article, kind),
                    None => { unsafe { melee_items::tu::it_26B1::it_8026B3F8(article as _, kind as _); } return; },
                }
            }

    /// `Mex_CostumeVisIdx(fk, costume)` (TARGET_PC, ft/inlines.h): the raw costume id when there
    /// is no mexData (vanilla disc); the m-ex row lookup is installed here.
    pub static mut MEX_COSTUMEVISIDX: Option<fn(fk: i32, costume: i32) -> i32> = None;
    #[allow(non_snake_case)]
    pub fn Mex_CostumeVisIdx(fk: i32, costume: i32) -> i32 {
        match unsafe { MEX_COSTUMEVISIDX } {
            Some(f) => f(fk, costume),
            None => costume,
        }
    }
}

#[inline(always)]
unsafe fn fpp(gobj: *mut HSD_GObj) -> *mut Fighter {
    (*gobj).user_data as *mut Fighter
}

/// `FT_COSTUME_VIS_IDX(fp)`.
#[inline(always)]
unsafe fn costume_vis_idx(fp: *mut Fighter) -> usize {
    ext::Mex_CostumeVisIdx((*fp).kind as i32, (*fp).costume_id as i32) as usize
}

/// `ftGw_Init_OnDamage` as a Fighter callback entry (death2_cb / take_dmg_cb).
#[inline(never)]
pub unsafe extern "C" fn cb_ftGw_Init_OnDamage(g: *mut HSD_GObj) {
    core::hint::black_box(0x4B988471u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("cb_ftGw_Init_OnDamage");
    ftGw_Init_OnDamage(g);
}

pub fn ftGw_Init_OnLoad(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftGw_Init_OnLoad");
    melee_core::referee_native!(ftGw_Init_OnLoad, [R(gobj, "HSD_GObj")], v, ftGw_Init_OnLoad(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let items = (*(*fp).ft_data).x48_items;

        (*fp).set_x2222_b6(0);
        (*fp).set_x2223_b1(1);
        (*fp).set_x2224_b0(1);

        // PUSH_ATTRS(fp, ftGameWatchAttributes)
        let backup = (*fp).dat_attrs_backup;
        let src = (*(*fp).ft_data).ext_attr as *const ftGameWatchAttributes;
        *((*fp).dat_attrs_backup as *mut ftGameWatchAttributes) = *src;
        (*fp).dat_attrs = backup;
        (*fp).u.gw.x2238_panicCharge = ftGw_Panic_Empty as i32;

        let da = (*fp).dat_attrs as *const ftGameWatchAttributes;
        (*fp).x34_scale.z = (*da).x0_GAMEWATCH_WIDTH;
        (*fp).x610_color_rgba[1] = (*da).x14_GAMEWATCH_OUTLINE;
        ext::ftMaterial_800BFB4C(gobj, &(*da).x4_GAMEWATCH_COLOR[costume_vis_idx(fp)]);
        (*fp).x5AC.xC[4] = (*items.add(10)).visibility as *mut FtPartsVisLookup;

        ext::it_8026B3F8((*items.add(0)).article as *mut ::core::ffi::c_void, It_Kind_GameWatch_Greenhouse as i32);
        ext::it_8026B3F8((*items.add(1)).article as *mut ::core::ffi::c_void, It_Kind_GameWatch_Manhole as i32);
        ext::it_8026B3F8((*items.add(2)).article as *mut ::core::ffi::c_void, It_Kind_GameWatch_Fire as i32);
        ext::it_8026B3F8((*items.add(3)).article as *mut ::core::ffi::c_void, It_Kind_GameWatch_Parachute as i32);
        ext::it_8026B3F8((*items.add(4)).article as *mut ::core::ffi::c_void, It_Kind_GameWatch_Turtle as i32);
        ext::it_8026B3F8((*items.add(5)).article as *mut ::core::ffi::c_void, It_Kind_GameWatch_Breath as i32);
        ext::it_8026B3F8((*items.add(6)).article as *mut ::core::ffi::c_void, It_Kind_GameWatch_Judge as i32);
        ext::it_8026B3F8((*items.add(7)).article as *mut ::core::ffi::c_void, It_Kind_GameWatch_Panic as i32);
        ext::it_8026B3F8((*items.add(8)).article as *mut ::core::ffi::c_void, It_Kind_GameWatch_Chef as i32);
        ext::it_8026B3F8((*items.add(9)).article as *mut ::core::ffi::c_void, It_Kind_GameWatch_Rescue as i32);
    }
}

/// Removes every item G&W owns (damage / death).
pub fn ftGw_Init_OnDamage(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftGw_Init_OnDamage");
    melee_core::referee_native!(ftGw_Init_OnDamage, [R(gobj, "HSD_GObj")], v, ftGw_Init_OnDamage(gobj)); // referee: entry hook (gen_entry_hooks.py)
    a11::ftGw_Attack11_ItemGreenhouseRemove(gobj);
    alw3::ftGw_AttackLw3_ItemManholeOnDamage(gobj);
    as4::ftGw_AttackS4_ItemTorchOnDamage(gobj);
    aair::ftGw_AttackAirN_ItemParachuteRemove(gobj);
    aair::ftGw_AttackAirN_ItemTurtleRemove(gobj);
    aair::ftGw_AttackAirN_ItemSparkyRemove(gobj);
    ss::ftGw_SpecialS_ItemJudgementRemove(gobj);
    slw::ftGw_SpecialLw_ItemPanicRemove(gobj);
    shi::ftGw_SpecialHi_ItemRescueRemove(gobj);
}

pub fn ftGw_Init_8014A538(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftGw_Init_8014A538");
    melee_core::referee_native!(ftGw_Init_8014A538, [R(gobj, "HSD_GObj")], v, ftGw_Init_8014A538(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        if (*fp).ground_or_air == GA_Air {
            a11::ftGw_Attack11_ItemGreenhouseRemove(gobj);
            alw3::ftGw_AttackLw3_ItemManholeOnDamage(gobj);
            as4::ftGw_AttackS4_ItemTorchOnDamage(gobj);
            aair::ftGw_AttackAirN_ItemParachuteRemove(gobj);
            aair::ftGw_AttackAirN_ItemTurtleRemove(gobj);
            aair::ftGw_AttackAirN_ItemSparkyRemove(gobj);
            ss::ftGw_SpecialS_ItemJudgementRemove(gobj);
            slw::ftGw_SpecialLw_ItemPanicRemove(gobj);
            shi::ftGw_SpecialHi_ItemRescueRemove(gobj);
        }
    }
}

pub fn ftGw_Init_OnItemPickup(gobj: *mut HSD_GObj, flag: i32) {
    melee_core::ct!("ftGw_Init_OnItemPickup");
    melee_core::referee_native!(ftGw_Init_OnItemPickup, [R(gobj, "HSD_GObj"), I(flag)], v, ftGw_Init_OnItemPickup(gobj, flag)); // referee: entry hook (gen_entry_hooks.py)
    Fighter_OnItemPickup(gobj, flag, 1, 1);
}

pub fn ftGw_Init_OnItemDrop(gobj: *mut HSD_GObj, drop_item_flag: i32) {
    melee_core::ct!("ftGw_Init_OnItemDrop");
    melee_core::referee_native!(ftGw_Init_OnItemDrop, [R(gobj, "HSD_GObj"), I(drop_item_flag)], v, ftGw_Init_OnItemDrop(gobj, drop_item_flag)); // referee: entry hook (gen_entry_hooks.py)
    Fighter_OnItemDrop(gobj, drop_item_flag, 1, 1);
}

/// Set the Oil Panic color overlay.
pub fn ftGw_Init_UnkMotionStates4(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftGw_Init_UnkMotionStates4");
    melee_core::referee_native!(ftGw_Init_UnkMotionStates4, [R(gobj, "HSD_GObj")], v, ftGw_Init_UnkMotionStates4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        if (*fp).u.gw.x2238_panicCharge >= ftGw_Panic_Full as i32 {
            melee_fighter::tu::ftcolanim::ftco_800bffd0(&mut *fp, 5, 0);
        }
    }
}

/// `COPY_ATTRS(gobj, ftGameWatchAttributes)`.
pub fn ftGw_Init_LoadSpecialAttrs(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftGw_Init_LoadSpecialAttrs");
    melee_core::referee_native!(ftGw_Init_LoadSpecialAttrs, [R(gobj, "HSD_GObj")], v, ftGw_Init_LoadSpecialAttrs(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        *((*fp).dat_attrs as *mut ftGameWatchAttributes) =
            *((*(*fp).ft_data).ext_attr as *const ftGameWatchAttributes);
    }
}

/// Apply color to G&W's items: `item_mod->x0_unk = attrs.COLOR[FT_COSTUME_VIS_IDX(fp)]`.
pub fn ftGw_Init_8014A7F4(gobj: *mut HSD_GObj, item_mod: *mut ItemModStruct) {
    melee_core::ct!("ftGw_Init_8014A7F4");
    melee_core::referee_native!(ftGw_Init_8014A7F4, [R(gobj, "HSD_GObj"), R(item_mod, "ItemModStruct")], v, ftGw_Init_8014A7F4(gobj, item_mod)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let attrs = (*fp).dat_attrs as *const ftGameWatchAttributes;
        (*item_mod).x0_unk = (*attrs).x4_GAMEWATCH_COLOR[costume_vis_idx(fp)];
    }
}

/// Apply the outline color to G&W's items.
pub fn ftGw_Init_8014A814(gobj: *mut HSD_GObj, item_mod: *mut ItemModStruct) {
    melee_core::ct!("ftGw_Init_8014A814");
    melee_core::referee_native!(ftGw_Init_8014A814, [R(gobj, "HSD_GObj"), R(item_mod, "ItemModStruct")], v, ftGw_Init_8014A814(gobj, item_mod)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let attrs = (*fp).dat_attrs as *const ftGameWatchAttributes;
        (*item_mod).x0_unk = (*attrs).x14_GAMEWATCH_OUTLINE;
    }
}

/// OnAbsorb callback.
pub fn ftGw_Init_OnAbsorb(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftGw_Init_OnAbsorb");
    melee_core::referee_native!(ftGw_Init_OnAbsorb, [R(gobj, "HSD_GObj")], v, ftGw_Init_OnAbsorb(gobj)); // referee: entry hook (gen_entry_hooks.py)
    slw::ftGw_SpecialLw_AbsorbThink_DecideAction(gobj);
}

/// `ftGw_CostumeList`: zero-initialised BSS array of the C (`UnkCostumeStruct ftGw_CostumeList[4]`), filled when the costumes load.
pub static mut ftGw_CostumeList: [melee_types::UnkCostumeStruct; 4] = unsafe { core::mem::zeroed() };

// ---- folded from chars (consolidation step 20/21) ----
/// `ftGw_Init_OnDeath` (src/melee/ft/kinds/ftGameWatch/ftgamewatch.c).
pub fn ftGw_Init_OnDeath(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftGw_Init_OnDeath");
    melee_core::referee_native!(ftGw_Init_OnDeath, [R(gobj, "HSD_GObj")], v, ftGw_Init_OnDeath(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::ftParts_80074A4C(gobj, 0 /* 0U */, 0);
        st::ftParts_80074A4C(gobj, 1 /* 1U */, -1);
        st::ftParts_80074A4C(gobj, 2 /* 2U */, 0);
        st::ftParts_80074A4C(gobj, 3 /* 3U */, 0);
        st::ftParts_80074A4C(gobj, 4 /* 4U */, -1);
        st::ftParts_80074A4C(gobj, 5 /* 5U */, -1);
        st::ftParts_80074A4C(gobj, 6 /* 6U */, -1);
        st::ftParts_80074A4C(gobj, 7 /* 7U */, -1);
        st::ftParts_80074A4C(gobj, 8 /* 8U */, -1);
        st::ftParts_80074A4C(gobj, 9 /* 9U */, -1);
        st::ftParts_80074A4C(gobj, 10, -1);
        (*fp).u.gw.x222C_judgeVar1 = 1_i32;
        (*fp).u.gw.x2230_judgeVar2 = 0_i32;
        (*fp).u.gw.x2234 = 0_u32;
        (*fp).u.gw.x223C_panicDamage = 0_i32;
        (*fp).u.gw.x2240_chefVar1 = 1_i32;
        (*fp).u.gw.x2244_chefVar2 = 3_i32;
        (*fp).u.gw.x2248_manholeGObj = core::mem::zeroed(); /* NULL */
        (*fp).u.gw.x224C_greenhouseGObj = core::mem::zeroed(); /* NULL */
        (*fp).u.gw.x2250_manholeGObj2 = core::mem::zeroed(); /* NULL */
        (*fp).u.gw.x2254_fireGObj = core::mem::zeroed(); /* NULL */
        (*fp).u.gw.x2258_parachuteGObj = core::mem::zeroed(); /* NULL */
        (*fp).u.gw.x225C_turtleGObj = core::mem::zeroed(); /* NULL */
        (*fp).u.gw.x2260_sparkyGObj = core::mem::zeroed(); /* NULL */
        (*fp).u.gw.x2264_judgementGObj = core::mem::zeroed(); /* NULL */
        (*fp).u.gw.x2268_panicGObj = core::mem::zeroed(); /* NULL */
        (*fp).u.gw.x226C_rescueGObj = core::mem::zeroed(); /* NULL */
    }
}

/// `ftGw_Init_OnItemInvisible` (src/melee/ft/kinds/ftGameWatch/ftgamewatch.c).
pub fn ftGw_Init_OnItemInvisible(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftGw_Init_OnItemInvisible");
    melee_core::referee_native!(ftGw_Init_OnItemInvisible, [R(gobj, "HSD_GObj")], v, ftGw_Init_OnItemInvisible(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_OnItemInvisible(gobj, 1);
    }
}

/// `ftGw_Init_OnItemVisible` (src/melee/ft/kinds/ftGameWatch/ftgamewatch.c).
pub fn ftGw_Init_OnItemVisible(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftGw_Init_OnItemVisible");
    melee_core::referee_native!(ftGw_Init_OnItemVisible, [R(gobj, "HSD_GObj")], v, ftGw_Init_OnItemVisible(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        st::Fighter_OnItemVisible(gobj, 1);
    }
}
