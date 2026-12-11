//! chat: the text chat's look (a first-party gd-ui-v1 presentation mod). The chat itself (the session, the wire, the
//! keyboards, the settings) is the host's service, melee/src/chat.rs; this mod reads its view once a present
//! (`gd_ui_chat_view`) and draws it. Nothing here reaches the game: a presentation mod has no sim hooks.
//!
//! The look and the places are Melee Unlocked's chat overlay (Hero, port/runtime/gx/chat_overlay.cpp, GPL-2.0-or-later;
//! ported here under GPL-3.0-or-later): its 1440x1080 measurements on the picture (the 4:3 band), the corner block in
//! a match, the block under the player's name on the select, the black plate with a white rim round the input line,
//! the navy plate with a silver rim under a controller's keyboard, the port colours, and the lines' 10 s life with a
//! 2 s fade. The letters are Melee's own (the disc's menu font, `TEXT_SIS`, drawn as distance-field glyphs: sharp at
//! every resolution), outlined dark the way the game sets text over a scene.
#![no_std]
#![allow(static_mut_refs)]

use gd_ui_enc::*;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

#[link(wasm_import_module = "gd_ui")]
extern "C" {
    fn gd_ui_chat_view(out: *mut u8, cap: i32) -> i32;
    fn gd_ui_fighter_tex(ck: i32, which: i32) -> u32;
}

static mut ENC: Enc<24576> = Enc::new();
static mut VIEW: [u8; 49152] = [0; 49152];
/// Each fighter's stock icon from the player's disc, asked once (u32::MAX: not asked; 0: none).
static mut ICON: [u32; 64] = [u32::MAX; 64];

const WHITE: u32 = 0xFFFF_FFFF;
const GREY: u32 = 0x9EA6_B8FF;
const HINT: u32 = 0xD9DC_E3FF;
const GOLD: u32 = 0xF8D8_1CFF;
const NOTE: u32 = 0xB8BF_CCFF;
const INK: u32 = 0x0000_00D8;

fn port_colour(c: i32) -> u32 {
    match c {
        0 => 0xFF5A_4EFF,
        1 => 0x6B95_FFFF,
        2 => 0xFFD2_3AFF,
        3 => 0x4FD0_67FF,
        _ => 0xC9CF_DCFF,
    }
}

fn alpha(c: u32, a: f32) -> u32 {
    (c & 0xFFFF_FF00) | (((c & 0xFF) as f32 * a.clamp(0.0, 1.0)) as u32)
}

fn role(px: f32) -> i32 {
    ROLE_BODY | TEXT_SIS | text_size((px + 0.5) as u32)
}

fn icon(ck: u8) -> u32 {
    let i = ck as usize;
    if i >= 64 {
        return 0;
    }
    unsafe {
        if ICON[i] == u32::MAX {
            ICON[i] = gd_ui_fighter_tex(ck as i32, 0);
        }
        ICON[i]
    }
}

// ------------------------------------------------------------------------------------------------ reading the view

struct Rd<'a> {
    b: &'a [u8],
    o: usize,
}

impl<'a> Rd<'a> {
    fn u8(&mut self) -> u8 {
        let v = self.b.get(self.o).copied().unwrap_or(0);
        self.o += 1;
        v
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes([self.u8(), self.u8()])
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes([self.u8(), self.u8(), self.u8(), self.u8()])
    }
    fn str(&mut self) -> &'a str {
        let n = self.u16() as usize;
        let s = self.b.get(self.o..self.o + n).unwrap_or(&[]);
        self.o += n;
        core::str::from_utf8(s).unwrap_or("")
    }
}

/// One feed line, as read: its pieces stay in the buffer (`pieces`: where they start, `n` of them).
#[derive(Clone, Copy)]
struct Line<'a> {
    age_ms: u32,
    colour: i32,
    system: bool,
    time: &'a str,
    name: &'a str,
    pieces: usize,
    n: u8,
}

#[derive(Clone, Copy)]
struct Typer<'a> {
    pad: bool,
    team: bool,
    caps: bool,
    page: u8,
    sel: u8,
    text: &'a str,
    cells: usize,
    n_cells: u8,
    words: usize,
    n_words: u8,
}

fn skip_line_pieces(r: &mut Rd, n: u8) {
    for _ in 0..n {
        if r.u8() == 0 {
            r.str();
        } else {
            r.u8();
        }
    }
}

// ------------------------------------------------------------------------------------------------ laying out text

/// Row breaking and placing for one line: pass 0 measures each row, pass 1 draws (right-aligned rows end on the
/// block's right edge).
struct Lay {
    w: f32,
    x: f32,
    row: usize,
    row_w: [f32; 16],
    pass: u8,
    x0: f32,
    top: f32,
    right: bool,
    lh: f32,
}

impl Lay {
    /// Where a piece `wd` wide goes (None while measuring).
    fn put(&mut self, wd: f32) -> Option<(f32, f32)> {
        if self.x > 0.0 && self.x + wd > self.w {
            self.row += 1;
            self.x = 0.0;
        }
        let at = if self.pass == 0 {
            if self.row < 16 {
                self.row_w[self.row] = self.x + wd;
            }
            None
        } else {
            let rw = self.row_w[self.row.min(15)];
            let bx = if self.right { self.x0 + self.w - rw } else { self.x0 };
            Some((bx + self.x, self.top + self.row as f32 * self.lh))
        };
        self.x += wd;
        at
    }
}

fn words(e: &mut Enc<24576>, lay: &mut Lay, s: &str, colour: u32, px: f32) {
    let mut rest = s;
    while !rest.is_empty() {
        let end = rest.find(' ').map_or(rest.len(), |i| i + 1);
        let word = &rest[..end];
        rest = &rest[end..];
        if let Some((x, y)) = lay.put(measure(word, role(px))) {
            let t = word.trim_end();
            if !t.is_empty() {
                e.text(x, y, role(px), colour, t);
            }
        }
    }
}

/// Lay out one line's pieces into rows `w` wide and draw them (`draw`: the block's left x, the first row's top, right
/// alignment, alpha) or only count them; returns the rows. Words wrap whole.
fn rows_of(e: &mut Enc<24576>, buf: &[u8], l: &Line, w: f32, px: f32, draw: Option<(f32, f32, bool, f32)>) -> u32 {
    let (x0, top, right, a) = draw.unwrap_or((0.0, 0.0, false, 1.0));
    let mut lay = Lay { w, x: 0.0, row: 0, row_w: [0.0; 16], pass: 0, x0, top, right, lh: px * 1.32 };
    for pass in 0..if draw.is_some() { 2 } else { 1 } {
        lay.pass = pass;
        lay.x = 0.0;
        lay.row = 0;
        if !l.time.is_empty() {
            words(e, &mut lay, l.time, alpha(GREY, a), px);
            lay.put(px * 0.6);
        }
        let mut r = Rd { b: buf, o: l.pieces };
        if !l.system {
            let mut name = [0u8; 64];
            let nl = l.name.len().min(62);
            name[..nl].copy_from_slice(&l.name.as_bytes()[..nl]);
            name[nl] = b':';
            let name = core::str::from_utf8(&name[..nl + 1]).unwrap_or(":");
            if let Some((x, y)) = lay.put(measure(name, role(px)) + px * 0.35) {
                e.text(x, y, role(px), alpha(port_colour(l.colour), a), name);
            }
        }
        for _ in 0..l.n {
            if r.u8() == 0 {
                let t = r.str();
                words(e, &mut lay, t, alpha(if l.system { NOTE } else { WHITE }, a), px);
            } else {
                let h = icon(r.u8());
                if let Some((x, y)) = lay.put(px * 1.1) {
                    if h != 0 {
                        e.tex(h, x + px * 0.05, y + px * 0.02, px, px, [0.0, 0.0, 1.0, 1.0], alpha(WHITE, a));
                    }
                }
            }
        }
    }
    lay.row as u32 + 1
}

// ------------------------------------------------------------------------------------------------ plates

/// Melee's black plate with a white rim (the input line, Hero's `melee_plate`).
fn melee_plate(e: &mut Enc<24576>, x0: f32, y0: f32, x1: f32, y1: f32, a: f32) {
    e.shape(SHAPE_BOX, x0, y0, x1 - x0, y1 - y0, 8.0, 2.5, 0.0, alpha(0x0606_0AEC, a), alpha(0xECEE_F4FF, a));
}

/// The select's navy frame: a silver rim round a deep navy field (Hero's `navy_plate`).
fn navy_plate(e: &mut Enc<24576>, x0: f32, y0: f32, x1: f32, y1: f32, a: f32) {
    e.round_rect(x0 - 4.0, y0 - 4.0, x1 - x0 + 8.0, y1 - y0 + 8.0, 10.0, alpha(0x7F86_96FF, a));
    e.round_rect(x0 - 2.0, y0 - 2.0, x1 - x0 + 4.0, y1 - y0 + 4.0, 8.0, alpha(0x1D20_29FF, a));
    e.round_rect(x0, y0, x1 - x0, y1 - y0, 6.0, alpha(0xC9CE_D8FF, a));
    e.round_rect(x0 + 2.0, y0 + 2.0, x1 - x0 - 4.0, y1 - y0 - 4.0, 5.0, alpha(0x0B10_2AEE, a));
}

/// A button legend: "A:Space|B:Delete" as coloured button letters and their words.
fn legend(e: &mut Enc<24576>, mut x: f32, cy: f32, px: f32, s: &str) {
    for item in s.split('|') {
        let Some((b, what)) = item.split_once(':') else { continue };
        let c = match b {
            "A" => 0x14A3_3AFF,
            "B" => 0xC824_1AFF,
            "S" => 0xB4B8_C4FF,
            "Z" => 0x6A4C_E0FF,
            "D" => 0x5A60_70FF,
            _ => 0xC9CC_D4FF,
        };
        let d = px * 1.15;
        e.circle(x + d * 0.5, cy, d, c);
        let ink = if matches!(b, "X" | "Y" | "L" | "R" | "S") { 0x1111_11FF } else { WHITE };
        e.text_ex(x + d * 0.5, cy - px * 0.5, role(px * 0.8), ink, ALIGN_CENTER, 0.0, b);
        x += d + px * 0.3;
        e.text(x, cy - px * 0.5, role(px), HINT, what);
        x += measure(what, role(px)) + px * 0.9;
    }
}

// ------------------------------------------------------------------------------------------------ the keyboards

fn cell<'a>(buf: &'a [u8], at: usize, i: u8) -> (u8, &'a str) {
    let mut r = Rd { b: buf, o: at };
    let mut out = (0, "");
    for k in 0..=i {
        let m = r.u8();
        let s = r.str();
        if k == i {
            out = (m, s);
        }
    }
    out
}

fn upper(c: &str, caps: bool, out: &mut [u8; 4]) -> usize {
    let b = c.as_bytes();
    let n = b.len().min(4);
    out[..n].copy_from_slice(&b[..n]);
    if caps && n == 1 && out[0].is_ascii_lowercase() {
        out[0] = out[0].to_ascii_uppercase();
    }
    n
}

/// The word bar: up to four words, each on its C-stick direction (left, up, right, down).
fn chips(e: &mut Enc<24576>, buf: &[u8], t: &Typer, x: f32, y: f32, x1: f32, px: f32) -> f32 {
    const DIR: [&str; 4] = ["<", "^", ">", "v"];
    let mut r = Rd { b: buf, o: t.words };
    let mut cx = x;
    for k in 0..t.n_words.min(4) as usize {
        let wd = r.str();
        let w = measure(wd, role(px)) + px * 1.6;
        if cx + w > x1 {
            break;
        }
        e.shape(SHAPE_BOX, cx, y, w, px * 1.3, px * 0.65, 1.0, 0.0, 0xFFFF_FF1A, 0xC8CE_DC6E);
        e.text(cx + px * 0.35, y + px * 0.15, role(px * 0.8), GOLD, DIR[k]);
        e.text(cx + px * 1.05, y + px * 0.12, role(px), WHITE, wd);
        cx += w + 6.0;
    }
    y + px * 1.3
}

fn keys_grid(e: &mut Enc<24576>, buf: &[u8], t: &Typer, x0: f32, x1: f32, y: f32, px: f32) {
    let gap = 4.0;
    let cellw = (px * 2.0).min((x1 - x0 - gap * 9.0) / 10.0);
    for i in 0..t.n_cells.min(30) {
        let (r, c) = ((i / 10) as f32, (i % 10) as f32);
        let (cx, cy) = (x0 + c * (cellw + gap), y + r * (cellw + gap));
        let on = i == t.sel;
        if on {
            e.round_rect(cx - 2.0, cy - 2.0, cellw + 4.0, cellw + 4.0, 5.0, WHITE);
            e.round_rect(cx, cy, cellw, cellw, 4.0, 0xF6D6_30FF);
        } else {
            e.shape(SHAPE_BOX, cx, cy, cellw, cellw, 4.0, 1.0, 0.0, 0x1D28_5CFF, 0x8D96_B0FF);
        }
        let mut s = [0u8; 4];
        let n = upper(cell(buf, t.cells, i).1, t.caps, &mut s);
        let s = core::str::from_utf8(&s[..n]).unwrap_or("");
        e.text_ex(cx + cellw * 0.5, cy + cellw * 0.18, role(cellw * 0.6), if on { 0x1B13_00FF } else { 0xEEF1_F7FF }, ALIGN_CENTER, 0.0, s);
    }
}

fn keys_wheel(e: &mut Enc<24576>, buf: &[u8], t: &Typer, cx: f32, cy: f32, r: f32) {
    let ps = r * 0.8;
    const OFF: [(f32, f32); 4] = [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)];
    const BADGE: [u32; 4] = [0xC9CC_D4FF, 0xC9CC_D4FF, 0x14A3_3AFF, 0xC824_1AFF];
    for i in 0..t.n_cells.min(8) {
        let a = -core::f32::consts::FRAC_PI_2 + i as f32 * core::f32::consts::FRAC_PI_4;
        let (px, py) = (cx + r * cos(a), cy + r * sin(a));
        let on = i == t.sel;
        if on {
            e.circle(px, py, ps + 6.0, GOLD);
            e.circle(px, py, ps, 0x2633_6EFF);
        } else {
            e.shape(SHAPE_BOX, px - ps * 0.5, py - ps * 0.5, ps, ps, ps, 1.0, 0.0, 0x141C_46E1, 0x9AA3_BBFF);
        }
        let letters = cell(buf, t.cells, i).1.as_bytes();
        let (d, fs) = (ps * 0.27, ps * 0.3);
        for (j, &(ox, oy)) in OFF.iter().enumerate() {
            let (lx, ly) = (px + ox * d, py + oy * d);
            if on {
                e.circle(lx, ly, fs * 1.24, BADGE[j]);
            }
            let mut s = [letters.get(j).copied().unwrap_or(b' ')];
            if t.caps && s[0].is_ascii_lowercase() {
                s[0] = s[0].to_ascii_uppercase();
            }
            let s = core::str::from_utf8(&s).unwrap_or(" ");
            e.text_ex(lx, ly - fs * 0.5, role(fs), if on && j < 2 { 0x1111_11FF } else { WHITE }, ALIGN_CENTER, 0.0, s);
        }
    }
    e.circle(cx, cy, r * 0.64, 0x1A1F_2EFF);
    e.circle(cx, cy, r * 0.64 - 4.0, 0xB0B6_C4FF);
}

/// The fighter picker (stock icons from the disc) or the mute list, above `bottom`; returns its top.
fn picker_or_mute(e: &mut Enc<24576>, buf: &[u8], t: &Typer, x0: f32, x1: f32, bottom: f32, px: f32) -> f32 {
    let pad = 10.0;
    let head = px * 1.5;
    if t.page == 3 {
        let w = x1 - x0;
        let cols = (((w - 2.0 * pad) / (px * 1.9)) as usize).max(4);
        let cellw = (w - 2.0 * pad) / cols as f32;
        let n = t.n_cells as usize;
        let rows = n.div_ceil(cols);
        let h = pad * 2.0 + head + rows as f32 * cellw;
        let y0 = bottom - h;
        navy_plate(e, x0, y0, x1, bottom, 0.97);
        e.text(x0 + pad, y0 + pad, role(px), GOLD, "Fighters");
        for i in 0..n {
            let (cx, cy) = (x0 + pad + (i % cols) as f32 * cellw, y0 + pad + head + (i / cols) as f32 * cellw);
            if i as u8 == t.sel {
                e.round_rect(cx + 1.0, cy + 1.0, cellw - 2.0, cellw - 2.0, 5.0, 0xF6D6_3070);
                e.shape(SHAPE_BOX, cx + 1.0, cy + 1.0, cellw - 2.0, cellw - 2.0, 5.0, 2.0, 0.0, 0, GOLD);
            }
            let (ck, code) = cell(buf, t.cells, i as u8);
            let h = icon(ck);
            if h != 0 {
                let s = cellw * 0.72;
                e.tex(h, cx + (cellw - s) * 0.5, cy + (cellw - s) * 0.5, s, s, [0.0, 0.0, 1.0, 1.0], WHITE);
            } else {
                e.text_ex(cx + cellw * 0.5, cy + cellw * 0.3, role(px * 0.6), WHITE, ALIGN_CENTER, cellw, code);
            }
        }
        return y0;
    }
    // the mute list: the players met lately, a tag on the muted
    let n = t.n_cells.max(1) as f32;
    let lh = px * 1.5;
    let h = pad * 2.0 + head + n * lh;
    let y0 = bottom - h;
    navy_plate(e, x0, y0, x1, bottom, 0.97);
    e.text(x0 + pad, y0 + pad, role(px), GOLD, "Mute");
    if t.n_cells == 0 {
        e.text(x0 + pad, y0 + pad + head, role(px), NOTE, "Nobody has written yet");
    }
    for i in 0..t.n_cells {
        let (muted, name) = cell(buf, t.cells, i);
        let y = y0 + pad + head + i as f32 * lh;
        if i == t.sel {
            e.round_rect(x0 + pad - 4.0, y - 2.0, x1 - x0 - 2.0 * pad + 8.0, lh, 4.0, 0xF6D6_3050);
        }
        e.text(x0 + pad, y + (lh - px) * 0.5, role(px), WHITE, name);
        if muted != 0 {
            e.text_ex(x1 - pad, y + (lh - px) * 0.5, role(px), 0xFF5A_4EFF, ALIGN_RIGHT, 0.0, "Muted");
        }
    }
    y0
}

/// A controller's keyboard above `bottom`, `x0`..`x1` wide; returns its top (Hero's `pad_keyboard`).
fn pad_keyboard(e: &mut Enc<24576>, buf: &[u8], t: &Typer, x0: f32, x1: f32, bottom: f32, px: f32) -> f32 {
    if t.page >= 3 {
        return picker_or_mute(e, buf, t, x0, x1, bottom, px);
    }
    let pad = 10.0;
    let w = x1 - x0;
    let cpx = px * 0.85;
    let grid = t.page == 2;
    let body_h = if grid {
        let cellw = (px * 2.0).min((w - 2.0 * pad - 36.0) / 10.0);
        3.0 * cellw + 8.0
    } else {
        (w * 0.42).min(px * 9.5)
    };
    let (legend_h, chips_h) = (px * 1.25, cpx * 1.3);
    let h = pad * 2.0 + chips_h + 6.0 + body_h + 6.0 + legend_h;
    let y0 = bottom - h;
    navy_plate(e, x0, y0, x1, bottom, 0.97);
    let mut y = chips(e, buf, t, x0 + pad, y0 + pad, x1 - pad, cpx) + 6.0;
    let lpx = px * 0.72;
    if grid {
        keys_grid(e, buf, t, x0 + pad, x1 - pad, y, px);
    } else {
        let r = body_h * 0.36;
        keys_wheel(e, buf, t, x0 + pad + body_h * 0.5, y + body_h * 0.5, r);
        let lx = x0 + pad + body_h + 10.0;
        legend(e, lx, y + body_h * 0.25, lpx, "A:Space|B:Delete");
        legend(e, lx, y + body_h * 0.5, lpx, "X:Capital|Y:Grid");
        legend(e, lx, y + body_h * 0.75, lpx, "Z:123|D:Fighters");
    }
    y += body_h + 6.0;
    legend(e, x0 + pad, y + legend_h * 0.5, lpx * 0.95, if grid { "R:Space|L:Del|Z:123|S:Send|Y:Wheel|D:Fighters" } else { "R:Space|L:Del|S:Send|D:Team" });
    y0
}

// ------------------------------------------------------------------------------------------------ the input line

fn input_line(e: &mut Enc<24576>, t: Option<&Typer>, x0: f32, y0: f32, x1: f32, y1: f32, px: f32, blink: bool) {
    melee_plate(e, x0, y0, x1, y1, 1.0);
    let pad = 16.0;
    let ty = (y0 + y1) * 0.5 - px * 0.5;
    e.outline(1.5, INK);
    let Some(t) = t else {
        e.text(x0 + pad, ty, role(px), HINT, "Y: Chat    U: Team");
        e.outline(0.0, 0);
        return;
    };
    let who = if t.team { "Team:" } else { "All:" };
    e.text(x0 + pad, ty, role(px), if t.team { GOLD } else { 0xD6DA_E2FF }, who);
    let x = x0 + pad + measure(who, role(px)) + px * 0.45;
    // the text's tail when it is longer than the field, then the caret
    let room = x1 - pad - x - px * 0.4;
    let mut s = t.text;
    let mut w = measure(s, role(px));
    while w > room && !s.is_empty() {
        let mut cut = 1;
        while !s.is_char_boundary(cut) {
            cut += 1;
        }
        s = &s[cut..];
        w = measure(s, role(px));
    }
    e.clip(x, y0, x1 - pad - x, y1 - y0);
    e.text(x, ty, role(px), WHITE, s);
    e.unclip();
    e.outline(0.0, 0);
    if blink {
        let cx = x + w + px * 0.08;
        e.rect(cx, (y0 + y1) * 0.5 - px * 0.52, 3.0, px * 1.04, WHITE);
    }
}

// ------------------------------------------------------------------------------------------------ the frame

fn sin(x: f32) -> f32 {
    // range-reduced Taylor series (no libm in the mod)
    let tau = core::f32::consts::TAU;
    let mut x = x % tau;
    if x > core::f32::consts::PI {
        x -= tau;
    } else if x < -core::f32::consts::PI {
        x += tau;
    }
    let x2 = x * x;
    x * (1.0 - x2 / 6.0 * (1.0 - x2 / 20.0 * (1.0 - x2 / 42.0 * (1.0 - x2 / 72.0))))
}

fn cos(x: f32) -> f32 {
    sin(x + core::f32::consts::FRAC_PI_2)
}

static mut FRAMES: u32 = 0;

#[no_mangle]
pub extern "C" fn gd_ui_init() -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn gd_ui_frame(_present: u32) {
    unsafe {
        FRAMES = FRAMES.wrapping_add(1);
        let e = &mut *core::ptr::addr_of_mut!(ENC);
        e.clear();
        draw(e);
        e.submit();
    }
}

unsafe fn draw(e: &mut Enc<24576>) {
    let n = gd_ui_chat_view(VIEW.as_mut_ptr(), VIEW.len() as i32);
    if n < 6 {
        return;
    }
    let buf = &VIEW[..n as usize];
    let mut r = Rd { b: buf, o: 0 };
    if r.u8() != 1 {
        return;
    }
    let flags = r.u8();
    let (size, pos) = (r.u8(), r.u8());
    let (n_lines, n_typers) = (r.u8() as usize, r.u8() as usize);
    let (available, in_match, on_select, css_show) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0, flags & 8 != 0);
    let mut lines: [Option<Line>; 64] = [None; 64];
    let first = n_lines.saturating_sub(64);
    for i in 0..n_lines {
        let age_ms = r.u32();
        let colour = r.u8() as i8 as i32;
        let lf = r.u8();
        let time = r.str();
        let name = r.str();
        let np = r.u8();
        let pieces = r.o;
        skip_line_pieces(&mut r, np);
        if i >= first {
            lines[i - first] = Some(Line { age_ms, colour, system: lf & 1 != 0, time, name, pieces, n: np });
        }
    }
    let n_lines = n_lines - first;
    let mut typers: [Option<Typer>; 5] = [None; 5];
    for t in typers.iter_mut().take(n_typers.min(5)) {
        let f = r.u8();
        let _port = r.u8();
        let page = r.u8();
        let sel = r.u8();
        let text = r.str();
        let n_cells = r.u8();
        let cells = r.o;
        for _ in 0..n_cells {
            r.u8();
            r.str();
        }
        let n_words = r.u8();
        let words = r.o;
        for _ in 0..n_words {
            r.str();
        }
        *t = Some(Typer { pad: f & 1 != 0, team: f & 2 != 0, caps: f & 4 != 0, page, sel, text, cells, n_cells, words, n_words });
    }
    let open = typers[0].is_some();
    // nobody connected: nothing at all (Hero, owner 11-30); the player hid chat on the select
    if !available && !open {
        return;
    }
    if on_select && !css_show {
        return;
    }
    // the picture (the 4:3 band) in window pixels; the layout is Hero's, measured on 1440x1080 with the picture
    // 1314 wide from x 63, in units of 1/1080 of the picture's height
    let mut b = [0f32; 6];
    gd_ui_band_rect(b.as_mut_ptr());
    let (gx, gy, gw, gh) = (b[0], b[1], b[2], b[3]);
    if gw < 100.0 || gh < 100.0 {
        return;
    }
    let u = gh / 1080.0;
    e.layer(LAYER_OVERLAY, 40).space(SPACE_WINDOW, u);
    let ox = gx / u;
    let oy = gy / u;
    let xk = gw / 1314.0 / u;
    let xx = |x: f32| ox + (x - 63.0) * xk;
    let yy = |y: f32| oy + y;
    let size_k: f32 = match size {
        0 => 0.86,
        2 => 1.22,
        _ => 1.0,
    };
    let px = 19.0 * size_k;
    let plate_h = (px * 2.0).max(40.0);
    // where: the select (under the player's name), a match (the corner; top right on request), the results as the menus
    let (x0, x1, top, mut bottom, right, most, always_plate) = if in_match {
        match pos {
            3 => (xx(880.0), xx(1340.0), yy(190.0), yy(470.0), true, 4usize, false),
            // "side": the bar left of the picture when the window is wide enough, else top right
            2 if gx / u >= 180.0 => (14.0, gx / u - 14.0, yy(80.0), yy(1000.0), false, 14, false),
            2 => (xx(880.0), xx(1340.0), yy(190.0), yy(470.0), true, 4, false),
            _ => (xx(820.0), xx(1340.0), yy(560.0), yy(1046.0), true, 5, false),
        }
    } else {
        (xx(508.0), xx(835.0), yy(690.0), yy(1008.0), false, 8, on_select)
    };
    let t0 = typers[0];
    let blink = (FRAMES / 18) % 3 != 2;
    if t0.is_some() || always_plate {
        input_line(e, t0.as_ref(), x0, bottom - plate_h, x1, bottom, px, blink);
        bottom = bottom - plate_h - 8.0;
    }
    // other controllers typing at the same time: their own input lines above
    for t in typers.iter().skip(1).flatten() {
        input_line(e, Some(t), x0, bottom - plate_h, x1, bottom, px, blink);
        bottom -= plate_h + 8.0;
    }
    if let Some(t) = t0 {
        if t.pad {
            bottom = pad_keyboard(e, buf, &t, x0, x1, bottom, px) - 8.0;
        } else if t.page >= 3 {
            picker_or_mute(e, buf, &t, x0, x1, bottom, px);
            return;
        }
    }
    // the lines, newest at the bottom; closed, each lives 10 s and fades over its last 2
    let showing = open || always_plate;
    let mut sel: [(usize, f32); 16] = [(0, 0.0); 16];
    let mut k = 0usize;
    let mut i = n_lines;
    while i > 0 && k < most.min(16) {
        i -= 1;
        let Some(l) = lines[i] else { continue };
        let mut a = 1.0;
        if !showing {
            let age = l.age_ms as f32 / 1000.0;
            if age >= 10.0 {
                continue;
            }
            if age > 8.0 {
                a = (10.0 - age) / 2.0;
            }
        }
        sel[k] = (i, a);
        k += 1;
    }
    let lh = px * 1.32;
    let gap = px * 0.12;
    let w = x1 - x0;
    let mut y = bottom;
    e.outline(2.0, INK);
    for &(i, a) in sel.iter().take(k) {
        let Some(l) = lines[i] else { continue };
        let rows = rows_of(e, buf, &l, w, px, None);
        let h = rows as f32 * lh;
        if y - h < top {
            break;
        }
        y -= h;
        rows_of(e, buf, &l, w, px, Some((x0, y, right, a)));
        y -= gap;
    }
    e.outline(0.0, 0);
}

#[repr(C)]
pub struct Manifest {
    magic: u32, struct_size: u32, abi_min: u32, abi_max: u32, hook_table_version: u32, mod_version: u32,
    required_features: u32, optional_features: u32, state_bytes: u32, hook_count: u32, hooks: *const u8,
    mod_id: [u8; 32], mod_name: [u8; 48],
}
unsafe impl Sync for Manifest {}

const fn text<const N: usize>(s: &[u8]) -> [u8; N] {
    let mut o = [0u8; N];
    let mut i = 0;
    while i < s.len() {
        o[i] = s[i];
        i += 1;
    }
    o
}

#[no_mangle]
pub static gdmod_abi_version: u32 = 1 << 16;
#[no_mangle]
pub static gdmod_ui_abi: u32 = UI_ABI_1_1;

#[no_mangle]
pub static gd_mod_manifest: Manifest = Manifest {
    magic: 0x444D_4447, struct_size: 124, abi_min: 1 << 16, abi_max: 1 << 16, hook_table_version: 1, mod_version: 0x0001_0000,
    required_features: FEATURE_UI_DRAW, optional_features: 0, state_bytes: 0, hook_count: 0,
    hooks: core::ptr::null(), mod_id: text(b"gd.chat"), mod_name: text(b"Text chat"),
};
