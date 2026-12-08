//! The set-flow screens' native layer (set-flow screens plan, Task 7): harness-owned (a field of `RetailPlay`, never a
//! static, never in the arena), drawn through the gd-ui host renderer like the settings overlay: with UI mods into
//! their batch (`PresHost::present_with`, before the settings overlay), else into the [`Shared`] batch built once at
//! boot, which the settings overlay draws into too. One frame, one draw call either way.
//!
//! Once per logic tick ([`SetFlowLayer::tick`]) it reads the select's host cells (`ONLINE`, `LADDER`, `PROC`), keeps
//! its flow (`flow_of` with the last one), settles the optimistic move (`opt_tick` on `OPT`) and the set log
//! (`log_observe`). Outside the online select's CSS / SSS it does nothing and draws nothing. It never writes the game:
//! the select's own code reads the cells; this only draws over it.
//!
//! This is the skeleton (Task 7): it draws the 4:3 band's outline and the score strip's placeholder. The screens are
//! Tasks 9-14. `MELEE_SETFLOW_DEMO=01..08` (not in real-net builds) writes the mockups' states to the cells every tick
//! and draws over whatever scene shows; `MELEE_SETFLOW_SHOT=<png>` rasters the UI frame once the demo settled
//! (`MELEE_SETFLOW_SHOT_SIZE=1280x720|1920x1080`, `MELEE_SETFLOW_SHOT_ASPECT=wide|4:3`).
pub mod demo;
pub mod look;
pub mod motion;

use melee_gx::ui::{Atlas, AtlasRect, UiFrame};
use melee_modes::tu::setflow::{flow_of, Flow};
use melee_modes::tu::setflow_opt::{opt_tick, OPT};
use melee_modes::tu::setflow_view::{log_observe, SetLog, INTRO_FRAMES};
use melee_modes::tu::slippi_css::{Ladder, Online};
use melee_modes::tu::slippi_proc::Proc;
use melee_modhost::ui::cmd::{self, Batch, Pen};

/// The disc pictures (fighter portraits, stage icons) uploaded to the atlas on first use (`Atlas::alloc` / `put`), by
/// key. The atlas has no free: a picture stays for the process. Filled by the drawing tasks.
#[derive(Default)]
pub struct ArtCache {
    #[allow(dead_code)]
    pics: Vec<(u32, AtlasRect)>,
}

/// The demo's shot: where, the image size, and whether it was taken.
struct Shot {
    path: String,
    w: u32,
    h: u32,
    done: bool,
}

/// Demo ticks before the shot (the fixtures reach their state in their first ticks).
const SHOT_AT: u32 = 30;

pub struct SetFlowLayer {
    flow: Flow,
    log: SetLog,
    /// The tile the cursor is on (`ONLINE_STAGES` order).
    #[allow(dead_code)]
    hover: usize,
    /// Frames left of the set intro card.
    #[allow(dead_code)]
    intro_frames: u16,
    /// The connection wait's whole length (the first `secs` seen for this wait).
    #[allow(dead_code)]
    conn_total: i16,
    #[allow(dead_code)]
    art: ArtCache,
    /// Drawing this tick (a set flow on the online select).
    on: bool,
    demo: Option<u8>,
    demo_frame: u32,
    shot: Option<Shot>,
    /// Quads of the last draw (log / tests).
    pub last_quads: usize,
}

/// The online select's scenes: its CSS and its SSS (the set flow's screens live there and nowhere else).
pub fn in_select(scene: u8, online: bool) -> bool {
    online && (scene as u32 == melee_types::GS_CSS || scene as u32 == melee_types::GS_SSS)
}

/// Whether `scene` is the online select's, by the flag that belongs to it: the CSS's (`slippi_css::active`, cleared by
/// `css_decide` as it leaves for the stage select) on the CSS, the stage select's own (`slippi_css::on_sss`) on the SSS.
pub fn select_flag(scene: u8, css_on: bool, sss_on: bool) -> bool {
    match scene as u32 {
        melee_types::GS_CSS => css_on,
        melee_types::GS_SSS => sss_on,
        _ => false,
    }
}

impl SetFlowLayer {
    /// The layer, with the demo and its shot from the environment (none in a real-net build).
    pub fn new() -> SetFlowLayer {
        let mut l = SetFlowLayer::with_demo(demo::from_env());
        if l.demo.is_some() {
            l.shot = std::env::var("MELEE_SETFLOW_SHOT").ok().filter(|p| !p.is_empty()).map(|path| {
                let (w, h) = std::env::var("MELEE_SETFLOW_SHOT_SIZE").ok().and_then(|v| shot_size(&v)).unwrap_or((1280, 720));
                let four3 = std::env::var("MELEE_SETFLOW_SHOT_ASPECT").is_ok_and(|v| v.trim() == "4:3");
                // 4:3: the image is the band alone (as tall, 4:3 wide); wide: the window, the band centred in it
                let w = if four3 { h * 4 / 3 } else { w };
                Shot { path, w, h, done: false }
            });
            eprintln!("setflow: TEST: demo {:02} (MELEE_SETFLOW_DEMO): the mockup's state in the select's cells every tick, drawn over any scene", l.demo.unwrap());
        }
        l
    }

    pub fn with_demo(demo: Option<u8>) -> SetFlowLayer {
        SetFlowLayer { flow: Flow::Off, log: SetLog::default(), hover: 0, intro_frames: 0, conn_total: 0, art: ArtCache::default(), on: false, demo, demo_frame: 0, shot: None, last_quads: 0 }
    }

    /// Once per logic tick, on the game thread. `scene`: the minor scene kind (`GameSceneKind`).
    pub fn tick(&mut self, scene: u8) {
        if let Some(n) = self.demo {
            if self.demo_frame == 0 {
                melee_modes::tu::slippi_css::set_user("KESTREL", "KEST#1");
            }
            let l = demo::write(n, self.demo_frame);
            self.demo_frame = self.demo_frame.saturating_add(1);
            self.hover = l.hover;
            if l.intro {
                self.intro_frames = INTRO_FRAMES;
            }
            self.conn_total = l.conn_total;
        }
        let online = select_flag(scene, melee_modes::tu::slippi_css::active(), melee_modes::tu::slippi_css::on_sss());
        // nothing read outside the select (the cells' locks are not taken in a fight)
        if self.demo.is_none() && !in_select(scene, online) {
            self.on = false;
            return;
        }
        let o = melee_modes::tu::slippi_css::ONLINE.with(|o| o.clone());
        let lad = melee_modes::tu::slippi_css::LADDER.with(|l| *l);
        let p = melee_modes::tu::slippi_proc::PROC.with(|p| *p);
        // the demo draws over whatever scene shows (it does not drive the game to the online select)
        let (scene, online) = if self.demo.is_some() { (melee_types::GS_CSS as u8, true) } else { (scene, online) };
        self.step(scene, online, &o, &lad, &p);
    }

    /// The tick's logic over the cells' values (pure of the game: tested).
    fn step(&mut self, scene: u8, online: bool, o: &Online, lad: &Ladder, p: &Proc) {
        if !in_select(scene, online) {
            self.on = false;
            return;
        }
        self.flow = flow_of(o, lad, p, self.flow);
        self.on = self.flow != Flow::Off;
        if !self.on {
            return;
        }
        OPT.with(|x| opt_tick(x, p));
        log_observe(&mut self.log, p);
        self.intro_frames = self.intro_frames.saturating_sub(1);
    }

    /// A set flow is on the online select: the layer draws.
    pub fn active(&self) -> bool {
        self.on
    }

    /// Draw into `b` (band space 640x480, layer MENU: under the settings overlay's MODAL). Nothing while inactive.
    pub fn draw(&mut self, b: &mut Batch, a: &mut Atlas) {
        if !self.on {
            self.last_quads = 0;
            return;
        }
        let q0 = b.len();
        let a = &*a;
        let mut p = Pen::new(0xFFFE);
        p.layer = cmd::LAYER_MENU;
        // the 4:3 band's outline (the screens are laid out on it; wide windows reach past it)
        let [x, y, w, h] = look::BAND;
        let t = 2.0;
        b.rect(&p, a, x, y, w, t, look::ME, 0.0);
        b.rect(&p, a, x, y + h - t, w, t, look::ME, 0.0);
        b.rect(&p, a, x, y, t, h, look::ME, 0.0);
        b.rect(&p, a, x + w - t, y, t, h, look::ME, 0.0);
        // the score strip's placeholder: its plate, the meta plate over it, the two name plates
        b.rect(&p, a, 160.0, 10.0, 320.0, 44.0, look::RAISED & 0xFFFF_FF00 | 0xE0, 0.0);
        b.rect(&p, a, 250.0, 4.0, 140.0, 12.0, look::STEEL, look::SHEAR);
        b.rect(&p, a, 170.0, 24.0, 100.0, 22.0, look::ME, look::SHEAR);
        b.rect(&p, a, 370.0, 24.0, 100.0, 22.0, look::THEM, look::SHEAR);
        self.last_quads = b.len() - q0;
    }

    /// The demo's shot is due this tick: (path, width, height). Once.
    pub fn shot_due(&mut self) -> Option<(String, u32, u32)> {
        let s = self.shot.as_mut().filter(|s| !s.done && self.demo_frame >= SHOT_AT)?;
        s.done = true;
        Some((s.path.clone(), s.w, s.h))
    }
}

/// `1280x720`.
fn shot_size(v: &str) -> Option<(u32, u32)> {
    let (w, h) = v.trim().split_once('x')?;
    Some((w.parse().ok().filter(|&w| w > 0 && w <= 7680)?, h.parse().ok().filter(|&h| h > 0 && h <= 4320)?))
}

/// The batch and atlas the native layers draw into when no UI mod host exists, built once at boot outside the arena:
/// the set-flow layer and the settings overlay share it (one frame, one draw call), and nobody builds an atlas lazily
/// (opening Settings in a fight costs no face build, agy #5).
pub struct Shared {
    pub batch: Batch,
    pub atlas: Atlas,
    /// The last frame had quads (a frame after it is handed once even when empty, to clear the screen).
    shown: bool,
    /// The renderer is to get this tick's frame.
    pub hand: bool,
}

impl Shared {
    pub fn new() -> Shared {
        Shared { batch: Batch::with_capacity(2048), atlas: Atlas::new(), shown: false, hand: false }
    }

    /// This tick's frame of the native layers: the set-flow layer, then the settings overlay. Returns whether the
    /// renderer is to get it (it has quads, or it clears the last one); nothing is built while nothing shows.
    pub fn build(&mut self, sf: &mut SetFlowLayer, o: Option<&mut crate::settings_overlay::Overlay>) -> bool {
        let ov = o.as_ref().is_some_and(|o| o.wants_draw());
        if !sf.active() && !ov && !self.shown {
            sf.last_quads = 0;
            if let Some(o) = o {
                o.last_quads = 0;
                o.shown = false;
            }
            self.hand = false;
            return false;
        }
        self.batch.begin();
        sf.draw(&mut self.batch, &mut self.atlas);
        if let Some(o) = o {
            o.draw(&mut self.batch, &mut self.atlas);
            o.shown = o.wants_draw();
        }
        self.batch.finish(false);
        self.shown = !self.batch.frame.quads.is_empty();
        self.hand = true;
        true
    }

    pub fn frame(&mut self) -> (&UiFrame, &mut Atlas) {
        (&self.batch.frame, &mut self.atlas)
    }
}

/// The boot builds the fighter and stage pictures whenever it is outside the arena, UI mods or not: the set-flow
/// cards have their portraits in a plain run (agy #3). Host memory, never read by the sim.
pub fn boot_builds_art(_ui_mods: bool, arena: bool) -> bool {
    !arena
}

/// CPU raster of a UI frame (shots, headless checks): a `w` x `h` window over a dark ground, the 4:3 band centred in it
/// (`melee_gx::ui::band_in`), band quads scaled onto it, window quads in pixels.
pub fn raster(frame: &UiFrame, a: &Atlas, w: u32, h: u32) -> Vec<u8> {
    let band = melee_gx::ui::band_in([0.0, 0.0, w as f32, h as f32]);
    let bs = band[2] / 640.0;
    let mut px = vec![0u8; (w * h * 4) as usize];
    for c in px.chunks_mut(4) {
        c.copy_from_slice(&[40, 52, 70, 255]);
    }
    let at = melee_gx::ui::ATLAS as f32;
    for q in &frame.quads {
        // to window pixels: (ox, oy) + band units * s
        let (ox, oy, s) = if q.flags & melee_gx::ui::Q_WINDOW != 0 { (0.0, 0.0, 1.0) } else { (band[0], band[1], bs) };
        let [qx, qy, qw, qh] = q.rect;
        if qw <= 0.0 || qh <= 0.0 {
            continue;
        }
        let (x0, y0) = ((ox + qx * s).max(0.0) as i32, (oy + qy * s).max(0.0) as i32);
        let (x1, y1) = ((ox + (qx + qw) * s).min(w as f32) as i32, (oy + (qy + qh) * s).min(h as f32) as i32);
        let c = q.rgba.to_be_bytes();
        for yy in y0..y1 {
            for xx in x0..x1 {
                // the pixel centre in the quad's own units
                let (lx, ly) = ((xx as f32 + 0.5 - ox) / s, (yy as f32 + 0.5 - oy) / s);
                let u = q.uv[0] + (q.uv[2] - q.uv[0]) * (lx - qx) / qw;
                let v = q.uv[1] + (q.uv[3] - q.uv[1]) * (ly - qy) / qh;
                // premultiplied source colour and coverage: an analytic shape, or the atlas texel (premultiplied page)
                let kind = (q.flags & melee_gx::ui::Q_SHAPE_MASK) >> melee_gx::ui::Q_SHAPE_SHIFT;
                let (src, al) = if kind != 0 {
                    let (sx, sy) = (lx - qx - qw * 0.5, ly - qy - qh * 0.5);
                    let g = if kind == melee_gx::ui::SHAPE_GLOW { q.shape[2] } else { 0.0 };
                    let d = melee_gx::ui::sd_round_box(sx, sy, qw * 0.5 - g, qh * 0.5 - g, q.shape[0]) * s;
                    let co = (0.5 - d).clamp(0.0, 1.0);
                    let ci = if q.shape[1] > 0.0 { (0.5 - d - q.shape[1] * s).clamp(0.0, 1.0) } else { co };
                    let c2 = q.rgba2.to_be_bytes();
                    let (fa, la) = (c[3] as f32 / 255.0 * ci, c2[3] as f32 / 255.0 * (co - ci));
                    ([0, 1, 2].map(|k| c[k] as f32 * fa + c2[k] as f32 * la), fa + la)
                } else {
                    let (tu, tv) = (((u * at) as usize).min(at as usize - 1), ((v * at) as usize).min(a.rows().saturating_sub(1)));
                    let tx = &a.px[(tv * at as usize + tu) * 4..][..4];
                    let ca = c[3] as f32 / 255.0;
                    ([0, 1, 2].map(|k| c[k] as f32 * tx[k] as f32 / 255.0 * ca), ca * tx[3] as f32 / 255.0)
                };
                let o = ((yy as u32 * w + xx as u32) * 4) as usize;
                for k in 0..3 {
                    px[o + k] = (src[k] + px[o + k] as f32 * (1.0 - al)) as u8;
                }
            }
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_modes::tu::slippi_online::MODE_RANKED;
    use melee_types::{GS_CSS, GS_MENU, GS_SSS, GS_VS};

    /// Demo 01's state (a guided set's strike board) as the cells would hold it.
    fn guided() -> (Online, Ladder, Proc) {
        let (lad, p, on, _) = demo::state(1, 5);
        let mut o = Online::default();
        on(&mut o);
        (o, lad, p)
    }

    fn quads(sf: &mut SetFlowLayer) -> usize {
        let mut b = Batch::with_capacity(256);
        let mut a = Atlas::new();
        b.begin();
        sf.draw(&mut b, &mut a);
        b.finish(false);
        b.frame.quads.len()
    }

    #[test]
    fn inactive_outside_online_select() {
        let (o, lad, p) = guided();
        // a fight and the main menu: nothing, whatever the cells say
        for scene in [GS_VS as u8, GS_MENU as u8] {
            let mut sf = SetFlowLayer::with_demo(None);
            sf.step(scene, true, &o, &lad, &p);
            assert!(!sf.active(), "scene {scene}");
            assert_eq!(quads(&mut sf), 0, "scene {scene}");
        }
        // not the online select (the offline CSS)
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, false, &o, &lad, &p);
        assert!(!sf.active());
        // the queue select (Ranked's): the existing text panel
        let mut q = o.clone();
        q.mode = MODE_RANKED;
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, true, &q, &lad, &p);
        assert!(!sf.active());
        assert_eq!(quads(&mut sf), 0);
        // the control: the online CSS and SSS of a guided set draw
        for scene in [GS_CSS as u8, GS_SSS as u8] {
            let mut sf = SetFlowLayer::with_demo(None);
            sf.step(scene, true, &o, &lad, &p);
            assert!(sf.active(), "scene {scene}");
            assert!(quads(&mut sf) > 0, "scene {scene}");
        }
    }

    /// The SSS has its own flag: the CSS's is cleared as the CSS leaves for the stage select (review: the strike board
    /// never drew on the real online SSS).
    #[test]
    fn select_flag_follows_the_scene() {
        let (css, sss, vs) = (GS_CSS as u8, GS_SSS as u8, GS_VS as u8);
        assert!(select_flag(css, true, false));
        assert!(!select_flag(css, false, true));
        assert!(select_flag(sss, false, true), "the strike board: the CSS's flag is off there");
        assert!(!select_flag(sss, true, false));
        assert!(!select_flag(vs, true, true));
        assert!(in_select(sss, select_flag(sss, false, true)));
    }

    #[test]
    fn layers_share_one_batch() {
        let (o, lad, p) = guided();
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, true, &o, &lad, &p);
        let mut sh = Shared::new();
        // ours alone
        assert!(sh.build(&mut sf, None));
        let alone: Vec<_> = sh.batch.frame.quads.iter().map(|q| q.rect).collect();
        assert!(!alone.is_empty());
        // with the settings overlay open: one frame, ours first, the overlay's after
        let mut ov = crate::settings_overlay::Overlay::new(40);
        ov.save = false;
        ov.open = true;
        assert!(sh.build(&mut sf, Some(&mut ov)));
        let both: Vec<_> = sh.batch.frame.quads.iter().map(|q| q.rect).collect();
        assert!(ov.last_quads > 50);
        assert_eq!(both.len(), alone.len() + ov.last_quads);
        assert_eq!(&both[..alone.len()], &alone[..], "the set-flow quads come first");
    }

    #[test]
    fn no_lazy_atlas() {
        let mut sh = Shared::new();
        let n0 = melee_gx::ui::atlas_builds();
        let mut sf = SetFlowLayer::with_demo(None);
        let mut ov = crate::settings_overlay::Overlay::new(40);
        ov.save = false;
        ov.open = true;
        for _ in 0..3 {
            assert!(sh.build(&mut sf, Some(&mut ov)));
        }
        ov.open = false;
        sh.build(&mut sf, Some(&mut ov));
        assert_eq!(melee_gx::ui::atlas_builds(), n0, "opening Settings builds no atlas after boot");
    }

    #[test]
    fn fighter_art_without_ui_mods() {
        assert!(boot_builds_art(false, false), "a plain run (no UI mods) has the cards' portraits");
        assert!(boot_builds_art(true, false));
        assert!(!boot_builds_art(false, true) && !boot_builds_art(true, true), "never into the arena");
    }

    #[test]
    fn demo_parses_its_numbers() {
        assert_eq!(demo::parse("01"), Some(1));
        assert_eq!(demo::parse("8"), Some(8));
        assert_eq!(demo::parse("09"), None);
        assert_eq!(demo::parse("x"), None);
        // every fixture is a set flow the layer draws (07 after its set's first ticks)
        for n in 1..=8 {
            let mut sf = SetFlowLayer::with_demo(None);
            for f in 0..5 {
                let (lad, p, on, _) = demo::state(n, f);
                let mut o = Online::default();
                on(&mut o);
                sf.step(GS_CSS as u8, true, &o, &lad, &p);
            }
            assert!(sf.active(), "demo {n}");
        }
    }

    #[cfg(feature = "real-net")]
    #[test]
    fn demo_off_in_real_net() {
        std::env::set_var("MELEE_SETFLOW_DEMO", "01");
        assert_eq!(demo::from_env(), None);
    }
}
