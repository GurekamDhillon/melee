//! The windowed view policy: widescreen (Hor+) drawn by the game itself.
//!
//! When widescreen is on and the current scene is one of the wide scenes (`gw_view_scene_wide`: VS, sudden death,
//! training, the camera VS scene and the kit frontend), the content aspect is the window's, clamped to 4:3..32:9;
//! everything else stays 4:3. Every perspective camera's authored aspect is scaled by
//! `gw_view_projection_scale(aspect, wide) = aspect * 60/73` (`HSD_CObjUpdateView` reads it through
//! `View_ProjectionScaleBits`), orthographic cameras keep their 0..640 logical range and the renderer maps it across the
//! wider target (Aurora's AURORA_VIEWPORT_ASPECT), and the text canvases that ask for it (`HSD_SisLib_SetWideCanvas`)
//! widen with `View_AspectBits`.
//!
//! The hooks answer that **only inside the draw pass** (`HSD_GObj_80390FC0`, melee_runtime gobj.rs `DRAWING`): the
//! culling, the scissors, the EFB copies, the screen-filling quads and the projection all see one shape, the one shown,
//! and the renderer corrects nothing afterwards. The simulation reads the hooks too (Camera_LogicToScreen's offscreen
//! flags, Pokemon Stadium's display procs) and always gets the console's 4:3, whatever the window.
//!
//! The exception is a recording or a netplay host that names a wide *sim view* ([`set_sim_view`]: .mrpl `sim_view`, .slp
//! metadata `simView`, the agreed scene's `np_rules` `v`; older clients' camera widescreen mode): the logic then has to
//! see that aspect to play back the same, drawing included.
//! Runs with no sim view (golden / gate / slpcheck of console replays) install the C recordings' fixed values instead
//! of these hooks (engine.rs `boot_host`).
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::Relaxed};

pub const MIN_ASPECT: f32 = 4.0 / 3.0;
pub const MAX_ASPECT: f32 = 32.0 / 9.0;

static WIDE: AtomicBool = AtomicBool::new(false);
/// The window's client aspect as f32 bits (0: no window yet).
static WINDOW: AtomicU32 = AtomicU32::new(0);
static SCENE: AtomicI32 = AtomicI32::new(-1);
/// The session's sim view: [`SIM_UNSET`], 0 (4:3) or the wide content aspect as f32 bits.
static SIM: AtomicU32 = AtomicU32::new(SIM_UNSET);
pub const SIM_UNSET: u32 = u32::MAX;

/// Set the session's sim view (0 = 4:3, else the wide content aspect's f32 bits, clamped to 4:3..32:9).
pub fn set_sim_view(bits: u32) {
    let b = if bits == 0 || bits == SIM_UNSET {
        bits
    } else {
        let a = f32::from_bits(bits);
        if !a.is_finite() || a <= MIN_ASPECT { 0 } else { a.min(MAX_ASPECT).to_bits() }
    };
    SIM.store(b, Relaxed);
}

/// The session's sim view, None before one was set (golden / gate / console-replay runs).
pub fn sim_view() -> Option<u32> {
    let b = SIM.load(Relaxed);
    (b != SIM_UNSET).then_some(b)
}

/// The sim view as the hooks use it: 0 (4:3) when none was set.
fn sim_bits() -> u32 {
    sim_view().unwrap_or(0)
}

/// The text form (replay headers, .slp metadata): `4:3` or `wide:<f32 bits hex>`.
pub fn encode_sim_view(bits: u32) -> String {
    if bits == 0 { "4:3".into() } else { format!("wide:{bits:08x}") }
}

pub fn parse_sim_view(s: &str) -> Option<u32> {
    match s.trim() {
        "4:3" => Some(0),
        t => {
            let b = u32::from_str_radix(t.strip_prefix("wide:")?, 16).ok()?;
            let a = f32::from_bits(b);
            (a.is_finite() && a > MIN_ASPECT && a <= MAX_ASPECT).then_some(b)
        }
    }
}

/// `gw_view_scene_wide`: GameSceneKind values whose content may be wide (matches and the kit frontend). The native
/// menus (title, main menu, CSS, SSS, results) keep their authored 4:3 and are pillarboxed.
pub fn scene_wide(scene: i32) -> bool {
    matches!(scene, 2 | 3 | 4 | 44 | 46)
}

/// `gw_view_projection_scale`.
pub fn projection_scale(aspect: f32, wide: bool) -> f32 {
    if wide {
        aspect * (60.0 / 73.0)
    } else {
        1.0
    }
}

/// `gw_view_aspect`: the content aspect of a `w` x `h` window.
pub fn content_aspect(w: f32, h: f32, wide: bool) -> f32 {
    let a = if wide && w > 0.0 && h > 0.0 { w / h } else { MIN_ASPECT };
    a.clamp(MIN_ASPECT, MAX_ASPECT)
}

/// `gw_view_default_wide`: the automatic default (a window wider than 4:3); `None` without a size.
pub fn default_wide(w: u32, h: u32) -> Option<bool> {
    (w > 0 && h > 0).then(|| w as u64 * 3 > h as u64 * 4)
}

/// Widescreen on or off (the `--widescreen` option / `MELEE_WIDESCREEN` / settings.cfg `widescreen`).
pub fn set_widescreen(on: bool) {
    WIDE.store(on, Relaxed);
}

pub fn widescreen() -> bool {
    WIDE.load(Relaxed)
}

/// The window's client area (any unit: only the ratio is used).
pub fn set_window(w: u32, h: u32) {
    if w > 0 && h > 0 {
        WINDOW.store((w as f32 / h as f32).to_bits(), Relaxed);
    }
}

/// `View_SceneBegin` (gm_801A4B88): the GameSceneKind of the scene being entered.
pub fn scene_begin(scene: i32) {
    SCENE.store(scene, Relaxed);
}

/// The current GameSceneKind: the scene loop's own `gm_804D6720` (what gm_801A4B88 passes to View_SceneBegin; the
/// port's View_SceneBegin seam is not routed outside the state oracle), else the last [`scene_begin`].
pub fn scene() -> i32 {
    let info = unsafe { melee_modes::tu::gmscene::gm_804D6720 };
    if !info.is_null() {
        return unsafe { (*info).scene_kind } as i32;
    }
    SCENE.load(Relaxed)
}

/// Widescreen applies to the current scene.
pub fn wide_now() -> bool {
    widescreen() && scene_wide(scene())
}

/// The content aspect for the current scene and window (4:3 unless [`wide_now`]).
pub fn aspect() -> f32 {
    let s = sim_bits();
    if s != 0 {
        // the session's cameras are wide: the content is exactly that aspect (fitted into whatever window)
        return if scene_wide(scene()) { f32::from_bits(s) } else { MIN_ASPECT };
    }
    let win = f32::from_bits(WINDOW.load(Relaxed));
    let wide = wide_now();
    if wide && win > 0.0 {
        content_aspect(win, 1.0, true)
    } else {
        MIN_ASPECT
    }
}

/// The content aspect a widened scene (a match) will have in this window: the presenter makes its EFB targets ahead.
pub fn wide_aspect() -> f32 {
    let s = sim_bits();
    if s != 0 {
        return f32::from_bits(s);
    }
    let win = f32::from_bits(WINDOW.load(Relaxed));
    if widescreen() && win > 0.0 {
        content_aspect(win, 1.0, true)
    } else {
        MIN_ASPECT
    }
}

/// What the view hooks answer now: the sim view's aspect if the session has a wide one, else the picture's own in the
/// draw pass and 4:3 outside it.
fn hook_aspect() -> f32 {
    // SAFETY: the engine thread's flag, read by hooks the engine thread calls
    if sim_bits() != 0 || unsafe { melee_runtime::tu::gobj::DRAWING } { aspect() } else { MIN_ASPECT }
}

/// How much wider than its authored aspect a match camera draws (1 in a 4:3 picture).
pub fn draw_scale() -> f32 {
    let a = aspect();
    projection_scale(a, a > MIN_ASPECT)
}

/// `gw_View_ProjectionScaleBits`.
pub fn projection_scale_bits() -> i32 {
    let a = hook_aspect();
    projection_scale(a, a > MIN_ASPECT).to_bits() as i32
}

/// `gw_View_AspectBits`.
pub fn aspect_bits() -> i32 {
    hook_aspect().to_bits() as i32
}

/// Route the game's view hooks here (windowed play only; see the module doc).
pub fn install() {
    unsafe {
        melee_runtime::tu::cobj::ext::hook::View_ProjectionScaleBits = Some(projection_scale_bits);
        melee_runtime::tu::sislib::ext::hook::View_AspectBits = Some(aspect_bits);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_view_math() {
        // pc/tests/view_aspect_cases.h: the 16:9 scale is 320/219
        assert!((projection_scale(16.0 / 9.0, true) - 320.0 / 219.0).abs() < 1e-6);
        assert_eq!(projection_scale(16.0 / 9.0, false), 1.0);
        assert_eq!(content_aspect(1280.0, 960.0, true), MIN_ASPECT);
        assert_eq!(content_aspect(1920.0, 1080.0, false), MIN_ASPECT);
        assert!((content_aspect(1920.0, 1080.0, true) - 16.0 / 9.0).abs() < 1e-6);
        assert_eq!(content_aspect(10000.0, 1000.0, true), MAX_ASPECT);
        assert_eq!(content_aspect(600.0, 800.0, true), MIN_ASPECT);
        assert_eq!(default_wide(800, 600), Some(false));
        assert_eq!(default_wide(1280, 720), Some(true));
        assert_eq!(default_wide(0, 0), None);
        assert!(scene_wide(2) && scene_wide(4) && !scene_wide(8) && !scene_wide(5) && !scene_wide(1));
    }

    #[test]
    fn only_the_draw_pass_is_wide() {
        let wide = (16.0f32 / 9.0).to_bits();
        let scale = || f32::from_bits(projection_scale_bits() as u32);
        let drawing = |on| unsafe { melee_runtime::tu::gobj::DRAWING = on };
        set_widescreen(true);
        set_window(1920, 1080);
        set_sim_view(0);
        scene_begin(2);
        // the logic sees the console's view, the draw pass the picture's
        assert_eq!((scale(), aspect_bits()), (1.0, MIN_ASPECT.to_bits() as i32));
        drawing(true);
        assert!((scale() - 320.0 / 219.0).abs() < 1e-6 && aspect_bits() == wide as i32);
        assert_eq!(draw_scale(), scale());
        scene_begin(8); // the CSS stays 4:3
        assert_eq!((scale(), aspect()), (1.0, MIN_ASPECT));
        scene_begin(2);
        set_widescreen(false);
        assert_eq!(scale(), 1.0);
        drawing(false);
        // a replay's own widescreen code widens the logic's camera, and never what is drawn
        install();
        let mut cobj: melee_types::HSD_CObj = unsafe { std::mem::zeroed() };
        (cobj.view_auto, cobj.view_authored_aspect, cobj.projection_type) = (1, 1.2173333, 1);
        let mut aspect = || unsafe { melee_runtime::tu::cobj_world::HSD_CObjGetAspect(&mut cobj) };
        melee_core::codes::set_replay_widescreen(Some((100, 540, 320.0, 219.0)));
        assert_eq!(aspect(), (1.2173333f32 * 320.0) / 219.0);
        drawing(true);
        assert_eq!(aspect(), 1.2173333);
        set_widescreen(true);
        assert!((aspect() - 16.0 / 9.0).abs() < 2e-3);
        set_widescreen(false);
        drawing(false);
        melee_core::codes::set_replay_widescreen(None);
        // a session whose logic is wide (an older client's camera mode) draws that aspect in any window
        set_sim_view(wide);
        set_window(800, 600);
        assert!((scale() - 320.0 / 219.0).abs() < 1e-6 && aspect_bits() == wide as i32);
        assert_eq!(parse_sim_view(&encode_sim_view(wide)), Some(wide));
        assert_eq!(parse_sim_view("4:3"), Some(0));
        assert_eq!(parse_sim_view("wide:3f800000"), None);
        set_widescreen(false);
        set_sim_view(SIM_UNSET);
        scene_begin(-1);
    }
}
