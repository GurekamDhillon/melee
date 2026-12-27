//! port: rows of ours on the menus made of plates (mnmain.rs), and what they ask the host to start. Retail's rows keep
//! their numbers: ours take the one after the last, or one that retail hides.
#![allow(non_snake_case, static_mut_refs, clippy::missing_safety_doc)]

use super::menu_parts::{text, DIM, WHITE, Z};
use super::mnmain::ext::{lbAudioAx_80024030, lb_8000B1CC, HSD_GObjFree, HSD_SisLib_803A5CC4};
use super::mnmain::{mn_804A04F0, sfxForward, MainMenuData};
use super::mnsettings;
use core::ptr::null_mut;
use melee_runtime::tu::hsd_3A64::{HSD_SisLib_803A6B98, HSD_SisLib_803A74F0};
use melee_types::*;
use std::path::PathBuf;
use std::sync::OnceLock;

/// The NUCLEUS row's number, and its light's (`mn_8022BFBC`).
pub const NUCLEUS_SEL: i32 = 5;

/// `MELEE_NUCLEUS_PAGE=1`: the menus have our rows (off by default; read once).
pub fn nucleus_enabled() -> bool {
    #[cfg(test)]
    if let Some(on) = tests::SWITCH.get() {
        return on;
    }
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| std::env::var("MELEE_NUCLEUS_PAGE").is_ok_and(|v| v == "1"))
}

pub struct Extra {
    pub kind: i32, // the menu, and the row's number there
    pub sel: i32,
    pub label: &'static str,
    pub line: fn() -> &'static str, // for the description bar, read when the cursor comes to the row
    /// A row may turn grey, but not come or go, while its menu is up: the plates are built with the menu.
    pub shown: fn() -> Shown,
    pub open: unsafe fn() -> bool, // A. true: a page of ours has the menu now
}

#[derive(PartialEq, Debug)]
pub enum Shown {
    Hidden,
    Grey, // it keeps its place, and its line says why
    On,
}

static EXTRAS: [Extra; 3] = [
    Extra { kind: MENU_KIND_MAIN as i32, sel: NUCLEUS_SEL, label: "Nucleus", line: || "Browse mods from SSBM Nucleus.", shown: || Shown::On, open: super::mnnucleus::open },
    Extra {
        kind: MENU_KIND_1P as i32,
        sel: 5,
        label: "LAB",
        line: || host().and_then(|h| (h.closed)()).unwrap_or("Practice tools. Restarts the game."),
        shown: || match host() {
            Some(h) if (h.lab)() => if (h.closed)().is_some() { Shown::Grey } else { Shown::On },
            _ => Shown::Hidden,
        },
        open: || {
            let _ = host().map(|h| (h.start)(Start::Lab)); // On: nothing refuses it
            false
        },
    },
    Extra { kind: MENU_KIND_SETTINGS as i32, sel: 3, label: "Game Settings", line: || "Video, audio, controls and more.", shown: || Shown::On, open: mnsettings::open },
];

/// Our row at this number of this menu. None: it is retail's, or ours is hidden.
pub fn at(kind: i32, sel: i32) -> Option<&'static Extra> {
    EXTRAS.iter().find(|e| nucleus_enabled() && (e.kind, e.sel) == (kind, sel) && (e.shown)() != Shown::Hidden)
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

/// A row's label: an SIS text in the disc's font on the menu's text canvas. It follows the plate's face joint, part 0,
/// with the plate's slide, the C-stick tilt and its hidden flag.
pub(super) struct Label {
    text: *mut HSD_Text,
    face: *mut HSD_JObj,
    menu: *mut MainMenuData,
    row: &'static Extra,
}

/// While one menu leaves, the next one's are there too. A new menu scene starts without: the last one took them with it.
pub(super) static mut LABELS: [Option<Label>; 4] = [const { None }; 4];
/// The menu camera's eye (mn_8022BA1C, with the C-stick tilt): a label is drawn on its plate's line of sight.
pub(super) static mut MENU_EYE: Option<Vec3> = None;
/// As wide as the widest of the disc's labels ("Screen Display"): a longer one is squeezed, as those are.
const BOX_W: f32 = 182.0;
const FONT: f32 = 0.056;
/// From the plate face's point on the z 17 plane to the text's middle and top (menu world units), tuned on screenshots.
const DX: f32 = -0.55;
const DY: f32 = -0.8;

/// `row`'s label, for a menu that is being built.
pub(super) unsafe fn label(menu: *mut MainMenuData, face: *mut HSD_JObj, row: &'static Extra) {
    let Some(free) = LABELS.iter_mut().find(|l| l.is_none()) else { return };
    let t = text(0.0, 0.0, FONT, WHITE);
    (*t).box_size_x = BOX_W;
    (*t).box_size_y = 80.0;
    (*t).default_alignment = 1;
    (*t).default_fitting = 1;
    HSD_SisLib_803A6B98(t, 0.0, 0.0, Some(row.label));
    // placed from the next think on (setting up the plate's matrices before it is attached would freeze them)
    (*t).hidden = 1;
    *free = Some(Label { text: t, face, menu, row });
}

/// Each frame, from the menu's think: its plates are attached by then.
pub(super) unsafe fn labels_place(menu: *mut MainMenuData) {
    for l in LABELS.iter().flatten().filter(|l| l.menu == menu) {
        let t = l.text;
        // the retail labels' colours: gold at rest, ink on the hovered (yellow) plate
        let c = match (l.row.shown)() {
            Shown::Grey => DIM,
            _ if mn_804A04F0.hovered_selection as i32 == l.row.sel => GXColor { r: 0x10, g: 0x10, b: 0x10, a: 0xff },
            _ => GXColor { r: 0xf0, g: 0xc0, b: 0x50, a: 0xff },
        };
        HSD_SisLib_803A74F0(t, 0, &c);
        let mut p = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
        lb_8000B1CC(l.face, null_mut(), &raw mut p);
        let Some(e) = MENU_EYE else { continue };
        // while the menu swings in it first shows the plates' backs, which are not drawn
        let m = &(*l.face).mtx;
        let back = m[0][2] * (e.x - p.x) + m[1][2] * (e.y - p.y) + m[2][2] * (e.z - p.z) < 0.0;
        (*t).hidden = (back || (*l.face).flags & JOBJ_HIDDEN as u32 != 0) as u8;
        // the plate's own depth hides a text drawn there: pull the point toward the eye along its line of sight to the
        // description's depth plane (z 17), so it stays on the plate under any tilt
        let k = if (p.z - e.z).abs() > 1e-3 { (Z - e.z) / (p.z - e.z) } else { 1.0 };
        (*t).pos_x = e.x + (p.x - e.x) * k + DX;
        (*t).pos_y = -(e.y + (p.y - e.y) * k) + DY;
    }
}

/// The menu leaves: its labels go with its description.
pub(super) unsafe fn labels_free(menu: *mut MainMenuData) {
    for l in LABELS.iter_mut().filter_map(|l| l.take_if(|l| l.menu == menu)) {
        HSD_SisLib_803A5CC4(l.text);
    }
}

#[cfg(test)]
mod tests {
    use super::super::mnmain::{ext::H_lbAudioAx_80024030, mn_803EB6B0};
    use super::*;
    use core::cell::Cell;

    thread_local! {
        pub static SWITCH: Cell<Option<bool>> = const { Cell::new(None) };
        static LAB: Cell<bool> = const { Cell::new(true) };
        static CLOSED: Cell<Option<&'static str>> = const { Cell::new(None) };
        static STARTS: Cell<u32> = const { Cell::new(0) };
        static HEARD: Cell<i32> = const { Cell::new(-1) };
    }

    fn switch(on: bool) {
        SWITCH.set(Some(on));
        set_host(Host { start: |_| Ok(STARTS.set(STARTS.get() + 1)), closed: || CLOSED.get(), codes: || false, lab: || LAB.get() });
    }

    #[test]
    fn our_rows_stand_where_retail_has_none() {
        for (i, e) in EXTRAS.iter().enumerate() {
            let retail = unsafe { mn_803EB6B0[e.kind as usize].selection_count as i32 };
            // the one after retail's last, or the two mn_80229938 hides
            assert!(e.sel == retail || [(4, 3), (1, 2)].contains(&(e.kind, e.sel)), "{}", e.label);
            assert!(EXTRAS[..i].iter().all(|o| (o.kind, o.sel) != (e.kind, e.sel)), "{}", e.label);
        }
    }

    #[test]
    fn off_means_retail() {
        switch(false);
        for e in &EXTRAS {
            assert!(at(e.kind, e.sel).is_none() && count(e.kind, e.sel) == e.sel, "{}", e.label);
        }
        switch(true);
        assert!(EXTRAS.iter().all(|e| at(e.kind, e.sel).is_some() && count(e.kind, e.sel) == e.sel + 1));
        LAB.set(false);
        assert!(at(1, 5).is_none(), "the LAB without its mod");
    }

    #[test]
    fn a_grey_row_stays_and_says_why() {
        switch(true);
        unsafe extern "C" fn heard(id: i32) {
            HEARD.set(id);
        }
        let press = |buttons| unsafe {
            H_lbAudioAx_80024030 = Some(heard);
            mn_804A04F0.hovered_selection = 5;
            (take(null_mut(), 1, buttons as u32), STARTS.get(), HEARD.get())
        };
        assert_eq!(press(MenuInput_Down), (false, 0, -1));
        CLOSED.set(Some("Not now."));
        assert_eq!(at(1, 5).map(|e| (e.line)()), Some("Not now."));
        assert_eq!(press(MenuInput_Confirm), (true, 0, 3));
        CLOSED.set(None);
        assert_eq!(press(MenuInput_Confirm), (true, 1, 1));
    }
}
