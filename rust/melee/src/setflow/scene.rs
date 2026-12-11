//! The in-scene set-flow screens (m-ex CSS / SSS research note 2026-12-09, §4 Phases 2-4): the set-flow layer's
//! screens drawn by the select scenes themselves (`melee_modes::tu::select_scene`), in Melee's own look: the disc's
//! Sis lettering, its stage icons, name plates and portraits, the READY TO FIGHT banner's colours, the doors.
//!
//! The composer runs on the layer's tick. When the select scene's render object is up it rasters the screen the layer
//! shows (the strike board, the lock-in on the doors, the tiny plate, the set over) at the scene's internal
//! resolution into GX RGBA8 tiles, only when what it shows changed (the clock's second, a strike, a lock-in, the look
//! file), and hands their sprites to the scene. Anything else (the connection panel, an error, the Z prompt, the full
//! cards, every screen outside the CSS / SSS, the transition to the match) stays the overlay's.
//!
//! `MELEE_SELECT_SCENE=0|off` turns it off (all overlay); `=board,css,plate,over` picks phases; default all on.
//! The look values: `tune.rs` (`MELEE_SETFLOW_LOOK=<file>`, re-read when saved).

use super::paint::{measure, Canvas, Font, TextStyle};
use super::tune::{Look, Tuner};
use melee_modes::tu::select_scene::{self as ss, Anchor, Sprite, SCENE_CSS, SCENE_NONE};
use melee_modes::tu::setflow_strings::{fill, s, S};
use melee_modes::tu::setflow_view::{Card, CardKind, Stamp};
use melee_modes::tu::slippi_proc::{TL_BANNED, TL_OUT, TL_STRUCK, TL_WON};

/// The phases on (`MELEE_SELECT_SCENE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phases {
    pub board: bool,
    pub css: bool,
    pub plate: bool,
    pub over: bool,
}

impl Phases {
    pub const ALL: Phases = Phases { board: true, css: true, plate: true, over: true };
    pub const NONE: Phases = Phases { board: false, css: false, plate: false, over: false };

    /// `MELEE_SELECT_SCENE`'s value (pure, tested): unset or `1`/`on`: all; `0`/`off`: none; else a comma list.
    pub fn parse(v: Option<&str>) -> Phases {
        let Some(v) = v.map(str::trim) else { return Phases::ALL };
        match v {
            "" | "1" | "on" | "all" => Phases::ALL,
            "0" | "off" | "none" => Phases::NONE,
            _ => {
                let has = |k| v.split(',').any(|p| p.trim() == k);
                Phases { board: has("board"), css: has("css"), plate: has("plate"), over: has("over") }
            }
        }
    }

    pub fn any(&self) -> bool {
        self.board || self.css || self.plate || self.over
    }
}

/// The piece the scene draws this tick (the overlay leaves it out).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Board,
    Css,
    Plate,
    Over,
}

/// What the composer needs of the layer this tick.
pub struct Input<'a> {
    pub card: Option<&'a super::cards::CardData>,
    pub board: Option<&'a super::board::BoardData>,
    pub css: Option<&'a super::css::CssData>,
    /// The set's fighters `[mine, theirs]` (external ids).
    pub chars: [Option<u8>; 2],
    pub hover_stage: Option<u16>,
}

/// The picture blocks a frame's sprites point at: kept until the scene can no longer draw them.
struct Blocks {
    tex: Vec<Box<[u8]>>,
    /// Ticks since they were replaced (freed at [`RETIRE_TICKS`]).
    age: u32,
}

/// A replaced frame's blocks live this many ticks (the renderer's copy is taken at the draw; then the cache entry is
/// dropped by `forget_range` so a new block at the same address is read anew).
const RETIRE_TICKS: u32 = 4;

pub struct Composer {
    pub phases: Phases,
    tuner: Tuner,
    font: Font,
    /// What the live sprites show (the screen's key) and the scale they were rastered at.
    key: u64,
    sprites: Vec<Sprite>,
    live: Option<Blocks>,
    retired: Vec<Blocks>,
    /// The one white block solid sprites stretch (a dim ground).
    white: Box<[u8]>,
    pub piece: Option<Piece>,
    /// The piece the last tick handed the scene: the frame the scene draws next shows it (the scene renders before
    /// this tick runs), so the overlay leaves a piece out only once the scene drew it (agy rv56 #1).
    published: Option<Piece>,
    tick: u64,
    /// The last raster's milliseconds and pixels (logs).
    pub last_ms: f32,
    said: bool,
}

impl Composer {
    pub fn from_env() -> Composer {
        let phases = Phases::parse(std::env::var("MELEE_SELECT_SCENE").ok().as_deref());
        let mut white = vec![0u8; 64].into_boxed_slice();
        white.fill(0xFF);
        let c = Composer { phases, tuner: Tuner::from_env(), font: Font::new(), key: 0, sprites: Vec::new(), live: None, retired: Vec::new(), white, piece: None, published: None, tick: 0, last_ms: 0.0, said: false };
        // the select scenes make their render object from the first select on
        ss::publish(phases.any(), false, 1.0, &[], 0, false);
        eprintln!("setflow: in-scene screens: {phases:?}");
        c
    }

    pub fn look(&self) -> &Look {
        &self.tuner.look
    }

    /// The tick: choose the piece the scene draws, raster it when it changed, hand the scene its sprites.
    pub fn tick(&mut self, inp: &Input) -> Option<Piece> {
        self.tick += 1;
        let reread = self.tuner.poll();
        self.age_out();
        let h = ss::hooks_snapshot();
        let up = self.phases.any() && h.scene != SCENE_NONE && h.gobj != 0;
        let piece = if up { self.choose(inp) } else { None };
        let scale = melee_gx::render::EFB_SCALE.load(std::sync::atomic::Ordering::Relaxed).max(1) as f32;
        if piece.is_none() {
            if self.piece.is_some() || !self.sprites.is_empty() {
                self.retire();
                self.key = 0;
            }
            self.piece = None;
            self.published = None;
            ss::publish(self.phases.any(), false, scale, &[], self.tick, false);
            return None;
        }
        let key = self.key_of(piece.unwrap(), inp, scale, h.scene) ^ (self.tuner.version as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        if key != self.key || reread {
            let t = std::time::Instant::now();
            self.retire();
            let (sprites, blocks) = self.compose(piece.unwrap(), inp, scale, h.scene);
            self.sprites = sprites;
            self.live = Some(Blocks { tex: blocks, age: 0 });
            self.key = key;
            self.last_ms = t.elapsed().as_secs_f32() * 1000.0;
            if !self.said || self.piece != piece {
                eprintln!("setflow: in-scene {:?} rastered at {scale}x: {} sprites, {:.1} ms", piece.unwrap(), self.sprites.len(), self.last_ms);
                self.said = true;
            }
        }
        self.piece = piece;
        // the plate covers the whole select: drawn over its cursors too (the other pieces sit under them)
        ss::publish(true, false, scale, &self.sprites, self.tick, piece == Some(Piece::Plate));
        // the overlay keeps drawing the piece on the frame the scene has not drawn it yet
        let shown = if self.published == piece { piece } else { None };
        self.published = piece;
        shown
    }

    fn choose(&self, inp: &Input) -> Option<Piece> {
        let p = self.phases;
        if let Some(c) = inp.card {
            return match c.card {
                Card::Intro { kind: CardKind::Score | CardKind::Launch | CardKind::Counting, .. } if c.tiny && p.plate => Some(Piece::Plate),
                Card::Over { won: Some(_), .. } if p.over => Some(Piece::Over),
                _ => None,
            };
        }
        if inp.board.is_some() && p.board {
            return Some(Piece::Board);
        }
        if inp.css.is_some() && p.css {
            return Some(Piece::Css);
        }
        None
    }

    fn key_of(&self, piece: Piece, inp: &Input, scale: f32, scene: u8) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut k = std::collections::hash_map::DefaultHasher::new();
        let text = match piece {
            Piece::Board => inp.board.map(|b| {
                // the board's pictures do not show the rollback shake or the per-tile hover flag (agy rv56 #7)
                let mut v = b.view;
                for t in &mut v.tiles {
                    t.shake = 0;
                    t.hover_me = false;
                }
                format!("{:?}{:?}{:?}{}", v, b.strip, inp.hover_stage, b.step)
            }),
            Piece::Css => inp.css.map(|c| format!("{:?}{:?}{:?}", c.view, c.strip, inp.chars)),
            Piece::Plate | Piece::Over => inp.card.map(|c| format!("{:?}{:?}{:?}", c.card, c.strip, inp.chars)),
        };
        (piece as u8, text, scale.to_bits(), scene).hash(&mut k);
        k.finish()
    }

    fn retire(&mut self) {
        if let Some(b) = self.live.take() {
            self.retired.push(b);
        }
        self.sprites.clear();
    }

    fn age_out(&mut self) {
        for b in &mut self.retired {
            b.age += 1;
        }
        let (old, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.retired).into_iter().partition(|b| b.age >= RETIRE_TICKS);
        self.retired = keep;
        for b in old {
            for t in &b.tex {
                let lo = t.as_ptr() as usize;
                melee_engine::gxbridge::forget_range(lo, lo + t.len());
            }
        }
    }

    /// The piece's sprites and their blocks.
    fn compose(&mut self, piece: Piece, inp: &Input, s: f32, scene: u8) -> (Vec<Sprite>, Vec<Box<[u8]>>) {
        let mut out = Out { sprites: Vec::new(), blocks: Vec::new(), s };
        let l = self.tuner.look;
        let f = &mut self.font;
        // the doors: anchored to door 0's joint on the character select, at the measured place elsewhere
        let door = if scene == SCENE_CSS { (Anchor::Joint(l.door_joint as u16), l.door_dx, l.door_dy) } else { (Anchor::Screen, 44.3, 258.3) };
        match piece {
            Piece::Board => board(&mut out, f, &l, inp.board.unwrap(), inp.hover_stage, &self.white),
            Piece::Css => css(&mut out, f, &l, inp.css.unwrap(), inp.chars, door),
            Piece::Plate => plate(&mut out, f, &l, inp.card.unwrap(), &self.white),
            Piece::Over => over(&mut out, f, &l, inp.card.unwrap(), inp.chars, door, scene == SCENE_CSS),
        }
        // the white block is the composer's own (never retired): its sprites point at it
        (out.sprites, out.blocks)
    }
}

impl Drop for Composer {
    /// The scene draws nothing of ours any more, and the renderer's cache forgets every block (agy rv56 #6).
    fn drop(&mut self) {
        ss::publish(false, false, 1.0, &[], self.tick, false);
        self.retire();
        let forget = |t: &[u8]| {
            let lo = t.as_ptr() as usize;
            melee_engine::gxbridge::forget_range(lo, lo + t.len());
        };
        for b in &self.retired {
            b.tex.iter().for_each(|t| forget(t));
        }
        forget(&self.white);
    }
}

/// A frame being composed.
struct Out {
    sprites: Vec<Sprite>,
    blocks: Vec<Box<[u8]>>,
    s: f32,
}

impl Out {
    /// A canvas's tiles as sprites at (x, y) from `anchor`.
    fn put(&mut self, c: Canvas, anchor: Anchor, x: f32, y: f32) {
        for (tex, px, py, w, h) in c.tiles() {
            let sp = Sprite {
                tex: tex.as_ptr() as usize,
                tw: w,
                th: h,
                anchor,
                rect: [x + px as f32 / self.s, y + py as f32 / self.s, w as f32 / self.s, h as f32 / self.s],
                uv: [0.0, 0.0, 1.0, 1.0],
                rgba: 0xFFFF_FFFF,
                snap: true,
            };
            self.blocks.push(tex);
            self.sprites.push(sp);
        }
    }

    /// A solid box (the white block, tinted).
    fn solid(&mut self, white: &[u8], x: f32, y: f32, w: f32, h: f32, rgba: u32) {
        self.sprites.push(Sprite { tex: white.as_ptr() as usize, tw: 4, th: 4, anchor: Anchor::Screen, rect: [x, y, w, h], uv: [0.0, 0.0, 1.0, 1.0], rgba, snap: false });
    }
}

fn heavy(l: &Look, size: f32, top: u32, bottom: u32, outline: u32, ow: f32) -> TextStyle {
    TextStyle { size, top, bottom, outline, ow, shear: l.italic, bold: l.bold * size / 32.0, rot: 0.0, space_em: l.space_em, track_em: l.track_em }
}

fn plain(l: &Look, size: f32, c: u32) -> TextStyle {
    TextStyle { space_em: l.space_em, track_em: l.track_em, ..TextStyle::plain(size, c) }
}

/// The READY TO FIGHT banner, re-skinned: a canvas `w` x `h` with the word (left at `word_x`, or centred) and the
/// small line at its right.
fn ribbon(f: &mut Font, l: &Look, s: f32, w: f32, h: f32, word: &str, sub: Option<&str>) -> Canvas {
    let mut c = Canvas::new(w, h, s);
    c.vgrad(0.0, 0.0, w, h, l.ribbon_edge, l.ribbon_mid);
    let u = h / 50.0;
    c.rect(0.0, 0.0, w, 2.4 * u, l.ribbon_gold);
    c.rect(0.0, h - 2.7 * u, w, 2.7 * u, l.ribbon_gold);
    c.rect(0.0, 3.0 * u, w, 1.0 * u, l.ribbon_dark);
    c.rect(0.0, h - 4.3 * u, w, 1.0 * u, l.ribbon_dark);
    let st = heavy(l, l.ribbon_word_size * h / 50.0, l.ribbon_word_top, l.ribbon_word_bottom, 0x000000FF, 1.7 * u);
    let ww = measure(f, word, &st);
    let wx = if sub.is_some() { 60.0 } else { (w - ww - st.shear * st.size) * 0.5 };
    c.text(f, word, wx, (h - st.size) * 0.5, &st);
    if let Some(sub) = sub {
        let ss = plain(l, l.ribbon_sub_size * h / 50.0, 0xFFFFFFFF);
        let sw = measure(f, sub, &ss);
        let mut sh = ss;
        sh.top = 0x000000C8;
        sh.bottom = 0x000000C8;
        c.text(f, sub, w - sw - 40.0 + 0.7, (h - ss.size) * 0.5 + 0.7, &sh);
        c.text(f, sub, w - sw - 40.0, (h - ss.size) * 0.5, &ss);
    }
    c
}

/// The A / B buttons with their words: `[(colour, letter, word)]` from (x, y) at em `size`; returns the width.
fn buttons(c: &mut Canvas, f: &mut Font, l: &Look, x: f32, y: f32, size: f32, items: &[(u32, &str, &str)]) -> f32 {
    let r = l.button_r * size / 15.0;
    let mut pen = x;
    let cy = y + size * 0.5;
    for (col, letter, word) in items {
        c.disc(pen + r, cy, r, *col, 0x000000FF, 0.9);
        let ls = plain(l, r * 1.55, 0xFFFFFFFF);
        let lw = measure(f, letter, &ls);
        c.text(f, letter, pen + r - lw * 0.5, cy - ls.size * 0.5, &ls);
        pen += r * 2.0 + size * 0.25;
        let ws = plain(l, size, 0xFFFFFFFF);
        pen += c.text(f, word, pen, y, &ws) + size * 0.9;
    }
    pen - x
}

/// The width [`buttons`] takes.
fn buttons_w(f: &mut Font, l: &Look, size: f32, items: &[(u32, &str, &str)]) -> f32 {
    let r = l.button_r * size / 15.0;
    items.iter().map(|(_, _, w)| r * 2.0 + size * 0.25 + measure(f, w, &plain(l, size, 0)) + size * 0.9).sum::<f32>() - size * 0.9
}

/// The strike board (mockup 05): the dimmed select, the turn ribbon, the six stage icons (struck ones grey with the
/// striker's name), the hovered stage's name plate, the A prompt.
fn board(o: &mut Out, f: &mut Font, l: &Look, b: &super::board::BoardData, hover: Option<u16>, white: &[u8]) {
    let v = &b.view;
    o.solid(white, -200.0, -10.0, 1040.0, 500.0, l.board_dim);
    // the turn ribbon: mine "YOUR STRIKE" with its count and clock; theirs "<NAME> IS STRIKING"
    let opp = b.strip.opp.as_str();
    let word = match (v.mine, v.turn) {
        (true, t) => s(t).to_string(),
        (false, S::IsStriking) => format!("{opp} {}", s(S::IsStriking)),
        (false, S::WaitingFor) => fill(S::WaitingFor, opp).as_str().to_string(),
        (false, t) => s(t).to_string(),
    };
    let clock = if v.time_up { "0:00".to_string() } else if v.secs >= 0 { format!("{}:{:02}", v.secs / 60, v.secs % 60) } else { String::new() };
    let sub = if v.mine && v.left > 0 { format!("{}  {}", fill(S::Left, &v.left.to_string()).as_str(), clock) } else { clock };
    let rib = ribbon(f, l, o.s, 640.0, l.board_ribbon_h, &word, if sub.is_empty() { None } else { Some(&sub) });
    o.put(rib, Anchor::Screen, 0.0, l.board_ribbon_y);
    // the tiles
    let n = v.n.min(6);
    if n > 0 {
        let fr = 3.3;
        let total = l.tile_w * n as f32 + l.tile_gap * (n as f32 - 1.0);
        let x0 = (640.0 - total) * 0.5;
        let mut c = Canvas::new(total + fr * 2.0, l.tile_h + fr * 2.0, o.s);
        let mut asks = Vec::new();
        for (i, t) in v.tiles[..n].iter().enumerate() {
            let x = fr + i as f32 * (l.tile_w + l.tile_gap);
            let hovered = v.mine && Some(t.id) == hover && t.look != TL_STRUCK && t.look != TL_BANNED;
            let asked = v.asking == Some(t.id);
            let vis = ss::icon_visual(t.look, hovered, asked);
            if vis == ss::IconVisual::Hidden || t.look == TL_OUT {
                continue;
            }
            let lit = matches!(vis, ss::IconVisual::Hover | ss::IconVisual::Picked);
            let (edge, ew) = if lit { (l.tile_hover, l.tile_hover_w) } else { (l.tile_frame, l.tile_frame_w) };
            c.round_box(x - fr, fr - fr, l.tile_w + fr * 2.0, l.tile_h + fr * 2.0, 4.7, 0x0A0A0EFF, edge, ew);
            let struck = matches!(vis, ss::IconVisual::Struck | ss::IconVisual::Banned);
            let dark = if struck { l.struck_dark } else if t.look == TL_WON { 0.3 } else { 0.0 };
            if let Some(p) = melee_modhost::ui::stage_art::get(t.id, 0) {
                c.pic(&p, x, fr, l.tile_w, l.tile_h, 0.5, struck, dark);
            }
            if struck {
                let (name, col) = if t.by_me { (b.strip.me.as_str(), l.me_color) } else { (b.strip.opp.as_str(), l.opp_color) };
                let ns = plain(l, l.struck_name_size, 0xFFFFFFFF);
                // cut to the tile (agy rv56 #4: a long name ran into the next tile)
                let name = fit(f, name, &ns, l.tile_w - 12.0);
                let nw = measure(f, &name, &ns);
                let (ph, py) = (ns.size + 2.0, fr + l.tile_h - ns.size - 4.0);
                c.rect(x + 2.7, py, nw + 6.7, ph, col);
                c.text(f, &name, x + 6.0, py + 1.0, &ns);
            }
            if asked {
                let st = stamp(f, l, o.s, s(S::LockInQ), l.board_ask_size, l.stamp_top, l.stamp_bottom, 1.0);
                asks.push((st, x));
            }
        }
        o.put(c, Anchor::Screen, x0 - fr, l.tile_y - fr);
        // the board's LOCK IN? stamped over the asked tile
        for (st, x) in asks {
            let (w, h) = (st.w as f32 / o.s, st.h as f32 / o.s);
            o.put(st, Anchor::Screen, x0 - fr + x + (l.tile_w - w) * 0.5, l.tile_y + (l.tile_h - h) * 0.5);
        }
    }
    // the hovered stage's name, in the disc's own lettering (an open tile only)
    let open = |id: u16| v.tiles[..n].iter().any(|t| t.id == id && !matches!(t.look, TL_STRUCK | TL_BANNED | TL_OUT));
    if let Some(p) = hover.filter(|&id| v.mine && open(id)).and_then(|id| melee_modhost::ui::stage_art::get(id, 2)) {
        let (w, h) = (p.w as f32 * l.stage_name_scale, p.h as f32 * l.stage_name_scale);
        let mut c = Canvas::new(w, h, o.s);
        c.pic(&p, 0.0, 0.0, w, h, 0.5, false, 0.0);
        o.put(c, Anchor::Screen, (640.0 - w) * 0.5, l.stage_name_y);
    }
    // the prompt (my turn): the step's word; the question's (A) Yes (B) No while LOCK IN? is up
    if v.mine {
        let word = match b.step {
            melee_modes::tu::slippi_proc::PS_BAN => s(S::Ban),
            melee_modes::tu::slippi_proc::PS_PICK => s(S::Pick),
            _ => s(S::Strike),
        };
        let one = [(l.button_a, "A", word)];
        let two = [(l.button_a, "A", "Yes"), (l.button_b, "B", "No")];
        let items: &[(u32, &str, &str)] = if v.asking.is_some() { &two } else { &one };
        let w = buttons_w(f, l, l.prompt_size, items);
        let mut c = Canvas::new(w + 4.0, l.prompt_size * 1.4, o.s);
        buttons(&mut c, f, l, 2.0, l.prompt_size * 0.2, l.prompt_size, items);
        o.put(c, Anchor::Screen, (640.0 - w) * 0.5, l.prompt_y);
    }
}

/// `s` cut (whole characters) to fit `w`.
fn fit(f: &mut Font, s: &str, st: &TextStyle, w: f32) -> String {
    let mut t: String = s.to_string();
    while !t.is_empty() && measure(f, &t, st) > w {
        t.pop();
    }
    t
}

/// A stamp's canvas: the word tilted, its box's size.
fn stamp(f: &mut Font, l: &Look, s: f32, word: &str, size: f32, top: u32, bottom: u32, alpha: f32) -> Canvas {
    let mut st = heavy(l, size, top, bottom, l.stamp_outline, l.stamp_outline_w * size / 30.0);
    st.rot = l.stamp_angle;
    let w = measure(f, word, &st) + st.shear * size;
    let (sn, cs) = st.rot.to_radians().sin_cos();
    let (bw, bh) = (w * cs.abs() + size * sn.abs() + 6.0, w * sn.abs() + size * cs.abs() + 6.0);
    let mut c = Canvas::new(bw, bh, s);
    let a = |c: u32| (c & 0xFFFF_FF00) | (((c & 0xFF) as f32 * alpha) as u32);
    st.top = a(st.top);
    st.bottom = a(st.bottom);
    st.outline = a(st.outline);
    c.text(f, word, (bw - w) * 0.5, (bh - size) * 0.5, &st);
    c
}

/// A stamp's left in its door (layout rule: every stamp centred on the door's portrait window, `stamp_x` a nudge
/// from there), from the stamp canvas's own width.
pub(super) fn stamp_left(l: &Look, st: &Canvas) -> f32 {
    l.csp_x + (l.csp_w - st.w as f32 / st.s) * 0.5 + l.stamp_x
}

/// The tag plate's box in the door (and its word, centred).
fn tag_plate(c: &mut Canvas, f: &mut Font, l: &Look, x: f32, y: f32, w: f32, word: Option<&str>) {
    c.round_box(x, y, w, l.tag_h, 0.0, l.tag_fill, l.tag_edge, l.tag_edge_w);
    if let Some(word) = word {
        let ts = plain(l, l.tag_text_size, l.tag_text);
        let ww = measure(f, word, &ts);
        c.text(f, word, x + (w - ww) * 0.5, y + (l.tag_h - ts.size) * 0.5, &ts);
    }
}

/// Door 1: the opponent's door, our drawing in the door's place (the online select has one door): its ground, the
/// portrait of their fighter, the P2 mark, the tag plate with the fighter's name.
fn door1(f: &mut Font, l: &Look, s: f32, ck_ext: Option<u8>, dim: f32) -> Canvas {
    let mut c = Canvas::new(l.door_w, l.door_h, s);
    c.round_box(0.0, 0.0, l.door_w, l.door_h, 2.0, l.door1_fill, l.door1_edge, l.door1_edge_w);
    if let Some(ext) = ck_ext {
        if let Some(p) = melee_modhost::ui::fighter_art::get(super::cards::portrait_ck(ext), 1) {
            c.pic(&p, l.csp_x, l.csp_y, l.csp_w, l.csp_h, 0.2, false, 0.0);
        }
    }
    let ps = heavy(l, l.p2_size, l.p2_color, l.p2_color, 0, 0.0);
    c.text(f, "P2", 10.0, 6.7, &ps);
    let name = ck_ext.map(|e| melee_modes::tu::slippi_proc::fighter_name(e));
    tag_plate(&mut c, f, l, l.tag_x, l.tag_y, l.tag_w, name);
    if dim > 0.0 {
        c.dim(0.0, 0.0, l.door_w, l.door_h, dim);
    }
    c
}

/// Lock-in B (mockups 02 / 02b): my door lit gold with "LOCK IN?" and the tag row's "(A) Yes (B) No"; "LOCKED IN"
/// once locked (faded while pending); door 1 with the opponent's portrait, "LOCKED IN" on it once they lock.
fn css(o: &mut Out, f: &mut Font, l: &Look, d: &super::css::CssData, chars: [Option<u8>; 2], door: (Anchor, f32, f32)) {
    let (anchor, dx, dy) = door;
    let mine = ss::door_visual(d.view.stamps[0], true, d.view.asking);
    match mine {
        ss::DoorVisual::Asking | ss::DoorVisual::LockedIn { .. } => {
            let asking = mine == ss::DoorVisual::Asking;
            let mut c = Canvas::new(l.door_w, l.door_h, o.s);
            c.round_box(0.0, 0.0, l.door_w, l.door_h, 2.0, if asking { l.ask_tint } else { l.locked_tint }, 0, 0.0);
            o.put(c, anchor, dx, dy);
            let (word, top, bottom, alpha) = match mine {
                ss::DoorVisual::Asking => (s(S::LockInQ), l.stamp_top, l.stamp_bottom, 1.0),
                ss::DoorVisual::LockedIn { pending } => (s(S::LockedIn), l.stamp_locked_top, l.stamp_locked_bottom, if pending { l.pending_alpha } else { 1.0 }),
                _ => unreachable!(),
            };
            let st = stamp(f, l, o.s, word, l.stamp_size, top, bottom, alpha);
            let sx = stamp_left(l, &st);
            o.put(st, anchor, dx + sx, dy + l.stamp_y);
            if asking {
                // the tag row carries the question's buttons in the tag's own look
                let w = l.tag_w + l.tagrow_widen;
                let mut c = Canvas::new(w, l.tag_h, o.s);
                tag_plate(&mut c, f, l, 0.0, 0.0, w, None);
                let items = [(l.button_a, "A", "Yes"), (l.button_b, "B", "No")];
                let size = l.tag_text_size * 0.9;
                let bw = buttons_w(f, l, size, &items);
                buttons(&mut c, f, l, (w - bw) * 0.5, (l.tag_h - size) * 0.5, size, &items);
                o.put(c, anchor, dx + l.tag_x - l.tagrow_widen * 0.5, dy + l.tag_y);
            }
        }
        _ => {}
    }
    // door 1
    let c = door1(f, l, o.s, chars[1], 0.0);
    o.put(c, anchor, dx + l.door1_dx, dy);
    if let Stamp::Locked { pending } = d.view.stamps[1] {
        let st = stamp(f, l, o.s, s(S::LockedIn), l.opp_stamp_size, l.stamp_locked_top, l.stamp_locked_bottom, if pending { l.pending_alpha } else { 1.0 });
        let sx = stamp_left(l, &st);
        o.put(st, anchor, dx + l.door1_dx + sx, dy + l.stamp_y + l.opp_stamp_dy);
    }
}

/// The tiny plate (mockup 04): the black ground, "GAME n" in the select's title treatment, the round "a-b" badge;
/// "COUNTING GAME n…" under it while the last game is counted.
fn plate(o: &mut Out, f: &mut Font, l: &Look, d: &super::cards::CardData, white: &[u8]) {
    let ss::PlateVisual::Intro { game_no, score, counting } = ss::plate_visual(&d.card) else { return };
    o.solid(white, -200.0, -10.0, 1040.0, 500.0, l.plate_ground);
    let word = fill(S::Game, &game_no.to_string()).as_str().to_string();
    let ws = heavy(l, l.plate_word_size, l.plate_word_top, l.plate_word_bottom, l.plate_word_outline, l.plate_word_outline_w);
    let ww = measure(f, &word, &ws) + ws.shear * ws.size + l.plate_word_outline_w * 2.0;
    let r = l.badge_r;
    let total = ww + l.plate_gap + r * 2.0;
    let h = (r * 2.0).max(ws.size) + 4.0;
    let mut c = Canvas::new(total + 4.0, h, o.s);
    c.text(f, &word, 2.0 + l.plate_word_outline_w, (h - ws.size) * 0.5, &ws);
    let (bx, by) = (2.0 + ww + l.plate_gap + r, h * 0.5);
    c.disc(bx, by, r, l.badge_fill, l.badge_edge, l.badge_edge_w);
    let sc = format!("{}-{}", score[0], score[1]);
    let bs = heavy(l, l.badge_text_size, l.badge_text, l.badge_text, 0, 0.0);
    let sw = measure(f, &sc, &bs) + bs.shear * bs.size;
    c.text(f, &sc, bx - sw * 0.5, by - bs.size * 0.5, &bs);
    o.put(c, Anchor::Screen, (640.0 - total) * 0.5 - 2.0, l.plate_y);
    if counting {
        let line = fill(S::CountingGame, &game_no.to_string()).as_str().to_string();
        let ls = plain(l, l.counting_size, l.counting_color);
        let lw = measure(f, &line, &ls);
        let mut c = Canvas::new(lw + 4.0, ls.size + 2.0, o.s);
        c.text(f, &line, 2.0, 1.0, &ls);
        o.put(c, Anchor::Screen, (640.0 - lw) * 0.5 - 2.0, l.plate_y + h + 12.0);
    }
}

/// The set over (mockup 06): the winner's door lit with "WINNER", the loser's dimmed, the ribbon "<NAME> WINS a-b",
/// the A prompt.
fn over(o: &mut Out, f: &mut Font, l: &Look, d: &super::cards::CardData, chars: [Option<u8>; 2], door: (Anchor, f32, f32), on_css: bool) {
    let Card::Over { won: Some(won), score, .. } = d.card else { return };
    let (anchor, dx, dy) = door;
    // my door: the select's own on the CSS (its portrait is the game's); ours elsewhere
    if !on_css {
        let mut c = Canvas::new(l.door_w, l.door_h, o.s);
        c.round_box(0.0, 0.0, l.door_w, l.door_h, 2.0, 0x5A1414FF, 0xC85050FF, l.door1_edge_w);
        if let Some(p) = chars[0].and_then(|e| melee_modhost::ui::fighter_art::get(super::cards::portrait_ck(e), 1)) {
            c.pic(&p, l.csp_x, l.csp_y, l.csp_w, l.csp_h, 0.2, false, 0.0);
        }
        let name = chars[0].map(|e| melee_modes::tu::slippi_proc::fighter_name(e));
        tag_plate(&mut c, f, l, l.tag_x, l.tag_y, l.tag_w, name);
        o.put(c, anchor, dx, dy);
    }
    let mut c = Canvas::new(l.door_w, l.door_h, o.s);
    if won {
        c.round_box(0.0, 0.0, l.door_w, l.door_h, 2.0, l.winner_tint, 0, 0.0);
    } else {
        c.dim(0.0, 0.0, l.door_w, l.door_h, l.loser_dim);
    }
    o.put(c, anchor, dx, dy);
    let d1 = door1(f, l, o.s, chars[1], if won { l.loser_dim } else { 0.0 });
    o.put(d1, anchor, dx + l.door1_dx, dy);
    if !won {
        let mut c = Canvas::new(l.door_w, l.door_h, o.s);
        c.round_box(0.0, 0.0, l.door_w, l.door_h, 2.0, l.winner_tint, 0, 0.0);
        o.put(c, anchor, dx + l.door1_dx, dy);
    }
    let st = stamp(f, l, o.s, "WINNER", l.stamp_size, l.stamp_top, l.stamp_bottom, 1.0);
    let sx = stamp_left(l, &st);
    o.put(st, anchor, dx + if won { 0.0 } else { l.door1_dx } + sx, dy + l.stamp_y);
    let name = if won { d.strip.me.as_str() } else { d.strip.opp.as_str() };
    let word = format!("{}  {}-{}", fill(S::Wins, name).as_str(), score[0].max(score[1]), score[0].min(score[1]));
    let rib = ribbon(f, l, o.s, 640.0, l.over_ribbon_h, &word, None);
    o.put(rib, Anchor::Screen, 0.0, l.over_ribbon_y);
    let items = [(l.button_a, "A", s(S::Continue))];
    let w = buttons_w(f, l, l.prompt_size, &items);
    let mut c = Canvas::new(w + 4.0, l.prompt_size * 1.4, o.s);
    buttons(&mut c, f, l, 2.0, l.prompt_size * 0.2, l.prompt_size, &items);
    o.put(c, Anchor::Screen, l.over_prompt_x, l.over_prompt_y);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phases_parse() {
        assert_eq!(Phases::parse(None), Phases::ALL);
        assert_eq!(Phases::parse(Some("off")), Phases::NONE);
        assert_eq!(Phases::parse(Some("0")), Phases::NONE);
        assert_eq!(Phases::parse(Some("board,plate")), Phases { board: true, css: false, plate: true, over: false });
        assert!(!Phases::NONE.any());
    }
}
