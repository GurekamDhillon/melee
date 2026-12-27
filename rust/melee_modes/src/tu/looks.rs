//! port: the looks list of the select screens: whose press opens it, its rows, what A does and how the colours step.
//! Pure, unit tested; `mnlooks.rs` draws it, the data comes from [`super::nucleus_page::Host`] and
//! [`super::skins_view`].
use super::nucleus_page::{self, Net, Status};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::OnceLock;

/// `MELEE_LOOKS=1` (off by default; read once).
pub fn enabled() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| std::env::var("MELEE_LOOKS").is_ok_and(|v| v == "1"))
}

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

/// The skins of `fighter`: the installed ones by name, a pack's by colour; then the posts that bring more, then the
/// player's own that failed. `have` is every fighter's, because a post can be for several.
pub fn looks(fighter: u8, worn: u8, have: &[Have], posts: &[nucleus_page::Row], states: &HashMap<i64, Status>, broken: &[(String, String)]) -> Vec<Look> {
    let mut mine: Vec<(String, &Have)> = have.iter().filter(|h| h.fighter == fighter).map(|h| (without_colour(h).into(), h)).collect();
    mine.sort_by_key(|(name, h)| (name.to_lowercase(), h.like, h.costume));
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
    for p in posts.iter().filter(|p| p.fighters & 1 << fighter != 0) {
        let n = p.files.iter().filter(|id| here(id)).count();
        let state = match states.get(&p.id) {
            Some(s) if matches!(s.state, nucleus_page::State::Waiting | nucleus_page::State::Running(_) | nucleus_page::State::Failed) => State::Doing(s.clone()),
            _ if n == p.files.len() => continue,
            Some(s) if s.state == nucleus_page::State::Refused => State::Broken(if s.note.is_empty() { UNUSABLE.into() } else { s.note.clone() }),
            _ if n > 0 => State::Part(n, p.files.len()),
            _ => State::Get,
        };
        out.push(Look { post: p.id, name: p.title.clone(), colour: "", by: p.author.clone(), state, safe: false, pic: p.pic });
    }
    out.extend(broken.iter().map(|(name, why)| Look { post: 0, name: name.clone(), colour: "", by: String::new(), state: State::Broken(why.clone()), safe: false, pic: 0 }));
    out
}

/// An installed skin's name without the colour some installers put behind it, which may be cut off: they keep 23 letters.
fn without_colour(h: &Have) -> &str {
    match h.name.rsplit_once(' ') {
        Some((name, end)) if !name.is_empty() && (end == h.colour || (end, h.colour) == ("Gray", "Grey") || h.name.len() == 23 && h.colour.starts_with(end)) => name,
        _ => &h.name,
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

/// A held direction as the game's menus repeat it (`gm_1A36.rs` `fn_801A396C`).
#[derive(Clone, Copy, Default)]
pub struct Held {
    dirs: u32,
    frames: u32,
    wait: u32,
}

impl Held {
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
}

pub struct Room {
    pub online: bool,
    pub teams: bool,
    pub locked: bool,
}

const UNUSABLE: &str = "The game can't use it.";
const OFFLINE: &str = "Install skins from an offline menu.";
const TEAMS: &str = "Team colors are on.";

/// `free`: no other door wears that costume.
pub fn on_a(l: &Look, room: &Room, free: &dyn Fn(u8) -> bool) -> Act {
    let no = |why: &str| Act::Refuse(why.into());
    if room.locked {
        return no("You're locked in.");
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

/// The line under the list: what the selected skin is, and what A does.
pub fn line(l: &Look, room: &Room) -> String {
    let mark = if l.safe { "ONLINE SAFE" } else { "OFFLINE ONLY" };
    let by = if l.by.is_empty() { String::new() } else { format!("by {}", nucleus_page::fit(&l.by, 20)) };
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

/// A page of the list, all that the select knows of it. Its rows' meaning stays in here.
pub enum Page {
    Skins(Vec<Look>),
}

pub enum Key {
    A,
    Left,
    Right,
}

impl Page {
    pub fn len(&self) -> usize {
        let Page::Skins(l) = self;
        l.len()
    }

    pub fn row(&self, i: usize) -> Row {
        let Page::Skins(l) = self;
        l[i].row()
    }

    pub fn preview(&self, i: usize) -> Preview {
        let Page::Skins(l) = self;
        l.get(i).map_or(Preview::Door, Look::preview)
    }

    /// The line under the list.
    pub fn line(&self, i: usize, room: &Room, net: Net) -> String {
        let Page::Skins(l) = self;
        l.get(i).map_or(empty(net).into(), |l| line(l, room))
    }

    pub fn press(&self, key: Key, i: usize, room: &Room, free: &dyn Fn(u8) -> bool) -> Act {
        let Page::Skins(l) = self;
        match key {
            Key::A => l.get(i).map_or(Act::Refuse(String::new()), |l| on_a(l, room, free)),
            Key::Left => Act::Move(-(LINES as isize)),
            Key::Right => Act::Move(LINES as isize),
        }
    }

    /// Where the cursor starts: on what the door wears.
    pub fn start(&self) -> usize {
        let Page::Skins(l) = self;
        l.iter().position(|l| matches!(l.state, State::Worn(_))).unwrap_or(0)
    }

    /// Where it goes from row `i` when the page was built again as `now`.
    pub fn follow(&self, i: usize, now: &Page) -> usize {
        let (Page::Skins(was), Page::Skins(now)) = (self, now);
        let Some(w) = was.get(i) else { return i };
        // a post that is only partly here has rows of both kinds
        now.iter().position(|l| w.is(l) && l.costume() == w.costume()).or_else(|| now.iter().position(|l| w.is(l))).unwrap_or(i)
    }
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
    fn press(x: f32, y: f32) -> Press {
        Press { hand: (x, y), own: 0, taken: false, age: 60, locked: false }
    }

    #[test]
    fn whose_portrait_opens() {
        let d = [door(0, 0, true), door(1, 0, true), door(2, 1, true), door(3, 3, false)];
        assert_eq!(portrait_door(&press(-26.0, -12.0), &d), Some(0));
        assert_eq!(portrait_door(&press(-11.0, -12.0), &d), None, "another human's");
        assert_eq!(portrait_door(&press(4.0, -12.0), &d), Some(2), "a CPU's");
        assert_eq!(portrait_door(&press(19.0, -12.0), &d), None, "a closed door");
    }

    #[test]
    fn what_stops_it() {
        let d = [door(0, 0, true)];
        let at = |f: fn(&mut Press)| {
            let mut p = press(-26.0, -12.0);
            f(&mut p);
            portrait_door(&p, &d)
        };
        assert_eq!(at(|p| p.taken = true), None, "a spot, the name list or a coin had the press");
        assert_eq!(at(|p| p.age = 29), None, "the entry delay");
        assert_eq!(at(|p| p.age = 30), Some(0));
        assert_eq!(at(|p| p.locked = true), None);
        assert_eq!(portrait_door(&press(-26.0, -12.0), &[door(0, 0, false)]), None, "no fighter");
        // the HMN/CPU spot (y -4.6 to 0.2) and the team spot (y -5.8 to -1.0) end above the portrait
        for y in [0.1, -2.2, -3.4, -4.6, -5.7] {
            assert_eq!(portrait_door(&press(-26.0, y), &d), None, "{y}");
        }
    }

    const FOX: u8 = 1;
    const MARTH: u8 = 18;
    fn have(fighter: u8, costume: u8, post: i64, files: [i64; 2]) -> Have {
        Have { fighter, costume, name: format!("Skin {costume}"), like: 2, colour: "Blue", safe: true, post, files }
    }
    fn post(id: i64, fighters: &[u8], files: &[i64]) -> Row {
        Row { id, title: format!("Post {id}"), author: "Ann".into(), pic: id as u32, fighters: fighters.iter().map(|f| 1 << f).sum(), files: files.into(), ..Row::default() }
    }
    fn doing(id: i64, state: S) -> HashMap<i64, Status> {
        HashMap::from([(id, Status { state, note: String::new() })])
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
                assert_eq!((l.len(), &l[n - 1].state), (n, &State::Doing(Status { state: s, note: String::new() })));
            }
        }
        // on the disk but off, or refused by the game
        for (s, want) in [(S::Off, State::Get), (S::OnNext, State::Get), (S::Refused, State::Broken(UNUSABLE.into()))] {
            assert_eq!(looks(FOX, 0, &[], &[post(1, &[FOX], &[10])], &doing(1, s), &[])[0].state, want);
        }
    }

    const ROOM: Room = Room { online: false, teams: false, locked: false };
    fn look(state: State) -> Look {
        Look { post: 1, name: "Neon".into(), colour: "Red", by: "Ann".into(), state, safe: true, pic: 0 }
    }
    fn busy(state: S) -> State {
        State::Doing(Status { state, note: String::new() })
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
    fn a_name_loses_its_colour() {
        let n = |name: &str, colour| without_colour(&Have { name: name.into(), colour, ..have(FOX, 4, 0, [0, 0]) }).to_string();
        assert_eq!(n("Monochrome Animelee Lav", "Lavender"), "Monochrome Animelee");
        assert_eq!((n("Suit Gray", "Grey"), n("Plan B", "Blue"), n("Red", "Red")), ("Suit".into(), "Plan B".into(), "Red".into()));
    }

    /// Left and right go a screen, the way they point.
    #[test]
    fn the_sides_go_a_screen() {
        let p = Page::Skins(Vec::new());
        assert_eq!((p.press(Key::Left, 0, &ROOM, &|_| true), p.press(Key::Right, 0, &ROOM, &|_| true)), (Act::Move(-5), Act::Move(5)));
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
