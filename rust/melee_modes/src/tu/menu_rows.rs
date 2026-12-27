//! port: rows of ours on the menus made of plates (mnmain.rs), and what they ask the host to start. Retail's rows keep
//! their numbers: ours take the one after the last, or one that retail hides.
#![allow(non_snake_case, static_mut_refs, clippy::missing_safety_doc)]

use super::menu_parts::{glyphs, i4, joint_no, Picture};
use super::mnmain::ext::{lbAudioAx_80024030, HSD_GObjFree};
use super::mnmain::{mn_80229A04, mn_803EAE68, mn_803EAE7C, mn_804A04F0, sfxForward, MainMenuData};
use super::mnrows::Line;
use super::mnsettings;
use super::nucleus_card::first_tobj;
use super::slippi_online::{enabled, row_of, LADDER_ON, MODE_RANKED};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
use melee_runtime::tu::sislib_font::{HSD_SisLib_FontAtlas, HSD_SISLIB_FONT_GLYPHS};
use melee_types::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::vec::Vec;

/// The NUCLEUS row's number, and its light's (`mn_8022BFBC`).
pub const NUCLEUS_SEL: i32 = 5;

/// The host's word on whose game this is, before a menu asks: a player's has our rows.
pub static PLAYER: AtomicBool = AtomicBool::new(false);

/// The menus have our rows: in a player's game. `MELEE_NUCLEUS_PAGE=1` or `=0` decides for any run (read once).
pub fn nucleus_enabled() -> bool {
    #[cfg(test)]
    if let Some(on) = tests::SWITCH.get() {
        return on;
    }
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| rows_on(std::env::var("MELEE_NUCLEUS_PAGE").ok().as_deref(), PLAYER.load(Relaxed)))
}

fn rows_on(said: Option<&str>, player: bool) -> bool {
    match said {
        Some("1") => true,
        Some("0") => false,
        _ => player,
    }
}

pub struct Extra {
    pub kind: i32, // the menu, and the row's number there
    pub sel: i32,
    pub label: &'static str,
    pub line: fn() -> &'static str, // for the description bar, read when the cursor comes to the row
    /// A row may turn grey, but not come or go, while its menu is up: the plates are built with the menu.
    pub shown: fn() -> Shown,
    pub open: unsafe fn() -> bool, // A. true: a page of ours has the menu now
    panel: AnimLoopSettings,       // the picture under "Next Screen", one of the disc's
}

#[derive(PartialEq, Debug)]
pub enum Shown {
    Hidden,
    Grey, // it keeps its place, and its line says why
    On,
}

/// The line of a row that restarts the game, and what it is while nothing can.
fn line_or_closed(line: &'static str) -> &'static str {
    host().and_then(|h| (h.closed)()).unwrap_or(line)
}
fn restarts() -> Shown {
    match host() {
        None => Shown::Hidden,
        Some(h) => if (h.closed)().is_some() { Shown::Grey } else { Shown::On },
    }
}

static EXTRAS: [Extra; 6] = [
    Extra { kind: MENU_KIND_MAIN as i32, sel: NUCLEUS_SEL, label: "Nucleus", line: || "Browse mods from SSBM Nucleus.", shown: || Shown::On, open: super::mnnucleus::open, panel: picture(3250.0) },
    Extra {
        kind: MENU_KIND_1P as i32,
        sel: 5,
        label: "LAB",
        line: || line_or_closed("Practice tools. Restarts the game."),
        shown: || if host().is_some_and(|h| (h.lab)()) { restarts() } else { Shown::Hidden },
        open: || {
            let _ = host().map(|h| (h.start)(Start::Lab)); // On: nothing refuses it
            false
        },
        panel: picture(600.0),
    },
    Extra { kind: MENU_KIND_SETTINGS as i32, sel: 3, label: "Game Settings", line: || "Video, audio, controls and more.", shown: || Shown::On, open: mnsettings::open, panel: picture(1350.0) },
    Extra { kind: MENU_KIND_DATA as i32, sel: 5, label: "Replays", line: || line_or_closed("Watch your saved matches."), shown: restarts, open: super::mnreplays::open, panel: picture(3200.0) },
    // the last of the Online menu, which only Slippi's files make; without them where retail's 1-P menu has an empty place
    Extra { kind: MENU_KIND_8 as i32, sel: 5, label: "Direct Connection", line: || line_or_closed("Play by address, without Slippi."), shown: restarts, open: super::mndirect::open, panel: picture(900.0) },
    Extra {
        kind: MENU_KIND_1P as i32,
        sel: SEL_1P_2 as i32,
        label: "Online",
        line: || line_or_closed("Play by address."),
        shown: || if enabled() { Shown::Hidden } else { restarts() },
        open: super::mndirect::open,
        panel: picture(900.0),
    },
];

/// Our row at this number of this menu. None: it is retail's, or ours is hidden.
pub fn at(kind: i32, sel: i32) -> Option<&'static Extra> {
    EXTRAS.iter().find(|e| nucleus_enabled() && (e.kind, e.sel) == (kind, sel) && (e.shown)() != Shown::Hidden)
}

/// The disc's picture that begins at this frame of the panel's animation: 20 frames of coming in, then its loop.
const fn picture(start_frame: f32) -> AnimLoopSettings {
    AnimLoopSettings { start_frame, end_frame: start_frame + 49.0, loop_frame: start_frame + 20.0 }
}

/// The picture of a menu's row; `disc`: the menu's own, one for each of retail's rows.
pub unsafe fn panel(kind: i32, sel: i32, disc: *mut AnimLoopSettings) -> *mut AnimLoopSettings {
    at(kind, sel).map_or(disc.offset(sel as isize), |e| &raw const e.panel as *mut _)
}

/// How many numbers a menu's cursor goes through.
pub fn count(kind: i32, retail: i32) -> i32 {
    retail + at(kind, retail).is_some() as i32
}

/// Each menu's think, once it has read its buttons: A on a row of ours, or F1 for Game Settings. true: return at once.
pub unsafe fn take(gp: *mut HSD_GObj, kind: i32, buttons: u32) -> bool {
    let row = if mnsettings::asked() {
        at(MENU_KIND_SETTINGS as i32, 3)
    } else if buttons & MenuInput_Confirm as u32 != 0 {
        at(kind, mn_804A04F0.hovered_selection as i32)
    } else {
        None
    };
    let Some(row) = row else { return false };
    if (row.shown)() == Shown::Grey {
        lbAudioAx_80024030(3);
    } else {
        sfxForward();
        if (row.open)() {
            HSD_GObjFree(gp);
        }
    }
    true
}

/// What a menu asks the host to start. The game restarts with it.
#[derive(Clone)]
pub enum Start {
    Lab,
    Replay(PathBuf),
    Host,
    Join(String),
    Spectate(String),
    Again, // with the same options
}

pub struct Host {
    pub start: fn(Start) -> Result<(), &'static str>, // Err: what the player is told
    pub closed: fn() -> Option<&'static str>,         // why nothing can restart now
    pub codes: fn() -> bool,                          // a server is set, so a short code is enough
    pub lab: fn() -> bool,                            // the LAB's own mod is loaded
    pub read_replays: fn(&'static str),               // the Replays page opens: a worker reads the folder; what A does, for the bar
    pub replays: fn() -> Option<Arc<Vec<Line>>>,      // its rows, as they come; None: still reading the first
}

static HOST: OnceLock<Host> = OnceLock::new();

/// The first caller wins.
pub fn set_host(h: Host) {
    let _ = HOST.set(h);
}

/// None: the rows that restart the game are hidden.
pub fn host() -> Option<&'static Host> {
    HOST.get()
}

/// A label as the disc's own: IA4, the letters in the intensity and their outline in the alpha, 2 wide.
const LABEL_W: usize = 176;
const LABEL_H: usize = 30;

/// Puts our words on the plates of a menu: when it is built, and each frame from then on, as a move of the cursor brings the
/// disc's picture back and a row can turn grey.
pub(super) unsafe fn labels(menu: *mut MainMenuData) {
    // not in a SysStatic: a rewind takes the map and the memory it owns back together
    static mut MADE: BTreeMap<(&str, bool), Picture> = BTreeMap::new();
    let kind = (*menu).menu_kind as i32;
    let ours = EXTRAS.iter().filter(|e| e.kind == kind && at(kind, e.sel).is_some()).map(|e| (e.sel, e.label, (e.shown)() == Shown::Grey));
    // Slippi's Ranked is our ladder
    let ladder = (kind == MENU_KIND_8 as i32 && LADDER_ON.load(Relaxed)).then(|| (row_of(MODE_RANKED) as i32, "Ladder", false));
    for (sel, words, grey) in ours.chain(ladder) {
        let plate = (*menu).tree[mn_803EAE68[mn_80229A04(kind as _, sel) as usize] as usize];
        let Some(strip) = first_tobj(joint_no((*plate).child, mn_803EAE7C[1] as i32)).as_mut() else { continue };
        let picture = MADE.entry((words, grey)).or_insert_with(|| {
            let font = if HSD_SisLib_FontAtlas.is_null() { &[] } else { core::slice::from_raw_parts(HSD_SisLib_FontAtlas, HSD_SISLIB_FONT_GLYPHS) };
            let mut p = Picture::new(LABEL_W, LABEL_H, GX_TF_IA4 as u32);
            p.write(&paint(words, grey, font));
            p
        });
        strip.imagedesc = picture.desc();
    }
}

/// `words` as a label, in the disc's text font: the labels have the same letters, 21 rows high to its 26. A long one is
/// narrower, as the disc's are, and a grey one half as strong. Without the font it is blank.
fn paint(words: &str, grey: bool, font: &[TextGlyphTexture]) -> Vec<u8> {
    let mut line: Vec<[u8; 32]> = Vec::new(); // the columns of the words
    for word in words.split(' ') {
        if !line.is_empty() {
            line.extend([[0; 32]; 11]); // the labels' words stand closer than the font's space, 18, would have them
        }
        for (tile, l, r) in glyphs(word) {
            let texel = |x, y| font.get(tile).filter(|_| x < 32).map_or(0, |t| {
                let (at, sh) = i4(32, x, y);
                t.data[at] >> sh & 15 // semantics: allow(sh is 0 or 4)
            });
            line.extend((l - 1..33 - r).map(|x| core::array::from_fn(|y| texel(x as usize, y))));
        }
    }
    let high: f32 = 21.0 / 26.0;
    let wide = high.min((LABEL_W - 4) as f32 / line.len() as f32); // semantics: allow(menu drawing)
    let left = (LABEL_W as f32 - line.len() as f32 * wide) / 2.0;
    // the line is row 24, or 23 under a letter that hangs below it, which leaves room for the outline
    let top = if line.iter().any(|c| c[30] > 7) { 3.0 } else { 4.0 };
    let ink = |n: usize| {
        let sum: u32 = (0..16).map(|k| {
            let at = |p: usize, k: usize| p as f32 + k as f32 / 4.0 + 0.125;
            let (u, v) = ((at(n % LABEL_W, k % 4) - left) / wide, (at(n / LABEL_W, k / 4) - top) / high + 2.0);
            // semantics: allow(menu drawing)
            line.get(u.floor() as isize as usize).and_then(|c| c.get(v as usize)).map_or(0, |&i| i as u32)
        }).sum();
        ((sum * 3).saturating_sub(104) / 32).min(15) as u8 // the mean with 1.5 times the contrast about the middle, rounded: the labels' edges are hard
    };
    let ink: Vec<u8> = (0..LABEL_W * LABEL_H).map(ink).collect();
    let mut gx = vec![0; LABEL_W * LABEL_H.next_multiple_of(4)];
    for n in 0..ink.len() {
        let near = (-2..=2isize).flat_map(|v| (-2..=2isize).map(move |u| (u, v))).filter(|(u, v)| u * u + v * v <= 5);
        let edge = near.filter_map(|(u, v)| ink.get(n.wrapping_add_signed(v * LABEL_W as isize + u))).max().map_or(0, |&a| if grey { a / 2 } else { a });
        let (x, y) = (n % LABEL_W, n / LABEL_W);
        gx[(y / 4 * (LABEL_W / 8) + x / 8) * 32 + y % 4 * 8 + x % 8] = edge << 4 | ink[n];
    }
    gx
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::mnmain::{ext::H_lbAudioAx_80024030, mn_803EB6B0};
    use super::super::slippi_online::{ENABLED, ROWS};
    use super::*;
    use core::cell::{Cell, RefCell};
    use core::ptr::null_mut;

    thread_local! {
        pub static SWITCH: Cell<Option<bool>> = const { Cell::new(None) };
        static LAB: Cell<bool> = const { Cell::new(true) };
        pub static CLOSED: Cell<Option<&'static str>> = const { Cell::new(None) };
        static STARTS: Cell<u32> = const { Cell::new(0) };
        pub static HEARD: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
    }
    /// The menu's sounds, for every test that listens: the hook is the process's, what it hears each thread's own.
    pub unsafe extern "C" fn heard(id: i32) {
        HEARD.with_borrow_mut(|h| h.push(id));
    }

    pub fn switch(on: bool) {
        SWITCH.set(Some(on));
        set_host(Host { start: |_| CLOSED.get().map_or_else(|| Ok(STARTS.set(STARTS.get() + 1)), Err), closed: || CLOSED.get(), codes: || false, lab: || LAB.get(), read_replays: |_| (), replays: || None });
    }

    #[test]
    fn the_variable_goes_before_whose_game_it_is() {
        for (said, player, on) in [(None, true, true), (None, false, false), (Some("0"), true, false), (Some("1"), false, true), (Some(""), true, true)] {
            assert_eq!(rows_on(said, player), on, "{said:?} {player}");
        }
    }

    #[test]
    fn our_rows_stand_where_retail_has_none() {
        for (i, e) in EXTRAS.iter().enumerate() {
            // the Online menu is Slippi's (slippi_online.rs, `install`)
            let retail = if e.kind == MENU_KIND_8 as i32 { ROWS.len() as i32 } else { unsafe { mn_803EB6B0[e.kind as usize].selection_count as i32 } };
            // the one after retail's last, or the two mn_80229938 hides
            assert!(e.sel == retail || [(4, 3), (1, 2)].contains(&(e.kind, e.sel)), "{}", e.label);
            assert!(EXTRAS[..i].iter().all(|o| (o.kind, o.sel) != (e.kind, e.sel)), "{}", e.label);
        }
    }

    /// The disc's English labels stand in rows 4 to 24, or 3 to 27 with a letter that hangs below the line (the text font's
    /// hang a row less), their middle at column 87.5 and at most 172 wide, in a strip of 176 by 30.
    #[test]
    fn our_words_fill_the_disc_labels_box() {
        for (last, rows) in [(27, (4, 24)), (31, (3, 26))] {
            let mut block = TextGlyphTexture { data: [0; 512] }; // for a letter: from a capital's first row to its last
            for n in 2 * 32..(last + 1) * 32 {
                let (at, sh) = i4(32, n % 32, n / 32);
                block.data[at] |= 15 << sh;
            }
            for words in EXTRAS.iter().map(|e| e.label).chain(["Ladder", "Game Settings"]) {
                let [gx, grey] = [false, true].map(|grey| paint(words, grey, &[block; HSD_SISLIB_FONT_GLYPHS]));
                assert!(gx.iter().zip(grey).all(|(on, off)| (on & 15, on >> 5) == (off & 15, off >> 4)), "{words}: grey is half as strong");
                let px = |n: usize| gx[(n / 176 / 4 * 22 + n % 176 / 8) * 32 + n / 176 % 4 * 8 + n % 8];
                let ink: Vec<usize> = (0..176 * 30).filter(|&n| px(n) & 15 > 7).collect();
                let columns = ink.iter().map(|n| n % 176);
                let (first, end) = (columns.clone().min().unwrap(), columns.max().unwrap());
                assert_eq!((ink[0] / 176, ink[ink.len() - 1] / 176), rows, "{words}");
                assert!(first >= 2 && (first + end).abs_diff(175) <= 1, "{words}: {first} to {end}");
                assert!(ink.iter().all(|&n| [n - 2, n + 2, n - 352, n + 352].iter().all(|&n| px(n) >> 4 > 7)), "{words}: its outline");
            }
        }
    }

    #[test]
    fn off_means_retail() {
        switch(false);
        for e in &EXTRAS {
            assert!(at(e.kind, e.sel).is_none() && count(e.kind, e.sel) == e.sel, "{}", e.label);
        }
        switch(true);
        LAB.set(false);
        assert!(at(1, 5).is_none(), "the LAB without its mod");
    }

    /// With Slippi's files the Online menu has Direct Connection, and the 1-P menu's empty place is theirs.
    #[test]
    fn one_online_row_either_way() {
        switch(true);
        for slippi in [true, false] {
            ENABLED.store(slippi, Relaxed);
            for e in &EXTRAS {
                let there = !(slippi && (e.kind, e.sel) == (1, 2));
                assert_eq!((at(e.kind, e.sel).is_some(), count(e.kind, e.sel)), (there, e.sel + there as i32), "{}", e.label);
            }
        }
        assert_eq!((at(8, 5).map(|e| e.label), at(1, 2).map(|e| e.label)), (Some("Direct Connection"), Some("Online")));
    }

    #[test]
    fn a_grey_row_stays_and_says_why() {
        switch(true);
        let press = |buttons| unsafe {
            H_lbAudioAx_80024030 = Some(heard);
            mn_804A04F0.hovered_selection = 5;
            (take(null_mut(), 1, buttons as u32), STARTS.get(), HEARD.take())
        };
        assert_eq!(press(MenuInput_Down), (false, 0, vec![]));
        CLOSED.set(Some("Not now."));
        assert_eq!(at(1, 5).map(|e| (e.line)()), Some("Not now."));
        assert_eq!(press(MenuInput_Confirm), (true, 0, vec![3]));
        CLOSED.set(None);
        assert_eq!(press(MenuInput_Confirm), (true, 1, vec![1]));
    }
}
