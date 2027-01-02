//! port: the looks list of the stage select: Y opens the looks of the stage under the cursor, the same page
//! as the character select's (`mnlooks.rs` draws it, `looks.rs` decides).
use super::super::looks::{self, Act, Of, Page, Preview, Room, Wearer};
use super::super::menu_parts::{gobj_free, gobj_new, show, text_on, Picture, WHITE};
use super::super::mncharsel::{lists::{plate_of, VS_PLATE}, swallow_pad};
use super::super::mnlooks::{Head, Place, Reader};
use super::super::nucleus_page::{self, Feed, Net, PageQuery};
use super::super::slippi_css;
use super::*;
use std::sync::Arc;
use std::vec::Vec;

struct Open {
    port: usize,
    of: Of,
    reader: Reader,
    stages: Arc<Vec<Wearer>>,
    feed: Feed,
    /// The site's picture of the row under the cursor, in a frame of the stage icons'; and the key of the one it is for.
    card: *mut HSD_GObj,
    /// The icon's picture: its texture and the disc's image.
    tex: (*mut HSD_TObj, *mut HSD_ImageDesc),
    pic: Option<Picture>,
    key: u32,
}

// Plain statics: the list is closed before a match, so no rollback finds anything here.
static mut OPEN: Option<Open> = None;
static mut CANVAS: i32 = -1;
static mut HINT: *mut HSD_Text = null_mut();
/// The character select's file, which has the list's plate; from the first list on.
static mut ARCHIVE: *mut HSD_Archive = null_mut();
/// Per port: the last frame's buttons, and "nothing until every button is up" after the list closed.
static mut PREV: [u32; 4] = [!0; 4];
static mut HOLD: [bool; 4] = [false; 4];

/// The stage select draws its models on this link, the last ones with 0x87.
const GX_LINK: u8 = 4;
const GX_PRIO: u8 = 0x88;

fn on() -> bool {
    !looks::shared() && !super::super::slippi_proc::sss_active()
}

/// The select's enter; `cam`: its camera.
pub(super) unsafe fn setup(cam: *mut HSD_GObj) {
    (PREV, HOLD) = ([!0; 4], [false; 4]);
    if on() {
        CANVAS = melee_runtime::tu::sislib::HSD_SisLib_803A611C(0, cam, 7, 8, 0x80, GX_LINK, GX_PRIO, 0);
        forms::setup();
        HINT = text_on(CANVAS, [-14.6, 17.4, 0.0], 0.04, WHITE);
        melee_runtime::tu::hsd_3A64::HSD_SisLib_803A6B98(HINT, 0.0, 0.0, Some("Y: stage looks"));
        if let Some(h) = nucleus_page::host() {
            (h.stages)(); // ready when the list opens
        }
    }
}

/// The select ends, with a stage, a way back or a reset.
pub(super) unsafe fn sss_end() {
    close("the select ends");
    forms::leave();
    HINT = null_mut();
    if !ARCHIVE.is_null() {
        lbArchive_80016EFC(ARCHIVE);
        ARCHIVE = null_mut();
    }
}

/// Every frame of the select, before anything else reads the pads.
pub(super) unsafe fn sss_frame() {
    if !on() {
        return;
    }
    forms::frame();
    let mut busy = 0;
    for p in 0..4 {
        let pad = get_pad(p as u8);
        let button = (*pad).button;
        let trigger = button & !PREV[p];
        PREV[p] = button;
        HOLD[p] &= button != 0;
        if OPEN.as_ref().is_some_and(|l| l.port == p) {
            if let Some(why) = step(button, trigger) {
                close(why);
            }
        } else if trigger & HSD_PAD_Y as u32 != 0 && [-1, p as i32].contains(&(mnStageSel_804D50A0 as i32).max(-1)) {
            open(p);
        }
        if HOLD[p] || OPEN.as_ref().is_some_and(|l| l.port == p) {
            swallow_pad(p);
            busy |= 1 << p; // semantics: allow(below 4)
        }
    }
    looks::set_busy_ports(busy);
    // a busy host is asked again on the next frame
    if let Some(stages) = nucleus_page::host().filter(|_| !HINT.is_null()).and_then(|h| (h.stages)()) {
        (*HINT).hidden = (OPEN.is_some() || mnStageSel_804D6CAF != 0 || under_hand(&stages).is_none()) as u8;
    }
}

fn room() -> Room {
    Room { online: slippi_css::on_sss(), teams: false, locked: false }
}

/// The stage under the hand, if it can have looks. A form is one already.
unsafe fn under_hand(stages: &[Wearer]) -> Option<Of> {
    if forms::page() != 0 {
        return None;
    }
    u8::try_from(mnStageSel_HoverStKind()).ok().map(Of::Stage).filter(|of| stages.iter().any(|s| s.of == *of))
}

/// The looks of the stage under the cursor.
unsafe fn open(port: usize) {
    // nothing while the select fades in, or once a stage is chosen
    if OPEN.is_some() || mnStageSel_804D6CA4 != 0 || mnStageSel_804D6CAF != 0 {
        return;
    }
    let Some(host) = nucleus_page::host() else { return };
    let Some(stages) = (host.stages)() else { return };
    let Some(of) = under_hand(&stages) else { return };
    if ARCHIVE.is_null() {
        ARCHIVE = lbArchive_LoadArchive(if lbLang_IsSavedLanguageUS() != 0 { c"MnSlChr.usd".as_ptr() } else { c"MnSlChr.dat".as_ptr() });
    }
    let Some(plate) = plate_of(ARCHIVE) else { return };
    (host.open)(&PageQuery { can_install: true, ..PageQuery::default() });
    let at = Place { canvas: CANVAS, gx_link: GX_LINK, gx_prio: GX_PRIO as u32, plate, plate_box: VS_PLATE, left: -4.2, bottom: -6.0, width: 14.4 };
    OPEN = Some(Open { port, of, reader: Reader::new(at), stages, feed: Feed::default(), card: null_mut(), tex: (null_mut(), null_mut()), pic: None, key: 0 });
    let l = OPEN.as_mut().unwrap();
    l.reader.build();
    l.card();
    let page = Page::of(&l.stages, Some(of), &l.feed);
    let start = page.start();
    l.reader.open(page, start);
    sfxForward();
    eprintln!("looks: open {of:?} port {}, {} rows", port + 1, l.reader.page.len());
}

unsafe fn close(why: &str) {
    let Some(l) = OPEN.as_mut() else { return };
    let (gobjs, texts) = l.reader.list.free();
    gobj_free(l.card);
    let gobjs = gobjs + !(&raw const l.card).read_volatile().is_null() as usize;
    eprintln!("looks: closed ({why}), gobjs {gobjs}, texts {texts}");
    HOLD[l.port] = true;
    OPEN = None;
    if let Some(h) = nucleus_page::host() {
        (h.close)();
    }
}

/// Why the list is to close, if it is.
unsafe fn step(button: u32, trigger: u32) -> Option<&'static str> {
    let (Some(l), Some(host)) = (OPEN.as_mut(), nucleus_page::host()) else { return None };
    if (*get_pad(l.port as u8)).err != 0 {
        return Some("no pad");
    }
    if mnStageSel_804D6CAF != 0 {
        return Some("a stage was chosen");
    }
    if l.reader.list.leaving() {
        l.reader.fold();
        show(get_jobj(l.card), false);
        return l.reader.list.gone().then_some("B");
    }
    let stages = (host.stages)().filter(|new| !Arc::ptr_eq(new, &l.stages));
    let feed = (host.feed)();
    if stages.is_some() || feed.is_some() {
        // told once, over the installed looks
        let away = feed.as_ref().is_some_and(|f| f.net == Net::Unreachable) && l.feed.net != Net::Unreachable;
        l.stages = stages.unwrap_or(l.stages.clone());
        l.feed = feed.unwrap_or(l.feed.clone());
        l.reader.renew(Page::of(&l.stages, Some(l.of), &l.feed));
        if away {
            l.reader.said = looks::empty(Net::Unreachable).into();
        }
    }
    if l.reader.list.ready() {
        match l.reader.input(button, trigger, &room(), &|_| true) {
            Some(Act::Install(post)) => (host.act)(nucleus_page::Act::Get(post)),
            Some(Act::Stop(post)) => (host.act)(nucleus_page::Act::Press(post)),
            Some(Act::Turn(of, id, on)) => (host.turn)(l.port, of, &id, on),
            Some(_) => l.reader.list.leave(),
            None => {}
        }
    }
    let Page::One(s, _) = &l.reader.page else { return Some("no stage") };
    let head = Head::Name(s.name.clone());
    l.reader.draw(head, &room(), l.feed.net);
    l.picture(host);
    None
}

impl Open {
    /// A stage icon of the select's, large, at the list's right.
    unsafe fn card(&mut self) {
        let g = gobj_new(&raw mut self.card, 4, 5);
        let icon = &(*mnStageSel_804D6C98).x20;
        let j = HSD_JObjLoadJoint(icon.joint as *mut HSD_Joint);
        HSD_GObjObject_80390A70(g, HSD_GObj_JObjKind, j.cast());
        GObj_SetupGXLink(g, Some(HSD_GObj_JObjCallback), GX_LINK, GX_PRIO as u32);
        HSD_JObjAddAnimAll(j, icon.animjoint, icon.matanim_joint, icon.shapeanim_joint);
        do_anim(j, 0);
        super::super::hsd::HSD_JObjSetTranslate(j, &Vec3 { x: 17.2, y: 0.6, z: 1.5 });
        super::super::hsd::HSD_JObjSetScale(j, &Vec3 { x: 2.5, y: 2.5, z: 1.0 });
        show(j, false);
        let (mut t, mut area) = (null_mut(), 0);
        mnStageSel_PcBestTex(j, &mut t, &mut area, 0);
        if !t.is_null() {
            self.tex = (t, (*t).imagedesc);
        }
    }

    unsafe fn picture(&mut self, host: &nucleus_page::Host) {
        let key = if let Preview::Site(key) = self.reader.page.preview(self.reader.at()) { key } else { 0 };
        if key != self.key {
            (self.key, self.pic) = (key, None);
            (host.want)(&[key]);
        }
        while let Some((key, px)) = (host.pic)() {
            if key == self.key {
                self.pic = Some(Picture::of_site(&px, 4, 3));
            }
        }
        let (t, retail) = self.tex;
        if !t.is_null() {
            (*t).imagedesc = self.pic.as_mut().map_or(retail, Picture::desc);
        }
        show(get_jobj(self.card), !t.is_null() && self.pic.is_some());
    }
}
