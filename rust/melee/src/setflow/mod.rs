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
//! The strike board (Task 9, [`board`]) takes over the online stage select in a guided set's stage steps; the
//! character select of the guided and ladder flows draws its strip, stamps and "LOCK IN?" over the vanilla select
//! (Task 10, [`css`]); the other screens (Tasks 11-14) still draw the skeleton's placeholder (the 4:3 band's outline
//! and the score strip's plates). `MELEE_SETFLOW_DEMO=01..08, 10..15` (not in real-net builds) writes the mockups'
//! states to the cells every tick
//! and draws over whatever scene shows; `MELEE_SETFLOW_SHOT=<png>` rasters the UI frame once the demo settled
//! (`MELEE_SETFLOW_SHOT_SIZE=1280x720|1920x1080`, `MELEE_SETFLOW_SHOT_ASPECT=wide|4:3`).
pub mod board;
pub mod cards;
pub mod css;
pub mod demo;
pub mod look;
pub mod motion;

use melee_gx::ui::{Atlas, AtlasRect, UiFrame};
use melee_modes::tu::setflow::{flow_of, screens, Flow};
use melee_modes::tu::setflow_opt::{opt_tick, project, OPT};
use melee_modes::tu::setflow_view::{log_observe, Card, CardKind, SetLog, INTRO_FRAMES};
use melee_modes::tu::slippi_css::{Ladder, Online, ONLINE_STAGES};
use melee_modes::tu::slippi_proc::{Proc, PH_PROCEDURE, PS_BAN, PS_PICK, PS_STRIKE, TL_BANNED, TL_STRUCK};
use melee_modhost::ui::cmd::{self, Batch, Pen};

/// The disc pictures (fighter portraits, stage icons) uploaded to the atlas on first use (`Atlas::alloc` / `put`), by
/// key. The atlas has no free: a picture stays for the process. Filled by the drawing tasks.
#[derive(Default)]
pub struct ArtCache {
    pics: Vec<(u32, AtlasRect)>,
    /// Keys the disc had no picture for (or the atlas had no room): asked once.
    missing: Vec<u32>,
}

impl ArtCache {
    /// Stage `id`'s icon (`which` 0), preview (1) or name plate (2) in the atlas, uploaded on first use; None where
    /// the disc has none (the caller draws the flat DISC ART frame). Memory only: nothing is written anywhere.
    pub fn stage(&mut self, a: &mut Atlas, id: u16, which: i32) -> Option<AtlasRect> {
        let key = (1u32 << 24) | ((which as u32 & 0xFF) << 16) | id as u32;
        if let Some(&(_, r)) = self.pics.iter().find(|(k, _)| *k == key) {
            return Some(r);
        }
        if self.missing.contains(&key) {
            return None;
        }
        let r = melee_modhost::ui::stage_art::get(id, which).and_then(|pic| {
            let (w, h) = (u16::try_from(pic.w).ok()?, u16::try_from(pic.h).ok()?);
            if w == 0 || h == 0 || pic.rgba.len() < pic.w as usize * pic.h as usize * 4 {
                return None;
            }
            let r = a.alloc(w, h)?;
            a.put(r, &pic.rgba);
            Some(r)
        });
        match r {
            Some(r) => self.pics.push((key, r)),
            None => self.missing.push(key),
        }
        r
    }

    /// Fighter `ext`'s (the external id the site and the select use) CSS portrait in the atlas, uploaded on first use.
    /// `fighter_art` is keyed by the port `CharacterKind`, so the id goes through `ExtToPortCKind` first (agy #3).
    /// None where the disc has none (the caller draws the flat DISC ART frame).
    pub fn fighter(&mut self, a: &mut Atlas, ext: u8) -> Option<AtlasRect> {
        let ck = cards::portrait_ck(ext);
        if ck < 0 {
            return None;
        }
        let key = (2u32 << 24) | (ck as u32 & 0xFFFF);
        if let Some(&(_, r)) = self.pics.iter().find(|(k, _)| *k == key) {
            return Some(r);
        }
        if self.missing.contains(&key) {
            return None;
        }
        let r = melee_modhost::ui::fighter_art::get(ck, 1).and_then(|pic| {
            let (w, h) = (u16::try_from(pic.w).ok()?, u16::try_from(pic.h).ok()?);
            if w == 0 || h == 0 || pic.rgba.len() < pic.w as usize * pic.h as usize * 4 {
                return None;
            }
            let r = a.alloc(w, h)?;
            a.put(r, &pic.rgba);
            Some(r)
        });
        match r {
            Some(r) => self.pics.push((key, r)),
            None => self.missing.push(key),
        }
        r
    }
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
    /// The tile the cursor is on (the board's laid-out tiles; `slippi_proc::BOARD_HOVER`, or the demo's).
    hover: usize,
    /// The stage the board's question is up for (`slippi_proc::BOARD_CONFIRM`, or the demo's).
    ask: Option<u16>,
    /// The strike board this tick (a guided set's stage step on the stage select), and what it draws.
    board: Option<board::BoardData>,
    /// The character select's pieces this tick (a guided or ladder set on the online CSS).
    css: Option<css::CssData>,
    /// The select's "LOCK IN?" is up on my door (`slippi_css::CSS_CONFIRM`, or the demo's).
    css_ask: bool,
    /// Frames since each stamp (`[me, opponent]`) turned LOCKED IN (`u16::MAX`: not locked).
    stamp_t: [u16; 2],
    /// Ticks the select's pieces have shown (the first sight of a stamp drops nothing).
    css_frames: u32,
    /// Frames since each tile (`ONLINE_STAGES` slot) was struck or banned (`u16::MAX`: open), for the slash's slam.
    slash: [u16; 6],
    /// Ticks the board has shown (the first sight of struck tiles slams nothing).
    board_frames: u32,
    /// The intro card the sequence asks for (Task 12's `screen_for`; a demo's). The set-over card needs none: it shows
    /// on the site's `LP_OVER`.
    card_kind: Option<CardKind>,
    /// The card this tick (Task 11), and what it draws: it covers every other piece.
    card: Option<cards::CardData>,
    /// Frames since the intro card's score turned counted (Counting to Score); `u16::MAX`: none.
    score_tick: u16,
    /// Frames left of the set intro card.
    #[allow(dead_code)]
    intro_frames: u16,
    /// The connection wait's whole length (the first `secs` seen for this wait).
    #[allow(dead_code)]
    conn_total: i16,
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
        SetFlowLayer {
            flow: Flow::Off,
            log: SetLog::default(),
            hover: 0,
            ask: None,
            board: None,
            css: None,
            css_ask: false,
            stamp_t: [u16::MAX; 2],
            css_frames: 0,
            slash: [u16::MAX; 6],
            board_frames: 0,
            card_kind: None,
            card: None,
            score_tick: u16::MAX,
            intro_frames: 0,
            conn_total: 0,
            art: ArtCache::default(),
            on: false,
            demo,
            demo_frame: 0,
            shot: None,
            last_quads: 0,
        }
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
            self.ask = l.ask;
            self.css_ask = l.css_ask;
            if l.intro {
                self.intro_frames = INTRO_FRAMES;
            }
            self.card_kind = l.card;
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
        if self.demo.is_none() {
            self.hover = melee_modes::tu::slippi_proc::BOARD_HOVER.load(core::sync::atomic::Ordering::Relaxed) as usize;
            self.ask = melee_modes::tu::slippi_proc::BOARD_CONFIRM.with(|c| c.ask);
            self.css_ask = melee_modes::tu::slippi_css::CSS_CONFIRM.with(|c| c.confirm.ask.is_some());
        }
        // the demo draws over whatever scene shows (it does not drive the game to the online select): its board as on
        // the stage select, its character select as on the CSS
        let (scene, online) = match self.demo {
            Some(n) => (demo::scene(n), true),
            None => (scene, online),
        };
        self.step(scene, online, &o, &lad, &p);
    }

    /// The tick's logic over the cells' values (pure of the game: tested).
    fn step(&mut self, scene: u8, online: bool, o: &Online, lad: &Ladder, p: &Proc) {
        if !in_select(scene, online) {
            self.on = false;
            self.board = None;
            self.css = None;
            self.card = None;
            return;
        }
        self.flow = flow_of(o, lad, p, self.flow);
        self.on = self.flow != Flow::Off;
        if !self.on {
            self.board = None;
            self.css = None;
            self.card = None;
            return;
        }
        let opt = OPT.with(|x| {
            opt_tick(x, p);
            *x
        });
        log_observe(&mut self.log, p);
        self.intro_frames = self.intro_frames.saturating_sub(1);
        self.card_step(o, lad, p, &opt);
        // the strike board: a guided set's stage step, on the stage select it takes over
        let stage_step = p.phase == PH_PROCEDURE && matches!(p.step, PS_STRIKE | PS_BAN | PS_PICK);
        self.css_step(scene, o, lad, p, &opt);
        if self.flow != Flow::Guided || !stage_step || scene as u32 != melee_types::GS_SSS {
            self.board = None;
            self.board_frames = 0;
            self.slash = [u16::MAX; 6];
            return;
        }
        let sh = project(p, &opt);
        let mut view = melee_modes::tu::setflow_view::board(&sh, &opt, &self.log, self.hover);
        view.asking = self.ask.filter(|_| view.mine);
        // the slash's slam: from the tick a tile turns struck / banned in the shown state; the board's first sight of
        // a tile already out slams nothing
        for (k, id) in ONLINE_STAGES.iter().enumerate() {
            let out = view.tiles[..view.n].iter().any(|t| t.id == *id && matches!(t.look, TL_STRUCK | TL_BANNED));
            self.slash[k] = match (out, self.slash[k]) {
                (false, _) => u16::MAX,
                (true, u16::MAX) if self.board_frames == 0 => motion::frames(motion::Motion::Slash),
                (true, u16::MAX) => 0,
                (true, t) => t.saturating_add(1).min(motion::frames(motion::Motion::Slash)),
            };
        }
        let me = melee_modes::tu::slippi_css::user().0;
        let strip = melee_modes::tu::setflow_view::strip(lad, &sh, &me);
        self.board = Some(board::BoardData { view, strip, log: self.log, step: p.step, slash: self.slash, frame: self.board_frames });
        self.board_frames = self.board_frames.saturating_add(1);
    }

    /// Show the intro card of `kind` (None: no intro card). The sequence (Task 12) and the demos call it; the set-over
    /// card needs no call (the site's `LP_OVER`).
    pub fn show_card(&mut self, kind: Option<CardKind>) {
        self.card_kind = kind;
    }

    /// The card (Task 11): `setflow_view::card` over the cells, with the score's tick when Counting turns to Score.
    fn card_step(&mut self, o: &Online, lad: &Ladder, p: &Proc, opt: &melee_modes::tu::setflow_opt::Optimism) {
        let sh = project(p, opt);
        let card = melee_modes::tu::setflow_view::card(self.flow, lad, o, &sh, &self.log, self.card_kind);
        if card == Card::None {
            self.card = None;
            self.score_tick = u16::MAX;
            return;
        }
        let was_counting = matches!(self.card.map(|d| d.card), Some(Card::Intro { kind: CardKind::Counting, .. }));
        let end = motion::frames(motion::Motion::ScoreTick);
        self.score_tick = match card {
            Card::Intro { kind: CardKind::Score, .. } if was_counting => 0,
            _ if self.score_tick == u16::MAX => u16::MAX,
            _ => self.score_tick.saturating_add(1).min(end),
        };
        let me = melee_modes::tu::slippi_css::user().0;
        let mut strip = melee_modes::tu::setflow_view::strip(lad, &sh, &me);
        strip.opp = melee_modes::tu::setflow_view::opp_name(lad, o);
        let frame = self.card.map_or(0, |d| d.frame.saturating_add(1));
        if let Card::Over { won: None, .. } = card {
            let was = matches!(self.card, Some(d) if matches!(d.card, Card::Over { .. }) && d.word == lad.word);
            if lad.word == melee_modes::tu::slippi_css::OverWord::Counted && !was {
                eprintln!("setflow: set over: the site counted the set ({}-{}) but gave no winner: the score without one", lad.wins[0], lad.wins[1]);
            }
        }
        self.card = Some(cards::CardData {
            card,
            strip,
            chars: [p.my_char, p.opp_char],
            board: screens(self.flow).board,
            tick: self.score_tick,
            frame,
            word: lad.word,
            note: lad.note,
        });
    }

    /// The character select's pieces (Task 10): the guided and ladder flows on the online CSS.
    fn css_step(&mut self, scene: u8, o: &Online, lad: &Ladder, p: &Proc, opt: &melee_modes::tu::setflow_opt::Optimism) {
        if scene as u32 != melee_types::GS_CSS || !screens(self.flow).stamps {
            self.css = None;
            self.css_frames = 0;
            self.stamp_t = [u16::MAX; 2];
            return;
        }
        let sh = project(p, opt);
        let view = melee_modes::tu::setflow_view::css(self.flow, o, &sh, self.css_ask);
        // the stamp's drop: from the tick it turns LOCKED IN; the select's first sight of one drops nothing
        for k in 0..2 {
            let locked = matches!(view.stamps[k], melee_modes::tu::setflow_view::Stamp::Locked { .. });
            let end = motion::frames(motion::Motion::StampDrop);
            self.stamp_t[k] = match (locked, self.stamp_t[k]) {
                (false, _) => u16::MAX,
                (true, u16::MAX) if self.css_frames == 0 => end,
                (true, u16::MAX) => 0,
                (true, t) => t.saturating_add(1).min(end),
            };
        }
        let me = melee_modes::tu::slippi_css::user().0;
        let mut strip = melee_modes::tu::setflow_view::strip(lad, &sh, &me);
        strip.opp = melee_modes::tu::setflow_view::opp_name(lad, o);
        self.css = Some(css::CssData { view, strip, drop: self.stamp_t, frame: self.css_frames });
        self.css_frames = self.css_frames.saturating_add(1);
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
        let mut p = Pen::new(0xFFFE);
        p.layer = cmd::LAYER_MENU;
        if let Some(d) = self.card {
            // the card covers every other piece (the score strip, the board, the select's stamps)
            cards::draw(b, &mut p, a, &mut self.art, &d);
            self.last_quads = b.len() - q0;
            return;
        }
        if let Some(d) = self.board {
            board::draw(b, &mut p, a, &mut self.art, &d);
            self.last_quads = b.len() - q0;
            return;
        }
        if let Some(d) = self.css {
            css::draw(b, &mut p, a, &d);
            self.last_quads = b.len() - q0;
            return;
        }
        let a = &*a;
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
        // the quad's corners as the shader places them (shear: the top side shear * h right of the bottom; then the
        // rotation about `piv`), for the pixel bounds
        let (cs, sn) = (q.rot.cos(), q.rot.sin());
        let place = |x: f32, y: f32| {
            if q.rot == 0.0 {
                return (x, y);
            }
            let (dx, dy) = (x - q.piv[0], y - q.piv[1]);
            (q.piv[0] + dx * cs - dy * sn, q.piv[1] + dx * sn + dy * cs)
        };
        let corners = [place(qx + q.shear * qh, qy), place(qx + qw + q.shear * qh, qy), place(qx, qy + qh), place(qx + qw, qy + qh)];
        let (mut bx0, mut by0, mut bx1, mut by1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (cx, cy) in corners {
            bx0 = bx0.min(cx);
            by0 = by0.min(cy);
            bx1 = bx1.max(cx);
            by1 = by1.max(cy);
        }
        // the clip (pen units, as the quad): [x0, y0, x1, y1]
        let [c0, c1, c2, c3] = q.clip;
        let (bx0, by0, bx1, by1) = (bx0.max(c0), by0.max(c1), bx1.min(c2), by1.min(c3));
        if bx1 <= bx0 || by1 <= by0 {
            continue;
        }
        let (x0, y0) = ((ox + bx0 * s).max(0.0) as i32, (oy + by0 * s).max(0.0) as i32);
        let (x1, y1) = ((ox + bx1 * s).ceil().min(w as f32) as i32, (oy + by1 * s).ceil().min(h as f32) as i32);
        let c = q.rgba.to_be_bytes();
        for yy in y0..y1 {
            for xx in x0..x1 {
                // the pixel centre in the quad's own units: rotation undone about `piv`, then the shear
                let (px_, py_) = ((xx as f32 + 0.5 - ox) / s, (yy as f32 + 0.5 - oy) / s);
                let (mut lx, mut ly) = (px_, py_);
                if q.rot != 0.0 {
                    let (dx, dy) = (px_ - q.piv[0], py_ - q.piv[1]);
                    lx = q.piv[0] + dx * cs + dy * sn;
                    ly = q.piv[1] - dx * sn + dy * cs;
                }
                if q.shear != 0.0 {
                    lx -= q.shear * (qy + qh - ly);
                }
                // a sheared or rotated quad's bounds hold pixels outside it (the shapes' own fields cut theirs)
                let kind0 = (q.flags & melee_gx::ui::Q_SHAPE_MASK) >> melee_gx::ui::Q_SHAPE_SHIFT;
                if kind0 == 0 && (lx < qx || lx >= qx + qw || ly < qy || ly >= qy + qh) {
                    continue;
                }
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
        assert_eq!(demo::parse("10"), Some(10));
        // every fixture is a set flow the layer draws (07 after its set's first ticks)
        assert_eq!(demo::parse("11"), Some(11));
        assert_eq!(demo::parse("14"), Some(14));
        assert_eq!(demo::parse("15"), Some(15));
        assert_eq!(demo::parse("16"), None);
        for n in (1..=8).chain(10..=15) {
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
