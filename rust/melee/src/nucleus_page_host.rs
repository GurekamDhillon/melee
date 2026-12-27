//! The host behind the Nucleus menu page (`melee_modes::tu::nucleus_page`): its questions go to the mod catalogue engine
//! (`nucleus::Engine`), the rows and pictures come back. The Z panel (the wasm browser mod) uses the same engine.
//!
//! The page calls its `Host` from inside the game's frame, where the engine is out of reach, so both sides meet in a
//! small mailbox: the page writes what it asks and takes what is there, and `tick`, `offer_view` and `offer_pic` do the
//! rest from `browser_tick`. All of it runs on the game thread, and nothing waits for a worker.
use crate::nucleus::{catalog, Engine, View};
use melee_modes::tu::looks;
use melee_modes::tu::nucleus_page::{self, Act, Feed, Host, Net, PageQuery, Row, Sort, Tab};
use std::sync::Arc;

/// On the system heap: a rollback load must not rewind it (`melee_engine::arena::SysStatic`).
static MAIL: melee_engine::arena::SysStatic<Mailbox> = melee_engine::arena::SysStatic::new(Mailbox::default);

/// Give the page and the select's looks lists their host, once, before the game boots.
pub fn init() {
    unsafe {
        melee_modes::tu::skins_view::ROWS = Some(installed);
        // the lists' texts share the selects' small text heap
        melee_runtime::tu::sislib::HSD_SISLIB_POOL_SCALE *= 2;
    }
    nucleus_page::set_host(Host {
        open: |q| MAIL.with(|m| m.open(q)),
        close: || MAIL.with(|m| m.close()),
        ask: |q| MAIL.with(|m| m.ask(q)),
        feed: || MAIL.with(|m| m.feed()),
        want: |k| MAIL.with(|m| m.want(k)),
        pic: || MAIL.with(|m| m.pic()),
        act: |a| MAIL.with(|m| m.acts.push(a)),
        stages: crate::stage_looks::list,
        parts: crate::stage_looks::parts,
        turn: crate::stage_looks::turn_look,
    });
}

/// Every skin in the game, for the looks lists.
fn installed() -> Vec<looks::Have> {
    use melee_engine::skins_host::{ck_to_fk, SkinRowsCK};
    let have = |fighter: i32, r: melee_engine::skins_host::SkinRow| looks::Have {
        fighter: fighter as u8,
        costume: r.costume,
        name: r.name,
        like: r.like.clamp(0, 255) as u8,
        colour: catalog::colour_word(fighter as usize, r.like.max(0) as usize),
        safe: r.shareable,
        post: r.source.map_or(0, |s| s.nucleus_mod),
        files: r.source.map_or([0; 2], |s| [s.nucleus_file, s.partner.map_or(0, |p| p.nucleus_file)]),
    };
    (0..melee_types::CKind_Playable_Count as i32).flat_map(|ck| SkinRowsCK(ck).into_iter().map(move |r| have(ck_to_fk(ck), r))).collect()
}

/// The page is open, or has been this run.
pub fn wants_engine() -> bool {
    MAIL.with(|m| m.used)
}

/// Pass on what the browser in front asks. `covered`: the panel is open over whatever else is there; `panel`: its mod
/// is loaded.
pub fn tick(e: &mut Engine, turns: &mut Turns, covered: bool, panel: bool) {
    MAIL.with(|m| {
        m.waited = m.waited.map(|n| n + 1);
        m.pass_acts(e);
        turns.tick(e, m, covered, panel)
    });
}

/// For the perf log: how many frames the page's last question took, once per answer.
pub fn take_wait() -> Option<u32> {
    MAIL.with(|m| m.took.take())
}

/// There is no engine, because the player is online.
pub fn no_engine() {
    MAIL.with(|m| m.no_engine());
}

pub fn offer_view(v: &View) {
    MAIL.with(|m| m.offer_view(v));
}

pub fn offer_pic(key: u32, px: &Arc<Vec<u8>>) {
    MAIL.with(|m| m.offer_pic(key, px));
}

#[derive(Default)]
struct Mailbox {
    is_open: bool,
    used: bool,
    query: PageQuery,
    /// Still to be passed on: the question, and that the page opened.
    asking: bool,
    opening: bool,
    feed: Option<Feed>,
    /// What the page was last given for `query`.
    given: Option<Feed>,
    /// Presses still to be passed on, also after the page closed.
    acts: Vec<Act>,
    /// Ticks since the question, until its first real answer is taken; then that number, for the perf log.
    waited: Option<u32>,
    took: Option<u32>,
    /// The pictures still to come, and those that did.
    want: Vec<u32>,
    pics: Vec<(u32, Arc<Vec<u8>>)>,
}

impl Mailbox {
    fn open(&mut self, q: &PageQuery) {
        (self.is_open, self.used, self.opening) = (true, true, true);
        self.want(&[]);
        self.ask(q);
    }

    fn close(&mut self) {
        *self = Mailbox { used: self.used, acts: std::mem::take(&mut self.acts), ..Mailbox::default() };
    }

    fn ask(&mut self, q: &PageQuery) {
        self.query = q.clone();
        self.asking = true;
        (self.feed, self.given) = (None, None);
        self.waited = Some(0);
    }

    fn feed(&mut self) -> Option<Feed> {
        let f = self.feed.take()?;
        if f.net != Net::Loading {
            self.took = self.waited.take().or(self.took);
        }
        Some(f)
    }

    /// All the pictures the page still lacks; 0 is none.
    fn want(&mut self, keys: &[u32]) {
        self.pics.retain(|p| keys.contains(&p.0));
        self.want = keys.iter().copied().filter(|k| *k != 0 && !self.pics.iter().any(|p| p.0 == *k)).collect();
    }

    fn pic(&mut self) -> Option<(u32, Arc<Vec<u8>>)> {
        self.pics.pop()
    }

    fn pass_acts(&mut self, e: &mut Engine) {
        while self.acts.first().is_some_and(|a| e.act(*a)) {
            self.acts.remove(0);
        }
    }

    /// What does not get through is passed on at the next tick.
    fn tick(&mut self, e: &mut Engine) {
        if self.opening && e.open() {
            self.opening = false;
        }
        if self.asking && e.try_search(&to_engine(&self.query)) {
            self.asking = false;
            e.resend();
        }
        e.want_pics(&self.want);
    }

    /// Say so once per question, which stays to be asked.
    fn no_engine(&mut self) {
        self.acts.clear();
        if self.is_open && self.given.is_none() {
            let f = Feed { query: Some(self.query.clone()), net: Net::Online, ..Feed::default() };
            self.given = Some(f.clone());
            self.feed = Some(f);
        }
    }

    fn offer_view(&mut self, v: &View) {
        if !self.is_open || v.query != to_engine(&self.query) {
            return;
        }
        // the page takes an answer only to its own words, unused fighter filter and all
        let f = Feed { query: Some(self.query.clone()), rows: v.all.clone(), net: net_of(v), states: v.states.clone() };
        if self.given.as_ref().is_some_and(|g| Arc::ptr_eq(&g.rows, &f.rows) && g.states == f.states && g.net == f.net) {
            return;
        }
        self.given = Some(f.clone());
        self.feed = Some(f);
    }

    fn offer_pic(&mut self, key: u32, px: &Arc<Vec<u8>>) {
        if let Some(at) = self.want.iter().position(|k| *k == key) {
            self.want.swap_remove(at);
            self.pics.push((key, px.clone()));
        }
    }
}

/// The engine answers one question at a time, and two browsers ask: the panel when it is open or the page is not, else
/// the page. Whichever comes to the front asks again.
#[derive(Default)]
pub struct Turns {
    page_front: bool,
    /// The panel's last question, and that it is still to be passed on.
    panel: catalog::Query,
    asking: bool,
}

impl Turns {
    pub fn ask_panel(&mut self, q: catalog::Query) {
        self.panel = q;
        self.asking = true;
    }

    /// The page is what the player sees.
    pub fn page_front(&self) -> bool {
        self.page_front
    }

    /// Whether these results are for the panel.
    pub fn panel_shows(&self, v: &View) -> bool {
        v.query == self.panel
    }

    fn tick(&mut self, e: &mut Engine, page: &mut Mailbox, covered: bool, panel: bool) {
        let front = page.is_open && !covered;
        if front != self.page_front {
            self.page_front = front;
            if front {
                page.asking = true;
            } else {
                self.asking = panel;
            }
        }
        if front {
            page.tick(e);
        } else if self.asking && e.try_search(&self.panel) {
            self.asking = false;
            e.resend();
        }
    }
}

fn to_engine(q: &PageQuery) -> catalog::Query {
    catalog::Query {
        text: q.text.clone(),
        tab: match q.tab {
            Tab::All => None,
            Tab::Fighters => Some(catalog::TAB_COSTUMES),
            Tab::Stages => Some(catalog::TAB_STAGES),
            Tab::Effects => Some(catalog::TAB_EFFECTS),
            Tab::Menus => Some(catalog::TAB_MENUS),
            Tab::Music => Some(catalog::TAB_AUDIO),
            Tab::Installed => Some(catalog::TAB_INSTALLED),
        },
        fighter: q.used_fighter().map(usize::from),
        sort: match q.sort {
            Sort::Updated => catalog::SORT_UPDATED,
            Sort::Newest => catalog::SORT_NEWEST,
            Sort::Downloads => catalog::SORT_DOWNLOADS,
            Sort::Likes => catalog::SORT_LIKES,
            Sort::Title => catalog::SORT_TITLE,
        },
        installable_only: q.used_can_install(),
    }
}

fn net_of(v: &View) -> Net {
    if v.sync_failed {
        Net::Unreachable
    } else if !v.loaded || (v.all.is_empty() && v.syncing) {
        Net::Loading
    } else {
        Net::Ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nucleus::test_mod;

    const SORTS: [Sort; 5] = [Sort::Updated, Sort::Newest, Sort::Downloads, Sort::Likes, Sort::Title];
    const FOX: &str = r#"{"id":1,"filename":"PlFxNr.dat","file_type":"character_dat","character":"Fox"}"#;

    fn engine() -> Engine {
        Engine::for_test(&[test_mod(1, "costume", "Red Fox", FOX), test_mod(2, "costume", "Blue Fox", FOX), test_mod(3, "effects", "Sparks", "")])
    }
    fn text(t: &str) -> PageQuery {
        PageQuery { text: t.into(), ..PageQuery::default() }
    }
    /// One game tick: the browser's order, with the view thread run in between. The panel's results if it got any.
    fn turn(e: &mut Engine, b: &mut Mailbox, s: &mut Turns, covered: bool) -> Option<usize> {
        s.tick(e, b, covered, true);
        e.built();
        for (k, px) in e.ready_pics(2) {
            b.offer_pic(k, &px);
        }
        let v = e.view()?;
        b.offer_view(&v);
        s.panel_shows(&v).then_some(v.results.len())
    }

    #[test]
    fn queries_reach_the_engine() {
        let tabs = nucleus_page::TABS.map(|t| to_engine(&PageQuery { tab: t.0, ..Default::default() }).tab);
        assert_eq!(tabs, [None, Some(catalog::TAB_COSTUMES), Some(catalog::TAB_STAGES), Some(catalog::TAB_EFFECTS), Some(catalog::TAB_MENUS), Some(catalog::TAB_AUDIO), Some(catalog::TAB_INSTALLED)]);
        let sorts = SORTS.map(|sort| to_engine(&PageQuery { sort, ..Default::default() }).sort);
        assert_eq!(sorts, [catalog::SORT_UPDATED, catalog::SORT_NEWEST, catalog::SORT_DOWNLOADS, catalog::SORT_LIKES, catalog::SORT_TITLE]);
        for (tab, fighter) in [(Tab::All, Some(26)), (Tab::Stages, None)] {
            let q = to_engine(&PageQuery { tab, fighter: Some(26), text: "red fox".into(), can_install: true, ..Default::default() });
            assert_eq!((q.fighter, q.text.as_str(), q.installable_only), (fighter, "red fox", true));
        }
    }

    #[test]
    fn fighter_labels_agree() {
        assert_eq!(nucleus_page::FIGHTERS.to_vec(), catalog::FIGHTERS.iter().map(|f| f.label).collect::<Vec<_>>());
    }

    #[test]
    fn net_states() {
        let mut v = engine().view().unwrap();
        let mut net = |failed, loaded, rows: usize, syncing| {
            (v.sync_failed, v.loaded, v.syncing) = (failed, loaded, syncing);
            v.all = std::sync::Arc::new(vec![Row::default(); rows]);
            net_of(&v)
        };
        assert!(net(true, false, 0, true) == Net::Unreachable && net(true, true, 3, true) == Net::Unreachable);
        assert!(net(false, false, 0, false) == Net::Loading && net(false, false, 3, false) == Net::Loading);
        assert!(net(false, true, 0, true) == Net::Loading);
        assert!(net(false, true, 0, false) == Net::Ready && net(false, true, 3, true) == Net::Ready);
    }

    /// The fighter filter means nothing to stages, but the page only takes an answer to its own words.
    #[test]
    fn the_query_is_echoed_as_asked() {
        let (mut e, mut b, mut s) = (engine(), Mailbox::default(), Turns::default());
        let q = PageQuery { tab: Tab::Stages, fighter: Some(1), ..PageQuery::default() };
        b.open(&q);
        turn(&mut e, &mut b, &mut s, false);
        assert_eq!(b.feed().unwrap().query, Some(q));
        assert!(b.feed().is_none(), "handed out once");
        e.resend();
        turn(&mut e, &mut b, &mut s, false);
        assert!(b.feed().is_none(), "nothing changed");
    }

    #[test]
    fn opening_again_on_the_same_question_answers() {
        let (mut e, mut b, mut s) = (engine(), Mailbox::default(), Turns::default());
        for _ in 0..2 {
            b.open(&PageQuery::default());
            turn(&mut e, &mut b, &mut s, false);
            assert_eq!(b.feed().unwrap().rows.len(), 3);
            b.close();
            turn(&mut e, &mut b, &mut s, false);
        }
    }

    /// A press just before B still counts, and the states come with the next answer.
    #[test]
    fn a_press_is_passed_on() {
        let (mut e, mut b, mut s) = (engine(), Mailbox::default(), Turns::default());
        b.open(&PageQuery::default());
        turn(&mut e, &mut b, &mut s, false);
        assert!(b.feed().unwrap().states.is_empty());
        b.acts.push(Act::Press(1));
        b.close();
        b.open(&PageQuery::default());
        b.pass_acts(&mut e);
        turn(&mut e, &mut b, &mut s, false);
        assert_eq!(b.feed().unwrap().states[&1].state, nucleus_page::State::Waiting);
    }

    /// No engine (the page was opened online): the page says so instead of loading forever, and the rows still come later.
    #[test]
    fn without_an_engine_the_page_is_told() {
        let (mut e, mut b, mut s) = (engine(), Mailbox::default(), Turns::default());
        b.no_engine();
        assert!(b.feed().is_none(), "not open");
        b.open(&PageQuery::default());
        b.no_engine();
        let f = b.feed().unwrap();
        assert!(f.net == Net::Online && f.query == Some(PageQuery::default()));
        b.no_engine();
        assert!(b.feed().is_none(), "told once");
        turn(&mut e, &mut b, &mut s, false);
        assert_eq!(b.feed().unwrap().rows.len(), 3);
    }

    /// One engine question, two browsers: whoever is in front asks again, and neither sees the other's answers.
    #[test]
    fn page_and_panel_share_the_engine() {
        let (mut e, mut b, mut s) = (engine(), Mailbox::default(), Turns::default());
        s.ask_panel(catalog::Query { text: "red".into(), ..Default::default() });
        assert_eq!(turn(&mut e, &mut b, &mut s, false), Some(1));
        // the page opens on everything: the panel keeps its list
        b.open(&PageQuery::default());
        assert_eq!(turn(&mut e, &mut b, &mut s, false), None);
        assert_eq!(b.feed().unwrap().rows.len(), 3);
        // the panel opens over the page, and gets its own question back without asking
        assert_eq!(turn(&mut e, &mut b, &mut s, true), Some(1));
        assert!(b.feed().is_none());
        s.ask_panel(catalog::Query { text: "blue".into(), ..Default::default() });
        assert_eq!(turn(&mut e, &mut b, &mut s, true), Some(1));
        // the panel closes: the page asks again
        assert_eq!(turn(&mut e, &mut b, &mut s, false), None);
        assert_eq!(b.feed().unwrap().rows.len(), 3);
        // the page closes: the panel's question is back
        b.close();
        assert_eq!(turn(&mut e, &mut b, &mut s, false), Some(1));
        assert!(b.feed().is_none());
    }

    #[test]
    fn a_late_answer_waits_for_its_question() {
        let (mut e, mut b, mut s) = (engine(), Mailbox::default(), Turns::default());
        b.open(&PageQuery::default());
        turn(&mut e, &mut b, &mut s, false);
        let old = {
            e.resend();
            e.view().unwrap()
        };
        b.feed();
        b.ask(&text("red"));
        b.offer_view(&old);
        assert!(b.feed().is_none());
        turn(&mut e, &mut b, &mut s, false);
        assert_eq!(b.feed().unwrap().rows.len(), 1);
    }

    /// One picture handed out once reaches both browsers, and is asked for only until it is here.
    #[test]
    fn a_picture_is_wanted_until_it_arrives() {
        let (mut e, mut b, mut s) = (engine(), Mailbox::default(), Turns::default());
        b.open(&PageQuery::default());
        turn(&mut e, &mut b, &mut s, false);
        let key = b.feed().unwrap().rows[0].pic;
        b.want(&[key]);
        turn(&mut e, &mut b, &mut s, false);
        assert!(b.pic().is_none());
        e.has_pic(key);
        turn(&mut e, &mut b, &mut s, false);
        assert_eq!(b.pic().unwrap().0, key);
        turn(&mut e, &mut b, &mut s, false);
        assert!(b.pic().is_none() && e.ready_pics(2).is_empty());
        // the page threw its copy away and asks again; another picture is not for it
        b.want(&[key]);
        b.offer_pic(key ^ 1, &Default::default());
        turn(&mut e, &mut b, &mut s, false);
        assert_eq!(b.pic().unwrap().0, key);
        b.want(&[0]);
        b.offer_pic(key, &Default::default());
        assert!(b.pic().is_none());
    }

    /// Four lists, a picture each: all of them come, except one nobody wants any more.
    #[test]
    fn four_pictures_at_once() {
        let (mut e, mut b, mut s) = (engine(), Mailbox::default(), Turns::default());
        e.add_mods(&(4..=8).map(|i| test_mod(i, "costume", "Fox", FOX)).collect::<Vec<_>>());
        b.open(&PageQuery::default());
        turn(&mut e, &mut b, &mut s, false);
        let keys: Vec<u32> = b.feed().unwrap().rows.iter().map(|r| r.pic).collect();
        b.want(&keys[..4]);
        turn(&mut e, &mut b, &mut s, false);
        keys[..4].iter().for_each(|k| e.has_pic(*k));
        turn(&mut e, &mut b, &mut s, false);
        b.want(&keys[1..5]); // the first list moved on
        turn(&mut e, &mut b, &mut s, false);
        let mut got: Vec<u32> = std::iter::from_fn(|| b.pic()).map(|p| p.0).collect();
        got.sort();
        let mut want = keys[1..4].to_vec();
        want.sort();
        assert_eq!(got, want);
    }
}
