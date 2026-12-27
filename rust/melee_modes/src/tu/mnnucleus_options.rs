//! port: the Nucleus page's Sort and filter page (Y on the list). It works like the menu's own rules page: up and down pick
//! a row, left and right change its value, the description bar explains it; A on the last row clears everything, B or
//! Start goes back to the list. The rows are the rules page's own models with our words on them; the panel is the list's.
#![allow(non_snake_case, non_upper_case_globals, static_mut_refs, clippy::missing_safety_doc)]

use super::hsd::{sfxBack, sfxForward, sfxMove};
use super::mnevent::ext::{
    mn_80229624, mn_8022ED6C, GObj_SetupGXLink, HSD_GObjFree, HSD_GObjObject_80390A70, HSD_GObj_JObjCallback, HSD_JObjAddAnimAll, HSD_JObjAnimAll, HSD_JObjLoadJoint, HSD_JObjReqAnimAll,
};
use super::mnmain::{mn_804A04F0, mn_804D6BC8, MenMainConRl_Top, MenMainCursorRl_Top};
use super::mnnucleus::{
    gobj_free, gobj_new, joint_no, proc_new, put, reopen, show, swap_proc, text, texts_free, Bar, COUNT_X, CREAM, GOLD, MENU_KIND_OPTIONS, TABS, TABS_FONT, TABS_X, TABS_Y, BLACK, WHITE,
};
use super::nucleus_page::{fit, PageQuery, Sort, CAN_INSTALL, FIGHTERS};
use core::ptr::{addr_of_mut, null_mut};
use melee_runtime::tu::gobj_native::HSD_GObj_JObjKind;
use melee_runtime::tu::hsd_3A64::{HSD_SisLib_803A6B98, HSD_SisLib_803A74F0};
use melee_types::*;

pub const OPTION_ROWS: usize = 4;
const SORT: usize = 0;
const FIGHTER: usize = 1;
const SHOW: usize = 2;
const CLEAR: usize = 3;
const LABELS: [&str; OPTION_ROWS] = ["Sort", "Fighter", "Show", "Clear all"];
const SORTS: [(Sort, &str); 5] =
    [(Sort::Updated, "Recently updated"), (Sort::Newest, "Newest"), (Sort::Downloads, "Most downloaded"), (Sort::Likes, "Most liked"), (Sort::Title, "Title")];

/// `at` moved by `dir` places round a ring of `n`.
fn turn(at: usize, dir: i32, n: usize) -> usize {
    (at as i32 + dir.signum()).rem_euclid(n as i32) as usize
}

/// Left or right on a row; wraps. False: nothing changed.
pub fn change(q: &mut PageQuery, row: usize, dir: i32) -> bool {
    if dir == 0 {
        return false;
    }
    match row {
        SORT => q.sort = SORTS[turn(SORTS.iter().position(|s| s.0 == q.sort).unwrap_or(0), dir, SORTS.len())].0,
        FIGHTER if q.takes_fighter() => {
            // Any, then the fighters by name
            let mut ring: std::vec::Vec<Option<u8>> = (0..FIGHTERS.len() as u8).map(Some).collect();
            ring.sort_by_key(|f| FIGHTERS[f.unwrap() as usize]);
            ring.insert(0, None);
            q.fighter = ring[turn(ring.iter().position(|f| *f == q.fighter).unwrap_or(0), dir, ring.len())];
        }
        SHOW => q.can_install = !q.can_install,
        _ => return false,
    }
    true
}

/// What a row reads.
pub fn value(q: &PageQuery, row: usize) -> String {
    match row {
        SORT => SORTS.iter().find(|s| s.0 == q.sort).map_or("", |s| s.1).into(),
        FIGHTER => q.fighter.and_then(|f| FIGHTERS.get(f as usize)).map_or("Any".into(), |f| fit(f, 24)),
        SHOW => if q.can_install { CAN_INSTALL } else { "Everything" }.into(),
        _ => String::new(),
    }
}

/// Up or down, round the ends and past a greyed row.
fn next_row(q: &PageQuery, row: usize, dir: i32) -> usize {
    let to = turn(row, dir, OPTION_ROWS);
    if to == FIGHTER && !q.takes_fighter() { turn(to, dir, OPTION_ROWS) } else { to }
}

/// The description bar's line for a row.
fn about(q: &PageQuery, row: usize) -> &'static str {
    match row {
        SORT => "Choose the list's order.",
        FIGHTER => "List one fighter's mods.",
        SHOW if q.can_install => "List only mods that can be installed.",
        SHOW => "List every mod.",
        _ => "Press A to clear the search and all filters.",
    }
}

// ---- on screen

/// The rules page's animation windows (mnmainrule.rs): its rows coming in and going out, a row with a value unlit and lit,
/// one without a value unlit and lit, the lit row's glow and the arrows at its value.
const ENTER: AnimLoopSettings = AnimLoopSettings { start_frame: 30.0, end_frame: 49.0, loop_frame: -0.1 };
const LEAVE: AnimLoopSettings = AnimLoopSettings { start_frame: 90.0, end_frame: 109.0, loop_frame: -0.1 };
const PLATE: [[AnimLoopSettings; 2]; 2] = [
    [AnimLoopSettings { start_frame: 0.0, end_frame: 24.0, loop_frame: -0.1 }, AnimLoopSettings { start_frame: 25.0, end_frame: 49.0, loop_frame: -0.1 }],
    [AnimLoopSettings { start_frame: 50.0, end_frame: 74.0, loop_frame: -0.1 }, AnimLoopSettings { start_frame: 75.0, end_frame: 99.0, loop_frame: -0.1 }],
];
const GLOW: AnimLoopSettings = AnimLoopSettings { start_frame: 0.0, end_frame: 99.0, loop_frame: 0.0 };
const ARROWS: AnimLoopSettings = AnimLoopSettings { start_frame: 0.0, end_frame: 199.0, loop_frame: 0.0 };

/// Our GObjs still alive (as mnnucleus.rs has them).
static mut GOBJS: [*mut HSD_GObj; 2] = [null_mut(); 2];
const THINK: usize = 0;
const MODEL: usize = 1;

struct Row {
    holder: *mut HSD_JObj,
    label: *mut HSD_Text,
    value: *mut HSD_Text,
    /// What the value reads now.
    shown: String,
    plate: *mut HSD_JObj,
    glow: *mut HSD_JObj,
    arrows: *mut HSD_JObj,
}

struct View {
    q: PageQuery,
    row: usize,
    /// The lit row on screen.
    lit: Option<usize>,
    rows: [Row; OPTION_ROWS],
    head: *mut HSD_Text,
    tab: *mut HSD_Text,
    bar: Bar,
    /// The page is left: how many of its texts outlived it, and the frames spent waiting for its objects to go.
    left: Option<(usize, u32)>,
}

static mut VIEW: Option<View> = None;

pub unsafe fn open(q: &PageQuery) {
    finish_now();
    mn_804D6BC8.cooldown = 5;
    mn_804A04F0.prev_menu = mn_804A04F0.cur_menu;
    mn_804A04F0.cur_menu = MENU_KIND_OPTIONS as _;
    mn_804A04F0.hovered_selection = 0;
    mn_804A04F0.entering_menu = 1;
    let rows = build_model();
    let mut v = View { q: q.clone(), row: SORT, lit: None, rows, head: null_mut(), tab: null_mut(), bar: Bar::new(), left: None };
    v.build_texts();
    v.draw();
    VIEW = Some(v);
    proc_new(gobj_new(addr_of_mut!(GOBJS[THINK]), 0, 1), think);
    eprintln!("nucleus options: open");
}

unsafe fn leave() {
    let Some(v) = VIEW.as_mut().filter(|v| v.left.is_none()) else { return };
    v.left = Some((texts_free(&v.texts()), 0));
}

/// Once a frame from the menu scene, as the list's.
pub unsafe fn tick() {
    let Some(left) = VIEW.as_mut().and_then(|v| v.left.as_mut()) else { return };
    left.1 += 1;
    let live = GOBJS.iter().filter(|g| !g.is_null()).count();
    if live == 0 || left.1 > 60 {
        let texts = left.0;
        eprintln!("nucleus options: closed, gobjs {live}, texts {texts}");
        let view = VIEW.take();
        if live != 0 || texts != 0 {
            core::mem::forget(view); // a text may still read the line buffer
        }
    }
}

pub unsafe fn finish_now() {
    if VIEW.is_none() {
        return;
    }
    leave();
    for g in GOBJS {
        gobj_free(g);
    }
    if let Some(l) = VIEW.as_mut().and_then(|v| v.left.as_mut()) {
        l.1 = 60;
    }
    tick();
    GOBJS = [null_mut(); 2];
}

unsafe extern "C" fn think(gobj: *mut HSD_GObj) {
    let Some(v) = VIEW.as_mut() else { return };
    let pad = mn_80229624(4);
    mn_804A04F0.buttons = pad as u64;
    let on = |b: _MenuInput| pad & b as u32 != 0;
    let pick = |a: _MenuInput, b: _MenuInput| on(b) as i32 - on(a) as i32;
    if on(MenuInput_Back) || on(MenuInput_StartButton) {
        sfxBack();
        let q = v.q.clone();
        leave();
        reopen(q, ENTER_DELAY);
        HSD_GObjFree(gobj);
        return;
    }
    let (up, side) = (pick(MenuInput_Up, MenuInput_Down), pick(MenuInput_Left, MenuInput_Right));
    if on(MenuInput_AButton) && v.row == CLEAR {
        v.q.clear();
        sfxForward();
    } else if up != 0 {
        v.row = next_row(&v.q, v.row, up);
        sfxMove();
    } else if change(&mut v.q, v.row, side) {
        sfxMove();
    }
    v.draw();
}

/// The rows' way out, before the list comes back.
const ENTER_DELAY: u8 = 12;

// layout, in menu units (y up), as mnnucleus.rs has it
const TOP_Y: f32 = 4.0;
const STEP_Y: f32 = 2.6;
const SCALE: f32 = 1.1;

/// Where a row's words stand on its plate, in the plate's own units: the label's left edge, the middle of the well.
const LABEL_X: f32 = -7.4;
const VALUE_X: f32 = 4.15;
const FONT: f32 = 0.041;
/// The well's room between its arrows.
const VALUE_W: f32 = 6.2 * SCALE;
/// The rules page's own grey for a row that is not lit, and a greyed one's.
const UNLIT: GXColor = GXColor { r: 0x78, g: 0x78, b: 0x78, a: 0xff };
const OFF: GXColor = GXColor { r: 0x44, g: 0x44, b: 0x44, a: 0xff };

impl View {
    fn texts(&self) -> std::vec::Vec<*mut HSD_Text> {
        self.rows.iter().flat_map(|r| [r.label, r.value]).chain([self.head, self.tab, self.bar.title, self.bar.status]).collect()
    }

    /// The words go where the plates are; `on`: once those have all but stopped turning.
    unsafe fn place(&self, on: bool) {
        for r in &self.rows {
            for (t, x) in [(r.label, LABEL_X), (r.value, VALUE_X)] {
                let (mut at, mut p) = (Vec3 { x, y: 0.0, z: 0.3 }, Vec3 { x: 0.0, y: 0.0, z: 0.0 });
                super::mnnamenew::ext::lb_8000B1CC(r.holder, &raw mut at, &raw mut p);
                (*t).pos_x = p.x;
                (*t).pos_y = -p.y - 16.0 * FONT;
                (*t).pos_z = p.z;
                (*t).hidden = !on as u8;
            }
        }
    }

    unsafe fn build_texts(&mut self) {
        let y = -TABS_Y - 16.0 * TABS_FONT;
        self.head = text(TABS_X, y, TABS_FONT, GOLD);
        HSD_SisLib_803A6B98(self.head, 0.0, 0.0, Some("Sort and filter"));
        self.tab = text(COUNT_X, y, TABS_FONT, CREAM);
        (*self.tab).default_alignment = 2;
        HSD_SisLib_803A6B98(self.tab, 0.0, 0.0, TABS.iter().find(|t| t.0 == self.q.tab).map(|t| t.1));
        for (r, label) in self.rows.iter_mut().zip(LABELS) {
            r.label = text(0.0, 0.0, FONT, UNLIT);
            HSD_SisLib_803A6B98(r.label, 0.0, 0.0, Some(label));
            r.value = text(0.0, 0.0, FONT, WHITE);
            (*r.value).default_alignment = 1;
            (*r.value).default_fitting = 1;
            (*r.value).box_size_x = VALUE_W / FONT;
            HSD_SisLib_803A6B98(r.value, 0.0, 0.0, Some(""));
        }
        self.place(false);
        self.bar.build();
    }

    unsafe fn draw(&mut self) {
        if self.lit != Some(self.row) {
            for i in 0..OPTION_ROWS {
                let off = i == FIGHTER && !self.q.takes_fighter();
                let (r, on) = (&self.rows[i], i == self.row);
                HSD_SisLib_803A74F0(r.label, 0, if on { &BLACK } else if off { &OFF } else { &UNLIT });
                HSD_SisLib_803A74F0(r.value, 0, if off { &OFF } else { &WHITE });
                show(r.glow, on);
                show(r.arrows, on && i != CLEAR);
                if on || self.lit == Some(i) || self.lit.is_none() {
                    HSD_JObjReqAnimAll(r.plate, PLATE[(i == CLEAR) as usize][on as usize].start_frame);
                    HSD_JObjAnimAll(r.plate);
                }
            }
            self.lit = Some(self.row);
        }
        for (i, r) in self.rows.iter_mut().enumerate() {
            put(r.value, 0, &mut r.shown, value(&self.q, i));
        }
        self.bar.set(LABELS[self.row].into(), about(&self.q, self.row).into());
    }
}

// ---- the model

unsafe fn build_model() -> [Row; OPTION_ROWS] {
    let g = gobj_new(addr_of_mut!(GOBJS[MODEL]), 6, 7);
    let tree = load(addr_of_mut!(MenMainConRl_Top));
    HSD_GObjObject_80390A70(g, HSD_GObj_JObjKind, tree.cast());
    GObj_SetupGXLink(g, Some(HSD_GObj_JObjCallback), 4, 0x80);
    let body = joint_no(tree, BODY);
    let holders: [*mut HSD_JObj; 7] = core::array::from_fn(|i| joint_no(tree, 3 + i as i32));
    let rows = core::array::from_fn(|i| {
        let h = holders[i];
        let row = load(addr_of_mut!(MenMainCursorRl_Top));
        show(joint_no(row, 7), false); // the rules page's own words
        show(joint_no(row, 8), false);
        super::mnnamenew::ext::HSD_JObjAddChild(h, row);
        super::hsd::HSD_JObjSetTranslateY(h, TOP_Y - i as f32 * STEP_Y);
        super::hsd::HSD_JObjSetScale(h, &Vec3 { x: SCALE, y: SCALE, z: SCALE });
        Row { holder: h, label: null_mut(), value: null_mut(), shown: String::new(), plate: joint_no(row, 2), arrows: joint_no(row, 13), glow: joint_no(row, 16) }
    });
    super::mnnamenew::ext::HSD_JObjReqAnim(body, ENTER.start_frame);
    super::mnnamenew::ext::HSD_JObjAnim(body);
    proc_new(g, model_run);
    rows
}
const BODY: i32 = 2;
/// In a row, counted from its holder: the plate's right end.
const PLATE_END: i32 = 6;

unsafe fn load(desc: *mut StaticModelDesc) -> *mut HSD_JObj {
    let tree = HSD_JObjLoadJoint((*desc).joint);
    HSD_JObjAddAnimAll(tree, (*desc).animjoint, (*desc).matanim_joint, (*desc).shapeanim_joint);
    HSD_JObjReqAnimAll(tree, 0.0);
    HSD_JObjAnimAll(tree);
    tree
}

unsafe extern "C" fn model_run(g: *mut HSD_GObj) {
    let body = joint_no((*g).hsd_obj.cast(), BODY);
    if mn_804A04F0.cur_menu as u8 != MENU_KIND_OPTIONS {
        leave();
        super::mnnamenew::ext::HSD_JObjReqAnim(body, LEAVE.start_frame);
        super::mnnamenew::ext::HSD_JObjAnim(body);
        swap_proc(g, model_leave);
        return;
    }
    step(body, &ENTER);
    let Some(v) = VIEW.as_mut().filter(|v| v.left.is_none()) else { return };
    v.place(super::mn_22EC::mn_8022F298(body) >= ENTER.start_frame + 8.0);
    for (i, r) in v.rows.iter().enumerate() {
        let on = v.lit == Some(i);
        let run = |j, mut a: AnimLoopSettings| mn_8022ED6C(j, &raw mut a);
        run(r.plate, PLATE[(i == CLEAR) as usize][on as usize]);
        if i == CLEAR {
            // the rules page's plate grows when lit, here past the panel's inner frame: its end stays where the others' are
            let end = |r: &Row| joint_no(r.holder, PLATE_END);
            super::hsd::HSD_JObjSetTranslateX(end(r), (*end(&v.rows[SORT])).translate.x);
        }
        if on {
            run(r.glow, GLOW);
            run(r.arrows, ARROWS);
        }
    }
}

/// One frame of a window of the rows' joint, without its children. True at the end.
unsafe fn step(j: *mut HSD_JObj, a: &AnimLoopSettings) -> bool {
    let done = super::mn_22EC::mn_8022F298(j) >= a.end_frame;
    if !done {
        super::mnnamenew::ext::HSD_JObjAnim(j);
    }
    done
}

unsafe extern "C" fn model_leave(g: *mut HSD_GObj) {
    if step(joint_no((*g).hsd_obj.cast(), BODY), &LEAVE) {
        HSD_GObjFree(g);
    }
}

#[cfg(test)]
mod tests {
    use super::super::nucleus_page::{PageQuery, Sort, Tab, FIGHTERS};
    use super::*;

    fn all_tabs() -> [Tab; 6] {
        [Tab::All, Tab::Fighters, Tab::Stages, Tab::Effects, Tab::Menus, Tab::Music]
    }

    #[test]
    fn sort_cycles() {
        let mut q = PageQuery::new();
        let mut seen = vec![];
        for _ in 0..5 {
            assert!(change(&mut q, SORT, 1));
            seen.push(q.sort);
        }
        assert_eq!(seen, [Sort::Newest, Sort::Downloads, Sort::Likes, Sort::Title, Sort::Updated]);
        assert!(change(&mut q, SORT, -1));
        assert_eq!(q.sort, Sort::Title);
        assert!(!change(&mut q, SORT, 0));
    }

    #[test]
    fn fighter_cycles() {
        let mut names = FIGHTERS.to_vec();
        names.sort();
        let mut q = PageQuery::new();
        for n in &names {
            assert!(change(&mut q, FIGHTER, 1));
            assert_eq!(FIGHTERS[q.fighter.unwrap() as usize], *n);
        }
        assert!(change(&mut q, FIGHTER, 1));
        assert_eq!(q.fighter, None);
        assert!(change(&mut q, FIGHTER, -1));
        assert_eq!(FIGHTERS[q.fighter.unwrap() as usize], names[26]);
    }

    #[test]
    fn show_toggles() {
        let mut q = PageQuery::new();
        for dir in [1, 1, -1, -1] {
            let was = q.can_install;
            assert!(change(&mut q, SHOW, dir));
            assert_eq!(q.can_install, !was);
        }
        assert_eq!(value(&q, SHOW), "Everything");
        q.can_install = true;
        assert_eq!(value(&q, SHOW), "Can be installed");
    }

    #[test]
    fn clear_all() {
        let mut q = PageQuery { tab: Tab::Effects, sort: Sort::Likes, fighter: Some(1), can_install: true, text: "fox".into() };
        let was = q.clone();
        assert!(!change(&mut q, CLEAR, 1) && !change(&mut q, CLEAR, -1));
        assert_eq!(q, was);
        q.clear();
        assert_eq!(q, PageQuery { tab: Tab::Effects, ..PageQuery::new() });
    }

    #[test]
    fn values() {
        let mut q = PageQuery::new();
        for want in ["Recently updated", "Newest", "Most downloaded", "Most liked", "Title"] {
            assert_eq!(value(&q, SORT), want);
            change(&mut q, SORT, 1);
        }
        assert_eq!(value(&q, FIGHTER), "Any");
        q.fighter = Some(1);
        assert_eq!(value(&q, FIGHTER), "Fox");
        assert_eq!(value(&q, CLEAR), "");
    }

    /// Fighter means nothing to stages, menus and music: it keeps its value, cannot change and is stepped over.
    #[test]
    fn fighter_is_skipped_where_it_means_nothing() {
        for tab in all_tabs() {
            let mut q = PageQuery { tab, fighter: Some(1), ..PageQuery::new() };
            let on = matches!(tab, Tab::All | Tab::Fighters | Tab::Effects);
            assert_eq!(change(&mut q, FIGHTER, 1), on);
            assert_eq!(q.fighter == Some(1), !on);
            assert_eq!(next_row(&q, SORT, 1), if on { FIGHTER } else { SHOW });
            assert_eq!(next_row(&q, SHOW, -1), if on { FIGHTER } else { SORT });
            assert_eq!((next_row(&q, CLEAR, 1), next_row(&q, SORT, -1)), (SORT, CLEAR));
        }
    }
}
