//! port: the looks list of the select screens: whose press opens it, its pages and rows, what A does and how the colours step.
//! Pure, unit tested; `mnlooks.rs` draws it, the data comes from [`super::nucleus_page::Host`] and
//! [`super::skins_view`].
use super::gm_1A36::{PAD_STICK_DOWN, PAD_STICK_LEFT, PAD_STICK_RIGHT, PAD_STICK_UP};
use super::nucleus_page::{self, Feed, Net, Status};
use super::wardrobe::{Slot, TABLE};
use melee_types::{HSD_PAD_A, HSD_PAD_B, HSD_PAD_DPADDOWN, HSD_PAD_DPADLEFT, HSD_PAD_DPADRIGHT, HSD_PAD_DPADUP, HSD_PAD_X};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};

/// Rows on screen.
pub const LINES: usize = 5;

/// Both players' presses run on both machines (`--np-css`), whose skins differ: only what the disc has may be worn.
pub static SHARED: AtomicBool = AtomicBool::new(false);

pub fn shared() -> bool {
    SHARED.load(Relaxed)
}

// ---- the press

/// The select's entry delay, in frames.
const DELAY: u32 = 30;

/// A pressed, once the door's own spots, the name list and the coins had their turn (`taken`).
pub struct Press {
    pub hand: (f32, f32),
    /// The hand's own door.
    pub own: usize,
    pub taken: bool,
    /// Frames since the select opened.
    pub age: u32,
    pub locked: bool,
}

#[derive(Clone, Copy)]
pub struct Door {
    /// Left, bottom, right, top.
    pub portrait: [f32; 4],
    /// 0 human, 1 CPU, 3 closed.
    pub kind: u8,
    pub fighter: bool,
}

/// The door whose list the press opens: your own, or a CPU's.
pub fn portrait_door(p: &Press, doors: &[Door]) -> Option<usize> {
    if p.taken || p.locked || p.age < DELAY {
        return None;
    }
    let (x, y) = p.hand;
    doors.iter().enumerate().position(|(i, d)| {
        let [left, bottom, right, top] = d.portrait;
        d.fighter && (d.kind == 1 || d.kind == 0 && i == p.own) && x > left && x < right && y > bottom && y < top
    })
}

// ---- the rows

/// An installed skin.
#[derive(Clone, PartialEq, Debug)]
pub struct Have {
    /// Index into [`nucleus_page::FIGHTERS`].
    pub fighter: u8,
    pub costume: u8,
    pub name: String,
    /// The retail colour it stands in for, and that colour's name.
    pub like: u8,
    pub colour: &'static str,
    pub safe: bool,
    /// The Nucleus post, 0 = none, and its files: the costume and its partner's.
    pub post: i64,
    pub files: [i64; 2],
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    /// The costume.
    Worn(u8),
    Have(u8),
    Get,
    /// So many of the post's files are here.
    Part(usize, usize),
    /// On its way, or it failed.
    Doing(Status),
    /// It cannot be used, and why.
    Broken(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Look {
    pub post: i64,
    pub name: String,
    /// The colour of an installed one.
    pub colour: &'static str,
    /// Its author, or "".
    pub by: String,
    pub state: State,
    pub safe: bool,
    /// The site's picture; 0 = none.
    pub pic: u32,
}

/// The name of the skin that a port put together in the wardrobe.
pub const MIX: &str = "Wardrobe mix";

/// The skins of `fighter`: the wardrobe's, the installed ones by name, a pack's by colour; then the posts that bring more, then
/// the player's own that failed. `have` is every fighter's, because a post can be for several.
pub fn looks(fighter: u8, worn: u8, have: &[Have], posts: &[nucleus_page::Row], states: &HashMap<i64, Status>, broken: &[(String, String)]) -> Vec<Look> {
    let mut mine: Vec<(String, &Have)> = have.iter().filter(|h| h.fighter == fighter).map(|h| (plain_name(h).into(), h)).collect();
    mine.sort_by_key(|(name, h)| (name != MIX, name.to_lowercase(), h.like, h.costume));
    let alone = |name: &str| mine.iter().filter(|m| m.0.eq_ignore_ascii_case(name)).count() == 1;
    let mut out: Vec<Look> = mine
        .iter()
        .map(|(name, h)| {
            let by = posts.iter().find(|p| p.id == h.post).map_or(String::new(), |p| p.author.clone());
            // the default colour says something only beside others of the same name
            let colour = if h.like == 0 && alone(name) { "" } else { h.colour };
            Look { post: h.post, name: name.clone(), colour, by, state: if h.costume == worn { State::Worn(worn) } else { State::Have(h.costume) }, safe: h.safe, pic: 0 }
        })
        .collect();
    let here = |id: &i64| have.iter().any(|h| h.post > 0 && h.files.contains(id));
    for p in posts.iter().filter(|p| p.fighters & 1 << fighter != 0) { // semantics: allow(below 28)
        let n = p.files.iter().filter(|id| here(id)).count();
        let state = match site_state(states.get(&p.id)) {
            State::Doing(s) => State::Doing(s),
            _ if n == p.files.len() => continue,
            State::Get if n > 0 => State::Part(n, p.files.len()),
            s => s,
        };
        out.push(Look::site(p, state));
    }
    out.extend(broken.iter().map(|(name, why)| Look { post: 0, name: name.clone(), colour: "", by: String::new(), state: State::Broken(why.clone()), safe: false, pic: 0 }));
    out
}

/// Where a post stands that is not here, or not all of it.
fn site_state(s: Option<&Status>) -> State {
    match s {
        Some(s) if matches!(s.state, nucleus_page::State::Waiting | nucleus_page::State::Running(_) | nucleus_page::State::Failed) => State::Doing(s.clone()),
        Some(s) if s.state == nucleus_page::State::Refused => State::Broken(if s.note.is_empty() { UNUSABLE.into() } else { s.note.clone() }),
        _ => State::Get,
    }
}

/// An installed skin's name without the colour some installers put behind it and without a post's "(26 skins)". Either may be cut
/// off: they keep 23 letters.
fn plain_name(h: &Have) -> &str {
    let name: &str = match h.name.rsplit_once(' ') {
        Some((name, end)) if !name.is_empty() && (end == h.colour || (end, h.colour) == ("Gray", "Grey") || h.name.len() == 23 && h.colour.starts_with(end)) => name,
        _ => &h.name,
    };
    match name.rsplit_once(" (") {
        Some((title, n)) if n.trim_start_matches(|c: char| c.is_ascii_digit()).starts_with(" skin") => title,
        _ => name,
    }
}

/// What the door's portrait shows for the row under the cursor.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Preview {
    /// What the door wears.
    Door,
    Costume(u8),
    Site(u32),
}

/// A row as the list draws it.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Row {
    pub name: String,
    /// At its right end.
    pub right: String,
    pub dim: bool,
}

impl Look {
    fn site(p: &nucleus_page::Row, state: State) -> Look {
        Look { post: p.id, name: p.title.clone(), colour: "", by: p.author.clone(), state, safe: false, pic: p.pic }
    }

    pub fn row(&self) -> Row {
        let right = match &self.state {
            State::Worn(_) => "On".into(),
            State::Doing(s) => s.tag(),
            _ => self.colour.into(),
        };
        Row { name: self.name.clone(), right, dim: matches!(self.state, State::Broken(_)) }
    }

    fn costume(&self) -> Option<u8> {
        if let State::Worn(c) | State::Have(c) = self.state { Some(c) } else { None }
    }

    /// The same skin in a list that was built again, installed since or not.
    fn is(&self, l: &Look) -> bool {
        match self.costume() {
            Some(c) => l.costume() == Some(c),
            None if self.post > 0 => l.post == self.post,
            None => l.name == self.name,
        }
    }

    pub fn preview(&self) -> Preview {
        match self.state {
            State::Have(c) => Preview::Costume(c),
            _ if self.pic != 0 => Preview::Site(self.pic),
            _ => Preview::Door,
        }
    }
}

// ---- what takes looks: the stages, and the parts of a fighter

/// A part of a fighter that can look different.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Part {
    /// A piece of the costume. Its looks are known by their lines' keys.
    Wear(Slot),
    /// The slot in the fighter's items.
    Item(u8),
    Trail,
    /// The file of its effects, which is one for every player.
    Bank,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Of {
    /// The game's external stage id, below 64.
    Stage(u8),
    /// Index into [`nucleus_page::FIGHTERS`].
    Part(u8, Part),
}

/// A look that is here.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Own {
    /// "" is the disc's.
    pub id: String,
    pub post: i64,
    pub name: String,
    pub author: String,
    /// A stage can have several: each gets its turn, one match each. A part has one.
    pub on: bool,
    /// Why it is not used online.
    pub why: Option<&'static str>,
    pub pic: u32,
}

/// A stage or a part with the looks it has, the disc's first.
#[derive(Clone, PartialEq, Debug)]
pub struct Wearer {
    pub of: Of,
    pub name: String,
    pub looks: Vec<Own>,
}

/// The line for a stage's look that was just installed.
pub const NEXT_MATCH: &str = "On from your next match. Only you see it.";
/// Why an effects file is not used online.
pub const PARTICLES: &str = "its particles can change a match";
const MORE: &str = "A: get more from Nucleus.";
const ALL: &str = "A: see all. X: save.";
const NORMAL: &str = "Always the normal look.";
const ALWAYS: &str = "Always this look.";

fn offline_only(why: &str) -> String {
    format!("Offline only: {why}.")
}

/// The looks a stage's next matches get. `strict`: only what may be used online.
fn in_use(looks: &[Own], strict: bool) -> Vec<&Own> {
    looks.iter().filter(|l| l.on && !(strict && l.why.is_some())).collect()
}

fn rotation(in_use: &[&Own]) -> &'static str {
    match in_use {
        [] => NORMAL,
        [l] if l.id.is_empty() => NORMAL,
        [_] => ALWAYS,
        _ => "Shuffles the looks that are on.",
    }
}

impl Wearer {
    fn row(&self, room: &Room) -> Row {
        let n = self.looks.iter().filter(|l| l.on).count();
        let right = match self.of {
            Of::Stage(_) if n == 0 => String::new(),
            Of::Stage(_) => format!("{n} on"),
            // the slots' own names are short
            Of::Part(_, part) => nucleus_page::fit(&self.looks[self.worn()].name, if matches!(part, Part::Wear(_)) { 14 } else { 12 }),
        };
        Row { name: self.name.clone(), right, dim: self.refused(room).is_some() }
    }

    /// The look a part has.
    fn worn(&self) -> usize {
        self.looks.iter().position(|l| l.on).unwrap_or(0)
    }

    /// Why nothing of it can be changed.
    fn refused(&self, room: &Room) -> Option<String> {
        match self.of {
            Of::Part(_, Part::Bank) if room.online => Some(offline_only(PARTICLES)),
            // no skin can be worn in teams; and one piece can cover another's slot
            Of::Part(_, Part::Wear(_)) => room.teams.then_some(TEAMS).or(self.looks[0].why).map(str::to_string),
            _ => None,
        }
    }

    /// The line for its row in the list of all.
    fn line(&self, room: &Room) -> String {
        match self.of {
            Of::Stage(_) => {
                let says = match in_use(&self.looks, room.online)[..] {
                    [l] if !l.id.is_empty() => &l.name,
                    ref l => rotation(l),
                };
                format!("{says}\nA: open")
            }
            Of::Part(_, part) => self.refused(room).unwrap_or(match part {
                Part::Bank => format!("One for every player.\n{MORE}"),
                _ if self.looks.len() == 1 => MORE.into(),
                Part::Wear(_) => format!("Left, Right: change.\n{ALL}"),
                _ => format!("Left, Right: change.\n{MORE}"),
            }),
        }
    }

    /// The line for look `i`.
    fn look_line(&self, i: usize, room: &Room) -> String {
        let l = &self.looks[i];
        let stage = matches!(self.of, Of::Stage(_));
        let says = rotation(&in_use(&self.looks, room.online));
        let first = match (self.press(i, room), l.why) {
            (Act::Refuse(why), _) => return why,
            (_, Some(_)) => "OFFLINE ONLY".into(),
            _ if stage && (l.on || l.id.is_empty() && says != ALWAYS) => says.into(),
            _ if l.author.is_empty() => String::new(),
            _ => by(&l.author),
        };
        let a = match (stage, l.on) {
            (true, true) => "A: turn off",
            (true, false) => "A: turn on",
            (false, true) if l.id.is_empty() => "",
            (false, true) => "A: take off",
            (false, false) => "A: use",
        };
        format!("{first}\n{a}")
    }

    /// A on look `i`: a stage's goes on or off, a part's in place of the one it has.
    fn press(&self, i: usize, room: &Room) -> Act {
        if let Some(why) = self.refused(room) {
            return Act::Refuse(why);
        }
        let l = &self.looks[i];
        match (self.of, l.why) {
            (_, Some(why)) if room.online => Act::Refuse(offline_only(why)),
            (Of::Part(..), _) if l.on && l.id.is_empty() => Act::Refuse(String::new()),
            _ => Act::Turn(self.of, l.id.clone(), !l.on),
        }
    }

    /// Left and right on a part: its next look, round the ends.
    fn next(&self, by: isize, room: &Room) -> Act {
        if room.locked {
            return Act::Refuse(LOCKED.into());
        }
        if let Some(why) = self.refused(room) {
            return Act::Refuse(why);
        }
        let to = (self.worn() as isize + by).rem_euclid(self.looks.len() as isize) as usize;
        if to == self.worn() { Act::Refuse(String::new()) } else { Act::Turn(self.of, self.looks[to].id.clone(), true) }
    }
}

/// A held direction as the game's menus repeat it (`gm_1A36.rs` `fn_801A396C`).
#[derive(Clone, Copy, Default)]
pub struct Held {
    dirs: u32,
    frames: u32,
    wait: u32,
}

impl Held {
    /// What this frame's buttons ask of the list; `pressed`: the ones that were up before. The stick counts too.
    pub fn keys(&mut self, button: u32, pressed: u32) -> Vec<Key> {
        let all = [(Key::Up, HSD_PAD_DPADUP, PAD_STICK_UP), (Key::Down, HSD_PAD_DPADDOWN, PAD_STICK_DOWN), (Key::Left, HSD_PAD_DPADLEFT, PAD_STICK_LEFT), (Key::Right, HSD_PAD_DPADRIGHT, PAD_STICK_RIGHT)];
        let on = |i: usize| button & (all[i].1 as u32 | all[i].2 as u32) != 0;
        // up and down go before the sides, and two that disagree are none
        let dir = [(0, 1), (2, 3)].into_iter().find(|&(a, b)| on(a) != on(b)).map(|(a, b)| if on(a) { a } else { b });
        let mut keys = Vec::new();
        if self.press(dir.map_or(0, |d| d as u32 + 1)) {
            keys.extend(dir.map(|d| all[d].0));
        }
        keys.extend([(Key::A, HSD_PAD_A), (Key::B, HSD_PAD_B), (Key::X, HSD_PAD_X)].iter().filter(|k| pressed & k.1 as u32 != 0).map(|k| k.0));
        keys
    }

    /// This frame's directions; true when they count as a press.
    pub fn press(&mut self, dirs: u32) -> bool {
        if dirs != self.dirs {
            *self = Held { dirs, frames: 0, wait: 0x14 };
            return dirs != 0;
        }
        self.frames += 1;
        if self.wait != 0 {
            self.wait -= 1;
            return false;
        }
        self.wait = if self.frames >= 0x64 { 2 } else if self.frames >= 0x28 { 4 } else { 8 };
        dirs != 0
    }
}

// ---- what A does, and the line under the list

#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    /// So many rows on.
    Move(isize),
    Wear(u8),
    TakeOff,
    Install(i64),
    Stop(i64),
    Refuse(String),
    /// Open a stage or a part; back to all of them.
    Open(Of),
    Back,
    /// A look of it on or off.
    Turn(Of, String, bool),
    /// The pieces the fighter wears become a skin of their own.
    Keep,
    Close,
}

pub struct Room {
    pub online: bool,
    pub teams: bool,
    pub locked: bool,
}

const LOCKED: &str = "You're locked in.";
const UNUSABLE: &str = "The game can't use it.";
const OFFLINE: &str = "Install looks from an offline menu.";
const TEAMS: &str = "Team colors are on.";
const BARE: &str = "Nothing to save yet.";
pub const SAVING: &str = "Saving...";

/// `free`: no other door wears that costume.
pub fn on_a(l: &Look, room: &Room, free: &dyn Fn(u8) -> bool) -> Act {
    let no = |why: &str| Act::Refuse(why.into());
    if room.locked {
        return no(LOCKED);
    }
    match &l.state {
        State::Broken(why) => no(why),
        State::Worn(_) | State::Have(_) if room.teams => no(TEAMS),
        State::Worn(_) => Act::TakeOff,
        State::Have(c) if !free(*c) => no("Another player is wearing that."),
        State::Have(c) => Act::Wear(*c),
        _ if room.online => no(OFFLINE),
        State::Doing(s) if s.state != nucleus_page::State::Failed => Act::Stop(l.post),
        State::Get | State::Part(..) | State::Doing(_) => Act::Install(l.post),
    }
}

fn by(author: &str) -> String {
    format!("by {}", nucleus_page::fit(author, 20))
}

/// The line under the list: what the selected skin is, and what A does.
pub fn line(l: &Look, room: &Room) -> String {
    let mark = if l.safe { "ONLINE SAFE" } else { "OFFLINE ONLY" };
    let by = if l.by.is_empty() { String::new() } else { by(&l.by) };
    match &l.state {
        State::Worn(_) | State::Have(_) if room.teams => format!("{mark}\n{TEAMS}"),
        // its row says "On" where the others have their colour
        State::Worn(_) if !l.colour.is_empty() => format!("{}, {mark}\nA: take off", l.colour),
        State::Worn(_) => format!("{mark}\nA: take off"),
        State::Have(_) => format!("{mark}\nA: wear"),
        State::Broken(why) => nucleus_page::fit(why, 60),
        _ if room.online => format!("{by}\n{OFFLINE}"),
        State::Get => format!("{by}\nA: install"),
        State::Part(n, all) => format!("{n} of {all} are here\nA: install"),
        State::Doing(s) => s.sentence(),
    }
}

/// The same when there is no skin at all.
pub fn empty(net: Net) -> &'static str {
    match net {
        Net::Loading => "Loading skins...",
        Net::Ready => "No skins yet.",
        Net::Unreachable => "SSBM Nucleus can't be reached.",
        Net::Online => OFFLINE,
    }
}

/// The list's pages, which L and R turn.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Tab {
    #[default]
    Skins,
    /// The fighter piece by piece, and its effects.
    Wardrobe,
    Stages,
}

pub const TABS: [(Tab, &str); 3] = [(Tab::Skins, "SKINS"), (Tab::Wardrobe, "WARDROBE"), (Tab::Stages, "STAGES")];

impl Tab {
    /// The page `by` places on, round the ends.
    pub fn turn(self, by: isize) -> Tab {
        let at = TABS.iter().position(|t| t.0 == self).unwrap_or(0) as isize;
        TABS[(at + by).rem_euclid(TABS.len() as isize) as usize].0
    }
}

/// A page as it is drawn, all that the select knows of it. Its rows' meaning stays in here.
pub enum Page {
    Skins(Vec<Look>),
    /// The stages, or a fighter's parts.
    All(Arc<Vec<Wearer>>),
    /// One of them: its looks, then the posts that have more.
    One(Wearer, Vec<Look>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    A,
    B,
    X,
    Up,
    Down,
    Left,
    Right,
}

impl Page {
    /// The stages or the parts, or the one of them that is open.
    pub fn of(all: &Arc<Vec<Wearer>>, open: Option<Of>, feed: &Feed) -> Page {
        match all.iter().find(|s| Some(s.of) == open) {
            Some(s) => Page::one(s, &feed.rows, &feed.states),
            None => Page::All(all.clone()),
        }
    }

    fn one(w: &Wearer, posts: &[nucleus_page::Row], states: &HashMap<i64, Status>) -> Page {
        let mut w = w.clone();
        // the fighter in the door has a piece on
        for l in w.looks.iter_mut().filter(|l| l.post > 0 && !matches!(w.of, Of::Part(_, Part::Wear(_)))) {
            l.pic = posts.iter().find(|p| p.id == l.post).map_or(0, |p| p.pic);
        }
        let has = |p: &nucleus_page::Row| match w.of {
            Of::Stage(kind) => p.stages & 1 << kind != 0, // semantics: allow(below 64)
            Of::Part(fighter, Part::Wear(slot)) => w.looks[0].why.is_none() && TABLE.post_has(p.id, fighter as usize, slot),
            Of::Part(fighter, Part::Bank) => p.banks & 1 << fighter != 0, // semantics: allow(below 28)
            Of::Part(fighter, _) => p.parts & 1 << fighter != 0, // semantics: allow(below 28)
        };
        let here = |s: &&Status| matches!(s.state, nucleus_page::State::On | nucleus_page::State::Offline | nucleus_page::State::OnNext | nucleus_page::State::OffNext);
        let state = |id| match (w.of, states.get(&id).filter(here)) {
            // one that waits for a launch is not among the looks
            (Of::Part(_, Part::Bank), Some(s)) => State::Broken(format!("{}.", s.tag())),
            // it is off, or not all of it is here
            (Of::Part(_, Part::Wear(_)), Some(_)) => State::Get,
            // which parts a post changes shows only when it is here
            (Of::Part(..), Some(_)) => State::Broken("It leaves this part as it is.".into()),
            _ => site_state(states.get(&id)),
        };
        let more = posts.iter().filter(|p| has(p) && !w.looks.iter().any(|l| l.post == p.id));
        let more = more.map(|p| Look::site(p, state(p.id))).collect();
        Page::One(w, more)
    }

    pub fn len(&self) -> usize {
        match self {
            Page::Skins(l) => l.len(),
            Page::All(a) => a.len(),
            Page::One(w, more) => w.looks.len() + more.len(),
        }
    }

    /// `room`: where the list is open.
    pub fn row(&self, i: usize, room: &Room) -> Row {
        match self {
            Page::Skins(l) => l[i].row(),
            Page::All(a) => a[i].row(room),
            Page::One(w, more) => match w.looks.get(i) {
                Some(l) => Row { name: l.name.clone(), right: if l.on { "On".into() } else { String::new() }, dim: room.online && l.why.is_some() },
                None => more[i - w.looks.len()].row(),
            },
        }
    }

    pub fn preview(&self, i: usize) -> Preview {
        match self {
            Page::Skins(l) => l.get(i).map_or(Preview::Door, Look::preview),
            Page::All(_) => Preview::Door,
            Page::One(w, more) => match w.looks.get(i) {
                Some(l) if l.pic != 0 => Preview::Site(l.pic),
                Some(_) => Preview::Door,
                None => more.get(i - w.looks.len()).map_or(Preview::Door, Look::preview),
            },
        }
    }

    /// The line under the list.
    pub fn line(&self, i: usize, room: &Room, net: Net) -> String {
        match self {
            Page::Skins(l) => l.get(i).map_or(empty(net).into(), |l| line(l, room)),
            Page::All(a) => a.get(i).map_or(String::new(), |w| w.line(room)),
            Page::One(w, _) if i < w.looks.len() => w.look_line(i, room),
            Page::One(w, more) => more.get(i - w.looks.len()).map_or(String::new(), |l| line(l, room)),
        }
    }

    pub fn press(&self, key: Key, i: usize, room: &Room, free: &dyn Fn(u8) -> bool) -> Act {
        let nothing = Act::Refuse(String::new());
        let part = |a: &Vec<Wearer>| a.get(i).filter(|w| matches!(w.of, Of::Part(..))).cloned();
        match (key, self) {
            (Key::Up, _) => Act::Move(-1),
            (Key::Down, _) => Act::Move(1),
            (Key::Left | Key::Right, page) => {
                let by = if key == Key::Left { -1 } else { 1 };
                let part = if let Page::All(a) = page { part(a) } else { None };
                part.map_or(Act::Move(by * LINES as isize), |w| w.next(by, room))
            }
            (Key::B, Page::One(..)) => Act::Back,
            (Key::B, _) => Act::Close,
            // from any slot's row, and the button has no other use
            (Key::X, Page::All(a)) if self.slot(i).is_some() => {
                let bare = (0..a.len()).all(|n| self.slot(n).is_none() || a[n].worn() == 0);
                let no = [(room.locked, LOCKED), (room.teams, TEAMS), (bare, BARE)].into_iter().find(|n| n.0);
                no.map_or(Act::Keep, |n| Act::Refuse(n.1.into()))
            }
            (Key::X, _) => Act::Move(0),
            (Key::A, Page::Skins(l)) => l.get(i).map_or(nothing, |l| on_a(l, room, free)),
            // there is nothing to see in a slot that is covered
            (Key::A, Page::All(a)) => a.get(i).map_or(nothing, |w| w.looks[0].why.map_or(Act::Open(w.of), |why| Act::Refuse(why.into()))),
            (Key::A, Page::One(w, more)) => match w.looks.get(i) {
                Some(_) if room.locked => Act::Refuse(LOCKED.into()),
                Some(_) => w.press(i, room),
                None => more.get(i - w.looks.len()).map_or(nothing, |l| on_a(l, room, free)),
            },
        }
    }

    /// The slot that row `i` is about.
    pub fn slot(&self, i: usize) -> Option<Slot> {
        let of = match self {
            Page::Skins(_) => return None,
            Page::All(a) => a.get(i)?.of,
            Page::One(w, _) => w.of,
        };
        if let Of::Part(_, Part::Wear(slot)) = of { Some(slot) } else { None }
    }

    /// The piece on row `i` of a slot's list, which the fighter in the door tries on.
    pub fn tries(&self, i: usize) -> Option<(Slot, &str)> {
        let Page::One(w, _) = self else { return None };
        Some((self.slot(i)?, w.looks.get(i)?.id.as_str()))
    }

    /// Where the cursor starts: on what the door wears, on the first look that is on.
    pub fn start(&self) -> usize {
        match self {
            Page::Skins(l) => l.iter().position(|l| matches!(l.state, State::Worn(_))),
            Page::All(_) => None,
            Page::One(w, _) => w.looks.iter().position(|l| l.on),
        }
        .unwrap_or(0)
    }

    /// The row of `of`.
    pub fn find(&self, of: Option<Of>) -> usize {
        let Page::All(a) = self else { return 0 };
        a.iter().position(|w| Some(w.of) == of).unwrap_or(0)
    }

    /// Where it goes from row `i` when the page was built again as `now`.
    pub fn follow(&self, i: usize, now: &Page) -> usize {
        let to = match (self, now) {
            // a post that is only partly here has rows of both kinds
            (Page::Skins(was), Page::Skins(now)) => was.get(i).and_then(|w| now.iter().position(|l| w.is(l) && l.costume() == w.costume()).or_else(|| now.iter().position(|l| w.is(l)))),
            (Page::One(was, _), Page::One(now, _)) if i < was.looks.len() => now.looks.iter().position(|l| l.id == was.looks[i].id),
            (Page::One(was, more), Page::One(now, left)) => more.get(i - was.looks.len()).and_then(|w| {
                let at = |on: bool| now.looks.iter().position(|l| l.post == w.post && (l.on || !on));
                let here = at(true).or(at(false));
                here.or_else(|| left.iter().position(|l| w.is(l)).map(|at| at + now.looks.len()))
            }),
            _ => None,
        };
        to.unwrap_or(i)
    }

    /// The look on row `at` of `now` when that was row `i` here and was installed since.
    pub fn arrived<'a>(&self, i: usize, now: &'a Page, at: usize) -> Option<(Of, &'a Own)> {
        let (Page::One(was, _), Page::One(now, _)) = (self, now) else { return None };
        now.looks.get(at).filter(|_| i >= was.looks.len()).map(|l| (now.of, l))
    }
}

/// What there is to say about a stage's look that was just installed.
pub fn on_from(l: &Own) -> String {
    l.why.map_or(NEXT_MATCH.into(), offline_only)
}

/// What became of what was put together on a wardrobe page, once that was left. It is for a door that still has fighter `ck` in
/// costume `was`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Change {
    None,
    /// Not known in this frame.
    Busy,
    /// The skin of it is on its way into the game.
    Coming { ck: i32, was: u8 },
    /// Once: the new costume. None: the normal one.
    Here { ck: i32, was: u8, new: Option<u8> },
}

/// The skin that `post` put on `fighter` since it had `from` costumes.
pub fn arrived(have: &[Have], fighter: u8, post: i64, from: u8) -> Option<u8> {
    have.iter().filter(|h| h.fighter == fighter && h.post == post && h.costume >= from).map(|h| h.costume).min()
}

// ---- colours

/// The colours in the order X walks them. `picks`: (retail colour, the costume that takes its place).
fn order(total: u8, picks: &[(u8, u8)]) -> Vec<u8> {
    let shown = |c: u8| picks.iter().find(|p| p.0 == c).map_or(c, |p| p.1);
    (0..total).filter(|c| !picks.iter().any(|p| p.1 == *c)).map(shown).collect()
}

/// The next colour from `at`; `at` itself when no other is free.
pub fn step(at: u8, dir: i32, total: u8, picks: &[(u8, u8)], free: &mut dyn FnMut(u8) -> bool) -> u8 {
    let all = order(total, picks);
    let on = all.iter().position(|c| *c == at).or_else(|| all.iter().position(|c| picks.contains(&(at, *c)))).unwrap_or(0) as i32;
    let n = all.len() as i32;
    (1..n).map(|i| all[(on + dir * i).rem_euclid(n) as usize]).find(|c| free(*c)).unwrap_or(at)
}

/// The first free colour, 0 when none is.
pub fn first(total: u8, picks: &[(u8, u8)], free: &mut dyn FnMut(u8) -> bool) -> u8 {
    order(total, picks).into_iter().find(|c| free(*c)).unwrap_or(0)
}

/// What a door wears once a skin of the colour `like` is taken off.
pub fn without(like: u8, total: u8, picks: &[(u8, u8)], free: &mut dyn FnMut(u8) -> bool) -> u8 {
    if !picks.iter().any(|p| p.0 == like) && free(like) { like } else { first(total, picks, free) }
}

// ---- the chat guard: a port whose list is open is the list's, not chat's

/// Ports a list owns (bit n = port n), and when the select last said so: the select refreshes this every frame,
/// and a mark older than [`BUSY_STALE_MS`] counts as clear, so leaving the select any way (a soft reset with a
/// list open included) frees the ports without a hook on every exit.
static BUSY: AtomicU8 = AtomicU8::new(0);
static BUSY_AT_MS: AtomicU64 = AtomicU64::new(0);
const BUSY_STALE_MS: u64 = 250;

fn now_ms() -> u64 {
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    // +1: a mark made in the first millisecond is not the "never set" zero
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}

/// The select's frame: the ports its lists own now (an open one's, and a port held until release after it closed).
pub fn set_busy_ports(mask: u8) {
    BUSY.store(mask, Relaxed);
    BUSY_AT_MS.store(now_ms(), Relaxed);
}

/// Whether port `port` belongs to a list: chat (the controller keyboard's Z + D-pad Up, the online select's
/// D-pad quick chat) asks this before it reads that port. False while no list is open (nothing marks a port).
pub fn port_busy(port: usize) -> bool {
    busy_at(BUSY.load(Relaxed), BUSY_AT_MS.load(Relaxed), now_ms(), port)
}

fn busy_at(mask: u8, marked_ms: u64, now_ms: u64, port: usize) -> bool {
    port < 8 && mask & (1 << port) != 0 && marked_ms != 0 && now_ms.saturating_sub(marked_ms) <= BUSY_STALE_MS // semantics: allow(port < 8)
}

#[cfg(test)]
mod tests {
    use super::nucleus_page::{Row, State as S};
    use super::*;

    const P: [f32; 4] = [-32.0, -20.0, -21.0, -5.8];
    fn door(n: usize, kind: u8, fighter: bool) -> Door {
        let x = 15.0 * n as f32;
        Door { portrait: [P[0] + x, P[1], P[2] + x, P[3]], kind, fighter }
    }
    fn at(x: f32, y: f32) -> Press {
        Press { hand: (x, y), own: 0, taken: false, age: 60, locked: false }
    }

    #[test]
    fn whose_portrait_opens() {
        let d = [door(0, 0, true), door(1, 0, true), door(2, 1, true), door(3, 3, false)];
        assert_eq!(portrait_door(&at(-26.0, -12.0), &d), Some(0));
        assert_eq!(portrait_door(&at(-11.0, -12.0), &d), None, "another human's");
        assert_eq!(portrait_door(&at(4.0, -12.0), &d), Some(2), "a CPU's");
        assert_eq!(portrait_door(&at(19.0, -12.0), &d), None, "a closed door");
    }

    #[test]
    fn what_stops_it() {
        let d = [door(0, 0, true)];
        let with = |f: fn(&mut Press)| {
            let mut p = at(-26.0, -12.0);
            f(&mut p);
            portrait_door(&p, &d)
        };
        assert_eq!(with(|p| p.taken = true), None, "a spot, the name list or a coin had the press");
        assert_eq!(with(|p| p.age = 29), None, "the entry delay");
        assert_eq!(with(|p| p.age = 30), Some(0));
        assert_eq!(with(|p| p.locked = true), None);
        assert_eq!(portrait_door(&at(-26.0, -12.0), &[door(0, 0, false)]), None, "no fighter");
        // the HMN/CPU spot (y -4.6 to 0.2) and the team spot (y -5.8 to -1.0) end above the portrait
        for y in [0.1, -2.2, -3.4, -4.6, -5.7] {
            assert_eq!(portrait_door(&at(-26.0, y), &d), None, "{y}");
        }
    }

    const FOX: u8 = 1;
    const MARTH: u8 = 18;
    const FALCO: u8 = 22;
    fn have(fighter: u8, costume: u8, post: i64, files: [i64; 2]) -> Have {
        Have { fighter, costume, name: format!("Skin {costume}"), like: 2, colour: "Blue", safe: true, post, files }
    }
    fn post(id: i64, fighters: &[u8], files: &[i64]) -> Row {
        Row { id, title: format!("Post {id}"), author: "Ann".into(), pic: id as u32, fighters: fighters.iter().map(|f| 1 << f).sum(), files: files.into(), ..Row::default() }
    }
    fn drawn(name: &str, right: &str, dim: bool) -> super::Row {
        super::Row { name: name.into(), right: right.into(), dim }
    }
    fn doing(id: i64, state: S) -> HashMap<i64, Status> {
        HashMap::from([(id, Status { state, note: String::new(), mode: false })])
    }
    fn states(l: &[Look]) -> Vec<(i64, State)> {
        l.iter().map(|l| (l.post, l.state.clone())).collect()
    }

    #[test]
    fn installed_first_then_the_site() {
        let have = [have(FOX, 4, 0, [0, 0]), have(FOX, 5, 7, [70, 0])];
        let l = looks(FOX, 5, &have, &[post(9, &[FOX], &[90]), post(7, &[FOX], &[70]), post(8, &[FOX], &[80])], &HashMap::new(), &[("Old".into(), "Too big.".into())]);
        assert_eq!(states(&l), [(0, State::Have(4)), (7, State::Worn(5)), (9, State::Get), (8, State::Get), (0, State::Broken("Too big.".into()))]);
        assert_eq!((l[1].by.as_str(), l[1].pic, l[2].pic), ("Ann", 0, 9));
    }

    #[test]
    fn four_lists_share_one_answer() {
        let posts = [post(1, &[MARTH], &[10]), post(2, &[FOX, MARTH], &[20, 21]), post(3, &[FOX], &[30]), post(4, &[], &[])];
        let ids = |f| looks(f, 0, &[], &posts, &HashMap::new(), &[]).iter().map(|l| l.post).collect::<Vec<_>>();
        assert_eq!((ids(FOX), ids(MARTH), ids(2)), (vec![2, 3], vec![1, 2], vec![]));
    }

    /// A post for two fighters, with a partner file.
    #[test]
    fn a_post_leaves_when_all_of_it_is_here() {
        let p = [post(1, &[10, FOX], &[10, 11, 12])];
        let get = |have: &[Have]| states(&looks(FOX, 0, have, &p, &HashMap::new(), &[])).pop().map(|s| s.1);
        assert_eq!(get(&[]), Some(State::Get));
        assert_eq!(get(&[have(10, 4, 1, [10, 11])]), Some(State::Part(2, 3)));
        assert_eq!(get(&[have(10, 4, 1, [10, 11]), have(FOX, 4, 1, [12, 0])]), Some(State::Have(4)));
    }

    #[test]
    fn a_running_install_wins_over_get() {
        for (there, n) in [(&[][..], 1), (&[have(FOX, 4, 1, [10, 0])], 2)] {
            for s in [S::Waiting, S::Running(40), S::Failed] {
                let l = looks(FOX, 0, there, &[post(1, &[FOX], &[10, 11])], &doing(1, s), &[]);
                assert_eq!((l.len(), &l[n - 1].state), (n, &State::Doing(Status { state: s, note: String::new(), mode: false })));
            }
        }
        // on the disk but off, or refused by the game
        for (s, want) in [(S::Off, State::Get), (S::OnNext, State::Get), (S::Refused, State::Broken(UNUSABLE.into()))] {
            assert_eq!(looks(FOX, 0, &[], &[post(1, &[FOX], &[10])], &doing(1, s), &[])[0].state, want);
        }
    }

    fn own(id: &str, on: bool, why: Option<&'static str>) -> Own {
        let disc = id.is_empty();
        Own { id: id.into(), post: id.strip_prefix('m').map_or(0, |n| n.parse().unwrap()), name: if disc { "Normal".into() } else { format!("Look {id}") }, author: if disc { String::new() } else { "Ann".into() }, on, why, pic: 0 }
    }
    const BF: Of = Of::Stage(31);
    const LASER: Of = Of::Part(FOX, Part::Item(0));
    const BANK: Of = Of::Part(FOX, Part::Bank);
    const HAT: Of = Of::Part(FALCO, Part::Wear(Slot::Head));
    fn wearer(of: Of, looks: &[(&str, bool)]) -> Wearer {
        Wearer { of, name: "It".into(), looks: looks.iter().map(|l| own(l.0, l.1, None)).collect() }
    }
    fn stage(looks: &[(&str, bool)]) -> Wearer {
        wearer(BF, looks)
    }
    fn opened(w: &Wearer) -> Page {
        Page::one(w, &[], &HashMap::new())
    }
    fn all(w: &[Wearer]) -> Page {
        Page::All(Arc::new(w.to_vec()))
    }
    fn press(p: &Page, key: Key, i: usize, room: &Room) -> Act {
        p.press(key, i, room, &|_| true)
    }
    fn a(p: &Page, i: usize, room: &Room) -> Act {
        press(p, Key::A, i, room)
    }
    const ONLINE: Room = Room { online: true, ..ROOM };
    const IN: Room = Room { locked: true, ..ONLINE };

    #[test]
    fn a_ticks_and_unticks() {
        let p = opened(&stage(&[("", false), ("m1", true), ("m2", false)]));
        assert_eq!((a(&p, 0, &ROOM), a(&p, 1, &ROOM), a(&p, 2, &ROOM)), (Act::Turn(BF, "".into(), true), Act::Turn(BF, "m1".into(), false), Act::Turn(BF, "m2".into(), true)));
        assert_eq!([0, 1, 2].map(|i| p.row(i, &ROOM).right), ["", "On", ""]);
        assert_eq!(p.start(), 1);
        assert_eq!(a(&p, 1, &IN), Act::Refuse(LOCKED.into()));
    }

    #[test]
    fn an_offline_only_look_stays_untouched_online() {
        let mut s = stage(&[("", false), ("m1", true)]);
        s.looks[1].why = Some("it changes the ground");
        let p = opened(&s);
        let says = "Offline only: it changes the ground.";
        assert_eq!((a(&p, 1, &ONLINE), p.line(1, &ONLINE, Net::Ready)), (Act::Refuse(says.into()), says.into()));
        assert!(p.row(1, &ONLINE).dim && !p.row(1, &ROOM).dim && !p.row(0, &ONLINE).dim);
        assert_eq!((a(&p, 1, &ROOM), p.line(1, &ROOM, Net::Ready)), (Act::Turn(BF, "m1".into(), false), "OFFLINE ONLY\nA: turn off".into()));
        // it is on, but the game would not use it
        assert_eq!(p.line(0, &ONLINE, Net::Ready), "Always the normal look.\nA: turn on");
    }

    #[test]
    fn what_the_ticks_come_to() {
        let says = |looks: &[(&str, bool)], i| opened(&stage(looks)).line(i, &ROOM, Net::Ready);
        assert_eq!(says(&[("", false), ("m1", false)], 0), "Always the normal look.\nA: turn on");
        assert_eq!(says(&[("", true), ("m1", false)], 0), "Always the normal look.\nA: turn off");
        assert_eq!(says(&[("", false), ("m1", true)], 1), "Always this look.\nA: turn off");
        assert_eq!(says(&[("", false), ("m1", true)], 0), "\nA: turn on");
        assert_eq!(says(&[("", true), ("m1", true), ("m2", false)], 1), "Shuffles the looks that are on.\nA: turn off");
        assert_eq!(says(&[("", true), ("m1", true), ("m2", false)], 2), "by Ann\nA: turn on");
        assert_eq!(says(&[("", false), ("m1", true), ("m2", true)], 0), "Shuffles the looks that are on.\nA: turn on");
        let all = all(&[stage(&[("", false)]), stage(&[("", false), ("m1", true)]), stage(&[("", true), ("m1", true)])]);
        assert_eq!([0, 1, 2].map(|i| all.row(i, &ROOM).right), ["", "1 on", "2 on"]);
        assert_eq!([0, 1, 2].map(|i| all.line(i, &ROOM, Net::Ready)), ["Always the normal look.\nA: open", "Look m1\nA: open", "Shuffles the looks that are on.\nA: open"]);
        assert_eq!((a(&all, 0, &ROOM), press(&all, Key::B, 0, &ROOM), press(&all, Key::Right, 0, &ROOM)), (Act::Open(BF), Act::Close, Act::Move(5)));
        assert_eq!(press(&opened(&stage(&[])), Key::B, 0, &ROOM), Act::Back);
    }

    /// The posts for a stage, and the cursor on one while it is installed.
    #[test]
    fn a_stage_gets_more_from_the_site() {
        let post = |id, stages| Row { stages, ..post(id, &[], &[]) };
        let posts = [post(1, 1 << 31), post(2, 1 << 2), post(3, 1 << 2 | 1 << 31)];
        let was = Page::one(&stage(&[("", false)]), &posts, &doing(3, S::Running(40)));
        assert_eq!((0..was.len()).map(|i| was.row(i, &ROOM)).map(|r| (r.name, r.right)).collect::<Vec<_>>(), [("Normal".into(), String::new()), ("Post 1".into(), "".into()), ("Post 3".into(), "40".into())]);
        assert_eq!((a(&was, 1, &ROOM), a(&was, 2, &ROOM), was.preview(1)), (Act::Install(1), Act::Stop(3), Preview::Site(1)));
        assert_eq!(a(&was, 1, &ONLINE), Act::Refuse(OFFLINE.into()));
        let mut s = stage(&[("", false), ("m3", true)]);
        let now = Page::one(&s, &posts, &HashMap::new());
        assert_eq!((now.len(), now.preview(1), was.follow(2, &now), was.follow(1, &now)), (3, Preview::Site(3), 1, 2));
        assert_eq!((was.arrived(2, &now, 1).map(|l| (l.0, on_from(l.1))), was.arrived(1, &now, 2), now.arrived(1, &now, 1)), (Some((BF, NEXT_MATCH.into())), None, None));
        s.looks[1].why = Some("it changes the ground");
        assert_eq!(on_from(&s.looks[1]), "Offline only: it changes the ground.");
    }

    #[test]
    fn left_and_right_go_round() {
        let p = all(&[wearer(LASER, &[("", true), ("m1", false), ("m2", false)]), wearer(LASER, &[("", false), ("m1", false), ("m2", true)]), wearer(LASER, &[("", true)])]);
        let turn = |id: &str| Act::Turn(LASER, id.into(), true);
        assert_eq!((press(&p, Key::Right, 0, &ROOM), press(&p, Key::Left, 0, &ROOM)), (turn("m1"), turn("m2")));
        assert_eq!((press(&p, Key::Right, 1, &ROOM), press(&p, Key::Left, 1, &ONLINE)), (turn(""), turn("m1")));
        assert_eq!((press(&p, Key::Right, 2, &ROOM), press(&p, Key::Right, 0, &IN)), (Act::Refuse(String::new()), Act::Refuse(LOCKED.into())));
        assert_eq!([0, 1, 2].map(|i| p.row(i, &ROOM).right), ["Normal", "Look m2", "Normal"]);
        assert_eq!((p.line(0, &ROOM, Net::Ready), p.line(2, &ROOM, Net::Ready)), ("Left, Right: change.\nA: get more from Nucleus.".into(), "A: get more from Nucleus.".into()));
        assert_eq!((a(&p, 0, &ROOM), p.find(Some(LASER))), (Act::Open(LASER), 0));
    }

    #[test]
    fn a_part_has_one_look() {
        let p = opened(&wearer(LASER, &[("", false), ("m1", true), ("m2", false)]));
        assert_eq!([0, 1, 2].map(|i| a(&p, i, &ONLINE)), [Act::Turn(LASER, "".into(), true), Act::Turn(LASER, "m1".into(), false), Act::Turn(LASER, "m2".into(), true)]);
        assert_eq!([0, 1, 2].map(|i| p.line(i, &ROOM, Net::Ready)), ["\nA: use", "by Ann\nA: take off", "by Ann\nA: use"]);
        assert_eq!(a(&opened(&wearer(LASER, &[("", true)])), 0, &ROOM), Act::Refuse(String::new()));
        // a post that is here and has no look for this part
        let post = Row { parts: 1 << FOX, banks: 0, ..post(9, &[], &[]) };
        let more = Page::one(&wearer(LASER, &[("", true)]), &[post.clone()], &doing(9, S::On));
        assert!(more.row(1, &ROOM).dim && matches!(a(&more, 1, &ROOM), Act::Refuse(why) if !why.is_empty()));
        let file = Page::one(&wearer(BANK, &[("", true)]), &[Row { banks: 1 << FOX, ..post.clone() }], &doing(9, S::OnNext));
        assert_eq!(a(&file, 1, &ROOM), Act::Refuse("Next launch.".into()));
        assert_eq!((Page::one(&wearer(LASER, &[("", true)]), &[post.clone()], &HashMap::new()).len(), Page::one(&wearer(BANK, &[("", true)]), &[post], &HashMap::new()).len()), (2, 1));
    }

    #[test]
    fn the_bank_is_one_choice_and_offline() {
        let mut w = wearer(BANK, &[("", false), ("m1", true)]);
        w.looks[1].why = Some(PARTICLES);
        let says = "Offline only: its particles can change a match.";
        let (p, one) = (all(&[w.clone()]), opened(&w));
        assert_eq!((press(&p, Key::Left, 0, &ROOM), press(&p, Key::Left, 0, &ONLINE), a(&one, 0, &ONLINE), a(&one, 1, &ONLINE)), (Act::Turn(BANK, "".into(), true), Act::Refuse(says.into()), Act::Refuse(says.into()), Act::Refuse(says.into())));
        assert!(p.row(0, &ONLINE).dim && !p.row(0, &ROOM).dim);
        assert_eq!((p.line(0, &ONLINE, Net::Ready), p.line(0, &ROOM, Net::Ready)), (says.into(), "One for every player.\nA: get more from Nucleus.".into()));
    }

    #[test]
    fn a_slot_is_a_row_like_any_part() {
        let hats = wearer(HAT, &[("", true), ("kings", false)]);
        let (p, one) = (all(&[hats.clone(), wearer(HAT, &[("", true)]), wearer(LASER, &[("", true)])]), opened(&hats));
        assert_eq!((press(&p, Key::Right, 0, &ROOM), a(&p, 0, &ROOM), a(&one, 1, &ONLINE)), (Act::Turn(HAT, "kings".into(), true), Act::Open(HAT), Act::Turn(HAT, "kings".into(), true)));
        assert_eq!([0, 1].map(|i| p.line(i, &ROOM, Net::Ready)), ["Left, Right: change.\nA: see all. X: save.", MORE]);
        // what the camera looks at, and what the fighter tries on
        assert_eq!([0, 2].map(|i| (p.slot(i), p.tries(i))), [(Some(Slot::Head), None), (None, None)]);
        assert_eq!([0, 1, 2].map(|i| one.tries(i)), [Some((Slot::Head, "")), Some((Slot::Head, "kings")), None]);
        // team colours are a costume of their own
        let teams = Room { teams: true, ..ROOM };
        assert_eq!([press(&p, Key::Right, 0, &teams), a(&one, 1, &teams)], [(); 2].map(|_| Act::Refuse(TEAMS.into())));
        assert_eq!([0, 2].map(|i| (p.line(i, &teams, Net::Ready), p.row(i, &teams).dim)), [(TEAMS.to_string(), true), (MORE.to_string(), false)]);
    }

    #[test]
    fn x_keeps_what_is_on() {
        let (hat, bare, laser) = (wearer(HAT, &[("", false), ("kings", true)]), wearer(HAT, &[("", true)]), wearer(LASER, &[("", false), ("m1", true)]));
        let (p, none) = (all(&[bare.clone(), hat.clone(), laser.clone()]), all(&[bare, laser]));
        assert_eq!([0, 1].map(|i| press(&p, Key::X, i, &ONLINE)), [Act::Keep, Act::Keep]);
        assert_eq!([press(&p, Key::X, 2, &ROOM), press(&opened(&hat), Key::X, 1, &ROOM), press(&Page::Skins(vec![]), Key::X, 0, &IN)], [(); 3].map(|_| Act::Move(0)), "silent");
        let teams = Room { teams: true, ..ROOM };
        assert_eq!([press(&p, Key::X, 0, &IN), press(&p, Key::X, 0, &teams), press(&none, Key::X, 0, &ROOM)], [LOCKED, TEAMS, BARE].map(|why| Act::Refuse(why.into())));
    }

    #[test]
    fn a_covered_slot_refuses() {
        const WHY: &str = "Another piece covers it.";
        let mut w = wearer(HAT, &[("", true)]);
        (w.looks[0].name, w.looks[0].why) = ("Covered".into(), Some(WHY));
        let (p, one) = (all(&[w.clone()]), Page::one(&w, &[post(TABLE.lines[0].post, &[], &[])], &HashMap::new()));
        assert_eq!([a(&p, 0, &ROOM), press(&p, Key::Left, 0, &ROOM), a(&one, 0, &ROOM)], [(); 3].map(|_| Act::Refuse(WHY.into())));
        assert_eq!((p.line(0, &ROOM, Net::Ready), p.row(0, &ROOM), one.len()), (WHY.into(), drawn("It", "Covered", true), 1));
    }

    /// Which posts have something for a slot, the table says.
    #[test]
    fn our_lines_stand_in_the_slots_they_have() {
        const REGALIA: i64 = 17737;
        let posts: Vec<_> = TABLE.lines.iter().map(|l| post(l.post, &[], &[])).chain([post(9, &[FALCO], &[90])]).collect();
        let open = |slot, looks: &[(&str, bool)], states| Page::one(&wearer(Of::Part(FALCO, Part::Wear(slot)), looks), &posts, &states);
        let more = |p: &Page| if let Page::One(_, more) = p { more.iter().map(|l| l.post).collect::<Vec<_>>() } else { vec![] };
        let [head, back] = [Slot::Head, Slot::Back].map(|s| more(&open(s, &[("", true)], HashMap::new())));
        assert!(head.contains(&REGALIA) && !head.contains(&9) && back.len() > 1 && !back.contains(&REGALIA), "it has nothing for his back");
        // the piece is here: the fighter wears it, so no picture; and the post is here without it
        let (here, off) = (open(Slot::Head, &[("", true), ("m17737", false)], HashMap::new()), open(Slot::Head, &[("", true)], doing(REGALIA, S::On)));
        assert_eq!((more(&here).len(), here.preview(1)), (head.len() - 1, Preview::Door));
        assert_eq!(a(&off, 1 + head.iter().position(|p| *p == REGALIA).unwrap(), &ROOM), Act::Install(REGALIA));
    }

    #[test]
    fn three_pages_go_round() {
        assert_eq!([Tab::Skins, Tab::Wardrobe, Tab::Stages].map(|t| (t.turn(-1), t.turn(1))), [(Tab::Stages, Tab::Wardrobe), (Tab::Skins, Tab::Stages), (Tab::Wardrobe, Tab::Skins)]);
    }

    const ROOM: Room = Room { online: false, teams: false, locked: false };
    fn look(state: State) -> Look {
        Look { post: 1, name: "Neon".into(), colour: "Red", by: "Ann".into(), state, safe: true, pic: 0 }
    }
    fn busy(state: S) -> State {
        State::Doing(Status { state, note: String::new(), mode: false })
    }

    #[test]
    fn what_a_does() {
        for (s, act, says) in [
            (State::Have(5), Act::Wear(5), "ONLINE SAFE\nA: wear"),
            (State::Worn(5), Act::TakeOff, "Red, ONLINE SAFE\nA: take off"),
            (State::Get, Act::Install(1), "by Ann\nA: install"),
            (State::Part(2, 5), Act::Install(1), "2 of 5 are here\nA: install"),
            (busy(S::Failed), Act::Install(1), "It could not be installed. Press A to try again."),
            (busy(S::Waiting), Act::Stop(1), "Waiting to install. A: cancel."),
            (busy(S::Running(40)), Act::Stop(1), "Installing, 40 percent. A: stop."),
        ] {
            let l = look(s);
            assert_eq!((on_a(&l, &ROOM, &|_| true), line(&l, &ROOM)), (act, says.to_string()));
        }
        assert!(line(&Look { safe: false, colour: "", ..look(State::Worn(5)) }, &ROOM).starts_with("OFFLINE ONLY"));
    }

    #[test]
    fn refusals_have_reasons() {
        let no = |s: State, room: Room, free: bool| if let Act::Refuse(why) = on_a(&look(s), &room, &|_| free) { why } else { String::new() };
        let online = || Room { online: true, ..ROOM };
        for s in [State::Get, State::Part(1, 2), busy(S::Failed), busy(S::Waiting)] {
            assert_eq!(no(s, online(), true), OFFLINE);
        }
        assert_eq!(no(State::Have(5), online(), true), "");
        for s in [State::Have(5), State::Worn(5)] {
            assert_eq!(line(&look(s.clone()), &Room { teams: true, ..ROOM }), "ONLINE SAFE\nTeam colors are on.");
            assert_eq!(no(s, Room { teams: true, ..ROOM }, true), TEAMS);
        }
        assert_eq!(no(State::Have(5), ROOM, false), "Another player is wearing that.");
        assert_eq!(no(State::Broken("Too big.".into()), ROOM, true), "Too big.");
        for s in [State::Have(5), State::Worn(5), State::Get, State::Broken("Too big.".into())] {
            assert_eq!(no(s, Room { locked: true, ..ROOM }, true), "You're locked in.");
        }
    }

    #[test]
    fn the_cursor_follows_its_skin() {
        let l = |post, name: &str, state| Look { post, name: name.into(), ..look(state) };
        let page = |l: &[Look]| Page::Skins(l.to_vec());
        let now = page(&[l(1, "Pack", State::Worn(4)), l(1, "Pack", State::Have(5)), l(0, "Old", State::Have(6)), l(2, "Neon", State::Get), l(0, "Bad", State::Broken(String::new()))]);
        let to = |was| page(&[was]).follow(0, &now);
        assert_eq!(to(l(2, "Neon", busy(S::Running(9)))), 3);
        assert_eq!((to(l(1, "Pack", State::Have(5))), to(l(1, "Pack", State::Have(4)))), (1, 0), "put on");
        assert_eq!(to(l(1, "Pack", State::Get)), 0, "just installed");
        assert_eq!((to(l(0, "Bad", State::Broken("why".into()))), to(l(3, "Gone", State::Get))), (4, 0));
        assert_eq!((now.start(), now.follow(9, &now)), (0, 9));
        let some = page(&[l(1, "Pack", State::Have(4)), l(1, "Pack", State::Part(1, 2))]);
        assert_eq!(some.follow(1, &some), 1, "the rest of a pack");
    }

    /// A pack's rows stand together by colour, with the colour beside the name.
    #[test]
    fn packs_stand_together() {
        let h = |costume, name: &str, like, colour| Have { name: name.into(), like, colour, ..have(FOX, costume, 0, [0, 0]) };
        let have = [h(4, "Goku", 1, "Orange"), h(5, "mono Red", 1, "Red"), h(6, "Mono", 0, "Default"), h(7, "Goku", 0, "Default"), h(8, "Zero", 0, "Default"), h(9, "Red", 2, "Red")];
        let l = looks(FOX, 6, &have, &[], &HashMap::new(), &[]);
        let rows = l.iter().map(|l| (l.name.as_str(), l.row().right)).collect::<Vec<_>>();
        assert_eq!(rows, [("Goku", "Default".to_string()), ("Goku", "Orange".into()), ("Mono", "On".into()), ("mono", "Red".into()), ("Red", "Red".into()), ("Zero", String::new())]);
    }

    #[test]
    fn a_name_loses_its_colour_and_count() {
        let n = |name: &str, colour| plain_name(&Have { name: name.into(), colour, ..have(FOX, 4, 0, [0, 0]) }).to_string();
        assert_eq!(n("Monochrome Animelee Lav", "Lavender"), "Monochrome Animelee");
        assert_eq!((n("Suit Gray", "Grey"), n("Plan B", "Blue"), n("Red", "Red")), ("Suit".into(), "Plan B".into(), "Red".into()));
        assert_eq!((n("Heatwave (26 skins, the", "Default"), n("Lanternkeepers (26 skin", "Default"), n("Duo (2 skins) Red", "Red")), ("Heatwave".into(), "Lanternkeepers".into(), "Duo".into()));
        assert_eq!(n("Marth (skin by Ann)", "Default"), "Marth (skin by Ann)");
    }

    /// Left and right go a screen, the way they point.
    #[test]
    fn the_sides_go_a_screen() {
        let p = Page::Skins(Vec::new());
        let mut h = Held::default();
        let mut go = |button| h.keys(button, 0).into_iter().map(|k| p.press(k, 0, &ROOM, &|_| true)).collect::<Vec<_>>();
        let [up, down, left, right] = [HSD_PAD_DPADUP, HSD_PAD_DPADDOWN, HSD_PAD_DPADLEFT, HSD_PAD_DPADRIGHT].map(|b| b as u32);
        assert_eq!((go(left), go(right), go(up | right), go(PAD_STICK_DOWN as u32)), (vec![Act::Move(-5)], vec![Act::Move(5)], vec![Act::Move(-1)], vec![Act::Move(1)]));
        assert_eq!((go(up | down), go(left | up | down)), (vec![], vec![Act::Move(-5)]));
        assert_eq!(h.keys(0, [HSD_PAD_X, HSD_PAD_A, HSD_PAD_B].iter().sum::<i32>() as u32), [Key::A, Key::B, Key::X]);
    }

    #[test]
    fn how_a_row_looks() {
        let r = |s| { let l = Look { pic: 9, ..look(s) }; (l.row().right, l.row().dim, l.preview()) };
        assert_eq!(r(State::Worn(5)), ("On".into(), false, Preview::Site(9)));
        assert_eq!(r(State::Have(5)), ("Red".into(), false, Preview::Costume(5)));
        assert_eq!(r(busy(S::Running(40))), ("40".into(), false, Preview::Site(9)));
        assert_eq!(r(State::Broken("Too big.".into())), ("Red".into(), true, Preview::Site(9)));
        assert_eq!(look(State::Get).preview(), Preview::Door);
    }

    #[test]
    fn a_held_direction_repeats_like_the_menus() {
        let mut h = Held::default();
        let fired = |h: &mut Held, d, n: u32| (0..n).filter(|_| h.press(d)).collect::<Vec<_>>();
        assert_eq!(fired(&mut h, 1, 60), [0, 21, 30, 39, 48, 53, 58]);
        assert_eq!((fired(&mut h, 2, 2), fired(&mut h, 0, 60)), (vec![0], vec![]));
    }

    #[test]
    fn a_new_skin_is_found_by_its_post() {
        let all = [have(FOX, 4, 1, [10, 0]), have(FOX, 5, 2, [20, 0]), have(FOX, 6, 1, [11, 0]), have(MARTH, 5, 1, [12, 0])];
        assert_eq!((arrived(&all, FOX, 1, 5), arrived(&all, FOX, 1, 7), arrived(&all, FOX, 3, 0)), (Some(6), None, None));
    }

    #[test]
    fn a_pick_takes_its_colours_place() {
        // five colours, skins at 5 and 6; skin 6 is colour 2's pick
        let picks = [(2, 6)];
        let walk = |dir| {
            let mut at = 0;
            (0..6).map(|_| { at = step(at, dir, 7, &picks, &mut |_| true); at }).collect::<Vec<_>>()
        };
        assert_eq!(walk(1), [1, 6, 3, 4, 5, 0]);
        assert_eq!(walk(-1), [5, 4, 3, 6, 1, 0]);
        assert_eq!(step(1, 1, 7, &picks, &mut |c| c != 6), 3, "another door wears it");
        assert_eq!(step(2, 1, 7, &picks, &mut |_| true), 3, "the colour under the pick");
        assert_eq!(step(1, 1, 7, &picks, &mut |_| false), 1, "nothing is free");
        assert_eq!(first(7, &[(0, 5)], &mut |_| true), 5);
        // skin 5 is the port's mix, 6 another port's
        let mixes = [(0, 5), (super::super::skins_view::NOWHERE, 6)];
        assert_eq!(([5, 1, 2, 3, 4, 6].map(|at| step(at, 1, 7, &mixes, &mut |_| true)), step(5, -1, 7, &mixes, &mut |_| true)), ([1, 2, 3, 4, 5, 1], 4));
        // taken off: its own colour, unless a pick or another door has it
        assert_eq!((without(3, 7, &picks, &mut |_| true), without(2, 7, &picks, &mut |_| true), without(3, 7, &picks, &mut |c| c != 3)), (3, 0, 0));
    }

    #[test]
    fn no_picks_is_retail() {
        for total in 1..8u8 {
            for at in 0..total {
                assert_eq!(step(at, 1, total, &[], &mut |_| true), (at + 1) % total);
                assert_eq!(step(at, -1, total, &[], &mut |_| true), (at + total - 1) % total);
            }
        }
        let mut asked = vec![];
        assert_eq!(first(5, &[], &mut |c| { asked.push(c); c == 2 }), 2);
        assert_eq!(asked, [0, 1, 2]);
    }

    #[test]
    fn chat_guard_per_port_and_stale_marks_clear() {
        // port 1's list open, marked at t = 1000
        assert!(busy_at(0b10, 1000, 1000, 1));
        assert!(busy_at(0b10, 1000, 1000 + BUSY_STALE_MS, 1));
        assert!(!busy_at(0b10, 1000, 1000, 0), "other ports keep chat");
        // the select stopped refreshing (left it, e.g. a soft reset with a list open): chat is back
        assert!(!busy_at(0b10, 1000, 1001 + BUSY_STALE_MS, 1));
        assert!(!busy_at(0b10, 0, 5, 1), "never marked");
        assert!(!busy_at(0, 1000, 1000, 1));
        assert!(!busy_at(0xFF, 1000, 1000, 9));
        // through the store: marked now, then cleared
        set_busy_ports(0b100);
        assert!(port_busy(2) && !port_busy(0));
        set_busy_ports(0);
        assert!(!port_busy(2));
    }
}
