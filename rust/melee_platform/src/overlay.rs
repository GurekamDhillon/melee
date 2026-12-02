//! The in-game HUD overlay: fps, frame time, sim rate, and what the game adds (netplay: ping, input delay,
//! rollbacks, health; offline: the practice input delay). Toggled with F3, on at start with `overlay=1` in
//! settings.cfg / `MELEE_OVERLAY=1`.
//!
//! Render-only by construction: the text is laid out here and drawn by melee_gx's renderer over the swapchain image
//! after the EFB blit ([`melee_gx::render::Renderer::overlay_to`]). It never enters the GX shim, a draw list, the EFB
//! or anything the simulation reads, so frames, hashes and replays are the same with it on or off.
use melee_gx::render::OverlayQuad;

/// A line of overlay text and its colour.
pub type Line = (String, [u8; 4]);

pub const WHITE: [u8; 4] = [235, 238, 245, 255];
pub const DIM: [u8; 4] = [150, 156, 170, 255];
pub const GOOD: [u8; 4] = [110, 225, 135, 255];
pub const WARN: [u8; 4] = [250, 205, 80, 255];
pub const BAD: [u8; 4] = [245, 95, 80, 255];

// The lines live in the Presenter (`Presenter::hud`, handed over through `Game::set_hud`), never in a static: a
// rollback run's snapshots restore the program's statics, which would bring back a freed Vec.

/// The overlay's quads for a `tw` x `th` target. Top-left panel; the glyph scale follows the target height (one
/// 8x8 cell per 480 lines, at least 1).

pub fn layout(lines: &[Line], _tw: u32, th: u32) -> Vec<OverlayQuad> {
    let s = ((th as f32 / 480.0).round()).max(1.0);
    let (pad, lh) = (4.0 * s, 10.0 * s);
    let cols = lines.iter().map(|l| l.0.chars().count()).max().unwrap_or(0) as f32;
    let mut out = vec![OverlayQuad { x: 6.0 * s, y: 6.0 * s, w: cols * 8.0 * s + 2.0 * pad, h: lines.len() as f32 * lh + 2.0 * pad - 2.0 * s, c: [0, 0, 0, 150] }];
    for (i, (text, c)) in lines.iter().enumerate() {
        text_quads(&mut out, text, 6.0 * s + pad, 6.0 * s + pad + i as f32 * lh, s, *c);
    }
    out
}

/// One line of 8x8 text at (x0, y0), scale `s`.
fn text_quads(out: &mut Vec<OverlayQuad>, text: &str, x0: f32, y0: f32, s: f32, c: [u8; 4]) {
    for (k, ch) in text.chars().enumerate() {
        let glyph = font8x8::UnicodeFonts::get(&font8x8::BASIC_FONTS, if ch.is_ascii() { ch } else { '?' }).unwrap_or([0; 8]);
        let cx = x0 + k as f32 * 8.0 * s;
        for (row, bits) in glyph.iter().enumerate() {
            // runs of lit pixels in a row (bit 0 is the leftmost column) as one rectangle
            let mut col = 0;
            while col < 8 {
                if bits >> col & 1 == 1 {
                    let start = col;
                    while col < 8 && bits >> col & 1 == 1 {
                        col += 1;
                    }
                    out.push(OverlayQuad { x: cx + start as f32 * s, y: y0 + row as f32 * s, w: (col - start) as f32 * s, h: s, c });
                } else {
                    col += 1;
                }
            }
        }
    }
}

/// The frame profiler's readout (MELEE_PROFILE_OVERLAY=1): a graph of the last presented-frame intervals and the
/// hitch count, top right. Render-only, like the rest of the overlay.
pub fn profile_readout(out: &mut Vec<OverlayQuad>, tw: u32, th: u32) {
    let Some(r) = melee_core::frameprof::readout() else { return };
    let s = ((th as f32 / 720.0).round()).max(1.0);
    let n = r.intervals.len() as f32;
    let (gw, gh) = (n * s, 64.0 * s);
    let (pad, lh) = (4.0 * s, 10.0 * s);
    let pw = gw.max(36.0 * 8.0 * s);
    let x0 = tw as f32 - pw - 2.0 * pad - 6.0 * s;
    let y0 = 6.0 * s;
    out.push(OverlayQuad { x: x0, y: y0, w: pw + 2.0 * pad, h: gh + 2.0 * lh + 2.0 * pad, c: [0, 0, 0, 160] });
    let exp = r.expected_us.max(1000) as f32;
    // the graph spans 0 .. 3x the expected interval (at least 33.3 ms); bars past the top are clipped
    let top = (3.0 * exp).max(33_333.0);
    let gy = y0 + pad + 2.0 * lh;
    for (k, &us) in r.intervals.iter().enumerate() {
        if us == 0 {
            continue;
        }
        let h = (us as f32 / top).min(1.0) * gh;
        let c = if us as f32 > 1.5 * exp && us >= 25_000 { BAD } else if us as f32 > 1.5 * exp { WARN } else { GOOD };
        out.push(OverlayQuad { x: x0 + pad + k as f32 * s, y: gy + gh - h, w: s, h: h.max(s), c });
    }
    // the expected interval and 16.7 ms (one tick) as thin lines
    for (v, c) in [(exp, [200, 200, 200, 140]), (16_667.0, [120, 160, 255, 140])] {
        if v < top {
            out.push(OverlayQuad { x: x0 + pad, y: gy + gh - v / top * gh, w: gw, h: s, c });
        }
    }
    let last = r.last.map_or(String::new(), |(ago, ms)| format!("  last {ms} ms {ago:.0}s ago"));
    text_quads(out, &format!("hitches {}{last}", r.hitches), x0 + pad, y0 + pad, s, if r.last.is_some_and(|l| l.0 < 2.0) { WARN } else { WHITE });
    let cur = r.intervals[r.intervals.len() - 1] as f32 / 1e3;
    text_quads(out, &format!("frame {cur:.1} ms (target {:.1})", exp / 1e3), x0 + pad, y0 + pad + lh, s, DIM);
}

/// Live win-probability eval bar state (render-only, drawn at the screen edge over the swapchain).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EvalBarView {
    /// P1 (lower port) win probability in `[0.0, 1.0]`.
    pub p1_prob: f32,
    /// P1 fill RGBA colour.
    pub p1_color: [u8; 4],
    /// P2 fill RGBA colour.
    pub p2_color: [u8; 4],
    /// Whether to draw a compact percentage label beneath the bar.
    pub show_pct: bool,
    /// Whether to draw each player's rating and uncertainty beneath the bar.
    pub show_ratings: bool,
    /// P1 `(rating, rd)` rounded to integers for display.
    pub p1_rating: (i32, i32),
    /// P2 `(rating, rd)` rounded to integers for display.
    pub p2_rating: (i32, i32),
}

/// Thin vertical win-probability bar along the right screen edge (P1 colour bottom vs P2 colour top, 50% mark).
/// Render-only by construction: appends [`OverlayQuad`]s over the swapchain after the EFB blit.
pub fn evalbar_quads(out: &mut Vec<OverlayQuad>, v: EvalBarView, tw: u32, th: u32) {
    if tw < 64 || th < 64 {
        return;
    }
    let s = ((th as f32 / 480.0).round()).max(1.0);
    let prob = if v.p1_prob.is_finite() { v.p1_prob.clamp(0.0, 1.0) } else { 0.5 };
    let bar_w = 10.0 * s;
    let pad = 2.0 * s;
    let margin = 8.0 * s;
    let bar_h = (th as f32 * 0.68).round().max(32.0 * s);
    let y0 = ((th as f32 - bar_h) * 0.5).floor();
    let x0 = (tw as f32 - margin - bar_w - pad).floor().max(pad);

    // Dark frame behind the bar for contrast on bright and dark stages alike.
    out.push(OverlayQuad {
        x: x0 - pad,
        y: y0 - pad,
        w: bar_w + 2.0 * pad,
        h: bar_h + 2.0 * pad,
        c: [12, 14, 18, 210],
    });

    let p1_h = (bar_h * prob).round().clamp(0.0, bar_h);
    let p2_h = (bar_h - p1_h).max(0.0);

    // Top portion: P2 colour.
    if p2_h > 0.0 {
        out.push(OverlayQuad { x: x0, y: y0, w: bar_w, h: p2_h, c: v.p2_color });
    }
    // Bottom portion: P1 colour.
    if p1_h > 0.0 {
        out.push(OverlayQuad { x: x0, y: y0 + p2_h, w: bar_w, h: p1_h, c: v.p1_color });
    }

    // Crisp 50% midpoint mark extending slightly beyond the bar edges.
    let mid_y = (y0 + bar_h * 0.5 - s * 0.5).floor();
    let tick_ext = 2.0 * s;
    out.push(OverlayQuad {
        x: x0 - tick_ext,
        y: mid_y,
        w: bar_w + 2.0 * tick_ext,
        h: (1.5 * s).max(1.0),
        c: [245, 248, 255, 235],
    });

    // Optional compact P1 win percentage pill just below the bar.
    let mut next_y = y0 + bar_h + pad + 4.0 * s;
    if v.show_pct {
        let pct = (prob * 100.0).round() as i32;
        let label = format!("{pct}%");
        let lw = label.len() as f32 * 8.0 * s;
        let lh = 8.0 * s;
        let px = (x0 + bar_w * 0.5 - lw * 0.5).min(tw as f32 - lw - 4.0 * s).max(4.0 * s);
        let py = next_y.min(th as f32 - lh - 4.0 * s);
        out.push(OverlayQuad { x: px - 2.0 * s, y: py - 2.0 * s, w: lw + 4.0 * s, h: lh + 4.0 * s, c: [12, 14, 18, 185] });
        text_quads(out, &label, px, py, s, WHITE);
        next_y = py + lh + 4.0 * s;
    }

    // Optional per-player rating +- RD readout beneath the bar (off by default).
    if v.show_ratings {
        let l1 = format!("{}+-{}", v.p1_rating.0, v.p1_rating.1);
        let l2 = format!("{}+-{}", v.p2_rating.0, v.p2_rating.1);
        let cols = l1.len().max(l2.len()) as f32;
        let lw = cols * 8.0 * s;
        let lh = 8.0 * s;
        let gap = 2.0 * s;
        let box_h = 2.0 * lh + gap;
        let ry = next_y.min(th as f32 - box_h - 4.0 * s).max(4.0 * s);
        let rx = (tw as f32 - lw - 4.0 * s).max(4.0 * s);
        out.push(OverlayQuad {
            x: rx - 2.0 * s,
            y: ry - 2.0 * s,
            w: lw + 4.0 * s,
            h: box_h + 4.0 * s,
            c: [12, 14, 18, 185],
        });
        let c1 = [v.p1_color[0], v.p1_color[1], v.p1_color[2], 255];
        let c2 = [v.p2_color[0], v.p2_color[1], v.p2_color[2], 255];
        text_quads(out, &l1, rx + (lw - l1.len() as f32 * 8.0 * s), ry, s, c1);
        text_quads(out, &l2, rx + (lw - l2.len() as f32 * 8.0 * s), ry + lh + gap, s, c2);
    }
}

/// Longest live-coach line in bytes (ASCII).
pub const COACH_LINE_MAX: usize = 80;

/// One live-coach prompt (render-only): fixed-size ASCII text so building it each frame never allocates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoachLineView {
    pub text: [u8; COACH_LINE_MAX],
    pub len: u8,
    pub color: [u8; 4],
}

impl CoachLineView {
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.text[..(self.len as usize).min(COACH_LINE_MAX)]).unwrap_or("")
    }
}

/// The live-coach line: small text right-aligned just left of the eval bar, level with the bar's top, so it
/// stays at the screen edge and off the action.
pub fn coach_quads(out: &mut Vec<OverlayQuad>, v: &CoachLineView, tw: u32, th: u32) {
    if tw < 64 || th < 64 || v.len == 0 {
        return;
    }
    let text = v.as_str();
    let s = ((th as f32 / 720.0).round()).max(1.0);
    let bs = ((th as f32 / 480.0).round()).max(1.0);
    let lw = text.len() as f32 * 8.0 * s;
    let lh = 8.0 * s;
    let bar_left = tw as f32 - 8.0 * bs - 10.0 * bs - 4.0 * bs;
    let x = (bar_left - 6.0 * s - lw).max(4.0 * s);
    let y = ((th as f32 - (th as f32 * 0.68).round()) * 0.5).floor();
    out.push(OverlayQuad { x: x - 3.0 * s, y: y - 3.0 * s, w: lw + 6.0 * s, h: lh + 6.0 * s, c: [12, 14, 18, 170] });
    text_quads(out, text, x, y, s, v.color);
}

/// Frame-time statistics over the last overlay period.
#[derive(Default)]
pub struct FrameWindow {
    us: Vec<u32>,
}

impl FrameWindow {
    pub fn push(&mut self, us: u32) {
        if self.us.len() < 4096 {
            self.us.push(us);
        }
    }
    /// (mean ms, worst ms) since the last take.
    pub fn take(&mut self) -> (f64, f64) {
        let v = std::mem::take(&mut self.us);
        if v.is_empty() {
            return (0.0, 0.0);
        }
        let mean = v.iter().map(|&x| x as f64).sum::<f64>() / v.len() as f64 / 1e3;
        (mean, *v.iter().max().unwrap() as f64 / 1e3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_panel_then_glyphs() {
        let q = layout(&[("I".into(), WHITE)], 640, 480);
        assert_eq!(q[0].c[3], 150);
        assert!(q.len() > 1 && q[1..].iter().all(|r| r.c == WHITE));
        // scale 2 at 960 lines
        let q2 = layout(&[("I".into(), WHITE)], 1280, 960);
        assert_eq!(q2[0].x, 12.0);
    }

    #[test]
    fn frame_window() {
        let mut f = FrameWindow::default();
        f.push(16000);
        f.push(18000);
        assert_eq!(f.take(), (17.0, 18.0));
        assert_eq!(f.take(), (0.0, 0.0));
    }

    #[test]
    fn evalbar_layout_proportions_and_midpoint() {
        let base = EvalBarView {
            p1_prob: 0.5,
            p1_color: [235, 65, 65, 235],
            p2_color: [65, 145, 245, 235],
            show_pct: false,
            show_ratings: false,
            p1_rating: (1500, 350),
            p2_rating: (1500, 350),
        };
        let mut q = Vec::new();
        evalbar_quads(&mut q, base, 640, 480);
        // Frame + P2 fill + P1 fill + 50% mark
        assert_eq!(q.len(), 4);
        assert_eq!(q[1].c, base.p2_color);
        assert_eq!(q[2].c, base.p1_color);
        assert!((q[1].h - q[2].h).abs() <= 1.0);
        // 50% mark sits at midpoint between top and bottom
        let top = q[1].y;
        let bot = q[2].y + q[2].h;
        assert!((q[3].y - (top + bot) * 0.5).abs() <= 1.5);
        // P1 = 100%: only P1 fill (no P2 quad)
        let mut q1 = Vec::new();
        evalbar_quads(&mut q1, EvalBarView { p1_prob: 1.0, ..base }, 640, 480);
        assert_eq!(q1.len(), 3);
        assert_eq!(q1[1].c, base.p1_color);
        // P1 = 0%: only P2 fill (no P1 quad)
        let mut q0 = Vec::new();
        evalbar_quads(&mut q0, EvalBarView { p1_prob: 0.0, ..base }, 640, 480);
        assert_eq!(q0.len(), 3);
        assert_eq!(q0[1].c, base.p2_color);
    }

    #[test]
    fn evalbar_ratings_quads_toggle() {
        let off = EvalBarView {
            p1_prob: 0.62,
            p1_color: [235, 65, 65, 235],
            p2_color: [65, 145, 245, 235],
            show_pct: true,
            show_ratings: false,
            p1_rating: (1456, 57),
            p2_rating: (1612, 95),
        };
        let mut q_off = Vec::new();
        evalbar_quads(&mut q_off, off, 640, 480);
        let mut q_on = Vec::new();
        evalbar_quads(&mut q_on, EvalBarView { show_ratings: true, ..off }, 640, 480);
        assert!(q_on.len() > q_off.len() + 2);
        assert!(q_on.iter().any(|r| r.c == [235, 65, 65, 255]));
        assert!(q_on.iter().any(|r| r.c == [65, 145, 245, 255]));
    }
}

/// "Take over from here" (melee/src/takeover.rs): the mode label (top centre) and the controls hint bar (bottom
/// centre), in the menu's Atlas tokens (plate / line / ivory / muted; the label's colour carries the mode). Fixed-size
/// ASCII like [`CoachLineView`]: building it each frame never allocates. Render-only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TakeoverView {
    pub label: CoachLineView,
    pub hint: CoachLineView,
}

/// Atlas `plate` (panel), `line` (rule), `muted` (hint text).
const ATLAS_PLATE: [u8; 4] = [0x1a, 0x1f, 0x29, 230];
const ATLAS_LINE: [u8; 4] = [0x32, 0x3a, 0x4b, 255];
const ATLAS_MUTED: [u8; 4] = [0x9a, 0xa2, 0xb4, 255];

pub fn takeover_quads(out: &mut Vec<OverlayQuad>, v: &TakeoverView, tw: u32, th: u32) {
    if tw < 64 || th < 64 {
        return;
    }
    let s = ((th as f32 / 540.0).round()).max(1.0);
    let lh = 8.0 * s;
    let (px, py) = (8.0 * s, 5.0 * s);
    // the mode label: top centre, a plate with a coloured rule under it
    if v.label.len > 0 {
        let t = v.label.as_str();
        let w = t.len() as f32 * 8.0 * s;
        let x = ((tw as f32 - w) * 0.5).floor();
        let y = (10.0 * s).floor();
        out.push(OverlayQuad { x: x - px, y: y - py, w: w + 2.0 * px, h: lh + 2.0 * py, c: ATLAS_PLATE });
        out.push(OverlayQuad { x: x - px, y: y + lh + py, w: w + 2.0 * px, h: s.max(2.0), c: v.label.color });
        text_quads(out, t, x, y, s, v.label.color);
    }
    // the hint bar: bottom centre, smaller text
    if v.hint.len > 0 {
        let t = v.hint.as_str();
        let hs = ((th as f32 / 720.0).round()).max(1.0);
        let w = t.len() as f32 * 8.0 * hs;
        let hl = 8.0 * hs;
        let x = ((tw as f32 - w) * 0.5).floor();
        let y = (th as f32 - 14.0 * hs - hl).floor();
        out.push(OverlayQuad { x: x - 8.0 * hs, y: y - 5.0 * hs, w: w + 16.0 * hs, h: hl + 10.0 * hs, c: ATLAS_PLATE });
        out.push(OverlayQuad { x: x - 8.0 * hs, y: y - 5.0 * hs, w: w + 16.0 * hs, h: hs, c: ATLAS_LINE });
        text_quads(out, t, x, y, hs, if v.hint.color[3] == 0 { ATLAS_MUTED } else { v.hint.color });
    }
}
