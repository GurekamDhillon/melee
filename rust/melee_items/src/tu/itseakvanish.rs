//! Port of src/melee/it/kinds/itseakvanish.c: Sheik's vanish smoke item (logic table 42). Callees of unported
//! TUs go through `ext` (unset: panics "TODO"). Checked against the C (whole TU, shipping contraction) by
//! tests/kinds_itseakvanish.rs.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_imports, unused_mut, unused_variables, dead_code)]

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

// // BEGIN GENERATED EXT (rust/melee_items/gen/kinds/gen_tu.py; the callees of the C TU)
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
    fn db_80225DD8(a0: *mut HSD_GObj, a1: *mut HSD_GObj) => unsafe { crate::tu::dbitem::db_80225DD8(a0, a1) };
    fn it_8026B3A8(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b3a8(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B894(a0: *mut HSD_GObj, a1: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_8026b894(&mut *((*a0).user_data as *mut Item), a1) as _ };
    fn it_8026BB44(a0: *mut HSD_GObj) => unsafe { crate::tu::it_26B1::it_8026BB44(a0) };
    fn it_8026BD24(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026bd24(&mut *((*a0).user_data as *mut Item)) };
    fn it_8027518C(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_8027518C(a0) };
    fn it_802751D8(a0: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_802751d8(&mut *((*a0).user_data as *mut Item)) as _ };
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
    }
    // Data defined in other TUs (the tests set them).
}
// END GENERATED EXT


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


/// `ItemStateTable it_803F70B8[]`
pub static mut it_803F70B8: [ItemStateTable; 1] = [st_row(0, pred_b!(itSeakvanish_UnkMotion0_Anim), None, None)];

#[inline(never)]
pub unsafe extern "C" fn it_802B1C60(parent: *mut HSD_GObj, pos: *mut Vec3, dir: f32) -> *mut Item_GObj {
    core::hint::black_box(0xCF710C5Bu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B1C60");
    melee_core::referee_native!(it_802B1C60, [R(parent, "HSD_GObj"), P(pos, 12), F(dir)], p, it_802B1C60(parent, pos, dir)); // referee: entry hook (gen_entry_hooks.py)
    let mut spawn: SpawnItem = core::mem::zeroed();

    spawn.kind = It_Kind_Seak_Vanish;
    Item_InitSpawnPosition(&mut spawn, pos, false);
    Item_InitSpawnCommonFields(&mut spawn, parent, dir, true);
    let item_gobj = ext::Item_80268B18(&mut spawn);
    if !item_gobj.is_null() {
        it_802B1D40(item_gobj, parent);
        ext::db_80225DD8(item_gobj, parent);
        return item_gobj;
    }
    null_mut()
}

#[inline(never)]
pub unsafe extern "C" fn itSeakVanish_Logic42_DmgDealt(_item_gobj: *mut Item_GObj) -> bool {
    core::hint::black_box(0xB57DCA27u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itSeakVanish_Logic42_DmgDealt");
    false
}

#[inline(never)]
pub unsafe extern "C" fn it_802B1D40(item_gobj: *mut Item_GObj, owner: *mut HSD_GObj) {
    core::hint::black_box(0xDB30D164u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B1D40");
    melee_core::referee_native!(it_802B1D40, [R(item_gobj, "HSD_GObj"), R(owner, "HSD_GObj")], v, it_802B1D40(item_gobj, owner)); // referee: entry hook (gen_entry_hooks.py)
    let item = GET_ITEM(item_gobj);
    (*item).owner = owner;
    (*item).xD44_lifeTimer = 60.0;
    (*item).xDAC_itcmd_var0 = 0;
    ext::it_8026BB44(item_gobj);
    ext::it_8026B3A8(item_gobj);
    ext::it_8026BD24(item_gobj);
    ext::it_8027518C(item_gobj);
    ext::Item_80268E5C(item_gobj, 0, ITEM_ANIM_UPDATE);
}

#[inline(never)]
pub unsafe extern "C" fn itSeakvanish_UnkMotion0_Anim(item_gobj: *mut Item_GObj) -> bool {
    core::hint::black_box(0xE90BD5A6u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itSeakvanish_UnkMotion0_Anim");
    melee_core::referee_native!(itSeakvanish_UnkMotion0_Anim, [R(item_gobj, "HSD_GObj")], i, itSeakvanish_UnkMotion0_Anim(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_802751D8(item_gobj) != 0
}

#[inline(never)]
pub unsafe extern "C" fn it_802B1DCC(item_gobj: *mut Item_GObj, gobj: *mut HSD_GObj) {
    core::hint::black_box(0x05B8152Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B1DCC");
    ext::it_8026B894(item_gobj, gobj);
}

// ---- folded from itfwd.rs (consolidation steps 21/22) ----
/// `it_802B1DCC` (src/melee/it/kinds/itseakvanish.c): `it_8026B894(..)`.
pub fn it_802b1dcc(ip: &mut Item, ref_gobj: *mut HSD_GObj) {
    melee_core::ct!("it_802b1dcc");
    it_8026b894(ip, ref_gobj);
}
