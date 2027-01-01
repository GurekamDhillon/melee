//! src/melee/ft/ftdrawcommon.c: fighter render callbacks (model, debug collision overlays, FoD
//! reflection). TARGET_PC paths kept: the Workbench flag override (`FT_DRAW_FLAG`), the m-ex
//! onModelRender dispatch, the surface/toon/motion wrapper of ftDrawCommon_80080E18 and the
//! "disable FoD reflection" patch. Float math: the view-offset add (`v + 0`, plain adds) and
//! PSMTXConcat / PSMTXMultVec from `melee_runtime::mtx` (retail dataflow). GX/HSD/lbColl/lbGx
//! callees are TODO stubs in `ext`.
#![allow(non_snake_case, non_upper_case_globals, static_mut_refs)]

use crate::types::*;
use melee_runtime::mtx as m;

pub type G = *mut HSD_GObj;

#[inline(always)]
fn fp<'a>(g: G) -> &'a mut Fighter {
    unsafe { &mut *((*g).user_data as *mut Fighter) }
}

/// Callees / globals in TUs not ported yet (settable; unset panics). TODO rewire.
pub mod ext {
    use super::G;
    use crate::types::*;
    use core::ffi::c_void;
    macro_rules! stubs {
        ($($stat:ident $name:ident ($($a:ident: $t:ty),*) $(-> $r:ty)? $(= $d:expr)?;)*) => {$(
            pub static mut $stat: Option<fn($($t),*) $(-> $r)?> = None;
            #[allow(unreachable_code)]
            pub fn $name($($a: $t),*) $(-> $r)? {
                match unsafe { $stat } {
                    Some(f) => f($($a),*),
                    None => { $( return $d; )? melee_core::unported!(concat!("TODO stub: ", stringify!($name))) }
                }
            }
        )*};
    }
    stubs! {
        WB_RENDER_ACTIVE Wb_RenderActive() -> i32;
        WB_RENDER_OPTION Wb_RenderOption(opt: i32, fallback: i32) -> i32;
        FTLIB_GETSHAKEOFFSET ftLib_GetShakeOffset(g: G, out: *mut Vec3) -> i32;
        FTLIB_UPDATESCREENVISIBILITY ftLib_UpdateScreenVisibility(g: G) -> i32;
        FTLIB_COUNTFIGHTERS ftLib_CountFighters() -> i32;
        HSD_COBJ_GET_CURRENT HSD_CObjGetCurrent() -> *mut HSD_CObj;
        HSD_COBJ_GET_INV_VIEWING_MTX_PTR HSD_CObjGetInvViewingMtxPtr(c: *mut HSD_CObj) -> *mut [f32; 4];
        CAMERA_800310B8 Camera_800310B8() -> *mut HSD_CObj;
        CAMERA_80031060 Camera_80031060() -> i32;
        LBCOLL_80009F54 lbColl_80009F54(h: *mut HitCapsule, arg: i32, scale: f32) -> i32;
        LBCOLL_8000A044 lbColl_8000A044(h: *mut HitCapsule, arg: i32, scale: f32) -> i32;
        LBCOLL_8000A1A8 lbColl_8000A1A8(h: *mut Fighter_x1614_t, arg: i32, scale: f32) -> i32;
        LBCOLL_8000A244 lbColl_8000A244(h: *mut HurtCapsule, arg: i32, mtx: *mut [f32; 4], z: f32) -> i32;
        LBCOLL_8000A460 lbColl_8000A460(h: *mut Fighter_x1670_t, arg: i32) -> i32;
        LBCOLL_8000A584 lbColl_8000A584(h: *mut HurtCapsule, kind: u32, arg: i32, mtx: *mut [f32; 4], z: f32) -> i32;
        LBCOLL_8000A78C lbColl_8000A78C(h: *mut HitResult, arg: i32, mtx: *mut [f32; 4], z: f32) -> i32;
        LBCOLL_8000A95C lbColl_8000A95C(h: *mut HitResult, arg: i32, mtx: *mut [f32; 4], z: f32) -> i32;
        LBCOLL_8000AB2C lbColl_8000AB2C(h: *mut HitResult, arg: i32, mtx: *mut [f32; 4], z: f32) -> i32;
        FTCOMMON_8007F804 ftCommon_8007F804(fp: *mut Fighter) -> *mut [f32; 4];
        LB_800117F4 lb_800117F4(d: *mut DynamicsDesc, c0: *mut GXColor, c1: *mut GXColor, bone: i32, arg: i32) -> i32;
        FTCO_800B395C ftCo_800B395C(g: G, arg: i32) -> i32;
        LB_80014770 lb_80014770(v: *mut Vec3, arg: i32) -> i32;
        LBGX_8001E2F8 lbGx_8001E2F8(q: *mut Quaternion, pos: *mut Vec3, c: *const U8Vec4, arg: i32, facing: f32) -> i32;
        HSD_STATE_INVALIDATE HSD_StateInvalidate(s: i32);
        FTPARTS_800750C8 ftParts_800750C8(fp: *mut Fighter, i: i32, b: i32) = unsafe { crate::tu::ftparts::ftParts_800750C8(fp, i as u32, b != 0) };
        FTCO_8009F5AC ftCo_8009F5AC(fp: *mut Fighter) = unsafe { crate::tu::ftCo_09f4::ftCo_8009F5AC(fp) };
        FTCO_8009F7F8 ftCo_8009F7F8(fp: *mut Fighter) = unsafe { crate::tu::ftCo_09f4::ftCo_8009F7F8(fp) };
        FTCO_800C8AF0 ftCo_800C8AF0(fp: *mut Fighter);
        FTCO_800C2600 ftCo_800C2600(g: G, arg: i32);
        HSD_JOBJ_DISP_ALL HSD_JObjDispAll(j: *mut HSD_JObj, mtx: *mut [f32; 4], flags: u32, rendermode: u32);
        HSD_GOBJ_80390EB8 HSD_GObj_80390EB8(arg: i32) -> u32;
        // `Mex_OnModelRenderDispatch(kind, gobj, arg1, mtx, ftData_UnkMtxFunc0[kind])`.
        MEX_ON_MODEL_RENDER Mex_OnModelRenderDispatch_UnkMtxFunc0(kind: i32, g: G, arg1: i32, mtx: *mut [f32; 4]);
        HSD_JOBJ_SET_MTX_DIRTY_SUB HSD_JObjSetMtxDirtySub(j: *mut HSD_JObj);
        SCRIPT_MOTION_DRAW_BEGIN script_motion_draw_begin(g: G) -> i32 = super::script_motion_draw_begin(g);
        CAMERA_PC_MAIN_COBJ Camera_PCMainCObj() -> *mut HSD_CObj;
        MOTION_FIGHTER_BEGIN MotionFighterBegin(slot: i32, sub: i32, gobj: i32, view: i32, pos: i32, b5: i32, has_item: i32, costume: i32, falls: i32, speed: i32) -> i32;
        PLAYER_GET_FALLS Player_GetFalls(slot: i32) -> i32 = crate::tu::player::Player_GetFalls(slot);
        MOTION_FIGHTER_END MotionFighterEnd();
        GENO_TOON_ENSURE GenoToonEnsure(slot: i32, kind: i32);
        SURFACE_BEGIN SurfaceBegin(slot: i32);
        SURFACE_END SurfaceEnd();
        MEX_ENABLED_DISABLE_FOD Mex_Enabled_disable_fod_reflection() -> i32;
        // `HSD_GObjPLinkHead[HSD_GOBJ_PLINK_FIGHTER]`.
        PLINK_FIGHTER_HEAD plink_fighter_head() -> G;
    }
    #[allow(dead_code)]
    fn _unused(_: *mut c_void) {}
}

const WB_RENDER_MODEL: i32 = 0;

/// `FT_DRAW_FLAG(fp, bit)` on TARGET_PC (`ftDrawCommon_RenderFlag`): MSB-first bit of x21FC_flag,
/// unless Workbench is drawing, where only the model (bit 7) is drawn, on its option.
pub fn draw_flag(f: &Fighter, bit: i32) -> bool {
    melee_core::ct!("draw_flag");
    let fallback = (unsafe { f.x21FC_flag.byte } as i32 & (<i32 as melee_core::ppc::Ppc>::pshl(1, ((7 - bit)) as i64))) != 0;
    if ext::Wb_RenderActive() == 0 {
        return fallback;
    }
    if bit == 7 { ext::Wb_RenderOption(WB_RENDER_MODEL, fallback as i32) != 0 } else { false }
}

static ftDrawCommon_804D3A88: U8Vec4 = U8Vec4 { x: 0xFF, y: 0xFF, z: 0xFF, w: 0x80 };
static ftDrawCommon_804D3A8C: U8Vec4 = U8Vec4 { x: 0x80, y: 0x80, z: 0xFF, w: 0x80 };
static ftDrawCommon_804D3A90: U8Vec4 = U8Vec4 { x: 0x80, y: 0x80, z: 0x80, w: 0x80 };

/// `ftDrawCommon_8008051C`: view matrix offset to the fighter's draw offset, or NULL.
pub fn ftDrawCommon_8008051C(g: G, out: &mut Mtx) -> Option<*mut [f32; 4]> {
    let v = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    let mut sp54 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    if ext::ftLib_GetShakeOffset(g, &mut sp54) != 0 {
        let cur = ext::HSD_CObjGetCurrent();
        let mut t = m::identity();
        t[0][3] = sp54.x + v.x;
        t[1][3] = sp54.y + v.y;
        t[2][3] = sp54.z + v.z;
        *out = m::concat(unsafe { &(*cur).view_mtx }, &t);
        return Some(out.as_mut_ptr());
    }
    None
}

fn opt(p: Option<*mut [f32; 4]>) -> *mut [f32; 4] {
    p.unwrap_or(core::ptr::null_mut())
}

/// An extra world-space draw for one fighter's render pass (the Envoy boss placeholder, melee_modes::tu::petey).
pub static mut BOSS_DRAW: Option<unsafe fn(G, i32)> = None;
/// The Envoy drive models and effects in the world (melee_modes::tu::drive_draw; presentation only).
pub static mut WORLD_DRAW: Option<unsafe fn(G, i32)> = None;
/// The Envoy exploration room's map models (melee_modes::tu::explore; presentation only).
pub static mut MAP_DRAW: Option<unsafe fn(G, i32)> = None;

/// The fighter whose main model pass is drawing now (null otherwise): the body-group tint's owner.
pub static mut SPECIAL_DRAW: Option<fn(G)> = None;
pub static mut PROP_DRAW: Option<fn(G)> = None;
pub static mut DRAW_FIGHTER: G = core::ptr::null_mut();

/// Render-only silhouette mode (melee_gx `silhouette`, `MELEE_SILHOUETTE=1`): the draw class of the GX draws from
/// here on (0 the world, n port n). Installed by the engine only with the mode on; None otherwise (nothing encoded).
pub static mut SILHOUETTE_CLASS: Option<fn(u32)> = None;

/// Mark the fighter's own model draws (body, its sword / cape joints, the accessory) as port `player_idx + 1`;
/// Nana shares Popo's port. Effects, trails, held items and the shadow stay world draws.
#[inline]
fn sil_class(g: G, on: bool) {
    if let Some(f) = unsafe { SILHOUETTE_CLASS } {
        f(if on { fp(g).player_idx as u32 + 1 } else { 0 });
    }
}

/// `ftDrawCommon_800805C8`: debug overlays, then (bit 7) the model itself.
pub fn ftDrawCommon_800805C8(g: G, arg1: i32, arg2: bool) {
    melee_core::ct!("ftDrawCommon_800805C8");
    let f = fp(g);
    let fpp: *mut Fighter = f;
    let mut inv = false;
    if draw_flag(f, 6) {
        for i in 0..f.x914.len() {
            if ext::lbColl_80009F54(&mut f.x914[i], arg1, f.x34_scale.y) != 0 {
                inv = true;
            }
        }
        let n = f.hurt_capsules_len as usize;
        if f.x221D_b6() != 0 {
            for i in 0..n {
                if ext::lbColl_8000A584(&mut f.hurt_capsules[i].capsule, 1, arg1, ext::ftCommon_8007F804(fpp), f.cur_pos.z) != 0 {
                    inv = true;
                }
            }
        } else {
            let f2 = f.x1988;
            if f2 == 0 && f.x198C == 0 {
                for i in 0..n {
                    if ext::lbColl_8000A244(&mut f.hurt_capsules[i].capsule, arg1, ext::ftCommon_8007F804(fpp), f.cur_pos.z) != 0 {
                        inv = true;
                    }
                }
            } else {
                let k: u32 = if f.x198C == 2 || f2 == 2 { 2 } else { 1 };
                for i in 0..n {
                    if ext::lbColl_8000A584(&mut f.hurt_capsules[i].capsule, k, arg1, ext::ftCommon_8007F804(fpp), f.cur_pos.z) != 0 {
                        inv = true;
                    }
                }
            }
        }
        if f.reflecting() != 0 && ext::lbColl_8000A95C(&mut f.reflect_hit, arg1, ext::ftCommon_8007F804(fpp), f.cur_pos.z) != 0 {
            inv = true;
        }
        if f.x2218_b6() != 0 && ext::lbColl_8000AB2C(&mut f.absorb_hit, arg1, ext::ftCommon_8007F804(fpp), f.cur_pos.z) != 0 {
            inv = true;
        }
        if f.x221B.x221B_b0() != 0 && ext::lbColl_8000A78C(&mut f.shield_hit, arg1, ext::ftCommon_8007F804(fpp), f.cur_pos.z) != 0 {
            inv = true;
        }
    }
    if draw_flag(f, 5) {
        for i in 0..f.x166C as usize {
            if ext::lbColl_8000A460(unsafe { f.x1670.as_mut_ptr().add(i) }, arg1) != 0 {
                inv = true;
            }
        }
        for i in 0..f.dynamics_num.max(0) as u32 as usize {
            let mut c0 = GXColor { r: 0xFF, g: 0xFF, b: 0xFF, a: 0xFE };
            let mut c1 = GXColor { r: 0xFF, g: 0xFF, b: 0xFF, a: 0xFF };
            let bone = f.dynamic_bone_sets[i].bone_id;
            if ext::lb_800117F4(&mut f.dynamic_bone_sets[i].dyn_desc, &mut c0, &mut c1, bone, arg1) != 0 {
                inv = true;
            }
        }
    }
    if draw_flag(f, 3) && ext::ftCo_800B395C(g, arg1) != 0 {
        inv = true;
    }
    if draw_flag(f, 4) && f.x2223_b5() != 0 && ext::lb_80014770(&mut f.dmg.x1930.x0, arg1) != 0 {
        inv = true;
    }
    if draw_flag(f, 2) {
        let p = &mut f.x294_itPickup;
        if f.ground_or_air as i32 == 0 {
            if ext::lbGx_8001E2F8(&mut p.gr_light_offset, &mut f.cur_pos, &ftDrawCommon_804D3A88, arg1, f.facing_dir) != 0 {
                inv = true;
            }
            if ext::lbGx_8001E2F8(&mut p.gr_heavy_offset, &mut f.cur_pos, &ftDrawCommon_804D3A90, arg1, f.facing_dir) != 0 {
                inv = true;
            }
        } else if ext::lbGx_8001E2F8(&mut p.air_light_offset, &mut f.cur_pos, &ftDrawCommon_804D3A8C, arg1, f.facing_dir) != 0 {
            inv = true;
        }
    }
    if draw_flag(f, 1) && f.x2227_b2() == 0 && ext::lbColl_8000A044(&mut f.x1064_thrownHitbox, arg1, f.x34_scale.y) != 0 {
        inv = true;
    }
    if draw_flag(f, 0) && f.x2229_b4() == 0 {
        for i in 0..f.x1614.len() {
            if ext::lbColl_8000A1A8(&mut f.x1614[i], arg1, f.x34_scale.y) != 0 {
                inv = true;
            }
        }
    }
    if let Some(d) = unsafe { BOSS_DRAW } {
        unsafe { d(g, arg1) };
        inv = true;
    }
    if let Some(d) = unsafe { WORLD_DRAW } {
        unsafe { d(g, arg1) };
        inv = true;
    }
    if let Some(d) = unsafe { MAP_DRAW } {
        unsafe { d(g, arg1) };
        inv = true;
    }
    if inv {
        ext::HSD_StateInvalidate(-1);
    }
    if !draw_flag(f, 7) {
        return;
    }
    if f.invisible() == 0 && f.x221E_b5() == 0 && arg2 {
        ext::ftParts_800750C8(fpp, 1, 0);
        ext::ftParts_800750C8(fpp, 4, 0);
        if f.is_metal() != 0 || f.x2226_b5() != 0 || f.x2227_b3() != 0 {
            ext::ftParts_800750C8(fpp, 0, 0);
            ext::ftParts_800750C8(fpp, 2, 1);
        } else {
            ext::ftParts_800750C8(fpp, 2, 0);
            ext::ftParts_800750C8(fpp, 0, 1);
        }
        ext::ftCo_8009F5AC(fpp);
        f.set_x2223_b2(0);
        f.set_x2227_b7(1);
        f.set_x2228_b0(0);
        let mut sp78: Mtx = [[0.0; 4]; 3];
        let mtx = opt(ftDrawCommon_8008051C(g, &mut sp78));
        unsafe { DRAW_FIGHTER = g };
        sil_class(g, true);
        ext::HSD_JObjDispAll(unsafe { (*g).hsd_obj } as *mut HSD_JObj, mtx, ext::HSD_GObj_80390EB8(arg1), 0);
        sil_class(g, false);
        unsafe { DRAW_FIGHTER = core::ptr::null_mut() };
        ext::Mex_OnModelRenderDispatch_UnkMtxFunc0(f.kind as i32, g, arg1, mtx);
        if arg1 == 0 {
            if let Some(draw) = unsafe { PROP_DRAW } {
                draw(g);
            }
        }
        if arg1 == 2 {
            if let Some(draw) = unsafe { SPECIAL_DRAW } {
                draw(g);
            }
        }
        ext::ftCo_800C8AF0(fpp);
        ext::ftCo_8009F7F8(fpp);
    }
    if !f.x20A0_accessory.is_null() {
        sil_class(g, true);
        ext::HSD_JObjDispAll(f.x20A0_accessory, core::ptr::null_mut(), ext::HSD_GObj_80390EB8(arg1), 0);
        sil_class(g, false);
    }
    ext::ftCo_800C2600(g, arg1);
}

/// `ftDrawCommon_80080C28`: the FoD floor-reflection render callback.
pub fn ftDrawCommon_80080C28(g: G, flag_index: i32) {
    melee_core::ct!("ftDrawCommon_80080C28");
    let f = fp(g);
    let fpp: *mut Fighter = f;
    if !draw_flag(f, 7) {
        return;
    }
    if f.invisible() == 0 && f.x221E_b5() == 0 && f.x2226_b5() == 0 {
        ext::ftCo_8009F5AC(fpp);
        if !f.x5AC.xC[1].is_null() {
            ext::ftParts_800750C8(fpp, 0, 0);
            ext::ftParts_800750C8(fpp, 2, 0);
            ext::ftParts_800750C8(fpp, 4, 0);
            ext::ftParts_800750C8(fpp, 1, 1);
        }
        f.set_x2223_b2(0);
        f.set_x2223_b3(0);
        f.set_x2227_b7(0);
        f.set_x2228_b0(1);
        let mut sp70: Mtx = [[0.0; 4]; 3];
        let vmtx = opt(ftDrawCommon_8008051C(g, &mut sp70));
        ext::HSD_JObjDispAll(unsafe { (*g).hsd_obj } as *mut HSD_JObj, vmtx, ext::HSD_GObj_80390EB8(flag_index), 0);
        ext::Mex_OnModelRenderDispatch_UnkMtxFunc0(f.kind as i32, g, flag_index, vmtx);
        ext::ftCo_800C8AF0(fpp);
        ext::ftCo_8009F7F8(fpp);
    }
    if !f.x20A0_accessory.is_null() {
        ext::HSD_JObjDispAll(f.x20A0_accessory, core::ptr::null_mut(), ext::HSD_GObj_80390EB8(flag_index), 0);
    }
}

/// `ftDrawCommon_80080E18_inline0/1`: the shadow/outline passes; `b3` is the x2223_b3 value.
fn pass(g: G, flag_index: i32, b3: u8) {
    let f = fp(g);
    let fpp: *mut Fighter = f;
    if draw_flag(f, 7) && f.invisible() == 0 && f.x221E_b5() == 0 && f.x2226_b5() == 0 {
        ext::ftParts_800750C8(fpp, 0, 0);
        ext::ftParts_800750C8(fpp, 1, 0);
        ext::ftParts_800750C8(fpp, 2, 0);
        ext::ftParts_800750C8(fpp, 4, 1);
        f.set_x2223_b2(1);
        f.set_x2223_b3(b3);
        let j = unsafe { (*g).hsd_obj } as *mut HSD_JObj;
        let ret = ext::HSD_GObj_80390EB8(flag_index);
        let mut sp: Mtx = [[0.0; 4]; 3];
        let mtx = opt(ftDrawCommon_8008051C(g, &mut sp));
        sil_class(g, true);
        ext::HSD_JObjDispAll(j, mtx, ret, 0);
        sil_class(g, false);
    }
}

/// `ftDrawCommon_80080E18_inline2`: put the fighter at a camera-space point (C reads
/// `mv.co.walk.fast_anim_frame` as a Vec3, kept).
fn place_in_view(g: G) {
    let f = fp(g);
    let j = unsafe { (*g).hsd_obj } as *mut HSD_JObj;
    let mp = ext::HSD_CObjGetInvViewingMtxPtr(ext::Camera_800310B8());
    let src = unsafe { *(core::ptr::addr_of!(f.mv.co.walk.fast_anim_frame) as *const Vec3) };
    let rows = unsafe { core::slice::from_raw_parts(mp as *const [f32; 4], 3) };
    let r = m::mult_vec(rows, &melee_core::vec::Vec3 { x: src.x, y: src.y, z: src.z });
    if crate::hooks::slippi_codes() == 2 {
        // Slippi online FreezeDeadUpFallPhysics @80080E80: the camera-space point goes to the jobj translate only
        // (no matrix-dirty call); cur_pos is left where the KO happened
        assert!(!j.is_null(), "jobj.h:481");
        unsafe { (*j).translate = Vec3 { x: r.x, y: r.y, z: r.z } };
        return;
    }
    f.cur_pos = Vec3 { x: r.x, y: r.y, z: r.z };
    assert!(!j.is_null(), "jobj.h:481");
    unsafe {
        (*j).translate = f.cur_pos;
        if (*j).flags & (1 << 25) == 0 && !((*j).flags & (1 << 23) == 0 && (*j).flags & (1 << 6) != 0) {
            ext::HSD_JObjSetMtxDirtySub(j);
        }
    }
}

fn surface_impl(g: G, arg1: i32) {
    let f = fp(g);
    if f.is_sleeping() == 0 && (ext::Wb_RenderActive() != 0 || ext::ftLib_UpdateScreenVisibility(g) != 0) {
        match ext::Camera_80031060() {
            1 => {
                if fp(g).x2220_b7() != 0 {
                    place_in_view(g);
                }
                if !fp(g).x5AC.xC[4].is_null() {
                    pass(g, arg1, 0);
                    ftDrawCommon_800805C8(g, arg1, true);
                    pass(g, arg1, 1);
                }
            }
            0 => {
                fp(g).set_x2223_b3(0);
                let a2 = fp(g).x5AC.xC[4].is_null();
                ftDrawCommon_800805C8(g, arg1, a2);
            }
            _ => {}
        }
    }
}

/// `script_motion_draw_begin` (pc/gameworld/script_motion_draw.h, static inline): start capturing the fighter's pose for the
/// motion draw when the current camera is the main one (not a reflection / refraction / diagnostic camera). The C passes the
/// guest addresses of the gobj, the view matrix and the position as `int`.
pub fn script_motion_draw_begin(g: G) -> i32 {
    melee_core::ct!("script_motion_draw_begin");
    let f = fp(g);
    let camera = ext::HSD_CObjGetCurrent();
    /* Exclude reflection/refraction and fighter diagnostic cameras. */
    if ext::Camera_80031060() != 0 || camera.is_null() || camera != ext::Camera_PCMainCObj() {
        return 0;
    }
    // `speed.f = vx*vx + vy*vy`: one fused site (the left product is the fused one).
    let speed = melee_core::fp::fmadds(f.self_vel.x, f.self_vel.x, f.self_vel.y * f.self_vel.y);
    let falls = ext::Player_GetFalls(f.player_idx as i32);
    ext::MotionFighterBegin(
        f.player_idx as i32 + 1,
        f.is_sub_fighter() as i32,
        g as usize as i32,
        unsafe { &(*camera).view_mtx } as *const _ as usize as i32,
        &f.cur_pos as *const _ as usize as i32,
        f.x2219_b5() as i32,
        (!f.item_gobj.is_null()) as i32,
        f.costume_id as i32,
        falls,
        speed.to_bits() as i32,
    )
}

/// `ftDrawCommon_80080E18` (TARGET_PC wrapper: motion draw, Geno toon, per-port surface).
pub fn ftDrawCommon_80080E18(g: G, arg1: i32) {
    melee_core::ct!("ftDrawCommon_80080E18");
    melee_core::referee_native!(ftDrawCommon_80080E18, [R(g, "HSD_GObj"), I(arg1)], v, ftDrawCommon_80080E18(g, arg1));
    let motion = ext::script_motion_draw_begin(g);
    let (pid, kind) = (fp(g).player_idx as i32, fp(g).kind as i32);
    ext::GenoToonEnsure(pid + 1, kind);
    ext::SurfaceBegin(fp(g).player_idx as i32 + 1);
    surface_impl(g, arg1);
    ext::SurfaceEnd();
    if motion != 0 {
        ext::MotionFighterEnd();
    }
}

unsafe extern "C" fn cb_80080E18(g: *mut HSD_GObj, a: isize) { ftDrawCommon_80080E18(g, a as i32) }
unsafe extern "C" fn cb_80080C28(g: *mut HSD_GObj, a: isize) { ftDrawCommon_80080C28(g, a as i32) }

fn for_each_fighter(mut f: impl FnMut(G)) {
    let mut g = ext::plink_fighter_head();
    while !g.is_null() {
        f(g);
        g = unsafe { (*g).next };
    }
}

/// `ftDrawCommon_80081118`: normal render callback on every fighter.
pub fn ftDrawCommon_80081118() {
    melee_core::ct!("ftDrawCommon_80081118");
    for_each_fighter(|g| unsafe { (*g).render_cb = Some(cb_80080E18) });
}

/// `ftDrawCommon_80081140`: FoD reflection callback (m-ex opt-in: none with 4+ players).
pub fn ftDrawCommon_80081140() {
    melee_core::ct!("ftDrawCommon_80081140");
    if ext::Mex_Enabled_disable_fod_reflection() != 0 && ext::ftLib_CountFighters() >= 4 {
        for_each_fighter(|g| unsafe { (*g).render_cb = None });
        return;
    }
    for_each_fighter(|g| unsafe { (*g).render_cb = Some(cb_80080C28) });
}

fn parts4(order: [i32; 4]) {
    for_each_fighter(|g| {
        let f: *mut Fighter = fp(g);
        if unsafe { !(*f).x5AC.xC[1].is_null() } {
            ext::ftParts_800750C8(f, order[0], 0);
            ext::ftParts_800750C8(f, order[1], 0);
            ext::ftParts_800750C8(f, order[2], 0);
            ext::ftParts_800750C8(f, order[3], 1);
        }
    });
}

/// `ftDrawCommon_80081168`.
pub fn ftDrawCommon_80081168() { melee_core::ct!("ftDrawCommon_80081168"); parts4([1, 2, 4, 0]) }
/// `ftDrawCommon_80081200`.
pub fn ftDrawCommon_80081200() { melee_core::ct!("ftDrawCommon_80081200"); parts4([0, 2, 4, 1]) }
