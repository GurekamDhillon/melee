//! Native port of src/melee/it/kinds/itgamewatchfire.c (Game & Watch's torch item). Callees in other
//! TUs go through `ext` (TODO hooks). `bool` is the C `int`: callee results are tested as ints and
//! `true` is 1. Checked against the whole C TU (shipping contraction) by tests/tu_itgamewatchfire.rs.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_imports, unused_variables, unused_mut)]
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
    fn Item_8026AB54(a0: *mut HSD_GObj, a1: *mut HSD_GObj, a2: u32) => unsafe { crate::tu::item::Item_8026AB54(a0, a1, a2) };
    fn db_80225DD8(a0: *mut HSD_GObj, a1: *mut HSD_GObj) => unsafe { crate::tu::dbitem::db_80225DD8(a0, a1) };
    fn ftGw_AttackS4_ItemCheckTorchRemove(a0: *mut HSD_GObj) -> i32;
    fn ftGw_AttackS4_ItemTorchSetFlag(a0: *mut HSD_GObj);
    fn ftLib_IsChargingSmash(a0: *mut HSD_GObj) -> i32;
    fn it_8026B724(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b724(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B73C(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b73c(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B894(a0: *mut HSD_GObj, a1: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_8026b894(&mut *((*a0).user_data as *mut Item), a1) as _ };
    fn it_8026BB20(a0: *mut HSD_GObj) => unsafe { crate::tu::it_26B1::it_8026BB20(a0) };
    fn it_8026BB44(a0: *mut HSD_GObj) => unsafe { crate::tu::it_26B1::it_8026BB44(a0) };
    fn it_8027CE64(a0: *mut HSD_GObj, a1: *mut HSD_GObj, a2: *mut c_void) => unsafe { crate::tu::itzako::it_8027CE64(a0, a1, a2) };
    fn lb_8000BA0C(a0: *mut HSD_JObj, a1: f32) => unsafe { melee_runtime::tu::lb_00B0::lb_8000BA0C(a0, a1) };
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

/// `Item_AttachToParent` (it/kinds/inlines.h, static inline).
#[inline]
unsafe fn Item_AttachToParent(item_gobj: *mut HSD_GObj, parent: *mut HSD_GObj, part: Fighter_Part) -> *mut HSD_GObj {
    ext::Item_8026AB54(item_gobj, parent, part);
    ext::db_80225DD8(item_gobj, parent);
    item_gobj
}

/// `Item_AttachGameWatchArticle` (it/kinds/inlines.h, static inline).
#[inline]
unsafe fn Item_AttachGameWatchArticle(parent: *mut HSD_GObj, part: Fighter_Part, item_gobj: *mut HSD_GObj, attributes: *mut *mut c_void) {
    Item_AttachToParent(item_gobj, parent, part);
    ext::it_8027CE64(item_gobj, parent, *attributes);
}

/// `ItemStateTable it_803F78E8[]`
pub static mut it_803F78E8: [ItemStateTable; 1] = [
    ItemStateTable { anim_id: 0, animated: Some(itGamewatchFire_Motion0_Anim), physics_updated: None, collided: None },
];

/// `HSD_GObj* itGamewatchFire_Spawn(HSD_GObj*, Vec3*, Fighter_Part, float)`
#[inline(never)]
pub unsafe extern "C" fn itGamewatchFire_Spawn(parent: *mut HSD_GObj, pos: *mut Vec, part: Fighter_Part, dir: f32) -> *mut HSD_GObj {
    core::hint::black_box(0x79787F23u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGamewatchFire_Spawn");
    melee_core::referee_native!(itGamewatchFire_Spawn, [R(parent, "HSD_GObj"), P(pos, 12), I(part), F(dir)], p, itGamewatchFire_Spawn(parent, pos, part, dir)); // referee: entry hook (gen_entry_hooks.py)
    let mut spawn: SpawnItem = core::mem::zeroed();
    spawn.kind = It_Kind_GameWatch_Fire;
    Item_InitSpawnPosition(&mut spawn, pos, false);
    Item_InitSpawnCommonFields(&mut spawn, parent, dir, true);
    let result = ext::Item_80268B18(&mut spawn);
    if !result.is_null() {
        let item = GET_ITEM(result);
        let attr = special_attributes(item);
        Item_AttachGameWatchArticle(parent, part, result, attr);
        return result;
    }
    null_mut()
}

#[inline(never)]
pub unsafe extern "C" fn itGamewatchFire_Destroyed(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x5C7BA8EFu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGamewatchFire_Destroyed");
    let item = GET_ITEM(item_gobj);
    if !(*item).owner.is_null() {
        ext::ftGw_AttackS4_ItemTorchSetFlag((*item).owner);
    }
}

#[inline(never)]
pub unsafe extern "C" fn itGamewatchFire_802C6A2C(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x59883A01u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGamewatchFire_802C6A2C");
    melee_core::referee_native!(itGamewatchFire_802C6A2C, [R(item_gobj, "HSD_GObj")], v, itGamewatchFire_802C6A2C(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = GET_ITEM(item_gobj);
    if !item.is_null() {
        itGamewatchFire_Destroyed(item_gobj);
        ext::Item_8026A8EC(item_gobj);
    }
}

#[inline(never)]
pub unsafe extern "C" fn itGamewatchFire_802C6A78(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x2C94BF1Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGamewatchFire_802C6A78");
    melee_core::referee_native!(itGamewatchFire_802C6A78, [R(item_gobj, "HSD_GObj")], v, itGamewatchFire_802C6A78(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026B724(item_gobj);
}

#[inline(never)]
pub unsafe extern "C" fn itGamewatchFire_802C6A98(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0xA07BDDD3u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGamewatchFire_802C6A98");
    melee_core::referee_native!(itGamewatchFire_802C6A98, [R(item_gobj, "HSD_GObj")], v, itGamewatchFire_802C6A98(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026B73C(item_gobj);
}

#[inline(never)]
pub unsafe extern "C" fn itGamewatchFire_PickedUp(item_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x389D3051u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGamewatchFire_PickedUp");
    let item = GET_ITEM(item_gobj);
    (*item).xDB0_itcmd_var1 = 0;
    (*item).xDAC_itcmd_var0 = 0;
    ext::it_8026BB44(item_gobj);
    if !(*item).owner.is_null() {
        ext::Item_80268E5C(item_gobj, 0, ITEM_ANIM_UPDATE as u32);
        ext::Item_802694CC(item_gobj);
    }
}

/// `torchRemoveCheck` (static inline): the callee's raw int, or `true`.
#[inline]
pub unsafe fn torchRemoveCheck(gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("torchRemoveCheck");
    let item = GET_ITEM(gobj);
    if !(*item).owner.is_null() {
        return ext::ftGw_AttackS4_ItemCheckTorchRemove((*item).owner);
    }
    1
}

#[inline(never)]
pub unsafe extern "C" fn itGamewatchFire_Motion0_Anim(item_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x1E0B387Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGamewatchFire_Motion0_Anim");
    melee_core::referee_native!(itGamewatchFire_Motion0_Anim, [R(item_gobj, "HSD_GObj")], i, itGamewatchFire_Motion0_Anim(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = GET_ITEM(item_gobj);
    let jobj = (*item_gobj).hsd_obj as *mut HSD_JObj;
    if (*item).x5CC_currentAnimFrame == 3.0f32 {
        ext::it_8026BB20(item_gobj);
    }
    if torchRemoveCheck(item_gobj) != 0 {
        itGamewatchFire_Destroyed(item_gobj);
        return 1;
    }
    if !(*item).owner.is_null() {
        if ext::ftLib_IsChargingSmash((*item).owner) != 0 {
            if (*item).x5D0_animFrameSpeed != 0.0f32 {
                (*item).x5D0_animFrameSpeed = 0.0;
                ext::lb_8000BA0C(jobj, (*item).x5D0_animFrameSpeed);
            }
        } else if (*item).x5D0_animFrameSpeed != 1.0f32 {
            (*item).x5D0_animFrameSpeed = 1.0;
            ext::lb_8000BA0C(jobj, (*item).x5D0_animFrameSpeed);
        }
    }
    0
}

#[inline(never)]
pub unsafe extern "C" fn itGamewatchFire_EvtUnk(item_gobj: *mut HSD_GObj, ref_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x0AD86D7Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itGamewatchFire_EvtUnk");
    ext::it_8026B894(item_gobj, ref_gobj);
}
