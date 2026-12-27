//! port: the looks lists of the character select (`MELEE_LOOKS=1`): A on a portrait opens the list of that door's skins above
//! the door (`mnlooks.rs` draws it, `looks.rs` decides). The door's portrait previews the row under the cursor.
use super::super::looks::{self, Act, Door, Have, Held, Key, Page, Press, Preview, Room, LINES};
use super::super::menu_parts::{desc_at, Cursor};
use super::super::mnlooks::{List, Place};
use super::super::nucleus_page::{self, rgba_to_gx, Feed, Net, PageQuery, Tab, PIC_H, PIC_W};
use super::super::gm_1A36::{PAD_STICK_DOWN, PAD_STICK_LEFT, PAD_STICK_RIGHT, PAD_STICK_UP};
use super::super::{skins_view, slippi_css};
use super::*;

/// An open list, of the port that opened it.
struct Open {
    door: usize,
    ck: i32,
    list: List,
    page: Page,
    /// The fighter's old skins that could not be converted.
    broken: Vec<(String, String)>,
    /// What the door wore when `page` was built.
    worn: u8,
    stale: bool,
    cursor: Cursor,
    held: Held,
    /// Why the last A did nothing, or what happened to the site: until the next press.
    said: String,
    preview: Preview,
    pic: Option<Picture>,
    /// The site's picture still to come.
    want: u32,
    /// Closed by the player, and still folding up.
    leaving: bool,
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
}

/// A list stands in front of the doors, so the camera sees it this much larger.
const NEARER: f32 = 0.989;

// Plain statics: every list is closed before a match, so no rollback finds anything here.
static mut LISTS: [Option<Open>; 4] = [const { None }; 4];
static mut SHARED: Option<Shared> = None;
static mut ORDERS: [Option<Ordered>; 4] = [None; 4];

/// No door waits for `post` any more.
unsafe fn forget(post: i64) {
    ORDERS.iter_mut().filter(|o| o.is_some_and(|o| o.post == post)).for_each(|o| *o = None);
}
static mut CANVAS: i32 = -1;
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
    [at.x, at.y + bottom, at.x + x, (at.y + top).min(-5.8)]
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
    nd_swallow(port);
    true
}

unsafe fn open(port: usize, d: usize) {
    let Some(ck) = fighter_on(d) else { return };
    let host = nucleus_page::host();
    if LISTS.iter().all(Option::is_none) {
        SHARED = Some(Shared { have: installed(), feed: Feed::default() });
        if let Some(h) = host {
            (h.open)(&PageQuery { tab: Tab::Fighters, can_install: true, ..PageQuery::default() });
        }
    }
    let (root, mut n) = if one_door() { ((*css_models).regend_menu.joint, 0x4A) } else { ((*css_models).menu.joint, 0x70) };
    let Some((plate, _)) = desc_at(root, null_mut(), &mut n) else { return };
    let door_box = portrait_box(d);
    let at = Place {
        canvas: CANVAS,
        gx_link: GX_LINK,
        plate,
        plate_box: if one_door() { [0.0, -3.72, 11.6, 13.56] } else { [0.0, -5.22, 11.6, 12.06] },
        left: (door_box[0] - 0.2) * NEARER,
        bottom: -1.0,
        width: (door_box[2] - door_box[0] + 0.4) * NEARER,
    };
    let title = if ext::lbLang_IsSavedLanguageUS() != 0 && (*door(d)).sel_icon == 0x16 { addr_of!(mnCharSel_803F0A48.gnw_name) as *const i8 } else { ext::gm_80160980(ck as u8) };
    LISTS[port] = Some(Open {
        door: d,
        ck,
        list: List::new(at),
        page: Page::Skins(Vec::new()),
        broken: Vec::new(),
        worn: (*door(d)).costume,
        stale: false,
        cursor: Cursor::default(),
        held: Held::default(),
        said: String::new(),
        preview: Preview::Door,
        pic: None,
        want: 0,
        leaving: false,
    });
    let l = LISTS[port].as_mut().unwrap();
    l.list.build(core::ffi::CStr::from_ptr(title));
    l.rebuild();
    // on the skin it wears
    l.cursor.go(l.page.start(), l.page.len(), LINES);
    hand(port, false);
    sfxForward();
    eprintln!("looks: open door {} port {}, {} rows", d + 1, port + 1, l.page.len());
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
    // the door shows what it wears again, before the list's picture goes
    mnCharSel_8025DB34(l.door as u8);
    let (gobjs, texts) = l.list.free();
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
pub(super) unsafe fn frame() {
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
            if let Some(why) = l.frame(p, button, trigger) {
                close(p, why);
            }
        }
        if LISTS[p].is_some() || HOLD[p] {
            nd_swallow(p);
            busy |= 1 << p; // semantics: allow(below 4)
        }
    }
    looks::set_busy_ports(busy);
    pictures();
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
    if let Some(f) = nucleus_page::host().and_then(|h| (h.feed)()) {
        // told once, over the installed skins
        let away = f.net == Net::Unreachable && s.feed.net != Net::Unreachable;
        s.feed = f;
        for l in LISTS.iter_mut().flatten() {
            l.stale = true;
            if away {
                l.said = looks::empty(Net::Unreachable).into();
            }
        }
    }
}

/// A skin door `d` waits for has arrived: it wears it, if nothing changed meanwhile.
unsafe fn deliver(d: usize, have: &[Have]) {
    let Some(o) = ORDERS[d] else { return };
    let Some(c) = looks::arrived(have, fighter_no(o.ck), o.post, o.from) else { return };
    ORDERS[d] = None;
    let r = room();
    if fighter_on(d) == Some(o.ck) && (*door(d)).costume == o.worn && !r.teams && !r.locked && free_on(d, c) {
        wear(d, c);
    }
}

unsafe fn wear(d: usize, c: u8) {
    (*door(d)).costume = c;
    mnCharSel_8025DB34(d as u8);
}

/// A picked skin is worn wherever its colour is. A door can have the bare colour all the same: it came from the last match
/// or from chance, or the picks were not to be had when it was given (they never keep the game waiting).
unsafe fn picks_on() {
    let r = room();
    if r.teams || r.locked || looks::shared() {
        return;
    }
    for d in 0..doors() {
        let Some(ck) = fighter_on(d).filter(|_| kind_of(d) != 3 && AGE >= QUIET[d]) else { continue };
        if let Some(p) = skins_view::picks(ck).iter().find(|p| p.0 == (*door(d)).costume && free_on(d, p.1)) {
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
            // a portrait stands in the middle of the site's wide picture
            let w = 136;
            let x = (PIC_W - w) / 2;
            let middle: Vec<u8> = px.chunks_exact(PIC_W * 4).flat_map(|row| row[x * 4..(x + w) * 4].iter().copied()).collect();
            let mut p = Picture::new(w, PIC_H, 6);
            p.write(&rgba_to_gx(&middle, w, PIC_H));
            (l.pic, l.want) = (Some(p), 0);
        }
    }
}

impl Open {
    /// Why the list is to close, if it is.
    unsafe fn frame(&mut self, port: usize, button: u32, trigger: u32) -> Option<&'static str> {
        if (*pad(port)).err != 0 {
            return Some("no pad");
        }
        if fighter_on(self.door) != Some(self.ck) || kind_of(self.door) == 3 {
            return Some("no fighter");
        }
        if self.leaving {
            self.list.draw(self.cursor, 0);
            return self.list.gone().then_some("B");
        }
        if self.list.ready() {
            if trigger & PAD_B != 0 {
                sfxBack();
                self.leaving = true;
                self.list.leave();
                self.show(Preview::Door);
                hand(port, true);
                return None;
            }
            self.input(button, trigger);
        }
        // an empty answer can also be a busy one
        if AGE % 30 == 0 { // semantics: allow(a constant)
            let b = skins_view::BROKEN.map_or(Vec::new(), |f| f(self.ck));
            if !b.is_empty() && b != self.broken {
                (self.broken, self.stale) = (b, true);
            }
        }
        if self.stale || self.worn != (*door(self.door)).costume {
            self.rebuild();
        }
        let (at, len) = (self.cursor, self.page.len());
        self.show(self.page.preview(at.cur));
        let rows: Vec<_> = (at.top..len).take(LINES).map(|i| self.page.row(i)).collect();
        let net = SHARED.as_ref().map_or(Net::Ready, |s| s.feed.net);
        let help = if self.said.is_empty() { self.page.line(at.cur, &room(), net) } else { self.said.clone() };
        self.list.write(&rows, at.cur - at.top, len, &help);
        // the list says it; the select writes it whenever the door changes
        let mark = SKIN_MARK[self.door];
        if !mark.is_null() {
            (*mark).hidden = 1;
        }
        self.list.draw(at, len);
        None
    }

    unsafe fn input(&mut self, button: u32, trigger: u32) {
        let on = |b: u32| (button & b != 0) as isize;
        let up = on(HSD_PAD_DPADUP as u32 | PAD_STICK_UP as u32);
        let down = on(HSD_PAD_DPADDOWN as u32 | PAD_STICK_DOWN as u32);
        let left = on(HSD_PAD_DPADLEFT as u32 | PAD_STICK_LEFT as u32);
        let right = on(HSD_PAD_DPADRIGHT as u32 | PAD_STICK_RIGHT as u32);
        let (y, x) = (down - up, right - left);
        // a number for each direction, 0 for none
        if self.held.press(if y != 0 { (y + 2) as u32 } else if x != 0 { (x + 5) as u32 } else { 0 }) {
            match (y, x) {
                (0, 1) => self.press(Key::Right),
                (0, _) => self.press(Key::Left),
                _ => self.go(y),
            }
        }
        if trigger & PAD_A != 0 {
            self.press(Key::A);
        }
    }

    unsafe fn go(&mut self, by: isize) {
        self.said.clear();
        if self.cursor.by(by, self.page.len(), LINES) {
            sfxMove();
        }
    }

    unsafe fn press(&mut self, key: Key) {
        self.said.clear();
        let d = self.door;
        let send = |a| if let Some(h) = nucleus_page::host() { (h.act)(a) };
        match self.page.press(key, self.cursor.cur, &room(), &|c| free_on(d, c)) {
            Act::Move(n) => return self.go(n),
            Act::Wear(c) => wear(d, c),
            Act::TakeOff => {
                let worn = (*door(d)).costume;
                if let (true, Some(drop)) = (skins_view::picks(self.ck).iter().any(|p| p.1 == worn), skins_view::DROP_PICK) {
                    drop(self.ck, worn);
                    QUIET[d] = AGE + 60;
                }
                let (n, picks) = costumes(d as i32);
                wear(d, looks::without(skins_view::retail_color(self.ck, worn as i32) as u8, n, &picks, &mut |c| free_on(d, c)));
            }
            Act::Install(post) => {
                forget(post); // another door's that failed
                ORDERS[d] = Some(Ordered { ck: self.ck, post, from: costumes(d as i32).0, worn: (*door(d)).costume });
                send(nucleus_page::Act::Get(post));
            }
            Act::Stop(post) => {
                forget(post);
                send(nucleus_page::Act::Press(post));
            }
            Act::Refuse(why) => {
                self.said = why;
                return ext::lbAudioAx_80024030(3);
            }
        }
        sfxForward();
    }

    unsafe fn rebuild(&mut self) {
        let Some(s) = SHARED.as_ref() else { return };
        (self.worn, self.stale) = ((*door(self.door)).costume, false);
        let new = looks::looks(fighter_no(self.ck), self.worn, &s.have, &s.feed.rows, &s.feed.states, &self.broken);
        let new = Page::Skins(new);
        let at = self.page.follow(self.cursor.cur, &new);
        self.page = new;
        self.cursor.go(at, self.page.len(), LINES);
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
        let Some(pic) = self.pic.as_mut() else { return };
        let (mut t, mut area) = (null_mut(), 0);
        mnCharSel_PcBestTex(skin_portrait_joint(self.door as i32), &mut t, &mut area, 0);
        if !t.is_null() {
            (*t).imagedesc = pic.desc();
        }
    }
}
