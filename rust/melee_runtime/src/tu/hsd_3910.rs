//! Port of src/sysdolphin/baselib/hsd_3910.c, split from gobj.c upstream (doldecomp 598987cf3): HSD_GObj_803910D8, HSD_GObj_80391120, HSD_GObj_803911C0, HSD_GObj_80391260, HSD_GObj_803912A8, HSD_GObj_FogCallback, HSD_GObj_JObjCallback, HSD_GObj_LObjCallback.
#![allow(non_snake_case, non_upper_case_globals, static_mut_refs, clippy::missing_safety_doc)]

use melee_types::inline::ref_DEC;
use melee_types::*;
use super::gobj_native::{self as gn, *};
use super::gobj_native::*;
use super::gobj_native::{at, hsd_assert};
use super::memory::HSD_MemAlloc;
use super::objalloc::{HSD_ObjAlloc, HSD_ObjAllocInit, HSD_ObjFree};
use core::ffi::c_void;
use core::ptr::null_mut;
use super::gobj::*;
use super::gobj::ext;

/// `HSD_GObj_LObjCallback`: render callback of a light GObj.
pub unsafe fn HSD_GObj_LObjCallback(gobj: *mut HSD_GObj, _unused: i32) {
    melee_core::ct!("HSD_GObj_LObjCallback");
    melee_core::referee_native!(HSD_GObj_LObjCallback, [R(gobj, "HSD_GObj"), I(_unused)], v, HSD_GObj_LObjCallback(gobj, _unused)); // referee: entry hook (gen_entry_hooks.py)
    ext::HSD_LObj_803668EC((*gobj).hsd_obj as *mut HSD_LObj);
    ext::HSD_LObjSetupInit(ext::HSD_CObjGetCurrent());
}

/// `HSD_GObj_JObjCallback`: render callback of a jobj GObj (flags from `HSD_GObj_80390EB8`).
pub unsafe fn HSD_GObj_JObjCallback(gobj: *mut HSD_GObj, arg1: i32) {
    melee_core::ct!("HSD_GObj_JObjCallback");
    melee_core::referee_native!(HSD_GObj_JObjCallback, [R(gobj, "HSD_GObj"), I(arg1)], v, HSD_GObj_JObjCallback(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let jobj = (*gobj).hsd_obj as *mut HSD_JObj;
    ext::HSD_JObjDispAll(jobj, core::ptr::null_mut(), HSD_GObj_80390EB8(arg1), 0);
}

/// `HSD_GObj_FogCallback`.
pub unsafe fn HSD_GObj_FogCallback(gobj: *mut HSD_GObj, _unused: i32) {
    melee_core::ct!("HSD_GObj_FogCallback");
    melee_core::referee_native!(HSD_GObj_FogCallback, [R(gobj, "HSD_GObj"), I(_unused)], v, HSD_GObj_FogCallback(gobj, _unused)); // referee: entry hook (gen_entry_hooks.py)
    ext::HSD_FogSet((*gobj).hsd_obj as *mut HSD_Fog);
}

/// `HSD_GObj_803912A8`: append `arg1` to the function-table chain, return the count before it.
pub unsafe fn HSD_GObj_803912A8(arg0: *mut _HSD_GObjLibInitDataType, arg1: *mut GObjFuncs) -> u8 {
    melee_core::ct!("HSD_GObj_803912A8");
    melee_core::referee_native!(HSD_GObj_803912A8, [R(arg0, "_HSD_GObjLibInitDataType"), R(arg1, "GObjFuncs")], i, HSD_GObj_803912A8(arg0, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let mut pcur: *mut *mut GObjFuncs = &mut (*arg0).funcs;
    let mut n: u8 = 0;
    while !(*pcur).is_null() {
        let cur = *pcur;
        pcur = &mut (*cur).next;
        n = n.wrapping_add((*cur).size);
    }
    *pcur = arg1;
    (**pcur).next = null_mut();
    n
}

/// `HSD_GObj_80391120`: drop one reference of an HSD object and delete it (`hsdDelete`: the
/// class's `release` then `destroy`) when it was the last.
pub unsafe extern "C" fn HSD_GObj_80391120(obj: *mut melee_types::HSD_Obj) {
    melee_core::ct!("HSD_GObj_80391120");
    melee_core::referee_native!(HSD_GObj_80391120, [R(obj, "HSD_Obj")], v, HSD_GObj_80391120(obj)); // referee: entry hook (gen_entry_hooks.py)
    if !obj.is_null() && ref_dec(obj) {
        let info = (*obj).parent.class_info;
        ((*info).release.unwrap())(obj.cast());
        ((*info).destroy.unwrap())(obj.cast());
    }
}

pub unsafe extern "C" fn HSD_GObj_803911C0(obj: *mut melee_types::HSD_Obj) {
    melee_core::ct!("HSD_GObj_803911C0");
    melee_core::referee_native!(HSD_GObj_803911C0, [R(obj, "HSD_Obj")], v, HSD_GObj_803911C0(obj)); // referee: entry hook (gen_entry_hooks.py)
    HSD_GObj_80391120(obj);
}

pub unsafe fn HSD_GObj_80391260(arg0: *mut _HSD_GObjLibInitDataType) {
    melee_core::ct!("HSD_GObj_80391260");
    melee_core::referee_native!(HSD_GObj_80391260, [R(arg0, "_HSD_GObjLibInitDataType")], v, HSD_GObj_80391260(arg0)); // referee: entry hook (gen_entry_hooks.py)
    if HSD_GObj_80408600[0].is_none() {
        HSD_GObj_80408600[0] = Some(HSD_GObj_80391120);
        HSD_GObj_80408600[3] = Some(HSD_GObj_803911C0);
    }
    // gobjinit.c registers `HSD_LObjRemoveAll` and `HSD_JObjRemoveAll` as the light / jobj kinds' release functions.
    // They were missing (None), so freeing a GObj never released its light or model tree: retail resets the scene heap
    // after a scene, but an in-match stage switch (melee_modes::tu::stage_hop) leaked every outgoing stage model,
    // ~0.2-0.6 MB of heap 0 per switch (the full-game plan's milestone 0, risk R2).
    if HSD_GObj_80408600[1].is_none() {
        unsafe extern "C" fn lobj_remove(o: *mut melee_types::HSD_Obj) {
            super::lobj::native::HSD_LObjRemoveAll(o.cast());
        }
        unsafe extern "C" fn jobj_remove(o: *mut melee_types::HSD_Obj) {
            super::jobj::HSD_JObjRemoveAll_ptr(o.cast());
        }
        HSD_GObj_80408600[1] = Some(lobj_remove);
        HSD_GObj_80408600[2] = Some(jobj_remove);
    }
    HSD_GObj_80408610.funcs = HSD_GObj_80408600.as_mut_ptr();
    let mut count = HSD_GObj_803912A8(arg0, &mut HSD_GObj_80408610);
    HSD_GObj_CameraKind = count;
    count = count.wrapping_add(1);
    HSD_GObj_LightKind = count as i8;
    count = count.wrapping_add(1);
    HSD_GObj_JObjKind = count;
    count = count.wrapping_add(1);
    HSD_GObj_FogKind = count as i8;
}

/// `HSD_GObj_803910D8`: render the scene for a camera GObj (set current, walk, end).
pub unsafe fn HSD_GObj_803910D8(gobj: *mut HSD_GObj, _renderpass: i32) {
    melee_core::ct!("HSD_GObj_803910D8");
    melee_core::referee_native!(HSD_GObj_803910D8, [R(gobj, "HSD_GObj"), I(_renderpass)], v, HSD_GObj_803910D8(gobj, _renderpass)); // referee: entry hook (gen_entry_hooks.py)
    if super::cobj::HSD_CObjSetCurrent((*gobj).hsd_obj.cast()) {
        HSD_GObj_80390ED0(gobj, 7);
        super::cobj::HSD_CObjEndCurrent();
    }
}
