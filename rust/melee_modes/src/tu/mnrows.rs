//! port: a menu page of rows, each with a label and a value. It works like the menu's own rules page: up and down pick a
//! row, left and right change its value, the description bar explains it, B or Start goes back. The rows are the rules
//! page's own models and animations with our words on them, or stand in the Nucleus page's table (menu_list.rs), which has
//! room for nine. For the panel behind them see mnnucleus.rs, `ours`.
#![allow(non_snake_case, static_mut_refs, clippy::missing_safety_doc)]

use super::hsd::{sfxBack, sfxForward, sfxMove, HSD_JObjSetScale, HSD_JObjSetTranslateY};
use super::looks;
use super::menu_list::{arrows, point, List};
use super::menu_parts::{drop_left, gobj_free, gobj_new, joint_no, load, model_new, places, proc_new, put, show, swap_proc, text, texts_free, wrap, Bar, Cursor, Left, BLACK, CREAM, DIM, GOLD, WHITE};
use super::mn_22EC::mn_8022F298;
use super::mnevent::ext::{
    lbAudioAx_80024030, mn_80229624, mn_80229894, mn_8022ED6C, HSD_GObjFree, HSD_JObjAnimAll, HSD_JObjReqAnimAll,
};
use super::mnmain::{mn_803EB6B0, mn_804A04F0, mn_804D6BC8, MenMainConRl_Top, MenMainCursorRl_Top, DRAW_BITS};
use super::mnmainrule::{highlight_anim, mn_803EC770, option_anims, submenu_anims, submenu_arrow_anim, value_arrow_anim};
use super::mnnamenew::ext::{lb_8000B1CC, HSD_JObjAddChild, HSD_JObjAnim, HSD_JObjReqAnim};
use super::mnnucleus::{COUNT_X, TABS_FONT, TABS_X, TABS_Y};
use super::nucleus_page::LINES;
use core::ptr::{addr_of, addr_of_mut, null_mut};
use melee_runtime::tu::hsd_3A64::{HSD_SisLib_803A6B98, HSD_SisLib_803A74F0};
use melee_runtime::tu::jobj_ptr::HSD_JObjRemoveAnim;
use melee_types::*;
use std::sync::Arc;
use std::vec::Vec;

/// The page's `cur_menu`, whichever screen it shows: a kind the retail menu never enters (row 11 of `mn_803EB6B0` is empty).
pub const MENU_KIND_ROWS: u8 = 11;

/// A row as the page shows it.
#[derive(Clone, PartialEq, Default)]
pub struct Line {
    /// Every row has one of its own, across the pages of a strip too: the cursor follows it.
    pub key: String,
    pub label: String,
    pub value: String,
    /// Left and right change it: arrows at the value.
    pub step: bool,
    /// Dim, stepped over, and it refuses a press.
    pub off: bool,
    /// The description bar. Of three lines, the first stands in its header, where the label is otherwise.
    pub help: String,
}

/// The line over the rows: a word at each end, or the pages L and R go through and which of them this is.
pub enum Head { Words(String, String), Strip(&'static [&'static str], usize) }
/// A press for the row the cursor is on: `Side` where it has arrows (there A steps to the right), else `A`; or L and R, under
/// a strip.
#[derive(Clone, Copy)]
pub enum Key { A, Side(i32), Page(i32) }
/// What came of it. Gone: a page that is not one of rows has the menu now.
pub enum Then { Stay, Refused, Gone }

pub struct Screen {
    pub name: &'static str, // for the log
    pub light: i32,   // the main menu row it is behind: its colour, and its title on the tab
    pub shown: usize, // rows on screen: 4 or 7, or the table's LINES; there a line that is off is no row, only its help
    pub head: fn() -> Head, // its words are read once, when the rows are built
    pub lines: fn() -> Arc<Vec<Line>>,
    pub press: unsafe fn(Key, &Line) -> Then,
    pub back: Option<unsafe fn()>, // None: the menu it was opened from, on the same row
}

/// Up or down from `at`: past the rows that are off, round the ends.
pub fn next(lines: &[Line], at: usize, dir: i32) -> usize {
    let n = lines.len() as i32;
    (1..n).map(|i| (at as i32 + dir.signum() * i).rem_euclid(n) as usize).find(|&i| !lines[i].off).unwrap_or(at)
}

/// Where the cursor is once the lines have changed: on its row, or if that is gone on the next one that is not off.
pub fn follow(lines: &[Line], key: &str, at: usize) -> usize {
    let here = at.min(lines.len().saturating_sub(1));
    lines.iter().position(|l| l.key == key).unwrap_or(if lines.get(here).is_some_and(|l| l.off) { next(lines, here, 1) } else { here })
}

// ---- on screen

/// Our GObjs still alive (as mnnucleus.rs has them).
static mut GOBJS: [*mut HSD_GObj; 3] = [null_mut(); 3];
const THINK: usize = 0;
/// The rows, or the table, and the arrows of either.
const MODEL: usize = 1;
const ARROWS: usize = 2;

struct Row {
    holder: *mut HSD_JObj,
    plate: *mut HSD_JObj,
    glow: *mut HSD_JObj,
    /// At the value, and the one of a row that has none and does something.
    arrows: *mut HSD_JObj,
    arrow: *mut HSD_JObj,
    label: *mut HSD_Text,
    value: *mut HSD_Text,
    /// What the two read now, and the window the plate plays.
    shown: (String, String),
    window: *mut AnimLoopSettings,
}

struct View {
    s: &'static Screen,
    lines: Arc<Vec<Line>>,
    at: Cursor,
    /// Frames until the page in front is gone; the rows are built then.
    delay: u8,
    rows: Vec<Row>,
    list: Option<List>,
    head: *mut HSD_Text,
    side: *mut HSD_Text,
    bar: Bar,
    left: Option<Left>,
}

static mut VIEW: Option<View> = None;
/// The page opened last. The menu's panel still asks for its title and light while it goes.
pub(super) static mut SCREEN: Option<&'static Screen> = None;
/// The last menu made of plates, and the row there: B goes back to it, also after a visit to the keyboard.
static mut FROM: (i32, u16) = (0, 0);

pub fn up(s: &Screen) -> bool {
    unsafe { VIEW.as_ref() }.is_some_and(|v| v.left.is_none() && core::ptr::eq(v.s, s))
}

/// The caller frees its own think object. `delay`: the frames the page in front needs to go. Not for a `press` or `back` of
/// this page: the old think object goes after them and would empty the new one's slot.
pub unsafe fn open(s: &'static Screen, row: usize, delay: u8) {
    finish_now();
    SCREEN = Some(s);
    if super::menu_rows::is_menu(s) && mn_804A04F0.cur_menu as i32 != MENU_KIND_MAIN as i32 {
        if FROM.0 != MENU_KIND_MAIN as i32 { FROM = (MENU_KIND_MAIN as i32, 0); }
    } else if mn_803EB6B0[mn_804A04F0.cur_menu as usize].think.is_some() {
        FROM = (mn_804A04F0.cur_menu as i32, mn_804A04F0.hovered_selection);
    }
    mn_804D6BC8.cooldown = 5;
    mn_804A04F0.prev_menu = mn_804A04F0.cur_menu;
    mn_804A04F0.cur_menu = if core::ptr::eq(s, &super::menu_rows::HUB) { super::menu_rows::PLATES } else { MENU_KIND_ROWS } as _;
    mn_804A04F0.hovered_selection = 0;
    mn_804A04F0.entering_menu = 1;
    let mut v = View { s, lines: Arc::default(), at: Cursor { top: 0, cur: row }, delay, rows: Vec::new(), list: None, head: null_mut(), side: null_mut(), bar: Bar::new(), left: None };
    v.pull();
    if delay == 0 {
        v.build();
    }
    VIEW = Some(v);
    proc_new(gobj_new(addr_of_mut!(GOBJS[THINK]), 0, 1), think);
    eprintln!("{}: open", s.name);
}

unsafe fn leave() {
    let Some(v) = VIEW.as_mut().filter(|v| v.left.is_none()) else { return };
    gobj_free(GOBJS[ARROWS]);
    v.left = Some(Left { texts: v.list.as_mut().map_or(0, |l| l.free()) + texts_free(&v.texts()), frames: 0 });
}

/// Once a frame from the menu scene, as the Nucleus page's.
pub unsafe fn tick() {
    drop_view(false);
    super::menu_rows::transition();
    super::menu_rows::hint_tick();
}

unsafe fn drop_view(now: bool) {
    drop_left(SCREEN.map_or("", |s| s.name), &mut VIEW, |v| &mut v.left, &*addr_of!(GOBJS), now);
}

/// The scene is ending under the page, or a page is opened before the last one was cleared away: free everything now.
pub unsafe fn finish_now() {
    super::menu_rows::hint_free();
    if VIEW.is_none() {
        return;
    }
    leave();
    for g in GOBJS {
        gobj_free(g);
    }
    drop_view(true);
    GOBJS = [null_mut(); 3];
}

// Once there are more rows than plates, keep the selection near the middle
// while the rows travel past it. At either end the cursor can reach the edge.
fn scroll(at: &mut Cursor, to: usize, count: usize, shown: usize) -> isize {
    let old = at.top;
    at.go(to, count, shown);
    at.top = at.cur.saturating_sub(shown / 2).min(count.saturating_sub(shown));
    at.top as isize - old as isize
}

unsafe fn change_layout(gobj: *mut HSD_GObj, row: usize) {
    super::menu_rows::reopen(row);
    leave();
    HSD_GObjFree(gobj);
}

unsafe extern "C" fn think(gobj: *mut HSD_GObj) {
    let Some(v) = VIEW.as_mut().filter(|v| v.left.is_none()) else { return };
    let pad = mn_80229624(4);
    mn_804A04F0.buttons = pad as u64;
    let on = |b: _MenuInput| pad & b as u32 != 0;
    let pick = |a: _MenuInput, b: _MenuInput| on(b) as i32 - on(a) as i32;
    let table = v.s.shown == LINES;
    let hub = super::menu_rows::is_menu(v.s);
    let shoulder = on(MenuInput_LTrigger) || on(MenuInput_RTrigger);
    if hub && on(MenuInput_Back) {
        if let Some(key) = super::menu_rows::parent() {
            sfxBack();
            let row = (v.s.lines)().iter().position(|l| l.key == key).unwrap_or(0);
            v.at = Cursor { cur: row, top: 0 };
            v.lines = Arc::default();
            if core::ptr::eq(v.s, &super::menu_rows::HUB) && core::ptr::eq(v.s, super::menu_rows::screen()) {
                v.pull();
                return v.draw();
            }
            return change_layout(gobj, row);
        }
    }
    if hub && shoulder || on(MenuInput_Back) || on(MenuInput_StartButton) && !table || super::mnsettings::asked() {
        sfxBack();
        let back = v.s.back;
        leave();
        if let Some(back) = back {
            back();
            return HSD_GObjFree(gobj);
        }
        if !hub && super::menu_rows::returning() {
            super::menu_rows::resume();
            return HSD_GObjFree(gobj);
        }
        mn_804A04F0.entering_menu = 0;
        mn_80229894(FROM.0, FROM.1, 3); // frees this object
        return;
    }
    if hub && !core::ptr::eq(v.s, super::menu_rows::screen()) {
        return change_layout(gobj, 0);
    }
    let same = v.pull(); // first: `build` shows what it brings
    if v.delay != 0 {
        v.delay -= 1;
        if v.delay == 0 {
            v.build();
        }
        return;
    }
    let step = v.lines.get(v.at.cur).is_some_and(|l| l.step);
    let (up, side, page) = (pick(MenuInput_Up, MenuInput_Down), pick(MenuInput_Left, MenuInput_Right), pick(MenuInput_LTrigger, MenuInput_RTrigger));
    let key = if on(MenuInput_Confirm) {
        Some(if step { Key::Side(1) } else { Key::A })
    } else if table {
        // as the Nucleus page's, it stops at its ends, and left and right go nine rows
        if v.at.by((up + side * LINES as i32) as isize, v.lines.len(), LINES) {
            sfxMove();
        }
        None
    } else if up != 0 && !v.lines.is_empty() {
        let to = next(&v.lines, v.at.cur, up);
        if hub {
            let shift = scroll(&mut v.at, to, v.lines.len(), v.s.shown);
            if core::ptr::eq(v.s, &super::menu_rows::HUB) { super::menu_rows::slide(shift); }
        } else {
            v.at.go(to, v.lines.len(), v.s.shown);
        }
        sfxMove();
        None
    } else if side != 0 {
        step.then_some(Key::Side(side))
    } else {
        (page != 0 && matches!((v.s.head)(), Head::Strip(..))).then_some(Key::Page(page))
    };
    if let Some(then) = key.and_then(|k| v.press(k, same)) {
        match then {
            Then::Stay if matches!(key, Some(Key::A)) => sfxForward(),
            Then::Stay => sfxMove(),
            Then::Refused => lbAudioAx_80024030(3),
            Then::Gone => {
                sfxForward();
                leave();
                if super::menu_rows::online() {
                    return super::slippi_online::open_from_1p();
                }
                return HSD_GObjFree(gobj);
            }
        }
        if hub && !core::ptr::eq(v.s, super::menu_rows::screen()) {
            return change_layout(gobj, 0);
        }
        if hub && !(v.s.lines)().iter().any(|l| v.lines.get(v.at.cur).is_some_and(|current| l.key == current.key)) {
            v.at = Cursor::default();
        }
        v.pull();
    }
    v.draw();
}

// layout, in menu units (y up), as mnnucleus.rs has it
pub(super) const CYAN: GXColor = GXColor { r: 46, g: 224, b: 240, a: 255 };
const TOP_Y: f32 = 4.0;
const STEP_Y: f32 = 2.6;

/// The table, as wide as Event Match's. The arrows have their place there beside seven plates too.
pub(super) const TABLE: [f32; 4] = [-11.97, -5.89, 11.8, 6.12];

/// Seven rows are the rules page's own. Four are larger, in the Nucleus page's frame.
struct Look {
    scale: f32,
    /// The line over the rows.
    head_y: f32,
    /// Where a label starts on its plate, in the plate's own units, and the size of its letters.
    label_x: f32,
    font: f32,
}
const FOUR: Look = Look { scale: 1.1, head_y: TABS_Y, label_x: -7.4, font: 0.041 };
const SEVEN: Look = Look { scale: 1.0, head_y: 7.82, label_x: -8.9, font: 0.032 };
fn look(s: &Screen) -> &'static Look {
    if s.shown == 7 { &SEVEN } else { &FOUR }
}
/// The well on a plate: its left end, its middle, and the room between its arrows.
const WELL_X: f32 = -0.2;
const VALUE_X: f32 = 4.15;
const VALUE_W: f32 = 6.2;
/// The names on a strip are narrower than the disc's font: seven have to fit.
const STRIP_W: f32 = 0.77;
/// The rules page's own grey for a row that is not lit, and one that is off.
const UNLIT: GXColor = GXColor { r: 0x78, g: 0x78, b: 0x78, a: 0xff };
const OFF: GXColor = GXColor { r: 0x44, g: 0x44, b: 0x44, a: 0xff };

impl View {
    fn texts(&self) -> Vec<*mut HSD_Text> {
        self.rows.iter().flat_map(|r| [r.label, r.value]).chain([self.head, self.side, self.bar.title, self.bar.status]).collect()
    }

    /// The lines as they are now; the cursor stays on its row. False: that is gone, and it stands on another.
    fn pull(&mut self) -> bool {
        let lines = (self.s.lines)();
        let key = self.lines.get(self.at.cur).map_or("", |l| &l.key);
        let to = follow(&lines, key, self.at.cur);
        let same = lines.get(to).is_some_and(|l| l.key == key);
        if !lines.is_empty() {
            self.at.go(to, lines.len(), self.s.shown); // without rows, for a frame or longer, it keeps its place
        }
        self.lines = lines;
        same
    }

    /// A press is for the row the player saw: another one (not `same`) does not hear it, and one that is off refuses it.
    unsafe fn press(&mut self, key: Key, same: bool) -> Option<Then> {
        let line = self.lines.get(self.at.cur).cloned().unwrap_or_default();
        if let Key::Page(_) = key {
            self.at = Cursor::default(); // the next page starts at its top, also if its rows come a frame late
        } else if !same || line.off {
            return same.then_some(Then::Refused);
        }
        Some((self.s.press)(key, &line))
    }

    /// The words go where the plates are; `on`: once those have all but stopped turning.
    unsafe fn place(&self, on: bool) {
        let look = look(self.s);
        // the plates of the menu it came from still cross the line over the rows
        let plates = mn_803EB6B0[mn_804A04F0.prev_menu as usize].think.is_some();
        for t in [self.head, self.side] {
            (*t).hidden = (plates && !on) as u8;
        }
        for r in &self.rows {
            for (t, x) in [(r.label, look.label_x), (r.value, VALUE_X)] {
                let (mut at, mut p) = (Vec3 { x, y: 0.0, z: 0.3 }, Vec3 { x: 0.0, y: 0.0, z: 0.0 });
                lb_8000B1CC(r.holder, &raw mut at, &raw mut p);
                (*t).pos_x = p.x;
                (*t).pos_y = -p.y - 16.0 * look.font;
                (*t).pos_z = p.z;
                (*t).hidden = !on as u8;
            }
        }
    }

    unsafe fn build(&mut self) {
        if core::ptr::eq(self.s, &super::menu_rows::HUB) {
            let mut column = TABLE;
            column[2] = -6.5; // above and below the stack
            arrows(addr_of_mut!(GOBJS[ARROWS]), column);
            let tree = (*GOBJS[ARROWS]).hsd_obj.cast();
            super::hsd::HSD_JObjSetScaleY(tree, (*tree).scale.y * 1.44);
            self.draw();
            return super::menu_rows::build();
        }
        if self.s.shown == LINES {
            self.list = Some(List::build(addr_of_mut!(GOBJS[MODEL]), TABLE));
        } else {
            self.rows = build_model(self.s);
            arrows(addr_of_mut!(GOBJS[ARROWS]), TABLE);
        }
        let y = -look(self.s).head_y - 16.0 * TABS_FONT;
        self.head = text(TABS_X, y, TABS_FONT, if core::ptr::eq(self.s, &super::menu_rows::COMPACT) { CYAN } else { GOLD });
        self.side = text(COUNT_X, y, TABS_FONT, CREAM);
        (*self.side).default_alignment = 2;
        match (self.s.head)() {
            Head::Words(l, r) => {
                HSD_SisLib_803A6B98(self.head, 0.0, 0.0, Some(&l));
                HSD_SisLib_803A6B98(self.side, 0.0, 0.0, Some(&r));
            }
            Head::Strip(names, _) => {
                (*self.head).font_size.x *= STRIP_W;
                for (x, name) in places(names, (COUNT_X - TABS_X) / (TABS_FONT * STRIP_W)).into_iter().zip(names) {
                    HSD_SisLib_803A6B98(self.head, x, 0.0, Some(name));
                }
            }
        }
        self.bar.build();
        self.place(self.list.is_some());
        self.draw();
    }

    unsafe fn draw(&mut self) {
        if core::ptr::eq(self.s, &super::menu_rows::HUB) {
            point(GOBJS[ARROWS], &self.at, self.lines.len(), self.s.shown);
            tint((*GOBJS[ARROWS]).hsd_obj.cast());
            return super::menu_rows::window(&self.lines, &self.at);
        }
        if let Head::Strip(names, at) = (self.s.head)() {
            for i in 0..names.len() {
                HSD_SisLib_803A74F0(self.head, i as i32, if i == at { &GOLD } else { &DIM });
            }
        }
        let none = Line::default();
        for (i, r) in self.rows.iter_mut().enumerate() {
            let at = self.at.top + i;
            let (line, on) = self.lines.get(at).map_or((&none, false), |l| (l, at == self.at.cur));
            let lit = on && !line.off;
            // no line, no row: its parts' own visibility stays as it is
            (*r.holder).flags = if at < self.lines.len() { (*r.holder).flags | DRAW_BITS } else { (*r.holder).flags & !DRAW_BITS };
            let well = line.step || !line.value.is_empty();
            let window = &raw mut (*if well { &raw mut option_anims } else { &raw mut submenu_anims })[on as usize];
            if r.window != window {
                r.window = window;
                // the arrow is a part of the plate: after it
                for (j, start) in [(r.plate, (*window).start_frame), (r.arrow, submenu_arrow_anim.start_frame)] {
                    HSD_JObjReqAnimAll(j, start);
                    HSD_JObjAnimAll(j);
                }
            }
            show(r.arrow, lit && !well && self.s.shown == 7);
            show(r.glow, on);
            show(r.arrows, lit && line.step);
            put(r.label, 0, &mut r.shown.0, &line.label);
            put(r.value, 0, &mut r.shown.1, &line.value);
            HSD_SisLib_803A74F0(r.label, 0, if lit { &BLACK } else if line.off { &OFF } else if core::ptr::eq(self.s, &super::menu_rows::COMPACT) { &CYAN } else { &UNLIT });
            HSD_SisLib_803A74F0(r.value, 0, if line.off { &OFF } else { &WHITE });
        }
        let line = self.lines.get(self.at.cur).unwrap_or(&none);
        if let Some(list) = &mut self.list {
            let rows: &[Line] = if line.off { &[] } else { &self.lines };
            list.draw(&|i| rows.get(self.at.top + i).map(|l| looks::Row { name: l.label.clone(), right: l.value.clone(), dim: false }), &self.at, rows.len());
        } else {
            point(GOBJS[ARROWS], &self.at, self.lines.len(), self.s.shown);
        }
        // the rules page's bar has no place for a name, and one line stands in the middle
        let rules = self.s.shown == 7;
        let three = line.help.split_once('\n').filter(|h| h.1.contains('\n'));
        let (name, help) = three.unwrap_or((if rules { "" } else { &line.label }, &line.help));
        if self.bar.set(name, help) && rules {
            (*self.bar.status).pos_y = if wrap(help).contains('\n') { 8.0 } else { 8.65 };
        }
    }
}

// ---- the model

const BODY: i32 = 2;
/// The rules page's windows for it (`mn_803EC770`): the rows come in, and go out.
const ENTER: usize = 5;
const LEAVE: usize = 7;

unsafe fn build_model(s: &Screen) -> Vec<Row> {
    let (shown, look) = (s.shown, look(s));
    let tree = load(addr_of_mut!(MenMainConRl_Top));
    let g = model_new(addr_of_mut!(GOBJS[MODEL]), tree);
    let holders: Vec<_> = (0..shown).map(|i| joint_no(tree, 3 + i as i32)).collect(); // before their rows count too
    let row = |(i, holder)| {
        let row = load(addr_of_mut!(MenMainCursorRl_Top));
        show(joint_no(row, 7), false); // the rules page's own words
        HSD_JObjAddChild(holder, row);
        if shown == 7 {
            HSD_JObjReqAnim(holder, shown as f32); // the rules page's own place for so many (mn_80230E38)
            HSD_JObjAnim(holder);
        } else {
            // a plate without a well grows when it is lit, here past the panel's inner frame: its end stays
            HSD_JObjRemoveAnim(joint_no(row, 5));
            HSD_JObjSetTranslateY(holder, TOP_Y - i as f32 * STEP_Y);
            HSD_JObjSetScale(holder, &Vec3 { x: look.scale, y: look.scale, z: look.scale });
        }
        let (label, value) = (text(0.0, 0.0, look.font, UNLIT), text(0.0, 0.0, look.font, WHITE));
        (*value).default_alignment = 1;
        for (t, room) in [(label, WELL_X - look.label_x), (value, VALUE_W)] {
            (*t).default_fitting = 1;
            (*t).box_size_x = room * look.scale / look.font;
            HSD_SisLib_803A6B98(t, 0.0, 0.0, Some(""));
        }
        Row { holder, plate: joint_no(row, 2), glow: joint_no(row, 16), arrows: joint_no(row, 13), arrow: joint_no(row, 8), label, value, shown: Default::default(), window: null_mut() }
    };
    let rows = holders.into_iter().enumerate().map(row).collect();
    let body = joint_no(tree, BODY);
    HSD_JObjReqAnim(body, mn_803EC770[ENTER].start_frame);
    HSD_JObjAnim(body);
    proc_new(g, model_run);
    rows
}

unsafe extern "C" fn model_run(g: *mut HSD_GObj) {
    let body = joint_no((*g).hsd_obj.cast(), BODY);
    if mn_804A04F0.cur_menu as u8 != MENU_KIND_ROWS {
        leave();
        HSD_JObjReqAnim(body, mn_803EC770[LEAVE].start_frame);
        HSD_JObjAnim(body);
        swap_proc(g, model_leave);
        return;
    }
    step(body, ENTER);
    let Some(v) = VIEW.as_mut().filter(|v| v.left.is_none()) else { return };
    v.place(mn_8022F298(body) >= mn_803EC770[ENTER].start_frame + 8.0);
    for (i, r) in v.rows.iter().enumerate() {
        mn_8022ED6C(r.plate, r.window);
        if v.at.top + i == v.at.cur {
            mn_8022ED6C(r.glow, &raw mut highlight_anim);
            mn_8022ED6C(r.arrows, &raw mut value_arrow_anim);
            mn_8022ED6C(r.arrow, &raw mut submenu_arrow_anim);
        }
        if core::ptr::eq(v.s, &super::menu_rows::COMPACT) {
            tint(r.plate);
            tint(r.glow);
        }
    }
}

// The animated materials are local to the page. Set the teal intensity after animation.
pub(super) unsafe fn tint(j: *mut HSD_JObj) {
    if j.is_null() { return }
    let mut d = super::mncharsel::ext::HSD_JObjGetDObj(j);
    while let Some(obj) = d.as_ref() {
        if let Some(m) = obj.mobj.as_mut() {
            let cool = |c: &mut GXColor| {
                if c.r > c.b && c.r >= c.g {
                    let bright = c.r;
                    c.r = c.b.max(bright / 7);
                    c.g = bright - bright / 8;
                    c.b = bright;
                }
            };
            if let Some(mat) = m.mat.as_mut() {
                cool(&mut mat.diffuse);
                cool(&mut mat.ambient);
            }
            let mut tex = m.tobj;
            while let Some(t) = tex.as_ref() {
                if let Some(tev) = t.tev.as_mut() {
                    cool(&mut tev.konst);
                    cool(&mut tev.tev0);
                    cool(&mut tev.tev1);
                }
                tex = t.next;
            }
        }
        d = obj.next;
    }
    let mut child = (*j).child;
    while !child.is_null() {
        tint(child);
        child = (*child).next;
    }
}

/// One frame of a window of the rows' joint, without its children. True at the end.
unsafe fn step(j: *mut HSD_JObj, window: usize) -> bool {
    let done = mn_8022F298(j) >= mn_803EC770[window].end_frame;
    if !done {
        HSD_JObjAnim(j);
    }
    done
}

unsafe extern "C" fn model_leave(g: *mut HSD_GObj) {
    if step(joint_no((*g).hsd_obj.cast(), BODY), LEAVE) {
        HSD_GObjFree(g);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn vertical_scroll_keeps_the_selection_visible() {
        for shown in [6, 7] {
            let mut at = Cursor::default();
            for n in 0..17 {
                let shift = scroll(&mut at, n, 17, shown);
                assert!((0..=1).contains(&shift));
                assert!((at.top..at.top + shown).contains(&n));
            }
            assert_eq!(at.top, 17 - shown);
            for n in (0..17).rev() {
                assert!((-1..=0).contains(&scroll(&mut at, n, 17, shown)));
            }
            assert_eq!(at, Cursor::default());
        }
    }

    use super::*;
    use core::cell::{Cell, RefCell};

    /// Rows by key; a capital is a row that is off.
    fn lines(keys: &str) -> Vec<Line> {
        keys.chars().map(|c| Line { key: c.to_lowercase().to_string(), off: c.is_uppercase(), ..Line::default() }).collect()
    }

    #[test]
    fn steps_past_rows_that_are_off() {
        let l = lines("AbCde");
        assert_eq!([1, 3, 4].map(|at| next(&l, at, 1)), [3, 4, 1]);
        assert_eq!([1, 3, 4].map(|at| next(&l, at, -1)), [4, 1, 3]);
        assert_eq!((next(&lines("ABC"), 1, 1), next(&lines("ABC"), 1, -1), next(&[], 0, 1)), (1, 1, 0));
    }

    #[test]
    fn seven_of_twenty() {
        let l = lines("abcdefghijklmnopqrst");
        let mut at = Cursor::default();
        let mut go = |dir| {
            at.go(next(&l, at.cur, dir), l.len(), 7);
            (at.top, at.cur)
        };
        assert_eq!((go(-1), go(1), go(1)), ((13, 19), (0, 0), (0, 1)));
        assert_eq!((0..7).map(|_| go(1)).last(), Some((2, 8)));
        assert_eq!((0..11).map(|_| go(1)).last(), Some((13, 19)));
        assert_eq!((go(1), go(-1)), ((0, 0), (13, 19)));
        assert_eq!((0..7).map(|_| go(-1)).last(), Some((12, 12)));
    }

    #[test]
    fn the_cursor_follows_its_row() {
        assert_eq!(follow(&lines("xabc"), "b", 1), 2);
        assert_eq!(follow(&lines("bc"), "b", 1), 0);
        assert_eq!(follow(&lines("aBc"), "b", 1), 1, "it stays on a row that goes off");
    }

    #[test]
    fn a_gone_row_gives_the_next() {
        assert_eq!(follow(&lines("acd"), "b", 1), 1);
        assert_eq!(follow(&lines("aCd"), "b", 1), 2);
        assert_eq!((follow(&lines("ab"), "c", 2), follow(&[], "c", 2)), (1, 0));
    }

    #[test]
    fn a_press_never_lands_on_another_row() {
        thread_local! {
            static ROWS: Cell<&'static str> = const { Cell::new("") };
            static HEARD: RefCell<String> = const { RefCell::new(String::new()) };
        }
        static S: Screen = Screen {
            name: "",
            light: 0,
            shown: 4,
            head: || Head::Strip(&[], 0),
            lines: || Arc::new(lines(ROWS.get())),
            press: |key, line| {
                HEARD.set(if let Key::Page(_) = key { "turn".into() } else { line.key.clone() });
                Then::Stay
            },
            back: None,
        };
        let mut v = View { s: &S, lines: Arc::default(), at: Cursor::default(), delay: 0, rows: vec![], list: None, head: null_mut(), side: null_mut(), bar: Bar::new(), left: None };
        // a frame with these rows and a key: what the screen heard, whether the row refused it, and the cursor after it
        let mut frame = |rows, key| {
            ROWS.set(rows);
            let same = v.pull();
            let then = unsafe { v.press(key, same) };
            (HEARD.take(), matches!(then, Some(Then::Refused)), v.at.cur)
        };
        let nothing = |at| (String::new(), false, at);
        assert_eq!(frame("Abcd", Key::A), nothing(1), "it opens past a row that is off, and nobody saw it yet");
        assert_eq!(frame("Abcd", Key::A), ("b".into(), false, 1));
        assert_eq!(frame("xAbcd", Key::A), ("b".into(), false, 2));
        assert_eq!(frame("xAcd", Key::A), nothing(2), "c took its place");
        for key in [Key::A, Key::Side(1)] {
            assert_eq!(frame("xACd", key), (String::new(), true, 2));
        }
        assert_eq!((frame("", Key::A), frame("xAcd", Key::A)), (nothing(2), nothing(2)));
        // a page turns without rows too, and starts at the top when its rows are late
        assert_eq!(frame("", Key::Page(1)), ("turn".into(), false, 0));
        assert_eq!((frame("Abcd", Key::A), frame("Abcd", Key::Page(1))), (nothing(1), ("turn".into(), false, 0)));
        assert_eq!((frame("Abcd", Key::Side(1)), frame("efgh", Key::A)), ((String::new(), true, 0), nothing(0)));
    }
}
