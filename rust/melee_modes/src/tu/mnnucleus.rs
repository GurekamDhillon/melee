//! port: the Nucleus mod list page on the main menu (`MELEE_NUCLEUS_PAGE=1`): the menu glue around `nucleus_page.rs`.
//!
//! The life cycle is Event Match's (mnevent.rs), with our own copies of its settings: a think object that waits out the
//! entry delay and then builds the page, a model that enters, idles and leaves when `cur_menu` changes. The menu's own
//! panel (title tab, outline, description bar) stays in the scene; while the page is up it plays Event Match's windows
//! with our title and without Event Match's table (see [`panel_before`] and [`panel_after`]).
//! On screen: the table (menu_list.rs), the card, which hangs in the table's tree, and SIS texts in the disc's font.
//! Y opens the Sort and filter page (mnnucleus_options.rs), Z the search keyboard (mnnucleus_search.rs), A on a mod that
//! adds a mode the choice what to do with it (`CHOICE`). The list's objects go, its [`Page`] stays in `AWAY` and the host
//! stays open until [`reopen`].
#![allow(non_snake_case, non_upper_case_globals, static_mut_refs, clippy::missing_safety_doc)]

use super::gm_1A36::gm_GetButtonsTriggered;
use super::hsd::{sfxBack, sfxForward, sfxMove};
use super::menu_list::{List, ListRow};
use super::menu_parts::{desc_at, drop_left, gobj_free, gobj_new, i4, joint_no, places, proc_new, put, show, swap_proc, text, texts_free, width, Bar, Left, Picture, CREAM, DIM, GOLD, Z};
use super::menu_rows::NUCLEUS_SEL;
use super::mnevent::ext::{lbAudioAx_80024030, mn_80229624, mn_80229894, mn_8022EC18, mn_8022ED6C, HSD_GObjFree, HSD_JObjLoadJoint};
use super::mnmain::{mn_804A04F0, mn_804D6BC8, MenMainPanel_Top};
use super::mnnamenew::ext::HSD_JObjAddChild;
use super::mnrows::{self, Head, Line, Screen, Then, MENU_KIND_ROWS};
use super::nucleus_card::{card_image, card_joint, card_joint_shape, first_tobj, set_card_image, Shape};
use super::nucleus_page::{drawable, fit, host, rgba_to_gx, Act, Feed, Host, Net, Page, PageQuery, State, Tab, PIC_H, PIC_W, TABS};
use core::ptr::{addr_of, addr_of_mut, null_mut};
use core::sync::atomic::{AtomicBool, Ordering};
use melee_runtime::tu::hsd_3A64::{HSD_SisLib_803A6B98, HSD_SisLib_803A74F0};
use melee_types::*;
use std::sync::Arc;
use std::vec::Vec;

/// The page's `cur_menu`: a kind the retail menu never enters (row 10 of `mn_803EB6B0` is empty).
pub const MENU_KIND_NUCLEUS: u8 = 10;
/// The replay list's, empty as well.
const MENU_KIND_REPLAYS: u8 = 14;
/// The name-entry keyboard's own, while the search has it.
const MENU_KIND_NAMES: u8 = 0x12;

// Event Match's animation settings (mnEvent_803EF740, 74C, 758): our copies
static mut ENTER: AnimLoopSettings = AnimLoopSettings { start_frame: 0.0, end_frame: 0.0, loop_frame: -0.1 };
static mut LEAVE: AnimLoopSettings = AnimLoopSettings { start_frame: 0.0, end_frame: 0.0, loop_frame: -0.1 };
static mut IDLE: AnimLoopSettings = AnimLoopSettings { start_frame: 0.0, end_frame: 199.0, loop_frame: 0.0 };

// ---- layout, in menu units (y up; SIS texts take -y). All of it is on Event Match's z 17 plane.
/// The table: Event Match's height, narrower.
pub(super) const TABLE: [f32; 4] = [-12.45, -5.89, 4.0, 6.12];
const CARD_X: f32 = 8.75;
const CARD_Y: f32 = 0.1;
/// In front of the panel's glass, or the card's far edge dips behind it.
const CARD_Z: f32 = Z + 1.0;
/// The picture is 16 x 10 units in the mesh and 4:3 on screen.
const CARD_SCALE: Vec3 = Vec3 { x: 0.405, y: 0.486, z: 0.405 };
const CARD_TILT: f32 = -0.12;
/// A new picture turns in from here.
const CARD_TURN: f32 = -1.1;
/// How far left it stands while turned: its near edge would cross the panel's inner frame.
const CARD_ASIDE: f32 = 1.2;
pub(super) const TABS_Y: f32 = 7.35;
pub(super) const TABS_X: f32 = -11.1;
pub(super) const COUNT_X: f32 = 11.2;
pub(super) const TABS_FONT: f32 = 0.0212;
/// The active filters: up to three lines over the card.
const FILTERS_Y: f32 = 5.75;
const FILTERS_MAX: usize = 20;
/// How to reach the two pages: two lines under the card.
const HINT_X: f32 = 5.3;
const HINT_Y: f32 = -4.1;
const HINT_STEP: f32 = 0.95;
/// Small enough to end clear of the panel's inner frame, which slants in here.
const HINT_FONT: f32 = 0.0205;
const HINTS: [&str; 2] = ["Y: Sort and filter", "Z: Search"];
/// How long the page waits before it says "Loading mods...".
const WAIT_FRAMES: u32 = 20;
/// `gm_GetButtonsTriggered`'s Z (the menu's own input bits have none).
const PAD_TRIGGER_Z: u64 = 0x10;

// ---- the page's objects

/// Our GObjs still alive, by role. Each one's own destructor clears its slot, so a slot is empty only when the engine
/// has really destroyed the object (a GObj freed from its own proc goes a little later).
static mut GOBJS: [*mut HSD_GObj; 3] = [null_mut(); 3];
const THINK: usize = 0;
/// The table's two (see `List::build`).
const MODEL: usize = 1;
const PLATES: usize = 2;

#[derive(Default)]
struct Texts {
    tabs: *mut HSD_Text,
    count: *mut HSD_Text,
    filters: *mut HSD_Text,
    hints: *mut HSD_Text,
}

/// What the texts read now, so only a change is written.
#[derive(Default)]
struct Shown {
    tab: Option<Tab>,
    count: String,
    filters: [String; 3],
}

struct View {
    page: Page,
    host: Option<&'static Host>,
    /// The entry delay left.
    delay: u8,
    /// None: the page is not built yet.
    list: Option<List>,
    texts: Texts,
    bar: Bar,
    shown: Shown,
    /// The page may read differently than the texts do. Set by whatever changes `page`.
    dirty: bool,
    /// Frames without an answer.
    waited: u32,
    /// The picture asked for, and whether the card shows it.
    want: u32,
    lit: bool,
    pics: [Picture; 2],
    next_pic: usize,
    neutral: *mut HSD_ImageDesc,
    /// The card's turn while a new picture comes in.
    turn: f32,
    left: Option<Left>,
}

static mut VIEW: Option<View> = None;
/// From the page's opening until the main menu takes input again, whichever of its screens is up.
static UP: AtomicBool = AtomicBool::new(false);
/// The filters last used, kept until the game closes.
static mut LAST: Option<PageQuery> = None;
/// The list, while one of its own pages has the screen; the host is still open.
static mut AWAY: Option<Page> = None;

// ---- open, leave

/// The main menu's NUCLEUS row was picked. The caller frees its own think object, as for any page.
pub unsafe fn open() -> bool {
    finish_now();
    UP.store(true, Ordering::Relaxed);
    let page = Page::new(LAST.clone().unwrap_or_default());
    if let Some(h) = host() {
        (h.open)(&page.query);
    }
    start(page, 0x14);
    eprintln!("nucleus page: open");
    true
}

/// Back from one of the list's own pages, which frees its own objects. The list is as it was left; another question is
/// asked, once. `delay`: the frames the page in front needs to go.
pub unsafe fn reopen(q: PageQuery, delay: u8) {
    let mut page = AWAY.take().unwrap_or_else(|| Page::new(q.clone()));
    let asks = q != page.query;
    page.set_query(q);
    if let Some(h) = host().filter(|_| asks) {
        (h.ask)(&page.query);
    }
    close_now();
    start(page, delay);
    let q = &VIEW.as_ref().unwrap().page.query;
    eprintln!("nucleus page: back, sort {:?}, fighter {:?}, can install {}, text {:?}, asked {asks}", q.sort, q.fighter, q.can_install, q.text);
}

unsafe fn start(page: Page, delay: u8) {
    mn_804D6BC8.cooldown = 5;
    mn_804A04F0.prev_menu = mn_804A04F0.cur_menu;
    mn_804A04F0.cur_menu = MENU_KIND_NUCLEUS as _;
    mn_804A04F0.hovered_selection = 0;
    mn_804A04F0.entering_menu = 1;
    let mut v = View {
        page,
        host: host(),
        delay,
        list: None,
        texts: Texts::default(),
        bar: Bar::new(),
        shown: Shown::default(),
        dirty: true,
        waited: 0,
        want: 0,
        lit: false,
        pics: [Picture::new(PIC_W, PIC_H, 6), Picture::new(PIC_W, PIC_H, 6)],
        next_pic: 0,
        neutral: null_mut(),
        turn: 0.0,
        left: None,
    };
    v.no_host();
    VIEW = Some(v);
    proc_new(gobj_new(addr_of_mut!(GOBJS[THINK]), 0, 1), think);
}

/// Free the texts and tell the host, once: on B, and when the scene ends under the page. `away`: one of the page's own
/// pages opens; the list is kept for [`reopen`], and the host goes on.
unsafe fn leave(away: bool) {
    let Some(v) = VIEW.as_mut().filter(|v| v.left.is_none()) else { return };
    LAST = Some(v.page.query.clone());
    if away {
        // the next page's objects are on screen before the engine has destroyed these
        for g in [GOBJS[MODEL], GOBJS[PLATES]].into_iter().filter(|g| !g.is_null()) {
            show((*g).hsd_obj.cast(), false);
        }
        AWAY = Some(core::mem::replace(&mut v.page, Page::new(PageQuery::default())));
    } else if let Some(h) = v.host {
        (h.close)();
    }
    let t = core::mem::take(&mut v.texts);
    let rest = texts_free(&[t.tabs, t.count, t.filters, t.hints, v.bar.title, v.bar.status]);
    v.left = Some(Left { texts: v.list.as_mut().map_or(0, |l| l.free()) + rest, frames: 0 });
}

/// The page or one of its own pages has the menu, and Z.
pub fn up() -> bool {
    UP.load(Ordering::Relaxed)
}

/// Once a frame from the menu scene: when the engine has destroyed the page's objects, drop the rest and report.
pub unsafe fn tick() {
    if mn_804A04F0.cur_menu as i32 == MENU_KIND_MAIN as i32 && mn_804D6BC8.cooldown == 0 {
        UP.store(false, Ordering::Relaxed);
    }
    mnrows::tick();
    super::mnnucleus_search::tick();
    tick_list(false);
}

unsafe fn tick_list(now: bool) {
    drop_left("nucleus page", &mut VIEW, |v| &mut v.left, &*addr_of!(GOBJS), now);
}

/// The scene is ending, or the page is opened again before the last visit was cleared away: free everything now.
pub unsafe fn finish_now() {
    UP.store(false, Ordering::Relaxed);
    mnrows::finish_now();
    super::mnnucleus_search::finish_now();
    if let Some(h) = AWAY.take().and(host()) {
        (h.close)();
    }
    close_now();
}

/// The list's objects.
unsafe fn close_now() {
    if VIEW.is_none() {
        return;
    }
    leave(false);
    for slot in [THINK, PLATES, MODEL] {
        gobj_free(GOBJS[slot]);
    }
    tick_list(true);
    GOBJS = [null_mut(); 3];
}

// ---- the think object

unsafe extern "C" fn think(gobj: *mut HSD_GObj) {
    let Some(v) = VIEW.as_mut() else { return };
    v.pull();
    v.count_wait();
    if mn_804D6BC8.cooldown != 0 {
        mn_804D6BC8.cooldown -= 1;
        mn_804D6BC8.x2 = 0;
        mn_804D6BC8.x4 = 0;
        if v.list.is_some() {
            v.draw();
        }
        return;
    }
    let pad = mn_80229624(4);
    mn_804A04F0.buttons = pad as u64;
    let on = |b: _MenuInput| pad & b as u32 != 0;
    if on(MenuInput_Back) {
        sfxBack();
        mn_804A04F0.entering_menu = 0;
        leave(false);
        // frees this object
        mn_80229894(0, NUCLEUS_SEL as u16, 3);
        return;
    }
    if v.delay != 0 {
        v.delay -= 1;
        return;
    }
    if v.list.is_none() {
        v.build();
    }
    if pad != 0 {
        v.dirty = true;
    }
    let (sort, search) = (on(MenuInput_YButton), gm_GetButtonsTriggered(4) & PAD_TRIGGER_Z != 0);
    let mode = v.page.choice().filter(|_| on(MenuInput_Confirm));
    if sort || search || mode.is_some() {
        lbAudioAx_80024030(1);
        // A has read the notice, too
        if mode.is_some() { _ = v.page.press() } else { v.page.unask() }
        let q = v.page.query.clone();
        leave(true);
        if sort {
            super::mnnucleus_options::open(&q);
        } else if search {
            super::mnnucleus_search::open(&q);
        } else {
            CHOSEN = mode.unwrap_or_default();
            mnrows::open(&CHOICE, 0, 0);
        }
        HSD_GObjFree(gobj);
        return;
    }
    let pick = |a: _MenuInput, b: _MenuInput| on(b) as i32 - on(a) as i32;
    if on(MenuInput_Confirm) {
        match v.host.and_then(|h| Some((h.act)(v.page.press()?))) {
            Some(()) => sfxForward(),
            None => lbAudioAx_80024030(3),
        }
    } else if on(MenuInput_XButton) {
        match v.host.and_then(|h| Some((h.act)(v.page.remove()?))) {
            Some(()) => sfxBack(),
            None if v.page.asking() => sfxMove(),
            None => lbAudioAx_80024030(3),
        }
    } else if pick(MenuInput_LTrigger, MenuInput_RTrigger) != 0 {
        v.page.turn(pick(MenuInput_LTrigger, MenuInput_RTrigger));
        if let Some(h) = v.host {
            (h.ask)(&v.page.query);
        }
        v.no_host();
        sfxMove();
    } else if match (pick(MenuInput_Up, MenuInput_Down), pick(MenuInput_Left, MenuInput_Right)) {
        (0, 0) => false,
        (0, x) => v.page.jump(x),
        (y, _) => v.page.step(y),
    } {
        sfxMove();
    }
    v.pull_pic();
    v.draw();
}

// ---- the choice

/// The mod it is about.
static mut CHOSEN: i64 = 0;

static CHOICE: Screen = Screen {
    name: "nucleus mode",
    light: NUCLEUS_SEL,
    shown: 4,
    head: || Head::Words(unsafe { AWAY.as_ref() }.and_then(Page::selected).map_or(String::new(), |r| fit(&r.title, 30)), String::new()),
    lines: || Arc::new(unsafe { choices() }.unwrap_or_default()),
    press: |_, line| {
        let act = if line.step { Act::Press } else { Act::Start };
        host().map_or(Then::Refused, |h| { (h.act)(act(unsafe { CHOSEN })); Then::Stay })
    },
    back: Some(|| unsafe { reopen(LAST.clone().unwrap_or_default(), 12) }),
};

/// None: the mod is gone.
unsafe fn choices() -> Option<Vec<Line>> {
    let page = AWAY.as_mut()?;
    if let Some(f) = (host()?.feed)() {
        page.take(f); // what came of a press
    }
    let s = page.status_of(page.selected().filter(|r| r.id == CHOSEN)?)?;
    let line = |label: &str, value: &str, help: &str| {
        let help = if s.note.is_empty() { help.into() } else { drawable(&s.note) };
        Line { key: label.into(), label: label.into(), value: value.into(), step: !value.is_empty(), help, ..Line::default() }
    };
    let closed = super::menu_rows::host().is_some_and(|h| (h.closed)().is_some());
    let on = if matches!(s.state, State::Off | State::OffNext) { "Off" } else { "On" };
    Some(vec![Line { off: closed, ..line("Start", "", "Restarts the game with this mod.") }, line("Use this mod", on, "From the next launch.")])
}

impl View {
    /// Nothing will ever answer: say so instead of "Loading".
    fn no_host(&mut self) {
        if self.host.is_none() {
            self.page.take(Feed { query: Some(self.page.query.clone()), net: Net::Unreachable, ..Feed::default() });
        }
    }

    /// Take the host's rows, if there are new ones.
    fn pull(&mut self) {
        let Some(f) = self.host.and_then(|h| (h.feed)()) else { return };
        self.page.take(f);
        self.dirty = true;
    }

    /// Keeps counting over a category change: a slow site's line does not blink.
    fn count_wait(&mut self) {
        self.waited = if self.page.loading() { self.waited + 1 } else { 0 };
        self.dirty |= self.waited == WAIT_FRAMES;
    }

    /// The card follows the cursor: blank as soon as another picture is wanted, then the picture once it is here.
    unsafe fn pull_pic(&mut self) {
        let Some(h) = self.host else { return };
        let want = self.page.selected().map_or(0, |r| r.pic);
        if want != self.want {
            self.want = want;
            self.lit = false;
            set_card_image(part(PICTURE), self.neutral);
            (h.want)(&[want]);
        }
        if let Some((key, px)) = (h.pic)() {
            if !self.lit && self.page.accepts_pic(key) {
                let p = &mut self.pics[self.next_pic];
                self.next_pic ^= 1;
                p.write(&rgba_to_gx(&px, PIC_W, PIC_H));
                set_card_image(part(PICTURE), p.desc());
                self.lit = true;
                self.turn = CARD_TURN;
            }
        }
    }

    unsafe fn build(&mut self) {
        self.list = Some(List::build(addr_of_mut!(GOBJS[MODEL]), TABLE));
        proc_new(GOBJS[MODEL], model_enter);
        HSD_JObjAddChild((*GOBJS[PLATES]).hsd_obj.cast(), HSD_JObjLoadJoint(card()));
        self.neutral = card_image(part(PICTURE));
        let t = &mut self.texts;
        let y = -TABS_Y - 16.0 * TABS_FONT;
        t.tabs = text(TABS_X, y, TABS_FONT, DIM);
        for (x, (_, name)) in tab_places().into_iter().zip(TABS) {
            HSD_SisLib_803A6B98(t.tabs, x, 0.0, Some(name));
        }
        t.count = text(COUNT_X, y, TABS_FONT, CREAM);
        (*t.count).default_alignment = 2;
        HSD_SisLib_803A6B98(t.count, 0.0, 0.0, Some(""));
        t.filters = text(HINT_X, -FILTERS_Y - 16.0 * TABS_FONT, TABS_FONT, CREAM);
        (*t.filters).default_fitting = 1;
        (*t.filters).box_size_x = 7.2 / TABS_FONT;
        for i in 0..self.shown.filters.len() {
            HSD_SisLib_803A6B98(t.filters, 0.0, i as f32 * HINT_STEP / TABS_FONT, Some(""));
        }
        t.hints = text(HINT_X, -HINT_Y - 16.0 * HINT_FONT, HINT_FONT, DIM);
        for (i, h) in HINTS.into_iter().enumerate() {
            HSD_SisLib_803A6B98(t.hints, 0.0, i as f32 * HINT_STEP / HINT_FONT, Some(h));
        }
        self.bar.build();
    }

    unsafe fn draw(&mut self) {
        if core::mem::take(&mut self.dirty) {
            self.draw_texts();
        }
        self.turn *= 0.8;
        super::hsd::HSD_JObjSetRotationY(part(CARD), CARD_TILT + self.turn);
        super::hsd::HSD_JObjSetTranslateX(part(CARD), CARD_X + self.turn.sin() * CARD_ASIDE); // semantics: allow(menu drawing)
        // forward by as much as its left side turns back (see CARD_Z)
        super::hsd::HSD_JObjSetTranslateZ(part(CARD), CARD_Z - self.turn.sin() * 9.0 * CARD_SCALE.x); // semantics: allow(menu drawing)
    }

    unsafe fn draw_texts(&mut self) {
        let row = |i| self.page.line(i).map(|r| {
            let status = self.page.status_of(r);
            // dimmed: it can't be installed
            ListRow { title: r.title.clone(), tag: status.map_or(String::new(), |s| s.tag()), dim: status.is_none() && !r.why.is_empty() }
        });
        self.list.as_mut().unwrap().draw(&row, &self.page.at, self.page.count());
        let (t, s) = (&self.texts, &mut self.shown);
        if s.tab != Some(self.page.query.tab) {
            s.tab = Some(self.page.query.tab);
            for (i, (tab, _)) in TABS.iter().enumerate() {
                HSD_SisLib_803A74F0(t.tabs, i as i32, if *tab == self.page.query.tab { &GOLD } else { &DIM });
            }
        }
        let n = self.page.count();
        put(t.count, 0, &mut s.count, &if n == 0 { String::new() } else { n.to_string() });
        let mut filters = self.page.query.filters(FILTERS_MAX).into_iter();
        for (i, old) in s.filters.iter_mut().enumerate() {
            put(t.filters, i, old, &filters.next().unwrap_or_default());
        }
        self.bar.set(&self.page.selected().map_or(String::new(), |r| fit(&r.title, 40)), &waiting_line(&self.page, self.waited));
    }
}

/// The description line, but blank while an answer may still be on its way: saved mods take a few frames.
fn waiting_line(page: &Page, waited: u32) -> String {
    if page.loading() && waited < WAIT_FRAMES { String::new() } else { page.status() }
}

/// Joint `n` of a GObj's model, depth first (the numbers Event Match uses).
unsafe fn child(g: *mut HSD_GObj, n: i32) -> *mut HSD_JObj {
    joint_no((*g).hsd_obj.cast(), n)
}
// ---- the models

/// Whether the menu has moved on; the model then starts its exit.
unsafe fn model_leaves(g: *mut HSD_GObj) -> bool {
    let gone = mn_804A04F0.cur_menu as u8 != MENU_KIND_NUCLEUS;
    if gone {
        swap_proc(g, model_leave);
        leave(false);
    }
    gone
}

unsafe extern "C" fn model_enter(g: *mut HSD_GObj) {
    if !model_leaves(g) && mn_8022EC18((*g).hsd_obj.cast(), addr_of_mut!(ENTER), MOBJ_MASK) == ENTER.end_frame {
        swap_proc(g, model_idle);
    }
}

unsafe extern "C" fn model_idle(g: *mut HSD_GObj) {
    if !model_leaves(g) {
        mn_8022ED6C(child(g, 1), addr_of_mut!(IDLE));
    }
}

unsafe extern "C" fn model_leave(g: *mut HSD_GObj) {
    if mn_8022EC18((*g).hsd_obj.cast(), addr_of_mut!(LEAVE), MOBJ_MASK) >= LEAVE.end_frame {
        gobj_free(GOBJS[PLATES]);
        HSD_GObjFree(g);
    }
}

/// The card's joints, by their number in the table's tree.
const CARD: i32 = 3;
const PICTURE: i32 = 4;
unsafe fn part(n: i32) -> *mut HSD_JObj {
    child(GOBJS[PLATES], n)
}

/// The card with the picture on it, made once and kept.
unsafe fn card() -> *mut HSD_Joint {
    static mut MADE: Option<*mut HSD_Joint> = None;
    *MADE.get_or_insert_with(|| {
        // the rim in the menu's light blue; the blank picture is dark
        let card = card_joint([0xcf3f, 0xcf3f]).unwrap_or(null_mut());
        let picture = card_joint_shape([0x8845, 0x8845], Shape::Portrait).unwrap_or(null_mut());
        if !card.is_null() && !picture.is_null() {
            (*card).scale = CARD_SCALE;
            (*card).position = Vec3 { x: CARD_X, y: CARD_Y, z: CARD_Z };
            (*picture).rotation.y = 0.0;
            // its own opaque pass goes on to the picture
            (*card).flags |= JOBJ_ROOT_OPA as u32;
            (*card).child = picture;
        }
        card
    })
}

// ---- the menu's panel, from mnmain's fn_80229BF4

/// A page of ours: the main menu row it is behind, whose light and title it has, and the menu whose panel windows it plays.
unsafe fn ours(kind: u8) -> Option<(i32, MenuKind)> {
    match kind {
        _ if !super::menu_rows::nucleus_enabled() => None,
        MENU_KIND_NUCLEUS => Some((NUCLEUS_SEL, MENU_KIND_EVENT)),
        MENU_KIND_ROWS => mnrows::SCREEN.map(|s| (s.light, if s.shown == 7 { MENU_KIND_RULES } else { MENU_KIND_EVENT })),
        MENU_KIND_REPLAYS => Some((SEL_MAIN_DATA as i32, MENU_KIND_EVENT)),
        _ => None,
    }
}

/// The search has the name-entry keyboard, its panel and its light.
unsafe fn searching(kind: u8) -> bool {
    kind == MENU_KIND_NAMES && super::mnnucleus_search::active()
}

/// The panel window a menu kind plays.
pub unsafe fn panel_kind(kind: usize) -> usize {
    ours(kind as u8).map_or(kind, |p| p.1 as usize)
}

/// Our pages follow each other without the panel's enter and exit windows, which come from and go to a list of plates.
pub enum Cut {
    /// Not between our pages: as retail.
    No,
    /// The same panel: it goes on.
    Same,
    /// Straight to the new panel's idle window.
    Idle,
}
pub unsafe fn panel_cut(from: u8, to: u8) -> Cut {
    match (ours(from).is_some(), ours(to).is_some()) {
        (true, true) => Cut::Same,
        (true, false) if searching(to) => Cut::Idle,
        // retail never goes from the names to a page of ours
        (false, true) if from == MENU_KIND_NAMES => Cut::Idle,
        _ => Cut::No,
    }
}

/// The main menu row whose light a page of ours has.
pub unsafe fn light(kind: u8) -> Option<i32> {
    ours(kind).map(|p| p.0).or(searching(kind).then_some(NUCLEUS_SEL))
}

/// What we changed on the panel this frame, put back before its next animation step, so the menu's own animation always
/// finds its own state.
struct Panel {
    parts: [(*mut HSD_JObj, u32); 3],
    images: [(*mut HSD_TObj, *mut HSD_ImageDesc); 2],
}
static mut PANEL: Option<Panel> = None;

pub unsafe fn panel_before() {
    if let Some(p) = PANEL.take() {
        for (j, flags) in p.parts.into_iter().filter(|p| !p.0.is_null()) {
            (*j).flags = (*j).flags & !(JOBJ_HIDDEN as u32) | flags & JOBJ_HIDDEN as u32;
        }
        for (t, i) in p.images {
            if !t.is_null() {
                (*t).imagedesc = i;
            }
        }
    }
}

/// The panel's model is new (a new scene): forget the old one.
pub unsafe fn panel_forget() {
    PANEL = None;
}

/// `kind`: whose window the panel is in. On our pages: no "subject" strip, no Event Match table or side plate; the tab
/// reads Main Menu, then the row's title. The search's keyboard gets the tab only.
pub unsafe fn panel_after(panel: *mut HSD_JObj, kind: u8) {
    let list = ours(kind).is_some();
    let Some(row) = light(kind) else { return };
    let tex = |n| first_tobj(joint_no(panel, n));
    let parts = [75, 88, 89].map(|n| {
        let j = joint_no(panel, n);
        if j.is_null() || !list {
            return (null_mut(), 0);
        }
        let flags = (*j).flags;
        (*j).flags |= JOBJ_HIDDEN as u32;
        (j, flags)
    });
    let (over, title, main) = (tex(84), tex(85), tex(86));
    let images = [over, title].map(|t| (t, if t.is_null() { null_mut() } else { (*t).imagedesc }));
    if !over.is_null() && !main.is_null() {
        (*over).imagedesc = (*main).imagedesc;
    }
    if !title.is_null() {
        (*title).imagedesc = title_image(row);
    }
    PANEL = Some(Panel { parts, images });
}

// ---- the title: the disc's own, or "Nucleus" in the letters of its title plates

const TITLE_W: usize = 168;
const TITLE_H: usize = 28;
const TITLE_BYTES: usize = TITLE_W * TITLE_H.next_multiple_of(8) / 2;
/// Each letter: the title it is taken from, and its columns there once the slant is taken out.
const LETTERS: [(usize, usize, usize); 7] = [(9, 5, 24), (10, 51, 67), (20, 82, 98), (10, 112, 120), (10, 122, 138), (10, 51, 67), (17, 134, 150)];
const LETTER_GAP: usize = 3;

/// The slant of the title letters: how far row `y` is moved right.
fn slant(y: usize) -> i32 {
    ((14.0 - y as f32) * 0.25).round() as i32 // semantics: allow(menu drawing)
}

/// The title's I4 texture out of the disc's; None when a letter is not where it should be (another language, a modded
/// menu): its cut must run through empty columns.
fn title_texels(title: impl Fn(usize) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let wide: usize = LETTERS.iter().map(|l| l.2 - l.1 + 1).sum::<usize>() + LETTER_GAP * (LETTERS.len() - 1);
    let mut out = vec![0u8; TITLE_BYTES];
    let mut x0 = (TITLE_W - wide) / 2;
    for (k, a, b) in LETTERS {
        let src = title(k).filter(|s| s.len() == TITLE_BYTES)?;
        let px = |x: i32, y: usize| {
            if !(0..TITLE_W as i32).contains(&x) {
                return 0;
            }
            let (at, sh) = i4(TITLE_W, x as usize, y);
            src[at] >> sh & 15 // semantics: allow(sh is 0 or 4)
        };
        let ink = |c: usize| (0..TITLE_H).map(|y| px(c as i32 + slant(y), y) as u32).sum::<u32>();
        if ink(a - 1) > 24 || ink(b + 1) > 24 || (a..=b).map(ink).sum::<u32>() < 300 {
            return None;
        }
        for y in 0..TITLE_H {
            for c in a..=b {
                let x = (x0 + c - a) as i32 + slant(y);
                if (0..TITLE_W as i32).contains(&x) {
                    let (at, sh) = i4(TITLE_W, x as usize, y);
                    out[at] |= px(c as i32 + slant(y), y) << sh; // semantics: allow(sh is 0 or 4)
                }
            }
        }
        x0 += b - a + 1 + LETTER_GAP;
    }
    Some(out)
}

/// A main menu row's. Made on the first visit and kept. Blank when the disc's are not there: no title rather than a wrong one.
unsafe fn title_image(row: i32) -> *mut HSD_ImageDesc {
    static mut IMAGES: [*mut HSD_ImageDesc; NUCLEUS_SEL as usize + 1] = [null_mut(); NUCLEUS_SEL as usize + 1];
    let image = &mut IMAGES[row as usize];
    if image.is_null() {
        let texels = if row == NUCLEUS_SEL { title_texels(|k| disc_title(85, k)) } else { disc_title(84, row as usize) };
        let p = Box::leak(Box::new(Picture::new(TITLE_W, TITLE_H, 0)));
        p.write(&texels.unwrap_or_else(|| {
            eprintln!("nucleus page: the menu's titles are not the disc's, the tab stays blank");
            vec![0; TITLE_BYTES]
        }));
        *image = p.desc();
    }
    *image
}

/// Title `k` of a table of the panel's: the texture animation of joint 85, or of 84 (the main menu's rows).
unsafe fn disc_title(mut joint: usize, k: usize) -> Option<Vec<u8>> {
    let (_, m) = desc_at(MenMainPanel_Top.joint, MenMainPanel_Top.matanim_joint, &mut joint)?;
    if m.is_null() || (*m).matanim.is_null() || (*(*m).matanim).texanim.is_null() {
        return None;
    }
    let t = (*(*m).matanim).texanim;
    if k >= (*t).n_imagetbl as usize {
        return None;
    }
    let i = *(*t).imagetbl.add(k);
    if i.is_null() || ((*i).width as usize, (*i).height as usize, (*i).format as u32) != (TITLE_W, TITLE_H, 0) {
        return None;
    }
    Some(core::slice::from_raw_parts((*i).image_ptr, TITLE_BYTES).to_vec())
}

/// Where each category starts on the strip, clear of the count.
fn tab_places() -> Vec<f32> {
    places(&TABS.map(|t| t.1), (COUNT_X - TABS_X) / TABS_FONT - width("99999") - 40.0)
}

#[cfg(test)]
mod tests {
    use super::super::menu_parts::{wrap, LINE_W};
    use super::*;

    #[test]
    fn categories_do_not_meet_the_count() {
        let at = tab_places();
        for i in 1..TABS.len() {
            assert!(at[i] >= at[i - 1] + width(TABS[i - 1].1) + 16.0, "{} touches {}", TABS[i].1, TABS[i - 1].1);
        }
        let last = TABS.len() - 1;
        let end = TABS_X + (at[last] + width(TABS[last].1)) * TABS_FONT;
        assert!(end + 0.5 < COUNT_X - width("99999") * TABS_FONT, "{end}");
    }

    /// Every sentence is whole: two lines, hardly squeezed.
    #[test]
    fn sentences_fit_the_bar() {
        use super::super::nucleus_page::{Row, Status};
        let mut p = Page::new(PageQuery::default());
        let mut show = |why: &'static str, st: Option<(State, &str)>| {
            let row = Row { id: 1, title: "T".into(), author: "Somebody".into(), kind: "Captain Falcon".into(), downloads: 12345, why, ..Row::default() };
            let states = st.map(|(state, note)| (1, Status { state, note: note.into(), mode: false })).into_iter().collect::<std::collections::HashMap<_, _>>();
            p.take(Feed { query: Some(p.query.clone()), rows: vec![row].into(), net: Net::Ready, states: states.into() });
            let s = wrap(&p.status());
            assert!((1..=2).contains(&s.lines().count()) && s.lines().all(|l| width(l) <= LINE_W * 1.3), "{s:?} {:?}", s.lines().map(|l| width(l) / LINE_W).collect::<Vec<_>>());
        };
        use State::*;
        for s in [Waiting, Running(100), Failed, On, Offline, OnNext, Off, OffNext, Removing, Refused] {
            show("", Some((s, "")));
        }
        show("", Some((OnNext, "Turned off Sunset Battlefield 3: it replaces the same file.")));
        show("", Some((Failed, "The game takes 256 mods. Remove one first.")));
        show("", Some((Failed, "Mods can't be changed while you are online.")));
        show("", None);
        show("The download is on another site.", None);
        show("This menu file doesn't work yet.", None);
    }

    #[test]
    fn a_short_wait_is_blank() {
        let mut p = Page::new(PageQuery::default());
        assert_eq!((waiting_line(&p, 0), waiting_line(&p, 19)), (String::new(), String::new()));
        assert_eq!(waiting_line(&p, 20), "Loading mods...");
        p.take(Feed { query: Some(p.query.clone()), net: Net::Ready, ..Feed::default() });
        assert_eq!(waiting_line(&p, 0), "Nothing here yet.");
    }

    #[test]
    fn title_takes_letters_and_refuses_other_plates() {
        // a plate with solid slanted bars where each letter should be
        let plate = |k: usize| {
            let mut t = vec![0u8; TITLE_BYTES];
            for (_, a, b) in LETTERS.iter().filter(|l| l.0 == k) {
                for y in 0..TITLE_H {
                    for c in *a..=*b {
                        let x = c as i32 + slant(y);
                        if (0..TITLE_W as i32).contains(&x) {
                            let (at, sh) = i4(TITLE_W, x as usize, y);
                            t[at] |= 15 << sh;
                        }
                    }
                }
            }
            Some(t)
        };
        let out = title_texels(plate).expect("title");
        assert_eq!(out.len(), TITLE_BYTES);
        // seven bars with gaps between them on the middle row
        let row: Vec<bool> = (0..TITLE_W).map(|x| { let (at, sh) = i4(TITLE_W, x, 14); out[at] >> sh & 15 != 0 }).collect();
        assert_eq!(row.windows(2).filter(|w| !w[0] && w[1]).count(), 7);
        assert!(!row[0] && !row[TITLE_W - 1]);
        // solid plates have no gap to cut in, blank ones no letters, and a missing one is no title
        assert!(title_texels(|_| Some(vec![0xff; TITLE_BYTES])).is_none());
        assert!(title_texels(|_| Some(vec![0; TITLE_BYTES])).is_none());
        assert!(title_texels(|_| None).is_none());
    }
}
