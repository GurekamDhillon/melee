//! The in-scene set-flow screens: the select scenes' hook surface (m-ex CSS / SSS research note 2026-12-09, §5 Phase 0
//! and Phase 1).
//!
//! The set-flow screens used to be a 2D overlay drawn after the frame (melee/src/setflow). In-scene, the select scenes
//! themselves draw them: each select scene (the CSS, the SSS) gets ONE extra render object of its own when the set-flow
//! layer asks for it ([`Hooks::on`]), created with the scene's other objects and freed with them (the scene's exit
//! tears its objects down; [`leak_check`] asserts it). That object draws the layer's sprites in the scene's own GX
//! pass, inside the scene camera's links under the cursors ([`scene_link`]), through an ortho projection over the 640x480 EFB
//! exactly as the SIS text canvases do, so the game scales it like the rest of the select: the internal resolution,
//! then the presenter's resample. The sprites' pictures are rastered by the layer at that internal resolution (one
//! texel per target pixel, origins snapped to the pixel grid: crisp at 720p, 1080p and 1440p), or are the disc's own
//! menu pictures, scaled like the select's.
//!
//! View-only, by construction:
//! - the hook never writes `players[].ckind / color / team`, the stage kind, the Slippi or procedure cells, and never
//!   calls `HSD_Randi`; the only game memory it allocates is its one GObj (no CObj, no JObj, no text), from the
//!   scene's own object pool, freed by the scene's exit;
//! - it reads the scene's joints (a door's world matrix, already set up by the scene's own draw this frame) and the
//!   scene camera, and projects with `lbVector_WorldToScreen`;
//! - the cell ([`HOOKS`]) is host state, off the rollback image (`melee_hoststate::SELECT_SCENE`).
//!
//! `MELEE_SELECT_PROBE=1` (Phase 0): the hook logs the scene's camera, every joint of the scene's menu model (world
//! position, its EFB projection, hidden or not) and the stage select's rows, once, a second into the scene.
#![allow(clippy::missing_safety_doc)]

use super::slippi_css::HostCell;
use super::slippi_proc::{TL_BANNED, TL_CHOSEN, TL_OPEN, TL_OUT, TL_STRUCK, TL_WON};
use super::setflow_view::{Card, CardKind, Stamp};
use melee_types::*;

/// Sprites one select scene draws (the layer's whole screen: a strike board's ribbon, six tiles, labels, a prompt).
pub const MAX_SPRITES: usize = 96;

/// Where a sprite's rectangle is measured from.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Anchor {
    /// The 640x480 EFB (band) origin.
    #[default]
    Screen,
    /// A joint of the scene's menu model: its origin projected through the scene camera, this frame (a door's stamp
    /// moves with the door's own animation). Hidden while the joint (or a parent) is hidden.
    Joint(u16),
}

/// One textured quad of the layer's screen.
#[derive(Clone, Copy, Debug)]
pub struct Sprite {
    /// The picture: GX RGBA8 texels in host memory the layer owns (never rewritten in place: new content, new block).
    pub tex: usize,
    pub tw: u16,
    pub th: u16,
    pub anchor: Anchor,
    /// `[x, y, w, h]` in EFB units from the anchor.
    pub rect: [f32; 4],
    /// `[u0, v0, u1, v1]`.
    pub uv: [f32; 4],
    /// The TEV colour the texels are multiplied by (RGBA; 0xFFFFFFFF: as rastered).
    pub rgba: u32,
    /// Snap the origin to the internal pixel grid (a sprite rastered at the internal resolution: one texel a pixel).
    pub snap: bool,
}

impl Sprite {
    pub const NONE: Sprite = Sprite { tex: 0, tw: 0, th: 0, anchor: Anchor::Screen, rect: [0.0; 4], uv: [0.0, 0.0, 1.0, 1.0], rgba: 0xFFFF_FFFF, snap: true };
}

/// The select scene the hook object lives in.
pub const SCENE_NONE: u8 = 0;
pub const SCENE_CSS: u8 = 1;
pub const SCENE_SSS: u8 = 2;

/// The cell between the set-flow layer (writer: its tick, the sprites) and the select scenes (reader: their render
/// object; writer of the scene facts below, which are host-only view data).
#[derive(Clone, Copy)]
pub struct Hooks {
    /// The layer wants the in-scene screens (the switch is on): the select scenes create their render object.
    pub on: bool,
    /// Phase 0's probe (`MELEE_SELECT_PROBE=1`).
    pub probe: bool,
    /// Internal pixels per EFB unit the layer rastered at (the snap grid).
    pub scale: f32,
    /// The sprites, `sprites[..n]`, drawn in order.
    pub n: usize,
    pub sprites: [Sprite; MAX_SPRITES],
    /// The layer's tick that wrote them (logs).
    pub tick: u64,
    /// The sprites cover the whole select (the intro plate): drawn by the cover object, over the cursors too.
    pub cover: bool,
    // ---- written by the scene side (view facts, never game state)
    /// The select scene whose render object is alive.
    pub scene: u8,
    /// Its render object and camera, and its menu model's root (the joints anchors name).
    pub gobj: usize,
    /// The cover object (0: none): the same render, on the last GX link (over the whole scene, cursors included),
    /// for a covering piece only.
    pub gobj_cover: usize,
    pub cam: usize,
    pub root: usize,
    /// Frames the render object has drawn in this scene.
    pub frames: u32,
    /// Render objects created / found freed (the leak check).
    pub made: u32,
    pub freed: u32,
    /// Sprites drawn last frame (tests, logs).
    pub drawn: u32,
}

impl Default for Hooks {
    fn default() -> Self {
        Hooks { on: false, probe: false, scale: 1.0, n: 0, sprites: [Sprite::NONE; MAX_SPRITES], tick: 0, cover: false, scene: SCENE_NONE, gobj: 0, gobj_cover: 0, cam: 0, root: 0, frames: 0, made: 0, freed: 0, drawn: 0 }
    }
}

/// Off the image: the set-flow layer writes the sprites, the select scenes' render object reads them.
pub static HOOKS: HostCell<Hooks> = HostCell::new(&melee_hoststate::SELECT_SCENE, Hooks::default);

/// The layer's frame of sprites (its tick): replaces the last one.
pub fn publish(on: bool, probe: bool, scale: f32, sprites: &[Sprite], tick: u64, cover: bool) {
    HOOKS.with(|h| {
        h.on = on;
        h.cover = cover;
        h.probe = probe;
        h.scale = if scale > 0.0 { scale } else { 1.0 };
        let n = sprites.len().min(MAX_SPRITES);
        h.sprites[..n].copy_from_slice(&sprites[..n]);
        h.n = n;
        h.tick = tick;
    });
}

/// The scene facts (tests, logs).
pub fn hooks_snapshot() -> Hooks {
    HOOKS.with(|h| *h)
}

// ---------------------------------------------------------------------------------------------------------------
// Phase 1: the screens' visual states (pure; the layer maps the set's cells to these, then to sprites)

/// A stage tile on the strike board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconVisual {
    /// Open, not hovered.
    Normal,
    /// Open, the cursor on it (my turn): the gold frame.
    Hover,
    /// Out of the pool: not drawn.
    Hidden,
    /// Struck: grey and dark, the striker's tag on it.
    Struck,
    /// Banned (game 2+): as struck.
    Banned,
    /// The stage this set was won on (DSR): dimmed, still shown.
    Dim,
    /// Asked (the board's "LOCK IN?" for it): the gold frame, lit.
    Picked,
}

/// A tile's look (pure, tested): the procedure's tile look, whether it is the hovered one on my turn, whether it is
/// the one asked.
pub fn icon_visual(look: u8, hover: bool, asked: bool) -> IconVisual {
    match look {
        TL_OUT => IconVisual::Hidden,
        TL_STRUCK => IconVisual::Struck,
        TL_BANNED => IconVisual::Banned,
        TL_WON => IconVisual::Dim,
        TL_CHOSEN => IconVisual::Picked,
        _ if asked => IconVisual::Picked,
        TL_OPEN if hover => IconVisual::Hover,
        _ => IconVisual::Normal,
    }
}

/// A door on the character select (design B, the door stamp; owner Dec 9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorVisual {
    /// No set flow on this door.
    None,
    /// The player is choosing (the door as the game draws it).
    Choosing,
    /// "LOCK IN?" on my door: the door lit gold, the stamp, the name-tag row is "(A) Yes (B) No".
    Asking,
    /// "LOCKED IN" (pending: my declaration is out, the site has not answered: the stamp faded).
    LockedIn { pending: bool },
}

/// A door's look (pure, tested): the select's stamp for this door, and whether my question is up (my door only).
pub fn door_visual(stamp: Stamp, mine: bool, asking: bool) -> DoorVisual {
    match stamp {
        Stamp::Locked { pending } => DoorVisual::LockedIn { pending },
        Stamp::Choosing if mine && asking => DoorVisual::Asking,
        Stamp::Choosing => DoorVisual::Choosing,
        Stamp::None => DoorVisual::None,
    }
}

/// The banner across the screen (the READY TO FIGHT banner's place and look).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerVisual {
    None,
    /// The strike board's turn: "YOUR STRIKE" (mine) with its count and clock.
    Turn { mine: bool },
    /// The set is over: "<NAME> WINS a-b".
    Winner { mine: bool, score: [u8; 2] },
}

/// The small "GAME n" plate with its "a-b" badge (mockup 04).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlateVisual {
    None,
    /// The intro between games: the plate alone, centred over a dark ground (`counting`: "COUNTING GAME n…" under it).
    Intro { game_no: u8, score: [u8; 2], counting: bool },
    /// The plate in a corner of the select (plan §4.3).
    Corner { game_no: u8, score: [u8; 2] },
}

/// The intro card as the plate (pure, tested): the live set flow's intro card kinds the plate carries. The others
/// (waiting, review, launch) stay the overlay's (their words are not the approved plate's).
pub fn plate_visual(card: &Card) -> PlateVisual {
    match *card {
        Card::Intro { kind: CardKind::Score | CardKind::Launch, game_no, score, .. } => PlateVisual::Intro { game_no, score, counting: false },
        Card::Intro { kind: CardKind::Counting, game_no, score, .. } => PlateVisual::Intro { game_no, score, counting: true },
        _ => PlateVisual::None,
    }
}

/// The stage select's page while the strike board is up: the board shows the pool itself (its six tiles), so the
/// pages stay as the scene keeps them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagePin {
    Free,
}

// ---------------------------------------------------------------------------------------------------------------
// The scene side

mod gx {
    pub use melee_runtime::tu::hsd_3A76::ext::*;
}

/// The render object's classifier and process link (the CSS's own menu-texture object's: a draw-only object).
const GOBJ_CLASS: u16 = 0xE;
const GOBJ_PLINK: u8 = 0xF;

/// `MELEE_SELECT_PROBE=1` (read once; the probe needs no layer).
pub fn probe_env() -> bool {
    static P: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *P.get_or_init(|| std::env::var("MELEE_SELECT_PROBE").is_ok_and(|v| v == "1"))
}

unsafe fn hooks_on() -> bool {
    probe_env() || HOOKS.with(|h| h.on || h.probe)
}

/// The character select was built (`mnCharSel_802640A0`'s end): its camera object and its menu model's root.
pub unsafe fn css_enter(cam: *mut HSD_GObj, root: *mut HSD_JObj) {
    enter(SCENE_CSS, cam, root);
}

/// The stage select was built (`mnStageSel_8025B850`'s end): its camera object (its menu model has no door joints:
/// its sprites anchor to the screen).
pub unsafe fn sss_enter(cam: *mut HSD_GObj, root: *mut HSD_JObj) {
    enter(SCENE_SSS, cam, root);
}

unsafe fn enter(scene: u8, cam: *mut HSD_GObj, root: *mut HSD_JObj) {
    // a render object still up from a select that left without its exit (a re-entry from a sub-screen): freed, never
    // a second one beside it
    if HOOKS.with(|h| h.gobj) != 0 {
        if !leak_check() || HOOKS.with(|h| h.gobj) != 0 {
            eprintln!("select scene: the last select's render object was still up at this build: freed");
            exit();
        }
    }
    if !hooks_on() {
        HOOKS.with(|h| {
            h.scene = SCENE_NONE;
            h.gobj = 0;
        });
        return;
    }
    let g = melee_runtime::tu::gobjplink::GObj_Create(GOBJ_CLASS, GOBJ_PLINK, 0);
    if g.is_null() {
        eprintln!("select scene: no object for the set-flow screens (the scene's pool is full): overlay only");
        return;
    }
    // in the scene's own draw order, under its cursors (owner, Dec 9 set 9: "some of the stuff in the CSS renders
    // above the P1 cursor"): on the camera's link, after the scene's models there, before the pucks and the hands
    let (link, prio) = scene_link(scene);
    melee_runtime::tu::gobjgxlink::GObj_SetupGXLink(g, Some(render), link, prio);
    // a covering piece (the intro plate's black ground) goes over everything, the cursors too, as all of it did before
    let gc = melee_runtime::tu::gobjplink::GObj_Create(GOBJ_CLASS, GOBJ_PLINK, 0);
    if !gc.is_null() {
        melee_runtime::tu::gobjgxlink::GObj_SetupGXLinkMax(gc, Some(render), 0xFF);
    }
    HOOKS.with(|h| {
        h.scene = scene;
        h.gobj = g as usize;
        h.gobj_cover = gc as usize;
        h.cam = cam as usize;
        h.root = root as usize;
        h.frames = 0;
        h.made += 1;
    });
    eprintln!("select scene: {} render object up (the set-flow screens draw in the scene)", if scene == SCENE_CSS { "CSS" } else { "SSS" });
}

/// The GX link and priority of the render object in `scene`'s draw order (pure, tested): just under the scene's
/// cursors, over everything else of the scene.
/// - The CSS (`mnCharSel_802640A0`): its camera draws links 0-4 (`gxlink_prios` 0x1F): 1 the background and the menu
///   model (doors, portraits, the rules box; priority 0x80), 2 the pucks (`token`), 3 the hands (`hand`), 4 the
///   "ready to fight" banner. The object goes last on link 1 (0xFF): over the doors and portraits, under the pucks,
///   the hands and the banner.
/// - The SSS (`mnStageSel_8025B850`): its camera draws links 0 and 4 (0x11); every model is on link 4 at 0x80-0x87,
///   the cursor (`x80`, `fn_8025A310`) at 0x86, the online refusal mark at 0x87. The object goes at 0x85: over the
///   icons, the preview and the name plates, under the cursor.
pub fn scene_link(scene: u8) -> (u8, u32) {
    match scene {
        SCENE_SSS => (SSS_LINK, SSS_PRIO),
        _ => (CSS_LINK, CSS_PRIO),
    }
}
pub const CSS_LINK: u8 = 1;
pub const CSS_PRIO: u32 = 0xFF;
/// The CSS's puck (`token`) and hand links, for the test.
pub const CSS_PUCK_LINK: u8 = 2;
pub const CSS_HAND_LINK: u8 = 3;
pub const SSS_LINK: u8 = 4;
pub const SSS_PRIO: u32 = 0x85;
pub const SSS_CURSOR_PRIO: u32 = 0x86;

/// The select scene is leaving (its `OnExit`, or a sub-screen / quit that frees its camera and model first): the
/// render object is freed here, before what it reads goes; the cell forgets the scene. Idempotent.
pub unsafe fn exit() {
    let (g, gc) = HOOKS.with(|h| {
        let g = (h.gobj, h.gobj_cover);
        h.scene = SCENE_NONE;
        h.cam = 0;
        h.root = 0;
        h.gobj_cover = 0;
        g
    });
    // the cover object goes with it (never counted: the leak check follows the scene's own object)
    if gc != 0 {
        let mut alive = false;
        all_gobjs(|x| {
            if x as usize == gc && is_ours(x) {
                alive = true;
            }
        });
        if alive {
            melee_runtime::tu::gobjplink::HSD_GObjFree(gc as *mut HSD_GObj);
        }
    }
    if g == 0 {
        return;
    }
    let mut alive = false;
    all_gobjs(|x| {
        if x as usize == g && is_ours(x) {
            alive = true;
        }
    });
    if alive {
        melee_runtime::tu::gobjplink::HSD_GObjFree(g as *mut HSD_GObj);
    }
    HOOKS.with(|h| {
        h.gobj = 0;
        h.freed += 1;
    });
}

/// `x` is a render object of ours (its render callback is [`render`]).
unsafe fn is_ours(x: *mut HSD_GObj) -> bool {
    (*x).render_cb.map(|f| f as *const () as usize) == Some(render as *const () as usize)
}

/// Every GObj alive (the process links' lists), for the leak check.
unsafe fn all_gobjs(mut f: impl FnMut(*mut HSD_GObj)) {
    use melee_runtime::tu::gobj_native::{HSD_GObjLibInitData, HSD_GObjPLinkHead};
    if HSD_GObjPLinkHead.is_null() {
        return;
    }
    for l in 0..=HSD_GObjLibInitData.p_link_max as usize {
        let mut g = *HSD_GObjPLinkHead.add(l);
        while !g.is_null() {
            f(g);
            g = (*g).next;
        }
    }
}

/// The render object of the last select scene is gone (the scene's exit freed it): checked at the next select scene's
/// build and at the match start (`leak_check` from the host). A leaked object would change the next scene's heap and
/// could move the match start's allocations: it is an error (debug builds stop).
pub unsafe fn leak_check() -> bool {
    let (g, scene) = HOOKS.with(|h| (h.gobj, h.scene));
    if g == 0 {
        return true;
    }
    let mut alive = false;
    all_gobjs(|x| {
        if x as usize == g && is_ours(x) {
            alive = true;
        }
    });
    if alive && scene != SCENE_NONE {
        // the scene is still up (a check from inside it): nothing to say
        return true;
    }
    HOOKS.with(|h| {
        h.gobj = 0;
        if !alive {
            h.freed += 1;
        }
    });
    if alive {
        eprintln!("select scene: LEAK: the set-flow screens' render object outlived its select scene");
        debug_assert!(false, "select scene: the render object outlived its scene");
        return false;
    }
    true
}

/// Render objects made and found freed (tests, the leak line).
pub fn leak_counts() -> (u32, u32) {
    HOOKS.with(|h| (h.made, h.freed))
}

/// A joint of `root` by its index (the menu model's numbering, `lb_80011E24`).
unsafe fn joint(root: *mut HSD_JObj, id: u16) -> *mut HSD_JObj {
    let mut j: *mut HSD_JObj = core::ptr::null_mut();
    melee_runtime::tu::lbspdisplay::lb_80011E24(root, &mut j, &[id as i32, -1]);
    j
}

/// Hidden itself or under a hidden parent.
unsafe fn hidden(mut j: *mut HSD_JObj) -> bool {
    while !j.is_null() {
        if (*j).flags & JOBJ_HIDDEN as u32 != 0 {
            return true;
        }
        j = (*j).parent;
    }
    false
}

/// A joint's origin in EFB units through the scene camera (its world matrix as the scene's draw left it this frame).
unsafe fn project(cam: *mut HSD_CObj, j: *mut HSD_JObj) -> Option<[f32; 2]> {
    if cam.is_null() || j.is_null() {
        return None;
    }
    let m = (*j).mtx;
    let p = Vec { x: m[0][3], y: m[1][3], z: m[2][3] };
    if !(p.x.abs() < 50000.0 && p.y.abs() < 50000.0 && p.z.abs() < 50000.0) {
        return None;
    }
    let mut out = Vec { x: 0.0, y: 0.0, z: 0.0 };
    let r = melee_runtime::tu::lbvector::lbVector_WorldToScreen(cam, &p, &mut out, 0);
    if r.is_null() {
        return None;
    }
    Some([out.x, out.y])
}

/// `View_AspectBits`'s aspect (4:3 unless a widened view is on).
fn view_aspect() -> f32 {
    let a = f32::from_bits(melee_runtime::tu::sislib::ext::View_AspectBits() as u32);
    if a.is_finite() && a > 0.5 && a < 4.0 { a } else { 4.0 / 3.0 }
}

/// Which of the two render objects draws this frame (pure, tested): the cover object a covering piece, the scene's
/// own object the rest (all of it when there is no cover object). The probe runs on the scene's own object only.
pub fn draws_here(own: usize, cover_obj: usize, cover: bool, this: usize) -> bool {
    if this == 0 {
        return false;
    }
    if this == own {
        return !cover || cover_obj == 0;
    }
    this == cover_obj && cover
}

/// The render object's draw: the layer's sprites through an ortho projection over the EFB (the SIS text canvas's
/// set-up), on the scene camera's link under its cursors ([`scene_link`]): the camera's viewport, scissor and projection are put back after it. Reads the cell; writes GX state only (restored for the next frame by
/// `HSD_StateInvalidate`).
unsafe extern "C" fn render(gobj: *mut HSD_GObj, _pass: isize) {
    let h = HOOKS.with(|h| {
        h.frames = h.frames.wrapping_add(1);
        *h
    });
    if h.scene == SCENE_NONE || !draws_here(h.gobj, h.gobj_cover, h.cover, gobj as usize) {
        return;
    }
    let cam = h.cam as *mut HSD_GObj;
    let cobj = if cam.is_null() { core::ptr::null_mut() } else { (*cam).hsd_obj as *mut HSD_CObj };
    let root = h.root as *mut HSD_JObj;
    if (h.probe || probe_env()) && h.frames == 60 && gobj as usize == h.gobj {
        probe(h.scene, cobj, root);
    }
    if !h.on || h.n == 0 {
        HOOKS.with(|x| x.drawn = 0);
        return;
    }
    // the projection: the EFB, widened as the SIS canvases widen it (`sislib_WideCamera`)
    let aspect = view_aspect();
    let (l, r) = if (aspect - 4.0 / 3.0).abs() > 0.01 {
        let w = 480.0 * aspect;
        let l = (640.0 - w) * 0.5;
        (l, l + w)
    } else {
        (0.0, 640.0)
    };
    let mut proj: Mtx44 = [[0.0; 4]; 4];
    gx::GXSetZMode(0, GX_ALWAYS as u32, 0);
    gx::GXSetViewport(0.0, 0.0, 640.0, 480.0, 0.0, 1.0);
    gx::GXSetScissor(0, 0, 640, 480);
    gx::MTXOrtho(proj.as_mut_ptr(), 0.0, -480.0, l, r, 0.0, 2.0);
    gx::GXSetProjection(proj.as_mut_ptr(), 1);
    let mut m: Mtx = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, -1.0]];
    gx::GXSetCurrentMtx(0);
    gx::GXLoadPosMtxImm(m.as_mut_ptr(), 0);
    gx::GXSetTexCoordGen2(GX_TEXCOORD0 as u32, GX_TG_MTX2x4 as u32, GX_TG_TEX0 as u32, GX_IDENTITY as u32, 0, GX_PTIDENTITY as u32);
    gx::GXSetNumChans(0);
    gx::GXClearVtxDesc();
    gx::GXSetCullMode(GX_CULL_NONE as u32);
    gx::GXSetNumTexGens(1);
    gx::GXSetNumTevStages(1);
    melee_runtime::tu::lbrefract::ext::GXSetNumIndStages(0);
    melee_runtime::tu::sobjlib::ext::GXSetTevSwapMode(GX_TEVSTAGE0 as u32, GX_TEV_SWAP0 as u32, GX_TEV_SWAP0 as u32);
    melee_runtime::tu::fog::ext::GXSetFog(GX_FOG_NONE as u32, 0.0, 0.0, 0.0, 0.0, _GXColor { r: 0, g: 0, b: 0, a: 0 });
    gx::GXSetVtxAttrFmt(GX_VTXFMT0 as u32, GX_VA_POS as u32, GX_POS_XYZ as u32, GX_F32 as u32, 0);
    gx::GXSetVtxDesc(GX_VA_POS as u32, GX_DIRECT as u32);
    gx::GXSetVtxAttrFmt(GX_VTXFMT0 as u32, GX_VA_TEX0 as u32, GX_TEX_ST as u32, GX_F32 as u32, 0);
    gx::GXSetVtxDesc(GX_VA_TEX0 as u32, GX_DIRECT as u32);
    gx::GXSetTevOrder(GX_TEVSTAGE0 as u32, GX_TEXCOORD0 as u32, GX_TEXMAP0 as u32, GX_COLOR_NULL as u32);
    gx::GXSetBlendMode(GX_BM_BLEND as u32, GX_BL_SRCALPHA as u32, GX_BL_INVSRCALPHA as u32, GX_LO_CLEAR as u32);
    gx::GXSetAlphaCompare(GX_ALWAYS as u32, 0, GX_AOP_AND as u32, GX_ALWAYS as u32, 0);
    gx::GXSetColorUpdate(1);
    gx::GXSetAlphaUpdate(0);
    // texel x the sprite's colour
    gx::GXSetTevColorIn(GX_TEVSTAGE0 as u32, GX_CC_ZERO as u32, GX_CC_TEXC as u32, GX_CC_C0 as u32, GX_CC_ZERO as u32);
    gx::GXSetTevColorOp(GX_TEVSTAGE0 as u32, GX_TEV_ADD as u32, GX_TB_ZERO as u32, GX_CS_SCALE_1 as u32, 1, GX_TEVPREV as u32);
    gx::GXSetTevAlphaIn(GX_TEVSTAGE0 as u32, GX_CA_ZERO as u32, GX_CA_TEXA as u32, GX_CA_A0 as u32, GX_CA_ZERO as u32);
    gx::GXSetTevAlphaOp(GX_TEVSTAGE0 as u32, GX_TEV_ADD as u32, GX_TB_ZERO as u32, GX_CS_SCALE_1 as u32, 1, GX_TEVPREV as u32);
    let s = h.scale.max(1.0); // semantics: allow(host draw: pixel snap of the set-flow sprites, no game state)
    // the target's pixel grid starts at the projection's left / top edge
    let snapx = |v: f32| ((v - l) * s).round() / s + l; // semantics: allow(host draw: pixel snap)
    let snapy = |v: f32| (v * s).round() / s; // semantics: allow(host draw: pixel snap)
    let mut drawn = 0u32;
    // the anchors resolved once per frame
    let mut anchors: [(u16, Option<[f32; 2]>); 8] = [(u16::MAX, None); 8];
    let mut tex: GXTexObj = core::mem::zeroed();
    for sp in &h.sprites[..h.n] {
        if sp.tex == 0 || sp.tw == 0 || sp.th == 0 {
            continue;
        }
        let (ox, oy) = match sp.anchor {
            Anchor::Screen => (0.0, 0.0),
            Anchor::Joint(id) => {
                let slot = anchors.iter().position(|a| a.0 == id).or_else(|| anchors.iter().position(|a| a.0 == u16::MAX));
                let at = match slot {
                    Some(k) if anchors[k].0 == id => anchors[k].1,
                    Some(k) => {
                        let j = joint(root, id);
                        let p = if j.is_null() || hidden(j) { None } else { project(cobj, j) };
                        anchors[k] = (id, p);
                        p
                    }
                    None => None,
                };
                match at {
                    Some([x, y]) => (x, y),
                    None => continue,
                }
            }
        };
        let [x, y, w, hh] = sp.rect;
        let (mut x0, mut y0) = (ox + x, oy + y);
        if sp.snap {
            x0 = snapx(x0);
            y0 = snapy(y0);
        }
        let (x1, y1) = (x0 + w, y0 + hh);
        gx::GXInitTexObj(&mut tex, sp.tex as *mut u8, sp.tw, sp.th, GX_TF_RGBA8 as u32, GX_CLAMP as u32, GX_CLAMP as u32, 0);
        gx::GXLoadTexObj(&mut tex, GX_TEXMAP0 as u32);
        let c = sp.rgba;
        gx::GXSetTevColor(GX_TEVREG0 as u32, GXColor { r: (c >> 24) as u8, g: (c >> 16) as u8, b: (c >> 8) as u8, a: c as u8 });
        let [u0, v0, u1, v1] = sp.uv;
        gx::GXBegin(GX_QUADS as u32, GX_VTXFMT0 as u32, 4);
        gx::GXPosition3f32(x0, -y0, 0.0);
        gx::GXTexCoord2f32(u0, v0);
        gx::GXPosition3f32(x1, -y0, 0.0);
        gx::GXTexCoord2f32(u1, v0);
        gx::GXPosition3f32(x1, -y1, 0.0);
        gx::GXTexCoord2f32(u1, v1);
        gx::GXPosition3f32(x0, -y1, 0.0);
        gx::GXTexCoord2f32(u0, v1);
        gx::GXEnd();
        drawn += 1;
    }
    // inside the camera's links: its viewport, scissor and projection back for the pucks and hands drawn after this
    if !cobj.is_null() {
        melee_runtime::tu::cobj::HSD_CObjReapplyGX(cobj);
    }
    gx::HSD_StateInvalidate(-1);
    HOOKS.with(|x| x.drawn = drawn);
}

/// Phase 0: the scene's facts, once (`MELEE_SELECT_PROBE=1`).
unsafe fn probe(scene: u8, cobj: *mut HSD_CObj, root: *mut HSD_JObj) {
    let name = if scene == SCENE_CSS { "css" } else { "sss" };
    if !cobj.is_null() {
        let c = &*cobj;
        let kind = c.projection_type;
        let pp = if kind == 3 {
            format!("ortho t {} b {} l {} r {}", c.projection_param.ortho.top, c.projection_param.ortho.bottom, c.projection_param.ortho.left, c.projection_param.ortho.right)
        } else {
            format!("perspective fov {} aspect {}", c.projection_param.perspective.fov, c.projection_param.perspective.aspect)
        };
        eprintln!("select probe: {name}: camera kind {kind} {pp} near {} far {} viewport x {}..{} y {}..{} view aspect {}", c.near, c.far, c.viewport.xmin, c.viewport.xmax, c.viewport.ymin, c.viewport.ymax, view_aspect());
    }
    if !root.is_null() {
        for id in 0..0x100u16 {
            let j = joint(root, id);
            if j.is_null() {
                continue;
            }
            let m = (*j).mtx;
            let p = project(cobj, j);
            let e = p.map_or("-".to_string(), |[x, y]| format!("{x:.1},{y:.1}"));
            eprintln!("select probe: {name}: joint {id} (0x{id:X}) world {:.2},{:.2},{:.2} efb {e}{}{}", m[0][3], m[1][3], m[2][3], if hidden(j) { " hidden" } else { "" }, if (*j).child.is_null() { "" } else { " parent" });
        }
    }
    if scene == SCENE_SSS {
        super::mnstagesel::probe_rows(cobj, &mut |i, stkind, ty, p| {
            let e = p.map_or("-".to_string(), |[x, y]: [f32; 2]| format!("{x:.1},{y:.1}"));
            eprintln!("select probe: sss: row {i} stage {stkind} (0x{stkind:X}) type {ty} icon efb {e}");
        });
    }
    eprintln!("select probe: {name}: done");
}

/// [`project`] for the stage select's rows.
pub unsafe fn project_joint(cam: *mut HSD_CObj, j: *mut HSD_JObj) -> Option<[f32; 2]> {
    project(cam, j)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_visuals() {
        assert_eq!(icon_visual(TL_OPEN, false, false), IconVisual::Normal);
        assert_eq!(icon_visual(TL_OPEN, true, false), IconVisual::Hover);
        assert_eq!(icon_visual(TL_OPEN, true, true), IconVisual::Picked);
        assert_eq!(icon_visual(TL_OUT, true, true), IconVisual::Hidden, "out of the pool: never drawn, even hovered");
        assert_eq!(icon_visual(TL_STRUCK, true, false), IconVisual::Struck);
        assert_eq!(icon_visual(TL_BANNED, false, false), IconVisual::Banned);
        assert_eq!(icon_visual(TL_WON, false, false), IconVisual::Dim);
        assert_eq!(icon_visual(TL_CHOSEN, false, false), IconVisual::Picked);
    }

    #[test]
    fn door_visuals() {
        assert_eq!(door_visual(Stamp::Choosing, true, true), DoorVisual::Asking);
        assert_eq!(door_visual(Stamp::Choosing, false, true), DoorVisual::Choosing, "the question is on my door only");
        assert_eq!(door_visual(Stamp::Locked { pending: true }, true, true), DoorVisual::LockedIn { pending: true }, "locked wins over the question");
        assert_eq!(door_visual(Stamp::None, true, false), DoorVisual::None);
    }

    #[test]
    fn plate_visuals() {
        let intro = |kind| Card::Intro { kind, game_no: 2, score: [1, 0], games: [None; 5] };
        assert_eq!(plate_visual(&intro(CardKind::Score)), PlateVisual::Intro { game_no: 2, score: [1, 0], counting: false });
        assert_eq!(plate_visual(&intro(CardKind::Launch)), PlateVisual::Intro { game_no: 2, score: [1, 0], counting: false });
        assert_eq!(plate_visual(&intro(CardKind::Counting)), PlateVisual::Intro { game_no: 2, score: [1, 0], counting: true });
        assert_eq!(plate_visual(&intro(CardKind::Waiting)), PlateVisual::None, "the waiting card's words are not the plate's");
        assert_eq!(plate_visual(&Card::Over { won: Some(true), score: [2, 1], games: [None; 5] }), PlateVisual::None);
        assert_eq!(plate_visual(&Card::None), PlateVisual::None);
    }

    /// The GX link of the first `GObj_SetupGXLink` after `anchor` in `src`, and its priority.
    fn link_after(src: &str, anchor: &str) -> (u8, u32) {
        let at = src.find(anchor).unwrap_or_else(|| panic!("{anchor} not in the scene's source"));
        let rest = &src[at..];
        let call = &rest[rest.find("GObj_SetupGXLink(").expect("a GX link set-up after it")..];
        let args: std::vec::Vec<&str> = call[..call.find(");").unwrap()].split(',').map(str::trim).filter(|a| !a.is_empty()).collect();
        let n = args.len();
        let num = |s: &str| if let Some(h) = s.strip_prefix("0x") { u32::from_str_radix(h, 16).unwrap() } else { s.parse().unwrap() };
        (num(args[n - 2]) as u8, num(args[n - 1]))
    }

    /// Bug 2 (Dec 9 set 9): the set-flow screens drew after every camera, over the P1 hand and the pucks. They now draw
    /// on the scene camera's link under its cursors: the CSS's hands (link 3) and pucks (link 2) and the SSS's cursor
    /// (link 4, 0x86) come after them, the doors and portraits (link 1, 0x80) before. Read from the scenes' own set-up.
    /// The plate (a cover) draws on the cover object, over the cursors; every other piece on the scene's own
    /// object, under them; with no cover object the scene's draws everything.
    #[test]
    fn the_cover_draws_over_the_cursors() {
        let (own, cov) = (0x100, 0x200);
        assert!(draws_here(own, cov, false, own) && !draws_here(own, cov, false, cov), "a door piece: the scene's object");
        assert!(!draws_here(own, cov, true, own) && draws_here(own, cov, true, cov), "the plate: the cover object");
        assert!(draws_here(own, 0, true, own), "no cover object: the scene's draws the plate too");
        assert!(!draws_here(own, cov, true, 0x300) && !draws_here(own, cov, false, 0), "nobody else's");
    }

    #[test]
    fn the_screens_draw_under_the_cursors() {
        let css = include_str!("mncharsel.rs");
        let sss = include_str!("mnstagesel.rs");
        assert_eq!(link_after(css, "(*css_models).hand.joint"), (CSS_HAND_LINK, 0x80), "the CSS hand's link");
        assert_eq!(link_after(css, "(*css_models).token.joint"), (CSS_PUCK_LINK, 0x80), "the CSS puck's link");
        let doors = link_after(css, "(*css_models).regend_menu.joint");
        assert_eq!(doors.0, CSS_LINK, "the one-door menu model (the online select's doors) is on our link");
        assert!(doors.1 < CSS_PRIO, "the doors draw first on it");
        assert!(scene_link(SCENE_CSS).0 < CSS_PUCK_LINK && CSS_PUCK_LINK < CSS_HAND_LINK, "under the pucks and the hands");
        assert!(css.contains("(*gobj).gxlink_prios = 0x1F;"), "the CSS camera draws links 0-4");
        let cursor = link_after(sss, "(*mnStageSel_804D6C98).x80.joint");
        assert_eq!(cursor, (SSS_LINK, SSS_CURSOR_PRIO), "the SSS cursor");
        assert!(sss.contains("Some(fn_8025A310)"), "x80 is the cursor (its proc)");
        assert_eq!(scene_link(SCENE_SSS), (SSS_LINK, SSS_PRIO));
        assert!(SSS_PRIO < SSS_CURSOR_PRIO, "under the SSS cursor");
        assert!(sss.contains("(*gobj).gxlink_prios = 0x11;"), "the SSS camera draws links 0 and 4");
    }

    /// The cell keeps the layer's last frame; more sprites than fit are cut, never written past the array.
    #[test]
    fn publish_cuts_at_the_cap() {
        let s = Sprite { tex: 1, tw: 4, th: 4, ..Sprite::NONE };
        let many = vec![s; MAX_SPRITES + 10];
        publish(true, false, 3.0, &many, 7, false);
        let h = hooks_snapshot();
        assert_eq!(h.n, MAX_SPRITES);
        assert_eq!(h.tick, 7);
        assert_eq!(h.scale, 3.0);
        publish(false, false, 0.0, &[], 8, false);
        let h = hooks_snapshot();
        assert_eq!((h.n, h.on, h.scale), (0, false, 1.0));
    }
}
