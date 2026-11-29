//! Native port of src/melee/it/kinds/itgamewatchrescue.c (Game & Watch's Fire Rescue item). Callees in
//! other TUs go through `ext` (TODO hooks). `bool` is the C `int`: callee results are tested as ints and
//! `true` is 1. Checked against the whole C TU (shipping contraction) by tests/tu_itgamewatchrescue.rs.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_imports, unused_variables, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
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
use crate::itlib::it_8026b3a8;
#[allow(unused_imports)]
use crate::itlib::it_8026b724;
#[allow(unused_imports)]
use crate::itlib::it_8026b73c;
#[allow(unused_imports)]
use crate::itlib::it_8026b894;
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
use melee_types::*;

// BEGIN GENERATED EXT (rust/melee_world/gen/mtu/gen_tu.py; the callees of the C TU)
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
    fn Item_80268B18(a0: *mut SpawnItem) -> *mut HSD_GObj => unsafe { crate::tu::item::Item_80268B18(a0) };
    fn Item_80268E5C(a0: *mut HSD_GObj, a1: i32, a2: u32) => unsafe { crate::tu::item::Item_80268E5C(a0, a1, a2) };
    fn Item_802694CC(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_802694CC(a0) };
    fn Item_8026A8EC(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_8026A8EC(a0) };
    fn ftGw_SpecialHi_ItemCheckRescueRemove(a0: *mut HSD_GObj) -> i32;
    fn ftGw_SpecialHi_ItemRescueSetNULL(a0: *mut HSD_GObj);
    fn it_8026B724(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b724(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B73C(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b73c(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B894(a0: *mut HSD_GObj, a1: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_8026b894(&mut *((*a0).user_data as *mut Item), a1) as _ };
    fn it_8027CE64(a0: *mut HSD_GObj, a1: *mut HSD_GObj, a2: *mut c_void) => unsafe { crate::tu::itzako::it_8027CE64(a0, a1, a2) };
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
    }
    // Data defined in other TUs (the tests set them).
}
// END GENERATED EXT

#[inline]
unsafe fn GET_ITEM(g: *mut HSD_GObj) -> *mut Item {
    (*g).user_data as *mut Item
}

/// `Item_InitSpawnPosition` (it/kinds/inlines.h, static inline).
#[inline]
unsafe fn Item_InitSpawnPosition(spawn: *mut SpawnItem, pos: *mut Vec, on_plane: bool) {
    (*spawn).prev_pos = *pos;
    if on_plane {
        (*spawn).prev_pos.z = 0.0;
    }
    (*spawn).pos = (*spawn).prev_pos;
}

/// `Item_InitSpawnCommonFields` (it/kinds/inlines.h, static inline).
#[inline]
unsafe fn Item_InitSpawnCommonFields(spawn: *mut SpawnItem, parent: *mut HSD_GObj, facing_dir: f32, initial_collision: bool) {
    (*spawn).facing_dir = facing_dir;
    (*spawn).x3C_damage = 0;
    (*spawn).vel.x = 0.0;
    (*spawn).vel.y = 0.0;
    (*spawn).vel.z = 0.0;
    (*spawn).x0_parent_gobj = parent;
    (*spawn).x4_parent_gobj2 = (*spawn).x0_parent_gobj;
    (*spawn).x44_flag.x0.set_b0(initial_collision as u8);
    (*spawn).x40 = 0;
}

/// `void** attr = item->xC4_article_data->x4_specialAttributes`.
#[inline]
unsafe fn special_attributes(item: *mut Item) -> *mut *mut c_void {
    (*(*item).xC4_article_data).x4_specialAttributes as *mut *mut c_void
}

/// `Item_ClearCmdVars` (it/inlines.h, static inline).
#[inline]
unsafe fn Item_ClearCmdVars(ip: *mut Item) {
    (*ip).xDB8_itcmd_var3 = 0;
    (*ip).xDB4_itcmd_var2 = 0;
    (*ip).xDB0_itcmd_var1 = 0;
    (*ip).xDAC_itcmd_var0 = 0;
}

/// `ItemStateTable it_803F79C0[]`
pub static mut it_803F79C0: [ItemStateTable; 2] = [
    ItemStateTable { anim_id: 0, animated: Some(itGamewatchrescue_UnkMotion1_Anim), physics_updated: Some(itGamewatchrescue_UnkMotion1_Phys), collided: Some(itGamewatchrescue_UnkMotion1_Coll) },
    ItemStateTable { anim_id: 0, animated: Some(itGamewatchrescue_UnkMotion1_Anim), physics_updated: Some(itGamewatchrescue_UnkMotion1_Phys), collided: Some(itGamewatchrescue_UnkMotion1_Coll) },
];

/// `Item_GObj* it_802C8038(Item_GObj* parent, Vec3* arg1, s32 arg2, s32 arg3, f32 farg0, f32 farg1)`
#[inline(never)]
pub unsafe extern "C" fn it_802C8038(parent: *mut HSD_GObj, arg1: *mut Vec, arg2: i32, arg3: i32, farg0: f32, farg1: f32) -> *mut HSD_GObj {
    core::hint::black_box(0xBFCD93F8u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C8038");
    melee_core::referee_native!(it_802C8038, [R(parent, "HSD_GObj"), P(arg1, 12), I(arg2), I(arg3), F(farg0), F(farg1)], p, it_802C8038(parent, arg1, arg2, arg3, farg0, farg1)); // referee: entry hook (gen_entry_hooks.py)
    let result: *mut HSD_GObj;
    if !parent.is_null() {
        let mut spawn: SpawnItem = core::mem::zeroed();
        spawn.kind = It_Kind_GameWatch_Rescue;
        Item_InitSpawnPosition(&mut spawn, arg1, true);
        Item_InitSpawnCommonFields(&mut spawn, parent, farg0, false);
        result = ext::Item_80268B18(&mut spawn);
        if !result.is_null() {
            let temp_r6 = (*result).user_data as *mut Item;
            let tmp = special_attributes(temp_r6);
            Item_ClearCmdVars(temp_r6);
            (*temp_r6).xDCC_flag.set_b3(0);
            (*temp_r6).xDD4_itemVar.gamewatchrescue.xDD8 = parent;
            ext::it_8027CE64(result, parent, *tmp);
            it_802C8208(result, arg3);
        }
    } else {
        result = null_mut();
    }
    result
}

#[inline(never)]
pub unsafe extern "C" fn it_802C8158(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x600CB365u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C8158");
    melee_core::referee_native!(it_802C8158, [R(item_gobj, "HSD_GObj")], v, it_802C8158(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = GET_ITEM(item_gobj);
    if !item_gobj.is_null() && !item.is_null() {
        let temp_r3 = (*item).xDD4_itemVar.gamewatchrescue.xDD8;
        if !temp_r3.is_null() && (*item).owner == temp_r3 {
            ext::ftGw_SpecialHi_ItemRescueSetNULL(temp_r3);
        }
        (*item).xDD4_itemVar.gamewatchrescue.xDD8 = null_mut();
        (*item).owner = null_mut();
        ext::Item_8026A8EC(item_gobj);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_802C81C8(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xD3E04A63u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C81C8");
    melee_core::referee_native!(it_802C81C8, [R(item_gobj, "HSD_GObj")], v, it_802C81C8(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026B724(item_gobj);
}

#[inline(never)]
pub unsafe extern "C" fn it_802C81E8(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xDFE4DA75u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C81E8");
    melee_core::referee_native!(it_802C81E8, [R(item_gobj, "HSD_GObj")], v, it_802C81E8(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026B73C(item_gobj);
}

#[inline(never)]
pub unsafe extern "C" fn it_802C8208(hsd_gobj: *mut HSD_GObj, msid: enum_t) {
    core::hint::black_box(0x1F03B659u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C8208");
    melee_core::referee_native!(it_802C8208, [R(hsd_gobj, "HSD_GObj"), I(msid)], v, it_802C8208(hsd_gobj, msid)); // referee: entry hook (gen_entry_hooks.py)
    ext::Item_80268E5C(hsd_gobj, msid, ITEM_ANIM_UPDATE as u32);
    ext::Item_802694CC(hsd_gobj);
}

#[inline(never)]
pub unsafe extern "C" fn itGamewatchrescue_UnkMotion1_Anim(item_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x8A00AE91u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGamewatchrescue_UnkMotion1_Anim");
    melee_core::referee_native!(itGamewatchrescue_UnkMotion1_Anim, [R(item_gobj, "HSD_GObj")], i, itGamewatchrescue_UnkMotion1_Anim(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item1 = GET_ITEM(item_gobj);
    let temp_r3 = (*item1).xDD4_itemVar.gamewatchrescue.xDD8;
    if !temp_r3.is_null() {
        if ext::ftGw_SpecialHi_ItemCheckRescueRemove(temp_r3) == 1 {
            let item2 = GET_ITEM(item_gobj);
            if !item_gobj.is_null() && !item2.is_null() {
                let temp_r3_2 = (*item2).xDD4_itemVar.gamewatchrescue.xDD8;
                if !temp_r3_2.is_null() && (*item2).owner == temp_r3_2 {
                    ext::ftGw_SpecialHi_ItemRescueSetNULL(temp_r3_2);
                }
                (*item2).xDD4_itemVar.gamewatchrescue.xDD8 = null_mut();
                (*item2).owner = null_mut();
                ext::Item_8026A8EC(item_gobj);
            }
            if !item_gobj.is_null() {
                let temp_r3_3 = GET_ITEM(item_gobj);
                (*temp_r3_3).xDD4_itemVar.gamewatchrescue.xDD8 = null_mut();
                (*temp_r3_3).owner = null_mut();
            }
            return 1;
        }
        return 0;
    }
    if !item_gobj.is_null() && !item1.is_null() {
        // the C also tests `temp_r3 != NULL && item1->owner == temp_r3` here; temp_r3 is NULL on this path
        (*item1).xDD4_itemVar.gamewatchrescue.xDD8 = null_mut();
        (*item1).owner = null_mut();
        ext::Item_8026A8EC(item_gobj);
    }
    if !item_gobj.is_null() {
        let temp_r3_4 = GET_ITEM(item_gobj);
        (*temp_r3_4).xDD4_itemVar.gamewatchrescue.xDD8 = null_mut();
        (*temp_r3_4).owner = null_mut();
    }
    1
}

#[inline(never)]
pub unsafe extern "C" fn itGamewatchrescue_UnkMotion1_Phys(gobj: *mut HSD_GObj) { core::hint::black_box(0x51735B3Cu32); /* fn identity */ melee_core::ct!("itGamewatchrescue_UnkMotion1_Phys");}

#[inline(never)]
pub unsafe extern "C" fn itGamewatchrescue_UnkMotion1_Coll(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x5DF0C5B6u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGamewatchrescue_UnkMotion1_Coll");
    melee_core::referee_native!(itGamewatchrescue_UnkMotion1_Coll, [R(gobj, "HSD_GObj")], i, itGamewatchrescue_UnkMotion1_Coll(gobj)); // referee: entry hook (gen_entry_hooks.py)
    0
}

#[inline(never)]
pub unsafe extern "C" fn itGameWatchRescue_Logic81_EvtUnk(item_gobj1: *mut HSD_GObj, item_gobj2: *mut HSD_GObj) {
    core::hint::black_box(0xFA9EBB93u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGameWatchRescue_Logic81_EvtUnk");
    ext::it_8026B894(item_gobj1, item_gobj2);
}

// ---- folded from itfwd.rs (consolidation steps 21/22) ----
/// `it_802C81C8` (src/melee/it/kinds/itgamewatchrescue.c): `it_8026B724(..)`.
pub fn it_802c81c8(ip: &mut Item) {
    melee_core::ct!("it_802c81c8");
    melee_core::referee_native!(it_802C81C8, [R(ip as *const _ as *mut u8, "Item")], v, it_802c81c8(ip)); // referee: entry hook (gen_entry_hooks.py)
    it_8026b724(ip);
}

/// `it_802C81E8` (src/melee/it/kinds/itgamewatchrescue.c): `it_8026B73C(..)`.
pub fn it_802c81e8(ip: &mut Item) {
    melee_core::ct!("it_802c81e8");
    melee_core::referee_native!(it_802C81E8, [R(ip as *const _ as *mut u8, "Item")], v, it_802c81e8(ip)); // referee: entry hook (gen_entry_hooks.py)
    it_8026b73c(ip);
}
