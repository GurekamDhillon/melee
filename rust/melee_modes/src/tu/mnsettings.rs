//! port: Game Settings, our page of the game's options. The settings and what a change does are the host's
//! (`settings_page_host` in the game crate).
use super::mnrows::Line;
use std::sync::{Arc, OnceLock};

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
    /// The rows of the page on screen.
    pub lines: fn() -> Arc<Vec<Line>>,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub fn set_host(h: Host) {
    let _ = HOST.set(h);
}
