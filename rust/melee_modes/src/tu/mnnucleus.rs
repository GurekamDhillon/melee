//! port: the Nucleus mod list page on the main menu (`MELEE_NUCLEUS_PAGE=1`): the menu glue around `nucleus_page.rs`.
//!
//! The life cycle is Event Match's (mnevent.rs), with our own copies of its settings: a think object that waits out the
//! entry delay and then builds the page, a model that enters, idles and leaves when `cur_menu` changes. The menu's own
//! panel (title tab, outline, description bar) stays in the scene; while the page is up it plays Event Match's windows
//! with our title and without Event Match's table (see [`panel_before`] and [`panel_after`]).
//! On screen: Event Match's list model for its scroll arrows, one tree of our own joints (`Plates`) for the table, the
//! row highlight and the card, and SIS texts in the disc's font. The table and the highlight are our own quads drawn
//! with the disc's materials.
//! Y opens the Sort and filter page (mnnucleus_options.rs), Z the search keyboard (mnnucleus_search.rs). The list's
//! objects go, its [`Page`] stays in `AWAY` and the host stays open until [`reopen`].
#![allow(non_snake_case, non_upper_case_globals, static_mut_refs, clippy::missing_safety_doc)]

use super::gm_1A36::gm_GetButtonsTriggered;
use super::hsd::{sfxBack, sfxMove};
use super::menu_rows::NUCLEUS_SEL;
use super::mnevent::ext::{
    lbArchive_LoadSections, lbAudioAx_80024030, mn_80229624, mn_80229894, mn_8022EC18, mn_8022ED6C, GObj_Create, GObj_InitUserData, GObj_SetupGXLink,
    HSD_GObjFree, HSD_GObjObject_80390A70, HSD_GObjProc_RemoveProc, HSD_GObj_JObjCallback, HSD_GObj_SetupProc, HSD_JObjAddAnimAll, HSD_JObjAnimAll,
    HSD_JObjClearFlagsAll, HSD_JObjLoadJoint, HSD_JObjReqAnimAll, HSD_JObjSetFlagsAll,
};
use super::mnmain::{line_sis, mn_804A04F0, mn_804D6BB4, mn_804D6BB8, mn_804D6BC8, MenMainPanel_Top};
use super::nucleus_card::{card_joint, card_joint_shape, set_card_image, Shape};
use super::nucleus_page::{fit, rgba_to_gx, Feed, Host, Net, Page, PageQuery, Row, Tab, LINES, PIC_H, PIC_W};
use core::ptr::{addr_of_mut, null, null_mut};
use core::sync::atomic::{AtomicBool, Ordering};
use melee_runtime::tu::gobj_native::{HSD_GObj_804D783C, HSD_GObj_CurrentInvokedProc, HSD_GObj_JObjKind};
use melee_runtime::tu::hsd_3A64::{HSD_SisLib_803A6754, HSD_SisLib_803A67EC, HSD_SisLib_803A6B98, HSD_SisLib_803A70A0, HSD_SisLib_803A74F0};
use melee_runtime::tu::hsd_3A76::HSD_SisLib_8040CB00;
use melee_runtime::tu::sislib::{HSD_SisLib_803A5ACC, HSD_SisLib_803A5CC4, HSD_SisLib_803A6368, HSD_SisLib_804D7978};
use melee_types::*;
use std::sync::Arc;
use std::vec::Vec;

/// The page's `cur_menu`: a kind the retail menu never enters (row 10 of `mn_803EB6B0` is empty).
pub const MENU_KIND_NUCLEUS: u8 = 10;
/// The Sort and filter page's: also empty, and never entered.
pub const MENU_KIND_OPTIONS: u8 = 11;
/// The name-entry keyboard's own, while the search has it.
const MENU_KIND_NAMES: u8 = 0x12;
/// Whose panel windows the page plays.
const MENU_KIND_EVENT: usize = 7;

// Event Match's animation settings (mnEvent_803EF740, 74C, 758): our copies
static mut ENTER: AnimLoopSettings = AnimLoopSettings { start_frame: 0.0, end_frame: 0.0, loop_frame: -0.1 };
static mut LEAVE: AnimLoopSettings = AnimLoopSettings { start_frame: 0.0, end_frame: 0.0, loop_frame: -0.1 };
static mut IDLE: AnimLoopSettings = AnimLoopSettings { start_frame: 0.0, end_frame: 199.0, loop_frame: 0.0 };

// ---- layout, in menu units (y up; SIS texts take -y). All of it is on Event Match's z 17 plane.
pub(super) const Z: f32 = 17.0;
/// The table: Event Match's height, narrower.
const TABLE: [f32; 4] = [-12.45, -5.89, 4.0, 6.12];
/// The width of its frame, and of the texture's.
const EDGE: f32 = 0.43;
const ROW_Y: f32 = 5.35;
const ROW_STEP: f32 = 1.32;
const ROW_FONT: f32 = 0.035;
const ROW_X: f32 = TABLE[0] + 0.8;
const ROW_MAX: usize = 24;
const ARROWS_X: f32 = 4.55;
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
pub(super) const TABS_FONT: f32 = 0.0235;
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
const STATUS_BUF: usize = 256;

pub(super) const CREAM: GXColor = GXColor { r: 0xca, g: 0xbc, b: 0x9f, a: 0xff };
pub(super) const GOLD: GXColor = GXColor { r: 0xff, g: 0xc8, b: 0x28, a: 0xff };
pub(super) const DIM: GXColor = GXColor { r: 0x86, g: 0x8a, b: 0xa8, a: 0xff };
pub(super) const WHITE: GXColor = GXColor { r: 0xff, g: 0xff, b: 0xff, a: 0xff };
pub(super) const BLACK: GXColor = GXColor { r: 0, g: 0, b: 0, a: 0xff };
pub(super) const TABS: [(Tab, &str); 6] =
    [(Tab::All, "All"), (Tab::Fighters, "Fighters"), (Tab::Stages, "Stages"), (Tab::Effects, "Effects"), (Tab::Menus, "Menus"), (Tab::Music, "Music")];
/// How long the page waits before it says "Loading mods...".
const WAIT_FRAMES: u32 = 20;
/// `gm_GetButtonsTriggered`'s Z (the menu's own input bits have none).
const PAD_TRIGGER_Z: u64 = 0x10;
const REFUSED: &str = "Installing comes in the next build.";

// ---- the page's objects

/// Our GObjs still alive, by role. Each one's own destructor clears its slot, so a slot is empty only when the engine
/// has really destroyed the object (a GObj freed from its own proc goes a little later).
static mut GOBJS: [*mut HSD_GObj; 3] = [null_mut(); 3];
const THINK: usize = 0;
const MODEL: usize = 1;
const PLATES: usize = 2;

unsafe extern "C" fn gobj_gone(slot: *mut core::ffi::c_void) {
    *slot.cast::<*mut HSD_GObj>() = null_mut();
}

pub(super) unsafe fn gobj_new(slot: *mut *mut HSD_GObj, class: u16, p_link: u8) -> *mut HSD_GObj {
    let g = GObj_Create(class, p_link, 0x80);
    *slot = g;
    GObj_InitUserData(g, 0, Some(gobj_gone), slot.cast());
    g
}

pub(super) unsafe fn gobj_free(g: *mut HSD_GObj) {
    if !g.is_null() {
        HSD_GObjFree(g);
    }
}

pub(super) unsafe fn proc_new(g: *mut HSD_GObj, f: unsafe extern "C" fn(*mut HSD_GObj)) {
    let p = HSD_GObj_SetupProc(g, Some(f), 0);
    (*p).set_flags_3(HSD_GObj_804D783C as u8);
}

/// The menu's texts are a linked list: is `t` still on it?
pub(super) unsafe fn text_alive(t: *mut HSD_Text) -> bool {
    let mut p = HSD_SisLib_804D7978;
    while !p.is_null() {
        if p == t {
            return true;
        }
        p = (*p).next;
    }
    false
}

/// A picture in GX RGBA8, on a texture's alignment.
#[repr(C, align(32))]
#[derive(Clone, Copy)]
struct Tile([u8; 64]);

struct Picture {
    tiles: Vec<Tile>,
    desc: Box<HSD_ImageDesc>,
}

impl Picture {
    fn new() -> Picture {
        let mut tiles = vec![Tile([0; 64]); PIC_W * PIC_H / 16];
        let image_ptr = tiles.as_mut_ptr().cast();
        Picture { tiles, desc: Box::new(image_desc(image_ptr, PIC_W, PIC_H, 6)) }
    }
    fn write(&mut self, rgba: &[u8]) {
        for (t, px) in self.tiles.iter_mut().zip(rgba_to_gx(rgba, PIC_W, PIC_H).chunks_exact(64)) {
            t.0.copy_from_slice(px);
        }
        self.forget();
    }
    /// The GX bridge copies a texture once per address and keeps the copy (`GXInvalidateTexAll` does nothing in this
    /// port): drop it, or the next picture at this address shows the old one. The renderer only reads its own copies,
    /// taken on this thread at the draw, so neither this nor freeing the buffer pulls anything from under it.
    fn forget(&mut self) {
        texels_changed(self.tiles.as_mut_ptr().cast(), self.tiles.len() * 64);
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        self.forget();
    }
}

/// Texture memory was written, or is about to be freed.
fn texels_changed(at: *mut u8, len: usize) {
    // `gxbridge::forget_range`, behind the hook the movie player uses
    unsafe { melee_runtime::tu::lbmthp::ext::DCStoreRange(at.cast(), len as u32) };
}

fn image_desc(image_ptr: *mut u8, w: usize, h: usize, format: u32) -> HSD_ImageDesc {
    HSD_ImageDesc { image_ptr, width: w as u16, height: h as u16, format: format as _, mipmap: 0, minLOD: 0.0, maxLOD: 0.0 }
}

#[derive(Default)]
struct Texts {
    rows: *mut HSD_Text,
    tabs: *mut HSD_Text,
    count: *mut HSD_Text,
    filters: *mut HSD_Text,
    hints: *mut HSD_Text,
}

/// Free these texts; how many are still there afterwards.
pub(super) unsafe fn texts_free(texts: &[*mut HSD_Text]) -> usize {
    for &t in texts.iter().filter(|t| !t.is_null()) {
        HSD_SisLib_803A5CC4(t);
    }
    texts.iter().filter(|&&t| !t.is_null() && text_alive(t)).count()
}

/// The description bar: a name in its grey header and up to two lines below.
pub(super) struct Bar {
    pub title: *mut HSD_Text,
    pub status: *mut HSD_Text,
    /// The disc's own description line, whose header `line_sis` copies.
    retail_line: *mut u8,
    buf: Box<[u8; STATUS_BUF]>,
    shown: (String, String),
}

impl Bar {
    pub fn new() -> Bar {
        Bar { title: null_mut(), status: null_mut(), retail_line: null_mut(), buf: Box::new([0; STATUS_BUF]), shown: Default::default() }
    }

    pub unsafe fn build(&mut self) {
        // Event Match's two lines, and the name where it has the event's record
        self.title = text(-9.3, 6.9, 0.03, BLACK);
        (*self.title).default_fitting = 1;
        (*self.title).box_size_x = 18.6 / 0.03;
        HSD_SisLib_803A6B98(self.title, 0.0, 0.0, Some(""));
        self.status = HSD_SisLib_803A5ACC(0, mn_804D6BB4 as i32, -9.5, 8.0, Z, 364.68332, 38.38772);
        (*self.status).font_size = Vec2 { x: 0.0521, y: 0.0521 };
        HSD_SisLib_803A6368(self.status, 0x155);
        self.retail_line = (*self.status).sis_buffer;
    }

    pub unsafe fn set(&mut self, title: String, line: String) {
        put(self.title, 0, &mut self.shown.0, title);
        if line != self.shown.1 {
            (*self.status).sis_buffer = line_sis(self.retail_line, wrap(&line).as_bytes(), self.buf.as_mut_ptr());
            self.shown.1 = line;
        }
    }
}

/// What the texts read now, so only a change is written.
#[derive(Default)]
struct Shown {
    rows: [String; LINES],
    tab: Option<Tab>,
    count: String,
    filters: [String; 3],
}

struct View {
    page: Page,
    host: Option<&'static Host>,
    /// The entry delay left.
    delay: u8,
    built: bool,
    texts: Texts,
    bar: Bar,
    shown: Shown,
    /// The page may read differently than the texts do. Set by whatever changes `page` or `refused`.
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
    /// A was pressed: the refusal line, until the next input.
    refused: bool,
    /// The page is left: how many of its texts outlived it, and the frames spent waiting for its objects to go.
    left: Option<(usize, u32)>,
}

static mut VIEW: Option<View> = None;
/// From the page's opening until the main menu takes input again, whichever of its screens is up.
static UP: AtomicBool = AtomicBool::new(false);
/// The filters last used, kept until the game closes.
static mut LAST: Option<PageQuery> = None;
/// The list, while one of its two pages has the screen; the host is still open.
static mut AWAY: Option<Page> = None;

/// The data side, chosen here and nowhere else: `MELEE_NUCLEUS_PAGE_FAKE=1` always means the made-up mods below, whatever
/// host the game installed (`nucleus_page::set_host` is first come, first served, so the fake one never goes through it).
fn host() -> Option<&'static Host> {
    static FAKE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *FAKE.get_or_init(|| std::env::var("MELEE_NUCLEUS_PAGE_FAKE").is_ok_and(|v| v == "1")) {
        return Some(&fake::HOST);
    }
    super::nucleus_page::host()
}

// ---- open, leave

static mut CON_EV: StaticModelDesc = StaticModelDesc { joint: null_mut(), animjoint: null_mut(), matanim_joint: null_mut(), shapeanim_joint: null_mut() };

/// The main menu's NUCLEUS row was picked. The caller frees its own think object, as for any page.
pub unsafe fn open() {
    finish_now();
    UP.store(true, Ordering::Relaxed);
    let page = Page::new(LAST.clone().unwrap_or_default());
    if let Some(h) = host() {
        (h.open)(&page.query);
    }
    start(page, 0x14);
    eprintln!("nucleus page: open");
}

/// Back from the Sort and filter page or the keyboard, which frees its own objects. The list is as it was left; another
/// question is asked, once. `delay`: the frames the page in front needs to go.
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
    lbArchive_LoadSections(
        mn_804D6BB8,
        addr_of_mut!(CON_EV.joint).cast(),
        &[
            c"MenMainConEv_Top_joint".as_ptr().cast(),
            addr_of_mut!(CON_EV.animjoint).cast_const().cast(),
            c"MenMainConEv_Top_animjoint".as_ptr().cast(),
            addr_of_mut!(CON_EV.matanim_joint).cast_const().cast(),
            c"MenMainConEv_Top_matanim_joint".as_ptr().cast(),
            addr_of_mut!(CON_EV.shapeanim_joint).cast_const().cast(),
            c"MenMainConEv_Top_shapeanim_joint".as_ptr().cast(),
            null(),
        ],
    );
    let mut v = View {
        page,
        host: host(),
        delay,
        built: false,
        texts: Texts::default(),
        bar: Bar::new(),
        shown: Shown::default(),
        dirty: true,
        waited: 0,
        want: 0,
        lit: false,
        pics: [Picture::new(), Picture::new()],
        next_pic: 0,
        neutral: null_mut(),
        turn: 0.0,
        refused: false,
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
        AWAY = Some(core::mem::replace(&mut v.page, Page::new(PageQuery::new())));
    } else if let Some(h) = v.host {
        (h.close)();
    }
    let t = core::mem::take(&mut v.texts);
    v.left = Some((texts_free(&[t.rows, t.tabs, t.count, t.filters, t.hints, v.bar.title, v.bar.status]), 0));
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
    super::mnnucleus_options::tick();
    super::mnnucleus_search::tick();
    tick_list();
}

unsafe fn tick_list() {
    let Some(left) = VIEW.as_mut().and_then(|v| v.left.as_mut()) else { return };
    left.1 += 1;
    let live = GOBJS.iter().filter(|g| !g.is_null()).count();
    if live == 0 || left.1 > 60 {
        let texts = left.0;
        eprintln!("nucleus page: closed, gobjs {live}, texts {texts}");
        let view = VIEW.take();
        if live != 0 || texts != 0 {
            // something of ours is still there and may still draw: it keeps the pictures and the line buffer
            core::mem::forget(view);
        }
    }
}

/// The scene is ending, or the page is opened again before the last visit was cleared away: free everything now.
pub unsafe fn finish_now() {
    UP.store(false, Ordering::Relaxed);
    super::mnnucleus_options::finish_now();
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
    if let Some(l) = VIEW.as_mut().and_then(|v| v.left.as_mut()) {
        l.1 = 60;
    }
    tick_list();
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
        if v.built {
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
    if !v.built {
        v.build();
    }
    if pad != 0 {
        v.dirty = true;
        v.refused = false;
    }
    let (sort, search) = (on(MenuInput_YButton), gm_GetButtonsTriggered(4) & PAD_TRIGGER_Z != 0);
    if sort || search {
        lbAudioAx_80024030(1);
        let q = v.page.query.clone();
        leave(true);
        if sort {
            super::mnnucleus_options::open(&q);
        } else {
            super::mnnucleus_search::open(&q);
        }
        HSD_GObjFree(gobj);
        return;
    }
    let pick = |a: _MenuInput, b: _MenuInput| on(b) as i32 - on(a) as i32;
    if on(MenuInput_Confirm) {
        lbAudioAx_80024030(3);
        v.refused = true;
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
            (h.want)(want);
        }
        if let Some((key, px)) = (h.pic)() {
            if !self.lit && self.page.accepts_pic(key) {
                let p = &mut self.pics[self.next_pic];
                self.next_pic ^= 1;
                p.write(&px);
                set_card_image(part(PICTURE), &mut *p.desc);
                self.lit = true;
                self.turn = CARD_TURN;
            }
        }
    }

    unsafe fn build(&mut self) {
        self.built = true;
        self.build_plates();
        build_arrows();
        let t = &mut self.texts;
        t.rows = text(ROW_X, -ROW_Y - 16.0 * ROW_FONT, ROW_FONT, WHITE);
        (*t.rows).default_fitting = 1;
        (*t.rows).box_size_x = (TABLE[2] - EDGE - 0.35 - ROW_X) / ROW_FONT;
        for i in 0..LINES {
            HSD_SisLib_803A6B98(t.rows, 0.0, i as f32 * ROW_STEP / ROW_FONT, Some(""));
        }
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
        // the highlight, and an arrow for each way the list goes on
        show(part(HILITE), self.page.selected().is_some());
        super::hsd::HSD_JObjSetTranslateY(part(HILITE), ROW_Y - self.page.cursor() as f32 * ROW_STEP);
        let (above, below) = self.page.more();
        show(child(GOBJS[MODEL], 3), above);
        show(child(GOBJS[MODEL], 2), below);
        self.turn *= 0.8;
        super::hsd::HSD_JObjSetRotationY(part(CARD), CARD_TILT + self.turn);
        super::hsd::HSD_JObjSetTranslateX(part(CARD), CARD_X + self.turn.sin() * CARD_ASIDE);
        // forward by as much as its left side turns back (see CARD_Z)
        super::hsd::HSD_JObjSetTranslateZ(part(CARD), CARD_Z - self.turn.sin() * 9.0 * CARD_SCALE.x);
    }

    unsafe fn draw_texts(&mut self) {
        let (t, s) = (&self.texts, &mut self.shown);
        for (i, old) in s.rows.iter_mut().enumerate() {
            put(t.rows, i, old, self.page.line(i).map_or(String::new(), |r| fit(&r.title, ROW_MAX)));
        }
        if s.tab != Some(self.page.query.tab) {
            s.tab = Some(self.page.query.tab);
            for (i, (tab, _)) in TABS.iter().enumerate() {
                HSD_SisLib_803A74F0(t.tabs, i as i32, if *tab == self.page.query.tab { &GOLD } else { &DIM });
            }
        }
        let n = self.page.count();
        put(t.count, 0, &mut s.count, if n == 0 { String::new() } else { n.to_string() });
        let mut filters = self.page.query.filters(FILTERS_MAX).into_iter();
        for (i, old) in s.filters.iter_mut().enumerate() {
            put(t.filters, i, old, filters.next().unwrap_or_default());
        }
        let status = if self.refused { REFUSED.to_string() } else { waiting_line(&self.page, self.waited) };
        self.bar.set(self.page.selected().map_or(String::new(), |r| fit(&r.title, 40)), status);
    }
}

/// The description line, but blank while an answer may still be on its way: saved mods take a few frames.
fn waiting_line(page: &Page, waited: u32) -> String {
    if page.loading() && waited < WAIT_FRAMES { String::new() } else { page.status() }
}

pub(super) unsafe fn text(x: f32, y: f32, font: f32, color: GXColor) -> *mut HSD_Text {
    let t = HSD_SisLib_803A6754(0, mn_804D6BB4 as i32);
    (*t).pos_x = x;
    (*t).pos_y = y;
    (*t).pos_z = Z;
    (*t).font_size = Vec2 { x: font, y: font };
    (*t).default_kerning = 1;
    (*t).text_color = color;
    t
}

pub(super) unsafe fn put(t: *mut HSD_Text, entry: usize, old: &mut String, new: String) {
    if *old != new {
        HSD_SisLib_803A70A0(t, entry as i32, Some(&new));
        *old = new;
    }
}

pub(super) unsafe fn show(j: *mut HSD_JObj, on: bool) {
    if on {
        HSD_JObjClearFlagsAll(j, JOBJ_HIDDEN as u32);
    } else {
        HSD_JObjSetFlagsAll(j, JOBJ_HIDDEN as u32);
    }
}

/// Joint `n` of a GObj's model, depth first (the numbers Event Match uses).
unsafe fn child(g: *mut HSD_GObj, n: i32) -> *mut HSD_JObj {
    joint_no((*g).hsd_obj.cast(), n)
}
pub(super) unsafe fn joint_no(tree: *mut HSD_JObj, n: i32) -> *mut HSD_JObj {
    let mut j = null_mut();
    // straight to the walk: the variadic way in allocates, and this runs for every part on every frame
    melee_runtime::tu::lbspdisplay::lb_80011E24(tree, &raw mut j, &[n, -1]);
    j
}

// ---- the models

/// Event Match's list model, only for its scroll arrows: its character icon, score and row marks are hidden.
unsafe fn build_arrows() {
    let g = gobj_new(addr_of_mut!(GOBJS[MODEL]), 6, 7);
    let tree = HSD_JObjLoadJoint(CON_EV.joint);
    HSD_GObjObject_80390A70(g, HSD_GObj_JObjKind, tree.cast());
    GObj_SetupGXLink(g, Some(HSD_GObj_JObjCallback), 4, 0x80);
    HSD_JObjAddAnimAll(tree, CON_EV.animjoint, CON_EV.matanim_joint, CON_EV.shapeanim_joint);
    HSD_JObjReqAnimAll(tree, 0.0);
    HSD_JObjAnimAll(tree);
    for n in [4, 6, 10, 12] {
        show(joint_no(tree, n), false);
    }
    super::hsd::HSD_JObjSetTranslateX(joint_no(tree, 1), ARROWS_X);
    proc_new(g, model_enter);
}

pub(super) unsafe fn swap_proc(g: *mut HSD_GObj, f: unsafe extern "C" fn(*mut HSD_GObj)) {
    HSD_GObjProc_RemoveProc(HSD_GObj_CurrentInvokedProc);
    proc_new(g, f);
}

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

/// Our own joints, by their number in the tree.
const HILITE: i32 = 2;
const CARD: i32 = 3;
const PICTURE: i32 = 4;
unsafe fn part(n: i32) -> *mut HSD_JObj {
    child(GOBJS[PLATES], n)
}

/// The tree's descriptors: made once and kept, with the disc's two materials set again on each visit.
struct Plates {
    root: *mut HSD_Joint,
    /// The joints that wear the disc's materials, and their meshes.
    table: (*mut HSD_Joint, *mut HSD_DObjDesc),
    hilite: (*mut HSD_Joint, *mut HSD_DObjDesc),
}
static mut PLATES_DESC: Option<Plates> = None;

fn keep<T>(v: T) -> *mut T {
    Box::leak(Box::new(v))
}

fn joint(flags: u32, x: f32, y: f32, z: f32) -> HSD_Joint {
    let mut j = HSD_Joint::zeroed();
    j.flags = flags;
    j.scale = Vec3 { x: 1.0, y: 1.0, z: 1.0 };
    j.position = Vec3 { x, y, z };
    j
}

/// A mesh of quads. `attrs`: what each vertex holds after its position, as GX attribute, count and type.
fn quads(attr: (u32, u32, u32), list: Vec<u8>) -> *mut HSD_DObjDesc {
    let vtx = |attr: u32, cnt: u32, ty: u32| {
        let mut v = HSD_VtxDescList::zeroed();
        (v.attr, v.attr_type, v.comp_cnt, v.comp_type) = (attr as _, 1, cnt as _, ty as _);
        v
    };
    let verts = keep([vtx(9, 1, 4), vtx(attr.0, attr.1, attr.2), vtx(0xff, 0, 0)]);
    let mut list = list;
    list.resize(list.len().next_multiple_of(32), 0);
    let mut p = HSD_PObjDesc::zeroed();
    p.verts = verts.cast();
    p.n_display = (list.len() / 32) as u16;
    p.display = Box::leak(list.into_boxed_slice()).as_mut_ptr();
    let mut d = HSD_DObjDesc::zeroed();
    d.pobjdesc = keep(p);
    keep(d)
}

/// The table: a left edge, the fill and a right edge out of the disc's table texture (its u 0..0.22 is the left edge,
/// 0.77..1 the right one, the fill lies just inside it; v runs up the nine rows).
fn table_list(at: [f32; 4]) -> Vec<u8> {
    let [x0, y0, x1, y1] = at;
    let mut dl = vec![0x80, 0, 12];
    for (xa, xb, ua, ub) in [(x0, x0 + EDGE, 0.0, 0.22), (x0 + EDGE, x1 - EDGE, 0.765, 0.77), (x1 - EDGE, x1, 0.77, 1.0)] {
        for (x, y, u, v) in [(xa, y0, ua, 1.0), (xb, y0, ub, 1.0), (xb, y1, ub, 0.0), (xa, y1, ua, 0.0f32)] {
            for f in [x, y, 0.0, u, v] {
                dl.extend_from_slice(&f32::to_be_bytes(f));
            }
        }
    }
    dl
}

/// The row highlight, in Event Match's colour.
fn hilite_list(x0: f32, x1: f32) -> Vec<u8> {
    let mut dl = vec![0x80, 0, 4];
    for (x, y) in [(x0, -0.52), (x1, -0.52), (x1, 0.62), (x0, 0.62f32)] {
        for f in [x, y, 0.0] {
            dl.extend_from_slice(&f32::to_be_bytes(f));
        }
        dl.extend_from_slice(&[255, 178, 0, 117]);
    }
    dl
}

unsafe fn plates_desc() -> &'static mut Plates {
    PLATES_DESC.get_or_insert_with(|| {
        const XLU: u32 = JOBJ_XLU as u32 | 8;
        let table = quads((13, 1, 4), table_list(TABLE));
        let hilite = quads((11, 1, 5), hilite_list(TABLE[0] + EDGE - 0.1, TABLE[2] - EDGE + 0.1));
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
        let mut h = joint(XLU, 0.0, ROW_Y, Z + 0.1);
        h.next = card;
        let mut t = joint(XLU, 0.0, 0.0, Z);
        let h = keep(h);
        t.next = h;
        let t = keep(t);
        let mut root = joint((JOBJ_ROOT_OPA | JOBJ_ROOT_XLU) as u32, 0.0, 0.0, 0.0);
        root.child = t;
        Plates { root: keep(root), table: (t, table), hilite: (h, hilite) }
    })
}

impl View {
    unsafe fn build_plates(&mut self) {
        let p = plates_desc();
        // the disc's table and highlight materials (panel joint 88, list joint 11)
        for (ours, joint) in [(p.table, desc_no(MenMainPanel_Top.joint, 88)), (p.hilite, desc_no(CON_EV.joint, 11))] {
            let theirs = if joint.is_null() { null_mut() } else { (*joint).u.dobjdesc };
            let mat = if theirs.is_null() { null_mut() } else { (*theirs).mobjdesc };
            // without one (a modded menu) the part is not drawn; the last visit's material is gone with its scene
            (*ours.1).mobjdesc = mat;
            (*ours.0).u.dobjdesc = if mat.is_null() { null_mut() } else { ours.1 };
        }
        let g = gobj_new(addr_of_mut!(GOBJS[PLATES]), 6, 7);
        HSD_GObjObject_80390A70(g, HSD_GObj_JObjKind, HSD_JObjLoadJoint(p.root).cast());
        GObj_SetupGXLink(g, Some(HSD_GObj_JObjCallback), 4, 0x80);
        self.neutral = super::nucleus_card::card_image(part(PICTURE));
    }
}

/// Descriptor `n` of a model, depth first (as [`joint_no`]).
unsafe fn desc_no(root: *mut HSD_Joint, n: usize) -> *mut HSD_Joint {
    unsafe fn walk(mut j: *mut HSD_Joint, left: &mut usize) -> *mut HSD_Joint {
        while !j.is_null() {
            if *left == 0 {
                return j;
            }
            *left -= 1;
            if (*j).flags & JOBJ_INSTANCE as u32 == 0 {
                let c = walk((*j).child, left);
                if !c.is_null() {
                    return c;
                }
            }
            j = (*j).next;
        }
        null_mut()
    }
    let mut left = n;
    walk(root, &mut left)
}

// ---- the menu's panel, from mnmain's fn_80229BF4

fn ours(kind: u8) -> bool {
    matches!(kind, MENU_KIND_NUCLEUS | MENU_KIND_OPTIONS) && super::menu_rows::nucleus_enabled()
}

/// The search has the name-entry keyboard, its panel and its light.
unsafe fn searching(kind: u8) -> bool {
    kind == MENU_KIND_NAMES && super::mnnucleus_search::active()
}

/// The panel window a menu kind plays: our pages take Event Match's.
pub fn panel_kind(kind: usize) -> usize {
    if ours(kind as u8) { MENU_KIND_EVENT } else { kind }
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
    match (ours(from), ours(to)) {
        (true, true) => Cut::Same,
        (true, false) if searching(to) => Cut::Idle,
        // retail never goes from the names to a page of ours
        (false, true) if from == MENU_KIND_NAMES => Cut::Idle,
        _ => Cut::No,
    }
}

/// Whether a menu kind has the page's light.
pub unsafe fn lights(kind: u8) -> bool {
    ours(kind) || searching(kind)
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
/// reads Main Menu, then Nucleus. The search's keyboard gets the tab only.
pub unsafe fn panel_after(panel: *mut HSD_JObj, kind: u8) {
    let list = ours(kind);
    if !list && !searching(kind) {
        return;
    }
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
        (*title).imagedesc = title_image();
    }
    PANEL = Some(Panel { parts, images });
}

unsafe fn first_tobj(j: *mut HSD_JObj) -> *mut HSD_TObj {
    let d = if j.is_null() { null_mut() } else { (*j).u.dobj };
    if d.is_null() || (*d).mobj.is_null() { null_mut() } else { (*(*d).mobj).tobj }
}

// ---- the title: "Nucleus" in the letters of the disc's own title plates

const TITLE_W: usize = 168;
const TITLE_H: usize = 28;
const TITLE_BYTES: usize = TITLE_W * TITLE_H.next_multiple_of(8) / 2;
/// Each letter: the title it is taken from, and its columns there once the slant is taken out.
const LETTERS: [(usize, usize, usize); 7] = [(9, 5, 24), (10, 51, 67), (20, 82, 98), (10, 112, 120), (10, 122, 138), (10, 51, 67), (17, 134, 150)];
const LETTER_GAP: usize = 3;

/// The slant of the title letters: how far row `y` is moved right.
fn slant(y: usize) -> i32 {
    ((14.0 - y as f32) * 0.25).round() as i32
}

fn i4(img: &[u8], x: usize, y: usize) -> (usize, u32) {
    let at = (y / 8 * (TITLE_W / 8) + x / 8) * 32 + y % 8 * 4 + x % 8 / 2;
    debug_assert!(at < img.len());
    (at, if x % 2 == 0 { 4 } else { 0 })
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
            let (at, sh) = i4(&src, x as usize, y);
            src[at] >> sh & 15
        };
        let ink = |c: usize| (0..TITLE_H).map(|y| px(c as i32 + slant(y), y) as u32).sum::<u32>();
        if ink(a - 1) > 24 || ink(b + 1) > 24 || (a..=b).map(ink).sum::<u32>() < 300 {
            return None;
        }
        for y in 0..TITLE_H {
            for c in a..=b {
                let x = (x0 + c - a) as i32 + slant(y);
                if (0..TITLE_W as i32).contains(&x) {
                    let (at, sh) = i4(&out, x as usize, y);
                    out[at] |= px(c as i32 + slant(y), y) << sh;
                }
            }
        }
        x0 += b - a + 1 + LETTER_GAP;
    }
    Some(out)
}

/// Made on the first visit and kept. Blank when the letters are not there: no title rather than a wrong one.
unsafe fn title_image() -> *mut HSD_ImageDesc {
    static mut IMAGE: *mut HSD_ImageDesc = null_mut();
    if IMAGE.is_null() {
        let texels = title_texels(|k| disc_title(k)).unwrap_or_else(|| {
            eprintln!("nucleus page: the menu's title letters are not the disc's, the title stays blank");
            vec![0; TITLE_BYTES]
        });
        let mut tiles = vec![Tile([0; 64]); TITLE_BYTES / 64];
        for (t, px) in tiles.iter_mut().zip(texels.chunks_exact(64)) {
            t.0.copy_from_slice(px);
        }
        let at = Box::leak(tiles.into_boxed_slice()).as_mut_ptr().cast();
        texels_changed(at, TITLE_BYTES);
        IMAGE = keep(image_desc(at, TITLE_W, TITLE_H, 0));
    }
    IMAGE
}

/// Title `k` of the panel's table (joint 85's texture animation).
unsafe fn disc_title(k: usize) -> Option<Vec<u8>> {
    // Some at joint `left`; its animations are null where the model has none
    unsafe fn walk(mut j: *mut HSD_Joint, mut m: *mut HSD_MatAnimJoint, left: &mut usize) -> Option<*mut HSD_MatAnimJoint> {
        while !j.is_null() {
            if *left == 0 {
                return Some(m);
            }
            *left -= 1;
            if (*j).flags & JOBJ_INSTANCE as u32 == 0 {
                let c = walk((*j).child, if m.is_null() { m } else { (*m).child }, left);
                if c.is_some() {
                    return c;
                }
            }
            j = (*j).next;
            m = if m.is_null() { m } else { (*m).next };
        }
        None
    }
    let m = walk(MenMainPanel_Top.joint, MenMainPanel_Top.matanim_joint, &mut 85)?;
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

// ---- text widths, in the font's own units (a full glyph is 32)

/// The width of `s` as the kerned disc font draws it (as `HSD_SisLib_803A8134` measures it).
pub(super) fn width(s: &str) -> f32 {
    let mut src = [0u8; 0x80];
    let n = s.len().min(0x7f);
    src[..n].copy_from_slice(&s.as_bytes()[..n]);
    let mut out = [0u8; 0x80 * 7 + 2];
    let len = unsafe { HSD_SisLib_803A67EC(out.as_mut_ptr(), src.as_ptr()) } as usize;
    let (mut at, mut w) = (0, 0);
    while at < len {
        match out[at] {
            0xa => at += 5,
            0xb => at += 1,
            hi => {
                let g = (u16::from_be_bytes([hi, out[at + 1]]) as usize).saturating_sub(0x2000) * 2;
                let k = HSD_SisLib_8040CB00.get(g..g + 2).map_or(0, |k| k[0] as i32 + k[1] as i32);
                w += 34 - k;
                at += 2;
            }
        }
    }
    w as f32
}

/// Where each category starts on the strip, evenly spaced and clear of the count.
fn tab_places() -> [f32; TABS.len()] {
    let room = (COUNT_X - TABS_X) / TABS_FONT - width("99999") - 40.0;
    let names: f32 = TABS.iter().map(|t| width(t.1)).sum();
    let gap = ((room - names) / (TABS.len() - 1) as f32).min(40.0);
    let mut x = 0.0;
    TABS.map(|t| {
        let at = x;
        x += width(t.1) + gap;
        at
    })
}

/// The description bar's line, in the scale of its text.
const LINE_W: f32 = 364.68332 * 256.0 / 179.0;

/// `s` on one or two lines of the description bar: a new line for the second sentence, as the menu's own texts have it,
/// or else in the middle. The bar squeezes a line that is a little too long, as it does the disc's.
fn wrap(s: &str) -> String {
    let longest = |at: usize| width(&s[..at]).max(width(&s[at + 1..]));
    let breaks = || s.match_indices(' ').map(|(at, _)| at);
    let sentence = breaks().filter(|&at| s[..at].ends_with('.')).last().filter(|&at| longest(at) <= LINE_W * 1.3);
    let at = match sentence {
        Some(at) => at,
        None if width(s) <= LINE_W => return s.into(),
        None => match breaks().min_by(|&a, &b| longest(a).total_cmp(&longest(b))) {
            Some(at) => at,
            None => return s.into(),
        },
    };
    format!("{}\n{}", &s[..at], &s[at + 1..])
}

// ---- made-up mods, to see the page without the network (MELEE_NUCLEUS_PAGE_FAKE=1)

mod fake {
    use super::*;
    use std::sync::Mutex;

    pub static HOST: Host = Host { open: ask, close: || {}, ask, feed, want, pic };

    /// The query and the picture asked for, each with the frames until its answer.
    static ASKED: Mutex<(Option<(PageQuery, u32)>, Option<(u32, u32)>)> = Mutex::new((None, None));

    const NAMES: [&str; 8] = [
        "Neon Fox", "Crystal Marth (four colours & glow)", "Sunset Battlefield", "Quiet Final Destination", "Bigger, Brighter Hit Sparks for Everyone", "Clean Character Select",
        "Night Mode Menus", "Slow Waltz",
    ];
    /// Pictures 1 to 4: red, green, blue, yellow.
    const COLOURS: [[u8; 4]; 4] = [[0xe0, 0x40, 0x30, 0xff], [0x30, 0xb0, 0x50, 0xff], [0x30, 0x60, 0xe0, 0xff], [0xf0, 0xd0, 0x30, 0xff]];
    const KINDS: [(&str, Tab); 8] = [
        ("Fox skin", Tab::Fighters), ("Marth skin", Tab::Fighters), ("Stage", Tab::Stages), ("Stage", Tab::Stages), ("Effect", Tab::Effects), ("Menu", Tab::Menus),
        ("Menu", Tab::Menus), ("Music", Tab::Music),
    ];

    /// 40 rows; every fifth has no picture, the others take turns with the four: more than the page
    /// has buffers, so going down the list uses each buffer again with another colour.
    pub fn rows(tab: Tab) -> Vec<Row> {
        (0..40usize)
            .filter(|i| tab == Tab::All || KINDS[i % 8].1 == tab)
            .map(|i| Row {
                id: i as i64 + 1,
                title: format!("{} {}", NAMES[i % 8], i + 1),
                author: ["Example Author", "Somebody With A Rather Long Name"][i / 8 % 2].into(),
                kind: KINDS[i % 8].0.into(),
                downloads: (i as u32 * 7919) % 5000,
                pic: i as u32 % 5,
            })
            .collect()
    }

    fn ask(q: &PageQuery) {
        ASKED.lock().unwrap().0 = Some((q.clone(), 12));
    }
    fn want(key: u32) {
        ASKED.lock().unwrap().1 = Some((key, 8));
    }
    fn due<T>(slot: &mut Option<(T, u32)>) -> Option<T> {
        let s = slot.as_mut()?;
        s.1 -= 1;
        if s.1 == 0 { slot.take().map(|s| s.0) } else { None }
    }
    fn feed() -> Option<Feed> {
        let q = due(&mut ASKED.lock().unwrap().0)?;
        Some(Feed { rows: Arc::new(rows(q.tab)), query: Some(q), net: Net::Ready })
    }
    fn pic() -> Option<(u32, Arc<Vec<u8>>)> {
        let key = due(&mut ASKED.lock().unwrap().1).filter(|&k| k != 0)?;
        let c = COLOURS[key as usize - 1];
        Some((key, Arc::new(c.repeat(PIC_W * PIC_H))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_is_the_kerned_advance() {
        assert_eq!(width(""), 0.0);
        assert_eq!(width("AA"), 2.0 * width("A"));
        assert!(width("i") < width("W"));
        assert!(width("Fighters") < 8.0 * 32.0);
    }

    #[test]
    fn categories_do_not_meet_the_count() {
        let at = tab_places();
        for i in 1..TABS.len() {
            assert!(at[i] >= at[i - 1] + width(TABS[i - 1].1) + 16.0, "{} touches {}", TABS[i].1, TABS[i - 1].1);
        }
        let end = TABS_X + (at[5] + width(TABS[5].1)) * TABS_FONT;
        assert!(end + 0.5 < COUNT_X - width("99999") * TABS_FONT, "{end}");
    }

    #[test]
    fn wrap_at_the_sentence_or_the_middle() {
        assert_eq!(wrap("Loading mods..."), "Loading mods...");
        assert_eq!(wrap("SSBM Nucleus can't be reached. Showing saved mods."), "SSBM Nucleus can't be reached.\nShowing saved mods.");
        assert_eq!(wrap("Fox skin, by Someone. 12 downloads."), "Fox skin, by Someone.\n12 downloads.");
        // too long for that: in the middle, and nothing is lost
        let long = "Fighter skin, by Somebody With A Rat... 1234 downloads.";
        let two = wrap(long);
        assert_eq!((two.lines().count(), two.replace('\n', " ")), (2, long.to_string()));
        assert!(two.lines().all(|l| width(l) <= LINE_W * 1.3));
        assert_eq!(wrap("Unbroken"), "Unbroken");
    }

    #[test]
    fn a_short_wait_is_blank() {
        let mut p = Page::new(PageQuery::new());
        assert_eq!((waiting_line(&p, 0), waiting_line(&p, 19)), (String::new(), String::new()));
        assert_eq!(waiting_line(&p, 20), "Loading mods...");
        p.take(Feed { query: Some(p.query.clone()), net: Net::Ready, ..Feed::default() });
        assert_eq!(waiting_line(&p, 0), "Nothing here yet.");
    }

    #[test]
    fn a_line_too_long_keeps_its_end() {
        // a retail line's header, up to its first kerned run
        let mut retail = [0x07u8, 1, 2, 0x0c, 9, 9, 9, 0x18, 0];
        let sis = |retail: &mut [u8], line: &str| {
            let mut buf = [0xeeu8; STATUS_BUF + 8];
            unsafe { line_sis(retail.as_mut_ptr(), line.as_bytes(), buf.as_mut_ptr()) };
            assert!(buf[255..].iter().all(|&b| b == 0xee));
            let end = buf.iter().rposition(|&b| b != 0xee).unwrap();
            buf[..=end].to_vec()
        };
        let head = 8;
        let short = sis(&mut retail, "A b\nc");
        assert_eq!((&short[..head], short.len()), (&retail[..head], head + 3 * 2 + 2 + 4));
        for n in 100..300 {
            for lead in ["", " "] {
                let s = sis(&mut retail, &format!("{lead}{}", "W".repeat(n)));
                assert!(s.ends_with(&[0x19, 0x0f, 0x0d, 0]), "{n}");
                // whole glyphs only
                assert_eq!((s.len() - head - 4 - lead.len()) % 2, 0, "{n}");
                assert_eq!(s.len(), (head + 4 + lead.len() + n * 2).min(255 - (255 - head - 4 - lead.len()) % 2));
            }
        }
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
                            let (at, sh) = i4(&t, x as usize, y);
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
        let row: Vec<bool> = (0..TITLE_W).map(|x| { let (at, sh) = i4(&out, x, 14); out[at] >> sh & 15 != 0 }).collect();
        assert_eq!(row.windows(2).filter(|w| !w[0] && w[1]).count(), 7);
        assert!(!row[0] && !row[TITLE_W - 1]);
        // solid plates have no gap to cut in, blank ones no letters, and a missing one is no title
        assert!(title_texels(|_| Some(vec![0xff; TITLE_BYTES])).is_none());
        assert!(title_texels(|_| Some(vec![0; TITLE_BYTES])).is_none());
        assert!(title_texels(|_| None).is_none());
    }

    #[test]
    fn meshes_fill_their_boxes() {
        let floats = |dl: &[u8], at: usize| f32::from_be_bytes(dl[at..at + 4].try_into().unwrap());
        let t = table_list(TABLE);
        assert_eq!((t[0], t[2] as usize, t.len()), (0x80, 12, 3 + 12 * 20));
        assert_eq!((floats(&t, 3), floats(&t, 3 + 9 * 20)), (TABLE[0], TABLE[2]));
        assert_eq!(hilite_list(0.0, 1.0).len(), 3 + 4 * 16);
    }

    #[test]
    fn made_up_mods() {
        assert_eq!(fake::rows(Tab::All).len(), 40);
        let fighters = fake::rows(Tab::Fighters);
        assert!(!fighters.is_empty() && fighters.iter().all(|r| r.kind.contains("skin")));
        for key in 0..5 {
            assert!(fake::rows(Tab::All).iter().any(|r| r.pic == key));
        }
    }
}
