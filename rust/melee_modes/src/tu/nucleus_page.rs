//! port: the in-game Nucleus mod list page: its logic (pure, unit tested). Drawing is in the menu glue, the data comes
//! from the host ([`Host`]). Nothing here touches the game, the network or the disk.

use super::looks::{Change, Of, Wearer};
use super::menu_parts::Cursor;
use super::mnfigure::Figure;
use super::wardrobe::Slot;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// Rows on screen.
pub const LINES: usize = 9;
/// A skin's own portrait (136 x 188) fits whole.
pub const PIC_W: usize = 256;
pub const PIC_H: usize = 192;
/// The fighter filter's labels, in the order of melee `nucleus/catalog.rs` FIGHTERS (this crate cannot depend on it).
pub const FIGHTERS: [&str; 27] = [
    "Mario", "Fox", "Captain Falcon", "Donkey Kong", "Kirby", "Bowser", "Link", "Sheik", "Ness", "Peach", "Ice Climbers", "Nana", "Pikachu", "Samus", "Yoshi", "Jigglypuff", "Mewtwo",
    "Luigi", "Marth", "Zelda", "Young Link", "Dr. Mario", "Falco", "Pichu", "Mr. Game & Watch", "Ganondorf", "Roy",
];

/// The Show filter's label.
pub const CAN_INSTALL: &str = "Can be installed";

/// The page's categories (L / R, wraps).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Tab {
    #[default]
    All,
    Fighters,
    Stages,
    Effects,
    Menus,
    Music,
    /// What is in the mods folder.
    Installed,
}

pub const TABS: [(Tab, &str); 7] =
    [(Tab::All, "All"), (Tab::Fighters, "Fighters"), (Tab::Stages, "Stages"), (Tab::Effects, "Effects"), (Tab::Menus, "Menus"), (Tab::Music, "Music"), (Tab::Installed, "Installed")];

/// In the engine's SORT_* order.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Sort {
    #[default]
    Updated,
    Newest,
    Downloads,
    Likes,
    Title,
}

/// What the page asks the host for.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct PageQuery {
    pub tab: Tab,
    pub sort: Sort,
    /// Index into [`FIGHTERS`].
    pub fighter: Option<u8>,
    pub can_install: bool,
    pub text: String,
}

impl PageQuery {
    /// The installed mods: only the search narrows them, and they have one order.
    pub fn local(&self) -> bool {
        self.tab == Tab::Installed
    }

    /// Whether the fighter filter means something on this category.
    pub fn takes_fighter(&self) -> bool {
        !matches!(self.tab, Tab::Stages | Tab::Menus | Tab::Music | Tab::Installed)
    }

    pub fn used_can_install(&self) -> bool {
        self.can_install && !self.local()
    }

    /// The fighter filter, where it means something.
    pub fn used_fighter(&self) -> Option<u8> {
        self.fighter.filter(|_| self.takes_fighter())
    }

    /// What [`PageQuery::narrowed`] is about, a line each: the search as the keyboard shows it, the fighter, and
    /// whether only mods that can be installed are listed.
    pub fn filters(&self, max: usize) -> Vec<String> {
        let mut parts = Vec::new();
        if !self.text.is_empty() {
            parts.push(format!("Search: {}", self.text.to_ascii_uppercase()));
        }
        parts.extend(self.used_fighter().and_then(|f| FIGHTERS.get(f as usize)).map(|f| f.to_string()));
        if self.used_can_install() {
            parts.push(CAN_INSTALL.into());
        }
        parts.iter().map(|p| fit(p, max)).collect()
    }

    /// Whether a filter can be hiding mods.
    pub fn narrowed(&self) -> bool {
        !self.text.is_empty() || self.used_fighter().is_some() || self.used_can_install()
    }

    /// Back to no filters and the default order, on the same category.
    pub fn clear(&mut self) {
        *self = PageQuery { tab: self.tab, ..PageQuery::default() };
    }
}

/// One mod, as the host reports it.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Row {
    pub id: i64,
    pub title: String,
    pub author: String,
    pub kind: String,
    pub downloads: u32,
    /// The picture's key; 0 = none.
    pub pic: u32,
    /// Why it can't be installed; "" when it can.
    pub why: &'static str,
    /// The fighters whose costumes it installs: bit n is [`FIGHTERS`]`[n]`; and those files.
    pub fighters: u32,
    pub files: Box<[i64]>,
    /// The stages it has looks for: a bit for each external stage id.
    pub stages: u64,
    /// The fighters whose parts, and whose effects file, it changes: as `fighters`.
    pub parts: u32,
    pub banks: u32,
}

/// Where a mod stands between the site and the running game.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Waiting,
    /// Percent.
    Running(u8),
    Failed,
    /// On and in use; `Offline`: a skin the other player isn't shown.
    On,
    Offline,
    /// On and off from the next launch.
    OnNext,
    Off,
    OffNext,
    Removing,
    /// On, but the game would not load it.
    Refused,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Status {
    pub state: State,
    /// The host's own sentence for it, or "".
    pub note: String,
    /// It adds a mode.
    pub mode: bool,
}

impl Status {
    /// A opens the choice ([`Page::choice`]).
    fn asks(&self) -> bool {
        self.mode && matches!(self.state, State::On | State::OnNext | State::Off | State::OffNext)
    }

    /// At the right end of the row.
    pub fn tag(&self) -> String {
        match self.state {
            State::Waiting => "Waiting",
            // not every download says how long it is
            State::Running(0) => "Loading",
            State::Running(p) => return p.to_string(),
            State::Failed => "Failed",
            State::On | State::Offline => "Installed",
            State::OnNext => "Next launch",
            State::Off => "Off",
            State::OffNext => "Turning off",
            State::Removing => "Removing",
            State::Refused => "Not loaded",
        }
        .into()
    }

    /// What it means and what A and X do.
    pub fn sentence(&self) -> String {
        let (is, keys) = match self.state {
            State::Waiting => ("Waiting to install.", "A: cancel."),
            State::Running(0) => return format!("{}. A: stop.", self.tag()),
            State::Running(p) => return format!("Installing, {p} percent. A: stop."),
            State::Failed => ("It could not be installed.", "Press A to try again."),
            State::On => ("Installed.", "A: turn off. X: remove."),
            State::Offline => ("Offline only.", "A: turn off. X: remove."),
            State::OnNext => ("Next launch.", "A: turn off. X: remove."),
            State::Off => ("Off.", "A: turn on. X: remove."),
            State::OffNext => ("Off next launch.", "A: keep on."),
            State::Removing => ("Removed next launch.", "A: keep it."),
            State::Refused => ("Not usable.", "A: turn off. X: remove."),
        };
        let keys = if !self.asks() { keys } else if self.state == State::OffNext { "A: options." } else { "A: options. X: remove." };
        let note = drawable(&self.note);
        if note.is_empty() {
            return format!("{is} {keys}");
        }
        // two lines are all there is
        let s = format!("{note} {keys}");
        if s.len() <= NOTE_MAX { s } else { fit(&note, NOTE_MAX) }
    }
}

/// What the player asks for, by the row's id: A, and X pressed twice; `Get` installs whatever is there already; `Start`
/// turns it on and restarts the game.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Press(i64),
    Remove(i64),
    Get(i64),
    Start(i64),
}

impl Act {
    pub fn id(self) -> i64 {
        let (Act::Press(id) | Act::Remove(id) | Act::Get(id) | Act::Start(id)) = self;
        id
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Net {
    #[default]
    Loading,
    Ready,
    Unreachable,
    /// The site is not asked while the player is online.
    Online,
}

/// The host's answer to a query.
#[derive(Clone, Default)]
pub struct Feed {
    /// The query these rows answer.
    pub query: Option<PageQuery>,
    pub rows: Arc<Vec<Row>>,
    pub net: Net,
    /// By row id; none: not installed.
    pub states: Arc<HashMap<i64, Status>>,
}

/// The data side. None of these may block the game thread.
pub struct Host {
    pub open: fn(&PageQuery),
    pub close: fn(),
    pub ask: fn(&PageQuery),
    /// Some only when something changed.
    pub feed: fn() -> Option<Feed>,
    /// The pictures still missing under the cursors.
    pub want: fn(&[u32]),
    /// One that arrived: its key and RGBA pixels, PIC_W x PIC_H.
    pub pic: fn() -> Option<(u32, Arc<Vec<u8>>)>,
    pub act: fn(Act),
    /// Every stage with its looks, and the parts of a fighter ([`FIGHTERS`]) in a port with theirs; the same Arc until
    /// something changed. None: ask again.
    pub stages: fn() -> Option<Arc<Vec<Wearer>>>,
    pub parts: fn(u8, usize) -> Option<Arc<Vec<Wearer>>>,
    /// A look, by its id, on or off, for a port.
    pub turn: fn(usize, Of, &str, bool),
    /// Every frame while a port's wardrobe page is open, before `parts`: the character and the costume of its door, and the piece it
    /// tries on. A new figure for the door, or what there is to say, comes once.
    pub dress: fn(usize, i32, u8, Option<(Slot, &str)>) -> Option<Result<Rc<Figure>, String>>,
    /// What the fighter wears there becomes a skin of its own; `dress` says so.
    pub keep: fn(usize),
    /// That page was left; and then every frame: what became of it.
    pub left: fn(usize),
    pub change: fn(usize) -> Change,
    /// Every frame while a new skin is coming: where the picture of the fighter in the door is, once it stands still, for the skin's
    /// portrait. The last figure, if it comes only now.
    pub pose: fn(usize, Option<u64>) -> Option<Rc<Figure>>,
    /// The player gave a port's door this costume.
    pub chose: fn(usize, i32, u8),
    /// The stages' forms that are here; the same Arc until something changed.
    pub forms: fn() -> Arc<Vec<super::mnstagesel::forms::Form>>,
    /// The match that comes is on this form, or on a plain stage.
    pub form: fn(Option<super::mnstagesel::forms::Id>),
}

static HOST: OnceLock<Host> = OnceLock::new();

/// Installed once by the game at start; the first caller wins.
pub fn set_host(h: Host) {
    let _ = HOST.set(h);
}

pub fn host() -> Option<&'static Host> {
    HOST.get()
}

/// The page's state: the query, its rows and where the cursor is.
pub struct Page {
    pub query: PageQuery,
    rows: Arc<Vec<Row>>,
    states: Arc<HashMap<i64, Status>>,
    net: Net,
    /// The first row on screen and the selected one, an index into `rows`.
    pub at: Cursor,
    /// No answer to `query` yet.
    waiting: bool,
    /// The site just stopped answering: the description line says so until a direction is pressed.
    notice: bool,
    /// X was pressed once on this mod.
    asked: Option<i64>,
}

impl Page {
    pub fn new(query: PageQuery) -> Page {
        Page { query, rows: Arc::default(), states: Arc::default(), net: Net::Loading, at: Cursor::default(), waiting: true, notice: false, asked: None }
    }

    /// `n` rows on, stopping at the ends; false = did not move.
    fn moved(&mut self, n: isize) -> bool {
        self.asked = None;
        self.notice = false; // also where the cursor cannot move, as in a list of one
        self.at.by(n, self.rows.len(), LINES)
    }

    /// One row; false = did not move, so no sound.
    pub fn step(&mut self, dir: i32) -> bool {
        self.moved(dir.signum() as isize)
    }

    /// [`LINES`] rows at a time, stopping at the ends.
    pub fn jump(&mut self, dir: i32) -> bool {
        self.moved(dir.signum() as isize * LINES as isize)
    }

    /// The next category.
    pub fn turn(&mut self, dir: i32) {
        let at = TABS.iter().position(|t| t.0 == self.query.tab).unwrap_or(0);
        let tab = TABS[(at as i32 + dir).rem_euclid(TABS.len() as i32) as usize].0;
        self.set_query(PageQuery { tab, ..self.query.clone() });
    }

    /// A different query clears the rows and starts waiting. What the site last did, and whether that was read, stays.
    pub fn set_query(&mut self, q: PageQuery) {
        if q != self.query {
            *self = Page { net: self.net, notice: self.notice, ..Page::new(q) };
        }
    }

    /// Every match, for the header.
    pub fn count(&self) -> usize {
        self.rows.len()
    }

    /// Takes the answer to this query (a late one is dropped); the selected mod stays selected if it is still there.
    pub fn take(&mut self, f: Feed) {
        if f.query.as_ref() != Some(&self.query) {
            return;
        }
        let kept = self.selected().and_then(|s| f.rows.iter().position(|r| r.id == s.id));
        (self.rows, self.states) = (f.rows, f.states);
        // online there is no site either
        let net = if f.net == Net::Online { Net::Unreachable } else { f.net };
        // news only when the site did answer before
        self.notice = net == Net::Unreachable && (self.notice || self.net != Net::Unreachable);
        self.net = net;
        self.waiting = false;
        self.at.go(kept.unwrap_or(self.at.cur), self.rows.len(), LINES);
        self.asked = self.asked.filter(|id| self.selected().is_some_and(|r| r.id == *id));
    }

    pub fn status_of(&self, r: &Row) -> Option<&Status> {
        self.states.get(&r.id)
    }

    /// A on the selected mod. None: there is nothing A does.
    pub fn press(&mut self) -> Option<Act> {
        self.unask();
        self.notice = false;
        let r = self.selected()?;
        match self.status_of(r).map(|s| s.state) {
            None if !r.why.is_empty() => None,
            _ => Some(Act::Press(r.id)),
        }
    }

    /// The selected mod, if it is here and adds a mode: A opens the choice to start it, or to turn it on or off.
    pub fn choice(&self) -> Option<i64> {
        self.selected().filter(|r| self.status_of(r).is_some_and(Status::asks)).map(|r| r.id)
    }

    /// X on the selected mod: the first press asks (see [`Page::asking`]), the second removes.
    pub fn remove(&mut self) -> Option<Act> {
        self.notice = false;
        let asked = self.asked.take();
        let r = self.selected()?;
        if !matches!(self.status_of(r)?.state, State::On | State::Offline | State::OnNext | State::Off | State::OffNext | State::Refused) {
            return None;
        }
        let id = r.id;
        if asked == Some(id) {
            return Some(Act::Remove(id));
        }
        self.asked = Some(id);
        None
    }

    pub fn asking(&self) -> bool {
        self.asked.is_some()
    }

    /// Another button takes the question back.
    pub fn unask(&mut self) {
        self.asked = None;
    }

    pub fn selected(&self) -> Option<&Row> {
        self.rows.get(self.at.cur)
    }

    /// The row on screen line `i` (0..LINES).
    pub fn line(&self, i: usize) -> Option<&Row> {
        if i < LINES { self.rows.get(self.at.top + i) } else { None }
    }

    /// Whether a picture that arrived is still the selected row's.
    pub fn accepts_pic(&self, key: u32) -> bool {
        key != 0 && self.selected().is_some_and(|r| r.pic == key)
    }

    /// No answer yet.
    pub fn loading(&self) -> bool {
        self.waiting || self.net == Net::Loading
    }

    /// The description line.
    pub fn status(&self) -> String {
        if self.loading() {
            return "Loading mods...".into();
        }
        if self.rows.is_empty() && self.query.narrowed() {
            return "No mods match. Press Y to change the filters.".into();
        }
        if self.rows.is_empty() && self.query.local() {
            return "No mods installed yet.".into();
        }
        if self.net == Net::Unreachable && (self.notice || self.rows.is_empty()) {
            let saved = if self.rows.is_empty() { "" } else { " Showing saved mods." };
            return format!("SSBM Nucleus can't be reached.{saved}");
        }
        match self.selected() {
            Some(r) => {
                // port: the host's strings, filtered; one with no letter or digit is left out
                let (kind, author) = (drawable(&r.kind), drawable(&r.author));
                let by = if usable(&author) { fit(&author, 20) } else { String::new() };
                let kind = if usable(&kind) { fit(&kind, 20) } else { String::new() };
                let who = match (!kind.is_empty(), by.is_empty()) {
                    (true, false) => format!("{kind}, by {by}."),
                    (true, true) => format!("{kind}."),
                    (false, false) => format!("By {by}."),
                    (false, true) => String::new(),
                };
                // below zero: not from the site
                let count = if r.id > 0 { format!(" {} download{}.", r.downloads, if r.downloads == 1 { "" } else { "s" }) } else { String::new() };
                let s = self.status_of(r);
                let line = match s {
                    _ if self.asking() => "Press X again to remove it.".into(),
                    // these need both lines
                    Some(s) if !s.note.is_empty() || s.state == State::Failed => return s.sentence(),
                    Some(s) => s.sentence(),
                    None if r.why.is_empty() => "Press A to install.".into(),
                    None => return format!("Can't be installed.\n{}", r.why),
                };
                // the count only where the bar has room for it
                let who = if who.len() + count.len() <= WHO_MAX { who + &count } else { fit(&who, WHO_MAX) };
                format!("{}\n{line}", who.trim()).trim_start().into()
            }
            None => "Nothing here yet.".into(),
        }
    }
}

/// Letters of the description bar's first line.
const WHO_MAX: usize = 35;
/// Letters of a note, on both lines.
const NOTE_MAX: usize = 70;

/// Only what the disc font's encoder draws (ASCII letters, digits, space and `"',-.:`), single spaces. It takes any
/// other byte as a Shift-JIS lead byte and swallows the next character.
pub fn drawable(s: &str) -> String {
    let mut t = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => t.push_str(" and "),
            '/' | '_' | '+' | '\u{2013}' | '\u{2014}' => t.push('-'),
            '\u{2018}' | '\u{2019}' => t.push('\''),
            '\u{201c}' | '\u{201d}' => t.push('"'),
            c if c.is_ascii_alphanumeric() || "\"',-.:".contains(c) => t.push(c),
            _ => t.push(' '),
        }
    }
    let t = t.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    t.trim_matches([' ', '-']).to_string()
}

pub fn usable(s: &str) -> bool {
    s.bytes().any(|b| b.is_ascii_alphanumeric())
}

/// A title as the menu font can draw it, at most `max` bytes.
pub fn fit(s: &str, max: usize) -> String {
    let mut t = drawable(s);
    if !usable(&t) {
        t = "Untitled".into();
    }
    if t.len() > max {
        t.truncate(max.saturating_sub(3));
        t.truncate(t.trim_end().len());
        t.push_str("...");
        t.truncate(max);
    }
    t
}

/// The middle of a site's picture (RGBA, PIC_W x PIC_H) in the shape `w` by `h`, without the empty bars around it: its
/// pixels and their size.
pub fn middle(px: &[u8], w: usize, h: usize) -> (Vec<u8>, usize, usize) {
    let seen = |x: usize, y: usize| px[(y * PIC_W + x) * 4 + 3] != 0;
    // it stands in the middle, so the bars are as wide on both sides
    let left = (0..PIC_W / 2).find(|&x| (0..PIC_H).any(|y| seen(x, y))).unwrap_or(0);
    let top = (0..PIC_H / 2).find(|&y| (0..PIC_W).any(|x| seen(x, y))).unwrap_or(0);
    let (pw, ph) = (PIC_W - 2 * left, PIC_H - 2 * top);
    let (cw, ch) = (pw.min(ph * w / h), ph.min(pw * h / w)); // semantics: allow(a shape, never 0)
    let (x, y) = ((PIC_W - cw) / 2, (PIC_H - ch) / 2);
    ((y..y + ch).flat_map(|y| px[(y * PIC_W + x) * 4..][..cw * 4].iter().copied()).collect(), cw, ch)
}

/// Linear RGBA to GX RGBA8: 4x4 tiles of 64 bytes, the A R pairs then the G B pairs. Missing pixels are zero.
pub fn rgba_to_gx(px: &[u8], w: usize, h: usize) -> Vec<u8> {
    let across = w.div_ceil(4);
    let mut out = vec![0u8; across * h.div_ceil(4) * 64];
    for y in 0..h {
        for x in 0..w {
            let at = (y * w + x) * 4;
            let Some(&[r, g, b, a]) = px.get(at..at + 4) else { continue };
            let o = (y / 4 * across + x / 4) * 64 + (y % 4 * 4 + x % 4) * 2;
            out[o..o + 2].copy_from_slice(&[a, r]);
            out[o + 32..o + 34].copy_from_slice(&[g, b]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64) -> Row { Row { id, title: format!("Mod {id}"), author: "Someone".into(), kind: "Fox".into(), downloads: 1234, pic: id as u32, ..Row::default() } }
    fn feed(p: &Page, ids: std::ops::RangeInclusive<i64>) -> Feed { Feed { query: Some(p.query.clone()), rows: ids.map(row).collect::<Vec<_>>().into(), net: Net::Ready, states: Arc::default() } }
    fn page() -> Page { Page::new(PageQuery::default()) }
    fn line1(p: &Page) -> String { p.status().lines().next().unwrap_or_default().into() }

    const STATES: [State; 10] =
        [State::Waiting, State::Running(45), State::Failed, State::On, State::Offline, State::OnNext, State::Off, State::OffNext, State::Removing, State::Refused];
    fn with(p: &Page, state: State, note: &str) -> Feed {
        Feed { states: Arc::new(HashMap::from([(1, Status { state, note: note.into(), mode: false })])), ..feed(p, 1..=3) }
    }

    #[test]
    fn a_on_a_mode_mod_asks() {
        let mut p = page();
        for (state, mode) in STATES.into_iter().flat_map(|s| [(s, false), (s, true)]) {
            p.take(Feed { states: Arc::new(HashMap::from([(1, Status { state, note: String::new(), mode })])), ..feed(&p, 1..=3) });
            let asks = mode && matches!(state, State::On | State::OnNext | State::Off | State::OffNext);
            assert_eq!((p.choice(), p.status().contains("A: options.")), (asks.then_some(1), asks), "{state:?}");
        }
        p.step(1); // one that is not installed
        assert_eq!(p.choice(), None);
    }

    #[test]
    fn the_middle_of_a_picture() {
        // a screenshot, a portrait and no picture at all: their pixels say where they were
        for (w, h, shape, want) in [(256, 144, (4, 3), (192, 144)), (256, 144, (136, 188), (104, 144)), (138, 192, (136, 188), (138, 190)), (0, 0, (4, 3), (256, 192))] {
            let (x0, y0) = ((PIC_W - w) / 2, (PIC_H - h) / 2);
            let px: Vec<u8> = (0..PIC_W * PIC_H).flat_map(|i| { let (x, y) = (i % PIC_W, i / PIC_W); let on = x >= x0 && x < x0 + w && y >= y0 && y < y0 + h; [x as u8, y as u8, 0, if on { 255 } else { 0 }] }).collect();
            let (out, cw, ch) = middle(&px, shape.0, shape.1);
            assert_eq!(((cw, ch), out.len()), (want, cw * ch * 4));
            assert_eq!((out[0] as usize, out[1] as usize), ((PIC_W - cw) / 2, (PIC_H - ch) / 2));
            assert!(w == 0 || out.chunks(4).all(|p| p[3] == 255));
        }
    }

    #[test]
    fn every_state_reads_as_agreed() {
        let mut p = page();
        let mut seen = vec![];
        for s in STATES {
            p.take(with(&p, s, ""));
            seen.push((p.status_of(p.selected().unwrap()).unwrap().tag(), p.status().replace("Fox, by Someone. 1234 downloads.\n", "")));
        }
        let want = [
            ("Waiting", "Waiting to install. A: cancel."),
            ("45", "Installing, 45 percent. A: stop."),
            ("Failed", "It could not be installed. Press A to try again."),
            ("Installed", "Installed. A: turn off. X: remove."),
            ("Installed", "Offline only. A: turn off. X: remove."),
            ("Next launch", "Next launch. A: turn off. X: remove."),
            ("Off", "Off. A: turn on. X: remove."),
            ("Turning off", "Off next launch. A: keep on."),
            ("Removing", "Removed next launch. A: keep it."),
            ("Not loaded", "Not usable. A: turn off. X: remove."),
        ];
        assert_eq!(seen, want.map(|(a, b)| (a.to_string(), b.to_string())));
        p.take(with(&p, State::Running(0), ""));
        assert_eq!((p.status_of(p.selected().unwrap()).unwrap().tag(), p.status()), ("Loading".into(), "Fox, by Someone. 1234 downloads.\nLoading. A: stop.".into()));
        p.take(with(&p, State::Failed, "The disk is full."));
        assert_eq!(p.status(), "The disk is full. Press A to try again.");
        p.take(with(&p, State::OnNext, "2 of 3 (100%) installed."));
        assert_eq!(p.status(), "2 of 3 100 installed. A: turn off. X: remove.");
        p.take(feed(&p, 1..=3));
        assert_eq!(p.status(), "Fox, by Someone. 1234 downloads.\nPress A to install.");
        p.take(Feed { rows: Arc::new(vec![Row { why: "It patches the whole disc.", ..row(-1) }]), ..feed(&p, 1..=1) });
        assert_eq!(p.status(), "Can't be installed.\nIt patches the whole disc.");
        assert!(p.press().is_none());
    }

    #[test]
    fn a_and_x_on_each_state() {
        let mut p = page();
        assert!(p.press().is_none() && p.remove().is_none());
        p.take(feed(&p, 1..=3));
        assert_eq!((p.press(), p.remove(), p.asking()), (Some(Act::Press(1)), None, false));
        for s in STATES {
            p.take(with(&p, s, ""));
            assert_eq!(p.press(), Some(Act::Press(1)));
            let can = !matches!(s, State::Waiting | State::Running(_) | State::Failed | State::Removing);
            assert_eq!((p.remove(), p.asking()), (None, can));
            if can {
                assert!(p.status().ends_with("\nPress X again to remove it."));
                p.take(with(&p, s, "")); // the same mod in a new list is still asked about
                assert_eq!((p.remove(), p.asking()), (Some(Act::Remove(1)), false));
            }
        }
    }

    #[test]
    fn the_question_is_taken_back() {
        let others: [fn(&mut Page); 6] = [
            |p| { p.step(1); p.step(-1); },
            |p| { p.step(-1); },
            |p| { p.press(); },
            |p| p.unask(),
            |p| { p.turn(1); p.turn(-1); p.take(with(p, State::On, "")); },
            |p| { p.take(feed(p, 2..=3)); p.take(Feed { rows: Arc::new(vec![row(1)]), ..with(p, State::On, "") }); },
        ];
        for other in others {
            let mut p = page();
            p.take(with(&p, State::On, ""));
            p.remove();
            assert!(p.asking());
            other(&mut p);
            assert!(!p.asking() && p.remove().is_none());
        }
    }

    #[test]
    fn states_do_not_move_the_cursor() {
        let mut p = page();
        p.take(feed(&p, 1..=30));
        (0..15).for_each(|_| { p.step(1); });
        let at = p.at;
        p.take(Feed { states: with(&p, State::Running(5), "").states, ..feed(&p, 1..=30) });
        assert_eq!(p.at, at);
    }

    #[test]
    fn installed_is_the_last_tab() {
        let mut p = page();
        p.turn(-1);
        assert!(p.query.local());
        for net in [Net::Ready, Net::Unreachable] {
            p.take(Feed { rows: Arc::default(), net, ..feed(&p, 1..=1) });
            assert_eq!(p.status(), "No mods installed yet.");
        }
        p.query.can_install = true;
        assert!(!p.query.narrowed() && p.query.filters(20).is_empty());
        p.turn(1);
        assert_eq!(p.query.tab, Tab::All);
    }

    #[test]
    fn moves_scrolls_and_stops_at_the_ends() {
        let mut p = page();
        assert!(!p.step(1) && !p.jump(1)); // empty
        p.take(feed(&p, 1..=12));
        assert!(!p.step(-1));
        for _ in 0..11 {
            assert!(p.step(1));
        }
        assert!(!p.step(1));
        assert_eq!((p.selected().unwrap().id, p.at), (12, Cursor { top: 3, cur: 11 }));
        assert!(p.jump(-1));
        assert_eq!(p.selected().unwrap().id, 3);
        assert!(p.jump(-1) && !p.jump(-1));
        assert_eq!(p.selected().unwrap().id, 1);
    }

    #[test]
    fn a_changed_list_keeps_the_selected_mod() {
        let mut p = page();
        p.take(feed(&p, 5..=20));
        p.step(1); // id 6
        p.take(feed(&p, 1..=20));
        assert_eq!(p.selected().unwrap().id, 6);
        p.take(feed(&p, 1..=3)); // gone: clamp
        assert_eq!(p.selected().unwrap().id, 3);
        p.take(Feed { rows: Default::default(), ..feed(&p, 1..=1) });
        assert!(p.selected().is_none());
    }

    #[test]
    fn late_answers_are_dropped() {
        let mut p = page();
        p.take(feed(&p, 1..=3));
        assert!(p.accepts_pic(1));
        p.step(1);
        assert!(!p.accepts_pic(1) && !p.accepts_pic(0));
        let old = feed(&p, 1..=3);
        p.turn(1);
        assert_eq!(p.query.tab, Tab::Fighters);
        p.take(old); // still the All rows
        assert!(p.selected().is_none());
        p.turn(-1);
        p.turn(-1);
        assert_eq!(p.query.tab, Tab::Installed); // wraps
        p.take(feed(&p, 1..=3));
        p.set_query(p.query.clone()); // the same question: nothing is lost
        assert_eq!(p.count(), 3);
        p.set_query(PageQuery { text: "fox".into(), ..p.query.clone() });
        assert_eq!(p.count(), 0);
    }

    #[test]
    fn queries() {
        let mut q = PageQuery { fighter: Some(1), ..PageQuery::default() };
        assert_eq!((q.used_fighter(), q.narrowed()), (Some(1), true));
        q.tab = Tab::Stages; // a fighter means nothing here
        assert_eq!((q.used_fighter(), q.narrowed()), (None, false));
        q.text = "snow".into();
        q.can_install = true;
        q.sort = Sort::Title;
        q.clear();
        assert_eq!(q, PageQuery { tab: Tab::Stages, ..PageQuery::default() });
    }

    #[test]
    fn status_lines() {
        let mut p = page();
        let none = |p: &Page, net| Feed { rows: Default::default(), net, ..feed(p, 1..=1) };
        assert_eq!(p.status(), "Loading mods...");
        p.take(feed(&p, 1..=1));
        assert_eq!(line1(&p), "Fox, by Someone. 1234 downloads.");
        p.take(Feed { net: Net::Unreachable, ..feed(&p, 1..=1) });
        assert_eq!(p.status(), "SSBM Nucleus can't be reached. Showing saved mods.");
        for net in [Net::Unreachable, Net::Online] {
            p.take(none(&p, net));
            assert_eq!(p.status(), "SSBM Nucleus can't be reached.");
        }
        p.take(none(&p, Net::Ready));
        assert_eq!(p.status(), "Nothing here yet.");
        p.set_query(PageQuery { text: "zzz".into(), ..PageQuery::default() });
        p.take(none(&p, Net::Ready));
        assert_eq!(p.status(), "No mods match. Press Y to change the filters.");
        p.take(none(&p, Net::Unreachable)); // the saved list was searched
        assert_eq!(p.status(), "No mods match. Press Y to change the filters.");
    }

    /// The site's silence is told once; then every row names its author again.
    #[test]
    fn the_unreachable_notice_gives_way_to_the_rows() {
        const AWAY: &str = "SSBM Nucleus can't be reached. Showing saved mods.";
        const ROW: &str = "Fox, by Someone. 1234 downloads.";
        let mut p = page();
        let away = |p: &Page| Feed { net: Net::Unreachable, ..feed(p, 1..=20) };
        p.take(away(&p));
        assert_eq!(p.status(), AWAY);
        p.step(1);
        assert_eq!(line1(&p), ROW);
        p.take(away(&p)); // the same state again
        assert_eq!(line1(&p), ROW);
        p.turn(1); // another category, still the same state
        assert_eq!(p.status(), "Loading mods...");
        p.take(away(&p));
        assert_eq!(line1(&p), ROW);
        p.take(feed(&p, 1..=20));
        assert_eq!(line1(&p), ROW);
        p.take(away(&p)); // it failed again
        assert_eq!(p.status(), AWAY);
        p.turn(1); // not read yet
        p.take(away(&p));
        assert_eq!(p.status(), AWAY);
        p.jump(1);
        assert_eq!(line1(&p), ROW);
        p.take(Feed { rows: Default::default(), ..away(&p) }); // no row to show instead
        assert_eq!(p.status(), "SSBM Nucleus can't be reached.");
    }

    /// A list of one: the cursor cannot move, but the notice was read.
    #[test]
    fn any_direction_clears_the_notice() {
        let presses: [fn(&mut Page) -> bool; 4] = [|p| p.step(1), |p| p.step(-1), |p| p.jump(1), |p| p.jump(-1)];
        for press in presses {
            let mut p = page();
            p.take(Feed { net: Net::Unreachable, ..feed(&p, 1..=1) });
            assert_eq!(p.status(), "SSBM Nucleus can't be reached. Showing saved mods.");
            assert!(!press(&mut p));
            assert_eq!(line1(&p), "Fox, by Someone. 1234 downloads.");
        }
    }

    #[test]
    fn the_filter_lines() {
        let mut q = PageQuery::default();
        assert!(q.filters(20).is_empty());
        q.sort = Sort::Title;
        assert!(q.filters(20).is_empty());
        q.text = "cool".into();
        assert_eq!(q.filters(20), ["Search: COOL"]);
        q.fighter = Some(24);
        q.can_install = true;
        assert_eq!(q.filters(20), ["Search: COOL", "Mr. Game and Watch", CAN_INSTALL]);
        q.text = "x".repeat(24);
        assert!(q.filters(20).iter().all(|f| f.len() <= 20 && in_font(f)));
        assert_eq!(q.filters(20)[0], "Search: XXXXXXXXX...");
        q.tab = Tab::Stages;
        assert_eq!(q.filters(40), [format!("Search: {}", "X".repeat(24)), CAN_INSTALL.to_string()]);
    }

    #[test]
    fn titles_fit_and_only_use_drawable_letters() {
        assert_eq!(fit("RuneScape Luigi", 24), "RuneScape Luigi");
        assert_eq!(fit(&"x".repeat(80), 24), format!("{}...", "x".repeat(21)));
        for s in ["100% Fox/Falco & co", "ゼルダ skin", "Fox 🔥", ""] {
            let f = fit(s, 24);
            assert!(!f.is_empty() && f.len() <= 24, "{f:?}");
            assert!(in_font(&f), "{f:?}");
        }
        assert_eq!(fit("ゼルダ", 24), "Untitled"); // nothing drawable is left
    }

    /// Everything the disc font's encoder can draw.
    fn in_font(s: &str) -> bool { s.bytes().all(|b| b.is_ascii_alphanumeric() || b" \"',-.:".contains(&b)) }

    #[test]
    fn hostile_text_stays_drawable() {
        let ascii: String = (' '..='~').collect();
        for s in [ascii.as_str(), "a_b+c (d) [e] {f} <g> #1! ?*=;@$^`|~\\", "ゼルダ Link\u{3000}skin\u{a0}v2", "🔥Fox🔥", "“Fox” ‘B’ – C — D"] {
            for max in [0, 1, 2, 3, 4, 24, 200] {
                let f = fit(s, max);
                assert!(f.len() <= max && in_font(&f), "{max} {f:?}");
            }
            let mut p = page();
            p.take(Feed { rows: Arc::new(vec![Row { title: s.into(), author: s.into(), kind: s.into(), ..row(1) }]), ..feed(&p, 1..=1) });
            p.states = with(&p, State::Off, s).states;
            for l in p.status().lines() {
                assert!(in_font(l), "{l:?}");
            }
        }
        assert_eq!(fit("Fox (Blue) [v2]!", 24), "Fox Blue v2");
        assert_eq!(fit("Mr. Game & Watch", 24), "Mr. Game and Watch");
        assert_eq!(fit("100% Fox/Falco & co", 40), "100 Fox-Falco and co");
        assert_eq!(fit("_Fox_Falco+Marth\u{2013}Roy\u{2014}", 40), "Fox-Falco-Marth-Roy");
        assert_eq!(fit("“Fox” ‘B’", 24), "\"Fox\" 'B'");
        assert_eq!(fit("Fox\u{3000}skin\u{a0}v2", 24), "Fox skin v2");
    }

    #[test]
    fn status_leaves_out_what_cannot_be_drawn() {
        let line = |kind: &str, author: &str, downloads| {
            let mut p = page();
            p.take(Feed { rows: Arc::new(vec![Row { kind: kind.into(), author: author.into(), downloads, ..row(1) }]), ..feed(&p, 1..=1) });
            line1(&p)
        };
        assert_eq!(line("Fox", "ゼルダ", 1234), "Fox. 1234 downloads.");
        assert_eq!(line("", "Someone", 1234), "By Someone. 1234 downloads.");
        assert_eq!(line("!?", "", 1234), "1234 downloads.");
        assert_eq!(line("Fox", "Someone", 1), "Fox, by Someone. 1 download.");
        assert_eq!(line("Mr. Game & Watch", "A_B", 0), "Mr. Game and Watch, by A-B.");
        assert_eq!(line("Fox", &"x".repeat(40), 2), format!("Fox, by {}....", "x".repeat(17)));
        assert_eq!(line(&"k".repeat(300), "Someone", 2), format!("{}..., by Someone.", "k".repeat(17)));
        assert_eq!(line("Captain Falcon skin", "Someone", 2), "Captain Falcon skin, by Someone.");
        assert!(line(&"k".repeat(300), &"x".repeat(300), u32::MAX).len() <= WHO_MAX);
    }

    #[test]
    fn pictures_become_gx_rgba8() {
        let mut px = vec![0u8; 8 * 4 * 4];
        px[..4].copy_from_slice(&[1, 2, 3, 4]); // texel (0,0)
        px[4 * 4..4 * 4 + 4].copy_from_slice(&[5, 6, 7, 8]); // texel (4,0): the second tile
        let g = rgba_to_gx(&px, 8, 4);
        assert_eq!(g.len(), 128);
        assert_eq!((&g[0..2], &g[32..34]), (&[4, 1][..], &[2, 3][..])); // A R, then G B
        assert_eq!((&g[64..66], &g[96..98]), (&[8, 5][..], &[6, 7][..]));
    }
}
