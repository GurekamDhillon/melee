//! Port of src/melee/it/kinds/ityoshieggthrow.c: the egg Yoshi throws (logic table 43). Callees of unported TUs
//! go through `ext` (unset: panics "TODO"). Checked against the C (whole TU, shipping contraction) by
//! tests/kinds_ityoshieggthrow.rs.
//!
//! `efAsync_Spawn` is variadic in the C; its only extra argument (the effect scale, spawn kind 4) is the sixth
//! parameter of the `ext` hook and is null for the five-argument calls.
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
    fn HSD_JObjSetMtxDirtySub(a0: *mut HSD_JObj) => unsafe { crate::tu::jobj::HSD_JObjSetMtxDirtySub(a0) };
    fn Item_80268B18(a0: *mut SpawnItem) -> *mut HSD_GObj => unsafe { crate::tu::item::Item_80268B18(a0) };
    fn Item_80268E5C(a0: *mut HSD_GObj, a1: i32, a2: u32) => unsafe { crate::tu::item::Item_80268E5C(a0, a1, a2) };
    fn Item_8026A8EC(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_8026A8EC(a0) };
    fn Item_8026AB54(a0: *mut HSD_GObj, a1: *mut HSD_GObj, a2: u32) => unsafe { crate::tu::item::Item_8026AB54(a0, a1, a2) };
    fn Item_8026AE84(a0: *mut Item, a1: i32, a2: u8, a3: u8) => unsafe { crate::tu::item::Item_8026AE84(a0, a1, a2, a3) };
    fn efAsync_Spawn(a0: *mut HSD_GObj, a1: *mut c_void, a2: u32, a3: u32, a4: *mut HSD_JObj, a5: *mut f32);
    fn itColl_BounceOffShield(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::it_2725::itColl_BounceOffShield(a0) as _ };
    fn it_8026B3A8(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b3a8(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B894(a0: *mut HSD_GObj, a1: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_8026b894(&mut *((*a0).user_data as *mut Item), a1) as _ };
    fn it_8026BB44(a0: *mut HSD_GObj) => unsafe { crate::tu::it_26B1::it_8026BB44(a0) };
    fn it_8026BB68(a0: *mut HSD_GObj, a1: *mut Vec) => unsafe { crate::tu::it_26B1::it_8026BB68(a0, a1 as _) };
    fn it_8026BD24(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026bd24(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026E5A0(a0: *mut HSD_GObj, a1: Option<unsafe extern "C" fn(*mut HSD_GObj)>) => unsafe { crate::tu::itgroundcoll::it_8026E5A0(a0, a1) };
    fn it_80272860(a0: *mut HSD_GObj, a1: f32, a2: f32) => unsafe { crate::itlib3::it_80272860(&mut *((*a0).user_data as *mut Item), a1, a2) };
    fn it_80273030(a0: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_80273030(&mut *((*a0).user_data as *mut Item)) as _ };
    fn it_80273454(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_80273454(a0) };
    fn it_80273598(a0: *mut HSD_GObj, a1: i32, a2: i32) => unsafe { crate::tu::it_2725::it_80273598(a0, a1, a2) };
    fn it_8027429C(a0: *mut HSD_GObj, a1: *mut Vec) => unsafe { crate::tu::it_2725::it_8027429C(a0, a1 as _) };
    fn it_80274658(a0: *mut HSD_GObj, a1: f32) -> i32 => unsafe { crate::itlib3::it_80274658(&mut *((*a0).user_data as *mut Item), a1) };
    fn it_80275158(a0: *mut HSD_GObj, a1: f32) => unsafe { crate::tu::it_2725::it_80275158(a0, a1) };
    fn it_8027518C(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_8027518C(a0) };
    fn it_802751D8(a0: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_802751d8(&mut *((*a0).user_data as *mut Item)) as _ };
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
        #[inline(never)]
        pub unsafe extern "C" fn HSD_JObjSetMtxDirtySub(a0: *mut HSD_JObj) { core::hint::black_box(0x4626BD91u32); /* fn identity */ super::HSD_JObjSetMtxDirtySub(a0) }
    }
    // Data defined in other TUs (the tests set them).
}
// END GENERATED EXT

crate::kinds_jobj_inl!();

/// `ItemStateTable it_803F7118[]`
pub static mut it_803F7118: [ItemStateTable; 3] = [
    st_row(-1, None, None, None),
    st_row(
        0,
        pred_b!(itYoshieggthrow_UnkMotion1_Anim),
        Some(itYoshieggthrow_UnkMotion1_Phys),
        pred_b!(itYoshieggthrow_UnkMotion1_Coll),
    ),
    st_row(1, pred_b!(itYoshieggthrow_UnkMotion2_Anim), None, None),
];

#[inline(never)]
pub unsafe extern "C" fn it_802B2890(gobj: *mut Item_GObj) {
    core::hint::black_box(0x1F818C60u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2890");
    melee_core::referee_native!(it_802B2890, [R(gobj, "HSD_GObj")], v, it_802B2890(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = GET_ITEM(gobj);
    (*ip).owner = null_mut();
    (*ip).xDC8_word.flags.set_x13(0);
    ext::Item_8026A8EC(gobj);
}

#[inline(never)]
pub unsafe extern "C" fn it_802B28C8(gobj: *mut Item_GObj, pos: *mut Vec3, offset: *mut Vec3, facing_dir: f32, _unused: f32) {
    core::hint::black_box(0xB3C189B2u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B28C8");
    melee_core::referee_native!(it_802B28C8, [R(gobj, "HSD_GObj"), P(pos, 12), P(offset, 12), F(facing_dir), F(_unused)], v, it_802B28C8(gobj, pos, offset, facing_dir, _unused)); // referee: entry hook (gen_entry_hooks.py)
    let ip = (*gobj).user_data as *mut Item;
    let jobj = (*gobj).hsd_obj as *mut HSD_JObj;

    it_802B2B08(gobj);
    ext::it_8027429C(gobj, pos);
    (*ip).xDC8_word.flags.set_x14(0);
    ext::it_8026B3A8(gobj);
    (*ip).pos.x += (*offset).x;
    (*ip).pos.y += (*offset).y;
    (*ip).pos.z += (*offset).z;
    HSD_JObjSetTranslate(jobj, &mut (*ip).pos);
    ext::it_80274658(gobj, facing_dir);
}

#[inline(never)]
pub unsafe extern "C" fn it_802B2A10(parent: *mut Fighter_GObj, pos: *mut Vec3, part: i32, facing_dir: f32) -> *mut Item_GObj {
    core::hint::black_box(0x8E0CE357u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2A10");
    melee_core::referee_native!(it_802B2A10, [R(parent, "HSD_GObj"), P(pos, 12), I(part), F(facing_dir)], p, it_802B2A10(parent, pos, part, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    let mut spawn: SpawnItem = core::mem::zeroed();

    spawn.kind = It_Kind_Yoshi_EggThrow;
    spawn.prev_pos = *pos;
    ext::it_8026BB68(parent, &mut spawn.pos);
    spawn.facing_dir = facing_dir;
    spawn.x3C_damage = 0;
    spawn.vel.z = 0.0;
    spawn.vel.y = 0.0;
    spawn.vel.x = 0.0;
    spawn.x0_parent_gobj = parent;
    spawn.x4_parent_gobj2 = spawn.x0_parent_gobj;
    spawn.x44_flag.x0.set_b0(1);
    spawn.x40 = 0;
    let gobj = ext::Item_80268B18(&mut spawn);
    if !gobj.is_null() {
        ext::Item_8026AB54(gobj, parent, part as u32);
    }
    gobj
}

#[inline(never)]
pub unsafe extern "C" fn itYoshiEggThrow_Logic43_PickedUp(gobj: *mut Item_GObj) {
    core::hint::black_box(0x10C15589u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itYoshiEggThrow_Logic43_PickedUp");
    ext::Item_80268E5C(gobj, 0, ITEM_ANIM_UPDATE);
}

#[inline(never)]
pub unsafe extern "C" fn it_802B2B08(gobj: *mut Item_GObj) {
    core::hint::black_box(0x117341BBu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2B08");
    melee_core::referee_native!(it_802B2B08, [R(gobj, "HSD_GObj")], v, it_802B2B08(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = GET_ITEM(gobj);
    let attrs = (*(*ip).xC4_article_data).x4_specialAttributes as *mut itYoshiEggThrowAttributes;
    ext::Item_80268E5C(gobj, 1, ITEM_ANIM_UPDATE);
    ext::it_80275158(gobj, (*attrs).x0);
}

#[inline(never)]
pub unsafe extern "C" fn itYoshieggthrow_UnkMotion1_Anim(gobj: *mut Item_GObj) -> bool {
    core::hint::black_box(0x06F61607u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itYoshieggthrow_UnkMotion1_Anim");
    melee_core::referee_native!(itYoshieggthrow_UnkMotion1_Anim, [R(gobj, "HSD_GObj")], i, itYoshieggthrow_UnkMotion1_Anim(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = GET_ITEM(gobj);

    if (*ip).xD44_lifeTimer <= 0.0 {
        it_802B2C38(gobj);
    } else {
        (*ip).xD44_lifeTimer -= 1.0;
    }

    false
}

#[inline(never)]
pub unsafe extern "C" fn itYoshieggthrow_UnkMotion1_Phys(gobj: *mut Item_GObj) {
    core::hint::black_box(0xF4446A7Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itYoshieggthrow_UnkMotion1_Phys");
    melee_core::referee_native!(itYoshieggthrow_UnkMotion1_Phys, [R(gobj, "HSD_GObj")], v, itYoshieggthrow_UnkMotion1_Phys(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = GET_ITEM(gobj);
    let attrs = (*ip).xCC_item_attr;
    ext::it_80272860(gobj, (*attrs).x10_fall_speed, (*attrs).x14_fall_speed_max);
}

#[inline(never)]
pub unsafe extern "C" fn itYoshieggthrow_UnkMotion1_Coll(gobj: *mut Item_GObj) -> bool {
    core::hint::black_box(0x78032710u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itYoshieggthrow_UnkMotion1_Coll");
    melee_core::referee_native!(itYoshieggthrow_UnkMotion1_Coll, [R(gobj, "HSD_GObj")], i, itYoshieggthrow_UnkMotion1_Coll(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026E5A0(gobj, Some(it_802B2C38));
    false
}

#[inline(never)]
pub unsafe extern "C" fn it_802B2C04(gobj: *mut Item_GObj) -> bool {
    core::hint::black_box(0x2EDB3E24u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2C04");
    if (*((*gobj).user_data as *mut Item)).msid != 2 {
        it_802B2C38(gobj);
    }
    false
}

/// `spawn1` (static inline)
#[inline]
unsafe fn spawn1(gobj: *mut HSD_GObj, jobj: *mut HSD_JObj) {
    let ip = GET_ITEM(gobj);
    ext::efAsync_Spawn(gobj, &raw mut (*ip).xBC0 as *mut c_void, 1, 0x4CE, jobj, null_mut());
}

/// `spawn2` (static inline)
#[inline]
unsafe fn spawn2(gobj: *mut HSD_GObj, jobj: *mut HSD_JObj) {
    let ip = GET_ITEM(gobj);
    let mut scale: f32 = 1.0;
    ext::efAsync_Spawn(gobj, &raw mut (*GET_ITEM(gobj)).xBC0 as *mut c_void, 4, 0x4CF, jobj, &mut scale);
}

#[inline(never)]
pub unsafe extern "C" fn it_802B2C38(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xA4E2B3ABu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2C38");
    melee_core::referee_native!(it_802B2C38, [R(gobj, "HSD_GObj")], v, it_802B2C38(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = GET_ITEM(gobj);
    let attrs = (*(*ip).xC4_article_data).x4_specialAttributes as *mut itYoshiEggThrowAttributes;
    let jobj = (*gobj).hsd_obj as *mut HSD_JObj;
    ext::Item_80268E5C(gobj, 2, 0x12);
    ext::it_8026BB44(gobj);
    ext::it_80273598(gobj, 0xC, 0xA);
    ext::it_8026BD24(gobj);
    ext::it_8027518C(gobj);
    ext::it_80273454(gobj);
    (*ip).xD44_lifeTimer = (*attrs).x4;
    spawn1(gobj, jobj);
    spawn2(gobj, jobj);
    ext::Item_8026AE84(ip, 0x44618, 0x7F, 0x40);
}

#[inline(never)]
pub unsafe extern "C" fn itYoshieggthrow_UnkMotion2_Anim(gobj: *mut Item_GObj) -> bool {
    core::hint::black_box(0xABADA724u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itYoshieggthrow_UnkMotion2_Anim");
    melee_core::referee_native!(itYoshieggthrow_UnkMotion2_Anim, [R(gobj, "HSD_GObj")], i, itYoshieggthrow_UnkMotion2_Anim(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_802751D8(gobj) != 0
}

#[inline(never)]
pub unsafe extern "C" fn it_2725_Logic43_Clanked(gobj: *mut Item_GObj) -> bool {
    core::hint::black_box(0xE3F739D6u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_2725_Logic43_Clanked");
    let ip = GET_ITEM(gobj);
    if (*ip).msid != 2 {
        it_802B2C38(gobj);
    }
    false
}

#[inline(never)]
pub unsafe extern "C" fn it_802B2E5C(gobj: *mut Item_GObj) -> bool {
    core::hint::black_box(0x939FCEAAu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2E5C");
    ext::it_80273030(gobj) != 0
}

#[inline(never)]
pub unsafe extern "C" fn it_802B2E7C(gobj: *mut Item_GObj) -> bool {
    core::hint::black_box(0x439AD38Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2E7C");
    let ip = GET_ITEM(gobj);
    if (*ip).msid != 2 {
        it_802B2C38(gobj);
    }
    false
}

#[inline(never)]
pub unsafe extern "C" fn it_802B2F88(gobj: *mut Item_GObj) -> bool {
    core::hint::black_box(0x4CD2497Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2F88");
    ext::itColl_BounceOffShield(gobj) != 0
}

#[inline(never)]
pub unsafe extern "C" fn it_802B2FA8(gobj: *mut Item_GObj, ref_gobj: *mut Item_GObj) {
    core::hint::black_box(0xC694A0CEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802B2FA8");
    ext::it_8026B894(gobj, ref_gobj);
}

// ---- folded from itfwd.rs (consolidation steps 21/22) ----
/// `it_802B2E5C` (src/melee/it/kinds/ityoshieggthrow.c): `return it_80273030(..)`.
pub fn it_802b2e5c(ip: &mut Item) -> bool {
    melee_core::ct!("it_802b2e5c");
    it_80273030(ip)
}

/// `it_802B2FA8` (src/melee/it/kinds/ityoshieggthrow.c): `it_8026B894(..)`.
pub fn it_802b2fa8(ip: &mut Item, ref_gobj: *mut HSD_GObj) {
    melee_core::ct!("it_802b2fa8");
    it_8026b894(ip, ref_gobj);
}
