//! port: the Replays page of the Data menu: the matches the game has saved, newest first, in a table (mnrows.rs). A worker of
//! the host reads them (`replays.rs` in `melee`).
//!
//! Another page shows the same list through [`open_as`], with a `Screen { press, back, ..LIST }` of its own: `press` gets the
//! file as the line's key, `back` opens that page again. It leaves first and frees its think object after, as mnnucleus.rs
//! does for Sort and filter; the `press` of a page of rows cannot do that (`mnrows::open`).

use super::menu_rows::{host, Start};
use super::mnrows::{self, Head, Line, Screen, Then};
use super::nucleus_page::LINES;
use melee_types::SEL_MAIN_DATA;
use std::sync::Arc;

pub(super) const LIST: Screen = Screen {
    name: "replays",
    light: SEL_MAIN_DATA as i32,
    shown: LINES,
    head: || Head::Words("Replays".into(), String::new()),
    lines,
    press: |_, line| match host().map(|h| (h.start)(Start::Replay(line.key.clone().into()))) {
        Some(Ok(())) => Then::Stay,
        _ => Then::Refused,
    },
    back: None,
};

/// The Data menu's row was picked.
pub(super) unsafe fn open() -> bool {
    open_as(&LIST, "A: watch. Start: back to the menu.");
    true
}

/// `a`: what A does there, for the bar. The plates need as long to go as before the Nucleus page, and the folder is read by then.
pub(super) unsafe fn open_as(s: &'static Screen, a: &'static str) {
    if let Some(h) = host() {
        (h.read_replays)(a);
    }
    mnrows::open(s, 0, 0x14);
}

fn lines() -> Arc<Vec<Line>> {
    let only = |help: &str| Arc::new(vec![Line { off: true, help: help.into(), ..Line::default() }]);
    match host().and_then(|h| (h.replays)()) {
        None => only("Reading your replays."),
        Some(rows) if rows.is_empty() => only("No replays yet."),
        Some(rows) => rows,
    }
}
