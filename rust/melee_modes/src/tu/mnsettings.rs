//! port: Game Settings: seven pages of rows (mnrows.rs), and L and R go round them. The settings and what a change does
//! are the host's (`settings_page_host` in the game crate).
#![allow(static_mut_refs, clippy::missing_safety_doc)]

use super::gm_1A36::{gm_GetButtonsTriggered, PAD_BUTTON_A};
use super::menu_rows::nucleus_enabled;
use super::mnmain::{mn_803EB6B0, mn_804A04F0, mn_804D6BC8};
use super::mnrows::{self, Head, Key, Line, Screen, Then};
use super::slippi_online::{GATE, GATE_OFF};
use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering::Relaxed};
use melee_types::MENU_KIND_8;
use std::string::String;
use std::sync::{Arc, OnceLock};
use std::vec::Vec;

/// What the page asks. Rows go by key: the list may have changed since it was drawn.
#[derive(Clone)]
pub enum Ask {
    /// The page on screen, or none.
    Show(Option<usize>),
    /// Left or right on a row.
    Step(String, i32),
    /// A on a row, and the port that pressed.
    Press(String, u8),
}

/// The data side. Neither may block the game thread.
pub struct Host {
    pub ask: fn(Ask),
    /// The rows of the page on screen: none until its `Show` is answered.
    pub lines: fn() -> Arc<Vec<Line>>,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub fn set_host(h: Host) {
    let _ = HOST.set(h);
}

fn ask(a: Ask) {
    if let Some(h) = HOST.get() {
        (h.ask)(a);
    }
}

/// The strip, in the order of the host's pages.
static NAMES: [&str; 7] = ["VIDEO", "AUDIO", "OVERLAYS", "GAMEPLAY", "CONTROLS", "CHAT", "LADDER"];
/// The page on screen, or the one used last: kept until the game closes.
static PAGE: AtomicUsize = AtomicUsize::new(0);

static SCREEN: Screen = Screen {
    name: "settings page",
    light: 3, // Options
    shown: 7,
    head: || Head::Strip(&NAMES, PAGE.load(Relaxed)),
    lines: || HOST.get().map_or_else(Arc::default, |h| (h.lines)()),
    press,
    back: None,
};

/// `d` pages on, round the ends.
fn turn(d: i32) {
    let page = (PAGE.load(Relaxed) as i32 + d).rem_euclid(NAMES.len() as i32) as usize;
    PAGE.store(page, Relaxed);
    ask(Ask::Show(Some(page)));
}

/// The row under Options, and F1.
pub unsafe fn open() -> bool {
    turn(0);
    mnrows::open(&SCREEN, 0, 0);
    true
}

pub fn up() -> bool {
    mnrows::up(&SCREEN)
}

unsafe fn press(key: Key, line: &Line) -> Then {
    // A is a step to the right too where a row has arrows; only A says who pressed
    let by = (0..4).find(|&p| gm_GetButtonsTriggered(p) & PAD_BUTTON_A != 0);
    match (key, by) {
        (Key::Page(d), _) => turn(d),
        (Key::Side(d), None) => ask(Ask::Step(line.key.clone(), d)),
        _ if !line.step && !line.value.is_empty() => return Then::Refused, // it only shows something
        _ => ask(Ask::Press(line.key.clone(), by.unwrap_or(0))),
    }
    Then::Stay
}

/// The frames F1 still waits for a menu that takes input.
static REQUEST: AtomicU8 = AtomicU8::new(0);

/// A menu made of plates is on screen, or this page; not the ladder's sign-in over the Online menu. `cur_menu` outlives
/// the menus: ask for their scene first.
pub fn takes_f1() -> bool {
    let menu = unsafe { mn_804A04F0.cur_menu };
    let plates = || unsafe { mn_803EB6B0[menu as usize].think.is_some() };
    let signs_in = || menu as i32 == MENU_KIND_8 as i32 && GATE.with(|g| g.phase != GATE_OFF);
    nucleus_enabled() && (up() || plates() && !signs_in())
}

/// F1, or the pad combo: open from there, or go back.
pub fn request() {
    REQUEST.store(30, Relaxed);
}

/// Once a frame, in every scene.
pub fn tick() {
    REQUEST.store(REQUEST.load(Relaxed).saturating_sub(1), Relaxed);
}

/// To the menu, or the page, that reads its buttons now: F1 was for it.
pub fn asked() -> bool {
    let listens = unsafe { mn_804D6BC8.cooldown == 0 };
    listens && REQUEST.swap(0, Relaxed) != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static SHOWN: Mutex<Vec<Option<usize>>> = Mutex::new(Vec::new());

    #[test]
    fn the_pages_go_round() {
        set_host(Host {
            ask: |a| {
                if let Ask::Show(page) = a {
                    SHOWN.lock().unwrap().push(page);
                }
            },
            lines: Arc::default,
        });
        turn(0);
        for d in [-1, 1, 1] {
            unsafe { press(Key::Page(d), &Line::default()) };
        }
        turn(0); // left, and opened again
        assert_eq!(*SHOWN.lock().unwrap(), [0, 6, 0, 1, 1].map(Some));
    }
}
