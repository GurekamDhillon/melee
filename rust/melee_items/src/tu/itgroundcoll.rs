//! Port of src/melee/it/itgroundcoll.c: the item-vs-ground collision wrappers (each runs `it_80276214` and one
//! mpColl pass, copies the collision position back, then dispatches on the wall / ceiling / floor result bits) and
//! the landing helpers (`it_8026DDFC` throw/land counters, `it_8026DC24` rest check, `it_8026DD5C` landing).
//! `bool` is the MSL `int`, so results keep their full value where the C ORs them. Callees of other TUs go
//! through `ext`.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_imports, unused_mut, unused_assignments, clippy::missing_safety_doc)]

use core::ffi::c_void;
use core::ptr::null_mut;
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
    fn HSD_Randi(a0: i32) -> i32 => unsafe { melee_runtime::tu::random::global::HSD_Randi(a0) };
    fn Item_8026A8EC(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_8026A8EC(a0) };
    fn Item_8026ADC0(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_8026ADC0(a0) };
    fn it_802725D4(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_802725D4(a0) };
    fn it_80272F7C(a0: *mut HSD_JObj, a1: f32) => unsafe { crate::tu::it_2725::it_80272F7C(a0, a1) };
    fn it_802734B4(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_802734b4(&mut *((*a0).user_data as *mut Item)) };
    fn it_80274658(a0: *mut HSD_GObj, a1: f32) -> i32 => unsafe { crate::itlib3::it_80274658(&mut *((*a0).user_data as *mut Item), a1) };
    fn it_80274740(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_80274740(a0) };
    fn it_80275DFC(a0: *mut HSD_GObj) => unsafe { crate::tu::itmaplib::it_80275DFC(a0) };
    fn it_80276214(a0: *mut HSD_GObj) => unsafe { crate::tu::itmaplib::it_80276214(a0) };
    fn it_802762B0(a0: *mut Item) => unsafe { crate::item::it_802762b0(&mut *a0) };
    fn it_802762BC(a0: *mut Item) => unsafe { crate::item::it_802762bc(&mut *a0) };
    fn it_802762D8(a0: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_802762d8(&*((*a0).user_data as *mut Item)) as _ };
    fn it_80276308(a0: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_80276308(&mut *((*a0).user_data as *mut Item)) };
    fn it_802763E0(a0: *mut HSD_GObj) -> i32 => unsafe { crate::helpers::it_802763e0(&mut *((*a0).user_data as *mut Item)) };
    fn it_80276CEC(a0: *mut HSD_GObj) => unsafe { crate::itlib3::it_80276cec(&mut *((*a0).user_data as *mut Item)) };
    fn it_80276D9C(a0: *mut HSD_GObj, a1: i32) -> i32 => unsafe { crate::tu::itmaplib::it_80276D9C(a0, a1 as _) as _ };
    fn it_80276FC4(a0: *mut HSD_GObj, a1: i32) => unsafe { crate::tu::itmaplib::it_80276FC4(a0, a1) };
    fn it_80277040(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::itmaplib::it_80277040(a0) as _ };
    fn it_80277544(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::itmaplib::it_80277544(a0) as _ };
    fn mpCheckAllRemap(a0: *mut Vec, a1: *mut i32, a2: *mut u32, a3: *mut Vec, a4: i32, a5: i32, a6: f32, a7: f32, a8: f32, a9: f32) -> i32 => unsafe { melee_world::tu::mplib::mpCheckAllRemap(a0, a1, a2, a3, a4, a5, a6, a7, a8, a9) };
    fn mpColl_800471F8(a0: *mut CollData) -> i32 => unsafe { melee_world::tu::mpcoll::mpColl_800471F8(a0) };
    fn mpColl_800477E0(a0: *mut CollData) -> i32 => unsafe { melee_world::tu::mpcoll::mpColl_800477E0(a0) };
    fn mpColl_8004B108(a0: *mut CollData) -> i32 => unsafe { melee_world::tu::mpcoll::mpColl_8004B108(a0) };
    fn mpColl_8004B2DC(a0: *mut CollData) -> i32 => unsafe { melee_world::tu::mpcoll::mpColl_8004B2DC(a0) };
    fn mpLib_80054ED8(a0: i32) -> i32 => unsafe { melee_world::tu::mplib::mpLib_80054ED8(a0) };
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
    }
    // Data defined in other TUs (the tests set them).
    pub use crate::tu::it_3F14::it_804D6D28;
}
// END GENERATED EXT

#[inline(always)]
unsafe fn item(gobj: *mut HSD_GObj) -> *mut Item {
    (*gobj).user_data as *mut Item
}

#[inline(always)]
fn abs_c(x: f32) -> f32 {
    if x < 0.0 { -x } else { x }
}

/// `itResetVelocity` (header inline)
unsafe fn itResetVelocity(ip: *mut Item) {
    (*ip).x40_vel.z = 0.0;
    (*ip).x40_vel.y = 0.0;
    (*ip).x40_vel.x = 0.0;
}

#[inline(always)]
unsafe fn ev(f: HSD_GObjEvent, gobj: *mut HSD_GObj) {
    (f.expect("HSD_GObjEvent is null"))(gobj)
}

#[inline(never)]
pub unsafe extern "C" fn it_8026D564(item_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x3A06A54Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026D564");
    melee_core::referee_native!(it_8026D564, [R(item_gobj, "HSD_GObj")], i, it_8026D564(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(item_gobj);
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(item_gobj);
    let test = ext::mpColl_8004B108(coll);
    (*ip).pos = (*coll).cur_pos;
    if test != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    test
}

#[inline(never)]
pub unsafe extern "C" fn it_8026D5CC(item_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x6BFD9C7Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026D5CC");
    melee_core::referee_native!(it_8026D5CC, [R(item_gobj, "HSD_GObj")], i, it_8026D5CC(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(item_gobj);
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(item_gobj);
    ext::mpColl_8004B108(coll)
}

#[inline(never)]
pub unsafe extern "C" fn it_8026D604(item_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x02BF4F41u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026D604");
    melee_core::referee_native!(it_8026D604, [R(item_gobj, "HSD_GObj")], i, it_8026D604(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(item_gobj);
    ext::mpLib_80054ED8((*ip).xC30)
}

#[inline(never)]
pub unsafe extern "C" fn it_8026D62C(gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0xA3C4C9E2u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026D62C");
    melee_core::referee_native!(it_8026D62C, [R(gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026D62C(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let ip = (*gobj).user_data as *mut Item;
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let test = ext::mpColl_8004B108(coll);
    (*ip).pos = (*coll).cur_pos;
    if test != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    if test == 0 {
        ext::it_802762BC(ip);
        ev(arg1, gobj);
        return;
    }
    if ext::it_80277544(gobj) != 0 && (*ip).xDCD_flag.x0.b3() == 0 {
        ext::Item_8026ADC0(gobj);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026D6F4(gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0xFEE1DB37u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026D6F4");
    melee_core::referee_native!(it_8026D6F4, [R(gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026D6F4(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let ip = (*gobj).user_data as *mut Item;
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let test = ext::mpColl_8004B108(coll);
    (*ip).pos = (*coll).cur_pos;
    if test != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    if test == 0 {
        ev(arg1, gobj);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026D78C(gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0x85FE4107u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026D78C");
    melee_core::referee_native!(it_8026D78C, [R(gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026D78C(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let ip = (*gobj).user_data as *mut Item;
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let test = ext::mpColl_8004B108(coll);
    (*ip).pos = (*coll).cur_pos;
    if test != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    if test == 0 {
        ev(arg1, gobj);
        ext::it_802762BC(ip);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026D82C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x84E8DCC8u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026D82C");
    melee_core::referee_native!(it_8026D82C, [R(gobj, "HSD_GObj")], v, it_8026D82C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = (*gobj).user_data as *mut Item;
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let test = ext::mpColl_8004B108(coll);
    (*ip).pos = (*coll).cur_pos;
    if test != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    if test == 0 {
        ext::it_802762BC(ip);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026D8A4(gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) -> i32 {
    core::hint::black_box(0xDAB2145Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026D8A4");
    melee_core::referee_native!(it_8026D8A4, [R(gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], i, it_8026D8A4(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_80276214(gobj);
    let test;
    {
        let ip = item(gobj);
        let coll = &raw mut (*ip).x378_itemColl;
        ext::it_80276214(gobj);
        test = ext::mpColl_8004B2DC(coll);
        (*ip).pos = (*coll).cur_pos;
        if test != 0 {
            (*ip).xC30 = (*coll).floor.index;
        }
    }
    if ext::it_802762D8(gobj) != 0 {
        ev(arg1, gobj);
    }
    test
}

#[inline(never)]
pub unsafe extern "C" fn it_8026D938(gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0xDF5E052Bu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026D938");
    melee_core::referee_native!(it_8026D938, [R(gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026D938(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(gobj);
    if ext::mpLib_80054ED8((*ip).xC30) == 0 {
        (*ip).xC30 = -1;
        ev(arg1, gobj);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026D9A0(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xEBD05C31u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026D9A0");
    melee_core::referee_native!(it_8026D9A0, [R(gobj, "HSD_GObj")], i, it_8026D9A0(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let it = item(gobj);
    let coll_data = &raw mut (*it).x378_itemColl;
    ext::it_80276214(gobj);
    let temp = ext::mpColl_800477E0(coll_data);
    (*it).pos = (*coll_data).cur_pos;
    if temp != 0 {
        (*it).xC30 = (*coll_data).floor.index;
    }
    temp
}

#[inline(never)]
pub unsafe extern "C" fn it_8026DA08(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x1B0F9EC8u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026DA08");
    melee_core::referee_native!(it_8026DA08, [R(gobj, "HSD_GObj")], i, it_8026DA08(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = (*gobj).user_data as *mut Item;
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let test = ext::mpColl_800471F8(coll);
    (*ip).pos = (*coll).cur_pos;
    if test != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    test
}

#[inline(never)]
pub unsafe extern "C" fn it_8026DA70(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x1D20EB0Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026DA70");
    melee_core::referee_native!(it_8026DA70, [R(gobj, "HSD_GObj")], i, it_8026DA70(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let it = item(gobj);
    let coll = &raw mut (*it).x378_itemColl;
    ext::it_80276214(gobj);
    ext::mpColl_800471F8(coll)
}

#[inline(never)]
pub unsafe extern "C" fn it_8026DAA8(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xA04C3D21u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026DAA8");
    melee_core::referee_native!(it_8026DAA8, [R(gobj, "HSD_GObj")], i, it_8026DAA8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(gobj);
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let mut test = ext::mpColl_800471F8(coll);
    (*ip).pos = (*coll).cur_pos;
    if test != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    test |= ext::it_80276308(gobj);
    test |= ext::it_802763E0(gobj);
    test
}

#[inline(never)]
pub unsafe extern "C" fn it_8026DB40(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x681D4795u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026DB40");
    melee_core::referee_native!(it_8026DB40, [R(gobj, "HSD_GObj")], i, it_8026DB40(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(gobj);
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let mut test = ext::mpColl_800471F8(coll);
    (*ip).pos = (*coll).cur_pos;
    if test != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    test |= ext::it_80276308(gobj);
    test
}

#[inline(never)]
pub unsafe extern "C" fn it_8026DBC8(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xEE3CDB32u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026DBC8");
    melee_core::referee_native!(it_8026DBC8, [R(gobj, "HSD_GObj")], i, it_8026DBC8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    if it_8026DDFC(gobj) != 0 && it_8026DC24(gobj) != 0 {
        ext::it_802725D4(gobj);
        return it_8026DD5C(gobj);
    }
    0
}

/// `static inline bool land(Item_GObj*)` (upstream helper in itgroundcoll.c; the callers keep the inlined form).
#[inline(never)]
pub unsafe fn land(gobj: *mut HSD_GObj) -> bool {
    if it_8026DE98(gobj) != 0 && it_8026DC24(gobj) != 0 {
        return it_8026DD5C(gobj) != 0;
    }
    false
}

#[inline(never)]
pub unsafe extern "C" fn it_8026DC24(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x0039C828u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026DC24");
    melee_core::referee_native!(it_8026DC24, [R(gobj, "HSD_GObj")], i, it_8026DC24(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(gobj);
    let attr = (*ip).xCC_item_attr;
    if (*ip).xD50_landNum <= 1 {
        ext::it_80274658(gobj, (*ext::it_804D6D28).x74_float);
        ext::it_80275DFC(gobj);
    }
    if abs_c((*ip).x40_vel.x) <= 0.00001 {
        (*ip).x40_vel.x = 0.0;
    }
    if abs_c((*ip).x40_vel.y) <= 0.00001 {
        (*ip).x40_vel.y = 0.0;
    }
    let mut rest = false;
    if abs_c((*ip).x40_vel.x) <= (*attr).x5c && abs_c((*ip).x40_vel.y) <= (*attr).x5c {
        rest = true;
    }
    if rest || (*ip).xDCD_flag.x0.b4() != 0 || (*attr).x58 == 0.0 {
        itResetVelocity(ip);
        return 1;
    }
    0
}

#[inline(never)]
pub unsafe extern "C" fn it_8026DD5C(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x9E351457u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026DD5C");
    melee_core::referee_native!(it_8026DD5C, [R(gobj, "HSD_GObj")], i, it_8026DD5C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(gobj);
    (*ip).xD50_landNum = 0;
    ext::it_802762B0(ip);
    if ext::it_80277040(gobj) == 0 || (*ip).xDCD_flag.x0.b3() != 0 {
        ext::it_80274740(gobj);
        ext::it_80276CEC(gobj);
    } else {
        if !(*(*ip).xB8_itemLogicTable).entered_air.is_none() {
            ext::Item_8026ADC0(gobj);
            return 0;
        }
        ext::it_802734B4(gobj);
    }
    1
}

#[inline(never)]
pub unsafe extern "C" fn it_8026DDFC(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x56F8D798u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026DDFC");
    melee_core::referee_native!(it_8026DDFC, [R(gobj, "HSD_GObj")], i, it_8026DDFC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(gobj);
    (*ip).xD50_landNum += 1;
    if (*ip).xD50_landNum == 1 {
        if (*ip).xD54_throwNum != 0 {
            let tmp = (*ext::it_804D6D28).x48_byte;
            if (*ip).xD54_throwNum as u32 == ((tmp >> 4) & 0xF) as u32 || ext::HSD_Randi((tmp & 0xF) as i32) == 0 {
                (*ip).destroy_type = 1;
                ext::Item_8026A8EC(gobj);
                return 0;
            }
        }
    }
    1
}

#[inline(never)]
pub unsafe extern "C" fn it_8026DE98(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xDC98C785u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026DE98");
    melee_core::referee_native!(it_8026DE98, [R(gobj, "HSD_GObj")], i, it_8026DE98(gobj)); // referee: entry hook (gen_entry_hooks.py)
    it_8026DDFC(gobj)
}

#[inline(never)]
pub unsafe extern "C" fn it_8026DF34(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x15612C52u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026DF34");
    melee_core::referee_native!(it_8026DF34, [R(gobj, "HSD_GObj")], i, it_8026DF34(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(gobj);
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let cond = ext::mpColl_800471F8(coll);
    (*ip).pos = (*coll).cur_pos;
    if cond != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    if cond != 0 {
        return 1;
    }
    0
}

#[inline(never)]
pub unsafe extern "C" fn it_8026DFB0(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x169CFADFu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026DFB0");
    melee_core::referee_native!(it_8026DFB0, [R(gobj, "HSD_GObj")], i, it_8026DFB0(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(gobj);
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let mut cond = ext::mpColl_800471F8(coll);
    (*ip).pos = (*coll).cur_pos;
    if cond != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    cond |= ext::it_80276308(gobj);
    cond |= ext::it_802763E0(gobj);
    if cond & 0xF != 0 {
        return 1;
    }
    0
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E058(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x6C45D76Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E058");
    melee_core::referee_native!(it_8026E058, [R(gobj, "HSD_GObj")], i, it_8026E058(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(gobj);
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let mut cond = ext::mpColl_800471F8(coll);
    (*ip).pos = (*coll).cur_pos;
    if cond != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    cond |= ext::it_80276308(gobj);
    if cond & 0xD != 0 {
        return 1;
    }
    0
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E0F4(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xDDC77AD0u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E0F4");
    melee_core::referee_native!(it_8026E0F4, [R(gobj, "HSD_GObj")], v, it_8026E0F4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item(gobj);
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let cond = ext::mpColl_800477E0(coll);
    (*ip).pos = (*coll).cur_pos;
    if cond != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
}

/// `it_8026E_inline` (static inline)
#[inline(never)]
pub unsafe extern "C" fn it_8026E_inline(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xB0571A9Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E_inline");
    let ip = item(gobj);
    let coll = &raw mut (*ip).x378_itemColl;
    ext::it_80276214(gobj);
    let mut cond = ext::mpColl_800471F8(coll);
    (*ip).pos = (*coll).cur_pos;
    if cond != 0 {
        (*ip).xC30 = (*coll).floor.index;
    }
    let mut cond2 = cond;
    cond2 |= ext::it_80276308(gobj);
    cond2 |= ext::it_802763E0(gobj);
    cond = cond2;
    cond
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E15C_inline1(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x9BC5E5E2u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E15C_inline1");
    it_8026DDFC(gobj)
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E15C_inline2(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x9AC5E44Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E15C_inline2");
    it_8026DD5C(gobj)
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E15C(gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0x09C3D681u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E15C");
    melee_core::referee_native!(it_8026E15C, [R(gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026E15C(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let res = it_8026E_inline(gobj);
    if res & 0xF != 0 {
        ext::it_80276FC4(gobj, res);
        if res & 1 != 0 {
            let res2;
            if it_8026E15C_inline1(gobj) != 0 && it_8026DC24(gobj) != 0 {
                ext::it_802725D4(gobj);
                res2 = it_8026E15C_inline2(gobj);
            } else {
                res2 = 0;
            }
            if res2 != 0 {
                ev(arg1, gobj);
            }
        }
    }
}

pub unsafe extern "C" fn it_8026E248_inline(gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("it_8026E248_inline");
    it_8026DD5C(gobj)
}

/// `it_8026DE98_outline` .. `_outline4` (static): the same call through a chain of wrappers.
pub unsafe extern "C" fn it_8026DE98_outline(gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("it_8026DE98_outline");
    it_8026DE98(gobj)
}
pub unsafe extern "C" fn it_8026DE98_outline2(gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("it_8026DE98_outline2");
    it_8026DE98_outline(gobj)
}
pub unsafe extern "C" fn it_8026DE98_outline3(gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("it_8026DE98_outline3");
    it_8026DE98_outline2(gobj)
}
pub unsafe extern "C" fn it_8026DE98_outline4(gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("it_8026DE98_outline4");
    it_8026DE98_outline3(gobj)
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E248(gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0x0900A438u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E248");
    melee_core::referee_native!(it_8026E248, [R(gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026E248(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let res = it_8026E_inline(gobj);
    if res & 0xF != 0 {
        ext::it_80276FC4(gobj, res);
        if res & 1 != 0 {
            let res2;
            if it_8026DE98_outline4(gobj) != 0 && it_8026DC24(gobj) != 0 {
                res2 = it_8026E248_inline(gobj);
            } else {
                res2 = 0;
            }
            if res2 != 0 {
                ev(arg1, gobj);
            }
        }
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E32C_inline(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x77FF7B00u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E32C_inline");
    let ip = item(gobj);
    (*ip).xD50_landNum += 1;
    if it_8026DC24(gobj) != 0 {
        return it_8026DD5C(gobj);
    }
    0
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E32C(item_gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) -> i32 {
    core::hint::black_box(0x789C6FF4u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E32C");
    melee_core::referee_native!(it_8026E32C, [R(item_gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], i, it_8026E32C(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let res = it_8026E_inline(item_gobj);
    if res & 0xF != 0 {
        ext::it_80276FC4(item_gobj, res);
        if res & 1 != 0 {
            if it_8026E32C_inline(item_gobj) != 0 {
                ev(arg1, item_gobj);
            }
        }
    }
    res
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E414(item_gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0x3CEFDCEBu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E414");
    melee_core::referee_native!(it_8026E414, [R(item_gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026E414(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let it = (*item_gobj).user_data as *mut Item;
    let coll = &raw mut (*it).x378_itemColl;
    ext::it_80276214(item_gobj);
    let mut chk = ext::mpColl_800471F8(coll);
    (*it).pos = (*coll).cur_pos;
    if chk != 0 {
        (*it).xC30 = (*coll).floor.index;
    }
    chk |= ext::it_80276308(item_gobj);
    chk |= ext::it_802763E0(item_gobj);
    let new_var = chk;
    if new_var & 0xE != 0 {
        ext::it_80276FC4(item_gobj, new_var);
    }
    if new_var & 1 != 0 {
        ext::it_80275DFC(item_gobj);
        ext::it_802762B0(it);
        ev(arg1, item_gobj);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E4D0(item_gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0xC35AA53Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E4D0");
    melee_core::referee_native!(it_8026E4D0, [R(item_gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026E4D0(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let it = (*item_gobj).user_data as *mut Item;
    let coll = &raw mut (*it).x378_itemColl;
    ext::it_80276214(item_gobj);
    let mut chk = ext::mpColl_800471F8(coll);
    (*it).pos = (*coll).cur_pos;
    if chk != 0 {
        (*it).xC30 = (*coll).floor.index;
    }
    chk |= ext::it_80276308(item_gobj);
    chk |= ext::it_802763E0(item_gobj);
    let new_var = chk;
    if new_var & 0xE != 0 {
        ext::it_80276FC4(item_gobj, new_var);
    }
    if new_var & 1 != 0 {
        let item_jobj = (*item_gobj).hsd_obj as *mut HSD_JObj;
        ext::it_80275DFC(item_gobj);
        ext::it_802762B0(it);
        ev(arg1, item_gobj);
        ext::it_80272F7C(item_jobj, (*(*it).xCC_item_attr).x60_scale);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E5A0(item_gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0x9448FA20u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E5A0");
    melee_core::referee_native!(it_8026E5A0, [R(item_gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026E5A0(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let it = (*item_gobj).user_data as *mut Item;
    let coll = &raw mut (*it).x378_itemColl;
    ext::it_80276214(item_gobj);
    let mut chk = ext::mpColl_800471F8(coll);
    (*it).pos = (*coll).cur_pos;
    if chk != 0 {
        (*it).xC30 = (*coll).floor.index;
    }
    chk |= ext::it_80276308(item_gobj);
    chk |= ext::it_802763E0(item_gobj);
    let new_val = chk;
    if new_val & 0xF != 0 {
        if new_val & 0xE != 0 {
            ext::it_80276FC4(item_gobj, new_val);
        }
        if new_val & 1 != 0 {
            ext::it_80275DFC(item_gobj);
            ext::it_802762B0(it);
        }
        ev(arg1, item_gobj);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E664(item_gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0x6490E3DAu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E664");
    melee_core::referee_native!(it_8026E664, [R(item_gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026E664(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let it = (*item_gobj).user_data as *mut Item;
    let coll = &raw mut (*it).x378_itemColl;
    ext::it_80276214(item_gobj);
    let mut chk = ext::mpColl_800471F8(coll);
    (*it).pos = (*coll).cur_pos;
    if chk != 0 {
        (*it).xC30 = (*coll).floor.index;
    }
    chk |= ext::it_80276308(item_gobj);
    let new_var = chk;
    if new_var & 0xD != 0 {
        if new_var & 0xC != 0 {
            ext::it_80276FC4(item_gobj, new_var);
        }
        if new_var & 1 != 0 {
            ext::it_80275DFC(item_gobj);
            ext::it_802762B0(it);
        }
        ev(arg1, item_gobj);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E71C(item_gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0x65536D77u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E71C");
    melee_core::referee_native!(it_8026E71C, [R(item_gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026E71C(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let it = (*item_gobj).user_data as *mut Item;
    let coll = &raw mut (*it).x378_itemColl;
    ext::it_80276214(item_gobj);
    let mut chk = ext::mpColl_800471F8(coll);
    (*it).pos = (*coll).cur_pos;
    if chk != 0 {
        (*it).xC30 = (*coll).floor.index;
    }
    chk |= ext::it_80276308(item_gobj);
    chk |= ext::it_802763E0(item_gobj);
    let new_var = chk;
    if new_var & 0xF != 0 {
        if new_var & 0xC != 0 {
            ext::it_80276D9C(item_gobj, new_var);
        }
        if new_var & 1 != 0 {
            ext::it_80275DFC(item_gobj);
            ext::it_802762B0(it);
        }
        ev(arg1, item_gobj);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E7E0(item_gobj: *mut HSD_GObj, arg1: HSD_GObjEvent) {
    core::hint::black_box(0xCE85AF8Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E7E0");
    melee_core::referee_native!(it_8026E7E0, [R(item_gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026E7E0(item_gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let it = (*item_gobj).user_data as *mut Item;
    let coll = &raw mut (*it).x378_itemColl;
    ext::it_80276214(item_gobj);
    let mut chk = ext::mpColl_800471F8(coll);
    (*it).pos = (*coll).cur_pos;
    if chk != 0 {
        (*it).xC30 = (*coll).floor.index;
    }
    chk |= ext::it_80276308(item_gobj);
    chk |= ext::it_802763E0(item_gobj);
    let mut new_var = chk;
    if new_var & 0xC != 0 {
        ext::it_80276D9C(item_gobj, new_var);
    }
    if new_var & 1 != 0 {
        if it_8026DE98(item_gobj) != 0 && it_8026DC24(item_gobj) != 0 {
            new_var = it_8026DD5C(item_gobj);
        } else {
            new_var = 0;
        }
        if new_var != 0 {
            ev(arg1, item_gobj);
        }
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E8C4(item_gobj: *mut HSD_GObj, arg1: HSD_GObjEvent, arg2: HSD_GObjEvent) {
    core::hint::black_box(0x7C8A7DD5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E8C4");
    melee_core::referee_native!(it_8026E8C4, [R(item_gobj, "HSD_GObj"), R(arg1.map_or(core::ptr::null_mut(), |f| f as *mut u8), ""), R(arg2.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, it_8026E8C4(item_gobj, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    let it = (*item_gobj).user_data as *mut Item;
    let coll = &raw mut (*it).x378_itemColl;
    ext::it_80276214(item_gobj);
    let chk = ext::mpColl_8004B108(coll);
    (*it).pos = (*coll).cur_pos;
    if chk != 0 {
        (*it).xC30 = (*coll).floor.index;
    }
    if chk == 0 {
        ext::it_802762BC(it);
        ev(arg2, item_gobj);
        return;
    }
    ext::it_80277040(item_gobj);
    if ext::it_80276308(item_gobj) != 0 {
        (*it).xD5C = 0;
    }
    if ((*it).xDC8_word.flags.x1F() & 1) == 0 || (*it).xD5C == 0 {
        ext::it_80276CEC(item_gobj);
        ev(arg1, item_gobj);
    }
}

#[inline(never)]
pub unsafe extern "C" fn it_8026E9A4(_gobj: *mut HSD_GObj, arg1: *mut Vec3, arg2: *mut Vec3, arg3: *mut Vec3) -> i32 {
    core::hint::black_box(0x7370BFC8u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026E9A4");
    melee_core::referee_native!(it_8026E9A4, [R(_gobj, "HSD_GObj"), P(arg1, 12), P(arg2, 12), P(arg3, 12)], i, it_8026E9A4(_gobj, arg1, arg2, arg3)); // referee: entry hook (gen_entry_hooks.py)
    let mut p = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    if ext::mpCheckAllRemap(&raw mut p, null_mut(), null_mut(), arg3, -1, -1, (*arg1).x, (*arg1).y, (*arg2).x, (*arg2).y) == 1 {
        *arg2 = p;
        return 1;
    }
    0
}

#[inline(never)]
pub unsafe extern "C" fn it_8026EA20(_gobj: *mut HSD_GObj, arg1: *mut Vec3, arg2: *mut Vec3, arg3: *mut Vec3, arg4: *mut i32, flags_out: *mut u32) -> i32 {
    core::hint::black_box(0x4D04FBA7u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026EA20");
    melee_core::referee_native!(it_8026EA20, [R(_gobj, "HSD_GObj"), P(arg1, 12), P(arg2, 12), P(arg3, 12), P(arg4, 4), P(flags_out, 4)], i, it_8026EA20(_gobj, arg1, arg2, arg3, arg4, flags_out)); // referee: entry hook (gen_entry_hooks.py)
    let mut p = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    if ext::mpCheckAllRemap(&raw mut p, arg4, flags_out, arg3, -1, -1, (*arg1).x, (*arg1).y, (*arg2).x, (*arg2).y) == 1 {
        *arg2 = p;
        return 1;
    }
    0
}

#[inline(never)]
pub unsafe extern "C" fn it_8026EA9C(_gobj: *mut HSD_GObj, arg1: *mut Vec3, arg2: *mut Vec3, arg3: *mut Vec3, arg4: *mut i32, flags_out: *mut u32, arg6: i32) -> i32 {
    core::hint::black_box(0x7DE9724Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8026EA9C");
    melee_core::referee_native!(it_8026EA9C, [R(_gobj, "HSD_GObj"), P(arg1, 12), P(arg2, 12), P(arg3, 12), P(arg4, 4), P(flags_out, 4), I(arg6)], i, it_8026EA9C(_gobj, arg1, arg2, arg3, arg4, flags_out, arg6)); // referee: entry hook (gen_entry_hooks.py)
    let mut p = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    if ext::mpCheckAllRemap(&raw mut p, arg4, flags_out, arg3, -1, arg6, (*arg1).x, (*arg1).y, (*arg2).x, (*arg2).y) == 1 {
        *arg2 = p;
        return 1;
    }
    0
}
