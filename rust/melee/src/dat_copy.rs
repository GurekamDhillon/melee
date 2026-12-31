//! Takes things out of a game file (an HSD archive) with all they lead to, following only pointers it knows: a laser's model out
//! of a fighter file (`nucleus/parts.rs`), pieces of costumes (`wardrobe/build.rs`).
use crate::cosmetics::{Archive, MAX_OBJS};
use melee_engine::dat_custom::Bounds;
use melee_gx::texture::texture_source_size;
use melee_runtime::dat::DatBuilder;
use melee_runtime::tobj::track;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};

/// The most things one model or animation makes in the game. The largest on the disc or in the sample makes 704.
pub const MAX_MADE: u32 = 1 << 12;

/// The largest file read or written, many times what a fighter's is.
pub const MAX_FILE: usize = 8 << 20;

/// What a pointer leads to. The copy follows only what is listed here, so nothing else of the file can come along.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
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

/// Copies things out of an archive into another.
pub struct Copier<'a> {
    pub from: &'a Archive<'a>,
    pub starts: Bounds,
    /// The joints of the model that is copied. Its meshes may name no other.
    tree: HashSet<u32>,
    pub to: DatBuilder,
    /// Where the copy is, and how many things the game makes from it: what two others share, it makes twice. What is entered
    /// here beforehand is not copied.
    pub done: HashMap<(Kind, u32), (u32, u32)>,
    /// What is being copied, from the root down.
    pub open: Vec<(Kind, u32)>,
    /// Work left for this model. A small file can name the same things again and again.
    steps: Cell<u32>,
    /// The most things the game may make from one copy.
    pub most: u32,
    /// Joints of `from` and the joints of another file that [`Self::same_look`] takes for the same ones.
    pub twins: HashMap<u32, u32>,
}

impl<'a> Copier<'a> {
    pub fn new(from: &'a Archive<'a>) -> Self {
        Copier {
            from,
            starts: from.bounds(),
            tree: HashSet::new(),
            to: DatBuilder::new(),
            done: HashMap::new(),
            open: Vec::new(),
            steps: Cell::new(0),
            most: MAX_MADE,
            twins: HashMap::new(),
        }
    }

    /// From here on `joint` is the model. Its joints in the game's order: a joint, what hangs on it, then the next one.
    pub fn set_model(&mut self, joint: u32) -> Result<Vec<u32>, String> {
        self.steps.set(1 << 24);
        self.tree.clear();
        let (mut joints, mut todo) = (Vec::new(), vec![joint]);
        while let Some(j) = todo.pop() {
            if self.tree.insert(j) {
                joints.push(j);
                todo.extend([self.from.ptr(j + 0xC)?, self.from.ptr(j + 8)?].into_iter().flatten());
            }
        }
        Ok(joints)
    }

    pub fn step(&self, n: u32) -> Result<(), String> {
        self.steps.set(self.steps.get().checked_sub(n).ok_or("too much to check")?);
        Ok(())
    }

    /// How long the thing at `at` is, and the pointers in it. Err: something in it would stop the game.
    pub(crate) fn shape(&self, k: Kind, at: u32) -> Result<(u32, Vec<(u32, Kind)>), String> {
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
    pub fn list(&self, first: Option<u32>, next: u32) -> Result<Vec<u32>, String> {
        let (mut all, mut at) = (Vec::new(), first);
        while let Some(x) = at {
            all.push(x);
            at = self.from.ptr(x + next)?;
        }
        Ok(all)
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
    pub fn same_look(&self, other: &Copier, k: Kind, x: u32, y: u32) -> bool {
        let (mut todo, mut seen) = (vec![(k, x, y)], HashSet::new());
        while let Some((k, x, y)) = todo.pop() {
            if !seen.insert((k, x, y)) || (k == Joint && self.twins.get(&x) == Some(&y)) {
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
    pub fn copy(&mut self, k: Kind, at: u32) -> Result<u32, String> {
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
                    if made > self.most {
                        return Err("too much for the game to make".into());
                    }
                }
            }
        }
        self.done.insert((k, at), (new, made));
        self.open.pop();
        Ok(new)
    }

    /// The vertices these meshes use, in tables of their own, and their drawing lists with the new numbers: what is copied from now
    /// on gets those. All parts of an outfit share one table, and a hat would bring it whole.
    pub fn trim(&mut self, meshes: &[u32]) -> Result<(), String> {
        let f = self.from;
        // by table: how long an entry is, and the new number of each that is used
        let mut tables: HashMap<u32, (u32, BTreeMap<u32, u32>)> = HashMap::new();
        let mut lists = Vec::new();
        for &mesh in meshes {
            // each value of a vertex: its length in the list, and the table it is a number of
            let mut values = Vec::new();
            let mut at = f.ptr(mesh + 8)?.ok_or("a mesh's vertices are missing")?;
            while f.word(at)? != 0xFF {
                values.push(match (f.word(at + 4)?, f.ptr(at + 0x14)?) {
                    // a matrix
                    (1, _) if f.word(at)? < 9 => (1, None),
                    (wide @ 2..=3, Some(table)) => {
                        let long = f.word(at + 0x10)? & 0xFFFF;
                        if tables.entry(table).or_insert((long, BTreeMap::new())).0 != long {
                            return Err("a table with two kinds of entries".into());
                        }
                        (wide as usize - 1, Some(table))
                    }
                    _ => return Err("an unknown kind of vertex".into()),
                });
                at += 0x18;
            }
            let at = f.ptr(mesh + 0x10)?.ok_or("a mesh's drawing list is missing")?;
            let list = f.bytes(at, (f.word(mesh + 0xC)? & 0xFFFF) * 32)?.to_vec();
            let (mut i, mut numbers) = (0, Vec::new());
            let next = |i: &mut usize, wide: usize| {
                *i += wide;
                list.get(*i - wide..*i).map(|b| b.iter().fold(0, |n, &b| n << 8 | b as u32)).ok_or("a drawing list that is cut off")
            };
            while i < list.len() && next(&mut i, 1)? != 0 {
                for _ in 0..next(&mut i, 2)? {
                    for &(wide, table) in &values {
                        let n = next(&mut i, wide)?;
                        if let Some(table) = table {
                            tables.get_mut(&table).unwrap().1.insert(n, 0);
                            numbers.push((i - wide..i, table, n));
                        }
                    }
                }
            }
            lists.push((at, list, numbers));
        }
        for (&table, (long, numbers)) in &mut tables {
            let mut entries = Vec::new();
            for (new, (&n, to)) in numbers.iter_mut().enumerate() {
                if (n + 1) * *long > self.starts.extent(table) {
                    return Err("a vertex past the end of its table".into());
                }
                entries.extend_from_slice(f.bytes(table + n * *long, *long)?);
                *to = new as u32;
            }
            let new = self.to.alloc(entries.len(), 32);
            self.to.data[new as usize..].copy_from_slice(&entries);
            self.done.insert((Block, table), (new, 0));
        }
        for (at, mut list, numbers) in lists {
            for (place, table, n) in numbers {
                let wide = place.len();
                list[place].copy_from_slice(&tables[&table].1[&n].to_be_bytes()[4 - wide..]);
            }
            let new = self.to.alloc(list.len(), 32);
            self.to.data[new as usize..].copy_from_slice(&list);
            self.done.insert((Bytes(list.len() as u32), at), (new, 0));
        }
        Ok(())
    }
}
