//! Chat's controller keyboards, a pure model: one [`Keyboard`] per controller that opened chat. [`Keyboard::step`]
//! takes the controller as the game would have read it this frame and edits the line being typed; the chat mod draws
//! the state. The controller itself reaches the game neutral while its keyboard is open (the host's rule), so typing
//! never moves a fighter and netplay stays in sync.
//!
//! The controls follow Melee Unlocked's chat (Hero's `chat_pad.h`, GPL-2.0-or-later, 1.0.64), so a player who knows
//! one knows the other. Both layouts: R space, L delete, Z numbers and symbols, START send (on an empty line: close),
//! a C-stick flick takes a word of the word bar (left, up, right, down), D-pad Up everyone / team, D-pad Down the emoji
//! and fighter icons, D-pad Left the mute list; Z + D-pad Up (the chord that opened it) closes it.
//!
//! * Wheel: the stick picks one of eight petals (up first, then clockwise); a petal's four characters sit where Y, X,
//!   A and B are (top, right, bottom, left). Stick in the middle: A space, B delete, X capital, Y the grid.
//! * Grid: the stick moves the cursor (it wraps; a held direction repeats), A types, B deletes, X capital, Y the wheel.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use crate::chat_wire::{self as wire, ICON_CODES};

/// GameCube button bits as the game reads them (`PADStatus.button`).
pub const LEFT: u16 = 0x0001;
pub const RIGHT: u16 = 0x0002;
pub const DOWN: u16 = 0x0004;
pub const UP: u16 = 0x0008;
pub const Z: u16 = 0x0010;
pub const R: u16 = 0x0020;
pub const L: u16 = 0x0040;
pub const A: u16 = 0x0100;
pub const B: u16 = 0x0200;
pub const X: u16 = 0x0400;
pub const Y: u16 = 0x0800;
pub const START: u16 = 0x1000;

/// One frame of a controller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct In {
    pub buttons: u16,
    pub sx: i8,
    pub sy: i8,
    pub cx: i8,
    pub cy: i8,
}

/// The wheel's petals, up first then clockwise; each petal's characters in Y, X, A, B order (top, right, bottom, left).
pub const PETALS: [&str; 8] = ["abcd", "efgh", "ijkl", "mnop", "qrst", "uvwx", "yz.,", "?!'@"];
pub const PETALS_SYM: [&str; 8] = ["1234", "5678", "90-+", "!?#&", "()/:", "*=_~", "<>\"%", "$;^@"];
pub const GRID_COLS: usize = 10;
pub const GRID_ROWS: usize = 3;
pub const GRID: [&str; GRID_ROWS] = ["abcdefghij", "klmnopqrst", "uvwxyz.,?!"];
pub const GRID_SYM: [&str; GRID_ROWS] = ["1234567890", "-+=/:;'\"()", "@#&*%$_~<>"];

/// The emoji page (whole sequences).
pub const EMOJI: [&str; 32] = [
    "\u{1F44B}", "\u{1F44D}", "\u{1F44E}", "\u{1F44F}", "\u{1F64F}", "\u{1F91D}", "\u{1F4AA}", "\u{1F440}",
    "\u{1F602}", "\u{1F605}", "\u{1F609}", "\u{1F60E}", "\u{1F60D}", "\u{1F914}", "\u{1F610}", "\u{1F643}",
    "\u{1F62D}", "\u{1F622}", "\u{1F621}", "\u{1F631}", "\u{1F634}", "\u{1F973}", "\u{1F480}", "\u{1F600}",
    "\u{1F525}", "\u{2764}\u{FE0F}", "\u{1F3AE}", "\u{1F389}", "\u{1F3C6}", "\u{2B50}", "\u{1F4AF}", "\u{26A1}",
];
pub const PICKER_COLS: usize = 8;

/// The word bar with nothing typed.
pub const QUICK_WORDS: [&str; 4] = ["gg", "gl hf", "one more?", "nice"];
/// The words the bar completes from (Melee words first: tech, stages, fighters).
pub const VOCABULARY: &[&str] = &[
    "gg", "ggs", "gl", "hf", "wp", "ty", "np", "nt", "lol", "nice", "ready", "rematch", "again", "one", "more", "good",
    "game", "games", "great", "played", "thanks", "you", "yes", "yeah", "no", "ok", "sure", "sorry", "my", "bad", "lag",
    "laggy", "ping", "delay", "fun", "close", "clutch", "combo", "combos", "edgeguard", "ledge", "recovery", "tech",
    "chase", "shine", "wavedash", "dash", "dance", "shield", "grab", "throw", "smash", "spike", "stock", "stocks", "set",
    "sets", "best", "bo3", "bo5", "doubles", "singles", "teams", "stage", "battlefield", "final", "destination",
    "dreamland", "yoshis", "story", "fountain", "pokemon", "stadium", "main", "secondary", "switch", "counterpick",
    "pick", "strike", "what", "why", "how", "that", "this", "the", "wow", "sick", "clean", "hello", "hi", "hey", "bye",
    "later", "wait", "minute", "brb", "quick", "last", "play", "practice", "warm", "up", "lets", "go", "and", "for",
    "with", "fox", "falco", "marth", "sheik", "puff", "peach", "falcon", "ics", "samus", "pikachu", "luigi", "yoshi",
    "doc", "ganon", "link", "mario",
];

/// The letters after the last space: the word being typed.
pub fn partial_word(text: &str) -> &str {
    text.rsplit(' ').next().unwrap_or(text)
}

/// The word bar's four words for `text`: completions of the word being typed, filled up with the quick words.
pub fn word_bar(text: &str) -> Vec<&'static str> {
    let part = partial_word(text).to_ascii_lowercase();
    if part.is_empty() {
        return QUICK_WORDS.to_vec();
    }
    let mut out: Vec<&'static str> = VOCABULARY.iter().copied().filter(|w| w.len() > part.len() && w.starts_with(&part)).take(4).collect();
    for q in QUICK_WORDS {
        if out.len() == 4 {
            break;
        }
        if !out.contains(&q) {
            out.push(q);
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Wheel,
    Grid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Keys,
    Picker,
    Mute,
}

/// What a step asks of the chat beyond the line itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// START with text: send the line
    pub send: bool,
    /// the chord again, START or B on an empty line
    pub close: bool,
    pub team_toggled: bool,
    pub layout_changed: bool,
    /// the mute list's row A was pressed on
    pub mute_pick: Option<usize>,
}

/// A held direction repeats: once on the push, then after 18 frames every 5.
fn repeat(hold: &mut u32, on: bool) -> bool {
    if !on {
        *hold = 0;
        return false;
    }
    *hold += 1;
    *hold == 1 || (*hold > 18 && (*hold - 18) % 5 == 0)
}

/// One controller's keyboard.
#[derive(Clone, Debug, Default)]
pub struct Keyboard {
    pub layout: Layout,
    pub page: Page,
    prev: In,
    pub symbols: bool,
    pub caps: bool,
    pub fighters: bool,
    pub petal: Option<usize>,
    pub row: usize,
    pub col: usize,
    pub pick: usize,
    pub mute_row: usize,
    hold_x: u32,
    hold_y: u32,
}

impl Keyboard {
    pub fn new(layout: Layout) -> Keyboard {
        Keyboard { layout, ..Default::default() }
    }

    /// The first frame: the buttons of the chord that opened it are not presses.
    pub fn begin(&mut self, now: In) {
        self.prev = now;
        self.page = Page::Keys;
        self.hold_x = 0;
        self.hold_y = 0;
    }

    /// The petal the stick points at (0 up, clockwise), None near the middle.
    pub fn petal_of(sx: i8, sy: i8) -> Option<usize> {
        let (x, y) = (sx as f32, sy as f32);
        if x * x + y * y < 45.0 * 45.0 {
            return None;
        }
        let mut a = x.atan2(y).to_degrees(); // 0 up, clockwise (stick y is up-positive)
        if a < 0.0 {
            a += 360.0;
        }
        Some(((a + 22.5) / 45.0).floor() as usize % 8)
    }

    /// The C-stick's direction past the dead zone: 0 left, 1 up, 2 right, 3 down.
    fn c_dir(p: In) -> Option<usize> {
        let (cx, cy) = (p.cx as i32, p.cy as i32);
        if cx.abs() < 50 && cy.abs() < 50 {
            None
        } else if cx.abs() >= cy.abs() {
            Some(if cx < 0 { 0 } else { 2 })
        } else {
            Some(if cy > 0 { 1 } else { 3 })
        }
    }

    fn put(&mut self, text: &mut String, c: char) {
        if wire::char_count(text) >= wire::MAX_CHARS {
            return;
        }
        if self.caps && c.is_ascii_lowercase() {
            text.push(c.to_ascii_uppercase());
            self.caps = false;
        } else {
            text.push(c);
        }
    }

    fn take_word(text: &mut String, word: &str) {
        let keep = text.len() - partial_word(text).len();
        let next = format!("{}{word} ", &text[..keep]);
        if wire::char_count(&next) <= wire::MAX_CHARS {
            *text = next;
        }
    }

    /// The text to add for the picker's current cell.
    pub fn picker_text(&self) -> String {
        if self.fighters {
            format!(":{}:", ICON_CODES[self.pick.min(ICON_CODES.len() - 1)].0)
        } else {
            EMOJI[self.pick.min(EMOJI.len() - 1)].to_string()
        }
    }

    /// One frame: `now` is the controller as read this frame; presses are edges from the frame before. `mute_rows`:
    /// the rows the mute list has.
    pub fn step(&mut self, now: In, text: &mut String, team: &mut bool, mute_rows: usize) -> Outcome {
        let mut o = Outcome::default();
        let pressed = now.buttons & !self.prev.buttons;
        let flick = Self::c_dir(now).filter(|_| Self::c_dir(self.prev).is_none());
        self.petal = if self.layout == Layout::Wheel && self.page == Page::Keys { Self::petal_of(now.sx, now.sy) } else { None };
        let up = now.sy > 50;
        let down = now.sy < -50;
        let left = now.sx < -50;
        let right = now.sx > 50;
        // the opening chord closes it from any page
        if now.buttons & Z != 0 && pressed & UP != 0 {
            o.close = true;
        } else if self.page == Page::Picker {
            let count = if self.fighters { ICON_CODES.len() } else { EMOJI.len() };
            if repeat(&mut self.hold_x, left || right) {
                self.pick = (self.pick + if left { count - 1 } else { 1 }) % count;
            }
            if repeat(&mut self.hold_y, up || down) {
                self.pick = if up { self.pick.saturating_sub(PICKER_COLS) } else { (self.pick + PICKER_COLS).min(count - 1) };
            }
            if pressed & (L | R) != 0 {
                self.fighters = !self.fighters;
                self.pick = 0;
            }
            if pressed & A != 0 {
                let add = self.picker_text();
                if wire::char_count(text) + wire::char_count(&add) <= wire::MAX_CHARS {
                    text.push_str(&add);
                }
            }
            if pressed & (B | DOWN | START) != 0 {
                self.page = Page::Keys;
            }
        } else if self.page == Page::Mute {
            if mute_rows > 0 && repeat(&mut self.hold_y, up || down) {
                self.mute_row = if up { self.mute_row.saturating_sub(1) } else { (self.mute_row + 1).min(mute_rows - 1) };
            }
            if pressed & A != 0 && mute_rows > 0 {
                o.mute_pick = Some(self.mute_row);
            }
            if pressed & (B | LEFT) != 0 {
                self.page = Page::Keys;
            }
        } else {
            self.keys(now, pressed, flick, text, team, &mut o);
        }
        self.prev = now;
        o
    }

    fn keys(&mut self, now: In, pressed: u16, flick: Option<usize>, text: &mut String, team: &mut bool, o: &mut Outcome) {
        if pressed & UP != 0 {
            *team = !*team;
            o.team_toggled = true;
        }
        if pressed & DOWN != 0 {
            self.page = Page::Picker;
            self.pick = 0;
        }
        if pressed & LEFT != 0 {
            self.page = Page::Mute;
            self.mute_row = 0;
        }
        if pressed & Z != 0 {
            self.symbols = !self.symbols;
        }
        if pressed & R != 0 {
            self.put(text, ' ');
        }
        if pressed & L != 0 {
            wire::pop_char(text);
        }
        if let Some(d) = flick {
            if let Some(w) = word_bar(text).get(d) {
                Self::take_word(text, w);
            }
        }
        if pressed & START != 0 {
            if wire::sanitize(text).is_empty() {
                o.close = true;
            } else {
                o.send = true;
            }
        }
        let back = |text: &mut String, o: &mut Outcome| {
            if text.is_empty() {
                o.close = true;
            } else {
                wire::pop_char(text);
            }
        };
        match self.layout {
            Layout::Wheel => match self.petal {
                Some(p) => {
                    let chars: Vec<char> = (if self.symbols { PETALS_SYM } else { PETALS })[p].chars().collect();
                    for (bit, c) in [(Y, chars[0]), (X, chars[1]), (A, chars[2]), (B, chars[3])] {
                        if pressed & bit != 0 {
                            self.put(text, c);
                        }
                    }
                }
                None => {
                    if pressed & A != 0 {
                        self.put(text, ' ');
                    }
                    if pressed & B != 0 {
                        back(text, o);
                    }
                    if pressed & X != 0 {
                        self.caps = !self.caps;
                    }
                    if pressed & Y != 0 {
                        self.layout = Layout::Grid;
                        o.layout_changed = true;
                    }
                }
            },
            Layout::Grid => {
                let (up, down, left, right) = (now.sy > 50, now.sy < -50, now.sx < -50, now.sx > 50);
                if repeat(&mut self.hold_y, up || down) {
                    self.row = (self.row + if up { GRID_ROWS - 1 } else { 1 }) % GRID_ROWS;
                }
                if repeat(&mut self.hold_x, left || right) {
                    self.col = (self.col + if left { GRID_COLS - 1 } else { 1 }) % GRID_COLS;
                }
                if pressed & A != 0 {
                    let row = (if self.symbols { GRID_SYM } else { GRID })[self.row];
                    if let Some(c) = row.chars().nth(self.col) {
                        self.put(text, c);
                    }
                }
                if pressed & B != 0 {
                    back(text, o);
                }
                if pressed & X != 0 {
                    self.caps = !self.caps;
                }
                if pressed & Y != 0 {
                    self.layout = Layout::Wheel;
                    o.layout_changed = true;
                }
            }
        }
    }
}

/// The opening chord: Z held and D-pad Up pressed this frame.
pub fn chord(now: In, before: In) -> bool {
    now.buttons & Z != 0 && now.buttons & UP != 0 && before.buttons & UP == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(k: &mut Keyboard, text: &mut String, team: &mut bool, i: In) -> Outcome {
        let o = k.step(i, text, team, 3);
        k.step(In::default(), text, team, 3);
        o
    }

    #[test]
    fn petals() {
        assert_eq!(Keyboard::petal_of(0, 0), None);
        assert_eq!(Keyboard::petal_of(0, 80), Some(0));
        assert_eq!(Keyboard::petal_of(80, 80), Some(1));
        assert_eq!(Keyboard::petal_of(80, 0), Some(2));
        assert_eq!(Keyboard::petal_of(0, -80), Some(4));
        assert_eq!(Keyboard::petal_of(-80, 0), Some(6));
        assert_eq!(Keyboard::petal_of(-80, 80), Some(7));
    }

    #[test]
    fn wheel_types_and_sends() {
        let mut k = Keyboard::new(Layout::Wheel);
        k.begin(In { buttons: Z | UP, ..Default::default() });
        let (mut t, mut team) = (String::new(), false);
        // stick up: petal "abcd"; Y=a, X=b, A=c, B=d
        let up = In { sy: 80, ..Default::default() };
        press(&mut k, &mut t, &mut team, In { buttons: X, ..up });
        press(&mut k, &mut t, &mut team, In { buttons: A, ..up });
        // stick right: "ijkl"; Y = i
        press(&mut k, &mut t, &mut team, In { buttons: Y, sx: 80, ..Default::default() });
        assert_eq!(t, "bci");
        // centre: X caps, then petal 0 Y = 'A'
        press(&mut k, &mut t, &mut team, In { buttons: X, ..Default::default() });
        press(&mut k, &mut t, &mut team, In { buttons: Y, ..up });
        assert_eq!(t, "bciA");
        press(&mut k, &mut t, &mut team, In { buttons: B, ..Default::default() }); // delete
        press(&mut k, &mut t, &mut team, In { buttons: R, ..Default::default() }); // space
        press(&mut k, &mut t, &mut team, In { buttons: Z, ..Default::default() }); // symbols
        press(&mut k, &mut t, &mut team, In { buttons: Y, ..up }); // '1'
        assert_eq!(t, "bci 1");
        assert!(press(&mut k, &mut t, &mut team, In { buttons: START, ..Default::default() }).send);
    }

    #[test]
    fn close_rules() {
        let mut k = Keyboard::new(Layout::Wheel);
        k.begin(In::default());
        let (mut t, mut team) = (String::new(), false);
        assert!(press(&mut k, &mut t, &mut team, In { buttons: B, ..Default::default() }).close);
        assert!(press(&mut k, &mut t, &mut team, In { buttons: START, ..Default::default() }).close);
        // the chord closes from the picker too
        press(&mut k, &mut t, &mut team, In { buttons: DOWN, ..Default::default() });
        assert_eq!(k.page, Page::Picker);
        assert!(k.step(In { buttons: Z | UP, ..Default::default() }, &mut t, &mut team, 0).close);
    }

    #[test]
    fn grid_moves_and_wraps() {
        let mut k = Keyboard::new(Layout::Grid);
        k.begin(In::default());
        let (mut t, mut team) = (String::new(), false);
        press(&mut k, &mut t, &mut team, In { sx: -80, ..Default::default() }); // wrap to column 9
        press(&mut k, &mut t, &mut team, In { sy: 80, ..Default::default() }); // wrap to row 2
        press(&mut k, &mut t, &mut team, In { buttons: A, ..Default::default() });
        assert_eq!(t, "!");
        // a held direction repeats after 18 frames, then every 5
        let mut moved = 0;
        let start = k.col;
        for _ in 0..30 {
            k.step(In { sx: 80, ..Default::default() }, &mut t, &mut team, 0);
        }
        moved += (k.col + GRID_COLS - start) % GRID_COLS;
        assert_eq!(moved, 1 + 2); // frame 1, frame 23, frame 28
        let o = press(&mut k, &mut t, &mut team, In { buttons: Y, ..Default::default() });
        assert!(o.layout_changed && k.layout == Layout::Wheel);
    }

    #[test]
    fn word_bar_and_flicks() {
        assert_eq!(word_bar(""), QUICK_WORDS.to_vec());
        assert_eq!(word_bar("well pl")[..2], ["played", "play"]);
        assert_eq!(word_bar("zzz"), QUICK_WORDS.to_vec());
        let mut k = Keyboard::new(Layout::Wheel);
        k.begin(In::default());
        let (mut t, mut team) = ("good ga".to_string(), false);
        press(&mut k, &mut t, &mut team, In { cx: -80, ..Default::default() }); // left: the first word
        assert_eq!(t, "good game ");
    }

    #[test]
    fn team_picker_mute() {
        let mut k = Keyboard::new(Layout::Wheel);
        k.begin(In::default());
        let (mut t, mut team) = (String::new(), false);
        assert!(press(&mut k, &mut t, &mut team, In { buttons: UP, ..Default::default() }).team_toggled && team);
        press(&mut k, &mut t, &mut team, In { buttons: DOWN, ..Default::default() });
        press(&mut k, &mut t, &mut team, In { buttons: R, ..Default::default() }); // fighters
        press(&mut k, &mut t, &mut team, In { sx: 80, ..Default::default() });
        press(&mut k, &mut t, &mut team, In { sx: 80, ..Default::default() });
        press(&mut k, &mut t, &mut team, In { buttons: A, ..Default::default() });
        assert_eq!(t, ":fox:");
        press(&mut k, &mut t, &mut team, In { buttons: B, ..Default::default() });
        assert_eq!(k.page, Page::Keys);
        press(&mut k, &mut t, &mut team, In { buttons: LEFT, ..Default::default() });
        press(&mut k, &mut t, &mut team, In { sy: -80, ..Default::default() });
        assert_eq!(press(&mut k, &mut t, &mut team, In { buttons: A, ..Default::default() }).mute_pick, Some(1));
    }

    #[test]
    fn limit_and_chord() {
        let mut k = Keyboard::new(Layout::Grid);
        k.begin(In::default());
        let (mut t, mut team) = ("x".repeat(120), false);
        press(&mut k, &mut t, &mut team, In { buttons: A, ..Default::default() });
        assert_eq!(t.len(), 120);
        assert!(chord(In { buttons: Z | UP, ..Default::default() }, In { buttons: Z, ..Default::default() }));
        assert!(!chord(In { buttons: Z | UP, ..Default::default() }, In { buttons: Z | UP, ..Default::default() }));
    }
}
