//! Melee.rs shoulder menu and presentation mod entries.
#![allow(non_snake_case, static_mut_refs, clippy::missing_safety_doc)]

use super::menu_parts::{glyphs, i4, joint_no, Picture};
use super::mnnamenew::ext::{HSD_JObjAnim, HSD_JObjReqAnim};
use super::mnmain::{self, ext::HSD_GObjFree, mn_804A04F0};
use super::mnmain::{mn_80229A04, mn_803EAE68, mn_803EAE7C, sfxForward, MainMenuData};
use super::mnrows::Line;
use super::mnsettings;
use super::nucleus_card::first_tobj;
use super::slippi_online::{row_of, LADDER_ON, MODE_RANKED};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
use melee_runtime::tu::sislib_font::{HSD_SisLib_FontAtlas, HSD_SISLIB_FONT_GLYPHS};
use melee_types::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::vec::Vec;

/// The Nucleus panel light (`mn_8022BFBC`).
pub const NUCLEUS_SEL: i32 = 5;

/// The host's word on whose game this is, before a menu asks: a player's has our rows.
pub static PLAYER: AtomicBool = AtomicBool::new(false);
pub static YOUGAME: AtomicBool = AtomicBool::new(false);

pub(super) fn yougame_available() -> bool {
    YOUGAME.load(Relaxed) && super::slippi_online::enabled()
}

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

use super::mnrows::{self, Head, Screen, Then};
use super::nucleus_page::Tab;
use std::cell::RefCell;

// The unused slot after Rules owns a native plate model. The rows controller
// still handles scrolling, visibility and callbacks for both layouts.
pub(super) const PLATES: u8 = MENU_KIND_14 as u8;
const SLOTS: usize = 6;
pub(super) static HUB: Screen = Screen {
    name: "Melee.rs", light: NUCLEUS_SEL, shown: SLOTS,
    head: || Head::Words(String::new(), String::new()),
    lines, press: |_, line| unsafe { select(line) }, back: None,
};

pub(super) static COMPACT: Screen = Screen {
    name: "Melee.rs", light: NUCLEUS_SEL, shown: 7,
    head: || MENU.with_borrow(|m| Head::Words(m.folder.and_then(|k| m.entries.get(&k))
        .map(|e| e.2.label.clone()).unwrap_or_default(), "L: Main Menu   B: Back".into())),
    lines, press: |_, line| unsafe { select(line) }, back: None,
};

static YOUGAME_TAB: Screen = Screen {
    name: "YouGame", light: NUCLEUS_SEL, shown: 4,
    head: || Head::Words("YouGame".into(), String::new()),
    lines: || Arc::new(vec![Line {
        key: "unranked".into(), label: "Unranked".into(),
        help: "Find a YouGame singles match. Stay together for rematches.".into(),
        ..Default::default()
    }, Line {
        key: "friends".into(), label: "Friends".into(),
        help: "Open a private YouGame room and invite a friend.".into(),
        ..Default::default()
    }]),
    press: |_, line| {
        MENU.with_borrow_mut(|m| m.pending = Some(Action::YouGameSearch(line.key == "friends")));
        Then::Gone
    },
    back: None,
};

#[derive(Default)]
struct Menu {
    entries: BTreeMap<(u16, u32), (u32, i32, Line)>,
    folder: Option<(u16, u32)>,
    compact: std::collections::BTreeSet<(u16, u32)>,
    picked: BTreeMap<u16, u32>,
    last: usize,
    pending: Option<Action>,
    returning: bool,
    yougame_pick: Option<bool>,
    yougame_session: bool,
    yougame_back: bool,
    toybox: bool, // its room was left: open this page again over the main menu
}
enum Action { Hub, Online, YouGame, YouGameSearch(bool), Nucleus, Settings, Replays, Toybox }
thread_local! { static MENU: RefCell<Menu> = RefCell::default(); }

/// Module-local ids. Zero parent puts the entry on the root page. Re-register to update.
pub fn register(module: u16, id: u32, parent: u32, order: i32, label: String, help: String) -> bool {
    MENU.with_borrow_mut(|m| {
        let key = (module, id);
        if id == 0 || label.trim().is_empty() || label.len() > 48 || help.len() > 160 ||
            label.chars().chain(help.chars()).any(|c| c.is_control()) ||
            (!m.entries.contains_key(&key) && m.entries.keys().filter(|k| k.0 == module).count() >= 32) {
            return false;
        }
        let mut p = parent;
        while p != 0 {
            if p == id { return false }
            let Some(entry) = m.entries.get(&(module, p)) else { return false };
            p = entry.0;
        }
        let line = Line { key: format!("{module}/{id}"), label, help, ..Default::default() };
        m.entries.insert(key, (parent, order, line));
        if let Some(folder) = m.folder {
            if !m.entries.iter().any(|(k, e)| k.0 == folder.0 && e.0 == folder.1) { m.folder = None }
        }
        true
    })
}

/// Choose how a folder displays its children. Zero is the native main menu.
pub fn layout(module: u16, id: u32, style: u32) -> bool {
    MENU.with_borrow_mut(|m| {
        let k = (module, id);
        if !m.entries.contains_key(&k) { return false }
        match style {
            0 => m.compact.remove(&k),
            1 => m.compact.insert(k),
            _ => return false,
        };
        true
    })
}

pub(super) fn screen() -> &'static Screen {
    MENU.with_borrow(|m| if m.folder.is_some_and(|k| m.compact.contains(&k)) { &COMPACT } else { &HUB })
}

pub(super) fn is_menu(s: &Screen) -> bool {
    core::ptr::eq(s, &HUB) || core::ptr::eq(s, &COMPACT)
}

pub fn picked(module: u16) -> u32 {
    MENU.with_borrow_mut(|m| m.picked.remove(&module).unwrap_or(0))
}

pub fn clear(module: u16) {
    MENU.with_borrow_mut(|m| {
        m.compact.retain(|k| k.0 != module);
        m.entries.retain(|k, _| k.0 != module);
        m.picked.remove(&module);
        if m.folder.is_some_and(|k| k.0 == module) { m.folder = None }
    });
}

fn lines() -> Arc<Vec<Line>> {
    MENU.with_borrow(|m| {
        let mut rows = Vec::new();
        if m.folder.is_none() {
            let mut add = |key: &str, label: &str, help: &str, off| rows.push(Line {
                key: key.into(), label: label.into(), help: help.into(), off, ..Default::default()
            });
            if super::slippi_online::enabled() {
                add("online", "Online", "Choose an online match type.", false);
            }
            if yougame_available() {
                add("yougame", "YouGame", "YouGame matchmaking. Open with L from the Main Menu.", false);
            }
            let closed = host().and_then(|h| (h.closed)());
            if host().is_some_and(|h| (h.lab)()) {
                add("lab", "The Lab", closed.unwrap_or("Practice tools. Restarts the game."), closed.is_some());
            }
            add("nucleus", "Nucleus", "Browse and manage SSBM Nucleus mods.", false);
            if host().is_some() {
                add("toybox", "Toybox", closed.unwrap_or("Dress your fighters in a box of parts."), closed.is_some());
                add("replays", "Replays", closed.unwrap_or("Watch saved matches."), closed.is_some());
            }
            add("settings", "Game Settings", "Video, audio, controls and more.", false);
        }
        let mut extra: Vec<_> = m.entries.iter().filter(|(k, e)| {
            m.folder == (e.0 != 0).then_some((k.0, e.0))
        }).collect();
        extra.sort_by_key(|(_, e)| e.1);
        for (k, e) in extra {
            let mut line = e.2.clone();
            let names: Vec<_> = m.entries.iter().filter(|(i, child)| i.0 == k.0 && child.0 == k.1)
                .take(3).map(|(_, child)| child.2.label.as_str()).collect();
            if !names.is_empty() { line.value = names.join(" / "); }
            rows.push(line);
        }
        Arc::new(rows)
    })
}

pub(super) fn parent() -> Option<String> {
    MENU.with_borrow_mut(|m| {
        let k = m.folder?;
        let p = m.entries[&k].0;
        m.folder = (p != 0).then_some((k.0, p));
        Some(m.entries[&k].2.key.clone())
    })
}

unsafe fn select(line: &Line) -> Then {
    let action = match line.key.as_str() {
        "online" => Action::Online,
        "yougame" => Action::YouGame,
        "nucleus" => Action::Nucleus,
        "settings" => Action::Settings,
        "replays" => Action::Replays,
        "lab" => return if host().is_some_and(|h| (h.start)(Start::Lab).is_ok()) { Then::Stay } else { Then::Refused },
        "toybox" => Action::Toybox,
        _ => return MENU.with_borrow_mut(|m| {
            let Some(&k) = m.entries.iter().find(|(_, e)| e.2.key == line.key).map(|(k, _)| k) else { return Then::Refused };
            if line.value.is_empty() { m.picked.insert(k.0, k.1); } else { m.folder = Some(k); }
            Then::Stay
        }),
    };
    let last = lines().iter().position(|l| l.key == line.key).unwrap_or(0);
    MENU.with_borrow_mut(|m| { m.last = last; m.pending = Some(action); m.returning = true; });
    Then::Gone
}

/// The Toy Box's room is ending: the menus open this page again, on the row it was entered from.
pub fn back_from_toybox() {
    MENU.with_borrow_mut(|m| m.toybox = true);
}

pub fn take_yougame_pick() -> Option<bool> {
    MENU.with_borrow_mut(|m| std::mem::take(&mut m.yougame_pick))
}

pub fn yougame_session() -> bool {
    MENU.with_borrow(|m| m.yougame_session)
}

pub fn mark_yougame_session() {
    MENU.with_borrow_mut(|m| m.yougame_session = true);
}

pub(super) fn back_from_yougame() {
    MENU.with_borrow_mut(|m| m.yougame_back = std::mem::take(&mut m.yougame_session));
}

pub(super) fn returning() -> bool { MENU.with_borrow(|m| m.returning) }
pub(super) fn reopen(row: usize) {
    MENU.with_borrow_mut(|m| m.last = row);
    resume();
}
pub(super) fn resume() { MENU.with_borrow_mut(|m| m.pending = Some(Action::Hub)); }
pub(super) fn online() -> bool {
    MENU.with_borrow_mut(|m| {
        if !matches!(m.pending, Some(Action::Online)) { return false }
        m.pending = None;
        true
    })
}

// Wait for the outgoing think object to release its slot before building another rows page.
pub(super) unsafe fn transition() {
    match MENU.with_borrow_mut(|m| m.pending.take()) {
        Some(Action::Hub) => {
            let last = MENU.with_borrow_mut(|m| { m.returning = false; m.last });
            mnrows::open(screen(), last, 0);
        }
        Some(Action::YouGame) => mnrows::open(&YOUGAME_TAB, 0, 0),
        Some(Action::YouGameSearch(friends)) => {
            MENU.with_borrow_mut(|m| {
                m.yougame_pick = Some(friends);
                m.yougame_session = true;
            });
            super::slippi_css::begin(super::slippi_online::MODE_UNRANKED, "");
            super::slippi_css::enter_from_menu();
        }
        Some(Action::Nucleus) => { super::mnnucleus::open(Tab::All); }
        Some(Action::Settings) => { mnsettings::open(); }
        Some(Action::Replays) => { super::mnreplays::open(); }
        Some(Action::Toybox) => {
            // as the Main Menu's own rows leave for a mode (mnmain.rs)
            let data = super::gmscene::gm_GetCurrentSceneExitData() as *mut MenuExitData;
            (*data).pending_mode = GM_TOY_COLLECTION as i8;
            crate::tu_ext::gm_801A4B60();
        }
        _ => {}
    }
}

pub unsafe fn take(gp: *mut HSD_GObj, kind: i32, buttons: u32) -> bool {
    if !nucleus_enabled() { return false }
    if mnsettings::asked() {
        MENU.with_borrow_mut(|m| m.returning = false);
        mnsettings::open();
    } else if kind == MENU_KIND_MAIN as i32 && yougame_available() &&
        (MENU.with_borrow_mut(|m| std::mem::take(&mut m.yougame_back)) || buttons & MenuInput_LTrigger as u32 != 0) {
        MENU.with_borrow_mut(|m| m.returning = false);
        mnrows::open(&YOUGAME_TAB, 0, 0);
    } else if kind == MENU_KIND_MAIN as i32 && buttons & MenuInput_RTrigger as u32 != 0 {
        MENU.with_borrow_mut(|m| { m.folder = None; m.returning = false; });
        mnrows::open(&HUB, 0, 0);
    } else if kind == MENU_KIND_MAIN as i32 && MENU.with_borrow_mut(|m| std::mem::take(&mut m.toybox)) {
        let last = MENU.with_borrow_mut(|m| { m.returning = false; m.last });
        mnrows::open(screen(), last, 0);
    } else { return false }
    sfxForward();
    HSD_GObjFree(gp);
    true
}

pub(super) unsafe fn hint_free() {
    super::menu_badge::free();
}

pub(super) unsafe fn hint_tick() {
    super::menu_badge::tick();
}

/// What a menu asks the host to start. The game restarts with it.
#[derive(Clone)]
pub enum Start {
    Lab,
    Replay(PathBuf),
    Again, // with the same options
}

pub struct Host {
    pub start: fn(Start) -> Result<(), &'static str>, // Err: what the player is told
    pub closed: fn() -> Option<&'static str>,         // why nothing can restart now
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

// Both panels use tiled I4. The title and preview have the same slant as
// the original lettering. Take the intensity only, without the plate outline.
unsafe fn lettering(pic: &mut Picture, w: usize, h: usize, lines: &[&str]) {
    if HSD_SisLib_FontAtlas.is_null() { return }
    let font = core::slice::from_raw_parts(HSD_SisLib_FontAtlas, HSD_SISLIB_FONT_GLYPHS);
    let mut out = vec![0; w * h.next_multiple_of(8) / 2];
    let preview = h > 28;
    let height = if preview { 20 } else { 28 };
    let top = (h - (lines.len() - 1) * 24 - height) / 2;
    for (i, words) in lines.iter().enumerate() {
        let label = paint(words, false, font);
        for y in 0..height {
            let v = 1 + y * 28 / height;
            for x in 0..w {
                let u = (x * LABEL_W / w + y / 3).saturating_sub(height / 6);
                if u >= LABEL_W { continue }
                let ink = label[v / 4 * 704 + u / 8 * 32 + v % 4 * 8 + u % 8] & 15;
                let (index, shift) = i4(w, x, top + 24 * i + y);
                out[index] |= ink << shift;
            }
        }
    }
    pic.write(&out);
}

pub(super) unsafe fn hub_title() -> *mut HSD_ImageDesc {
    static mut TITLE: Option<Picture> = None;
    TITLE.get_or_insert_with(|| {
        let mut picture = Picture::new(168, 28, GX_TF_I4 as u32);
        lettering(&mut picture, 168, 28, &["Melee.rs"]);
        picture
    }).desc()
}

unsafe fn preview(line: &Line, pic: &mut Picture) {
    let children;
    let names: &[&str] = match line.key.as_str() {
        "online" => &["Ladder", "Unranked", "Direct", "Teams"],
        "lab" => &["Practice", "CPU options", "Recording"],
        "nucleus" => &["All", "Fighters", "Stages", "Installed"],
        "replays" => &["Saved matches", "Playback"],
        "settings" => &["Video", "Audio", "Gameplay", "Controls"],
        _ if !line.value.is_empty() => {
            children = line.value.split(" / ").take(4).collect::<Vec<_>>();
            &children
        }
        _ => &["A   Select", "B   Back"],
    };
    lettering(pic, 128, 104, names);
}

// Keep the six texture descriptors alive through the outgoing animation.
static mut WINDOW: [Option<(Line, Picture)>; SLOTS] = [const { None }; SLOTS];
static mut PREVIEW: Option<Picture> = None;

pub(super) unsafe fn window(lines: &[Line], at: &super::menu_parts::Cursor) {
    let sel = at.cur - at.top;
    static mut PREVIOUS: usize = usize::MAX;
    let mut changed = PREVIOUS != sel;
    PREVIOUS = sel;
    mn_804A04F0.hovered_selection = sel as u16;
    for (i, slot) in WINDOW.iter_mut().enumerate() {
        let line = lines.get(at.top + i).cloned().unwrap_or_default();
        if slot.as_ref().is_some_and(|(old, _)| *old == line) { continue }
        let (old, pic) = slot.get_or_insert_with(|| (Line::default(), Picture::new(LABEL_W, LABEL_H, GX_TF_IA4 as u32)));
        let font = if HSD_SisLib_FontAtlas.is_null() { &[] } else { core::slice::from_raw_parts(HSD_SisLib_FontAtlas, HSD_SISLIB_FONT_GLYPHS) };
        if !line.label.is_empty() { pic.write(&paint(&line.label, line.off, font)); }
        *old = line;
        changed |= i == sel;
    }
    if changed {
        preview(&WINDOW[sel].as_ref().unwrap().0, PREVIEW.get_or_insert_with(|| Picture::new(128, 104, GX_TF_I4 as u32)));
    }
}

pub(super) unsafe fn build() {
    let mut kind = mnmain::mn_803EB6B0[MENU_KIND_MAIN as usize];
    static mut PREVIEWS: [AnimLoopSettings; SLOTS] = [AnimLoopSettings { start_frame: 0.0, end_frame: 49.0, loop_frame: 20.0 }; SLOTS];
    kind.anim_loop = PREVIEWS.as_mut_ptr();
    kind.selection_count = SLOTS as u8;
    kind.think = None;
    mnmain::mn_803EB6B0[PLATES as usize] = kind;
    let g = mnmain::mn_8022B3A0(1);
    mnmain::ext::HSD_GObj_80390CD4(g);
    MOTION = 0;
    PLACED = 0;
    plates(&mut *(*g).user_data.cast::<MainMenuData>());
}

/// The disc places and sizes the plates by how many rows a menu has (`mn_8022B3A0`), and ours change on the open page.
unsafe fn place(menu: &MainMenuData, rows: usize) {
    REST = core::array::from_fn(|i| {
        let j = menu.tree[mn_803EAE68[i] as usize];
        HSD_JObjReqAnim(j, rows as f32);
        HSD_JObjAnim(j);
        ((*j).translate.x, (*j).translate.y)
    });
}

static mut REST: [(f32, f32); SLOTS] = [(0.0, 0.0); SLOTS];
static mut PLACED: usize = 0;
static mut MOTION: i32 = 0;
const TRAVEL: i32 = 7;

pub(super) unsafe fn slide(shift: isize) {
    // A wrap or a jump over disabled entries snaps to the resting positions.
    if shift != 0 { MOTION = if shift.abs() == 1 { shift as i32 * TRAVEL } else { 1 }; }
}

// Interpolate the disc's staggered positions, leaving each button's own
// highlight and cursor animation on its child joint.
unsafe fn glide(holder: *mut HSD_JObj, i: usize) {
    use super::hsd::{HSD_JObjSetTranslateX, HSD_JObjSetTranslateY};
    let (x, y) = REST[i];
    let dir = MOTION.signum() as isize;
    let other = i.checked_add_signed(dir).filter(|&j| j < SLOTS);
    let (from_x, from_y) = other.map(|j| REST[j]).unwrap_or_else(|| {
        let (_, neighbor_y) = REST[if i == 0 { 1 } else { SLOTS - 2 }];
        (x + (y - neighbor_y).abs() * 0.45, y + (y - neighbor_y) * 0.65)
    });
    let t = ((MOTION.abs() - 1) as f32 / TRAVEL as f32).powi(2);
    HSD_JObjSetTranslateX(holder, x + (from_x - x) * t);
    HSD_JObjSetTranslateY(holder, y + (from_y - y) * t);
}

unsafe fn plates(menu: &mut MainMenuData) {
    if matches!(menu.state, 2 | 4) { return }
    let rows = WINDOW.iter().filter(|s| s.as_ref().is_some_and(|(line, _)| !line.key.is_empty())).count();
    if rows != PLACED {
        PLACED = rows;
        place(menu, rows);
    }
    for (i, slot) in WINDOW.iter_mut().enumerate() {
        let (line, pic) = slot.as_mut().unwrap();
        let holder = menu.tree[mn_803EAE68[i] as usize];
        if MOTION != 0 { glide(holder, i); }
        if line.key.is_empty() {
            (*holder).flags &= !mnmain::DRAW_BITS;
            continue
        }
        (*holder).flags |= mnmain::DRAW_BITS;
        let row = (*holder).child;
        super::mnrows::tint(row);
        if let Some(strip) = first_tobj(joint_no(row, mn_803EAE7C[1] as i32)).as_mut() {
            strip.imagedesc = pic.desc();
        }
    }
    MOTION -= MOTION.signum();
    if let Some(t) = first_tobj(menu.tree[22]).as_mut() {
        t.imagedesc = PREVIEW.as_mut().unwrap().desc();
    }
    if let Some(t) = menu.description.as_mut() {
        let line = &WINDOW[menu.hovered_selection as usize].as_ref().unwrap().0;
        static mut BUF: [u8; 256] = [0; 256];
        static mut HELP: String = String::new();
        if t.sis_buffer != BUF.as_mut_ptr() || HELP != line.help {
            let old = BUF;
            let header = if t.sis_buffer == BUF.as_mut_ptr() { old.as_ptr() as *mut u8 } else { t.sis_buffer };
            t.sis_buffer = mnmain::line_sis(header, line.help.as_bytes(), BUF.as_mut_ptr());
            HELP.clone_from(&line.help);
        }
    }
}

/// Puts our words on the plates of a menu: when it is built, and each frame from then on, as a move of the cursor brings the
/// disc's picture back and a row can turn grey.
pub(super) unsafe fn labels(menu: *mut MainMenuData) {
    // not in a SysStatic: a rewind takes the map and the memory it owns back together
    static mut MADE: BTreeMap<(&str, bool), Picture> = BTreeMap::new();
    if (*menu).menu_kind as u8 == PLATES { return plates(&mut *menu) }
    let kind = (*menu).menu_kind as i32;
    // Slippi's Ranked is our ladder
    let ladder = (kind == MENU_KIND_8 as i32 && LADDER_ON.load(Relaxed)).then(|| (row_of(MODE_RANKED) as i32, "Ladder", false));
    for (sel, words, grey) in ladder.into_iter() {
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
    use super::*;
    use core::cell::{Cell, RefCell};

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
        set_host(Host { start: |_| CLOSED.get().map_or_else(|| Ok(STARTS.set(STARTS.get() + 1)), Err), closed: || CLOSED.get(), lab: || LAB.get(), read_replays: |_| (), replays: || None });
    }

    #[test]
    fn the_variable_goes_before_whose_game_it_is() {
        for (said, player, on) in [(None, true, true), (None, false, false), (Some("0"), true, false), (Some("1"), false, true), (Some(""), true, true)] {
            assert_eq!(rows_on(said, player), on, "{said:?} {player}");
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
            for words in ["Ladder"] {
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
    fn mod_folders_and_picks_are_private() {
        switch(true);
        let add = |module, id, parent| register(module, id, parent, 0, "Test".into(), "Help".into());
        assert!(add(1, 1, 0) && add(2, 1, 0) && add(1, 2, 1));
        assert!(!add(1, 1, 2));
        assert!(layout(1, 1, 1));
        assert!(!layout(2, 1, 2));
        unsafe { select(lines().iter().find(|l| l.key == "1/1").unwrap()); }
        assert_eq!(lines().len(), 1);
        assert!(core::ptr::eq(screen(), &COMPACT));
        unsafe { select(&lines()[0]); }
        assert_eq!((picked(2), picked(1), picked(1)), (0, 2, 0));
        assert_eq!(parent().as_deref(), Some("1/1"));
        clear(1);
        clear(2);
        assert!(!lines().iter().any(|l| l.key.contains('/')));
    }
}
