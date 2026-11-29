//! Native port of src/melee/it/kinds/itclimbersice.c (Ice Climbers' ice block): the spawn
//! helpers, the four motion state callbacks (`it_803F7668`), the Logic90 hooks and the collision
//! callbacks. Callees in other TUs go through `ext` (named like the C, settable by the tests and
//! the engine); callees already ported in this crate are called directly. The C `bool` callbacks
//! are `-> bool`; the state table stores `i32`-returning wrappers (`*_p`), since `HSD_GObjPredicate`
//! is `int (*)(HSD_GObj*)`. Checked by tests/tu_itclimbersice.rs.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_imports, dead_code)]

use core::ffi::c_void;
use core::ptr::null_mut;
use melee_types::*;

/// `ITEM_ANIM_UPDATE` (src/melee/it/forward.h): `1 << 1`.
pub const ITEM_ANIM_UPDATE: u32 = 1 << 1;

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
    fn Item_80268B18(a0: *mut SpawnItem) -> *mut HSD_GObj => unsafe { crate::tu::item::Item_80268B18(a0) };
    fn Item_80268E5C(a0: *mut HSD_GObj, a1: i32, a2: u32) => unsafe { crate::tu::item::Item_80268E5C(a0, a1, a2) };
    fn Item_8026A8EC(a0: *mut HSD_GObj) => unsafe { crate::tu::item::Item_8026A8EC(a0) };
    fn db_80225DD8(a0: *mut HSD_GObj, a1: *mut HSD_GObj) => unsafe { crate::tu::dbitem::db_80225DD8(a0, a1) };
    fn efAsync_Spawn(a0: *mut HSD_GObj, a1: *mut c_void, a2: u32, a3: u32, a4: *mut HSD_JObj, a5: &[EfArg]);
    fn efLib_DestroyAll(a0: *mut HSD_GObj) => unsafe { melee_world::tu::efn::eflib::efLib_DestroyAll(a0) };
    fn ftKb_SpecialNIc_80108CE8(a0: *mut HSD_GObj, a1: *mut HSD_GObj);
    fn ftPp_Init_8011F16C(a0: *mut HSD_GObj, a1: *mut HSD_GObj);
    fn itColl_BounceOffShield(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::it_2725::itColl_BounceOffShield(a0) as _ };
    fn itColl_BounceOffVictim(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::itColl_BounceOffVictim(a0) };
    fn it_8026B3A8(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026b3a8(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026B894(a0: *mut HSD_GObj, a1: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_8026b894(&mut *((*a0).user_data as *mut Item), a1) as _ };
    fn it_8026BB68(a0: *mut HSD_GObj, a1: *mut Vec) => unsafe { crate::tu::it_26B1::it_8026BB68(a0, a1 as _) };
    fn it_8026BD6C(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026bd6c(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026BD84(a0: *mut HSD_GObj) => unsafe { crate::itlib::it_8026bd84(&mut *((*a0).user_data as *mut Item)) };
    fn it_8026D62C(a0: *mut HSD_GObj, a1: Option<unsafe extern "C" fn(*mut HSD_GObj)>) => unsafe { crate::tu::itgroundcoll::it_8026D62C(a0, a1) };
    fn it_8026DAA8(a0: *mut HSD_GObj) -> i32 => unsafe { crate::tu::itgroundcoll::it_8026DAA8(a0) };
    fn it_8026E15C(a0: *mut HSD_GObj, a1: Option<unsafe extern "C" fn(*mut HSD_GObj)>) => unsafe { crate::tu::itgroundcoll::it_8026E15C(a0, a1) };
    fn it_80272460(a0: *mut HitCapsule, a1: u32, a2: *mut HSD_GObj) => unsafe { crate::tu::itcoll::it_80272460(a0, a1, a2) };
    fn it_80272860(a0: *mut HSD_GObj, a1: f32, a2: f32) => unsafe { crate::itlib3::it_80272860(&mut *((*a0).user_data as *mut Item), a1, a2) };
    fn it_80272980(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_80272980(a0) };
    fn it_80272F7C(a0: *mut HSD_JObj, a1: f32) => unsafe { crate::tu::it_2725::it_80272F7C(a0, a1) };
    fn it_80273030(a0: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_80273030(&mut *((*a0).user_data as *mut Item)) as _ };
    fn it_80274658(a0: *mut HSD_GObj, a1: f32) -> i32 => unsafe { crate::itlib3::it_80274658(&mut *((*a0).user_data as *mut Item), a1) };
    fn it_802750F8(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_802750F8(a0) };
    fn it_80275158(a0: *mut HSD_GObj, a1: f32) => unsafe { crate::tu::it_2725::it_80275158(a0, a1) };
    fn it_80276308(a0: *mut HSD_GObj) -> i32 => unsafe { crate::itlib::it_80276308(&mut *((*a0).user_data as *mut Item)) };
    fn it_80276CB8(a0: *mut HSD_GObj) => unsafe { crate::tu::itmaplib::it_80276CB8(a0) };
    fn it_8027770C(a0: *mut HSD_GObj) -> i32 => unsafe { crate::itkinds10::it_8027770c(&mut *((*a0).user_data as *mut Item)) as _ };
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
    }
    // Data defined in other TUs (the tests set them).
    pub static mut attrs: *mut ItemAttr = unsafe { core::mem::zeroed() };
    pub use crate::tu::it_3F14::it_804D6D28;
}
// END GENERATED EXT

spawn_inl!();
spawn_parent_inl!();

/// `it_803F7668`'s predicate form: the C callbacks return `bool`, the table stores `int`.
use crate::tu::kinds_inl::pred_i32; // the named `_p` shims, recorded for the oracles by address

#[inline]
unsafe fn item_of(g: *mut HSD_GObj) -> *mut Item {
    (*g).user_data as *mut Item
}

/// `ip->xC4_article_data->x4_specialAttributes` as a `T`.
#[inline]
unsafe fn sa<'a, T>(ip: *mut Item) -> &'a T {
    &*((*(*ip).xC4_article_data).x4_specialAttributes as *const T)
}

/// `HSD_JObjGetChild(jobj)` (NULL-safe).
#[inline]
unsafe fn HSD_JObjGetChild(j: *mut HSD_JObj) -> *mut HSD_JObj {
    if j.is_null() {
        null_mut()
    } else {
        (*j).child
    }
}

/// `Item_TickLifetime` (src/melee/it/inlines.h, static inline).
#[inline]
unsafe fn Item_TickLifetime(ip: *mut Item) -> bool {
    if (*ip).xD44_lifeTimer <= 0.0 {
        return true;
    }
    (*ip).xD44_lifeTimer -= 1.0;
    false
}

/// `itResetVelocity` (src/melee/it/inlines.h, static inline).
#[inline]
unsafe fn itResetVelocity(ip: *mut Item) {
    (*ip).x40_vel.x = 0.0;
    (*ip).x40_vel.y = 0.0;
    (*ip).x40_vel.z = 0.0;
}

/// `Item_ApplyFallingPhysics` (src/melee/it/inlines.h, static inline).
#[inline]
unsafe fn Item_ApplyFallingPhysics(gobj: *mut HSD_GObj) {
    let ip = item_of(gobj);
    let attrs = &*(*ip).xCC_item_attr;
    ext::it_80272860(gobj, attrs.x10_fall_speed, attrs.x14_fall_speed_max);
    ext::it_80274658(gobj, (*ext::it_804D6D28).x68_float);
}

/// C `ABS(x)`: `(x) < 0 ? -(x) : (x)`.
#[inline]
fn c_abs(x: f32) -> f32 {
    if x < 0.0 {
        -x
    } else {
        x
    }
}

// ---- spawn helpers (static inline in the C) ----------------------------------------------------

/// `itClimbersIce_sub_x4` (static inline): `lifeTimer -= attr->x4`.
pub unsafe fn itClimbersIce_sub_x4(gobj: *mut HSD_GObj) {
    melee_core::ct!("itClimbersIce_sub_x4");
    let ip = item_of(gobj);
    let attr = sa::<itClimbersIceAttributes>(ip);
    (*ip).xD44_lifeTimer -= attr.x4;
}

/// `itClimbersice_Spawn` (static inline): the ice's effect, picked by kind.
pub unsafe fn itClimbersice_Spawn(gobj: *mut HSD_GObj, spawn1: u32, spawn2: u32) {
    melee_core::ct!("itClimbersice_Spawn");
    let child = HSD_JObjGetChild((*gobj).hsd_obj as *mut HSD_JObj);
    let ip = item_of(gobj);
    if (*ip).kind == It_Kind_IceClimber_Ice {
        ext::efAsync_Spawn(gobj, &mut (*ip).xBC0 as *mut _ as *mut c_void, 3, spawn1, child, &[EfArg::F32P(&(*ip).facing_dir)]);
    } else {
        ext::efAsync_Spawn(gobj, &mut (*ip).xBC0 as *mut _ as *mut c_void, 3, spawn2, child, &[EfArg::F32P(&(*ip).facing_dir)]);
    }
}

/// `itClimbersice_Spawn2` (static inline): the ice's child effect (no facing argument).
pub unsafe fn itClimbersice_Spawn2(gobj: *mut HSD_GObj) {
    melee_core::ct!("itClimbersice_Spawn2");
    let child = HSD_JObjGetChild((*gobj).hsd_obj as *mut HSD_JObj);
    let ip = item_of(gobj);
    if (*ip).kind == It_Kind_IceClimber_Ice {
        ext::efAsync_Spawn(gobj, &mut (*ip).xBC0 as *mut _ as *mut c_void, 0, 0x4E9, child, &[]);
    } else {
        ext::efAsync_Spawn(gobj, &mut (*ip).xBC0 as *mut _ as *mut c_void, 0, 0x4AE, child, &[]);
    }
}

// ---- spawn / lifecycle -----------------------------------------------------------------------

/// `it_802C1590` (itclimbersice.c): spawn an ice block for `parent_gobj`.
#[inline(never)]
pub unsafe extern "C" fn it_802C1590(parent_gobj: *mut HSD_GObj, pos: *mut Vec3, kind: enum_t, facing_dir: f32) -> *mut HSD_GObj {
    core::hint::black_box(0x1FCF1D5Eu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C1590");
    melee_core::referee_native!(it_802C1590, [R(parent_gobj, "HSD_GObj"), P(pos, 12), I(kind), F(facing_dir)], p, it_802C1590(parent_gobj, pos, kind, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    let mut spawn: SpawnItem = core::mem::zeroed();
    spawn.kind = kind;
    Item_InitSpawnPositionFromParent(&mut spawn, parent_gobj, pos);
    Item_InitSpawnCommonFields(&mut spawn, parent_gobj, facing_dir, true);
    let item_gobj = ext::Item_80268B18(&mut spawn);
    if !item_gobj.is_null() {
        let ip = item_of(item_gobj);
        (*ip).xDD4_itemVar.climbersice.x0 = (*ip).owner as *mut Item_GObj;
        (*ip).xDD4_itemVar.climbersice.set_x8_b0(0);
        (*ip).xDD4_itemVar.climbersice.x4 = (*(*ip).xCC_item_attr).x60_scale;
        itClimbersice_Spawn2(item_gobj);
        it_802C1A58(item_gobj);
        ext::db_80225DD8(item_gobj, parent_gobj);
        ext::it_8026B3A8(item_gobj);
        ext::it_802750F8(item_gobj);
    }
    item_gobj
}

/// `it_802C16F8` (itclimbersice.c): launch the ice along its facing direction.
#[inline(never)]
pub unsafe extern "C" fn it_802C16F8(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x0793EB44u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C16F8");
    melee_core::referee_native!(it_802C16F8, [R(gobj, "HSD_GObj")], v, it_802C16F8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let sa = sa::<itClimbersIceAttributes>(ip);
    (*ip).x40_vel.x = sa.x10 * (*ip).facing_dir;
    (*ip).x40_vel.z = 0.0;
    (*ip).x40_vel.y = 0.0;
    ext::it_80275158(gobj, sa.x0);
    (*ip).xDD4_itemVar.climbersice.set_x8_b0(1);
    ext::it_80272980(gobj);
    itClimbersice_Spawn(gobj, 0x4ea, 0x4af);
    it_802C1AE4(gobj);
}

/// `it_802C17DC` (itclimbersice.c): `Item_8026A8EC`.
#[inline(never)]
pub unsafe extern "C" fn it_802C17DC(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x876BFA58u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C17DC");
    melee_core::referee_native!(it_802C17DC, [R(gobj, "HSD_GObj")], v, it_802C17DC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::Item_8026A8EC(gobj);
}

/// `it_2725_Logic90_Destroyed` (itclimbersice.c): release the owning climber's ice reference.
#[inline(never)]
pub unsafe extern "C" fn it_2725_Logic90_Destroyed(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xA2ABCFCCu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_2725_Logic90_Destroyed");
    let ip = item_of(gobj);
    if !(*ip).xDD4_itemVar.climbersice.x0.is_null() {
        if (*ip).kind == It_Kind_IceClimber_Ice {
            ext::ftPp_Init_8011F16C((*ip).xDD4_itemVar.climbersice.x0 as *mut HSD_GObj, gobj);
        } else {
            ext::ftKb_SpecialNIc_80108CE8((*ip).xDD4_itemVar.climbersice.x0 as *mut HSD_GObj, gobj);
        }
    }
    (*ip).xDD4_itemVar.climbersice.x0 = null_mut();
}

/// `it_802C1854` (itclimbersice.c): bounce off a slope while sliding; true once it stops.
#[inline(never)]
pub unsafe extern "C" fn it_802C1854(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x9DC35591u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C1854");
    melee_core::referee_native!(it_802C1854, [R(gobj, "HSD_GObj")], i, it_802C1854(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let coll: *mut CollData = &mut (*ip).x378_itemColl;
    let sa = sa::<itClimbersIceAttributes>(ip);
    let mut result = false;

    if (*ip).x378_itemColl.env_flags & 0x18000 != 0 {
        let normal_x = (*coll).floor.normal.x;
        let normal_sign: i32 = if normal_x < 0.0 { -1 } else { 1 };
        let vel_sign: i32 = if (*ip).x40_vel.x < 0.0 { -1 } else { 1 };
        let delta: f32;

        if vel_sign != normal_sign {
            delta = sa.x1C * (normal_x * sa.x14);
        } else {
            delta = sa.x18 * (normal_x * sa.x14);
        }
        (*ip).x40_vel.x += delta;

        if c_abs((*ip).x40_vel.x) < sa.x24 {
            ext::it_8026BD84(gobj);
            ext::it_8026BD6C(gobj);
            it_802C1950(gobj);
            ext::efLib_DestroyAll(gobj);
            result = true;
        }
    }
    result
}

/// `it_802C1950` (itclimbersice.c): zero the velocity and enter motion 0.
#[inline(never)]
pub unsafe extern "C" fn it_802C1950(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xF455FF96u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C1950");
    melee_core::referee_native!(it_802C1950, [R(gobj, "HSD_GObj")], v, it_802C1950(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    itResetVelocity(ip);
    ext::Item_80268E5C(gobj, 0, ITEM_ANIM_UPDATE);
}

// ---- motion 0 --------------------------------------------------------------------------------

/// `itClimbersice_UnkMotion0_Anim`: shrink the ice's scale while it is armed.
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion0_Anim(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xC9F96590u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersice_UnkMotion0_Anim");
    melee_core::referee_native!(itClimbersice_UnkMotion0_Anim, [R(gobj, "HSD_GObj")], i, itClimbersice_UnkMotion0_Anim(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let jobj = (*gobj).hsd_obj as *mut HSD_JObj;
    let sa = sa::<itClimbersIceAttributes>(ip);
    let child = if jobj.is_null() { null_mut() } else { (*jobj).child };

    if (*ip).xDD4_itemVar.climbersice.x8_b0() != 0 {
        (*ip).xDD4_itemVar.climbersice.x4 *= sa.x28;
        ext::it_80272F7C(child, (*ip).xDD4_itemVar.climbersice.x4);
        if (*ip).xDD4_itemVar.climbersice.x4 < 0.01 {
            return true;
        }
    }
    false
}

/// `itClimbersice_UnkMotion0_Phys` (empty).
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion0_Phys(_gobj: *mut HSD_GObj) { core::hint::black_box(0x61945485u32); /* fn identity */ melee_core::ct!("itClimbersice_UnkMotion0_Phys");}

/// `itClimbersice_UnkMotion0_Coll`.
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion0_Coll(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xDA9A9EE7u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersice_UnkMotion0_Coll");
    melee_core::referee_native!(itClimbersice_UnkMotion0_Coll, [R(gobj, "HSD_GObj")], i, itClimbersice_UnkMotion0_Coll(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026D62C(gobj, Some(it_802C1A58));
    ext::it_80276CB8(gobj);
    false
}

/// `it_802C1A58`: enter motion 1.
#[inline(never)]
pub unsafe extern "C" fn it_802C1A58(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x3E9CEA26u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C1A58");
    melee_core::referee_native!(it_802C1A58, [R(gobj, "HSD_GObj")], v, it_802C1A58(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::Item_80268E5C(gobj, 1, ITEM_ANIM_UPDATE);
}

// ---- motion 1 --------------------------------------------------------------------------------

/// `itClimbersice_UnkMotion1_Anim` (returns false).
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion1_Anim(_gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xAEEE4B71u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersice_UnkMotion1_Anim");
    melee_core::referee_native!(itClimbersice_UnkMotion1_Anim, [R(_gobj, "HSD_GObj")], i, itClimbersice_UnkMotion1_Anim(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    false
}

/// `itClimbersice_UnkMotion1_Phys`: fall.
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion1_Phys(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x7660F81Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersice_UnkMotion1_Phys");
    melee_core::referee_native!(itClimbersice_UnkMotion1_Phys, [R(gobj, "HSD_GObj")], v, itClimbersice_UnkMotion1_Phys(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let ip = item_of(gobj);
    let attrs = &*(*ip).xCC_item_attr;
    ext::it_80272860(gobj, attrs.x10_fall_speed, attrs.x14_fall_speed_max);
}

/// `itClimbersice_UnkMotion1_Coll`.
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion1_Coll(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x8063F996u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersice_UnkMotion1_Coll");
    melee_core::referee_native!(itClimbersice_UnkMotion1_Coll, [R(gobj, "HSD_GObj")], i, itClimbersice_UnkMotion1_Coll(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026E15C(gobj, Some(it_802C1950));
    false
}

/// `it_802C1AE4`: spawn the shatter effects and enter motion 2.
#[inline(never)]
pub unsafe extern "C" fn it_802C1AE4(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x4B63703Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802C1AE4");
    melee_core::referee_native!(it_802C1AE4, [R(gobj, "HSD_GObj")], v, it_802C1AE4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    itClimbersice_Spawn(gobj, 0x4eb, 0x4b0);
    ext::Item_80268E5C(gobj, 2, ITEM_ANIM_UPDATE);
}

// ---- motion 2 --------------------------------------------------------------------------------

/// `itClimbersice_UnkMotion2_Anim`: tick the lifetime.
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion2_Anim(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x759D0ADAu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersice_UnkMotion2_Anim");
    melee_core::referee_native!(itClimbersice_UnkMotion2_Anim, [R(gobj, "HSD_GObj")], i, itClimbersice_UnkMotion2_Anim(gobj)); // referee: entry hook (gen_entry_hooks.py)
    Item_TickLifetime(item_of(gobj))
}

/// `itClimbersice_Phys_inline` (static inline): the sliding hitbox, `dmg = |vx * x30| + x2C`.
pub unsafe fn itClimbersice_Phys_inline(gobj: *mut HSD_GObj) {
    melee_core::ct!("itClimbersice_Phys_inline");
    let ip = item_of(gobj);
    let sa = sa::<itClimbersIceAttributes>(ip);
    let dmg = (melee_core::ppc::fcvt_u32(c_abs((*ip).x40_vel.x * (sa.x30 as f32)))).wrapping_add(sa.x2C as u32);
    ext::it_80272460(&mut (*ip).x5D4_hitboxes[0].hit, dmg, gobj);
}

/// `itClimbersice_UnkMotion2_Phys`: slide while `it_802C1854` is still false.
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion2_Phys(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x99E40F07u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersice_UnkMotion2_Phys");
    melee_core::referee_native!(itClimbersice_UnkMotion2_Phys, [R(gobj, "HSD_GObj")], v, itClimbersice_UnkMotion2_Phys(gobj)); // referee: entry hook (gen_entry_hooks.py)
    if it_802C1854(gobj) {
        itClimbersice_Phys_inline(gobj);
    }
}

/// `itClimbersice_Coll` (static inline): true when the ice should be destroyed.
pub unsafe fn itClimbersice_Coll(gobj: *mut HSD_GObj) -> bool {
    melee_core::ct!("itClimbersice_Coll");
    let ip = item_of(gobj);
    let sa = sa::<itClimbersIceAttributes>(ip);
    if ext::it_80276308(gobj) != 0 {
        if c_abs((*ip).x40_vel.x) <= sa.xC {
            ext::it_8027770C(gobj);
            ext::it_80272980(gobj);
            itClimbersIce_sub_x4(gobj);
        } else {
            return true;
        }
    }
    false
}

/// `itClimbersice_UnkMotion2_Coll`.
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion2_Coll(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xDD8638CDu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersice_UnkMotion2_Coll");
    melee_core::referee_native!(itClimbersice_UnkMotion2_Coll, [R(gobj, "HSD_GObj")], i, itClimbersice_UnkMotion2_Coll(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_8026D62C(gobj, Some(fn_802C1D44));
    ext::it_80276CB8(gobj);
    itClimbersice_Coll(gobj)
}

/// `fn_802C1D44`: enter motion 3 and clear the effects.
#[inline(never)]
pub unsafe extern "C" fn fn_802C1D44(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xED4E201Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("fn_802C1D44");
    melee_core::referee_native!(fn_802C1D44, [R(gobj, "HSD_GObj")], v, fn_802C1D44(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::Item_80268E5C(gobj, 3, ITEM_ANIM_UPDATE);
    ext::efLib_DestroyAll(gobj);
}

// ---- motion 3 --------------------------------------------------------------------------------

/// `itClimbersice_UnkMotion3_Anim`: tick the lifetime.
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion3_Anim(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xC2226013u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersice_UnkMotion3_Anim");
    melee_core::referee_native!(itClimbersice_UnkMotion3_Anim, [R(gobj, "HSD_GObj")], i, itClimbersice_UnkMotion3_Anim(gobj)); // referee: entry hook (gen_entry_hooks.py)
    Item_TickLifetime(item_of(gobj))
}

/// `itClimbersice_UnkMotion3_Phys`: fall, then the hitbox.
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion3_Phys(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x1A025A66u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersice_UnkMotion3_Phys");
    melee_core::referee_native!(itClimbersice_UnkMotion3_Phys, [R(gobj, "HSD_GObj")], v, itClimbersice_UnkMotion3_Phys(gobj)); // referee: entry hook (gen_entry_hooks.py)
    Item_ApplyFallingPhysics(gobj);
    itClimbersice_Phys_inline(gobj);
}

/// `itClimbersice_UnkMotion3_Coll`.
#[inline(never)]
pub unsafe extern "C" fn itClimbersice_UnkMotion3_Coll(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x95A81404u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersice_UnkMotion3_Coll");
    melee_core::referee_native!(itClimbersice_UnkMotion3_Coll, [R(gobj, "HSD_GObj")], i, itClimbersice_UnkMotion3_Coll(gobj)); // referee: entry hook (gen_entry_hooks.py)
    if ext::it_8026DAA8(gobj) & 1 != 0 {
        itClimbersice_Spawn(gobj, 0x4eb, 0x4b0);
        ext::Item_80268E5C(gobj, 2, ITEM_ANIM_UPDATE);
    }
    itClimbersice_Coll(gobj)
}

// ---- Logic90 hooks ---------------------------------------------------------------------------

/// `itClimbersIce_Logic90_DmgDealt`: always true.
#[inline(never)]
pub unsafe extern "C" fn itClimbersIce_Logic90_DmgDealt(_arg0: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x22FF2F7Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersIce_Logic90_DmgDealt");
    true
}

/// `itClimbersIce_Logic90_Reflected`: `it_80273030`.
#[inline(never)]
pub unsafe extern "C" fn itClimbersIce_Logic90_Reflected(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x46EEA16Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersIce_Logic90_Reflected");
    ext::it_80273030(gobj)
}

/// `itClimbersIce_Logic90_Clanked`: always true.
#[inline(never)]
pub unsafe extern "C" fn itClimbersIce_Logic90_Clanked(_arg0: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xB6FCAADAu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersIce_Logic90_Clanked");
    true
}

/// `it_2725_Logic90_HitShield`: bounce off the victim while slow enough, else break.
#[inline(never)]
pub unsafe extern "C" fn it_2725_Logic90_HitShield(gobj: *mut HSD_GObj) -> bool {
    core::hint::black_box(0xC3C27FF7u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_2725_Logic90_HitShield");
    let ip = item_of(gobj);
    let attr = &*(*ip).xCC_item_attr;
    let sa = sa::<itClimbersIceAttributes>(ip);

    if c_abs((*ip).x40_vel.x) <= sa.xC {
        ext::itColl_BounceOffVictim(gobj);
        ext::it_80272980(gobj);
        let scale = attr.x58;
        (*ip).x40_vel.x *= scale;
        (*ip).x40_vel.y *= scale;
        (*ip).x40_vel.z *= scale;
        itClimbersIce_sub_x4(gobj);
        if (*ip).xD44_lifeTimer < sa.x8 {
            return true;
        }
    } else {
        return true;
    }
    false
}

/// `itClimbersIce_Logic90_Absorbed`: always true.
#[inline(never)]
pub unsafe extern "C" fn itClimbersIce_Logic90_Absorbed(_arg0: *mut HSD_GObj) -> bool {
    core::hint::black_box(0x23BF7656u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersIce_Logic90_Absorbed");
    true
}

/// `itClimbersIce_Logic90_ShieldBounced`: `itColl_BounceOffShield`.
#[inline(never)]
pub unsafe extern "C" fn itClimbersIce_Logic90_ShieldBounced(gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x2CB48385u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersIce_Logic90_ShieldBounced");
    ext::itColl_BounceOffShield(gobj)
}

/// `itClimbersIce_Logic90_EvtUnk`: forget the climber reference, then `it_8026B894`.
#[inline(never)]
pub unsafe extern "C" fn itClimbersIce_Logic90_EvtUnk(gobj: *mut HSD_GObj, ref_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x7F9E8765u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("itClimbersIce_Logic90_EvtUnk");
    let ip = item_of(gobj);
    if (*ip).xDD4_itemVar.climbersice.x0 as *mut HSD_GObj == ref_gobj {
        (*ip).xDD4_itemVar.climbersice.x0 = null_mut();
    }
    ext::it_8026B894(gobj, ref_gobj);
}

// ---- state table -----------------------------------------------------------------------------

pred_i32! {
    itClimbersice_UnkMotion0_Anim_p => itClimbersice_UnkMotion0_Anim;
    itClimbersice_UnkMotion0_Coll_p => itClimbersice_UnkMotion0_Coll;
    itClimbersice_UnkMotion1_Anim_p => itClimbersice_UnkMotion1_Anim;
    itClimbersice_UnkMotion1_Coll_p => itClimbersice_UnkMotion1_Coll;
    itClimbersice_UnkMotion2_Anim_p => itClimbersice_UnkMotion2_Anim;
    itClimbersice_UnkMotion2_Coll_p => itClimbersice_UnkMotion2_Coll;
    itClimbersice_UnkMotion3_Anim_p => itClimbersice_UnkMotion3_Anim;
    itClimbersice_UnkMotion3_Coll_p => itClimbersice_UnkMotion3_Coll;
}

/// `it_803F7668[]` (itclimbersice.c).
pub static it_803F7668: [ItemStateTable; 4] = [
    ItemStateTable { anim_id: -1, animated: Some(itClimbersice_UnkMotion0_Anim_p), physics_updated: Some(itClimbersice_UnkMotion0_Phys), collided: Some(itClimbersice_UnkMotion0_Coll_p) },
    ItemStateTable { anim_id: -1, animated: Some(itClimbersice_UnkMotion1_Anim_p), physics_updated: Some(itClimbersice_UnkMotion1_Phys), collided: Some(itClimbersice_UnkMotion1_Coll_p) },
    ItemStateTable { anim_id: 0, animated: Some(itClimbersice_UnkMotion2_Anim_p), physics_updated: Some(itClimbersice_UnkMotion2_Phys), collided: Some(itClimbersice_UnkMotion2_Coll_p) },
    ItemStateTable { anim_id: 0, animated: Some(itClimbersice_UnkMotion3_Anim_p), physics_updated: Some(itClimbersice_UnkMotion3_Phys), collided: Some(itClimbersice_UnkMotion3_Coll_p) },
];
