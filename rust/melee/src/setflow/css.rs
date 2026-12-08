//! The character select's set-flow pieces (set-flow screens plan, Task 10): the score strip over the select's rules
//! box, each player's name tag on their door, the LOCKED IN stamps (dropped in with `Motion::StampDrop`: coral for me,
//! bone for them, faded while my declaration waits for the site), CHOOSING with its fading dots, and the "LOCK IN?"
//! question on my door while `slippi_css::CSS_CONFIRM` asks. The vanilla grid, cursors, tokens and doors stay as they
//! are: this draws over them, never under (no ground). Laid out on the 4:3 band from mockups 04 and 05
//! (menu/pipeline/setflow/setflow.py `css_screen`: band = (css - 160) * 2/3 in x, css * 2/3 in y).

use super::board::{lock_in_plate, measure, plate, strip, text, with_alpha, word_plate};
use super::look::{self, ME, ME_FACE, SHEAR, TEXT, TEXT2, THEM};
use super::motion::{self, Motion};
use melee_gx::ui::{self as gu, Atlas};
use melee_modes::tu::setflow_strings::{s, S};
use melee_modes::tu::setflow_view::{fit_name, CssView, Stamp, Strip};
use melee_modhost::ui::cmd::{Batch, Pen, ALIGN_CENTER, ALIGN_LEFT, TEXT_BROADCAST};

/// Everything the select's pieces draw this frame (the layer builds it each tick).
#[derive(Clone, Copy, Debug)]
pub struct CssData {
    pub view: CssView,
    pub strip: Strip,
    /// Frames since each stamp (`[me, opponent]`) turned LOCKED IN (`u16::MAX`: not locked), for the drop.
    pub drop: [u16; 2],
    /// Logic ticks on the select (the CHOOSING dots, the pending dots).
    pub frame: u32,
}

/// The doors (`.door`: left 160 + 244 k, top 420, 228 x 240): mine is the first, the opponent's the second.
const DOOR_X: [f32; 2] = [0.0, 162.7];
const DOOR_Y: f32 = 280.0;
const DOOR_W: f32 = 152.0;
const DOOR_H: f32 = 160.0;
/// The stamp's top (`.stamp`: top 140 of the door, rotated -7deg).
const STAMP_Y: f32 = 93.3;
const STAMP_DEG: f32 = -7.0;

/// A door's name tag (`.door .tag`: left -6, top -16, 20px).
fn tag(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, mine: bool, name: &str) {
    let nm = fit_name(name, 12, "\u{2026}").as_str().to_uppercase();
    let (bg, fg) = if mine { (ME, 0xFFFF_FFFF) } else { (THEM, look::BG) };
    word_plate(b, p, a, x - 4.0, DOOR_Y - 10.7, 13.3, 10.7, bg, fg, &nm);
}

/// My door's ring while I choose (`.door .ring`: 3px coral, a soft glow outside it). Outlines only: a filled glow
/// would tint the vanilla door and portrait under it.
fn ring(b: &mut Batch, p: &Pen, x: f32) {
    let (x, y, w, h) = (x - 2.7, DOOR_Y - 2.7, DOOR_W + 5.4, DOOR_H + 5.4);
    for (k, al) in [(6.0f32, 0x18u32), (4.0, 0x30), (2.0, 0x58)] {
        b.shape(p, gu::SHAPE_BOX, x - k, y - k, w + 2.0 * k, h + 2.0 * k, 1.0 + k, 2.0, 0.0, 0, with_alpha(ME, al));
    }
    b.shape(p, gu::SHAPE_BOX, x, y, w, h, 1.0, 2.0, 0.0, 0, ME);
}

/// LOCKED IN, rotated -7deg on the door, dropped in over `Motion::StampDrop` (`.stamp .pl`: 36px, a hard shadow).
fn locked(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, mine: bool, pending: bool, t: u16, frame: u32) {
    let word = s(S::LockedIn);
    let size = 24.0;
    let w = measure(a, TEXT_BROADCAST, size, word) + 29.3;
    let h = size * 1.2;
    let e = motion::ease(Motion::StampDrop, t);
    // the drop: from above and larger, onto the door
    // `top: 140px`: the plate's top edge, so its middle is half a plate lower
    let (cx, cy) = (x + DOOR_W * 0.5, DOOR_Y + STAMP_Y + h * 0.5 - (1.0 - e) * 22.0);
    let k = 1.0 + (1.0 - e) * 0.25;
    let (w, h, size) = (w * k, h * k, size * k);
    let al = if pending { 0xA0 } else { 0xFF };
    let fade = |c: u32| with_alpha(c, al * (64 + (191.0 * e) as u32) / 255);
    let mut q = *p;
    q.rot = STAMP_DEG.to_radians();
    q.piv = [cx, cy];
    let (x0, y0) = (cx - w * 0.5, cy - h * 0.5);
    if mine && !pending {
        b.shape(&q, gu::SHAPE_GLOW, x0, y0, w, h, 2.0, 0.0, 18.0, fade(with_alpha(ME, 0x8C)), 0);
    }
    // the hard shadow (6px 6px 0 --bg)
    plate(b, &q, a, x0 + 4.0, y0 + 4.0, w, h, fade(look::BG));
    let (bg, fg) = if mine { (ME, 0xFFFF_FFFF) } else { (THEM, look::BG) };
    plate(b, &q, a, x0, y0, w, h, fade(bg));
    text(b, &q, a, cx, y0 + h * 0.12, TEXT_BROADCAST, size, fade(fg), ALIGN_CENTER, 0.0, word);
    if pending {
        // my declaration waits for the site: three dots under the stamp
        for d in 0..3u32 {
            let on = (frame / 10) % 3 == d;
            plate(b, &q, a, cx - 7.0 + d as f32 * 5.0, y0 + h + 4.0, 3.3, 3.3, with_alpha(if mine { ME_FACE } else { TEXT2 }, if on { 0xFF } else { 0x60 }));
        }
    }
}

/// CHOOSING with three fading dots (`.stamp.soft`: 24px on a dark plate with a fine outline).
fn choosing(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, frame: u32) {
    let word = s(S::Choosing);
    let size = 16.0;
    let dots = 3.0 * 5.3 + 4.0;
    let w = measure(a, TEXT_BROADCAST, size, word) + dots + 24.0;
    let h = size * 1.35;
    let (cx, y0) = (x + DOOR_W * 0.5, DOOR_Y + STAMP_Y);
    let x0 = cx - w * 0.5;
    plate(b, p, a, x0, y0, w, h, TEXT2);
    plate(b, p, a, x0 + 1.0, y0 + 1.0, w - 2.0, h - 2.0, 0x0A0C0EF0);
    let tx = x0 + 12.0;
    text(b, p, a, tx, y0 + h * 0.14, TEXT_BROADCAST, size, TEXT, ALIGN_LEFT, 0.0, word);
    let dx = tx + measure(a, TEXT_BROADCAST, size, word) + 5.0;
    let lead = (frame / 12) % 3;
    for k in 0..3u32 {
        let al = match (k + 3 - lead) % 3 {
            0 => 0xFF,
            1 => 0xA6,
            _ => 0x59,
        };
        b.rect(p, a, dx + k as f32 * 5.3, y0 + h - 7.0, 4.0, 4.0, with_alpha(TEXT, al), SHEAR);
    }
}

/// The select's set-flow pieces, into `b` (band space, layer MENU), over the vanilla select.
pub fn draw(b: &mut Batch, p: &mut Pen, a: &mut Atlas, d: &CssData) {
    let a = &*a;
    strip(b, p, a, &d.strip);
    let v = &d.view;
    let names = [d.strip.me.as_str(), d.strip.opp.as_str()];
    if v.stamps[0] == Stamp::Choosing {
        ring(b, p, DOOR_X[0]);
    }
    for k in 0..2 {
        let x = DOOR_X[k];
        tag(b, p, a, x, k == 0, names[k]);
        match v.stamps[k] {
            Stamp::Locked { pending } => locked(b, p, a, x, k == 0, pending, d.drop[k], d.frame),
            // my door while the question is up: the question, not CHOOSING
            Stamp::Choosing if k == 0 && v.asking => {}
            Stamp::Choosing => choosing(b, p, a, x, d.frame),
            Stamp::None => {}
        }
    }
    if v.asking {
        // over the portrait: the same plate as the board's question
        lock_in_plate(b, p, a, DOOR_X[0] + 8.0, DOOR_Y + 26.7 + (112.0 - 62.0) * 0.5 - 22.0, DOOR_W - 16.0);
    }
}
