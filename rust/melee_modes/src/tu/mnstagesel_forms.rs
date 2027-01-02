//! port: the pages of the stage select. L and R go through Normal, Battlefield, Omega, Smashville and Town and City; on a
//! page every stage that has such a form here keeps its place and shows a picture of it, and the others are hidden.
//! A form is a file that stands in for Battlefield or Final Destination (`melee::stage_forms` finds and loads them).
use super::super::looks;
use super::super::menu_badge;
use super::super::menu_parts::{show, Picture};
use super::super::nucleus_page;
use super::super::slippi_css;
use super::*;
use std::sync::Arc;
use std::vec::Vec;

/// The first eight bytes of the SHA-256 of a form's file without its label.
pub type Id = [u8; 8];

#[derive(Clone, PartialEq, Debug)]
pub struct Form {
    pub id: Id,
    /// The stage it is a form of.
    pub stage: u8,
    /// Its page, from 1.
    pub page: usize,
    /// Its picture: RGB565 as GX reads it.
    pub size: (u16, u16),
    pub icon: Arc<[u8]>,
}

impl Form {
    pub fn moves(&self) -> bool {
        moves(self.page)
    }
}

/// The pages from 1. The ground of the last two moves, so both players of a match need the file.
/// The disc's font has no "&".
pub const PAGES: [&str; 5] = ["Normal", "Battlefield", "Omega", "Smashville", "Town and City"];

pub fn moves(page: usize) -> bool {
    page > 2
}

/// The stage that a form of this page loads as.
pub fn carrier(page: usize) -> u16 {
    if page == 2 { 0x20 } else { 0x1F }
}

struct Open {
    forms: Arc<Vec<Form>>,
    rows: Vec<Row>,
    /// "STAGE SELECT", which the strip's own title replaces on a page. Slippi's file of the select has none.
    title: Option<(*mut HSD_TObj, *mut HSD_ImageDesc)>,
    blank: Picture,
    /// What the strip shows: the pages and the open one's place among them.
    strip: Option<(Vec<usize>, usize)>,
}

struct Row {
    /// Its state on the Normal page.
    state: u8,
    tex: (*mut HSD_TObj, *mut HSD_ImageDesc),
    /// Its form on this page, in `forms`.
    form: Option<usize>,
    pic: Option<Picture>,
}

// Plain statics, as the looks list's: nothing of it is there in a match.
static mut OPEN: Option<Open> = None;
/// The page that is open, and was when the last stage was chosen.
static mut PAGE: usize = 0;
/// The select's backdrop, which has the title.
pub(super) static mut BACKDROP: *mut HSD_JObj = null_mut();

const TITLE: (u16, u16) = (232, 16);

/// The title's texture.
unsafe fn title(j: *mut HSD_JObj) -> Option<*mut HSD_TObj> {
    let mut d = HSD_JObjGetDObj(j) as *mut HSD_DObj;
    while !d.is_null() {
        let t = if (*d).mobj.is_null() { null_mut() } else { (*(*d).mobj).tobj };
        if !t.is_null() && !(*t).imagedesc.is_null() && ((*(*t).imagedesc).width, (*(*t).imagedesc).height) == TITLE {
            return Some(t);
        }
        d = (*d).next;
    }
    None
}

/// The select's enter, once its icons stand.
pub(super) unsafe fn setup() {
    let backdrop = core::mem::replace(&mut BACKDROP, null_mut());
    OPEN = None;
    if mnStageSel_MexActive != 0 || backdrop.is_null() {
        return; // an m-ex select has pages of its own
    }
    let rows = (0..NUM_STAGES_RETAIL as usize).map(|i| {
        let row = mnStageSel_803F06D0[i];
        let (mut t, mut area) = (null_mut(), 0);
        mnStageSel_PcBestTex(row.x0, &mut t, &mut area, 0);
        Row { state: row.x8, tex: (t, if t.is_null() { null_mut() } else { (*t).imagedesc }), form: None, pic: None }
    });
    OPEN = Some(Open { forms: Arc::default(), rows: rows.collect(), title: title(backdrop).map(|t| (t, (*t).imagedesc)), blank: Picture::new(8, 8, 0), strip: None });
}

/// The select ends. The pictures go with it, so the icons have their own again.
pub(super) unsafe fn leave() {
    if let Some(o) = OPEN.as_mut() {
        o.rows.iter().filter(|r| !r.tex.0.is_null()).for_each(|r| (*r.tex.0).imagedesc = r.tex.1);
        if let Some((t, own)) = o.title {
            (*t).imagedesc = own;
        }
    }
    OPEN = None;
    menu_badge::strip_free();
}

impl Open {
    /// The form of row `i` on a page, if the match that comes can have it.
    unsafe fn form(&self, page: usize, i: usize) -> Option<usize> {
        let stage = mnStageSel_803F06D0[i].stkind;
        let can = self.rows[i].state >= 2 && (!slippi_css::on_sss() || slippi_css::stage_allowed(carrier(page)));
        self.forms.iter().position(|f| can && (f.page, f.stage as i32) == (page, stage))
    }

    unsafe fn turn(&mut self, page: usize) {
        for i in 0..self.rows.len() {
            let form = if page == 0 { None } else { self.form(page, i) };
            let r = &mut self.rows[i];
            r.form = form;
            r.pic = form.map(|f| {
                let f = &self.forms[f];
                let mut p = Picture::new(f.size.0 as usize, f.size.1 as usize, 4);
                p.write(&f.icon);
                p
            });
            let row = &mut mnStageSel_803F06D0[i];
            row.x8 = if page == 0 { r.state } else { form.map_or(0, |_| 2) };
            show(row.x0, row.x8 != 0);
        }
        // the cursor is on nothing until it is read again
        mnStageSel_804D6CAE = mnStageSel_IconCount;
        PAGE = page;
    }

    /// The pages that have a stage, and the open one's place among them.
    unsafe fn pages(&self) -> (Vec<usize>, usize) {
        let pages: Vec<usize> = (0..PAGES.len()).filter(|&p| self.has(p)).collect();
        let at = pages.iter().position(|&p| p == page()).unwrap_or(0);
        (pages, at)
    }

    unsafe fn has(&self, page: usize) -> bool {
        page == 0 || (0..self.rows.len()).any(|i| self.form(page, i).is_some())
    }
}

/// Every frame of the select, before the looks list: what there is may change.
pub(super) unsafe fn frame() {
    let Some(o) = OPEN.as_mut() else { return };
    let off = looks::shared() || super::super::slippi_proc::sss_active();
    let forms = nucleus_page::host().filter(|_| !off).map(|h| (h.forms)()).unwrap_or_default();
    if mnStageSel_804D6CAF == 0 && !Arc::ptr_eq(&forms, &o.forms) && *forms != *o.forms {
        o.forms = forms;
        // the page that was open may have nothing in this match
        let page = if o.has(PAGE) { PAGE } else { 0 };
        if page != 0 || o.rows.iter().any(|r| r.form.is_some()) {
            o.turn(page);
        }
    }
    for r in o.rows.iter_mut().filter(|r| !r.tex.0.is_null()) {
        (*r.tex.0).imagedesc = r.pic.as_mut().map_or(r.tex.1, Picture::desc);
    }
    let page = page();
    if let Some((t, own)) = o.title {
        (*t).imagedesc = if page == 0 { own } else { o.blank.desc() };
    }
    let strip = Some(o.pages()).filter(|(pages, _)| pages.len() > 1 && mnStageSel_804D6CAF == 0);
    if strip != o.strip {
        match &strip {
            Some((pages, at)) => {
                let names: Vec<&str> = pages.iter().map(|&p| PAGES[p]).collect();
                // the disc's title stays where it is there
                let title = match page {
                    0 if o.title.is_some() => "",
                    0 => "Stage Select",
                    p => PAGES[p],
                };
                menu_badge::strip(title, &names, *at);
            }
            None => menu_badge::strip_free(),
        }
        o.strip = strip;
    }
    menu_badge::strip_frame();
}

/// The page that is open, 0: Normal.
pub fn page() -> usize {
    unsafe { if (*&raw const OPEN).as_ref().is_some_and(|o| o.rows.iter().any(|r| r.form.is_some())) { PAGE } else { 0 } }
}

/// L or R was pressed: the page before or after.
pub(super) unsafe fn flip() -> bool {
    let Some(o) = OPEN.as_mut() else { return false };
    let step = match mnStageSel_804D6CA0 & (HSD_PAD_L | HSD_PAD_R) as u32 {
        b if b == HSD_PAD_R as u32 => 1,
        b if b == HSD_PAD_L as u32 => -1,
        _ => return false,
    };
    let (pages, at) = o.pages();
    if pages.len() < 2 {
        return false;
    }
    o.turn(pages[(at as i32 + step).rem_euclid(pages.len() as i32) as usize]);
    // the icons still hold the pictures of the page before, which are gone
    frame();
    lbAudioAx_80024030(2);
    eprintln!("stage select: page {}", PAGES[PAGE]);
    true
}

/// On a page: whether Random may draw row `i`.
pub(super) unsafe fn random(i: i32) -> Option<bool> {
    (page() != 0).then(|| (*&raw const OPEN).as_ref().is_some_and(|o| o.rows.get(i as usize).is_some_and(|r| r.form.is_some())))
}

/// The stage that row `i` loads.
pub(super) unsafe fn stkind(i: i32) -> i32 {
    match page() {
        0 => mnStageSel_803F06D0[i as usize].stkind,
        p => carrier(p) as i32,
    }
}

/// While the select is open: the form under the cursor.
pub fn hovered() -> Option<Option<Id>> {
    unsafe { (*&raw const OPEN).as_ref().map(|_| of(mnStageSel_804D6CAE)) }
}

/// The form of row `i`.
pub(super) unsafe fn of(i: i32) -> Option<Id> {
    let o = (*&raw const OPEN).as_ref()?;
    Some(o.forms[o.rows.get(i as usize)?.form?].id)
}
