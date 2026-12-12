//! The strike board (set-flow screens plan, Task 9): an opaque framed screen over the retail stage select in a guided
//! bracket set. The score strip, the turn banner, the large preview with the disc name plate, the strike log and one
//! row of the pool's tiles. Laid out on the 4:3 band (640x480) from the approved mockups 01-03
//! (menu/pipeline/setflow/setflow.py, authored at 1280x720 with the band at x 160..1120: band = (css - 160) * 2/3 in
//! x, css * 2/3 in y). Nothing here decides anything: it draws the view model (`setflow_view::board`), with the
//! question from `slippi_proc::BOARD_CONFIRM` and the cursor from `BOARD_HOVER`.
//!
//! Disc art (stage icons, previews, name plates) comes from `melee_modhost::ui::stage_art` at run time, uploaded to the
//! atlas once ([`super::ArtCache`]); where the disc has none: a flat frame with two letters and DISC ART.

use super::look::{self, LINE, LIVE, ME, ME_FACE, MUTED, RAISED, RULE, SHEAR, SLASH_DEG, STEEL, TEXT, TEXT2, THEM};
use super::motion::{self, Motion};
use melee_gx::ui::{self as gu, Atlas, AtlasRect};
use melee_modes::tu::setflow_opt::SHAKE_FRAMES;
use melee_modes::tu::setflow_strings::{fill, s, S};
use melee_modes::tu::setflow_view::{BoardView, SetLog, Strip, TileView, BY_ME, BY_ORG};
use melee_modes::tu::slippi_proc::{stage_name, PS_BAN, PS_PICK, PS_STRIKE, TL_BANNED, TL_CHOSEN, TL_OPEN, TL_STRUCK, TL_WON};
use melee_modhost::ui::cmd::{self, Batch, Pen, ALIGN_CENTER, ALIGN_LEFT, ALIGN_RIGHT, TEXT_BROADCAST, TEXT_TAG};

/// Everything the board draws this frame (the layer builds it each tick).
#[derive(Clone, Copy, Debug)]
pub struct BoardData {
    pub view: BoardView,
    pub strip: Strip,
    pub log: SetLog,
    /// The site's step (`PS_STRIKE` / `PS_BAN` / `PS_PICK`).
    pub step: u8,
    /// Frames since each tile (by `ONLINE_STAGES` slot) was struck or banned: the slash's slam.
    pub slash: [u16; 6],
    /// Logic ticks on the board (the waiting dots).
    pub frame: u32,
    /// The site played a timed-out turn ([`board_note`]): the note shows on the board, never on the select.
    pub note: Option<S>,
    /// A ladder set's stage pick (the site's stage rule): the picker's last win (`TL_WON`, Dave's stupid rule) is struck
    /// out like a struck stage. A bracket set's won-here tile keeps its own look.
    pub strike_won: bool,
}

/// The board's note (pure, tested; audit #10): the site played a timed-out strike, ban or pick, for the note's frames.
/// Only the board shows it (the select's plate never does).
pub fn board_note(p: &melee_modes::tu::slippi_proc::Proc) -> Option<S> {
    use melee_modes::tu::slippi_proc::{N_AUTO_BAN, N_AUTO_PICK, N_AUTO_STRIKE, N_PICK_DSR, N_PICK_FAILED, N_PICK_POOL, N_PICK_STALE, N_PICK_TURN};
    if p.note_frames == 0 {
        return None;
    }
    match p.note {
        N_AUTO_STRIKE => Some(S::TimeUpStrike),
        N_AUTO_BAN => Some(S::TimeUpBan),
        N_AUTO_PICK => Some(S::TimeUpPick),
        // a ladder set's pick the site refused (ladder_pick.rs)
        N_PICK_DSR => Some(S::PickDsr),
        N_PICK_TURN => Some(S::PickNotYourTurn),
        N_PICK_POOL => Some(S::PickNotInPool),
        N_PICK_STALE => Some(S::PickStale),
        N_PICK_FAILED => Some(S::PickNotSent),
        _ => None,
    }
}

/// The note's plate: red, over the preview's top left, under the turn banner.
fn note(b: &mut Batch, p: &Pen, a: &Atlas, k: S) {
    let w = s(k).to_uppercase();
    let size = 9.0;
    let tw = measure(a, TEXT_TAG, size, &w) + 16.0;
    plate(b, p, a, PV[0] + 10.0, PV[1] + 6.0, tw, 15.0, LIVE);
    text(b, p, a, PV[0] + 10.0 + tw * 0.5, PV[1] + 8.4, TEXT_TAG, size, 0xFFFFFFFF, ALIGN_CENTER, 0.0, &w);
}

// ---- the layout (band units) ------------------------------------------------------------------------------------

/// The large preview (`.pv`) and its name plate (`.np`).
const PV: [f32; 4] = [0.0, 118.7, 320.0, 180.0];
const NP: [f32; 4] = [10.7, 273.3, 200.0, 34.7];
/// The strike log (`.log`).
const LOG: [f32; 4] = [336.0, 118.7, 304.0, 180.0];
/// The tile row (`.row6`): top, height, gap.
const ROW_Y: f32 = 316.0;
const TILE_H: f32 = 124.0;
const TILE_GAP: f32 = 8.0;
/// The turn banner (`.tb`).
const TB: [f32; 4] = [8.0, 77.3, 624.0, 30.7];
/// The footer's middle line (`.foot`).
const FOOT_Y: f32 = 458.0;

fn role(face: i32, size: f32) -> i32 {
    face | ((size.round() as i32).clamp(1, 255) << 16)
}

pub(super) fn text(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, y: f32, face: i32, size: f32, rgba: u32, align: i32, max_w: f32, s: &str) {
    b.text(p, a, x, y, role(face, size), rgba, align, max_w, s);
}

pub(super) fn measure(a: &Atlas, face: i32, size: f32, s: &str) -> f32 {
    a.measure(s, cmd::style(role(face, size)))
}

/// A plate sheared as the mockups' `skewX(-14deg)` about its middle: `x` is its left side at half height.
pub(super) fn plate(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, y: f32, w: f32, h: f32, rgba: u32) {
    b.rect(p, a, x - SHEAR * h * 0.5, y, w, h, rgba, SHEAR);
}

/// A sheared plate with a word centred on it (Barlow, upper case as the mockups' `text-transform`).
pub(super) fn word_plate(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, y: f32, size: f32, pad: f32, bg: u32, fg: u32, word: &str) -> f32 {
    let w = measure(a, TEXT_BROADCAST, size, word) + pad * 2.0;
    let h = size * 1.25;
    plate(b, p, a, x, y, w, h, bg);
    text(b, p, a, x + w * 0.5, y + size * 0.14, TEXT_BROADCAST, size, fg, ALIGN_CENTER, 0.0, word);
    w
}

pub(super) fn with_alpha(rgba: u32, al: u32) -> u32 {
    (rgba & 0xFFFF_FF00) | (al.min(255) * (rgba & 0xFF) / 255)
}

fn mmss(secs: i16) -> String {
    let s = secs.max(0);
    format!("{}:{:02}", s / 60, s % 60)
}

/// The two letters of a stage with no disc art (the stage's name initials).
fn two_letters(id: u16) -> String {
    let n = stage_name(id);
    // the initials of the name's capitalised words ("Fountain of Dreams": FD)
    let mut it = n.split_whitespace().filter_map(|w| w.chars().next()).filter(|c| c.is_uppercase());
    let a = it.next().unwrap_or('?');
    let b = it.next().or_else(|| n.chars().nth(1)).unwrap_or('?');
    format!("{a}{b}").to_uppercase()
}

/// The tile gets the hover frame: never a struck, banned, won-here (or chosen) tile on my step (pure, tested).
pub fn hover_frame(t: &TileView, my_step: bool) -> bool {
    t.hover_me && (!my_step || t.look == TL_OPEN)
}

/// The large preview's disc name plate shows for the hovered stage: on my step only an open one (pure, tested).
pub fn preview_named(bv: &BoardView) -> bool {
    let Some(t) = bv.tiles[..bv.n].iter().find(|t| t.hover_me) else { return false };
    hover_frame(t, bv.mine)
}

// ---- the disc art -----------------------------------------------------------------------------------------------

/// A picture of the disc's at (x, y, w, h): cropped to fill (`cover`) or fitted inside, dimmed by `tint`. None drawn
/// when the disc has none: the caller draws the flat frame.
pub(super) fn art(b: &mut Batch, p: &Pen, r: AtlasRect, x: f32, y: f32, w: f32, h: f32, cover: bool, tint: u32) {
    let (pa, ta) = (r.w as f32 / r.h.max(1) as f32, w / h.max(1.0));
    if cover {
        let uv = if pa > ta {
            let k = (1.0 - ta / pa) * 0.5;
            [k, 0.0, 1.0 - k, 1.0]
        } else {
            let k = (1.0 - pa / ta) * 0.5;
            [0.0, k, 1.0, 1.0 - k]
        };
        b.tex(p, r, x, y, w, h, uv, tint);
    } else {
        let (fw, fh) = if pa > ta { (w, w / pa) } else { (h * pa, h) };
        b.tex(p, r, x + (w - fw) * 0.5, y + (h - fh) * 0.5, fw, fh, [0.0, 0.0, 1.0, 1.0], tint);
    }
}

/// Where the disc has no picture: a flat frame, the stage's two letters and DISC ART.
fn no_art(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, y: f32, w: f32, h: f32, id: u16, dim: bool) {
    flat_frame(b, p, a, x, y, w, h, &two_letters(id), dim);
}

/// The flat DISC ART frame with `letters` (two) where the disc has no picture.
pub(super) fn flat_frame(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, y: f32, w: f32, h: f32, letters: &str, dim: bool) {
    let al = if dim { 0x70 } else { 0xFF };
    b.shape(p, gu::SHAPE_BOX, x, y, w, h, 0.0, 0.7, 2.5, with_alpha(0x2D3137FF, al), with_alpha(0x6B7480FF, al));
    let big = (h * 0.34).clamp(10.0, 44.0);
    text(b, p, a, x + w * 0.5, y + h * 0.5 - big * 0.72, TEXT_BROADCAST, big, with_alpha(0xB9C0CCFF, al), ALIGN_CENTER, w - 4.0, letters);
    let lab = (big * 0.3).clamp(5.0, 9.0);
    let lw = measure(a, TEXT_TAG, lab, s(S::DiscArt)) + 5.0;
    let ly = y + h * 0.5 + big * 0.42;
    if ly + lab * 1.3 < y + h {
        b.rect(p, a, x + (w - lw) * 0.5, ly, lw, lab * 1.3, with_alpha(0x8A93A6FF, al), 0.0);
        text(b, p, a, x + w * 0.5, ly + lab * 0.1, TEXT_TAG, lab, with_alpha(0x0A0C0EFF, al), ALIGN_CENTER, 0.0, s(S::DiscArt));
    }
}

// ---- the pieces -------------------------------------------------------------------------------------------------

/// The opaque ground over the retail stage select, to the window's edges (wide windows reach past the band): the
/// mockups' `.cv` (a dark fall, an orange wash from the left, faint diagonal hatching).
pub(super) fn ground(b: &mut Batch, p: &Pen, a: &Atlas) {
    let (x0, x1, y0, y1) = (-720.0, 1360.0, -40.0, 520.0);
    b.rect(p, a, x0, y0, x1 - x0, y1 - y0, look::BG, 0.0);
    // linear-gradient(180deg, #14181e, --bg): strips fading down
    for k in 0..8 {
        let al = (0xFF * (8 - k) / 8) as u32;
        b.rect(p, a, x0, k as f32 * 60.0, x1 - x0, 60.0, with_alpha(0x14181EFF, al), 0.0);
    }
    // linear-gradient(100deg, rgba(255,90,54,.16), 0 at 34%): from the window's left edge
    for k in 0..10 {
        let al = (41 * (10 - k) / 10) as u32;
        b.rect(p, a, x0 + k as f32 * 64.0, y0, 64.0, y1 - y0, with_alpha(ME, al / 2), 0.0);
    }
    // repeating-linear-gradient(115deg, white .025 2px, 14px)
    let mut x = x0;
    while x < x1 {
        b.rect(p, a, x, y0, 1.33, y1 - y0, 0xFFFFFF06, -0.466);
        x += 9.33;
    }
}

/// The score strip (`.ss`): the meta plate, the two name plates with YOU / OPPONENT, the score with its cut.
pub(super) fn strip(b: &mut Batch, p: &Pen, a: &Atlas, st: &Strip) {
    let mut meta = String::new();
    if !st.head_event.is_empty() {
        meta.push_str(st.head_event.as_str());
        meta.push_str(" \u{B7} ");
    }
    if st.best_of > 0 {
        meta.push_str(fill(S::BestOf, &st.best_of.to_string()).as_str());
        meta.push_str(" \u{B7} ");
    }
    meta.push_str(fill(S::Game, &st.game_no.to_string()).as_str());
    let mw = measure(a, TEXT_BROADCAST, 13.0, &meta) + 24.0;
    plate(b, p, a, 320.0 - mw * 0.5, 9.3, mw, 19.3, STEEL);
    text(b, p, a, 320.0, 11.3, TEXT_BROADCAST, 13.0, TEXT, ALIGN_CENTER, 0.0, &meta);
    // the name plates (`.sd .pl`, 30px): mine ends at the centre column, theirs starts after it
    let name = |n: &str| melee_modes::tu::setflow_view::fit_name(n, 14, "\u{2026}").as_str().to_uppercase();
    let (me, opp) = (name(st.me.as_str()), name(st.opp.as_str()));
    let size = 21.0;
    let mw = measure(a, TEXT_BROADCAST, size, &me) + 32.0;
    let ow = measure(a, TEXT_BROADCAST, size, &opp) + 32.0;
    // a soft orange glow under mine (`box-shadow: 0 8px 30px rgba(255,90,54,.35)`)
    b.shape(p, gu::SHAPE_GLOW, 253.3 - mw, 34.0, mw, 26.7, 2.0, 0.0, 12.0, with_alpha(ME, 0x50), 0);
    plate(b, p, a, 253.3 - mw, 29.3, mw, 26.7, ME);
    text(b, p, a, 253.3 - mw * 0.5, 31.7, TEXT_BROADCAST, size, 0xFFFFFFFF, ALIGN_CENTER, 0.0, &me);
    plate(b, p, a, 386.7, 29.3, ow, 26.7, THEM);
    text(b, p, a, 386.7 + ow * 0.5, 31.7, TEXT_BROADCAST, size, look::BG, ALIGN_CENTER, 0.0, &opp);
    text(b, p, a, 246.0, 59.3, TEXT_TAG, 8.0, MUTED, ALIGN_RIGHT, 0.0, s(S::You));
    text(b, p, a, 393.3, 59.3, TEXT_TAG, 8.0, MUTED, ALIGN_LEFT, 0.0, s(S::Opponent));
    // the score: the leader's digit solid with its shadow, a trailing or level-at-0 one hollow (`.m` / `.t` / `.z`)
    let [m, t] = st.score;
    let digit = |b: &mut Batch, x: f32, v: u8, solid: bool, shadow: u32| {
        let s = v.to_string();
        if solid {
            text(b, p, a, x, 36.0, TEXT_BROADCAST, 46.0, shadow, ALIGN_CENTER, 0.0, &s);
            text(b, p, a, x, 33.3, TEXT_BROADCAST, 46.0, TEXT, ALIGN_CENTER, 0.0, &s);
        } else {
            let mut q = *p;
            q.outline = (1.4, 0xE9EDF566);
            text(b, &q, a, x, 33.3, TEXT_BROADCAST, 46.0, 0x111419FF, ALIGN_CENTER, 0.0, &s);
        }
    };
    let level0 = m == 0 && t == 0;
    digit(b, 299.0, m, !level0 && m >= t, ME_FACE);
    digit(b, 347.6, t, !level0 && t >= m, 0x4A5262FF);
    b.shape(p, gu::SHAPE_GLOW, 318.3, 34.0, 3.4, 34.7, 1.0, 0.0, 8.0, with_alpha(ME, 0x80), 0);
    plate(b, p, a, 318.3, 34.0, 3.4, 34.7, ME);
}

/// The turn banner (`.tb`): coral on my step, bone-on-dark on theirs; the step's words, what is left, the clock.
fn banner(b: &mut Batch, p: &Pen, a: &Atlas, d: &BoardData, opp: &str) {
    let bv = &d.view;
    let [x, y, w, h] = TB;
    let x = x - SHEAR * h * 0.5;
    if bv.mine {
        b.shape(p, gu::SHAPE_GLOW, x + 20.0, y + 6.0, w - 40.0, h, 2.0, 0.0, 16.0, with_alpha(ME, 0x40), 0);
        // linear-gradient(90deg, --me 0%, --me 55%, --me-face 100%): the right part in strips
        let solid = w * 0.55;
        b.rect(p, a, x, y, solid, h, ME, SHEAR);
        let n = 24;
        let sw = (w - solid) / n as f32;
        for k in 0..n {
            let u = (k as f32 + 0.5) / n as f32;
            let mix = |c0: u32, c1: u32, sh: u32| (((c0 >> sh) & 0xFF) as f32 * (1.0 - u) + ((c1 >> sh) & 0xFF) as f32 * u) as u32;
            let c = (mix(ME, ME_FACE, 24) << 24) | (mix(ME, ME_FACE, 16) << 16) | (mix(ME, ME_FACE, 8) << 8) | 0xFF;
            b.rect(p, a, x + solid + sw * k as f32, y, sw, h, c, SHEAR);
        }
    } else {
        b.rect(p, a, x, y, w, h, LINE, SHEAR);
        b.rect(p, a, x + 0.7, y + 0.7, w - 1.4, h - 1.4, 0x191D23FF, SHEAR);
    }
    let fg = if bv.mine { 0xFFFFFFFF } else { TEXT2 };
    // the words: mine alone; theirs after their name plate (their ban: WAITING FOR {name})
    let lx = 28.0;
    let size = 21.0;
    let ty = y + (h - size * 1.05) * 0.5;
    let words = |k: S| s(k).to_uppercase();
    match bv.turn {
        S::IsStriking | S::PickingNow if !bv.mine => {
            let pw = word_plate(b, p, a, lx, y + 5.3, 16.0, 9.3, THEM, look::BG, &opp.to_uppercase());
            text(b, p, a, lx + pw + 9.3, ty, TEXT_BROADCAST, size, fg, ALIGN_LEFT, 0.0, &words(bv.turn));
        }
        S::WaitingFor => text(b, p, a, lx, ty, TEXT_BROADCAST, size, fg, ALIGN_LEFT, 0.0, &fill(S::WaitingFor, &opp.to_uppercase()).as_str().to_uppercase()),
        k => text(b, p, a, lx, ty, TEXT_BROADCAST, size, fg, ALIGN_LEFT, 0.0, &words(k)),
    }
    // the right: what is left (a counterpick in game 2+), then the clock
    let clock = if bv.time_up { Some(mmss(0)) } else if bv.secs >= 0 { Some(mmss(bv.secs)) } else { None };
    let rx = TB[0] + TB[2] - 20.0;
    let mut cx = rx;
    if let Some(c) = &clock {
        let cc = if bv.time_up { LIVE } else if bv.mine { 0xFFFFFFFF } else { TEXT };
        text(b, p, a, rx, y + 6.7, TEXT_TAG, 16.0, cc, ALIGN_RIGHT, 0.0, c);
        cx = rx - measure(a, TEXT_TAG, 16.0, c) - 14.7;
    }
    let left = if bv.game_no >= 2 { s(S::Counterpick).to_string() } else { fill(S::Left, &bv.left.to_string()).as_str().to_string() };
    text(b, p, a, cx, y + 9.3, TEXT_TAG, 12.0, fg, ALIGN_RIGHT, 0.0, &left);
}

/// The large preview of the hovered stage and its disc name plate.
fn preview(b: &mut Batch, p: &Pen, a: &mut Atlas, cache: &mut super::ArtCache, bv: &BoardView) {
    let [x, y, w, h] = PV;
    let id = bv.hovered;
    b.rect(p, a, x, y, w, h, 0x14181DFF, 0.0);
    if id == 0 {
        return;
    }
    match cache.stage(a, id, 1) {
        // the disc's preview is a shape, not a photo: whole, centred (a crop cut it)
        Some(r) => art(b, p, r, x + 8.0, y + 6.0, w - 16.0, h - 12.0, false, 0xFFFFFFFF),
        None => no_art(b, p, a, x, y, w, h, id, false),
    }
    if !preview_named(bv) {
        return;
    }
    let [nx, ny, nw, nh] = NP;
    match cache.stage(a, id, 2) {
        Some(r) => {
            b.rect(p, a, nx, ny, nw, nh, 0x0A0C0EB0, 0.0);
            art(b, p, r, nx + 4.0, ny + 3.0, nw - 8.0, nh - 6.0, false, 0xFFFFFFFF);
        }
        None => no_art(b, p, a, nx, ny, nw, nh, id, false),
    }
}

/// The strike log (`.log`): its head, the order pips (1-2-1 / ban-pick), one row per strike or ban (`SetLog` order;
/// pool order when the order is not known), and the step on now.
fn log_panel(b: &mut Batch, p: &Pen, a: &Atlas, d: &BoardData, me: &str, opp: &str) {
    let bv = &d.view;
    let [x, y, w, h] = LOG;
    b.shape(p, gu::SHAPE_BOX, x, y, w, h, 4.0, 0.7, 0.0, RAISED, RULE);
    let (px, py) = (x + 13.3, y + 10.7);
    let g2 = bv.game_no >= 2;
    let head = if g2 { fill(S::Game, &bv.game_no.to_string()).as_str().to_string() } else { s(S::Strikes).to_string() };
    text(b, p, a, px, py, TEXT_TAG, 8.0, MUTED, ALIGN_LEFT, 0.0, &head);
    // a ladder set's stage rule has no ban: the loser's pick alone (one pip)
    let pattern = if d.strike_won { s(S::Pick).to_string() } else if g2 { s(S::BanPick).to_string() } else { s(S::StrikeOrder).to_string() };
    text(b, p, a, x + w - 13.3, py, TEXT_TAG, 8.0, MUTED, ALIGN_RIGHT, 0.0, &pattern);
    // the pips: each logged move solid in its player's colour, the step on now outlined, the rest steel
    let n = (bv.log_n as usize).min(bv.log.len());
    let total = (if d.strike_won { 1 } else if g2 { 2 } else { 4 }).max(n + bv.left.max(1) as usize).min(12);
    let turn_c = if bv.mine { ME } else { THEM };
    for k in 0..total {
        let (pxk, pyk, pw, ph) = (px + k as f32 * 21.3, py + 14.7, 17.3, 6.7);
        if k < n {
            let c = match bv.log[k].1 {
                BY_ME => ME,
                BY_ORG => STEEL,
                _ => THEM,
            };
            plate(b, p, a, pxk, pyk, pw, ph, c);
        } else if k == n {
            plate(b, p, a, pxk, pyk, pw, ph, turn_c);
            plate(b, p, a, pxk + 1.3, pyk + 1.3, pw - 2.6, ph - 2.6, RAISED);
        } else {
            plate(b, p, a, pxk, pyk, pw, ph, with_alpha(if k < n + bv.left as usize { turn_c } else { STEEL }, 0x90));
        }
    }
    // the rows (`.log li`): number, the player's plate, the words
    let mut row = 0usize;
    let ry = |r: usize| py + 33.3 + r as f32 * 20.7;
    let who_plate = |b: &mut Batch, r: usize, mine: bool| {
        let (bg, fg, name) = if mine { (ME, 0xFFFFFFFF, me) } else { (THEM, look::BG, opp) };
        let yy = ry(r);
        plate(b, p, a, px + 21.3, yy, 73.3, 14.7, bg);
        let nm = melee_modes::tu::setflow_view::fit_name(name, 10, "\u{2026}").as_str().to_uppercase();
        text(b, p, a, px + 21.3 + 36.7, yy + 1.6, TEXT_BROADCAST, 11.0, fg, ALIGN_CENTER, 70.0, &nm);
    };
    let words_x = px + 21.3 + 73.3 + 8.0;
    let words_w = x + w - 10.0 - words_x;
    if g2 {
        // the last game: its winner bans (they won), the loser picks
        if let Some(stage) = d.log.games.get(bv.game_no as usize - 2).copied().flatten() {
            let won_mine = (d.step == PS_BAN) == bv.mine;
            text(b, p, a, px, ry(row) + 3.3, TEXT_TAG, 8.0, MUTED, ALIGN_LEFT, 0.0, fill(S::GameShort, &(bv.game_no - 1).to_string()).as_str());
            who_plate(b, row, won_mine);
            let wds = fill(S::Won, &stage_name(stage).to_uppercase()).as_str().to_uppercase();
            text(b, p, a, words_x, ry(row), TEXT_BROADCAST, 14.0, TEXT2, ALIGN_LEFT, words_w, &wds);
            row += 1;
        }
    }
    for k in 0..n {
        if row >= 6 {
            break;
        }
        let (id, who, kind) = bv.log[k];
        text(b, p, a, px + 2.0, ry(row) + 3.3, TEXT_TAG, 8.0, MUTED, ALIGN_LEFT, 0.0, &(k + 1).to_string());
        who_plate(b, row, who == BY_ME);
        let wds = if kind == PS_BAN { fill(S::Banned, stage_name(id)).as_str().to_uppercase() } else { stage_name(id).to_uppercase() };
        text(b, p, a, words_x, ry(row), TEXT_BROADCAST, 14.0, TEXT2, ALIGN_LEFT, words_w, &wds);
        row += 1;
    }
    if row < 6 {
        text(b, p, a, px + 2.0, ry(row) + 3.3, TEXT_TAG, 8.0, MUTED, ALIGN_LEFT, 0.0, &(n + 1).to_string());
        who_plate(b, row, bv.mine);
        let now = match d.step {
            PS_PICK => s(S::PickingNow),
            PS_BAN => s(S::Ban),
            _ => s(S::StrikingNow),
        };
        let c = if bv.mine { ME } else { TEXT };
        text(b, p, a, words_x, ry(row), TEXT_BROADCAST, 14.0, c, ALIGN_LEFT, words_w, &now.to_uppercase());
    }
}

/// The tile row (`.row6`): one tile per stage of the pool.
fn tiles(b: &mut Batch, p: &mut Pen, a: &mut Atlas, cache: &mut super::ArtCache, d: &BoardData) {
    let bv = &d.view;
    let n = bv.n.max(1);
    let tw = (640.0 - TILE_GAP * (n as f32 - 1.0)) / n as f32;
    for (i, t) in bv.tiles[..bv.n].iter().enumerate() {
        let hov = hover_frame(t, bv.mine);
        let out = matches!(t.look, TL_STRUCK | TL_BANNED) || d.strike_won && t.look == TL_WON;
        let dim = out || t.look == TL_WON;
        let act = bv.mine && t.look == TL_OPEN;
        let shake = if t.shake > 0 { motion::shake_dx(SHAKE_FRAMES.saturating_sub(t.shake)) } else { 0.0 };
        let x = i as f32 * (tw + TILE_GAP) + shake;
        let y = ROW_Y - if hov { 4.0 } else { 0.0 };
        let ring = if bv.mine { ME } else { THEM };
        if hov {
            b.shape(p, gu::SHAPE_GLOW, x + 4.0, y + 8.0, tw - 8.0, TILE_H - 4.0, 4.0, 0.0, 14.0, with_alpha(ring, if bv.mine { 0x4C } else { 0x1E }), 0);
        }
        let edge = if act { with_alpha(ME, 0x73) } else { RULE };
        b.shape(p, gu::SHAPE_BOX, x, y, tw, TILE_H, 4.0, 0.7, 0.0, 0x13171CFF, edge);
        p.push_clip(x, y, tw, TILE_H);
        // the icon
        let (ix, iy, iw, ih) = (x + 6.7, y + 6.7, tw - 13.3, 69.3);
        let tint = if out { 0x6B6B6BFF } else if dim { 0x8C8C8CFF } else { 0xFFFFFFFF };
        match cache.stage(a, t.id, 0) {
            Some(r) => art(b, p, r, ix, iy, iw, ih, true, tint),
            None => no_art(b, p, a, ix, iy, iw, ih, t.id, dim),
        }
        // the name, on two lines where one is too narrow
        let name = stage_name(t.id).to_uppercase();
        let nc = if dim { TEXT2 } else { TEXT };
        let (size, maxw) = (14.0, tw - 13.3);
        let lines: Vec<String> = if measure(a, TEXT_BROADCAST, size, &name) <= maxw {
            vec![name]
        } else {
            let words: Vec<&str> = name.split(' ').collect();
            let mut cut = words.len() - 1;
            while cut > 1 && measure(a, TEXT_BROADCAST, size, &words[..cut].join(" ")) > maxw {
                cut -= 1;
            }
            vec![words[..cut].join(" "), words[cut..].join(" ")]
        };
        let base = y + TILE_H - 9.3 - size;
        for (k, l) in lines.iter().rev().enumerate() {
            text(b, p, a, x + 8.0, base - k as f32 * size * 0.95, TEXT_BROADCAST, size, nc, ALIGN_LEFT, maxw, l);
        }
        // the bottom bar (`::after`)
        let bh = if hov { 4.7 } else { 2.7 };
        let bc = if hov { ring } else if act { ME } else { STEEL };
        b.rect(p, a, x, y + TILE_H - bh, tw, bh, bc, 0.0);
        // the slash: slams on (Motion::Slash) when the tile is struck or banned; faint on the asked tile
        let slot = melee_modes::tu::slippi_css::ONLINE_STAGES.iter().position(|&s| s == t.id).unwrap_or(0);
        let asked = bv.asking == Some(t.id);
        if out || asked {
            let e = if out { motion::ease(Motion::Slash, d.slash[slot]) } else { 1.0 };
            let (sw, full) = (8.0, TILE_H * 1.28);
            let sh = full * e;
            let (cx, cy) = (x + tw * 0.5, y + TILE_H * 0.5);
            let mut q = *p;
            q.rot = SLASH_DEG.to_radians();
            q.piv = [cx, cy];
            let al = if !out { 0x50 } else if t.pending { 0xA0 } else { 0xFF };
            if out && !t.pending {
                b.shape(&q, gu::SHAPE_GLOW, cx - sw * 0.5, cy - full * 0.5, sw, sh, 2.0, 0.0, 10.0, with_alpha(LIVE, 0x8C), 0);
            }
            b.rect(&q, a, cx - sw * 0.5, cy - full * 0.5, sw, sh, with_alpha(LIVE, al), 0.0);
        }
        p.pop_clip();
        // who struck it (`.by`), BAN on a ban, WON HERE on the last game's stage
        let (bx, by) = (x + 5.3, y + 8.0);
        match t.look {
            TL_STRUCK | TL_BANNED => {
                let (bg, fg) = if t.by_org { (STEEL, TEXT) } else if t.by_me { (ME, 0xFFFFFFFF) } else { (THEM, look::BG) };
                let word = if t.look == TL_BANNED {
                    s(S::Ban).to_string()
                } else if t.by_org {
                    s(S::Strike).to_string()
                } else if t.by_me {
                    melee_modes::tu::setflow_view::fit_name(d.strip.me.as_str(), 10, "\u{2026}").as_str().to_uppercase()
                } else {
                    melee_modes::tu::setflow_view::fit_name(d.strip.opp.as_str(), 10, "\u{2026}").as_str().to_uppercase()
                };
                let (bg, fg) = if t.pending { (with_alpha(bg, 0xA0), with_alpha(fg, 0xC0)) } else { (bg, fg) };
                let pw = word_plate(b, p, a, bx, by, 11.0, 6.7, bg, fg, &word);
                if t.pending {
                    // the pending mark: three dots after the plate until the site answers
                    for k in 0..3u32 {
                        let on = (d.frame / 10) % 3 == k;
                        plate(b, p, a, bx + pw + 4.0 + k as f32 * 5.0, by + 9.0, 3.3, 3.3, with_alpha(TEXT, if on { 0xFF } else { 0x55 }));
                    }
                }
            }
            TL_WON => {
                let w = measure(a, TEXT_BROADCAST, 11.0, s(S::WonHere)) + 13.3;
                plate(b, p, a, bx, by, w, 13.8, LINE);
                plate(b, p, a, bx + 0.7, by + 0.7, w - 1.4, 12.4, 0x161A20FF);
                text(b, p, a, bx + w * 0.5, by + 1.5, TEXT_BROADCAST, 11.0, TEXT2, ALIGN_CENTER, 0.0, s(S::WonHere));
            }
            TL_CHOSEN => b.shape(p, gu::SHAPE_BOX, x - 1.0, y - 1.0, tw + 2.0, TILE_H + 2.0, 5.0, 2.0, 0.0, 0, THEM),
            _ => {}
        }
        if hov {
            b.shape(p, gu::SHAPE_BOX, x, y, tw, TILE_H, 4.0, if bv.mine { 2.0 } else { 1.4 }, 0.0, 0, if bv.mine { ME } else { with_alpha(THEM, 0x99) });
        }
        if asked {
            lock_in_plate(b, p, a, x, y, tw);
        }
    }
}

/// The question on the asked tile: LOCK IN? with (A) confirm and (B) back.
pub(super) fn lock_in_plate(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, y: f32, tw: f32) {
    let (py, ph) = (y + 22.0, 62.0);
    b.shape(p, gu::SHAPE_BOX, x + 3.0, py, tw - 6.0, ph, 3.0, 0.7, 0.0, 0x0A0C0EE8, with_alpha(ME, 0x99));
    let q = s(S::LockInQ);
    let qw = measure(a, TEXT_BROADCAST, 15.0, q) + 14.0;
    plate(b, p, a, x + (tw - qw) * 0.5, py + 6.0, qw, 19.0, ME);
    text(b, p, a, x + tw * 0.5, py + 7.6, TEXT_BROADCAST, 15.0, 0xFFFFFFFF, ALIGN_CENTER, 0.0, q);
    let row = |b: &mut Batch, yy: f32, key: &str, word: &str| {
        let ww = measure(a, TEXT_TAG, 8.0, word);
        let total = 11.0 + 4.0 + ww;
        let x0 = x + (tw - total) * 0.5;
        key_cap(b, p, a, x0, yy, 11.0, key);
        text(b, p, a, x0 + 15.0, yy + 1.4, TEXT_TAG, 8.0, TEXT, ALIGN_LEFT, 0.0, word);
    };
    row(b, py + 31.0, "A", s(S::Confirm));
    row(b, py + 45.0, "B", s(S::Back));
}

/// A round key cap with the button's letter (`.btn`).
pub(super) fn key_cap(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, y: f32, d: f32, key: &str) {
    b.shape(p, gu::SHAPE_BOX, x, y, d, d, d * 0.5, 1.0, 0.0, 0, TEXT2);
    text(b, p, a, x + d * 0.5, y + d * 0.16, TEXT_TAG, d * 0.62, TEXT, ALIGN_CENTER, 0.0, key);
}

/// The footer (`.foot`): the button for my step, or the wait for theirs.
fn footer(b: &mut Batch, p: &Pen, a: &Atlas, d: &BoardData, opp: &str) {
    let bv = &d.view;
    let size = 9.0;
    let items: Vec<(Option<&str>, String)> = if bv.mine && bv.asking.is_some() {
        vec![(Some("A"), s(S::Confirm).to_uppercase()), (Some("B"), s(S::Back).to_uppercase())]
    } else if bv.mine {
        let w = match d.step {
            PS_BAN => S::Ban,
            PS_PICK => S::Pick,
            _ => S::Strike,
        };
        vec![(Some("A"), s(w).to_string())]
    } else {
        vec![(None, fill(S::WaitingFor, &opp.to_uppercase()).as_str().to_uppercase())]
    };
    let cap = 16.0;
    let widths: Vec<f32> = items.iter().map(|(k, w)| measure(a, TEXT_TAG, size, w) + if k.is_some() { cap + 5.3 } else { 18.0 }).collect();
    let total: f32 = widths.iter().sum::<f32>() + 20.0 * (items.len() as f32 - 1.0);
    let mut x = 320.0 - total * 0.5;
    for ((k, w), ww) in items.iter().zip(&widths) {
        match k {
            Some(k) => {
                key_cap(b, p, a, x, FOOT_Y - cap * 0.5, cap, k);
                text(b, p, a, x + cap + 5.3, FOOT_Y - size * 0.62, TEXT_TAG, size, TEXT2, ALIGN_LEFT, 0.0, w);
            }
            None => {
                text(b, p, a, x, FOOT_Y - size * 0.62, TEXT_TAG, size, TEXT2, ALIGN_LEFT, 0.0, w);
                let dx = x + ww - 14.0;
                for k in 0..3u32 {
                    let lead = (d.frame / 12) % 3;
                    let al = match (k + 3 - lead) % 3 {
                        0 => 0xFF,
                        1 => 0xA6,
                        _ => 0x59,
                    };
                    plate(b, p, a, dx + k as f32 * 5.3, FOOT_Y - 2.0, 4.0, 4.0, with_alpha(TEXT2, al));
                }
            }
        }
        x += ww + 20.0;
    }
}

/// The whole board, into `b` (band space, layer MENU).
pub fn draw(b: &mut Batch, p: &mut Pen, a: &mut Atlas, cache: &mut super::ArtCache, d: &BoardData) {
    let opp = d.strip.opp.as_str().to_string();
    let me = d.strip.me.as_str().to_string();
    ground(b, p, a);
    strip(b, p, a, &d.strip);
    banner(b, p, a, d, &opp);
    preview(b, p, a, cache, &d.view);
    if let Some(k) = d.note {
        note(b, p, a, k);
    }
    log_panel(b, p, a, d, &me, &opp);
    tiles(b, p, a, cache, d);
    footer(b, p, a, d, &opp);
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_modes::tu::slippi_proc::TL_OPEN;

    fn view(looks: [u8; 6], hover: usize, mine: bool) -> BoardView {
        let mut tiles = [TileView::default(); 6];
        for (i, t) in tiles.iter_mut().enumerate() {
            *t = TileView { id: melee_modes::tu::slippi_css::ONLINE_STAGES[i], look: looks[i], hover_me: i == hover, ..TileView::default() };
        }
        BoardView {
            mine,
            turn: S::YourStrike,
            left: 1,
            secs: 24,
            tiles,
            n: 6,
            log: [(0, 0, 0); 12],
            log_n: 0,
            hovered: tiles[hover].id,
            game_no: 1,
            missed: [0; 2],
            time_up: false,
            asking: None,
        }
    }

    /// Task 9: a struck, banned or won-here tile never gets the hover frame or the preview's name plate on my step;
    /// off my step I can look at any.
    #[test]
    fn closed_tile_never_hovered_on_my_step() {
        for look in [TL_STRUCK, TL_BANNED, TL_WON, TL_CHOSEN] {
            let v = view([TL_OPEN, look, TL_OPEN, TL_OPEN, TL_OPEN, TL_OPEN], 1, true);
            assert!(!hover_frame(&v.tiles[1], true), "look {look}");
            assert!(!preview_named(&v), "look {look}");
            let theirs = view([TL_OPEN, look, TL_OPEN, TL_OPEN, TL_OPEN, TL_OPEN], 1, false);
            assert!(hover_frame(&theirs.tiles[1], false));
        }
        let v = view([TL_OPEN; 6], 3, true);
        assert!(hover_frame(&v.tiles[3], true) && preview_named(&v));
        assert!(!hover_frame(&v.tiles[2], true), "only the hovered tile");
    }

    #[test]
    fn two_letters_of_a_stage() {
        assert_eq!(two_letters(0x1F), "BA");
        assert_eq!(two_letters(0x20), "FD");
        assert_eq!(two_letters(0x02), "FD");
    }
}
