//! Whether a stage file changes only how the stage looks. One player can then use it in an online match alone, so
//! everything the match reads has to be the disc's. What this check cannot read, it refuses.
//!
//! Free are meshes, materials, pictures and their keys, lights, the fog's values and shadows. How long a mesh's animation
//! lasts is not: stages wait for one and then draw from the match's random numbers (`grAnime_801C83D0`, `grbattle.rs`).
//! Most skins replace the background's joints too. For the stages in `ROWS` it is known which joints the match reads, so
//! there the others are free.

use crate::cosmetics::{class_like, classical_scale_free, Archive, Walk, JOBJ_CLASSICAL_SCALE, JOBJ_PTCL, JOBJ_SPLINE, RENDER_FLAGS};
use crate::nucleus::parts::MAX_MADE;
use crate::skin_share::{Cache, Entry};
use melee_data::modreg;
use melee_engine::dat_custom::{ptcl_places, Bounds};
use melee_runtime::jobj::{make_matrix_local, JOBJ_USE_QUATERNION};
use melee_runtime::mtx::{Quaternion, Vec3};
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::path::Path;

/// The rule's version. Raise it when the check, or `archive::check_loadable`, changes what passes: every file is then
/// checked again.
pub const STAGE_RULE: u32 = 5;

/// Why a file is refused, as the player reads it.
type Why = &'static str;
type Check = Result<(), Why>;
const GROUND: Why = "it changes the ground";
const POINTS: Why = "it moves spawns, camera or blast zones";
const DATA: Why = "it changes stage data";
const PARTS: Why = "it moves parts of the stage";
const LENGTH: Why = "its animations last longer or shorter";
const PARTICLES: Why = "its particles can change a match";
const UNKNOWN: Why = "the game could not check it";

fn need(same: bool, why: Why) -> Check {
    if same { Ok(()) } else { Err(why) }
}

/// The largest file read. It keeps every sum of offsets far inside a u32.
const MAX_FILE: usize = 64 << 20;
/// The most list items read in one file, several times what the largest stage needs. A list can run in a circle.
const MAX_STEPS: usize = 1 << 22;
/// The most joints of a model: its cost grows with the square of a chain of them (20,000 ate 40 GB). Real ones need 209.
pub(crate) const MAX_JOINTS: usize = 1 << 10;
/// The most joints from the root down to one. Real ones need 16.
const MAX_DEPTH: usize = 64;
/// The most lights in a list. Real ones have 6.
const MAX_LIGHTS: usize = 64;
/// The animation sets of a model that are read. The stages' code asks for none past them: the disc's have up to 22.
const MAX_SETS: usize = 64;
const JOBJ_INSTANCE: u32 = 1 << 12;
/// `grGroundParam`: the shadow's strength (`lbshadow.c`) and the magnifier's nine colours (`ifmagnify.c`) are only drawn.
const DRAWN_PARAMS: [u32; 10] = [4, 0xB8, 0xBC, 0xC0, 0xC4, 0xC8, 0xCC, 0xD0, 0xD4, 0xD8];
/// The two pictures the stages' code asks for by name (`grizumi.c` 726, `grpstadium.c` 237). Fountain of Dreams stops the
/// game without its own.
const ASKED: [&str; 2] = ["GrdIzumi_cd_wt_GrdIzumiDummy1_1_image_desc", "GrdPStadiumBG_OVDummy_mat6962_GrdPStadiumDummy_0_image_desc"];
/// Fountain of Dreams' stars. Its code draws them if they are there (`grizumi.c` 624).
const STAR: &str = "GrdIzumiStar_TopN_joint";

/// What a stage's own code does with single joints of its models, each as (model, joint number). The match reads no other
/// joint of these stages, but for points, links and particles, which the file names itself.
struct Row {
    stage: &'static str,
    /// The match reads where the joint is.
    place: &'static [(usize, usize)],
    /// The stage waits for the end of an animation on it.
    wait: &'static [(usize, usize)],
    /// The code uses it without a look whether it is there.
    needs: &'static [(usize, usize)],
    /// The code starts its animation by its number, if the joint is there.
    started: &'static [(usize, usize)],
    /// The model whose fog the match reads: Final Destination draws a colour until it is not the fog's (`grlast.c` 655).
    fog: Option<usize>,
    /// The model whose lights the stage starts with: the first one with that flag in its code (`Ground_801C466C`).
    lights: usize,
}

const FREE: Row = Row { stage: "", place: &[], wait: &[], needs: &[], started: &[], fog: None, lights: 0 };
const ROWS: [Row; 6] = [
    // the code ties ground to these (grPs_803E1248); only model 5 has joints in this file
    Row { stage: "GrPs", place: &[(3, 0), (4, 0), (5, 0), (6, 0), (9, 0)], lights: 2, ..FREE },
    // Whispy Woods
    Row { stage: "GrOp", wait: &[(7, 0)], lights: 5, ..FREE },
    Row { stage: "GrNBa", wait: &[(3, 0)], lights: 6, ..FREE },
    // Randall
    Row { stage: "GrSt", place: &[(2, 1)], started: &[(3, 5)], lights: 3, ..FREE },
    Row {
        stage: "GrNLa",
        place: &[(3, 0), (7, 5)],
        wait: &[(4, 1), (5, 1), (6, 1), (7, 1), (8, 1), (7, 2)],
        started: &[(4, 1), (4, 2), (4, 16), (5, 1), (5, 2), (6, 1), (6, 2), (7, 1), (7, 2), (8, 1), (8, 2)],
        fog: Some(4),
        lights: 3,
        ..FREE
    },
    // the platforms and the water below them
    Row { stage: "GrIz", place: &[(3, 1), (3, 2), (3, 3), (3, 4), (3, 6)], needs: &[(2, 2), (2, 3)], lights: 3, ..FREE },
];

/// A file as the game has it in memory.
struct File<'a> {
    arc: &'a Archive<'a>,
    starts: Bounds,
    /// The places that wait for another file's symbol. The game sets them to NULL.
    waiting: HashSet<u32>,
    steps: Cell<usize>,
    /// Something was more than the game is given: a list in a circle, or one of the numbers above.
    endless: Cell<bool>,
}

impl<'a> File<'a> {
    fn new(arc: &'a Archive<'a>) -> Result<File<'a>, Why> {
        let mut waiting = HashSet::new();
        for &(_, first) in &arc.externs {
            // each place holds the next one's offset
            let mut at = first;
            while at != u32::MAX {
                need(!arc.relocs.contains(&at) && waiting.insert(at), UNKNOWN)?;
                at = arc.word(at).map_err(|_| UNKNOWN)?;
            }
        }
        Ok(File { arc, starts: arc.bounds(), waiting, steps: Cell::new(0), endless: Cell::new(false) })
    }

    fn word(&self, at: u32) -> Result<u32, Why> {
        self.arc.word(at).map_err(|_| UNKNOWN)
    }

    fn ptr(&self, at: u32) -> Result<Option<u32>, Why> {
        self.arc.ptr(at).map_err(|_| UNKNOWN)
    }

    /// A block's length: up to the next place something points at. The game reads a script on past such a place, to its
    /// end command, a zero word.
    fn len(&self, at: u32, script: bool) -> u32 {
        let mut n = self.starts.extent(at);
        while script && at + n < self.arc.data.len() as u32 && self.word((at + n).wrapping_sub(4)) != Ok(0) {
            n += self.starts.extent(at + n);
        }
        n
    }

    fn most(&self, n: usize, limit: usize) -> Check {
        self.endless.set(self.endless.get() || n > limit);
        need(n <= limit, UNKNOWN)
    }

    /// The items of a list. Each has the place of the next one at `next`.
    fn list(&self, first: Option<u32>, next: u32) -> Result<Vec<u32>, Why> {
        let (mut items, mut at) = (Vec::new(), first);
        while let Some(item) = at {
            self.most(self.steps.replace(self.steps.get() + 1), MAX_STEPS)?;
            items.push(item);
            at = self.ptr(item + next)?;
        }
        Ok(items)
    }
}

/// A joint, the one above it, and what each animation set has for it: its own record, its meshes' and its shapes'. All
/// three begin with {child, next}.
struct Joint {
    at: u32,
    above: Option<usize>,
    sets: Vec<[Option<u32>; 3]>,
}

impl Joint {
    /// The joint's own animation, from each set that has one.
    fn moves(&self, f: &File) -> Result<Vec<u32>, Why> {
        self.sets.iter().filter_map(|s| f.ptr(s[0]? + 8).transpose()).collect()
    }
}

/// A model with its joints in the order the game counts them (`Ground_801C3FA4`).
struct Model<'a> {
    f: &'a File<'a>,
    joints: Vec<Joint>,
    /// Per set: does it play over and over?
    loops: Vec<u8>,
    /// How many joints, meshes, polygons and pictures the game makes of it.
    made: usize,
}

impl<'a> Model<'a> {
    /// The records are found as `HSD_JObjAddAnimAll` does: child by child beside the joints. Nothing on the disc has
    /// constraints, instances or HSD class names here. They could run other code or crash, so a file that has one is refused.
    fn new(f: &'a File<'a>, root: Option<u32>, sets: Vec<[Option<u32>; 3]>, loops: Vec<u8>) -> Result<Model<'a>, Why> {
        let (mut joints, mut depths, mut drawn, mut made) = (Vec::new(), Vec::<usize>::new(), HashSet::new(), 0);
        let mut todo: Vec<_> = root.map(|r| (r, None, sets)).into_iter().collect();
        while let Some((at, above, sets)) = todo.pop() {
            let flags = f.word(at + 4)?;
            // what the game makes of it: a list counts each time that something names it
            made += 1;
            f.most(joints.len() + 1, MAX_JOINTS)?;
            depths.push(above.map_or(1, |i: usize| depths[i] + 1));
            f.most(depths[joints.len()], MAX_DEPTH)?;
            let named = f.arc.class_name(at).map_err(|_| UNKNOWN)?.is_some_and(class_like);
            need(!named && flags & JOBJ_INSTANCE == 0 && f.ptr(at + 0x3C)?.is_none(), UNKNOWN)?;
            if flags & (JOBJ_PTCL | JOBJ_SPLINE) == 0 {
                Walk::draw_objs(f.arc, f.ptr(at + 0x10)?, &mut drawn).map_err(|_| UNKNOWN)?;
                // refuses a list that runs in a circle: the game would never finish loading it
                let meshes = f.list(f.ptr(at + 0x10)?, 4)?;
                for mesh in meshes {
                    made += 1 + f.list(f.ptr(mesh + 0xC)?, 4)?.len();
                    if let Some(material) = f.ptr(mesh + 8)? {
                        made += f.list(f.ptr(material + 8)?, 4)?.len();
                    }
                }
                f.most(made, MAX_MADE as usize)?;
            }
            let step = |k: u32| -> Result<Vec<[Option<u32>; 3]>, Why> {
                let mut to = vec![[None; 3]; sets.len()];
                for (to, from) in to.iter_mut().flatten().zip(sets.iter().flatten()) {
                    *to = from.map_or(Ok(None), |p| f.ptr(p + k))?;
                }
                Ok(to)
            };
            // the child is taken first. Only the root's own tree is animated, not the joints beside it (grAnime_801C8138)
            if let Some(next) = f.ptr(at + 0xC)? {
                todo.push((next, above, if above.is_some() { step(4)? } else { vec![[None; 3]; sets.len()] }));
            }
            if let Some(child) = f.ptr(at + 8)? {
                todo.push((child, Some(joints.len()), step(0)?));
            }
            joints.push(Joint { at, above, sets });
        }
        let model = Model { f, joints, loops, made };
        // the same for the keys, and for the joints whose spline an animation follows: a tree of their own
        for s in 0..model.loops.len() {
            let mut things = 0;
            for anim in model.hangs(0..model.joints.len(), s, 7)?.into_values() {
                things += 1 + f.list(f.ptr(anim + 8)?, 0)?.len();
                if let Some(joint) = f.ptr(anim + 0xC)? {
                    things += Model::new(f, Some(joint), Vec::new(), Vec::new())?.made;
                }
                f.most(things, MAX_MADE as usize)?;
            }
        }
        Ok(model)
    }

    /// The animation sets of a model with three tables of them, `least` or more. The game takes a set by its number and does
    /// not check it against the table, so a shorter table is refused.
    fn sets(f: &File, at: u32, least: usize) -> Result<Vec<[Option<u32>; 3]>, Why> {
        let mut sets = vec![[None; 3]; MAX_SETS];
        for (t, k) in [4, 8, 0xC].into_iter().enumerate() {
            let Some(table) = f.ptr(at + k)? else { continue };
            // the engine's table ends with its first empty place, wherever the next block starts (`ptr_table_arrays`)
            let long = (f.len(table, false) / 4).max(1);
            let full = (0..long).take_while(|s| f.arc.relocs.contains(&(table + 4 * s))).count();
            need(least <= (long as usize).min(full + 1), PARTS)?;
            for s in 0..full.min(MAX_SETS) {
                sets[s][t] = f.ptr(table + 4 * s as u32)?;
            }
        }
        sets.truncate(sets.iter().rposition(|s| *s != [None; 3]).map_or(0, |s| s + 1).max(least));
        Ok(sets)
    }

    /// An entry of `map_head`.
    fn entry(f: &'a File<'a>, at: u32, least: usize) -> Result<Model<'a>, Why> {
        let sets = Model::sets(f, at, least)?;
        let mut loops = vec![0; sets.len()];
        if let Some(at) = f.ptr(at + 0x28)? {
            loops.copy_from_slice(f.arc.data.get(at as usize..at as usize + sets.len()).ok_or(UNKNOWN)?);
        }
        Model::new(f, f.ptr(at)?, sets, loops)
    }

    /// An item's, with its states: {the joints' animation, the meshes', parameters, script} each, at 0xC of the article. The
    /// model is at 0x10.
    fn item(f: &'a File<'a>, article: u32, states: u32) -> Result<Model<'a>, Why> {
        let (at, model) = f.ptr(article + 0xC)?.zip(f.ptr(article + 0x10)?).ok_or(UNKNOWN)?;
        let sets = (0..states).map(|k| Ok([f.ptr(at + 0x10 * k)?, f.ptr(at + 0x10 * k + 4)?, None]));
        let sets = sets.collect::<Result<Vec<_>, Why>>()?;
        let loops = vec![0; sets.len()];
        Model::new(f, f.ptr(model)?, sets, loops)
    }

    /// Where set `s` hangs an animation on these joints, in the order `JObjForeachAnim` looks at them, and the animation.
    /// `kinds`: 1 the joints' own, 2 the materials' and pictures', 4 the shapes'.
    fn hangs(&self, joints: Range<usize>, s: usize, kinds: u32) -> Result<BTreeMap<(usize, usize, usize), u32>, Why> {
        let (f, mut on) = (self.f, BTreeMap::new());
        for i in joints {
            let Joint { at, sets, .. } = &self.joints[i];
            let [own, mesh, shape] = sets[s];
            if let (Some(own), 1) = (own, kinds & 1) {
                on.insert((i, 0, 0), f.ptr(own + 8)?);
            }
            if f.word(at + 4)? & (JOBJ_PTCL | JOBJ_SPLINE) != 0 {
                continue;
            }
            let of = |record: Option<u32>| f.list(record.map_or(Ok(None), |r| f.ptr(r + 8))?, 0);
            let (meshes, shapes) = (of(mesh)?, of(shape)?);
            for (d, mesh) in f.list(f.ptr(at + 0x10)?, 4)?.into_iter().enumerate() {
                if let (Some(record), Some(material), 2) = (meshes.get(d), f.ptr(mesh + 8)?, kinds & 2) {
                    on.insert((i, d + 1, 0), f.ptr(record + 4)?);
                    let pictures = f.list(f.ptr(record + 8)?, 0)?;
                    for (t, picture) in f.list(f.ptr(material + 8)?, 4)?.into_iter().enumerate() {
                        // the first one for the picture's id (lookupTextureAnim)
                        let id = f.word(picture + 8)?;
                        if let Some(p) = pictures.iter().find(|p| f.word(*p + 4) == Ok(id)) {
                            on.insert((i, d + 1, t + 1), f.ptr(p + 8)?);
                        }
                    }
                }
                if let (Some(record), Some(polygons), 4) = (shapes.get(d), f.ptr(mesh + 0xC)?, kinds & 4) {
                    if let (Some(first), 0x1000) = (f.ptr(record + 4)?, f.word(polygons + 0xC)? >> 16 & 0x3000) {
                        // no file has one for the second polygon
                        need(f.ptr(first)?.is_none(), UNKNOWN)?;
                        on.insert((i, d + 1, usize::MAX), f.ptr(first + 4)?);
                    }
                }
            }
        }
        // a record can be empty
        Ok(on.into_iter().filter_map(|(at, anim)| Some((at, anim?))).collect())
    }

    /// Joint `i` and all below it.
    fn under(&self, i: usize) -> Range<usize> {
        let n = self.joints.len();
        i.min(n)..(i + 1..n).find(|j| self.joints[*j].above < Some(i)).unwrap_or(n)
    }

    /// The joints that start particles and sounds: particle joints and those with a track of type 40, 41 or 42 (`JObjUpdateFunc`).
    fn emitters(&self) -> Result<Vec<usize>, Why> {
        let (f, mut found) = (self.f, Vec::new());
        for (i, joint) in self.joints.iter().enumerate() {
            let mut starts = f.word(joint.at + 4)? & JOBJ_PTCL != 0;
            for anim in joint.moves(f)? {
                for track in f.list(f.ptr(anim + 8)?, 0)? {
                    starts |= (40..=42).contains(&(f.word(track + 0xC)? >> 24));
                }
            }
            if starts {
                found.push(i);
            }
        }
        Ok(found)
    }

    /// What a wait on these joints sees in every set: flags and end frame of the first animation it finds, whether this set
    /// brought it, and what loops. `on_top`: also for every set started on top of another one. A start by number leaves the
    /// older animations it has none for (`grAnime_801C6A54`).
    fn waits(&self, joints: Range<usize>, kinds: u32, on_top: bool) -> Result<Vec<Option<(u32, u32, bool, [u8; 2])>>, Why> {
        let sets = self.loops.iter().enumerate().map(|(s, l)| Ok((self.hangs(joints.clone(), s, kinds)?, *l))).collect::<Result<Vec<_>, _>>()?;
        let (alone, mut seen) = (vec![(BTreeMap::new(), 0)], Vec::new());
        for (old, k) in if on_top { &sets } else { &alone } {
            for (new, l) in &sets {
                let mut on = old.clone();
                on.extend(new);
                let first = on.pop_first();
                seen.push(first.map(|(at, a)| Ok((self.f.word(a)?, self.f.word(a + 4)?, new.contains_key(&at), [*k, *l]))).transpose()?);
            }
        }
        Ok(seen)
    }

    /// The `i`-th record of each set in memory is joint `i`'s. An animation started by number takes that one, whatever the
    /// tree says (grAnime_801C7C1C). Without the joint or the set nothing starts. The engine has the whole records up to
    /// the next public name or the end of the data (`ptr_table_arrays`).
    fn in_order(&self, i: usize) -> bool {
        let Some(joint) = self.joints.get(i) else { return true };
        let by_number = |t: usize, first: u32, set: Option<u32>| {
            let size = [0x14, 0xC, 0xC][t];
            let (own, data) = (first + size * i as u32, self.f.arc.data.len() as u32);
            set == Some(own) && self.f.arc.roots.iter().map(|r| r.1).chain([data]).all(|end| end <= first || end >= own + size)
        };
        joint.sets.iter().zip(&self.joints[0].sets).all(|(set, first)| (0..3).all(|t| first[t].is_none_or(|f| by_number(t, f, set[t]))))
    }
}

/// The disc's file and the other one, side by side.
struct Pair<'a> {
    a: &'a File<'a>,
    b: &'a File<'a>,
    row: Option<&'a Row>,
    /// The blocks already compared, as scripts or not.
    seen: HashSet<(u32, u32, bool)>,
}

impl<'a> Pair<'a> {
    /// `n` bytes of an object, but for the words at `free`, and whole blocks where its pointers lead. Or neither has it.
    fn equal(&mut self, x: impl Into<Option<u32>>, y: impl Into<Option<u32>>, n: u32, free: &[u32]) -> bool {
        match (x.into(), y.into()) {
            (Some(x), Some(y)) => self.follow(x, y, n, free, false),
            (x, y) => x == y,
        }
    }

    fn follow(&mut self, x: u32, y: u32, n: u32, free: &[u32], script: bool) -> bool {
        let (a, b) = (self.a, self.b);
        let kind = |f: &File, at: u32| (f.arc.relocs.contains(&at), f.waiting.contains(&at));
        let mut todo = vec![(x, y, n, free)];
        while let Some((x, y, n, free)) = todo.pop() {
            // the engine ends a table where the next block starts (`Bounds::extent`)
            if b.len(y, script) < n.min(a.len(x, script)) {
                return false;
            }
            let mut k = 0;
            while k < n {
                if free.contains(&k) {
                    k += 4;
                    continue;
                }
                let (p, q) = (x + k, y + k);
                let (listed, waits) = kind(a, p);
                if kind(b, q) != (listed, waits) {
                    return false;
                }
                if listed {
                    let (Ok(x), Ok(y)) = (a.word(p), b.word(q)) else { return false };
                    if self.seen.insert((x, y, script)) {
                        todo.push((x, y, a.len(x, script), &[]));
                    }
                } else if !waits && a.arc.data.get(p as usize) != b.arc.data.get(q as usize) {
                    return false;
                }
                k += if listed || waits { 4 } else { 1 };
            }
        }
        true
    }

    /// Flags but for the `free` ones, rest pose, constraints, and the spline of a joint that has one. `flat`: a turn
    /// counts by what it does to the x and y of ground at z = 0. Exporters leave tiny ones and -0.0.
    fn desc(&mut self, x: u32, y: u32, free: u32, flat: bool) -> Result<bool, Why> {
        let plane = |f: &File, at: u32| -> Result<[f32; 6], Why> {
            let n = |k: u32| f.word(at + k).map(f32::from_bits);
            let v = |k: u32| -> Result<Vec3, Why> { Ok(Vec3 { x: n(k)?, y: n(k + 4)?, z: n(k + 8)? }) };
            let turn = v(0x14)?;
            let m = make_matrix_local(0, &v(0x20)?, &Quaternion { x: turn.x, y: turn.y, z: turn.z, w: 0.0 }, &v(0x2C)?, None).0;
            Ok([m[0][0], m[0][1], m[0][3], m[1][0], m[1][1], m[1][3]])
        };
        let (f, g) = (self.a.word(x + 4)?, self.b.word(y + 4)?);
        let meshes = if (f | g) & (JOBJ_PTCL | JOBJ_SPLINE) == 0 { 0x10 } else { 0 };
        let turn = if flat { [0x14, 0x18, 0x1C] } else { [0; 3] };
        Ok((f ^ g) & !free == 0
            && self.equal(x, y, 0x40, &[0, 4, 8, 0xC, meshes, 0x38, turn[0], turn[1], turn[2]])
            && (!flat || plane(self.a, x)? == plane(self.b, y)?))
    }

    /// The same joint, and in every set the same animation of it or none.
    fn joint(&mut self, p: &Joint, q: &Joint, free: u32, flat: bool) -> Result<bool, Why> {
        let mut same = self.desc(p.at, q.at, free, flat)?;
        for (x, y) in p.sets.iter().zip(&q.sets) {
            // {child, next, animation, the constraints' animations, flags}
            same = same && self.equal(x[0], y[0], 0x14, &[0, 4, 8]);
            let (Some(x), Some(y)) = (x[0], y[0]) else { continue };
            // {flags, end frame, keys, the joint whose spline it follows}
            let (x, y) = (self.a.ptr(x + 8)?, self.b.ptr(y + 8)?);
            same = same && self.equal(x, y, 0x10, &[0xC]);
            let (Some(x), Some(y)) = (x, y) else { continue };
            same = same
                && match (self.a.ptr(x + 0xC)?, self.b.ptr(y + 0xC)?) {
                    (Some(x), Some(y)) => self.desc(x, y, RENDER_FLAGS, false)?,
                    (x, y) => x == y,
                };
        }
        Ok(same)
    }

    /// An entry of `map_head` in both files. The game starts a set by its number if there is one, so where one file has
    /// more of them, the other's are empty.
    fn entries(&self, x: u32, y: u32) -> Result<(Model<'a>, Model<'a>), Why> {
        let mut m = Model::entry(self.a, x, 0)?;
        let n = Model::entry(self.b, y, m.loops.len())?;
        m.loops.resize(n.loops.len(), 0);
        for joint in &mut m.joints {
            joint.sets.resize(n.loops.len(), [None; 3]);
        }
        Ok((m, n))
    }

    /// Joint `i` of one model and `j` of the other are always in the same place: they and all joints above them are the
    /// same. So it is when neither model has the joint. `ground`: only its x and y count.
    fn place(&mut self, m: &Model, i: usize, n: &Model, j: usize, ground: bool) -> Result<bool, Why> {
        let (mut i, mut j, mut same) = (m.joints.get(i), n.joints.get(j), true);
        // `flat`: the ground is still at z = 0. `tilted`: its z can differ, so no joint further up may turn that into x or y
        let (mut flat, mut tilted) = (ground, false);
        while let (Some(p), Some(q)) = (i, j) {
            // a set that moves it plays once in both files, or over and over in both
            let loops = p.sets.iter().zip(m.loops.iter().zip(&n.loops)).all(|(s, (k, l))| s[0].is_none() || k == l);
            let w = |k: u32| m.f.word(p.at + k);
            let zero = |k: u32| (m.f.word(p.at + k).unwrap_or(1) | n.f.word(q.at + k).unwrap_or(1)) << 1 == 0;
            let fixed = p.moves(m.f)?.is_empty() && w(4)? & JOBJ_USE_QUATERNION == 0;
            let upright = fixed && zero(0x14) && zero(0x18);
            let unit = fixed && classical_scale_free(false, &[w(0x20)?, w(0x24)?, w(0x28)?]);
            flat = flat && fixed && zero(0x34);
            same = same && loops && (upright || !tilted) && self.joint(p, q, if unit { RENDER_FLAGS | JOBJ_CLASSICAL_SCALE } else { RENDER_FLAGS }, flat)?;
            tilted |= flat && !upright;
            flat &= upright;
            (i, j) = (p.above.map(|i| &m.joints[i]), q.above.map(|j| &n.joints[j]));
        }
        Ok(same && i.is_none() && j.is_none())
    }

    /// The joint tree and everything on it but meshes, materials and pictures. The first animation on a joint's meshes
    /// has to last as long, for whoever waits for it.
    fn whole(&mut self, m: &Model, n: &Model) -> Check {
        need(m.joints.len() == n.joints.len() && m.loops == n.loops, PARTS)?;
        for (i, (p, q)) in m.joints.iter().zip(&n.joints).enumerate() {
            // with a tree for the meshes a set starts their older animations again (grAnime_801C7C1C)
            let trees = i > 0 || p.sets.iter().zip(&q.sets).all(|(x, y)| x[1].is_some() == y[1].is_some());
            let shapes = p.sets.iter().zip(&q.sets).all(|(x, y)| self.equal(x[2], y[2], 0xC, &[0, 4]));
            need(trees && shapes && p.above == q.above && self.joint(p, q, RENDER_FLAGS, false)?, PARTS)?;
            // no stage waits for shapes alone
            for kinds in [2, 6] {
                need(m.waits(i..i + 1, kinds, true)? == n.waits(i..i + 1, kinds, true)?, LENGTH)?;
            }
        }
        Ok(())
    }

    /// Where a pointer in each file leads.
    fn both(&self, x: u32, y: u32) -> Result<(u32, u32), Why> {
        self.a.ptr(x)?.zip(self.b.ptr(y)?).ok_or(UNKNOWN)
    }

    /// `itemdata`: pointers to {kind, article}, up to a NULL (`Ground_801C0800`).
    fn items(&mut self, x: u32, y: u32) -> Check {
        let (a, b) = (self.a, self.b);
        need(b.len(y, false) >= a.len(x, false), DATA)?;
        for i in 0.. {
            let (p, q) = match (a.ptr(x + 4 * i)?, b.ptr(y + 4 * i)?) {
                (Some(p), Some(q)) => (p, q),
                (None, None) => break,
                _ => return Err(DATA),
            };
            let (s, t) = self.both(p + 4, q + 4)?;
            // the article's states are at 0xC, its model at 0x10
            let ((u, v), (d, e)) = (self.both(s + 0xC, t + 0xC)?, self.both(s + 0x10, t + 0x10)?);
            need(self.equal(p, q, 4, &[]) && self.equal(s, t, 0x18, &[0xC, 0x10]) && self.equal(d, e, 0x10, &[0]), DATA)?;
            need(b.len(v, false) >= a.len(u, false), DATA)?;
            let states = a.len(u, false) / 0x10;
            for k in (0..states).map(|k| 0x10 * k) {
                need(self.equal(u + k, v + k, 0xC, &[0, 4]) && self.follow(u + k + 0xC, v + k + 0xC, 4, &[], true), DATA)?;
            }
            let (m, n) = (Model::item(a, s, states)?, Model::item(b, t, states)?);
            self.whole(&m, &n).map_err(|_| DATA)?;
        }
        Ok(())
    }

    /// `map_texg`, the particles' pictures. A match reads how many a group has, their format and palettes, and whether
    /// each is there (`psInitDataBankLocate`, `psEnableTexture`). Groups after the disc's are free.
    fn particle_pictures(&self, x: u32, y: u32) -> Check {
        let (a, b) = (self.a, self.b);
        need(a.word(x)? <= b.word(y)?, PARTICLES)?;
        for g in (1..=a.word(x)?).map(|g| 4 * g) {
            let (p, q) = (a.word(x + g)?, b.word(y + g)?);
            need((p == 0) == (q == 0), PARTICLES)?;
            if p == 0 {
                continue;
            }
            // offsets from the bank. {pictures, format, palette format, width, height, palettes and flag, then a place for each}
            let (p, q) = (x.checked_add(p).ok_or(UNKNOWN)?, y.checked_add(q).ok_or(UNKNOWN)?);
            let (n, format, palettes) = (a.word(p)?, a.word(p + 4)?, a.word(p + 0x14)?);
            need((n, format, palettes) == (b.word(q)?, b.word(q + 4)?, b.word(q + 0x14)?), PARTICLES)?;
            for k in (0..ptcl_places(n, format, palettes) as u32).map(|k| 0x18 + 4 * k) {
                need((a.word(p + k)? == 0) == (b.word(q + k)? == 0), PARTICLES)?;
            }
        }
        Ok(())
    }

    /// `map_head`'s points, which the game looks up by id: where fighters and items appear, the corners of the camera and
    /// of the blast zones. Each model whose first joint a record names sets that record's points (`Ground_801C34AC`).
    fn points(&mut self, x: u32, y: u32) -> Check {
        let (a, b) = (self.a, self.b);
        let (count, models, (ma, mb)) = (a.word(x + 4)?, a.word(x + 0xC)?, self.both(x + 8, y + 8)?);
        need(count == b.word(y + 4)?, POINTS)?;
        for r in (0..count).map(|r| 0xC * r) {
            // {the joint, {joint number, id} for each point, how many}
            let (p, q) = self.both(x, y)?;
            let ((joint, other), (ids, theirs), n) = (self.both(p + r, q + r)?, self.both(p + r + 4, q + r + 4)?, a.word(p + r + 8)?);
            let on = |f: &File, first: u32, joint: u32| (0..models).map(|k| 0x34 * k).filter(|k| f.ptr(first + k) == Ok(Some(joint))).collect::<Vec<_>>();
            let on_these = on(a, ma, joint);
            need(!on_these.is_empty() && on_these == on(b, mb, other) && n == b.word(q + r + 8)?, POINTS)?;
            for k in on_these {
                let (m, o) = self.entries(ma + k, mb + k)?;
                for i in (0..n).map(|i| 4 * i) {
                    let (p, q) = (a.word(ids + i)?, b.word(theirs + i)?);
                    need(p as u16 == q as u16 && self.place(&m, (p >> 16) as usize, &o, (q >> 16) as usize, false)?, POINTS)?;
                }
            }
        }
        Ok(())
    }

    /// `map_head`: {points, how many, models, how many, splines, how many}, then lights and shadows.
    fn head(&mut self, x: u32, y: u32) -> Check {
        need(self.equal(x + 0xC, y + 0xC, 0xC, &[]), PARTS)?;
        self.points(x, y)?;
        // {the lights' switches, how many, the lights' animations, how many}
        let b = self.b;
        let (switches, anims) = (b.ptr(y + 0x18)?, b.ptr(y + 0x20)?);
        need(switches.is_some() || b.word(y + 0x1C)? == 0, UNKNOWN)?;
        let known = (0..b.word(y + 0x24)?).map(|i| b.ptr(anims.ok_or(UNKNOWN)? + 8 * i)).collect::<Result<HashSet<_>, _>>()?;
        let (p, q) = self.both(x + 8, y + 8)?;
        for (k, at) in (0..self.a.word(x + 0xC)?).map(|k| (k as usize, 0x34 * k)) {
            self.model(k, p + at, q + at)?;
            if self.row.is_none_or(|row| row.lights == k) {
                match b.ptr(q + at + 0x18)? {
                    Some(list) => lights(b, list, &known)?,
                    None => need(self.a.ptr(p + at + 0x18)?.is_none(), UNKNOWN)?,
                }
            }
        }
        Ok(())
    }

    fn model(&mut self, k: usize, x: u32, y: u32) -> Check {
        let (a, b) = (self.a, self.b);
        // the ground that moves with a joint: {collision joint, ?, joint number} each, and how many
        need(self.equal(x + 0x20, y + 0x20, 8, &[]), GROUND)?;
        let fog = a.ptr(x + 0x1C)?.is_some() == b.ptr(y + 0x1C)?.is_some();
        need(fog || self.row.is_some_and(|row| row.fog != Some(k)), DATA)?;
        // the joints with a shadow, and how many. The engine has the first one only, and no file has more
        let (shadow, shadows) = (b.ptr(y + 0x2C)?, b.word(y + 0x30)?);
        need(shadows == 0 || shadows == 1 && shadow.is_some(), UNKNOWN)?;
        let (m, n) = self.entries(x, y)?;
        // the game takes a model from the first of the stage's files that has its root (grDatFiles_801C6330)
        need(m.joints.is_empty() == n.joints.is_empty(), PARTS)?;
        if let Some(row) = self.row {
            return self.named(k, row, x, &m, &n);
        }
        self.whole(&m, &n)?;
        need((0..m.joints.len()).all(|i| n.in_order(i) || !m.in_order(i)), PARTS)?;
        // the entry's camera. One with a field of view is two words shorter
        let (c, d) = (a.ptr(x + 0x10)?, b.ptr(y + 0x10)?);
        let size = if c.is_some_and(|c| a.word(c + 4).is_ok_and(|w| w as u16 == 1)) { 0x38 } else { 0x40 };
        need(self.equal(c, d, size, &[]) && self.equal(x + 0x14, y + 0x14, 4, &[]), POINTS)
    }

    /// The joints of model `k` that the match reads, in a stage with a row. `x`: the model's entry in the disc's file.
    fn named(&mut self, k: usize, row: &Row, x: u32, m: &Model, n: &Model) -> Check {
        let of = |column: &[(usize, usize)]| -> Vec<usize> { column.iter().filter(|c| c.0 == k).map(|c| c.1).collect() };
        let mut ground = of(row.place);
        for i in 0..m.f.word(x + 0x24)? {
            ground.push(m.f.word(m.f.ptr(x + 0x20)?.ok_or(UNKNOWN)? + 6 * i + 2)? as u16 as usize);
        }
        for i in ground {
            need(self.place(m, i, n, i, true)?, PARTS)?;
        }
        // some are started by their number (grLast_8021B920)
        let starts = m.emitters()?;
        need(starts == n.emitters()?, PARTICLES)?;
        for i in starts {
            need(self.place(m, i, n, i, false)?, PARTICLES)?;
        }
        let started = of(row.started);
        for i in of(row.wait) {
            // one that is started without the joints below it has an animation of its own in every set
            let sees = |m: &Model| if started.contains(&i) { m.waits(i..m.under(i).end.min(i + 1), 1, false) } else { m.waits(m.under(i), 7, false) };
            need(sees(m)? == sees(n)?, LENGTH)?;
        }
        need(of(row.needs).iter().all(|i| *i < n.joints.len()) && started.iter().all(|i| n.in_order(*i)), PARTS)
    }
}

/// {light, its animations} each, up to a NULL: how the game loads the lights of a stage (`Ground_801C466C`) and of the
/// fighters (`map_plit`). How they shine is free. `known`: the stage's table of their animations (`Ground_801C43C4`).
fn lights(f: &File, list: u32, known: &HashSet<Option<u32>>) -> Check {
    let mut all = Vec::new();
    while let Some(entry) = f.ptr(list + 4 * all.len() as u32)? {
        f.most(all.len() + 1, MAX_LIGHTS)?;
        all.push((f.ptr(entry)?.ok_or(UNKNOWN)?, f.ptr(entry + 4)?));
    }
    let kind = |light: u32| f.word(light + 8).map(|flags| flags >> 16 & 3);
    // if the first one has animations, the game takes everyone's. Before that it can take out lights of kinds 1 to 3
    let &(first, anims) = all.first().ok_or(UNKNOWN)?;
    let animated = all.iter().all(|l| l.1.is_some() == anims.is_some()) || anims.is_none() && kind(first)? == 0;
    need(animated && (all.len() as u32) < f.len(list, false) / 4, UNKNOWN)?;
    for (light, anims) in all {
        f.list(Some(light), 4)?; // not in a circle
        // nothing on the disc has a class name (0) or a next light (4) here. Kinds 2 and 3 have their distances at 0x18
        need(f.ptr(light)?.or(f.ptr(light + 4)?).is_none() && (kind(light)? < 2 || f.ptr(light + 0x18)?.is_some()), UNKNOWN)?;
        // where it is and where it shines to, without a class name or constraints
        for place in [f.ptr(light + 0x10)?, f.ptr(light + 0x14)?].into_iter().flatten() {
            need(f.ptr(place)?.or(f.ptr(place + 0x10)?).is_none(), UNKNOWN)?;
        }
        let Some(anim) = anims.map_or(Ok(None), |a| f.ptr(a))? else { continue };
        need(known.is_empty() || known.contains(&Some(anim)), UNKNOWN)?;
        // {next, the colour's animation, the two places'}
        let place = |at: u32| f.ptr(at)?.map_or(Ok(None), |p| f.ptr(p));
        for anim in [f.ptr(anim + 4)?, place(anim + 8)?, place(anim + 0xC)?].into_iter().flatten() {
            f.list(f.ptr(anim + 8)?, 0)?;
            Model::new(f, f.ptr(anim + 0xC)?, Vec::new(), Vec::new())?;
        }
    }
    Ok(())
}

/// A stage's file, as the game takes it.
pub(crate) fn parse(file: &[u8]) -> Option<Archive<'_>> {
    Some(Archive { lax: true, ..Archive::parse(file).ok()? })
}

/// Whether the game would not finish loading the stage's models and lights, or stand still over them ([`File::endless`]).
pub(crate) fn endless(arc: &Archive) -> bool {
    let Ok(f) = File::new(arc) else { return false };
    let root = |name: &str| arc.roots.iter().find(|r| r.0 == name).map(|r| r.1);
    // what else is wrong with them is another question
    let shine = |list: Option<u32>| drop(list.map(|l| lights(&f, l, &HashSet::new())));
    shine(root("map_plit"));
    let sets = root("quake_model_set").and_then(|at| Some((at, Model::sets(&f, at, 0).ok()?)));
    let quake = sets.map(|(at, sets)| (f.ptr(at).ok().flatten(), vec![0; sets.len()], sets));
    for (root, loops, sets) in quake.into_iter().chain(root(STAR).map(|at| (Some(at), Vec::new(), Vec::new()))) {
        let _ = Model::new(&f, root, sets, loops);
    }
    for item in (0..).map_while(|i| f.ptr(root("itemdata")? + 4 * i).ok()?) {
        if let Some((article, states)) = f.ptr(item + 4).ok().flatten().and_then(|a| Some((a, f.ptr(a + 0xC).ok()??))) {
            let _ = Model::item(&f, article, f.len(states, false) / 0x10);
        }
    }
    if let Some((at, n)) = root("map_head").and_then(|h| Some((arc.ptr(h + 8).ok()??, arc.word(h + 0xC).ok()?))) {
        for at in (0..n).map(|k| at + 0x34 * k).take_while(|_| !f.endless.get()) {
            let _ = Model::entry(&f, at, 0);
            shine(arc.ptr(at + 0x18).ok().flatten());
        }
    }
    f.endless.get()
}

/// What tells the stages apart (`map_head`): how many points, models, splines, lights and shadows, and which models have
/// a joint. Then how many shadow materials, which a look can leave out. None: the game cannot load the file as a stage.
pub(crate) fn outline(file: &[u8]) -> Option<(Vec<u32>, u32)> {
    let arc = parse(file)?;
    let root = |name: &str| arc.roots.iter().find(|r| r.0 == name).map(|r| r.1);
    let head = root("coll_data").and(root("grGroundParam")).and(root("yakumono_param")).and(root("map_head"))?;
    let mut seen = (0..5).map(|k| arc.word(head + 8 * k + 4).ok()).collect::<Option<Vec<_>>>()?;
    let models = arc.ptr(head + 8).ok()??;
    for k in 0..seen[1] {
        seen.push(arc.ptr(models + 0x34 * k).ok()?.is_some() as u32);
    }
    let materials = arc.word(head + 0x2C).ok()?;
    (!endless(&arc)).then_some((seen, materials))
}

/// The same bytes, and every pointer leads to a block that is the same, wherever the blocks sit in their files.
pub(crate) fn same_graph(a: &Archive, at_a: u32, b: &Archive, at_b: u32) -> bool {
    let (Ok(a), Ok(b)) = (File::new(a), File::new(b)) else { return false };
    let n = a.len(at_a, false);
    Pair { a: &a, b: &b, row: None, seen: HashSet::new() }.equal(at_a, at_b, n, &[])
}

/// Everything the match reads from a stage file is the same in both. `name`: the disc's ("GrPs.usd"). Err: what the
/// player is told.
pub fn looks_only(name: &str, disc: &[u8], file: &[u8]) -> Check {
    let stem = name.split('.').next().unwrap_or(name);
    // Stadium's other shapes: nobody has played a changed one against the disc's yet
    if stem.len() == 5 && stem.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("GrPs")) && disc != file {
        return Err(UNKNOWN);
    }
    compare(ROWS.iter().find(|row| stem.eq_ignore_ascii_case(row.stage)), disc, file)
}

fn compare(row: Option<&Row>, disc: &[u8], file: &[u8]) -> Check {
    let parse = |dat| Archive::parse(dat).map(|arc| Archive { lax: true, ..arc }).map_err(|_| UNKNOWN);
    let (a, b) = (parse(disc)?, parse(file)?);
    let (a, b) = (File::new(&a)?, File::new(&b)?);
    let find = |f: &File, name: &str| f.arc.roots.iter().find(|r| r.0 == name).map(|r| r.1);
    let mut names = HashSet::new();
    need(b.arc.roots.iter().all(|r| find(&a, &r.0).is_some() && names.insert(&r.0)), UNKNOWN)?;
    let mut both = Pair { a: &a, b: &b, row, seen: HashSet::new() };
    for (name, x) in &a.arc.roots {
        let (name, x) = (name.as_str(), *x);
        let star = name == STAR && row.is_some();
        let free = star || ["_image", "_image_desc", "_tlut", "_tlut_desc"].iter().any(|end| name.ends_with(end));
        let y = match find(&b, name) {
            Some(y) => y,
            None if free && !ASKED.contains(&name) => continue,
            None => return Err(UNKNOWN),
        };
        let n = a.len(x, false);
        match name {
            "map_head" => both.head(x, y),
            "itemdata" => both.items(x, y),
            "map_texg" => both.particle_pictures(x, y),
            "map_ptcl" => need(both.equal(x, y, n, &[]), PARTICLES),
            // these two are read by their size, and other blocks can follow without a start of their own
            "coll_data" => need(both.equal(x, y, 0x2C, &[]), GROUND),
            "quake_model_set" => need(both.equal(x, y, 0x10, &[]), DATA),
            "grGroundParam" => need(both.equal(x, y, n, &DRAWN_PARAMS), DATA),
            // a table of scripts
            "ALDYakuAll" => need(b.len(y, false) >= n && both.follow(x, y, n, &[], true), DATA),
            "map_plit" => lights(&b, y, &HashSet::new()),
            STAR if star => Model::new(&b, Some(y), Vec::new(), Vec::new()).and_then(|m| need(m.emitters()?.is_empty(), PARTICLES)),
            _ => need(free || both.equal(x, y, n, &[]), DATA),
        }?;
    }
    need(melee_engine::archive::check_loadable(file, &[]).is_ok(), UNKNOWN)
}

#[derive(Clone)]
pub struct Verdict {
    pub sha256: [u8; 32],
    /// None: it changes only the look.
    pub why: Option<&'static str>,
}

/// The answer for one file, by its disc name ("GrPs1.usd"). It is remembered in `<mods>/.looks/stage-checks.json`. Reads
/// and hashes the file: never on the game thread.
pub fn verdict(mods: &Path, name: &str, file: &Path, disc: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Verdict {
    let Ok(data) = melee_core::inlimits::read_capped(file, MAX_FILE) else { return Verdict { sha256: [0; 32], why: Some(UNKNOWN) } };
    let sha256 = melee_data::sysfiles::sha256(&data);
    let (path, key) = (mods.join(".looks").join("stage-checks.json"), melee_engine::skins_host::hex32(&sha256));
    let stem = name.split('.').next().unwrap_or(name);
    // the two languages differ only in their text, and the installer copies a .dat over the .usd: either will do
    let discs: Vec<_> = ["usd", "dat"].iter().filter_map(|end| disc(&format!("{stem}.{end}"))).collect();
    // the answer is for these files: a disc image can be changed
    let partner = melee_engine::skins_host::hex32(&melee_data::sysfiles::sha256(&discs.concat()));
    let mut cache = Cache::load(&path, STAGE_RULE);
    if let Some(e) = cache.entries.get(&key).filter(|e| e.slot == stem && e.partner == partner) {
        let why = [GROUND, POINTS, DATA, PARTS, LENGTH, PARTICLES].into_iter().find(|why| *why == e.note);
        return Verdict { sha256, why: (!e.ok).then(|| why.unwrap_or(UNKNOWN)) };
    }
    let answer = discs.iter().map(|disc| looks_only(name, disc, &data)).reduce(|one, two| two.or(one));
    // no disc file to compare with is no answer, so it is not remembered
    if let Some(answer) = answer {
        let note = answer.err().unwrap_or_default().into();
        cache.entries.insert(key, Entry { ok: answer.is_ok(), note, slot: stem.into(), partner });
        cache.save(&path, STAGE_RULE);
    }
    Verdict { sha256, why: answer.unwrap_or(Err(UNKNOWN)).err() }
}

/// Every file of the mod is a stage file that changes only the look, and its mod.json brings nothing more.
pub fn mod_is_looks_only(mods: &Path, id: &str, disc: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> bool {
    let (dir, mut files) = (mods.join(id), Vec::new());
    let (mut set, mut m) = (modreg::ModSet::default(), modreg::Mod { id: id.into(), ..Default::default() });
    set.load_meta(&mut m, &dir);
    // a mod.json can bring clips and scripts, costumes (kind "skin") and a scene to start, which this game does not read yet.
    // A mod it requires is mounted before it: that can change the order of the others, and the players' identities hold it
    let more = m.kind == b"skin" || !m.anim_overrides.is_empty() || !m.script_overrides.is_empty() || !m.autostart.is_empty() || !m.req.is_empty();
    // where the reader says that something is wrong with the file
    let wrong = !set.log.is_empty() || !m.anim_override_errors.is_empty() || !m.script_override_errors.is_empty() || !m.engine_miss.is_empty();
    if more || wrong {
        return false;
    }
    crate::nucleus::install::list_files(&dir, "", 0, &mut files);
    // the game does not mount names that start with a dot
    files.retain(|f| f != "mod.json" && !f.split('/').any(|name| name.starts_with('.')));
    let stage = |f: &str| f.strip_prefix("files/").filter(|n| modreg::skin_file_retail(n.as_bytes()) >= 0).map(str::to_string);
    let Some(names) = files.iter().map(|f| stage(f)).collect::<Option<Vec<_>>>() else { return false };
    !names.is_empty() && names.iter().all(|n| verdict(mods, n, &dir.join("files").join(n), disc).why.is_none())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::nucleus::installed::tests::Tmp;
    use melee_runtime::dat::DatBuilder;
    use std::collections::HashMap;

    /// A made-up stage: named blocks, the pointers between them and the public names.
    #[derive(Clone)]
    pub(crate) struct Stage {
        blocks: Vec<(&'static str, Vec<u8>)>,
        /// (block, place in it, block it leads to)
        ptrs: Vec<(&'static str, usize, &'static str)>,
        pub(crate) names: Vec<(&'static str, &'static str)>,
        /// A word of the picture leads into this block. For the engine a table ends there.
        inner: Option<(&'static str, u32)>,
    }

    impl Stage {
        pub(crate) fn new() -> Stage {
            let blocks = [
                // the ground: {vertices, how many}
                ("coll", 0x2C), ("vertices", 0x10), ("params", 0xDC), ("yakumono", 8),
                // one item with one state
                ("items", 8), ("item", 8), ("article", 0x18), ("states", 0x10), ("item model", 0x10), ("item joint", 0x40),
                ("script", 8), ("script end", 8), ("scripts", 12),
                ("head", 0x30), ("points", 0xC), ("ids", 8), ("models", 0x68), ("splines", 4), ("spline", 0x18), ("spline points", 0x18),
                // model 0: the points
                ("p0", 0x40), ("p1", 0x40),
                // model 1: a root, below it the platform and a joint of the background. One set moves the platform and
                // animates the picture on the root
                ("m0", 0x40), ("m1", 0x40), ("m2", 0x40), ("links", 8), ("loops", 4), ("camera", 0x38), ("fog", 0x14),
                ("anims", 8), ("records", 0x14), ("record 1", 0x14), ("record 2", 0x14), ("move", 0x10), ("track", 0x14), ("keys", 4),
                ("mesh anims", 8), ("mesh records", 0xC), ("mesh record 1", 0xC), ("mesh record 2", 0xC), ("material anim", 0x10), ("picture anim", 0x18), ("lasts", 0x10), ("glow", 0x14), ("glow keys", 4),
                ("mesh", 0x10), ("material", 0x18), ("picture", 0x5C), ("polygons", 0x18), ("image", 0x18), ("pixels", 0x20),
                // its light, animated, and the stage's table of such animations
                ("lights", 8), ("light", 8), ("lamp", 0x1C), ("lamp place", 0x14), ("lamp data", 0xC), ("lamp anims", 4), ("lamp anim", 0x10), ("listed", 8),
                // not in use
                ("mesh 2", 0x10), ("material anim 2", 0x10), ("lasts 2", 0x10), ("start", 0x10), ("start track", 0x14), ("class", 12),
                ("particles", 0x20), ("particle pictures", 0x40),
            ];
            let mut s = Stage {
                blocks: blocks.map(|(name, n)| (name, vec![0; n])).to_vec(),
                ptrs: vec![
                    ("coll", 0, "vertices"),
                    ("items", 0, "item"), ("item", 4, "article"), ("article", 0xC, "states"), ("article", 0x10, "item model"),
                    ("item model", 0, "item joint"), ("states", 0xC, "script"), ("scripts", 4, "script"),
                    ("head", 0, "points"), ("head", 8, "models"), ("head", 0x10, "splines"), ("splines", 0, "spline"), ("spline", 8, "spline points"),
                    ("points", 0, "p0"), ("points", 4, "ids"), ("p0", 8, "p1"),
                    ("models", 0, "p0"), ("models", 0x34, "m0"), ("m0", 8, "m1"), ("m1", 0xC, "m2"), ("m0", 0x10, "mesh"),
                    ("models", 0x38, "anims"), ("models", 0x3C, "mesh anims"), ("models", 0x54, "links"), ("models", 0x5C, "loops"),
                    ("models", 0x44, "camera"), ("models", 0x50, "fog"),
                    ("anims", 0, "records"), ("records", 0, "record 1"), ("record 1", 4, "record 2"), ("record 1", 8, "move"), ("move", 8, "track"), ("track", 0x10, "keys"),
                    ("mesh anims", 0, "mesh records"), ("mesh records", 0, "mesh record 1"), ("mesh record 1", 4, "mesh record 2"), ("mesh records", 8, "material anim"), ("material anim", 8, "picture anim"),
                    ("picture anim", 8, "lasts"), ("lasts", 8, "glow"), ("glow", 0x10, "glow keys"),
                    ("mesh", 8, "material"), ("mesh", 0xC, "polygons"), ("material", 8, "picture"), ("picture", 0x4C, "image"), ("image", 0, "pixels"),
                    ("models", 0x4C, "lights"), ("lights", 0, "light"), ("light", 0, "lamp"), ("lamp", 0x10, "lamp place"), ("lamp", 0x18, "lamp data"),
                    ("light", 4, "lamp anims"), ("lamp anims", 0, "lamp anim"), ("lamp anim", 4, "lasts 2"), ("head", 0x20, "listed"), ("listed", 0, "lamp anim"),
                    ("material anim 2", 4, "lasts 2"), ("start", 8, "start track"),
                ],
                names: vec![
                    ("map_head", "head"), ("coll_data", "coll"), ("grGroundParam", "params"), ("itemdata", "items"), ("ALDYakuAll", "scripts"),
                    ("yakumono_param", "yakumono"), ("map_ptcl", "particles"), ("map_texg", "particle pictures"), ("Wall_image_desc", "image"),
                ],
                inner: None,
            };
            for (block, at, v) in [
                ("coll", 4, 2), ("script", 0, 0x1000_0001), ("script", 4, 0x2000_0002), ("script end", 0, 0x3000_0003),
                // two points, 1 on joint 1 and 2 on joint 0
                ("head", 4, 1), ("head", 0xC, 2), ("head", 0x14, 1), ("points", 8, 2), ("ids", 0, 0x0001_0001), ("ids", 4, 0x0000_0002),
                ("models", 0x58, 1), ("links", 4, 0x0001_0000),
                // key data of one byte, for the height; the picture's animation is found by its id
                ("track", 4, 1), ("track", 0xC, 6 << 24), ("picture", 8, 1), ("picture anim", 4, 1), ("camera", 4, 1),
                // a light with a place, and how many are in the table
                ("lamp", 8, 2 << 16), ("head", 0x24, 1),
                // a track that starts a particle generator, and a class name: "hsd_jobj"
                ("start track", 0xC, 40 << 24), ("class", 0, 0x6873_645F), ("class", 4, 0x6A6F_626A),
                // one group with one picture
                ("particles", 0, 0x40 << 16), ("particle pictures", 0, 1), ("particle pictures", 4, 0x10), ("particle pictures", 0x10, 1),
                ("particle pictures", 0x28, 0x30),
            ] {
                s.put(block, at, v);
            }
            for (block, at, v) in [("vertices", 8, 10.0), ("p1", 0x30, 5.0), ("m1", 0x30, 20.0), ("move", 4, 100.0), ("lasts", 4, 60.0), ("lasts 2", 4, 7.0)] {
                s.put(block, at, f32::to_bits(v));
            }
            s
        }
        pub(crate) fn put(&mut self, block: &str, at: usize, v: u32) {
            let b = &mut self.blocks.iter_mut().find(|b| b.0 == block).unwrap().1;
            b[at..at + 4].copy_from_slice(&v.to_be_bytes());
        }
        /// The place leads to another block now, or nowhere.
        pub(crate) fn lead(&mut self, block: &'static str, at: usize, to: &'static str) {
            self.cut(block, at);
            self.ptrs.push((block, at, to));
        }
        pub(crate) fn cut(&mut self, block: &str, at: usize) {
            self.ptrs.retain(|p| (p.0, p.1) != (block, at));
        }
        fn add(&mut self, block: &'static str, n: usize) {
            self.blocks.push((block, vec![0; n]));
        }
        fn resize(&mut self, block: &str, n: usize) {
            self.blocks.iter_mut().find(|b| b.0 == block).unwrap().1.resize(n, 0);
        }
        pub(crate) fn dat(&self) -> Vec<u8> {
            let mut d = DatBuilder::new();
            let mut at = HashMap::new();
            for (name, b) in &self.blocks {
                let to = d.alloc(b.len(), 4);
                d.data[to as usize..].copy_from_slice(b);
                at.insert(*name, to);
            }
            for (block, k, to) in &self.ptrs {
                d.put_ptr(at[block] + *k as u32, at[to]);
            }
            if let Some((block, k)) = self.inner {
                d.put_ptr(at["pixels"], at[block] + k);
            }
            for (name, block) in &self.names {
                d.public(name, at[block]);
            }
            d.finish()
        }
    }

    /// The answer for a stage after `edit`.
    fn answer(row: Option<&Row>, disc: &Stage, edit: impl Fn(&mut Stage)) -> Check {
        let mut s = disc.clone();
        edit(&mut s);
        compare(row, &disc.dat(), &s.dat())
    }

    /// The same for the made-up stage without a row.
    fn after(edit: impl Fn(&mut Stage)) -> Check {
        answer(None, &Stage::new(), edit)
    }

    #[test]
    fn a_texture_change_is_a_look() {
        assert_eq!(after(|_| ()), Ok(()));
        assert_eq!(after(|s| s.put("pixels", 0, 0xF00D)), Ok(()));
        assert_eq!(after(|s| s.put("glow keys", 0, 0xF00D)), Ok(()), "other keys");
        assert_eq!(after(|s| s.lead("mesh", 4, "mesh 2")), Ok(()), "one more mesh");
        assert_eq!(after(|s| s.blocks.rotate_left(20)), Ok(()), "the blocks in another order");
        assert_eq!(after(|s| s.put("params", 0xB8, 0xF00D)), Ok(()), "the magnifier's colour");
        assert_eq!(after(|s| s.put("fog", 0xC, 0xF00D)), Ok(()), "the fog's values");
        assert_eq!(after(|s| s.names.retain(|n| n.0 != "Wall_image_desc")), Ok(()), "the name of a picture nobody asks for");
    }

    #[test]
    fn a_moved_collision_vertex_fails() {
        assert_eq!(after(|s| s.put("vertices", 8, 0)), Err(GROUND));
        assert_eq!(after(|s| s.put("links", 4, 0)), Err(GROUND), "the ground on another joint");
    }

    #[test]
    fn stadiums_other_shapes_are_the_discs() {
        let (disc, mut look) = (Stage::new().dat(), Stage::new());
        look.put("pixels", 0, 0xF00D);
        assert_eq!([("GrPs1.dat", &disc), ("GrPs4.dat", &look.dat()), ("GrXx.dat", &look.dat())].map(|(n, f)| looks_only(n, &disc, f)), [Ok(()), Err(UNKNOWN), Ok(())]);
    }

    #[test]
    fn a_changed_spawn_point_fails() {
        assert_eq!(after(|s| s.put("ids", 0, 0x0001_0003)), Err(POINTS), "another id");
        assert_eq!(after(|s| s.put("ids", 4, 0x0001_0002)), Err(POINTS), "another joint");
        assert_eq!(after(|s| s.put("p1", 0x30, 0)), Err(POINTS), "the joint is elsewhere");
        assert_eq!(after(|s| s.lead("points", 0, "p1")), Err(POINTS), "a joint that is no model's first");
        assert_eq!(after(|s| s.lead("models", 0x34, "p0")), Err(POINTS), "a joint that is two models' first");
        assert_eq!(after(|s| s.put("camera", 0x10, 5)), Err(POINTS));
    }

    #[test]
    fn a_changed_platform_animation_fails() {
        for (block, at) in [("keys", 0), ("move", 4), ("loops", 0), ("m1", 0x30), ("m1", 4), ("spline points", 0), ("record 1", 0x10)] {
            assert_eq!(after(|s| s.put(block, at, 0x0100_0010)), Err(PARTS), "{block}");
        }
        assert_eq!(after(|s| s.lead("m2", 0xC, "p1")), Err(PARTS), "one more joint");
        assert_eq!(after(|s| s.lead("record 1", 8, "lasts")), Err(PARTS), "another animation");
    }

    #[test]
    fn in_a_row_only_the_joints_the_match_reads_count() {
        let mut disc = Stage::new();
        disc.names.push((STAR, "p1"));
        for (block, at, want) in [
            ("m2", 0x30, Ok(())), ("lasts", 4, Ok(())), ("camera", 0x10, Ok(())),
            // the platform, the joint above it, how it moves. A joint with a point on it
            ("m1", 0x30, Err(PARTS)), ("m0", 0x30, Err(PARTS)), ("keys", 0, Err(PARTS)), ("loops", 0, Err(PARTS)), ("p1", 0x30, Err(POINTS)),
        ] {
            assert_eq!(answer(Some(&FREE), &disc, |s| s.put(block, at, 0x0100_0010)), want, "{block}");
        }
        let (no_joint, no_fog) = (|s: &mut Stage| s.cut("m1", 0xC), |s: &mut Stage| s.cut("models", 0x50));
        assert_eq!(answer(Some(&FREE), &disc, no_joint), Ok(()));
        assert_eq!(answer(Some(&FREE), &disc, no_fog), Ok(()));
        let no_lights = |s: &mut Stage| s.cut("models", 0x4C);
        assert_eq!(answer(Some(&FREE), &disc, no_lights), Ok(()));
        assert_eq!(answer(Some(&FREE), &disc, |s| s.names.retain(|n| n.0 != STAR)), Ok(()));
        assert_eq!(answer(None, &disc, |s| s.names.retain(|n| n.0 != STAR)), Err(UNKNOWN));
        // the code names them
        let named = Row { place: &[(1, 2)], fog: Some(1), lights: 1, ..FREE };
        assert_eq!(answer(Some(&named), &disc, no_joint), Err(PARTS));
        assert_eq!(answer(Some(&named), &disc, no_fog), Err(DATA));
        assert_eq!(answer(Some(&named), &disc, no_lights), Err(UNKNOWN));
        assert_eq!(answer(Some(&named), &disc, |s| s.put("m2", 0x30, 5)), Err(PARTS));
    }

    #[test]
    fn what_exporters_change_moves_no_ground() {
        let row = Row { place: &[(1, 2)], ..FREE };
        let mut disc = Stage::new();
        for k in [0x20, 0x24, 0x28] {
            disc.put("m0", k, f32::to_bits(1.0));
        }
        // only the joint that has no animation has ground
        disc.put("models", 0x58, 0);
        let turned = |disc: &Stage, joint, by: f32| answer(Some(&row), disc, |s| s.put(joint, 0x14, by.to_bits()));
        assert_eq!(turned(&disc, "m0", 1e-8), Ok(()), "x and y stay the same to the last bit");
        assert_eq!(turned(&disc, "m0", 0.1), Err(PARTS));
        assert_eq!(turned(&disc, "m2", -0.0), Ok(()));
        assert_eq!(turned(&disc, "m2", 1e-8), Ok(()));
        let mut askew = disc.clone();
        askew.put("m0", 0x18, f32::to_bits(0.5));
        assert_eq!(turned(&askew, "m2", 1e-8), Err(PARTS), "the joint above it turns z into x");
        assert_eq!(turned(&disc, "p0", 1e-8), Err(POINTS), "a point has a z too");
        let classical = |s: &mut Stage| s.put("m0", 4, JOBJ_CLASSICAL_SCALE);
        assert_eq!(answer(Some(&row), &disc, classical), Ok(()));
        assert_eq!(answer(None, &disc, classical), Err(PARTS));
        disc.put("m0", 0x20, f32::to_bits(2.0));
        assert_eq!(answer(Some(&row), &disc, classical), Err(PARTS), "it matters for a scale");
        disc.put("m2", 0x34, f32::to_bits(1000.0));
        for joint in ["m0", "m2"] {
            assert_eq!(turned(&disc, joint, 1e-8), Err(PARTS), "{joint}: it is not at z = 0");
        }
    }

    #[test]
    fn joints_that_start_particles_stay() {
        let mut disc = Stage::new();
        assert_eq!(answer(Some(&FREE), &disc, |s| s.lead("record 2", 8, "start")), Err(PARTICLES), "one more");
        disc.lead("record 2", 8, "start");
        assert_eq!(answer(Some(&FREE), &disc, |_| ()), Ok(()));
        for (block, at) in [("m2", 0x30), ("start track", 0xC), ("start", 4)] {
            assert_eq!(answer(Some(&FREE), &disc, |s| s.put(block, at, 5)), Err(PARTICLES), "{block}");
        }
    }

    #[test]
    fn what_the_code_takes_by_number_is_there() {
        let mut disc = Stage::new();
        let (needs, started) = (Row { needs: &[(1, 2)], ..FREE }, Row { started: &[(1, 2)], ..FREE });
        assert_eq!(answer(Some(&needs), &disc, |s| s.cut("m1", 0xC)), Err(PARTS));
        // the record is elsewhere in memory
        let apart = |s: &mut Stage| {
            let i = s.blocks.iter().position(|b| b.0 == "record 2").unwrap();
            s.blocks[i..].rotate_left(1);
        };
        assert_eq!(answer(Some(&needs), &disc, apart), Ok(()));
        assert_eq!([answer(Some(&started), &disc, |_| ()), answer(Some(&started), &disc, apart)], [Ok(()), Err(PARTS)]);
        // two sets on the disc, a table for one in the file
        disc.lead("anims", 4, "records");
        let short = |s: &mut Stage| {
            s.cut("anims", 4);
            s.resize("anims", 4);
        };
        assert_eq!(answer(Some(&FREE), &disc, short), Err(PARTS));
    }

    #[test]
    fn an_animation_the_disc_does_not_have_counts() {
        assert_eq!(answer(Some(&FREE), &Stage::new(), |s| s.lead("anims", 4, "records")), Err(PARTS), "one more set");
        // the disc's model has no animation at all. The game starts the first set of every model, if there is one
        let mut disc = Stage::new();
        disc.cut("models", 0x38);
        disc.cut("models", 0x3C);
        let moves = |s: &mut Stage| s.lead("models", 0x38, "anims");
        let glows = |s: &mut Stage| {
            s.lead("models", 0x3C, "mesh anims");
            s.put("loops", 0, 0x0100_0000);
        };
        assert_eq!(answer(Some(&FREE), &disc, moves), Err(PARTS));
        assert_eq!(answer(Some(&FREE), &disc, glows), Ok(()));
        assert_eq!((answer(None, &disc, moves), answer(None, &disc, glows)), (Err(PARTS), Err(PARTS)));
        // now without ground on it
        disc.put("models", 0x58, 0);
        let waits = Row { wait: &[(1, 0)], ..FREE };
        assert_eq!(answer(Some(&FREE), &disc, moves), Ok(()));
        assert_eq!(answer(Some(&waits), &disc, moves), Err(LENGTH));
        assert_eq!(answer(Some(&waits), &disc, glows), Err(LENGTH));
        disc.lead("record 2", 8, "start");
        assert_eq!(answer(Some(&FREE), &disc, moves), Err(PARTICLES));
    }

    #[test]
    fn a_longer_background_animation_fails() {
        assert_eq!(after(|s| s.put("lasts", 4, 0)), Err(LENGTH));
        assert_eq!(after(|s| s.put("picture anim", 4, 9)), Err(LENGTH), "the picture has another id: no animation");
        let in_front = |s: &mut Stage| {
            s.lead("m0", 0x10, "mesh 2");
            s.lead("mesh 2", 4, "mesh");
            s.lead("mesh 2", 8, "material");
            s.lead("mesh records", 8, "material anim 2");
            s.lead("material anim 2", 0, "material anim");
        };
        assert_eq!(after(in_front), Err(LENGTH), "one more animated mesh in front");
        let waits = Row { wait: &[(1, 0)], ..FREE };
        assert_eq!(answer(Some(&waits), &Stage::new(), |s| s.put("lasts", 4, 0)), Err(LENGTH));
        assert_eq!(answer(Some(&waits), &Stage::new(), in_front), Err(LENGTH));
        assert_eq!(answer(Some(&waits), &Stage::new(), |s| s.put("m2", 0x30, 5)), Ok(()));
    }

    /// What no exporter writes: files that would pass and still change the match, or that the game cannot get through.
    #[test]
    fn made_up_files_fail() {
        type Edit = fn(&mut Stage);
        // the first joint has two animated meshes and a second set, which shows the first mesh's animation again
        fn two_sets(s: &mut Stage) {
            s.lead("mesh", 4, "mesh 2");
            s.lead("mesh 2", 8, "material");
            s.cut("material anim", 8);
            s.lead("material anim", 4, "lasts");
            s.add("mesh records 2", 0xC);
            s.lead("mesh anims", 4, "mesh records 2");
            s.lead("mesh records 2", 8, "material anim 2");
        }
        let on_the_other_mesh: Edit = |s| {
            s.add("nothing", 0x10);
            s.lead("mesh records 2", 8, "nothing");
            s.lead("nothing", 0, "material anim 2");
        };
        let alone = Row { wait: &[(1, 1)], started: &[(1, 1)], ..FREE };
        let by_number = Row { started: &[(1, 2)], ..FREE };
        let star: Edit = |s| s.names.push((STAR, "p1"));
        let same: Edit = |_| ();
        let cases: Vec<(&str, Option<&Row>, Edit, Edit, Why)> = vec![
            ("the particles' joint has another number", Some(&FREE), |s| s.lead("record 2", 8, "start"), |s| {
                s.add("extra", 0x40);
                s.lead("m1", 0xC, "extra");
                s.lead("extra", 0xC, "m2");
                s.add("extra record", 0x14);
                s.lead("record 1", 4, "extra record");
                s.lead("extra record", 4, "record 2");
            }, PARTICLES),
            ("an empty record leaves the older animation on", None, two_sets, on_the_other_mesh, LENGTH),
            ("the older one lasts as long, but loops", None, |s| {
                two_sets(s);
                s.put("lasts 2", 4, f32::to_bits(60.0));
                s.put("loops", 0, 0x0100_0000);
            }, on_the_other_mesh, LENGTH),
            ("the second set no longer starts the older one again", None, |s| {
                two_sets(s);
                s.cut("mesh records 2", 8);
            }, |s| s.cut("mesh anims", 4), PARTS),
            ("a joint started alone has its child's animation", Some(&alone), |s| {
                s.put("models", 0x58, 0);
                s.add("child", 0x40);
                s.lead("m1", 8, "child");
                s.add("set 2", 0x14);
                s.add("set 2, joint 1", 0x14);
                s.lead("anims", 4, "set 2");
                s.lead("set 2", 0, "set 2, joint 1");
                s.lead("set 2, joint 1", 8, "lasts 2");
            }, |s| {
                s.add("the child's", 0x14);
                s.cut("set 2, joint 1", 8);
                s.lead("set 2, joint 1", 0, "the child's");
                s.lead("the child's", 8, "lasts 2");
            }, LENGTH),
            ("a model that another file of the stage has", Some(&FREE), |s| {
                s.cut("models", 0x34);
                s.put("models", 0x58, 0);
            }, |s| s.lead("models", 0x34, "m0"), PARTS),
            ("a name that is there twice", None, same, |s| s.names.push(("coll_data", "coll")), UNKNOWN),
            ("an empty place inside a table of sets", Some(&FREE), |s| {
                s.cut("models", 0x38);
                s.resize("mesh anims", 12);
                s.lead("mesh anims", 4, "mesh records");
                s.lead("mesh anims", 8, "mesh records");
            }, |s| s.cut("mesh anims", 4), PARTS),
            ("a table of sets that looks empty", Some(&FREE), |s| {
                s.cut("models", 0x38);
                s.cut("models", 0x3C);
            }, |s| {
                s.lead("models", 0x38, "anims");
                s.inner = Some(("anims", 2));
            }, PARTS),
            ("a picture's name among the records of a set", Some(&by_number), same, |s| s.names.last_mut().unwrap().1 = "record 1", PARTS),
            ("a picture's name inside one of them", Some(&by_number), same, |s| {
                s.resize("record 2", 8);
                s.names.last_mut().unwrap().1 = "move";
            }, PARTS),
            ("a record that the end of the file cuts", Some(&by_number), same, |s| {
                let i = s.blocks.iter().position(|b| b.0 == "records").unwrap();
                s.blocks[i..].rotate_left(3);
                s.resize("record 2", 0xC);
            }, PARTS),
            ("shorter particle commands", None, same, |s| s.inner = Some(("particles", 0x10)), PARTICLES),
            ("a shorter list of items", None, same, |s| s.inner = Some(("items", 4)), DATA),
            ("an item with fewer states", None, |s| s.resize("states", 0x20), |s| s.inner = Some(("states", 0x10)), DATA),
            ("a shorter list of scripts", None, same, |s| s.inner = Some(("scripts", 8)), DATA),
            ("fewer ground vertices", None, same, |s| s.inner = Some(("vertices", 8)), GROUND),
            ("a star that starts particles", Some(&FREE), star, |s| {
                s.add("extra", 0x40);
                s.put("extra", 4, JOBJ_PTCL);
                s.names.last_mut().unwrap().1 = "extra";
            }, PARTICLES),
            ("keys in a circle", Some(&FREE), same, |s| s.lead("glow", 0, "glow"), UNKNOWN),
            ("picture animations in a circle", Some(&FREE), same, |s| s.lead("picture anim", 0, "picture anim"), UNKNOWN),
            ("an instance", Some(&FREE), same, |s| {
                s.put("m2", 4, JOBJ_INSTANCE);
                s.lead("m2", 8, "m1");
            }, UNKNOWN),
            ("shadows on less than no joint", Some(&FREE), same, |s| s.put("models", 0x64, u32::MAX), UNKNOWN),
            ("a light that leads back to itself", None, same, |s| s.lead("lamp", 4, "lamp"), UNKNOWN),
            ("a light with a class", None, same, |s| s.lead("lamp", 0, "class"), UNKNOWN),
            ("a light without its distances", None, same, |s| s.cut("lamp", 0x18), UNKNOWN),
            ("a light that is not there", None, same, |s| s.cut("light", 0), UNKNOWN),
            ("a light's place with constraints", None, same, |s| s.lead("lamp place", 0x10, "keys"), UNKNOWN),
            ("a light's keys in a circle", None, same, |s| {
                s.lead("lasts 2", 8, "start track");
                s.lead("start track", 0, "start track");
            }, UNKNOWN),
            ("a light's animation that is not in the table", None, same, |s| s.cut("listed", 0), UNKNOWN),
            ("a table that is not there", None, same, |s| s.cut("head", 0x20), UNKNOWN),
            ("a light without an animation after one that has it", None, same, |s| {
                s.resize("lights", 12);
                s.add("light 2", 8);
                s.lead("lights", 4, "light 2");
                s.lead("light 2", 0, "lamp");
            }, UNKNOWN),
            ("an empty list of lights", None, same, |s| s.cut("lights", 0), UNKNOWN),
            ("a list of lights without its end", None, same, |s| s.resize("lights", 4), UNKNOWN),
            ("the fighters' lights lead elsewhere", None, |s| s.names.push(("map_plit", "lights")), |s| s.names.last_mut().unwrap().1 = "items", UNKNOWN),
            ("more materials than the engine can hold", Some(&FREE), same, |s| {
                s.put("head", 0x2C, i32::MAX as u32);
                s.lead("head", 0x28, "image");
            }, UNKNOWN),
        ];
        let wrong: Vec<_> = cases
            .into_iter()
            .filter_map(|(what, row, disc, edit, why)| {
                let mut s = Stage::new();
                disc(&mut s);
                assert_eq!(answer(row, &s, |_| ()), Ok(()), "{what}: the disc's own");
                let got = answer(row, &s, edit);
                (got != Err(why)).then(|| format!("{what}: {got:?}, not {why}"))
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The game stops at the list's first empty place. The engine reads all of it, also numbers that lead anywhere.
    #[test]
    fn an_item_behind_the_end_of_the_list_crashes_nothing() {
        let behind = |s: &mut Stage| {
            s.resize("items", 12);
            for (block, n) in [("item 2", 8), ("article 2", 0x18), ("hurt bones", 8), ("dynamics", 0x10)] {
                s.add(block, n);
            }
            for (block, at, to) in [("items", 8, "item 2"), ("item 2", 4, "article 2"), ("article 2", 8, "hurt bones"), ("article 2", 0x14, "dynamics")] {
                s.lead(block, at, to);
            }
            for (block, at) in [("hurt bones", 0), ("dynamics", 8)] {
                s.put(block, at, 2);
                s.put(block, at + 4, 0x7000_0000);
            }
        };
        assert_eq!(after(behind), Ok(()));
    }

    #[test]
    fn changed_particle_commands_fail() {
        assert_eq!(after(|s| s.put("particles", 0x10, 1)), Err(PARTICLES));
    }

    #[test]
    fn particle_pictures_keep_their_groups() {
        // no group, none at its place, two pictures, another format, a palette flag, no picture, no palette
        let mut disc = Stage::new();
        disc.put("particle pictures", 0x14, 9);
        disc.put("particle pictures", 0x2C, 0x38);
        for (at, v) in [(0, 0), (4, 0), (0x10, 2), (0x14, 8), (0x24, 0x100), (0x28, 0), (0x2C, 0)] {
            assert_eq!(answer(None, &disc, |s| s.put("particle pictures", at, v)), Err(PARTICLES), "{at:#x}");
        }
        assert_eq!(after(|s| s.put("particle pictures", 0x38, 0xF00D)), Ok(()), "a picture");
        let more = |s: &mut Stage| {
            s.put("particle pictures", 0, 2);
            s.put("particle pictures", 8, 0x10);
        };
        assert_eq!(after(more), Ok(()), "one more group");
        let cut = |s: &mut Stage| {
            more(s);
            s.put("particle pictures", 8, 0x28);
        };
        assert_eq!(after(cut), Err(UNKNOWN), "one with more pictures than the file");
    }

    #[test]
    fn changed_stage_data_fails() {
        for (block, at) in [("params", 8), ("yakumono", 4), ("item", 0), ("article", 4), ("states", 8), ("item model", 4), ("item joint", 0x30)] {
            assert_eq!(after(|s| s.put(block, at, 5)), Err(DATA), "{block}");
        }
        assert_eq!(after(|s| s.cut("models", 0x50)), Err(DATA), "no fog");
    }

    #[test]
    fn a_change_behind_an_inner_pointer_fails() {
        // a free name leads into the script, so the block ends there. The game reads on
        let split = |s: &mut Stage| s.names.push(("Inner_image", "script end"));
        let (mut disc, mut file) = (Stage::new(), Stage::new());
        split(&mut disc);
        split(&mut file);
        assert_eq!(compare(None, &disc.dat(), &file.dat()), Ok(()));
        file.put("script end", 0, 0x3000_0004);
        assert_eq!(compare(None, &disc.dat(), &file.dat()), Err(DATA));
    }

    /// Offline and at an install only this is refused: lists that run in a circle, and more than the game could finish in
    /// time or on its stack.
    #[test]
    fn what_never_ends_is_refused_offline_too() {
        let runs_on = |change: &dyn Fn(&mut Stage)| {
            let mut s = Stage::new();
            change(&mut s);
            endless(&parse(&s.dat()).unwrap())
        };
        for (at, next) in [("mesh", 4), ("polygons", 4), ("picture", 4), ("glow", 0), ("m1", 0xC), ("lamp", 4)] {
            assert!(runs_on(&|s| s.lead(at, next, at)), "{at}");
        }
        assert!(!runs_on(&|_| ()) && !runs_on(&|s| s.lead("m2", 0, "class")));
        // `n` more behind the last one
        let chain = |s: &mut Stage, last: &'static str, size: usize, next: usize, n: usize| -> Vec<&'static str> {
            let names: Vec<&'static str> = (0..n).map(|i| &*Box::leak(format!("{last} {i}").into_boxed_str())).collect();
            for (i, name) in names.iter().enumerate() {
                s.add(name, size);
                s.ptrs.push((if i == 0 { last } else { names[i - 1] }, next, name));
            }
            names
        };
        // model 1 has three joints, and one mesh with a picture and polygons on the first
        for (last, size, next, most) in [("m2", 0x40, 0xC, MAX_JOINTS - 3), ("m2", 0x40, 8, MAX_DEPTH - 2), ("mesh", 0x10, 4, MAX_MADE as usize - 6), ("picture", 0x5C, 4, MAX_MADE as usize - 6)] {
            assert!(!runs_on(&|s| drop(chain(s, last, size, next, most))) && runs_on(&|s| drop(chain(s, last, size, next, most + 1))), "{last}");
            assert_eq!(answer(Some(&FREE), &Stage::new(), |s| drop(chain(s, last, size, next, most + 1))), Err(UNKNOWN), "{last}");
        }
        // a joint whose spline an animation follows, an item's joint, the earthquake's and a star
        for (own, at, name) in [("move", 0xC, ""), ("lasts", 0xC, ""), ("item model", 0, ""), ("shake", 0, "quake_model_set"), ("shake", 8, STAR)] {
            for circle in [false, true] {
                assert_eq!(runs_on(&|s| {
                    s.add("shake", 0x40);
                    s.add("own", 0x40);
                    s.lead(own, at, "own");
                    if !name.is_empty() {
                        s.names.push((name, "shake"));
                    }
                    if circle {
                        s.lead("own", 8, "own");
                    }
                }), circle, "{own} {name}");
            }
        }
        // a list that many joints name counts for each of them
        assert!(runs_on(&|s| {
            chain(s, "mesh", 0x10, 4, 400);
            chain(s, "m2", 0x40, 8, 10).into_iter().for_each(|joint| s.lead(joint, 0x10, "mesh"));
        }));
    }

    #[test]
    fn unknown_content_fails() {
        assert_eq!(after(|s| s.names.push(("extra", "script"))), Err(UNKNOWN));
        assert_eq!(after(|s| s.names.retain(|n| n.0 != "map_texg")), Err(UNKNOWN));
        for list in ["mesh", "polygons", "picture"] {
            assert_eq!(answer(Some(&FREE), &Stage::new(), |s| s.lead(list, 4, list)), Err(UNKNOWN), "{list} in a circle");
        }
        assert_eq!(after(|s| s.lead("m1", 0xC, "m1")), Err(UNKNOWN), "joints in a circle");
        for (at, to) in [(0x3C, "keys"), (0, "class")] {
            assert_eq!(answer(Some(&FREE), &Stage::new(), |s| s.lead("m2", at, to)), Err(UNKNOWN), "a joint with a {to}");
        }
        let (disc, whole) = (Stage::new().dat(), Stage::new().dat());
        for n in 0..whole.len() {
            assert_eq!(compare(None, &disc, &whole[..n]), Err(UNKNOWN), "cut off at {n:#x}");
        }
        // every pointer in turn leads outside the file, and to its last bytes, where only a picture could be
        let n = u32::from_be_bytes(whole[4..8].try_into().unwrap());
        let relocs = 0x20 + n as usize;
        for i in 0..Stage::new().ptrs.len() {
            let at = 0x20 + u32::from_be_bytes(whole[relocs + 4 * i..][..4].try_into().unwrap()) as usize;
            for to in [u32::MAX, n, n - 2] {
                let mut file = whole.clone();
                file[at..at + 4].copy_from_slice(&to.to_be_bytes());
                let answer = compare(None, &disc, &file);
                assert!(answer.is_err() || to == n - 2, "pointer {i} to {to:#x}");
            }
        }
    }

    #[test]
    fn the_verdict_is_remembered() {
        let mods = Tmp::new("stage-verdict");
        let (disc, file) = (Stage::new().dat(), mods.0.join("files.dat"));
        let kept = mods.0.join(".looks/stage-checks.json");
        let ask = |bytes: &[u8], disc: &[u8]| {
            std::fs::write(&file, bytes).unwrap();
            verdict(&mods.0, "GrXx.dat", &file, &mut |name| (name == "GrXx.dat").then(|| disc.to_vec())).why
        };
        let mut moved = Stage::new();
        moved.put("vertices", 8, 0);
        let moved = moved.dat();
        assert_eq!([ask(&disc, &disc), ask(&moved, &disc)], [None, Some(GROUND)]);
        // other notes in the cache show that it is asked
        let mut cache = Cache::load(&kept, STAGE_RULE);
        cache.entries.values_mut().for_each(|e| (e.ok, e.note) = (false, PARTS.into()));
        cache.save(&kept, STAGE_RULE);
        assert_eq!([ask(&disc, &disc), ask(&moved, &disc)], [Some(PARTS); 2]);
        assert_eq!([ask(&disc, &moved), ask(&moved, &moved)], [Some(GROUND), None], "another disc");
        cache.save(&kept, STAGE_RULE + 1);
        assert_eq!(ask(&disc, &disc), None, "another rule");
        // no disc: no answer, and none to remember
        std::fs::remove_file(&kept).unwrap();
        assert_eq!(verdict(&mods.0, "GrXx.dat", &file, &mut |_| None).why, Some(UNKNOWN));
        assert!(!kept.exists());
    }

    #[test]
    fn a_mod_with_anything_else_is_no_look() {
        let mods = Tmp::new("stage-mod");
        let mut disc = |_: &str| Some(Stage::new().dat());
        assert!(!mod_is_looks_only(&mods.0, "m", &mut disc), "no mod");
        mods.put("m/mod.json", "{}");
        assert!(!mod_is_looks_only(&mods.0, "m", &mut disc), "no stage file");
        std::fs::create_dir_all(mods.0.join("m/files")).unwrap();
        std::fs::write(mods.0.join("m/files/GrPs1.usd"), Stage::new().dat()).unwrap();
        mods.put("m/.nucleus-bundle", "post:1");
        mods.put("m/files/.gitkeep", "");
        assert!(mod_is_looks_only(&mods.0, "m", &mut disc));
        mods.put("m/files/GrOp.dat", "no stage");
        assert!(!mod_is_looks_only(&mods.0, "m", &mut disc), "one that fails");
        std::fs::remove_file(mods.0.join("m/files/GrOp.dat")).unwrap();
        mods.put("m/main.lua", "");
        assert!(!mod_is_looks_only(&mods.0, "m", &mut disc), "a script");
        std::fs::remove_file(mods.0.join("m/main.lua")).unwrap();
        // the game finds a file by its bare name, however deep it is
        mods.put("m/files/1/2/3/4/5/6/7/8/PlFx.dat", "");
        assert!(!mod_is_looks_only(&mods.0, "m", &mut disc), "a folder");
    }

    #[test]
    fn a_mod_json_that_brings_more_is_no_look() {
        use crate::nucleus::install::{install_loose, Env, LooseIn, Post};
        let mods = Tmp::new("stage-mod-json");
        let mut disc = |n: &str| (n == "GrOp.dat").then(|| Stage::new().dat());
        let post = Post { id: 2, title: "Look", author: "", page: "", updated: "", installed_at: String::new(), whole: true };
        let file = LooseIn { file_id: 1, cat: crate::nucleus::catalog::FC_STAGE, filename: String::new(), stem: "GrOp.dat".into(), data: Stage::new().dat() };
        install_loose(&mods.0, &post, &[file], &mut Env { reference: &mut disc, gate: &|_| Ok(()) }, &mut |_| ()).unwrap();
        let mut look = || mod_is_looks_only(&mods.0, "nucleus-2-stage-grop", &mut disc);
        assert!(look(), "as the installer writes it");
        // it did until the looks took turns
        mods.put("nucleus-2-stage-grop/mod.json", r#"{"kind": "stage", "conflicts": ["nucleus-1-stage-grop"]}"#);
        assert!(look(), "with a conflict");
        let passed: Vec<_> = [
            r#"{"kind": "skin"}"#,
            r#"{"anim_overrides": [{"fighter": "fox", "clip": "a", "file": "a.dat"}]}"#,
            r#"{"script_overrides": [{"fighter": "fox", "clip": {"row": 1}, "file": "a.dat"}]}"#,
            r#"{"autostart": "maze=7,12"}"#,
            r#"{"requires": ["other"]}"#,
            // the reader finds something wrong with these
            r#"{"anim_overrides": [{}]}"#,
            r#"{"script_overrides": [{}]}"#,
            r#"{"engine": {"none": 1}}"#,
            r#"{"kind": "none"}"#,
            r#"{"id": "none"}"#,
            r#"{"name": "none""#,
        ]
        .into_iter()
        .filter(|json| {
            mods.put("nucleus-2-stage-grop/mod.json", json);
            look()
        })
        .collect();
        assert!(passed.is_empty(), "{passed:#?}");
    }

    /// Those of the 48 skins of `real_stages` that are refused: the post and its file.
    const REFUSED: [&str; 16] = [
        "13794_8427", "13801_8435", "16426_13039", "16655_13443", "16667_13471", "16720_13572", "16745_13616",
        "16834_13915", "16849_13981", "17024_14863", "17081_15038", "17095_15111", "17111_15404", "17205_15616",
        "17293_15816", "17651_17357",
    ];

    /// Every stage file of the disc against itself, then real skins. Needs `GW_ISO_VANILLA` and `MELEE_SKIN_CORPUS`, a
    /// folder of skins named after their disc file ("GrPs_12953.bin"; real skins are never committed):
    /// `cargo test -p melee --bin melee -- --ignored real_stages --nocapture` prints the answers.
    #[test]
    #[ignore]
    fn real_stages() {
        let mut disc = melee_engine::gcm::Gcm::open(&std::env::var("GW_ISO_VANILLA").unwrap()).expect("the disc image");
        let names = (0..4000).map(|e| String::from_utf8_lossy(disc.entry_name(e)).into_owned());
        let names: Vec<_> = names.filter(|n| n.starts_with("Gr") && (n.ends_with(".dat") || n.ends_with(".usd"))).collect();
        let mut refused = Vec::new();
        for name in &names {
            let data = disc.read(name).unwrap();
            assert!(!parse(&data).is_some_and(|a| endless(&a)), "{name}");
            if let Err(why) = looks_only(name, &data, &data) {
                refused.push(format!("{name}: {why}"));
            }
        }
        println!("{} files of the disc, refused: {refused:#?}", names.len());
        assert!(!names.is_empty() && refused.is_empty());
        let (mods, mut skins) = (Tmp::new("real-stages"), Vec::new());
        for skin in std::fs::read_dir(std::env::var("MELEE_SKIN_CORPUS").unwrap()).unwrap().flatten().map(|e| e.path()) {
            let name = skin.file_name().unwrap().to_string_lossy();
            let v = verdict(&mods.0, &format!("{}.dat", name.split('_').next().unwrap()), &skin, &mut |n| disc.read(n).ok());
            let endless = parse(&std::fs::read(&skin).unwrap()).is_some_and(|a| endless(&a));
            println!("{name} {}{}", v.why.unwrap_or("looks only"), if endless { ", refused offline" } else { "" });
            // "GrPs_12953_7417.bin": the stage, the post and its file on Nucleus
            skins.push((name.split_once('_').unwrap().1.trim_end_matches(".bin").to_string(), v.why.is_none()));
        }
        skins.sort();
        let refused: Vec<_> = skins.iter().filter(|s| !s.1).map(|s| s.0.as_str()).collect();
        assert_eq!((skins.len(), refused), (48, REFUSED.to_vec()));
    }
}
