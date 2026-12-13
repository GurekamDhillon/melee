//! The CSS quick-vault drawer (mod browser Phase 0, codex/mod-browser-probe only): R on any character select opens
//! a list of the door's fighter's skins; up / down moves, A equips (the door's costume becomes that skin's X / Y cycle
//! index), B or R closes. Opt-in: `MELEE_NUCLEUS_PROBE=1`, off by default, so the retail select is untouched.
//!
//! This file is the decision logic (pure, unit tested); mncharsel.rs holds the glue (texts, pads, doors).
//!
//! The guards the owner approved (Dec 12 clash table):
//! * only a plain digital R press opens: no L, A, B, X, Y, Z or Start held with it. The soft reset (L + R + Start,
//!   `PAD_LR_START`, gm_1A36.rs) and the adapter's L + R + Y + X + Start recalibration therefore never open it, and
//!   the soft reset is tested first anyway (mnCharSel_Scene_OnFrame runs it before the drawer).
//! * not during the select's entry delay (its first 0x1E frames, the retail setup value), not while locked in online
//!   (`slippi_css::block_unselect`); a door with no fighter buzzes.
//! * on the 1P-family selects (match type >= REG_CLASSIC) the C-stick SMASH / CAMERA toggle takes L only while the
//!   flag is on (retail: L or R).
//!
//! Skins: the real skins_host rows of the fighter when the host installed a provider ([`set_provider`]), else mock
//! rows (no Nucleus data) that stand in with a retail colour.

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

/// `MELEE_NUCLEUS_PROBE=1`.
pub fn enabled() -> bool {
    *ENABLED.get_or_init(|| std::env::var("MELEE_NUCLEUS_PROBE").is_ok_and(|v| v == "1"))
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
/// D-pad quick chat) asks this before it reads that port. False with the flag off (nothing ever marks a port).
pub fn port_busy(port: usize) -> bool {
    busy_at(BUSY.load(std::sync::atomic::Ordering::Relaxed), BUSY_AT_MS.load(std::sync::atomic::Ordering::Relaxed), now_ms(), port)
}

/// [`port_busy`] on explicit values (unit tests).
pub fn busy_at(mask: u8, marked_ms: u64, now_ms: u64, port: usize) -> bool {
    port < 8 && mask & (1 << port) != 0 && marked_ms != 0 && now_ms.saturating_sub(marked_ms) <= BUSY_STALE_MS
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

/// One drawer row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// The door's costume after A: a real skin's absolute costume index; a mock's stand-in retail colour.
    pub costume: u8,
    /// Online safe (a real row: shareable, its skeleton verdict passed; a mock: as declared).
    pub safe: bool,
    pub mock: bool,
}

/// A real skin row as the host reports it: (absolute costume index, name, shareable).
pub type RealRow = (u8, String, bool);
static PROVIDER: std::sync::OnceLock<fn(i32) -> Vec<RealRow>> = std::sync::OnceLock::new();

/// The host's skins_host lookup (ck -> the fighter's skin rows in cycle order); installed once at startup.
pub fn set_provider(f: fn(i32) -> Vec<RealRow>) {
    let _ = PROVIDER.set(f);
}

/// Mock rows: names, the retail colour each stands in for, online safe.
const MOCKS: [(&str, u8, bool); 3] = [("Cobalt Flight", 2, true), ("Sunset Pilot", 1, true), ("Arctic Signal", 0, false)];

/// The rows for fighter `ck` with `own` retail colours: the real skins, else the mocks (their colours clamped to
/// the fighter's own).
pub fn entries(ck: i32, own: u8) -> Vec<Entry> {
    let real: Vec<RealRow> = PROVIDER.get().map_or_else(Vec::new, |f| f(ck));
    entries_from(real, own)
}

fn entries_from(real: Vec<RealRow>, own: u8) -> Vec<Entry> {
    if !real.is_empty() {
        return real.into_iter().map(|(costume, name, safe)| Entry { name, costume, safe, mock: false }).collect();
    }
    MOCKS
        .iter()
        .map(|&(n, like, safe)| Entry { name: n.to_string(), costume: like.min(own.saturating_sub(1)), safe, mock: true })
        .collect()
}

/// What a frame of input did to an open drawer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    None,
    Moved,
    /// A on row `n`.
    Equip(usize),
    Closed,
}

/// An open drawer: its door and port, the row count and the selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawer {
    pub door: u8,
    pub port: u8,
    pub rows: u8,
    pub sel: u8,
    /// The stick was past the threshold last frame (a flick moves once).
    stick_held: bool,
}

impl Drawer {
    pub fn new(door: u8, port: u8, rows: u8) -> Self {
        Drawer { door, port, rows, sel: 0, stick_held: false }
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
        Act::Moved
    }
}

/// The door plate's name for a fighter wearing `costume`: a real skin row's name, or the mock this door equipped
/// (`mock`: the mock's costume and name), with its online-safe mark. None: the fighter's own name.
pub fn plate_name(real: &[RealRow], costume: u8, mock: Option<&(u8, String, bool)>) -> Option<(String, bool)> {
    if let Some((_, n, s)) = real.iter().find(|r| r.0 == costume) {
        return Some((n.clone(), *s));
    }
    mock.filter(|m| m.0 == costume).map(|m| (m.1.clone(), m.2))
}

/// [`plate_name`] with the host's rows for `ck`.
pub fn plate_name_ck(ck: i32, costume: u8, mock: Option<&(u8, String, bool)>) -> Option<(String, bool)> {
    let real: Vec<RealRow> = PROVIDER.get().map_or_else(Vec::new, |f| f(ck));
    plate_name(&real, costume, mock)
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
    fn mocks_fill_in_and_real_rows_win() {
        let m = entries_from(Vec::new(), 4);
        assert_eq!(m.iter().map(|e| (e.name.as_str(), e.costume, e.safe, e.mock)).collect::<Vec<_>>(), [("Cobalt Flight", 2, true, true), ("Sunset Pilot", 1, true, true), ("Arctic Signal", 0, false, true)]);
        // a fighter with two colours: the mocks stay inside them
        assert!(entries_from(Vec::new(), 2).iter().all(|e| e.costume < 2));
        let r = entries_from(vec![(5, "Real One".into(), true), (6, "Local".into(), false)], 5);
        assert_eq!(r.iter().map(|e| (e.costume, e.mock)).collect::<Vec<_>>(), [(5, false), (6, false)]);
    }

    #[test]
    fn plate_names() {
        let real = vec![(4u8, "Sky".to_string(), true)];
        assert_eq!(plate_name(&real, 4, None), Some(("Sky".into(), true)));
        assert_eq!(plate_name(&real, 1, None), None);
        let mock = (2u8, "Cobalt Flight".to_string(), true);
        assert_eq!(plate_name(&[], 2, Some(&mock)), Some(("Cobalt Flight".into(), true)));
        // the door moved off the mock's colour (X / Y): its own name again
        assert_eq!(plate_name(&[], 3, Some(&mock)), None);
        assert_eq!(sis_safe("50% A/B & C").to_str().unwrap(), "50- A-B - C");
    }
}
