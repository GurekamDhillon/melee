//! port: a list on a select screen (`MELEE_LOOKS=1`): the select's own name-list plate, loaded a second time, with a title,
//! five rows, a highlight and two lines of help. Whose list it is and what its rows mean is its caller's
//! (`mncharsel_looks.rs`).
#![allow(non_snake_case, static_mut_refs)]

use super::looks::{Row, LINES};
use super::menu_parts::{gobj_free, gobj_new, joint_no, show, text_on, texts_free, width, wrap_to, Cursor, DIM, WHITE};
use super::mnevent::ext::{GObj_SetupGXLink, HSD_GObjObject_80390A70, HSD_GObj_JObjCallback, HSD_JObjLoadJoint};
use super::mnnucleus::{joint, keep, quads, tint_list, HILITE_COLOR};
use super::nucleus_page::fit;
use core::ptr::{addr_of_mut, null_mut};
use melee_runtime::tu::gobj_native::HSD_GObj_JObjKind;
use melee_runtime::tu::hsd_3A64::{HSD_SisLib_803A6B98, HSD_SisLib_803A6B98_bytes, HSD_SisLib_803A70A0, HSD_SisLib_803A74F0};
use melee_types::*;

/// Where a list stands and what it is made of, in the select's units (y up).
#[derive(Clone, Copy)]
pub(super) struct Place {
    pub canvas: i32,
    pub gx_link: u8,
    /// The name list's plate: its descriptor, and its own left, bottom, right and top.
    pub plate: *mut HSD_Joint,
    pub plate_box: [f32; 4],
    pub left: f32,
    pub bottom: f32,
    pub width: f32,
}

// ---- layout. The plate is ruled into eight lines: the title, the five rows and the help fill them.
const HEIGHT: f32 = 13.2;
/// From the plate's top to the middle of its first line, and from line to line, as parts of its height.
const FIRST: f32 = 1.31 / 17.28;
const PITCH: f32 = 2.1 / 17.28;
/// In front of the coins, which stand at 1.
const Z: f32 = 1.7;
/// The texts keep clear of the frame, which is thicker on the right.
const PAD_LEFT: f32 = 0.9;
const PAD_RIGHT: f32 = 1.27;
const TAG_GAP: f32 = 0.4;
/// The marks for more have a column of their own in a list that scrolls.
const MARKS: f32 = 0.95;
/// The name list's yellow, which its first lines have.
const YELLOW: GXColor = GXColor { r: 255, g: 255, b: 0, a: 255 };
const TITLE_FONT: f32 = 0.046;
const ROW_FONT: f32 = 0.040;
const TAG_FONT: f32 = 0.031;
const HELP_FONT: f32 = 0.034;
/// A name is squeezed to this much of its width at most, then cut.
const SQUEEZE: f32 = 0.7;
/// Behind the plate, which lets half of what it covers through.
const BACKING: [u8; 4] = [0, 0, 0, 225];
/// The name list opens and closes over ten frames.
const GROW: u32 = 10;

#[derive(Default)]
struct Shown {
    /// With the room its texts had, and whether it was the one under the cursor.
    rows: [(Row, f32, bool); LINES],
    help: String,
}

pub(super) struct List {
    at: Place,
    gobj: *mut HSD_GObj,
    title: *mut HSD_Text,
    /// One each, as the help: the box a line is squeezed into is the text's.
    names: [*mut HSD_Text; LINES],
    rights: *mut HSD_Text,
    help: [*mut HSD_Text; 2],
    shown: Shown,
    /// How far it is open, up to [`GROW`]; and that it closes.
    grown: u32,
    leaving: bool,
}

/// How far below the plate's top the middle of line `i` is.
fn down(i: usize) -> f32 {
    (FIRST + PITCH * i as f32) * HEIGHT
}

/// Our joints, by their number in the tree: the backing, the plate, its two marks, the highlight.
const BACK: i32 = 1;
const PLATE: i32 = 2;
const MORE_BELOW: i32 = 3;
const MORE_ABOVE: i32 = 4;
const HILITE: i32 = 5;

/// The descriptors every list is loaded from: the plate alone, without what follows it in the select's model, between two
/// quads of ours in its material.
unsafe fn tree(plate: *mut HSD_Joint) -> *mut HSD_Joint {
    static mut TREE: Option<[*mut HSD_Joint; 4]> = None;
    let [root, back, own, hilite] = *TREE.get_or_insert_with(|| {
        // one unit wide and high, up from the bottom left
        let quad = |color| {
            let mut j = joint(JOBJ_XLU as u32 | 8, 0.0, 0.0, 0.0);
            j.u.dobjdesc = quads((11, 1, 5), tint_list([0.0, 0.0, 1.0, 1.0], color));
            keep(j)
        };
        let [back, own, hilite] = [quad(BACKING), keep(joint(0, 0.0, 0.0, 0.0)), quad(HILITE_COLOR)];
        (*back).next = own;
        let mut root = joint(JOBJ_ROOT_XLU as u32, 0.0, 0.0, 0.0);
        root.child = back;
        [keep(root), back, own, hilite]
    });
    *own = *plate;
    (*own).next = hilite;
    // the last select's material is gone with its archive
    for ours in [back, hilite] {
        (*(*ours).u.dobjdesc).mobjdesc = (*(*plate).u.dobjdesc).mobjdesc;
    }
    root
}

impl List {
    pub fn new(at: Place) -> List {
        List { at, gobj: null_mut(), title: null_mut(), names: [null_mut(); LINES], rights: null_mut(), help: [null_mut(); 2], shown: Shown::default(), grown: 0, leaving: false }
    }

    /// The list has its final address: the engine clears `gobj` when it destroys the object. `title` is the game's own
    /// string, which may be Shift-JIS.
    pub unsafe fn build(&mut self, title: &core::ffi::CStr) {
        let g = gobj_new(addr_of_mut!(self.gobj), 4, 5);
        HSD_GObjObject_80390A70(g, HSD_GObj_JObjKind, HSD_JObjLoadJoint(tree(self.at.plate)).cast());
        GObj_SetupGXLink(g, Some(HSD_GObj_JObjCallback), self.at.gx_link, 0x81);
        let left = self.at.left + PAD_LEFT;
        self.title = self.text(left, 0, TITLE_FONT, YELLOW);
        HSD_SisLib_803A6B98_bytes(self.title, 0.0, 0.0, Some(title.to_bytes()));
        self.rights = self.text(left, 1, TAG_FONT, YELLOW);
        (*self.rights).default_alignment = 2;
        for i in 0..LINES {
            HSD_SisLib_803A6B98(self.rights, 0.0, i as f32 * PITCH * HEIGHT / TAG_FONT, Some(""));
            self.names[i] = self.text(left, 1 + i, ROW_FONT, WHITE);
        }
        self.help = [0, 1].map(|i| self.text(left, 1 + LINES + i, HELP_FONT, WHITE));
        for t in self.names.into_iter().chain(self.help) {
            // a line too long is squeezed, as the name list's are
            (*t).default_fitting = 1;
            HSD_SisLib_803A6B98(t, 0.0, 0.0, Some(""));
        }
        self.draw(Cursor::default(), 0);
    }

    /// A text that starts on line `line`.
    unsafe fn text(&self, x: f32, line: usize, font: f32, color: GXColor) -> *mut HSD_Text {
        let t = text_on(self.at.canvas, [x, down(line) - 16.0 * font - self.at.bottom - HEIGHT, Z], font, color);
        (*t).x4C = 1; // behind the hand, as the doors' texts
        t
    }

    unsafe fn texts(&self) -> [*mut HSD_Text; 4 + LINES] {
        let ([a, b, c, d, e], [f, g]) = (self.names, self.help);
        [self.title, self.rights, a, b, c, d, e, f, g]
    }

    /// The list is open far enough to be read, and takes input.
    pub fn ready(&self) -> bool {
        self.grown == GROW && !self.leaving
    }

    pub fn leave(&mut self) {
        self.leaving = true;
    }

    pub fn gone(&self) -> bool {
        self.leaving && self.grown == 0
    }

    /// Once a frame: the plate grows as the name list's does; then the highlight and the marks for more.
    pub unsafe fn draw(&mut self, c: Cursor, rows: usize) {
        self.grown = if self.leaving { self.grown.saturating_sub(1) } else { (self.grown + 1).min(GROW) };
        let tree = (*self.gobj).hsd_obj.cast();
        let [x0, y0, x1, y1] = self.at.plate_box;
        let (sx, sy) = (self.at.width / (x1 - x0), HEIGHT / (y1 - y0) * (self.grown as f32 / GROW as f32)); // semantics: allow(menu drawing)
        let set = |j: *mut HSD_JObj, at: [f32; 3], scale: [f32; 3]| {
            super::hsd::HSD_JObjSetTranslate(j, &Vec3 { x: at[0], y: at[1], z: at[2] });
            super::hsd::HSD_JObjSetScale(j, &Vec3 { x: scale[0], y: scale[1], z: scale[2] });
        };
        set(joint_no(tree, BACK), [self.at.left + 0.2, self.at.bottom + 0.2, Z - 0.25], [self.at.width - 0.4, (y1 - y0) * sy - 0.4, 1.0]);
        set(joint_no(tree, PLATE), [self.at.left - x0 * sx, self.at.bottom - y0 * sy, Z - 0.2], [sx, sy, 0.1]);
        let ready = self.ready();
        for t in self.texts() {
            (*t).hidden = !ready as u8;
        }
        // beside the first and the last row; they are the plate's children, whose stretch is undone
        for (j, on, line) in [(MORE_ABOVE, c.top > 0, 1), (MORE_BELOW, c.top + LINES < rows, LINES)] {
            let at = [x1 - (PAD_RIGHT + 0.3) / sx, y1 - down(line) / HEIGHT * (y1 - y0), 1.0]; // semantics: allow(menu drawing)
            set(joint_no(tree, j), at, [0.8 / sx, 0.8 / sy, 1.0]); // semantics: allow(menu drawing)
            show(joint_no(tree, j), ready && on);
        }
        let row = self.at.bottom + HEIGHT - down(1 + c.cur - c.top) - PITCH * HEIGHT / 2.0;
        set(joint_no(tree, HILITE), [self.at.left + 0.45, row, Z - 0.1], [self.at.width - 0.45 - 0.82, PITCH * HEIGHT, 1.0]);
        show(joint_no(tree, HILITE), ready && rows > 0);
    }

    /// The rows on screen, `on` the one under the cursor, and the line under them. `all`: how many the list has.
    pub unsafe fn write(&mut self, rows: &[Row], on: usize, all: usize, help: &str) {
        let wide = self.at.width - PAD_LEFT - PAD_RIGHT - if all > LINES { MARKS } else { 0.0 };
        (*self.rights).pos_x = self.at.left + PAD_LEFT + wide;
        for (i, (&t, was)) in self.names.iter().zip(&mut self.shown.rows).enumerate() {
            let new = (rows.get(i).cloned().unwrap_or_default(), wide, i == on);
            if new == *was {
                continue;
            }
            let Row { name, right, dim } = &new.0;
            let tag = if right.is_empty() { 0.0 } else { width(right) * TAG_FONT + TAG_GAP };
            let room = (wide - tag) / ROW_FONT;
            (*t).box_size_x = room;
            HSD_SisLib_803A70A0(t, 0, Some(&cut(name, room / SQUEEZE)));
            HSD_SisLib_803A74F0(t, 0, if *dim { &DIM } else { &WHITE });
            HSD_SisLib_803A70A0(self.rights, i as i32, Some(right));
            HSD_SisLib_803A74F0(self.rights, i as i32, if new.2 { &WHITE } else { &YELLOW }); // yellow is lost on the highlight
            *was = new;
        }
        if self.shown.help != help {
            let room = (self.at.width - PAD_LEFT - PAD_RIGHT) / HELP_FONT;
            let two = wrap_to(help, room);
            let mut lines = two.lines();
            for t in self.help {
                (*t).box_size_x = room;
                HSD_SisLib_803A70A0(t, 0, Some(&lines.next().map_or(String::new(), |l| cut(l, room / SQUEEZE))));
            }
            self.shown.help = help.into();
        }
    }

    /// Free everything; how many GObjs and texts are still there.
    pub unsafe fn free(&mut self) -> (usize, usize) {
        let texts = texts_free(&self.texts());
        gobj_free(self.gobj);
        // the engine writes it from outside
        (!core::ptr::addr_of!(self.gobj).read_volatile().is_null() as usize, texts)
    }
}

/// `s` as the font draws it, cut to `room` of the font's units.
fn cut(s: &str, room: f32) -> String {
    if s.is_empty() {
        return String::new();
    }
    (1..=s.len().min(40)).rev().map(|n| fit(s, n)).find(|t| width(t) <= room).unwrap_or_default()
}
