//! Typed adapters from the call shapes the character TUs declare (`tu/*/ext`, `stubs.rs`) to the
//! ports that already exist in the crates below `melee_chara`. A stub whose hook is unset calls the
//! adapter instead of panicking (see `port_hook!`). Every adapter only converts types; the
//! behaviour is the port's.
#![allow(non_snake_case, clippy::missing_safety_doc, unused_unsafe, static_mut_refs)]

use core::ffi::c_void;
use melee_types::*;

type G = *mut HSD_GObj;

/// Run a callback-taking port with an `unsafe extern "C"` game callback. The ports take Rust
/// `fn(G)` values and call them before returning, so the C callback goes through a trampoline
/// that reads it from a slot (saved and restored, so nested uses are fine).
static mut EV_SLOT: HSD_GObjEvent = None;
fn ev_tramp(g: G) {
    unsafe {
        match EV_SLOT {
            Some(f) => f(g),
            // an unset callback (an m-ex guest passed one the bridge could not resolve): skipped, logged once.
            // The console would branch to 0; skipping keeps the fighter running (the next frame's state code
            // still runs) instead of ending the game.
            None => warn_once(&EV_WARNED, "adapt: null HSD_GObjEvent callback skipped"),
        }
    }
}
fn with_ev<R>(cb: HSD_GObjEvent, f: impl FnOnce(fn(G)) -> R) -> R {
    unsafe {
        let prev = core::mem::replace(&mut EV_SLOT, cb);
        let r = f(ev_tramp);
        EV_SLOT = prev;
        r
    }
}

static EV_WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn warn_once(w: &std::sync::atomic::AtomicBool, msg: &str) {
    if !w.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("{msg}");
    }
}

type LineCb = Option<unsafe extern "C" fn(G, isize) -> bool>;
static mut LINE_SLOT: LineCb = None;
fn line_tramp(g: G, i: isize) -> bool {
    unsafe {
        match LINE_SLOT {
            Some(f) => f(g, i),
            // NULL floor-line filter: every line lands (mpColl_80044628_Floor's `cb == NULL ||` test). An m-ex
            // guest's unresolved filter arrives as None too (mex_guest::line_native logs it).
            None => true,
        }
    }
}

// ---- melee_fighter ----------------------------------------------------------------------------

pub fn ft_80082C74(g: G, cb: HSD_GObjEvent) {
    melee_core::referee_native!(ft_80082C74, [R(g, "HSD_GObj"), R(cb.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, ft_80082C74(g, cb)); // referee: entry hook (gen_entry_hooks.py)
    with_ev(cb, |c| melee_fighter::tu::ft_081b::ft_80082c74(g, c))
}
pub fn ft_8008403C(g: G, cb: HSD_GObjEvent) {
    melee_core::referee_native!(ft_8008403C, [R(g, "HSD_GObj"), R(cb.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, ft_8008403C(g, cb)); // referee: entry hook (gen_entry_hooks.py)
    with_ev(cb, |c| melee_fighter::tu::ft_081b::ft_8008403c(g, c))
}
pub fn ft_800841B8(g: G, cb: HSD_GObjEvent) {
    melee_core::referee_native!(ft_800841B8, [R(g, "HSD_GObj"), R(cb.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, ft_800841B8(g, cb)); // referee: entry hook (gen_entry_hooks.py)
    with_ev(cb, |c| melee_fighter::tu::ft_081b::ft_800841b8(g, c))
}
pub fn ft_80083A48(g: G, cb: HSD_GObjEvent) {
    melee_core::referee_native!(ft_80083A48, [R(g, "HSD_GObj"), R(cb.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, ft_80083A48(g, cb)); // referee: entry hook (gen_entry_hooks.py)
    with_ev(cb, |c| melee_fighter::tu::ft_081b::ft_80083a48(g, c))
}
/// Returns what the console leaves in r3 (see `ft_081b::ret::ft_800831cc`); the m-ex bridge hands it to the guest.
pub fn ft_800831CC(g: G, line_cb: LineCb, cb: HSD_GObjEvent) -> bool {
    melee_core::referee_native!(ft_800831CC, [R(g, "HSD_GObj"), R(line_cb.map_or(core::ptr::null_mut(), |f| f as *mut u8), ""), R(cb.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], i, ft_800831CC(g, line_cb, cb)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let prev = core::mem::replace(&mut LINE_SLOT, line_cb);
        let r = with_ev(cb, |c| melee_fighter::tu::ft_081b::ret::ft_800831cc(g, line_tramp, c));
        LINE_SLOT = prev;
        r
    }
}
pub fn ftCommon_8007EFC8(g: G, cb: HSD_GObjEvent) {
    melee_core::referee_native!(ftCommon_8007EFC8, [R(g, "HSD_GObj"), R(cb.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")], v, ftCommon_8007EFC8(g, cb)); // referee: entry hook (gen_entry_hooks.py)
    with_ev(cb, |c| melee_fighter::tu::ftcommon::ftcommon_8007efc8(g, c))
}
pub fn ftCo_8008D8E8(f: f32) -> i32 {
    melee_core::referee_native!(ftCo_8008D8E8, [F(f)], i, ftCo_8008D8E8(f)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftCo_Damage::ftCo_8008D8E8(f)
}
pub fn ftCo_8008E908(g: G, f: f32) {
    melee_core::referee_native!(ftCo_8008E908, [R(g, "HSD_GObj"), F(f)], v, ftCo_8008E908(g, f)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftCo_Damage::ftCo_8008E908(g, f)
}
pub fn ftCo_ScaleBy154(f: f32) -> f32 {
    melee_core::referee_native!(ftCo_ScaleBy154, [F(f)], f, ftCo_ScaleBy154(f)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftCo_Damage::ftCo_ScaleBy154(f)
}
pub fn Player_80031DC8(cb: fn(i32, i32)) {
    melee_core::referee_native!(Player_80031DC8, [R(cb as *mut u8, "")], v, Player_80031DC8(cb)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::player::player_80031dc8(cb)
}

// ---- melee_items ------------------------------------------------------------------------------

pub unsafe fn it_8029DD58(owner: G, pos: &Vec3, x10: i32, part: i32, facing_dir: f32) -> G {
    melee_core::referee_native!(it_8029DD58, [R(owner, "HSD_GObj"), P(pos as *const _ as *const u8, 12), I(x10), I(part), F(facing_dir)], p, it_8029DD58(owner, pos, x10, part, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itlinkbomb::it_8029DD58(owner as _, pos as *const Vec3 as *mut Vec3, x10 as _, part as _, facing_dir)
}
pub unsafe fn it_802A013C(facing_dir: f32, owner: G, pos: &Vec3, part: i32, x2c: i32) -> G {
    melee_core::referee_native!(it_802A013C, [F(facing_dir), R(owner, "HSD_GObj"), P(pos as *const _ as *const u8, 12), I(part), I(x2c)], p, it_802A013C(facing_dir, owner, pos, part, x2c)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itlinkboomerang::it_802A013C(facing_dir, owner as _, pos as *const Vec3 as *mut Vec3, part as _, x2c)
}
pub unsafe fn it_802A0534(boomerang: G, pos: &Vec3, angle: f32) {
    melee_core::referee_native!(it_802A0534, [R(boomerang, "HSD_GObj"), P(pos as *const _ as *const u8, 12), F(angle)], v, it_802A0534(boomerang, pos, angle)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itlinkboomerang::it_802A0534(boomerang as _, pos as *const Vec3 as *mut Vec3, angle)
}
pub unsafe fn it_802A8398(arrow: G, rpos: &Vec3, lpos: &Vec3) {
    melee_core::referee_native!(it_802A8398, [R(arrow, "HSD_GObj"), P(rpos as *const _ as *const u8, 12), P(lpos as *const _ as *const u8, 12)], v, it_802A8398(arrow, rpos, lpos)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itlinkarrow::it_802A8398(arrow as _, rpos as *const Vec3 as *mut Vec3, lpos as *const Vec3 as *mut Vec3)
}
pub unsafe fn it_802A83E0(facing_dir: f32, owner: G, pos: &Vec3, part: i32, xc: i32) -> G {
    melee_core::referee_native!(it_802A83E0, [F(facing_dir), R(owner, "HSD_GObj"), P(pos as *const _ as *const u8, 12), I(part), I(xc)], p, it_802A83E0(facing_dir, owner, pos, part, xc)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itlinkarrow::it_802A83E0(facing_dir, owner as _, pos as *const Vec3 as *mut Vec3, part as _, xc)
}
pub unsafe fn it_802AF1A4(facing_dir: f32, owner: G, pos: &Vec3, part: i32, x10: i32) -> G {
    melee_core::referee_native!(it_802AF1A4, [F(facing_dir), R(owner, "HSD_GObj"), P(pos as *const _ as *const u8, 12), I(part), I(x10)], p, it_802AF1A4(facing_dir, owner, pos, part, x10)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itlinkbow::it_802AF1A4(facing_dir, owner as _, pos as *const Vec3 as *mut Vec3, part as _, x10)
}
pub unsafe fn itLinkArrow_802A850C(arrow: G, rpos: &Vec3, lpos: &Vec3, angle: f32, charge: f32, max_charge: f32) {
    melee_core::referee_native!(itLinkArrow_802A850C, [R(arrow, "HSD_GObj"), P(rpos as *const _ as *const u8, 12), P(lpos as *const _ as *const u8, 12), F(angle), F(charge), F(max_charge)], v, itLinkArrow_802A850C(arrow, rpos, lpos, angle, charge, max_charge)); // referee: entry hook (gen_entry_hooks.py)
    let _ = melee_items::tu::itlinkarrow::itLinkArrow_802A850C(
        arrow as _,
        rpos as *const Vec3 as *mut Vec3,
        lpos as *const Vec3 as *mut Vec3,
        angle,
        charge,
        max_charge,
    );
}
pub unsafe fn it_802C1590(gobj: G, pos: *mut Vec3, kind: i32, facing_dir: f32) -> G {
    melee_core::referee_native!(it_802C1590, [R(gobj, "HSD_GObj"), P(pos, 12), I(kind), F(facing_dir)], p, it_802C1590(gobj, pos, kind, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itclimbersice::it_802C1590(gobj, pos, kind, facing_dir)
}
pub unsafe fn it_802C16F8(item: G) {
    melee_core::referee_native!(it_802C16F8, [R(item, "HSD_GObj")], v, it_802C16F8(item)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itclimbersice::it_802C16F8(item)
}
pub unsafe fn it_802C17DC(item: G) {
    melee_core::referee_native!(it_802C17DC, [R(item, "HSD_GObj")], v, it_802C17DC(item)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itclimbersice::it_802C17DC(item)
}
pub unsafe fn it_802C2750(item: G) {
    melee_core::referee_native!(it_802C2750, [R(item, "HSD_GObj")], v, it_802C2750(item)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itclimbersstring::it_802C2750(item)
}
pub unsafe fn it_802C27D4(parent: G, pos: *mut Vec3, motion_id: u32, dir: f32) -> G {
    melee_core::referee_native!(it_802C27D4, [R(parent, "HSD_GObj"), P(pos, 12), I(motion_id), F(dir)], p, it_802C27D4(parent, pos, motion_id, dir)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itclimbersstring::it_802C27D4(parent, pos, motion_id as i32, dir)
}
pub unsafe fn it_802C3810(item: G) {
    melee_core::referee_native!(it_802C3810, [R(item, "HSD_GObj")], v, it_802C3810(item)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itclimbersstring::it_802C3810(item)
}
pub unsafe fn it_802C3864(item: G) {
    melee_core::referee_native!(it_802C3864, [R(item, "HSD_GObj")], v, it_802C3864(item)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itclimbersstring::it_802C3864(item)
}
pub unsafe fn it_802C3950(item: G) {
    melee_core::referee_native!(it_802C3950, [R(item, "HSD_GObj")], v, it_802C3950(item)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itclimbersstring::it_802C3950(item)
}
pub unsafe fn it_802C8B28(gobj: G, pos: *mut Vec3, bone: u32, facing: f32) -> G {
    melee_core::referee_native!(it_802C8B28, [R(gobj, "HSD_GObj"), P(pos, 12), I(bone), F(facing)], p, it_802C8B28(gobj, pos, bone, facing)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itclinkmilk::it_802C8B28(gobj, pos, bone, facing)
}
pub unsafe fn it_802C8C34(item: G) {
    melee_core::referee_native!(it_802C8C34, [R(item, "HSD_GObj")], v, it_802C8C34(item)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itclinkmilk::it_802C8C34(item)
}
pub unsafe fn it_802F0F6C(owner: G, prev_pos: *mut Vec3, pos: *mut Vec3, kind: ItemKind, facing_dir: f32) {
    melee_core::referee_native!(it_802F0F6C, [R(owner, "HSD_GObj"), P(prev_pos, 12), P(pos, 12), I(kind), F(facing_dir)], v, it_802F0F6C(owner, prev_pos, pos, kind, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itcrazyhandbomb::it_802F0F6C(owner, prev_pos, pos, kind, facing_dir)
}
pub unsafe fn it_802F28C8(item: G, flag: i32, f: f32) {
    melee_core::referee_native!(it_802F28C8, [R(item, "HSD_GObj"), I(flag), F(f)], v, it_802F28C8(item, flag, f)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::it_2F28::it_802F28C8(item, flag, f)
}
pub unsafe fn itDrMarioPill_802C0DBC(item: G) {
    melee_core::referee_native!(itDrMarioPill_802C0DBC, [R(item, "HSD_GObj")], v, itDrMarioPill_802C0DBC(item)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itdrmariopill::itDrMarioPill_802C0DBC(item)
}
pub unsafe fn itDrMarioPill_Appeal_Spawn(gobj: G, pos: *mut Vec3, vitamin_idx: i32, kind: i32, facing_dir: f32) -> G {
    melee_core::referee_native!(itDrMarioPill_Appeal_Spawn, [R(gobj, "HSD_GObj"), P(pos, 12), I(vitamin_idx), I(kind), F(facing_dir)], p, itDrMarioPill_Appeal_Spawn(gobj, pos, vitamin_idx, kind, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itdrmariopill::itDrMarioPill_Appeal_Spawn(gobj, pos, vitamin_idx, kind, facing_dir)
}
pub unsafe fn itDrMarioPill_Spawn(gobj: G, pos: *mut Vec3, pick: i32, kind: i32, facing_dir: f32) {
    melee_core::referee_native!(itDrMarioPill_Spawn, [R(gobj, "HSD_GObj"), P(pos, 12), I(pick), I(kind), F(facing_dir)], v, itDrMarioPill_Spawn(gobj, pos, pick, kind, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itdrmariopill::itDrMarioPill_Spawn(gobj, pos, pick, kind, facing_dir)
}
pub unsafe fn Item_8026ABD8(gobj: G, pos: *mut Vec3, f: f32) {
    melee_core::referee_native!(Item_8026ABD8, [R(gobj, "HSD_GObj"), P(pos, 12), F(f)], v, Item_8026ABD8(gobj, pos, f)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::item::Item_8026ABD8(gobj, pos, f)
}

// ---- melee_runtime (lb / archive) -------------------------------------------------------------

pub unsafe fn lb_8000B1CC(jobj: *mut c_void, off: Option<&Vec3>, out: &mut Vec3) {
    melee_runtime::tu::lb_00B0::lb_8000B1CC(
        jobj as *mut HSD_JObj,
        off.map_or(core::ptr::null_mut(), |v| v as *const Vec3 as *mut Vec3),
        out,
    )
}
pub unsafe fn lbAnim_8001E8F8(tree: *mut FigaTree) -> f32 {
    melee_core::referee_native!(lbAnim_8001E8F8, [R(tree, "FigaTree")], f, lbAnim_8001E8F8(tree)); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::lbanim::lbAnim_8001E8F8(tree.as_ref())
}
/// `lbArchive_80017040(NULL, filename, out, name, ..., 0)`: `rest` is the tail after `out`
/// without its terminator.
pub unsafe fn lbArchive_80017040(dst: *mut c_void, filename: *const i8, out: *mut c_void, rest: &[*mut c_void]) {
    let mut v: std::vec::Vec<*mut c_void> = std::vec::Vec::with_capacity(rest.len() + 2);
    v.push(out);
    v.extend_from_slice(rest);
    v.push(core::ptr::null_mut());
    let _ = melee_runtime::tu::lbarchive::lbArchive_80017040(dst as *mut *mut HSD_Archive, filename as _, &v);
}
pub unsafe fn lbDvd_800178E8(a: i32, filename: *const i8, b: i32, c: i32, d: i32, e: i32, f: i32, g: i32, h: i32) {
    melee_runtime::tu::lbdvd::lbDvd_800178E8(a, filename, b, c, d, e, f, g as u8, h)
}
pub unsafe fn HSD_ArchiveGetPublicAddress(archive: *mut HSD_Archive, name: &str) -> *mut c_void {
    let mut buf: std::vec::Vec<i8> = name.bytes().map(|b| b as i8).collect();
    buf.push(0);
    melee_runtime::tu::archive::HSD_ArchiveGetPublicAddress(archive, buf.as_ptr())
}

// ---- HSD baselib on raw pointers --------------------------------------------------------------

pub unsafe fn HSD_Randi(max: i32) -> i32 {
    melee_core::referee_native!(HSD_Randi, [I(max)], i, HSD_Randi(max)); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::random::HSD_Randi_global(max)
}
pub unsafe fn HSD_Randf() -> f32 {
    melee_core::referee_native!(HSD_Randf, [], f, HSD_Randf()); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::random::HSD_Randf_global()
}
pub unsafe fn HSD_JObjSetMtxDirtySub(jobj: *mut HSD_JObj) {
    melee_core::referee_native!(HSD_JObjSetMtxDirtySub, [R(jobj, "HSD_JObj")], v, HSD_JObjSetMtxDirtySub(jobj)); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::jobj_ptr::HSD_JObjSetMtxDirtySub(jobj)
}
pub unsafe fn HSD_JObjGetDObj(jobj: *mut HSD_JObj) -> *mut HSD_DObj {
    melee_core::referee_native!(HSD_JObjGetDObj, [R(jobj, "HSD_JObj")], p, HSD_JObjGetDObj(jobj)); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::jobj_ptr::HSD_JObjGetDObj(jobj)
}
pub unsafe fn HSD_JObjAddDObj(jobj: *mut HSD_JObj, dobj: *mut HSD_DObj) {
    melee_core::referee_native!(HSD_JObjAddDObj, [R(jobj, "HSD_JObj"), R(dobj, "HSD_DObj")], v, HSD_JObjAddDObj(jobj, dobj)); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::jobj_ptr::HSD_JObjAddDObj(jobj, dobj)
}
pub unsafe fn HSD_JObjSetFlagsAll(jobj: *mut HSD_JObj, flags: u32) {
    melee_core::referee_native!(HSD_JObjSetFlagsAll, [R(jobj, "HSD_JObj"), I(flags)], v, HSD_JObjSetFlagsAll(jobj, flags)); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::jobj_ptr::HSD_JObjSetFlagsAll(jobj, flags)
}
pub unsafe fn HSD_JObjClearFlagsAll(jobj: *mut HSD_JObj, flags: u32) {
    melee_core::referee_native!(HSD_JObjClearFlagsAll, [R(jobj, "HSD_JObj"), I(flags)], v, HSD_JObjClearFlagsAll(jobj, flags)); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::jobj_ptr::HSD_JObjClearFlagsAll(jobj, flags)
}
pub unsafe fn HSD_JObjRemoveAll(jobj: *mut HSD_JObj) {
    melee_runtime::tu::jobj::HSD_JObjRemoveAll_ptr(jobj)
}
pub unsafe fn HSD_JObjAnimAll(jobj: *mut HSD_JObj) {
    melee_runtime::tu::jobj_ptr::HSD_JObjAnimAll(jobj)
}
pub unsafe fn HSD_JObjReqAnimAll(jobj: *mut HSD_JObj, frame: f32) {
    melee_core::referee_native!(HSD_JObjReqAnimAll, [R(jobj, "HSD_JObj"), F(frame)], v, HSD_JObjReqAnimAll(jobj, frame)); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::jobj_ptr::HSD_JObjReqAnimAll(jobj, frame)
}
pub unsafe fn HSD_JObjAddAnimAll(jobj: *mut HSD_JObj, anim: *mut HSD_AnimJoint, mat: *mut HSD_MatAnimJoint, shape: *mut HSD_ShapeAnimJoint) {
    melee_core::referee_native!(HSD_JObjAddAnimAll, [R(jobj, "HSD_JObj"), R(anim, "HSD_AnimJoint"), R(mat, "HSD_MatAnimJoint"), R(shape, "HSD_ShapeAnimJoint")], v, HSD_JObjAddAnimAll(jobj, anim, mat, shape)); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::jobj_ptr::HSD_JObjAddAnimAll(jobj, anim, mat, shape)
}
/// The stub's `(jobj, mtx, rmode, flags)` names are the C's `(jobj, vmtx, flags, rendermode)` by position.
pub unsafe fn HSD_JObjDispAll(jobj: *mut HSD_JObj, mtx: MtxPtr, flags: u32, rendermode: u32) {
    melee_runtime::tu::jobj::HSD_JObjDispAll(jobj, mtx as *const Mtx, flags, rendermode)
}
pub unsafe fn HSD_JObjSetTranslate(jobj: *mut HSD_JObj, v: *const Vec3) {
    melee_runtime::tu::jobj_ptr::HSD_JObjSetTranslate(jobj, v)
}
pub unsafe fn HSD_JObjSetRotationZ(jobj: *mut HSD_JObj, z: f32) {
    melee_runtime::tu::jobj_ptr::HSD_JObjSetRotationZ(jobj, z)
}
pub unsafe fn HSD_JObjGetMtxPtr(jobj: *mut HSD_JObj) -> MtxPtr {
    melee_runtime::tu::jobj_ptr::HSD_JObjGetMtxPtr(jobj) as MtxPtr
}
pub unsafe fn HSD_JObjCopyMtx(jobj: *mut HSD_JObj, mtx: MtxPtr) {
    melee_runtime::tu::jobj_ptr::HSD_JObjCopyMtx(jobj, mtx as *const c_void)
}
pub unsafe fn HSD_DObjAddAnimAll(dobj: *mut HSD_DObj, matanim: *mut c_void, aobj: *mut c_void) {
    melee_runtime::tu::dobj::hsd::HSD_DObjAddAnimAll(dobj, matanim as *mut HSD_MatAnim, aobj as *mut HSD_ShapeAnimDObj)
}
pub unsafe fn HSD_DObjLoadDesc(desc: *mut HSD_DObjDesc) -> *mut HSD_DObj {
    melee_core::referee_native!(HSD_DObjLoadDesc, [R(desc, "HSD_DObjDesc")], p, HSD_DObjLoadDesc(desc)); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::dobj::hsd::HSD_DObjLoadDesc(desc)
}
pub unsafe fn HSD_DObjRemoveAll(dobj: *mut HSD_DObj) {
    melee_runtime::tu::dobj::hsd::HSD_DObjRemoveAll(dobj)
}
pub unsafe fn HSD_DObjResolveRefsAll(dobj: *mut HSD_DObj, desc: *mut HSD_DObjDesc) {
    melee_core::referee_native!(HSD_DObjResolveRefsAll, [R(dobj, "HSD_DObj"), R(desc, "HSD_DObjDesc")], v, HSD_DObjResolveRefsAll(dobj, desc)); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::dobj::hsd::HSD_DObjResolveRefsAll(dobj, desc)
}

// ---- effects ----------------------------------------------------------------------------------

/// `efSync_Spawn(gfx_id, gobj, ...)`: `args` is the variadic tail (pointers, in `va_arg` order).
pub unsafe fn efSync_Spawn(id: i32, gobj: G, args: &[*mut c_void]) -> *mut c_void {
    melee_world::tu::efsync::efSync_Spawn(id, gobj, core::slice::from_raw_parts(args.as_ptr() as *const *const c_void, args.len()))
}
/// Same, for the TUs that carry the tail as register-width integers.
pub unsafe fn efSync_Spawn_usize(id: i32, gobj: G, args: &[usize]) -> *mut c_void {
    let v: std::vec::Vec<*mut c_void> = args.iter().map(|&a| a as *mut c_void).collect();
    efSync_Spawn(id, gobj, &v)
}

type QPtr = *mut melee_types::EF_QueuedEffect;
pub unsafe fn efAsync_LoadAsync(id: i32) {
    melee_core::referee_native!(efAsync_LoadAsync, [I(id)], v, efAsync_LoadAsync(id)); // referee: entry hook (gen_entry_hooks.py)
    melee_world::tu::efasync::efAsync_LoadAsync(id)
}
pub unsafe fn efAsync_LoadSync(id: i32) {
    melee_core::referee_native!(efAsync_LoadSync, [I(id)], v, efAsync_LoadSync(id)); // referee: entry hook (gen_entry_hooks.py)
    melee_world::tu::efasync::efAsync_LoadSync(id)
}
/// `efAsync_Spawn(gobj, head, kind, gfx, jobj)` with no variadic tail.
pub unsafe fn efAsync_Spawn_plain(gobj: G, q: *mut c_void, kind: u32, gfx: u32, jobj: *mut HSD_JObj) {
    melee_world::tu::efasync::efAsync_Spawn(gobj, q, kind, gfx, jobj, &[])
}
/// ... with one pointer tail argument.
pub unsafe fn efAsync_Spawn_ptr<T>(gobj: G, q: *mut c_void, kind: u32, gfx: u32, jobj: *mut HSD_JObj, arg: *const T) {
    melee_world::tu::efasync::efAsync_Spawn(gobj, q, kind, gfx, jobj, &[arg as *const c_void])
}
/// ... the `(gobj, head, i32 kind, i32 id, jobj, pos)` shape.
pub unsafe fn efAsync_Spawn_i32<T>(gobj: G, q: *mut c_void, kind: i32, id: i32, jobj: *mut HSD_JObj, arg: *mut T) {
    melee_world::tu::efasync::efAsync_Spawn(gobj, q, kind as u32, id as u32, jobj, &[arg as *const c_void])
}
/// ... the shape whose trailing slice starts with the JObj.
pub unsafe fn efAsync_Spawn_slice(gobj: G, q: *mut c_void, kind: u32, gfx: u32, args: &[*mut c_void]) {
    melee_world::tu::efasync::efAsync_Spawn(gobj, q as QPtr as *mut c_void, kind, gfx, args[0] as *mut HSD_JObj, core::slice::from_raw_parts(args[1..].as_ptr() as *const *const c_void, args.len() - 1))
}
/// ... the slice shape with the queue head passed as `*mut *mut c_void`.
pub unsafe fn efAsync_Spawn_slice_pp(gobj: G, q: *mut *mut c_void, kind: u32, gfx: u32, args: &[*mut c_void]) {
    efAsync_Spawn_slice(gobj, q as *mut c_void, kind, gfx, args)
}

// ---- cm/camera.c (game_camera) ----------------------------------------------------------------

fn subject_bone_pos(slot: i32) -> Option<Vec3> {
    unsafe {
        let g = melee_fighter::player::get_entity(slot);
        if g.is_null() {
            return None;
        }
        let s = melee_fighter::ftlib::ftlib_getcamerasubject(g);
        if s.is_null() {
            None
        } else {
            Some((*s).bone_pos)
        }
    }
}
pub fn Camera_8002E6FC(slot: i32) {
    melee_core::referee_native!(Camera_8002E6FC, [I(slot)], v, Camera_8002E6FC(slot)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { melee_world::tu::camera::Camera_8002E6FC(slot) }
}
pub fn Camera_8002E948(cb: unsafe extern "C" fn(*mut Vec3) -> bool) {
    melee_core::referee_native!(Camera_8002E948, [R(cb as *mut u8, "")], v, Camera_8002E948(cb)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { CAM_C_CB = Some(cb); melee_world::tu::camera::Camera_8002E948(Some(cam_c_tramp)) }
}
pub fn Camera_8002EB5C(v: f32) {
    melee_core::referee_native!(Camera_8002EB5C, [F(v)], v, Camera_8002EB5C(v)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { melee_world::tu::camera::Camera_8002EB5C(v) }
}
pub fn Camera_8002EC7C(v: f32) {
    melee_core::referee_native!(Camera_8002EC7C, [F(v)], v, Camera_8002EC7C(v)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { melee_world::tu::camera::Camera_8002EC7C(v) }
}
pub fn Camera_8002ED9C(v: f32) {
    melee_core::referee_native!(Camera_8002ED9C, [F(v)], v, Camera_8002ED9C(v)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { melee_world::tu::camera::Camera_8002ED9C(v) }
}
pub fn Camera_8002EEC8(fov: f32) {
    melee_core::referee_native!(Camera_8002EEC8, [F(fov)], v, Camera_8002EEC8(fov)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { melee_world::tu::camera::Camera_8002EEC8(fov) }
}
pub fn Camera_8002EF14() {
    melee_core::referee_native!(Camera_8002EF14, [], v, Camera_8002EF14()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { melee_world::tu::camera::Camera_8002EF14() }
}
pub fn Camera_8002F0E4(frames: i32) {
    melee_core::referee_native!(Camera_8002F0E4, [I(frames)], v, Camera_8002F0E4(frames)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { melee_world::tu::camera::Camera_8002F0E4(frames) }
}
pub fn Camera_8002F260() -> bool {
    melee_core::referee_native!(Camera_8002F260, [], i, Camera_8002F260()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { melee_world::tu::camera::Camera_8002F260() != 0 }
}
pub fn Camera_8002F274() {
    melee_core::referee_native!(Camera_8002F274, [], v, Camera_8002F274()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { melee_world::tu::camera::Camera_8002F274() }
}
pub fn Camera_SetModeToStandard() {
    melee_core::referee_native!(Camera_SetModeToStandard, [], v, Camera_SetModeToStandard()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { melee_world::tu::camera::Camera_SetModeToStandard() }
}
pub unsafe fn Camera_RequestQuake<P>(kind: impl Into<i64>, pos: *const P) {
    melee_world::tu::camera::Camera_RequestQuake(kind.into() as _, pos as *mut Vec3)
}
/// The boss-intro anchor callbacks: the camera keeps one and calls it every frame (one anchor at a time), so a slot
/// is enough; the trampolines widen the `bool` result to the `int` the C table returns.
static mut CAM_C_CB: Option<unsafe extern "C" fn(*mut Vec3) -> bool> = None;
unsafe extern "C" fn cam_c_tramp(p: *mut Vec3) -> i32 {
    match CAM_C_CB {
        Some(f) => f(p) as i32,
        None => 0,
    }
}
static mut CAM_RS_CB: Option<fn(*mut Vec3) -> bool> = None;
unsafe extern "C" fn cam_rs_tramp(p: *mut Vec3) -> i32 {
    match CAM_RS_CB {
        Some(f) => f(p) as i32,
        None => 0,
    }
}
pub fn Camera_8002E948_rs(cb: fn(*mut Vec3) -> bool) {
    unsafe { CAM_RS_CB = Some(cb); melee_world::tu::camera::Camera_8002E948(Some(cam_rs_tramp)) }
}

// ---- misc ports in lower crates / sibling modules ---------------------------------------------

pub fn ft_CheckGroundAndLedge(g: G, direction: i32) -> i32 {
    melee_core::referee_native!(ft_CheckGroundAndLedge, [R(g, "HSD_GObj"), I(direction)], i, ft_CheckGroundAndLedge(g, direction)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ft_081b::ft_check_ground_and_ledge(g, direction) as i32
}
pub fn ftCo_AirCatchHit_Coll(g: G) {
    melee_core::referee_native!(ftCo_AirCatchHit_Coll, [R(g, "HSD_GObj")], v, ftCo_AirCatchHit_Coll(g)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ft_081b::ftco_air_catch_hit_coll(g)
}
pub fn ftKb_Init_803B7548() -> *const ftLk_SpecialN_Vec3Group {
    crate::tu::ftkirby::ftKb_Init_803B7548.as_ptr() as *const ftLk_SpecialN_Vec3Group
}
pub fn OSReport(msg: &str) {
    melee_runtime::tu::os_report::OSReport(msg)
}
pub unsafe fn gm_8016B1D8() -> i32 {
    melee_core::referee_native!(gm_8016B1D8, [], i, gm_8016B1D8()); // referee: entry hook (gen_entry_hooks.py)
    melee_runtime::tu::gmvs_state::gm_8016B1D8()
}
pub unsafe fn ScriptGame_CapsMaxJumps(fp: &Fighter) -> i32 {
    melee_fighter::script_caps::ScriptGame_CapsMaxJumps(fp as *const Fighter as *mut Fighter)
}
pub unsafe fn ScriptGame_HitRuleSpecial(hit: *mut HitCapsule) {
    melee_runtime::tu::script_hit::ScriptGame_HitRuleSpecial(hit)
}
pub fn Mex_OnFloatDispatch(kind: i32, gobj: G) -> i32 {
    melee_runtime::tu::mex_data::Mex_OnFloatDispatch(kind, gobj as *mut c_void)
}

/// `ft_80459B88_hat(kind)`: `ft_80459B88.hats[kind]` (ftkirby.c data).
pub unsafe fn ft_80459B88_hat(kind: i32) -> *mut KirbyHatStruct {
    crate::tu::ftkirby::hat_table(kind as usize)
}
/// `CostumeListsForeachCharacter[kind].costume_list` (ftdata.c data, owned by melee_fighter).
pub unsafe fn CostumeListsForeachCharacter_costume_list(kind: i32) -> *mut UnkCostumeStruct {
    (*(&raw const melee_fighter::tu::ftdata::CostumeListsForeachCharacter))[kind as usize].costume_list
}

// ---- ft/ftcoll.c, ftcommon.c, ... (melee_fighter) ---------------------------------------------
// The character TUs declare the same C function with several Rust spellings (`*mut c_void` for a
// descriptor, `i32` for an enum, `&mut Fighter` for a pointer); these adapters accept them all.

/// A pointer-ish argument (`*mut T`, `*const T`, `&mut T`).
pub trait AsPtr {
    fn p(self) -> *mut c_void;
}
impl<T> AsPtr for *mut T {
    fn p(self) -> *mut c_void {
        self as *mut c_void
    }
}
impl<T> AsPtr for *const T {
    fn p(self) -> *mut c_void {
        self as *mut c_void
    }
}
impl<T> AsPtr for &mut T {
    fn p(self) -> *mut c_void {
        self as *mut T as *mut c_void
    }
}
/// An integer-ish argument.
pub trait AsI {
    fn i(self) -> i64;
}
macro_rules! as_i {
    ($($t:ty),*) => {$(impl AsI for $t { fn i(self) -> i64 { self as i64 } })*};
}
as_i!(i32, u32, u8, i8, i16, u16, usize, isize);
/// A game callback argument (`HSD_GObjEvent`, or the same pointer as `*mut c_void`).
pub trait AsCb {
    fn cb(self) -> HSD_GObjEvent;
}
impl AsCb for HSD_GObjEvent {
    fn cb(self) -> HSD_GObjEvent {
        self
    }
}
impl AsCb for *mut c_void {
    fn cb(self) -> HSD_GObjEvent {
        unsafe { core::mem::transmute::<*mut c_void, HSD_GObjEvent>(self) }
    }
}

#[inline]
unsafe fn fighter_of<'a>(g: G) -> &'a mut Fighter {
    &mut *((*g).user_data as *mut Fighter)
}

pub fn ftColl_8007ABD0<D: AsI>(hit: *mut HitCapsule, damage: D, g: G) {
    melee_fighter::tu::ftcoll::ftColl_8007ABD0(hit, damage.i() as u32, g)
}
pub fn ftColl_8007AFF8(g: G) {
    melee_core::referee_native!(ftColl_8007AFF8, [R(g, "HSD_GObj")], v, ftColl_8007AFF8(g)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftcoll::ftColl_8007AFF8(g)
}
pub fn ftColl_8007B064(g: G, idx: i32) {
    melee_core::referee_native!(ftColl_8007B064, [R(g, "HSD_GObj"), I(idx)], v, ftColl_8007B064(g, idx)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftcoll::ftColl_8007B064(g, idx)
}
pub fn ftColl_8007B0C0<S: AsI>(g: G, state: S) {
    melee_fighter::tu::ftcoll::ftColl_8007B0C0(g, state.i() as u32)
}
pub fn ftColl_8007B128<S: AsI>(g: G, bone_id: i32, state: S) {
    melee_fighter::tu::ftcoll::ftColl_8007B128(g, bone_id, state.i() as u32)
}
pub fn ftColl_8007B1B8<P: AsPtr, C: AsCb>(g: G, shield: P, cb: C) {
    melee_fighter::tu::ftcoll::ftColl_8007B1B8(g, shield.p() as *const ShieldDesc, cb.cb())
}
pub fn ftColl_8007B62C(g: G, v: i32) {
    melee_core::referee_native!(ftColl_8007B62C, [R(g, "HSD_GObj"), I(v)], v, ftColl_8007B62C(g, v)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftcoll::ftColl_8007B62C(g, v)
}
pub fn ftColl_8007B760(g: G, v: i32) {
    melee_core::referee_native!(ftColl_8007B760, [R(g, "HSD_GObj"), I(v)], v, ftColl_8007B760(g, v)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftcoll::ftColl_8007B760(g, v)
}
pub fn ftColl_CreateAbsorbHit<P: AsPtr>(g: G, desc: P) {
    melee_fighter::tu::ftcoll::ftColl_CreateAbsorbHit(g, desc.p() as *const AbsorbDesc)
}
pub fn ftColl_CreateReflectHit<P: AsPtr, C: AsCb>(g: G, desc: P, cb: C) {
    melee_fighter::tu::ftcoll::ftColl_CreateReflectHit(g, desc.p() as *const ReflectDesc, cb.cb())
}
pub fn ftColl_HurtboxInit<P: AsPtr>(fp: *mut Fighter, hurt: *mut FighterHurtCapsule, init: P) {
    melee_fighter::tu::ftcoll::ftColl_HurtboxInit(fp, hurt, init.p() as *const ftHurtboxInit)
}
pub fn ftCommon_8007DA24<P: AsPtr>(fp: P) {
    melee_fighter::ftcommon::update_facing_outside_deadzone(unsafe { &mut *(fp.p() as *mut Fighter) })
}
pub fn ftCommon_GrabMash(fp: *mut Fighter, decrement: f32) -> i32 {
    melee_core::referee_native!(ftCommon_GrabMash, [R(fp, "Fighter"), F(decrement)], i, ftCommon_GrabMash(fp, decrement)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::ftcommon2::grab_mash(unsafe { &mut *fp }, decrement) as i32
}
pub fn ftCommon_InitGrab(fp: *mut Fighter, a: i32, b: f32) {
    melee_core::referee_native!(ftCommon_InitGrab, [R(fp, "Fighter"), I(a), F(b)], v, ftCommon_InitGrab(fp, a, b)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::ftcommon2::init_grab(unsafe { &mut *fp }, a, b)
}
pub fn ftCommon_SetAccessory(fp: *mut Fighter, joint: *mut HSD_Joint) {
    melee_fighter::ftcommon3::set_accessory(unsafe { &mut *fp }, joint)
}
pub fn ft_800892A0(g: G) {
    melee_core::referee_native!(ft_800892A0, [R(g, "HSD_GObj")], v, ft_800892A0(g)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::stale::renew_attack_instance(unsafe { fighter_of(g) })
}
pub fn ft_PlaySFX(fp: *mut Fighter, sfx: i32, vol: u8, pan: u8) {
    melee_core::referee_native!(ft_PlaySFX, [R(fp, "Fighter"), I(sfx), I(vol), I(pan)], v, ft_PlaySFX(fp, sfx, vol, pan)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::ft0877::play_sfx(unsafe { &mut *fp }, sfx, vol, pan)
}
pub fn ftParts_GetBoneIndex(fp: *mut Fighter, part: i32) -> Fighter_Part {
    melee_core::referee_native!(ftParts_GetBoneIndex, [R(fp, "Fighter"), I(part)], i, ftParts_GetBoneIndex(fp, part)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::ftdmgfall::ftparts_get_bone_index(unsafe { &*fp }, part) as Fighter_Part
}
pub fn ftAnim_GetNextJointInTree(joint: *mut *mut HSD_Joint, idx: *mut i32) {
    unsafe { melee_fighter::tu::ftanim::ftAnim_GetNextJointInTree(&mut *joint, &mut *idx) }
}
pub fn ftAnim_GetNextMatAnimJointInTree(joint: *mut *mut HSD_MatAnimJoint, idx: *mut i32) {
    unsafe { melee_fighter::tu::ftanim::ftAnim_GetNextMatAnimJointInTree(&mut *joint, &mut *idx) }
}
pub fn fighter_x2040_alloc_data() -> *mut c_void {
    (&raw mut melee_fighter::tu::fighter::fighter_x2040_alloc_data) as *mut c_void
}

/// `HSD_PadMasterStatus[port].button` (baselib/controller.c; the game's raw master pad table).
pub unsafe fn HSD_PadMasterStatus_button(port: i32) -> u32 {
    (*(&raw const melee_runtime::tu::controller::HSD_PadMasterStatus))[port as usize].button as u32
}
/// `HSD_AObjGetEndFrame(aobj)` (aobj.h inline).
pub unsafe fn HSD_AObjGetEndFrame(aobj: *mut HSD_AObj) -> f32 {
    melee_runtime::tu::aobj::HSD_AObjGetEndFrame(aobj)
}

// ---- ft/ftparts.c, ft/ftmaterial.c (melee_fighter) --------------------------------------------

pub unsafe fn ftParts_8007487C(desc: *mut FtPartsDesc, vis: *mut FtPartsVis, costume_id: u32, a: *mut DObjList, b: *mut DObjList) {
    melee_fighter::tu::ftparts::ftParts_8007487C(desc, vis, costume_id, a, b)
}
pub unsafe fn ftParts_800753D4<P: AsPtr>(fp: *mut Fighter, x0: *mut Fighter_804D6540_x0_t, joint: P) {
    melee_fighter::tu::ftparts::ftParts_800753D4(fp, x0, joint.p() as *mut HSD_Joint)
}
pub unsafe fn ftParts_800755E8(fp: *mut Fighter, part: *mut Fighter_804D6540_x0_t) {
    melee_core::referee_native!(ftParts_800755E8, [R(fp, "Fighter"), R(part, "Fighter_804D6540_x0_t")], v, ftParts_800755E8(fp, part)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftparts::ftParts_800755E8(fp, part)
}
pub unsafe fn ftParts_80075650(gobj: G, jobj: *mut HSD_JObj, list: *mut DObjList) {
    melee_core::referee_native!(ftParts_80075650, [R(gobj, "HSD_GObj"), R(jobj, "HSD_JObj"), R(list, "DObjList")], v, ftParts_80075650(gobj, jobj, list)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftparts::ftParts_80075650(gobj, jobj, list)
}
pub unsafe fn ftPartsPObjSetDefaultClass() {
    melee_core::referee_native!(ftPartsPObjSetDefaultClass, [], v, ftPartsPObjSetDefaultClass()); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftparts::ftPartsPObjSetDefaultClass()
}
pub unsafe fn ftPartsPObjClearDefaultClass() {
    melee_core::referee_native!(ftPartsPObjClearDefaultClass, [], v, ftPartsPObjClearDefaultClass()); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftparts::ftPartsPObjClearDefaultClass()
}
pub unsafe fn ftMaterial_800BFB4C(gobj: G, color: *const _GXColor) {
    melee_core::referee_native!(ftMaterial_800BFB4C, [R(gobj, "HSD_GObj"), R(color, "_GXColor")], v, ftMaterial_800BFB4C(gobj, color)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftmaterial::ftMaterial_800BFB4C(gobj, color)
}
/// `hsdChangeClass(mobj, &ftMObj)`.
pub unsafe fn hsdChangeClass_ftMObj(mobj: *mut HSD_MObj) {
    melee_runtime::tu::class::hsdChangeClass(mobj.cast(), melee_fighter::tu::ftmaterial::ftMObj_ptr().cast());
}

/// `it_802B62D0(gobj, pos, is_smash_missile, dir)` with the C `bool` as a Rust `bool`.
pub unsafe fn it_802B62D0(gobj: G, pos: *mut Vec3, is_smash: bool, dir: f32) -> G {
    melee_core::referee_native!(it_802B62D0, [R(gobj, "HSD_GObj"), P(pos, 12), I(is_smash), F(dir)], p, it_802B62D0(gobj, pos, is_smash, dir)); // referee: entry hook (gen_entry_hooks.py)
    melee_items::tu::itsamusmissile::it_802B62D0(gobj, pos, is_smash as i32, dir)
}
pub unsafe fn ftBossLib_8015C208(gobj: G, out: *mut Vec3) {
    melee_core::referee_native!(ftBossLib_8015C208, [R(gobj, "HSD_GObj"), P(out, 12)], v, ftBossLib_8015C208(gobj, out)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftbosslib::ftBossLib_8015C208(gobj, &mut *out)
}
pub unsafe fn ftAnim_SetAnimRate(gobj: G, rate: f32) {
    melee_core::referee_native!(ftAnim_SetAnimRate, [R(gobj, "HSD_GObj"), F(rate)], v, ftAnim_SetAnimRate(gobj, rate)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftanim::ftAnim_SetAnimRate(gobj, rate)
}
pub unsafe fn Fighter_ChangeMotionState(gobj: G, msid: i32, flags: u32, anim_start: f32, anim_speed: f32, anim_blend: f32, arg3: G) {
    melee_core::referee_native!(Fighter_ChangeMotionState, [R(gobj, "HSD_GObj"), I(msid), I(flags), F(anim_start), F(anim_speed), F(anim_blend), R(arg3, "HSD_GObj")], v, Fighter_ChangeMotionState(gobj, msid, flags, anim_start, anim_speed, anim_blend, arg3)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::fighter::Fighter_ChangeMotionState(gobj, msid as _, flags as _, anim_start, anim_speed, anim_blend, arg3)
}
pub unsafe fn ftAnim_8006EBA4(gobj: G) {
    melee_core::referee_native!(ftAnim_8006EBA4, [R(gobj, "HSD_GObj")], v, ftAnim_8006EBA4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    melee_fighter::tu::ftanim::ftAnim_8006EBA4(gobj)
}
