//! Takes the looks out of a fighter file (`PlFx.dat`), part by part. The file itself is never kept or loaded: its attack
//! data, attributes and scripts would change the match. What is written for each part is a small archive with its model
//! and material animations, or its sword trail's colours (melee_engine::part_looks loads them).

use super::catalog::FIGHTERS;
use crate::cosmetics::{walk, Archive, MAX_OBJS, RENDER_FLAGS};
use crate::stage_check::same_graph;
use melee_core::gc::GcLayout;
use melee_engine::dat_custom::Bounds;
use melee_engine::part_looks::{self, Part};
use melee_gx::texture::texture_source_size;
use melee_modes::tu::looks;
use melee_runtime::dat::DatBuilder;
use melee_runtime::tobj::track;
use melee_types::{ftData, ftLk_DatAttrs, MarsAttributes};
use std::cell::Cell;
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

/// Its look's file in the mod's folder. `file`: the site's number of the file it is from: a post can have a fighter in
/// several colours, and a name keeps its look when the post changes.
pub fn file_name(fighter: usize, part: Part, file: i64) -> String {
    let pl = FIGHTERS[fighter].pl;
    match part {
        Part::Item(slot) => format!("looks/{pl}-{slot}-{file}.dat"),
        Part::Trail => format!("looks/{pl}-trail-{file}.dat"),
    }
}

/// The fighter, the part and the site's file number in [`file_name`], without its folder.
pub fn of_file_name(name: &str) -> Option<(usize, looks::Part, i64)> {
    let mut w = name.strip_suffix(".dat")?.split('-');
    let fighter = super::catalog::fighter_by_pl(w.next()?)?;
    let part = match w.next()? {
        "trail" => looks::Part::Trail,
        slot => looks::Part::Item(slot.parse().ok()?),
    };
    let file = w.next()?.parse().ok()?;
    parts_of(fighter).contains(&part).then_some((fighter, part, file))
}

/// The parts of a fighter that can have a look, in the lists' order.
pub fn parts_of(fighter: usize) -> Vec<looks::Part> {
    let names = PARTS.iter().find(|p| p.0 == FIGHTERS[fighter].pl).map_or(&[][..], |p| p.1);
    let slots = (0..names.len()).filter(|&i| !names[i].is_empty()).map(|i| looks::Part::Item(i as u8));
    slots.chain(trail_offset(fighter).map(|_| looks::Part::Trail)).collect()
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
    starts: Bounds,
    /// The joints of the part's own tree. Its meshes may name no other.
    tree: HashSet<u32>,
    to: DatBuilder,
    /// Where the copy is, and how many things the game makes from it: what two others share, it makes twice.
    done: HashMap<(Kind, u32), (u32, u32)>,
    /// What is being copied, from the root down.
    open: Vec<(Kind, u32)>,
    /// Work left for this part. A small file can name the same things again and again.
    steps: Cell<u32>,
}

impl<'a> Copier<'a> {
    fn new(from: &'a Archive<'a>) -> Self {
        Copier { from, starts: from.bounds(), tree: HashSet::new(), to: DatBuilder::new(), done: HashMap::new(), open: Vec::new(), steps: Cell::new(0) }
    }

    /// From here on `joint` is the part's model.
    fn set_model(&mut self, joint: u32) -> Result<(), String> {
        self.steps.set(1 << 24);
        self.tree.clear();
        let mut todo = vec![joint];
        while let Some(j) = todo.pop() {
            if self.tree.insert(j) {
                todo.extend([self.from.ptr(j + 8)?, self.from.ptr(j + 0xC)?].into_iter().flatten());
            }
        }
        Ok(())
    }

    fn step(&self, n: u32) -> Result<(), String> {
        self.steps.set(self.steps.get().checked_sub(n).ok_or("too much to check")?);
        Ok(())
    }

    /// The archive of the part whose joint is `joint` ([`Self::set_model`] was told) and whose item states are at `states`; `disc`: the disc's joint.
    fn part(&mut self, d: &Archive, disc: u32, joint: u32, states: &[u32]) -> Result<Vec<u8>, String> {
        self.to = DatBuilder::new();
        self.done.clear();
        self.open.clear();
        let new = self.copy(Joint, joint)?;
        self.bones(d, disc, joint)?;
        self.to.public("look_joint", new);
        for (i, &s) in states.iter().enumerate() {
            if let Some(m) = self.from.ptr(s + 4)? {
                let new = self.copy(MatAnimJoint, m)?;
                self.settings_exist(joint, m)?;
                self.to.public(&format!("state{i}_matanim"), new);
            }
        }
        let dat = std::mem::take(&mut self.to).finish();
        // read back: the disc's bones, a mesh the game can bind to them, and the game's own reader
        let a = Archive::parse(&dat)?;
        walk(d, &a, &[(disc, new)], None)?;
        crate::skin_guard::check(&dat, "look_joint", None)?;
        part_looks::load(&dat)?;
        Ok(dat)
    }

    /// How long the thing at `at` is, and the pointers in it. Err: something in it would stop the game.
    fn shape(&self, k: Kind, at: u32) -> Result<(u32, Vec<(u32, Kind)>), String> {
        let f = self.from;
        let has = |o: u32, what: &str| f.ptr(at + o)?.map(|_| ()).ok_or(format!("{what} is missing"));
        // how many of a list's entries, `size` bytes each, begin with a pointer
        let filled = |size: u32, most: u32| {
            let mut n = 0;
            while f.ptr(at + n * size)?.is_some() {
                n += 1;
            }
            if (1..=most).contains(&n) { Ok(n) } else { Err(format!("{n} weights")) }
        };
        Ok(match k {
            Joint => {
                if f.ptr(at + 0x3C)?.is_some() {
                    return Err("a joint with constraints".into());
                }
                (0x40, vec![(8, Joint), (0xC, Joint), (0x10, Mesh), (0x38, Bytes(0x30))])
            }
            Mesh => (0x10, vec![(4, Mesh), (8, Material), (0xC, Polygons)]),
            Material => {
                has(0xC, "a material's colour")?;
                if f.word(at + 4)? & 0x6000_0000 == 0x2000_0000 {
                    return Err("an unknown way to blend".into());
                }
                (0x18, vec![(8, Texture), (0xC, Bytes(0x14)), (0x14, Bytes(0xC))])
            }
            Texture => {
                if f.bytes(at + 0x3C, 2)?.contains(&0) {
                    return Err("a texture that repeats 0 times".into());
                }
                (0x5C, vec![(4, Texture), (0x4C, Image), (0x50, Palette), (0x54, Bytes(0x10)), (0x58, Bytes(0x20))])
            }
            Image => {
                let (size, format) = (f.word(at + 4)?, f.word(at + 8)?);
                if let Some(p) = f.ptr(at)? {
                    if (self.starts.extent(p) as usize) < texture_source_size(format, size >> 16, size & 0xFFFF, 1) {
                        return Err("a picture that is cut off".into());
                    }
                }
                (0x18, vec![(0, Block)])
            }
            Palette => (0x10, vec![(0, Block)]),
            Polygons => {
                has(8, "a mesh's vertices")?;
                let (flags, lists) = (f.word(at + 0xC)? >> 16, f.word(at + 0xC)? & 0xFFFF);
                let bones = match flags & 0x3000 {
                    0 if f.ptr(at + 0x14)?.is_none_or(|j| self.tree.contains(&j)) => Joint,
                    0 => return Err("a mesh on a joint of another model".into()),
                    0x2000 => Weights,
                    _ => return Err("a mesh with shapes".into()),
                };
                (0x18, vec![(4, Polygons), (8, Vertices), (0x10, Bytes(lists * 32)), (0x14, bones)])
            }
            Vertices => {
                let mut arrays = Vec::new();
                let mut o = 0;
                while f.word(at + o)? != 0xFF {
                    if o == 32 * 0x18 {
                        return Err("more kinds of vertex data than there are".into());
                    }
                    if let Some(p) = f.ptr(at + o + 0x14)? {
                        arrays.push((p, f.word(at + o + 0x10)? & 0xFFFF));
                    }
                    o += 0x18;
                }
                if arrays.iter().any(|&(p, stride)| arrays.iter().any(|&(q, _)| p < q && q < p + stride)) {
                    return Err("vertices woven into each other".into());
                }
                (o + 0x18, (0..o).step_by(0x18).map(|i| (i + 0x14, Block)).collect())
            }
            // the hardware holds ten matrices
            Weights => {
                let n = filled(4, 10)?;
                (n * 4 + 4, (0..n).map(|i| (i * 4, WeightList)).collect())
            }
            WeightList => {
                let n = filled(8, 64)?;
                for i in 0..n {
                    if !f.ptr(at + i * 8)?.is_some_and(|j| self.tree.contains(&j)) {
                        return Err("a mesh on a joint of another model".into());
                    }
                }
                (n * 8 + 8, (0..n).map(|i| (i * 8, Joint)).collect())
            }
            MatAnimJoint => (0xC, vec![(0, MatAnimJoint), (4, MatAnimJoint), (8, MatAnim)]),
            MatAnim => (0x10, vec![(0, MatAnim), (4, Anim), (8, TexAnim), (0xC, RenderAnim)]),
            TexAnim => {
                let (images, palettes) = (f.word(at + 0x14)? >> 16, f.word(at + 0x14)? & 0xFFFF);
                for (o, n) in [(0xC, images), (0x10, palettes)] {
                    if n > 0 {
                        has(o, "a list of pictures")?;
                    }
                }
                if let Some(anim) = f.ptr(at + 8)? {
                    self.numbers_fit(anim, images, palettes)?;
                }
                (0x18, vec![(0, TexAnim), (8, Anim), (0xC, Images(images as u16)), (0x10, Palettes(palettes as u16))])
            }
            RenderAnim => (8, vec![(0, ColourAnim), (4, ColourAnim)]),
            ColourAnim => (8, vec![(0, ColourAnim), (4, Anim)]),
            // 0xC names a joint to follow: no material has one
            Anim => (0x10, vec![(8, Track)]),
            Track => (0x14, vec![(0, Track), (0x10, Bytes(f.word(at + 4)?))]),
            Images(n) => (n as u32 * 4, (0..n as u32).map(|i| (i * 4, Image)).collect()),
            Palettes(n) => (n as u32 * 4, (0..n as u32).map(|i| (i * 4, Palette)).collect()),
            Bytes(n) => (n, vec![]),
            Block => (self.starts.extent(at), vec![]),
        })
    }

    /// The things in the list that begins at `first`. The copy found that it ends.
    fn list(&self, first: Option<u32>, next: u32) -> Result<Vec<u32>, String> {
        let (mut all, mut at) = (Vec::new(), first);
        while let Some(x) = at {
            all.push(x);
            at = self.from.ptr(x + next)?;
        }
        Ok(all)
    }

    /// Each texture animation under `anims` finds the settings it changes in its texture: the game does not check. The two
    /// trees are walked side by side, as `HSD_JObjAddAnimAll` does.
    fn settings_exist(&self, joint: u32, anims: u32) -> Result<(), String> {
        let f = self.from;
        let mut todo = vec![(joint, anims)];
        while let Some((joint, anims)) = todo.pop() {
            for (o, p) in [(8, 0), (0xC, 4)] {
                todo.extend(f.ptr(joint + o)?.zip(f.ptr(anims + p)?));
            }
            for (mesh, anim) in self.list(f.ptr(joint + 0x10)?, 4)?.into_iter().zip(self.list(f.ptr(anims + 8)?, 0)?) {
                let textures = match f.ptr(mesh + 8)? {
                    Some(material) => self.list(f.ptr(material + 8)?, 4)?,
                    None => continue,
                };
                for anim in self.list(f.ptr(anim + 8)?, 0)? {
                    let tracks = f.ptr(anim + 8)?.map_or(Ok(None), |a| f.ptr(a + 8))?;
                    for track in self.list(tracks, 0)? {
                        let setting = match f.word(track + 0xC)? >> 24 {
                            track::LOD_BIAS => 0x54,
                            track::KONST_R..=track::TEV1_A => 0x58,
                            _ => continue,
                        };
                        self.step(textures.len() as u32 + 1)?;
                        for &texture in &textures {
                            if f.word(texture + 8)? == f.word(anim + 4)? && f.ptr(texture + setting)?.is_none() {
                                return Err("an animation of a setting that its texture does not have".into());
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Every number the animation at `anim` gives a texture has its picture or palette: the game does not check. It reads
    /// a track as `melee_runtime::tu::fobj` does.
    fn numbers_fit(&self, anim: u32, images: u32, palettes: u32) -> Result<(), String> {
        let f = self.from;
        let (mut next, mut tracks) = (f.ptr(anim + 8)?, 0);
        while let Some(track) = next {
            next = f.ptr(track)?;
            tracks += 1;
            if tracks > 64 {
                return Err("too many tracks".into());
            }
            let (kind, frac) = (f.word(track + 0xC)? >> 24, f.word(track + 0xC)? >> 16 & 0xFF);
            let count = match kind {
                track::TIMG => images,
                track::TCLT => palettes,
                _ => continue,
            };
            if count == 0 {
                return Err("picture 0 of 0".into());
            }
            let mut data = match f.ptr(track + 0x10)? {
                Some(at) => {
                    let length = f.word(track + 4)?;
                    self.step(length)?;
                    f.bytes(at, length)?.iter().copied()
                }
                _ => return Err("a track without data".into()),
            };
            let more = |byte: &mut dyn FnMut() -> Result<u8, &'static str>, mut last: u8, mut n: u32, mut shift: u32| {
                while last & 0x80 != 0 {
                    last = byte()?;
                    n = ((last & 0x7F) as u32).checked_shl(shift).and_then(|more| n.checked_add(more)).ok_or("a number that is too long")?;
                    shift += 7;
                }
                Ok::<u32, &str>(n)
            };
            let mut left = 0;
            // a track can end after a wait as well as after a key
            while data.len() > 0 {
                let mut byte = || data.next().ok_or("a track that ends too soon");
                if left == 0 {
                    let head = byte()?;
                    // steps only: a line goes on rising after the last key
                    if !matches!(head & 0xF, 1 | 6) {
                        return Err("a line or a curve between pictures".into());
                    }
                    left = more(&mut byte, head, (head as u32 >> 4 & 7) + 1, 3)?;
                    if !(1..=0xFFFF).contains(&left) {
                        return Err("a number that is too long".into());
                    }
                }
                left -= 1;
                let value = match frac & 0xE0 {
                    _ if frac == 0 => f32::from_le_bytes([byte()?, byte()?, byte()?, byte()?]),
                    0x20 => i16::from_le_bytes([byte()?, byte()?]) as f32,
                    0x40 => u16::from_le_bytes([byte()?, byte()?]) as f32,
                    0x60 => byte()? as i8 as f32,
                    0x80 => byte()? as f32,
                    _ => 0.0,
                } / (1u32 << (frac & 0x1F)) as f32;
                if !(0.0..count as f32).contains(&value) {
                    return Err(format!("picture {value} of {count}"));
                }
                // how long to the next key; the last one has none
                let Ok(wait) = byte() else { break };
                more(&mut byte, wait, 0, 7)?;
            }
        }
        Ok(())
    }

    /// The same thing at `x` here and at `y` in `other`, with all it leads to. Unlike `same_graph` it knows how long each
    /// thing is: what follows it in one file and not in the other is not looked at.
    fn same_look(&self, other: &Copier, k: Kind, x: u32, y: u32) -> bool {
        let (mut todo, mut seen) = (vec![(k, x, y)], HashSet::new());
        while let Some((k, x, y)) = todo.pop() {
            if !seen.insert((k, x, y)) {
                continue;
            }
            let (Ok((n, p)), Ok((m, q))) = (self.shape(k, x), other.shape(k, y)) else { return false };
            let (Ok(a), Ok(b)) = (self.from.bytes(x, n), other.from.bytes(y, m)) else { return false };
            // a block may have lost the padding at its end
            let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
            if p != q || (n != m && k != Block) || long[short.len()..].iter().any(|&c| c != 0) || seen.len() > MAX_OBJS {
                return false;
            }
            let pointer = |o: u32| self.from.relocs.contains(&(x + o)) || other.from.relocs.contains(&(y + o)) || p.iter().any(|l| l.0 == o);
            if (0..short.len()).any(|i| a[i] != b[i] && (k == Block || !pointer(i as u32 & !3))) {
                return false;
            }
            for &(o, kind) in &p {
                match (self.from.ptr(x + o), other.from.ptr(y + o)) {
                    (Ok(Some(x)), Ok(Some(y))) => todo.push((kind, x, y)),
                    (x, y) if x == y => {}
                    _ => return false,
                }
            }
        }
        true
    }

    /// Err: outside the file, or a list that loops (the game would follow it for ever).
    fn copy(&mut self, k: Kind, at: u32) -> Result<u32, String> {
        if let Some(&(new, _)) = self.done.get(&(k, at)) {
            // a mesh can name a joint it is under
            if self.open.contains(&(k, at)) && (k != Joint || self.open.last().is_some_and(|o| o.0 == Joint)) {
                return Err("a list that loops".into());
            }
            return Ok(new);
        }
        if self.open.len() > 1000 {
            return Err("a list that is too long".into());
        }
        let (len, pointers) = self.shape(k, at)?;
        let bytes = self.from.bytes(at, len)?;
        // things that overlap in the file do not in the copy
        if self.to.data.len() + bytes.len() > MAX_FILE {
            return Err("too large".into());
        }
        let plain = matches!(k, Block | Bytes(_));
        let new = self.to.alloc(bytes.len(), if plain { 32 } else { 4 });
        self.to.data[new as usize..new as usize + bytes.len()].copy_from_slice(bytes);
        for o in (0..len).step_by(4).filter(|o| !plain && self.from.relocs.contains(&(at + o))) {
            self.to.put_u32(new + o, 0);
        }
        if matches!(k, Joint | Mesh | Material | Texture | Polygons) {
            // a class name: no article has one, and one the game knows would change how it is drawn
            self.to.put_u32(new, 0);
        }
        self.done.insert((k, at), (new, 0));
        self.open.push((k, at));
        let mut made = if k == WeightList { len / 8 } else { !plain as u32 };
        for (o, kind) in pointers {
            if let Some(t) = self.from.ptr(at + o)? {
                let to = self.copy(kind, t)?;
                self.to.put_ptr(new + o, to);
                // a mesh only names its joints
                if kind != Joint || k == Joint {
                    made += self.done[&(kind, t)].1;
                    if made > MAX_MADE {
                        return Err("too much for the game to make".into());
                    }
                }
            }
        }
        self.done.insert((k, at), (new, made));
        self.open.pop();
        Ok(new)
    }

    /// The bones of the copied joint `at` come from the disc's joint `disc`, bit for bit.
    fn bones(&mut self, d: &Archive, disc: u32, at: u32) -> Result<(), String> {
        let new = self.done[&(Joint, at)].0;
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

/// An installed look still has the disc's bones: its file can have been changed since.
pub fn fits(fighter: usize, part: looks::Part, disc: &[u8], look: &[u8]) -> Result<(), String> {
    let looks::Part::Item(slot) = part else { return Ok(()) };
    let (d, l) = (parse(disc)?, Archive::parse(look)?);
    let root = |a: &Archive, name: &str| a.roots.iter().find(|r| r.0.starts_with(name)).map(|r| r.1).ok_or(format!("no {name}"));
    let to = |at: u32| d.ptr(at)?.ok_or(format!("{} has no such part", FIGHTERS[fighter].label));
    let article = to(to(root(&d, "ftData")? + ITEMS)? + 4 * slot as u32)?;
    walk(&d, &l, &[(to(to(article + 0x10)?)?, root(&l, "look_joint")?)], None)?;
    crate::skin_guard::check(look, "look_joint", None)?;
    Ok(())
}

/// Words the relocation table does not list are no pointers, as in the engine: the disc's own files have some.
fn parse(dat: &[u8]) -> Result<Archive, String> {
    Archive::parse(dat).map(|a| Archive { lax: true, ..a })
}

/// The most things one model or animation makes in the game. The largest on the disc or in the sample makes 704.
const MAX_MADE: u32 = 1 << 12;

/// The largest file read or written, many times what a fighter's is.
const MAX_FILE: usize = 8 << 20;

/// Fills the report. Ok(true): something that no look covers differs too.
fn compare(fighter: usize, disc: &[u8], file: &[u8], report: &mut Report) -> Result<bool, String> {
    if file.len() > MAX_FILE {
        return Err("too large".into());
    }
    let d = parse(disc)?;
    let (name, rd) = d.roots.iter().find(|r| r.0.starts_with("ftData")).ok_or("no fighter data")?;
    let (rd, rf) = (*rd, parse(file)?.roots.iter().find(|r| r.0 == *name).ok_or("not this fighter's data")?.1);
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
    let Some(ld) = d.ptr(rd + ITEMS)? else { return Ok(other) };
    let Some(lf) = f.ptr(rf + ITEMS)? else { return Ok(true) };
    let (mut of_disc, mut of_file) = (Copier::new(&d), Copier::new(&f));
    for slot in 0..(of_disc.starts.extent(ld) / 4) as u8 {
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
            let models = d.ptr(ad + 4)?.is_some_and(|a| (0..of_disc.starts.extent(a)).step_by(4).any(|o| d.relocs.contains(&(a + o))));
            if models {
                report.left_out.push(format!("{label}: some of it stays as it is."));
            }
            other |= !models;
        }
        other |= d.bytes(md + 4, 9)? != f.bytes(mf + 4, 9)?;
        // each state's joint animation, material animation, shape animation and script
        let states = |c: &Copier, a: u32| Ok::<_, String>(match c.from.ptr(a + 0xC)? {
            Some(list) => (0..c.starts.extent(list) / 0x10).map(|i| list + 0x10 * i).collect::<Vec<_>>(),
            None => Vec::new(),
        });
        let (sd, sf) = (states(&of_disc, ad)?, states(&of_file, af)?);
        other |= sd.len() != sf.len();
        let (jd, jf) = (d.ptr(md)?, f.ptr(mf)?);
        if let (Some(x), Some(y)) = (jd, jf) {
            of_disc.set_model(x)?;
            of_file.set_model(y)?;
        }
        let look = |kind: Kind, x: u32, y: u32| Ok::<bool, String>(match (d.ptr(x)?, f.ptr(y)?) {
            (Some(x), Some(y)) => !of_disc.same_look(&of_file, kind, x, y),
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
        let bones = match (jd, jf) {
            (Some(x), Some(y)) => walk(&d, &f, &[(x, y)], None).is_ok().then_some((x, y)),
            _ => None,
        };
        let Some((jd, jf)) = bones else {
            report.left_out.push(format!("{label}: its model has different bones."));
            continue;
        };
        match of_file.part(&d, jd, jf, &sf[..sd.len().min(sf.len())]) {
            // parts that share things in the file do not in their copies
            Ok(dat) if report.taken.iter().map(|t| t.dat.len()).sum::<usize>() + dat.len() > MAX_FILE => return Err("too large".into()),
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
pub(crate) mod tests {
    use super::*;

    /// Offsets in [`fighter`]'s file, for two articles.
    #[derive(Default, Clone)]
    pub struct At {
        sword: u32,
        pub attack: u32,
        pub common: [u32; 2],
        pub child: [u32; 2],
        mesh: [u32; 2],
        pub picture: [u32; 2],
        pub script: [u32; 2],
        joint_anim: [u32; 2],
        end_frame: [u32; 2],
        material: [u32; 2],
        texture: [u32; 2],
        texture_anim: [u32; 2],
        track: [u32; 2],
        keys: [u32; 2],
        skinned: [u32; 2],
        weight: [u32; 2],
    }

    /// A Marth with two articles of two joints, one mesh, two states and a material animation each, after `edit`.
    pub fn fighter(edit: impl Fn(&mut DatBuilder, &At)) -> Vec<u8> {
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
            let of_child = lead(&mut b, anims, 0xC);
            let anim = lead(&mut b, of_child + 8, 0x10);
            at.texture_anim[i] = lead(&mut b, anim + 8, 0x18);
            at.end_frame[i] = lead(&mut b, at.texture_anim[i] + 8, 0x10) + 4;
            // the picture's number: 0, from the first frame on
            at.track[i] = lead(&mut b, at.end_frame[i] + 4, 0x14);
            b.put_u32(at.track[i] + 4, 2);
            b.put_u8(at.track[i] + 0xC, 1);
            b.put_u8(at.track[i] + 0xD, 0x60);
            at.keys[i] = lead(&mut b, at.track[i] + 0x10, 2);
            b.put_u8(at.keys[i], 6);
            for (list, bytes) in [(0xC, 32), (0x10, 4)] {
                let list = lead(&mut b, at.texture_anim[i] + list, 4);
                let entry = lead(&mut b, list, 0x18);
                lead(&mut b, entry, bytes);
            }
            b.put_u32(at.texture_anim[i] + 0x14, 0x0001_0001);
            let colours = lead(&mut b, anim + 0xC, 8);
            let colour = lead(&mut b, colours, 8);
            lead(&mut b, colour + 4, 0x10);
            let model = lead(&mut b, article + 0x10, 0x10);
            let joint = lead(&mut b, model, 0x40);
            at.child[i] = lead(&mut b, joint + 8, 0x40);
            for j in [joint, at.child[i]] {
                (0..3).for_each(|k| b.put_f32(j + 0x20 + 4 * k, 1.0));
            }
            at.mesh[i] = lead(&mut b, at.child[i] + 0x10, 0x10);
            at.material[i] = lead(&mut b, at.mesh[i] + 8, 0x18);
            lead(&mut b, at.material[i] + 0xC, 0x14);
            at.texture[i] = lead(&mut b, at.material[i] + 8, 0x5C);
            b.put_u16(at.texture[i] + 0x3C, 0x0101);
            let image = lead(&mut b, at.texture[i] + 0x4C, 0x18);
            b.put_u32(image + 4, 0x0008_0008);
            at.picture[i] = lead(&mut b, image, 32);
            let palette = lead(&mut b, at.texture[i] + 0x50, 0x10);
            lead(&mut b, palette, 32);
            // one mesh on the joint itself, one that both joints pull at
            let rigid = lead(&mut b, at.mesh[i] + 0xC, 0x18);
            at.skinned[i] = lead(&mut b, rigid + 4, 0x18);
            for p in [rigid, at.skinned[i]] {
                b.put_u16(p + 0xE, 1);
                let vertices = lead(&mut b, p + 8, 0x30);
                b.put_u32(vertices, 9);
                b.put_u32(vertices + 0x18, 0xFF);
                lead(&mut b, vertices + 0x14, 36);
                lead(&mut b, p + 0x10, 32);
            }
            b.put_u16(at.skinned[i] + 0xC, 0x2000);
            let lists = lead(&mut b, at.skinned[i] + 0x14, 8);
            at.weight[i] = lead(&mut b, lists, 24);
            b.put_u32(joint + 4, 2); // a skeleton's root
            for (k, j) in [joint, at.child[i]].into_iter().enumerate() {
                b.put_ptr(at.weight[i] + 8 * k as u32, j);
                b.put_f32(at.weight[i] + 8 * k as u32 + 4, 0.5);
                lead(&mut b, j + 0x38, 0x30);
            }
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
        let still = |slot, disc: Vec<u8>| fits(18, looks::Part::Item(slot), &disc, &r.taken[0].dat).is_ok();
        assert!(still(1, fighter(|_, _| {})) && !still(1, fighter(|b, at| b.put_f32(at.child[1] + 0x2C, 5.0))) && !still(9, fighter(|_, _| {})));
        // the copy has all of it
        let file = fighter(|b, at| b.put_u8(at.picture[1], 7));
        let (file, dat) = (Archive::parse(&file).unwrap(), Archive::parse(&r.taken[0].dat).unwrap());
        let (mut a, mut b) = (Copier::new(&file), Copier::new(&dat));
        let ptr = |at: u32| file.ptr(at).unwrap().unwrap();
        let article = ptr(ptr(file.roots[0].1 + ITEMS) + 4);
        let (joint, anims) = (ptr(ptr(article + 0x10)), ptr(ptr(article + 0xC) + 4));
        a.set_model(joint).unwrap();
        b.set_model(dat.roots[0].1).unwrap();
        assert!(a.same_look(&b, Joint, joint, dat.roots[0].1) && a.same_look(&b, MatAnimJoint, anims, dat.roots[1].1));

        // nothing was forgotten on the way
        unsafe {
            let anim = &*(*(*look.matanims[0]).child).matanim;
            let pictures = &*anim.texanim;
            assert!(!anim.renderanim.is_null() && !(*(*anim.renderanim).chananim).aobjdesc.is_null());
            assert!(!(*pictures.imagetbl).is_null() && !(*pictures.tluttbl).is_null() && !(*(*pictures.aobjdesc).fobjdesc).ad.is_null());
            let child = (*look.joint).child;
            let mesh = &*(*child).u.dobjdesc;
            let (texture, skinned) = (&*(*mesh.mobjdesc).texdesc, &*(*mesh.pobjdesc).next);
            assert!(!texture.imagedesc.is_null() && !texture.tlutdesc.is_null() && !(*mesh.mobjdesc).mat.is_null());
            let weights = *(skinned.u.envelope_p as *const *const melee_types::HSD_EnvelopeDesc);
            assert_eq!([(*weights).joint, (*weights.add(1)).joint, (*weights.add(2)).joint], [look.joint, child, std::ptr::null_mut()]);
        }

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
    fn some_slots_take_no_look() {
        let purin = super::super::catalog::fighter_by_pl("Pr").unwrap();
        let r = take(purin, &fighter(|_, _| {}), &fighter(|b, at| (b.put_u8(at.picture[0], 7), b.put_u8(at.picture[1], 7)).0)).unwrap();
        assert_eq!((parts_of(&r), r.left_out), (vec![Part::Item(0)], vec!["Part 1: this part doesn't work yet.".to_string()]));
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
        // what would stop the game, or this
        type Edit = fn(&mut DatBuilder, &At);
        let edits: [(&str, Edit); 19] = [
            ("a mesh list that loops", |b, at| b.put_ptr(at.mesh[0] + 4, at.mesh[0])),
            ("a material without a colour", |b, at| b.put_u32(at.material[0] + 4, 0x2000_0000)),
            ("a texture that repeats 0 times", |b, at| b.put_u8(at.texture[0] + 0x3C, 0)),
            ("a picture that is cut off", |b, at| b.put_ptr(at.picture[0] + 4, at.picture[0] + 4)),
            ("a picture number too high", |b, at| b.put_u16(at.texture_anim[0] + 0x14, 0)),
            ("the same, further on", |b, at| b.put_u8(at.keys[0] + 1, 1)),
            ("a line between pictures", |b, at| b.put_u8(at.keys[0], 2)),
            ("a curve between pictures", |b, at| b.put_u8(at.keys[0], 4)),
            ("a key without its value", |b, at| b.put_u32(at.track[0] + 4, 1)),
            ("a track for a colour that is not there", |b, at| b.put_u8(at.track[0] + 0xC, 23)),
            ("a track for a level of detail that is not there", |b, at| b.put_u8(at.track[0] + 0xC, 11)),
            ("a list of palettes that is not there", |b, at| b.put_ptr(at.texture_anim[0] + 0x10, 0xFFFF_FFF0)),
            ("a mesh on another part's joint", |b, at| b.put_ptr(at.skinned[0] + 0x14, at.child[1])),
            ("the same, rigid", |b, at| (b.put_u16(at.skinned[0] + 0xC, 0), b.put_ptr(at.skinned[0] + 0x14, at.child[1])).0),
            ("a weight on another part's joint", |b, at| b.put_ptr(at.weight[0], at.child[1])),
            ("no weight", |b, at| b.put_ptr(at.skinned[0] + 0x14, at.common[0])),
            ("shapes", |b, at| b.put_u16(at.skinned[0] + 0xC, 0x1000)),
            ("a track longer than the file", |b, at| b.put_u32(at.track[0] + 4, 1 << 30)),
            ("meshes that overlap", |b, at| {
                let mut last = at.skinned[0];
                for k in 0..900 {
                    let p = b.alloc(0x18, 4);
                    let d = b.data[last as usize + 8..last as usize + 0x18].to_vec();
                    b.data[p as usize + 8..p as usize + 0x18].copy_from_slice(&d);
                    let (v, w) = (b.alloc(0x18, 4), b.alloc(0x8000, 4));
                    b.put_u32(v, 0xFF);
                    b.put_ptr(p + 8, v);
                    b.put_ptr(p + 0x10, w - 4 * k);
                    b.put_u16(p + 0xC, 0);
                    b.put_u32(p + 0x14, 0);
                    b.put_u16(p + 0xE, 0x400);
                    b.put_ptr(last + 4, p);
                    last = p;
                }
            }),
        ];
        for (what, edit) in edits {
            let e = after(edit).err();
            assert!(matches!(e.as_deref(), Some("Part 0: this part doesn't work yet." | "The game could not read this fighter file.")), "{what}: {e:?}");
        }
        // small, but a lot of work or a lot to make
        // `n` copies of the thing at `first` after it, `next` in each leading on
        fn chain(b: &mut DatBuilder, first: u32, len: usize, next: u32, pointers: &[u32], n: usize) {
            let of = b.data[first as usize..][..len].to_vec();
            let mut last = first;
            for _ in 0..n {
                let x = b.alloc(len, 4);
                b.data[x as usize..].copy_from_slice(&of);
                for &o in pointers {
                    b.put_ptr(x + o, u32::from_be_bytes(of[o as usize..][..4].try_into().unwrap()));
                }
                b.put_ptr(last + next, x);
                last = x;
            }
        }
        let much: [(&str, Edit); 4] = [
            ("meshes that share their textures", |b, at| {
                chain(b, at.texture[0], 0x5C, 4, &[0x4C, 0x50], 200);
                chain(b, at.mesh[0], 0x10, 4, &[8, 0xC], 200);
            }),
            ("animations that share a long track", |b, at| {
                let keys = b.alloc(3 << 20, 4);
                b.data[keys as usize..].as_chunks_mut().0.iter_mut().for_each(|k| *k = [1, 0, 1]);
                b.put_ptr(at.track[0] + 0x10, keys);
                b.put_u32(at.track[0] + 4, 3 << 20);
                chain(b, at.texture_anim[0], 0x18, 0, &[8, 0xC, 0x10], 6);
            }),
            ("meshes that share their weights", |b, at| chain(b, at.skinned[0], 0x18, 4, &[8, 0x10, 0x14], 900)),
            ("a wait that is too long", |b, at| {
                let keys = b.alloc(8, 4);
                b.data[keys as usize..].copy_from_slice(&[1, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F]);
                b.put_ptr(at.track[0] + 0x10, keys);
                b.put_u32(at.track[0] + 4, 8);
            }),
        ];
        for (what, edit) in much {
            assert_eq!(after(edit).err().as_deref(), Some("Part 0: this part doesn't work yet."), "{what}");
        }
        // a joint that is copied from inside a mesh, as the mesh names it, and has that mesh again
        let beside = |b: &mut DatBuilder, at: &At, mesh: bool| {
            let joint = b.alloc(0x40, 4);
            (0..3).for_each(|k| b.put_f32(joint + 0x20 + 4 * k, 1.0));
            let bind = b.alloc(0x30, 4);
            b.put_ptr(joint + 0x38, bind);
            let root = u32::from_be_bytes(b.data[at.weight[0] as usize..][..4].try_into().unwrap());
            b.put_ptr(root + 0xC, joint);
            b.put_ptr(at.weight[0] + 8, joint);
            if mesh {
                let again = b.alloc(0x10, 4);
                b.put_ptr(again + 0xC, at.skinned[0]);
                b.put_ptr(joint + 0x10, again);
            }
        };
        let own = fighter(|b, at| beside(b, at, false));
        let with = |mesh: bool| take(18, &own, &fighter(|b, at| (beside(b, at, mesh), b.put_u8(at.picture[0], 7)).0));
        assert_eq!(with(false).map(|r| (r.taken.len(), r.left_out)), Ok((1, vec![])));
        assert_eq!(with(true).err().as_deref(), Some("Part 0: this part doesn't work yet."));
        // a place in a picture that the file calls a pointer is part of the picture
        assert!(after(|b, at| b.put_ptr(at.picture[0] + 4, at.mesh[0])).is_ok());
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
            for slot in (0..c.starts.extent(items) / 4).filter(|&s| !REFUSED.iter().any(|r| (r.0, r.1 as u32) == (row.pl, s))) {
                let Some(article) = a.ptr(items + 4 * slot).unwrap() else { continue };
                let Some(joint) = a.ptr(article + 0x10).unwrap().and_then(|m| a.ptr(m).unwrap()) else { continue };
                let states = a.ptr(article + 0xC).unwrap().map_or(Vec::new(), |l| (0..c.starts.extent(l) / 0x10).map(|i| l + 0x10 * i).collect());
                c.set_model(joint).unwrap();
                let dat = c.part(&a, joint, joint, &states).unwrap_or_else(|e| panic!("{} {slot}: {e}", row.pl));
                let copy = Archive::parse(&dat).unwrap();
                let at = |name: &str| copy.roots.iter().find(|r| r.0 == name).map(|r| r.1);
                let mut copy = Copier::new(&copy);
                copy.set_model(at("look_joint").unwrap()).unwrap();
                assert!(c.same_look(&copy, Joint, joint, at("look_joint").unwrap()), "{} {slot}: the model", row.pl);
                for (i, &s) in states.iter().enumerate() {
                    if let Some(m) = a.ptr(s + 4).unwrap() {
                        assert!(c.same_look(&copy, MatAnimJoint, m, at(&format!("state{i}_matanim")).unwrap()), "{} {slot}: state {i}", row.pl);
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
