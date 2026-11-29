//! src/melee/ft/kinds/ftSamus/ftsamusspecialn.c plus the Samus inlines (`inlines.h`). FMA: `fma_sites.py` reports one fused site in `ftSs_SpecialS_8012A074` (`position.x += x34 * facing_dir`).
#![allow(non_snake_case, unused_unsafe)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use crate::stubs as st;
#[allow(unused_imports)]
use melee_types::{Fighter, HSD_GObj};
#[allow(unused_imports)]
#[allow(unused_imports)]
#[allow(unused_imports)]
#[allow(unused_imports)]
#[allow(unused_imports)]
#[allow(unused_imports)]
#[allow(unused_imports)]
#[allow(unused_imports)]
#[allow(unused_imports)]
#[allow(unused_imports)]
use melee_core::fp::fmadds;
use core::ffi::{c_char, c_void};
use core::ptr::null_mut;
use melee_types::*;

/// `ftSs_Unk3_803CE6B8` (ftsamusspecialn.c): the charge-loop sound ids.
pub static ftSs_Unk3_803CE6B8: [u32; 5] = [0x0003F7A6, 0x0003F7A9, 0x0003F7AC, 0x0003F7AF, 0x0003F7B2];

type G = *mut HSD_GObj;

/// Calls into other TUs (settable hooks; unset they run the port).
pub mod ext {
    use melee_types::*;
    pub use crate::tu::ftcaptainspecialn::ext::{efSync_Spawn, EFSYNC_SPAWN};
    crate::port_hook!(LB_8000B1CC, lb_8000B1CC, melee_runtime::tu::lb_00B0::lb_8000B1CC, (jobj: *mut HSD_JObj, off: *mut Vec3, out: *mut Vec3));
    crate::port_hook!(EFLIB_DESTROYALL, efLib_DestroyAll, melee_world::tu::efn::eflib::efLib_DestroyAll, (gobj: *mut HSD_GObj));
    crate::port_hook!(IT_802B5974, it_802B5974, melee_items::tu::itsamuschargeshot::it_802B5974, (gobj: *mut HSD_GObj));
    crate::port_hook!(IT_802B62D0, it_802B62D0, crate::adapt::it_802B62D0, (gobj: *mut HSD_GObj, pos: *mut Vec3, is_smash: bool, dir: f32) -> *mut HSD_GObj);
}

#[inline(always)]
unsafe fn fpg(g: G) -> *mut Fighter {
    (*g).user_data as *mut Fighter
}

/// `ftCheckThrowB0` (ft/inlines.h): test and clear throw_flags_b0.
pub(crate) unsafe fn ftCheckThrowB0(fp: *mut Fighter) -> bool {
    melee_core::ct!("ftCheckThrowB0");
    if (*fp).x2210.x0.throw_flags_b0() != 0 {
        (*fp).x2210.x0.set_throw_flags_b0(0);
        true
    } else {
        false
    }
}

/// `ftSamus_destroyAllEF` (inlines.h).
unsafe fn ftSamus_destroyAllEF(gobj: G) {
    if !gobj.is_null() {
        let fp = fpg(gobj);
        if (*fp).u.ss.x2234 != 0 {
            ext::efLib_DestroyAll(gobj);
            (*fp).u.ss.x2234 = 0;
        }
    }
}

/// `ftSamus_UnkAndDestroyAllEF` (inlines.h).
unsafe fn ftSamus_UnkAndDestroyAllEF(gobj: G) {
    if !gobj.is_null() {
        let fp = fpg(gobj);
        let x222c = (*fp).u.ss.x222C;
        if !x222c.is_null() {
            ext::it_802B5974(x222c);
            (*fp).u.ss.x222C = core::ptr::null_mut();
        }
        ftSamus_destroyAllEF(gobj);
    }
}

/// `ftSs_SpecialN_80129258` (ftsamusspecialn.c).
pub extern "C" fn ftSs_SpecialN_80129258(gobj: G) {
    melee_core::ct!("ftSs_SpecialN_80129258");
    melee_core::referee_native!(ftSs_SpecialN_80129258, [R(gobj, "HSD_GObj")], v, ftSs_SpecialN_80129258(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        if !gobj.is_null() {
            let fp = fpg(gobj);
            ftSamus_UnkAndDestroyAllEF(gobj);
            (*fp).u.ss.x2230 = 0;
        }
    }
}

/// `ftSs_SpecialS_8012A168` (static, ftsamusspecialn.c): the first missile of the move spawns its
/// flash effect.
unsafe fn ftSs_SpecialS_8012A168(gobj: G, spawnlocation: *mut Vec3) {
    melee_core::referee_native!(ftSs_SpecialS_8012A168, [R(gobj, "HSD_GObj"), P(spawnlocation, 12)], v, ftSs_SpecialS_8012A168(gobj, spawnlocation)); // referee: entry hook (gen_entry_hooks.py)
    let fp = fpg(gobj);
    if (*fp).x2219_b0() == 0 {
        ext::efSync_Spawn(1155, gobj, &[spawnlocation as *mut core::ffi::c_void]);
        (*fp).set_x2219_b0(1);
    }
    crate::tu::ftinl::Fighter_SetEffectHitlagCallbacks(fp);
}

/// `ftSs_SpecialS_8012A074` (ftsamusspecialn.c): spawn the missile at the throw frame.
pub extern "C" fn ftSs_SpecialS_8012A074(gobj: G) {
    melee_core::ct!("ftSs_SpecialS_8012A074");
    melee_core::referee_native!(ftSs_SpecialS_8012A074, [R(gobj, "HSD_GObj")], v, ftSs_SpecialS_8012A074(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpg(gobj);
        let attr = (*fp).dat_attrs as *const ftSs_DatAttrs;
        if ftCheckThrowB0(fp) {
            let mut position: Vec3 = core::mem::zeroed();
            (*fp).u.ss.x2238 = (*fp).u.ss.x2238.wrapping_add(1);
            ext::lb_8000B1CC((*(*fp).parts.add(FtPart_56 as usize)).joint, core::ptr::null_mut(), &mut position);
            position.x = fmadds((*attr).x34, (*fp).facing_dir, position.x);
            if (*fp).motion_id == ftSs_MS_SpecialS as i32 || (*fp).motion_id == ftSs_MS_SpecialAirS as i32 {
                ext::it_802B62D0(gobj, &mut position, false, (*fp).facing_dir);
            } else {
                ext::it_802B62D0(gobj, &mut position, true, (*fp).facing_dir);
            }
            ftSs_SpecialS_8012A168(gobj, &mut position);
            (*fp).accessory4_cb = None;
        }
    }
}

// ---- generated by rust/melee_world/gen/mtu/c2rs.py (the functions above are hand-written and oracle-checked) ----

pub mod extg {
    #![allow(non_upper_case_globals, non_snake_case, unused_imports, dead_code)]
    use super::*;
    macro_rules! ext_fns {
        ($(fn $name:ident($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {
            pub mod hook {
                use super::*;
                $( pub static mut $name: Option<fn($($t),*) $(-> $r)?> = None; )*
            }
            $( pub fn $name($($a: $t),*) $(-> $r)? {
                match unsafe { hook::$name } {
                    Some(f) => f($($a),*),
                    None => panic!(concat!("TODO: ", stringify!($name), " is not ported")),
                }
            } )*
        };
    }
    ext_fns! {
    fn Fighter_ChangeMotionState(a0: *mut HSD_GObj, a1: i32, a2: u32, a3: f32, a4: f32, a5: f32, a6: *mut HSD_GObj);
    fn efLib_DestroyAll(a0: *mut HSD_GObj);
    fn efLib_PauseAll(a0: *mut HSD_GObj);
    fn efLib_ResumeAll(a0: *mut HSD_GObj);
    fn efSync_Spawn(a0: i32, a1: *mut HSD_GObj, a2: &[*const c_void]) -> *mut c_void;
    fn ftAnim_8006EBA4(a0: *mut HSD_GObj);
    fn ftAnim_IsFramesRemaining(a0: *mut HSD_GObj) -> i32;
    fn ftCo_80096900(a0: *mut HSD_GObj, a1: i32, a2: i32, a3: i32, a4: f32, a5: f32);
    fn ftCo_8009917C(a0: *mut HSD_GObj) -> i32;
    fn ftCo_800BFFD0(a0: *mut Fighter, a1: i32, a2: i32) -> i32;
    fn ftCo_Fall_Enter(a0: *mut HSD_GObj);
    fn ftCommon_8007D5D4(a0: *mut Fighter);
    fn ftCommon_8007D7FC(a0: *mut Fighter);
    fn ft_80081D0C(a0: *mut HSD_GObj) -> GroundOrAir;
    fn ft_80082708(a0: *mut HSD_GObj) -> GroundOrAir;
    fn ft_80084EEC(a0: *mut HSD_GObj);
    fn ft_80084F3C(a0: *mut HSD_GObj);
    fn ft_80088510(a0: *mut Fighter, a1: i32, a2: u8, a3: u8);
    fn ft_8008A2BC(a0: *mut HSD_GObj);
    fn ft_PlaySFX(a0: *mut Fighter, a1: i32, a2: u8, a3: u8);
    fn it_802B55C8(a0: *mut HSD_GObj, a1: *mut Vec, a2: Fighter_Part, a3: i32, a4: f32) -> *mut HSD_GObj;
    fn it_802B56E4(a0: *mut HSD_GObj, a1: *mut Vec, a2: f32, a3: f32, a4: f32);
    fn it_802B5974(a0: *mut HSD_GObj);
    fn it_802B62D0(a0: *mut HSD_GObj, a1: *mut Vec, a2: i32, a3: f32) -> *mut HSD_GObj;
    fn lb_8000B1CC(a0: *mut HSD_JObj, a1: *mut Vec, a2: *mut Vec);
    }
    pub static mut ftCommon_GroundAirColl_MF: u32 = unsafe { core::mem::zeroed() };
}

/// `ftSamus_801293BC_inner`
pub unsafe extern "C" fn ftSamus_801293BC_inner(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSamus_801293BC_inner");
    let mut fp: *mut Fighter = HSD_GObjGetUserData(gobj) as *mut Fighter;
    let mut samus_attr: *mut _ftSamusAttributes = (*fp).dat_attrs as *mut _ftSamusAttributes;
    let mut __: [u8; 8] = [0; 8];
    let mut x2230: i32 = (*fp).u.ss.x2230;
    (*fp).self_vel.x = (*fp).facing_dir * ((*samus_attr).x1C * (x2230 as f32));
}

/// `ftSs_SpecialN_801291F0`
pub unsafe extern "C" fn ftSs_SpecialN_801291F0(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialN_801291F0");
    melee_core::referee_native!(ftSs_SpecialN_801291F0, [R(gobj, "HSD_GObj")], v, ftSs_SpecialN_801291F0(gobj)); // referee: entry hook (gen_entry_hooks.py)
    if !gobj.is_null() {
        let mut fp: *mut Fighter = HSD_GObjGetUserData(gobj) as *mut Fighter;
        if !(*fp).u.ss.x222C.is_null() {
            (*fp).u.ss.x222C = null_mut();
        }
        ftSamus_destroyAllEF(gobj);
    }
}

/// `ftSs_SpecialN_801292E4`
pub unsafe extern "C" fn ftSs_SpecialN_801292E4(mut gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("ftSs_SpecialN_801292E4");
    melee_core::referee_native!(ftSs_SpecialN_801292E4, [R(gobj, "HSD_GObj")], i, ftSs_SpecialN_801292E4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let mut vec1: Vec3 = unsafe { core::mem::zeroed() };
    let mut vec2: Vec3 = unsafe { core::mem::zeroed() };
    let mut result: *mut HSD_GObj = null_mut();
    let mut __: [u8; 8] = [0; 8];
    let mut fp: *mut Fighter = getFighter(gobj);
    if ((*fp).cmd_vars[0 as usize] == 1_u32) && (!(!(*fp).u.ss.x222C.is_null())) {
        (*fp).cmd_vars[0 as usize] = 0_u32;
        vec2.z = 4 as f32;
        vec2.y = 0 as f32;
        vec2.x = 0 as f32;
        extg::lb_8000B1CC((*(*fp).parts.offset((FtPart_RHandNb as i32) as isize)).joint, core::ptr::addr_of_mut!(vec2) as *mut Vec, core::ptr::addr_of_mut!(vec1) as *mut Vec);
        vec1.z = 0 as f32;
        result = extg::it_802B55C8(gobj, core::ptr::addr_of_mut!(vec1) as *mut Vec, (FtPart_RHandNb as i32) as u32, It_Kind_Samus_Charge, (*fp).facing_dir);
        (*fp).u.ss.x222C = result;
        if !result.is_null() {
            ftSamus_updateDamageDeathCBs(gobj);
        } else {
            (*fp).u.ss.x222C = null_mut();
            return 1;
        }
    }
    return 0;
}

/// `ftSs_SpecialN_801293BC`
pub unsafe extern "C" fn ftSs_SpecialN_801293BC(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialN_801293BC");
    melee_core::referee_native!(ftSs_SpecialN_801293BC, [R(gobj, "HSD_GObj")], v, ftSs_SpecialN_801293BC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let mut samus_attr: *mut _ftSamusAttributes = null_mut();
    let mut held_item: *mut HSD_GObj = null_mut();
    let mut fp: *mut Fighter = null_mut();
    let mut var_f0: f64 = 0.0;
    let mut unused0: [u8; 20] = [0; 20];
    fp = getFighterPlus(gobj);
    samus_attr = (*fp).dat_attrs as *mut _ftSamusAttributes;
    if ((*fp).cmd_vars[1 as usize] == (1 as u32)) && (!(*fp).u.ss.x222C.is_null()) {
        let mut vec1: Vec3 = unsafe { core::mem::zeroed() };
        let mut x2230: u32 = 0;
        (*fp).cmd_vars[1 as usize] = 2 as u32;
        extg::lb_8000B1CC((*(*fp).parts.offset((FtPart_ThrowN as i32) as isize)).joint, null_mut(), core::ptr::addr_of_mut!(vec1) as *mut Vec);
        vec1.z = 0 as f32;
        held_item = (*fp).item_gobj;
        if (*fp).facing_dir == (1 as f32) {
            var_f0 = 0 as f64;
        } else {
            var_f0 = 3.141592653589793f64;
        }
        x2230 = (*fp).u.ss.x2230 as u32;
        extg::it_802B56E4((*fp).u.ss.x222C, core::ptr::addr_of_mut!(vec1) as *mut Vec, var_f0 as f32, x2230 as f32, (*samus_attr).x18);
        if ((*fp).motion_id == 348) || ((*fp).ground_or_air == ((GA_Air as i32) as u32)) {
            let mut unused1: [u8; 28] = [0; 28];
            ftSamus_801293BC_inner(gobj);
        }
        (*fp).u.ss.x2230 = 0_u32 as i32;
        ftSs_SpecialN_801291F0(gobj);
        let _ = extg::efSync_Spawn(1158, gobj, &[core::ptr::addr_of_mut!(vec1) as *mut Vec as *const c_void, core::ptr::addr_of_mut!((*fp).facing_dir) as *mut f32 as *const c_void]);
        (*fp).item_gobj = held_item;
    }
}

/// `ftSs_SpecialN_Enter`
pub unsafe extern "C" fn ftSs_SpecialN_Enter(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialN_Enter");
    melee_core::referee_native!(ftSs_SpecialN_Enter, [R(gobj, "HSD_GObj")], v, ftSs_SpecialN_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let mut self_vel: *mut Vec = null_mut();
    let mut fp: *mut Fighter = HSD_GObjGetUserData(gobj) as *mut Fighter;
    let mut __: [u8; 8] = [0; 8];
    extg::Fighter_ChangeMotionState(gobj, 343, 0 as u32, 0 as f32, 1 as f32, 0 as f32, null_mut());
    Fighter_ClearCmdVars(fp);
    extg::ftCommon_8007D7FC(fp);
    self_vel = core::ptr::addr_of_mut!((*fp).self_vel) as *mut Vec;
    (*self_vel).y = 0 as f32;
    ftSamus_updateDamageDeathCBs(gobj);
    (*fp).mv.ss.unk3.x0 = 0;
    (*fp).mv.ss.unk3.x4 = 0;
    (*fp).mv.ss.unk3.x8 = 0 as f32;
    extg::ftAnim_8006EBA4(gobj);
}



/// `ftSs_SpecialNStart_Anim`
pub unsafe extern "C" fn ftSs_SpecialNStart_Anim(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNStart_Anim");
    let mut fp: *mut Fighter = HSD_GObjGetUserData(gobj) as *mut Fighter;
    let mut samus_attr: *mut _ftSamusAttributes = (*fp).dat_attrs as *mut _ftSamusAttributes;
    let mut __: [u8; 8] = [0; 8];
    let _ = ftSs_SpecialN_801292E4(gobj);
    if !(extg::ftAnim_IsFramesRemaining(gobj) != 0) {
        if ((*fp).mv.ss.unk3.x0 == 1) || (((*fp).u.ss.x2230 as f32) == (*samus_attr).x18) {
            extg::Fighter_ChangeMotionState(gobj, 346, 0 as u32, 0 as f32, 1 as f32, 0 as f32, null_mut());
        } else {
            extg::Fighter_ChangeMotionState(gobj, 344, 0 as u32, 0 as f32, 1 as f32, 0 as f32, null_mut());
            ftSamus_SetAttrx2334(gobj);
        }
        ftSamus_updateDamageDeathCBs(gobj);
    }
}

/// `ftSs_SpecialNHold_Anim`
pub unsafe extern "C" fn ftSs_SpecialNHold_Anim(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNHold_Anim");
    let mut fp: *mut Fighter = null_mut();
    let mut fighter2: *mut Fighter = null_mut();
    let mut samus_attr: *mut _ftSamusAttributes = null_mut();
    let mut samus_attr2: *mut _ftSamusAttributes = null_mut();
    let mut unused1: [u8; 40] = [0; 40];
    fp = { fighter2 = getFighter(gobj); fighter2 };
    samus_attr = { samus_attr2 = (*fp).dat_attrs as *mut _ftSamusAttributes; samus_attr2 };
    if (*fighter2).cmd_vars[2 as usize] != 0 {
        let mut var_f1: f32 = 0.0;
        let mut index: i32 = 0;
        (*fighter2).cmd_vars[2 as usize] = 0 as u32;
        if (*fighter2).u.ss.x2230 != 0 {
            var_f1 = ((*fighter2).u.ss.x2230 as f32) / (*samus_attr).x18;
        } else {
            var_f1 = 0.0f32;
        }
        index = melee_core::ppc::fctiwz_f32((5 as f32) * var_f1);
        extg::ft_80088510(fighter2, ftSs_Unk3_803CE6B8[index as usize] as i32, 127 as u8, 64 as u8);
    }
    (*fp).mv.ss.unk3.x4 = (*fp).mv.ss.unk3.x4 + 1;
    if (*fp).mv.ss.unk3.x4 > (*samus_attr).x20 {
        (*fp).mv.ss.unk3.x4 = 0;
        (*fp).u.ss.x2230 = (*fp).u.ss.x2230 + 1;
        if ((*fp).u.ss.x2230 as f32) >= (*samus_attr).x18 {
            let _ = extg::ftCo_800BFFD0(fp, 53, 0);
            (*fp).u.ss.x2230 = melee_core::ppc::fctiwz_f32((*samus_attr).x18);
            extg::Fighter_ChangeMotionState(gobj, 345, 0 as u32, 0 as f32, 1 as f32, 0 as f32, null_mut());
            ftSamus_UnkAndDestroyAllEF(gobj);
            ftSamus_updateDamageDeathCBs(gobj);
        }
    }
}

/// `ftSs_SpecialNCancel_Anim`
pub unsafe extern "C" fn ftSs_SpecialNCancel_Anim(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNCancel_Anim");
    let mut __: [u8; 20] = [0; 20];
    ftSamus_UnkAndDestroyAllEF(gobj);
    if !(extg::ftAnim_IsFramesRemaining(gobj) != 0) {
        extg::ft_8008A2BC(gobj);
    }
}

/// `ftSs_SpecialN_Anim`
pub unsafe extern "C" fn ftSs_SpecialN_Anim(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialN_Anim");
    let mut __: [u8; 24] = [0; 24];
    ftSs_SpecialN_801293BC(gobj);
    if !(extg::ftAnim_IsFramesRemaining(gobj) != 0) {
        extg::ft_8008A2BC(gobj);
    }
}

/// `ftSs_SpecialAirNStart_Anim`
pub unsafe extern "C" fn ftSs_SpecialAirNStart_Anim(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialAirNStart_Anim");
    let mut fp: *mut Fighter = HSD_GObjGetUserData(gobj) as *mut Fighter;
    let _ = ftSs_SpecialN_801292E4(gobj);
    (*fp).mv.ss.unk3.x0 = 1;
    if !(extg::ftAnim_IsFramesRemaining(gobj) != 0) {
        extg::Fighter_ChangeMotionState(gobj, 348, 0 as u32, 0 as f32, 1 as f32, 0 as f32, null_mut());
        ftSamus_updateDamageDeathCBs(gobj);
    }
}

/// `ftSs_SpecialAirN_Anim`
pub unsafe extern "C" fn ftSs_SpecialAirN_Anim(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialAirN_Anim");
    let mut fp: *mut Fighter = HSD_GObjGetUserData(gobj) as *mut Fighter;
    let mut samus_attr: *mut _ftSamusAttributes = getFtSpecialAttrs(fp) as *mut _ftSamusAttributes;
    ftSs_SpecialN_801293BC(gobj);
    if !(extg::ftAnim_IsFramesRemaining(gobj) != 0) {
        if (*samus_attr).x24 == (0 as f32) {
            extg::ftCo_Fall_Enter(gobj);
            return;
        }
        extg::ftCo_80096900(gobj, 1, 0, 1, 1 as f32, (*samus_attr).x24);
    }
}

/// `ftSs_SpecialNStart_IASA`
pub unsafe extern "C" fn ftSs_SpecialNStart_IASA(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNStart_IASA");
}

/// `ftSs_SpecialNHold_IASA`
pub unsafe extern "C" fn ftSs_SpecialNHold_IASA(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNHold_IASA");
    let mut fp: *mut Fighter = HSD_GObjGetUserData(gobj) as *mut Fighter;
    let mut fighterObj2: *mut HSD_GObj = null_mut();
    let mut __: [u8; 32] = [0; 32];
    if extg::ftCo_8009917C(gobj) != 0 {
        fighterObj2 = gobj;
        ftSamus_UnkAndDestroyAllEF(fighterObj2);
    } else {
        if ((*fp).input.pressed_buttons & ((1 << 9) as u32)) != 0 {
            extg::Fighter_ChangeMotionState(gobj, 346, 0 as u32, 0 as f32, 1 as f32, 0 as f32, null_mut());
            ftSamus_updateDamageDeathCBs(gobj);
            return;
        }
        if ((*fp).input.pressed_buttons & ((1 << 31) as u32)) != 0 {
            extg::Fighter_ChangeMotionState(gobj, 345, 0 as u32, 0 as f32, 1 as f32, 0 as f32, null_mut());
            ftSamus_UnkAndDestroyAllEF(gobj);
            ftSamus_updateDamageDeathCBs(gobj);
        }
    }
}

/// `ftSs_SpecialNCancel_IASA`
pub unsafe extern "C" fn ftSs_SpecialNCancel_IASA(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNCancel_IASA");
}

/// `ftSs_SpecialN_IASA`
pub unsafe extern "C" fn ftSs_SpecialN_IASA(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialN_IASA");
}

/// `ftSs_SpecialAirNStart_IASA`
pub unsafe extern "C" fn ftSs_SpecialAirNStart_IASA(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialAirNStart_IASA");
}

/// `ftSs_SpecialAirN_IASA`
pub unsafe extern "C" fn ftSs_SpecialAirN_IASA(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialAirN_IASA");
}















/// `ftSs_SpecialNHold_Coll`
pub unsafe extern "C" fn ftSs_SpecialNHold_Coll(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNHold_Coll");
    let mut fp: *mut Fighter = HSD_GObjGetUserData(gobj) as *mut Fighter;
    if !(extg::ft_80082708(gobj) != 0) {
        ftCommon_GroundToAirStateChange(gobj, fp, 348, extg::ftCommon_GroundAirColl_MF);
        ftSamus_updateDamageDeathCBs(gobj);
        extg::ft_PlaySFX(fp, 260021, 127 as u8, 64 as u8);
        (*fp).cmd_vars[1 as usize] = 1 as u32;
    }
}









/// `ftSs_SpecialS_8012A068`
pub unsafe extern "C" fn ftSs_SpecialS_8012A068(mut gobj: *mut HSD_GObj) -> i32 {
    melee_core::ct!("ftSs_SpecialS_8012A068");
    melee_core::referee_native!(ftSs_SpecialS_8012A068, [R(gobj, "HSD_GObj")], i, ftSs_SpecialS_8012A068(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let mut fp: *mut Fighter = HSD_GObjGetUserData(gobj) as *mut Fighter;
    return (*fp).u.ss.x2238 as i32;
}

/// `HSD_GObjGetUserData`
pub unsafe extern "C" fn HSD_GObjGetUserData(mut gobj: *mut HSD_GObj) -> *mut c_void {
    melee_core::ct!("HSD_GObjGetUserData");
    return (*gobj).user_data;
}

/// `getFighter`
pub unsafe extern "C" fn getFighter(mut gobj: *mut HSD_GObj) -> *mut Fighter {
    melee_core::ct!("getFighter");
    return (*gobj).user_data as *mut Fighter;
}

/// `ftSamus_updateDamageDeathCBs`
pub unsafe extern "C" fn ftSamus_updateDamageDeathCBs(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSamus_updateDamageDeathCBs");
    let mut fp: *mut Fighter = HSD_GObjGetUserData(gobj) as *mut Fighter;
    (*fp).take_dmg_cb = Some(super::ftsamus::ftSs_Init_80128428);
    (*fp).death2_cb = Some(super::ftsamus::ftSs_Init_80128428);
}

/// `getFighterPlus`
pub unsafe extern "C" fn getFighterPlus(mut gobj: *mut HSD_GObj) -> *mut Fighter {
    melee_core::ct!("getFighterPlus");
    let mut fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
    return fp;
}

/// `Fighter_ClearCmdVars`
pub unsafe extern "C" fn Fighter_ClearCmdVars(mut fp: *mut Fighter) {
    melee_core::ct!("Fighter_ClearCmdVars");
    (*fp).cmd_vars[3 as usize] = 0 as u32;
    (*fp).cmd_vars[2 as usize] = 0 as u32;
    (*fp).cmd_vars[1 as usize] = 0 as u32;
    (*fp).cmd_vars[0 as usize] = 0 as u32;
}

/// `ftSamus_SetAttrx2334`
pub unsafe extern "C" fn ftSamus_SetAttrx2334(mut gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSamus_SetAttrx2334");
    let mut fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
    (*fp).u.ss.x2234 = 0 as u32;
}

/// `getFtSpecialAttrs`
pub unsafe extern "C" fn getFtSpecialAttrs(mut fp: *mut Fighter) -> *mut c_void {
    melee_core::ct!("getFtSpecialAttrs");
    let mut fighter_attr: *mut c_void = (*fp).dat_attrs;
    return fighter_attr;
}

/// `ftCommon_GroundToAirStateChange`
pub unsafe extern "C" fn ftCommon_GroundToAirStateChange(mut gobj: *mut HSD_GObj, mut fp: *mut Fighter, mut msid: i32, mut flags: u32) {
    melee_core::ct!("ftCommon_GroundToAirStateChange");
    extg::ftCommon_8007D5D4(fp);
    extg::Fighter_ChangeMotionState(gobj, msid, flags, (*fp).cur_anim_frame, 1.0f32, 0.0f32, null_mut());
}

/// `ftCommon_AirToGroundStateChange`
pub unsafe extern "C" fn ftCommon_AirToGroundStateChange(mut gobj: *mut HSD_GObj, mut fp: *mut Fighter, mut msid: i32, mut flags: u32) {
    melee_core::ct!("ftCommon_AirToGroundStateChange");
    extg::ftCommon_8007D7FC(fp);
    extg::Fighter_ChangeMotionState(gobj, msid, flags, (*fp).cur_anim_frame, 1.0f32, 0.0f32, null_mut());
}

/// `Fighter_SetEffectHitlagCallbacks`
pub unsafe extern "C" fn Fighter_SetEffectHitlagCallbacks(mut fp: *mut Fighter) {
    melee_core::ct!("Fighter_SetEffectHitlagCallbacks");
    (*fp).pre_hitlag_cb = Some(melee_world::tu::efn::eflib::efLib_PauseAll);
    (*fp).post_hitlag_cb = Some(melee_world::tu::efn::eflib::efLib_ResumeAll);
}

/// Oracle-checked hand ports (rounds 2-12, tests/chars_dispatch.rs), re-exported under this TU.

// ---- folded from chars (consolidation step 20/21) ----
/// `ftSs_SpecialNStart_Phys` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialNStart_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNStart_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftSs_SpecialNHold_Phys` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialNHold_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNHold_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftSs_SpecialNCancel_Phys` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialNCancel_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNCancel_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftSs_SpecialN_Phys` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialN_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialN_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftSs_SpecialAirNStart_Phys` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialAirNStart_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialAirNStart_Phys");
    st::ft_80084EEC(gobj);
}

/// `ftSs_SpecialAirN_Phys` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialAirN_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialAirN_Phys");
    st::ft_80084EEC(gobj);
}

/// `ftSs_SpecialAirN_Enter` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialAirN_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialAirN_Enter");
    melee_core::referee_native!(ftSs_SpecialAirN_Enter, [R(gobj, "HSD_GObj")], v, ftSs_SpecialAirN_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        st::Fighter_ChangeMotionState(gobj, 347, 0u32, 0.0_f32, 1.0_f32, 0.0_f32, core::ptr::null_mut());
        st::Fighter_ClearCmdVars(&mut *fp);
        (*fp).take_dmg_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
        (*fp).death2_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
        (*fp).mv.ss.unk3.x0 = 1_i32;
        (*fp).mv.ss.unk3.x4 = 0_i32;
        (*fp).mv.ss.unk3.x8 = f32::from_bits(0x00000000) /* 0 */;
        st::ftAnim_8006EBA4(gobj);
    }
}

/// `ftSs_SpecialNStart_Coll` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialNStart_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNStart_Coll");
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        if (st::ft_80082708(gobj) == 0) {
            st::ftCommon_GroundToAirStateChange(gobj, &mut *fp, 347, 0xC4C5080u32 /* ftCommon_GroundAirColl_MF */);
            (*fp).take_dmg_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
            (*fp).death2_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
        }
    }
}

/// `ftSs_SpecialNCancel_Coll` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialNCancel_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialNCancel_Coll");
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        if (st::ft_80082708(gobj) == 0) {
            st::ftCommon_GroundToAirStateChange(gobj, &mut *fp, 348, 0xC4C5080u32 /* ftCommon_GroundAirColl_MF */);
            (*fp).take_dmg_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
            (*fp).death2_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
        }
    }
}

/// `ftSs_SpecialN_Coll` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialN_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialN_Coll");
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        if (st::ft_80082708(gobj) == 0) {
            st::ftCommon_GroundToAirStateChange(gobj, &mut *fp, 348, 0xC4C5080u32 /* ftCommon_GroundAirColl_MF */);
            (*fp).take_dmg_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
            (*fp).death2_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
        }
    }
}

/// `ftSs_SpecialAirNStart_Coll` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialAirNStart_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialAirNStart_Coll");
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        if (st::ft_80081D0C(gobj) == 1) {
            st::ftCommon_AirToGroundStateChange(gobj, &mut *fp, 343, 0xC4C5080u32 /* ftCommon_GroundAirColl_MF */);
            (*fp).take_dmg_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
            (*fp).death2_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
        }
    }
}

/// `ftSs_SpecialAirN_Coll` (src/melee/ft/kinds/ftSamus/ftsamusspecialn.c).
pub fn ftSs_SpecialAirN_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftSs_SpecialAirN_Coll");
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        if (st::ft_80081D0C(gobj) == 1) {
            st::ftCommon_AirToGroundStateChange(gobj, &mut *fp, 346, 0xC4C5080u32 /* ftCommon_GroundAirColl_MF */);
            (*fp).take_dmg_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
            (*fp).death2_cb = Some(crate::chars::cb::ftsamus__ftSs_Init_80128428);
        }
    }
}
