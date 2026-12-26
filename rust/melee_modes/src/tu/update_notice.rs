//! The update notice on the main menu (design: _research/melee-rs-download-and-updater-2026-12-10.md §1 #21).
//!
//! Two lines of SIS text in the disc's own font (as the NUCLEUS row's label, mnmain.rs `nucleus_text_make`), drawn on the
//! menu's text canvas at the top right, only on the top-level main menu (so never in a match). X picks "Update now",
//! Y "Later" (the main menu has no use for X or Y). The host (melee/src/updater) fills [`set`] from its worker thread
//! and reads [`take_pick`]; the menu side only does a `try_lock` per frame, so a busy worker never holds a frame.
//!
//! Every string here is a PLACEHOLDER until the owner approves its wording (owner rule: in-game strings need his OK).
#![allow(static_mut_refs, clippy::missing_safety_doc)]

use core::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use melee_types::*;
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub line1: String,
    pub line2: String,
    /// X does something (an update is staged and the folder is writable)
    pub can_update: bool,
    /// Y does something (not a required update)
    pub can_later: bool,
}

static NOTICE: Mutex<Option<Notice>> = Mutex::new(None);
static GEN: AtomicU32 = AtomicU32::new(0);
/// 0 none, 1 update now, 2 later
static PICK: AtomicI32 = AtomicI32::new(0);
pub const PICK_NOW: i32 = 1;
pub const PICK_LATER: i32 = 2;

/// Show `n` (None hides the notice). Called off the game thread.
pub fn set(n: Option<Notice>) {
    if let Ok(mut g) = NOTICE.lock() {
        if *g != n {
            *g = n;
            GEN.fetch_add(1, Ordering::Release);
        }
    }
}

/// The player's pick since the last call (0 none).
pub fn take_pick() -> i32 {
    PICK.swap(0, Ordering::AcqRel)
}

/// The notice the menu currently draws (tests, logs).
pub fn current() -> Option<Notice> {
    NOTICE.lock().ok().and_then(|g| g.clone())
}

// ---- the menu side (game thread only) ----

static mut TEXTS: [*mut HSD_Text; 2] = [core::ptr::null_mut(); 2];
static mut DRAWN_GEN: u32 = u32::MAX;
static mut SHOWN: Option<Notice> = None;

const BOX_W: f32 = 420.0;
const FONT: f32 = 0.035; // the description bar's size (mn_80229A7C)
/// Text box origin (menu world units, SIS y down) of line 1; line 2 is LINE_DY below. Tuned on screenshots;
/// `MELEE_UPDATE_NOTICE_POS=x,y,dy` overrides, for checks.
const POS: (f32, f32, f32) = (14.4, -8.7, 1.05);

fn tune() -> (f32, f32, f32) {
    static V: std::sync::OnceLock<(f32, f32, f32)> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        let v: std::vec::Vec<f32> = std::env::var("MELEE_UPDATE_NOTICE_POS").map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default();
        (*v.first().unwrap_or(&POS.0), *v.get(1).unwrap_or(&POS.1), *v.get(2).unwrap_or(&POS.2))
    })
}

/// A new menu scene: the old scene's texts went with its heap.
pub unsafe fn scene_enter() {
    TEXTS = [core::ptr::null_mut(); 2];
    DRAWN_GEN = u32::MAX;
}

unsafe fn free_texts() {
    for t in TEXTS.iter_mut() {
        if !t.is_null() {
            melee_runtime::tu::sislib::HSD_SisLib_803A5CC4(*t);
        }
        *t = core::ptr::null_mut();
    }
}

unsafe fn make(canvas: i32, i: usize, s: &str, gold: bool) -> *mut HSD_Text {
    let t = melee_runtime::tu::hsd_3A64::HSD_SisLib_803A6754(0, canvas);
    if t.is_null() {
        return t;
    }
    let (x, y, dy) = tune();
    (*t).pos_x = x;
    (*t).pos_y = y + dy * i as f32;
    (*t).pos_z = 17.0;
    (*t).box_size_x = BOX_W;
    (*t).box_size_y = 40.0;
    (*t).font_size.x = FONT;
    (*t).font_size.y = FONT;
    (*t).default_alignment = 2; // right
    (*t).default_kerning = 1;
    // the retail plates' colours: gold heading, white line
    (*t).text_color = if gold { _GXColor { r: 0xf0, g: 0xc0, b: 0x50, a: 0xff } } else { _GXColor { r: 0xff, g: 0xff, b: 0xff, a: 0xff } };
    melee_runtime::tu::hsd_3A64::HSD_SisLib_803A6B98(t, 0.0, 0.0, Some(s));
    t
}

/// Once per menu frame (mn_80229624, every menu kind's input read): draw or hide the notice, and take X / Y on the
/// top-level main menu. Returns the input bits with X / Y removed when the notice used them.
pub unsafe fn frame(canvas: i32, on_main: bool, buttons: u32, x_bit: u32, y_bit: u32) -> u32 {
    let gen = GEN.load(Ordering::Acquire);
    if gen != DRAWN_GEN {
        if let Ok(g) = NOTICE.try_lock() {
            SHOWN = g.clone();
            DRAWN_GEN = gen;
            free_texts();
        }
    }
    let Some(n) = SHOWN.as_ref() else { return buttons };
    if TEXTS[0].is_null() && on_main {
        TEXTS[0] = make(canvas, 0, &n.line1.clone(), true);
        TEXTS[1] = make(canvas, 1, &n.line2.clone(), false);
    }
    for t in TEXTS {
        if !t.is_null() {
            (*t).hidden = (!on_main) as _;
        }
    }
    if !on_main {
        return buttons;
    }
    let mut b = buttons;
    if b & x_bit != 0 && n.can_update {
        PICK.store(PICK_NOW, Ordering::Release);
        b &= !x_bit;
    }
    if b & y_bit != 0 && n.can_later {
        PICK.store(PICK_LATER, Ordering::Release);
        SHOWN = None;
        free_texts();
        b &= !y_bit;
    }
    b
}
