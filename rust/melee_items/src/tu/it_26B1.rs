//! Port of src/melee/it/it_26B1.c: the item accessor layer (kind, attributes, hold kind, owner, flags in the
//! `0xDC8`/`0xDCC`/`0xDCD`/`0xDD0` words, ECB and position probes), the article table (`it_804A0F60`,
//! `it_804D6D38`) and the bomb-rain spawn dispatch. Every function of the C file is here. Callees of other TUs go through `ext` (unset hooks panic
//! "TODO"). Checked against the C by the state oracle `tests/tu_it_26B1.rs` (gen/mtu).
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_mut, unused_assignments, unused_variables, clippy::missing_safety_doc)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use crate::itlib::it_8026bb88 as it_8026bb88_itlib3;
#[allow(unused_imports)]
use crate::itlib::it_8026bbcc as it_8026bbcc_itlib3;
#[allow(unused_imports)]
use crate::itlib::it_802714c0;
#[allow(unused_imports)]
use crate::itlib::it_8027346c;
#[allow(unused_imports)]
use crate::itlib::it_80273484;
#[allow(unused_imports)]
use crate::itlib::it_8027349c;
#[allow(unused_imports)]
use crate::itlib::it_802734b4;
#[allow(unused_imports)]
use crate::itlib::it_80275228;
#[allow(unused_imports)]
use crate::itlib::it_80275240;
#[allow(unused_imports)]
use crate::itlib::it_80275594;
#[allow(unused_imports)]
use crate::itlib::COLLIDE_FLOOR_MASK;
#[allow(unused_imports)]
use crate::layout::it_2728_DatAttrs;
#[allow(unused_imports)]
use crate::layout::it_804D6D40_t;
#[allow(unused_imports)]
use crate::layout::itPokemonSpawn_DatAttrs;
#[allow(unused_imports)]
use crate::layout::CommandInfo;
#[allow(unused_imports)]
use crate::layout::ItemLink;
#[allow(unused_imports)]
use crate::layout::ItemPickTable;
#[allow(unused_imports)]
use crate::layout::ItemStateDesc;
#[allow(unused_imports)]
use crate::layout::PokemonSelectionState;
#[allow(unused_imports)]
use crate::layout::lb_80014638_arg1_t;
#[allow(unused_imports)]
use crate::layout::HSD_GOBJ_CLASS_ITEM;
#[allow(unused_imports)]
use crate::layout::It_Kind_L_Gun_Ray;
#[allow(unused_imports)]
use crate::layout::It_PKind_Marumine;
#[allow(unused_imports)]
use crate::layout::It_PKind_Start;
#[allow(unused_imports)]
use crate::layout::It_PKind_Terminate;
#[allow(unused_imports)]
use std::ptr::null_mut as null_mut_itlib3;
#[allow(unused_imports)]
use crate::itlib3::{it_80272828};
#[allow(unused_imports)]
use crate::layout::itUnkAttributes_legacy;
#[allow(unused_imports)]
use crate::layout::CollData;
#[allow(unused_imports)]
use crate::layout::HitCapsule_Disabled;
#[allow(unused_imports)]
use crate::layout::HitCapsule_Unk4;
#[allow(unused_imports)]
use crate::layout::HurtCapsule;
#[allow(unused_imports)]
use crate::layout::HurtCapsuleState;
#[allow(unused_imports)]
use crate::layout::ItemKind;
#[allow(unused_imports)]
use crate::layout::Collide_FloorHug;
#[allow(unused_imports)]
use crate::layout::Collide_FloorPush;
#[allow(unused_imports)]
use crate::layout::Collide_LeftEdge;
#[allow(unused_imports)]
use crate::layout::Collide_LeftWallMask;
#[allow(unused_imports)]
use crate::layout::Collide_RightEdge;
#[allow(unused_imports)]
use crate::layout::Collide_RightWallMask;
#[allow(unused_imports)]
use crate::layout::It_Kind_Arwing_Laser;
#[allow(unused_imports)]
use crate::layout::It_Kind_BombHei;
#[allow(unused_imports)]
use crate::layout::It_Kind_Coin;
#[allow(unused_imports)]
use crate::layout::It_Kind_F_Flower;
#[allow(unused_imports)]
use crate::layout::It_Kind_Foods;
#[allow(unused_imports)]
use crate::layout::It_Kind_Heart;
#[allow(unused_imports)]
use crate::layout::It_Kind_Kuriboh;
#[allow(unused_imports)]
use crate::layout::It_Kind_Kyasarin_Egg;
#[allow(unused_imports)]
use crate::layout::It_Kind_Link_Bomb;
#[allow(unused_imports)]
use crate::layout::It_Kind_Lucky_Egg;
#[allow(unused_imports)]
use crate::layout::It_Kind_Octarock_Stone;
#[allow(unused_imports)]
use crate::layout::It_Kind_Old_Kuri;
#[allow(unused_imports)]
use crate::layout::It_Kind_S_Scope;
#[allow(unused_imports)]
use crate::layout::It_Kind_StarRod;
#[allow(unused_imports)]
use crate::layout::It_Kind_Tomato;
#[allow(unused_imports)]
use crate::layout::It_Kind_WhispyApple;
#[allow(unused_imports)]
use crate::layout::It_Kind_WhispyHealApple;
#[allow(unused_imports)]
use crate::helpers::COLLIDE_CEILING_MASK;
#[allow(unused_imports)]
use std::ptr::null_mut as null_mut_itlib;
#[allow(unused_imports)]
use crate::itlib::{unk_attrs};
#[allow(unused_imports)]
use crate::itkinds10::it_80277040;
#[allow(unused_imports)]
use crate::itkinds11::it_80272cc0;
#[allow(unused_imports)]
use crate::layout::Article;
#[allow(unused_imports)]
use crate::layout::Fighter;
#[allow(unused_imports)]
use crate::layout::HSD_GObjEvent;
#[allow(unused_imports)]
use crate::layout::HSD_GObjInteraction;
#[allow(unused_imports)]
use crate::layout::HSD_JObj;
#[allow(unused_imports)]
use crate::layout::HSD_ObjAllocUnk;
#[allow(unused_imports)]
use crate::layout::HitCapsule;
#[allow(unused_imports)]
use crate::layout::Vec as GcVec;
#[allow(unused_imports)]
use crate::layout::itLGun_ItemVars;
#[allow(unused_imports)]
use crate::layout::It_Kind_L_Gun;
#[allow(unused_imports)]
use melee_runtime::gekko::sqrtf;
#[allow(unused_imports)]
use melee_runtime::gekko::sqrtf_accurate;
#[allow(unused_imports)]
use crate::itkinds12::{item};
#[allow(unused_imports)]
use crate::layout::HSD_GObj;
#[allow(unused_imports)]
use crate::layout::Item;
#[allow(unused_imports)]
use crate::layout::ItemCommonData;
#[allow(unused_imports)]
use crate::helpers::decrease_lifetimer;
#[allow(unused_imports)]
use crate::itkinds::it_802d5884;
#[allow(unused_imports)]
use crate::itkinds::it_802e657c;
#[allow(unused_imports)]
use crate::itkinds::it_chicorita_phys;
#[allow(unused_imports)]
use crate::itkinds::it_harisen_logic24_dmg_dealt;
#[allow(unused_imports)]
use crate::itkinds::it_lipstick_logic23_dmg_dealt;
#[allow(unused_imports)]
use crate::itkinds::it_lizardon_unk_motion1_phys;
#[allow(unused_imports)]
use crate::itkinds::it_maril_unk_motion2_anim_inline;
#[allow(unused_imports)]
use crate::itkinds::it_maril_unk_motion2_phys;
#[allow(unused_imports)]
use crate::itlib::it_80273030;
#[allow(unused_imports)]
use crate::itlib::it_80273130;
#[allow(unused_imports)]
use crate::itlib::it_802751d8;
#[allow(unused_imports)]
use crate::itlib::it_80275870;
#[allow(unused_imports)]
use crate::itlib3::it_8027a344;
#[allow(unused_imports)]
use crate::itlib3::it_8027b730;
use core::ffi::c_void;
use core::ptr::null_mut;
use melee_core::fp::fmadds;
use melee_types::*;


// BEGIN GENERATED EXT (rust/melee_items/gen/mtu/gen_tu.py; the callees of the C TU)
pub mod ext {
    #![allow(unreachable_code, non_upper_case_globals, non_snake_case, unused_imports, dead_code)]
    use super::*;
    use core::ffi::c_void;
    macro_rules! ext_fns {
        ($(fn $name:ident($($a:ident: $t:ty),*) $(-> $r:ty)? $(=> $fb:expr)?;)*) => {
            pub mod hook {
                use super::*;
                $( pub static mut $name: Option<fn($($t),*) $(-> $r)?> = None; )*
            }
            $( pub fn $name($($a: $t),*) $(-> $r)? {
                match unsafe { hook::$name } {
                    Some(f) => f($($a),*),
                    None => { $( return $fb; )? melee_core::unported!(concat!("TODO: ", stringify!($name), " is not ported")) }
                }
            } )*
        };
    }
    ext_fns! {
    fn HSD_JObjAddAnimAll(a0: *mut HSD_JObj, a1: *mut HSD_AnimJoint, a2: *mut HSD_MatAnimJoint, a3: *mut HSD_ShapeAnimJoint);
    fn HSD_JObjAnimAll(a0: *mut HSD_JObj);
    fn HSD_JObjRemoveAnimAll(a0: *mut HSD_JObj);
    fn HSD_JObjReqAnimAll(a0: *mut HSD_JObj, a1: f32);
    fn Item_80267978(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_80267978(a0) };
    fn Item_80268E40(a0: *mut Item, a1: *mut ItemStateDesc) => unsafe { crate::itlib3::item_80268e40(&mut *a0, &*a1) };
    fn Item_8026A8EC(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_8026A8EC(a0) };
    fn Mex_IndexStageItem(a0: *mut c_void, a1: i32);
    fn Mex_ItRecord(a0: *mut Article, a1: i32) -> i32;
    fn ftLib_FindNearestOpponent(a0: *mut Vec, a1: *mut HSD_GObj) -> *mut HSD_GObj;
    fn ftLib_FindNearestOpponentInDir(a0: *mut Vec, a1: *mut HSD_GObj, a2: f32) -> *mut HSD_GObj;
    fn ftLib_GetOpponentsDir(a0: *mut Vec, a1: *mut HSD_GObj) -> f32;
    fn ftLib_GetPos(a0: *mut HSD_GObj, a1: *mut Vec) => unsafe { crate::tu::ftlib::ftLib_GetPos(a0, a1) };
    fn ftLib_GetCameraBonePos(a0: *mut HSD_GObj, a1: *mut Vec);
    fn ftLib_IsFighter(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::ftlib::ftLib_IsFighter(a0) as _ };
    fn ftLib_GetCollData(a0: *mut HSD_GObj) -> *mut CollData;
    fn ftLib_GetECBCenter(a0: *mut HSD_GObj, a1: *mut Vec);
    fn ftLib_80086A4C(a0: *mut HSD_GObj, a1: f32);
    fn ftLib_GetPlayerIndex(a0: *mut HSD_GObj) -> u8 => unsafe { crate::tu::ftlib::ftLib_GetPlayerIndex(a0) };
    fn gm_8016B238() -> i32;
    fn itFlipper_Spawn(a0: *mut HSD_JObj) -> *mut HSD_GObj => unsafe { crate::tu::itflipper::itFlipper_Spawn(a0) };
    fn itSword_Spawn(a0: *mut Vec) -> *mut HSD_GObj => unsafe { crate::tu::itsword::itSword_Spawn(a0 as _) as _ };
    fn it_8026D324(a0: i32) -> i32 => unsafe { crate::tu::itspawn::it_8026D324(a0) as _ };
    fn it_802725D4(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_802725D4(a0) };
    fn it_80272784(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_80272784(a0) };
    fn it_80272A18(a0: *mut HSD_JObj) => unsafe { crate::tu::it_2725::it_80272A18(a0) };
    fn it_80272A3C(a0: *mut HSD_JObj) => unsafe { crate::tu::it_2725::it_80272A3C(a0) };
    fn it_80272D40(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::it_2725::it_80272D40(a0) };
    fn it_80272F7C(a0: *mut HSD_JObj, a1: f32) => unsafe { crate::tu::it_2725::it_80272F7C(a0, a1) };
    fn it_8027429C(a0: *mut HSD_GObj, a1: *mut Vec) => unsafe { crate::tu::it_2725::it_8027429C(a0, a1 as _) };
    fn it_802742F4(a0: *mut HSD_GObj, a1: *mut HSD_GObj, a2: u32) => unsafe { crate::tu::it_2725::it_802742F4(a0, a1, a2) };
    fn it_80274F10(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_80274f10(&mut *((*a0).user_data as *mut Item)) };
    fn it_80275870(a0: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_80275870(&*((*a0).user_data as *mut Item)) as _ };
    fn it_802799E4(a0: *mut HSD_GObj) => unsafe { crate::tu::itanimlist::it_802799E4(a0 as _) };
    fn it_80279BE0(a0: *mut HSD_GObj) => unsafe { crate::tu::itanimlist::it_80279BE0(a0 as _) };
    fn it_8027D670(a0: *mut Vec) -> *mut HSD_GObj => unsafe { crate::tu::itbombhei::it_8027D670(a0 as _) as _ };
    fn it_8027D730(a0: *mut HSD_GObj) => unsafe { crate::tu::itbombhei::it_8027D730(a0 as _) };
    fn it_80283AE4(a0: *mut HSD_GObj, a1: *mut Vec, a2: i32) -> *mut HSD_GObj => unsafe { crate::tu::itheart::it_80283AE4(a0, a1 as _, a2) };
    fn it_80283BD4(a0: *mut HSD_GObj) => unsafe { crate::itkinds::it_80283bd4(&mut *((*a0).user_data as *mut Item)) };
    fn it_802841B4(a0: *mut HSD_GObj, a1: *mut Vec, a2: i32) -> *mut HSD_GObj => unsafe { crate::tu::ittomato::it_802841B4(a0 as _, a1 as _, a2) as _ };
    fn it_8028428C(a0: *mut HSD_GObj) => unsafe { crate::itkinds5::it_8028428c(&mut *((*a0).user_data as *mut Item)) };
    fn it_80284854(a0: *mut Vec) -> *mut HSD_GObj => unsafe { crate::tu::itbat::it_80284854(a0 as _) as _ };
    fn it_80286088(a0: *mut HSD_GObj) -> *mut HSD_GObj => unsafe { crate::tu::itbox::it_80286088(a0 as _) as _ };
    fn it_802896CC(a0: *mut Vec) -> *mut HSD_GObj => unsafe { crate::tu::itkusudama::it_802896CC(a0 as _) };
    fn it_8028FE90(a0: *mut HSD_GObj) => unsafe { crate::tu::itmsbomb::it_8028FE90(a0 as _) };
    fn it_80291BE0(a0: *mut Vec) -> *mut HSD_GObj => unsafe { crate::tu::itsscope::it_80291BE0(a0 as _) };
    fn it_80292D48(a0: *mut Vec) -> *mut HSD_GObj => unsafe { crate::tu::itfflower::it_80292D48(a0) as _ };
    fn it_80294DC0(a0: *mut Vec) -> *mut HSD_GObj => unsafe { crate::tu::itrabbitc::it_80294DC0(a0 as _) };
    fn it_8029D968(a0: *mut HSD_GObj) => unsafe { crate::tu::itlinkbomb::it_8029D968(a0 as _) };
    fn it_802D09D0(a0: *mut HSD_GObj) => unsafe { crate::tu::itmarumine::it_802D09D0(a0 as _) };
    fn lb_8000B804(a0: *mut HSD_JObj, a1: *mut HSD_Joint) => unsafe { melee_runtime::tu::lb_00B0::lb_8000B804(a0, a1) };
    fn lb_8000BA0C(a0: *mut HSD_JObj, a1: f32) => unsafe { melee_runtime::tu::lb_00B0::lb_8000BA0C(a0, a1) };
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
    }
    // Data defined in other TUs (the tests set them).
    pub use melee_runtime::tu::gobj_native::HSD_GObjPLinkHead;
    pub use melee_world::itacc::it_804A0F60;
    pub use crate::tu::it_3F14::it_804D6D08;
    pub use crate::tu::it_3F14::it_804D6D0C;
    pub use crate::tu::it_3F14::it_804D6D24;
    pub use crate::tu::it_3F14::it_804D6D28;
    pub use crate::tu::it_3F14::it_804D6D38;
}
// END GENERATED EXT

#[inline(always)]
unsafe fn item_of(gobj: *mut HSD_GObj) -> *mut Item {
    (*gobj).user_data as *mut Item
}

/// `it_8026B1D4`: applies the item's damage (adds the speed-scaled bonus when the flag is set).
#[inline(never)]
pub unsafe extern "C" fn it_8026B1D4(gobj: *mut HSD_GObj, itemHitboxUnk: *mut HitCapsule) -> f32 {
    core::hint::black_box(0x42AA1E99u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B1D4");
    melee_core::referee_native!(it_8026B1D4, [R(gobj, "HSD_GObj"), R(itemHitboxUnk, "HitCapsule")], f, it_8026B1D4(gobj, itemHitboxUnk)); // referee: entry hook (gen_entry_hooks.py)
    let mut ret = (*itemHitboxUnk).damage;
    let ip = item_of(gobj);
    if (*ip).xDC8_word.flags.x14() != 0 {
        let v = (*ip).x40_vel;
        // x*x + y*y + z*z: the two left-most products fuse in the C build (see RUST_PORT float contraction).
        // squares of ip->x40_vel fields: not fused on the console (notes/fp-audit.md)
        let sum = v.x * v.x + v.y * v.y + v.z * v.z;
        let itemSpeed = sqrtf_native(sum);
        let cd = ext::it_804D6D28;
        ret = fmadds(itemSpeed, (*cd).x80_float[5], ret);
        ret += (*cd).x80_float[6];
        if (ret as f64) <= 1.0 {
            ret = 1.0;
            return ret;
        }
    }
    ret
}

/// The MSL `sqrtf` (math_ppc.h): the Newton-Raphson form the game uses; delegated to the native port.
fn sqrtf_native(x: f32) -> f32 {
    melee_runtime::gekko::sqrtf(x)
}

/// `it_8026B294`: copies the item's position.
#[inline(never)]
pub unsafe extern "C" fn it_8026B294(gobj: *mut HSD_GObj, pos: *mut Vec3) {
    core::hint::black_box(0x8AECB50Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B294");
    melee_core::referee_native!(it_8026B294, [R(gobj, "HSD_GObj"), P(pos, 12)], v, it_8026B294(gobj, pos)); // referee: entry hook (gen_entry_hooks.py)
    let temp_item = (*gobj).user_data as *mut Item;
    *pos = (*temp_item).pos;
}

/// `it_8026B2D8`: true when the item attribute marks it heavy (value 1).
#[inline(never)]
pub unsafe extern "C" fn it_8026B2D8(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x80B8C9ECu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B2D8");
    melee_core::referee_native!(it_8026B2D8, [R(gobj, "HSD_GObj")], i, it_8026B2D8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let temp_item = (*gobj).user_data as *mut Item;
    (*(*temp_item).xCC_item_attr).x0_is_heavy() == 1
}

/// `itGetDamageMultiplier`: the item attribute's damage multiplier.
#[inline(never)]
pub unsafe extern "C" fn itGetDamageMultiplier(gobj: *mut HSD_GObj) -> f32 {
    core::hint::black_box(0x4D74DC9Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGetDamageMultiplier");
    melee_core::referee_native!(itGetDamageMultiplier, [R(gobj, "HSD_GObj")], f, itGetDamageMultiplier(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let temp_item = (*gobj).user_data as *mut Item;
    (*(*temp_item).xCC_item_attr).x1C_damage_mul
}

/// `it_8026B344`: the item's position offset by its `xBCC` vector (x flipped with facing).
#[inline(never)]
pub unsafe extern "C" fn it_8026B344(gobj: *mut HSD_GObj, pos: *mut Vec3) {
    core::hint::black_box(0x64B51173u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B344");
    melee_core::referee_native!(it_8026B344, [R(gobj, "HSD_GObj"), P(pos, 12)], v, it_8026B344(gobj, pos)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    (*pos).x = fmadds((*ip).facing_dir, (*ip).xBCC_unk.x, (*ip).pos.x);
    (*pos).y = (*ip).pos.y + (*ip).xBCC_unk.y;
    (*pos).z = (*ip).pos.z;
}

/// `itGetGrabRangeX`.
#[inline(never)]
pub unsafe extern "C" fn itGetGrabRangeX(gobj: *mut HSD_GObj) -> f32 {
    core::hint::black_box(0x7742B1CCu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGetGrabRangeX");
    melee_core::referee_native!(itGetGrabRangeX, [R(gobj, "HSD_GObj")], f, itGetGrabRangeX(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*(*gobj).user_data.cast::<Item>()).xBD4_grabRange.x
}

/// `itGetGrabRangeY`.
#[inline(never)]
pub unsafe extern "C" fn itGetGrabRangeY(gobj: *mut HSD_GObj) -> f32 {
    core::hint::black_box(0x7842B35Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGetGrabRangeY");
    melee_core::referee_native!(itGetGrabRangeY, [R(gobj, "HSD_GObj")], f, itGetGrabRangeY(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*(*gobj).user_data.cast::<Item>()).xBD4_grabRange.y
}

/// `it_8026B390`: sets flag 0x15 of the `0xDC8` word.
#[inline(never)]
pub unsafe extern "C" fn it_8026B390(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xFABCB95Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B390");
    melee_core::referee_native!(it_8026B390, [R(gobj, "HSD_GObj")], v, it_8026B390(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDC8_word.flags.set_x15(1);
}

/// `it_8026B3A8`: clears flag 0x15 of the `0xDC8` word.
#[inline(never)]
pub unsafe extern "C" fn it_8026B3A8(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xF2D0347Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B3A8");
    melee_core::referee_native!(it_8026B3A8, [R(gobj, "HSD_GObj")], v, it_8026B3A8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDC8_word.flags.set_x15(0);
}

/// `it_8026B3F8`: stores a fighter article in the article table (m-ex clones record instead).
#[inline(never)]
pub unsafe extern "C" fn it_8026B3F8(article: *mut Article, kind: i32) {
    core::hint::black_box(0x74D7BCE5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B3F8");
    melee_core::referee_native!(it_8026B3F8, [R(article, "Article"), I(kind)], v, it_8026B3F8(article, kind)); // referee: entry hook (gen_entry_hooks.py)
    // TARGET_PC: while an m-ex clone's base onLoad runs in record-only mode the registration is captured.
    if ext::Mex_ItRecord(article, kind) != 0 {
        return;
    }
    *ext::it_804D6D38.offset((kind - It_Kind_Kuriboh) as isize) = article;
}

/// `it_Mex_RegisterIfEmpty`: registers a fighter article only where no loaded fighter already has one.
#[inline(never)]
pub unsafe extern "C" fn it_Mex_RegisterIfEmpty(article: *mut Article, kind: i32) {
    core::hint::black_box(0x71213F82u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_Mex_RegisterIfEmpty");
    let slot = ext::it_804D6D38.add((kind - It_Kind_Kuriboh) as usize);
    if kind >= It_Kind_Kuriboh && kind < It_PKind_Start && (*slot).is_null() {
        *slot = article;
    }
}

/// `it_ResetStageArticleTable`: clears the stage article descriptors (after a scene heap reset).
#[inline(never)]
pub unsafe extern "C" fn it_ResetStageArticleTable() {
    core::hint::black_box(0x02F812A1u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_ResetStageArticleTable");
    for i in 0..30 {
        ext::it_804A0F60[i] = null_mut();
    }
}

/// `Item_StageArticleTableTest`: the disc-free regression of the stage article table (returns the number of
/// failed checks).
#[inline(never)]
pub unsafe extern "C" fn Item_StageArticleTableTest() -> i32 {
    core::hint::black_box(0xD8E3C2B6u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Item_StageArticleTableTest");
    let mut saved: [*mut Article; 30] = [null_mut(); 30];
    let mut old: Article = core::mem::zeroed();
    let mut fresh: Article = core::mem::zeroed();
    let mut model: ItemModelDesc = core::mem::zeroed();
    let mut attr: ItemAttr = core::mem::zeroed();
    let mut joint: HSD_Joint = core::mem::zeroed();
    let mut ip: Item = core::mem::zeroed();
    let mut g: HSD_GObj = core::mem::zeroed();
    let mut failed = 0i32;
    for i in 0..30 {
        saved[i] = ext::it_804A0F60[i];
    }
    fresh.x0_common_attr = &raw mut attr;
    fresh.x10_modelDesc = &raw mut model;
    model.x0_joint = &raw mut joint;
    ip.kind = It_Kind_Nokonoko;
    g.user_data = &raw mut ip as *mut c_void;
    for phase in 0..2 {
        old.x10_modelDesc = if phase != 0 { 0xFF73FF73usize as *mut ItemModelDesc } else { null_mut() };
        ext::it_804A0F60[(It_Kind_Nokonoko - It_Kind_Old_Kuri) as usize] = &raw mut old;
        it_ResetStageArticleTable();
        for i in 0..30 {
            if !ext::it_804A0F60[i].is_null() {
                failed += 1;
            }
        }
        it_8026B40C(&raw mut fresh, It_Kind_Nokonoko);
        ext::Item_80267978(&raw mut g);
        if ip.xC4_article_data != &raw mut fresh {
            failed += 1;
        } else if (*(*ip.xC4_article_data).x10_modelDesc).x0_joint != &raw mut joint
            || (*ip.xC4_article_data).x0_common_attr != &raw mut attr
        {
            failed += 1;
        }
    }
    for i in 0..30 {
        ext::it_804A0F60[i] = saved[i];
    }
    failed
}

/// `it_8026B40C`: stores a stage item article (kinds >= 5000 index the stage's item lookup).
#[inline(never)]
pub unsafe extern "C" fn it_8026B40C(article: *mut Article, kind: i32) {
    core::hint::black_box(0xB98E5E4Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B40C");
    melee_core::referee_native!(it_8026B40C, [R(article, "Article"), I(kind)], v, it_8026B40C(article, kind)); // referee: entry hook (gen_entry_hooks.py)
    if kind >= 5000 {
        ext::Mex_IndexStageItem(article as *mut c_void, kind - 5000);
        return;
    }
    ext::it_804A0F60[(kind - It_Kind_Old_Kuri) as usize] = article;
}

/// `it_8026B424`: the item damage math: `(int)(damage * xB8 + xBC)`.
#[inline(never)]
pub unsafe extern "C" fn it_8026B424(damage: i32) -> f32 {
    core::hint::black_box(0x0288C10Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B424");
    melee_core::referee_native!(it_8026B424, [I(damage)], f, it_8026B424(damage)); // referee: entry hook (gen_entry_hooks.py)
    let itCommonData = ext::it_804D6D28;
    melee_core::ppc::fctiwz_f32(fmadds(damage as f32, (*itCommonData).xB8, (*itCommonData).xBC)) as f32
}

/// `it_8026B47C`: the heal value of a healing item (0 for other kinds).
#[inline(never)]
pub unsafe extern "C" fn it_8026B47C(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xA99500E4u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B47C");
    melee_core::referee_native!(it_8026B47C, [R(gobj, "HSD_GObj")], i, it_8026B47C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let temp_item = item_of(gobj);
    match (*temp_item).kind {
        It_Kind_Heart => (*temp_item).xDD4_itemVar.heart.xDD4_heal as i32,
        It_Kind_Tomato => (*temp_item).xDD4_itemVar.tomato.heal_amount as i32,
        It_Kind_Foods => (*temp_item).xDD4_itemVar.foods.heal_amount as i32,
        It_Kind_Lucky_Egg => (*temp_item).xDD4_itemVar.egg.heal_amount as i32,
        It_Kind_WhispyHealApple => (*temp_item).xDD4_itemVar.whispyapple.xDD4_heal as i32,
        _ => 0,
    }
}

/// `it_8026B4F0`: true for the healing item kinds.
#[inline(never)]
pub unsafe extern "C" fn it_8026B4F0(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x961BE314u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B4F0");
    melee_core::referee_native!(it_8026B4F0, [R(gobj, "HSD_GObj")], i, it_8026B4F0(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let kind = (*item_of(gobj)).kind;
    matches!(
        kind,
        It_Kind_Heart | It_Kind_Tomato | It_Kind_Foods | It_Kind_Coin | It_Kind_Lucky_Egg | It_Kind_WhispyHealApple
    )
}

/// `it_8026B54C`: the float at 0x0 of the item's special attributes.
#[inline(never)]
pub unsafe extern "C" fn it_8026B54C(gobj: *mut HSD_GObj) -> f32 {
    core::hint::black_box(0x1E1B0E30u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B54C");
    melee_core::referee_native!(it_8026B54C, [R(gobj, "HSD_GObj")], f, it_8026B54C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let temp_item = item_of(gobj);
    let unk_attr = (*(*temp_item).xC4_article_data).x4_specialAttributes as *mut itUnkAttributes_legacy;
    (*unk_attr).x0_float
}

/// `it_8026B560`: identical to `it_8026B54C`.
#[inline(never)]
pub unsafe extern "C" fn it_8026B560(gobj: *mut HSD_GObj) -> f32 {
    core::hint::black_box(0x7D2020EBu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B560");
    melee_core::referee_native!(it_8026B560, [R(gobj, "HSD_GObj")], f, it_8026B560(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let temp_item = item_of(gobj);
    let unk_attr = (*(*temp_item).xC4_article_data).x4_specialAttributes as *mut itUnkAttributes_legacy;
    (*unk_attr).x0_float
}

/// `it_8026B574`: the float at 0x4 of the item's special attributes.
#[inline(never)]
pub unsafe extern "C" fn it_8026B574(gobj: *mut HSD_GObj) -> f32 {
    core::hint::black_box(0x731DD296u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B574");
    melee_core::referee_native!(it_8026B574, [R(gobj, "HSD_GObj")], f, it_8026B574(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let temp_item = item_of(gobj);
    let unk_attr = (*(*temp_item).xC4_article_data).x4_specialAttributes as *mut itUnkAttributes_legacy;
    (*unk_attr).x4_float
}

/// `it_8026B5E4`: finds the fighter nearest `vector` and moves `vector2` to its point.
#[inline(never)]
pub unsafe extern "C" fn it_8026B5E4(vector: *mut Vec3, vector2: *mut Vec3, gobj: *mut HSD_GObj) -> *mut HSD_GObj {
    core::hint::black_box(0xEEF1762Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B5E4");
    melee_core::referee_native!(it_8026B5E4, [P(vector, 12), P(vector2, 12), R(gobj, "HSD_GObj")], p, it_8026B5E4(vector, vector2, gobj)); // referee: entry hook (gen_entry_hooks.py)
    let unk_gobj = ext::ftLib_FindNearestOpponent(vector, gobj);
    if !unk_gobj.is_null() {
        ext::ftLib_GetCameraBonePos(unk_gobj, vector2);
    }
    unk_gobj
}

/// `it_8026B634`: the fighter gobj for `arg0` within `farg0`, and its point to `arg1`.
#[inline(never)]
pub unsafe extern "C" fn it_8026B634(arg0: *mut Vec3, arg1: *mut Vec3, arg2: *mut HSD_GObj, farg0: f32) -> *mut HSD_GObj {
    core::hint::black_box(0xBA78C98Bu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B634");
    melee_core::referee_native!(it_8026B634, [P(arg0, 12), P(arg1, 12), R(arg2, "HSD_GObj"), F(farg0)], p, it_8026B634(arg0, arg1, arg2, farg0)); // referee: entry hook (gen_entry_hooks.py)
    let gobj = ext::ftLib_FindNearestOpponentInDir(arg0, arg2, farg0);
    if !gobj.is_null() {
        ext::ftLib_GetCameraBonePos(gobj, arg1);
    }
    gobj
}

/// `it_8026B684`: the facing direction at `pos` (no fighter).
#[inline(never)]
pub unsafe extern "C" fn it_8026B684(pos: *mut Vec3) -> f32 {
    core::hint::black_box(0x385DB968u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B684");
    melee_core::referee_native!(it_8026B684, [P(pos, 12)], f, it_8026B684(pos)); // referee: entry hook (gen_entry_hooks.py)
    ext::ftLib_GetOpponentsDir(pos, null_mut())
}

/// `it_8026B6A8`: facing direction for `pos` with the fighter `arg1`.
#[inline(never)]
pub unsafe extern "C" fn it_8026B6A8(pos: *mut Vec3, arg1: *mut HSD_GObj) -> f32 {
    core::hint::black_box(0x3B89A7EDu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B6A8");
    melee_core::referee_native!(it_8026B6A8, [P(pos, 12), R(arg1, "HSD_GObj")], f, it_8026B6A8(pos, arg1)); // referee: entry hook (gen_entry_hooks.py)
    ext::ftLib_GetOpponentsDir(pos, arg1)
}

/// `it_8026B6C8`: true for the stage-item kinds.
#[inline(never)]
pub unsafe extern "C" fn it_8026B6C8(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x378E1ECFu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B6C8");
    melee_core::referee_native!(it_8026B6C8, [R(gobj, "HSD_GObj")], i, it_8026B6C8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let kind = (*ip).kind;
    if (kind >= It_Kind_Kuriboh && kind < It_Kind_Octarock_Stone)
        || (kind >= It_Kind_Old_Kuri && kind < It_Kind_Arwing_Laser)
    {
        let itemID_3 = (*ip).kind;
        if itemID_3 != It_Kind_Kyasarin_Egg && itemID_3 != It_Kind_WhispyApple {
            return true;
        }
    }
    false
}

/// `it_8026B718`: sets the item's hitlag frames.
#[inline(never)]
pub unsafe extern "C" fn it_8026B718(gobj: *mut HSD_GObj, hitlagFrames: f32) {
    core::hint::black_box(0x9E437446u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B718");
    melee_core::referee_native!(it_8026B718, [R(gobj, "HSD_GObj"), F(hitlagFrames)], v, it_8026B718(gobj, hitlagFrames)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xCBC_hitlagFrames = hitlagFrames;
}

/// `it_8026B724`: sets bit 3 of the `0xDC8` word.
#[inline(never)]
pub unsafe extern "C" fn it_8026B724(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x9C413289u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B724");
    melee_core::referee_native!(it_8026B724, [R(gobj, "HSD_GObj")], v, it_8026B724(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDC8_word.flags.set_x3(1);
}

/// `it_8026B73C`: sets 0x5 when 0x7 is set, clears 0x3.
#[inline(never)]
pub unsafe extern "C" fn it_8026B73C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x8D3EDC55u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B73C");
    melee_core::referee_native!(it_8026B73C, [R(gobj, "HSD_GObj")], v, it_8026B73C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    if (*ip).xDC8_word.flags.x7() != 0 {
        (*ip).xDC8_word.flags.set_x5(1);
    }
    if (*ip).xDC8_word.flags.x3() != 0 {
        (*ip).xDC8_word.flags.set_x3(0);
    }
}

/// `it_8026B774`: true when bit `arg1` of the `0xF` field is set.
#[inline(never)]
pub unsafe extern "C" fn it_8026B774(gobj: *mut HSD_GObj, arg1: u8) -> bool {
    core::hint::black_box(0xA6347654u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B774");
    melee_core::referee_native!(it_8026B774, [R(gobj, "HSD_GObj"), I(arg1)], i, it_8026B774(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    ((*ip).xDC8_word.flags.xF() as i32) & (melee_runtime::cabi::shl(1, arg1 as u32) as i32) != 0
}

/// `itGetMotionId`.
#[inline(never)]
pub unsafe extern "C" fn itGetMotionId(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x7C3D1792u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGetMotionId");
    melee_core::referee_native!(itGetMotionId, [R(gobj, "HSD_GObj")], i, itGetMotionId(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).msid as i32
}

/// `itGetTeamId`.
#[inline(never)]
pub unsafe extern "C" fn itGetTeamId(gobj: *mut HSD_GObj) -> u8 {
    core::hint::black_box(0xE6A21469u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGetTeamId");
    melee_core::referee_native!(itGetTeamId, [R(gobj, "HSD_GObj")], i, itGetTeamId(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).x20_team_id
}

/// `it_8026B7BC`: bit 0x14 of the `0xDC8` word.
#[inline(never)]
pub unsafe extern "C" fn it_8026B7BC(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x8C2AF5DCu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B7BC");
    melee_core::referee_native!(it_8026B7BC, [R(gobj, "HSD_GObj")], i, it_8026B7BC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDC8_word.flags.x14() as i32
}

/// `it_8026B7CC`: the item's `x1C` word.
#[inline(never)]
pub unsafe extern "C" fn it_8026B7CC(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x6C2884E5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B7CC");
    melee_core::referee_native!(it_8026B7CC, [R(gobj, "HSD_GObj")], i, it_8026B7CC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).x1C
}

/// `it_8026B7D8`: common-data global `it_804D6D0C`.
#[inline(never)]
pub unsafe extern "C" fn it_8026B7D8() -> i32 {
    core::hint::black_box(0x9B26904Bu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B7D8");
    melee_core::referee_native!(it_8026B7D8, [], i, it_8026B7D8()); // referee: entry hook (gen_entry_hooks.py)
    ext::it_804D6D0C
}

/// `it_8026B7E0`: common-data global `it_804D6D08`.
#[inline(never)]
pub unsafe extern "C" fn it_8026B7E0() -> i32 {
    core::hint::black_box(0x2D23A48Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B7E0");
    melee_core::referee_native!(it_8026B7E0, [], i, it_8026B7E0()); // referee: entry hook (gen_entry_hooks.py)
    ext::it_804D6D08
}

/// `it_8026B7E8`: bit 1 of the `0xDC8` word.
#[inline(never)]
pub unsafe extern "C" fn it_8026B7E8(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x252397F2u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B7E8");
    melee_core::referee_native!(it_8026B7E8, [R(gobj, "HSD_GObj")], i, it_8026B7E8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDC8_word.flags.x1() as i32
}

/// `RunCallbackUnk` (static inline): calls the interaction proc when set.
unsafe fn RunCallbackUnk(proc_: HSD_GObjInteraction, gobj0: *mut HSD_GObj, gobj1: *mut HSD_GObj) {
    if let Some(f) = proc_ {
        f(gobj0, gobj1);
    }
}

/// `it_8026B894`: clears every reference to `ref_gobj` in the item; true when it was the owner.
#[inline(never)]
pub unsafe extern "C" fn it_8026B894(gobj: *mut HSD_GObj, ref_gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x38171D93u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B894");
    melee_core::referee_native!(it_8026B894, [R(gobj, "HSD_GObj"), R(ref_gobj, "HSD_GObj")], i, it_8026B894(gobj, ref_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let mut result = false;
    if (*ip).owner == ref_gobj {
        (*ip).owner = null_mut();
        result = true;
    }
    if (*ip).xC64_reflectGObj == ref_gobj {
        (*ip).xC64_reflectGObj = null_mut();
    }
    if (*ip).xC90_absorbGObj == ref_gobj {
        (*ip).xC90_absorbGObj = null_mut();
    }
    if (*ip).xCEC_fighterGObj == ref_gobj {
        (*ip).xCEC_fighterGObj = null_mut();
        (*ip).xCB0_source_ply = 6;
    }
    if (*ip).xCF4_fighterGObjUnk == ref_gobj {
        (*ip).xCF4_fighterGObjUnk = null_mut();
    }
    if (*ip).toucher == ref_gobj {
        (*ip).toucher = null_mut();
    }
    result
}

/// `it_8026B924`: the item's timer for the kinds that have one, -1 otherwise.
#[inline(never)]
pub unsafe extern "C" fn it_8026B924(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xB5B35C87u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B924");
    melee_core::referee_native!(it_8026B924, [R(gobj, "HSD_GObj")], i, it_8026B924(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let mut result = -1;
    match (*ip).kind {
        It_Kind_Freeze | It_Kind_Foods | It_Kind_MSBomb | It_Kind_Flipper | It_Kind_LipStick | It_Kind_Harisen => {}
        It_Kind_S_Scope | It_Kind_StarRod | It_Kind_L_Gun | It_Kind_F_Flower => {
            result = (*ip).xD4C;
        }
        _ => {}
    }
    result
}

/// `it_8026B960`: the timer of a bomb-hei or link-bomb (-1 when not counting).
#[inline(never)]
pub unsafe extern "C" fn it_8026B960(gobj: *mut HSD_GObj) -> f32 {
    core::hint::black_box(0x29BD0D7Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B960");
    melee_core::referee_native!(it_8026B960, [R(gobj, "HSD_GObj")], f, it_8026B960(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let mut unk_timer = -1.0f32;
    let ip = item_of(gobj);
    match (*ip).kind {
        It_Kind_BombHei => {
            if (*ip).msid as i32 != 0xB {
                unk_timer = (*ip).xDD4_itemVar.bombhei.xDEC;
            }
        }
        It_Kind_Link_Bomb => {
            if (*ip).msid as i32 != 5 {
                unk_timer = (*ip).xD44_lifeTimer;
            }
        }
        _ => {}
    }
    unk_timer
}

/// `it_8026B9A8`: moves the item to another character's hold (Zelda <-> Sheik transformation).
#[inline(never)]
pub unsafe extern "C" fn it_8026B9A8(gobj: *mut HSD_GObj, arg1: *mut HSD_GObj, arg2: Fighter_Part) {
    core::hint::black_box(0xA69665A8u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B9A8");
    melee_core::referee_native!(it_8026B9A8, [R(gobj, "HSD_GObj"), R(arg1, "HSD_GObj"), I(arg2)], v, it_8026B9A8(gobj, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    let mut vec: Vec3 = core::mem::zeroed();
    let ip = item_of(gobj);
    let states = (*(*ip).xC4_article_data).xC_itemStates;
    let jobj0 = (*gobj).hsd_obj as *mut HSD_JObj;
    let state_desc = (*states).x0_itemStateDesc.as_mut_ptr().add((*ip).anim_id as usize);
    vec.x = 0.0;
    vec.y = 0.0;
    vec.z = 0.0;
    ext::it_8027429C(gobj, &raw mut vec);
    ext::it_802742F4(gobj, arg1, arg2);

    (*ip).xD54_throwNum -= 1;
    (*ip).xDC8_word.flags.set_x14(0);

    if (*ip).anim_id != -1 {
        (*ip).xD0_itemStateDesc = state_desc;
        if !(*ip).xD0_itemStateDesc.is_null() {
            ext::HSD_JObjRemoveAnimAll(jobj0);
            if !(*ip).xC8_joint.is_null() {
                let jobj1 = if jobj0.is_null() { null_mut() } else { (*jobj0).child };
                ext::lb_8000B804(jobj1, (*(*ip).xC8_joint).child);
            }
            let temp_stateDesc = (*ip).xD0_itemStateDesc;
            ext::HSD_JObjAddAnimAll(
                jobj0,
                (*temp_stateDesc).x0_anim_joint,
                (*temp_stateDesc).x4_matanim_joint,
                (*temp_stateDesc).x8_parameters,
            );
            ext::lb_8000BA0C(jobj0, (*ip).x5D0_animFrameSpeed);
            ext::HSD_JObjReqAnimAll(jobj0, 0.0);
            ext::Item_80268E40(ip, state_desc);
        }
        ext::HSD_JObjAnimAll(jobj0);
        ext::it_80279BE0(gobj);
        ext::it_802799E4(gobj);
        return;
    }
    ext::HSD_JObjRemoveAnimAll(jobj0);
    (*ip).x524_cmd.anon_8.u = null_mut();
}

/// `it_8026BAE8`: sets the item's scale to `scl_mul` times its attribute scale.
#[inline(never)]
pub unsafe extern "C" fn it_8026BAE8(gobj: *mut HSD_GObj, scl_mul: f32) {
    core::hint::black_box(0x5D661904u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BAE8");
    melee_core::referee_native!(it_8026BAE8, [R(gobj, "HSD_GObj"), F(scl_mul)], v, it_8026BAE8(gobj, scl_mul)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let item_jobj = (*gobj).hsd_obj as *mut HSD_JObj;
    let scl = scl_mul * (*(*ip).xCC_item_attr).x60_scale;
    (*ip).scl = scl;
    ext::it_80272F7C(item_jobj, scl);
}

/// `it_8026BB20`: clears the JObj flags on the item model.
#[inline(never)]
pub unsafe extern "C" fn it_8026BB20(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x91E93752u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BB20");
    melee_core::referee_native!(it_8026BB20, [R(gobj, "HSD_GObj")], v, it_8026BB20(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_80272A18((*gobj).hsd_obj as *mut HSD_JObj);
}

/// `it_8026BB44`: sets the JObj flags on the item model.
#[inline(never)]
pub unsafe extern "C" fn it_8026BB44(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x99EDC118u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BB44");
    melee_core::referee_native!(it_8026BB44, [R(gobj, "HSD_GObj")], v, it_8026BB44(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_80272A3C((*gobj).hsd_obj as *mut HSD_JObj);
}

/// `it_8026BB68`: adjusts the position to the fighter's bone.
#[inline(never)]
pub unsafe extern "C" fn it_8026BB68(fighter_gobj: *mut HSD_GObj, pos: *mut Vec3) {
    core::hint::black_box(0x11F2FB2Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BB68");
    melee_core::referee_native!(it_8026BB68, [R(fighter_gobj, "HSD_GObj"), P(pos, 12)], v, it_8026BB68(fighter_gobj, pos)); // referee: entry hook (gen_entry_hooks.py)
    ext::ftLib_GetECBCenter(fighter_gobj, pos);
}

/// `it_8026BB88`: the item's position plus half the ECB's vertical extent.
#[inline(never)]
pub unsafe extern "C" fn it_8026BB88(gobj: *mut HSD_GObj, pos: *mut Vec3) {
    core::hint::black_box(0x8DF83B90u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BB88");
    melee_core::referee_native!(it_8026BB88, [R(gobj, "HSD_GObj"), P(pos, 12)], v, it_8026BB88(gobj, pos)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let ecb = &raw mut (*ip).x378_itemColl.ecb;
    let offset_xz = 0.0f32;
    let offset_y = 0.5f32 * ((*ecb).top.y + (*ecb).bottom.y);
    (*pos).x = (*ip).pos.x + offset_xz;
    (*pos).y = (*ip).pos.y + offset_y;
    (*pos).z = (*ip).pos.z + offset_xz;
}

/// `it_8026BBCC`: the last position plus half the ECB's vertical extent.
#[inline(never)]
pub unsafe extern "C" fn it_8026BBCC(gobj: *mut HSD_GObj, pos: *mut Vec3) {
    core::hint::black_box(0xC8750B2Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BBCC");
    melee_core::referee_native!(it_8026BBCC, [R(gobj, "HSD_GObj"), P(pos, 12)], v, it_8026BBCC(gobj, pos)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let coll_data = &raw mut (*ip).x378_itemColl;
    let ecb = &raw mut (*coll_data).xE4_ecb;
    let offset_xz = 0.0f32;
    let offset_y = 0.5f32 * ((*ecb).top.y + (*ecb).bottom.y);
    (*pos).x = (*coll_data).last_pos.x + offset_xz;
    (*pos).y = (*coll_data).last_pos.y + offset_y;
    (*pos).z = (*coll_data).last_pos.z + offset_xz;
}

/// `it_8026BC14`: decrements the owner's hitlag while the item is held.
#[inline(never)]
pub unsafe extern "C" fn it_8026BC14(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x7A78F596u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BC14");
    melee_core::referee_native!(it_8026BC14, [R(gobj, "HSD_GObj")], v, it_8026BC14(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    if !(*ip).owner.is_null() && ext::ftLib_IsFighter((*ip).owner) != 0 {
        ext::ftLib_80086A4C((*ip).owner, (*ip).xCBC_hitlagFrames - 1.0);
    }
}

/// `itGetOwner`.
#[inline(never)]
pub unsafe extern "C" fn itGetOwner(gobj: *mut HSD_GObj) -> *mut HSD_GObj {
    core::hint::black_box(0xED889CECu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGetOwner");
    melee_core::referee_native!(itGetOwner, [R(gobj, "HSD_GObj")], p, itGetOwner(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).owner
}

/// `itGetAttackId`.
#[inline(never)]
pub unsafe extern "C" fn itGetAttackId(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x97F1E7B0u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGetAttackId");
    melee_core::referee_native!(itGetAttackId, [R(gobj, "HSD_GObj")], i, itGetAttackId(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*(*gobj).user_data.cast::<Item>()).xD88_attackID
}

/// `it_8026BC90`: the ECB-adjusted position when the item's owner is a fighter.
#[inline(never)]
pub unsafe extern "C" fn it_8026BC90(gobj: *mut HSD_GObj, pos: *mut Vec3) {
    core::hint::black_box(0x8E8C9CCAu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BC90");
    melee_core::referee_native!(it_8026BC90, [R(gobj, "HSD_GObj"), P(pos, 12)], v, it_8026BC90(gobj, pos)); // referee: entry hook (gen_entry_hooks.py)
    (*pos).z = 0.0;
    (*pos).y = 0.0;
    (*pos).x = 0.0;
    if !gobj.is_null() && ext::ftLib_IsFighter(gobj) != 0 {
        ext::ftLib_GetPos(gobj, pos);
    }
}

/// `it_8026BCF4`: clears `xDCD` bit 2.
#[inline(never)]
pub unsafe extern "C" fn it_8026BCF4(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x8C58BE41u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BCF4");
    melee_core::referee_native!(it_8026BCF4, [R(gobj, "HSD_GObj")], v, it_8026BCF4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDCD_flag.x0.set_b2(0);
}

/// `it_8026BD0C`: sets `xDCD` bit 2.
#[inline(never)]
pub unsafe extern "C" fn it_8026BD0C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x2E9B43DFu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BD0C");
    melee_core::referee_native!(it_8026BD0C, [R(gobj, "HSD_GObj")], v, it_8026BD0C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDCD_flag.x0.set_b2(1);
}

/// `it_8026BD24`: sets `xDD0` bit 3.
#[inline(never)]
pub unsafe extern "C" fn it_8026BD24(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x1796A27Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BD24");
    melee_core::referee_native!(it_8026BD24, [R(gobj, "HSD_GObj")], v, it_8026BD24(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDD0_flag.x0.set_b3(1);
}

/// `it_8026BD3C`: sets `xDCC` bit 3.
#[inline(never)]
pub unsafe extern "C" fn it_8026BD3C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x86998FD0u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BD3C");
    melee_core::referee_native!(it_8026BD3C, [R(gobj, "HSD_GObj")], v, it_8026BD3C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDCC_flag.set_b3(1);
}

/// `it_8026BD54`: clears `xDCC` bit 3.
#[inline(never)]
pub unsafe extern "C" fn it_8026BD54(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x19A7EEC3u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BD54");
    melee_core::referee_native!(it_8026BD54, [R(gobj, "HSD_GObj")], v, it_8026BD54(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDCC_flag.set_b3(0);
}

/// `it_8026BD6C`: sets `xDCD` bit 3.
#[inline(never)]
pub unsafe extern "C" fn it_8026BD6C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x7EA03EFDu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BD6C");
    melee_core::referee_native!(it_8026BD6C, [R(gobj, "HSD_GObj")], v, it_8026BD6C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDCD_flag.x0.set_b3(1);
}

/// `it_8026BD84`: sets `xDCD` bit 4.
#[inline(never)]
pub unsafe extern "C" fn it_8026BD84(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xABAF905Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BD84");
    melee_core::referee_native!(it_8026BD84, [R(gobj, "HSD_GObj")], v, it_8026BD84(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDCD_flag.x0.set_b4(1);
}

/// `it_8026BD9C`: sets bit 0x1A of the `0xDC8` word.
#[inline(never)]
pub unsafe extern "C" fn it_8026BD9C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x86B194B6u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BD9C");
    melee_core::referee_native!(it_8026BD9C, [R(gobj, "HSD_GObj")], v, it_8026BD9C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDC8_word.flags.set_x1A(1);
}

/// `it_8026BDB4`: clears bit 0x1A of the `0xDC8` word.
#[inline(never)]
pub unsafe extern "C" fn it_8026BDB4(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x16D02F4Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BDB4");
    melee_core::referee_native!(it_8026BDB4, [R(gobj, "HSD_GObj")], v, it_8026BDB4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDC8_word.flags.set_x1A(0);
}

/// `it_8026BDCC`: the flag set that makes an item a free projectile (several inlined setters).
#[inline(never)]
pub unsafe extern "C" fn it_8026BDCC(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x25D28580u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BDCC");
    melee_core::referee_native!(it_8026BDCC, [R(gobj, "HSD_GObj")], v, it_8026BDCC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    (*ip).xDD0_flag.x0.set_b3(0);
    (*ip).xDCC_flag.set_b3(1);
    (*ip).xDCD_flag.x0.set_b3(0);
    (*ip).xDCD_flag.x0.set_b4(0);
    (*ip).xDC8_word.flags.set_x1A(1);
}

/// `it_8026BE28`: the inverse of `it_8026BDCC`.
#[inline(never)]
pub unsafe extern "C" fn it_8026BE28(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x1237C637u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BE28");
    melee_core::referee_native!(it_8026BE28, [R(gobj, "HSD_GObj")], v, it_8026BE28(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    (*ip).xDD0_flag.x0.set_b3(1);
    (*ip).xDCC_flag.set_b3(0);
    (*ip).xDCD_flag.x0.set_b3(1);
    (*ip).xDCD_flag.x0.set_b4(1);
    (*ip).xDC8_word.flags.set_x1A(0);
}

/// `it_8026BE84`: spawns the bomb-rain item for `bobOmbRain`'s kind and applies its flags.
#[inline(never)]
pub unsafe extern "C" fn it_8026BE84(bobOmbRain: *mut BobOmbRain) -> *mut HSD_GObj {
    core::hint::black_box(0x0A46C429u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BE84");
    melee_core::referee_native!(it_8026BE84, [R(bobOmbRain, "BobOmbRain")], p, it_8026BE84(bobOmbRain)); // referee: entry hook (gen_entry_hooks.py)
    let mut gobj: *mut HSD_GObj = null_mut();
    if ext::gm_8016B238() != 0 && (*bobOmbRain).x14 != 6 {
        return null_mut();
    }
    let bobomb_id = (*bobOmbRain).x14;
    match bobomb_id {
        1 => {
            if ext::it_8026D324(It_Kind_Box) != 0 {
                gobj = ext::it_80286088((*bobOmbRain).x0);
            }
        }
        20 => {
            gobj = ext::itFlipper_Spawn((*bobOmbRain).x4);
        }
        8 => {
            gobj = ext::it_80283AE4((*bobOmbRain).x0, &raw mut (*bobOmbRain).x8_vec, (*bobOmbRain).x18);
            if !gobj.is_null() {
                let ip = item_of(gobj);
                match (*ip).kind {
                    It_Kind_Heart => ext::it_80283BD4(gobj),
                    It_Kind_Tomato => ext::it_8028428C(gobj),
                    _ => {}
                }
            }
        }
        9 => {
            gobj = ext::it_802841B4((*bobOmbRain).x0, &raw mut (*bobOmbRain).x8_vec, (*bobOmbRain).x18);
            if !gobj.is_null() {
                let ip = item_of(gobj);
                match (*ip).kind {
                    It_Kind_Heart => ext::it_80283BD4(gobj),
                    It_Kind_Tomato => ext::it_8028428C(gobj),
                    _ => {}
                }
            }
        }
        4 => {
            if ext::it_8026D324(It_Kind_Kusudama) != 0 {
                gobj = ext::it_802896CC(&raw mut (*bobOmbRain).x8_vec);
                if !gobj.is_null() {
                    ext::it_80274F10(gobj);
                }
            }
        }
        12 => {
            gobj = ext::itSword_Spawn(&raw mut (*bobOmbRain).x8_vec);
            if !gobj.is_null() {
                ext::it_80274F10(gobj);
            }
        }
        21 => {
            gobj = ext::it_80291BE0(&raw mut (*bobOmbRain).x8_vec);
            if !gobj.is_null() {
                ext::it_80274F10(gobj);
            }
        }
        25 => {
            gobj = ext::it_80292D48(&raw mut (*bobOmbRain).x8_vec);
            if !gobj.is_null() {
                ext::it_80274F10(gobj);
            }
        }
        31 => {
            gobj = ext::it_80294DC0(&raw mut (*bobOmbRain).x8_vec);
            if !gobj.is_null() {
                ext::it_80274F10(gobj);
            }
        }
        11 => {
            gobj = ext::it_80284854(&raw mut (*bobOmbRain).x8_vec);
            if !gobj.is_null() {
                ext::it_80274F10(gobj);
            }
        }
        6 => {
            // The C falls through into `default` here (gobj = NULL).
            ext::it_8027D670(&raw mut (*bobOmbRain).x8_vec);
            gobj = null_mut();
        }
        _ => {
            gobj = null_mut();
        }
    }

    if !gobj.is_null() && (*bobOmbRain).x1C.x0.b0() != 0 {
        let ip = item_of(gobj);
        (*ip).xDD0_flag.x0.set_b3(1);
        (*ip).xDCC_flag.set_b3(0);
        (*ip).xDCD_flag.x0.set_b3(1);
        (*ip).xDCD_flag.x0.set_b4(1);
        (*ip).xDC8_word.flags.set_x1A(0);
    }
    gobj
}

/// `it_8026C100`: the item's collision data (the fighter's for a fighter-owned item, else the item's own).
#[inline(never)]
pub unsafe extern "C" fn it_8026C100(gobj: *mut HSD_GObj) -> *mut CollData {
    core::hint::black_box(0x04009F0Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026C100");
    melee_core::referee_native!(it_8026C100, [R(gobj, "HSD_GObj")], p, it_8026C100(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let mut collDataPtr: *mut CollData = null_mut();
    match ext::it_80272D40(gobj) {
        0 => {
            collDataPtr = ext::ftLib_GetCollData(gobj);
        }
        1 => {
            let ip = item_of(gobj);
            collDataPtr = &raw mut (*ip).x378_itemColl;
        }
        _ => {}
    }
    collDataPtr
}

/// `it_8026C16C`: a hammer's head breaks off when it is headless or out of durability.
#[inline(never)]
pub unsafe extern "C" fn it_8026C16C(gobj: *mut HSD_GObj, is_headless: i32) {
    core::hint::black_box(0xA6FB8F77u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026C16C");
    melee_core::referee_native!(it_8026C16C, [R(gobj, "HSD_GObj"), I(is_headless)], v, it_8026C16C(gobj, is_headless)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    if (*ip).xD4C <= 0 {
        ext::it_802725D4(gobj);
    } else if is_headless != 0 {
        ext::it_80272784(gobj);
    } else {
        ext::it_802725D4(gobj);
    }
}

/// `it_8026C1B4`: true when the item has a hitbox.
#[inline(never)]
pub unsafe extern "C" fn it_8026C1B4(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x142DD7DAu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026C1B4");
    melee_core::referee_native!(it_8026C1B4, [R(gobj, "HSD_GObj")], i, it_8026C1B4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_80275870(gobj)
}

/// `it_8026C1D4`: the L-Gun's timer (from its special attributes).
#[inline(never)]
pub unsafe extern "C" fn it_8026C1D4() -> u32 {
    core::hint::black_box(0x101EC704u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026C1D4");
    melee_core::referee_native!(it_8026C1D4, [], i, it_8026C1D4()); // referee: entry hook (gen_entry_hooks.py)
    let lgun = (**ext::it_804D6D24.add(It_Kind_L_Gun as usize)).x4_specialAttributes as *mut itLGun_ItemVars;
    (*lgun).timer as u32
}

/// `it_8026C1E8`: true when the item is free (no grab victim, and not attached to an owner).
#[inline(never)]
pub unsafe extern "C" fn it_8026C1E8(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x0A20FC29u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026C1E8");
    melee_core::referee_native!(it_8026C1E8, [R(gobj, "HSD_GObj")], i, it_8026C1E8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    if !(*ip).grab_victim.is_null() || ((*ip).xDC8_word.flags.x13() != 0 && !(*ip).owner.is_null()) {
        return false;
    }
    true
}

/// `it_8026C220`: records the owner's port number on the item.
#[inline(never)]
pub unsafe extern "C" fn it_8026C220(gobj: *mut HSD_GObj, fighter_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x4CBA127Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026C220");
    melee_core::referee_native!(it_8026C220, [R(gobj, "HSD_GObj"), R(fighter_gobj, "HSD_GObj")], v, it_8026C220(gobj, fighter_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    (*ip).xCB0_source_ply = ext::ftLib_GetPlayerIndex(fighter_gobj) as _;
}

/// `it_8026C258`: the nearest item to `pos` that a Samus homing missile can lock onto.
#[inline(never)]
pub unsafe extern "C" fn it_8026C258(pos: *mut Vec3, facing_dir: f32) -> *mut HSD_GObj {
    core::hint::black_box(0x4AA8C638u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026C258");
    melee_core::referee_native!(it_8026C258, [P(pos, 12), F(facing_dir)], p, it_8026C258(pos, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    let mut min_sq_dist = f32::MAX;
    let mut result: *mut HSD_GObj = null_mut();
    let mut cur = *ext::HSD_GObjPLinkHead.add(HSD_GOBJ_PLINK_ITEM as usize);
    while !cur.is_null() {
        let ip = item_of(cur);
        let hold_kind = (*ip).hold_kind as u32;
        if (hold_kind == ITEM_UNK_MATO || hold_kind == ITEM_UNK_LOCKON || (hold_kind == ITEM_UNK_ENEMY) as i32 != 0 || hold_kind == ITEM_UNK_7)
            && (*ip).grab_victim.is_null()
            && (!((*ip).xDC8_word.flags.x13() != 0) || (*ip).owner.is_null())
            && (facing_dir as f64 != -1.0 || !((*ip).pos.x > (*pos).x))
            && (facing_dir as f64 != 1.0 || !((*ip).pos.x < (*pos).x))
        {
            let dist_x = (*pos).x - (*ip).pos.x;
            let dist_y = (*pos).y - (*ip).pos.y;
            let sq_dist = fmadds(dist_x, dist_x, dist_y * dist_y);
            if sq_dist < min_sq_dist {
                min_sq_dist = sq_dist;
                result = cur;
            }
        }
        cur = (*cur).next;
    }
    result
}

/// `it_8026C334`: the item's position plus its ECB bottom offset.
#[inline(never)]
pub unsafe extern "C" fn it_8026C334(gobj: *mut HSD_GObj, pos: *mut Vec3) {
    core::hint::black_box(0x5EDE0EE5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026C334");
    melee_core::referee_native!(it_8026C334, [R(gobj, "HSD_GObj"), P(pos, 12)], v, it_8026C334(gobj, pos)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let offset_xz = 0.0f32;
    let offset_y = (*ip).x378_itemColl.ecb.bottom.y;
    (*pos).x = (*ip).pos.x + offset_xz;
    (*pos).y = (*ip).pos.y + offset_y;
    (*pos).z = (*ip).pos.z + offset_xz;
}

/// `it_8026C368`: runs the explosion callback of a bomb that was flagged by its collision (bit 7).
#[inline(never)]
pub unsafe extern "C" fn it_8026C368(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xE4E59D9Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026C368");
    melee_core::referee_native!(it_8026C368, [R(gobj, "HSD_GObj")], v, it_8026C368(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    if (*ip).x378_itemColl.x34_flags.b7() != 0 {
        match (*ip).kind {
            It_Kind_BombHei => {
                ext::it_8027D730(gobj);
                return;
            }
            It_Kind_MSBomb => {
                ext::it_8028FE90(gobj);
                return;
            }
            It_Kind_Link_Bomb | It_Kind_CLink_Bomb => {
                ext::it_8029D968(gobj);
                return;
            }
            It_PKind_Marumine => {
                ext::it_802D09D0(gobj);
                return;
            }
            _ => {
                (*ip).destroy_type = 0;
                ext::Item_8026A8EC(gobj);
            }
        }
    }
}

// ---- functions of the C file that the first pass left to itlib (their C signatures, ported here) ----

/// `itIsHeavy`: the attribute's `x0_is_heavy` bit.
#[inline(never)]
pub unsafe extern "C" fn itIsHeavy(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x718B17CAu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itIsHeavy");
    melee_core::referee_native!(itIsHeavy, [R(gobj, "HSD_GObj")], i, itIsHeavy(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let temp_item = (*gobj).user_data as *mut Item;
    (*(*temp_item).xCC_item_attr).x0_is_heavy() != 0
}

/// `itGetKind`.
#[inline(never)]
pub unsafe extern "C" fn itGetKind(gobj: *mut HSD_GObj) -> ItemKind {
    core::hint::black_box(0x267C743Bu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGetKind");
    melee_core::referee_native!(itGetKind, [R(gobj, "HSD_GObj")], i, itGetKind(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).kind
}

/// `it_8026B30C`: the attribute's `x0_78` field.
#[inline(never)]
pub unsafe extern "C" fn it_8026B30C(gobj: *mut HSD_GObj) -> enum_t {
    core::hint::black_box(0x81AAB1BEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B30C");
    melee_core::referee_native!(it_8026B30C, [R(gobj, "HSD_GObj")], i, it_8026B30C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*(*item_of(gobj)).xCC_item_attr).x0_78() as enum_t
}

/// `itGetHoldKind`: the attribute's `x0_hold_kind` field.
#[inline(never)]
pub unsafe extern "C" fn itGetHoldKind(gobj: *mut HSD_GObj) -> Item_HoldKinds {
    core::hint::black_box(0x0A6ACE32u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGetHoldKind");
    melee_core::referee_native!(itGetHoldKind, [R(gobj, "HSD_GObj")], i, itGetHoldKind(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*(*item_of(gobj)).xCC_item_attr).x0_hold_kind() as Item_HoldKinds
}

/// `it_8026B3C0`: counts the item gobjs of `kind`.
#[inline(never)]
pub unsafe extern "C" fn it_8026B3C0(kind: ItemKind) -> i32 {
    core::hint::black_box(0xDECB97D0u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B3C0");
    melee_core::referee_native!(it_8026B3C0, [I(kind)], i, it_8026B3C0(kind)); // referee: entry hook (gen_entry_hooks.py)
    let mut i = 0;
    let mut unk = *ext::HSD_GObjPLinkHead.add(HSD_GOBJ_PLINK_ITEM as usize);
    while !unk.is_null() {
        let temp_item = (*unk).user_data as *mut Item;
        if (*temp_item).kind == kind {
            i += 1;
        }
        unk = (*unk).next;
    }
    i
}

/// `it_8026B588`: `it_804D6D28->xDC`.
#[inline(never)]
pub unsafe extern "C" fn it_8026B588() -> i32 {
    core::hint::black_box(0x0138F59Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B588");
    melee_core::referee_native!(it_8026B588, [], i, it_8026B588()); // referee: entry hook (gen_entry_hooks.py)
    (*ext::it_804D6D28).xDC
}

/// `it_8026B594`: true for a projectile item with no ammo left.
#[inline(never)]
pub unsafe extern "C" fn it_8026B594(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xEF369AB0u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B594");
    melee_core::referee_native!(it_8026B594, [R(gobj, "HSD_GObj")], i, it_8026B594(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let kind = (*ip).kind;
    if kind == It_Kind_L_Gun || kind == It_Kind_S_Scope || kind == It_Kind_StarRod || kind == It_Kind_LipStick || kind == It_Kind_F_Flower {
        if (*ip).xD4C <= 0 {
            return true;
        }
    }
    false
}

/// `it_8026B7F8`: runs each item's `evt_unk` callback for `fighter_gobj` and releases the items it owned.
#[inline(never)]
pub unsafe extern "C" fn it_8026B7F8(fighter_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x1F214FE9u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026B7F8");
    melee_core::referee_native!(it_8026B7F8, [R(fighter_gobj, "HSD_GObj")], v, it_8026B7F8(fighter_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let mut cur = *ext::HSD_GObjPLinkHead.add(HSD_GOBJ_PLINK_ITEM as usize);
    while !cur.is_null() {
        let ip = item_of(cur);
        let owner = (*ip).owner;
        if let Some(proc_) = (*(*ip).xB8_itemLogicTable).evt_unk {
            proc_(cur, fighter_gobj);
        }
        if (*ip).xDC8_word.flags.x13() != 0 && owner == fighter_gobj {
            ext::Item_8026A8EC(cur);
        }
        cur = (*cur).next;
    }
}

/// `it_8026BC68`: `xDD0_flag.b0`.
#[inline(never)]
pub unsafe extern "C" fn it_8026BC68(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x088090E5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026BC68");
    melee_core::referee_native!(it_8026BC68, [R(gobj, "HSD_GObj")], i, it_8026BC68(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(gobj)).xDD0_flag.x0.b0() != 0
}

/// `it_8026C3FC`: sets bit 3 of the `0xDC8` word of every item gobj.
#[inline(never)]
pub unsafe extern "C" fn it_8026C3FC() {
    core::hint::black_box(0xA0FB560Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026C3FC");
    melee_core::referee_native!(it_8026C3FC, [], v, it_8026C3FC()); // referee: entry hook (gen_entry_hooks.py)
    let mut cur = *ext::HSD_GObjPLinkHead.add(HSD_GOBJ_PLINK_ITEM as usize);
    while !cur.is_null() {
        it_8026B724(cur);
        cur = (*cur).next;
    }
}

/// `it_8026C42C`: the `it_8026B73C` flag toggle for every item gobj.
#[inline(never)]
pub unsafe extern "C" fn it_8026C42C() {
    core::hint::black_box(0xA7F8EED0u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026C42C");
    melee_core::referee_native!(it_8026C42C, [], v, it_8026C42C()); // referee: entry hook (gen_entry_hooks.py)
    let mut cur = *ext::HSD_GObjPLinkHead.add(HSD_GOBJ_PLINK_ITEM as usize);
    while !cur.is_null() {
        let ip = item_of(cur);
        if (*ip).xDC8_word.flags.x7() != 0 {
            (*ip).xDC8_word.flags.set_x5(1);
        }
        if (*ip).xDC8_word.flags.x3() != 0 {
            (*ip).xDC8_word.flags.set_x3(0);
        }
        cur = (*cur).next;
    }
}

// ---- folded from itfwd.rs (consolidation steps 21/22) ----
/// `it_8026C1B4` (src/melee/it/it_26B1.c): `return it_80275870(..)`.
pub fn it_8026c1b4(ip: &mut Item) -> bool {
    melee_core::ct!("it_8026c1b4");
    melee_core::referee_native!(it_8026C1B4, [R(ip as *const _ as *mut u8, "Item")], i, it_8026c1b4(ip)); // referee: entry hook (gen_entry_hooks.py)
    it_80275870(ip)
}

// ---- folded from itkinds12.rs (consolidation steps 21/22) ----
// ---- it_26B1.c -------------------------------------------------------------------------

/// `it_8026B1D4`: hitbox damage, plus a speed bonus (`k5 * |vel| + k6`, at least 1) when
/// `xDC8_word.flags.x14` is set. `common` is `it_804D6D28`.
/// # Safety
/// `gobj` is a live item GObj.
pub unsafe fn it_8026b1d4(gobj: *mut HSD_GObj, cap: &HitCapsule, common: &ItemCommonData) -> f32 {
    melee_core::ct!("it_8026b1d4");
    melee_core::referee_native!(it_8026B1D4, [R(gobj, "HSD_GObj"), R(cap as *const _ as *mut u8, "HitCapsule"), R(common as *const _ as *mut u8, "ItemCommonData")], f, it_8026b1d4(gobj, cap, common)); // referee: entry hook (gen_entry_hooks.py)
    let mut ret = cap.damage;
    let ip = item(gobj);
    if ip.xDC8_word.flags.x14() != 0 {
        let v = &ip.x40_vel;
        // squares of ip->x40_vel fields: not fused on the console (notes/fp-audit.md)
        let speed = sqrtf(v.x * v.x + v.y * v.y + v.z * v.z);
        ret = fmadds(speed, common.x80_float[5], ret);
        ret += common.x80_float[6];
        if ret as f64 <= 1.0 {
            return 1.0;
        }
    }
    ret
}

/// `it_8026B7D8`: `it_804D6D0C`.
pub fn it_8026b7d8(it_804d6d0c: &i32) -> i32 {
    melee_core::ct!("it_8026b7d8");
    melee_core::referee_native!(it_8026B7D8, [P(it_804d6d0c as *const _ as *const u8, 4)], i, it_8026b7d8(it_804d6d0c)); // referee: entry hook (gen_entry_hooks.py)
    *it_804d6d0c
}

/// `it_8026B7E0`: `it_804D6D08`.
pub fn it_8026b7e0(it_804d6d08: &i32) -> i32 {
    melee_core::ct!("it_8026b7e0");
    melee_core::referee_native!(it_8026B7E0, [P(it_804d6d08 as *const _ as *const u8, 4)], i, it_8026b7e0(it_804d6d08)); // referee: entry hook (gen_entry_hooks.py)
    *it_804d6d08
}

/// `it_8026C1D4`: the L-Gun article's `timer`. `tbl` is `it_804D6D24`.
/// # Safety
/// `tbl[It_Kind_L_Gun]` and its special attributes are valid.
pub unsafe fn it_8026c1d4(tbl: *const *mut Article) -> u32 {
    melee_core::ct!("it_8026c1d4");
    let a = *tbl.add(It_Kind_L_Gun as usize);
    (*((*a).x4_specialAttributes as *const itLGun_ItemVars)).timer as u32
}

/// `it_8026C258`: the nearest (2D) target / lock-on / enemy / kind-7 item, not grabbed and not
/// owned with `x13` set, on the `facing_dir` side of `pos` (both sides unless +-1).
/// # Safety
/// `head` is the item p-link list (each user data an Item).
pub unsafe fn it_8026c258(head: *mut HSD_GObj, pos: &GcVec, facing_dir: f32) -> *mut HSD_GObj {
    melee_core::ct!("it_8026c258");
    let mut min_sq_dist = f32::MAX;
    let mut result = core::ptr::null_mut();
    let mut cur = head;
    while !cur.is_null() {
        let ip = item(cur);
        let hk = ip.hold_kind;
        if (hk == 4 || hk == 5 || hk == 6 || hk == 7)
            && ip.grab_victim.is_null()
            && (ip.xDC8_word.flags.x13() == 0 || ip.owner.is_null())
            && (facing_dir != -1.0 || !(ip.pos.x > pos.x))
            && (facing_dir != 1.0 || !(ip.pos.x < pos.x))
        {
            let dx = pos.x - ip.pos.x;
            let dy = pos.y - ip.pos.y;
            let sq = fmadds(dx, dx, dy * dy);
            if sq < min_sq_dist {
                min_sq_dist = sq;
                result = cur;
            }
        }
        cur = (*cur).next;
    }
    result
}

// ---- folded from itlib.rs (consolidation steps 21/22) ----
// ---- it_26B1.c -------------------------------------------------------------------------

/// `it_8026B294`: the item's position.
pub fn it_8026b294(ip: &Item, pos: &mut GcVec) {
    melee_core::ct!("it_8026b294");
    *pos = ip.pos;
}

/// `it_8026B2D8` (`x0_is_heavy == 1`; the same for a 1-bit field).
/// # Safety
/// `ip.xCC_item_attr` must be valid.
pub unsafe fn it_8026b2d8(ip: &Item) -> bool {
    melee_core::ct!("it_8026b2d8");
    melee_core::referee_native!(it_8026B2D8, [R(ip as *const _ as *mut u8, "Item")], i, it_8026b2d8(ip)); // referee: entry hook (gen_entry_hooks.py)
    (*ip.xCC_item_attr).x0_is_heavy() == 1
}

/// `it_8026B30C`: `xCC_item_attr->x0_78` (unsigned 4-bit field).
/// # Safety
/// `ip.xCC_item_attr` must be valid.
pub unsafe fn it_8026b30c(ip: &Item) -> i32 {
    melee_core::ct!("it_8026b30c");
    melee_core::referee_native!(it_8026B30C, [R(ip as *const _ as *mut u8, "Item")], i, it_8026b30c(ip)); // referee: entry hook (gen_entry_hooks.py)
    (*ip.xCC_item_attr).x0_78() as i32
}

/// `it_8026B344`. 1 fused site: `x = fmadds(facing_dir, xBCC.x, pos.x)`.
pub fn it_8026b344(ip: &Item, pos: &mut GcVec) {
    melee_core::ct!("it_8026b344");
    pos.x = fmadds(ip.facing_dir, ip.xBCC_unk.x, ip.pos.x);
    pos.y = ip.pos.y + ip.xBCC_unk.y;
    pos.z = ip.pos.z;
}

/// `it_8026B390`: `xDC8_word.flags.x15 = 1`.
pub fn it_8026b390(ip: &mut Item) {
    melee_core::ct!("it_8026b390");
    melee_core::referee_native!(it_8026B390, [R(ip as *const _ as *mut u8, "Item")], v, it_8026b390(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDC8_word.flags.set_x15(1);
}

/// `it_8026B3A8`: `xDC8_word.flags.x15 = 0`.
pub fn it_8026b3a8(ip: &mut Item) {
    melee_core::ct!("it_8026b3a8");
    melee_core::referee_native!(it_8026B3A8, [R(ip as *const _ as *mut u8, "Item")], v, it_8026b3a8(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDC8_word.flags.set_x15(0);
}

/// `it_8026B424`. `common` is the C global `it_804D6D28`. 1 fused site:
/// `fmadds((f32) damage, xB8, xBC)`; `(int)` is gwtool's saturating conversion (= Rust `as`).
pub fn it_8026b424(damage: i32, common: &ItemCommonData) -> f32 {
    melee_core::ct!("it_8026b424");
    melee_core::referee_native!(it_8026B424, [I(damage), R(common as *const _ as *mut u8, "ItemCommonData")], f, it_8026b424(damage, common)); // referee: entry hook (gen_entry_hooks.py)
    melee_core::ppc::fctiwz_f32(fmadds(damage as f32, common.xB8, common.xBC)) as f32
}

/// `it_8026B47C`: heal value of the healing items, else 0.
pub fn it_8026b47c(ip: &Item) -> i32 {
    melee_core::ct!("it_8026b47c");
    melee_core::referee_native!(it_8026B47C, [R(ip as *const _ as *mut u8, "Item")], i, it_8026b47c(ip)); // referee: entry hook (gen_entry_hooks.py)
    let v = &ip.xDD4_itemVar;
    unsafe {
        match ip.kind {
            It_Kind_Heart => v.heart.xDD4_heal,
            It_Kind_Tomato => v.tomato.heal_amount,
            It_Kind_Foods => v.foods.heal_amount as i32,
            It_Kind_Lucky_Egg => v.egg.heal_amount,
            It_Kind_WhispyHealApple => v.whispyapple.xDD4_heal,
            _ => 0,
        }
    }
}

/// `it_8026B4F0`: is a healing item.
pub fn it_8026b4f0(ip: &Item) -> bool {
    melee_core::ct!("it_8026b4f0");
    melee_core::referee_native!(it_8026B4F0, [R(ip as *const _ as *mut u8, "Item")], i, it_8026b4f0(ip)); // referee: entry hook (gen_entry_hooks.py)
    matches!(ip.kind, It_Kind_Heart | It_Kind_Tomato | It_Kind_Foods | It_Kind_Coin
        | It_Kind_Lucky_Egg | It_Kind_WhispyHealApple)
}

/// `it_8026B54C`: special attributes `x0_float`.
/// # Safety
/// `ip.xC4_article_data` and its `x4_specialAttributes` must be valid.
pub unsafe fn it_8026b54c(ip: &Item) -> f32 {
    melee_core::ct!("it_8026b54c");
    melee_core::referee_native!(it_8026B54C, [R(ip as *const _ as *mut u8, "Item")], f, it_8026b54c(ip)); // referee: entry hook (gen_entry_hooks.py)
    unk_attrs(ip).x0_float
}

/// `it_8026B560` (same body as `it_8026B54C`).
/// # Safety
/// As `it_8026b54c`.
pub unsafe fn it_8026b560(ip: &Item) -> f32 {
    melee_core::ct!("it_8026b560");
    melee_core::referee_native!(it_8026B560, [R(ip as *const _ as *mut u8, "Item")], f, it_8026b560(ip)); // referee: entry hook (gen_entry_hooks.py)
    unk_attrs(ip).x0_float
}

/// `it_8026B574`: special attributes `x4_float`.
/// # Safety
/// As `it_8026b54c`.
pub unsafe fn it_8026b574(ip: &Item) -> f32 {
    melee_core::ct!("it_8026b574");
    melee_core::referee_native!(it_8026B574, [R(ip as *const _ as *mut u8, "Item")], f, it_8026b574(ip)); // referee: entry hook (gen_entry_hooks.py)
    unk_attrs(ip).x4_float
}

/// `it_8026B588`: `it_804D6D28->xDC`.
pub fn it_8026b588(common: &ItemCommonData) -> i32 {
    melee_core::ct!("it_8026b588");
    melee_core::referee_native!(it_8026B588, [R(common as *const _ as *mut u8, "ItemCommonData")], i, it_8026b588(common)); // referee: entry hook (gen_entry_hooks.py)
    common.xDC
}

/// `it_8026B594`: a shooting item with no ammo left. (The C case list falls through to
/// `default`; Harisen is listed under `default`.)
pub fn it_8026b594_fp(ip: &Item) -> bool {
    melee_core::ct!("it_8026b594_fp");
    match ip.kind {
        It_Kind_L_Gun | It_Kind_S_Scope | It_Kind_StarRod | crate::layout::It_Kind_LipStick
        | It_Kind_F_Flower => ip.xD4C <= 0,
        _ => false,
    }
}

/// `it_8026B6C8`: is a stage item (Kuriboh..Octarock_Stone or Old_Kuri..Arwing_Laser), except
/// Kyasarin_Egg and WhispyApple.
pub fn it_8026b6c8(ip: &Item) -> bool {
    melee_core::ct!("it_8026b6c8");
    melee_core::referee_native!(it_8026B6C8, [R(ip as *const _ as *mut u8, "Item")], i, it_8026b6c8(ip)); // referee: entry hook (gen_entry_hooks.py)
    let kind = ip.kind;
    if (kind >= It_Kind_Kuriboh && kind < It_Kind_Octarock_Stone)
        || (kind >= It_Kind_Old_Kuri && kind < It_Kind_Arwing_Laser)
    {
        if kind != It_Kind_Kyasarin_Egg && kind != It_Kind_WhispyApple {
            return true;
        }
    }
    false
}

/// `it_8026B718`.
pub fn it_8026b718(ip: &mut Item, hitlag_frames: f32) {
    melee_core::ct!("it_8026b718");
    melee_core::referee_native!(it_8026B718, [R(ip as *const _ as *mut u8, "Item"), F(hitlag_frames)], v, it_8026b718(ip, hitlag_frames)); // referee: entry hook (gen_entry_hooks.py)
    ip.xCBC_hitlagFrames = hitlag_frames;
}

/// `it_8026B724`: `xDC8_word.flags.x3 = 1`.
pub fn it_8026b724(ip: &mut Item) {
    melee_core::ct!("it_8026b724");
    melee_core::referee_native!(it_8026B724, [R(ip as *const _ as *mut u8, "Item")], v, it_8026b724(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDC8_word.flags.set_x3(1);
}

/// `it_8026B73C`.
pub fn it_8026b73c(ip: &mut Item) {
    melee_core::ct!("it_8026b73c");
    melee_core::referee_native!(it_8026B73C, [R(ip as *const _ as *mut u8, "Item")], v, it_8026b73c(ip)); // referee: entry hook (gen_entry_hooks.py)
    if ip.xDC8_word.flags.x7() != 0 {
        ip.xDC8_word.flags.set_x5(1);
    }
    if ip.xDC8_word.flags.x3() != 0 {
        ip.xDC8_word.flags.set_x3(0);
    }
}

/// `it_8026B774`: bit `arg1` of the 4-bit `xDC8_word.flags.xF`. The C shift is `int << u8`;
/// shifts of 32+ are UB there, and `arg1` is a small constant at every call site, so it is
/// limited to 0..31 here (the oracle covers 0..31).
pub fn it_8026b774(ip: &Item, arg1: u8) -> bool {
    melee_core::ct!("it_8026b774");
    melee_core::referee_native!(it_8026B774, [R(ip as *const _ as *mut u8, "Item"), I(arg1)], i, it_8026b774(ip, arg1)); // referee: entry hook (gen_entry_hooks.py)
    (ip.xDC8_word.flags.xF() as i32 & (1i32.wrapping_shl(arg1 as u32))) != 0
}

/// `it_8026B7BC`: `xDC8_word.flags.x14`.
pub fn it_8026b7bc(ip: &Item) -> i32 {
    melee_core::ct!("it_8026b7bc");
    melee_core::referee_native!(it_8026B7BC, [R(ip as *const _ as *mut u8, "Item")], i, it_8026b7bc(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDC8_word.flags.x14() as i32
}

/// `it_8026B7CC`.
pub fn it_8026b7cc(ip: &Item) -> i32 {
    melee_core::ct!("it_8026b7cc");
    melee_core::referee_native!(it_8026B7CC, [R(ip as *const _ as *mut u8, "Item")], i, it_8026b7cc(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.x1C
}

/// `it_8026B7E8`: `xDC8_word.flags.x1`.
pub fn it_8026b7e8(ip: &Item) -> i32 {
    melee_core::ct!("it_8026b7e8");
    melee_core::referee_native!(it_8026B7E8, [R(ip as *const _ as *mut u8, "Item")], i, it_8026b7e8(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDC8_word.flags.x1() as i32
}

/// `it_8026B894`: clear every reference to `ref_gobj`; true when it was the owner.
pub fn it_8026b894(ip: &mut Item, ref_gobj: *mut HSD_GObj) -> bool {
    melee_core::ct!("it_8026b894");
    melee_core::referee_native!(it_8026B894, [R(ip as *const _ as *mut u8, "Item"), R(ref_gobj, "HSD_GObj")], i, it_8026b894(ip, ref_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let mut result = false;
    if ip.owner == ref_gobj {
        ip.owner = null_mut_itlib();
        result = true;
    }
    if ip.xC64_reflectGObj == ref_gobj {
        ip.xC64_reflectGObj = null_mut_itlib();
    }
    if ip.xC90_absorbGObj == ref_gobj {
        ip.xC90_absorbGObj = null_mut_itlib();
    }
    if ip.xCEC_fighterGObj == ref_gobj {
        ip.xCEC_fighterGObj = null_mut_itlib();
        ip.xCB0_source_ply = 6;
    }
    if ip.xCF4_fighterGObjUnk == ref_gobj {
        ip.xCF4_fighterGObjUnk = null_mut_itlib();
    }
    if ip.toucher == ref_gobj {
        ip.toucher = null_mut_itlib();
    }
    result
}

/// `it_8026B924`: remaining ammo of the shooting items, else -1.
pub fn it_8026b924(ip: &Item) -> i32 {
    melee_core::ct!("it_8026b924");
    melee_core::referee_native!(it_8026B924, [R(ip as *const _ as *mut u8, "Item")], i, it_8026b924(ip)); // referee: entry hook (gen_entry_hooks.py)
    match ip.kind {
        It_Kind_S_Scope | It_Kind_StarRod | It_Kind_L_Gun | It_Kind_F_Flower => ip.xD4C,
        _ => -1,
    }
}

/// `it_8026B960`: a bomb's timer, else -1.0.
pub fn it_8026b960(ip: &Item) -> f32 {
    melee_core::ct!("it_8026b960");
    melee_core::referee_native!(it_8026B960, [R(ip as *const _ as *mut u8, "Item")], f, it_8026b960(ip)); // referee: entry hook (gen_entry_hooks.py)
    let mut unk_timer = -1.0f32;
    match ip.kind {
        It_Kind_BombHei => {
            if ip.msid != 0xB {
                unk_timer = unsafe { ip.xDD4_itemVar.bombhei.xDEC };
            }
        }
        It_Kind_Link_Bomb => {
            if ip.msid != 5 {
                unk_timer = ip.xD44_lifeTimer;
            }
        }
        _ => {}
    }
    unk_timer
}

/// `it_8026BB88`: the ECB centre. `offset_xz` is a literal 0.0 that the C still adds.
pub fn it_8026bb88(ip: &Item, pos: &mut GcVec) {
    melee_core::ct!("it_8026bb88");
    let ecb = &ip.x378_itemColl.ecb;
    let offset_xz = 0.0f32;
    let offset_y = 0.5f32 * (ecb.top.y + ecb.bottom.y);
    pos.x = ip.pos.x + offset_xz;
    pos.y = ip.pos.y + offset_y;
    pos.z = ip.pos.z + offset_xz;
}

/// `it_8026BBCC`: the same from `last_pos` and `xE4_ecb`.
pub fn it_8026bbcc(ip: &Item, pos: &mut GcVec) {
    melee_core::ct!("it_8026bbcc");
    let cd = &ip.x378_itemColl;
    let ecb = &cd.xE4_ecb;
    let offset_xz = 0.0f32;
    let offset_y = 0.5f32 * (ecb.top.y + ecb.bottom.y);
    pos.x = cd.last_pos.x + offset_xz;
    pos.y = cd.last_pos.y + offset_y;
    pos.z = cd.last_pos.z + offset_xz;
}

/// `it_8026BC68`: `xDD0_flag.b0`.
pub fn it_8026bc68(ip: &Item) -> bool {
    melee_core::ct!("it_8026bc68");
    melee_core::referee_native!(it_8026BC68, [R(ip as *const _ as *mut u8, "Item")], i, it_8026bc68(ip)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { ip.xDD0_flag.x0.b0() != 0 }
}

/// `it_8026BCF4`: `xDCD_flag.b2 = 0`.
pub fn it_8026bcf4(ip: &mut Item) {
    melee_core::ct!("it_8026bcf4");
    melee_core::referee_native!(it_8026BCF4, [R(ip as *const _ as *mut u8, "Item")], v, it_8026bcf4(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDCD_flag.x0.set_b2(0);
}

/// `it_8026BD0C`: `xDCD_flag.b2 = 1`.
pub fn it_8026bd0c(ip: &mut Item) {
    melee_core::ct!("it_8026bd0c");
    melee_core::referee_native!(it_8026BD0C, [R(ip as *const _ as *mut u8, "Item")], v, it_8026bd0c(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDCD_flag.x0.set_b2(1);
}

/// `it_8026BD24`: `xDD0_flag.b3 = 1`.
pub fn it_8026bd24(ip: &mut Item) {
    melee_core::ct!("it_8026bd24");
    melee_core::referee_native!(it_8026BD24, [R(ip as *const _ as *mut u8, "Item")], v, it_8026bd24(ip)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { ip.xDD0_flag.x0.set_b3(1) }
}

/// `it_8026BD3C`: `xDCC_flag.b3 = 1`.
pub fn it_8026bd3c(ip: &mut Item) {
    melee_core::ct!("it_8026bd3c");
    melee_core::referee_native!(it_8026BD3C, [R(ip as *const _ as *mut u8, "Item")], v, it_8026bd3c(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDCC_flag.set_b3(1);
}

/// `it_8026BD54`: `xDCC_flag.b3 = 0`.
pub fn it_8026bd54(ip: &mut Item) {
    melee_core::ct!("it_8026bd54");
    melee_core::referee_native!(it_8026BD54, [R(ip as *const _ as *mut u8, "Item")], v, it_8026bd54(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDCC_flag.set_b3(0);
}

/// `it_8026BD6C`: `xDCD_flag.b3 = 1`.
pub fn it_8026bd6c(ip: &mut Item) {
    melee_core::ct!("it_8026bd6c");
    melee_core::referee_native!(it_8026BD6C, [R(ip as *const _ as *mut u8, "Item")], v, it_8026bd6c(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDCD_flag.x0.set_b3(1);
}

/// `it_8026BD84`: `xDCD_flag.b4 = 1`.
pub fn it_8026bd84(ip: &mut Item) {
    melee_core::ct!("it_8026bd84");
    melee_core::referee_native!(it_8026BD84, [R(ip as *const _ as *mut u8, "Item")], v, it_8026bd84(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDCD_flag.x0.set_b4(1);
}

/// `it_8026BD9C`: `xDC8_word.flags.x1A = 1`.
pub fn it_8026bd9c(ip: &mut Item) {
    melee_core::ct!("it_8026bd9c");
    melee_core::referee_native!(it_8026BD9C, [R(ip as *const _ as *mut u8, "Item")], v, it_8026bd9c(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDC8_word.flags.set_x1A(1);
}

/// `it_8026BDCC` (five inlined setters).
pub fn it_8026bdcc(ip: &mut Item) {
    melee_core::ct!("it_8026bdcc");
    melee_core::referee_native!(it_8026BDCC, [R(ip as *const _ as *mut u8, "Item")], v, it_8026bdcc(ip)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { ip.xDD0_flag.x0.set_b3(0) };
    ip.xDCC_flag.set_b3(1);
    ip.xDCD_flag.x0.set_b3(0);
    ip.xDCD_flag.x0.set_b4(0);
    ip.xDC8_word.flags.set_x1A(1);
}

/// `it_8026BE28` (the inverse of `it_8026BDCC`).
pub fn it_8026be28(ip: &mut Item) {
    melee_core::ct!("it_8026be28");
    melee_core::referee_native!(it_8026BE28, [R(ip as *const _ as *mut u8, "Item")], v, it_8026be28(ip)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { ip.xDD0_flag.x0.set_b3(1) };
    ip.xDCC_flag.set_b3(0);
    ip.xDCD_flag.x0.set_b3(1);
    ip.xDCD_flag.x0.set_b4(1);
    ip.xDC8_word.flags.set_x1A(0);
}

/// `it_8026C1E8`: not grabbing, and not held by an owner.
pub fn it_8026c1e8(ip: &Item) -> bool {
    melee_core::ct!("it_8026c1e8");
    melee_core::referee_native!(it_8026C1E8, [R(ip as *const _ as *mut u8, "Item")], i, it_8026c1e8(ip)); // referee: entry hook (gen_entry_hooks.py)
    !(!ip.grab_victim.is_null() || (ip.xDC8_word.flags.x13() != 0 && !ip.owner.is_null()))
}

/// `it_8026C334`: position offset by the ECB bottom.
pub fn it_8026c334(ip: &Item, pos: &mut GcVec) {
    melee_core::ct!("it_8026c334");
    let offset_xz = 0.0f32;
    let offset_y = ip.x378_itemColl.ecb.bottom.y;
    pos.x = ip.pos.x + offset_xz;
    pos.y = ip.pos.y + offset_y;
    pos.z = ip.pos.z + offset_xz;
}

// ---- folded from itlib3.rs (consolidation steps 21/22) ----
// ---- it_26B1.c -------------------------------------------------------------------------

/// `it_8026B3C0`: the number of items of `kind` in the item list.
/// # Safety
/// As [`it_80272828`].
pub unsafe fn it_8026b3c0(head: *mut HSD_GObj, kind: ItemKind) -> i32 {
    melee_core::ct!("it_8026b3c0");
    melee_core::referee_native!(it_8026B3C0, [R(head, "HSD_GObj"), I(kind)], i, it_8026b3c0(head, kind)); // referee: entry hook (gen_entry_hooks.py)
    let mut i = 0;
    let mut cur = head;
    while !cur.is_null() {
        if (*((*cur).user_data as *mut Item)).kind == kind {
            i += 1;
        }
        cur = (*cur).next;
    }
    i
}

/// `it_8026C3FC`: `it_8026B724` on every item.
/// # Safety
/// As [`it_80272828`].
pub unsafe fn it_8026c3fc(head: *mut HSD_GObj) {
    melee_core::ct!("it_8026c3fc");
    melee_core::referee_native!(it_8026C3FC, [R(head, "HSD_GObj")], v, it_8026c3fc(head)); // referee: entry hook (gen_entry_hooks.py)
    let mut cur = head;
    while !cur.is_null() {
        it_8026b724(&mut *((*cur).user_data as *mut Item));
        cur = (*cur).next;
    }
}

/// `it_8026C42C`: the `it_8026B73C` flag update on every item (the C inlines the same body).
/// # Safety
/// As [`it_80272828`].
pub unsafe fn it_8026c42c(head: *mut HSD_GObj) {
    melee_core::ct!("it_8026c42c");
    melee_core::referee_native!(it_8026C42C, [R(head, "HSD_GObj")], v, it_8026c42c(head)); // referee: entry hook (gen_entry_hooks.py)
    let mut cur = head;
    while !cur.is_null() {
        it_8026b73c(&mut *((*cur).user_data as *mut Item));
        cur = (*cur).next;
    }
}
