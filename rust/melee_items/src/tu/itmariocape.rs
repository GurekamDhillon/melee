//! Port of src/melee/it/kinds/itmariocape.c: Mario's cape (logic table 41; `it_803F70F8`). `xDAC_itcmd_var0` /
//! `xDB0_itcmd_var1` are the event-script "spawn effect" flags. Callees of unported TUs go through `ext`
//! (unset: panics "TODO"). Checked against the C (whole TU, shipping contraction) by
//! tests/kinds_itmariocape.rs.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_imports, unused_variables, unused_mut, dead_code)]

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

use super::kinds_inl::*;

// BEGIN GENERATED EXT (rust/melee_items/gen/kinds/gen_tu.py; the callees of the C TU)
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
    fn efAsync_Spawn(a0: *mut HSD_GObj, a1: *mut c_void, a2: u32, a3: u32, a4: *mut HSD_JObj);
    fn ftLib_GetGroundAir(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::ftlib::ftLib_GetGroundAir(a0) };
    fn ftMr_SpecialS_CheckItemCapeRemove(a0: *mut HSD_GObj) -> i32;
    fn ftMr_SpecialS_Reset(a0: *mut HSD_GObj);
    fn it_8026B724(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b724(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B73C(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b73c(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B894(a0: *mut HSD_GObj, a1: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_8026b894(&mut *((*a0).user_data as *mut Item), a1) as _ };
    fn it_80274574(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_80274574(a0) };
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
    }
    // Data defined in other TUs (the tests set them).
}
// END GENERATED EXT

/// `ItemStateTable it_803F70F8[]`
pub static mut it_803F70F8: [ItemStateTable; 2] = [
    st_row(0, pred_b!(itMariocape_UnkMotion1_Anim), None, None),
    st_row(1, pred_b!(itMariocape_UnkMotion1_Anim), None, None),
];

/// `Item_InitSpawnPosition` (it/kinds/inlines.h, static inline)
#[inline]
unsafe fn Item_InitSpawnPosition(spawn: *mut SpawnItem, pos: *mut Vec3, on_plane: bool) {
    (*spawn).prev_pos = *pos;
    if on_plane {
        (*spawn).prev_pos.z = 0.0;
    }
    (*spawn).pos = (*spawn).prev_pos;
}

/// `Item_InitSpawnCommonFields` (it/kinds/inlines.h, static inline)
#[inline]
unsafe fn Item_InitSpawnCommonFields(spawn: *mut SpawnItem, parent: *mut HSD_GObj, facing_dir: f32, initial_collision: bool) {
    (*spawn).facing_dir = facing_dir;
    (*spawn).x3C_damage = 0;
    (*spawn).vel.z = 0.0;
    (*spawn).vel.y = 0.0;
    (*spawn).vel.x = 0.0;
    (*spawn).x0_parent_gobj = parent;
    (*spawn).x4_parent_gobj2 = (*spawn).x0_parent_gobj;
    (*spawn).x44_flag.x0.set_b0(initial_collision as u8);
    (*spawn).x40 = 0;
}

/// `Item_AttachToParent` (it/kinds/inlines.h, static inline)
#[inline]
unsafe fn Item_AttachToParent(item_gobj: *mut Item_GObj, parent: *mut HSD_GObj, part: Fighter_Part) -> *mut Item_GObj {
    ext::Item_8026AB54(item_gobj, parent, part);
    ext::db_80225DD8(item_gobj, parent);
    item_gobj
}

/// 2B2560
#[inline(never)]
pub unsafe extern "C" fn it_802B2560(
    parent_gobj: *mut Fighter_GObj,
    facing_dir: f32,
    pos: *mut Vec3,
    part: Fighter_Part,
    kind: ItemKind,
) -> *mut Item_GObj {
    core::hint::black_box(0x90F9E462u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2560");
    melee_core::referee_native!(it_802B2560, [R(parent_gobj, "HSD_GObj"), F(facing_dir), P(pos, 12), I(part), I(kind)], p, it_802B2560(parent_gobj, facing_dir, pos, part, kind)); // referee: entry hook (gen_entry_hooks.py)
    let mut spawn: SpawnItem = core::mem::zeroed();
    spawn.kind = kind;
    Item_InitSpawnPosition(&mut spawn, pos, false);
    Item_InitSpawnCommonFields(&mut spawn, parent_gobj, facing_dir, true);

    let gobj = ext::Item_80268B18(&mut spawn);
    if !gobj.is_null() {
        return Item_AttachToParent(gobj, parent_gobj, part);
    }
    null_mut()
}

#[inline(never)]
pub unsafe extern "C" fn itMarioCape_Logic41_Destroyed(gobj: *mut Item_GObj) {
    core::hint::black_box(0x6CC4B401u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itMarioCape_Logic41_Destroyed");
    let ip = GET_ITEM(gobj);
    if !(*ip).owner.is_null() {
        ext::ftMr_SpecialS_Reset((*ip).owner);
    }
}

/// 2B2674
#[inline(never)]
pub unsafe extern "C" fn it_802B2674(gobj: *mut Item_GObj) {
    core::hint::black_box(0xE3FACAAEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2674");
    melee_core::referee_native!(it_802B2674, [R(gobj, "HSD_GObj")], v, it_802B2674(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = GET_ITEM(gobj);
    if !ip.is_null() {
        if !(*ip).owner.is_null() {
            ext::ftMr_SpecialS_Reset((*ip).owner);
        }
        ext::Item_8026A8EC(gobj);
    }
}

/// 2B26C0
#[inline(never)]
pub unsafe extern "C" fn it_802B26C0(gobj: *mut Item_GObj) {
    core::hint::black_box(0x60CAFB6Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B26C0");
    melee_core::referee_native!(it_802B26C0, [R(gobj, "HSD_GObj")], v, it_802B26C0(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026B724(gobj);
}

/// 2B26E0
#[inline(never)]
pub unsafe extern "C" fn it_802B26E0(gobj: *mut Item_GObj) {
    core::hint::black_box(0x5CBBEA98u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B26E0");
    melee_core::referee_native!(it_802B26E0, [R(gobj, "HSD_GObj")], v, it_802B26E0(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026B73C(gobj);
}

#[inline(never)]
pub unsafe extern "C" fn it_2725_Logic41_PickedUp(gobj: *mut Item_GObj) {
    core::hint::black_box(0x57E077ABu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_2725_Logic41_PickedUp");
    let ip = GET_ITEM(gobj);
    (*ip).xDB0_itcmd_var1 = 0;
    (*ip).xDAC_itcmd_var0 = 0;
    if !(*ip).owner.is_null() {
        if ext::ftLib_GetGroundAir(gobj) != 1 {
            ext::Item_80268E5C(gobj, 0, ITEM_ANIM_UPDATE);
        } else {
            ext::Item_80268E5C(gobj, 1, ITEM_ANIM_UPDATE);
        }
        ext::Item_802694CC(gobj);
        ext::it_80274574(gobj);
    }
}

/// `inlineA0` (static)
pub unsafe extern "C" fn inlineA0(gobj: *mut Item_GObj) {
    melee_core::ct!("inlineA0");
    let ip = GET_ITEM(gobj);
    if (*ip).xDAC_itcmd_var0 != 0 {
        (*ip).xDAC_itcmd_var0 = 0;
        ext::efAsync_Spawn(
            gobj,
            &mut (*GET_ITEM(gobj)).xBC0 as *mut _ as *mut c_void,
            0,
            1149,
            (*(*ip).xBBC_dynamicBoneTable).bones[16],
        );
    }
    if (*ip).xDB0_itcmd_var1 != 0 {
        (*ip).xDB0_itcmd_var1 = 0;
        ext::efAsync_Spawn(
            gobj,
            &mut (*GET_ITEM(gobj)).xBC0 as *mut _ as *mut c_void,
            0,
            1150,
            (*(*ip).xBBC_dynamicBoneTable).bones[6],
        );
    }
}

/// `reset` (static inline)
#[inline]
unsafe fn reset(gobj: *mut Item_GObj) {
    melee_core::referee_native!(reset, [R(gobj, "HSD_GObj")], v, reset(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = GET_ITEM(gobj);
    if !(*ip).owner.is_null() {
        ext::ftMr_SpecialS_Reset((*ip).owner);
    }
}

#[inline(never)]
pub unsafe extern "C" fn itMariocape_UnkMotion1_Anim(gobj: *mut Item_GObj) -> bool {
    core::hint::black_box(0x50F17AB3u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itMariocape_UnkMotion1_Anim");
    melee_core::referee_native!(itMariocape_UnkMotion1_Anim, [R(gobj, "HSD_GObj")], i, itMariocape_UnkMotion1_Anim(gobj)); // referee: entry hook (gen_entry_hooks.py)
    inlineA0(gobj);
    let ip = GET_ITEM(gobj);
    let removed = if !(*ip).owner.is_null() {
        ext::ftMr_SpecialS_CheckItemCapeRemove((*ip).owner) != 0
    } else {
        true
    };
    if removed {
        reset(gobj);
        return true;
    }
    false
}

/// 2B2870
#[inline(never)]
pub unsafe extern "C" fn it_802B2870(gobj: *mut Item_GObj, ref_gobj: *mut Item_GObj) {
    core::hint::black_box(0xEF66BA24u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2870");
    ext::it_8026B894(gobj, ref_gobj);
}

// ---- folded from itfwd.rs (consolidation steps 21/22) ----
/// `it_802B26C0` (src/melee/it/kinds/itmariocape.c): `it_8026B724(..)`.
pub fn it_802b26c0(ip: &mut Item) {
    melee_core::ct!("it_802b26c0");
    melee_core::referee_native!(it_802B26C0, [R(ip as *const _ as *mut u8, "Item")], v, it_802b26c0(ip)); // referee: entry hook (gen_entry_hooks.py)
    it_8026b724(ip);
}

/// `it_802B26E0` (src/melee/it/kinds/itmariocape.c): `it_8026B73C(..)`.
pub fn it_802b26e0(ip: &mut Item) {
    melee_core::ct!("it_802b26e0");
    melee_core::referee_native!(it_802B26E0, [R(ip as *const _ as *mut u8, "Item")], v, it_802b26e0(ip)); // referee: entry hook (gen_entry_hooks.py)
    it_8026b73c(ip);
}

/// `it_802B2870` (src/melee/it/kinds/itmariocape.c): `it_8026B894(..)`.
pub fn it_802b2870(ip: &mut Item, ref_gobj: *mut HSD_GObj) {
    melee_core::ct!("it_802b2870");
    it_8026b894(ip, ref_gobj);
}
