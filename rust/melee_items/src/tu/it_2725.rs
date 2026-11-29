//! Port of src/melee/it/it_2725.c: the item bone and hitbox helpers (hitbox enable/disable, the bone walk
//! `get_bone_by_id`, the scale/rotation/spin of a model), the throw/landing/hold transitions, the lifetime and
//! flag setters, and the sound/bounce callbacks. Every function of the C file is here (also those `itlib`/`itlib3` port with other
//! signatures). Callees of other TUs go through `ext` (unset hooks panic "TODO"). Checked against the C by the state
//! oracle `tests/tu_it_2725.rs` (gen/mtu).
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_mut, unused_assignments, unused_variables, clippy::missing_safety_doc)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use crate::itlib::it_8026b724;
#[allow(unused_imports)]
use crate::itlib::it_8026b73c;
#[allow(unused_imports)]
use crate::itlib::it_8026bb88;
#[allow(unused_imports)]
use crate::itlib::it_8026bbcc;
#[allow(unused_imports)]
use crate::itlib::it_802714c0;
#[allow(unused_imports)]
use crate::itlib::it_8027346c as it_8027346c_itlib3;
#[allow(unused_imports)]
use crate::itlib::it_80273484 as it_80273484_itlib3;
#[allow(unused_imports)]
use crate::itlib::it_8027349c as it_8027349c_itlib3;
#[allow(unused_imports)]
use crate::itlib::it_802734b4 as it_802734b4_itlib3;
#[allow(unused_imports)]
use crate::itlib::it_80275228 as it_80275228_itlib3;
#[allow(unused_imports)]
use crate::itlib::it_80275240 as it_80275240_itlib3;
#[allow(unused_imports)]
use crate::itlib::COLLIDE_FLOOR_MASK;
#[allow(unused_imports)]
use crate::layout::it_2728_DatAttrs;
#[allow(unused_imports)]
use crate::layout::it_804D6D40_t;
#[allow(unused_imports)]
use crate::layout::itPokemonSpawn_DatAttrs;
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
use crate::helpers::pika_scale;
#[allow(unused_imports)]
use crate::itkinds11::it_80272cc0 as it_80272cc0_itkinds14;
#[allow(unused_imports)]
use crate::itkinds13::swap_velocity;
#[allow(unused_imports)]
use crate::itkinds5::it_802ac5d8;
#[allow(unused_imports)]
use crate::itkinds5::it_802b3368;
#[allow(unused_imports)]
use crate::itkinds8::get_min_life;
#[allow(unused_imports)]
use crate::itkinds9::my_sqrtf_accurate;
#[allow(unused_imports)]
use crate::itlib::it_8026b3a8;
#[allow(unused_imports)]
use crate::itlib::it_80275444;
#[allow(unused_imports)]
use crate::itlib::it_80275594;
#[allow(unused_imports)]
use crate::itlib3::it_80272828 as it_80272828_itkinds14;
#[allow(unused_imports)]
use crate::itlib3::it_80272860 as it_80272860_itkinds14;
#[allow(unused_imports)]
use crate::layout::CommandInfo;
#[allow(unused_imports)]
use crate::layout::HSD_Joint;
#[allow(unused_imports)]
use crate::layout::ItemStateTable;
#[allow(unused_imports)]
use crate::layout::it_8026C47C_arg0_t;
#[allow(unused_imports)]
use crate::layout::itBombHeiAttributes;
#[allow(unused_imports)]
use crate::layout::itClimbersStringAttributes;
#[allow(unused_imports)]
use crate::layout::itLikelikeAttributes;
#[allow(unused_imports)]
use crate::layout::itNessPKFirepillarAttributes;
#[allow(unused_imports)]
use crate::layout::itSamusBombAttributes;
#[allow(unused_imports)]
use crate::layout::itSScopeAttributes;
#[allow(unused_imports)]
use crate::layout::ItemKind;
#[allow(unused_imports)]
use crate::layout::It_Kind_Capsule;
#[allow(unused_imports)]
use crate::layout::It_Kind_RabbitC;
#[allow(unused_imports)]
use melee_core::fp::fmsubs;
#[allow(unused_imports)]
use melee_core::vec::Vec3 as RVec;
#[allow(unused_imports)]
use melee_runtime::lbvector;
#[allow(unused_imports)]
use crate::itkinds10::it_80277040;
#[allow(unused_imports)]
use crate::itkinds11::it_80272cc0 as it_80272cc0_itkinds12;
#[allow(unused_imports)]
use crate::layout::Article;
#[allow(unused_imports)]
use crate::layout::Fighter;
#[allow(unused_imports)]
use crate::layout::HSD_GObjEvent;
#[allow(unused_imports)]
use crate::layout::HSD_GObjInteraction;
#[allow(unused_imports)]
use crate::layout::HSD_ObjAllocUnk;
#[allow(unused_imports)]
use crate::layout::HitCapsule;
#[allow(unused_imports)]
use crate::layout::itLGun_ItemVars;
#[allow(unused_imports)]
use crate::layout::It_Kind_L_Gun;
#[allow(unused_imports)]
use melee_runtime::gekko::sqrtf;
#[allow(unused_imports)]
use crate::itkinds12::{item as item_itkinds12};
#[allow(unused_imports)]
use crate::helpers::it_coll_chk_ecb_overlap;
#[allow(unused_imports)]
use crate::itlib::it_is_heavy;
#[allow(unused_imports)]
use crate::layout::HSD_JObj;
#[allow(unused_imports)]
use crate::layout::Item_FtTrack;
#[allow(unused_imports)]
use crate::layout::Quaternion;
#[allow(unused_imports)]
use crate::layout::GA_Ground;
#[allow(unused_imports)]
use melee_runtime::gekko::sqrtf_accurate;
#[allow(unused_imports)]
use melee_runtime::random::HsdRand;
#[allow(unused_imports)]
use crate::itkinds11::{child, item, jobj_of as jobj_of_itkinds11};
#[allow(unused_imports)]
use crate::layout::itSamusMissileAttributes;
#[allow(unused_imports)]
use crate::layout::HSD_GObj;
#[allow(unused_imports)]
use crate::layout::ftCommonData;
#[allow(unused_imports)]
use crate::layout::itECB;
#[allow(unused_imports)]
use crate::layout::itSeakChain_Attrs;
#[allow(unused_imports)]
use crate::layout::Collide_CeilingHug;
#[allow(unused_imports)]
use crate::layout::Collide_CeilingPush;
#[allow(unused_imports)]
use crate::layout::GroundOrAir;
#[allow(unused_imports)]
use crate::layout::Item;
#[allow(unused_imports)]
use crate::layout::ItemCommonData;
#[allow(unused_imports)]
use crate::layout::ItemLink;
#[allow(unused_imports)]
use crate::layout::Vec as GcVec;
#[allow(unused_imports)]
use crate::layout::GA_Air;
use core::ffi::c_void;
use core::ptr::null_mut;
use melee_core::fp::fmadds;
use melee_types::*;



/// One argument of a variadic effect spawn (`efSync_Spawn` / `efAsync_Spawn` are C varargs; the port keeps the
/// C type of each extra argument so the eventual implementation can read it back).
#[derive(Clone, Copy)]
pub enum EfArg {
    Int(i32),
    Ptr(*mut c_void),
    F32P(*const f32),
    Vec3P(*const Vec3),
}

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
    fn HSD_GObjObject_80390B0C(a0: *mut HSD_GObj);
    fn HSD_JObjAddAnimAll(a0: *mut HSD_JObj, a1: *mut HSD_AnimJoint, a2: *mut HSD_MatAnimJoint, a3: *mut HSD_ShapeAnimJoint);
    fn HSD_JObjAnimAll(a0: *mut HSD_JObj);
    fn HSD_JObjClearFlagsAll(a0: *mut HSD_JObj, a1: u32) => unsafe { crate::tu::jobj::HSD_JObjClearFlagsAll(a0, a1) };
    fn HSD_JObjRemoveAnimAll(a0: *mut HSD_JObj);
    fn HSD_JObjReqAnimAll(a0: *mut HSD_JObj, a1: f32);
    fn HSD_JObjSetFlagsAll(a0: *mut HSD_JObj, a1: u32) => unsafe { crate::tu::jobj::HSD_JObjSetFlagsAll(a0, a1) };
    fn HSD_JObjSetMtxDirty(a0: *mut HSD_JObj) => unsafe { crate::tu::item::HSD_JObjSetMtxDirty(a0) };
    fn HSD_JObjSetMtxDirtySub(a0: *mut HSD_JObj) => unsafe { crate::tu::jobj::HSD_JObjSetMtxDirtySub(a0) };
    fn HSD_Randi(a0: i32) -> i32 => unsafe { melee_runtime::tu::random::global::HSD_Randi(a0) };
    fn Item_802680CC(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_802680CC(a0) };
    fn Item_8026849C(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_8026849C(a0) };
    fn Item_802697D4(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_802697D4(a0) };
    fn Item_80269978(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_80269978(a0) };
    fn Item_8026A848(a0: *mut HSD_GObj, a1: *mut HSD_GObj) => unsafe { crate::tu::item::Item_8026A848(a0, a1) };
    fn Item_8026AE84(a0: *mut Item, a1: i32, a2: u8, a3: u8) => unsafe { crate::tu::item::Item_8026AE84(a0, a1, a2, a3) };
    fn Item_8026AFA0(a0: *mut Item, a1: i32, a2: u8, a3: u8) => unsafe { crate::tu::item::Item_8026AFA0(a0, a1, a2, a3) };
    fn Item_8026B074(a0: *mut Item) => unsafe { crate::tu::item::Item_8026B074(a0) };
    fn db_80225DD8(a0: *mut HSD_GObj, a1: *mut HSD_GObj) => unsafe { crate::tu::dbitem::db_80225DD8(a0, a1) };
    fn db_ShowEnemyStompRange() -> u32 => unsafe { crate::tu::dbitem::db_ShowEnemyStompRange() };
    fn efSync_Spawn(a0: i32, a1: *mut HSD_GObj, a2: &[EfArg]) -> *mut c_void;
    fn ftLib_GetPartJObj(a0: *mut HSD_GObj, a1: u32) -> *mut HSD_JObj => unsafe { crate::tu::ftlib::ftLib_GetPartJObj(a0, a1) };
    fn ftLib_IsFighter(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::ftlib::ftLib_IsFighter(a0) as _ };
    fn ftLib_GetScale(a0: *mut HSD_GObj) -> f32 => unsafe { crate::tu::ftlib::ftLib_GetScale(a0) };
    fn ftLib_GetPlayerIndex(a0: *mut HSD_GObj) -> u8 => unsafe { crate::tu::ftlib::ftLib_GetPlayerIndex(a0) };
    fn ftLib_StartItemRumble(a0: *mut HSD_GObj, a1: i32, a2: i32);
    fn ftLib_StartItemRumbleAll(a0: i32, a1: i32);
    fn ftLib_StopItemRumble(a0: *mut HSD_GObj);
    fn ftLib_GetTeam(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::ftlib::ftLib_GetTeam(a0) };
    fn itIsHeavy(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::it_26B1::itIsHeavy(a0) as _ };
    fn it_8026B390(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b390(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B3A8(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b3a8(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B6C8(a0: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_8026b6c8(&*((*a0).user_data as *mut Item)) as _ };
    fn it_8026BB88(a0: *mut HSD_GObj, a1: *mut Vec) => unsafe { crate::tu::it_26B1::it_8026BB88(a0, a1 as _) };
    fn it_8026BBCC(a0: *mut HSD_GObj, a1: *mut Vec) => unsafe { crate::tu::it_26B1::it_8026BBCC(a0, a1 as _) };
    fn it_8026BDB4(a0: *mut HSD_GObj) => unsafe { crate::tu::it_26B1::it_8026BDB4(a0) };
    fn it_8027129C(a0: *mut HSD_GObj, a1: i32) => unsafe { crate::tu::itcoll::it_8027129C(a0, a1) };
    fn it_80275534(a0: *mut HSD_GObj, a1: f32) => unsafe { crate::itlib::it_80275534(&mut *((*a0).user_data as *mut Item), a1) };
    fn it_802756D0(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_802756d0(&mut *((*a0).user_data as *mut Item)) };
    fn it_802756E0(a0: *mut HSD_GObj) => unsafe { crate::itlib3::it_802756e0(&mut *((*a0).user_data as *mut Item)) };
    fn it_802758D4(a0: *mut HSD_GObj) -> f32 => unsafe { crate::itlib::it_802758d4(&*((*a0).user_data as *mut Item)) };
    fn it_80275BC8(a0: *mut HSD_GObj, a1: *mut HSD_GObj) => unsafe { crate::tu::itmaplib::it_80275BC8(a0, a1) };
    fn it_802762BC(a0: *mut Item) => unsafe { crate::item::it_802762bc(&mut *a0) };
    fn it_802787B4(a0: *mut HSD_GObj, a1: i32) => unsafe { crate::tu::iteffect::it_802787B4(a0, a1) };
    fn it_80279BBC(a0: *mut Item) => unsafe { crate::tu::itanimlist::it_80279BBC(a0) };
    fn it_8027B070(a0: *mut HSD_GObj, a1: *mut HSD_GObj) => unsafe { crate::itkinds12::it_8027b070(&mut *((*a0).user_data as *mut Item), a1) };
    fn it_8027B378(a0: *mut HSD_GObj, a1: *mut HSD_GObj, a2: f32) => unsafe { crate::tu::it_279C::it_8027B378(a0, a1, a2) };
    fn it_8027B4A4(a0: *mut HSD_GObj, a1: *mut HSD_GObj) => unsafe { crate::tu::it_279C::it_8027B4A4(a0, a1) };
    fn lbAudioAx_80023870(a0: i32, a1: i32, a2: i32, a3: i32) -> i32 => unsafe { melee_runtime::tu::lbaudio_ax::lbAudioAx_80023870(a0, a1, a2, a3) };
    fn lbAudioAx_80024DC4(a0: i32) => unsafe { melee_runtime::tu::lbaudio_ax::lbAudioAx_80024DC4(a0) };
    fn lbColl_80008428(a0: *mut HitCapsule) => unsafe { melee_runtime::tu::lbcollision::lbColl_80008428(a0) };
    fn lbColl_80008434(a0: *mut HitCapsule) => unsafe { melee_runtime::tu::lbcollision::lbColl_80008434(a0) };
    fn lbVector_Add(a0: *mut Vec, a1: *mut Vec) -> *mut Vec => unsafe { melee_runtime::tu::lbvector::lbVector_Add(a0, a1) };
    fn lbVector_Mirror(a0: *mut Vec, a1: *mut Vec) => unsafe { melee_runtime::tu::lbvector::lbVector_Mirror(a0, a1) };
    fn lb_8000B09C(a0: *mut HSD_JObj) -> i32 => unsafe { melee_runtime::tu::lb_00B0::lb_8000B09C(a0) as _ };
    fn lb_8000B1CC(a0: *mut HSD_JObj, a1: *mut Vec, a2: *mut Vec) => unsafe { melee_runtime::tu::lb_00B0::lb_8000B1CC(a0, a1, a2) };
    fn lb_8000B804(a0: *mut HSD_JObj, a1: *mut HSD_Joint) => unsafe { melee_runtime::tu::lb_00B0::lb_8000B804(a0, a1) };
    fn lb_8000BA0C(a0: *mut HSD_JObj, a1: f32) => unsafe { melee_runtime::tu::lb_00B0::lb_8000BA0C(a0, a1) };
    fn lb_8000C1C0(a0: *mut HSD_JObj, a1: *mut HSD_JObj) => unsafe { melee_runtime::tu::lb_00B0::lb_8000C1C0(a0, a1) };
    fn lb_8000C2F8(a0: *mut HSD_JObj, a1: *mut HSD_JObj) => unsafe { melee_runtime::tu::lb_00B0::lb_8000C2F8(a0, a1) };
    fn lb_8000C390(a0: *mut HSD_JObj) => unsafe { melee_runtime::tu::lb_00B0::lb_8000C390(a0) };
    fn mpCollSetFacingDir(a0: *mut CollData, a1: i32) => unsafe { melee_world::tu::mpcoll::mpCollSetFacingDir(a0, a1) };
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
        #[inline(never)]
        pub unsafe extern "C" fn HSD_JObjSetMtxDirty(a0: *mut HSD_JObj) { core::hint::black_box(0xDF9316F7u32); /* fn identity */ super::HSD_JObjSetMtxDirty(a0) }
        #[inline(never)]
        pub unsafe extern "C" fn HSD_JObjSetMtxDirtySub(a0: *mut HSD_JObj) { core::hint::black_box(0x74B4667Bu32); /* fn identity */ super::HSD_JObjSetMtxDirtySub(a0) }
    }
    // Data defined in other TUs (the tests set them).
    pub use melee_runtime::tu::gobj_native::HSD_GObjPLinkHead;
    pub use crate::tu::it_3F14::it_804D6D08;
    pub use crate::tu::it_3F14::it_804D6D0C;
    pub use crate::tu::it_3F14::it_804D6D28;
    pub static mut result: i32 = unsafe { core::mem::zeroed() };
}
// END GENERATED EXT

// ---- header inlines of sysdolphin/baselib/jobj.h used by this TU (HSD_ASSERT = assert!) ----

#[inline(always)]
unsafe fn HSD_JObjMtxIsDirty(jobj: *mut HSD_JObj) -> bool {
    assert!(!jobj.is_null(), "HSD_ASSERT(564, jobj)");
    let mut result = false;
    if (*jobj).flags & JOBJ_USER_DEF_MTX as u32 == 0 && (*jobj).flags & JOBJ_MTX_DIRTY as u32 != 0 {
        result = true;
    }
    result
}

/// `HSD_JObjSetMtxDirty` as the macro of jobj.h (the parenthesised call is the `ext` function).
#[inline(always)]
unsafe fn HSD_JObjSetMtxDirty_macro(jobj: *mut HSD_JObj) {
    if !jobj.is_null() && !HSD_JObjMtxIsDirty(jobj) {
        ext::HSD_JObjSetMtxDirtySub(jobj);
    }
}

#[inline(always)]
unsafe fn HSD_JObjGetChild(jobj: *mut HSD_JObj) -> *mut HSD_JObj {
    if jobj.is_null() { null_mut() } else { (*jobj).child }
}

#[inline(always)]
unsafe fn HSD_JObjSetScale(jobj: *mut HSD_JObj, scale: *mut Vec3) {
    assert!(!jobj.is_null(), "HSD_ASSERT(760, jobj)");
    assert!(!scale.is_null(), "HSD_ASSERT(761, scale)");
    (*jobj).scale = *scale;
    if (*jobj).flags & JOBJ_MTX_INDEP_SRT as u32 == 0 {
        HSD_JObjSetMtxDirty_macro(jobj);
    }
}

#[inline(always)]
unsafe fn HSD_JObjSetTranslate(jobj: *mut HSD_JObj, translate: *mut Vec3) {
    assert!(!jobj.is_null(), "HSD_ASSERT(916, jobj)");
    assert!(!translate.is_null(), "HSD_ASSERT(917, translate)");
    (*jobj).translate = *translate;
    if (*jobj).flags & JOBJ_MTX_INDEP_SRT as u32 == 0 {
        HSD_JObjSetMtxDirty_macro(jobj);
    }
}

#[inline(always)]
unsafe fn HSD_JObjGetTranslation(jobj: *mut HSD_JObj, translate: *mut Vec3) {
    assert!(!jobj.is_null(), "HSD_ASSERT(979, jobj)");
    assert!(!translate.is_null(), "HSD_ASSERT(980, translate)");
    *translate = (*jobj).translate;
}

#[inline(always)]
unsafe fn HSD_JObjSetRotationX(jobj: *mut HSD_JObj, v: f32) {
    assert!(!jobj.is_null(), "HSD_ASSERT(649, jobj)");
    assert!((*jobj).flags & JOBJ_USE_QUATERNION as u32 == 0, "HSD_ASSERT(650, !(jobj->flags & JOBJ_USE_QUATERNION))");
    (*jobj).rotate.x = v;
    if (*jobj).flags & JOBJ_MTX_INDEP_SRT as u32 == 0 {
        HSD_JObjSetMtxDirty_macro(jobj);
    }
}

#[inline(always)]
unsafe fn HSD_JObjSetRotationY(jobj: *mut HSD_JObj, v: f32) {
    assert!(!jobj.is_null(), "HSD_ASSERT(665, jobj)");
    assert!((*jobj).flags & JOBJ_USE_QUATERNION as u32 == 0, "HSD_ASSERT(666, !(jobj->flags & JOBJ_USE_QUATERNION))");
    (*jobj).rotate.y = v;
    if (*jobj).flags & JOBJ_MTX_INDEP_SRT as u32 == 0 {
        HSD_JObjSetMtxDirty_macro(jobj);
    }
}

#[inline(always)]
unsafe fn HSD_JObjSetRotationZ(jobj: *mut HSD_JObj, v: f32) {
    assert!(!jobj.is_null(), "HSD_ASSERT(681, jobj)");
    assert!((*jobj).flags & JOBJ_USE_QUATERNION as u32 == 0, "HSD_ASSERT(682, !(jobj->flags & JOBJ_USE_QUATERNION))");
    (*jobj).rotate.z = v;
    if (*jobj).flags & JOBJ_MTX_INDEP_SRT as u32 == 0 {
        HSD_JObjSetMtxDirty_macro(jobj);
    }
}

#[inline(always)]
unsafe fn HSD_JObjGetRotationX(jobj: *mut HSD_JObj) -> f32 {
    assert!(!jobj.is_null(), "HSD_ASSERT(715, jobj)");
    (*jobj).rotate.x
}

#[inline(always)]
unsafe fn HSD_JObjGetRotationY(jobj: *mut HSD_JObj) -> f32 {
    assert!(!jobj.is_null(), "HSD_ASSERT(730, jobj)");
    (*jobj).rotate.y
}

#[inline(always)]
unsafe fn HSD_JObjGetRotationZ(jobj: *mut HSD_JObj) -> f32 {
    assert!(!jobj.is_null(), "HSD_ASSERT(745, jobj)");
    (*jobj).rotate.z
}

#[inline(always)]
unsafe fn HSD_JObjAddRotationX(jobj: *mut HSD_JObj, v: f32) {
    assert!(!jobj.is_null(), "HSD_ASSERT(1029, jobj)");
    (*jobj).rotate.x += v;
    if (*jobj).flags & JOBJ_MTX_INDEP_SRT as u32 == 0 {
        HSD_JObjSetMtxDirty_macro(jobj);
    }
}

#[inline(always)]
unsafe fn HSD_JObjAddRotationY(jobj: *mut HSD_JObj, v: f32) {
    assert!(!jobj.is_null(), "HSD_ASSERT(1041, jobj)");
    (*jobj).rotate.y += v;
    if (*jobj).flags & JOBJ_MTX_INDEP_SRT as u32 == 0 {
        HSD_JObjSetMtxDirty_macro(jobj);
    }
}

#[inline(always)]
unsafe fn HSD_JObjAddRotationZ(jobj: *mut HSD_JObj, v: f32) {
    assert!(!jobj.is_null(), "HSD_ASSERT(1053, jobj)");
    (*jobj).rotate.z += v;
    if (*jobj).flags & JOBJ_MTX_INDEP_SRT as u32 == 0 {
        HSD_JObjSetMtxDirty_macro(jobj);
    }
}

#[inline(always)]
unsafe fn HSD_JObjAddScaleX(jobj: *mut HSD_JObj, v: f32) {
    assert!(!jobj.is_null(), "HSD_ASSERT(1065, jobj)");
    (*jobj).scale.x += v;
    if (*jobj).flags & JOBJ_MTX_INDEP_SRT as u32 == 0 {
        HSD_JObjSetMtxDirty_macro(jobj);
    }
}

#[inline(always)]
unsafe fn HSD_JObjAddScaleY(jobj: *mut HSD_JObj, v: f32) {
    assert!(!jobj.is_null(), "HSD_ASSERT(1077, jobj)");
    (*jobj).scale.y += v;
    if (*jobj).flags & JOBJ_MTX_INDEP_SRT as u32 == 0 {
        HSD_JObjSetMtxDirty_macro(jobj);
    }
}

#[inline(always)]
unsafe fn HSD_JObjAddScaleZ(jobj: *mut HSD_JObj, v: f32) {
    assert!(!jobj.is_null(), "HSD_ASSERT(1089, jobj)");
    (*jobj).scale.z += v;
    if (*jobj).flags & JOBJ_MTX_INDEP_SRT as u32 == 0 {
        HSD_JObjSetMtxDirty_macro(jobj);
    }
}

const M_PI_2: f64 = 1.5707963267948966;

#[inline(always)]
unsafe fn item_of(gobj: *mut HSD_GObj) -> *mut Item {
    (*gobj).user_data as *mut Item
}

#[inline(always)]
unsafe fn jobj_of(gobj: *mut HSD_GObj) -> *mut HSD_JObj {
    (*gobj).hsd_obj as *mut HSD_JObj
}

/// `it_8027129C_by_4` (static inline): the four hitbox updates of an item.
unsafe fn it_8027129C_by_4(item_gobj: *mut HSD_GObj) {
    for cnt in 0..4 {
        ext::it_8027129C(item_gobj, cnt);
    }
}

/// `it_80272560`: clears hitbox `idx`'s hit and the item's flag 2 of `xDAA`, then re-runs the four updates.
#[inline(never)]
pub unsafe extern "C" fn it_80272560(item_gobj: *mut HSD_GObj, idx: i32) {
    core::hint::black_box(0x5939022Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272560");
    melee_core::referee_native!(it_80272560, [R(item_gobj, "HSD_GObj"), I(idx)], v, it_80272560(item_gobj, idx)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    ext::lbColl_80008428(&raw mut (*item).x5D4_hitboxes[idx as usize].hit);
    (*item).xDAA.xDAA_flag.x0.set_b2(0);
    it_8027129C_by_4(item_gobj);
}

/// `it_802725D4`: disables all four hitboxes and clears the item's hitbox-active flags.
#[inline(never)]
pub unsafe extern "C" fn it_802725D4(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x4203CCC3u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802725D4");
    melee_core::referee_native!(it_802725D4, [R(item_gobj, "HSD_GObj")], v, it_802725D4(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    for i in 0..4 {
        ext::lbColl_80008428(&raw mut (*item).x5D4_hitboxes[i].hit);
    }
    for i in 0..4 {
        ext::it_8027129C(item_gobj, i as i32);
    }
    (*item).xDC8_word.flags.set_x16(0);
    (*item).xDAA.xDAA_flag.x0.set_b2(0);
}

/// `it_80272674`: advances hitbox `idx`'s position history (the enabled/unk2/unk3 states).
#[inline(never)]
pub unsafe extern "C" fn it_80272674(item_gobj: *mut HSD_GObj, idx: i32) {
    core::hint::black_box(0xB1BEE365u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272674");
    melee_core::referee_native!(it_80272674, [R(item_gobj, "HSD_GObj"), I(idx)], v, it_80272674(item_gobj, idx)); // referee: entry hook (gen_entry_hooks.py)
    let mut item = item_of(item_gobj);
    ext::lbColl_80008434(&raw mut (*item).x5D4_hitboxes[idx as usize].hit);
    (*item).xDC8_word.flags.set_x16(1);

    item = item_of(item_gobj);
    let hitbox = &raw mut (*item).x5D4_hitboxes[idx as usize].hit;
    let state = (*hitbox).state;
    match state {
        HitCapsule_Enabled => {
            ext::lb_8000B1CC((*hitbox).jobj, &raw mut (*hitbox).b_offset, &raw mut (*hitbox).x4C);
            (*hitbox).x58 = (*hitbox).x4C;
            (*hitbox).state = HitCapsule_Unk2;
            (*item).xDAA.xDAA_flag.x0.set_b2(1);
        }
        HitCapsule_Unk2 => {
            (*hitbox).state = HitCapsule_Unk3;
            (*hitbox).x58 = (*hitbox).x4C;
            ext::lb_8000B1CC((*hitbox).jobj, &raw mut (*hitbox).b_offset, &raw mut (*hitbox).x4C);
        }
        HitCapsule_Unk3 => {
            (*hitbox).x58 = (*hitbox).x4C;
            ext::lb_8000B1CC((*hitbox).jobj, &raw mut (*hitbox).b_offset, &raw mut (*hitbox).x4C);
        }
        _ => {}
    }
}

/// `it_80272784_inline` (static inline).
unsafe fn it_80272784_inline(item_gobj: *mut HSD_GObj) {
    for i in 0..4 {
        ext::it_8027129C(item_gobj, i as i32);
    }
}

/// `it_80272784`: disables all hitboxes and sets the item's flag 0x16.
#[inline(never)]
pub unsafe extern "C" fn it_80272784(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x9F8BDC75u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272784");
    melee_core::referee_native!(it_80272784, [R(item_gobj, "HSD_GObj")], v, it_80272784(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    for i in 0..4 {
        ext::lbColl_80008434(&raw mut (*item).x5D4_hitboxes[i].hit);
    }
    (*item).xDC8_word.flags.set_x16(1);
    it_80272784_inline(item_gobj);
}

/// `it_80272818`: the fighter stored in the item's special attributes (a `it_2728_DatAttrs`).
#[inline(never)]
pub unsafe extern "C" fn it_80272818(item: *mut Item) -> *mut Fighter {
    core::hint::black_box(0xFED0AFE5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272818");
    melee_core::referee_native!(it_80272818, [R(item, "Item")], p, it_80272818(item)); // referee: entry hook (gen_entry_hooks.py)
    let attrs = (*(*item).xC4_article_data).x4_specialAttributes as *mut it_2728_DatAttrs;
    (*attrs).fighter
}

/// `it_80272D1C`: true for a live item gobj of the item class.
#[inline(never)]
pub unsafe extern "C" fn it_80272D1C(item_gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xF058EE60u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272D1C");
    melee_core::referee_native!(it_80272D1C, [R(item_gobj, "HSD_GObj")], i, it_80272D1C(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    !item_gobj.is_null() && (*item_gobj).classifier == HSD_GOBJ_CLASS_ITEM as u16
}

/// `it_80272D40`: 0 for a fighter-owned item, 1 for an item with its own collision, 2 otherwise.
#[inline(never)]
pub unsafe extern "C" fn it_80272D40(item_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xB560E044u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272D40");
    melee_core::referee_native!(it_80272D40, [R(item_gobj, "HSD_GObj")], i, it_80272D40(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    if ext::ftLib_IsFighter(item_gobj) != 0 {
        return 0;
    }
    let chk = !item_gobj.is_null() && (*item_gobj).classifier == HSD_GOBJ_CLASS_ITEM as u16;
    if chk {
        return 1;
    }
    2
}

/// `itColl_BounceOffVictim`: bounces the item off its victim (scaled x velocity, offset y velocity).
#[inline(never)]
pub unsafe extern "C" fn itColl_BounceOffVictim(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x1E5F8EC4u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itColl_BounceOffVictim");
    melee_core::referee_native!(itColl_BounceOffVictim, [R(gobj, "HSD_GObj")], v, itColl_BounceOffVictim(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(gobj);
    let d = ext::it_804D6D28;
    (*item).x40_vel.x *= (*d).x58_float;
    (*item).x40_vel.y = fmadds((*item).x40_vel.y, (*d).x5C_float, (*d).x60_float);
}

/// `it_80272DE4`: scales the jobj on all three axes by adding `scale` to each.
#[inline(never)]
pub unsafe extern "C" fn it_80272DE4(jobj: *mut HSD_JObj, scale: f32) {
    core::hint::black_box(0x364DC671u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272DE4");
    melee_core::referee_native!(it_80272DE4, [R(jobj, "HSD_JObj"), F(scale)], v, it_80272DE4(jobj, scale)); // referee: entry hook (gen_entry_hooks.py)
    HSD_JObjAddScaleX(jobj, scale);
    HSD_JObjAddScaleY(jobj, scale);
    HSD_JObjAddScaleZ(jobj, scale);
}

/// `it_80272F7C`: sets the jobj's scale to `scale` on all axes.
#[inline(never)]
pub unsafe extern "C" fn it_80272F7C(jobj: *mut HSD_JObj, scale: f32) {
    core::hint::black_box(0x8979A5C0u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272F7C");
    melee_core::referee_native!(it_80272F7C, [R(jobj, "HSD_JObj"), F(scale)], v, it_80272F7C(jobj, scale)); // referee: entry hook (gen_entry_hooks.py)
    let mut temp = Vec3 { x: scale, y: scale, z: scale };
    HSD_JObjSetScale(jobj, &raw mut temp);
}

/// `itColl_BounceOffShield`: mirrors the velocity off the shield and updates the facing direction.
#[inline(never)]
pub unsafe extern "C" fn itColl_BounceOffShield(item_gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x7D17F89Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itColl_BounceOffShield");
    melee_core::referee_native!(itColl_BounceOffShield, [R(item_gobj, "HSD_GObj")], i, itColl_BounceOffShield(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    ext::lbVector_Mirror(&raw mut (*item).x40_vel, &raw mut (*item).xC58);
    let item = item_of(item_gobj);
    if !((*item).x40_vel.x.abs() < 0.00001f32) || (*item).facing_dir == 0.0 {
        let dir = if (*item).x40_vel.x >= 0.0 { 1.0f32 } else { -1.0f32 };
        (*item).facing_dir = dir;
    }
    let int_dir = if (*item).facing_dir == -1.0 { -1 } else { 1 };
    ext::mpCollSetFacingDir(&raw mut (*item).x378_itemColl, int_dir);
    false
}

/// `it_80273030`-neighbour: the item's life timer counts down; true when it reaches zero.
#[inline(never)]
pub unsafe extern "C" fn it_80273130(item_gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x38A38539u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273130");
    melee_core::referee_native!(it_80273130, [R(item_gobj, "HSD_GObj")], i, it_80273130(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).xD44_lifeTimer -= 1.0;
    (*item).xD44_lifeTimer <= 0.0
}

/// `it_80273168`: plays the item's sound at `xD70` unless flag `xDCD` bit 2 is set.
#[inline(never)]
pub unsafe extern "C" fn it_80273168(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xC2AB1A3Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273168");
    melee_core::referee_native!(it_80273168, [R(item_gobj, "HSD_GObj")], v, it_80273168(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    if (*item).xDCD_flag.x0.b2() == 0 {
        ext::Item_8026AE84(item, (*item).xD70, 0x7F, 0x40);
    }
}

/// `it_802731A4`: plays the item's sound at `xD78` unless flag `xDCD` bit 2 is set.
#[inline(never)]
pub unsafe extern "C" fn it_802731A4(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xC7E271E7u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802731A4");
    melee_core::referee_native!(it_802731A4, [R(item_gobj, "HSD_GObj")], v, it_802731A4(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    if (*item).xDCD_flag.x0.b2() == 0 {
        ext::Item_8026AE84(item, (*item).xD78, 0x7F, 0x40);
    }
}

/// `it_802731E0`: plays the item's sound at `xD74` unless flag `xDCD` bit 2 is set.
#[inline(never)]
pub unsafe extern "C" fn it_802731E0(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x3BEC22DFu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802731E0");
    melee_core::referee_native!(it_802731E0, [R(item_gobj, "HSD_GObj")], v, it_802731E0(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    if (*item).xDCD_flag.x0.b2() == 0 {
        ext::Item_8026AE84(item, (*item).xD74, 0x7F, 0x40);
    }
}

/// `it_8027321C`: the Unk4 kind plays its sound through the audio layer, others through `Item_8026AE84`.
#[inline(never)]
pub unsafe extern "C" fn it_8027321C(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xE81EE66Bu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8027321C");
    melee_core::referee_native!(it_8027321C, [R(item_gobj, "HSD_GObj")], v, it_8027321C(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    if (*item).xDCD_flag.x0.b2() == 0 {
        if (*item).kind == It_Kind_Unk4 {
            ext::lbAudioAx_80023870((*item).xD84, 0x7F, 0x40, 0x9A);
            return;
        }
        ext::Item_8026AE84(item, (*item).xD84, 0x7F, 0x40);
    }
}

/// `it_8027327C`: sets the item's motion `ID1` (when not -1) and plays `ID2` unless flag `xDCD` bit 2 is set.
#[inline(never)]
pub unsafe extern "C" fn it_8027327C(item_gobj: *mut HSD_GObj, id1: i32, id2: i32) {
    core::hint::black_box(0x08100E41u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8027327C");
    melee_core::referee_native!(it_8027327C, [R(item_gobj, "HSD_GObj"), I(id1), I(id2)], v, it_8027327C(item_gobj, id1, id2)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    if id1 != -1 {
        ext::it_802787B4(item_gobj, id1);
    }
    if (*item).xDCD_flag.x0.b2() == 0 {
        it_802732E4(item, id2);
        if id2 == 0x12F {
            ext::lbAudioAx_80024DC4(id2);
        }
    }
}

/// `it_802732E4`: plays sound `arg1` unless flag `xDCD` bit 2 is set.
#[inline(never)]
pub unsafe extern "C" fn it_802732E4(item: *mut Item, arg1: i32) {
    core::hint::black_box(0xDE2A6CCEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802732E4");
    melee_core::referee_native!(it_802732E4, [R(item, "Item"), I(arg1)], v, it_802732E4(item, arg1)); // referee: entry hook (gen_entry_hooks.py)
    if (*item).xDCD_flag.x0.b2() == 0 {
        ext::Item_8026AE84(item, arg1, 0x7F, 0x40);
    }
}

/// `it_80273318`: attaches the item to `joint`, resets its dynamics and places its jobj at its position.
#[inline(never)]
pub unsafe extern "C" fn it_80273318(item_gobj: *mut HSD_GObj, joint: *mut HSD_Joint) {
    core::hint::black_box(0x6E8C054Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273318");
    let item = item_of(item_gobj);
    (*item).xC8_joint = joint;
    ext::HSD_GObjObject_80390B0C(item_gobj);
    ext::Item_802680CC(item_gobj);
    ext::Item_8026849C(item_gobj);
    HSD_JObjSetTranslate((*item_gobj).hsd_obj as *mut HSD_JObj, &raw mut (*item).pos);
}

/// `it_80273408`: clears the item's velocity, accumulators and nudges.
#[inline(never)]
pub unsafe extern "C" fn it_80273408(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xF9F27049u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273408");
    melee_core::referee_native!(it_80273408, [R(item_gobj, "HSD_GObj")], v, it_80273408(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    it_80273454(item_gobj);
    it_8027346C(item_gobj);
    it_80273484(item_gobj);
    it_8027349C(item_gobj);
    it_802734B4(item_gobj);
}

/// `it_80273454`: `itResetVelocity` (static inline in the C header): zeroes the item velocity.
#[inline(never)]
pub unsafe extern "C" fn it_80273454(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x6FF9E5D0u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273454");
    melee_core::referee_native!(it_80273454, [R(item_gobj, "HSD_GObj")], v, it_80273454(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).x40_vel.x = 0.0;
    (*item).x40_vel.y = 0.0;
    (*item).x40_vel.z = 0.0;
}

/// `it_8027346C`: clears `x64_vec_unk2`.
#[inline(never)]
pub unsafe extern "C" fn it_8027346C(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x7700AC9Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8027346C");
    melee_core::referee_native!(it_8027346C, [R(item_gobj, "HSD_GObj")], v, it_8027346C(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).x64_vec_unk2.x = 0.0;
    (*item).x64_vec_unk2.y = 0.0;
    (*item).x64_vec_unk2.z = 0.0;
}

/// `it_80273484`: clears `x58_vec_unk`.
#[inline(never)]
pub unsafe extern "C" fn it_80273484(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x75DE18C5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273484");
    melee_core::referee_native!(it_80273484, [R(item_gobj, "HSD_GObj")], v, it_80273484(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).x58_vec_unk.x = 0.0;
    (*item).x58_vec_unk.y = 0.0;
    (*item).x58_vec_unk.z = 0.0;
}

/// `it_8027349C`: clears `x70_nudge`.
#[inline(never)]
pub unsafe extern "C" fn it_8027349C(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x3EDB8399u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8027349C");
    melee_core::referee_native!(it_8027349C, [R(item_gobj, "HSD_GObj")], v, it_8027349C(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).x70_nudge.x = 0.0;
    (*item).x70_nudge.y = 0.0;
    (*item).x70_nudge.z = 0.0;
}

/// `it_802734B4`: resets the item's vector set (`x7C`, `x88`, `x94`, `xA0`) and sets `xAC_unk` to up.
#[inline(never)]
pub unsafe extern "C" fn it_802734B4(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x726E6BAFu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802734B4");
    melee_core::referee_native!(it_802734B4, [R(item_gobj, "HSD_GObj")], v, it_802734B4(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).x7C = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    (*item).x88 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    (*item).x94 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    (*item).xA0 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    (*item).xAC_unk.x = 0.0;
    (*item).xAC_unk.z = 0.0;
    (*item).xAC_unk.y = 1.0;
}

/// `it_80273598`: the owner's `ftLib_StartItemRumble` with the two arguments, when the owner is a fighter.
#[inline(never)]
pub unsafe extern "C" fn it_80273598(item_gobj: *mut HSD_GObj, arg1: i32, arg2: i32) {
    core::hint::black_box(0x9170F30Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273598");
    melee_core::referee_native!(it_80273598, [R(item_gobj, "HSD_GObj"), I(arg1), I(arg2)], v, it_80273598(item_gobj, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    if !(*item).owner.is_null() && ext::ftLib_IsFighter((*item).owner) != 0 {
        ext::ftLib_StartItemRumble((*item).owner, arg1, arg2);
    }
}

/// `it_80273600`: `ftLib_StopItemRumble` on the owner, when it is a fighter.
#[inline(never)]
pub unsafe extern "C" fn it_80273600(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xA385E4EBu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273600");
    melee_core::referee_native!(it_80273600, [R(item_gobj, "HSD_GObj")], v, it_80273600(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    if !(*item).owner.is_null() && ext::ftLib_IsFighter((*item).owner) != 0 {
        ext::ftLib_StopItemRumble((*item).owner);
    }
}

/// `it_80273648`: `ftLib_StartItemRumbleAll` with the two arguments.
#[inline(never)]
pub unsafe extern "C" fn it_80273648(_item_gobj: *mut HSD_GObj, arg1: i32, arg2: i32) {
    core::hint::black_box(0xA3907247u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273648");
    melee_core::referee_native!(it_80273648, [R(_item_gobj, "HSD_GObj"), I(arg1), I(arg2)], v, it_80273648(_item_gobj, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    ext::ftLib_StartItemRumbleAll(arg1, arg2);
}

/// `it_80273670`: sets the item's state (`arg1` indexes the article's state table), starts its animation at
/// `arg8` and resets the command pointer.
#[inline(never)]
pub unsafe extern "C" fn it_80273670(item_gobj: *mut HSD_GObj, arg1: i32, arg8: f32) {
    core::hint::black_box(0x2988F674u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273670");
    melee_core::referee_native!(it_80273670, [R(item_gobj, "HSD_GObj"), I(arg1), F(arg8)], v, it_80273670(item_gobj, arg1, arg8)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let item_jobj1 = jobj_of(item_gobj);
    (*item).xD0_itemStateDesc = (*(*(*item).xC4_article_data).xC_itemStates).x0_itemStateDesc.as_mut_ptr().add(arg1 as usize);
    if !(*item).xD0_itemStateDesc.is_null() {
        ext::HSD_JObjRemoveAnimAll(item_jobj1);
        let joint = (*item).xC8_joint;
        if !joint.is_null() {
            let item_jobj2 = if item_jobj1.is_null() { null_mut() } else { (*item_jobj1).child };
            ext::lb_8000B804(item_jobj2, (*joint).child);
        }
        let desc = (*item).xD0_itemStateDesc;
        ext::HSD_JObjAddAnimAll(item_jobj1, (*desc).x0_anim_joint, (*desc).x4_matanim_joint, (*desc).x8_parameters);
        ext::lb_8000BA0C(item_jobj1, (*item).x5D0_animFrameSpeed);
        ext::HSD_JObjReqAnimAll(item_jobj1, arg8);
    }
    ext::HSD_JObjAnimAll(item_jobj1);
    ext::HSD_JObjRemoveAnimAll(item_jobj1);
    (*item).x524_cmd.anon_8.u = null_mut();
}

/// `it_80273748`: launches the item from its holder with `vel` (the throw): owner, facing, rotation and the
/// holder-relative position.
#[inline(never)]
pub unsafe extern "C" fn it_80273748(item_gobj: *mut HSD_GObj, pos: *mut Vec3, vel: *mut Vec3) {
    core::hint::black_box(0xB4F85BCCu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273748");
    melee_core::referee_native!(it_80273748, [R(item_gobj, "HSD_GObj"), P(pos, 12), P(vel, 12)], v, it_80273748(item_gobj, pos, vel)); // referee: entry hook (gen_entry_hooks.py)
    let mut sp54: Vec3 = core::mem::zeroed();
    let mut sp48: Vec3 = core::mem::zeroed();
    let mut sp3c: Vec3 = core::mem::zeroed();
    let item = item_of(item_gobj);
    let jobj = jobj_of(item_gobj);
    let mut owner = (*item).owner;
    it_80275070(item_gobj, (*(*(*item).xC4_article_data).x10_modelDesc).x8_bone_attach_id);
    if ext::it_8026B6C8(item_gobj) == 0 {
        ext::it_8026B390(item_gobj);
    }
    ext::it_802756E0(item_gobj);
    let item_2 = item_of(item_gobj);
    let jobj_2 = jobj_of(item_gobj);
    let rotation = it_80274990(item_gobj);
    ext::lb_8000B804(jobj_2, (*item_2).xC8_joint);
    ext::Item_8026849C(item_gobj);
    it_80274658(item_gobj, rotation);
    if (*item).xDC8_word.flags.x0() != 0 {
        owner = (*item).x51C;
    }
    (*item).x40_vel = *vel;
    (*item).x40_vel.x *= (*(*item).xCC_item_attr).x4_throw_speed_mul;
    (*item).x40_vel.y *= (*(*item).xCC_item_attr).x4_throw_speed_mul;
    (*item).x40_vel.z *= (*(*item).xCC_item_attr).x4_throw_speed_mul;
    {
        let item = item_of(item_gobj);
        let vel_x = (*item).x40_vel.x.abs();
        if !(vel_x < 0.00001f32) || (*item).facing_dir == 0.0 {
            let dir = if (*item).x40_vel.x >= 0.0 { 1.0f32 } else { -1.0f32 };
            (*item).facing_dir = dir;
        }
        let int_dir = if (*item).facing_dir == -1.0 { -1 } else { 1 };
        ext::mpCollSetFacingDir(&raw mut (*item).x378_itemColl, int_dir);
    }
    if (*item).xDC8_word.flags.x19() == 1 {
        let dir_radians = (M_PI_2 * (*item).facing_dir as f64) as f32;
        HSD_JObjSetRotationY(jobj, dir_radians);
    }
    let hold_kind = (*item).hold_kind;
    if (ext::itIsHeavy(item_gobj) == 1 && hold_kind != 4 && hold_kind != 6) || (*item).hold_kind == 8 {
        let jobj2 = it_80272C90(item_gobj);
        HSD_JObjGetTranslation(jobj2, &raw mut sp3c);
        sp3c.x = -sp3c.x;
        sp3c.y = -sp3c.y;
        sp3c.z = -sp3c.z;
        ext::lb_8000B1CC(ext::ftLib_GetPartJObj(owner, (*item).xDC4), &raw mut sp3c, &raw mut sp54);
        ext::lb_8000B1CC(ext::ftLib_GetPartJObj(owner, (*item).xDC4), null_mut(), &raw mut sp48);
        sp3c.x = sp54.x - sp48.x;
        sp3c.y = sp54.y - sp48.y;
        sp3c.z = 0.0;
    } else {
        sp3c.x = 0.0;
        sp3c.y = 0.0;
        sp3c.z = 0.0;
    }
    (*item).pos.x = (*pos).x + sp3c.x;
    (*item).pos.y = (*pos).y + sp3c.y;
    (*item).pos.z = 0.0;
    HSD_JObjSetTranslate(jobj, &raw mut (*item).pos);
}

/// `getOwnerJointPosition` (static inline): the owner's part position, through `offset` when given.
unsafe fn getOwnerJointPosition(item: *mut Item, owner_gobj: *mut HSD_GObj, offset: *mut Vec3, world_pos: *mut Vec3) {
    if !offset.is_null() {
        ext::lb_8000B1CC(ext::ftLib_GetPartJObj(owner_gobj, (*item).xDC4), offset, world_pos);
    } else {
        ext::lb_8000B1CC(ext::ftLib_GetPartJObj(owner_gobj, (*item).xDC4), null_mut(), world_pos);
    }
}

/// `it_80273B50`: the holder-relative throw (the owner's joint position and the velocity).
#[inline(never)]
pub unsafe extern "C" fn it_80273B50(item_gobj: *mut HSD_GObj, vel: *mut Vec3) {
    core::hint::black_box(0x4D446A9Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273B50");
    melee_core::referee_native!(it_80273B50, [R(item_gobj, "HSD_GObj"), P(vel, 12)], v, it_80273B50(item_gobj, vel)); // referee: entry hook (gen_entry_hooks.py)
    let mut sp40: Vec3 = core::mem::zeroed();
    let mut sp34: Vec3 = core::mem::zeroed();
    let item = item_of(item_gobj);
    let item_jobj1 = jobj_of(item_gobj);
    let mut owner_gobj = (*item).owner;
    it_80275070(item_gobj, (*(*(*item).xC4_article_data).x10_modelDesc).x8_bone_attach_id);
    if ext::it_8026B6C8(item_gobj) == 0 {
        ext::it_8026B390(item_gobj);
    }
    ext::it_802756E0(item_gobj);
    let rotation;
    {
        let item = item_of(item_gobj);
        let item_jobj2 = jobj_of(item_gobj);
        rotation = it_80274990(item_gobj);
        ext::lb_8000B804(item_jobj2, (*item).xC8_joint);
        ext::Item_8026849C(item_gobj);
    }
    it_80274658(item_gobj, rotation);
    if (*item).xDC8_word.flags.x0() != 0 {
        owner_gobj = (*item).x51C;
    }
    (*item).x40_vel = *vel;
    (*item).x40_vel.x *= (*(*item).xCC_item_attr).x4_throw_speed_mul;
    (*item).x40_vel.y *= (*(*item).xCC_item_attr).x4_throw_speed_mul;
    (*item).x40_vel.z *= (*(*item).xCC_item_attr).x4_throw_speed_mul;
    {
        let item2 = item_of(item_gobj);
        let vel_x = (*item2).x40_vel.x.abs();
        if !(vel_x < 0.00001f32) || (*item2).facing_dir == 0.0 {
            let dir = if (*item2).x40_vel.x >= 0.0 { 1.0f32 } else { -1.0f32 };
            (*item2).facing_dir = dir;
        }
        let int_dir = if (*item2).facing_dir == -1.0 { -1 } else { 1 };
        ext::mpCollSetFacingDir(&raw mut (*item2).x378_itemColl, int_dir);
    }
    if (*item).xDC8_word.flags.x19() == 1 {
        let dir_radians = (M_PI_2 * (*item).facing_dir as f64) as f32;
        HSD_JObjSetRotationY(item_jobj1, dir_radians);
    }
    let hold_kind = (*item).hold_kind;
    if (ext::itIsHeavy(item_gobj) == 1 && hold_kind != 4 && hold_kind != 6) || (*item).hold_kind == 8 {
        let jobj = it_80272C90(item_gobj);
        HSD_JObjGetTranslation(jobj, &raw mut sp40);
        sp40.x = -sp40.x;
        sp40.y = -sp40.y;
        sp40.z = -sp40.z;
    } else {
        sp40.x = 0.0;
        sp40.y = 0.0;
        sp40.z = 0.0;
    }
    {
        let item3 = item_of(item_gobj);
        let item_jobj3 = jobj_of(item_gobj);
        getOwnerJointPosition(item3, owner_gobj, &raw mut sp40, &raw mut sp34);
        let pos = &raw mut (*item3).pos;
        (*item3).pos.x = sp34.x;
        (*item3).pos.y = sp34.y;
        (*item3).pos.z = 0.0;
        HSD_JObjSetTranslate(item_jobj3, pos);
    }
}

/// `it_80273F34`: the common landing/throw-out setup (flags, counters, owner-relative state and attach).
#[inline(never)]
pub unsafe extern "C" fn it_80273F34(item_gobj: *mut HSD_GObj, arg_gobj2: *mut HSD_GObj) {
    core::hint::black_box(0x81AE662Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273F34");
    melee_core::referee_native!(it_80273F34, [R(item_gobj, "HSD_GObj"), R(arg_gobj2, "HSD_GObj")], v, it_80273F34(item_gobj, arg_gobj2)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let item_jobj = jobj_of(item_gobj);
    (*item).xDC8_word.flags.set_x13(0);
    (*item).xDC8_word.flags.set_x14(1);
    (*item).xDC4 = 0;
    (*item).xD54_throwNum += 1;
    (*item).xD50_landNum = 0;

    ext::it_80275BC8(item_gobj, arg_gobj2);
    it_80274DAC(item_gobj);

    if (*item).xDC8_word.flags.x19() == 1 {
        let rotate = (M_PI_2 * (*item).facing_dir as f64) as f32;
        HSD_JObjSetRotationY(item_jobj, rotate);
    }

    if ext::ftLib_IsFighter(arg_gobj2) != 0 {
        ext::Item_8026A848(item_gobj, arg_gobj2);
        ext::it_8027B070(item_gobj, arg_gobj2);
    }

    let int_dir = if (*item).facing_dir == -1.0 { -1 } else { 1 };
    ext::mpCollSetFacingDir(&raw mut (*item).x378_itemColl, int_dir);
    ext::Item_8026B074(item);
    ext::it_802762BC(item);
    HSD_JObjSetTranslate(item_jobj, &raw mut (*item).pos);

    ext::it_8027B4A4(arg_gobj2, item_gobj);
    ext::it_8027B378(arg_gobj2, item_gobj, ext::it_802758D4(item_gobj));
}

/// `it_80274198`: `it_80273F34` on the owner, or on the secondary owner when the item is flagged `x0`.
#[inline(never)]
pub unsafe extern "C" fn it_80274198(item_gobj: *mut HSD_GObj, chk: i32) {
    core::hint::black_box(0x6D3A4B9Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274198");
    melee_core::referee_native!(it_80274198, [R(item_gobj, "HSD_GObj"), I(chk)], v, it_80274198(item_gobj, chk)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let mut owner_gobj = (*item).owner;
    if (*item).xDC8_word.flags.x0() != 0 {
        if chk == 1 {
            let x51c_gobj = (*item).x51C;
            (*item).owner = x51c_gobj;
            owner_gobj = x51c_gobj;
            (*item).x51C = null_mut();
        } else {
            owner_gobj = (*item).x51C;
        }
    }
    it_80273F34(item_gobj, owner_gobj);
}

/// `it_802741F4`: same as `it_80274198`.
#[inline(never)]
pub unsafe extern "C" fn it_802741F4(item_gobj: *mut HSD_GObj, chk: i32) {
    core::hint::black_box(0xE460E08Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802741F4");
    melee_core::referee_native!(it_802741F4, [R(item_gobj, "HSD_GObj"), I(chk)], v, it_802741F4(item_gobj, chk)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let mut owner_gobj = (*item).owner;
    if (*item).xDC8_word.flags.x0() != 0 {
        if chk == 1 {
            let x51c_gobj = (*item).x51C;
            (*item).owner = x51c_gobj;
            owner_gobj = x51c_gobj;
            (*item).x51C = null_mut();
        } else {
            owner_gobj = (*item).x51C;
        }
    }
    it_80273F34(item_gobj, owner_gobj);
}

/// `it_80274250`: `it_80273B50` then `it_80273F34` on the owner (or the secondary owner when flagged).
#[inline(never)]
pub unsafe extern "C" fn it_80274250(item_gobj: *mut HSD_GObj, arg1: *mut Vec3) {
    core::hint::black_box(0x9D829F69u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274250");
    melee_core::referee_native!(it_80274250, [R(item_gobj, "HSD_GObj"), P(arg1, 12)], v, it_80274250(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    it_80273B50(item_gobj, arg1);
    let item = item_of(item_gobj);
    let mut owner_gobj = (*item).owner;
    if (*item).xDC8_word.flags.x0() != 0 {
        owner_gobj = (*item).x51C;
    }
    it_80273F34(item_gobj, owner_gobj);
}

/// `it_8027429C`: `it_80273B50` then `it_80273F34`, moving the secondary owner into the primary slot.
#[inline(never)]
pub unsafe extern "C" fn it_8027429C(item_gobj: *mut HSD_GObj, arg1: *mut Vec3) {
    core::hint::black_box(0xB2A0D58Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8027429C");
    melee_core::referee_native!(it_8027429C, [R(item_gobj, "HSD_GObj"), P(arg1, 12)], v, it_8027429C(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    it_80273B50(item_gobj, arg1);
    let item = item_of(item_gobj);
    let mut owner_gobj = (*item).owner;
    if (*item).xDC8_word.flags.x0() != 0 {
        let x51c_gobj = (*item).x51C;
        owner_gobj = x51c_gobj;
        (*item).owner = x51c_gobj;
        (*item).x51C = null_mut();
    }
    it_80273F34(item_gobj, owner_gobj);
}

/// `it_802742F4`: the grab/hold attach of the item to `gobj`'s part `ftpart` (the holder's bone).
#[inline(never)]
pub unsafe extern "C" fn it_802742F4(item_gobj: *mut HSD_GObj, gobj: *mut HSD_GObj, ftpart: Fighter_Part) {
    core::hint::black_box(0x1FACBA16u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802742F4");
    melee_core::referee_native!(it_802742F4, [R(item_gobj, "HSD_GObj"), R(gobj, "HSD_GObj"), I(ftpart)], v, it_802742F4(item_gobj, gobj, ftpart)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    ext::lb_8000B804(jobj_of(item_gobj), (*item).xC8_joint);
    ext::Item_8026849C(item_gobj);
    if ext::ftLib_IsFighter(gobj) != 0 {
        let bit_idx = ext::ftLib_GetPlayerIndex(gobj) as u32;
        let cur = (*item).xDC8_word.flags.xF();
        (*item).xDC8_word.flags.set_xF((cur as u32 | melee_runtime::cabi::shl(1, bit_idx)) as _);
        if (*item).xDC8_word.flags.x0() == 0 {
            (*item).owner = gobj;
        } else {
            (*item).x51C = gobj;
        }
        (*item).xDC4 = ftpart;
        (*item).x20_team_id = ext::ftLib_GetTeam(gobj) as u8;
        (*item).xD50_landNum = 0;
        (*item).xDC8_word.flags.set_x13(1);
        ext::HSD_JObjClearFlagsAll((*jobj_of(item_gobj)).child, JOBJ_HIDDEN as u32);
        ext::it_802756D0(item_gobj);
        ext::it_8026B3A8(item_gobj);
        ext::db_80225DD8(item_gobj, gobj);
    }
    if (*item).xDD0_flag.x0.b6() != 0 {
        (*item).xDD0_flag.x0.set_b6(0);
        (*item).xD40 = 0.0;
        ext::it_80279BBC(item);
    }
    if (*item).kind < It_Kind_L_Gun_Ray {
        // A common item.
        it_80275158(item_gobj, (*ext::it_804D6D28).x30_lifetime as f32);
    }
    it_80274F48(item_gobj, (*(*(*item).xC4_article_data).x10_modelDesc).x8_bone_attach_id, gobj, ftpart);
    it_80274C88(item_gobj);
}

/// `it_80274484`: sets the item and its jobj to `scale` and re-derives the scale-dependent sizes.
#[inline(never)]
pub unsafe extern "C" fn it_80274484(item_gobj: *mut HSD_GObj, jobj: *mut HSD_JObj, scale: f32) {
    core::hint::black_box(0xC559C052u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274484");
    melee_core::referee_native!(it_80274484, [R(item_gobj, "HSD_GObj"), R(jobj, "HSD_JObj"), F(scale)], v, it_80274484(item_gobj, jobj, scale)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).scl = scale;
    let mut sp1c = Vec3 { x: (*item).scl, y: (*item).scl, z: (*item).scl };
    HSD_JObjSetScale(jobj, &raw mut sp1c);
    ext::it_80275534(item_gobj, (*item).x3C);
    it_80274DFC(item_gobj);
    it_80274E44(item_gobj);
}

/// `it_80274574`: `it_80274594`.
#[inline(never)]
pub unsafe extern "C" fn it_80274574(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x31C1ABF2u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274574");
    melee_core::referee_native!(it_80274574, [R(item_gobj, "HSD_GObj")], v, it_80274574(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    it_80274594(item_gobj);
}

/// `HSD_JObjSetScale_2` (static inline): the jobj scale write with its matrix-dirty bit.
unsafe fn HSD_JObjSetScale_2(jobj: *mut HSD_JObj, scale: *mut Vec3) {
    (*jobj).scale = *scale;
    if (*jobj).flags & (1 << 25) == 0 {
        ext::HSD_JObjSetMtxDirty(jobj);
    }
}

/// `it_80274594`: multiplies the item's scale by the owner's scale and applies it.
#[inline(never)]
pub unsafe extern "C" fn it_80274594(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xBDC70584u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274594");
    melee_core::referee_native!(it_80274594, [R(item_gobj, "HSD_GObj")], v, it_80274594(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let item_jobj = jobj_of(item_gobj);
    (*item).scl *= ext::ftLib_GetScale((*item).owner);
    let mut sp18 = Vec3 { x: (*item).scl, y: (*item).scl, z: (*item).scl };
    HSD_JObjSetScale_2(item_jobj, &raw mut sp18);
    ext::it_80275534(item_gobj, (*item).x3C);
    it_80274DFC(item_gobj);
    it_80274E44(item_gobj);
}

/// `it_802746F8`: the jobj of the item's bone (walks `bit_chk` children down the model).
#[inline(never)]
pub unsafe extern "C" fn it_802746F8(item_gobj: *mut HSD_GObj) -> *mut HSD_JObj {
    core::hint::black_box(0x7025EC46u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802746F8");
    melee_core::referee_native!(it_802746F8, [R(item_gobj, "HSD_GObj")], p, it_802746F8(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let mut item_jobj1 = item_gobj_jobj(item_gobj);
    let bits = (*(*(*item_of(item_gobj)).xC4_article_data).x10_modelDesc).xC_bit_field;
    let bit_chk = (bits >> 6) & 3;
    if bit_chk != 0 {
        for _ in 0..bit_chk {
            item_jobj1 = if item_jobj1.is_null() { null_mut() } else { (*item_jobj1).child };
        }
    }
    item_jobj1
}

#[inline(always)]
unsafe fn item_gobj_jobj(item_gobj: *mut HSD_GObj) -> *mut HSD_JObj {
    jobj_of(item_gobj)
}

/// `it_80274740`: zeroes the spin speed and sets the spin on the axis selected by `xDC8` bits 0x17.
#[inline(never)]
pub unsafe extern "C" fn it_80274740(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xEADFDE67u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274740");
    melee_core::referee_native!(it_80274740, [R(item_gobj, "HSD_GObj")], v, it_80274740(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let mut item_jobj = jobj_of(item_gobj);
    let bits = (*(*(*item).xC4_article_data).x10_modelDesc).xC_bit_field;
    let bit_chk = (bits >> 6) & 3;
    if bit_chk != 0 {
        for _ in 0..bit_chk {
            item_jobj = if item_jobj.is_null() { null_mut() } else { (*item_jobj).child };
        }
    }
    (*item).xD3C_spinSpeed = 0.0;
    match (*item).xDC8_word.flags.x17() {
        0 => HSD_JObjSetRotationZ(item_jobj, (*item).xD3C_spinSpeed),
        1 => HSD_JObjSetRotationX(item_jobj, (*item).xD3C_spinSpeed),
        _ => HSD_JObjSetRotationY(item_jobj, (*item).xD3C_spinSpeed),
    }
}

/// `it_80274A64`: adds the item's spin to the rotation on the axis selected by `xDC8` bits 0x17.
#[inline(never)]
pub unsafe extern "C" fn it_80274A64(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xDC21328Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274A64");
    melee_core::referee_native!(it_80274A64, [R(item_gobj, "HSD_GObj")], v, it_80274A64(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let mut item_jobj = jobj_of(item_gobj);
    let bits = (*(*(*item).xC4_article_data).x10_modelDesc).xC_bit_field;
    let bit_chk = (bits >> 6) & 3;
    if bit_chk != 0 {
        for _ in 0..bit_chk {
            item_jobj = if item_jobj.is_null() { null_mut() } else { (*item_jobj).child };
        }
    }
    match (*item).xDC8_word.flags.x17() {
        0 => HSD_JObjAddRotationZ(item_jobj, (*item).xD3C_spinSpeed),
        1 => HSD_JObjAddRotationX(item_jobj, (*item).xD3C_spinSpeed),
        _ => HSD_JObjAddRotationY(item_jobj, (*item).xD3C_spinSpeed),
    }
}

/// `it_80274C60`: clears `xDC8` bit 0xC.
#[inline(never)]
pub unsafe extern "C" fn it_80274C60(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x81ABA689u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274C60");
    melee_core::referee_native!(it_80274C60, [R(item_gobj, "HSD_GObj")], v, it_80274C60(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xDC8_word.flags.set_xC(0);
}

/// `it_80274C78`: `xDC8` bit 0xC.
#[inline(never)]
pub unsafe extern "C" fn it_80274C78(item_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x03A8A198u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274C78");
    melee_core::referee_native!(it_80274C78, [R(item_gobj, "HSD_GObj")], i, it_80274C78(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xDC8_word.flags.xC() as i32
}

/// `it_80274C88`: clears `xDD0` bit 0 and `xDAA` bit 3.
#[inline(never)]
pub unsafe extern "C" fn it_80274C88(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x8DCE4BAFu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274C88");
    melee_core::referee_native!(it_80274C88, [R(item_gobj, "HSD_GObj")], v, it_80274C88(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).xDD0_flag.x0.set_b0(0);
    (*item).xDAA.xDAA_flag.x0.set_b3(0);
}

/// `it_80274CAC`: sets `xDD0` bit 0, and `xDAA` bit 3 when the stomp-range debug view is on.
#[inline(never)]
pub unsafe extern "C" fn it_80274CAC(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x2F7E6303u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274CAC");
    melee_core::referee_native!(it_80274CAC, [R(item_gobj, "HSD_GObj")], v, it_80274CAC(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).xDD0_flag.x0.set_b0(1);
    if ext::db_ShowEnemyStompRange() != 0 {
        (*item).xDAA.xDAA_flag.x0.set_b3(1);
    }
}

/// `it_80274D04`: the item's position offset from its last position (the `lb_80014638` arg).
#[inline(never)]
pub unsafe extern "C" fn it_80274D04(item_gobj: *mut HSD_GObj, arg1: *mut lb_80014638_arg1_t) {
    core::hint::black_box(0x4D05DA4Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274D04");
    melee_core::referee_native!(it_80274D04, [R(item_gobj, "HSD_GObj"), R(arg1, "lb_80014638_arg1_t")], v, it_80274D04(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let mut sp20: Vec3 = core::mem::zeroed();
    let mut sp14: Vec3 = core::mem::zeroed();
    ext::it_8026BB88(item_gobj, &raw mut sp20);
    ext::it_8026BBCC(item_gobj, &raw mut sp14);
    (*arg1).unk_x = sp20.x - sp14.x;
    (*arg1).unk_y = sp20.y - sp14.y;
}

/// `it_80274D6C`: the item's ECB right/left/top corner (x8 vector) placed at its position.
#[inline(never)]
pub unsafe extern "C" fn it_80274D6C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xD7F7AA91u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274D6C");
    melee_core::referee_native!(it_80274D6C, [R(gobj, "HSD_GObj")], v, it_80274D6C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let right_x = (*ip).x378_itemColl.ecb.right.x;
    let right_y = (*ip).x378_itemColl.ecb.right.y;
    let left_x = (*ip).x378_itemColl.ecb.left.x;
    let top_y = (*ip).x378_itemColl.ecb.top.y;
    (*ip).xB54.x8.y = right_x + (*ip).pos.x;
    (*ip).xB54.x8.x = left_x + (*ip).pos.x;
    (*ip).xB54.x8.z = right_y + (*ip).pos.y + top_y;
}

/// `it_80274DAC`: resets the item's `xB54` offsets and recomputes its x8 corner.
#[inline(never)]
pub unsafe extern "C" fn it_80274DAC(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x3F91431Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274DAC");
    melee_core::referee_native!(it_80274DAC, [R(gobj, "HSD_GObj")], v, it_80274DAC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    (*ip).xB54.unk_x = 0.0;
    (*ip).xB54.unk_y = 0.0;
    let cd = &raw mut (*ip).x378_itemColl;
    let right_x = (*cd).ecb.right.x;
    let right_y = (*cd).ecb.right.y;
    let left_x = (*cd).ecb.left.x;
    let top_y = (*cd).ecb.top.y;
    (*ip).xB54.x8.y = right_x + (*ip).pos.x;
    (*ip).xB54.x8.x = left_x + (*ip).pos.x;
    (*ip).xB54.x8.z = right_y + (*ip).pos.y + top_y;
}

/// `it_80274DFC`: scales the item's offset and grab-range vectors by its scale.
#[inline(never)]
pub unsafe extern "C" fn it_80274DFC(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x377FED61u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274DFC");
    melee_core::referee_native!(it_80274DFC, [R(item_gobj, "HSD_GObj")], v, it_80274DFC(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).xBCC_unk.x *= (*item).scl;
    (*item).xBCC_unk.y *= (*item).scl;
    (*item).xBD4_grabRange.x *= (*item).scl;
    (*item).xBD4_grabRange.y *= (*item).scl;
}

/// `it_80274E44`: scales the item's two ECB-derived boxes by its scale.
#[inline(never)]
pub unsafe extern "C" fn it_80274E44(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xBC953741u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274E44");
    melee_core::referee_native!(it_80274E44, [R(item_gobj, "HSD_GObj")], v, it_80274E44(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let s = (*item).scl;
    (*item).xBEC.top *= s;
    (*item).xBEC.bottom *= s;
    (*item).xBEC.right *= s;
    (*item).xBEC.left *= s;
    (*item).xBDC.top *= s;
    (*item).xBDC.bottom *= s;
    (*item).xBDC.right *= s;
    (*item).xBDC.left *= s;
}

/// `it_80274ECC`: sets the item's `xD09` flag.
#[inline(never)]
pub unsafe extern "C" fn it_80274ECC(item_gobj: *mut HSD_GObj, arg1: i32) {
    core::hint::black_box(0x7DB527BFu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274ECC");
    melee_core::referee_native!(it_80274ECC, [R(item_gobj, "HSD_GObj"), I(arg1)], v, it_80274ECC(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xD09 = arg1 as u8;
}

/// `it_80274ED8`: counts one item spawn.
#[inline(never)]
pub unsafe extern "C" fn it_80274ED8() {
    core::hint::black_box(0x38BD09E5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274ED8");
    melee_core::referee_native!(it_80274ED8, [], v, it_80274ED8()); // referee: entry hook (gen_entry_hooks.py)
    ext::it_804D6D0C += 1;
}

/// `it_80274EE8`: counts one item event.
#[inline(never)]
pub unsafe extern "C" fn it_80274EE8() {
    core::hint::black_box(0x32BAC1DCu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274EE8");
    melee_core::referee_native!(it_80274EE8, [], v, it_80274EE8()); // referee: entry hook (gen_entry_hooks.py)
    ext::it_804D6D08 += 1;
}

/// `it_80274EF8`: clears `xDC8` bit 2.
#[inline(never)]
pub unsafe extern "C" fn it_80274EF8(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xB4C24A47u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274EF8");
    melee_core::referee_native!(it_80274EF8, [R(item_gobj, "HSD_GObj")], v, it_80274EF8(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xDC8_word.flags.set_x2(0);
}

/// `it_80274F10`: sets `xDC8` bit 2.
#[inline(never)]
pub unsafe extern "C" fn it_80274F10(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x71D98211u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274F10");
    melee_core::referee_native!(it_80274F10, [R(item_gobj, "HSD_GObj")], v, it_80274F10(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xDC8_word.flags.set_x2(1);
}

/// `it_80274F28`: records the grab callbacks and the victim-hold `arg1` on the item.
#[inline(never)]
pub unsafe extern "C" fn it_80274F28(item: *mut Item, arg1: i8, arg2: HSD_GObjEvent, arg3: HSD_GObjInteraction) {
    core::hint::black_box(0xEFDC8702u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274F28");
    (*item).xDD0_flag.x0.set_b5(1);
    (*item).xD08 = arg1 as _;
    (*item).grab_dealt = arg2;
    (*item).grabbed_for_victim = arg3;
}

/// `get_bone_by_id` (static inline): the jobj of bone `bone_id` (the dynamic bone table, else the child walk).
unsafe fn get_bone_by_id(item_gobj: *mut HSD_GObj, bone_id: i32) -> *mut HSD_JObj {
    let item = item_of(item_gobj);
    let mut jobj = jobj_of(item_gobj);
    if (*(*(*item).xC4_article_data).x10_modelDesc).x4_bone_count != 0 {
        jobj = (*(*item).xBBC_dynamicBoneTable).bones[bone_id as usize];
    } else if bone_id != 0 {
        let mut b = bone_id;
        while b > 0 {
            b -= 1;
            jobj = if jobj.is_null() { null_mut() } else { (*jobj).child };
        }
    }
    jobj
}

/// `it_80274F48`: attaches bone `bone_id`'s jobj to the fighter part (constraint `lb_8000C2F8`).
#[inline(never)]
pub unsafe extern "C" fn it_80274F48(item_gobj: *mut HSD_GObj, bone_id: i32, arg2_gobj: *mut HSD_GObj, part_idx: Fighter_Part) {
    core::hint::black_box(0xEBE0FDE4u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274F48");
    melee_core::referee_native!(it_80274F48, [R(item_gobj, "HSD_GObj"), I(bone_id), R(arg2_gobj, "HSD_GObj"), I(part_idx)], v, it_80274F48(item_gobj, bone_id, arg2_gobj, part_idx)); // referee: entry hook (gen_entry_hooks.py)
    let jobj = get_bone_by_id(item_gobj, bone_id);
    ext::lb_8000C2F8(jobj, ext::ftLib_GetPartJObj(arg2_gobj, part_idx));
}

/// `it_80274FDC`: as `it_80274F48` with the other constraint (`lb_8000C1C0`).
#[inline(never)]
pub unsafe extern "C" fn it_80274FDC(item_gobj: *mut HSD_GObj, bone_id: i32, arg2_gobj: *mut HSD_GObj, part_idx: Fighter_Part) {
    core::hint::black_box(0x35CB4EE5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274FDC");
    melee_core::referee_native!(it_80274FDC, [R(item_gobj, "HSD_GObj"), I(bone_id), R(arg2_gobj, "HSD_GObj"), I(part_idx)], v, it_80274FDC(item_gobj, bone_id, arg2_gobj, part_idx)); // referee: entry hook (gen_entry_hooks.py)
    let jobj = get_bone_by_id(item_gobj, bone_id);
    ext::lb_8000C1C0(jobj, ext::ftLib_GetPartJObj(arg2_gobj, part_idx));
}

/// `it_80275070`: releases bone `bone_id`'s constraint.
#[inline(never)]
pub unsafe extern "C" fn it_80275070(item_gobj: *mut HSD_GObj, bone_id: i32) {
    core::hint::black_box(0x898A0ED4u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80275070");
    melee_core::referee_native!(it_80275070, [R(item_gobj, "HSD_GObj"), I(bone_id)], v, it_80275070(item_gobj, bone_id)); // referee: entry hook (gen_entry_hooks.py)
    let jobj = get_bone_by_id(item_gobj, bone_id);
    ext::lb_8000C390(jobj);
}

/// `it_802750E8`: true when any bit of `mask` is set in `xDC0`.
#[inline(never)]
pub unsafe extern "C" fn it_802750E8(item_gobj: *mut HSD_GObj, mask: i32) -> i32 {
    core::hint::black_box(0xFCC8CF6Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802750E8");
    melee_core::referee_native!(it_802750E8, [R(item_gobj, "HSD_GObj"), I(mask)], i, it_802750E8(item_gobj, mask)); // referee: entry hook (gen_entry_hooks.py)
    (((*item_of(item_gobj)).xDC0 as u32) & (mask as u32)) as i32
}

/// `it_802750F8`: re-derives the item's model and state with the `xDCC` bit 3 held clear.
#[inline(never)]
pub unsafe extern "C" fn it_802750F8(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x06C6A095u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802750F8");
    melee_core::referee_native!(it_802750F8, [R(item_gobj, "HSD_GObj")], v, it_802750F8(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).xDCC_flag.set_b3(0);
    ext::Item_802697D4(item_gobj);
    ext::Item_80269978(item_gobj);
    (*item).xDCC_flag.set_b3(1);
}

/// `it_80275288`: sound `arg2 + rand(arg1)` through `Item_8026AE84`.
#[inline(never)]
pub unsafe extern "C" fn it_80275288(item_gobj: *mut HSD_GObj, arg1: i32, arg2: i32) {
    core::hint::black_box(0x58A2CC71u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80275288");
    melee_core::referee_native!(it_80275288, [R(item_gobj, "HSD_GObj"), I(arg1), I(arg2)], v, it_80275288(item_gobj, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let val = arg2 + ext::HSD_Randi(arg1);
    ext::Item_8026AE84(item, val, 127, 64);
}

/// `it_802752D8`: sound `arg2 + rand(arg1)` through `Item_8026AFA0`.
#[inline(never)]
pub unsafe extern "C" fn it_802752D8(item_gobj: *mut HSD_GObj, arg1: i32, arg2: i32) {
    core::hint::black_box(0xE099152Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802752D8");
    melee_core::referee_native!(it_802752D8, [R(item_gobj, "HSD_GObj"), I(arg1), I(arg2)], v, it_802752D8(item_gobj, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let val = arg2 + ext::HSD_Randi(arg1);
    ext::Item_8026AFA0(item, val, 127, 64);
}

/// `it_802753BC`: clears the item's `xC94`, `xCA0`, `xCA4` and stores `arg1` in `xC9C`.
#[inline(never)]
pub unsafe extern "C" fn it_802753BC(item_gobj: *mut HSD_GObj, arg1: i16) {
    core::hint::black_box(0xC8A394BDu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802753BC");
    melee_core::referee_native!(it_802753BC, [R(item_gobj, "HSD_GObj"), I(arg1)], v, it_802753BC(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).xC94 = 0;
    (*item).xC9C = arg1 as _;
    (*item).xCA0 = 0;
    (*item).xCA4 = 0;
}

/// `it_802728C8`: shows the item's child jobj on the frames where its life timer is a multiple of `x44_float`.
#[inline(never)]
pub unsafe extern "C" fn it_802728C8(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xFAAE1757u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802728C8");
    melee_core::referee_native!(it_802728C8, [R(item_gobj, "HSD_GObj")], v, it_802728C8(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item_jobj1 = jobj_of(item_gobj);
    let item_jobj2 = if item_jobj1.is_null() { null_mut() } else { (*item_jobj1).child };
    let d = (*ext::it_804D6D28).x44_float as u32;
    let life = melee_core::ppc::fctiwz_f32((*item_of(item_gobj)).xD44_lifeTimer) as u32;
    let rem = if d == 0 { 0 } else { <u32 as melee_core::ppc::Ppc>::prem(life, d) };
    if rem != 0 {
        ext::HSD_JObjClearFlagsAll(item_jobj2, JOBJ_HIDDEN as u32);
        return;
    }
    ext::HSD_JObjSetFlagsAll(item_jobj2, JOBJ_HIDDEN as u32);
}

/// `it_80272940`: shows the item's child jobj.
#[inline(never)]
pub unsafe extern "C" fn it_80272940(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xE899257Bu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272940");
    melee_core::referee_native!(it_80272940, [R(item_gobj, "HSD_GObj")], v, it_80272940(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item_jobj1 = jobj_of(item_gobj);
    let item_jobj2 = if item_jobj1.is_null() { null_mut() } else { (*item_jobj1).child };
    ext::HSD_JObjClearFlagsAll(item_jobj2, JOBJ_HIDDEN as u32);
}

/// `it_80272980`: sets the facing direction from the x velocity and passes it to the collision.
#[inline(never)]
pub unsafe extern "C" fn it_80272980(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x70B67DA7u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272980");
    melee_core::referee_native!(it_80272980, [R(item_gobj, "HSD_GObj")], v, it_80272980(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let mut vel_x = (*item).x40_vel.x;
    if vel_x < 0.0 {
        vel_x = -vel_x;
    }
    if !(vel_x < 0.00001f32) || (*item).facing_dir == 0.0 {
        let dir = if (*item).x40_vel.x >= 0.0 { 1.0f32 } else { -1.0f32 };
        (*item).facing_dir = dir;
    }
    let int_dir = if (*item).facing_dir == -1.0 { -1 } else { 1 };
    ext::mpCollSetFacingDir(&raw mut (*item).x378_itemColl, int_dir);
}

/// `it_80272A18`: shows the jobj (clears its hidden flag).
#[inline(never)]
pub unsafe extern "C" fn it_80272A18(item_jobj: *mut HSD_JObj) {
    core::hint::black_box(0x49867096u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272A18");
    melee_core::referee_native!(it_80272A18, [R(item_jobj, "HSD_JObj")], v, it_80272A18(item_jobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::HSD_JObjClearFlagsAll(item_jobj, JOBJ_HIDDEN as u32);
}

/// `it_80272A3C`: hides the jobj.
#[inline(never)]
pub unsafe extern "C" fn it_80272A3C(item_jobj: *mut HSD_JObj) {
    core::hint::black_box(0xD8814185u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272A3C");
    melee_core::referee_native!(it_80272A3C, [R(item_jobj, "HSD_JObj")], v, it_80272A3C(item_jobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::HSD_JObjSetFlagsAll(item_jobj, JOBJ_HIDDEN as u32);
}

/// `it_80272A60`: the item's effect 0x40E and sound 0x74, then the flag reset.
#[inline(never)]
pub unsafe extern "C" fn it_80272A60(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xD37A7DE1u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272A60");
    melee_core::referee_native!(it_80272A60, [R(item_gobj, "HSD_GObj")], v, it_80272A60(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    ext::efSync_Spawn(0x40E, item_gobj, &[EfArg::Vec3P(&raw mut (*item).pos)]);
    ext::Item_8026AE84(item, 0x74, 0x7F, 0x40);
    it_80274C60(item_gobj);
}

/// `it_80272AC4`: effect 0x40C at `arg1` offset from the item, then the sound and the flag reset.
#[inline(never)]
pub unsafe extern "C" fn it_80272AC4(item_gobj: *mut HSD_GObj, arg1: *mut Vec3) {
    core::hint::black_box(0x41F8A820u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272AC4");
    melee_core::referee_native!(it_80272AC4, [R(item_gobj, "HSD_GObj"), P(arg1, 12)], v, it_80272AC4(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    ext::lbVector_Add(arg1, &raw mut (*item).pos);
    ext::efSync_Spawn(0x40C, item_gobj, &[EfArg::Vec3P(arg1)]);
    ext::Item_8026AE84(item, 0x74, 0x7F, 0x40);
    it_80274C60(item_gobj);
}

/// `it_80272B40`: effect 0x40C at the item's position, then the sound and the flag reset.
#[inline(never)]
pub unsafe extern "C" fn it_80272B40(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xADDAC7E6u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272B40");
    melee_core::referee_native!(it_80272B40, [R(item_gobj, "HSD_GObj")], v, it_80272B40(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    ext::efSync_Spawn(0x40C, item_gobj, &[EfArg::Vec3P(&raw mut (*item).pos)]);
    ext::Item_8026AE84(item, 0x74, 0x7F, 0x40);
    it_80274C60(item_gobj);
}

/// `it_80272BA4`: effect 0x411 at the item's position, sound 0x73.
#[inline(never)]
pub unsafe extern "C" fn it_80272BA4(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x40E98407u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272BA4");
    melee_core::referee_native!(it_80272BA4, [R(item_gobj, "HSD_GObj")], v, it_80272BA4(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    ext::efSync_Spawn(0x411, item_gobj, &[EfArg::Vec3P(&raw mut (*item).pos)]);
    ext::Item_8026AE84(item, 0x73, 0x7F, 0x40);
    it_80274C60(item_gobj);
}

/// `it_80272C08`: effect 0x410 at the item's position, sound 0x74.
#[inline(never)]
pub unsafe extern "C" fn it_80272C08(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xADA59EB5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272C08");
    melee_core::referee_native!(it_80272C08, [R(item_gobj, "HSD_GObj")], v, it_80272C08(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    ext::efSync_Spawn(0x410, item_gobj, &[EfArg::Vec3P(&raw mut (*item).pos)]);
    ext::Item_8026AE84(item, 0x74, 0x7F, 0x40);
    it_80274C60(item_gobj);
}

/// `it_80272C6C`: whether the item's jobj has the `lb_8000B09C` property.
#[inline(never)]
pub unsafe extern "C" fn it_80272C6C(item_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xBAA135FEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272C6C");
    melee_core::referee_native!(it_80272C6C, [R(item_gobj, "HSD_GObj")], i, it_80272C6C(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::lb_8000B09C(jobj_of(item_gobj))
}

/// `it_80272C90`: the bone jobj for the item's attach id.
#[inline(never)]
pub unsafe extern "C" fn it_80272C90(item_gobj: *mut HSD_GObj) -> *mut HSD_JObj {
    core::hint::black_box(0x9FB6D1CCu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272C90");
    melee_core::referee_native!(it_80272C90, [R(item_gobj, "HSD_GObj")], p, it_80272C90(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let idx = (*(*(*item_of(item_gobj)).xC4_article_data).x10_modelDesc).x8_bone_attach_id;
    it_80272CC0(item_gobj, idx)
}

/// `it_80272CC0`: the jobj `idx` levels below the item's jobj (or the dynamic bone table entry).
#[inline(never)]
pub unsafe extern "C" fn it_80272CC0(item_gobj: *mut HSD_GObj, mut idx: i32) -> *mut HSD_JObj {
    core::hint::black_box(0x1A926566u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272CC0");
    melee_core::referee_native!(it_80272CC0, [R(item_gobj, "HSD_GObj"), I(idx)], p, it_80272CC0(item_gobj, idx)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let mut jobj = jobj_of(item_gobj);
    if (*(*(*item).xC4_article_data).x10_modelDesc).x4_bone_count != 0 {
        return (*(*item).xBBC_dynamicBoneTable).bones[idx as usize];
    }
    if idx != 0 {
        while idx > 0 {
            jobj = if jobj.is_null() { null_mut() } else { (*jobj).child };
            idx -= 1;
        }
    }
    jobj
}

/// `it_8027518C`: sets the life timer to the common `xF8` value, flags the item (`xDCF` bit 2, `xDD1` bit 0) and
/// clears its `0x1A` flag.
#[inline(never)]
pub unsafe extern "C" fn it_8027518C(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xE803BAB1u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8027518C");
    melee_core::referee_native!(it_8027518C, [R(item_gobj, "HSD_GObj")], v, it_8027518C(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).xD44_lifeTimer = (*ext::it_804D6D28).xF8 as f32;
    (*item).xDCF_flag.x0.set_b2(1);
    (*item).xDD1_flag.x0.set_b0(1);
    ext::it_8026BDB4(item_gobj);
}

/// `it_802751D8`: counts the life timer down; true when it has run out.
#[inline(never)]
pub unsafe extern "C" fn it_802751D8(item_gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x13E4E21Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802751D8");
    melee_core::referee_native!(it_802751D8, [R(item_gobj, "HSD_GObj")], i, it_802751D8(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).xD44_lifeTimer -= 1.0;
    (*item).xD44_lifeTimer <= 0.0
}

// ---- functions of the C file that the first pass left to itlib (their C signatures, ported here) ----

/// `it_80272828`: the last item gobj of `kind` in the item PLink list (NULL if none).
#[inline(never)]
pub unsafe extern "C" fn it_80272828(kind: ItemKind) -> *mut HSD_GObj {
    core::hint::black_box(0xF4D2DEBEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272828");
    melee_core::referee_native!(it_80272828, [I(kind)], p, it_80272828(kind)); // referee: entry hook (gen_entry_hooks.py)
    let mut item_gobj_return: *mut HSD_GObj = null_mut();
    let mut item_gobj_check = *ext::HSD_GObjPLinkHead.add(HSD_GOBJ_PLINK_ITEM as usize);
    while !item_gobj_check.is_null() {
        let new_var2 = (*item_gobj_check).user_data as *mut Item;
        if (*new_var2).kind == kind {
            item_gobj_return = item_gobj_check;
        }
        item_gobj_check = (*item_gobj_check).next;
    }
    item_gobj_return
}

/// `it_80272860`: accelerates `vel.y` by `-arg1` unless it already opposes `arg1` beyond `arg2`.
#[inline(never)]
pub unsafe extern "C" fn it_80272860(item_gobj: *mut HSD_GObj, arg1: f32, arg2: f32) {
    core::hint::black_box(0x74C91AE2u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80272860");
    melee_core::referee_native!(it_80272860, [R(item_gobj, "HSD_GObj"), F(arg1), F(arg2)], v, it_80272860(item_gobj, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let var_r0: i32 = if arg1 < 0.0 { -1 } else { 1 };
    let mut var_f3 = (*item).x40_vel.y;
    let var_r3: i32 = if var_f3 < 0.0 { -1 } else { 1 };
    if var_r3 != var_r0 {
        if var_f3 < 0.0 {
            var_f3 = -var_f3;
        }
        if var_f3 < arg2 {
            (*item).x40_vel.y -= arg1;
            return;
        }
        return;
    }
    (*item).x40_vel.y -= arg1;
}

/// `it_80273030`: bounces the item back (velocity scaled by `xC70`); always false.
#[inline(never)]
pub unsafe extern "C" fn it_80273030(item_gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x23401296u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273030");
    melee_core::referee_native!(it_80273030, [R(item_gobj, "HSD_GObj")], i, it_80273030(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).x40_vel.x = -(*item).x40_vel.x * (*item).xC70;
    (*item).x40_vel.y = -(*item).x40_vel.y * (*item).xC70;
    (*item).facing_dir = -(*item).facing_dir;
    (*item).xD44_lifeTimer = (*item).xD48_halfLifeTimer;
    false
}

/// `it_80273500`: sets the velocity from `arg1` and clears the other motion vectors.
#[inline(never)]
pub unsafe extern "C" fn it_80273500(item_gobj: *mut HSD_GObj, arg1: *mut Vec3) {
    core::hint::black_box(0x835B16B6u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80273500");
    melee_core::referee_native!(it_80273500, [R(item_gobj, "HSD_GObj"), P(arg1, 12)], v, it_80273500(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).x40_vel.x = (*arg1).x;
    (*item).x40_vel.y = (*arg1).y;
    (*item).x40_vel.z = (*arg1).z;
    it_8027346C(item_gobj);
    it_80273484(item_gobj);
    it_8027349C(item_gobj);
    it_802734B4(item_gobj);
}

/// `it_80274658`: sets the spin speed from `arg1` (degrees) and the facing; returns the velocity direction.
#[inline(never)]
pub unsafe extern "C" fn it_80274658(item_gobj: *mut HSD_GObj, arg1: f32) -> i32 {
    core::hint::black_box(0x790D985Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274658");
    melee_core::referee_native!(it_80274658, [R(item_gobj, "HSD_GObj"), F(arg1)], i, it_80274658(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let mut spin_speed2: f32 = 0.0;
    let spin_speed1 = (*item).spin_spd;
    if spin_speed1 != spin_speed2 {
        spin_speed2 = 0.01f32 * spin_speed1 * (0.017453292f32 * arg1);
    }
    (*item).xD3C_spinSpeed = spin_speed2;
    let dir1: i32 = if (*item).facing_dir < 0.0 { -1 } else { 1 };
    let dir2: i32 = if (*item).x40_vel.x < 0.0 { -1 } else { 1 };
    if dir2 != dir1 {
        (*item).xD3C_spinSpeed = -(*item).xD3C_spinSpeed;
    }
    if (*item).xDC8_word.flags.x19() != 1 {
        (*item).xD3C_spinSpeed *= -(*item).facing_dir;
    }
    dir2
}

/// `it_80274990`: the item's rotation about the spin axis (`x17` selects Z, X or Y).
#[inline(never)]
pub unsafe extern "C" fn it_80274990(item_gobj: *mut HSD_GObj) -> f32 {
    core::hint::black_box(0x7E7B7F2Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80274990");
    melee_core::referee_native!(it_80274990, [R(item_gobj, "HSD_GObj")], f, it_80274990(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let mut item_jobj = (*item_gobj).hsd_obj as *mut HSD_JObj;
    let bit_chk = (((*(*(*item).xC4_article_data).x10_modelDesc).xC_bit_field as u32) >> 6) & 3;
    if bit_chk != 0 {
        let mut var_ctr = bit_chk as i32;
        while var_ctr > 0 {
            item_jobj = if item_jobj.is_null() { null_mut() } else { (*item_jobj).child };
            var_ctr -= 1;
        }
    }
    if (*item).xDC8_word.flags.x17() == 0 {
        return HSD_JObjGetRotationZ(item_jobj);
    }
    if (*item).xDC8_word.flags.x17() == 1 {
        return HSD_JObjGetRotationX(item_jobj);
    }
    HSD_JObjGetRotationY(item_jobj)
}

/// `it_80275158`: sets both life timers.
#[inline(never)]
pub unsafe extern "C" fn it_80275158(item_gobj: *mut HSD_GObj, lifetime: f32) {
    core::hint::black_box(0x9AFC85B5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80275158");
    melee_core::referee_native!(it_80275158, [R(item_gobj, "HSD_GObj"), F(lifetime)], v, it_80275158(item_gobj, lifetime)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    (*item).xD44_lifeTimer = lifetime;
    (*item).xD48_halfLifeTimer = lifetime * (*ext::it_804D6D28).x4C_float;
}

/// `it_80275174`: sets the half life timer.
#[inline(never)]
pub unsafe extern "C" fn it_80275174(item_gobj: *mut HSD_GObj, lifetime: f32) {
    core::hint::black_box(0x0B01B333u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80275174");
    melee_core::referee_native!(it_80275174, [R(item_gobj, "HSD_GObj"), F(lifetime)], v, it_80275174(item_gobj, lifetime)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xD48_halfLifeTimer = lifetime * (*ext::it_804D6D28).x4C_float;
}

/// `it_80275210`: `xDC8.x1C = 1`.
#[inline(never)]
pub unsafe extern "C" fn it_80275210(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x5AB418B8u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80275210");
    melee_core::referee_native!(it_80275210, [R(item_gobj, "HSD_GObj")], v, it_80275210(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xDC8_word.flags.set_x1C(1);
}

/// `it_80275228`: `xDC8.x1C = 0`.
#[inline(never)]
pub unsafe extern "C" fn it_80275228(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xD4BB948Bu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80275228");
    melee_core::referee_native!(it_80275228, [R(item_gobj, "HSD_GObj")], v, it_80275228(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xDC8_word.flags.set_x1C(0);
}

/// `it_80275240`: `xDC8.x1E = 0`.
#[inline(never)]
pub unsafe extern "C" fn it_80275240(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xD8C01805u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80275240");
    melee_core::referee_native!(it_80275240, [R(item_gobj, "HSD_GObj")], v, it_80275240(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xDC8_word.flags.set_x1E(0);
}

/// `it_80275258`: `xDD0.b4 = 0`.
#[inline(never)]
pub unsafe extern "C" fn it_80275258(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xDABDDC94u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80275258");
    melee_core::referee_native!(it_80275258, [R(item_gobj, "HSD_GObj")], v, it_80275258(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xDD0_flag.x0.set_b4(0);
}

/// `it_80275270`: `xDD0.b4 = 1`.
#[inline(never)]
pub unsafe extern "C" fn it_80275270(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x5EC3298Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80275270");
    melee_core::referee_native!(it_80275270, [R(item_gobj, "HSD_GObj")], v, it_80275270(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xDD0_flag.x0.set_b4(1);
}

/// `it_80275328`: initialises an item link record for `gobj`.
#[inline(never)]
pub unsafe extern "C" fn it_80275328(gobj: *mut HSD_GObj, arg1: *mut ItemLink) {
    core::hint::black_box(0x6E19C6CCu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80275328");
    melee_core::referee_native!(it_80275328, [R(gobj, "HSD_GObj"), R(arg1, "ItemLink")], v, it_80275328(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    (*arg1).prev = null_mut();
    (*arg1).next = null_mut();
    (*arg1).vel.z = 0.0;
    (*arg1).vel.y = 0.0;
    (*arg1).vel.x = 0.0;
    (*arg1).pos.z = 0.0;
    (*arg1).pos.y = 0.0;
    (*arg1).pos.x = 0.0;
    (*arg1).x20.z = 0.0;
    (*arg1).x20.y = 0.0;
    (*arg1).x20.x = 0.0;
    (*arg1).set_x2C_b0(0);
    (*arg1).set_x2C_b1(0);
    (*arg1).set_x2C_b2(0);
    (*arg1).x1CC = 0;
    (*arg1).gobj = gobj;
    (*arg1).jobj = null_mut();
}

/// `it_80275390`: clears the owner and flag 0x15.
#[inline(never)]
pub unsafe extern "C" fn it_80275390(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x7835AD07u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80275390");
    melee_core::referee_native!(it_80275390, [R(item_gobj, "HSD_GObj")], v, it_80275390(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).owner = null_mut();
    ext::it_8026B3A8(item_gobj);
}

// ---- folded from helpers.rs (consolidation steps 21/22) ----
/// `it_80275158_fp` (it_2725.c). `common` is the C global `it_804D6D28` (ItemCommonData), passed
/// in until the item globals exist natively.
pub fn it_80275158_fp(ip: &mut Item, lifetime: f32, common: &ItemCommonData) {
    melee_core::ct!("it_80275158_fp");
    ip.xD44_lifeTimer = lifetime;
    ip.xD48_halfLifeTimer = lifetime * common.x4C_float;
}

// ---- folded from item.rs (consolidation steps 21/22) ----
/// `it_80274F28` (it_2725.c).
pub fn it_80274f28(ip: &mut Item, arg1: i8, arg2: Option<unsafe extern "C" fn(*mut HSD_GObj)>,
    arg3: Option<unsafe extern "C" fn(*mut HSD_GObj, *mut HSD_GObj)>) {
    melee_core::ct!("it_80274f28");
    melee_core::referee_native!(it_80274F28, [R(ip as *const _ as *mut u8, "Item"), I(arg1), R(arg2.map_or(core::ptr::null_mut(), |f| f as *mut u8), ""), R(arg3.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_80274f28(ip, arg1, arg2, arg3)); // referee: entry hook (gen_entry_hooks.py)
    // SAFETY: UnkFlagStruct is a union of a byte and its bit view; both are plain bits.
    unsafe { ip.xDD0_flag.x0.set_b5(1) };
    ip.xD08 = arg1 as u8;
    ip.grab_dealt = arg2;
    ip.grabbed_for_victim = arg3;
}

// ---- folded from itkinds11.rs (consolidation steps 21/22) ----
// ---- it_2725.c -------------------------------------------------------------------------

/// `it_80272CC0`: bone `idx` of the item model: from the dynamic bone table when the model
/// describes bones, else the `idx`-th first child down from the root JObj.
/// # Safety
/// `gobj` is a live item GObj; its article data / model desc (and the bone table when used) valid.
pub unsafe fn it_80272cc0(gobj: *mut HSD_GObj, mut idx: i32) -> *mut HSD_JObj {
    melee_core::ct!("it_80272cc0");
    melee_core::referee_native!(it_80272CC0, [R(gobj, "HSD_GObj"), I(idx)], p, it_80272cc0(gobj, idx)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(gobj);
    let mut jobj = jobj_of_itkinds11(gobj);
    if (*(*ip.xC4_article_data).x10_modelDesc).x4_bone_count != 0 {
        return (*ip.xBBC_dynamicBoneTable).bones[idx as usize];
    }
    if idx != 0 {
        while idx > 0 {
            jobj = child(jobj);
            idx -= 1;
        }
    }
    jobj
}

/// `it_80274990_fp`: the model's spin angle: descend `(xC_bit_field >> 6) & 3` children, then read
/// rotation z / x / y by `xDC8_word.flags.x17` (0 / 1 / other).
/// # Safety
/// As `it_80272CC0`; the JObj reached must be non-null (the C asserts).
pub unsafe fn it_80274990_fp(gobj: *mut HSD_GObj) -> f32 {
    melee_core::ct!("it_80274990_fp");
    let ip = item(gobj);
    let mut j = jobj_of_itkinds11(gobj);
    let bit_chk = ((*(*ip.xC4_article_data).x10_modelDesc).xC_bit_field as u32 >> 6) & 3;
    let mut n = bit_chk as i32;
    while n > 0 {
        j = if j.is_null() { core::ptr::null_mut() } else { (*j).child };
        n -= 1;
    }
    let j = &*j;
    match ip.xDC8_word.flags.x17() {
        0 => j.rotate.z,
        1 => j.rotate.x,
        _ => j.rotate.y,
    }
}

// ---- folded from itkinds12.rs (consolidation steps 21/22) ----
// ---- it_2725.c -------------------------------------------------------------------------

/// `it_80272C90`: the model's bone-attach bone (`it_80272CC0(gobj, x8_bone_attach_id)`).
/// # Safety
/// As `it_80272CC0`.
pub unsafe fn it_80272c90(gobj: *mut HSD_GObj) -> *mut HSD_JObj {
    melee_core::ct!("it_80272c90");
    melee_core::referee_native!(it_80272C90, [R(gobj, "HSD_GObj")], p, it_80272c90(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let id = (*(*item_itkinds12(gobj).xC4_article_data).x10_modelDesc).x8_bone_attach_id;
    it_80272cc0_itkinds12(gobj, id)
}

/// `it_802746F8`: descend `(xC_bit_field >> 6) & 3` first children from the root JObj
/// (NULL-safe).
/// # Safety
/// `gobj` is a live item_itkinds12 GObj; its article data / model desc valid; reached JObjs valid or NULL.
pub unsafe fn it_802746f8(gobj: *mut HSD_GObj) -> *mut HSD_JObj {
    melee_core::ct!("it_802746f8");
    melee_core::referee_native!(it_802746F8, [R(gobj, "HSD_GObj")], p, it_802746f8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let mut j = (*gobj).hsd_obj as *mut HSD_JObj;
    let bit_chk = ((*(*item_itkinds12(gobj).xC4_article_data).x10_modelDesc).xC_bit_field as u32 >> 6) & 3;
    let mut n = bit_chk as i32;
    while n > 0 {
        j = if j.is_null() { core::ptr::null_mut() } else { (*j).child };
        n -= 1;
    }
    j
}

/// `it_80274ED8`: `it_804D6D0C++`.
pub fn it_80274ed8(it_804d6d0c: &mut i32) {
    melee_core::ct!("it_80274ed8");
    melee_core::referee_native!(it_80274ED8, [P(it_804d6d0c as *const _ as *const u8, 4)], v, it_80274ed8(it_804d6d0c)); // referee: entry hook (gen_entry_hooks.py)
    *it_804d6d0c = it_804d6d0c.wrapping_add(1);
}

/// `it_80274EE8`: `it_804D6D08++`.
pub fn it_80274ee8(it_804d6d08: &mut i32) {
    melee_core::ct!("it_80274ee8");
    melee_core::referee_native!(it_80274EE8, [P(it_804d6d08 as *const _ as *const u8, 4)], v, it_80274ee8(it_804d6d08)); // referee: entry hook (gen_entry_hooks.py)
    *it_804d6d08 = it_804d6d08.wrapping_add(1);
}

/// `it_80274F28`: set the grab callbacks (`xDD0_flag.b5`, `xD08`, `grab_dealt`,
/// `grabbed_for_victim`).
pub fn it_80274f28_fp(ip: &mut Item, arg1: i8, arg2: HSD_GObjEvent, arg3: HSD_GObjInteraction) {
    melee_core::ct!("it_80274f28_fp");
    // SAFETY: the flag union is a plain byte.
    unsafe { ip.xDD0_flag.x0.set_b5(1) };
    ip.xD08 = arg1 as u8;
    ip.grab_dealt = arg2;
    ip.grabbed_for_victim = arg3;
}

// ---- folded from itkinds14.rs (consolidation steps 21/22) ----
// ---- it_2725.c --------------------------------------------------------------------------

/// `get_bone_by_id_fp` (static inline): as `it_80272CC0` (bone table when the model has bones,
/// else `bone_id` NULL-safe child steps from the root JObj).
/// # Safety
/// As `it_80272CC0`.
pub unsafe fn get_bone_by_id_fp(gobj: *mut HSD_GObj, mut bone_id: i32) -> *mut HSD_JObj {
    melee_core::ct!("get_bone_by_id_fp");
    let ip = &*((*gobj).user_data as *mut Item);
    let mut jobj = (*gobj).hsd_obj as *mut HSD_JObj;
    if (*(*ip.xC4_article_data).x10_modelDesc).x4_bone_count != 0 {
        jobj = (*ip.xBBC_dynamicBoneTable).bones[bone_id as usize];
    } else if bone_id != 0 {
        while bone_id > 0 {
            bone_id -= 1;
            jobj = if jobj.is_null() { null_mut() } else { (*jobj).child };
        }
        // C's `while (bone_id-- > 0)` leaves bone_id at -1; unused after.
    }
    jobj
}

// ---- folded from itlib.rs (consolidation steps 21/22) ----
// ---- it_2725.c -------------------------------------------------------------------------

/// `it_80273030_fp`: bounce back (`vel = -vel * xC70`, turn around, reset the life timer).
pub fn it_80273030_fp(ip: &mut Item) -> bool {
    melee_core::ct!("it_80273030_fp");
    ip.x40_vel.x = -ip.x40_vel.x * ip.xC70;
    ip.x40_vel.y = -ip.x40_vel.y * ip.xC70;
    ip.facing_dir = -ip.facing_dir;
    ip.xD44_lifeTimer = ip.xD48_halfLifeTimer;
    false
}

/// `it_80273130_fp`: count the life timer down; true when it ran out.
pub fn it_80273130_fp(ip: &mut Item) -> bool {
    melee_core::ct!("it_80273130_fp");
    ip.xD44_lifeTimer -= 1.0;
    ip.xD44_lifeTimer <= 0.0
}

/// `it_8027346C`.
pub fn it_8027346c(ip: &mut Item) {
    melee_core::ct!("it_8027346c");
    melee_core::referee_native!(it_8027346C, [R(ip as *const _ as *mut u8, "Item")], v, it_8027346c(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.x64_vec_unk2 = GcVec { x: 0.0, y: 0.0, z: 0.0 };
}

/// `it_80273484_fp`.
pub fn it_80273484_fp(ip: &mut Item) {
    melee_core::ct!("it_80273484_fp");
    ip.x58_vec_unk = GcVec { x: 0.0, y: 0.0, z: 0.0 };
}

/// `it_8027349C`.
pub fn it_8027349c(ip: &mut Item) {
    melee_core::ct!("it_8027349c");
    melee_core::referee_native!(it_8027349C, [R(ip as *const _ as *mut u8, "Item")], v, it_8027349c(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.x70_nudge = GcVec { x: 0.0, y: 0.0, z: 0.0 };
}

/// `it_802734B4`.
pub fn it_802734b4(ip: &mut Item) {
    melee_core::ct!("it_802734b4");
    melee_core::referee_native!(it_802734B4, [R(ip as *const _ as *mut u8, "Item")], v, it_802734b4(ip)); // referee: entry hook (gen_entry_hooks.py)
    let z = GcVec { x: 0.0, y: 0.0, z: 0.0 };
    ip.x7C = z;
    ip.x88 = z;
    ip.x94 = z;
    ip.xA0 = z;
    ip.xAC_unk.x = 0.0;
    ip.xAC_unk.z = 0.0;
    ip.xAC_unk.y = 1.0;
}

/// `it_80274C60`: `xDC8_word.flags.xC = 0`.
pub fn it_80274c60(ip: &mut Item) {
    melee_core::ct!("it_80274c60");
    melee_core::referee_native!(it_80274C60, [R(ip as *const _ as *mut u8, "Item")], v, it_80274c60(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDC8_word.flags.set_xC(0);
}

/// `it_80274C78`: `xDC8_word.flags.xC`.
pub fn it_80274c78(ip: &Item) -> bool {
    melee_core::ct!("it_80274c78");
    melee_core::referee_native!(it_80274C78, [R(ip as *const _ as *mut u8, "Item")], i, it_80274c78(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDC8_word.flags.xC() != 0
}

/// `it_80274C88`.
pub fn it_80274c88(ip: &mut Item) {
    melee_core::ct!("it_80274c88");
    melee_core::referee_native!(it_80274C88, [R(ip as *const _ as *mut u8, "Item")], v, it_80274c88(ip)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        ip.xDD0_flag.x0.set_b0(0);
        ip.xDAA.xDAA_flag.x0.set_b3(0);
    }
}

/// `it_80274D6C`: the `xB54.x8` box from the ECB (`z = right.y + pos.y + top.y`, left to right).
pub fn it_80274d6c(ip: &mut Item) {
    melee_core::ct!("it_80274d6c");
    melee_core::referee_native!(it_80274D6C, [R(ip as *const _ as *mut u8, "Item")], v, it_80274d6c(ip)); // referee: entry hook (gen_entry_hooks.py)
    let ecb = &ip.x378_itemColl.ecb;
    let (right_x, right_y, left_x, top_y) = (ecb.right.x, ecb.right.y, ecb.left.x, ecb.top.y);
    ip.xB54.x8.y = right_x + ip.pos.x;
    ip.xB54.x8.x = left_x + ip.pos.x;
    ip.xB54.x8.z = right_y + ip.pos.y + top_y;
}

/// `it_80274DAC`: clear `xB54.unk_x/y`, then `it_80274D6C`'s body (inlined in the C).
pub fn it_80274dac(ip: &mut Item) {
    melee_core::ct!("it_80274dac");
    melee_core::referee_native!(it_80274DAC, [R(ip as *const _ as *mut u8, "Item")], v, it_80274dac(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xB54.unk_x = 0.0;
    ip.xB54.unk_y = 0.0;
    it_80274d6c(ip);
}

/// `it_80274DFC`: scale `xBCC` and the grab range by `scl`.
pub fn it_80274dfc(ip: &mut Item) {
    melee_core::ct!("it_80274dfc");
    melee_core::referee_native!(it_80274DFC, [R(ip as *const _ as *mut u8, "Item")], v, it_80274dfc(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xBCC_unk.x *= ip.scl;
    ip.xBCC_unk.y *= ip.scl;
    ip.xBD4_grabRange.x *= ip.scl;
    ip.xBD4_grabRange.y *= ip.scl;
}

/// `it_80274E44`: scale `xBEC` and `xBDC` by `scl`.
pub fn it_80274e44(ip: &mut Item) {
    melee_core::ct!("it_80274e44");
    melee_core::referee_native!(it_80274E44, [R(ip as *const _ as *mut u8, "Item")], v, it_80274e44(ip)); // referee: entry hook (gen_entry_hooks.py)
    let s = ip.scl;
    ip.xBEC.top *= s;
    ip.xBEC.bottom *= s;
    ip.xBEC.right *= s;
    ip.xBEC.left *= s;
    ip.xBDC.top *= s;
    ip.xBDC.bottom *= s;
    ip.xBDC.right *= s;
    ip.xBDC.left *= s;
}

/// `it_80274ECC`: `xD09 = arg1` (C `bool` stored to a `u8`).
pub fn it_80274ecc(ip: &mut Item, arg1: i32) {
    melee_core::ct!("it_80274ecc");
    melee_core::referee_native!(it_80274ECC, [R(ip as *const _ as *mut u8, "Item"), I(arg1)], v, it_80274ecc(ip, arg1)); // referee: entry hook (gen_entry_hooks.py)
    ip.xD09 = arg1 as u8;
}

/// `it_80274EF8`: `xDC8_word.flags.x2 = 0`.
pub fn it_80274ef8(ip: &mut Item) {
    melee_core::ct!("it_80274ef8");
    melee_core::referee_native!(it_80274EF8, [R(ip as *const _ as *mut u8, "Item")], v, it_80274ef8(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDC8_word.flags.set_x2(0);
}

/// `it_80274F10`: `xDC8_word.flags.x2 = 1`.
pub fn it_80274f10(ip: &mut Item) {
    melee_core::ct!("it_80274f10");
    melee_core::referee_native!(it_80274F10, [R(ip as *const _ as *mut u8, "Item")], v, it_80274f10(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDC8_word.flags.set_x2(1);
}

/// `it_802750E8`: `xDC0 & mask`. The C return type `bool` is `int` in this codebase
/// (src/MSL/stdbool.h), so the masked bits are returned, not 0/1.
pub fn it_802750e8(ip: &Item, mask: i32) -> i32 {
    melee_core::ct!("it_802750e8");
    melee_core::referee_native!(it_802750E8, [R(ip as *const _ as *mut u8, "Item"), I(mask)], i, it_802750e8(ip, mask)); // referee: entry hook (gen_entry_hooks.py)
    (ip.xDC0 & mask as u32) as i32
}

/// `it_802751D8` (same body as `it_80273130_fp`).
pub fn it_802751d8(ip: &mut Item) -> bool {
    melee_core::ct!("it_802751d8");
    melee_core::referee_native!(it_802751D8, [R(ip as *const _ as *mut u8, "Item")], i, it_802751d8(ip)); // referee: entry hook (gen_entry_hooks.py)
    ip.xD44_lifeTimer -= 1.0;
    ip.xD44_lifeTimer <= 0.0
}

/// `it_80275210_fp`: `xDC8_word.flags.x1C = 1`.
pub fn it_80275210_fp(ip: &mut Item) {
    melee_core::ct!("it_80275210_fp");
    ip.xDC8_word.flags.set_x1C(1);
}

/// `it_80275228_fp`: `xDC8_word.flags.x1C = 0`.
pub fn it_80275228_fp(ip: &mut Item) {
    melee_core::ct!("it_80275228_fp");
    ip.xDC8_word.flags.set_x1C(0);
}

/// `it_80275240_fp`: `xDC8_word.flags.x1E = 0`.
pub fn it_80275240_fp(ip: &mut Item) {
    melee_core::ct!("it_80275240_fp");
    ip.xDC8_word.flags.set_x1E(0);
}

/// `it_80275258_fp`: `xDD0_flag.b4 = 0`.
pub fn it_80275258_fp(ip: &mut Item) {
    melee_core::ct!("it_80275258_fp");
    unsafe { ip.xDD0_flag.x0.set_b4(0) }
}

/// `it_80275270_fp`: `xDD0_flag.b4 = 1`.
pub fn it_80275270_fp(ip: &mut Item) {
    melee_core::ct!("it_80275270_fp");
    unsafe { ip.xDD0_flag.x0.set_b4(1) }
}

/// `it_802753BC`: reset the damage counters, `xC9C = arg1`.
pub fn it_802753bc(ip: &mut Item, arg1: i16) {
    melee_core::ct!("it_802753bc");
    melee_core::referee_native!(it_802753BC, [R(ip as *const _ as *mut u8, "Item"), I(arg1)], v, it_802753bc(ip, arg1)); // referee: entry hook (gen_entry_hooks.py)
    ip.xC94 = 0;
    ip.xC9C = arg1 as i32;
    ip.xCA0 = 0;
    ip.xCA4 = 0;
}

// ---- folded from itlib3.rs (consolidation steps 21/22) ----
// ---- it_2725.c -------------------------------------------------------------------------

/// `it_80272818_fp`: the fighter stored in the article's special attributes.
/// # Safety
/// `ip.xC4_article_data` and its `x4_specialAttributes` must be valid.
pub unsafe fn it_80272818_fp(ip: &Item) -> *mut Fighter {
    melee_core::ct!("it_80272818_fp");
    (*((*ip.xC4_article_data).x4_specialAttributes as *mut it_2728_DatAttrs)).fighter
}

/// `it_80272828_fp`: the last item GObj of `kind` in the item p-link list starting at `head`.
/// # Safety
/// `head` must start a valid `next`-linked GObj list whose user data are Items.
pub unsafe fn it_80272828_fp(head: *mut HSD_GObj, kind: ItemKind) -> *mut HSD_GObj {
    melee_core::ct!("it_80272828_fp");
    let mut ret = null_mut_itlib3();
    let mut cur = head;
    while !cur.is_null() {
        if (*((*cur).user_data as *mut Item)).kind == kind {
            ret = cur;
        }
        cur = (*cur).next;
    }
    ret
}

/// `it_80272860_fp`: apply `arg1` to `vel.y` unless moving against it at `|vel.y| >= arg2`.
pub fn it_80272860_fp(ip: &mut Item, arg1: f32, arg2: f32) {
    melee_core::ct!("it_80272860_fp");
    let r0 = if arg1 < 0.0 { -1 } else { 1 };
    let mut f3 = ip.x40_vel.y;
    let r3 = if f3 < 0.0 { -1 } else { 1 };
    if r3 != r0 {
        if f3 < 0.0 {
            f3 = -f3;
        }
        if f3 < arg2 {
            ip.x40_vel.y -= arg1;
        }
        return;
    }
    ip.x40_vel.y -= arg1;
}

/// `it_80272D1C`: `gobj` is non-null and of the item class.
/// # Safety
/// `gobj` must be null or valid.
pub unsafe fn it_80272d1c(gobj: *const HSD_GObj) -> bool {
    melee_core::ct!("it_80272d1c");
    melee_core::referee_native!(it_80272D1C, [R(gobj, "HSD_GObj")], i, it_80272d1c(gobj)); // referee: entry hook (gen_entry_hooks.py)
    !gobj.is_null() && (*gobj).classifier as i32 == HSD_GOBJ_CLASS_ITEM
}

/// `it_80273500_fp`: set the velocity, then the four `it_8027346C`.. resets.
pub fn it_80273500_fp(ip: &mut Item, vel: &GcVec) {
    melee_core::ct!("it_80273500_fp");
    ip.x40_vel.x = vel.x;
    ip.x40_vel.y = vel.y;
    ip.x40_vel.z = vel.z;
    it_8027346c_itlib3(ip);
    it_80273484_itlib3(ip);
    it_8027349c_itlib3(ip);
    it_802734b4_itlib3(ip);
}

/// `it_80274658_fp`: spin speed from `spin_spd` and an angle in degrees; returns the sign of vel.x.
/// No fused site (`0.01f * spin * (k * arg1)` is three products).
pub fn it_80274658_fp(ip: &mut Item, arg1: f32) -> i32 {
    melee_core::ct!("it_80274658_fp");
    let mut s2 = 0.0f32;
    let s1 = ip.spin_spd;
    if s1 != s2 {
        s2 = 0.01f32 * s1 * (0.017453292f32 * arg1);
    }
    ip.xD3C_spinSpeed = s2;
    let d1 = if ip.facing_dir < 0.0 { -1 } else { 1 };
    let d2 = if ip.x40_vel.x < 0.0 { -1 } else { 1 };
    if d2 != d1 {
        ip.xD3C_spinSpeed = -ip.xD3C_spinSpeed;
    }
    if ip.xDC8_word.flags.x19() != 1 {
        ip.xD3C_spinSpeed *= -ip.facing_dir;
    }
    d2
}

/// `it_80274D04`: ECB centre minus the previous ECB centre (x, y).
pub fn it_80274d04(ip: &Item, out: &mut lb_80014638_arg1_t) {
    melee_core::ct!("it_80274d04");
    melee_core::referee_native!(it_80274D04, [R(ip as *const _ as *mut u8, "Item"), R(out as *const _ as *mut u8, "lb_80014638_arg1_t")], v, it_80274d04(ip, out)); // referee: entry hook (gen_entry_hooks.py)
    let mut a = GcVec { x: 0.0, y: 0.0, z: 0.0 };
    let mut b = GcVec { x: 0.0, y: 0.0, z: 0.0 };
    it_8026bb88(ip, &mut a);
    it_8026bbcc(ip, &mut b);
    out.unk_x = a.x - b.x;
    out.unk_y = a.y - b.y;
}

/// `it_80275174_fp`: `xD48_halfLifeTimer = lifetime * x4C`.
pub fn it_80275174_fp(ip: &mut Item, lifetime: f32, common: &ItemCommonData) {
    melee_core::ct!("it_80275174_fp");
    ip.xD48_halfLifeTimer = lifetime * common.x4C_float;
}

/// `it_80275328_fp`: initialise an `ItemLink` owned by `gobj` (`coll_data` is left untouched).
pub fn it_80275328_fp(gobj: *mut HSD_GObj, link: &mut ItemLink) {
    melee_core::ct!("it_80275328_fp");
    link.prev = null_mut_itlib3();
    link.next = null_mut_itlib3();
    link.vel = GcVec { x: 0.0, y: 0.0, z: 0.0 };
    link.pos = GcVec { x: 0.0, y: 0.0, z: 0.0 };
    link.x20 = GcVec { x: 0.0, y: 0.0, z: 0.0 };
    link.set_x2C_b0(0);
    link.set_x2C_b1(0);
    link.set_x2C_b2(0);
    link.x1CC = 0;
    link.gobj = gobj;
    link.jobj = null_mut_itlib3();
}

/// `it_80275390_fp`: drop the owner, then `it_8026B3A8`.
pub fn it_80275390_fp(ip: &mut Item) {
    melee_core::ct!("it_80275390_fp");
    ip.owner = null_mut_itlib3();
    it_8026b3a8(ip);
}
