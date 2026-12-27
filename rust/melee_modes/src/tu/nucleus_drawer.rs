//! The CSS quick-vault drawer, the player's skin UI: R on any character select (offline and the online select) opens a
//! list of the door's fighter's skins; up / down moves (the list scrolls), A equips an installed skin (the door's
//! costume becomes that skin's X / Y cycle index) or installs an approved one, B or R closes. On by default;
//! `MELEE_QUICK_VAULT=0` turns it off (the retail select untouched). The probe's own view (`melee nucleus-probe`) is
//! separate and stays a dev tool.
//!
//! This file is the decision logic (pure, unit tested); mncharsel.rs holds the glue (texts, pads, doors) and the host
//! (melee skin_drawer.rs) the data: the fighter's installed skins and the approved-list skins not installed yet, and
//! the install queue (skin_store, off the game thread, never during a netplay session).
//!
//! The guards the owner approved (Dec 12 clash table):
//! * only a plain digital R press opens: no L, A, B, X, Y, Z or Start held with it. The soft reset (L + R + Start,
//!   `PAD_LR_START`, gm_1A36.rs) and the adapter's L + R + Y + X + Start recalibration therefore never open it, and
//!   the soft reset is tested first anyway (mnCharSel_Scene_OnFrame runs it before the drawer).
//! * not during the select's entry delay (its first 0x1E frames, the retail setup value), not while locked in online
//!   (`slippi_css::block_unselect`); a door with no fighter buzzes.
//! * on the 1P-family selects (match type >= REG_CLASSIC) the C-stick SMASH / CAMERA toggle takes L only while the
//!   drawer is on (retail: L or R).

use melee_types::{HSD_PAD_A, HSD_PAD_B, HSD_PAD_DPADDOWN, HSD_PAD_DPADUP, HSD_PAD_L, HSD_PAD_R, HSD_PAD_START, HSD_PAD_X, HSD_PAD_Y, HSD_PAD_Z};

pub const R: u32 = HSD_PAD_R as u32;
pub const L: u32 = HSD_PAD_L as u32;
const A: u32 = HSD_PAD_A as u32;
const B: u32 = HSD_PAD_B as u32;
const X: u32 = HSD_PAD_X as u32;
const Y: u32 = HSD_PAD_Y as u32;
const Z: u32 = HSD_PAD_Z as u32;
const START: u32 = HSD_PAD_START as u32;
const UP: u32 = HSD_PAD_DPADUP as u32;
const DOWN: u32 = HSD_PAD_DPADDOWN as u32;
/// Buttons that, held with R, mean a combo (soft reset, recalibration) or another action: R then does not open.
const NOT_WITH: u32 = L | A | B | X | Y | Z | START;

static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// The host's setting (settings.cfg `quick_vault=0`), before the first [`enabled`]; the environment still wins.
pub fn set_enabled(on: bool) {
    let _ = ENABLED.set(on && enabled_from(std::env::var("MELEE_QUICK_VAULT").ok().as_deref()));
}

/// The drawer is on unless `MELEE_QUICK_VAULT=0` / `quick_vault=0` (no probe flag needed: it is the player's skin UI).
pub fn enabled() -> bool {
    *ENABLED.get_or_init(|| enabled_from(std::env::var("MELEE_QUICK_VAULT").ok().as_deref()))
}

/// [`enabled`] on an explicit value (unit tests).
pub fn enabled_from(v: Option<&str>) -> bool {
    v.map(str::trim) != Some("0")
}

// ---- the chat guard: a port whose drawer is open is the drawer's, not chat's ----

/// Ports the drawer owns (bit n = port n), and when the select last said so: the select refreshes this every frame,
/// and a mark older than [`BUSY_STALE_MS`] counts as clear, so leaving the select any way (a soft reset with the
/// drawer open included) frees the ports without a hook on every exit.
static BUSY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static BUSY_AT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub const BUSY_STALE_MS: u64 = 250;

fn now_ms() -> u64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    // +1: a mark made in the first millisecond is not the "never set" zero
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}

/// The select's frame: the ports the drawer owns now (an open drawer's port, and a port held until release after it
/// closed).
pub fn set_busy_ports(mask: u8) {
    BUSY.store(mask, std::sync::atomic::Ordering::Relaxed);
    BUSY_AT_MS.store(now_ms(), std::sync::atomic::Ordering::Relaxed);
}

/// Whether port `port` belongs to the drawer: chat (the controller keyboard's Z + D-pad Up, the online select's
/// D-pad quick chat) asks this before it reads that port. False while no drawer is open (nothing marks a port).
pub fn port_busy(port: usize) -> bool {
    busy_at(BUSY.load(std::sync::atomic::Ordering::Relaxed), BUSY_AT_MS.load(std::sync::atomic::Ordering::Relaxed), now_ms(), port)
}

/// [`port_busy`] on explicit values (unit tests).
pub fn busy_at(mask: u8, marked_ms: u64, now_ms: u64, port: usize) -> bool {
    port < 8 && mask & (1 << port) != 0 && marked_ms != 0 && now_ms.saturating_sub(marked_ms) <= BUSY_STALE_MS // semantics: allow(port < 8)
}

/// The buttons that flip the 1P selects' C-stick SMASH / CAMERA toggle (mncharsel.rs): retail L or R; L alone while
/// the drawer owns R.
pub fn cstick_toggle_mask(flag: bool) -> u32 {
    if flag { L } else { L | R }
}

/// What an R press on the select does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// Not an opening press (no R edge, a combo, the entry delay, locked in): the input goes on as usual.
    Ignore,
    /// R on a door with no fighter: the error sound, nothing opens.
    Buzz,
    Open,
}

/// The open guards. `trigger`: this frame's new presses; `held`: the buttons down; `entry_delay`: frames left of the
/// select's entry delay; `locked`: `slippi_css::block_unselect()`.
pub fn may_open(trigger: u32, held: u32, entry_delay: u8, has_fighter: bool, locked: bool) -> Open {
    if trigger & R == 0 || held & NOT_WITH != 0 || entry_delay != 0 || locked {
        return Open::Ignore;
    }
    if !has_fighter {
        return Open::Buzz;
    }
    Open::Open
}

/// Where a drawer row's skin is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowState {
    /// In this run's costume table: A equips it as costume `costume` (absolute index).
    Installed { costume: u8 },
    /// On the approved list, not installed: A queues the install.
    Get,
    /// Queued or downloading (the host's install worker).
    Installing,
    /// Installed during this run: the costume table is fixed while the game runs, so it shows from the next launch.
    Staged,
    /// The install did not finish (offline, Nucleus busy, a hash mismatch): A tries again.
    Failed,
}

/// One drawer row, as the host reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The skin's title (printable ASCII, whole: the drawer fits it, [`label`]).
    pub name: String,
    /// Its retail colour's word ("Blue"); empty for the default colour.
    pub colour: String,
    pub state: RowState,
    /// The ONLINE SAFE mark: the skeleton verdict passed under a rule that may light it (the host clamps it).
    pub safe: bool,
    /// The host's handle for an approved entry (an install request names it); 0 for a skin with no source.
    pub key: u64,
}

/// The host's answer to an install request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Queued,
    /// A netplay session (or the online select) is up: nothing downloads now.
    Online,
    /// Not possible (no such entry, no mods folder): the error sound.
    Refused,
}

/// The host's side: the fighter's rows (ck) and an install request (ck, key). Installed once at startup. (The door
/// plate's skin name and mark are mncharsel's mnCharSel_SkinPlate.)
#[derive(Clone, Copy)]
pub struct Host {
    pub rows: fn(i32) -> Vec<Row>,
    pub install: fn(i32, u64) -> Ask,
}
static HOST: std::sync::OnceLock<Host> = std::sync::OnceLock::new();

pub fn set_host(h: Host) {
    let _ = HOST.set(h);
}

/// The rows for fighter `ck` (none without a host).
pub fn rows(ck: i32) -> Vec<Row> {
    HOST.get().map_or_else(Vec::new, |h| (h.rows)(ck))
}

pub fn request_install(ck: i32, key: u64) -> Ask {
    HOST.get().map_or(Ask::Refused, |h| (h.install)(ck, key))
}

/// What A does on a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnA {
    Equip(u8),
    Install,
    /// Installing or already staged: nothing to do (the error sound).
    Nothing,
}

pub fn on_a(state: RowState) -> OnA {
    match state {
        RowState::Installed { costume } => OnA::Equip(costume),
        RowState::Get | RowState::Failed => OnA::Install,
        RowState::Installing | RowState::Staged => OnA::Nothing,
    }
}

/// The selected row's two info lines (status, mark) and the footer's A hint. `online`: the online select is up (no
/// downloads there).
pub fn row_info(state: RowState, safe: bool, online: bool) -> (&'static str, &'static str, &'static str) {
    // PROVISIONAL strings (owner review): every literal below
    match state {
        RowState::Installed { .. } => ("INSTALLED", if safe { "ONLINE SAFE" } else { "OFFLINE ONLY" }, "A: Equip   R: Close"),
        RowState::Get if online => ("NOT INSTALLED", "INSTALL OFFLINE", "R: Close"),
        RowState::Get => ("NOT INSTALLED", "OFFLINE ONLY", "A: Install   R: Close"),
        RowState::Installing => ("INSTALLING...", "OFFLINE ONLY", "R: Close"),
        RowState::Staged => ("INSTALLED", "NEXT LAUNCH", "R: Close"),
        RowState::Failed if online => ("INSTALL FAILED", "INSTALL OFFLINE", "R: Close"),
        RowState::Failed => ("INSTALL FAILED", "A: RETRY", "A: Install   R: Close"),
    }
}

/// The list's first visible row for selection `sel` of `rows`, `shown` rows at a time, keeping `top` when it can.
pub fn scroll_top(top: usize, sel: usize, rows: usize, shown: usize) -> usize {
    if rows <= shown || shown == 0 {
        return 0;
    }
    let top = if sel < top { sel } else if sel >= top + shown { sel + 1 - shown } else { top };
    top.min(rows - shown)
}

/// The row text: its number and its label.
pub fn row_text(i: usize, label: &str) -> String {
    format!("{:02}  {}", i + 1, label)
}

/// A row's whole name: the title and its colour word.
pub fn full_name(title: &str, colour: &str) -> String {
    let t = title.trim();
    match (t.is_empty(), colour.is_empty()) {
        (_, true) => t.to_string(),
        (true, false) => colour.to_string(),
        (false, false) => format!("{t} {colour}"),
    }
}

/// A row's name in at most `max` characters, as the disc's menus cut theirs: the title cut on a word boundary with
/// three ASCII dots (the menu font has no ellipsis glyph), the colour word kept ("Monochrome... Blue"). A first word
/// longer than the room is cut inside it (the only mid-word cut).
pub fn label(title: &str, colour: &str, max: usize) -> String {
    let full = full_name(title, colour);
    if full.chars().count() <= max {
        return full;
    }
    let tail = if colour.is_empty() { String::new() } else { format!(" {colour}") };
    // no room for any title beside the colour word and the dots: the whole name cut plainly
    if tail.chars().count() + 3 >= max {
        return full.chars().take(max).collect();
    }
    let room = max.saturating_sub(tail.chars().count() + 3);
    let t: Vec<char> = title.trim().chars().collect();
    // the longest run of whole words that fits, without a trailing separator
    let mut cut = 0;
    for (i, c) in t.iter().enumerate() {
        if i > room {
            break;
        }
        if *c == ' ' && i <= room {
            cut = i;
        }
    }
    if t.len() <= room {
        cut = t.len();
    }
    let mut head: String = if cut > 0 { t[..cut].iter().collect() } else { t.iter().take(room).collect() };
    while head.ends_with([' ', '-', '|', ',', ':', '&']) {
        head.pop();
    }
    // only separators fitted: the title cut inside its first characters instead
    if head.is_empty() {
        head = t.iter().take(room).collect::<String>().trim_end().to_string();
    }
    format!("{head}...{tail}")
}

/// The focused row's name as a marquee: first its [`label`] (the colour word always shown, so a resting row never
/// reads like another), then the whole name scrolled through a `max`-character window one character every
/// [`MARQUEE_STEP`] frames, its end held [`MARQUEE_REST`] frames, then the label again; `t` frames since the row took
/// focus. A name that fits is shown whole and still.
pub fn marquee(title: &str, colour: &str, max: usize, t: u32) -> String {
    let full = full_name(title, colour);
    let c: Vec<char> = full.chars().collect();
    if c.len() <= max {
        return full;
    }
    let steps = (c.len() - max) as u32;
    let cycle = MARQUEE_REST + steps * MARQUEE_STEP + MARQUEE_REST;
    let p = t % cycle; // semantics: allow(menu drawing)
    if p < MARQUEE_REST {
        return label(title, colour, max);
    }
    // the window starts one character in (its offset 0 would hide the colour word), ends on the name's end
    let off = (1 + (p - MARQUEE_REST) / MARQUEE_STEP).min(steps) as usize;
    c[off..off + max].iter().collect()
}
pub const MARQUEE_STEP: u32 = 8;
pub const MARQUEE_REST: u32 = 60;
/// The rows' name width (characters, the number aside): the list ends before the preview card.
pub const NAME_MAX: usize = 20;

/// What a frame of input did to an open drawer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    None,
    Moved,
    /// A on row `n` (equip or install: [`on_a`]).
    Equip(usize),
    Closed,
}

/// An open drawer: its door and port, the row count, the selection and the first row shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawer {
    pub door: u8,
    pub port: u8,
    pub rows: u8,
    pub sel: u8,
    pub top: u8,
    /// The stick was past the threshold last frame (a flick moves once).
    stick_held: bool,
}

impl Drawer {
    /// Rows shown at a time.
    pub const SHOWN: usize = 7;

    /// Keep the selection in the window.
    pub fn scroll(&mut self) {
        self.top = scroll_top(self.top as usize, self.sel as usize, self.rows as usize, Self::SHOWN) as u8;
    }

    pub fn new(door: u8, port: u8, rows: u8) -> Self {
        Drawer { door, port, rows, sel: 0, top: 0, stick_held: false }
    }

    /// One frame of the owner's pad: `trigger` new presses, `stick_y` the main stick.
    pub fn step(&mut self, trigger: u32, stick_y: i8) -> Act {
        if trigger & (B | R) != 0 {
            return Act::Closed;
        }
        if trigger & A != 0 && self.rows > 0 {
            return Act::Equip(self.sel as usize);
        }
        let flick = if stick_y > 50 {
            -1
        } else if stick_y < -50 {
            1
        } else {
            0
        };
        let fresh = flick != 0 && !self.stick_held;
        self.stick_held = flick != 0;
        let dir = if trigger & UP != 0 {
            -1
        } else if trigger & DOWN != 0 {
            1
        } else if fresh {
            flick
        } else {
            0
        };
        if dir == 0 || self.rows == 0 {
            return Act::None;
        }
        self.sel = (self.sel as i32 + dir).rem_euclid(self.rows as i32) as u8;
        self.scroll();
        Act::Moved
    }
}

/// A string the SisLib encoder takes as a printf format with no arguments: '%' doubled out, ASCII only ('/' and
/// '&' have no glyph in the menu font and would eat the next byte).
pub fn sis_safe(s: &str) -> std::ffi::CString {
    let t: String = s.chars().map(|c| if c.is_ascii_graphic() || c == ' ' { if matches!(c, '%' | '/' | '&') { '-' } else { c } } else { '?' }).collect();
    std::ffi::CString::new(t).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_r_press_opens() {
        assert_eq!(may_open(R, R, 0, true, false), Open::Open);
        // no R edge (R held from before, or nothing)
        assert_eq!(may_open(0, R, 0, true, false), Open::Ignore);
        assert_eq!(may_open(A, A, 0, true, false), Open::Ignore);
        // the soft reset L + R + Start, completed by R or by Start
        assert_eq!(may_open(R, L | R | START, 0, true, false), Open::Ignore);
        assert_eq!(may_open(START, L | R | START, 0, true, false), Open::Ignore);
        // L + R + A + Start, and the adapter recalibration L + R + Y + X + Start
        assert_eq!(may_open(R, L | R | A | START, 0, true, false), Open::Ignore);
        assert_eq!(may_open(R, L | R | X | Y | START, 0, true, false), Open::Ignore);
        // R with any one other button
        for b in [L, A, B, X, Y, Z, START] {
            assert_eq!(may_open(R, R | b, 0, true, false), Open::Ignore, "{b:#x}");
        }
        // the D-pad and the stick are not combos
        assert_eq!(may_open(R, R | UP, 0, true, false), Open::Open);
    }

    #[test]
    fn entry_delay_no_fighter_and_locked() {
        assert_eq!(may_open(R, R, 0x1E, true, false), Open::Ignore);
        assert_eq!(may_open(R, R, 1, true, false), Open::Ignore);
        assert_eq!(may_open(R, R, 0, false, false), Open::Buzz);
        assert_eq!(may_open(R, R, 0, true, true), Open::Ignore);
        assert_eq!(may_open(R, R, 0, false, true), Open::Ignore);
    }

    #[test]
    fn chat_guard_per_port_and_stale_marks_clear() {
        // port 1's drawer open, marked at t = 1000
        assert!(busy_at(0b10, 1000, 1000, 1));
        assert!(busy_at(0b10, 1000, 1000 + BUSY_STALE_MS, 1));
        assert!(!busy_at(0b10, 1000, 1000, 0), "other ports keep chat");
        assert!(!busy_at(0b10, 1000, 1000, 2));
        // the select stopped refreshing (left it, e.g. a soft reset with the drawer open): chat is back
        assert!(!busy_at(0b10, 1000, 1001 + BUSY_STALE_MS, 1));
        // never marked
        assert!(!busy_at(0b10, 0, 5, 1));
        assert!(!busy_at(0, 1000, 1000, 1));
        assert!(!busy_at(0xFF, 1000, 1000, 9));
        // through the store: marked now, then cleared
        set_busy_ports(0b100);
        assert!(port_busy(2) && !port_busy(0));
        set_busy_ports(0);
        assert!(!port_busy(2));
    }

    #[test]
    fn cstick_toggle_is_l_only_with_the_flag() {
        assert_eq!(cstick_toggle_mask(false), L | R);
        assert_eq!(cstick_toggle_mask(true), L);
        assert_ne!(cstick_toggle_mask(true) & L, 0);
        assert_eq!(cstick_toggle_mask(true) & R, 0);
    }

    #[test]
    fn open_move_equip_close() {
        let mut d = Drawer::new(0, 0, 3);
        assert_eq!(d.step(0, 0), Act::None);
        assert_eq!(d.step(DOWN, 0), Act::Moved);
        assert_eq!(d.sel, 1);
        assert_eq!(d.step(UP, 0), Act::Moved);
        assert_eq!(d.step(UP, 0), Act::Moved);
        assert_eq!(d.sel, 2, "wraps");
        // a stick flick moves once until it returns
        assert_eq!(d.step(0, -100), Act::Moved);
        assert_eq!(d.sel, 0);
        assert_eq!(d.step(0, -100), Act::None);
        assert_eq!(d.step(0, 0), Act::None);
        assert_eq!(d.step(0, -100), Act::Moved);
        assert_eq!(d.step(A, 0), Act::Equip(1));
        assert_eq!(d.step(B, 0), Act::Closed);
        assert_eq!(d.step(R, 0), Act::Closed);
        // close wins over A on the same frame
        assert_eq!(d.step(A | B, 0), Act::Closed);
    }

    #[test]
    fn on_without_the_probe_flag() {
        // no variable at all (a fresh release install): on
        assert!(enabled_from(None));
        assert!(enabled_from(Some("1")));
        assert!(enabled_from(Some("")));
        assert!(!enabled_from(Some("0")));
        assert!(!enabled_from(Some(" 0 ")));
        // the probe flag plays no part
        assert!(std::env::var("MELEE_NUCLEUS_PROBE").is_err() || enabled_from(None));
    }

    #[test]
    fn a_equips_installs_or_waits() {
        assert_eq!(on_a(RowState::Installed { costume: 7 }), OnA::Equip(7));
        assert_eq!(on_a(RowState::Get), OnA::Install);
        assert_eq!(on_a(RowState::Failed), OnA::Install);
        assert_eq!(on_a(RowState::Installing), OnA::Nothing);
        assert_eq!(on_a(RowState::Staged), OnA::Nothing);
    }

    #[test]
    fn info_lines_never_claim_online_safe_for_a_new_install() {
        for st in [RowState::Get, RowState::Installing, RowState::Staged, RowState::Failed] {
            for safe in [false, true] {
                for online in [false, true] {
                    let (_, mark, _) = row_info(st, safe, online);
                    assert_ne!(mark, "ONLINE SAFE", "{st:?}");
                }
            }
        }
        assert_eq!(row_info(RowState::Installed { costume: 6 }, true, false).1, "ONLINE SAFE");
        assert_eq!(row_info(RowState::Installed { costume: 6 }, false, false).1, "OFFLINE ONLY");
        // the online select offers no install
        assert_eq!(row_info(RowState::Get, false, true).2, "R: Close");
        assert_eq!(row_info(RowState::Get, false, false).2, "A: Install   R: Close");
        assert_eq!(row_info(RowState::Installing, false, false).0, "INSTALLING...");
        assert_eq!(row_info(RowState::Staged, false, false), ("INSTALLED", "NEXT LAUNCH", "R: Close"));
        // every string is drawable by the menu font (no '/', '&', '%')
        for st in [RowState::Installed { costume: 6 }, RowState::Get, RowState::Installing, RowState::Staged, RowState::Failed] {
            for online in [false, true] {
                let (a, b, c) = row_info(st, false, online);
                for t in [a, b, c] {
                    assert_eq!(sis_safe(t).to_str().unwrap(), t);
                }
            }
        }
    }

    #[test]
    fn the_list_scrolls() {
        assert_eq!(scroll_top(0, 3, 5, 7), 0, "fits: no scroll");
        assert_eq!(scroll_top(0, 6, 12, 7), 0);
        assert_eq!(scroll_top(0, 7, 12, 7), 1);
        assert_eq!(scroll_top(5, 11, 12, 7), 5);
        assert_eq!(scroll_top(5, 4, 12, 7), 4);
        assert_eq!(scroll_top(9, 11, 12, 7), 5, "clamped to the last page");
        let mut d = Drawer::new(0, 0, 12);
        assert_eq!(d.step(UP, 0), Act::Moved);
        assert_eq!((d.sel, d.top), (11, 5), "wraps to the end and shows it");
        assert_eq!(d.step(DOWN, 0), Act::Moved);
        assert_eq!((d.sel, d.top), (0, 0));
        assert_eq!(row_text(0, "Monochrome... Blue"), "01  Monochrome... Blue");
        assert_eq!(row_text(10, "Fox"), "11  Fox");
    }

    #[test]
    fn no_host_no_rows() {
        // the host is installed only by the game (main.rs): a test process has none
        if HOST.get().is_none() {
            assert!(rows(2).is_empty());
            assert_eq!(request_install(2, 1), Ask::Refused);
        }
    }

    #[test]
    fn long_names_cut_on_a_word_with_dots() {
        let l = |t: &str, c: &str| label(t, c, NAME_MAX);
        assert_eq!(l("Monochrome Animelee", ""), "Monochrome Animelee", "fits: whole");
        assert_eq!(l("Agent Spacies", "Blue"), "Agent Spacies Blue");
        assert_eq!(l("Monochrome Animelee", "Blue"), "Monochrome... Blue");
        assert_eq!(l("Monochrome Animelee", "Green"), "Monochrome... Green");
        assert_eq!(l("Monochrome Animelee", "Purple"), "Monochrome... Purple");
        assert_eq!(label("Monochrome Animelee", "Yellow", 19), "Monochrom... Yellow", "a first word longer than the room");
        assert_eq!(l("Custom Funky Kong Costume with CSPs", ""), "Custom Funky Kong...");
        assert_eq!(l("Blastoise over Bowser", "Red"), "Blastoise... Red");
        assert_eq!(l("DBZ Pack | Goku", "Yellow"), "DBZ Pack... Yellow", "no dangling separator");
        assert_eq!(l("Cloud & Aerith", "Green"), "Cloud & Aerith Green");
        for (t, c) in [("Monochrome Animelee", "Lavender"), ("Custom Funky Kong Costume with CSPs", "Default"), ("A", "Orange"), ("Supercalifragilisticexpialidocious", "")] {
            let s = l(t, c);
            assert!(s.chars().count() <= NAME_MAX, "{s}");
            assert!(s.is_ascii() && !s.contains('\u{2026}'));
        }
        assert_eq!(label("Supercalifragilistic", "", 10), "Superca...");
        // edge inputs keep the width
        assert_eq!(label("Monochrome Animelee", "Yellow", 8), "Monochro");
        assert_eq!(label("& & & Foo Bar Baz Qux", "Blue", 12), "& &... Blue");
        assert_eq!(full_name("", "Blue"), "Blue");
        assert_eq!(label("", "", NAME_MAX), "");
        for max in 0..24 {
            for (t, c) in [("Monochrome Animelee", "Purple"), ("", "Yellow"), ("- - - - - - - - - -", "Red"), ("x", "")] {
                assert!(label(t, c, max).chars().count() <= max.max(full_name(t, c).chars().count().min(max)), "{t} {c} {max}");
            }
        }
    }

    #[test]
    fn the_focused_name_scrolls() {
        let full = full_name("Monochrome Animelee", "Blue");
        assert_eq!(full, "Monochrome Animelee Blue");
        let m = |t: u32| marquee("Monochrome Animelee", "Blue", 20, t);
        assert_eq!(marquee("Short", "Name", NAME_MAX, 999), "Short Name", "fits: still");
        // rests on the label (colour word shown), scrolls from one character in, holds the end, then the label again
        assert_eq!(m(0), "Monochrome... Blue");
        assert_eq!(m(MARQUEE_REST - 1), "Monochrome... Blue");
        assert_eq!(m(MARQUEE_REST), "onochrome Animelee B");
        assert_eq!(m(MARQUEE_REST + MARQUEE_STEP), "nochrome Animelee Bl");
        let end = MARQUEE_REST + 3 * MARQUEE_STEP;
        assert_eq!(m(end), "chrome Animelee Blue");
        assert_eq!(m(MARQUEE_REST + 4 * MARQUEE_STEP + MARQUEE_REST - 1), "chrome Animelee Blue");
        assert_eq!(m(MARQUEE_REST + 4 * MARQUEE_STEP + MARQUEE_REST), "Monochrome... Blue");
        // never the bare title of another row: every frame shows the colour word or part of it, or the dots
        for t in 0..500 {
            let s = m(t);
            assert!(s.chars().count() <= 20);
            assert!(s.contains("...") || s.contains(" B"), "{t}: {s}");
        }
    }

    #[test]
    fn plate_names() {
        assert_eq!(sis_safe("50% A/B & C").to_str().unwrap(), "50- A-B - C");
    }
}
