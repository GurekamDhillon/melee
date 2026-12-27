//! Takes the looks out of a fighter file (`PlFx.dat`), part by part. The file itself is never kept or loaded: its attack
//! data, attributes and scripts would change the match. What is written for each part is a small archive with its model
//! and material animations, or its sword trail's colours (melee_engine::part_looks loads them).

use super::catalog::FIGHTERS;
use crate::cosmetics::{walk, Archive, RENDER_FLAGS};
use crate::stage_check::same_graph;
use melee_core::gc::GcLayout;
use melee_engine::part_looks::Part;
use melee_runtime::dat::DatBuilder;
use melee_types::{ftData, ftLk_DatAttrs, MarsAttributes};
use std::collections::{HashMap, HashSet};

pub struct Taken {
    pub part: Part,
    pub dat: Vec<u8>,
}
#[derive(Default)]
pub struct Report {
    pub taken: Vec<Taken>,
    /// What stays the disc's, in words for the player.
    pub left_out: Vec<String>,
}

/// Slots that take no look yet, and why. Most are not articles but something else the fighter's code reads.
const REFUSED: [(&str, u8, &str); 12] = [
    ("Ss", 4, "the grapple beam's joints"),
    ("Lk", 6, "the shield's joint"),
    ("Cl", 6, "the shield's joint"),
    ("Kb", 4, "a joint"),
    ("Ys", 3, "the shield egg's joint; its animation length reaches the match"),
    ("Sk", 4, "aim joints"),
    ("Sk", 5, "aim joints"),
    ("Gw", 10, "a table of visible parts"),
    ("Ys", 2, "a laid egg: no fighter is named as its maker, so no port is known"),
    ("Kb", 2, "a star: no fighter is named as its maker"),
    ("Kb", 3, "the star of a spat-out item: never seen created, so never proven"),
    ("Pr", 1, "not an article"),
];

/// The parts by `x48_items` slot, from the item kinds each fighter registers (melee_chara, `OnLoad`). "": no article.
/// The slots of [`REFUSED`] have no name.
const PARTS: [(&str, &[&str]); 20] = [
    ("Mr", &["Fireball", "", "Cape"]),
    ("Fx", &["Laser", "Blaster", "Illusion"]),
    ("Kb", &["Cutter beam", "Hammer"]),
    ("Kp", &["Flame"]),
    ("Lk", &["Bomb", "Boomerang", "Hookshot", "Arrow", "Bow"]),
    ("Sk", &["Needle", "Held needles", "Vanish", "Chain"]),
    ("Ns", &["PK Fire", "PK Fire pillar", "PK Flash", "PK Thunder", "PK Thunder tail 1", "PK Thunder tail 2", "PK Thunder tail 3", "PK Thunder tail 4", "PK Flash burst", "Bat", "Yo-Yo"]),
    ("Pe", &["Peach Bomber", "Turnip", "Parasol", "Toad", "Spores"]),
    ("Pp", &["Ice", "Blizzard", "Rope"]),
    ("Pk", &["Thunder", "Thunder Jolt", "Thunder Jolt in the air"]),
    ("Ss", &["Bomb", "Charge Shot", "Missile", "Grapple Beam"]),
    ("Ys", &["Egg", "Star"]),
    ("Mt", &["Disable", "Shadow Ball"]),
    ("Lg", &["Fireball"]),
    ("Zd", &["Din's Fire", "Din's Fire blast"]),
    ("Cl", &["Bomb", "Boomerang", "Hookshot", "Arrow", "Bow", "Milk"]),
    ("Dr", &["", "Megavitamin", "", "Super Sheet"]),
    ("Fc", &["Laser", "Blaster", "", "Phantasm"]),
    ("Pc", &["Thunder", "Thunder Jolt", "Thunder Jolt in the air"]),
    ("Gw", &["Greenhouse", "Manhole", "Torch", "Parachute", "Turtle", "Breath", "Judge", "Oil Panic", "Chef", "Fire"]),
];

/// The row's label.
pub fn part_name(fighter: usize, part: Part) -> String {
    let Part::Item(slot) = part else { return "Sword trail".into() };
    let name = PARTS.iter().find(|p| p.0 == FIGHTERS[fighter].pl).and_then(|p| p.1.get(slot as usize)).filter(|n| !n.is_empty());
    name.map_or_else(|| format!("Part {slot}"), |n| n.to_string())
}

/// What a pointer leads to. The copy follows only what is listed here, so nothing else of the file can come along.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Kind {
    Joint,
    Mesh,
    Material,
    Texture,
    Image,
    Palette,
    Polygons,
    Vertices,
    Weights,
    WeightList,
    MatAnimJoint,
    MatAnim,
    TexAnim,
    RenderAnim,
    ColourAnim,
    Anim,
    Track,
    Images(u16),
    Palettes(u16),
    /// This many bytes.
    Bytes(u32),
    /// To the next block.
    Block,
}
use Kind::*;

/// The copy of one part's model and material animations into an archive of its own.
struct Copier<'a> {
    from: &'a Archive<'a>,
    /// Where something starts, in order.
    starts: Vec<u32>,
    to: DatBuilder,
    done: HashMap<(Kind, u32), u32>,
    /// What is being copied, from the root down.
    open: Vec<(Kind, u32)>,
}

impl<'a> Copier<'a> {
    fn new(from: &'a Archive<'a>) -> Self {
        let mut starts: Vec<u32> = from.relocs.iter().filter_map(|&r| from.word(r).ok()).chain(from.roots.iter().map(|r| r.1)).collect();
        starts.push(from.data.len() as u32);
        starts.sort_unstable();
        starts.dedup();
        Copier { from, starts, to: DatBuilder::new(), done: HashMap::new(), open: Vec::new() }
    }

    /// The bytes from `at` to where the next thing starts.
    fn block(&self, at: u32) -> u32 {
        self.starts[self.starts.partition_point(|&s| s <= at)] - at
    }

    /// The archive of the part whose joint is `joint` and whose item states are at `states`; `disc`: the disc's joint.
    fn part(&mut self, d: &Archive, disc: u32, joint: u32, states: &[u32]) -> Result<Vec<u8>, String> {
        self.to = DatBuilder::new();
        self.done.clear();
        self.open.clear();
        let new = self.copy(Joint, joint)?;
        self.bones(d, disc, joint)?;
        self.to.public("look_joint", new);
        for (i, &s) in states.iter().enumerate() {
            if let Some(m) = self.from.ptr(s + 4)? {
                let m = self.copy(MatAnimJoint, m)?;
                self.to.public(&format!("state{i}_matanim"), m);
            }
        }
        let dat = std::mem::take(&mut self.to).finish();
        // read back: the disc's bones, and a mesh the game can bind to them
        let a = Archive::parse(&dat)?;
        walk(d, &a, &[(disc, new)], None)?;
        crate::skin_guard::check(&dat, "look_joint", None)?;
        Ok(dat)
    }

    /// How long the thing at `at` is, and the pointers in it.
    fn shape(&self, k: Kind, at: u32) -> Result<(u32, Vec<(u32, Kind)>), String> {
        let f = self.from;
        let half = |o: u32| Ok::<u32, String>(f.word(at + o)? >> 16);
        Ok(match k {
            Joint => {
                if f.ptr(at + 0x3C)?.is_some() {
                    return Err("a joint with constraints".into());
                }
                (0x40, vec![(8, Joint), (0xC, Joint), (0x10, Mesh), (0x38, Bytes(0x30))])
            }
            Mesh => (0x10, vec![(4, Mesh), (8, Material), (0xC, Polygons)]),
            Material => (0x18, vec![(8, Texture), (0xC, Bytes(0x14)), (0x14, Bytes(0xC))]),
            Texture => (0x5C, vec![(4, Texture), (0x4C, Image), (0x50, Palette), (0x54, Bytes(0x10)), (0x58, Bytes(0x20))]),
            Image => (0x18, vec![(0, Block)]),
            Palette => (0x10, vec![(0, Block)]),
            Polygons => {
                let mut p = vec![(4, Polygons), (8, Vertices), (0x10, Bytes((f.word(at + 0xC)? & 0xFFFF) * 32))];
                match half(0xC)? & 0x3000 {
                    0 => p.push((0x14, Joint)),
                    0x2000 => p.push((0x14, Weights)),
                    _ => return Err("a mesh with shapes".into()),
                }
                (0x18, p)
            }
            Vertices => {
                let mut n = 0;
                while f.word(at + n * 0x18)? != 0xFF {
                    n += 1;
                }
                ((n + 1) * 0x18, (0..n).map(|i| (i * 0x18 + 0x14, Block)).collect())
            }
            Weights => {
                let mut n = 0;
                while f.ptr(at + n * 4)?.is_some() {
                    n += 1;
                }
                (n * 4 + 4, (0..n).map(|i| (i * 4, WeightList)).collect())
            }
            WeightList => {
                let mut n = 0;
                while f.ptr(at + n * 8)?.is_some() {
                    n += 1;
                }
                (n * 8 + 8, (0..n).map(|i| (i * 8, Joint)).collect())
            }
            MatAnimJoint => (0xC, vec![(0, MatAnimJoint), (4, MatAnimJoint), (8, MatAnim)]),
            MatAnim => (0x10, vec![(0, MatAnim), (4, Anim), (8, TexAnim), (0xC, RenderAnim)]),
            TexAnim => (0x18, vec![(0, TexAnim), (8, Anim), (0xC, Images(half(0x14)? as u16)), (0x10, Palettes((f.word(at + 0x14)? & 0xFFFF) as u16))]),
            RenderAnim => (8, vec![(0, ColourAnim), (4, ColourAnim)]),
            ColourAnim => (8, vec![(0, ColourAnim), (4, Anim)]),
            // 0xC names a joint to follow: no material has one
            Anim => (0x10, vec![(8, Track)]),
            Track => (0x14, vec![(0, Track), (0x10, Bytes(f.word(at + 4)?))]),
            Images(n) => (n as u32 * 4, (0..n as u32).map(|i| (i * 4, Image)).collect()),
            Palettes(n) => (n as u32 * 4, (0..n as u32).map(|i| (i * 4, Palette)).collect()),
            Bytes(n) => (n, vec![]),
            Block => (self.block(at), vec![]),
        })
    }

    /// The same thing at `x` here and at `y` in `other`, with all it leads to. Unlike `same_graph` it knows how long each
    /// thing is: what follows it in one file and not in the other is not looked at.
    fn same_look(&self, other: &Copier, k: Kind, x: u32, y: u32, seen: &mut HashSet<(Kind, u32, u32)>) -> bool {
        if !seen.insert((k, x, y)) {
            return true;
        }
        let (Ok((n, p)), Ok((m, q))) = (self.shape(k, x), other.shape(k, y)) else { return false };
        let (Ok(a), Ok(b)) = (self.from.bytes(x, n), other.from.bytes(y, m)) else { return false };
        // a block may have lost the padding at its end
        let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
        if p != q || (n != m && k != Block) || long[short.len()..].iter().any(|&c| c != 0) {
            return false;
        }
        let pointer = |o: u32| self.from.relocs.contains(&(x + o)) || other.from.relocs.contains(&(y + o)) || p.iter().any(|l| l.0 == o);
        if (0..short.len()).any(|i| a[i] != b[i] && (k == Block || !pointer(i as u32 & !3))) {
            return false;
        }
        p.iter().all(|&(o, kind)| match (self.from.ptr(x + o), other.from.ptr(y + o)) {
            (Ok(Some(x)), Ok(Some(y))) => self.same_look(other, kind, x, y, seen),
            (x, y) => x == y,
        })
    }

    /// Err: outside the file, or a list that loops (the game would follow it for ever).
    fn copy(&mut self, k: Kind, at: u32) -> Result<u32, String> {
        if let Some(&new) = self.done.get(&(k, at)) {
            if self.open.contains(&(k, at)) && self.open.last().is_some_and(|o| o.0 == k) {
                return Err("a list that loops".into());
            }
            return Ok(new);
        }
        if self.open.len() > 1000 {
            return Err("a list that is too long".into());
        }
        let (len, pointers) = self.shape(k, at)?;
        let bytes = self.from.bytes(at, len)?;
        let new = self.to.alloc(bytes.len(), if matches!(k, Block | Bytes(_)) { 32 } else { 4 });
        self.to.data[new as usize..new as usize + bytes.len()].copy_from_slice(bytes);
        for o in (0..len).step_by(4).filter(|o| self.from.relocs.contains(&(at + o))) {
            self.to.put_u32(new + o, 0);
        }
        if matches!(k, Joint | Mesh | Material | Texture | Polygons) {
            // a class name: no article has one, and one the game knows would change how it is drawn
            self.to.put_u32(new, 0);
        }
        self.done.insert((k, at), new);
        self.open.push((k, at));
        for (o, kind) in pointers {
            if let Some(t) = self.from.ptr(at + o)? {
                let t = self.copy(kind, t)?;
                self.to.put_ptr(new + o, t);
            }
        }
        self.open.pop();
        Ok(new)
    }

    /// The bones of the copied joint `at` come from the disc's joint `disc`, bit for bit.
    fn bones(&mut self, d: &Archive, disc: u32, at: u32) -> Result<(), String> {
        let new = self.done[&(Joint, at)];
        let flags = d.word(disc + 4)? & !RENDER_FLAGS | self.from.word(at + 4)? & RENDER_FLAGS;
        self.to.put_u32(new + 4, flags);
        self.to.data[new as usize + 0x14..new as usize + 0x38].copy_from_slice(&d.bytes(disc, 0x40)?[0x14..0x38]);
        for o in [8, 0xC] {
            if let (Some(x), Some(y)) = (d.ptr(disc + o)?, self.from.ptr(at + o)?) {
                self.bones(d, x, y)?;
            }
        }
        Ok(())
    }
}

/// Err: nothing to install, in words for the player.
pub fn take(fighter: usize, disc: &[u8], file: &[u8]) -> Result<Report, String> {
    let mut report = Report::default();
    let other = compare(fighter, disc, file, &mut report).map_err(|e| {
        eprintln!("nucleus: a fighter file could not be read: {e}");
        "The game could not read this fighter file."
    })?;
    match (report.taken.is_empty(), report.left_out.is_empty(), other) {
        (true, true, false) => Err("It is the same as the disc's file.".into()),
        (true, true, true) => Err("It only changes attack data, which is left out.".into()),
        (true, false, _) => Err(report.left_out.join(" ")),
        _ => {
            if other {
                report.left_out.push("Its attack data is left out.".into());
            }
            Ok(report)
        }
    }
}

/// Words the relocation table does not list are no pointers, as in the engine: the disc's own files have some.
fn parse(dat: &[u8]) -> Result<Archive, String> {
    Archive::parse(dat).map(|a| Archive { lax: true, ..a })
}

/// Fills the report. Ok(true): something that no look covers differs too.
fn compare(fighter: usize, disc: &[u8], file: &[u8], report: &mut Report) -> Result<bool, String> {
    let d = parse(disc)?;
    let root = |a: &Archive| a.roots.iter().find(|r| r.0.starts_with("ftData")).map(|r| r.1).ok_or("no fighter data");
    let (rd, rf) = (root(&d)?, root(&parse(file)?)?);
    let mut file = file.to_vec();
    if let Some(offset) = trail_offset(fighter) {
        let at = |a: &Archive, root: u32| Ok::<_, String>(a.ptr(root + 4)?.ok_or("no attributes")? + offset);
        let (x, y) = (at(&d, rd)?, at(&parse(&file)?, rf)?);
        let own = d.bytes(x, 9)?;
        let look = file.get_mut(0x20 + y as usize..0x20 + y as usize + 9).ok_or("no trail")?;
        if look != own {
            report.taken.push(Taken { part: Part::Trail, dat: one_block("trail", look) });
            // what is left to compare is the rest of the attributes
            look.copy_from_slice(own);
        }
    }
    let f = parse(&file)?;
    let equal = |x: u32, y: u32| Ok::<bool, String>(match (d.ptr(x)?, f.ptr(y)?) {
        // either way round: a block that another tool wrote can be the shorter one
        (Some(p), Some(q)) => same_graph(&d, p, &f, q) || same_graph(&f, q, &d, p),
        (None, None) => true,
        _ => false,
    });
    let mut other = false;
    for o in (0..ftData::GC_SIZE).step_by(4).filter(|&o| o != ITEMS) {
        other |= !equal(rd + o, rf + o)?;
    }
    let (Some(ld), Some(lf)) = (d.ptr(rd + ITEMS)?, f.ptr(rf + ITEMS)?) else { return Ok(other) };
    let (of_disc, mut of_file) = (Copier::new(&d), Copier::new(&f));
    for slot in 0..(of_disc.block(ld) / 4) as u8 {
        let at = 4 * slot as u32;
        let part = Part::Item(slot);
        let label = part_name(fighter, part);
        if REFUSED.iter().any(|r| (r.0, r.1) == (FIGHTERS[fighter].pl, slot)) {
            if !equal(ld + at, lf + at)? {
                report.left_out.push(format!("{label}: this part doesn't work yet."));
            }
            continue;
        }
        let (ad, af) = match (d.ptr(ld + at)?, f.ptr(lf + at)?) {
            (Some(x), Some(y)) => (x, y),
            (None, None) => continue,
            _ => {
                other = true;
                continue;
            }
        };
        let (Some(md), Some(mf)) = (d.ptr(ad + 0x10)?, f.ptr(af + 0x10)?) else {
            other |= !equal(ld + at, lf + at)?;
            continue;
        };
        for o in [0, 8, 0x14] {
            other |= !equal(ad + o, af + o)?;
        }
        if !equal(ad + 4, af + 4)? {
            // some keep further models in their attributes: a chain's links, a string
            let models = d.ptr(ad + 4)?.is_some_and(|a| (0..of_disc.block(a)).step_by(4).any(|o| d.relocs.contains(&(a + o))));
            if models {
                report.left_out.push(format!("{label}: some of it stays as it is."));
            }
            other |= !models;
        }
        other |= d.bytes(md + 4, 9)? != f.bytes(mf + 4, 9)?;
        // each state's joint animation, material animation, shape animation and script
        let states = |c: &Copier, a: u32| Ok::<_, String>(match c.from.ptr(a + 0xC)? {
            Some(list) => (0..c.block(list) / 0x10).map(|i| list + 0x10 * i).collect::<Vec<_>>(),
            None => Vec::new(),
        });
        let (sd, sf) = (states(&of_disc, ad)?, states(&of_file, af)?);
        other |= sd.len() != sf.len();
        let look = |kind: Kind, x: u32, y: u32| Ok::<bool, String>(match (d.ptr(x)?, f.ptr(y)?) {
            (Some(x), Some(y)) => !of_disc.same_look(&of_file, kind, x, y, &mut HashSet::new()),
            (x, y) => x != y,
        });
        let mut looks = look(Joint, md, mf)?;
        for (&x, &y) in sd.iter().zip(&sf) {
            looks |= look(MatAnimJoint, x + 4, y + 4)?;
            for o in [0, 8, 0xC] {
                other |= !equal(x + o, y + o)?;
            }
        }
        if !looks {
            continue;
        }
        let (jd, jf) = (d.ptr(md)?, f.ptr(mf)?);
        let bones = match (jd, jf) {
            (Some(x), Some(y)) => walk(&d, &f, &[(x, y)], None).is_ok().then_some((x, y)),
            _ => None,
        };
        let Some((jd, jf)) = bones else {
            report.left_out.push(format!("{label}: its model has different bones."));
            continue;
        };
        match of_file.part(&d, jd, jf, &sf[..sd.len().min(sf.len())]) {
            Ok(dat) => report.taken.push(Taken { part, dat }),
            Err(e) => {
                eprintln!("nucleus: {label}: {e}");
                report.left_out.push(format!("{label}: this part doesn't work yet."));
            }
        }
    }
    Ok(other)
}

/// `ftData.x48_items`.
const ITEMS: u32 = 0x48;

/// Where a sword fighter's attributes have its trail's opacities and colours (`SwordAttrs` x8 to x10).
fn trail_offset(fighter: usize) -> Option<u32> {
    match FIGHTERS[fighter].pl {
        "Lk" | "Cl" => ftLk_DatAttrs::gc_field("x64").map(|f| f.offset + 8),
        "Ms" | "Fe" => MarsAttributes::gc_field("x78").map(|f| f.offset + 8),
        _ => None,
    }
}

fn one_block(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut b = DatBuilder::new();
    let at = b.alloc(bytes.len(), 4);
    b.data[at as usize..].copy_from_slice(bytes);
    b.public(name, at);
    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_engine::part_looks;

    /// Offsets in [`fighter`]'s file, for two articles.
    #[derive(Default, Clone)]
    struct At {
        sword: u32,
        attack: u32,
        common: [u32; 2],
        child: [u32; 2],
        mesh: [u32; 2],
        picture: [u32; 2],
        script: [u32; 2],
        joint_anim: [u32; 2],
        end_frame: [u32; 2],
    }

    /// A Marth with two articles of two joints, one mesh, two states and a material animation each, after `edit`.
    fn fighter(edit: impl Fn(&mut DatBuilder, &At)) -> Vec<u8> {
        let mut b = DatBuilder::new();
        let mut at = At::default();
        let data = b.alloc(ftData::GC_SIZE as usize, 4);
        b.public("ftDataMars", data);
        let mut lead = |b: &mut DatBuilder, from: u32, n: usize| {
            let to = b.alloc(n, 32);
            b.put_ptr(from, to);
            to
        };
        at.sword = lead(&mut b, data + 4, 0x98) + 0x78;
        at.attack = lead(&mut b, data + 0xC, 0x20);
        let items = lead(&mut b, data + ITEMS, 8);
        for i in 0..2 {
            let article = lead(&mut b, items + 4 * i as u32, 0x18);
            at.common[i] = lead(&mut b, article, 0x20);
            let states = lead(&mut b, article + 0xC, 0x20);
            at.joint_anim[i] = lead(&mut b, states, 0x14);
            let anims = lead(&mut b, states + 4, 0xC);
            at.script[i] = lead(&mut b, states + 0xC, 8);
            let anim = lead(&mut b, anims + 8, 0x10);
            let texture_anim = lead(&mut b, anim + 8, 0x18);
            at.end_frame[i] = lead(&mut b, texture_anim + 8, 0x10) + 4;
            let track = lead(&mut b, at.end_frame[i] + 4, 0x14);
            b.put_u32(track + 4, 5);
            lead(&mut b, track + 0x10, 5);
            let model = lead(&mut b, article + 0x10, 0x10);
            let joint = lead(&mut b, model, 0x40);
            at.child[i] = lead(&mut b, joint + 8, 0x40);
            for j in [joint, at.child[i]] {
                (0..3).for_each(|k| b.put_f32(j + 0x20 + 4 * k, 1.0));
            }
            at.mesh[i] = lead(&mut b, at.child[i] + 0x10, 0x10);
            let material = lead(&mut b, at.mesh[i] + 8, 0x18);
            let texture = lead(&mut b, material + 8, 0x5C);
            let image = lead(&mut b, texture + 0x4C, 0x18);
            at.picture[i] = lead(&mut b, image, 32);
            let polygons = lead(&mut b, at.mesh[i] + 0xC, 0x18);
            b.put_u16(polygons + 0xE, 1);
            let vertices = lead(&mut b, polygons + 8, 0x30);
            b.put_u32(vertices, 9);
            b.put_u32(vertices + 0x18, 0xFF);
            lead(&mut b, vertices + 0x14, 36);
            lead(&mut b, polygons + 0x10, 32);
        }
        edit(&mut b, &at);
        b.finish()
    }

    fn after(edit: impl Fn(&mut DatBuilder, &At)) -> Result<Report, String> {
        take(18, &fighter(|_, _| {}), &fighter(edit))
    }
    fn parts_of(r: &Report) -> Vec<Part> {
        r.taken.iter().map(|t| t.part).collect()
    }

    #[test]
    fn one_changed_part_gives_one_look() {
        assert_eq!(FIGHTERS[18].pl, "Ms");
        let r = after(|b, at| b.put_u8(at.picture[1], 7)).unwrap();
        assert_eq!((parts_of(&r), r.left_out.len()), (vec![Part::Item(1)], 0));
        let look = part_looks::load(&r.taken[0].dat).unwrap();
        assert!(!look.joint.is_null() && !look.matanims[0].is_null() && look.matanims[1].is_null() && look.trail.is_none());
        assert!(r.taken[0].dat.contains(&7));

        let r = after(|b, at| {
            b.put_u8(at.picture[0], 7);
            b.put_f32(at.end_frame[1], 90.0);
        });
        assert_eq!(parts_of(&r.unwrap()), [Part::Item(0), Part::Item(1)]);
    }

    #[test]
    fn different_bones_are_refused_for_that_part_only() {
        let bones = |b: &mut DatBuilder, at: &At| b.put_f32(at.child[0] + 0x2C, 3.0);
        let r = after(|b, at| {
            bones(b, at);
            b.put_u8(at.picture[1], 7);
        });
        let r = r.unwrap();
        assert_eq!((parts_of(&r), r.left_out), (vec![Part::Item(1)], vec!["Part 0: its model has different bones.".to_string()]));
        assert_eq!(after(bones).err().unwrap(), "Part 0: its model has different bones.");
    }

    #[test]
    fn attack_data_never_comes_along() {
        let look = |b: &mut DatBuilder, at: &At| {
            b.put_u8(at.picture[0], 7);
            b.put_u8(at.sword + 0xA, 200);
        };
        let attack = |b: &mut DatBuilder, at: &At| {
            for o in [at.attack, at.common[0], at.script[0], at.joint_anim[0] + 0x10, at.sword + 0x18] {
                b.put_u8(o, 66);
            }
        };
        let (plain, both) = (after(look).unwrap(), after(|b, at| (look(b, at), attack(b, at)).0).unwrap());
        assert_eq!(plain.taken.iter().map(|t| &t.dat).collect::<Vec<_>>(), both.taken.iter().map(|t| &t.dat).collect::<Vec<_>>());
        assert_eq!((plain.left_out.len(), both.left_out), (0, vec!["Its attack data is left out.".to_string()]));
        assert_eq!(after(attack).err().unwrap(), "It only changes attack data, which is left out.");
        assert_eq!(after(|_, _| {}).err().unwrap(), "It is the same as the disc's file.");
    }

    #[test]
    fn only_the_trails_colours_are_taken() {
        let r = after(|b, at| (8..0x11).for_each(|o| b.put_u8(at.sword + o, 100 + o as u8))).unwrap();
        assert_eq!((parts_of(&r), r.left_out.len()), (vec![Part::Trail], 0));
        assert_eq!(part_looks::load(&r.taken[0].dat).unwrap().trail, Some(std::array::from_fn(|i| 108 + i as u8)));
        for o in [0, 4, 0x14, 0x18, 0x1C] {
            assert_eq!(after(|b, at| b.put_u8(at.sword + o, 9)).err().unwrap(), "It only changes attack data, which is left out.");
        }
    }

    #[test]
    fn the_bones_are_the_discs() {
        // a negative zero passes as the same bone; the look still carries the disc's
        let r = after(|b, at| {
            b.put_u8(at.picture[0], 7);
            b.put_f32(at.child[0] + 0x2C, -0.0);
        });
        let look = part_looks::load(&r.unwrap().taken[0].dat).unwrap();
        assert_eq!(unsafe { (*(*look.joint).child).position.x.to_bits() }, 0);
    }

    #[test]
    fn broken_files_do_not_panic() {
        let whole = fighter(|b, at| b.put_u8(at.picture[0], 7));
        for n in (0..whole.len()).step_by(7) {
            assert!(take(18, &fighter(|_, _| {}), &whole[..n]).is_err());
        }
        // a mesh list that loops, a mesh past the end, vertices without an end
        let doesnt_work = "Part 0: this part doesn't work yet.";
        assert_eq!(after(|b, at| b.put_ptr(at.mesh[0] + 4, at.mesh[0])).err().unwrap(), doesnt_work);
        assert!(after(|b, at| b.put_ptr(at.mesh[0] + 4, 0xFFFF_FF00)).is_err());
        // every word of the file in turn leads somewhere else
        for at in (0..whole.len() as u32 - 0x20).step_by(4) {
            let _ = after(|b, _| {
                if (at as usize) < b.data.len() {
                    b.put_u32(at, 0x40);
                }
            });
        }
    }

    /// Needs the disc (`GW_ISO_VANILLA`) and `MELEE_FX_SAMPLE`, a folder of fighter files from the site named
    /// `<Pl>_<post>_<file>.bin`: `cargo test -p melee parts::tests::sample -- --ignored --nocapture`. Every model on the
    /// disc survives the copy whole, and every file of the sample is taken or refused with a reason. `MELEE_FX_OUT`: a
    /// folder to write the looks to, one folder per file, for `MELEE_PART_TEST`.
    #[test]
    #[ignore]
    fn sample() {
        let (Some(dir), Ok(iso)) = (std::env::var_os("MELEE_FX_SAMPLE"), std::env::var("GW_ISO_VANILLA")) else { return };
        let mut disc = melee_engine::gcm::Gcm::open(&iso).expect("the disc image");
        for (fighter, row) in FIGHTERS.iter().enumerate() {
            let own = disc.read(&format!("Pl{}.dat", row.pl)).unwrap();
            assert_eq!(take(fighter, &own, &own).err().unwrap(), "It is the same as the disc's file.");
            let a = parse(&own).unwrap();
            let Some(items) = a.ptr(a.roots[0].1 + ITEMS).unwrap() else { continue };
            let mut c = Copier::new(&a);
            for slot in (0..c.block(items) / 4).filter(|&s| !REFUSED.iter().any(|r| (r.0, r.1 as u32) == (row.pl, s))) {
                let Some(article) = a.ptr(items + 4 * slot).unwrap() else { continue };
                let Some(joint) = a.ptr(article + 0x10).unwrap().and_then(|m| a.ptr(m).unwrap()) else { continue };
                let states = a.ptr(article + 0xC).unwrap().map_or(Vec::new(), |l| (0..c.block(l) / 0x10).map(|i| l + 0x10 * i).collect());
                let dat = c.part(&a, joint, joint, &states).unwrap_or_else(|e| panic!("{} {slot}: {e}", row.pl));
                let copy = Archive::parse(&dat).unwrap();
                let at = |name: &str| copy.roots.iter().find(|r| r.0 == name).map(|r| r.1);
                let copy = Copier::new(&copy);
                assert!(c.same_look(&copy, Joint, joint, at("look_joint").unwrap(), &mut HashSet::new()), "{} {slot}: the model", row.pl);
                for (i, &s) in states.iter().enumerate() {
                    if let Some(m) = a.ptr(s + 4).unwrap() {
                        assert!(c.same_look(&copy, MatAnimJoint, m, at(&format!("state{i}_matanim")).unwrap(), &mut HashSet::new()), "{} {slot}: state {i}", row.pl);
                    }
                }
            }
        }
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        for p in files {
            let name = p.file_stem().unwrap().to_string_lossy().into_owned();
            let fighter = super::super::catalog::fighter_by_pl(&name[..2]).unwrap();
            let own = disc.read(&format!("Pl{}.dat", &name[..2])).unwrap();
            match take(fighter, &own, &std::fs::read(&p).unwrap()) {
                Ok(r) => {
                    let names: Vec<_> = r.taken.iter().map(|t| part_name(fighter, t.part)).collect();
                    for t in &r.taken {
                        part_looks::load(&t.dat).unwrap();
                        if let Some(out) = std::env::var_os("MELEE_FX_OUT").map(|o| std::path::Path::new(&o).join(&name)) {
                            let slot = if let Part::Item(slot) = t.part { slot.to_string() } else { "trail".into() };
                            std::fs::create_dir_all(&out).unwrap();
                            std::fs::write(out.join(format!("{fighter}-{slot}.dat")), &t.dat).unwrap();
                        }
                    }
                    println!("{name}: {} | {}", names.join(", "), r.left_out.join(" "));
                }
                Err(e) => println!("{name}: refused: {e}"),
            }
        }
    }
}
