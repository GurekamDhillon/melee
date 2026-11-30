//! src/melee/ft/kinds/ftLink/ftlinkspecials.c: Link's Boomerang (side B).
//! Fused sites (tools/rust-port/fma_sites.py): none. `calcAnglePos` is checked bit-exact against
//! the C by tests/tu_ftlinkspecials.rs (shipping contraction; `cosf`/`sinf`/`atan2f` are group 1's
//! MSL ports, the `M_PI`/`M_TAU` arithmetic is done in double like the C); the rest is smoke-tested
//! through recording hooks.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use melee_types::{Fighter, HSD_GObj};
use crate::stubs as st;
use crate::tu::ftlink::{ftLk_Init_BoomerangExists, cb_ftLk_800EAF38, cb_ftLk_800EAF58};
use crate::tu::ftlinkspeciallw::ftCheckThrowB0;
use melee_fighter::hooks as fh;
use melee_runtime::gekko::{cosf, sinf};
use melee_types::*;

/// Already ported (rounds 2, 3, 4 and the hand-written `chars::ftLink`): re-exported under this TU.




/// Calls into TUs that are not ported yet. Each is a settable hook; unset it panics.
pub mod ext {
    use melee_types::*;
    pub use crate::tu::ftlinkspeciallw::ext::{lb_8000B1CC, LB_8000B1CC};
    macro_rules! hook {
        ($hook:ident, $name:ident, ($($a:ident: $t:ty),*) $(-> $r:ty)?) => {
            pub static mut $hook: Option<fn($($t),*) $(-> $r)?> = None;
            #[allow(non_snake_case)]
            pub fn $name($($a: $t),*) $(-> $r)? {
                match unsafe { $hook } {
                    Some(f) => f($($a),*),
                    None => melee_core::unported!(concat!("TODO: ", stringify!($name), " is not ported")),
                }
            }
        };
    }
    // it/kinds/itlinkboomerang.c
    pub static mut IT_802A07B4: Option<fn(*mut Item_GObj) > = None;
            #[allow(non_snake_case)]
            pub fn it_802A07B4(boomerang: *mut Item_GObj)  {
                match unsafe { IT_802A07B4 } {
                    Some(f) => f(boomerang),
                    None => { unsafe { melee_items::tu::itlinkboomerang::it_802A07B4(boomerang as _); } return; },
                }
            }
    crate::port_hook!(IT_802A013C, it_802A013C, crate::adapt::it_802A013C, (facing_dir: f32, owner: *mut HSD_GObj, pos: &Vec3, part: i32, x2c: i32) -> *mut Item_GObj);
    pub static mut IT_8029FDBC: Option<fn(*mut Item_GObj) -> bool> = None;
            #[allow(non_snake_case)]
            pub fn it_8029FDBC(boomerang: *mut Item_GObj) -> bool {
                match unsafe { IT_8029FDBC } {
                    Some(f) => f(boomerang),
                    None => { return unsafe { melee_items::tu::itlinkboomerang::it_8029FDBC(boomerang as _) != 0 }; },
                }
            }
    crate::port_hook!(IT_802A0534, it_802A0534, crate::adapt::it_802A0534, (boomerang: *mut Item_GObj, pos: &Vec3, angle: f32));
}

#[inline(always)]
unsafe fn fpp(gobj: *mut HSD_GObj) -> *mut Fighter {
    (*gobj).user_data as *mut Fighter
}

#[inline(always)]
unsafe fn da<'a>(fp: *mut Fighter) -> &'a ftLk_DatAttrs {
    &*((*fp).dat_attrs as *const ftLk_DatAttrs)
}

/// `on21EC` (static): decide whether the throw was a smash (dash-smash window) input.
pub fn on21EC(gobj: *mut HSD_GObj) {
    melee_core::ct!("on21EC");
    melee_core::referee_native!(on21EC, [R(gobj, "HSD_GObj")], v, on21EC(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let cd = fh::common_data();
        if melee_fighter::ftcommon::abs_c((*fp).input.lstick[0].x) >= cd.dash_smash_stick_threshold
            && ((*fp).active_sticky.lstick.x as f32) < (cd.dash_smash_window as f32 + cd.x44)
        {
            (*fp).x2070.x0.set_count_thrown_items(1);
            (*fp).u.lk.x4 = 1;
        } else {
            (*fp).u.lk.x4 = 0;
        }
    }
}

/// `on21EC` as a Fighter callback entry.
#[inline(never)]
pub unsafe extern "C" fn cb_on21EC(g: *mut HSD_GObj) {
    core::hint::black_box(0x79BF5E12u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("cb_on21EC");
    on21EC(g);
}

/// `ftLk_SepcialS_Get2219b5(gobj)`: the fighter-only body is `chars::ftLink`'s.
pub fn ftLk_SepcialS_Get2219b5(gobj: *mut HSD_GObj) -> bool {
    melee_core::ct!("ftLk_SepcialS_Get2219b5");
    melee_core::referee_native!(ftLk_SepcialS_Get2219b5, [R(gobj, "HSD_GObj")], i, ftLk_SepcialS_Get2219b5(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { crate::chars::ftLink::ftlinkspecials::ftLk_SepcialS_Get2219b5(&*fpp(gobj)) }
}

pub fn ftLk_SpecialS_Is2071b0_5to13(gobj: *mut HSD_GObj) -> bool {
    melee_core::ct!("ftLk_SpecialS_Is2071b0_5to13");
    melee_core::referee_native!(ftLk_SpecialS_Is2071b0_5to13, [R(gobj, "HSD_GObj")], i, ftLk_SpecialS_Is2071b0_5to13(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { matches!((*fpp(gobj)).x2070.x0.x2071_b0_3(), 5..=13) }
}

pub fn ftLk_SpecialS_Is2071b0_1to13(gobj: *mut HSD_GObj) -> bool {
    melee_core::ct!("ftLk_SpecialS_Is2071b0_1to13");
    melee_core::referee_native!(ftLk_SpecialS_Is2071b0_1to13, [R(gobj, "HSD_GObj")], i, ftLk_SpecialS_Is2071b0_1to13(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe { matches!((*fpp(gobj)).x2070.x0.x2071_b0_3(), 1..=13) }
}

pub fn ftLk_SpecialS_RemoveBoomerang0(gobj: *mut HSD_GObj) -> bool {
    melee_core::ct!("ftLk_SpecialS_RemoveBoomerang0");
    unsafe {
        let fp = fpp(gobj);
        (*fp).u.lk.used_boomerang = 0;
        (*fp).u.lk.boomerang_gobj = core::ptr::null_mut();
        ftLk_Init_BoomerangExists(gobj)
    }
}

pub fn ftLk_SpecialS_RemoveBoomerang1(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS_RemoveBoomerang1");
    unsafe {
        let fp = fpp(gobj);
        if !(*fp).u.lk.boomerang_gobj.is_null() {
            ext::it_802A07B4((*fp).u.lk.boomerang_gobj);
            (*fp).u.lk.used_boomerang = 0;
            (*fp).u.lk.boomerang_gobj = core::ptr::null_mut();
            ftLk_Init_BoomerangExists(gobj);
        }
    }
}

/// `calcAnglePos` (static): the throw angle from the stick (clamped to +-x18*x1C) and the spawn
/// offset `dist` along it, mirrored by the facing. Returns the angle in [0, tau).
pub fn calcAnglePos(fp: &Fighter, a: &ftLk_DatAttrs, pos: &mut Vec3, dist: f32) -> f32 {
    melee_core::ct!("calcAnglePos");
    melee_core::referee_native!(calcAnglePos, [R(fp as *const _ as *mut u8, "Fighter"), R(a as *const _ as *mut u8, "ftLk_DatAttrs"), P(pos as *const _ as *const u8, 12), F(dist)], f, calcAnglePos(fp, a, pos, dist)); // referee: entry hook (gen_entry_hooks.py)
    let mut angle: f32 = 0.0;
    let lstick_y = fp.input.lstick[0].y;
    let da_x18_mul_x1c = a.x18 * a.x1C;
    if melee_fighter::ftcommon::abs_c(lstick_y) > a.x14 {
        let mut lstick_x = fp.input.lstick[0].x;
        if lstick_x < 0.0 {
            lstick_x = -lstick_x;
        }
        angle = melee_runtime::lbtrigf::atan2f(lstick_y, lstick_x);
        if angle > da_x18_mul_x1c {
            angle = da_x18_mul_x1c;
        } else {
            let neg = -da_x18_mul_x1c;
            if angle < neg {
                angle = neg;
            }
        }
    }
    pos.x = fp.facing_dir * (dist * cosf(angle));
    pos.y = fp.facing_dir * (dist * sinf(angle));
    pos.z = 0.0;
    if fp.facing_dir == -1.0 {
        // `-M_PI - angle` / `+M_PI - angle` are double expressions stored back into the float.
        if angle < 0.0 {
            angle = (-core::f64::consts::PI - angle as f64) as f32;
        } else {
            angle = (core::f64::consts::PI - angle as f64) as f32;
        }
    }
    if angle < 0.0 {
        // `M_TAU` is the double 6.283185307179586.
        angle = (angle as f64 + core::f64::consts::TAU) as f32;
    }
    angle
}

/// `onAccessory4` (static): spawn the boomerang on the script's throw pulse, then aim it.
pub fn onAccessory4(gobj: *mut HSD_GObj) {
    melee_core::ct!("onAccessory4");
    melee_core::referee_native!(onAccessory4, [R(gobj, "HSD_GObj")], v, onAccessory4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        let a = da(fp);
        if ftCheckThrowB0(&mut *fp) {
            let mut pos = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
            let idx = fh::ftparts_get_bone_index(&*fp, FtPart_LThumbNb as i32);
            ext::lb_8000B1CC((*(*fp).parts.offset(idx as isize)).joint as *mut _, None, &mut pos);
            let boomerang_gobj = ext::it_802A013C((*fp).facing_dir, gobj, &pos, idx, a.x2C);
            (*fp).x1984_heldItemSpec = boomerang_gobj;
            (*fp).u.lk.boomerang_gobj = boomerang_gobj;
            if !boomerang_gobj.is_null() {
                (*fp).u.lk.used_boomerang = 1;
                (*fp).death3_cb = Some(cb_ftLk_800EAF38);
                (*fp).take_dmg_cb = Some(cb_ftLk_800EAF58);
            }
        }
        if (*fp).cmd_vars[0] != 0 && !(*fp).u.lk.boomerang_gobj.is_null() && ext::it_8029FDBC((*fp).u.lk.boomerang_gobj) {
            let mut pos = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
            let dist = if (*fp).u.lk.x4 != 0 { a.x20 } else { a.x24 };
            let angle = calcAnglePos(&*fp, a, &mut pos, dist);
            ext::it_802A0534((*fp).u.lk.boomerang_gobj, &pos, angle);
            (*fp).cmd_vars[0] = 0;
            (*fp).cmd_vars[1] = 0;
        }
    }
}

/// `onAccessory4` as a Fighter callback entry.
#[inline(never)]
pub unsafe extern "C" fn cb_onAccessory4(g: *mut HSD_GObj) {
    core::hint::black_box(0xA8A174A1u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("cb_onAccessory4");
    onAccessory4(g);
}

pub fn ftLk_SpecialS_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS_Enter");
    melee_core::referee_native!(ftLk_SpecialS_Enter, [R(gobj, "HSD_GObj")], v, ftLk_SpecialS_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        (*fp).x2210.throw_flags = 0;
        (*fp).cmd_vars[0] = 0;
        (*fp).x21EC = Some(cb_on21EC);
        if (*fp).u.lk.used_boomerang != 0 {
            st::Fighter_ChangeMotionState(gobj, ftLk_MS_SpecialS1Empty as i32, Ft_MF_None as u32, 0.0, 1.0, 0.0, core::ptr::null_mut());
        } else {
            st::Fighter_ChangeMotionState(gobj, ftLk_MS_SpecialS1 as i32, Ft_MF_None as u32, 0.0, 1.0, 0.0, core::ptr::null_mut());
        }
        st::ftAnim_8006EBA4(gobj);
        (*fp).accessory4_cb = Some(cb_onAccessory4);
    }
}

pub fn ftLk_SpecialAirS_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialAirS_Enter");
    melee_core::referee_native!(ftLk_SpecialAirS_Enter, [R(gobj, "HSD_GObj")], v, ftLk_SpecialAirS_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp = fpp(gobj);
        (*fp).x2210.throw_flags = 0;
        (*fp).cmd_vars[0] = 0;
        (*fp).x21EC = Some(cb_on21EC);
        if (*fp).u.lk.used_boomerang != 0 {
            st::Fighter_ChangeMotionState(gobj, ftLk_MS_SpecialAirS1Empty as i32, Ft_MF_None as u32, 0.0, 1.0, 0.0, core::ptr::null_mut());
        } else {
            st::Fighter_ChangeMotionState(gobj, ftLk_MS_SpecialAirS1 as i32, Ft_MF_None as u32, 0.0, 1.0, 0.0, core::ptr::null_mut());
        }
        st::ftAnim_8006EBA4(gobj);
        (*fp).accessory4_cb = Some(cb_onAccessory4);
    }
}

/// `doS2Anim` (static): drop the boomerang on the script's cmd_vars[1] pulse, then `cb` at the end.
fn doS2Anim(gobj: *mut HSD_GObj, cb: fn(*mut HSD_GObj)) {
    unsafe {
        let fp = fpp(gobj);
        if (*fp).cmd_vars[1] != 0 {
            if !(*fp).u.lk.boomerang_gobj.is_null() {
                ext::it_802A07B4((*fp).u.lk.boomerang_gobj);
            }
            (*fp).cmd_vars[1] = 0;
        }
        if st::ftAnim_IsFramesRemaining(gobj) == 0 {
            cb(gobj);
        }
    }
}

pub fn ftLk_SpecialS2_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS2_Anim");
    doS2Anim(gobj, st::ft_8008A2BC);
}

pub fn ftLk_SpecialAirS2_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialAirS2_Anim");
    doS2Anim(gobj, st::ftCo_Fall_Enter);
}

/// `checkBoomerangSomething` (static inline): any grounded action input (short-circuits).
fn checkBoomerangSomething(gobj: *mut HSD_GObj) -> bool {
    use melee_fighter::tu as t;
    t::ftCo_SpecialS::ftCo_SpecialS_CheckInput(gobj)
        || t::ftCo_Attack100::ftCo_Attack100_CheckInput(gobj)
        || t::ftCo_Attack100::ftCo_800D6824(gobj)
        || t::ftCo_Attack100::ftCo_800D68C0(gobj)
        || t::ftCo_Guard::ftCo_80091A4C(gobj)
        || t::ftCo_Jump::ftCo_Jump_CheckInput(gobj)
        || t::ftCo_Dash::ftCo_Dash_CheckInput(gobj)
}

pub fn ftLk_SpecialS2_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS2_IASA");
    unsafe {
        let fp = fpp(gobj);
        if checkBoomerangSomething(gobj) && !(*fp).u.lk.boomerang_gobj.is_null() {
            ext::it_802A07B4((*fp).u.lk.boomerang_gobj);
        }
    }
}

/// `checkAirBoomerangSomething` (static): any aerial action input (short-circuits).
fn checkAirBoomerangSomething(gobj: *mut HSD_GObj) -> bool {
    use melee_fighter::tu as t;
    t::ftCo_SpecialAir::ftCo_SpecialAir_CheckInput(gobj) || t::ftCo_JumpAerial::ftCo_800CB870(gobj)
}

pub fn ftLk_SpecialAirS2_IASA(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialAirS2_IASA");
    unsafe {
        let fp = fpp(gobj);
        if checkAirBoomerangSomething(gobj) && !(*fp).u.lk.boomerang_gobj.is_null() {
            ext::it_802A07B4((*fp).u.lk.boomerang_gobj);
        }
    }
}

pub fn ftLk_SpecialS2_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS2_Coll");
    unsafe {
        let fp = fpp(gobj);
        if st::ft_80082708(gobj) == 0 {
            if !(*fp).u.lk.boomerang_gobj.is_null() {
                ext::it_802A07B4((*fp).u.lk.boomerang_gobj);
            }
            st::ftCo_Fall_Enter(gobj);
        }
    }
}

pub fn ftLk_SpecialAirS2_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialAirS2_Coll");
    unsafe {
        let fp = fpp(gobj);
        if st::ft_80081D0C(gobj) != 0 {
            if !(*fp).u.lk.boomerang_gobj.is_null() {
                ext::it_802A07B4((*fp).u.lk.boomerang_gobj);
            }
            melee_fighter::tu::ftCo_Landing::ftCo_Landing_Enter_Basic(gobj);
        }
    }
}

// ---- folded from chars (consolidation step 20/21) ----
/// `ftLk_SpecialS1_Anim` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialS1_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS1_Anim");
    if st::ftAnim_IsFramesRemaining(gobj) == 0 {
        st::ft_8008A2BC(gobj);
    }
}

/// `ftLk_SpecialS1Empty_Anim` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialS1Empty_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS1Empty_Anim");
    if st::ftAnim_IsFramesRemaining(gobj) == 0 {
        st::ft_8008A2BC(gobj);
    }
}

/// `ftLk_SpecialAirS1_Anim` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialAirS1_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialAirS1_Anim");
    if st::ftAnim_IsFramesRemaining(gobj) == 0 {
        st::ftCo_Fall_Enter(gobj);
    }
}

/// `ftLk_SpecialS1_Phys` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialS1_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS1_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftLk_SpecialS2_Phys` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialS2_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS2_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftLk_SpecialS1Empty_Phys` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialS1Empty_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS1Empty_Phys");
    st::ft_80084F3C(gobj);
}

/// `ftLk_SpecialAirS1_Phys` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialAirS1_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialAirS1_Phys");
    st::ft_80084EEC(gobj);
}

/// `ftLk_SpecialAirS2_Phys` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialAirS2_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialAirS2_Phys");
    st::ft_80084EEC(gobj);
}

/// `ftLk_SpecialAirS1Empty_Phys` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialAirS1Empty_Phys(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialAirS1Empty_Phys");
    st::ft_80084EEC(gobj);
}

/// `ftLk_SpecialS1Empty_Coll` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialS1Empty_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS1Empty_Coll");
    if st::ft_80082708(gobj) == 0 {
        let fp = unsafe { &mut *((*gobj).user_data as *mut Fighter) };
        st::ftCommon_GroundToAirStateChange(gobj, fp, 355 /* ftLk_MS_SpecialAirS1Empty */, 0xC4C5080u32 /* coll_mf */);
    }
}

/// `ftLk_SpecialAirS1Empty_Coll` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialAirS1Empty_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialAirS1Empty_Coll");
    if st::ft_80081D0C(gobj) != 0 {
        let fp = unsafe { &mut *((*gobj).user_data as *mut Fighter) };
        st::ftCommon_AirToGroundStateChange(gobj, fp, 352 /* ftLk_MS_SpecialS1Empty */, 0xC4C5080u32 /* coll_mf */);
    }
}

/// `ftLk_SpecialAirS1Empty_Anim` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialAirS1Empty_Anim(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialAirS1Empty_Anim");
    unsafe {
        crate::chars::r2::ftLink::ftlinkspecials::ftLk_SpecialAirS1_Anim(gobj);
    }
}

/// `ftLk_SpecialS1_Coll` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialS1_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS1_Coll");
    unsafe {
        if st::ft_80082708(gobj) == 0 {
            let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
            st::ftCommon_GroundToAirStateChange(gobj, &mut *fp, 353 /* ftLk_MS_SpecialAirS1 */, 0xC4C5080u32 /* coll_mf */);
            (*fp).accessory4_cb = Some(crate::chars::cb::ftlinkspecials__onAccessory4);
        }
    }
}

/// `ftLk_SpecialAirS1_Coll` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialAirS1_Coll(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialAirS1_Coll");
    unsafe {
        if st::ft_80081D0C(gobj) != 0 {
            let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
            st::ftCommon_AirToGroundStateChange(gobj, &mut *fp, 350 /* ftLk_MS_SpecialS1 */, 0xC4C5080u32 /* coll_mf */);
            (*fp).accessory4_cb = Some(crate::chars::cb::ftlinkspecials__onAccessory4);
        }
    }
}

/// `ftLk_SpecialS2_Enter` (src/melee/ft/kinds/ftLink/ftlinkspecials.c).
pub fn ftLk_SpecialS2_Enter(gobj: *mut HSD_GObj) {
    melee_core::ct!("ftLk_SpecialS2_Enter");
    melee_core::referee_native!(ftLk_SpecialS2_Enter, [R(gobj, "HSD_GObj")], v, ftLk_SpecialS2_Enter(gobj)); // referee: entry hook (gen_entry_hooks.py)
    unsafe {
        let fp: *mut Fighter = (*gobj).user_data as *mut Fighter;
        if (((*fp).ground_or_air as i32) == 1i32 /* GA_Air */) {
            st::Fighter_ChangeMotionState(gobj, 354 /* ftLk_MS_SpecialAirS2 */, 0x0u32 /* Ft_MF_None */, 0.0_f32, 1.0_f32, 0.0_f32, core::ptr::null_mut());
        } else {
            st::Fighter_ChangeMotionState(gobj, 351 /* ftLk_MS_SpecialS2 */, 0x0u32 /* Ft_MF_None */, 0.0_f32, 1.0_f32, 0.0_f32, core::ptr::null_mut());
        }
        (*fp).take_dmg_cb = Some(crate::chars::cb::ftlink__ftLk_800EAF58);
        st::ftAnim_8006EBA4(gobj);
    }
}

// ---- folded from chars blocks (consolidation step 20) ----
pub fn ftLk_SepcialS_Get2219b5_fp(fp: &Fighter) -> bool {
    melee_core::ct!("ftLk_SepcialS_Get2219b5_fp");
    fp.x2219_b5() != 0
}
