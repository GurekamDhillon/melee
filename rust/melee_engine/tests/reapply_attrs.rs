//! Every path that reapplies a fighter's attributes (ftCo_800D105C), run on the engine's installed wiring
//! (melee_link::install + install_retail + seams::install, as Engine::boot installs them), so the m-ex seam
//! (gw_Mex_OnReapplyAttrDispatch -> ftKindCalcIndiviParamTable[kind]) is the one the game runs. No disc: the
//! fighters, their ftData and the PlCo multiplier tables are built here with dyadic values (every product exact).
//!
//! Retail call chains (main.dol, notes/reapply.md):
//! - bunny hood on  ftCommon_8007FA58 -> ftCommon_8007F948 -> ftCo_800D105C -> ft_80081C88
//! - bunny hood off ftCommon_8007F9B4 -> ftCo_800D105C -> ft_80081C88
//! - metal on       ftLib_ApplyMetalBox -> ftCo_800C8348 -> ftCo_800D105C -> ft_80081C88
//! - metal off      ftCo_800C8540 -> ftCo_800D105C -> ft_80081C88
//! - mushrooms      ftCo_800D15D0 / ftCo_800D1F6C (grow / shrink) and ftCo_800D1B04 / ftCo_800D23F4 (expiry)
//!                  -> ftCo_800D2770 -> ftLib_SetScale -> ftCo_800D105C -> ftCamera_80076064 -> ft_80081C88
//! - starman (ftColl_8007B7FC) and Kirby's copy gain / loss (ftKb_SpecialN_800F1BAC / 800F5D04) reach no reapply.
//! Inside ftCo_800D105C: reload, size (ftCo_800CF6E8), bunny, metal, x2229_b1, the per-kind entry
//! (ftXx_Init_LoadSpecialAttrs: dat_attrs = ext_attr), ftCo_800D0CBC (x2D0->x14 *= size x bunny x metal), DK's x2CC.
#![allow(static_mut_refs, non_snake_case)]
use melee_fighter::tu::ftdata as d;
use melee_types::*;

static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn zbox<T>() -> Box<T> {
    unsafe { Box::<T>::new_zeroed().assume_init() }
}
fn words<T>(p: &mut T) -> &mut [u32] {
    unsafe { core::slice::from_raw_parts_mut(p as *mut T as *mut u32, core::mem::size_of::<T>() / 4) }
}

const MARIO: u32 = 0;
const DK: u32 = 3;
const KIRBY: u32 = 4;
const PURIN: u32 = 15;

// PlCo multipliers: size exponents all 1 (ftCo_CalcYScaledKnockback(a, s, 1) = s * a), bunny 1.5, metal 0.75 / 1.25 / 2
const BUNNY: f32 = 1.5;
const M_JUMP: f32 = 0.75; // 804D651C x4 (jump_v, and ftCo_800D0CBC's multi-jump factor), x8 hop_v
const M_GRAV: f32 = 1.25; // xC gravity
const M_WEIGHT: f32 = 2.0; // x18 weight

static mut CALLS: [u32; 33] = [0; 33];
static mut ORIG: [HSD_GObjEvent; 33] = [None; 33];
static mut CB0: u32 = 0;

/// ftKindCalcIndiviParamTable[kind], counted.
unsafe extern "C" fn counted(g: *mut HSD_GObj) {
    let k = (*((*g).user_data as *mut Fighter)).kind as usize;
    CALLS[k] += 1;
    ORIG[k].expect("vanilla ftKindCalcIndiviParamTable entry")(g);
}
unsafe extern "C" fn mushroom_x0(_g: *mut HSD_GObj) {
    CB0 += 1;
}

struct Tables {
    _k24: Box<Fighter_804D6524_t>,
    _k20: Box<Fighter_804D6520_t>,
    _k1c: Box<Fighter_804D651C_t>,
    _k18: Box<Fighter_804D6518_t>,
    _cd: Box<ftCommonData>,
    _parts: std::vec::Vec<Box<FighterPartsTable>>,
    _parts_ptrs: Box<[*mut FighterPartsTable; 33]>,
}

fn install() -> (std::sync::MutexGuard<'static, ()>, Tables) {
    let g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        melee_link::install();
        melee_link::install_retail();
        melee_engine::seams::install();
        melee_engine::geno_host::install(); // Geno_ApplyAttrs (no profile: vanilla attributes)
        for k in 0..33 {
            ORIG[k] = d::ftKindCalcIndiviParamTable[k];
            if ORIG[k].is_some() {
                d::ftKindCalcIndiviParamTable[k] = Some(counted);
            }
        }
    });
    let mut k24: Box<Fighter_804D6524_t> = zbox();
    for w in words(&mut *k24) { *w = 1.0f32.to_bits(); }
    let mut k20: Box<Fighter_804D6520_t> = zbox();
    for w in words(&mut *k20) { *w = BUNNY.to_bits(); }
    let mut k1c: Box<Fighter_804D651C_t> = zbox();
    for w in words(&mut *k1c) { *w = M_JUMP.to_bits(); }
    k1c.xC = M_GRAV;
    k1c.x10 = M_GRAV;
    k1c.x14 = M_GRAV;
    k1c.x18 = M_WEIGHT;
    let mut k18: Box<Fighter_804D6518_t> = zbox();
    k18.x0 = 1.0;
    k18.x4 = 1.0;
    let mut cd: Box<ftCommonData> = zbox();
    cd.x688 = 600; // mushroom timer
    cd.x68C = 1000;
    let mut parts: std::vec::Vec<Box<FighterPartsTable>> = (0..33).map(|_| zbox()).collect();
    let mut pp: Box<[*mut FighterPartsTable; 33]> = Box::new([core::ptr::null_mut(); 33]);
    for (i, p) in parts.iter_mut().enumerate() { pp[i] = &mut **p; }
    unsafe {
        melee_runtime::shared::Fighter_804D6524 = &mut *k24;
        melee_runtime::shared::Fighter_804D651C = &mut *k1c;
        melee_runtime::shared::Fighter_804D6518 = &mut *k18;
        melee_fighter::hooks::FIGHTER_804D6520 = &*k20;
        melee_fighter::hooks::P_FT_COMMON_DATA = &*cd;
        melee_fighter::hooks::FT_PARTS_TABLE = pp.as_mut_ptr();
        use melee_fighter::hooks as h;
        // model / item / sound / rumble / camera side effects of the callers: not attribute state
        h::FIGHTER_UPDATE_MODEL_SCALE = Some(|_| {});
        h::PLAY_SFX = Some(|_, _, _, _| {});
        h::PLAYER_8003544C = Some(|_, _| false);
        h::IT_8026B54C = Some(|_| 600.0);
        h::ITEM_8026A8EC = Some(|_| {});
        h::IT_8026BD0C = Some(|_| {});
        h::ITEM_8026ABD8 = Some(|_, _, _| {});
        h::ITEM_8026AB54 = Some(|_, _, _| {});
        h::IT_8026BCF4 = Some(|_| {});
        h::IT_80294EB0 = Some(|_, _, _| {});
        h::IT_80294E78 = Some(|_, _| {});
        h::MEX_ON_APPLY_HEAD_ITEM = Some(|_, _| {});
        h::IT_GET_KIND = Some(|_| It_Kind_MetalB as i32);
        use melee_fighter::tu::ftlib::ext as l;
        l::IT_8026B560 = Some(|_| 900.0);
        l::IT_8026B574 = Some(|_| 100.0);
        l::CAMERA_REQUEST_QUAKE = Some(|_, _| {});
        melee_fighter::tu::ftcamera::ext::Stage_GetCamFixedZoom = Some(|| 1.0);
        use melee_fighter::tu::ftcoll::ext as c;
        c::FTCO_800BFFD0 = Some(|_, _, _| false);
        c::IT_8026B588 = Some(|| 0x7FFF_FFFF);
        c::FT_80088080 = Some(|_| {});
        CALLS = [0; 33];
    }
    (g, Tables { _k24: k24, _k20: k20, _k1c: k1c, _k18: k18, _cd: cd, _parts: parts, _parts_ptrs: pp })
}

/// A fighter of `kind` whose ftData is built here; its dat_attrs / x2D0 / x2CC are set up as the kind's OnLoad does
/// (ftKb_Init_OnLoad / ftPr_Init_OnLoad: x2D0 = dat_attrs; ftDk_Init_OnLoad: x2CC = dat_attrs, x2222_b0).
struct Ft {
    f: Box<Fighter>,
    g: Box<HSD_GObj>,
    co: Box<ftCo_DatAttrs>,
    ext: Box<[u32; 0x200]>,
    dat: Box<[u32; 0x200]>,
    _fd: Box<ftData>,
    _pick: Box<itPickup>,
    _v2: Box<Vec2>,
    _x44: Box<ftData_x44_t>,
    _x3c: Box<UnkFloat6_Camera>,
    _x8: Box<ftData_x8>,
    _cam: Box<CmSubject>,
}

fn ext_word(i: usize) -> f32 {
    (i % 16 + 1) as f32 * 0.25
}

impl Ft {
    fn new(kind: u32, player: u8) -> Ft {
        let mut co: Box<ftCo_DatAttrs> = zbox();
        for (i, w) in words(&mut *co).iter_mut().enumerate() { *w = ext_word(i).to_bits(); }
        let mut ext: Box<[u32; 0x200]> = Box::new([0; 0x200]);
        for (i, w) in ext.iter_mut().enumerate() { *w = (ext_word(i + 3) * 2.0).to_bits(); }
        if kind == KIRBY || kind == PURIN {
            ext[0x28 / 4] = 5; // Fighter_x2D0_t.x28: number of multi-jumps (jumpaerial_number_of_jumps)
        }
        let dat: Box<[u32; 0x200]> = Box::new([0xDEAD_BEEF; 0x200]);
        let mut fd: Box<ftData> = zbox();
        let mut pick: Box<itPickup> = zbox();
        pick.gr_light_offset.x = 0.5;
        let mut v2: Box<Vec2> = zbox();
        v2.x = 0.75;
        let mut x44: Box<ftData_x44_t> = zbox();
        let x3c: Box<UnkFloat6_Camera> = zbox();
        let x8: Box<ftData_x8> = zbox();
        let cam: Box<CmSubject> = zbox();
        x44.unkC = 1.0;
        let mut f: Box<Fighter> = zbox();
        let mut g: Box<HSD_GObj> = zbox();
        fd.x0 = &mut *co;
        fd.ext_attr = ext.as_mut_ptr() as *mut _;
        fd.x40 = &mut *pick;
        fd.x50 = &mut *v2;
        fd.x44 = &mut *x44;
        fd.x3C = &*x3c as *const _ as *mut _;
        fd.x8 = &*x8 as *const _ as *mut _;
        f.kind = kind as _;
        f.player_idx = player;
        f.ft_data = &mut *fd;
        f.facing_dir = 1.0;
        f.x34_scale.x = 1.0;
        f.x34_scale.y = 1.0;
        f.x34_scale.z = 1.0;
        f.x890_cameraBox = &*cam as *const _ as *mut _;
        f.ground_or_air = GA_Air as _;
        f.coll_data.ecb_source.kind = ECBSource_JObj as _;
        let mut ft = Ft { f, g: zbox(), co, ext, dat, _fd: fd, _pick: pick, _v2: v2, _x44: x44, _x3c: x3c, _x8: x8, _cam: cam };
        core::mem::swap(&mut ft.g, &mut g);
        ft.f.dat_attrs = ft.dat.as_mut_ptr() as *mut _;
        if kind == KIRBY || kind == PURIN {
            ft.f.x2D0 = ft.dat.as_mut_ptr() as *mut _;
        }
        if kind == DK {
            ft.f.x2CC = ft.dat.as_mut_ptr() as *mut _;
            ft.f.set_x2222_b0(1);
        }
        ft.f.gobj = &mut *ft.g;
        ft.g.user_data = &mut *ft.f as *mut Fighter as *mut _;
        ft
    }
    fn gp(&mut self) -> *mut HSD_GObj {
        &mut *self.g
    }
    fn calls(&self) -> u32 {
        unsafe { CALLS[self.f.kind as usize] }
    }

    /// The attribute state ftCo_800D105C must leave for the fighter's current size / bunny / metal, computed from the
    /// DAT values (so a reapply that compounded on the previous one fails), and the per-kind results.
    #[track_caller]
    fn check(&self, what: &str) {
        let s = self.f.x34_scale.y;
        let b = !self.f.x197C.is_null();
        let m = self.f.is_metal() != 0;
        let fb = |x: f32| if b { x * BUNNY } else { x };
        let a = &self.f.co_attrs;
        let base = &*self.co;
        assert_eq!(a.gravity, {
            let mut v = base.gravity * s;
            v = fb(v);
            if m { v *= M_GRAV }
            v
        }, "{what}: gravity");
        assert_eq!(a.weight, if m { base.weight * s * M_WEIGHT } else { base.weight * s }, "{what}: weight");
        assert_eq!(a.jump_v_initial_velocity, {
            let mut v = fb(base.jump_v_initial_velocity * s);
            if m { v *= M_JUMP }
            v
        }, "{what}: jump_v_initial_velocity");
        assert_eq!(a.dash_accel_mul, fb(base.dash_accel_mul), "{what}: dash_accel_mul (bunny only)");
        assert_eq!(a.dash_initial_velocity, base.dash_initial_velocity, "{what}: dash_initial_velocity (no modifier)");
        // ft_80081C88 ran after the reapply: the collision weight is the new one, at the new size
        assert_eq!(self.f.coll_data.x50, a.weight, "{what}: coll_data.x50 (ft_80081C88 after the reapply)");
        assert_eq!(self.f.coll_data.ecb_source.x128, 10.0 * s, "{what}: ft_80081C88's scale (ECB)");
        // per kind: dat_attrs reloaded from ext_attr (ftXx_Init_LoadSpecialAttrs), then the kind's in-place scales
        let kind = self.f.kind;
        let mj = {
            let mut v = s;
            if b { v *= BUNNY }
            if m { v *= M_JUMP }
            v
        };
        let size = match kind {
            MARIO => core::mem::size_of::<ftMario_DatAttrs>(),
            DK => core::mem::size_of::<ftDonkeyAttributes>(),
            KIRBY => core::mem::size_of::<ftKb_DatAttrs>(),
            _ => core::mem::size_of::<ftPurinAttributes>(),
        };
        for i in 0..0x200 {
            let e = self.ext[i];
            let got = self.dat[i];
            let want = match (kind, i) {
                (KIRBY | PURIN, 5..=9) => (f32::from_bits(e) * mj).to_bits(), // x2D0->x14[0..5] (ftCo_800D0CBC)
                (DK, 5..=7) if s != 1.0 => (f32::from_bits(e) * s).to_bits(), // x2CC->x14 / x18 / x1C
                _ if i < size / 4 => e,
                _ => 0xDEAD_BEEF, // past the kind's record: untouched
            };
            assert_eq!(got, want, "{what}: kind {kind} dat_attrs word {i:#x} ({} vs {})", f32::from_bits(got), f32::from_bits(want));
        }
    }
}

fn reapply(ft: &mut Ft) {
    melee_fighter::hooks::ftco_800d105c(ft.gp());
    melee_fighter::hooks::ft_80081c88(ft.gp(), ft.f.x34_scale.y);
}

const KINDS: [u32; 4] = [MARIO, DK, KIRBY, PURIN];

/// The installed seam runs the vanilla per-kind entry once per reapply, and a repeated reapply does not compound.
#[test]
fn reapply_runs_indivi_param_once_and_is_idempotent() {
    let (_l, _t) = install();
    for k in KINDS {
        let mut ft = Ft::new(k, 0);
        let mut bunny: Box<HSD_GObj> = zbox();
        ft.f.x197C = &mut *bunny;
        ft.f.set_is_metal(1);
        ft.f.x34_scale.y = 2.0;
        let c0 = ft.calls();
        for n in 1..=3 {
            reapply(&mut ft);
            assert_eq!(ft.calls(), c0 + n, "kind {k}: ftKindCalcIndiviParamTable[{k}] once per ftCo_800D105C");
            ft.check(&format!("kind {k}, reapply {n}"));
        }
        ft.f.x197C = core::ptr::null_mut();
    }
}

/// Bunny hood on (ftCommon_8007FA58) and off (ftCommon_8007F9B4, the timer / drop / death paths).
#[test]
fn bunny_hood_on_off() {
    use melee_fighter::tu::ftcommon as c;
    let (_l, _t) = install();
    for k in KINDS {
        let mut ft = Ft::new(k, 1);
        reapply(&mut ft); // spawn: Fighter_Spawn -> ftCo_800D105C
        ft.check("spawn");
        let mut item: Box<HSD_GObj> = zbox();
        let c0 = ft.calls();
        c::ftcommon_8007fa58(ft.gp() as _, &mut *item as *mut _ as _);
        assert_eq!(ft.f.x197C, &mut *item as *mut HSD_GObj);
        assert_eq!(ft.f.x2014, 600);
        assert_eq!(ft.calls(), c0 + 1);
        ft.check(&format!("kind {k}: bunny hood on"));
        // a second hood while wearing one only refreshes the timer: no reapply (ftCommon_8007FA58's early return)
        let mut item2: Box<HSD_GObj> = zbox();
        c::ftcommon_8007fa58(ft.gp() as _, &mut *item2 as *mut _ as _);
        assert_eq!(ft.calls(), c0 + 1, "kind {k}: refresh reapplied");
        ft.check(&format!("kind {k}: bunny hood refresh"));
        c::ftcommon_8007f9b4(ft.gp() as _);
        assert!(ft.f.x197C.is_null());
        assert_eq!(ft.calls(), c0 + 2);
        ft.check(&format!("kind {k}: bunny hood off"));
    }
}

/// Metal box on (ftLib_ApplyMetalBox -> ftCo_800C8348) and off (ftCo_800C8540: timer / health / death).
#[test]
fn metal_box_on_off() {
    use melee_fighter::tu::ftmetal as m;
    let (_l, _t) = install();
    for k in KINDS {
        let mut ft = Ft::new(k, 2);
        reapply(&mut ft);
        let mut item: Box<HSD_GObj> = zbox();
        let c0 = ft.calls();
        melee_fighter::tu::ftlib::ftlib_applymetalbox(ft.gp() as _, &mut *item as *mut _ as _);
        assert_eq!(ft.f.is_metal(), 1);
        assert_eq!((ft.f.metal_timer, ft.f.metal_health), (900, 100));
        assert_eq!(ft.calls(), c0 + 1);
        ft.check(&format!("kind {k}: metal on"));
        // a second box while metal: ftCo_800C8348 only refreshes, ftLib_ApplyMetalBox still reapplies (retail)
        melee_fighter::tu::ftlib::ftlib_applymetalbox(ft.gp() as _, &mut *item as *mut _ as _);
        assert_eq!(ft.calls(), c0 + 2);
        ft.check(&format!("kind {k}: metal again"));
        // metal + bunny hood together
        let mut hood: Box<HSD_GObj> = zbox();
        melee_fighter::tu::ftcommon::ftcommon_8007fa58(ft.gp() as _, &mut *hood as *mut _ as _);
        ft.check(&format!("kind {k}: metal + bunny"));
        m::ftCo_800C8540(ft.gp() as _);
        assert_eq!(ft.f.is_metal(), 0);
        assert_eq!(ft.calls(), c0 + 4);
        ft.check(&format!("kind {k}: metal off (bunny kept)"));
        melee_fighter::tu::ftcommon::ftcommon_8007f9b4(ft.gp() as _);
        ft.check(&format!("kind {k}: all off"));
    }
}

/// Super (grow, expiry) and poison (shrink, expiry) mushrooms: the state callbacks with the scale pair the Kinoko
/// start state leaves in mv (fn_800D299C: walk.middle_anim_frame / fast_anim_frame).
#[test]
fn mushrooms_grow_shrink_expire() {
    use melee_fighter::tu::{ftCo_KinokoGiantEnd as ge, ftCo_KinokoGiantStart as gs, ftCo_KinokoSmallEnd as se, ftCo_KinokoSmallStart as ss};
    let (_l, _t) = install();
    for k in KINDS {
        let mut ft = Ft::new(k, 3);
        reapply(&mut ft);
        let c0 = ft.calls();
        // the start state's entry stores the air-exit callback through unk_800D2890.x0 (fn_800D2890), the word the end
        // callbacks call as mushroom.x0: one native slot (gen/native_unions.py)
        unsafe { ft.f.mv.co.mushroom.x0 = None };
        melee_fighter::tu::ft_0d27::fn_800d2890(ft.gp(), ftCo_MS_FallAerial as i32);
        assert!(unsafe { ft.f.mv.co.mushroom.x0 }.is_some(), "fn_800D2890's callback is mushroom.x0");
        unsafe {
            ft.f.mv.co.mushroom.x0 = Some(mushroom_x0);
            ft.f.mv.co.walk.middle_anim_frame = 1.0;
            ft.f.mv.co.walk.fast_anim_frame = 2.0;
        }
        gs::ftCo_800D15D0(ft.gp());
        assert_eq!(ft.f.x34_scale.y, 2.0);
        assert_eq!(ft.f.x2220_b5(), 1);
        assert_eq!(ft.calls(), c0 + 1);
        ft.check(&format!("kind {k}: super mushroom grown"));
        // a bunny hood while giant reapplies on top of the size, once
        let mut hood: Box<HSD_GObj> = zbox();
        melee_fighter::tu::ftcommon::ftcommon_8007fa58(ft.gp() as _, &mut *hood as *mut _ as _);
        ft.check(&format!("kind {k}: giant + bunny"));
        melee_fighter::tu::ftcommon::ftcommon_8007f9b4(ft.gp() as _);
        ge::ftCo_800D1B04(ft.gp());
        assert_eq!(ft.f.x34_scale.y, 1.0, "expiry returns to x34_scale.x");
        assert_eq!(ft.f.x2220_b5(), 0);
        ft.check(&format!("kind {k}: super mushroom expired"));
        unsafe {
            ft.f.mv.co.mushroom.x0 = Some(mushroom_x0);
            ft.f.mv.co.walk.middle_anim_frame = 1.0;
            ft.f.mv.co.walk.fast_anim_frame = 0.5;
        }
        ss::ftCo_800D1F6C(ft.gp());
        assert_eq!(ft.f.x34_scale.y, 0.5);
        assert_eq!(ft.f.x2220_b6(), 1);
        ft.check(&format!("kind {k}: poison mushroom shrunk"));
        se::ftCo_800D23F4(ft.gp());
        assert_eq!(ft.f.x34_scale.y, 1.0);
        assert_eq!(ft.f.x2220_b6(), 0);
        ft.check(&format!("kind {k}: poison mushroom expired"));
        assert_eq!(ft.calls(), c0 + 6);
    }
    assert!(unsafe { CB0 } > 0, "the air branch ran mushroom.x0");
}

/// Two fighters stepping their mushroom scale animations in the same frames (fn_800D2A3C each frame, then the end of
/// the start state). The pair lives in each fighter's own mv, as in the C: players 0 and 4 shared one slot of the
/// port's old static (player_idx & 3).
#[test]
fn mushrooms_two_fighters_interleaved() {
    use melee_fighter::tu::{ft_0d27 as z, ftCo_KinokoGiantStart as gs, ftCo_KinokoSmallStart as ss};
    let (_l, _t) = install();
    unsafe { z::ext::HSD_JOBJ_ANIM = Some(|_| {}) };
    let mut a = Ft::new(KIRBY, 0);
    let mut b = Ft::new(PURIN, 4);
    let mut ja: Box<HSD_JObj> = zbox();
    let mut jb: Box<HSD_JObj> = zbox();
    let mut aa: Box<HSD_AObj> = zbox();
    let mut ab: Box<HSD_AObj> = zbox();
    ja.aobj = &mut *aa;
    jb.aobj = &mut *ab;
    a.f.x2184 = &mut *ja;
    b.f.x2184 = &mut *jb;
    reapply(&mut a);
    reapply(&mut b);
    unsafe {
        // as fn_800D299C leaves them: (from, to) = (scale, scale * x67C / x678)
        a.f.mv.co.walk.middle_anim_frame = 1.0;
        a.f.mv.co.walk.fast_anim_frame = 2.0;
        a.f.mv.co.mushroom.x0 = Some(mushroom_x0);
        b.f.mv.co.walk.middle_anim_frame = 1.0;
        b.f.mv.co.walk.fast_anim_frame = 0.5;
        b.f.mv.co.mushroom.x0 = Some(mushroom_x0);
    }
    for (t, ea, eb) in [(0.25f32, 1.25f32, 0.875f32), (0.5, 1.5, 0.75), (1.0, 2.0, 0.5)] {
        ja.scale.x = t;
        jb.scale.x = t;
        z::fn_800d2a3c(a.gp());
        z::fn_800d2a3c(b.gp());
        assert_eq!((a.f.x34_scale.y, b.f.x34_scale.y), (ea, eb), "frame t={t}");
    }
    gs::ftCo_800D15D0(a.gp());
    ss::ftCo_800D1F6C(b.gp());
    assert_eq!((a.f.x34_scale.y, b.f.x34_scale.y), (2.0, 0.5));
    a.check("player 0 grown");
    b.check("player 4 shrunk");
}

/// Kirby holding a copy ability: a reapply (here a metal box and a mushroom) reloads only ftKb_DatAttrs and leaves the
/// copy (fv.kb.hat) alone. Copy gain / loss themselves (ftKb_SpecialN_800F1BAC / 800F5D04 and the 50
/// ftKb_Init_803C9CC8 hat callbacks) reach no reapply in main.dol (notes/reapply.md).
#[test]
fn kirby_copy_kept_across_reapply() {
    let (_l, _t) = install();
    let mut ft = Ft::new(KIRBY, 1);
    reapply(&mut ft);
    for copy in [1u32 /* Fox */, 15 /* Jigglypuff: her multi-jump table is Kirby's own here */, 4 /* none */] {
        unsafe { ft.f.u.kb.hat.kind = copy as _ };
        let mut item: Box<HSD_GObj> = zbox();
        melee_fighter::tu::ftlib::ftlib_applymetalbox(ft.gp() as _, &mut *item as *mut _ as _);
        ft.check(&format!("copy {copy}: metal"));
        unsafe {
            ft.f.mv.co.mushroom.x0 = Some(mushroom_x0);
            ft.f.mv.co.walk.fast_anim_frame = 2.0;
        }
        melee_fighter::tu::ftCo_KinokoGiantStart::ftCo_800D15D0(ft.gp());
        ft.check(&format!("copy {copy}: metal + giant"));
        melee_fighter::tu::ftmetal::ftCo_800C8540(ft.gp() as _);
        melee_fighter::tu::ftCo_KinokoGiantEnd::ftCo_800D1B04(ft.gp());
        ft.check(&format!("copy {copy}: back"));
        assert_eq!(unsafe { ft.f.u.kb.hat.kind } as u32, copy, "the copy survives the reapplies");
    }
}

/// Starman (ftColl_8007B7FC): invincibility only, no reapply (main.dol: its callees reach no ftCo_800D105C).
#[test]
fn starman_does_not_reapply() {
    let (_l, _t) = install();
    let mut ft = Ft::new(PURIN, 2);
    reapply(&mut ft);
    let snap = words(&mut ft.f.co_attrs).to_vec();
    let dat = ft.dat.to_vec();
    let c0 = ft.calls();
    melee_fighter::tu::ftcoll::ftcoll_8007b7fc(&mut *ft.f, 600);
    assert_eq!(ft.f.x2004, 600);
    assert_eq!(ft.calls(), c0);
    assert_eq!(words(&mut ft.f.co_attrs).to_vec(), snap);
    assert_eq!(ft.dat.to_vec(), dat);
}
