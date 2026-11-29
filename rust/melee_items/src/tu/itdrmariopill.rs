//! Native port of src/melee/it/kinds/itdrmariopill.c (Dr. Mario's pill): the spawn variants, the
//! flight (`it_803F75D0`), the stick-to-Dr. Mario motion 2 and the hit/shield responses. Callees
//! in other TUs go through `ext`; callees ported in this crate are called directly. The C
//! `__frsqrte` based `my_sqrtf` (4 Newton steps) is ported with `melee_core::fp::frsqrte`.
//! `*_p` wrappers return `i32` for the state table (`HSD_GObjPredicate`). Checked by
//! tests/tu_itdrmariopill.rs.
//!
//! Fused sites (shipping contraction): `VEC2_SQ_LEN(v)` = `fmadds(x, x, y*y)`.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_imports, dead_code)]

use melee_core::fp::Fmadd as _;
use core::ffi::c_void;
use core::ptr::null_mut;
use melee_types::*;
use melee_core::fp::{fmadds, frsqrte};

use melee_runtime::gekko::{cosf, sinf};

/// `ITEM_ANIM_UPDATE` (src/melee/it/forward.h): `1 << 1`.
pub const ITEM_ANIM_UPDATE: u32 = 1 << 1;
/// `JOBJ_HIDDEN` (sysdolphin/baselib/jobj.h).
pub const JOBJ_HIDDEN: u32 = 1 << 4;
/// `M_PI_2` (src/MSL/math.h): a double literal.
pub const M_PI_2: f64 = 1.5707963267948966;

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
    fn HSD_JObjClearFlags(a0: *mut HSD_JObj, a1: u32) => unsafe { crate::tu::jobj::HSD_JObjClearFlags(a0, a1) };
    fn HSD_JObjSetFlags(a0: *mut HSD_JObj, a1: u32) => unsafe { crate::tu::jobj::HSD_JObjSetFlags(a0, a1) };
    fn HSD_JObjSetMtxDirtySub(a0: *mut HSD_JObj) => unsafe { crate::tu::jobj::HSD_JObjSetMtxDirtySub(a0) };
    fn Item_80268B18(a0: *mut SpawnItem) -> *mut HSD_GObj => unsafe { crate::tu::item::Item_80268B18(a0) };
    fn Item_80268E5C(a0: *mut HSD_GObj, a1: i32, a2: u32) => unsafe { crate::tu::item::Item_80268E5C(a0, a1, a2) };
    fn Item_8026A8EC(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_8026A8EC(a0) };
    fn Item_8026AB54(a0: *mut HSD_GObj, a1: *mut HSD_GObj, a2: u32) => unsafe { crate::tu::item::Item_8026AB54(a0, a1, a2) };
    fn Item_8026AE84(a0: *mut Item, a1: i32, a2: u8, a3: u8) => unsafe { crate::tu::item::Item_8026AE84(a0, a1, a2, a3) };
    fn db_80225DD8(a0: *mut HSD_GObj, a1: *mut HSD_GObj) => unsafe { crate::tu::dbitem::db_80225DD8(a0, a1) };
    fn ftCo_800BF228(a0: *mut HSD_GObj) -> i32;
    fn ftDr_Init_80149844(a0: *mut HSD_GObj) -> i32;
    fn ftDr_Init_801498A0(a0: *mut HSD_GObj);
    fn ftDr_Init_801498EC(a0: *mut HSD_GObj) -> u32;
    fn ftLib_GetPos(a0: *mut HSD_GObj, a1: *mut Vec) => unsafe { crate::tu::ftlib::ftLib_GetPos(a0, a1) };
    fn ftLib_GetModelScale(a0: *mut HSD_GObj) -> f32 => unsafe { crate::tu::ftlib::ftLib_GetModelScale(a0) };
    fn it_8026B3A8(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b3a8(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B894(a0: *mut HSD_GObj, a1: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_8026b894(&mut *((*a0).user_data as *mut Item), a1) as _ };
    fn it_8026BB68(a0: *mut HSD_GObj, a1: *mut Vec) => unsafe { crate::tu::it_26B1::it_8026BB68(a0, a1 as _) };
    fn it_8026D9A0(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::itgroundcoll::it_8026D9A0(a0) };
    fn it_80272860(a0: *mut HSD_GObj, a1: f32, a2: f32) => unsafe { crate::itlib3::it_80272860(&mut *((*a0).user_data as *mut Item), a1, a2) };
    fn it_80273030(a0: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_80273030(&mut *((*a0).user_data as *mut Item)) as _ };
    fn it_80273670(a0: *mut HSD_GObj, a1: i32, a2: f32) => unsafe { crate::tu::it_2725::it_80273670(a0, a1, a2) };
    fn it_80274658(a0: *mut HSD_GObj, a1: f32) -> i32 => unsafe { crate::itlib3::it_80274658(&mut *((*a0).user_data as *mut Item), a1) };
    fn it_80274740(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_80274740(a0) };
    fn it_802750F8(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_802750F8(a0) };
    fn it_80275158(a0: *mut HSD_GObj, a1: f32) => unsafe { crate::tu::it_2725::it_80275158(a0, a1) };
    fn it_802756D0(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_802756d0(&mut *((*a0).user_data as *mut Item)) };
    fn it_8027781C(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::itmaplib::it_8027781C(a0) as _ };
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
        #[inline(never)]
        pub unsafe extern "C" fn HSD_JObjSetMtxDirtySub(a0: *mut HSD_JObj) { core::hint::black_box(0xD4BF5771u32); /* fn identity */ super::HSD_JObjSetMtxDirtySub(a0) }
    }
    // Data defined in other TUs (the tests set them).
    pub use crate::tu::it_3F14::it_804D6D28;
    pub static mut result: i32 = unsafe { core::mem::zeroed() };
}
// END GENERATED EXT

jobj_inl!();
spawn_inl!();

spawn_parent_inl!();

/// `Item_CopyJObjScale` (it/kinds/inlines.h, static inline).
#[inline]
unsafe fn Item_CopyJObjScale(dst: *mut HSD_JObj, src: *mut HSD_JObj, scale: *mut Vec3) {
    let s = HSD_JObjGetScaleY(src);
    (*scale).z = s;
    (*scale).y = s;
    (*scale).x = s;
    HSD_JObjSetScale(dst, scale);
}

use crate::tu::kinds_inl::pred_i32; // the named `_p` shims, recorded for the oracles by address

#[inline]
pub unsafe extern "C" fn item_of(g: *mut HSD_GObj) -> *mut Item {
    melee_core::ct!("item_of");
    (*g).user_data as *mut Item
}

/// `GET_ATTRS(ip)`: `ip->xC4_article_data->x4_specialAttributes` as `itDrMarioPillAttributes`.
#[inline]
pub unsafe extern "C" fn attrs_of<'a>(ip: *mut Item) -> &'a itDrMarioPillAttributes {
    melee_core::ct!("attrs_of");
    &*((*(*ip).xC4_article_data).x4_specialAttributes as *const itDrMarioPillAttributes)
}

/// `Item_ClearCmdVars` (src/melee/it/inlines.h, static inline).
#[inline]
pub unsafe extern "C" fn Item_ClearCmdVars(ip: *mut Item) {
    melee_core::ct!("Item_ClearCmdVars");
    (*ip).xDB8_itcmd_var3 = 0;
    (*ip).xDB4_itcmd_var2 = 0;
    (*ip).xDB0_itcmd_var1 = 0;
    (*ip).xDAC_itcmd_var0 = 0;
}

/// `my_sqrtf` (itdrmariopill.c, static inline): `__frsqrte` refined by 4 Newton steps
/// (`guess = .5 * guess * (3 - guess * guess * x)`, the `3 - g*g*x` contracted to an f64 fma), then
/// `x * guess` rounded to f32. Returns `x` for `x <= 0`.
#[inline(always)]
pub fn my_sqrtf(x: f32) -> f32 {
    melee_core::ct!("my_sqrtf");
    if x > 0.0 {
        let xd = x as f64;
        let mut guess = frsqrte(xd);
        guess = 0.5 * guess * ((-(guess * guess)).fmadd(xd, 3.0));
        guess = 0.5 * guess * ((-(guess * guess)).fmadd(xd, 3.0));
        guess = 0.5 * guess * ((-(guess * guess)).fmadd(xd, 3.0));
        guess = 0.5 * guess * ((-(guess * guess)).fmadd(xd, 3.0));
        let y = (xd * guess) as f32;
        return y;
    }
    x
}

/// `itDrMarioPill_Spawn` (itdrmariopill.c): spawn a pill from `parent_gobj`, flown with
/// `attrs->x0` / `x4` (via `itDrMarioPill_802C0B5C`).
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Spawn(parent_gobj: *mut HSD_GObj, pos: *mut Vec3, arg2: i32, kind: ItemKind, facing_dir: f32) {
    core::hint::black_box(0xD9D62083u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Spawn");
    melee_core::referee_native!(itDrMarioPill_Spawn, [R(parent_gobj, "HSD_GObj"), P(pos, 12), I(arg2), I(kind), F(facing_dir)], v, itDrMarioPill_Spawn(parent_gobj, pos, arg2, kind, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    let mut spawn: SpawnItem = core::mem::zeroed();
    spawn.kind = kind;
    Item_InitSpawnPositionFromParent(&mut spawn, parent_gobj, pos);
    Item_InitSpawnCommonFields(&mut spawn, parent_gobj, facing_dir, true);
    let gobj = ext::Item_80268B18(&mut spawn);
    if !gobj.is_null() {
        itDrMarioPill_802C0B5C(gobj);
        ext::it_80273670(gobj, 0, arg2 as f32);
        ext::db_80225DD8(gobj, parent_gobj);
        ext::it_802750F8(gobj);
        ext::it_8026B3A8(gobj);
    }
}

/// `itDrMarioPill_802C061C` (static): follow the held Dr. Mario's position while attached.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_802C061C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x0D3E0EE5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_802C061C");
    melee_core::referee_native!(itDrMarioPill_802C061C, [R(gobj, "HSD_GObj")], v, itDrMarioPill_802C061C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let jobj = (*gobj).hsd_obj as *mut HSD_JObj;
    if !(*ip).xDD4_itemVar.drmariopill.x4.is_null() {
        let mut v: Vec3 = core::mem::zeroed();
        ext::ftLib_GetPos((*ip).xDD4_itemVar.drmariopill.x4, &mut v);
        (*ip).pos = v;
        HSD_JObjSetTranslate(jobj, &mut v);
        HSD_JObjSetRotationY(jobj, (M_PI_2 * (*ip).xDD4_itemVar.drmariopill.x0 as f64) as f32);
        HSD_JObjSetRotationZ(jobj, 0.0);
    }
    ext::it_8026B3A8(gobj);
}

/// `itDrMarioPill_Appeal_Spawn`: the Dr. Mario appeal pill, attached to its owner.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Appeal_Spawn(parent_gobj: *mut HSD_GObj, pos: *mut Vec3, arg2: i32, kind: ItemKind, facing_dir: f32) -> *mut HSD_GObj {
    core::hint::black_box(0x68CC08FBu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Appeal_Spawn");
    melee_core::referee_native!(itDrMarioPill_Appeal_Spawn, [R(parent_gobj, "HSD_GObj"), P(pos, 12), I(arg2), I(kind), F(facing_dir)], p, itDrMarioPill_Appeal_Spawn(parent_gobj, pos, arg2, kind, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    let mut spawn: SpawnItem = core::mem::zeroed();
    spawn.kind = kind;
    Item_InitSpawnPositionFromParent(&mut spawn, parent_gobj, pos);
    Item_InitSpawnCommonFields(&mut spawn, parent_gobj, facing_dir, true);
    let gobj = ext::Item_80268B18(&mut spawn);
    if !gobj.is_null() {
        let ip = item_of(gobj);
        itDrMarioPill_802C0DF8(gobj);
        ext::it_80273670(gobj, 1, arg2 as f32);
        ext::it_8026B3A8(gobj);
        ext::Item_80268E5C(gobj, 2, ITEM_ANIM_UPDATE);
        Item_ClearCmdVars(ip);
        (*ip).xDC8_word.flags.set_x19(0);
        (*ip).on_accessory = Some(itDrMarioPill_802C061C);
        (*ip).xDC8_word.flags.set_x13(1);
        (*ip).owner = parent_gobj;
        (*ip).xDD4_itemVar.drmariopill.x4 = parent_gobj as *mut Item_GObj;
        (*ip).xDD4_itemVar.drmariopill.x0 = facing_dir;
        ext::it_80274740(gobj);
        ext::it_802756D0(gobj);
        ext::it_8026B3A8(gobj);
        ext::db_80225DD8(gobj, parent_gobj);
        ext::it_802750F8(gobj);
        ext::it_8026B3A8(gobj);
    }
    gobj
}

/// `itDrMarioPill_802C09C4`: the Dr. Mario pill spawned for a fighter part `part` (`msid` picks
/// the motion; msid 2 attaches it to `part`).
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_802C09C4(parent_gobj: *mut HSD_GObj, pos: *mut Vec3, arg2: i32, kind: ItemKind, msid: i32, part: Fighter_Part, facing_dir: f32) -> *mut HSD_GObj {
    core::hint::black_box(0xE7D98497u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_802C09C4");
    melee_core::referee_native!(itDrMarioPill_802C09C4, [R(parent_gobj, "HSD_GObj"), P(pos, 12), I(arg2), I(kind), I(msid), I(part), F(facing_dir)], p, itDrMarioPill_802C09C4(parent_gobj, pos, arg2, kind, msid, part, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    let mut spawn: SpawnItem = core::mem::zeroed();
    spawn.kind = kind;
    Item_InitSpawnPositionFromParent(&mut spawn, parent_gobj, pos);
    Item_InitSpawnCommonFields(&mut spawn, parent_gobj, facing_dir, true);
    let gobj = ext::Item_80268B18(&mut spawn);
    if !gobj.is_null() {
        let ip = item_of(gobj);
        itDrMarioPill_802C1180(gobj, msid);
        ext::it_80273670(gobj, 1, arg2 as f32);
        ext::it_802756D0(gobj);
        ext::it_8026B3A8(gobj);
        ext::Item_80268E5C(gobj, msid + 4, ITEM_ANIM_UPDATE);
        Item_ClearCmdVars(ip);
        (*ip).xDC8_word.flags.set_x19(0);
        (*ip).on_accessory = Some(itDrMarioPill_802C061C);
        (*ip).xDC8_word.flags.set_x13(1);
        (*ip).owner = parent_gobj;
        (*ip).xDD4_itemVar.drmariopill.x4 = parent_gobj as *mut Item_GObj;
        (*ip).xDD4_itemVar.drmariopill.x0 = facing_dir;
        ext::it_80274740(gobj);
        ext::it_802756D0(gobj);
        ext::it_8026B3A8(gobj);
        ext::it_802750F8(gobj);
        if msid == 2 {
            ext::Item_8026AB54(gobj, parent_gobj, part as u32);
        }
        ext::it_8026B3A8(gobj);
    }
    gobj
}

/// `itDrMarioPill_802C0B5C`: launch the pill along the attribute angle (`x0` speed, `x4` angle).
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_802C0B5C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x42830B4Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_802C0B5C");
    melee_core::referee_native!(itDrMarioPill_802C0B5C, [R(gobj, "HSD_GObj")], v, itDrMarioPill_802C0B5C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let attrs = attrs_of(ip);
    let temp_f31 = attrs.x0;
    let temp_f30 = attrs.x4;
    (*ip).x40_vel.x = (*ip).facing_dir * (temp_f31 * cosf(temp_f30));
    (*ip).x40_vel.y = temp_f31 * sinf(temp_f30);
    (*ip).x40_vel.z = 0.0;
    ext::it_80275158(gobj, attrs.x8);
    ext::Item_80268E5C(gobj, 0, ITEM_ANIM_UPDATE);
    ext::it_8026B3A8(gobj);
}

/// `itDrMarioPill_UnkMotion0_Anim` (static): tick the lifetime.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_UnkMotion0_Anim(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x8BC71FDEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_UnkMotion0_Anim");
    melee_core::referee_native!(itDrMarioPill_UnkMotion0_Anim, [R(gobj, "HSD_GObj")], i, itDrMarioPill_UnkMotion0_Anim(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    ext::it_8026B3A8(gobj);
    (*ip).xD44_lifeTimer -= 1.0;
    (*ip).xD44_lifeTimer <= 0.0
}

/// `itDrMarioPill_UnkMotion0_Phys` (static): fall, then the common physics.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_UnkMotion0_Phys(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xAE50422Bu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_UnkMotion0_Phys");
    melee_core::referee_native!(itDrMarioPill_UnkMotion0_Phys, [R(gobj, "HSD_GObj")], v, itDrMarioPill_UnkMotion0_Phys(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    ext::it_8026B3A8(gobj);
    let it_attr = &*(*ip).xCC_item_attr;
    ext::it_80272860(gobj, it_attr.x10_fall_speed, it_attr.x14_fall_speed_max);
    ext::it_80274658(gobj, (*ext::it_804D6D28).x68_float);
}

/// `itDrmariopill_UnkMotion0_Coll` (static): settle once slow enough, else play the bounce sound.
#[inline(never)]
pub unsafe extern "C" fn itDrmariopill_UnkMotion0_Coll(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xC42F75F9u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrmariopill_UnkMotion0_Coll");
    melee_core::referee_native!(itDrmariopill_UnkMotion0_Coll, [R(gobj, "HSD_GObj")], i, itDrmariopill_UnkMotion0_Coll(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026D9A0(gobj);
    ext::it_8026B3A8(gobj);
    if ext::it_8027781C(gobj) != 0 {
        let ip = item_of(gobj);
        let attrs = attrs_of(ip);
        let v = (*ip).x40_vel;
        // VEC2_SQ_LEN(ip->x40_vel): squares of memory fields, not fused on the console
        let sq = v.x * v.x + v.y * v.y;
        if my_sqrtf(sq) < attrs.x10 {
            return true;
        }
        ext::Item_8026AE84(ip, 0x15FAE, 0x7F, 0x40);
    }
    false
}

/// `itDrMarioPill_802C0DBC`: drop the held reference and free the item.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_802C0DBC(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x5C6BAAF4u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_802C0DBC");
    melee_core::referee_native!(itDrMarioPill_802C0DBC, [R(gobj, "HSD_GObj")], v, itDrMarioPill_802C0DBC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    if !gobj.is_null() {
        let ip = item_of(gobj);
        if !ip.is_null() {
            (*ip).xDD4_itemVar.drmariopill.x4 = null_mut();
            ext::Item_8026A8EC(gobj);
        }
    }
}

/// `itDrMarioPill_802C0DF8`: the appeal pill's flight (motion 1, 1200 units of lifetime).
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_802C0DF8(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xDF61EBD1u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_802C0DF8");
    melee_core::referee_native!(itDrMarioPill_802C0DF8, [R(gobj, "HSD_GObj")], v, itDrMarioPill_802C0DF8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    ext::it_80275158(gobj, 1200.0);
    ext::Item_80268E5C(gobj, 1, ITEM_ANIM_UPDATE);
    ext::it_8026B3A8(gobj);
    ext::it_8026B3A8(gobj);
}

/// `itDrMarioPill_Motion2_Anim_sub` (static inline): forget the held reference and clear the
/// on-accessory; true.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Motion2_Anim_sub(arg_gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x422AB721u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Motion2_Anim_sub");
    if !arg_gobj.is_null() {
        let ip = item_of(arg_gobj);
        if !ip.is_null() {
            let gobj = (*ip).xDD4_itemVar.drmariopill.x4 as *mut HSD_GObj;
            if !gobj.is_null() && (*ip).owner == gobj {
                ext::ftDr_Init_801498A0(gobj);
            }
            (*ip).xDD4_itemVar.drmariopill.x4 = null_mut();
            (*ip).on_accessory = None;
        }
    }
    let ip = if !arg_gobj.is_null() { item_of(arg_gobj) } else { null_mut() };
    if !ip.is_null() {
        (*ip).xDD4_itemVar.drmariopill.x4 = null_mut();
        (*ip).on_accessory = None;
        true
    } else {
        false
    }
}

/// `itDrMarioPill_Motion2_Anim_flags` (static inline): show the child joint while the flag is set.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Motion2_Anim_flags(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xF3C90318u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Motion2_Anim_flags");
    let ip = item_of(gobj);
    let jobj = HSD_JObjGetChild((*gobj).hsd_obj as *mut HSD_JObj);
    ext::it_8026B3A8(gobj);
    if (*ip).xDAC_itcmd_var0 == 1 {
        ext::HSD_JObjClearFlags(jobj, JOBJ_HIDDEN);
    } else {
        ext::HSD_JObjSetFlags(jobj, JOBJ_HIDDEN);
    }
}

/// `itDrMarioPill_Motion2_Anim` (static): stick to Dr. Mario; release when he lets go.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Motion2_Anim(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x8FF89B64u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Motion2_Anim");
    melee_core::referee_native!(itDrMarioPill_Motion2_Anim, [R(gobj, "HSD_GObj")], i, itDrMarioPill_Motion2_Anim(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let hobj = (*gobj).hsd_obj as *mut HSD_JObj;
    let ip = item_of(gobj);
    ext::it_802756D0(gobj);
    ext::it_8026B3A8(gobj);
    itDrMarioPill_Motion2_Anim_flags(gobj);
    if !(*ip).xDD4_itemVar.drmariopill.x4.is_null() {
        let held = (*ip).xDD4_itemVar.drmariopill.x4 as *mut HSD_GObj;
        if ext::ftDr_Init_80149844(held) == 1 {
            if itDrMarioPill_Motion2_Anim_sub(gobj) {
                return true;
            }
        } else {
            (*ip).xDAC_itcmd_var0 = ext::ftDr_Init_801498EC(held);
            if (*ip).owner == held {
                let mag = ext::ftLib_GetModelScale(held);
                let mut scale = Vec3 { x: mag, y: mag, z: mag };
                HSD_JObjSetScale(hobj, &mut scale);
            } else if itDrMarioPill_Motion2_Anim_sub(gobj) {
                return true;
            }
        }
    } else if itDrMarioPill_Motion2_Anim_sub(gobj) {
        return true;
    }
    false
}

/// `itDrMarioPill_Motion2_Phys` (static): the common physics.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Motion2_Phys(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x58B3E709u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Motion2_Phys");
    melee_core::referee_native!(itDrMarioPill_Motion2_Phys, [R(gobj, "HSD_GObj")], v, itDrMarioPill_Motion2_Phys(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_802756D0(gobj);
    ext::it_8026B3A8(gobj);
}

/// `itDrMariopill_Motion2_Coll` (static): nothing to collide with (false).
#[inline(never)]
pub unsafe extern "C" fn itDrMariopill_Motion2_Coll(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xB73C46B3u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMariopill_Motion2_Coll");
    melee_core::referee_native!(itDrMariopill_Motion2_Coll, [R(gobj, "HSD_GObj")], i, itDrMariopill_Motion2_Coll(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_802756D0(gobj);
    ext::it_8026B3A8(gobj);
    false
}

/// `itDrMarioPill_802C1180`: set the motion for `msid` and its speed attribute `x8`.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_802C1180(gobj: *mut HSD_GObj, msid: enum_t) {
    core::hint::black_box(0x831C19E5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_802C1180");
    melee_core::referee_native!(itDrMarioPill_802C1180, [R(gobj, "HSD_GObj"), I(msid)], v, itDrMarioPill_802C1180(gobj, msid)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    ext::it_80275158(gobj, attrs_of(ip).x8);
    ext::Item_80268E5C(gobj, msid + 4, ITEM_ANIM_UPDATE);
    ext::it_8026B3A8(gobj);
}

/// `itDrMarioPill_PickedUp`: motion 6 with the attribute lifetime.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_PickedUp(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xFA87D571u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_PickedUp");
    let ip = item_of(gobj);
    let attrs = attrs_of(ip);
    ext::it_80275158(gobj, attrs.x8);
    ext::Item_80268E5C(gobj, 6, ITEM_ANIM_UPDATE);
    ext::it_8026B3A8(gobj);
}

/// `itDrMarioPill_Motion6_Anim` (static): copy the held Dr. Mario's scale onto the pill's joint.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Motion6_Anim(orig: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xFF6F3CB8u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Motion6_Anim");
    melee_core::referee_native!(itDrMarioPill_Motion6_Anim, [R(orig, "HSD_GObj")], i, itDrMarioPill_Motion6_Anim(orig)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(orig);
    ext::it_8026B3A8(orig);
    let gobj = (*ip).xDD4_itemVar.drmariopill.x4 as *mut HSD_GObj;
    if !gobj.is_null() && ext::ftCo_800BF228(gobj) == 1 {
        let mut scale: Vec3 = core::mem::zeroed();
        Item_CopyJObjScale(
            (*orig).hsd_obj as *mut HSD_JObj,
            (*gobj).hsd_obj as *mut HSD_JObj,
            &mut scale,
        );
    }
    false
}

/// `itDrMarioPill_Motion6_Phys` (static): the common physics.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Motion6_Phys(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x49B12C5Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Motion6_Phys");
    melee_core::referee_native!(itDrMarioPill_Motion6_Phys, [R(gobj, "HSD_GObj")], v, itDrMarioPill_Motion6_Phys(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026B3A8(gobj);
}

/// `itDrMarioPill_Motion6_Coll` (static): false.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Motion6_Coll(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x9514160Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Motion6_Coll");
    melee_core::referee_native!(itDrMarioPill_Motion6_Coll, [R(gobj, "HSD_GObj")], i, itDrMarioPill_Motion6_Coll(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026B3A8(gobj);
    false
}

/// `itDrMarioPill_DmgDealt`: the hit sound; true.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_DmgDealt(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xA19CCAFEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_DmgDealt");
    let ip = item_of(gobj);
    ext::it_8026B3A8(gobj);
    ext::Item_8026AE84(ip, 0x15FAE, 0x7F, 0x40);
    true
}

/// `itDrMarioPill_Reflected`: `it_80273030`.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Reflected(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x5EFA7A48u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Reflected");
    ext::it_8026B3A8(gobj);
    ext::it_80273030(gobj)
}

/// `itDrMarioPill_Clanked` (identical to `itDrMarioPill_DmgDealt`).
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Clanked(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x5DB7BEA0u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Clanked");
    ext::it_8026B3A8(gobj);
    let ip = item_of(gobj);
    ext::it_8026B3A8(gobj);
    ext::Item_8026AE84(ip, 0x15FAE, 0x7F, 0x40);
    true
}

/// `itDrMarioPill_HitShield` (identical to `itDrMarioPill_DmgDealt`).
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_HitShield(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x396C2504u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_HitShield");
    ext::it_8026B3A8(gobj);
    let ip = item_of(gobj);
    ext::it_8026B3A8(gobj);
    ext::Item_8026AE84(ip, 0x15FAE, 0x7F, 0x40);
    true
}

/// `itDrMarioPill_Absorbed` (identical to `itDrMarioPill_DmgDealt`).
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_Absorbed(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xBFED1448u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_Absorbed");
    ext::it_8026B3A8(gobj);
    let ip = item_of(gobj);
    ext::it_8026B3A8(gobj);
    ext::Item_8026AE84(ip, 0x15FAE, 0x7F, 0x40);
    true
}

/// `itDrMarioPill_ShieldBounced` (identical to `itDrMarioPill_DmgDealt`).
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_ShieldBounced(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x29491CE3u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_ShieldBounced");
    ext::it_8026B3A8(gobj);
    let ip = item_of(gobj);
    ext::it_8026B3A8(gobj);
    ext::Item_8026AE84(ip, 0x15FAE, 0x7F, 0x40);
    true
}

/// `itDrMarioPill_EvtUnk`: `it_8026B894`.
#[inline(never)]
pub unsafe extern "C" fn itDrMarioPill_EvtUnk(gobj: *mut HSD_GObj, hobj: *mut HSD_GObj) {
    core::hint::black_box(0xEF64EE1Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itDrMarioPill_EvtUnk");
    ext::it_8026B894(gobj, hobj);
}

pred_i32! {
    itDrMarioPill_UnkMotion0_Anim_p => itDrMarioPill_UnkMotion0_Anim;
    itDrmariopill_UnkMotion0_Coll_p => itDrmariopill_UnkMotion0_Coll;
    itDrMarioPill_Motion2_Anim_p => itDrMarioPill_Motion2_Anim;
    itDrMariopill_Motion2_Coll_p => itDrMariopill_Motion2_Coll;
    itDrMarioPill_Motion6_Anim_p => itDrMarioPill_Motion6_Anim;
    itDrMarioPill_Motion6_Coll_p => itDrMarioPill_Motion6_Coll;
}

/// `it_803F75D0[]` (itdrmariopill.c).
pub static it_803F75D0: [ItemStateTable; 7] = [
    ItemStateTable { anim_id: 0, animated: Some(itDrMarioPill_UnkMotion0_Anim_p), physics_updated: Some(itDrMarioPill_UnkMotion0_Phys), collided: Some(itDrmariopill_UnkMotion0_Coll_p) },
    ItemStateTable { anim_id: 1, animated: Some(itDrMarioPill_Motion2_Anim_p), physics_updated: Some(itDrMarioPill_Motion2_Phys), collided: Some(itDrMariopill_Motion2_Coll_p) },
    ItemStateTable { anim_id: 2, animated: Some(itDrMarioPill_Motion2_Anim_p), physics_updated: Some(itDrMarioPill_Motion2_Phys), collided: Some(itDrMariopill_Motion2_Coll_p) },
    ItemStateTable { anim_id: 1, animated: Some(itDrMarioPill_Motion6_Anim_p), physics_updated: Some(itDrMarioPill_Motion6_Phys), collided: Some(itDrMarioPill_Motion6_Coll_p) },
    ItemStateTable { anim_id: 3, animated: Some(itDrMarioPill_Motion6_Anim_p), physics_updated: Some(itDrMarioPill_Motion6_Phys), collided: Some(itDrMarioPill_Motion6_Coll_p) },
    ItemStateTable { anim_id: 4, animated: Some(itDrMarioPill_Motion6_Anim_p), physics_updated: Some(itDrMarioPill_Motion6_Phys), collided: Some(itDrMarioPill_Motion6_Coll_p) },
    ItemStateTable { anim_id: 5, animated: Some(itDrMarioPill_Motion6_Anim_p), physics_updated: Some(itDrMarioPill_Motion6_Phys), collided: Some(itDrMarioPill_Motion6_Coll_p) },
];
