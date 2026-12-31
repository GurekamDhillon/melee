//! port: the looks lists of the character select: A on a portrait opens the list of that door's skins above
//! the door (`mnlooks.rs` draws it, `looks.rs` decides), with pages for its wardrobe and the stages. The door's portrait previews the
//! row under the cursor; on the wardrobe's page the fighter itself stands there (`mnfigure.rs`).
use super::super::looks::{self, Act, Change, Door, Have, Of, Page, Press, Preview, Room, Tab, Wearer};
use super::super::menu_parts::desc_at;
use super::super::mnfigure::{Figure, Stand};
use super::super::mnlooks::{Head, Place, Reader};
use super::super::nucleus_page::{self, Feed, Net, PageQuery};
use super::super::wardrobe::{Shot, Slot, TABLE};
use super::super::{skins_view, slippi_css};
use super::*;
use std::rc::Rc;
use std::sync::Arc;

/// An open list, of the port that opened it.
struct Open {
    door: usize,
    ck: i32,
    reader: Reader,
    tab: Tab,
    /// The stage or the part whose looks are open.
    one: Option<Of>,
    /// The fighter's parts.
    parts: Arc<Vec<Wearer>>,
    /// The fighter's old skins that could not be converted.
    broken: Vec<(String, String)>,
    /// What the door wore when `page` was built.
    worn: u8,
    stale: bool,
    preview: Preview,
    pic: Option<Picture>,
    /// The site's picture still to come.
    want: u32,
    /// The wardrobe's page is open.
    dressing: bool,
    /// So many frames, at the most, are left to photograph what is being saved. No press counts until then.
    saving: u32,
}

/// An install a door waits for: its fighter, the post, how many costumes there were and what it wore.
#[derive(Clone, Copy)]
struct Ordered {
    ck: i32,
    post: i64,
    from: u8,
    worn: u8,
}

/// What the lists share.
#[derive(Default)]
struct Shared {
    have: Vec<Have>,
    feed: Feed,
    stages: Arc<Vec<Wearer>>,
}

/// More than the wardrobe waits for a portrait.
const SAVING: u32 = 90;
/// A list stands in front of the doors, so the camera sees it this much larger.
const NEARER: f32 = 0.989;

// Plain statics: every list is closed before a match, so no rollback finds anything here.
static mut LISTS: [Option<Open>; 4] = [const { None }; 4];
static mut SHARED: Option<Shared> = None;
/// The fighter in a door: while its wardrobe's page is open, and then until the door wears what was put together there.
static mut STANDING: [Option<Box<Stand>>; 4] = [const { None }; 4];
static mut ORDERS: [Option<Ordered>; 4] = [None; 4];
static mut CANVAS: i32 = -1;
/// The page each port had open last.
static mut TABS: [Tab; 4] = [Tab::Skins; 4];
/// Frames since the select opened.
static mut AGE: u32 = 0;
/// Per door: no pick is put on before this frame. A dropped one can still be listed for a moment.
static mut QUIET: [u32; 4] = [0; 4];
/// Per port: the last frame's buttons, and "nothing until every button is up" after a list closed.
static mut PREV: [u32; 4] = [0; 4];
static mut HOLD: [bool; 4] = [false; 4];

/// The lists are drawn after the hands, which hold the coins, on the hands' link: they cover a coin and not a hand, which is
/// nearer.
const GX_LINK: u8 = 3;

/// The select's enter; `cam`: its camera.
pub(super) unsafe fn setup(cam: *mut HSD_GObj) {
    CANVAS = ext::HSD_SisLib_803A611C(0, cam, 7, 8, 0x80, GX_LINK, 0x81, 0);
    (AGE, ORDERS) = (0, [None; 4]);
    (PREV, HOLD, QUIET) = ([!0; 4], [false; 4], [0; 4]);
    if let Some(h) = nucleus_page::host() {
        (h.stages)(); // ready when a list opens
    }
}

pub(super) unsafe fn is_open(port: usize) -> bool {
    LISTS[port].is_some()
}

unsafe fn one_door() -> bool {
    mnCharSel_804D6CF5 == 1
}

/// The doors with a fighter of their own.
unsafe fn doors() -> usize {
    if (*mnCharSel_804D6CB0).match_type as u32 == TRAINING_MODE { 2 } else { mnCharSel_804D6CF5 as usize }
}

/// 0 human, 1 CPU, 3 closed.
unsafe fn kind_of(d: usize) -> u8 {
    if one_door() { d as u8 } else { (*door(d)).p_kind }
}

/// The pad of hand `x4`.
unsafe fn port_of(hand: usize) -> usize {
    if one_door() { mnCharSel_804D6CF0 as usize } else { hand }
}

/// None too while its coin is in a hand.
unsafe fn fighter_on(d: usize) -> Option<i32> {
    let sel = (*door(d)).sel_icon as i32;
    (sel < MNCS_NUM() && (*mnCharSel_804A0BD0[d]).x5 == 0).then(|| (*icon_at(sel as usize)).char_kind as i32)
}

/// The catalogue's number of a fighter; one past its end for any it does not have.
unsafe fn fighter_no(ck: i32) -> u8 {
    let n = skins_view::FIGHTER.map_or(-1, |f| f(ck));
    if (0..nucleus_page::FIGHTERS.len() as i32).contains(&n) { n as u8 } else { nucleus_page::FIGHTERS.len() as u8 }
}

/// A costume no other door wears.
unsafe fn free_on(d: usize, c: u8) -> bool {
    let was = (*door(d)).costume;
    (*door(d)).costume = c;
    let free = !isDuplicateCostume(d as i32);
    (*door(d)).costume = was;
    free
}

unsafe fn room() -> Room {
    Room { online: slippi_css::active(), teams: !one_door() && (*mnCharSel_804D6CB0).vs.start.rules.is_teams == 1, locked: slippi_css::block_unselect() }
}

/// Where a door's portrait is, from its joint: left, bottom, right, top. The team box ends at y -5.8.
unsafe fn portrait_box(d: usize) -> [f32; 4] {
    let j = skin_portrait_joint(d as i32);
    if j.is_null() {
        return [0.0; 4];
    }
    let mut at: Vec3 = core::mem::zeroed();
    ext::lb_8000B1CC(j, null_mut(), &mut at);
    // the mesh of the VS doors and of the one-door selects
    let [x, bottom, top] = if one_door() { [16.4, -21.7, 0.0] } else { [14.2, -22.1, -3.1] };
    [at.x, at.y + bottom, at.x + x, (at.y + top).min(-5.8)] // semantics: allow(menu drawing)
}

/// A of hand `hand`, after every spot of the select's own had its turn (`taken`: one of them took it). True: a list opened.
pub(super) unsafe fn press(hand: usize, taken: bool) -> bool {
    if looks::shared() {
        return false;
    }
    let doors: Vec<Door> = (0..doors()).map(|d| Door { portrait: portrait_box(d), kind: kind_of(d), fighter: fighter_on(d).is_some() }).collect();
    let c = mnCharSel_804A0BC0[hand];
    let p = Press { hand: ((*c).xC, (*c).x10), own: hand, taken, age: AGE, locked: slippi_css::block_unselect() };
    let Some(d) = looks::portrait_door(&p, &doors) else { return false };
    let port = port_of(hand);
    if LISTS.iter().flatten().any(|l| l.door == d) {
        ext::lbAudioAx_80024030(3);
        return false;
    }
    open(port, d);
    swallow_pad(port);
    true
}

unsafe fn open(port: usize, d: usize) {
    let Some(ck) = fighter_on(d) else { return };
    let host = nucleus_page::host();
    if LISTS.iter().all(Option::is_none) {
        SHARED = Some(Shared { have: installed(), ..Shared::default() });
        if let Some(h) = host {
            // one question for every list and page
            (h.open)(&PageQuery { can_install: true, ..PageQuery::default() });
        }
    }
    let plate = if one_door() { desc_at((*css_models).regend_menu.joint, null_mut(), &mut 0x4A).map(|p| p.0) } else { vs_plate(css_models) };
    let Some(plate) = plate else { return };
    let door_box = portrait_box(d);
    let at = Place {
        canvas: CANVAS,
        gx_link: GX_LINK,
        gx_prio: 0x81,
        plate,
        plate_box: if one_door() { [0.0, -3.72, 11.6, 13.56] } else { VS_PLATE },
        left: (door_box[0] - 0.2) * NEARER,
        bottom: -1.0,
        width: (door_box[2] - door_box[0] + 0.4) * NEARER,
    };
    LISTS[port] = Some(Open {
        door: d,
        ck,
        reader: Reader::new(at),
        tab: TABS[port],
        one: None,
        parts: Arc::default(),
        broken: Vec::new(),
        worn: (*door(d)).costume,
        stale: false,
        preview: Preview::Door,
        pic: None,
        want: 0,
        dressing: false,
        saving: 0,
    });
    let l = LISTS[port].as_mut().unwrap();
    l.reader.build();
    l.fresh();
    hand(port, false);
    sfxForward();
    eprintln!("looks: open door {} port {}, {} rows", d + 1, port + 1, l.reader.page.len());
}

/// The plate of the VS select's name list: left, bottom, right and top; and its descriptor.
pub(in super::super) const VS_PLATE: [f32; 4] = [0.0, -5.22, 11.6, 12.06];
unsafe fn vs_plate(models: *mut MnSelectChrModels) -> Option<*mut HSD_Joint> {
    Some(desc_at((*models).menu.joint, null_mut(), &mut 0x70)?.0)
}

/// The same from a character select's archive.
pub(in super::super) unsafe fn plate_of(archive: *mut HSD_Archive) -> Option<*mut HSD_Joint> {
    let table = ext::HSD_ArchiveGetPublicAddress(archive, c"MnSelectChrDataTable".as_ptr()) as *mut MnSelectChrDataTable;
    if table.is_null() { None } else { vs_plate(addr_of_mut!((*table).models)) }
}

/// The hand of a port whose list is open is out of the way: the highlight is its cursor, and the portrait the preview.
unsafe fn hand(port: usize, on: bool) {
    super::super::menu_parts::show(get_jobj((*mnCharSel_804A0BC0[if one_door() { 0 } else { port }]).gobj), on);
}

fn installed() -> Vec<Have> {
    unsafe { skins_view::ROWS }.map_or(Vec::new(), |f| f())
}

unsafe fn close(port: usize, why: &str) {
    let Some(l) = LISTS[port].as_mut() else { return };
    l.undress();
    // the door shows what it wears again, before the list's picture goes
    mnCharSel_8025DB34(l.door as u8);
    let (gobjs, texts) = l.reader.list.free();
    LISTS[port] = None;
    eprintln!("looks: closed ({why}), gobjs {gobjs}, texts {texts}");
    HOLD[port] = true;
    hand(port, true);
    if LISTS.iter().all(Option::is_none) {
        SHARED = None;
        if let Some(h) = nucleus_page::host() {
            (h.close)();
        }
    }
}

/// The select ends, with a match, a way back or a reset.
pub(super) unsafe fn close_all(why: &str) {
    (0..4).for_each(|p| close(p, why));
    (0..4).for_each(|d| stand_down(d));
}

pub(super) unsafe fn exit() {
    close_all("exit");
    if looks::shared() {
        // both machines' logs say the same here (page_check.sh pair)
        let worn: Vec<u8> = (0..doors()).filter(|d| kind_of(*d) != 3).map(|d| (*door(d)).costume).collect();
        eprintln!("looks: shared select left, colours {worn:?}");
    }
}

/// Every frame of the select, before anything else reads the pads.
pub(super) unsafe fn css_frame() {
    AGE = AGE.saturating_add(1);
    if mnCharSel_804D6CF6 != 0 {
        return close_all("the select ends");
    }
    news();
    if AGE % 30 == 0 { // semantics: allow(a constant)
        picks_on();
    }
    let mut busy = 0;
    for p in 0..4 {
        let button = (*pad(p)).button;
        let trigger = button & !PREV[p];
        PREV[p] = button;
        HOLD[p] &= button != 0;
        if let Some(l) = LISTS[p].as_mut() {
            if let Some(why) = l.step(p, button, trigger) {
                close(p, why);
            }
        }
        if LISTS[p].is_some() || HOLD[p] {
            swallow_pad(p);
            busy |= 1 << p; // semantics: allow(below 4)
        }
    }
    (0..doors()).for_each(|d| standing(d));
    looks::set_busy_ports(busy);
    pictures();
}

/// The fighter in door `d`, after the lists.
unsafe fn standing(d: usize) {
    let list = LISTS.iter().flatten().find(|l| l.door == d);
    // the page puts the picture in the door itself
    let mut put = list.is_none_or(|l| l.reader.list.leaving());
    if !list.is_some_and(|l| l.dressing) {
        let (Some(h), r) = (nucleus_page::host(), room()) else { return };
        if r.teams || r.locked {
            return stand_down(d); // what was put together waits until it can be worn
        }
        let is = |ck, costume| fighter_on(d) == Some(ck) && (*door(d)).costume == costume;
        match (h.change)(d) {
            Change::Busy => put = false,
            Change::Coming { ck, was } if is(ck, was) => pose(d, ck, None),
            Change::Here { ck, was, new } if is(ck, was) => {
                let (n, picks) = costumes(d as i32);
                let c = new.unwrap_or_else(|| looks::without(0, n, &picks, &mut |c| free_on(d, c)));
                if free_on(d, c) {
                    wear(d, c);
                }
                return stand_down(d);
            }
            _ => return stand_down(d),
        }
    }
    let Some(s) = STANDING[d].as_mut() else { return };
    s.step();
    if put {
        portrait(d, s.desc());
    }
}

/// Who stands in door `d` is `new` from now on, if there is one, and is seen from `at`.
unsafe fn stand(d: usize, at: Option<Shot>, new: Option<Rc<Figure>>) {
    let Some(at) = at else { return };
    if let Some(f) = new {
        STANDING[d].get_or_insert_with(|| Stand::new(at)).show(&f);
    }
    if let Some(s) = STANDING[d].as_mut() {
        s.look(at);
    }
}

/// The same for the portrait of a new skin: the fighter is seen as a whole, and its picture is taken once it stands still. The last figure
/// can come only now.
unsafe fn pose(d: usize, ck: i32, new: Option<Rc<Figure>>) {
    let (Some(h), at) = (nucleus_page::host(), shot(ck, None)) else { return };
    stand(d, at, new);
    let last = (h.pose)(d, STANDING[d].as_mut().and_then(|s| s.drawn()));
    stand(d, at, last);
}

/// Door `d` has its portrait again.
unsafe fn stand_down(d: usize) {
    if let Some(mut s) = STANDING[d].take() {
        mnCharSel_8025DB34(d as u8); // before the figure's picture goes
        eprintln!("looks: the fighter left door {}, gobjs {}", d + 1, s.free());
    }
}

/// `pic` in place of door `d`'s portrait. Retail's next request puts the door's own back.
unsafe fn portrait(d: usize, pic: Option<*mut HSD_ImageDesc>) {
    let Some(pic) = pic else { return };
    let (mut t, mut area) = (null_mut(), 0);
    mnCharSel_PcBestTex(skin_portrait_joint(d as i32), &mut t, &mut area, 0);
    if !t.is_null() {
        (*t).imagedesc = pic;
    }
}

/// From where the fighter in a door is seen. None: one without a wardrobe.
unsafe fn shot(ck: i32, slot: Option<Slot>) -> Option<Shot> {
    TABLE.fighters.get(fighter_no(ck) as usize).map(|f| f.shot(slot))
}

/// New skins in the game, and the site's answer.
unsafe fn news() {
    if ORDERS.iter().any(Option::is_some) || SHARED.is_some() {
        let g = skins_view::generation();
        static mut SEEN: u64 = 0;
        if SEEN != g {
            SEEN = g;
            let have = installed();
            (0..4).for_each(|d| deliver(d, &have));
            if let Some(s) = SHARED.as_mut() {
                s.have = have;
            }
            LISTS.iter_mut().flatten().for_each(|l| l.stale = true);
        }
    }
    let Some(s) = SHARED.as_mut() else { return };
    let host = nucleus_page::host();
    if let Some(stages) = host.and_then(|h| (h.stages)()).filter(|new| !Arc::ptr_eq(new, &s.stages)) {
        s.stages = stages;
        LISTS.iter_mut().flatten().for_each(|l| l.stale = true);
    }
    if let Some(f) = host.and_then(|h| (h.feed)()) {
        // told once, over the installed skins
        let away = f.net == Net::Unreachable && s.feed.net != Net::Unreachable;
        s.feed = f;
        for l in LISTS.iter_mut().flatten() {
            l.stale = true;
            if away {
                l.reader.said = looks::empty(Net::Unreachable).into();
            }
        }
    }
}

/// No door waits for `post` any more.
unsafe fn forget(post: i64) {
    ORDERS.iter_mut().filter(|o| o.is_some_and(|o| o.post == post)).for_each(|o| *o = None);
}

/// A skin door `d` waits for has arrived: it wears it, if nothing changed meanwhile.
unsafe fn deliver(d: usize, have: &[Have]) {
    let Some(o) = ORDERS[d] else { return };
    let Some(c) = looks::arrived(have, fighter_no(o.ck), o.post, o.from) else { return };
    ORDERS[d] = None;
    let r = room();
    if fighter_on(d) == Some(o.ck) && (*door(d)).costume == o.worn && !r.teams && !r.locked && free_on(d, c) {
        wear(d, c);
        chose(d, o.ck);
    }
}

unsafe fn wear(d: usize, c: u8) {
    (*door(d)).costume = c;
    mnCharSel_8025DB34(d as u8);
}

/// The player gave door `d` what it wears.
unsafe fn chose(d: usize, ck: i32) {
    if let Some(h) = nucleus_page::host() {
        (h.chose)(d, ck, (*door(d)).costume);
    }
}

/// A picked skin is worn wherever its colour is. A door can have the bare colour all the same: it came from the last match
/// or from chance, or the picks were not to be had when it was given (they never keep the game waiting).
unsafe fn picks_on() {
    let r = room();
    if r.teams || r.locked || looks::shared() {
        return;
    }
    for d in 0..doors() {
        // (an open wardrobe goes on with what the door wears)
        let dressing = LISTS.iter().flatten().any(|l| l.door == d && l.dressing);
        let Some(ck) = fighter_on(d).filter(|_| kind_of(d) != 3 && AGE >= QUIET[d] && !dressing) else { continue };
        if let Some(p) = skins_view::picks(d, ck).iter().find(|p| p.0 == (*door(d)).costume && free_on(d, p.1)) {
            wear(d, p.1);
        }
    }
}

/// Ask for the pictures under the cursors, and hand out those that came.
unsafe fn pictures() {
    let (Some(h), true) = (nucleus_page::host(), SHARED.is_some()) else { return };
    let mut keys = [0; 4];
    for (k, l) in keys.iter_mut().zip(LISTS.iter().flatten()) {
        *k = l.want;
    }
    (h.want)(&keys);
    while let Some((key, px)) = (h.pic)() {
        for l in LISTS.iter_mut().flatten().filter(|l| l.want == key) {
            // the shape of a portrait
            (l.pic, l.want) = (Some(Picture::of_site(&px, 136, 188)), 0);
        }
    }
}

impl Open {
    /// Why the list is to close, if it is.
    unsafe fn step(&mut self, port: usize, button: u32, trigger: u32) -> Option<&'static str> {
        if (*pad(port)).err != 0 {
            return Some("no pad");
        }
        if fighter_on(self.door) != Some(self.ck) || kind_of(self.door) == 3 {
            return Some("no fighter");
        }
        if self.reader.list.leaving() {
            self.reader.fold();
            return self.reader.list.gone().then_some("B");
        }
        if self.reader.list.ready() && self.saving == 0 {
            let turn = (trigger & HSD_PAD_R as u32 != 0) as isize - (trigger & HSD_PAD_L as u32 != 0) as isize;
            let d = self.door;
            if turn != 0 {
                self.undress();
                self.tab = self.tab.turn(turn);
                (TABS[port], self.one) = (self.tab, None);
                self.fresh();
                sfxMove();
            } else if let Some(act) = self.reader.input(button, trigger, &room(), &|c| free_on(d, c)) {
                self.act(port, act);
            }
            if self.reader.list.leaving() {
                return None;
            }
        }
        // an empty answer can also be a busy one
        if AGE % 30 == 0 { // semantics: allow(a constant)
            let b = skins_view::BROKEN.map_or(Vec::new(), |f| f(self.ck));
            if !b.is_empty() && b != self.broken {
                (self.broken, self.stale) = (b, true);
            }
        }
        if let Some(why) = self.dress() {
            self.reader.said = why;
        }
        if let Some(parts) = self.new_parts() {
            (self.parts, self.stale) = (parts, true);
        }
        if self.stale || self.worn != (*door(self.door)).costume {
            let page = self.page();
            if let Some(act) = self.reader.renew(page) {
                self.act(port, act);
            }
        }
        self.show(self.reader.page.preview(self.reader.at()));
        let net = SHARED.as_ref().map_or(Net::Ready, |s| s.feed.net);
        let head = if let Page::One(s, _) = &self.reader.page { Head::Name(s.name.clone()) } else { Head::Pages(self.tab) };
        self.reader.draw(head, &room(), net);
        // the list says it; the select writes it whenever the door changes
        let mark = SKIN_MARK[self.door];
        if !mark.is_null() {
            (*mark).hidden = 1;
        }
        None
    }

    unsafe fn act(&mut self, port: usize, act: Act) {
        let d = self.door;
        let host = nucleus_page::host();
        let send = |a| if let Some(h) = host { (h.act)(a) };
        match act {
            Act::Wear(c) => {
                wear(d, c);
                chose(d, self.ck);
            }
            Act::TakeOff => {
                let (worn, (n, mut picks)) = ((*door(d)).costume, costumes(d as i32));
                if picks.iter().any(|p| p.1 == worn) {
                    picks.retain(|p| p.1 != worn);
                    skins_view::drop_pick(self.ck, worn);
                    QUIET[d] = AGE + 60;
                }
                wear(d, looks::without(skins_view::retail_color(self.ck, worn as i32) as u8, n, &picks, &mut |c| free_on(d, c)));
                chose(d, self.ck);
            }
            Act::Install(post) => {
                if self.tab == Tab::Skins {
                    forget(post); // another door's that failed
                    ORDERS[d] = Some(Ordered { ck: self.ck, post, from: costumes(d as i32).0, worn: (*door(d)).costume });
                }
                send(nucleus_page::Act::Get(post));
            }
            Act::Stop(post) => {
                forget(post);
                send(nucleus_page::Act::Press(post));
            }
            Act::Open(of) => {
                self.one = Some(of);
                self.fresh();
            }
            Act::Back => {
                let was = self.one.take();
                let page = self.page();
                let at = page.find(was);
                self.reader.open(page, at);
            }
            Act::Turn(of, id, on) => {
                if let Some(h) = host {
                    (h.turn)(d, of, &id, on);
                }
            }
            Act::Keep => {
                if let Some(h) = host {
                    (h.keep)(d);
                }
                (self.saving, self.reader.said) = (SAVING, looks::SAVING.into());
            }
            Act::Close => {
                self.undress();
                self.reader.list.leave();
                self.show(Preview::Door);
                hand(port, true);
            }
            Act::Move(_) | Act::Refuse(_) => {}
        }
    }

    /// The page from its first row, or the one that is on.
    unsafe fn fresh(&mut self) {
        let says = self.dress();
        self.parts = self.new_parts().unwrap_or(self.parts.clone());
        let page = self.page();
        let at = page.start();
        self.reader.open(page, at);
        self.reader.said = says.unwrap_or_default();
    }

    /// The wardrobe's page, every frame: the fighter in the door wears what its rows say, and is seen from where the one under the
    /// cursor shows best. What there is to say.
    unsafe fn dress(&mut self) -> Option<String> {
        let host = nucleus_page::host().filter(|_| self.tab == Tab::Wardrobe)?;
        self.dressing = true;
        let (d, page, at) = (self.door, &self.reader.page, self.reader.at());
        let (new, why) = match (host.dress)(d, self.ck, (*door(d)).costume, page.tries(at)) {
            Some(Err(why)) => (None, Some(why)),
            new => (new.and_then(Result::ok), None),
        };
        let shot = shot(self.ck, page.slot(at));
        self.saving = if why.is_some() { 0 } else { self.saving.saturating_sub(1) };
        if self.saving > 0 { pose(d, self.ck, new) } else { stand(d, shot, new) }
        why
    }

    /// The wardrobe's page is left: a skin is made of what was changed there, and [`standing`] waits for it.
    unsafe fn undress(&mut self) {
        if let (true, Some(h)) = (std::mem::take(&mut self.dressing), nucleus_page::host()) {
            (h.left)(self.door);
        }
    }

    unsafe fn new_parts(&self) -> Option<Arc<Vec<Wearer>>> {
        let host = nucleus_page::host().filter(|_| self.tab == Tab::Wardrobe)?;
        // the door is the player's place in the match, whichever pad it has
        (host.parts)(fighter_no(self.ck), self.door).filter(|new| !Arc::ptr_eq(new, &self.parts))
    }

    unsafe fn page(&mut self) -> Page {
        let Some(s) = SHARED.as_ref() else { return Page::Skins(Vec::new()) };
        (self.worn, self.stale) = ((*door(self.door)).costume, false);
        match self.tab {
            Tab::Skins => {
                let (f, picks) = (fighter_no(self.ck), skins_view::picks(self.door, self.ck));
                let have: Vec<Have> = s.have.iter().filter(|h| h.fighter != f || !picks.contains(&(skins_view::NOWHERE, h.costume))).cloned().collect();
                Page::Skins(looks::looks(f, self.worn, &have, &s.feed.rows, &s.feed.states, &self.broken))
            }
            Tab::Wardrobe => Page::of(&self.parts, self.one, &s.feed),
            Tab::Stages => Page::of(&s.stages, self.one, &s.feed),
        }
    }

    /// The door's portrait: the row's own picture over what the door wears.
    unsafe fn show(&mut self, p: Preview) {
        if p != self.preview {
            self.preview = p;
            // retail's request puts the door's own picture back
            mnCharSel_8025DB34(self.door as u8);
            (self.pic, self.want) = (None, 0);
            match p {
                Preview::Door => {}
                Preview::Site(key) => self.want = key,
                Preview::Costume(c) => {
                    let hud = (*icon_at((*door(self.door)).sel_icon as usize)).ft_hudindex as i32;
                    mnCharSel_8025D5AC(self.door as i32, hud + skins_view::art_row(self.ck, c as i32) * 0x1E, 0);
                    self.pic = own_art(self.ck, c as i32);
                }
            }
        }
        let pic = match self.pic.as_mut() {
            Some(pic) => Some(pic.desc()),
            None if matches!(p, Preview::Costume(_)) => None,
            None => STANDING[self.door].as_mut().and_then(|s| s.desc()),
        };
        portrait(self.door, pic);
    }
}
