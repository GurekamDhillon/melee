//! A stage's look in an online match. The game loads the disc's file there, and only what is drawn comes from the look: one
//! player can use it alone. The two are joined into one file in memory ([`join`]).
//!
//! Free are meshes, materials, pictures and their keys, lights, the fog's values and shadows. How long a mesh's animation
//! lasts is not: stages wait for one and then draw from the match's random numbers (`grAnime_801C83D0`, `grbattle.rs`).
//! Most skins replace the background's joints too. For the stages in `ROWS` it is known which joints the match reads, so
//! there the others are free. What this file cannot read, it refuses.

use crate::cosmetics::{class_like, classical_scale_free, Archive, Walk, JOBJ_CLASSICAL_SCALE, JOBJ_PTCL, JOBJ_SPLINE, RENDER_FLAGS};
use crate::live_mods;
use crate::skin_share::{Cache, Entry};
use melee_engine::dat_custom::{ptcl_places, Bounds, STATE_LIST};
use melee_runtime::dat::DatBuilder;
use melee_runtime::jobj::{make_matrix_local, JOBJ_HIDDEN, JOBJ_USE_QUATERNION};
use melee_runtime::mtx::{Quaternion, Vec3};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::path::Path;

/// The rule's version. Raise it when the check, or `archive::check_loadable`, changes what passes: every file is then
/// checked again.
pub const STAGE_RULE: u32 = 7;

use Count::*;

/// Why a file is refused, as the player reads it.
type Why = &'static str;
type Check = Result<(), Why>;
const POINTS: Why = "it moves spawns, camera or blast zones";
const DATA: Why = "it changes stage data";
const PARTS: Why = "it moves parts of the stage";
const LENGTH: Why = "its animations last longer or shorter";
const PARTICLES: Why = "its particles can change a match";
const UNKNOWN: Why = "the game could not check it";
const BIG: Why = "it is too big";

fn need(same: bool, why: Why) -> Check {
    if same { Ok(()) } else { Err(why) }
}

/// The largest file read. It keeps every sum of offsets far inside a u32.
const MAX_FILE: usize = 64 << 20;
/// What is counted over a whole file. The numbers are what the largest real one has.
#[derive(Clone, Copy)]
enum Count {
    /// List items, joints and animation sets that are looked at here (12,312). A list can run in a circle.
    Steps,
    /// What the game makes: joints, meshes, polygons, pictures, lights, animations and their tracks, as often as they are
    /// named (3,951, and 6,013 in the disc's test stage). The largest takes 290 bytes.
    Things,
    /// In display lists and keys (901,089).
    Bytes,
    /// Of joints on polygons (1,379, in a costume 11,379).
    Weights,
    /// In pictures, each picture once (12,406,848).
    Pixels,
}
const MOST: [usize; 5] = [1 << 20, 1 << 14, 1 << 22, 1 << 16, 1 << 26];
/// The most joints of a model: its cost grows with the square of a chain of them (20,000 ate 40 GB). Real ones need 209.
pub(crate) const MAX_JOINTS: usize = 1 << 10;
/// The most joints from the root down to one. Real ones need 16.
const MAX_DEPTH: usize = 64;
/// The longest list. The game loads some of them with a call inside a call. Real ones have up to 150 (meshes on a joint).
const MAX_LIST: usize = 1 << 11;
/// The most lights in a list. Real ones have 6.
const MAX_LIGHTS: usize = 64;
/// The most vertex attributes of a polygon. GX has 26, and real ones need 12.
const MAX_ATTRS: usize = 64;
/// The points that a mesh with shapes can have: the game's buffer (`drawShapeAnim`).
const MAX_SHAPED: usize = 2000;
/// The most animation sets of a model. The disc's have up to 22. The engine decodes each of them.
const MAX_SETS: usize = 64;
const JOBJ_INSTANCE: u32 = 1 << 12;
/// `grGroundParam`: the shadow's strength (`lbshadow.c`) and the magnifier's nine colours (`ifmagnify.c`) are only drawn.
const DRAWN_PARAMS: [u32; 10] = [4, 0xB8, 0xBC, 0xC0, 0xC4, 0xC8, 0xCC, 0xD0, 0xD4, 0xD8];
/// The two pictures the stages' code asks for by name, to draw into them (`grizumi.c` 726, `grpstadium.c` 237).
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
    counts: [Cell<usize>; 5],
    pictures: RefCell<HashSet<u32>>,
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
        Ok(File { arc, starts: arc.bounds(), waiting, counts: Default::default(), pictures: Default::default() })
    }

    fn word(&self, at: u32) -> Result<u32, Why> {
        self.arc.word(at).map_err(|_| UNKNOWN)
    }

    fn ptr(&self, at: u32) -> Result<Option<u32>, Why> {
        self.arc.ptr(at).map_err(|_| UNKNOWN)
    }

    /// A block's length: up to the next place something points at.
    fn len(&self, at: u32) -> u32 {
        self.starts.extent(at)
    }

    fn root(&self, name: &str) -> Option<u32> {
        self.arc.roots.iter().find(|r| r.0 == name).map(|r| r.1)
    }

    /// `n` more of these.
    fn count(&self, what: Count, n: usize) -> Check {
        let all = &self.counts[what as usize];
        all.set(all.get() + n);
        need(all.get() <= MOST[what as usize], UNKNOWN)
    }

    /// The items of a list. Each has the place of the next one at `next`.
    fn list(&self, first: Option<u32>, next: u32) -> Result<Vec<u32>, Why> {
        let (mut items, mut at) = (Vec::new(), first);
        while let Some(item) = at {
            self.count(Steps, 1)?;
            need(items.len() < MAX_LIST, UNKNOWN)?;
            items.push(item);
            at = self.ptr(item + next)?;
        }
        Ok(items)
    }

    /// The lists of `map_head`: points, splines, light switches, lights' animations, shadow materials, and each record's
    /// points. The game reads as many as the file says.
    fn ground(&self, head: u32) -> Check {
        for k in [4, 0x14, 0x1C, 0x24, 0x2C] {
            self.count(Steps, self.word(head + k)? as usize)?;
        }
        (0..self.word(head + 4)?).try_for_each(|r| self.count(Steps, self.word(self.ptr(head)?.ok_or(UNKNOWN)? + 0xC * r + 8)? as usize))
    }

    /// `coll_data`: {points, how many, lines, how many, the first and how many of five kinds of lines, joints, how many}.
    /// The game copies them into buffers of these sizes (`mpLibLoad`).
    fn collision(&self, at: u32) -> Check {
        let (points, lines, joints) = (self.word(at + 4)?, self.word(at + 0xC)?, self.word(at + 0x28)?);
        need(points <= 2048 && lines <= 1536 && joints <= 256, UNKNOWN)?;
        let inside = |at: u32, all: u32| self.word(at).and_then(|v| need((v >> 16) + (v & 0xFFFF) <= all, UNKNOWN));
        (0..5).try_for_each(|k| inside(at + 0x10 + 4 * k, lines))?;
        // a joint begins with the same five, and has its points at 0x24
        for j in 0..joints {
            let joint = self.ptr(at + 0x24)?.ok_or(UNKNOWN)? + 0x28 * j;
            (0..5).try_for_each(|k| inside(joint + 4 * k, lines))?;
            inside(joint + 0x24, points)?;
        }
        Ok(())
    }

    /// The joints that the ground hangs on, by number. `x`: the model's entry, with {ground, model, joint number} for each.
    fn tied(&self, x: u32) -> Result<Vec<usize>, Why> {
        let n = self.word(x + 0x24)?;
        self.count(Steps, n as usize)?;
        (0..n).map(|i| Ok(self.word(self.ptr(x + 0x20)?.ok_or(UNKNOWN)? + 6 * i + 2)? as u16 as usize)).collect()
    }

    /// No constraints there. They lead to lists of their own, and no real file has one.
    fn free(&self, constraints: u32) -> Check {
        need(self.ptr(constraints)?.is_none(), UNKNOWN)
    }

    /// A picture's description: {pixels, width and height, format, ...}.
    fn picture(&self, at: Option<u32>) -> Check {
        let Some(at) = at.filter(|at| self.pictures.borrow_mut().insert(*at)) else { return Ok(()) };
        let size = self.word(at + 4)?;
        self.count(Pixels, (size >> 16) as usize * (size as u16 as usize))
    }

    /// A polygon: {class, next, vertex attributes, flags and display list's length in 32 bytes, display list, weights or shapes}.
    fn polygon(&self, at: u32) -> Check {
        let flags = self.word(at + 0xC)?;
        self.count(Things, 1)?;
        self.count(Bytes, 32 * (flags as u16 as usize))?;
        if let Some(attrs) = self.ptr(at + 8)? {
            let ends = (0..=MAX_ATTRS as u32).map(|k| self.word(attrs + 0x18 * k)).find(|kind| *kind == Ok(0xFF) || kind.is_err());
            ends.ok_or(UNKNOWN)??;
        }
        match (flags >> 16 & 0x3000, self.ptr(at + 0x14)?) {
            // {how many shapes, points, ..., normals}
            (0x1000, Some(shapes)) => {
                self.count(Things, self.word(shapes)? as u16 as usize)?;
                let (points, normals) = (self.word(shapes + 4)? as usize, self.word(shapes + 0x10)? as usize);
                need(points.max(3 * normals) <= MAX_SHAPED, UNKNOWN)?;
            }
            // lists of {joint, weight}, each up to a NULL
            (0x2000, Some(mut lists)) => {
                while let Some(mut weight) = self.ptr(lists)? {
                    self.count(Weights, 1)?;
                    while self.ptr(weight)?.is_some() {
                        self.count(Weights, 1)?;
                        weight += 8;
                    }
                    lists += 4;
                }
            }
            // the game stops at one of kind 0x3000, or without its shapes
            (kind, _) => need(kind & 0x1000 == 0, UNKNOWN)?,
        }
        Ok(())
    }

    /// An animation: its tracks, their keys, and the joint whose spline it follows, a tree of its own.
    fn animation(&self, at: u32) -> Check {
        self.count(Things, 1)?;
        for track in self.list(self.ptr(at + 8)?, 0)? {
            let (keys, n) = (self.ptr(track + 0x10)?, self.word(track + 4)? as usize);
            need(keys.is_none_or(|keys| keys as usize + n <= self.arc.data.len()), UNKNOWN)?;
            self.count(Things, 1)?;
            self.count(Bytes, n)?;
        }
        self.ptr(at + 0xC)?.map_or(Ok(()), |joint| Model::new(self, Some(joint), Vec::new(), Vec::new()).map(drop))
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

    /// The types of these animations' tracks.
    fn tracks(&self, f: &File) -> Result<Vec<u32>, Why> {
        let mut types = Vec::new();
        for anim in self.moves(f)? {
            for track in f.list(f.ptr(anim + 8)?, 0)? {
                types.push(f.word(track + 0xC)? >> 24);
            }
        }
        Ok(types)
    }
}

/// The numbers that a material's pictures get when the game loads them, whatever the file says (`assign_resources`).
/// `flags`: the pictures'. The last toon one (kind 4) and the last bump one come after the others.
fn numbers(flags: &[u32]) -> Vec<u32> {
    let (toon, bump) = (|f: &u32| f & 15 == 4, |f: &u32| f & 15 != 4 && f & 1 << 24 != 0);
    let last = [flags.iter().rposition(bump), flags.iter().rposition(toon)];
    let limit = 8 - 2 * last[0].iter().len() as u32 - last[1].iter().len() as u32;
    let mut next = 0;
    let mut give = |below: u32| if next < below { next += 1; next - 1 } else { 0xFF };
    let mut all: Vec<u32> = flags.iter().map(|f| if toon(f) || bump(f) { 0xFF } else { give(limit) }).collect();
    for i in last.into_iter().flatten() {
        all[i] = give(8);
    }
    all
}

/// A model with its joints in the order the game counts them (`Ground_801C3FA4`).
struct Model<'a> {
    f: &'a File<'a>,
    joints: Vec<Joint>,
    /// Per set: does it play over and over?
    loops: Vec<u8>,
    /// A toon or bump picture that can have an animation. The game's own shadow pictures come before them in the numbers.
    unsure: Cell<bool>,
}

impl<'a> Model<'a> {
    /// The records are found as `HSD_JObjAddAnimAll` does: child by child beside the joints. Nothing on the disc has
    /// constraints, instances or HSD class names here. They could run other code or crash, so a file that has one is refused.
    fn new(f: &'a File<'a>, root: Option<u32>, sets: Vec<[Option<u32>; 3]>, loops: Vec<u8>) -> Result<Model<'a>, Why> {
        let (mut joints, mut depths, mut drawn) = (Vec::new(), Vec::<usize>::new(), HashSet::new());
        let mut todo: Vec<_> = root.map(|r| (r, None, sets)).into_iter().collect();
        while let Some((at, above, sets)) = todo.pop() {
            let flags = f.word(at + 4)?;
            depths.push(above.map_or(1, |i: usize| depths[i] + 1));
            need(joints.len() < MAX_JOINTS && depths[joints.len()] <= MAX_DEPTH, UNKNOWN)?;
            f.count(Steps, 1 + sets.len())?;
            f.count(Things, 1)?;
            f.free(at + 0x3C)?;
            let named = f.arc.class_name(at).map_err(|_| UNKNOWN)?.is_some_and(class_like);
            need(!named && flags & JOBJ_INSTANCE == 0, UNKNOWN)?;
            if flags & JOBJ_SPLINE != 0 {
                // {type, how many points}
                f.count(Things, f.ptr(at + 0x10)?.map_or(Ok(0), |spline| f.word(spline))? as u16 as usize)?;
            } else if flags & JOBJ_PTCL != 0 {
                f.count(Things, f.list(f.ptr(at + 0x10)?, 0)?.len())?;
            } else {
                Walk::draw_objs(f.arc, f.ptr(at + 0x10)?, &mut drawn).map_err(|_| UNKNOWN)?;
                for mesh in f.list(f.ptr(at + 0x10)?, 4)? {
                    f.count(Things, 1)?;
                    f.list(f.ptr(mesh + 0xC)?, 4)?.into_iter().try_for_each(|polygon| f.polygon(polygon))?;
                    if let Some(material) = f.ptr(mesh + 8)? {
                        // the game stops at this one (HSD_DObjLoad)
                        need(f.word(material + 4)? & 0x6000_0000 != 0x2000_0000, UNKNOWN)?;
                        for picture in f.list(f.ptr(material + 8)?, 4)? {
                            f.count(Things, 1)?;
                            f.picture(f.ptr(picture + 0x4C)?)?;
                        }
                    }
                }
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
        let model = Model { f, joints, loops, unsure: Cell::new(false) };
        for s in 0..model.loops.len() {
            let on: HashSet<u32> = model.hangs(0..model.joints.len(), s, 7)?.into_values().map(|anim| f.animation(anim).map(|_| anim)).collect::<Result<_, _>>()?;
            // the pictures that a material can change to, also of an animation that hangs on nothing
            for joint in &model.joints {
                for record in f.list(joint.sets[s][1].map_or(Ok(None), |r| f.ptr(r + 8))?, 0)? {
                    for change in f.list(f.ptr(record + 8)?, 0)? {
                        // {next, the picture's number, animation, pictures, palettes, how many of each}
                        let n = f.word(change + 0x14)?;
                        f.count(Things, (n >> 16) as usize + (n & 0xFFFF) as usize)?;
                        for k in 0..n >> 16 {
                            let table = f.ptr(change + 0xC)?.ok_or(UNKNOWN)?;
                            f.picture(f.ptr(table + 4 * k)?)?;
                        }
                        f.ptr(change + 8)?.filter(|anim| !on.contains(anim)).map_or(Ok(()), |anim| f.animation(anim))?;
                    }
                }
            }
        }
        Ok(model)
    }

    /// The animation sets of a model with three tables of them, `least` or more. The game takes a set by its number and does
    /// not check it against the table, so a shorter table is refused.
    fn sets(f: &File, at: u32, least: usize) -> Result<Vec<[Option<u32>; 3]>, Why> {
        f.count(Steps, 3 * MAX_SETS)?;
        let mut sets = vec![[None; 3]; MAX_SETS];
        for (t, k) in [4, 8, 0xC].into_iter().enumerate() {
            let Some(table) = f.ptr(at + k)? else { continue };
            // the engine's table ends with its first empty place, wherever the next block starts (`ptr_table_arrays`)
            let full = (0..=MAX_SETS as u32).take_while(|s| f.arc.relocs.contains(&(table + 4 * s))).count();
            need(full <= MAX_SETS, UNKNOWN)?;
            need(least <= (f.len(table) as usize / 4).max(1).min(full + 1), PARTS)?;
            for s in 0..full {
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
        let sets = (0..states.min(*STATE_LIST.end() as u32)).map(|k| Ok([f.ptr(at + 0x10 * k)?, f.ptr(at + 0x10 * k + 4)?, None]));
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
                    let flags = f.list(f.ptr(material + 8)?, 4)?.into_iter().map(|picture| f.word(picture + 0x40)).collect::<Result<Vec<_>, _>>()?;
                    if !pictures.is_empty() && flags.iter().any(|f| f & 15 == 4 || f & 1 << 24 != 0) {
                        self.unsure.set(true);
                    }
                    for (t, id) in numbers(&flags).into_iter().enumerate() {
                        // the first one for the picture's number (lookupTextureAnim)
                        f.count(Steps, pictures.len())?;
                        if let Some(p) = pictures.iter().find(|p| f.word(*p + 4) == Ok(id)) {
                            // the picture gets the palettes for its own
                            f.count(Things, f.word(p + 0x14)? as u16 as usize)?;
                            on.insert((i, d + 1, t + 1), f.ptr(p + 8)?);
                        }
                    }
                }
                if let (Some(record), Some(polygons), 4) = (shapes.get(d), f.ptr(mesh + 0xC)?, kinds & 4) {
                    if let Some(first) = f.ptr(record + 4)? {
                        // no file has one for the second polygon, and the game stops at one for another kind
                        need(f.ptr(first)?.is_none() && f.word(polygons + 0xC)? >> 16 & 0x3000 == 0x1000, UNKNOWN)?;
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
            if f.word(joint.at + 4)? & JOBJ_PTCL != 0 || joint.tracks(f)?.iter().any(|t| (40..=42).contains(t)) {
                found.push(i);
            }
        }
        Ok(found)
    }

    /// The joints that never show: at a scale of 0, or hidden without a track that shows them (11 one joint, 12 all below too).
    fn hidden(&self) -> Result<Vec<bool>, Why> {
        let (f, mut all) = (self.f, Vec::<(bool, bool)>::new());
        let mut hidden = Vec::new();
        for joint in &self.joints {
            let (flat, shown) = joint.above.map_or((false, false), |i| all[i]);
            let tracks = joint.tracks(f)?;
            let flat = flat || [0x20, 0x24, 0x28].iter().any(|k| f.word(joint.at + k) == Ok(0)) && !tracks.iter().any(|t| (8..=10).contains(t));
            let shown = shown || tracks.contains(&12);
            hidden.push(flat || f.word(joint.at + 4)? & JOBJ_HIDDEN != 0 && !shown && !tracks.contains(&11));
            all.push((flat, shown));
        }
        Ok(hidden)
    }

    /// What a wait on these joints sees in every set: flags and end frame of the first animation it finds, whether this set
    /// brought it, and what loops. `on_top`: also for every set started on top of another one. A start by number leaves the
    /// older animations it has none for (`grAnime_801C6A54`).
    fn waits(&self, joints: Range<usize>, kinds: u32, on_top: bool) -> Result<Vec<Option<(u32, u32, bool, [u8; 2])>>, Why> {
        need(!self.unsure.get(), UNKNOWN)?;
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
    /// The blocks already compared.
    seen: HashSet<(u32, u32)>,
}

impl<'a> Pair<'a> {
    /// `n` bytes of an object, but for the words at `free`, and whole blocks where its pointers lead. Or neither has it.
    fn equal(&mut self, x: impl Into<Option<u32>>, y: impl Into<Option<u32>>, n: u32, free: &[u32]) -> bool {
        let (a, b) = (self.a, self.b);
        let (x, y) = match (x.into(), y.into()) {
            (Some(x), Some(y)) => (x, y),
            (x, y) => return x == y,
        };
        let byte = |f: &File, at: u32| if f.waiting.contains(&(at & !3)) { Some(0) } else { f.arc.data.get(at as usize).copied() };
        let mut todo = vec![(x, y, n, free)];
        while let Some((x, y, n, free)) = todo.pop() {
            // the engine ends a table where the next block starts (`Bounds::extent`)
            if b.len(y) < n.min(a.len(x)) {
                return false;
            }
            let mut k = 0;
            while k < n {
                if free.contains(&k) {
                    k += 4;
                    continue;
                }
                let (p, q) = (x + k, y + k);
                let listed = a.arc.relocs.contains(&p);
                if b.arc.relocs.contains(&q) != listed {
                    return false;
                }
                if listed {
                    let (Ok(x), Ok(y)) = (a.word(p), b.word(q)) else { return false };
                    if self.seen.insert((x, y)) {
                        todo.push((x, y, a.len(x), &[]));
                    }
                } else if byte(a, p) != byte(b, q) {
                    return false;
                }
                k += if listed { 4 } else { 1 };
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

    /// What the file has besides the models of its `map_head`, at `y`.
    fn rest(&mut self, x: u32, y: u32) -> Check {
        let (a, b) = (self.a, self.b);
        for r in 0..a.word(x + 4)? {
            need(Self::set_by(a, x, r)? == Self::set_by(b, y, r)?, POINTS)?;
        }
        // {the lights' switches, how many, the lights' animations, how many}
        let (switches, anims) = (b.ptr(y + 0x18)?, b.ptr(y + 0x20)?);
        need(switches.is_some() || b.word(y + 0x1C)? == 0, UNKNOWN)?;
        let known = (0..b.word(y + 0x24)?).map(|i| b.ptr(anims.ok_or(UNKNOWN)? + 8 * i)).collect::<Result<HashSet<_>, _>>()?;
        let (p, q) = self.both(x + 8, y + 8)?;
        for (k, at) in (0..a.word(x + 0xC)?).map(|k| (k as usize, 0x34 * k)) {
            if self.row.is_none_or(|row| row.lights == k) {
                match b.ptr(q + at + 0x18)? {
                    Some(list) => lights(b, list, &known)?,
                    None => need(a.ptr(p + at + 0x18)?.is_none(), UNKNOWN)?,
                }
            }
        }
        b.root("map_plit").map_or(Ok(()), |list| lights(b, list, &HashSet::new()))?;
        if self.row.is_some() {
            need(Model::new(b, b.root(STAR), Vec::new(), Vec::new())?.emitters()?.is_empty(), PARTICLES)?;
        }
        if let Some((x, y)) = a.root("map_texg").zip(b.root("map_texg")) {
            self.particle_pictures(x, y)?;
        }
        let (x, y) = (a.root("itemdata"), b.root("itemdata"));
        let there = |i: &u32| x.is_some_and(|x| matches!(a.ptr(x + 4 * i), Ok(Some(_))));
        (0..).take_while(there).try_for_each(|i| self.item(x.unwrap(), y.ok_or(DATA)?, i).map(drop))
    }

    /// Item `i` of the two `itemdata`s, pointers to {kind, article} up to a NULL (`Ground_801C0800`), if its joints do the
    /// same in both. Where its model is, where its states are, and how many.
    fn item(&mut self, x: u32, y: u32, i: u32) -> Result<([(u32, u32); 2], u32), Why> {
        let (a, b) = (self.a, self.b);
        let (p, q) = self.both(x + 4 * i, y + 4 * i)?;
        let (s, t) = self.both(p + 4, q + 4)?;
        // the article's states are at 0xC, its model at 0x10
        let ((u, v), (d, e)) = (self.both(s + 0xC, t + 0xC)?, self.both(s + 0x10, t + 0x10)?);
        let states = a.len(u) / 0x10;
        let (m, n) = (Model::item(a, s, states)?, Model::item(b, t, states)?);
        // what another item did not get through was not compared
        self.seen.clear();
        need(a.word(p)? == b.word(q)? && b.len(v) >= a.len(u), DATA)?;
        self.whole(&m, &n)?;
        Ok(([(d, e), (u, v)], states))
    }

    /// Where a pointer in each file leads.
    fn both(&self, x: u32, y: u32) -> Result<(u32, u32), Why> {
        self.a.ptr(x)?.zip(self.b.ptr(y)?).ok_or(UNKNOWN)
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

    /// The models whose first joint is the one that point record `r` names: each of them sets its points (`Ground_801C34AC`).
    fn set_by(f: &File, head: u32, r: u32) -> Result<Vec<u32>, Why> {
        let (records, models) = (f.ptr(head)?.ok_or(UNKNOWN)?, f.ptr(head + 8)?.ok_or(UNKNOWN)?);
        let joint = f.ptr(records + 0xC * r)?;
        Ok((0..f.word(head + 0xC)?).filter(|k| f.ptr(models + 0x34 * k) == Ok(joint)).collect())
    }

    /// Model `k` of the two `map_head`s.
    fn model(&mut self, k: u32, head: u32, theirs: u32) -> Check {
        let (x, y) = self.both(head + 8, theirs + 8)?;
        let (x, y) = (x + 0x34 * k, y + 0x34 * k);
        // the joints with a shadow, and how many. The engine has the first one only, and no file has more
        let (shadow, shadows) = (self.b.ptr(y + 0x2C)?, self.b.word(y + 0x30)?);
        need(shadows == 0 || shadows == 1 && shadow.is_some(), UNKNOWN)?;
        let (m, n) = self.entries(x, y)?;
        // the game takes a model from the first of the stage's files that has its root (grDatFiles_801C6330)
        need(m.joints.is_empty() == n.joints.is_empty(), PARTS)?;
        if let Some(row) = self.row {
            // {the joint, {joint number, id} for each point, how many}
            for r in 0..self.a.word(head + 4)? {
                if Self::set_by(self.a, head, r)?.contains(&k) {
                    let at = self.a.ptr(head)?.ok_or(UNKNOWN)? + 0xC * r;
                    for i in 0..self.a.word(at + 8)? {
                        let joint = (self.a.word(self.a.ptr(at + 4)?.ok_or(UNKNOWN)? + 4 * i)? >> 16) as usize;
                        need(self.place(&m, joint, &n, joint, false)?, POINTS)?;
                    }
                }
            }
            return self.named(k as usize, row, x, &m, &n);
        }
        self.whole(&m, &n)?;
        need((0..m.joints.len()).all(|i| n.in_order(i) || !m.in_order(i)), PARTS)
    }

    /// The joints of model `k` that the match reads, in a stage with a row. `x`: the model's entry in the disc's file.
    fn named(&mut self, k: usize, row: &Row, x: u32, m: &Model, n: &Model) -> Check {
        let of = |column: &[(usize, usize)]| -> Vec<usize> { column.iter().filter(|c| c.0 == k).map(|c| c.1).collect() };
        let mut ground = of(row.place);
        ground.extend(m.f.tied(x)?);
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
        need(all.len() < MAX_LIGHTS, UNKNOWN)?;
        f.count(Things, 1)?;
        all.push((f.ptr(entry)?.ok_or(UNKNOWN)?, f.ptr(entry + 4)?));
    }
    let kind = |light: u32| f.word(light + 8).map(|flags| flags >> 16 & 3);
    // if the first one has animations, the game takes everyone's. Before that it can take out lights of kinds 1 to 3
    let &(first, anims) = all.first().ok_or(UNKNOWN)?;
    let animated = all.iter().all(|l| l.1.is_some() == anims.is_some()) || anims.is_none() && kind(first)? == 0;
    need(animated && (all.len() as u32) < f.len(list) / 4, UNKNOWN)?;
    for (light, anims) in all {
        // nothing on the disc has a class name (0) or a next light (4) here. Kinds 2 and 3 have their distances at 0x18
        need(f.ptr(light)?.or(f.ptr(light + 4)?).is_none() && (kind(light)? < 2 || f.ptr(light + 0x18)?.is_some()), UNKNOWN)?;
        // where it is and where it shines to, without a class name or constraints
        for place in [f.ptr(light + 0x10)?, f.ptr(light + 0x14)?].into_iter().flatten() {
            need(f.ptr(place)?.is_none(), UNKNOWN)?;
            f.free(place + 0x10)?;
        }
        let Some(anim) = anims.map_or(Ok(None), |a| f.ptr(a))? else { continue };
        need(known.is_empty() || known.contains(&Some(anim)), UNKNOWN)?;
        // {next, the colour's animation, the two places'}
        let place = |at: u32| f.ptr(at)?.map_or(Ok(None), |p| f.ptr(p));
        for anim in [f.ptr(anim + 4)?, place(anim + 8)?, place(anim + 0xC)?].into_iter().flatten() {
            f.animation(anim)?;
        }
    }
    Ok(())
}

/// A stage's file, as the game takes it.
pub(crate) fn parse(file: &[u8]) -> Option<Archive<'_>> {
    (file.len() <= MAX_FILE).then_some(())?;
    Some(Archive { lax: true, ..Archive::parse(file).ok()? })
}

/// Whether the game would not finish loading the stage's models and lights, or stand still over them, or whether this file
/// cannot tell: what it cannot read can hide the rest.
pub(crate) fn endless(arc: &Archive) -> bool {
    File::new(arc).and_then(|f| ends(&f)).is_err()
}

fn ends(f: &File) -> Check {
    f.root("coll_data").map_or(Ok(()), |at| f.collision(at))?;
    f.root("map_plit").map_or(Ok(()), |list| lights(f, list, &HashSet::new()))?;
    Model::new(f, f.root(STAR), Vec::new(), Vec::new())?;
    if let Some(quake) = f.root("quake_model_set") {
        let sets = Model::sets(f, quake, 0)?;
        let loops = vec![0; sets.len()];
        Model::new(f, f.ptr(quake)?, sets, loops)?;
    }
    if let Some(items) = f.root("itemdata") {
        for item in (0..).map_while(|i| f.ptr(items + 4 * i).transpose()) {
            let article = f.ptr(item? + 4)?.ok_or(UNKNOWN)?;
            Model::item(f, article, f.ptr(article + 0xC)?.map_or(0, |states| f.len(states) / 0x10))?;
        }
    }
    let Some(head) = f.root("map_head") else { return Ok(()) };
    f.ground(head)?;
    for k in 0..f.word(head + 0xC)? {
        let at = f.ptr(head + 8)?.ok_or(UNKNOWN)? + 0x34 * k;
        Model::entry(f, at, 0)?;
        // the ground's lines that move with its joints
        f.count(Steps, f.word(at + 0x24)? as usize)?;
        f.ptr(at + 0x18)?.map_or(Ok(()), |list| lights(f, list, &HashSet::new()))?;
        // the joints with a shadow: the engine has the first one only
        need(f.word(at + 0x30)? <= 1, UNKNOWN)?;
        // the camera's two places
        if let Some(camera) = f.ptr(at + 0x10)? {
            for place in [f.ptr(camera + 0x18)?, f.ptr(camera + 0x1C)?].into_iter().flatten() {
                f.free(place + 0x10)?;
            }
        }
    }
    Ok(())
}

/// The same for a costume: the joints of its `joint` with what hangs on them, and each animation of its materials. The
/// fighter code stops at more than 124 meshes (`ftParts_80074194`) or 30 joints below each other (`ftanim.rs`), and has
/// room for 255 joints.
pub(crate) fn costume_endless(file: &[u8], joint: &str) -> bool {
    let walk = |arc: &Archive| {
        let f = File::new(arc)?;
        let sets: Vec<_> = arc.roots.iter().filter(|r| r.0.contains("matanim")).map(|r| [None, Some(r.1), None]).collect();
        let loops = vec![0; sets.len()];
        let model = Model::new(&f, f.root(joint), sets, loops)?;
        let (mut meshes, mut depths) = (0, Vec::<usize>::new());
        for joint in &model.joints {
            depths.push(joint.above.map_or(1, |i| depths[i] + 1));
            if f.word(joint.at + 4)? & (JOBJ_PTCL | JOBJ_SPLINE) == 0 {
                meshes += f.list(f.ptr(joint.at + 0x10)?, 4)?.len();
            }
        }
        need(meshes <= 124 && depths.len() <= 255 && depths.iter().all(|d| *d <= 30), UNKNOWN)
    };
    parse(file).is_none_or(|arc| walk(&arc).is_err())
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
    let n = a.len(at_a);
    Pair { a: &a, b: &b, row: None, seen: HashSet::new() }.equal(at_a, at_b, n, &[])
}

/// The disc's blocks with the look's behind them. What is drawn leads from the first into the second.
struct Joined {
    data: Vec<u8>,
    ptrs: BTreeMap<u32, u32>,
    /// Where pointers led before. A block ends where the next one starts (`Bounds::extent`), so these stay starts.
    starts: Vec<u32>,
    names: Vec<(String, u32)>,
}

impl Joined {
    fn lead(&mut self, at: u32, to: Option<u32>) {
        self.starts.extend(match to {
            Some(to) => self.ptrs.insert(at, to),
            None => self.ptrs.remove(&at),
        });
    }

    /// The word at `to` is the one at `from` now, a pointer too.
    fn take(&mut self, to: u32, from: u32) -> Check {
        let word: [u8; 4] = self.data.get(from as usize..from as usize + 4).ok_or(UNKNOWN)?.try_into().unwrap();
        self.data.get_mut(to as usize..to as usize + 4).ok_or(UNKNOWN)?.copy_from_slice(&word);
        self.lead(to, self.ptrs.get(&from).copied());
        Ok(())
    }

    /// `own`: why a model's joints and their animations have to be the disc's, if they do.
    fn new(files: &mut Pair, own: &[Option<Why>]) -> Result<Joined, Why> {
        let (a, b) = (files.a, files.b);
        let base = (a.arc.data.len() as u32).next_multiple_of(0x20);
        let mut data = a.arc.data.to_vec();
        data.resize(base as usize, 0);
        data.extend(b.arc.data);
        for at in a.waiting.iter().copied().chain(b.waiting.iter().map(|at| base + at)) {
            data[at as usize..][..4].fill(0);
        }
        let ptrs = |f: &File, base: u32| f.arc.relocs.iter().map(|at| Ok((base + at, base + f.word(*at)?))).collect::<Result<Vec<_>, Why>>();
        let ptrs = ptrs(a, 0)?.into_iter().chain(ptrs(b, base)?).collect();
        // the look's names get others that the game does not know: the engine ends arrays at a name (`ptr_table_arrays`)
        let names = [base].into_iter().chain(b.arc.roots.iter().map(|r| base + r.1)).enumerate().map(|(i, at)| (i.to_string(), at)).collect();
        let mut j = Joined { data, ptrs, starts: Vec::new(), names };
        for (name, x) in &a.arc.roots {
            let (name, x) = (name.as_str(), *x);
            let look = b.root(name).map(|y| base + y);
            // the star is left out if the look has none
            let mut at = if name == STAR && files.row.is_some() { look } else { Some(x) };
            if let Some(y) = b.root(name) {
                match name {
                    "map_head" => j.head(files, x, y, base, own)?,
                    // an item that cannot be drawn as the look's stays the disc's
                    "itemdata" => {
                        for i in (0..).take_while(|i| matches!((a.ptr(x + 4 * i), b.ptr(y + 4 * i)), (Ok(Some(_)), Ok(Some(_))))) {
                            let Ok(([(model, theirs), (u, v)], states)) = files.item(x, y, i) else { continue };
                            j.take(model, base + theirs)?;
                            for k in 0..states {
                                j.take(u + 0x10 * k + 4, base + v + 0x10 * k + 4)?;
                            }
                        }
                    }
                    "grGroundParam" => {
                        for k in DRAWN_PARAMS.into_iter().filter(|k| k + 4 <= a.len(x).min(b.len(y))) {
                            j.take(x + k, base + y + k)?;
                        }
                    }
                    "map_texg" if files.particle_pictures(x, y).is_ok() => at = look,
                    "map_plit" => at = look,
                    _ if ASKED.contains(&name) => at = look,
                    _ => (),
                }
            }
            if at != Some(x) {
                j.names.push((j.names.len().to_string(), x));
            }
            j.names.extend(at.map(|at| (name.to_string(), at)));
        }
        Ok(j)
    }

    /// `map_head`: {points, how many, models, how many, splines, how many}, then three lists for drawing: the lights'
    /// switches, their animations, the materials with a shadow.
    fn head(&mut self, files: &Pair, x: u32, y: u32, base: u32, own: &[Option<Why>]) -> Check {
        let (a, b) = (files.a, files.b);
        let (p, q) = files.both(x + 8, y + 8)?;
        need(b.word(y + 0xC)? == own.len() as u32, PARTS)?;
        for k in (0x18..0x30).step_by(4) {
            self.take(x + k, base + y + k)?;
        }
        for (k, own) in own.iter().enumerate() {
            let (p, q) = (p + 0x34 * k as u32, q + 0x34 * k as u32);
            // the match reads whether this one has fog
            let fog = a.ptr(p + 0x1C)?.is_some() == b.ptr(q + 0x1C)?.is_some() || files.row.is_some_and(|row| row.fog != Some(k));
            // joint, animations of the joints, the materials and the shapes, lights, fog, which sets loop, shadows
            for at in [0, 4, 8, 0xC, 0x18, 0x1C, 0x28, 0x2C, 0x30] {
                if (own.is_none() || ![4, 0x28].contains(&at)) && (fog || at != 0x1C) {
                    self.take(p + at, base + q + at)?;
                }
            }
            if own.is_some() {
                let (m, n) = files.entries(p, q)?;
                self.joints(&m, &n, base)?;
            }
        }
        for r in 0..a.word(x + 4)? {
            if let Some(k) = Pair::set_by(a, x, r)?.first() {
                self.lead(a.ptr(x)?.ok_or(UNKNOWN)? + 0xC * r, b.ptr(q + 0x34 * k)?.map(|joint| base + joint));
            }
        }
        Ok(())
    }

    /// The look's joints stand where the disc's do and move like them. Only what hangs on them is the look's.
    fn joints(&mut self, m: &Model, n: &Model, base: u32) -> Check {
        let hides = m.hidden()?.into_iter().zip(n.hidden()?).map(|(disc, look)| look && !disc);
        for ((p, q), hides) in m.joints.iter().zip(&n.joints).zip(hides) {
            let (at, x, y) = (base + q.at, m.f.word(p.at + 4)?, n.f.word(q.at + 4)?);
            for k in [0, 0x14, 0x18, 0x1C, 0x20, 0x24, 0x28, 0x2C, 0x30, 0x34, 0x3C] {
                self.take(at + k, p.at + k)?;
            }
            self.data[at as usize + 4..][..4].copy_from_slice(&(x & !RENDER_FLAGS | y & RENDER_FLAGS).to_be_bytes());
            if x & (JOBJ_PTCL | JOBJ_SPLINE) != 0 {
                self.take(at + 0x10, p.at + 0x10)?;
            } else if y & (JOBJ_PTCL | JOBJ_SPLINE) != 0 || hides {
                self.lead(at + 0x10, None);
            }
        }
        Ok(())
    }

    fn dat(self) -> Vec<u8> {
        let mut dat = DatBuilder::new();
        dat.data = self.data;
        self.ptrs.into_iter().for_each(|(at, to)| dat.put_ptr(at, to));
        self.names.iter().for_each(|(name, at)| dat.public(name, *at));
        // the look's last block, and an array in it, ends here too
        let end = dat.alloc(0, 4);
        dat.public("end", end);
        for to in self.starts.into_iter().chain([end]) {
            let at = dat.alloc(4, 4);
            dat.put_ptr(at, to);
        }
        dat.finish()
    }
}

/// The stage as an online match loads it: the disc's file, drawn as the look. `name`: the disc's ("GrPs.usd"). Err: what
/// the player is told.
pub fn join(name: &str, disc: &[u8], file: &[u8]) -> Result<Vec<u8>, Why> {
    let stem = name.split('.').next().unwrap_or(name);
    // Stadium's other shapes: nobody has played a changed one against the disc's yet
    if stem.len() == 5 && stem.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("GrPs")) {
        return if disc == file { Ok(file.to_vec()) } else { Err(UNKNOWN) };
    }
    joined(ROWS.iter().find(|row| stem.eq_ignore_ascii_case(row.stage)), disc, file)
}

/// Each model is the look's whole if the match cannot tell, else the look's meshes on the disc's joints.
fn joined(row: Option<&Row>, disc: &[u8], file: &[u8]) -> Result<Vec<u8>, Why> {
    let (a, b) = parse(disc).zip(parse(file)).ok_or(UNKNOWN)?;
    let mut own = Vec::new();
    loop {
        // each round counts from 0
        let (a, b) = (File::new(&a)?, File::new(&b)?);
        let (x, y) = a.root("map_head").zip(b.root("map_head")).ok_or(UNKNOWN)?;
        let mut files = Pair { a: &a, b: &b, row, seen: HashSet::new() };
        let (models, theirs) = files.both(x + 8, y + 8)?;
        own.resize(a.word(x + 0xC)? as usize, None);
        // a file whose ground moves where the disc's stands is a stage of its own: its platforms would be drawn where none are
        for k in (0..own.len().min(b.word(y + 0xC)? as usize) as u32).map(|k| 0x34 * k) {
            let real = a.tied(models + k)?;
            need(b.tied(theirs + k)?.iter().all(|joint| real.contains(joint)), PARTS)?;
        }
        let dat = Joined::new(&mut files, &own)?.dat();
        let arc = parse(&dat).ok_or(UNKNOWN)?;
        let whole = File::new(&arc)?;
        let mut both = Pair { a: &a, b: &whole, row, seen: HashSet::new() };
        let mut again = false;
        for k in 0..own.len() {
            let Err(why) = both.model(k as u32, x, x) else { continue };
            let tree = |m: &Model| m.joints.iter().map(|j| j.above).collect::<Vec<_>>();
            let same_tree = files.entries(models + 0x34 * k as u32, theirs + 0x34 * k as u32).is_ok_and(|(m, n)| tree(&m) == tree(&n));
            need(own[k].is_none() && same_tree, own[k].unwrap_or(why))?;
            (own[k], again) = (Some(why), true);
        }
        if !again {
            both.rest(x, x)?;
            need(!endless(&arc), UNKNOWN)?;
            need(dat.len() <= live_mods::limit("", disc.len()), BIG)?;
            need(melee_engine::archive::check_loadable(&dat, &[]).is_ok(), UNKNOWN)?;
            return Ok(dat);
        }
    }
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
    // the two languages differ only in their text, and that is the disc's
    let disc = ["usd", "dat"].iter().find_map(|end| disc(&format!("{stem}.{end}")));
    // the answer is for this file: a disc image can be changed
    let partner = melee_engine::skins_host::hex32(&melee_data::sysfiles::sha256(disc.as_deref().unwrap_or_default()));
    let mut cache = Cache::load(&path, STAGE_RULE);
    if let Some(e) = cache.entries.get(&key).filter(|e| e.slot == stem && e.partner == partner) {
        let why = [POINTS, PARTS, LENGTH, PARTICLES, DATA, BIG].into_iter().find(|why| *why == e.note);
        return Verdict { sha256, why: (!e.ok).then(|| why.unwrap_or(UNKNOWN)) };
    }
    let answer = disc.map(|disc| join(name, &disc, &data).map(drop));
    // no disc file to compare with is no answer, so it is not remembered
    if let Some(answer) = answer {
        let note = answer.err().unwrap_or_default().into();
        cache.entries.insert(key, Entry { ok: answer.is_ok(), note, slot: stem.into(), partner });
        cache.save(&path, STAGE_RULE);
    }
    Verdict { sha256, why: answer.unwrap_or(Err(UNKNOWN)).err() }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::nucleus::installed::tests::Tmp;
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
                ("track", 4, 1), ("track", 0xC, 6 << 24), ("picture", 8, 1), ("camera", 4, 1),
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

    /// Whether the look `edit` makes can have its own joints: none of what the match reads is different.
    fn answer(row: Option<&Row>, disc: &Stage, edit: impl Fn(&mut Stage)) -> Check {
        let mut s = disc.clone();
        edit(&mut s);
        let (disc, look) = (disc.dat(), s.dat());
        let arc = |dat| Archive { lax: true, ..Archive::parse(dat).unwrap() };
        let (a, b) = (arc(&disc), arc(&look));
        let (a, b) = (File::new(&a)?, File::new(&b)?);
        let (x, y) = (a.root("map_head").unwrap(), b.root("map_head").unwrap());
        let mut both = Pair { a: &a, b: &b, row, seen: HashSet::new() };
        (0..a.word(x + 0xC)?).try_for_each(|k| both.model(k, x, y))?;
        both.rest(x, y)
    }

    /// The same for the made-up stage without a row.
    fn after(edit: impl Fn(&mut Stage)) -> Check {
        answer(None, &Stage::new(), edit)
    }

    /// What an online match loads.
    fn online(row: Option<&Row>, disc: &Stage, edit: impl Fn(&mut Stage)) -> Result<Vec<u8>, Why> {
        let mut s = disc.clone();
        edit(&mut s);
        joined(row, &disc.dat(), &s.dat())
    }

    /// The names of `a` that do not lead to the same in `b`.
    fn differ(a: &[u8], b: &[u8]) -> Vec<String> {
        let (a, b) = (Archive::parse(a).unwrap(), Archive::parse(b).unwrap());
        let same = |r: &&(String, u32)| b.roots.iter().find(|q| q.0 == r.0).is_some_and(|q| same_graph(&a, r.1, &b, q.1));
        a.roots.iter().filter(|r| r.0.parse::<u32>().is_err() && r.0 != "end" && !same(r)).map(|r| r.0.clone()).collect()
    }

    #[test]
    fn what_is_drawn_is_the_looks() {
        type Edit = fn(&mut Stage);
        let cases: [(&str, Edit, &[&str]); 8] = [
            ("nothing", |_| (), &[]),
            ("a picture", |s| s.put("pixels", 0, 0xF00D), &["map_head"]),
            ("its keys", |s| s.put("glow keys", 0, 0xF00D), &["map_head"]),
            ("one more mesh", |s| s.lead("mesh", 4, "mesh 2"), &["map_head"]),
            ("the fog's values", |s| s.put("fog", 0xC, 0xF00D), &["map_head"]),
            ("a light", |s| s.put("lamp", 0xC, 0xF00D), &["map_head"]),
            ("the blocks in another order", |s| s.blocks.rotate_left(20), &[]),
            ("the magnifier's colour", |s| s.put("params", 0xB8, 0xF00D), &["grGroundParam"]),
        ];
        for (what, edit, drawn) in cases {
            let (disc, mut look) = (Stage::new(), Stage::new());
            edit(&mut look);
            let got = online(None, &disc, edit).unwrap();
            assert_eq!(differ(&disc.dat(), &got), drawn, "{what}: against the disc's");
            assert!(differ(&look.dat(), &got).iter().all(|n| n == "Wall_image_desc"), "{what}: against the look's");
        }
        assert_eq!(after(|s| s.names.retain(|n| n.0 != "Wall_image_desc")), Ok(()), "the name of a picture nobody asks for");
    }

    #[test]
    fn what_the_match_reads_is_the_discs() {
        let disc = Stage::new();
        for (block, at) in [
            ("vertices", 8), ("ids", 0), ("ids", 4), ("camera", 0x10), ("spline points", 0), ("params", 8), ("yakumono", 4), ("item", 0),
            ("article", 4), ("states", 8), ("item model", 4), ("item joint", 0x30), ("script", 4), ("script end", 0), ("particles", 0x10), ("particle pictures", 0x10),
            // where joints stand and how they move
            ("p1", 0x30), ("m1", 0x30), ("m2", 0x30), ("keys", 0), ("move", 4), ("loops", 0), ("record 1", 0x10), ("m1", 4),
        ] {
            let got = online(None, &disc, |s| s.put(block, at, 0x0100_0010));
            assert_eq!(got.map(|got| differ(&disc.dat(), &got)), Ok(vec![]), "{block}");
        }
        for (what, edit) in [
            ("no particles", (|s| s.names.retain(|n| !n.0.starts_with("map_t"))) as fn(&mut Stage)),
            ("a name the game does not know", |s| s.names.push(("extra", "script"))),
            ("points on a joint that is no model's first", |s| s.lead("points", 0, "p1")),
            ("no fog", |s| s.cut("models", 0x50)),
        ] {
            assert_eq!(online(None, &disc, edit).map(|got| differ(&disc.dat(), &got)), Ok(vec![]), "{what}");
        }
    }

    #[test]
    fn a_stage_whose_ground_moves_by_itself_is_no_look() {
        let tie = |joint: u32| move |s: &mut Stage| s.put("links", 4, joint << 16);
        let mut still = Stage::new();
        still.put("models", 0x58, 0);
        for row in [None, Some(&FREE)] {
            let get = |disc: &Stage, edit: &dyn Fn(&mut Stage)| online(row, disc, edit).map(drop);
            assert_eq!(get(&still, &|s| s.put("models", 0x58, 1)), Err(PARTS), "the disc's ground stands");
            assert_eq!(get(&Stage::new(), &tie(2)), Err(PARTS), "on another joint");
            assert_eq!(get(&Stage::new(), &tie(1)), Ok(()));
            assert_eq!(get(&Stage::new(), &|s| s.put("models", 0x58, 0)), Ok(()), "the disc's ground still moves");
        }
    }

    #[test]
    fn a_look_hangs_on_the_discs_joints() {
        let (disc, row) = (Stage::new(), Row { place: &[(1, 2)], ..FREE });
        let still = online(Some(&row), &disc, |s| s.put("pixels", 0, 0xF00D)).unwrap();
        let moved = |s: &mut Stage| {
            s.put("pixels", 0, 0xF00D);
            s.put("m0", 0x30, 5);
            s.lead("record 1", 8, "lasts");
        };
        assert_eq!(differ(&still, &online(Some(&row), &disc, moved).unwrap()), [""; 0]);
        assert_eq!(answer(Some(&row), &disc, |s| s.cut("m1", 0xC)), Err(PARTS), "fewer joints");
        // hidden in the look, but not on the disc: at a scale of 0, or without the track that shows it
        let mut disc = disc;
        for (joint, k) in ["m0", "m1", "m2"].into_iter().flat_map(|j| [0x20, 0x24, 0x28].map(|k| (j, k))) {
            disc.put(joint, k, f32::to_bits(1.0));
        }
        disc.put("m0", 4, JOBJ_HIDDEN);
        disc.add("shows", 0x10);
        disc.add("shows track", 0x14);
        disc.put("shows track", 4, 1);
        disc.put("shows track", 0xC, 12 << 24);
        disc.lead("shows track", 0x10, "keys");
        disc.lead("records", 8, "shows");
        disc.lead("shows", 8, "shows track");
        let has_mesh = |edit: &dyn Fn(&mut Stage)| {
            let dat = online(Some(&row), &disc, |s| {
                s.put("m2", 0x30, 5);
                edit(s)
            })
            .unwrap();
            let arc = Archive { lax: true, ..Archive::parse(&dat).unwrap() };
            let file = File::new(&arc).unwrap();
            let model = file.ptr(file.root("map_head").unwrap() + 8).unwrap().unwrap() + 0x34;
            let joint = Model::entry(&file, model, 0).unwrap().joints[0].at;
            file.ptr(joint + 0x10).unwrap().is_some()
        };
        assert_eq!([has_mesh(&|_| ()), has_mesh(&|s| s.put("m0", 0x24, 0)), has_mesh(&|s| s.cut("records", 8))], [true, false, false]);
    }

    #[test]
    fn an_item_is_drawn_as_the_looks_if_its_joints_do_the_same() {
        let disc = Stage::new();
        let drawn = |s: &mut Stage| s.lead("item joint", 0x10, "mesh");
        let mut look = disc.clone();
        drawn(&mut look);
        let got = online(None, &disc, drawn).unwrap();
        assert_eq!((differ(&disc.dat(), &got), differ(&look.dat(), &got)), (vec!["itemdata".to_string()], vec![]));
        let moved = |s: &mut Stage| {
            drawn(s);
            s.put("item joint", 0x30, 5);
        };
        assert_eq!(differ(&disc.dat(), &online(None, &disc, moved).unwrap()), [""; 0]);
        // its joint is one of the stage's too, which is moved to where the disc has that one
        let mut disc = disc;
        disc.put("m2", 0x30, 5);
        let shared = |s: &mut Stage| {
            s.put("m2", 0x30, 0);
            s.lead("item model", 0, "m2");
        };
        assert_eq!(answer(None, &disc, shared), Err(PARTS));
    }

    /// The engine reads a set's records up to the next name.
    #[test]
    fn no_array_runs_on_into_the_other_file_or_past_the_look() {
        let (disc, look) = (Stage::new().dat(), Stage::new().dat());
        let joined = online(None, &Stage::new(), |_| ()).unwrap();
        let (disc, look, joined) = (Archive::parse(&disc).unwrap(), Archive::parse(&look).unwrap(), Archive::parse(&joined).unwrap());
        let base = (disc.data.len() as u32).next_multiple_of(0x20);
        let end = base + look.data.len() as u32;
        let named = |at: u32| joined.roots.iter().any(|r| r.1 == at);
        assert!(named(base) && named(end) && look.roots.iter().all(|r| named(base + r.1)));
        assert!((end..joined.data.len() as u32).step_by(4).all(|at| joined.relocs.contains(&at)));
    }

    #[test]
    fn a_joined_file_that_is_too_big_is_refused() {
        let more = |n: usize| online(None, &Stage::new(), move |s| s.resize("pixels", n)).map(drop);
        assert_eq!([more(1 << 20), more(4 << 20)], [Ok(()), Err(BIG)]);
    }

    #[test]
    fn stadiums_other_shapes_are_the_discs() {
        let (disc, mut look) = (Stage::new().dat(), Stage::new());
        look.put("pixels", 0, 0xF00D);
        assert_eq!([("GrPs1.dat", &disc), ("GrPs4.dat", &look.dat()), ("GrXx.dat", &look.dat())].map(|(n, f)| join(n, &disc, f).map(drop)), [Ok(()), Err(UNKNOWN), Ok(())]);
    }

    #[test]
    fn two_models_with_the_same_joint_fail() {
        assert_eq!(after(|s| s.lead("models", 0x34, "p0")), Err(PARTS));
        let mut disc = Stage::new();
        disc.lead("m0", 8, "m1");
        disc.cut("m1", 0xC);
        disc.put("models", 0x58, 0);
        assert_eq!(answer(Some(&FREE), &disc, |s| s.lead("models", 0x34, "p0")), Err(POINTS));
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
        // the code names them
        let named = Row { place: &[(1, 2)], lights: 1, ..FREE };
        assert_eq!(answer(Some(&named), &disc, no_joint), Err(PARTS));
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
            s.resize("mesh anims", 12);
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
                s.resize("anims", 12);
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
            ("an empty place inside a table of sets", Some(&FREE), |s| {
                s.cut("models", 0x38);
                s.resize("mesh anims", 16);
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
            ("an item with fewer states", None, |s| s.resize("states", 0x20), |s| s.inner = Some(("states", 0x10)), DATA),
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
        assert_eq!(online(None, &Stage::new(), cut), Err(UNKNOWN), "one with more pictures than the file");
    }

    /// What a whole file counts, and whether the game can finish it.
    fn counts(dat: &[u8]) -> ([usize; 5], bool) {
        let arc = parse(dat).unwrap();
        let f = File::new(&arc).unwrap();
        let fine = ends(&f).is_ok();
        (f.counts.clone().map(Cell::into_inner), fine)
    }

    /// The most `edit` can add to a sum: each one more counts as much as the second.
    fn most(what: Count, edit: &dyn Fn(&mut Stage, usize)) -> usize {
        let of = |n| {
            let mut s = Stage::new();
            edit(&mut s, n);
            counts(&s.dat()).0[what as usize]
        };
        1 + (MOST[what as usize] - of(1)) / (of(2) - of(1))
    }

    /// Offline and at an install only this is refused: lists that run in a circle, more than the game could finish in
    /// time or on its stack, and what cannot be read.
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
        assert!(!runs_on(&|_| ()) && runs_on(&|s| s.lead("m2", 0, "class")));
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
        for (last, size, next, most) in [("m2", 0x40, 0xC, MAX_JOINTS - 3), ("m2", 0x40, 8, MAX_DEPTH - 2), ("mesh", 0x10, 4, MAX_LIST - 1), ("picture", 0x5C, 4, MAX_LIST - 1), ("track", 0x14, 0, MAX_LIST - 1)] {
            assert!(!runs_on(&|s| drop(chain(s, last, size, next, most))) && runs_on(&|s| drop(chain(s, last, size, next, most + 1))), "{last}");
            assert_eq!(online(Some(&FREE), &Stage::new(), |s| drop(chain(s, last, size, next, most + 1))), Err(UNKNOWN), "{last}, joined");
        }
        assert!(runs_on(&|s| drop(chain(s, "mesh", 0x10, 4, crate::cosmetics::MAX_OBJS + 1))), "more meshes than are looked at");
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
            chain(s, "mesh", 0x10, 4, MOST[Things as usize] / 10);
            chain(s, "m2", 0x40, 8, 10).into_iter().for_each(|joint| s.lead(joint, 0x10, "mesh"));
        }));
    }

    /// The game numbers a material's pictures itself.
    #[test]
    fn pictures_have_the_games_numbers() {
        use melee_runtime::tu::{state::Dat, tobj};
        let same = |flags: &[u32]| {
            let mut body = vec![0; 4 + 0x5C * flags.len()];
            for (i, f) in flags.iter().enumerate() {
                let at = 4 + 0x5C * i;
                let next = if i + 1 < flags.len() { at as u32 + 0x5C } else { 0 };
                for (k, v) in [(4, next), (8, 77), (0x40, *f)] {
                    body[at + k..][..4].copy_from_slice(&v.to_be_bytes());
                }
            }
            let mut list = tobj::load_desc_list(&Dat(&body), Some(4));
            tobj::assign_resources(&mut list);
            assert_eq!(numbers(flags), list.iter().map(|t| t.id).collect::<Vec<_>>(), "{flags:x?}");
        };
        const KINDS: [u32; 5] = [0, 1, 4, 1 << 24, 1 << 24 | 4];
        for n in 0..5u32.pow(4) {
            let flags = [n % 5, n / 5 % 5, n / 25 % 5, n / 125].map(|k| KINDS[k as usize]);
            (1..=4).for_each(|len| same(&flags[..len]));
            // more than there is room for
            same(&[&flags[..], &[0; 8]].concat());
        }
        for kind in [4, 1 << 24] {
            assert_eq!(after(|s| s.put("picture", 0x40, kind)), Err(UNKNOWN), "a toon or bump picture with an animation");
        }
        // another number in the file changes nothing, and the animation for the game's number is the one that is read
        assert_eq!(after(|s| s.put("picture", 8, 5)), Ok(()));
        let mut s = Stage::new();
        s.add("other anim", 0x18);
        s.add("other", 0x10);
        s.lead("picture anim", 0, "other anim");
        s.lead("other anim", 8, "other");
        s.put("other anim", 4, 5);
        assert!(counts(&s.dat()).1);
        s.add("circle", 0x14);
        s.lead("other", 8, "circle");
        s.lead("circle", 0, "circle");
        assert!(!counts(&s.dat()).1, "one that no picture has a number for");
    }

    /// The table of sets goes on to its first empty place, whatever else leads into it.
    #[test]
    fn a_set_behind_another_start_is_read() {
        let mut s = Stage::new();
        s.resize("anims", 12);
        for (name, size) in [("hidden", 0x14), ("hidden anim", 0x10), ("circle", 0x14)] {
            s.add(name, size);
        }
        s.lead("anims", 4, "hidden");
        s.lead("hidden", 8, "hidden anim");
        s.lead("hidden anim", 8, "circle");
        s.inner = Some(("anims", 4));
        assert!(counts(&s.dat()).1);
        s.lead("circle", 0, "circle");
        assert!(!counts(&s.dat()).1);
        let long = |n: usize| {
            let mut s = Stage::new();
            s.resize("anims", 4 * (n + 1));
            (0..n).for_each(|k| s.lead("anims", 4 * k, "records"));
            counts(&s.dat()).1
        };
        assert_eq!([long(MAX_SETS), long(MAX_SETS + 1)], [true, false]);
    }

    /// The check itself ends too: what many entries name counts for each of them, and an item has as many states as the
    /// engine reads.
    #[test]
    fn the_check_ends() {
        let mut s = Stage::new();
        s.resize("states", 0x10 * 1000);
        let dat = s.dat();
        let arc = parse(&dat).unwrap();
        let f = File::new(&arc).unwrap();
        let article = f.ptr(f.ptr(f.root("itemdata").unwrap()).unwrap().unwrap() + 4).unwrap().unwrap();
        assert_eq!(Model::item(&f, article, 1000).unwrap().loops.len(), *STATE_LIST.end());
        // the same item a thousand times, with 32 states and 61 joints more
        let item = s.ptrs.iter().find(|p| p.0 == "items" && p.1 == 0).unwrap().2;
        let mut last = s.ptrs.iter().find(|p| p.0 == "item model" && p.1 == 0).unwrap().2;
        for i in 0..61 {
            let next = &*Box::leak(format!("more {i}").into_boxed_str());
            s.add(next, 0x40);
            s.lead(last, 0xC, next);
            last = next;
        }
        assert!(counts(&s.dat()).1);
        s.resize("items", 4 * 1001);
        (0..1000).for_each(|i| s.lead("items", 4 * i, item));
        let (counts, fine) = counts(&s.dat());
        assert!(!fine && counts[Steps as usize] < 2 * MOST[Steps as usize]);
        // a whole archive, but for its size
        let mut big = vec![0; MAX_FILE + 1];
        for (at, n) in [(0, big.len()), (4, 0x20)] {
            big[at..at + 4].copy_from_slice(&(n as u32).to_be_bytes());
        }
        assert!(Archive::parse(&big).is_ok() && parse(&big).is_none());
    }

    /// Each count and size at its limit and one above it.
    #[test]
    fn every_count_has_a_limit() {
        type Edit<'a> = &'a dyn Fn(&mut Stage, usize);
        let attrs: Edit = &|s, n| {
            s.add("attrs", 0x18 * (n + 1));
            s.put("attrs", 0x18 * n, 0xFF);
            s.lead("polygons", 8, "attrs");
        };
        // one polygon with as much as it can say, one with half of that, and the rest
        let display: Edit = &|s, n| {
            for (last, next, len) in [("polygons", "polygons 2", 0x8000), ("polygons 2", "polygons 3", n)] {
                s.add(next, 0x18);
                s.lead(last, 4, next);
                s.put(next, 0xC, len as u32);
            }
            s.put("polygons", 0xC, 0xFFFF);
        };
        let keys: Edit = &|s, n| {
            s.resize("glow keys", MOST[Bytes as usize] / 2 + 50);
            s.add("glow 2", 0x14);
            s.lead("glow", 0, "glow 2");
            s.lead("glow 2", 0x10, "glow keys");
            s.put("glow", 4, (MOST[Bytes as usize] / 2) as u32);
            s.put("glow 2", 4, n as u32);
        };
        let weights: Edit = &|s, n| {
            // one list with `n` - 1 weights: the list counts too
            s.add("lists", 8);
            s.add("weights", 8 * n);
            s.lead("polygons", 0x14, "lists");
            s.lead("lists", 0, "weights");
            s.put("polygons", 0xC, 0x2000_0000);
            (0..n - 1).for_each(|k| s.ptrs.push(("weights", 8 * k, "m0")));
        };
        let shapes = |at: usize| {
            move |s: &mut Stage, n: usize| {
                s.add("shapes", 0x1C);
                s.lead("polygons", 0x14, "shapes");
                s.put("polygons", 0xC, 0x1000_0000);
                s.put("shapes", at, n as u32);
            }
        };
        let pixels: Edit = &|s, n| {
            s.add("image 2", 0x18);
            s.add("picture 2", 0x5C);
            s.lead("picture", 4, "picture 2");
            s.lead("picture 2", 0x4C, "image 2");
            s.put("image", 4, 0x1FFF_2000);
            s.put("image 2", 4, 0x2000 << 16 | n as u32);
        };
        let changes: Edit = &|s, n| {
            s.add("table", 4 * n);
            s.put("picture anim", 0x14, (n as u32) << 16);
            s.lead("picture anim", 0xC, "table");
        };
        let palettes: Edit = &|s, n| s.put("picture anim", 0x14, n as u32);
        let lights: Edit = &|s, n| {
            s.resize("lights", 4 * (n + 1));
            (0..n).for_each(|k| s.lead("lights", 4 * k, "light"));
        };
        let spline: Edit = &|s, n| {
            s.put("m2", 4, JOBJ_SPLINE);
            s.lead("m2", 0x10, "spline");
            s.put("spline", 0, n as u32);
        };
        let shadows: Edit = &|s, n| s.put("models", 0x64, n as u32);
        let sum = |what, edit: Edit| most(what, edit);
        let cases: [(&str, Edit, usize); 13] = [
            ("lights", lights, MAX_LIGHTS), ("points of a spline", spline, sum(Things, spline)),
            ("vertex attributes", attrs, MAX_ATTRS), ("points", &shapes(4), MAX_SHAPED), ("normals", &shapes(0x10), MAX_SHAPED / 3), ("shadows", shadows, 0),
            ("shapes", &shapes(0), sum(Things, &shapes(0))), ("display lists", display, sum(Bytes, display)), ("keys", keys, sum(Bytes, keys)),
            ("weights", weights, sum(Weights, weights)), ("pixels", pixels, 1), ("pictures to change to", changes, sum(Things, changes)),
            ("palettes to change to", palettes, sum(Things, palettes)),
        ];
        for (what, edit, most) in cases {
            for (n, over) in [(most, false), (most + 1, true)] {
                let mut s = Stage::new();
                edit(&mut s, n);
                // one shadow is fine, but it has to be there
                let n = if what == "shadows" && over { edit(&mut s, 2); 2 } else { n };
                assert_eq!(endless(&parse(&s.dat()).unwrap()), over, "{what}: {n}");
                assert!(!over || online(Some(&FREE), &Stage::new(), |s| edit(s, n)) == Err(UNKNOWN), "{what}: {n}, joined");
            }
        }
        // what cannot be read, and what ends the game
        let runs_on = |change: &dyn Fn(&mut Stage)| {
            let mut s = Stage::new();
            change(&mut s);
            endless(&parse(&s.dat()).unwrap())
        };
        assert!(runs_on(&|s| s.put("glow", 4, 1 << 20)), "keys past the end");
        assert!(runs_on(&|s| s.lead("m1", 0x3C, "keys")), "a joint with a constraint");
        for (block, at) in [("head", 4), ("head", 0x14), ("head", 0x1C), ("head", 0x24), ("head", 0x2C), ("points", 8), ("models", 0x58)] {
            let long = |s: &mut Stage| s.put(block, at, MOST[Steps as usize] as u32);
            assert!(runs_on(&long), "{block} {at:#x}");
            // the rest is the disc's there
            assert!(at < 0x1C || block != "head" || online(Some(&FREE), &Stage::new(), long) == Err(UNKNOWN), "{at:#x}, joined");
        }
        assert!(runs_on(&|s| {
            s.put("m1", 4, JOBJ_PTCL);
            s.lead("m1", 0x10, "links");
            s.lead("links", 0, "links");
        }), "a joint's particles in a circle");
        for kind in [0x3000_0000, 0x1000_0000] {
            assert!(runs_on(&|s| s.put("polygons", 0xC, kind)), "a polygon of kind {kind:#x} with nothing behind it");
        }
        assert!(runs_on(&|s| s.put("material", 4, 0x2000_0000)), "a material the game stops at");
        for place in ["lamp place", "camera place"] {
            assert!(runs_on(&|s| {
                s.add("camera place", 0x14);
                s.lead("camera", 0x18, "camera place");
                s.lead(place, 0x10, "keys");
            }), "{place} with a constraint");
        }
        // the collision: points, lines, joints, and the parts of the lines
        for (at, most) in [(4, 2048), (0xC, 1536), (0x28, 0)] {
            assert_eq!([0, 1].map(|more| runs_on(&|s| s.put("coll", at, most + more))), [false, true], "collision {at:#x}");
        }
        for k in 0..5 {
            let part = |first: u32, n: u32| runs_on(&|s| {
                s.put("coll", 0xC, 100);
                s.put("coll", 0x10 + 4 * k, first << 16 | n);
            });
            assert_eq!([part(60, 40), part(60, 41), part(0xFFFF, 1)], [false, true, true], "lines of kind {k}");
        }
        let joint = |at: usize, v: u32| runs_on(&|s| {
            s.add("coll joint", 0x28);
            s.lead("coll", 0x24, "coll joint");
            s.put("coll", 0x28, 1);
            s.put("coll", 4, 10);
            s.put("coll joint", at, v);
        });
        assert_eq!([joint(0x24, 10), joint(0x24, 11), joint(0, 1)], [false, true, true], "a joint's points and lines");
        assert!(parse(&{
            let mut s = Stage::new();
            s.names.push(("map_head", "class"));
            s.dat()
        }).is_none(), "two of the same name: the game takes the last one");
        // names, for the game's own reader too
        for (n, over) in [(melee_runtime::dat::MAX_NAMES as usize, false), (melee_runtime::dat::MAX_NAMES as usize + 1, true)] {
            let mut s = Stage::new();
            (s.names.len()..n).for_each(|i| s.names.push((Box::leak(format!("more {i}").into_boxed_str()), "class")));
            assert_eq!([parse(&s.dat()).is_none(), melee_runtime::dat::DatArchive::parse(&s.dat()).is_err()], [over; 2], "{n} names");
        }
        assert!(runs_on(&|s| {
            s.add("long", 0x200);
            (0..0x1F8).step_by(4).for_each(|k| s.put("long", k, 0x6161_6161));
            s.lead("m2", 0, "long");
        }), "a class name that is too long");
    }

    #[test]
    fn unknown_content_fails() {
        for list in ["mesh", "polygons", "picture"] {
            assert_eq!(answer(Some(&FREE), &Stage::new(), |s| s.lead(list, 4, list)), Err(UNKNOWN), "{list} in a circle");
            assert_eq!(online(Some(&FREE), &Stage::new(), |s| s.lead(list, 4, list)), Err(UNKNOWN), "{list} in a circle, joined");
        }
        assert_eq!(online(None, &Stage::new(), |s| s.lead("m1", 0xC, "m1")), Err(UNKNOWN), "joints in a circle");
        for (at, to) in [(0x3C, "keys"), (0, "class")] {
            assert_eq!(answer(Some(&FREE), &Stage::new(), |s| s.lead("m2", at, to)), Err(UNKNOWN), "a joint with a {to}");
        }
        let materials = |s: &mut Stage| {
            s.put("head", 0x2C, i32::MAX as u32);
            s.lead("head", 0x28, "image");
        };
        assert_eq!(online(Some(&FREE), &Stage::new(), materials), Err(UNKNOWN), "more materials than the engine can hold");
        let (disc, whole) = (Stage::new().dat(), Stage::new().dat());
        for n in 0..whole.len() {
            assert_eq!(joined(None, &disc, &whole[..n]), Err(UNKNOWN), "cut off at {n:#x}");
        }
        // every pointer in turn leads outside the file, and to its last bytes, where only a picture could be
        let n = u32::from_be_bytes(whole[4..8].try_into().unwrap());
        let relocs = 0x20 + n as usize;
        for i in 0..Stage::new().ptrs.len() {
            let at = 0x20 + u32::from_be_bytes(whole[relocs + 4 * i..][..4].try_into().unwrap()) as usize;
            for to in [u32::MAX, n, n - 2] {
                let mut file = whole.clone();
                file[at..at + 4].copy_from_slice(&to.to_be_bytes());
                let answer = joined(None, &disc, &file);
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
        moved.lead("m2", 0xC, "p1");
        let moved = moved.dat();
        assert_eq!([ask(&disc, &disc), ask(&moved, &disc)], [None, Some(PARTS)]);
        // other notes in the cache show that it is asked
        let mut cache = Cache::load(&kept, STAGE_RULE);
        cache.entries.values_mut().for_each(|e| (e.ok, e.note) = (false, LENGTH.into()));
        cache.save(&kept, STAGE_RULE);
        assert_eq!([ask(&disc, &disc), ask(&moved, &disc)], [Some(LENGTH); 2]);
        assert_eq!([ask(&disc, &moved), ask(&moved, &moved)], [Some(PARTS), None], "another disc");
        cache.save(&kept, STAGE_RULE + 1);
        assert_eq!(ask(&disc, &disc), None, "another rule");
        // no disc: no answer, and none to remember
        std::fs::remove_file(&kept).unwrap();
        assert_eq!(verdict(&mods.0, "GrXx.dat", &file, &mut |_| None).why, Some(UNKNOWN));
        assert!(!kept.exists());
    }

    /// Those of the 48 skins of `real_stages` that are refused: the post and its file.
    const REFUSED: [&str; 3] = ["17095_15111", "17111_15404", "17205_15616"];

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
            let (counts, fine) = counts(&data);
            println!("{name} counts {counts:?}");
            assert!(fine, "{name}");
            if let Err(why) = join(name, &data, &data) {
                refused.push(format!("{name}: {why}"));
            }
        }
        println!("{} files of the disc, refused: {refused:#?}", names.len());
        assert!(!names.is_empty() && refused.is_empty());
        let (mods, mut skins) = (Tmp::new("real-stages"), Vec::new());
        for skin in std::fs::read_dir(std::env::var("MELEE_SKIN_CORPUS").unwrap()).unwrap().flatten().map(|e| e.path()) {
            let name = skin.file_name().unwrap().to_string_lossy();
            let v = verdict(&mods.0, &format!("{}.dat", name.split('_').next().unwrap()), &skin, &mut |n| disc.read(n).ok());
            let (counts, fine) = counts(&std::fs::read(&skin).unwrap());
            println!("{name} {}{}\n{name} counts {counts:?}", v.why.unwrap_or("ok"), if fine { "" } else { ", refused offline" });
            // "GrPs_12953_7417.bin": the stage, the post and its file on Nucleus
            skins.push((name.split_once('_').unwrap().1.trim_end_matches(".bin").to_string(), v.why.is_none()));
        }
        skins.sort();
        let refused: Vec<_> = skins.iter().filter(|s| !s.1).map(|s| s.0.as_str()).collect();
        assert_eq!((skins.len(), refused), (48, REFUSED.to_vec()));
    }
}
