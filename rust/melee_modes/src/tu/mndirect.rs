//! port: Direct Connection: a match by address, without Slippi. It opens from the Online menu, or without Slippi's files from
//! the 1-P menu's empty place (menu_rows.rs).
#![allow(static_mut_refs, clippy::missing_safety_doc)]

use super::menu_rows::{host, Start};
use super::mnnucleus_search::{type_for, Typing, CONFIRM_KEYS, TYPIST};
use super::name_keyboard::Typist;
use super::mnrows::{self, Head, Line, Screen, Then};
use melee_types::{Vec2, SEL_MAIN_1P};
use std::sync::Arc;

static DIRECT: Screen = Screen {
    name: "direct",
    light: SEL_MAIN_1P as i32,
    shown: 7,
    head: || Head::Words("Direct Connection".into(), String::new()),
    lines,
    press: |_, line| unsafe {
        if pick(line) == 0 {
            return if start(Start::Host) { Then::Stay } else { Then::Refused };
        }
        type_for(&KEYS, &ADDRESS[ROW]);
        Then::Gone
    },
    back: None,
};

/// The row picked last, and why the host refused it: the row's line until the next pick.
static mut ROW: usize = 0;
static mut REFUSED: Option<&str> = None;
/// What was typed for each row, kept for its next try.
static mut ADDRESS: [String; 3] = [const { String::new() }; 3];

unsafe fn pick(line: &Line) -> usize {
    (ROW, REFUSED) = (line.key.parse().unwrap_or(0), None);
    ROW
}

pub(super) static KEYS: Typing = Typing {
    blank: ':',
    max: 64,
    light: DIRECT.light,
    line: |key| match key {
        2 | 7 | 0xc | 0x11 => Some(b"Types a colon."),
        _ => CONFIRM_KEYS.contains(&key).then_some(b"Connect."),
    },
    done: |text| unsafe {
        if let Some(text) = text {
            ADDRESS[ROW] = text.clone();
            start(if ROW == 1 { Start::Join(text) } else { Start::Spectate(text) });
        }
        mnrows::open(&DIRECT, ROW, 0x18); // the keyboard takes a little longer to go than a menu
    },
    who: Typist { field: 21, pitch: 0.185, font: Vec2 { x: 0.015, y: 0.038 }, ..TYPIST },
};

/// The menu's row was picked.
pub(super) unsafe fn open() -> bool {
    REFUSED = None;
    mnrows::open(&DIRECT, 0, 0x14);
    true
}

unsafe fn start(s: Start) -> bool {
    REFUSED = host().and_then(|h| (h.start)(s).err());
    if let Some(why) = REFUSED {
        eprintln!("direct: {why}");
    }
    REFUSED.is_none()
}

fn lines() -> Arc<Vec<Line>> {
    let typed = if host().is_some_and(|h| (h.codes)()) { "Type a code or an address." } else { "Type an address. No server is set." };
    let rows = [("Host a match", "Opens a room others can watch. Restarts the game."), ("Join a match", typed), ("Spectate", typed)];
    let line = |(i, (label, help)): (usize, (&str, &'static str))| {
        let help = unsafe { REFUSED.filter(|_| ROW == i) }.unwrap_or(help);
        Line { key: i.to_string(), label: label.into(), help: help.into(), ..Line::default() }
    };
    Arc::new(rows.into_iter().enumerate().map(line).collect())
}

#[cfg(test)]
mod tests {
    use super::super::menu_rows::tests::{switch, CLOSED};
    use super::super::mnnucleus_search::tests::{chars, real_keys_for};
    use super::*;

    /// Why the host refused stands in the row that was picked, until the next pick.
    #[test]
    fn a_refusal_stays_in_its_row() {
        switch(true);
        CLOSED.set(Some("No."));
        let told = || lines().iter().map(|l| l.help == "No.").collect::<Vec<_>>();
        unsafe {
            pick(&lines()[2]);
            assert!(!start(Start::Spectate("AB23".into())));
            assert_eq!(told(), [false, false, true]);
            pick(&lines()[1]);
            assert_eq!(told(), [false; 3]);
        }
    }

    /// The longest address with a port is read whole before it is confirmed.
    #[test]
    fn the_whole_address_shows() {
        assert!("255.255.255.255:65535".len() <= KEYS.who.field);
    }

    /// Letters, digits and `.-:`, which `code_ok` takes (browser.rs in `melee`). The rest is refused aloud.
    #[test]
    fn only_what_a_code_may_have() {
        for c in ' '..='\u{ff}' {
            let ok = c.is_ascii_alphanumeric() || ".-:".contains(c);
            let now = if ok { format!("A{}", c.to_ascii_uppercase()) } else { "A".into() };
            assert_eq!(real_keys_for(&KEYS, "A", &chars(&c.to_string())), (now, vec![if ok { 1 } else { 3 }], None, 0), "{c:?}");
        }
    }
}
