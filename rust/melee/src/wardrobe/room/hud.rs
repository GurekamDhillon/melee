//! What is written over the room: the furniture bar, what the fighter wears, the name of what the hand is at, the
//! buttons, a message, the open menu. Each is a picture that is painted again when what it says changes. Places are in
//! a 1280 x 960 screen.
use super::*;
use crate::controls_page::button_colour;

const NAVY: u32 = 0x101a30ee;
const CYAN: u32 = 0x57c6eeff;
const GOLD: u32 = 0xffc84eff;
const CREAM: u32 = 0xfff8e0ff;
const VALUE: u32 = 0x7fe3ffff;
const PLATES: usize = 7;
const ROWS: usize = 9;

/// A plate's words, and the picture of them.
#[derive(Default)]
pub(super) struct Plate {
    says: String,
    at: [f32; 4],
    size: [f32; 2],
    pub pixels: Box<[u8]>,
}

pub(super) type Plates = [Plate; PLATES];

struct Paint {
    c: Canvas,
    font: Font,
}

fn style(size: f32, color: u32) -> TextStyle {
    TextStyle { bold: 0.05 * size, ..TextStyle::plain(size, color) }
}

impl Paint {
    fn new(w: f32, h: f32) -> Self {
        // a texture is at most 1024 across
        Self { c: Canvas::new(w, h, (1024. / w).min(1.)), font: Font::new() }
    }

    fn boxed(w: f32, h: f32, edge: u32) -> Self {
        let mut p = Self::new(w, h);
        p.c.round_box(0., 0., w, h, 14., NAVY, edge, 3.);
        p
    }

    fn wide(&mut self, text: &str, size: f32) -> f32 {
        measure(&mut self.font, text, &style(size, 0))
    }

    /// Words with their middle at `y`, made smaller to fit `room`. Returns their width.
    fn text(&mut self, text: &str, x: f32, y: f32, room: f32, size: f32, color: u32) -> f32 {
        let size = size * (room / self.wide(text, size).max(1.)).min(1.);
        self.c.text(&mut self.font, text, x, y - size * 0.52, &style(size, color))
    }

    fn middle(&mut self, text: &str, x: f32, y: f32, room: f32, size: f32, color: u32) {
        let w = self.wide(text, size).min(room);
        self.text(text, x - w / 2., y, room, size, color);
    }

    /// A triangle that points left (-1) or right (1).
    fn arrow(&mut self, x: f32, y: f32, r: f32, to: f32, color: u32) {
        for i in 0..(2. * r) as i32 {
            let k = (i as f32 + 0.5) / (2. * r);
            self.c.rect(x + to * (r - 2. * r * k) - 0.5, y - r * k, 1., 2. * r * k, color);
        }
    }

    /// A button as it is on the pad. Returns its width.
    fn key(&mut self, key: &str, x: f32, y: f32) -> f32 {
        const R: f32 = 17.;
        let round = matches!(key, "A" | "B");
        let w = if round || matches!(key, "<" | ">") { 2. * R } else { (self.wide(key, 22.) + 20.).max(2. * R) };
        let (fill, ink) = match key {
            "A" | "B" | "Z" => (button_colour(key), 0xffffffff),
            _ => (0xe9edf5ff, 0x18233cff),
        };
        self.c.round_box(x, y - R, w, 2. * R, if round { R } else { 9. }, fill, 0, 0.);
        match key {
            "<" => self.arrow(x + R, y, 8., -1., ink),
            ">" => self.arrow(x + R, y, 8., 1., ink),
            _ => self.middle(key, x + w / 2., y, w, 22., ink),
        }
        w
    }

    fn done(self, says: String, x: f32, y: f32, w: f32, h: f32) -> Plate {
        let size = [self.c.w as f32, self.c.h as f32];
        Plate { says, at: [x, y, w, h], size, pixels: texture(self.c) }
    }
}

pub(super) fn texture(c: Canvas) -> Box<[u8]> {
    let pixels = c.tiles().remove(0).0;
    melee_engine::gxbridge::register_host_range(pixels.as_ptr(), pixels.len());
    pixels
}

/// Buttons and what they do here: the keys of each, and its word.
type Prompt = (&'static [&'static str], &'static str);

fn prompts(s: &Room) -> Vec<Prompt> {
    const SHELF: Prompt = (&["<", ">"], "Shelf");
    const UNDO: Prompt = (&["Z"], "Undo");
    if s.open.is_some() {
        return vec![(&["A"], "Choose"), (&["B"], "Back"), UNDO];
    }
    if s.editor.is_some() {
        return vec![]; // the card editor prints its own
    }
    if s.adjust.is_some() {
        let stick = ["Stick: slide", "Stick: turn", "Stick: resize"][s.hold as usize];
        let hold: [Prompt; 2] = [(&["R"], "Hold: turn"), (&["L"], "Hold: size")];
        return [(&[][..], stick)].into_iter().chain(hold).chain([(&["A"][..], "Keep"), (&["B"], "Cancel"), (&["X"], "Options"), UNDO]).collect();
    }
    if s.bench.editing {
        return vec![(&[], "Stick: change"), (&["A"], "Save look"), (&["B"], "Back")];
    }
    let a = match s.wearing.and_then(|at| wearing(s).into_iter().nth(at)) {
        Some(Worn { what: What::Prop(_), .. }) => "Adjust",
        Some(_) => "Find on shelf",
        None if s.slot >= SLOT_PROPS => "Put on",
        None if s.worn[s.slot] == Some(s.cursors[s.slot]) => "Take off",
        None if s.slot >= SLOT_MOVES => "Use",
        None => "Wear",
    };
    vec![(&["A"], a), SHELF, (&["X"], "Options"), (&["Y"], "Fighter"), UNDO, (&["START"], "Menu")]
}

fn paint_bar(list: &[Prompt], says: String) -> Plate {
    const H: f32 = 50.;
    let mut font = Font::new();
    let mut wide = |t: &str, size| measure(&mut font, t, &style(size, 0));
    let w = list.iter().map(|(keys, word)| {
        let keys: f32 = keys.iter().map(|k| if k.len() == 1 { 43. } else { wide(k, 22.) + 29. }).sum();
        keys + wide(word, 23.) + 26.
    });
    let w = w.sum::<f32>() + 18.;
    let mut p = Paint::boxed(w, H, CYAN);
    let mut x = 22.;
    for (keys, word) in list {
        for key in *keys {
            x += p.key(key, x, H / 2.) + 9.;
        }
        x += p.text(word, x, H / 2., w, 23., CREAM) + 26.;
    }
    // a wide bar is drawn a little smaller, so that it stays on the picture
    let k = (1240. / w).min(1.);
    p.done(says, 640. - w * k / 2., 898., w * k, H * k)
}

fn paint_furniture(s: &Room, says: String) -> Plate {
    let (w, h) = (546., 66.);
    let mut p = Paint::boxed(w, h, CYAN);
    p.key("L", 12., h / 2.);
    p.key("R", w - 46., h / 2.);
    for (i, f) in FURNITURE.iter().enumerate() {
        let (x, on) = (58. + 144. * i as f32, i == furniture(s.slot));
        if on {
            p.c.round_box(x, 9., 142., h - 18., 9., GOLD, 0, 0.);
        }
        p.middle(f.0, x + 71., h / 2., 128., 27., if on { 0x2b140dff } else { 0xa9b9d4ff });
    }
    p.done(says, 590., 38., w, h)
}

fn paint_wearing(s: &Room, list: &[Worn], says: String) -> Plate {
    let w = 226.;
    let shown = list.len().clamp(1, ROWS);
    let h = 56. + 39. * shown as f32;
    let mut p = Paint::boxed(w, h, CYAN);
    p.text("Wearing", 14., 26., 150., 22., GOLD);
    let count = list.len().to_string();
    let cw = p.wide(&count, 22.);
    p.text(&count, w - 14. - cw, 26., 60., 22., GOLD);
    if list.is_empty() {
        p.text("Nothing yet", 18., 66., w - 36., 20., 0x93a4c2ff);
    }
    let first = s.wearing.unwrap_or(0).saturating_sub(ROWS / 2).min(list.len().saturating_sub(ROWS));
    for (i, row) in list.iter().enumerate().skip(first).take(ROWS) {
        let y = 44. + 39. * (i - first) as f32;
        if s.wearing == Some(i) {
            p.c.round_box(10., y, w - 20., 39., 8., 0x57c6ee33, CYAN, 3.);
        }
        let (dot, ink) = if row.hidden { (row.color & 0xffffff80, 0x8b93a6ff) } else { (row.color, CREAM) };
        p.c.disc(25., y + 19.5, 5.5, dot, 0, 0.);
        p.text(&row.name, 38., y + 19.5, w - 56., 21., ink);
    }
    p.done(says, 14., 84., w, h)
}

fn paint_tag(name: &str, note: &str, says: String) -> Plate {
    let (w, h) = (520., 58.);
    let mut p = Paint::new(w, h);
    p.c.round_box(0., 0., w, h, 14., 0xe6f4fff0, CYAN, 3.);
    let nw = p.wide(note, 21.).min(200.);
    p.text(note, w - 20. - nw, h / 2., 200., 21., 0x3a5a86ff);
    p.text(name, 20., h / 2., w - 60. - nw, 27., 0x15233fff);
    p.done(says, 600., 838., w, h)
}

fn paint_info(rows: &[(&str, String)], name: &str, says: String) -> Plate {
    let (w, h) = (390., 76. + 36. * rows.len() as f32);
    let mut p = Paint::boxed(w, h, CYAN);
    p.text(name, 22., 38., w - 44., 34., GOLD);
    for (i, (word, value)) in rows.iter().enumerate() {
        let y = 80. + 36. * i as f32;
        p.text(word, 22., y, 120., 24., CREAM);
        let vw = p.wide(value, 24.).min(220.);
        p.text(value, w - 22. - vw, y, 220., 24., VALUE);
    }
    p.done(says, 850., 60., w, h)
}

fn paint_menu(title: &str, rows: &[modal::Row], at: usize, across: usize, says: String) -> Plate {
    let (w, row, gap) = (546., if across > 1 { 46. } else { 50. }, 6.);
    let lines = rows.len().div_ceil(across) as f32;
    let h = 84. + (row + gap) * lines + 16.;
    let mut p = Paint::new(w, h);
    p.c.round_box(0., 0., w, h, 20., 0x141d33f7, GOLD, 3.);
    p.middle(title, w / 2., 44., w - 60., 38., GOLD);
    let wide = (w - 48. - gap * (across as f32 - 1.)) / across as f32;
    for (i, r) in rows.iter().enumerate() {
        let (x, y) = (24. + (wide + gap) * (i % across) as f32, 84. + (row + gap) * (i / across) as f32);
        let on = i == at;
        p.c.round_box(x, y, wide, row, 12., if on { 0x57c6ee2b } else { 0 }, if on { CYAN } else { 0x31456dff }, 2.);
        let ink = if r.warn { 0xff9d8aff } else { CREAM };
        let mid = y + row / 2.;
        if across > 1 {
            p.middle(&r.text, x + wide / 2., mid, wide - 12., 20., ink);
            continue;
        }
        let Some(value) = &r.value else {
            p.text(&r.text, x + 18., mid, wide - 36., 25., ink);
            continue;
        };
        p.text(&r.text, x + 18., mid, 190., 25., ink);
        let vw = p.wide(value, 25.).min(210.);
        let right = x + wide - 18.;
        p.arrow(right - 8., mid, 8., 1., VALUE);
        p.text(value, right - 28. - vw, mid, 210., 25., VALUE);
        p.arrow(right - 48. - vw, mid, 8., -1., VALUE);
    }
    p.done(says, 716., 128., w, h)
}

/// Once a frame: paint again what says something else now.
pub(super) fn repaint(s: &mut Room) {
    let worn = wearing(s);
    let browsing = s.adjust.is_none() && !s.bench.editing;
    let mut next: [Option<Box<dyn Fn(&Room, String) -> Plate>>; PLATES] = std::array::from_fn(|_| None);
    let mut says: [String; PLATES] = Default::default();
    if s.adjust.is_none() {
        says[0] = s.slot.to_string();
        next[0] = Some(Box::new(paint_furniture));
    }
    if browsing {
        says[1] = worn.iter().fold(format!("{:?}", s.wearing), |t, w| t + "\n" + &w.name + if w.hidden { "-" } else { "" });
        next[1] = Some(Box::new(move |s, says| paint_wearing(s, &worn, says)));
        if let Some((name, note)) = tag(s) {
            says[2] = format!("{name}\n{note}");
            next[2] = Some(Box::new(move |_, says| paint_tag(&name, &note, says)));
        }
    }
    if let Some((name, rows)) = s.adjust.as_ref().filter(|_| s.open.is_none()).and_then(|a| info(s, a.id)) {
        says[3] = rows.iter().fold(name.clone(), |t, r| t + "\n" + &r.1);
        next[3] = Some(Box::new(move |_, says| paint_info(&rows, &name, says)));
    }
    let bar = prompts(s);
    if !bar.is_empty() {
        says[4] = bar.iter().map(|b| b.1).collect::<Vec<_>>().join("\n");
        next[4] = Some(Box::new(move |_, says| paint_bar(&bar, says)));
    }
    if let Some((text, _)) = s.toast.clone() {
        says[5] = text.clone();
        next[5] = Some(Box::new(move |_, says| {
            let (w, h) = (Paint::new(1., 1.).wide(&text, 24.).min(900.) + 48., 50.);
            let mut p = Paint::boxed(w, h, 0x7ff0b8ff);
            p.text(&text, 24., h / 2., w - 48., 24., CREAM);
            p.done(says, 640. - w / 2., 112., w, h)
        }));
    }
    if let Some(open) = s.open {
        let (title, rows) = (modal::title(s, open.menu), modal::rows(s, open.menu));
        says[6] = rows.iter().fold(format!("{title}\n{}", open.at), |t, r| t + "\n" + &r.text + r.value.as_deref().unwrap_or(""));
        next[6] = Some(Box::new(move |_, says| paint_menu(&title, &rows, open.at, open.menu.across(), says)));
    }
    for (i, (says, paint)) in says.into_iter().zip(next).enumerate() {
        if says != s.plates[i].says {
            let plate = paint.map_or_else(Plate::default, |paint| paint(s, says));
            let old = std::mem::replace(&mut s.plates[i], plate);
            retire_tex(&mut s.retired_tex, old.pixels);
        }
    }
}

/// The name of what the hand is at, and where that is.
fn tag(s: &Room) -> Option<(String, String)> {
    let items = &s.compartments[s.slot];
    let at = s.cursors[s.slot];
    let item = items.get(at)?;
    let mut note = match s.slot {
        slot if s.worn.get(slot) == Some(&Some(at)) => "Wearing".into(),
        SLOT_SETS => "Whole set".into(),
        slot if (SLOT_MOVES..SLOT_PROPS).contains(&slot) => format!("For {}", cast_move(s.ck, slot - SLOT_MOVES)),
        slot => SHELVES[slot].to_string(),
    };
    if items.len() > 9 {
        note += &format!("   {}/{}", at / 9 + 1, items.len().div_ceil(9));
    }
    Some((item.name.clone(), note))
}

fn info(s: &Room, id: u32) -> Option<(String, [(&'static str, String); 3])> {
    let p = adjust::find(placed(s), id)?;
    let rows = [
        ("On", adjust::attached(placed(s), p)),
        ("Size", format!("{}%", adjust::size(s.fk, p))),
        ("Turn", format!("{:.0}", p.rotation_deg[1])),
    ];
    Some((adjust::name(&p.prop), rows))
}

/// The plates over the finished scene, in the 640 x 480 of the screen.
pub(super) unsafe fn draw(s: &Room) {
    use melee_runtime::tu::hsd_3A76::ext as gx;
    if !cobj::HSD_CObjSetCurrent(s.hud) {
        return;
    }
    textured_quads(cobj_world::HSD_CObjGetViewingMtxPtr(s.hud));
    gx::GXSetZMode(0, GX_ALWAYS as _, 0);
    let shade = Plate { at: [576., 0., 704., 960.], size: [64., 8.], ..Plate::default() };
    let shade = s.open.map(|_| (&shade, &s.shade));
    for (i, p) in s.plates.iter().enumerate() {
        for (p, pixels) in shade.filter(|_| i == PLATES - 1).into_iter().chain([(p, &p.pixels)]) {
            if pixels.is_empty() {
                continue;
            }
            let ([x, y, w, h], [tw, th]) = (p.at.map(|v| v / 2.), p.size);
            let mut tex: GXTexObj = std::mem::zeroed();
            gx::GXInitTexObj(&mut tex, pixels.as_ptr().cast_mut(), tw as _, th as _, GX_TF_RGBA8 as _, GX_CLAMP as _, GX_CLAMP as _, 0);
            gx::GXLoadTexObj(&mut tex, 0);
            textured_quad([[x, -y, 0.], [x + w, -y, 0.], [x + w, -y - h, 0.], [x, -y - h, 0.]], [0., 0., tw, th], tw, th);
        }
    }
    cobj::HSD_CObjEndCurrent();
}

/// Dark to the right, behind an open menu.
pub(super) fn paint_shade() -> Box<[u8]> {
    let mut c = Canvas::new(64., 8., 1.);
    for x in 0..64 {
        c.rect(x as f32, 0., 1., 8., (153. * (x as f32 / 16.).min(1.)) as u32);
    }
    texture(c)
}
