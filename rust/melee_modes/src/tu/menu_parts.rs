//! port: what every menu screen of ours draws with: GObjs, SIS texts, joints, pictures, the description bar and a list's
//! cursor.
#![allow(non_snake_case, clippy::missing_safety_doc)]

use super::mnevent::ext::{
    GObj_Create, GObj_InitUserData, GObj_SetupGXLink, HSD_GObjFree, HSD_GObjObject_80390A70, HSD_GObjProc_RemoveProc, HSD_GObj_JObjCallback, HSD_GObj_SetupProc, HSD_JObjAddAnimAll, HSD_JObjAnimAll,
    HSD_JObjClearFlagsAll, HSD_JObjLoadJoint, HSD_JObjReqAnimAll, HSD_JObjSetFlagsAll,
};
use super::mnmain::{line_sis, mn_804D6BB4};
use super::nucleus_page::{fit, middle, rgba_to_gx};
use core::ptr::null_mut;
use melee_runtime::tu::gobj_native::{HSD_GObj_804D783C, HSD_GObj_CurrentInvokedProc, HSD_GObj_JObjKind};
use melee_runtime::tu::hsd_3A64::{HSD_SisLib_803A6754, HSD_SisLib_803A67EC, HSD_SisLib_803A6B98, HSD_SisLib_803A70A0};
use melee_runtime::tu::hsd_3A76::HSD_SisLib_8040CB00;
use melee_runtime::tu::sislib::{HSD_SisLib_803A5ACC, HSD_SisLib_803A5CC4, HSD_SisLib_803A6368, HSD_SisLib_804D7978};
use melee_types::*;
use std::vec::Vec;

/// Event Match's plane, where our screens stand (menu units, y up; SIS texts take -y).
pub(super) const Z: f32 = 17.0;
const STATUS_BUF: usize = 256;

pub(super) const CREAM: GXColor = GXColor { r: 0xca, g: 0xbc, b: 0x9f, a: 0xff };
pub(super) const GOLD: GXColor = GXColor { r: 0xff, g: 0xc8, b: 0x28, a: 0xff };
pub(super) const DIM: GXColor = GXColor { r: 0x86, g: 0x8a, b: 0xa8, a: 0xff };
pub(super) const WHITE: GXColor = GXColor { r: 0xff, g: 0xff, b: 0xff, a: 0xff };
pub(super) const BLACK: GXColor = GXColor { r: 0, g: 0, b: 0, a: 0xff };

pub(super) unsafe extern "C" fn gobj_gone(slot: *mut core::ffi::c_void) {
    *slot.cast::<*mut HSD_GObj>() = null_mut();
}

pub(super) unsafe fn gobj_new(slot: *mut *mut HSD_GObj, class: u16, p_link: u8) -> *mut HSD_GObj {
    let g = GObj_Create(class, p_link, 0x80);
    *slot = g;
    GObj_InitUserData(g, 0, Some(gobj_gone), slot.cast());
    g
}

/// One of the menu's models.
pub(super) unsafe fn model_new(slot: *mut *mut HSD_GObj, tree: *mut HSD_JObj) -> *mut HSD_GObj {
    let g = gobj_new(slot, 6, 7);
    HSD_GObjObject_80390A70(g, HSD_GObj_JObjKind, tree.cast());
    GObj_SetupGXLink(g, Some(HSD_GObj_JObjCallback), 4, 0x80);
    g
}

pub(super) unsafe fn gobj_free(g: *mut HSD_GObj) {
    if !g.is_null() {
        HSD_GObjFree(g);
    }
}

pub(super) unsafe fn proc_new(g: *mut HSD_GObj, f: unsafe extern "C" fn(*mut HSD_GObj)) {
    let p = HSD_GObj_SetupProc(g, Some(f), 0);
    (*p).set_flags_3(HSD_GObj_804D783C as u8);
}

pub(super) unsafe fn swap_proc(g: *mut HSD_GObj, f: unsafe extern "C" fn(*mut HSD_GObj)) {
    HSD_GObjProc_RemoveProc(HSD_GObj_CurrentInvokedProc);
    proc_new(g, f);
}

/// The menu's texts are a linked list: is `t` still on it?
pub(super) unsafe fn text_alive(t: *mut HSD_Text) -> bool {
    let mut p = HSD_SisLib_804D7978;
    while !p.is_null() {
        if p == t {
            return true;
        }
        p = (*p).next;
    }
    false
}

/// Free these texts; how many are still there afterwards.
pub(super) unsafe fn texts_free(texts: &[*mut HSD_Text]) -> usize {
    for &t in texts.iter().filter(|t| !t.is_null()) {
        HSD_SisLib_803A5CC4(t);
    }
    texts.iter().filter(|&&t| !t.is_null() && text_alive(t)).count()
}

/// A text on the main menu's canvas.
pub(super) unsafe fn text(x: f32, y: f32, font: f32, color: GXColor) -> *mut HSD_Text {
    text_on(mn_804D6BB4 as i32, [x, y, Z], font, color)
}

/// A text on any canvas.
pub(super) unsafe fn text_on(canvas: i32, at: [f32; 3], font: f32, color: GXColor) -> *mut HSD_Text {
    let t = HSD_SisLib_803A6754(0, canvas);
    [(*t).pos_x, (*t).pos_y, (*t).pos_z] = at;
    (*t).font_size = Vec2 { x: font, y: font };
    (*t).default_kerning = 1;
    (*t).text_color = color;
    t
}

pub(super) unsafe fn put(t: *mut HSD_Text, entry: usize, old: &mut String, new: &str) {
    if *old != new {
        HSD_SisLib_803A70A0(t, entry as i32, Some(new));
        *old = new.into();
    }
}

pub(super) unsafe fn show(j: *mut HSD_JObj, on: bool) {
    if on {
        HSD_JObjClearFlagsAll(j, JOBJ_HIDDEN as u32);
    } else {
        HSD_JObjSetFlagsAll(j, JOBJ_HIDDEN as u32);
    }
}

/// A model of the disc's, at its first frame.
pub(super) unsafe fn load(desc: *const StaticModelDesc) -> *mut HSD_JObj {
    let tree = HSD_JObjLoadJoint((*desc).joint);
    HSD_JObjAddAnimAll(tree, (*desc).animjoint, (*desc).matanim_joint, (*desc).shapeanim_joint);
    HSD_JObjReqAnimAll(tree, 0.0);
    HSD_JObjAnimAll(tree);
    tree
}

pub(super) unsafe fn joint_no(tree: *mut HSD_JObj, n: i32) -> *mut HSD_JObj {
    let mut j = null_mut();
    // straight to the walk: the variadic way in allocates, and this runs for every part on every frame
    melee_runtime::tu::lbspdisplay::lb_80011E24(tree, &raw mut j, &[n, -1]);
    j
}

/// Joint `left` of a model, depth first (as [`joint_no`]), with its material animation where the model has one.
pub(super) unsafe fn desc_at(mut j: *mut HSD_Joint, mut m: *mut HSD_MatAnimJoint, left: &mut usize) -> Option<(*mut HSD_Joint, *mut HSD_MatAnimJoint)> {
    while !j.is_null() {
        if *left == 0 {
            return Some((j, m));
        }
        *left -= 1;
        if (*j).flags & JOBJ_INSTANCE as u32 == 0 {
            let c = desc_at((*j).child, if m.is_null() { m } else { (*m).child }, left);
            if c.is_some() {
                return c;
            }
        }
        j = (*j).next;
        m = if m.is_null() { m } else { (*m).next };
    }
    None
}

/// A picture's tiles, on a texture's alignment.
#[repr(C, align(32))]
#[derive(Clone, Copy)]
struct Tile([u8; 64]);

/// A texture we write. Drops its copy in the renderer's cache with itself.
pub(super) struct Picture {
    tiles: Vec<Tile>,
    desc: Box<HSD_ImageDesc>,
}

impl Picture {
    /// `format`: GX's (0 I4, 6 RGBA8, 14 CMPR).
    pub fn new(w: usize, h: usize, format: u32) -> Picture {
        let bytes = melee_runtime::tu::lbspdisplay::ext::GXGetTexBufferSize(w as u16, h as u16, format, 0, 0) as usize;
        let mut tiles = vec![Tile([0; 64]); bytes.div_ceil(64)];
        let image_ptr = tiles.as_mut_ptr().cast();
        Picture { tiles, desc: Box::new(image_desc(image_ptr, w, h, format)) }
    }
    /// The middle of a site's picture, in the shape `w` by `h`.
    pub fn of_site(px: &[u8], w: usize, h: usize) -> Picture {
        let (px, w, h) = middle(px, w, h);
        let mut p = Picture::new(w, h, 6);
        p.write(&rgba_to_gx(&px, w, h));
        p
    }
    /// `gx`: the bytes as GX reads them.
    pub fn write(&mut self, gx: &[u8]) {
        for (t, px) in self.tiles.iter_mut().zip(gx.chunks(64)) {
            t.0[..px.len()].copy_from_slice(px);
        }
        self.forget();
    }
    pub fn desc(&mut self) -> *mut HSD_ImageDesc {
        &mut *self.desc
    }
    /// The GX bridge copies a texture once per address and keeps the copy (`GXInvalidateTexAll` does nothing in this
    /// port): drop it, or the next picture at this address shows the old one. The renderer only reads its own copies,
    /// taken on this thread at the draw, so neither this nor freeing the buffer pulls anything from under it.
    fn forget(&mut self) {
        texels_changed(self.tiles.as_mut_ptr().cast(), self.tiles.len() * 64);
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        self.forget();
    }
}

/// Texture memory was written, or is about to be freed.
fn texels_changed(at: *mut u8, len: usize) {
    // `gxbridge::forget_range`, behind the hook the movie player uses
    melee_runtime::tu::lbmthp::ext::DCStoreRange(at.cast(), len as u32);
}

fn image_desc(image_ptr: *mut u8, w: usize, h: usize, format: u32) -> HSD_ImageDesc {
    HSD_ImageDesc { image_ptr, width: w as u16, height: h as u16, format: format as _, mipmap: 0, minLOD: 0.0, maxLOD: 0.0 }
}

/// Pixel `x`, `y` of an I4 picture `w` wide: its byte, and the shift there.
pub(super) fn i4(w: usize, x: usize, y: usize) -> (usize, u32) {
    ((y / 8 * (w / 8) + x / 8) * 32 + y % 8 * 4 + x % 8 / 2, if x % 2 == 0 { 4 } else { 0 })
}

/// The description bar: a name in its grey header and up to two lines below.
pub(super) struct Bar {
    pub title: *mut HSD_Text,
    pub status: *mut HSD_Text,
    /// The disc's own description line, whose header `line_sis` copies.
    retail_line: *mut u8,
    buf: Box<[u8; STATUS_BUF]>,
    shown: (String, String),
}

impl Bar {
    pub fn new() -> Bar {
        Bar { title: null_mut(), status: null_mut(), retail_line: null_mut(), buf: Box::new([0; STATUS_BUF]), shown: Default::default() }
    }

    pub unsafe fn build(&mut self) {
        // Event Match's two lines, and the name where it has the event's record
        self.title = text(-9.3, 6.9, 0.03, BLACK);
        (*self.title).default_fitting = 1;
        (*self.title).box_size_x = 18.6 / 0.03;
        HSD_SisLib_803A6B98(self.title, 0.0, 0.0, Some(""));
        self.status = HSD_SisLib_803A5ACC(0, mn_804D6BB4 as i32, -9.5, 8.0, Z, 364.68332, 38.38772);
        (*self.status).font_size = Vec2 { x: 0.0521, y: 0.0521 };
        HSD_SisLib_803A6368(self.status, 0x155);
        self.retail_line = (*self.status).sis_buffer;
        (*self.status).sis_buffer = line_sis(self.retail_line, b"", self.buf.as_mut_ptr());
    }

    /// True: another line than before.
    pub unsafe fn set(&mut self, title: &str, line: &str) -> bool {
        put(self.title, 0, &mut self.shown.0, title);
        if line == self.shown.1 {
            return false;
        }
        (*self.status).sis_buffer = line_sis(self.retail_line, wrap(line).as_bytes(), self.buf.as_mut_ptr());
        self.shown.1 = line.into();
        true
    }
}

/// A screen that was left: how many of its texts outlived it, and the frames spent waiting for its objects to go.
pub(super) struct Left {
    pub texts: usize,
    pub frames: u32,
}

/// Once the engine has destroyed the objects of a screen that was left (or after a second), drop its `view` and report.
pub(super) unsafe fn drop_left<V>(name: &str, view: &mut Option<V>, left: fn(&mut V) -> &mut Option<Left>, gobjs: &[*mut HSD_GObj], now: bool) {
    let Some(l) = view.as_mut().and_then(|v| left(v).as_mut()) else { return };
    l.frames += 1;
    let live = gobjs.iter().filter(|g| !g.is_null()).count();
    if live == 0 || l.frames > 60 || now {
        let texts = l.texts;
        eprintln!("{name}: closed, gobjs {live}, texts {texts}");
        let gone = view.take();
        if live != 0 || texts != 0 {
            // something of ours is still there and may still draw: it keeps the pictures and the line buffer
            core::mem::forget(gone);
        }
    }
}

/// The disc font's glyphs for `s`: each one's tile, and what the kerning takes off the left and right of its 34 columns.
pub(super) fn glyphs(s: &str) -> Vec<(usize, i32, i32)> {
    let mut src = [0u8; 0x80];
    let n = s.len().min(0x7f);
    src[..n].copy_from_slice(&s.as_bytes()[..n]);
    let mut out = [0u8; 0x80 * 7 + 2];
    let len = unsafe { HSD_SisLib_803A67EC(out.as_mut_ptr(), src.as_ptr()) } as usize;
    let (mut at, mut found) = (0, Vec::new());
    while at < len {
        match out[at] {
            0xa => at += 5,
            0xb => at += 1,
            hi => {
                let g = (u16::from_be_bytes([hi, out[at + 1]]) as usize).saturating_sub(0x2000);
                let k = HSD_SisLib_8040CB00.get(g * 2..g * 2 + 2).unwrap_or(&[0; 2]);
                found.push((g, k[0] as i32, k[1] as i32));
                at += 2;
            }
        }
    }
    found
}

/// The width of `s` as the kerned disc font draws it (as `HSD_SisLib_803A8134` measures it), in the font's own units
/// (a full glyph is 32).
pub(super) fn width(s: &str) -> f32 {
    glyphs(s).iter().map(|(_, l, r)| 34 - l - r).sum::<i32>() as f32
}

/// Where each of these names starts on a line of `room` font units, evenly spaced.
pub(super) fn places(names: &[&str], room: f32) -> Vec<f32> {
    let wide: f32 = names.iter().map(|n| width(n)).sum();
    let gap = ((room - wide) / (names.len() - 1) as f32).min(40.0); // semantics: allow(menu drawing)
    let mut x = 0.0;
    let place = |n: &&str| {
        let at = x;
        x += width(n) + gap;
        at
    };
    names.iter().map(place).collect()
}

/// A text whose box is too narrow is squeezed to this much of its width at most.
const SQUEEZE: f32 = 0.62;

/// `s` as a text of `font` shows it in `room` menu units, and the font for it: the letters get smaller, down to `least`;
/// then the text's box (`room / font` wide, `default_fitting`) squeezes them; then it is cut.
pub(super) fn fit_text(s: &str, room: f32, font: f32, least: f32) -> (String, f32) {
    let whole = fit(s, 80);
    let font = font.min(room / width(&whole).max(1.0)).max(least); // semantics: allow(menu drawing)
    let fits = |t: &String| width(t) * font * SQUEEZE <= room;
    let n = whole.len();
    (std::iter::once(whole).chain((1..n).rev().map(|n| fit(s, n))).find(fits).unwrap_or_default(), font)
}

/// The description bar's line, in the scale of its text.
pub(super) const LINE_W: f32 = 364.68332 * 256.0 / 179.0;

/// `s` on one or two lines of the description bar: a new line for the second sentence, as the menu's own texts have it,
/// or else in the middle. The bar squeezes a line that is a little too long, as it does the disc's.
pub(super) fn wrap(s: &str) -> String {
    wrap_to(s, LINE_W)
}

/// [`wrap`] for lines of another width.
pub(super) fn wrap_to(s: &str, room: f32) -> String {
    if s.contains('\n') {
        return s.into();
    }
    let longest = |at: usize| width(&s[..at]).max(width(&s[at + 1..])); // semantics: allow(menu drawing)
    let breaks = || s.match_indices(' ').map(|(at, _)| at);
    let sentence = breaks().filter(|&at| s[..at].ends_with('.')).last().filter(|&at| longest(at) <= room * 1.3);
    let at = match sentence {
        Some(at) => at,
        None if width(s) <= room => return s.into(),
        None => match breaks().min_by(|&a, &b| longest(a).total_cmp(&longest(b))) {
            Some(at) => at,
            None => return s.into(),
        },
    };
    format!("{}\n{}", &s[..at], &s[at + 1..])
}

/// A selection in a list of `lines` visible rows.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Cursor {
    pub top: usize,
    pub cur: usize,
}

impl Cursor {
    /// To row `to` of `rows`, scrolled so it shows; true = the row changed.
    pub fn go(&mut self, to: usize, rows: usize, lines: usize) -> bool {
        let to = to.min(rows.saturating_sub(1));
        let moved = to != self.cur;
        self.cur = to;
        self.top = self.top.min(to).max((to + 1).saturating_sub(lines)).min(rows.saturating_sub(lines));
        moved
    }

    /// `n` rows on, stopping at the ends.
    pub fn by(&mut self, n: isize, rows: usize, lines: usize) -> bool {
        self.go(self.cur.saturating_add_signed(n), rows, lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_clamps_and_scrolls() {
        let mut c = Cursor::default();
        assert!(!c.by(-1, 12, 5));
        assert!(c.by(6, 12, 5));
        assert_eq!(c, Cursor { top: 2, cur: 6 });
        assert!(c.by(99, 12, 5));
        assert_eq!(c, Cursor { top: 7, cur: 11 });
        assert!(c.go(3, 4, 5), "the list got shorter");
        assert_eq!(c, Cursor { top: 0, cur: 3 });
        assert!(c.go(0, 0, 5), "and then empty");
        assert_eq!(c, Cursor::default());
    }

    #[test]
    fn width_is_the_kerned_advance() {
        assert_eq!(width(""), 0.0);
        assert_eq!(width("AA"), 2.0 * width("A"));
        assert!(width("i") < width("W"));
        assert!(width("Fighters") < 8.0 * 32.0);
    }

    #[test]
    fn smaller_then_squeezed_then_cut() {
        let s = "Monochrome Animelee";
        let w = width(s) * 0.04;
        assert_eq!(fit_text(s, w * 1.01, 0.04, 0.03), (s.into(), 0.04));
        let (t, font) = fit_text(s, w * 0.8, 0.04, 0.03);
        assert!(t == s && font > 0.03 && font < 0.04);
        assert_eq!(fit_text(s, w * 0.75 * 0.63, 0.04, 0.03), (s.into(), 0.03));
        let (t, font) = fit_text(s, w * 0.75 * 0.6, 0.04, 0.03);
        assert!(t.starts_with("Monochrome") && t.ends_with("...") && font == 0.03);
        assert_eq!(fit_text(s, w * 0.63, 0.04, 0.04), (s.into(), 0.04)); // letters of one size
    }

    #[test]
    fn wrap_at_the_sentence_or_the_middle() {
        assert_eq!(wrap("Loading mods..."), "Loading mods...");
        assert_eq!(wrap("SSBM Nucleus can't be reached. Showing saved mods."), "SSBM Nucleus can't be reached.\nShowing saved mods.");
        assert_eq!(wrap("Fox skin, by Someone. 12 downloads."), "Fox skin, by Someone.\n12 downloads.");
        // too long for that: in the middle, and nothing is lost
        let long = "Fighter skin, by Somebody With A Rat... 1234 downloads.";
        let two = wrap(long);
        assert_eq!((two.lines().count(), two.replace('\n', " ")), (2, long.to_string()));
        assert!(two.lines().all(|l| width(l) <= LINE_W * 1.3));
        assert_eq!(wrap("Unbroken"), "Unbroken");
    }

    #[test]
    fn a_line_too_long_keeps_its_end() {
        // a retail line's header, up to its first kerned run
        let mut retail = [0x07u8, 1, 2, 0x0c, 9, 9, 9, 0x18, 0];
        let sis = |retail: &mut [u8], line: &str| {
            let mut buf = [0xeeu8; STATUS_BUF + 8];
            unsafe { line_sis(retail.as_mut_ptr(), line.as_bytes(), buf.as_mut_ptr()) };
            assert!(buf[255..].iter().all(|&b| b == 0xee));
            let end = buf.iter().rposition(|&b| b != 0xee).unwrap();
            buf[..=end].to_vec()
        };
        let head = 8;
        let short = sis(&mut retail, "A b\nc");
        assert_eq!((&short[..head], short.len()), (&retail[..head], head + 3 * 2 + 2 + 4));
        for n in 100..300 {
            for lead in ["", " "] {
                let s = sis(&mut retail, &format!("{lead}{}", "W".repeat(n)));
                assert!(s.ends_with(&[0x19, 0x0f, 0x0d, 0]), "{n}");
                // whole glyphs only
                assert_eq!((s.len() - head - 4 - lead.len()) % 2, 0, "{n}");
                assert_eq!(s.len(), (head + 4 + lead.len() + n * 2).min(255 - (255 - head - 4 - lead.len()) % 2));
            }
        }
    }
}
