//! Slippi online submenu (`--slippi-menus on`), plan step 6. Logic follows Hero's `mu_slippi_menu.c` (Melee Unlocked,
//! GPLv3, used with permission), itself a native form of Slippi's Online/Menus Gecko codes (GPL-2.0-or-later):
//! the 1P menu's hidden third row (`SEL_1P_2`) becomes Online, and menu kind 8 (empty in retail) becomes the online
//! submenu, whose art and descriptions come from Slippi's patched MnMaAll / SdMenu served by `--slippi-menus`.
//!
//! The rows are the art's own order (Ranked, Unranked, Direct, Teams, Party: the label of each row is baked into
//! Slippi's MnMaAll slot by slot, so a row's slot is its mode id). Slippi's Ranked row is our ladder's
//! (melee/src/ladder_ranked.rs): its label art is redrawn as Ladder at run time ([`ranked_label`]) and picking it
//! asks the host for the ladder ([`take_ranked`]), never Slippi's ranked matchmaking ([`take_pick`] refuses
//! `MODE_RANKED` whatever set it). A build without the ladder keeps Ranked greyed with Slippi's own label (Hero: a
//! listing without a ladder keeps Ranked greyed and the page starts on Unranked). Teams and Party stay locked. The
//! YouGame page is a later round: `ROWS` is the one place it plugs in.
//! Nothing here runs unless [`ENABLED`] is set (the host sets it only when the system files loaded).

#![allow(non_snake_case, non_upper_case_globals, static_mut_refs, clippy::missing_safety_doc)]

use core::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use melee_types::*;
use super::mnmain::ext::{lbAudioAx_80024030, HSD_GObjFree, HSD_SisLib_803A5CC4};

use super::mnmain::{
    mn_803EB444, mn_803EB57C, mn_803EB5A0, mn_803EB5C4, mn_803EB66C, mn_803EB6B0, mn_804A04F0, mn_80229624, mn_80229894, sfxBack,
    sfxForward, sfxMove,
};

/// The system-file layer loaded and the host asked for the online menus.
pub static ENABLED: AtomicBool = AtomicBool::new(false);

/// Slippi's matchmaking mode ids (Hero `MU_SLP_MODE_*`, Slippi `ONLINE_MODE_*`).
pub const MODE_RANKED: i32 = 0;
pub const MODE_UNRANKED: i32 = 1;
pub const MODE_DIRECT: i32 = 2;
pub const MODE_TEAMS: i32 = 3;
pub const MODE_PARTY: i32 = 4;

/// The Slippi page's rows, top to bottom (Hero `mu_online_slippi_rows`).
pub const ROWS: [i32; 5] = [MODE_RANKED, MODE_UNRANKED, MODE_DIRECT, MODE_TEAMS, MODE_PARTY];

/// The row the player confirmed, as a mode id (-1: none yet). The host reads it with [`take_pick`].
static PICK: AtomicI32 = AtomicI32::new(-1);

/// Host-set, menu-only (never read by a match): the ladder is on in this build (melee/src/ladder_client.rs: an issuer
/// and client id are configured), so the Ranked row is the ladder's and unlocked.
pub static LADDER_ON: AtomicBool = AtomicBool::new(false);
/// Host-set, menu-only: the ladder account is signed in (picking the row then opens the select and queues).
pub static LADDER_SIGNED_IN: AtomicBool = AtomicBool::new(false);
/// The ladder row's request for the host ([`take_ranked`]): 0 none, [`RANKED_GATE`], [`RANKED_OPEN`].
static RANKED_REQ: AtomicI32 = AtomicI32::new(0);
/// Picked: the ladder gate opens (the browser sign-in when signed out, else the account check).
pub const RANKED_GATE: i32 = 1;
/// The gate let the player through: the ladder's select is open (idle: Start queues).
pub const RANKED_OPEN: i32 = 2;

/// The ladder gate (ladder-flow-proposal S3/S4, owner Dec 6: its own screen): the online menu's frame with the rows
/// swapped for one panel, while the host signs in or checks the account. The host (melee/src/ladder_ranked.rs) writes
/// the phase and the exit; the menu draws it and passes B on. Off the image, no heap (`slippi_css::HostCell`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    /// `GATE_*`.
    pub phase: u8,
    /// [`GATE_BROWSER`]: seconds left for the browser to come back.
    pub secs: i32,
    /// [`GATE_SIGNED_IN`]: the account's name.
    pub name: super::slippi_css::Text<32>,
    /// The menu's request for the host: [`GREQ_CANCEL`] (B).
    pub req: u8,
    /// The host's word to the menu: `GEXIT_*` (taken by the menu, once).
    pub exit: u8,
    /// A sound to play now (menu sounds: 0 back, 1 confirm, 3 error; -1 none), taken by the menu.
    pub sfx: i8,
    /// [`GEXIT_MENU`]: the reason for the description bar (never the code: that is the F1 Status's and the log's).
    pub reason: super::slippi_css::Text<48>,
}
pub const GATE_OFF: u8 = 0;
/// Waiting for the browser (the sign-in), with the time left; B cancels.
pub const GATE_BROWSER: u8 = 1;
/// Checking the account (normally under half a second); B cancels quietly.
pub const GATE_CHECKING: u8 = 2;
/// "Signed in as <name>", a moment before the select.
pub const GATE_SIGNED_IN: u8 = 3;
/// B on the gate.
pub const GREQ_CANCEL: u8 = 1;
/// Back to the online menu's rows, on the ladder row, the reason in the description bar.
pub const GEXIT_MENU: u8 = 1;
/// On to the ladder's select.
pub const GEXIT_SELECT: u8 = 2;
pub static GATE: super::slippi_css::HostCell<Gate> = super::slippi_css::HostCell::new(&melee_hoststate::LADDER_GATE, || Gate { sfx: -1, ..Default::default() });

/// The gate's line's room in characters (the SIS text at the gate's size, inside its box before the frame beside it).
pub const GATE_LINE_CHARS: usize = 29;
/// The account's name's room on "Signed in as <name>" (audit #9): the line's room after the words.
pub const GATE_NAME_CHARS: usize = GATE_LINE_CHARS - "Signed in as ".len();

/// The gate's panel lines for a phase (pure, tested): `[header, line, timer, prompt]`. The account's name is cut to
/// its room by `setflow_view::fit_name` with "..." (the SIS font has no ellipsis glyph).
pub fn gate_lines(g: &Gate) -> [String; 4] {
    let mmss = |s: i32| format!("{}:{:02}", s.max(0) / 60, s.max(0) % 60);
    match g.phase {
        GATE_BROWSER => ["Ladder".into(), "Sign in on your browser".into(), mmss(g.secs), "B Cancel".into()],
        GATE_CHECKING => ["Ladder".into(), "Checking account".into(), String::new(), String::new()],
        GATE_SIGNED_IN => ["Ladder".into(), format!("Signed in as {}", super::setflow_view::fit_name(g.name.as_str(), GATE_NAME_CHARS, "...").as_str()), String::new(), String::new()],
        _ => Default::default(),
    }
}

/// The description bar's reason for the ladder row (after the gate sent the player back): shown while the cursor
/// stays on the row. Menu-thread only.
static mut REASON: [u8; 48] = [0; 48];
static mut REASON_LEN: usize = 0;
/// The reason the ladder row's description shows instead of Slippi's line, if any.
pub fn ladder_reason() -> Option<&'static str> {
    unsafe {
        let s = core::str::from_utf8(&(&*(&raw const REASON))[..REASON_LEN]).ok()?;
        (!s.is_empty()).then_some(s)
    }
}
fn set_reason(r: &str) {
    unsafe {
        let n = r.len().min(48);
        (&mut *(&raw mut REASON))[..n].copy_from_slice(&r.as_bytes()[..n]);
        REASON_LEN = n;
    }
}
/// The online menu's data while it is up (set when it is built, mnmain.rs `mn_8022B3A0`): the gate hides its rows.
pub static mut MENU_DATA: *mut MainMenuData = core::ptr::null_mut();
/// The gate's text on the menu (its own SIS text, freed with the gate).
static mut GATE_TEXT: *mut HSD_Text = core::ptr::null_mut();
static mut GATE_SHOWN: [u8; 4] = [0; 4];
static mut GATE_HASH: u64 = 0;
/// The host asks the next main-menu entry to open on the online menu's ladder row (a ladder set is over).
static OPEN_ONLINE: AtomicBool = AtomicBool::new(false);

/// The ladder row's request, once.
pub fn take_ranked() -> i32 {
    RANKED_REQ.swap(0, Ordering::Relaxed)
}

/// The next main-menu entry opens on the online menu, on the ladder row (gmmenumode.rs).
pub fn request_online_menu() {
    OPEN_ONLINE.store(true, Ordering::Relaxed);
}

/// gmmenumode.rs: the main menu opens on the online menu's ladder row (once).
pub fn take_online_menu_request() -> bool {
    OPEN_ONLINE.swap(false, Ordering::Relaxed) && enabled()
}

/// The ladder row's label: the art's "Ranked" redrawn by the host as Ladder, in the other rows' format (see
/// [`ranked_label`]). `(width, height, gx format, pixels)`: true when it wrote the image.
pub static LABEL_PAINTER: std::sync::OnceLock<fn(u16, u16, u32, &mut [u8]) -> bool> = std::sync::OnceLock::new();

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Whether `row` of the online submenu can be picked (Hero `mu_slippi_option_unlocked`, trimmed to this round).
pub fn row_unlocked(row: i32) -> bool {
    match ROWS.get(row as usize) {
        Some(&MODE_DIRECT) | Some(&MODE_UNRANKED) => true,
        // the ladder's row, only in a build with the ladder (never Slippi's ranked)
        Some(&MODE_RANKED) => LADDER_ON.load(Ordering::Relaxed),
        _ => false,
    }
}

/// The online menu's row of `mode` (0 if it has none).
pub fn row_of(mode: i32) -> usize {
    ROWS.iter().position(|&m| m == mode).unwrap_or(0)
}

/// The confirmed mode, once (the host starts matchmaking for it).
/// Pick `mode` as the online submenu's confirm does (the match process came back to the online select after an
/// Unranked game: the menus pick the same mode again, idle, and Start searches).
pub fn repick(mode: i32) {
    PICK.store(mode, Ordering::Relaxed);
}

pub fn take_pick() -> Option<i32> {
    let p = PICK.swap(-1, Ordering::Relaxed);
    // never ranked: no path starts Ranked matchmaking, whatever set the pick
    (p >= 0 && p != MODE_RANKED).then_some(p)
}

static mut ANIM: [AnimLoopSettings; 8] = unsafe { core::mem::zeroed() };
static mut DESCRIPTIONS: [u16; 8] = [0; 8];

/// Menu kind 8 becomes the online submenu (Hero `mu_mnmain_install_online_menu`, Slippi OnMenuPrep). The row art
/// reuses retail's preview loops read on past their three entries (as on the console), option art from frame 140,
/// and Slippi's description ids in its patched SdMenu. Called once per main-menu entry while enabled.
pub unsafe fn install() {
    if !enabled() {
        return;
    }
    // Slippi's description ids per mode slot 0..7 (Online/Menus, from Slippi's code, not the disc).
    const SOURCE_DESCRIPTIONS: [u16; 8] = [0x645, 0x646, 0x647, 0x64B, 0x64C, 0x648, 0x649, 0x64A]; // [Slippi text id]
    let mut original: [AnimLoopSettings; 8] = core::mem::zeroed();
    for i in 0..3 {
        original[i] = mn_803EB57C[i];
        original[3 + i] = mn_803EB5A0[i];
    }
    original[6] = mn_803EB5C4[0];
    original[7] = mn_803EB5C4[1];
    for (i, &mode) in ROWS.iter().enumerate() {
        ANIM[i] = original[mode as usize];
        DESCRIPTIONS[i] = SOURCE_DESCRIPTIONS[mode as usize];
    }
    let k = &mut mn_803EB6B0[MENU_KIND_8 as usize];
    k.anim_loop = ANIM.as_mut_ptr();
    k.start_frame = 140.0;
    k.description_indices = DESCRIPTIONS.as_mut_ptr();
    k.selection_count = ROWS.len() as u8;
    k.think = Some(online_menu_think);
    // The 1P menu's row 2 (Online): Slippi's description and the character select's preview (its own frames are blank).
    mn_803EB66C[SEL_1P_2 as usize] = 0x644; // [Slippi text id]
    mn_803EB444[SEL_1P_2 as usize] = mn_803EB57C[0];
}

/// Picking Online on the 1P menu (Hero `mu_slippi_switch_to_online_menu`, Slippi OnlineModeOptionSelected).
pub unsafe fn open_from_1p() {
    install();
    let first = (0..ROWS.len() as i32).find(|&r| row_unlocked(r)).unwrap_or(0);
    eprintln!("online menu: opened (Slippi page, {} rows)", ROWS.len());
    mn_80229894(MENU_KIND_8 as s32, first as u16, 1);
}

/// The online submenu's think (Hero `mu_slippi_online_menu_think`, trimmed to cursor, back and confirm).
pub unsafe extern "C" fn online_menu_think(_gp: *mut HSD_GObj) {
    let count = ROWS.len() as i32;
    let buttons = mn_80229624(4);
    mn_804A04F0.buttons = buttons as u64;
    let cur = mn_804A04F0.hovered_selection as i32;
    if gate_think(buttons) {
        return;
    }
    if buttons & MenuInput_Confirm as u32 != 0 {
        if !row_unlocked(cur) {
            sfxBack();
            return;
        }
        sfxForward();
        let mode = ROWS[cur as usize];
        if mode == MODE_RANKED {
            // our ladder (melee/src/ladder_ranked.rs), never Slippi's ranked matchmaking: PICK is not set. The gate
            // opens at once (rule 1: nothing happens without a screen); the host decides sign-in or account check.
            eprintln!("online menu: picked the ladder: the gate ({})", if LADDER_SIGNED_IN.load(Ordering::Relaxed) { "account check" } else { "browser sign-in" });
            set_reason("");
            GATE.with(|g| {
                *g = Gate { phase: if LADDER_SIGNED_IN.load(Ordering::Relaxed) { GATE_CHECKING } else { GATE_BROWSER }, secs: 180, sfx: -1, ..Default::default() };
            });
            RANKED_REQ.store(RANKED_GATE, Ordering::Relaxed);
            gate_rows(true);
            return;
        }
        eprintln!("online menu: picked {} (mode {mode})", mode_name(mode));
        // Direct asks for the opponent's connect code on Melee's name-entry keyboard first (Hero `load_code_entry`).
        // MELEE_SLIPPI_DIRECT_CODE (tests) skips the keyboard.
        if mode == MODE_DIRECT && std::env::var("MELEE_SLIPPI_DIRECT_CODE").map_or(true, |v| v.is_empty()) {
            open_code_entry(_gp);
            return;
        }
        PICK.store(mode, Ordering::Relaxed);
        mn_804A04F0.entering_menu = 1;
        // on to the online select while the host searches (Slippi: the CSS shows the search)
        super::slippi_css::begin(mode, &std::env::var("MELEE_SLIPPI_DIRECT_CODE").unwrap_or_default());
        super::slippi_css::enter_from_menu();
    } else if buttons & MenuInput_Back as u32 != 0 {
        sfxBack();
        set_reason("");
        mn_804A04F0.entering_menu = 0;
        eprintln!("online menu: back to the 1P menu");
        mn_80229894(MENU_KIND_1P as s32, SEL_1P_2 as u16, 0);
    } else if buttons & (MenuInput_Up as u32 | MenuInput_Down as u32) != 0 {
        sfxMove();
        // the gate's reason goes once the cursor leaves the ladder row
        set_reason("");
        let step = if buttons & MenuInput_Up as u32 != 0 { count - 1 } else { 1 };
        let mut s = cur;
        for _ in 0..count {
            s = (s + step) % count;
            if row_unlocked(s) {
                break;
            }
        }
        mn_804A04F0.hovered_selection = s as u16;
    }
}

/// The row joints the gate hid, with whether each was hidden before (restored exactly when the gate ends: a lock icon
/// or a scrolled-off row stays as it was).
static mut GATE_SAVED: [(usize, bool); 512] = [(0, false); 512];
static mut GATE_SAVED_N: usize = 0;

/// The online menu was built (`mn_8022B3A0`): its data for the gate, and no saved joints of an older menu.
pub unsafe fn menu_built(d: *mut MainMenuData) {
    MENU_DATA = d;
    GATE_SAVED_N = 0;
}

/// The gate's rows: hidden while the gate is up (the online menu's frame and grid stay, so the cut is soft), shown
/// again as they were when it ends ([`gate_think`]). The menu is not rebuilt: a rebuild of the same menu kind leaves
/// the old menu's objects up (`mn_8022AD0C` only leaves when `cur_menu` changes).
unsafe fn gate_rows(hide: bool) {
    unsafe fn walk(j: *mut HSD_JObj, f: &mut dyn FnMut(*mut HSD_JObj)) {
        let mut c = j;
        while !c.is_null() {
            f(c);
            walk((*c).child, f);
            c = (*c).next;
        }
    }
    let saved = &mut *(&raw mut GATE_SAVED);
    let n = &mut *(&raw mut GATE_SAVED_N);
    if !hide {
        for &(p, was) in saved[..*n].iter() {
            let j = p as *mut HSD_JObj;
            if !was {
                (*j).flags &= !(JOBJ_HIDDEN as u32);
            }
        }
        *n = 0;
        return;
    }
    let d = MENU_DATA;
    if d.is_null() || *n != 0 {
        return;
    }
    for i in 0..ROWS.len() {
        let j = (*d).tree[super::mnmain::mn_803EAE68[i] as usize];
        if j.is_null() {
            continue;
        }
        // the row's own joint and everything under it (not its siblings: the next row)
        let mut each = |c: *mut HSD_JObj| {
            if *n < saved.len() {
                saved[*n] = (c as usize, (*c).flags & JOBJ_HIDDEN as u32 != 0);
                *n += 1;
                (*c).flags |= JOBJ_HIDDEN as u32;
            }
        };
        each(j);
        walk((*j).child, &mut each);
    }
}

unsafe fn gate_text_free() {
    if !GATE_TEXT.is_null() {
        HSD_SisLib_803A5CC4(GATE_TEXT);
        GATE_TEXT = core::ptr::null_mut();
    }
    GATE_HASH = 0;
}

/// The gate's panel where the rows were: the header, the line, the timer and the prompt (SIS text in the menu's own
/// font and canvas, as the description bar's). Rebuilt only when a line changes.
unsafe fn gate_draw(g: &Gate) {
    use melee_runtime::tu::hsd_3A64 as sis;
    let lines = gate_lines(g);
    let hash = lines.iter().fold(0xcbf29ce484222325u64, |h, l| l.bytes().fold(h ^ 0xff, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3)));
    if hash == GATE_HASH && !GATE_TEXT.is_null() {
        return;
    }
    gate_text_free();
    let t = sis::HSD_SisLib_803A6754(0, super::mnmain::mn_804D6BB4 as i32);
    if t.is_null() {
        return;
    }
    let tune = |i: usize, d: f32| -> f32 {
        std::env::var("MELEE_GATE_PLACE").ok().and_then(|s| s.split(',').nth(i).and_then(|x| x.trim().parse().ok())).unwrap_or(d)
    };
    (*t).pos_x = tune(0, -13.0);
    (*t).pos_y = tune(1, -6.0);
    (*t).pos_z = 17.0;
    (*t).box_size_x = 400.0;
    (*t).box_size_y = 200.0;
    let f = tune(2, 0.03);
    (*t).font_size.x = f;
    (*t).font_size.y = f;
    (*t).default_alignment = 0;
    (*t).default_kerning = 1;
    let white = GXColor { r: 0xff, g: 0xff, b: 0xff, a: 0xff };
    let gray = GXColor { r: 0xb4, g: 0xb4, b: 0xb4, a: 0xff };
    let gold = GXColor { r: 0xf0, g: 0xc0, b: 0x50, a: 0xff };
    let step = tune(3, 60.0);
    // (line, y in the text's units, scale, colour): header, the line, the timer, the prompt
    let place = [(0.0, 1.2, gold), (step * 1.4, 1.0, white), (step * 2.4, 1.0, white), (step * 3.8, 0.8, gray)];
    for (l, &(y, s, c)) in lines.iter().zip(place.iter()) {
        if l.is_empty() {
            continue;
        }
        let n = sis::HSD_SisLib_803A6B98_bytes(t, 0.0, y, Some(&super::slippi_css::sis_text(l)));
        sis::HSD_SisLib_803A7548(t, n, s, s);
        sis::HSD_SisLib_803A74F0(t, n, &c);
    }
    GATE_TEXT = t;
    GATE_HASH = hash;
}

/// The gate's part of the online menu's think. True while the gate has the menu (no row input). The host's exit: back
/// to the rows on the ladder row (the menu rebuilt, the reason in the description bar), or on to the ladder's select.
unsafe fn gate_think(buttons: u32) -> bool {
    let g = GATE.with(|g| {
        let c = *g;
        g.exit = 0;
        g.sfx = -1;
        c
    });
    if g.sfx >= 0 {
        lbAudioAx_80024030(g.sfx as i32);
    }
    match g.exit {
        GEXIT_MENU => {
            gate_text_free();
            GATE.with(|x| x.phase = GATE_OFF);
            set_reason(g.reason.as_str());
            eprintln!("online menu: ladder gate: back to the online menu ({})", if g.reason.is_empty() { "-" } else { g.reason.as_str() });
            // the rows back as they were, the cursor on the ladder row, and its description bar rebuilt with the
            // reason (mnmain.rs `mn_80229A7C` asks `ladder_reason`); no menu rebuild (see `gate_rows`)
            gate_rows(false);
            let d = MENU_DATA;
            mn_804A04F0.hovered_selection = row_of(MODE_RANKED) as u16;
            if !d.is_null() {
                super::mnmain::mn_80229A7C_dontinline(d as *mut core::ffi::c_void, MENU_KIND_8 as core::ffi::c_int, row_of(MODE_RANKED) as core::ffi::c_int);
            }
            return true;
        }
        GEXIT_SELECT => {
            gate_text_free();
            GATE.with(|x| x.phase = GATE_OFF);
            eprintln!("online menu: ladder gate: on to the ladder's select");
            // the rows stay hidden while the menu leaves; its joints go with it
            GATE_SAVED_N = 0;
            RANKED_REQ.store(RANKED_OPEN, Ordering::Relaxed);
            mn_804A04F0.entering_menu = 1;
            super::slippi_css::begin(MODE_RANKED, "");
            super::slippi_css::enter_from_menu();
            return true;
        }
        _ => {}
    }
    if g.phase == GATE_OFF {
        return false;
    }
    if buttons & MenuInput_Back as u32 != 0 && g.req == 0 {
        GATE.with(|x| x.req = GREQ_CANCEL);
        eprintln!("online menu: ladder gate: B");
    }
    gate_draw(&g);
    true
}

// ---- connect-code entry (plan step 7) ----------------------------------------------------------------------------
// Hero's `load_code_entry` (mu_slippi_css.c) opens Melee's name-entry keyboard in a connect-code mode, and his
// keyboard input (`css_codes.c` kb_input) collects code letters instead of a 4-letter name and leaves without making
// a name tag. Here the keyboard is reached the way the Names screen's "New" reaches it (mnName_8023AC40, then
// mnNameNew_EnterFromMnName): the vanilla keys, cursor and sounds; only the input routine is ours while the mode is on.
// The US keyboard has no '#' key: the first digit after the tag letters puts the '#' in (a code is letters, '#',
// digits). The name field shows the last four characters typed. Start (or the OK key) confirms, B erases (leaves when
// empty), X clears.

/// 0: off, 1: the Names screen is opening and the keyboard follows on its first frame, 2: the keyboard takes input.
static CODE_STATE: AtomicI32 = AtomicI32::new(0);
static mut CODE: [u8; CODE_MAX] = [0; CODE_MAX];
static mut CODE_LEN: usize = 0;
/// The confirmed code (Direct's search target), once.
/// (Host-read, off the image, no heap: `slippi_css::HostCell`.)
pub(super) static CODE_DONE: super::slippi_css::HostCell<Option<super::slippi_css::Text<32>>> = super::slippi_css::HostCell::new(&melee_hoststate::DIRECT_CODE, || None);
/// Hero's name field holds 8 characters (tag, '#', digits).
pub const CODE_MAX: usize = 8;

pub fn code_entry_pending() -> bool {
    CODE_STATE.load(Ordering::Relaxed) == 1
}
pub fn code_entry_active() -> bool {
    CODE_STATE.load(Ordering::Relaxed) == 2
}
/// Direct's code set by the host instead of the code screen (the ladder's pairing, melee/src/ladder_client.rs): the
/// same slot the code screen's confirm fills, taken with the pick.
pub fn set_direct_code(code: &str) {
    CODE_DONE.with(|d| *d = Some(code.into()));
}

/// The connect code typed for Direct (the host takes it with the pick).
pub fn take_direct_code() -> Option<String> {
    CODE_DONE.with(|d| d.take()).map(|t| t.to_string())
}

unsafe fn open_code_entry(gp: *mut HSD_GObj) {
    CODE_LEN = 0;
    CODE_STATE.store(1, Ordering::Relaxed);
    eprintln!("online menu: Direct: connect-code entry");
    super::mnname::mnName_8023AC40();
    HSD_GObjFree(gp);
}

/// The Names screen's think on its first frame while code entry is pending: press its "New" (the vanilla path).
pub unsafe fn code_entry_from_names() {
    use super::mnname::*;
    let gobj2 = (*mnName_804D6BF8).user_data as *mut MnName_GObj;
    mnName_80239878(1, gobj2 as *mut HSD_GObj);
    mnName_80238A04(gobj2 as *mut HSD_GObj, 0x18, 1);
    if !(*gobj2).text2.is_null() {
        HSD_SisLib_803A5CC4((*gobj2).text2);
    }
    let count = mnName_CountValid();
    super::mnnamenew::mnNameNew_EnterFromMnName(count as s32 as *mut core::ffi::c_void);
    CODE_STATE.store(2, Ordering::Relaxed);
}

/// A key's glyph as a code character: fullwidth or ASCII letters and digits (Hero `kb_symbol`, without his share-code
/// folding of O/I/L).
pub fn glyph_to_code_char(g: &[u8]) -> Option<u8> {
    let s = core::str::from_utf8(g.split(|&b| b == 0).next().unwrap_or(&[])).ok()?;
    let c = s.chars().next()?;
    let c = match c as u32 {
        0xFF21..=0xFF3A => (b'A' + (c as u32 - 0xFF21) as u8) as char,
        0xFF41..=0xFF5A => (b'A' + (c as u32 - 0xFF41) as u8) as char,
        0xFF10..=0xFF19 => (b'0' + (c as u32 - 0xFF10) as u8) as char,
        _ => c.to_ascii_uppercase(),
    };
    (c.is_ascii_uppercase() || c.is_ascii_digit()).then_some(c as u8)
}

/// Adds `c` to `code` by the code rules; false if it does not fit (a letter after '#', or the field is full).
pub fn code_push(code: &mut [u8; CODE_MAX], len: &mut usize, c: u8) -> bool {
    let hash = code[..*len].contains(&b'#');
    if c.is_ascii_digit() && !hash {
        if *len == 0 || *len + 2 > CODE_MAX {
            return false;
        }
        code[*len] = b'#';
        *len += 1;
    } else if c.is_ascii_uppercase() && hash || *len >= CODE_MAX {
        return false;
    }
    code[*len] = c;
    *len += 1;
    true
}

/// A complete code: letters, '#', at least one digit.
pub fn code_complete(code: &[u8]) -> bool {
    match code.iter().position(|&b| b == b'#') {
        Some(h) => h > 0 && h + 1 < code.len() && code[h + 1..].iter().all(u8::is_ascii_digit),
        None => false,
    }
}

unsafe fn code_show(data: *mut NameNewEntry) {
    use super::mnnamenew::*;
    let code = &CODE[..CODE_LEN];
    // the field's four slots keep the vanilla cursor; the whole code is drawn by code_draw (mnNameNew_8023CE4C)
    let shown = &code[code.len().saturating_sub(4)..];
    let text = &raw mut mnNameNew_CurrentNameText as *mut u8;
    for slot in 0..4 {
        let p = text.add(slot * 3);
        match shown.get(slot) {
            Some(&c) => {
                // the fullwidth form, as the keyboard types it (U+FF03 '#', U+FF10.. digits, U+FF21.. letters)
                let cp = 0xFF00 + (c as u32 - 0x20);
                let mut buf = [0u8; 4];
                let e = char::from_u32(cp).unwrap().encode_utf8(&mut buf);
                core::ptr::copy_nonoverlapping(e.as_ptr(), p, 3);
            }
            None => *p = mnNameNew_NullCharacter[0] as u8,
        }
    }
    (*data).cursor_pos = shown.len().min(3) as u8;
    mnNameNew_8023CE4C();
}

/// The name field while code entry is on: every character of the code (up to [`CODE_MAX`]) at half the slot pitch,
/// not just the last four (Hero shows the whole code). Returns false when code entry is off (the vanilla draw runs).
pub unsafe fn code_draw(text: *mut HSD_Text, slot_pitch: f32) -> bool {
    use melee_runtime::tu::hsd_3A64 as sis;
    if !code_entry_active() {
        return false;
    }
    (*text).font_size.x = 0.028;
    let pitch = slot_pitch * 0.5;
    for (i, &c) in CODE[..CODE_LEN].iter().enumerate() {
        let ch = char::from_u32(0xFF00 + (c as u32 - 0x20)).unwrap();
        let mut b = [0u8; 4];
        let n = sis::HSD_SisLib_803A6B98(text, pitch * i as f32 / (*text).font_size.x, 0.0, Some(ch.encode_utf8(&mut b)));
        let col = super::mnnamenew::mnNameNew_804D4F78;
        sis::HSD_SisLib_803A74F0(text, n, &col);
    }
    true
}

unsafe fn code_leave(confirmed: bool) {
    CODE_STATE.store(0, Ordering::Relaxed);
    super::mnnamenew::mnNameNew_8023B224(0); // back to the Names screen; no name tag is made
    if confirmed {
        let code = String::from_utf8_lossy(&CODE[..CODE_LEN]).into_owned();
        eprintln!("online menu: Direct: connect code {code} confirmed");
        CODE_DONE.with(|d| *d = Some(code.as_str().into()));
        PICK.store(MODE_DIRECT, Ordering::Relaxed);
        mn_804A04F0.entering_menu = 1;
        super::slippi_css::begin(MODE_DIRECT, &String::from_utf8_lossy(&CODE[..CODE_LEN]));
        super::slippi_css::enter_from_menu();
    } else {
        eprintln!("online menu: Direct: code entry cancelled");
        mn_804A04F0.entering_menu = 0;
        super::mnname::ext::HSD_SisLib_803A5D30();
        mn_80229894(MENU_KIND_8 as s32, row_of(MODE_DIRECT) as u16, 3);
    }
}

unsafe fn code_confirm() -> bool {
    if code_complete(&CODE[..CODE_LEN]) {
        lbAudioAx_80024030(1);
        code_leave(true);
        true
    } else {
        lbAudioAx_80024030(3);
        false
    }
}

/// The keyboard's input while code entry is on (Hero `kb_input`, for connect codes).
pub unsafe fn code_input() {
    use super::mnnamenew::*;
    let data = (*mnNameNew_804D6C08).user_data as *mut NameNewEntry;
    let hov = &raw mut mn_804A04F0.hovered_selection;
    let b = mn_80229624(mnNameNew_PortInUse as u32);
    mn_804A04F0.buttons = b as u64;
    if b & MenuInput_AButton as u32 != 0 {
        let sel = *hov;
        if sel < 0x32 {
            let mut g = [0 as core::ffi::c_char; 8];
            AddCharacterToName(g.as_mut_ptr(), sel as u8, 0, (*data).mode);
            let g: [u8; 8] = core::mem::transmute(g);
            match glyph_to_code_char(&g) {
                Some(c) if code_push(&mut CODE, &mut CODE_LEN, c) => {
                    lbAudioAx_80024030(1);
                    if CODE_LEN == CODE_MAX {
                        *hov = 0x39;
                    }
                }
                _ => lbAudioAx_80024030(3),
            }
        } else if sel == 0x36 {
            if CODE_LEN > 0 {
                code_erase();
                lbAudioAx_80024030(0);
            } else {
                lbAudioAx_80024030(3);
            }
        } else if sel == 0x38 || sel == 0x39 {
            if code_confirm() {
                return;
            }
        } else if sel == 0x32 {
            lbAudioAx_80024030(0);
            return code_leave(false);
        } else {
            lbAudioAx_80024030(3);
        }
    } else if b & MenuInput_StartButton as u32 != 0 {
        if code_confirm() {
            return;
        }
    } else if b & MenuInput_Back as u32 != 0 {
        lbAudioAx_80024030(0);
        if CODE_LEN == 0 {
            return code_leave(false);
        }
        code_erase();
    } else if b & MenuInput_XButton as u32 != 0 {
        CODE_LEN = 0;
        lbAudioAx_80024030(0);
    } else if b & (MenuInput_Up | MenuInput_Down | MenuInput_Left | MenuInput_Right) as u32 != 0 {
        let next = mnNameNew_8023BAA8(data, b as i32, *hov as u8) as u16;
        if next != *hov {
            lbAudioAx_80024030(2);
            mnNameNew_8023B0F8(mnNameNew_804D6C08, next as u8);
            *hov = next;
            if next < 0x32 {
                (*data).last_key_sel = next as u8;
            }
            mnNameNew_8023B314(data, next as i32);
        }
    }
    code_show(data);
}

unsafe fn code_erase() {
    CODE_LEN -= 1;
    // the '#' goes with the last digit
    if CODE_LEN > 0 && CODE[CODE_LEN - 1] == b'#' {
        CODE_LEN -= 1;
    }
}

/// The ladder row's label strip (`label`: the row plate's part 1, its frame set by the menu; mnmain.rs): with the
/// ladder on, the image the strip shows ("Ranked", Slippi's art) is redrawn in place as Ladder by the host's painter
/// ([`LABEL_PAINTER`]): the loaded file's copy in memory only, never the file on disk. The texture cache keys on the
/// bytes, so the redraw shows from the first frame; a second entry finds it redrawn already (the painter is
/// idempotent). `MELEE_LABEL_LOG=1` logs every texture of the strip.
pub unsafe fn ranked_label(label: *mut HSD_JObj) {
    let log = std::env::var("MELEE_LABEL_LOG").is_ok_and(|v| v == "1");
    if label.is_null() || !(LADDER_ON.load(Ordering::Relaxed) || log) {
        return;
    }
    let mut stack = [core::ptr::null_mut::<HSD_JObj>(); 32];
    let mut n = 1;
    stack[0] = label;
    let mut painted = 0;
    while n > 0 {
        n -= 1;
        let j = stack[n];
        if !(*j).child.is_null() && n < 32 {
            stack[n] = (*j).child;
            n += 1;
        }
        if !(*j).next.is_null() && j != label && n < 32 {
            stack[n] = (*j).next;
            n += 1;
        }
        if (*j).flags & (JOBJ_SPLINE as u32 | JOBJ_PTCL as u32) != 0 {
            continue;
        }
        let mut d = (*j).u.dobj;
        while !d.is_null() {
            let m = (*d).mobj;
            let mut t = if m.is_null() { core::ptr::null_mut() } else { (*m).tobj };
            while !t.is_null() {
                let im = (*t).imagedesc;
                if !im.is_null() && !(*im).image_ptr.is_null() {
                    let (w, h, f) = ((*im).width, (*im).height, (*im).format as u32);
                    let len = gx_image_bytes(w, h, f);
                    if log {
                        eprintln!("online menu: ladder label: texture {w}x{h} format {f} ({len:?} bytes)");
                        // MELEE_LABEL_DUMP=<dir>: the strip's texture bytes as loaded (a local look at its format, never kept)
                        if let (Ok(d), Some(n)) = (std::env::var("MELEE_LABEL_DUMP"), len) {
                            let px = core::slice::from_raw_parts((*im).image_ptr as *const u8, n);
                            let _ = std::fs::write(std::path::Path::new(&d).join(format!("label-{w}x{h}-f{f}.bin")), px);
                        }
                    }
                    if let (Some(p), true, Some(len)) = (LABEL_PAINTER.get(), LADDER_ON.load(Ordering::Relaxed), len) {
                        let px = core::slice::from_raw_parts_mut((*im).image_ptr as *mut u8, len);
                        if p(w, h, f, px) {
                            painted += 1;
                            if let (true, Ok(d)) = (log, std::env::var("MELEE_LABEL_DUMP")) {
                                let _ = std::fs::write(std::path::Path::new(&d).join(format!("ladder-{w}x{h}-f{f}.bin")), &*px);
                            }
                        }
                    }
                }
                t = (*t).next;
            }
            d = (*d).next;
        }
    }
    if painted > 0 && log {
        eprintln!("online menu: ladder label: {painted} texture(s) drawn as Ladder");
    }
}

/// The size of a GX texture's level 0 (padded to whole blocks), for the formats a menu label can be in.
pub fn gx_image_bytes(w: u16, h: u16, fmt: u32) -> Option<usize> {
    let (bw, bh, bytes) = match fmt {
        0 | 8 | 14 => (8, 8, 32),    // I4, C4, CMPR
        1 | 2 | 9 => (8, 4, 32),     // I8, IA4, C8
        3 | 4 | 5 | 10 => (4, 4, 32), // IA8, RGB565, RGB5A3, C14X2
        6 => (4, 4, 64),             // RGBA8
        _ => return None,
    };
    let (w, h) = (w as usize, h as usize);
    Some(w.div_ceil(bw) * h.div_ceil(bh) * bytes)
}

pub fn mode_name(mode: i32) -> &'static str {
    match mode {
        MODE_RANKED => "Ranked",
        MODE_UNRANKED => "Unranked",
        MODE_DIRECT => "Direct",
        MODE_TEAMS => "Teams",
        MODE_PARTY => "Party",
        _ => "?",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_rules() {
        let mut c = [0u8; CODE_MAX];
        let mut n = 0;
        assert!(!code_push(&mut c, &mut n, b'0')); // a digit needs a tag first
        for &k in b"BBBB002" {
            assert!(code_push(&mut c, &mut n, k));
        }
        assert_eq!(&c[..n], b"BBBB#002");
        assert!(code_complete(&c[..n]));
        assert!(!code_push(&mut c, &mut n, b'3')); // full
        assert!(!code_complete(b"BBBB") && !code_complete(b"#12") && !code_complete(b"AB#"));
        let mut n2 = 2;
        let mut c2 = *b"A#\0\0\0\0\0\0";
        assert!(!code_push(&mut c2, &mut n2, b'Z')); // no letters after '#'
        assert_eq!(glyph_to_code_char("Ｂ".as_bytes()), Some(b'B'));
        assert_eq!(glyph_to_code_char("２".as_bytes()), Some(b'2'));
        assert_eq!(glyph_to_code_char("＄".as_bytes()), None);
    }

    /// Task 14 (audit #9): a long name in the sign-in panel ran into the frame beside it; `fit_name` cuts it to the
    /// line's room with "..." (the SIS font has no ellipsis glyph). A short name is untouched.
    #[test]
    fn signin_name_fits() {
        let long = "ABCDEFGHIJKLMNOPQRSTUVWX"; // 24 characters
        let g = Gate { phase: GATE_SIGNED_IN, name: long.into(), ..Default::default() };
        let l = gate_lines(&g);
        let name = l[1].strip_prefix("Signed in as ").expect("the line");
        assert_eq!(name.chars().count(), GATE_NAME_CHARS);
        assert!(name.ends_with("...") && long.starts_with(name.trim_end_matches("...")), "{name:?}");
        assert!(l[1].chars().count() <= GATE_LINE_CHARS, "{:?}", l[1]);
        let short = Gate { name: "Maple".into(), ..g };
        assert_eq!(gate_lines(&short)[1], "Signed in as Maple");
    }

    #[test]
    fn rows_and_locks() {
        assert_eq!(ROWS[0], MODE_RANKED);
        LADDER_ON.store(false, Ordering::Relaxed);
        assert!(!row_unlocked(0) && !row_unlocked(row_of(MODE_RANKED) as i32));
        // the ladder's row: unlocked with the ladder on, and still never Slippi's ranked matchmaking
        LADDER_ON.store(true, Ordering::Relaxed);
        assert!(row_unlocked(row_of(MODE_RANKED) as i32));
        PICK.store(MODE_RANKED, Ordering::Relaxed);
        assert_eq!(take_pick(), None);
        LADDER_ON.store(false, Ordering::Relaxed);
        assert_eq!(gx_image_bytes(64, 16, 0), Some(512));
        assert_eq!(gx_image_bytes(10, 5, 3), Some(3 * 2 * 32));
        assert!(row_unlocked(1) && row_unlocked(2));
        assert!(!row_unlocked(3) && !row_unlocked(4));
        PICK.store(MODE_RANKED, Ordering::Relaxed);
        assert_eq!(take_pick(), None);
        assert_eq!(take_pick(), None);
        PICK.store(MODE_DIRECT, Ordering::Relaxed);
        assert_eq!(take_pick(), Some(MODE_DIRECT));
        assert_eq!(take_pick(), None);
    }
}
