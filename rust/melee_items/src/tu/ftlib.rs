//! Native port of the leaf accessors of `src/melee/ft/ftlib.c` that item code calls. The functions only read
//! or write fields of the `Fighter` behind `gobj->user_data`, so they live here, below `melee_fighter`
//! (which owns the rest of ftlib.c), and `melee_items` TUs reach them without a dependency cycle.
//! Checked by tests/native_ftlib.rs against the C bodies (gen/native/ftlib_ref.c).
#![allow(non_snake_case, clippy::missing_safety_doc)]

use melee_types::*;

#[inline(always)]
unsafe fn GET_FIGHTER(gobj: *mut HSD_GObj) -> *mut Fighter {
    (*gobj).user_data as *mut Fighter
}

pub unsafe fn ftLib_IsFighter(arg: *mut HSD_GObj) -> bool {
    melee_core::ct!("ftLib_IsFighter");
    melee_core::referee_native!(ftLib_IsFighter, [R(arg, "HSD_GObj")], i, ftLib_IsFighter(arg)); // referee: entry hook (gen_entry_hooks.py)
    !arg.is_null() && (*arg).classifier as i32 == HSD_GOBJ_CLASS_FIGHTER as i32
}

pub unsafe fn ftLib_GetPos(gobj: *mut HSD_GObj, pos: *mut Vec) {
    melee_core::ct!("ftLib_GetPos");
    melee_core::referee_native!(ftLib_GetPos, [R(gobj, "HSD_GObj"), P(pos, 12)], v, ftLib_GetPos(gobj, pos)); // referee: entry hook (gen_entry_hooks.py)
    *pos = (*GET_FIGHTER(gobj)).cur_pos;
}

pub unsafe fn ftLib_GetFacingDir(gobj: *mut HSD_GObj) -> f32 {
    melee_core::ct!("ftLib_GetFacingDir");
    melee_core::referee_native!(ftLib_GetFacingDir, [R(gobj, "HSD_GObj")], f, ftLib_GetFacingDir(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*GET_FIGHTER(gobj)).facing_dir
}

pub unsafe fn ftLib_GetPartJObj(gobj: *mut HSD_GObj, part: u32) -> *mut HSD_JObj {
    melee_core::ct!("ftLib_GetPartJObj");
    melee_core::referee_native!(ftLib_GetPartJObj, [R(gobj, "HSD_GObj"), I(part)], p, ftLib_GetPartJObj(gobj, part)); // referee: entry hook (gen_entry_hooks.py)
    (*(*GET_FIGHTER(gobj)).parts.offset(part as isize)).joint
}

pub unsafe fn ftLib_GetGroundAir(gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("ftLib_GetGroundAir");
    melee_core::referee_native!(ftLib_GetGroundAir, [R(gobj, "HSD_GObj")], i, ftLib_GetGroundAir(gobj)); // referee: entry hook (gen_entry_hooks.py)
    // The C reads GET_FIGHTER(gobj)->ground_or_air (GC +0xE0) of any gobj, and itmariocape's
    // it_2725_Logic41_PickedUp passes the cape item's own gobj. On the console that word of an Item is
    // xD4_dynamicBones[0].dyn_desc.count (0xD4 + 8 + 4); the native layouts differ, so the same cast read another
    // Item field here (0x1C5 where retail returned 0: the live referee, referee.md 10.17)
    if (*gobj).classifier as i32 == HSD_GOBJ_CLASS_ITEM {
        return (*((*gobj).user_data as *mut Item)).xD4_dynamicBones[0].dyn_desc.count as i32;
    }
    (*GET_FIGHTER(gobj)).ground_or_air as i32
}

pub unsafe fn ftLib_GetPlayerIndex(gobj: *mut HSD_GObj) -> u8 {
    melee_core::ct!("ftLib_GetPlayerIndex");
    melee_core::referee_native!(ftLib_GetPlayerIndex, [R(gobj, "HSD_GObj")], i, ftLib_GetPlayerIndex(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*GET_FIGHTER(gobj)).player_idx as u8
}

pub unsafe fn ftLib_GetTeam(gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("ftLib_GetTeam");
    melee_core::referee_native!(ftLib_GetTeam, [R(gobj, "HSD_GObj")], i, ftLib_GetTeam(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*GET_FIGHTER(gobj)).team as i32
}

pub unsafe fn ftLib_GetScale(gobj: *mut HSD_GObj) -> f32 {
    melee_core::ct!("ftLib_GetScale");
    melee_core::referee_native!(ftLib_GetScale, [R(gobj, "HSD_GObj")], f, ftLib_GetScale(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*GET_FIGHTER(gobj)).x34_scale.y
}

pub unsafe fn ftLib_GetLStick(gobj: *mut HSD_GObj, x: *mut f32, y: *mut f32) {
    melee_core::ct!("ftLib_GetLStick");
    melee_core::referee_native!(ftLib_GetLStick, [R(gobj, "HSD_GObj"), P(x, 4), P(y, 4)], v, ftLib_GetLStick(gobj, x, y)); // referee: entry hook (gen_entry_hooks.py)
    let fp = GET_FIGHTER(gobj);
    *x = (*fp).input.lstick[0].x;
    *y = (*fp).input.lstick[0].y;
}

pub unsafe fn ftLib_IsHoldingItem(gobj: *mut HSD_GObj, arg1: *mut HSD_GObj) -> bool {
    melee_core::ct!("ftLib_IsHoldingItem");
    melee_core::referee_native!(ftLib_IsHoldingItem, [R(gobj, "HSD_GObj"), R(arg1, "HSD_GObj")], i, ftLib_IsHoldingItem(gobj, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let fp = GET_FIGHTER(gobj);
    (*fp).item_gobj == arg1 || (*fp).x1978 == arg1
}

pub unsafe fn ftLib_GetHeldSpecialItem(gobj: *mut HSD_GObj) -> *mut HSD_GObj {
    melee_core::ct!("ftLib_GetHeldSpecialItem");
    melee_core::referee_native!(ftLib_GetHeldSpecialItem, [R(gobj, "HSD_GObj")], p, ftLib_GetHeldSpecialItem(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*GET_FIGHTER(gobj)).x1984_heldItemSpec
}

pub unsafe fn ftLib_GetPosDelta(gobj: *mut HSD_GObj, v: *mut Vec) {
    melee_core::ct!("ftLib_GetPosDelta");
    melee_core::referee_native!(ftLib_GetPosDelta, [R(gobj, "HSD_GObj"), P(v, 12)], v, ftLib_GetPosDelta(gobj, v)); // referee: entry hook (gen_entry_hooks.py)
    *v = (*GET_FIGHTER(gobj)).pos_delta;
}

pub unsafe fn ftLib_GetMotionId(gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("ftLib_GetMotionId");
    melee_core::referee_native!(ftLib_GetMotionId, [R(gobj, "HSD_GObj")], i, ftLib_GetMotionId(gobj)); // referee: entry hook (gen_entry_hooks.py)
    (*GET_FIGHTER(gobj)).motion_id as i32
}

/// `ftCommon_GetModelScale` (ftcommon.c): `fp->x34_scale.y * fp->co_attrs.model_scaling`.
pub unsafe fn ftCommon_GetModelScale(fp: *mut Fighter) -> f32 {
    melee_core::ct!("ftCommon_GetModelScale");
    melee_core::referee_native!(ftCommon_GetModelScale, [R(fp, "Fighter")], f, ftCommon_GetModelScale(fp)); // referee: entry hook (gen_entry_hooks.py)
    (*fp).x34_scale.y * (*fp).co_attrs.model_scaling
}

pub unsafe fn ftLib_GetModelScale(gobj: *mut HSD_GObj) -> f32 {
    melee_core::ct!("ftLib_GetModelScale");
    melee_core::referee_native!(ftLib_GetModelScale, [R(gobj, "HSD_GObj")], f, ftLib_GetModelScale(gobj)); // referee: entry hook (gen_entry_hooks.py)
    ftCommon_GetModelScale(GET_FIGHTER(gobj))
}
