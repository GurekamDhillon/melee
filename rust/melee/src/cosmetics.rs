//! Cosmetics: costume skins (a replacement `Pl<Xx><Yy>.dat` for one costume slot) picked per slot and mounted over the
//! disc, after the gdmods (a skin wins its slot).
//!
//! * Catalog: `cosmetics_dir=` in settings.cfg / `MELEE_COSMETICS_DIR`, else `Cosmetics/` beside the executable.
//!   `Cosmetics/skins/<slot>/<name>.dat`, `<slot>` the lowercased costume file stem (`plfxnr`). `melee cosmetics
//!   import FILE [--slot PlFxNr.dat] [--name N] [--kind csp|stock] [--skin NAME]` takes a costume .dat / .usd, a mod
//!   ZIP, a Nucleus vault ZIP or a portrait / stock icon PNG (cosmetics_import.rs); `list`, `select SLOT NAME|none`,
//!   `portrait SLOT on|off`, `check`.
//! * Choice: `skin_<slot>=<name>` in settings.cfg (`skin_plfxnr=green`), written by the settings overlay or `select`.
//! * Sim safety (the rule: no setting may change a hash). A costume file is a model, but the fighter's skeleton comes
//!   from it: the bones drive the ECB, the hurt bubbles and every bone-relative hitbox. So a skin is mounted only when
//!   every `*_joint` tree equals the vanilla costume's: same shape, same transform-relevant flags, bit-identical rest
//!   pose (rotation, scale, translation), same constraints (RObj) and class names, in a sound archive (rule 4, below).
//!   Meshes, textures and material / shape animations may differ freely. A skin that fails is never mounted (offline
//!   or online), and the reason is logged and shown in the overlay. With that rule a skin is a local choice: netplay
//!   peers need not agree on skins (nothing of it enters the handshake).
//! * Live: offline (no rollback session), a changed choice applies to the next match (the slot's cached file is
//!   dropped from the disc and the overlay asked again). Under a rollback session the choices are fixed at boot.
//!
//! Reference (behaviour only, nothing copied): Hero's melee-unlocked `port/runtime/host/cosmetic_mods.cpp` (catalog,
//! per-slot choice, "joints match / rest pose differs" online verdict). The importers and pictures: cosmetics_import.rs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The catalog directory.
pub fn dir() -> PathBuf {
    if let Some(d) = crate::cfg::text("cosmetics_dir") {
        return PathBuf::from(d);
    }
    if let Some(d) = std::env::var_os("MELEE_COSMETICS_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("Cosmetics"))).unwrap_or_else(|| PathBuf::from("Cosmetics"))
}

/// `PlFxNr.dat` -> `plfxnr`; None for a name that is not a costume slot (`Pl` + 2-letter fighter + 2-letter colour).
pub fn slot_of(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (stem, ext) = base.rsplit_once('.')?;
    if !ext.eq_ignore_ascii_case("dat") || stem.len() != 6 || !stem[..2].eq_ignore_ascii_case("pl") || !stem.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(stem.to_ascii_lowercase())
}

/// The disc file name of a slot (`plfxnr` -> `PlFxNr.dat`).
pub fn slot_file(slot: &str) -> String {
    let b = slot.as_bytes();
    let up = |c: u8| (c as char).to_ascii_uppercase();
    let lo = |c: u8| (c as char).to_ascii_lowercase();
    if b.len() != 6 {
        return format!("{slot}.dat");
    }
    format!("Pl{}{}{}{}.dat", up(b[2]), lo(b[3]), up(b[4]), lo(b[5]))
}

fn be32(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o + 4).map(|s| u32::from_be_bytes(s.try_into().unwrap()))
}

// ---- the skeleton judge (rule 4, Dec 13: skins-judge-v4) ----
//
// What the sim reads from a costume archive: every `*_joint` tree (shape, transform flags, rest pose, class names) and
// the joints' reference objects (RObj constraints: IK hints, limits, joint references). Meshes, materials, textures,
// envelope matrices and `*_matanim_joint` / `*_shapeanim_joint` trees only draw. The judge compares the skin's sim
// part with the vanilla costume's, structure by structure, and fails closed on anything it cannot read: a header or
// table out of bounds, a relocation site or target outside the data, a non-zero pointer word the relocation table does
// not list (among the words it reads: the joints', constraints' and draw-object links), an external symbol, a
// constraint kind it cannot compare, or two sim structures that share memory where the costume's do not.

/// HSD_JObj flags a skin may change freely: they only change how the model draws. Lighting (0x80), texgen (0x100),
/// specular (1 << 16), OPA / XLU / TEXEDGE (1 << 18..20) and their ROOT_ forms (1 << 28..30), and, since skins
/// everywhere's rule 2 (Dec 12, Melee Unlocked's kVisualFlags, port/runtime/host/cosmetic_mods.cpp:1539-1546), 0x1
/// SKELETON, 0x2 SKELETON_ROOT, 0x4 ENVELOPE_MODEL: how the mesh is skinned for drawing (the envelope matrices
/// displayfunc builds for the draw; the joints' own world matrices, which the hurtboxes and bone-relative hitboxes
/// read, do not use them). Model tools rewrite them on export.
///
/// Not here since rule 4: 0x10 HIDDEN and 0x40 MTX_DIRTY must equal the costume's (the dirty bit is a runtime bit the
/// file can preset; HIDDEN is read by game code, not only the draw), and 0x20 PTCL is refused outright (the joint's
/// 0x10 word is then a particle list, not meshes). 0x8 CLASSICAL_SCALE (exempt on every joint until rule 4): see
/// [`classical_scale_free`].
/// Everything else (billboard modes, quaternion, user / independent matrices, spline, instance, IK joint kinds...)
/// shapes the bone matrices and must match, and so must the rest pose, bit for bit (unlike Melee Unlocked, no
/// tolerance: a peer without the skin computes the hurtboxes from the vanilla floats).
pub(crate) const RENDER_FLAGS: u32 = 1 << 0 | 1 << 1 | 1 << 2 | 1 << 7 | 1 << 8 | 1 << 16 | 1 << 18 | 1 << 19 | 1 << 20 | 1 << 28 | 1 << 29 | 1 << 30;
pub(crate) const JOBJ_CLASSICAL_SCALE: u32 = 1 << 3;
pub(crate) const JOBJ_PTCL: u32 = 1 << 5;
pub(crate) const JOBJ_SPLINE: u32 = 1 << 14;

/// Whether a joint's 0x8 CLASSICAL_SCALE bit may differ from the costume's (MEP-1's rule, since rule 4). The bit picks
/// the scale a joint hands its children (melee_runtime::jobj::make_matrix_local): a classical joint passes its
/// parent's on, any other its own times the parent's. While a non-root joint's scale is exactly 1 the children's
/// matrices come out bit-identical on the Euler path (HSD_MtxSRT multiplies by 1.0; the quaternion flag must match
/// anyway), so there the bit is a model tool's (HSDraw clears it on every joint). Any other rest scale changes every
/// descendant's matrix, and the root joint's scale is the fighter's model scale (times a Mushroom's) at run time:
/// there it must match. Not covered by that argument: a non-root joint an animation scale track or game code scales at
/// run time. The skins-judge-v4 proof: the root bit cleared on Mario and DK diverged at frame 92 of a Mushroom
/// replay (a vanilla-bytes control did not); the bit cleared on every unit-scale non-root joint (as HSDraw exports
/// do) did not, through Super and Poison Mushrooms.
pub(crate) fn classical_scale_free(root: bool, scale: &[u32]) -> bool {
    !root && scale.iter().all(|&w| w == 1f32.to_bits())
}

/// HSD_RObjDesc: `{next, flags, u}`; the type is `flags & 0x7000_0000` (melee_runtime::robj).
const ROBJ_SIZE: u32 = 0xC;
const ROBJ_TYPE_MASK: u32 = 0x7000_0000;
const REFTYPE_JOBJ: u32 = 0x1000_0000;
const REFTYPE_LIMIT: u32 = 0x2000_0000;
const REFTYPE_IKHINT: u32 = 0x4000_0000;
/// HSD_IKHintDesc: `{bone_length, rotate_x}`.
const IKHINT_SIZE: u32 = 8;
const JOINT_SIZE: u32 = 0x40;
/// The most joints / constraints / draw objects one archive may hold (a cycle or a runaway chain stops here).
pub(crate) const MAX_OBJS: usize = 1 << 16;

/// A parsed HSD archive, its tables checked: the header sizes add up to the file, every relocation site is an aligned
/// word inside the data whose pointer lands inside the data, and every root / extern entry and name is in bounds.
pub(crate) struct Archive<'a> {
    pub data: &'a [u8],
    pub relocs: std::collections::HashSet<u32>,
    pub roots: Vec<(String, u32)>,
    pub externs: Vec<(String, u32)>,
    /// A pointer word the relocation table does not list is NULL, as in the engine (`gcdecode.rs`); else an error.
    pub lax: bool,
}

impl<'a> Archive<'a> {
    pub fn parse(dat: &'a [u8]) -> Result<Archive<'a>, String> {
        let h = |k: usize| be32(dat, k * 4).map(|v| v as usize).ok_or("too short for a DAT header");
        let (file, data, nrel, nroot, nref) = (h(0)?, h(1)?, h(2)?, h(3)?, h(4)?);
        if file != dat.len() || dat.len() < 0x20 || data > dat.len() - 0x20 {
            return Err(format!("not an HSD archive (header size {file:#x}, file {:#x})", dat.len()));
        }
        let rel = 0x20 + data;
        let roots = nrel.checked_mul(4).and_then(|n| n.checked_add(rel)).filter(|&e| e <= dat.len()).ok_or("relocation table past the end")?;
        let strings = nroot.checked_add(nref).and_then(|n| n.checked_mul(8)).and_then(|n| n.checked_add(roots)).filter(|&e| e <= dat.len()).ok_or("root table past the end")?;
        let body = &dat[0x20..rel];
        let mut relocs = std::collections::HashSet::with_capacity(nrel);
        for i in 0..nrel {
            let at = be32(dat, rel + i * 4).unwrap_or(u32::MAX);
            let to = be32(body, at as usize).unwrap_or(u32::MAX);
            if at % 4 != 0 || to as usize >= body.len() {
                return Err(format!("relocation {i} (site {at:#x}, target {to:#x}) is outside the data"));
            }
            relocs.insert(at);
        }
        // names can overlap, and each is copied: together they are not longer than the file
        let mut room = dat.len();
        let mut name = |no: u32| -> Result<String, String> {
            let s = strings.checked_add(no as usize).and_then(|o| dat.get(o..)).ok_or("a symbol name past the end")?;
            let n = s.iter().take(room).position(|&c| c == 0).ok_or("an unterminated symbol name, or names longer than the file")?;
            room -= n + 1;
            Ok(String::from_utf8_lossy(&s[..n]).into_owned())
        };
        let mut entry = |i: usize| -> Result<(String, u32), String> {
            let (off, no) = (be32(dat, roots + i * 8).unwrap_or(u32::MAX), be32(dat, roots + i * 8 + 4).unwrap_or(u32::MAX));
            if off as usize >= body.len() {
                return Err(format!("symbol {i} at {off:#x} is outside the data"));
            }
            Ok((name(no)?, off))
        };
        let roots_v = (0..nroot).map(&mut entry).collect::<Result<Vec<_>, _>>()?;
        let externs = (nroot..nroot + nref).map(entry).collect::<Result<Vec<_>, _>>()?;
        Ok(Archive { data: body, relocs, roots: roots_v, externs, lax: false })
    }

    pub fn word(&self, at: u32) -> Result<u32, String> {
        be32(self.data, at as usize).ok_or_else(|| format!("a read at {at:#x} past the data"))
    }

    /// The pointer stored at `at`: Some(target) when the relocation table lists the site (a listed 0 is the data's
    /// first byte, as the loader relocates it), None for a zero word it does not list; any other word: see `lax`.
    pub fn ptr(&self, at: u32) -> Result<Option<u32>, String> {
        let v = self.word(at)?;
        if self.relocs.contains(&at) {
            Ok(Some(v))
        } else if v == 0 || self.lax {
            Ok(None)
        } else {
            Err(format!("the word at {at:#x} is a pointer the relocation table does not list"))
        }
    }

    /// Where something starts: the places pointers and symbols lead to, and the end.
    pub fn bounds(&self) -> melee_engine::dat_custom::Bounds {
        let mut starts: Vec<u32> = self.relocs.iter().filter_map(|&at| self.word(at).ok()).chain(self.roots.iter().map(|r| r.1)).collect();
        starts.push(self.data.len() as u32);
        starts.sort_unstable();
        starts.dedup();
        melee_engine::dat_custom::Bounds(starts, 0)
    }

    pub fn bytes(&self, at: u32, len: u32) -> Result<&'a [u8], String> {
        (at as usize).checked_add(len as usize).and_then(|e| self.data.get(at as usize..e)).ok_or_else(|| format!("a {len:#x}-byte object at {at:#x} past the data"))
    }

    /// The NUL-terminated name a class-name pointer at `at` names (None for a null pointer).
    pub fn class_name(&self, at: u32) -> Result<Option<&'a [u8]>, String> {
        let Some(p) = self.ptr(at)? else { return Ok(None) };
        let s = &self.data[p as usize..];
        let n = s.iter().position(|&c| c == 0).ok_or("an unterminated class name")?;
        Ok(Some(&s[..n]))
    }

    /// The `*_joint` roots that are joint trees (not `*_matanim_joint` / `*_shapeanim_joint`), by name.
    fn joint_roots(&self) -> Vec<(&str, u32)> {
        let mut v: Vec<(&str, u32)> = self
            .roots
            .iter()
            .filter(|(n, _)| n.ends_with("_joint") && !n.ends_with("_matanim_joint") && !n.ends_with("_shapeanim_joint"))
            .map(|(n, o)| (n.as_str(), *o))
            .collect();
        v.sort();
        v
    }
}

/// A class name the port's HSD class registry could resolve (hsdSearchClassInfo), which would swap a draw object's
/// code. The registered names follow sysdolphin's pattern: `hsd_jobj`, `ft_mobj`, `it_mobj`, `refract_dobj`,
/// `sima_jobj`, `geno_pal_pobj_v1`, `hsd_class`, `sysdolphin_base_library`... so any name that ends in "obj" (or
/// "obj_v<n>"), or that carries a library prefix or "class" / "library", is refused. Model tools write free-form object
/// names there ("SHELL", "Joint_0_Object_3", "eyeR"), which resolve to nothing and draw as the default class.
pub(crate) fn class_like(name: &[u8]) -> bool {
    let n = String::from_utf8_lossy(name).to_ascii_lowercase();
    const PREFIX: [&str; 8] = ["hsd_", "had_", "ft_", "it_", "gr_", "ef_", "geno_", "sysdolphin"];
    let base = n.rsplit_once("_v").filter(|(_, v)| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit())).map_or(n.as_str(), |(b, _)| b);
    PREFIX.iter().any(|p| n.starts_with(p)) || base.ends_with("obj") || base == "fog" || n.contains("class") || n.contains("library")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Obj {
    Joint,
    RObj,
    IkHint,
}

impl Obj {
    fn size(self) -> u32 {
        match self {
            Obj::Joint => JOINT_SIZE,
            Obj::RObj => ROBJ_SIZE,
            Obj::IkHint => IKHINT_SIZE,
        }
    }
}

/// The side-by-side walk: every sim structure of the costume paired with the skin's, one to one.
pub(crate) struct Walk<'a> {
    a: &'a Archive<'a>,
    b: &'a Archive<'a>,
    fwd: HashMap<(Obj, u32), u32>,
    rev: HashMap<(Obj, u32), u32>,
    /// Joint pairs still to compare, and the costume's root joints.
    todo: Vec<(u32, u32)>,
    roots: std::collections::HashSet<u32>,
    share_root: Option<u32>,
    in_share: bool,
    joints: usize,
    draw: std::collections::HashSet<u32>,
    robj_targets: std::collections::HashSet<u32>,
    leaf_classical: Vec<(usize, u32, u32, u32)>,
}

impl Walk<'_> {
    /// Pair costume object `a` with skin object `b`: Ok(true) the first time, Ok(false) when the same pair was met
    /// before (a structure both files reach twice), Err when either is already paired with another (memory the skin
    /// shares where the costume does not, or the reverse).
    fn pair(&mut self, k: Obj, a: u32, b: u32) -> Result<bool, String> {
        match (self.fwd.get(&(k, a)), self.rev.get(&(k, b))) {
            (Some(&x), Some(&y)) if x == b && y == a => Ok(false),
            (None, None) => {
                if self.fwd.len() >= MAX_OBJS {
                    return Err("too many joints and constraints (or a cycle)".into());
                }
                self.fwd.insert((k, a), b);
                self.rev.insert((k, b), a);
                Ok(true)
            }
            _ => Err(format!("its {k:?} at {b:#x} is shared in a way the costume's is not")),
        }
    }

    fn run(&mut self) -> Result<usize, String> {
        while let Some((a, b)) = self.todo.pop() {
            if self.roots.contains(&a) {
                self.in_share = Some(a) == self.share_root;
            }
            if !self.pair(Obj::Joint, a, b)? {
                continue;
            }
            let n = self.joints;
            self.joints += 1;
            self.joint(a, b).map_err(|e| format!("joint {n}: {e}"))?;
        }
        for &(n, a, fb, fa) in &self.leaf_classical {
            if self.robj_targets.contains(&a) {
                return Err(format!("joint {n}: flags {fb:#x} vs {fa:#x}"));
            }
        }
        self.overlaps()?;
        Ok(self.joints)
    }

    fn joint(&mut self, a: u32, b: u32) -> Result<(), String> {
        let (sa, sb) = (self.a.bytes(a, JOINT_SIZE)?, self.b.bytes(b, JOINT_SIZE)?);
        let (fa, fb) = (self.a.word(a + 4)?, self.b.word(b + 4)?);
        if (fa | fb) & JOBJ_PTCL != 0 {
            return Err("a particle joint (PTCL): its 0x10 word is a particle list".into());
        }
        let words = |s: &[u8]| -> [u32; 9] { std::array::from_fn(|k| u32::from_be_bytes(s[0x14 + k * 4..0x18 + k * 4].try_into().unwrap())) };
        let (ra, rb) = (words(sa), words(sb));
        let mut free = RENDER_FLAGS;
        let mut leaf_classical_deferred = false;
        if self.in_share || classical_scale_free(self.roots.contains(&a), &ra[3..6]) {
            free |= JOBJ_CLASSICAL_SCALE;
        } else if !self.roots.contains(&a) && self.a.ptr(a + 8)?.is_none() && (fa ^ fb) & !free == JOBJ_CLASSICAL_SCALE {
            // On a non-root leaf joint (no child) that is not an RObj target, JOBJ_CLASSICAL_SCALE
            // never affects any joint matrix (make_matrix_local only uses it for child pscl).
            free |= JOBJ_CLASSICAL_SCALE;
            leaf_classical_deferred = true;
        }
        if fa & !free != fb & !free {
            return Err(format!("flags {:#x} vs {:#x}", fb & !free, fa & !free));
        }
        if leaf_classical_deferred {
            self.leaf_classical.push((self.joints - 1, a, fb & !RENDER_FLAGS, fa & !RENDER_FLAGS));
        }
        if fa & JOBJ_SPLINE != 0 {
            return Err("a spline joint (its spline is not compared)".into());
        }
        if !same_rest(&ra, &rb) {
            return Err("rest pose differs".into());
        }
        if self.a.class_name(a)? != self.b.class_name(b)? {
            return Err("its HSD class name differs from the costume's".into());
        }
        // the envelope matrix only skins the mesh; the pointer must still be one
        self.a.ptr(a + 0x38)?;
        self.b.ptr(b + 0x38)?;
        self.a.ptr(a + 0x10)?;
        let dobj = self.b.ptr(b + 0x10)?;
        Self::draw_objs(self.b, dobj, &mut self.draw)?;
        // next first, so the child is compared first (the depth-first order the joint numbers follow)
        for at in [0xC, 0x8] {
            match (self.a.ptr(a + at)?, self.b.ptr(b + at)?) {
                (Some(x), Some(y)) => self.todo.push((x, y)),
                (None, None) => {}
                _ => return Err("tree shape differs".into()),
            }
        }
        self.robjs(self.a.ptr(a + 0x3C)?, self.b.ptr(b + 0x3C)?)
    }

    /// The joint's constraint chain (HSD_RObjDesc list), entry by entry.
    fn robjs(&mut self, mut a: Option<u32>, mut b: Option<u32>) -> Result<(), String> {
        loop {
            let (x, y) = match (a, b) {
                (None, None) => return Ok(()),
                (Some(x), Some(y)) => (x, y),
                _ => return Err("its constraints (RObj) differ from the costume's".into()),
            };
            if !self.pair(Obj::RObj, x, y)? {
                return Ok(());
            }
            self.a.bytes(x, ROBJ_SIZE)?;
            self.b.bytes(y, ROBJ_SIZE)?;
            let (fa, fb) = (self.a.word(x + 4)?, self.b.word(y + 4)?);
            if fa != fb {
                return Err(format!("a constraint's flags {fb:#x} vs {fa:#x}"));
            }
            match fa & ROBJ_TYPE_MASK {
                REFTYPE_JOBJ => match (self.a.ptr(x + 8)?, self.b.ptr(y + 8)?) {
                    (Some(p), Some(q)) => {
                        self.robj_targets.insert(p);
                        self.todo.push((p, q));
                    }
                    _ => return Err("a joint constraint without its joint".into()),
                },
                REFTYPE_LIMIT => {
                    if self.a.word(x + 8)? != self.b.word(y + 8)? {
                        return Err("a limit constraint differs".into());
                    }
                }
                REFTYPE_IKHINT => match (self.a.ptr(x + 8)?, self.b.ptr(y + 8)?) {
                    (Some(p), Some(q)) => {
                        if self.pair(Obj::IkHint, p, q)? && self.a.bytes(p, IKHINT_SIZE)? != self.b.bytes(q, IKHINT_SIZE)? {
                            return Err("an IK hint differs".into());
                        }
                    }
                    _ => return Err("an IK hint constraint without its hint".into()),
                },
                t => return Err(format!("an expression constraint (type {t:#x}), which the judge cannot compare")),
            }
            (a, b) = (self.a.ptr(x)?, self.b.ptr(y)?);
        }
    }

    /// The draw objects of `b` under a joint (DObj chain, each DObj's MObj and its TObj chain, its PObj chain): the
    /// class-name and link words read must be pointers the relocation table lists, and no class name may name a
    /// registered class ([`class_like`]). The rest of the draw data is not read.
    pub(crate) fn draw_objs(b: &Archive, dobj: Option<u32>, seen: &mut std::collections::HashSet<u32>) -> Result<(), String> {
        let mut todo: Vec<(u32, u32)> = dobj.map(|d| (d, 0)).into_iter().collect();
        while let Some((o, kind)) = todo.pop() {
            if !seen.insert(o) {
                continue;
            }
            if seen.len() > MAX_OBJS {
                return Err("too many draw objects (or a cycle)".into());
            }
            if let Some(n) = b.class_name(o)? {
                if class_like(n) {
                    return Err(format!("a draw object names the HSD class \"{}\"", String::from_utf8_lossy(n)));
                }
            }
            // kind 0 DObj {class, next, mobj, pobj}; 1 MObj {class, flags, tobj}; 2 TObj / 3 PObj {class, next}
            let mut push = |at: u32, k: u32| -> Result<(), String> {
                if let Some(p) = b.ptr(at)? {
                    todo.push((p, k));
                }
                Ok(())
            };
            match kind {
                0 => {
                    push(o + 4, 0)?;
                    push(o + 8, 1)?;
                    push(o + 0xC, 3)?;
                }
                1 => push(o + 8, 2)?,
                k => push(o + 4, k)?,
            }
        }
        Ok(())
    }

    /// Two different sim structures of the skin may overlap only where the costume's two do.
    fn overlaps(&self) -> Result<(), String> {
        let side = |pick: &dyn Fn(u32, u32) -> u32| -> std::collections::HashSet<((Obj, u32), (Obj, u32))> {
            let mut v: Vec<(u32, u32, (Obj, u32))> = self.fwd.iter().map(|(&(k, a), &b)| (pick(a, b), k.size(), (k, a))).collect();
            v.sort();
            let mut out = std::collections::HashSet::new();
            for i in 0..v.len() {
                let end = v[i].0 as u64 + v[i].1 as u64;
                for w in &v[i + 1..] {
                    if w.0 as u64 >= end {
                        break;
                    }
                    out.insert((v[i].2.min(w.2), v[i].2.max(w.2)));
                }
            }
            out
        };
        let (ova, ovb) = (side(&|a, _| a), side(&|_, b| b));
        match ovb.difference(&ova).next() {
            Some(((k1, _), (k2, _))) => Err(format!("its {k1:?} and {k2:?} share memory where the costume's do not")),
            None => Ok(()),
        }
    }
}

/// Every joint tree of a costume archive (its `*_Share_joint` and any other `*_joint` root), walked against itself:
/// Ok(joints) when the archive is one the judge can read, else why not. Recognizes a costume file.
pub fn skeleton(dat: &[u8]) -> Result<usize, String> {
    if dat.len() > 64 << 20 {
        return Err("larger than 64 MiB".into());
    }
    let a = Archive::parse(dat)?;
    judge(&a, &a)
}

/// The archive's root symbol names, sorted (the game finds the costume's parts by these exact names).
pub fn root_names(dat: &[u8]) -> Vec<String> {
    let Ok(a) = Archive::parse(dat) else { return vec![] };
    let mut v: Vec<String> = a.roots.into_iter().map(|r| r.0).collect();
    v.sort();
    v
}

fn judge(a: &Archive, b: &Archive) -> Result<usize, String> {
    if !b.externs.is_empty() {
        return Err(format!("it references outside symbols ({}...)", b.externs[0].0));
    }
    let (ja, jb) = (a.joint_roots(), b.joint_roots());
    if !ja.iter().any(|(n, _)| n.ends_with("_Share_joint")) {
        return Err("no *_Share_joint root (not a costume file)".into());
    }
    if ja.iter().map(|r| r.0).ne(jb.iter().map(|r| r.0)) {
        return Err("its joint trees differ from the costume's".into());
    }
    let share_root = ja.iter().find(|(n, _)| n.ends_with("_Share_joint")).map(|r| r.1);
    let pairs: Vec<(u32, u32)> = ja.iter().zip(&jb).map(|(x, y)| (x.1, y.1)).collect();
    walk(a, b, &pairs, share_root)
}

/// The number of joints when the trees under each pair of joints are the same to the simulation, else why not.
pub(crate) fn walk(a: &Archive, b: &Archive, pairs: &[(u32, u32)], share_root: Option<u32>) -> Result<usize, String> {
    let mut w = Walk {
        a,
        b,
        fwd: HashMap::new(),
        rev: HashMap::new(),
        // reversed: the trees are compared in the order given
        todo: pairs.iter().rev().copied().collect(),
        roots: pairs.iter().map(|p| p.0).collect(),
        share_root,
        in_share: false,
        joints: 0,
        draw: Default::default(),
        robj_targets: Default::default(),
        leaf_classical: Vec::new(),
    };
    w.run()
}

/// Whether `skin` may replace `vanilla`: Ok(joints) when every joint tree and constraint the sim reads is identical,
/// else why not.
pub fn check(vanilla: &[u8], skin: &[u8]) -> Result<usize, String> {
    // far past any costume (skins_host caps at 8 MiB); keeps every u32 offset sum in range
    const MAX: usize = 64 << 20;
    if vanilla.len() > MAX || skin.len() > MAX {
        return Err(format!("larger than {} MiB", MAX >> 20));
    }
    let a = Archive::parse(vanilla).map_err(|e| format!("vanilla: {e}"))?;
    if !a.externs.is_empty() {
        return Err("vanilla: the costume references outside symbols (not a costume file the judge knows)".into());
    }
    let b = Archive::parse(skin)?;
    let mut ra: Vec<&str> = a.roots.iter().map(|r| r.0.as_str()).collect();
    let mut rb: Vec<&str> = b.roots.iter().map(|r| r.0.as_str()).collect();
    ra.sort();
    rb.sort();
    if ra != rb {
        let miss = ra.iter().find(|n| !rb.contains(n)).or_else(|| rb.iter().find(|n| !ra.contains(n))).copied().unwrap_or_default();
        return Err(format!("its symbols differ from the costume's ({miss}): a skin for another slot?"));
    }
    judge(&a, &b)
}

/// The nine rest-pose words (rotation, scale, translation) bit for bit, except that -0.0 and +0.0 are the same value
/// (skins everywhere rule 3, Dec 12): an export tool writing a negative zero for a zero rotation leaves every product,
/// sum and matrix the game builds from it equal (IEEE 754: -0 == +0, and x * -0 + y == x * 0 + y for finite nonzero
/// y). Anything else, however close, must be identical.
fn same_rest(a: &[u32; 9], b: &[u32; 9]) -> bool {
    a.iter().zip(b).all(|(&x, &y)| x == y || (x & 0x7FFF_FFFF == 0 && y & 0x7FFF_FFFF == 0))
}

#[derive(Clone, Debug)]
pub struct Skin {
    pub slot: String,
    pub name: String,
    pub path: PathBuf,
}

/// Every skin in the catalog, by slot then name.
pub fn list(root: &Path) -> Vec<Skin> {
    let mut v = Vec::new();
    let Ok(rd) = std::fs::read_dir(root.join("skins")) else { return v };
    for e in rd.flatten() {
        let slot = e.file_name().to_string_lossy().to_ascii_lowercase();
        if slot_of(&format!("{slot}.dat")).is_none() {
            continue;
        }
        let Ok(files) = std::fs::read_dir(e.path()) else { continue };
        for f in files.flatten() {
            let p = f.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dat")) {
                let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
                v.push(Skin { slot: slot.clone(), name, path: p });
            }
        }
    }
    v.sort_by(|a, b| (&a.slot, a.name.to_ascii_lowercase()).cmp(&(&b.slot, b.name.to_ascii_lowercase())));
    v
}

/// The chosen skin name per slot, from settings.cfg (`skin_<slot>=name`).
pub fn chosen(skins: &[Skin]) -> HashMap<String, String> {
    let mut s = crate::cfg::open();
    let mut m = HashMap::new();
    let mut slots: Vec<&str> = skins.iter().map(|k| k.slot.as_str()).collect();
    slots.dedup();
    for slot in slots {
        let v = s.str_or(&format!("skin_{slot}"), "");
        if !v.is_empty() && v != "none" {
            m.insert(slot.to_string(), v);
        }
    }
    m
}

/// The live set: slot -> the validated skin's bytes. Shared by the disc overlay and the settings overlay.
#[derive(Default)]
pub struct Mounted {
    pub files: HashMap<String, Arc<[u8]>>,
    /// Per slot: the verdict of the last check (Ok(joints) or the refusal), for the overlay and the log.
    pub verdict: HashMap<String, Result<usize, String>>,
}

pub type Shared = Arc<Mutex<Mounted>>;

/// Validate `skin` against the disc's costume and mount it (or unmount the slot with None). Returns the verdict.
pub fn mount(sh: &Shared, vanilla: &mut dyn FnMut(&str) -> Option<Vec<u8>>, slot: &str, skin: Option<&Path>) -> Result<usize, String> {
    let mut m = sh.lock().unwrap();
    let Some(p) = skin else {
        m.files.remove(slot);
        m.verdict.remove(slot);
        return Ok(0);
    };
    let r = (|| {
        let b = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
        let v = vanilla(&slot_file(slot)).ok_or_else(|| format!("{} is not on the disc", slot_file(slot)))?;
        let n = check(&v, &b)?;
        Ok((n, b))
    })();
    let verdict = match r {
        Ok((n, b)) => {
            m.files.insert(slot.to_string(), b.into());
            Ok(n)
        }
        Err(e) => {
            m.files.remove(slot);
            Err(e)
        }
    };
    m.verdict.insert(slot.to_string(), verdict.clone());
    verdict
}

/// Boot: the catalog's chosen skins, validated against the disc at `iso` (read once each). None when nothing is chosen.
pub fn boot(iso: &str) -> Option<Shared> {
    if let Ok(mut d) = melee_engine::gcm::Gcm::open(iso) {
        crate::cosmetics_import::apply_pictures(&mut |f| d.read(f).ok());
    }
    // the old skins are slots of their own then (cosmetics_convert.rs)
    if crate::cosmetics_convert::looks() {
        return None;
    }
    let root = dir();
    let skins = list(&root);
    let pick = chosen(&skins);
    if pick.is_empty() {
        return None;
    }
    let sh: Shared = Default::default();
    let mut disc = melee_engine::gcm::Gcm::open(iso).ok()?;
    for (slot, name) in &pick {
        let Some(s) = skins.iter().find(|s| &s.slot == slot && s.name.eq_ignore_ascii_case(name)) else {
            eprintln!("cosmetics: {}: skin '{name}' is not in the catalog", slot_file(slot));
            continue;
        };
        match mount(&sh, &mut |f| disc.read(f).ok(), slot, Some(&s.path)) {
            Ok(n) => eprintln!("cosmetics: {} <- '{}' ({n} joints match)", slot_file(slot), s.name),
            Err(e) => eprintln!("cosmetics: {} '{}' refused: {e} (the costume stays vanilla)", slot_file(slot), s.name),
        }
    }
    Some(sh)
}

/// The settings overlay's rows for the costume pictures in `portraits/` (one toggle per slot, live).
pub fn portrait_rows(rows: &mut Vec<crate::settings_overlay::Row>) {
    let mut slots: Vec<String> = crate::cosmetics_import::slot_pictures(&dir()).into_iter().map(|p| p.0).collect();
    slots.dedup();
    for slot in slots {
        rows.push(crate::settings_overlay::Row::toggle_row(&format!("portrait_{slot}"), &format!("Pictures {}", slot_file(&slot).trim_end_matches(".dat")), true, "Portrait / stock icon (a selected skin's own picture wins). Render-only."));
    }
}

/// The disc overlay answering the mounted slots (layered over the gdmods' overlay, if any).
pub fn overlay(sh: Shared, under: Option<melee_engine::gcm::Overlay>) -> melee_engine::gcm::Overlay {
    Box::new(move |path: &str| {
        if let Some(slot) = slot_of(path) {
            if let Some(b) = sh.lock().unwrap().files.get(&slot) {
                return Some(b.to_vec());
            }
        }
        under.as_ref().and_then(|u| u(path))
    })
}

/// The skins mounted at this boot (the overlay's live set), for the settings overlay.
static BOOTED: std::sync::OnceLock<Mutex<Option<Shared>>> = std::sync::OnceLock::new();

pub fn set_booted(sh: Option<Shared>) {
    *BOOTED.get_or_init(Default::default).lock().unwrap() = sh;
}

pub fn booted() -> Option<Shared> {
    BOOTED.get().and_then(|m| m.lock().unwrap().clone())
}

/// `melee cosmetics list|import|select|portrait|check|unconvert`.
pub fn cli(args: &[String]) -> std::process::ExitCode {
    use std::process::ExitCode;
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let root = dir();
    let fail = |e: String| {
        eprintln!("cosmetics: {e}");
        ExitCode::FAILURE
    };
    match args.first().map(String::as_str) {
        Some("list") | None => {
            let skins = list(&root);
            let pick = chosen(&skins);
            let made = crate::skin_store::player_mods_dir().and_then(|m| crate::cosmetics_convert::Record::load(&m).ok()).unwrap_or_default().items;
            println!("catalog {} ({} skins)", root.display(), skins.len());
            for s in &skins {
                let on = pick.get(&s.slot).is_some_and(|n| n.eq_ignore_ascii_case(&s.name));
                let pics: Vec<&str> = ["csp", "stock"].into_iter().filter(|k| s.path.with_extension(format!("{k}.png")).is_file()).collect();
                // the slot it became, or why it did not
                let slot = made.iter().rfind(|i| i.file == crate::cosmetics_convert::file_of(s)).map_or(String::new(), |i| format!(" -> {}", i.made.as_ref().unwrap_or_else(|why| why)));
                println!("  {} {:<12} {}{}{slot}", if on { "*" } else { " " }, slot_file(&s.slot), s.name, if pics.is_empty() { String::new() } else { format!(" [{}]", pics.join(", ")) });
            }
            for (slot, k, _) in crate::cosmetics_import::slot_pictures(&root) {
                println!("    {:<12} {k} picture (portrait_{slot}={})", slot_file(&slot), crate::cfg::text(&format!("portrait_{slot}")).unwrap_or_else(|| "on".into()));
            }
            ExitCode::SUCCESS
        }
        Some("import") => {
            let Some(src) = args.get(1) else { return fail("import FILE [--slot PlXxYy.dat] [--name NAME] [--kind csp|stock] [--skin NAME]".into()) };
            let slot = match get("--slot") {
                Some(v) => match slot_of(&v).or_else(|| slot_of(&format!("{v}.dat"))) {
                    Some(s) => Some(s),
                    None => return fail(format!("bad slot '{v}' (PlXxYy.dat)")),
                },
                None => None,
            };
            if let Some(n) = get("--name") {
                if n.is_empty() || n.contains(['/', '\\', '.', '=']) {
                    return fail(format!("bad skin name '{n}'"));
                }
            }
            match crate::cosmetics_import::import(&root, Path::new(src), slot, get("--name"), get("--kind"), get("--skin")) {
                Ok(lines) => {
                    for l in lines {
                        println!("imported {l}");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        Some("portrait") => {
            let (Some(slot), Some(v)) = (args.get(1).and_then(|s| slot_of(s).or_else(|| slot_of(&format!("{s}.dat")))), args.get(2)) else {
                return fail("portrait PlXxYy.dat on|off".into());
            };
            let mut s = crate::cfg::open();
            s.set_str(&format!("portrait_{slot}"), if v == "off" { "off" } else { "on" });
            println!("{} pictures {v}", slot_file(&slot));
            ExitCode::SUCCESS
        }
        Some("select") => {
            let (Some(slot), Some(name)) = (args.get(1).and_then(|s| slot_of(s).or_else(|| slot_of(&format!("{s}.dat")))), args.get(2)) else {
                return fail("select PlXxYy.dat NAME|none".into());
            };
            if name != "none" && !list(&root).iter().any(|s| s.slot == slot && s.name.eq_ignore_ascii_case(name)) {
                return fail(format!("no skin '{name}' for {}", slot_file(&slot)));
            }
            let mut s = crate::cfg::open();
            s.set_str(&format!("skin_{slot}"), name);
            println!("{} -> {name}", slot_file(&slot));
            ExitCode::SUCCESS
        }
        Some("check") => {
            let iso = match crate::iso_path(args) {
                Ok(i) => i,
                Err(e) => return fail(e),
            };
            let mut disc = match melee_engine::gcm::Gcm::open(&iso) {
                Ok(d) => d,
                Err(_) => return fail("cannot open the disc image".into()),
            };
            let mut bad = 0;
            match disc.read("MnSlChr.usd") {
                Ok(sel) => {
                    let t = crate::cosmetics_import::select_textures(&sel);
                    println!("  select file: {} portrait cells, {} stock cells", t.get("csp").map_or(0, |m| m.len()), t.get("stock").map_or(0, |m| m.len()));
                    println!("  pictures: {}", crate::cosmetics_import::apply_pictures(&mut |_| Some(sel.clone())));
                }
                Err(_) => println!("  select file: MnSlChr.usd is not on the disc"),
            }
            for s in list(&root) {
                let r = std::fs::read(&s.path).map_err(|e| e.to_string()).and_then(|b| {
                    let v = disc.read(&slot_file(&s.slot)).map_err(|_| format!("{} is not on the disc", slot_file(&s.slot)))?;
                    check(&v, &b)
                });
                match r {
                    Ok(n) => println!("  ok   {:<12} {} ({n} joints match)", slot_file(&s.slot), s.name),
                    Err(e) => {
                        bad += 1;
                        println!("  REFUSED {:<12} {}: {e}", slot_file(&s.slot), s.name)
                    }
                }
            }
            if bad > 0 { ExitCode::from(2) } else { ExitCode::SUCCESS }
        }
        Some("unconvert") => {
            let Some(mods) = crate::skin_store::player_mods_dir() else { return fail("no mods folder".into()) };
            match crate::cosmetics_convert::unconvert(&mods) {
                Ok(ids) => {
                    ids.iter().for_each(|id| println!("moved {id} to .removed"));
                    if crate::nucleus::install::subdirs(&mods).iter().any(|d| d.starts_with("skins-local-")) {
                        println!("the rest go at the next launch: a game has them open");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e.to_string()),
            }
        }
        Some(o) => fail(format!("unknown command '{o}' (list, import, select, portrait, check, unconvert)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names can overlap: a small file could ask for more memory than the PC has.
    #[test]
    fn names_longer_than_the_file_are_refused() {
        let mut b = melee_runtime::dat::DatBuilder::new();
        b.alloc(4, 4);
        b.public(&"x".repeat(1000), 0);
        (0..99).for_each(|_| b.public("", 0));
        let mut file = b.finish();
        let taken = |f: &[u8]| (Archive::parse(f).is_ok(), melee_runtime::dat::DatArchive::parse(f).is_ok());
        assert_eq!(taken(&file), (true, true));
        // all hundred have the first one's text now
        (0..100).for_each(|i| file[0x28 + 8 * i..][..4].fill(0));
        assert_eq!(taken(&file), (false, false));
    }

    /// A test HSD archive: data, relocation sites, root and extern symbols.
    #[derive(Clone, Default)]
    struct B {
        body: Vec<u8>,
        relocs: Vec<u32>,
        roots: Vec<(String, u32)>,
        externs: Vec<(String, u32)>,
    }

    impl B {
        fn put(&mut self, at: u32, v: u32) {
            self.body[at as usize..at as usize + 4].copy_from_slice(&v.to_be_bytes());
        }
        fn word(&self, at: u32) -> u32 {
            be32(&self.body, at as usize).unwrap()
        }
        /// A pointer at `at` to `to`, listed in the relocation table.
        fn link(&mut self, at: u32, to: u32) {
            self.put(at, to);
            if !self.relocs.contains(&at) {
                self.relocs.push(at);
            }
        }
        fn blob(&mut self, b: &[u8]) -> u32 {
            let at = self.body.len() as u32;
            self.body.extend_from_slice(b);
            while self.body.len() % 4 != 0 {
                self.body.push(0);
            }
            at
        }
        /// A joint: `flags`, scale 1, translation x `tx`.
        fn joint(&mut self, flags: u32, tx: f32) -> u32 {
            let mut j = [0u8; 0x40];
            j[4..8].copy_from_slice(&flags.to_be_bytes());
            for k in 0..3 {
                j[0x20 + k * 4..0x24 + k * 4].copy_from_slice(&1f32.to_bits().to_be_bytes());
            }
            j[0x2C..0x30].copy_from_slice(&tx.to_bits().to_be_bytes());
            self.blob(&j)
        }
        fn build(&self) -> Vec<u8> {
            let mut names = Vec::new();
            let mut tab = Vec::new();
            for (n, o) in self.roots.iter().chain(&self.externs) {
                tab.extend_from_slice(&o.to_be_bytes());
                tab.extend_from_slice(&(names.len() as u32).to_be_bytes());
                names.extend_from_slice(n.as_bytes());
                names.push(0);
            }
            let mut f = vec![0u8; 0x20];
            let total = 0x20 + self.body.len() + self.relocs.len() * 4 + tab.len() + names.len();
            for (k, v) in [total, self.body.len(), self.relocs.len(), self.roots.len(), self.externs.len()].into_iter().enumerate() {
                f[k * 4..k * 4 + 4].copy_from_slice(&(v as u32).to_be_bytes());
            }
            f.extend_from_slice(&self.body);
            for r in &self.relocs {
                f.extend_from_slice(&r.to_be_bytes());
            }
            f.extend_from_slice(&tab);
            f.extend_from_slice(&names);
            f
        }
    }

    /// The test costume: a `_Share_joint` root over a chain of `n` joints (offsets 0, 0x40, 0x80), joint i translated
    /// by `trans * i`, then a matanim root (a stand-in: never walked).
    fn base(trans: f32, n: u32) -> B {
        let mut b = B::default();
        for i in 0..n {
            let j = b.joint(1 | 1 << 18 | 1 << 3, trans * i as f32);
            if i > 0 {
                b.link(j - 0x40 + 8, j);
            }
        }
        b.roots.push(("PlyTest5K_Share_joint".into(), 0));
        b
    }

    fn mk(f: impl FnOnce(&mut B)) -> Vec<u8> {
        let mut b = base(1.0, 3);
        f(&mut b);
        b.build()
    }

    fn or_flags(b: &mut B, j: u32, bits: u32) {
        let w = b.word(j + 4) | bits;
        b.put(j + 4, w);
    }

    fn err(v: &[u8], s: &[u8]) -> String {
        check(v, s).expect_err("refused")
    }

    #[test]
    fn skeleton_rule() {
        let v = mk(|_| {});
        assert_eq!(check(&v, &v), Ok(3));
        assert_eq!(skeleton(&v), Ok(3));
        // a render-only flag difference is allowed
        assert_eq!(check(&v, &mk(|b| or_flags(b, 0, 1 << 19))), Ok(3));
        assert!(err(&v, &base(1.5, 3).build()).contains("rest pose"));
        // rule 2: the skinning bits (skeleton, skeleton root, envelope) are a model tool's, not the skeleton's (DK
        // 17331/15902 and Peach 16054/12125 failed on exactly this), and so is classical scaling on a non-root joint
        // of scale 1 (rule 4)
        let clear3 = |b: &mut B, j: u32| {
            let w = b.word(j + 4) & !0x8;
            b.put(j + 4, w);
        };
        let f = mk(|b| {
            clear3(b, 0x40);
            clear3(b, 0x80);
            or_flags(b, 0x40, 0x7);
            or_flags(b, 0x80, 0x6);
        });
        assert_eq!(check(&v, &f), Ok(3));
        // rule 5/6: *_Share_joint allows JOBJ_CLASSICAL_SCALE (0x8) differences because skins_host::costume_load
        // restores vanilla's 0x8 bits on *_Share_joint at load time.
        assert_eq!(check(&v, &mk(|b| clear3(b, 0))), Ok(3));
        let s1 = |b: &mut B| b.put(0x40 + 0x24, 0.5f32.to_bits());
        let (sv1, ss1) = (mk(s1), mk(|b| {
            s1(b);
            clear3(b, 0x40);
        }));
        assert_eq!(check(&sv1, &ss1), Ok(3));
        let s2 = |b: &mut B| b.put(0x80 + 0x24, 0.5f32.to_bits());
        let (sv2, ss2) = (mk(s2), mk(|b| {
            s2(b);
            clear3(b, 0x80);
        }));
        assert_eq!(check(&sv2, &ss2), Ok(3));
        assert_eq!(check(&sv2, &mk(|b| {
            s2(b);
            clear3(b, 0x40);
        })), Ok(3));
        // still refused: a billboard mode (1 << 9), a quaternion joint (1 << 17), a moved bone; and, since rule 4,
        // HIDDEN and MTX_DIRTY
        for bit in [1u32 << 9, 1 << 17, 1 << 27, 1 << 4, 1 << 6] {
            assert!(err(&v, &mk(|b| or_flags(b, 0x40, bit))).contains("flags"), "bit {bit:#x}");
        }
        // rule 4: a particle joint is refused outright
        assert!(err(&v, &mk(|b| or_flags(b, 0x80, 1 << 5))).contains("particle"));
        // rule 3: a signed zero is a zero (the root joint's rotation written as -0.0: Sunshine Mario, Cloud's Marth)
        let z = mk(|b| {
            b.put(0x14, 0x8000_0000); // joint 0's rotation x: +0.0 -> -0.0
            b.put(0x40 + 0x18, 0x8000_0000); // joint 1's rotation y
        });
        assert_eq!(check(&v, &z), Ok(3));
        assert_eq!(check(&z, &v), Ok(3));
        // but the smallest non-zero value is not zero, and neither is a NaN
        for bits in [0x0000_0001u32, 0x8000_0001, 0x7FC0_0000] {
            assert!(err(&v, &mk(|b| b.put(0x14, bits))).contains("rest pose"), "{bits:#x}");
        }
        let m = mk(|b| {
            let w = b.word(0x40 + 0x2C) ^ 1;
            b.put(0x40 + 0x2C, w); // joint 1's translation x, one bit
        });
        assert!(err(&v, &m).contains("rest pose"));
        assert!(err(&v, &base(1.0, 2).build()).contains("tree shape"));
        assert!(skeleton(&v[..0x30]).is_err());
    }

    /// Rule 4: every `*_joint` root is walked, not only the first `*_Share_joint`; animation roots are not.
    #[test]
    fn every_joint_root() {
        let two = |tx: f32, mat: u8| {
            mk(|b| {
                let t = b.joint(1, tx);
                b.roots.push(("PlyTest5K_TopN_joint".into(), t));
                let m = b.blob(&[mat; 16]);
                b.roots.push(("PlyTest5K_Share_matanim_joint".into(), m));
            })
        };
        let v = two(2.0, 7);
        assert_eq!(check(&v, &v), Ok(4));
        // the TopN tree sorts after the Share tree: its joint is the fourth
        assert!(err(&v, &two(2.5, 7)).contains("joint 3: rest pose"));
        // a matanim root differs freely
        assert_eq!(check(&v, &two(2.0, 9)), Ok(4));
    }

    /// Rule 4: constraint (RObj) chains are compared: joint references, limits and IK hints; an expression refused.
    #[test]
    fn constraints() {
        let with = |limit: f32, hint: f32, kind: u32| {
            mk(|b| {
                let h = b.blob(&[hint.to_bits().to_be_bytes(), 0f32.to_bits().to_be_bytes()].concat());
                let r2 = b.blob(&[0u8; 12]);
                b.put(r2 + 4, kind);
                b.put(r2 + 8, limit.to_bits());
                let r1 = b.blob(&[0u8; 12]);
                b.put(r1 + 4, REFTYPE_IKHINT);
                b.link(r1 + 8, h);
                b.link(r1, r2);
                b.link(0x40 + 0x3C, r1);
                let r0 = b.blob(&[0u8; 12]);
                b.put(r0 + 4, REFTYPE_JOBJ | 1);
                b.link(r0 + 8, 0x80);
                b.link(0x3C, r0);
            })
        };
        let v = with(0.5, 3.0, REFTYPE_LIMIT | 2);
        assert_eq!(check(&v, &v), Ok(3));
        assert!(err(&v, &with(0.25, 3.0, REFTYPE_LIMIT | 2)).contains("limit"));
        assert!(err(&v, &with(0.5, 3.5, REFTYPE_LIMIT | 2)).contains("IK hint"));
        assert!(err(&v, &with(0.5, 3.0, REFTYPE_LIMIT | 3)).contains("constraint's flags"));
        let x = with(0.5, 3.0, 0x3000_0000);
        assert!(err(&x, &x).contains("expression"));
        // a constraint the costume lacks, and the reverse
        let plain = mk(|_| {});
        assert!(err(&plain, &v).contains("constraints"));
        assert!(err(&v, &plain).contains("constraints"));
        // a joint reference to another joint than the costume's
        let other = mk(|b| {
            let r0 = b.blob(&[0u8; 12]);
            b.put(r0 + 4, REFTYPE_JOBJ | 1);
            b.link(r0 + 8, 0x40);
            b.link(0x3C, r0);
        });
        let same = mk(|b| {
            let r0 = b.blob(&[0u8; 12]);
            b.put(r0 + 4, REFTYPE_JOBJ | 1);
            b.link(r0 + 8, 0x80);
            b.link(0x3C, r0);
        });
        assert_eq!(check(&same, &same), Ok(3));
        // rule 5: a leaf joint targeted by an RObj cannot differ in CLASSICAL_SCALE when scale != 1
        let target_leaf = |clear: bool| {
            mk(|b| {
                b.put(0x80 + 0x24, 0.5f32.to_bits());
                if clear {
                    let w = b.word(0x80 + 4) & !0x8;
                    b.put(0x80 + 4, w);
                }
                let r0 = b.blob(&[0u8; 12]);
                b.put(r0 + 4, REFTYPE_JOBJ | 1);
                b.link(r0 + 8, 0x80);
                b.link(0x3C, r0);
            })
        };
        // *_Share_joint allows CLASSICAL_SCALE on an RObj-targeted leaf joint (restored at load time).
        assert_eq!(check(&target_leaf(false), &target_leaf(true)), Ok(3));
        assert!(check(&same, &other).is_err());
        // with identical joints, only the pairing can tell the two references apart
        let refto = |t: u32| {
            let mut b = base(0.0, 3);
            let r0 = b.blob(&[0u8; 12]);
            b.put(r0 + 4, REFTYPE_JOBJ | 1);
            b.link(r0 + 8, t);
            b.link(0x3C, r0);
            b.build()
        };
        let e = err(&refto(0x80), &refto(0x40));
        assert!(e.contains("shared") || e.contains("tree shape"), "{e}");
    }

    /// Rule 4: the archive's tables are checked and a pointer must be one.
    #[test]
    fn archive_sanity() {
        let v = mk(|_| {});
        // an external symbol
        assert!(err(&v, &mk(|b| b.externs.push(("HSD_Bogus".into(), 0x10)))).contains("outside symbols"));
        // a relocation site past the data, a target past the data, a misaligned site
        assert!(err(&v, &mk(|b| b.relocs.push(0xC0))).contains("relocation"));
        assert!(err(&v, &mk(|b| b.link(0x10, 0x1000))).contains("relocation"));
        assert!(err(&v, &mk(|b| b.relocs.push(0x11))).contains("relocation"));
        // a child word the relocation table does not list
        assert!(err(&v, &mk(|b| b.relocs.retain(|&r| r != 8))).contains("does not list"));
        // a root past the data, a name table cut short, a header that lies
        assert!(err(&v, &mk(|b| b.roots[0].1 = 0x400)).contains("outside the data"));
        let mut cut = v.clone();
        cut.truncate(cut.len() - 1);
        let n = cut.len() as u32;
        cut[0..4].copy_from_slice(&n.to_be_bytes());
        assert!(check(&v, &cut).is_err());
        let mut big = v.clone();
        big[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(err(&v, &big).contains("relocation table"));
        // a joint run off the end of the data
        let short = mk(|b| b.body.truncate(0xA0));
        assert!(check(&v, &short).is_err());
    }

    /// Rule 4: two sim structures sharing memory where the costume's do not.
    #[test]
    fn aliasing() {
        // the skin's joint 2 is also joint 1's sibling: one joint reached twice where the costume has two
        let v = mk(|b| {
            let s = b.joint(1, 9.0);
            b.link(0x40 + 0xC, s);
        });
        assert_eq!(check(&v, &v), Ok(4));
        let s = mk(|b| {
            b.joint(1, 9.0);
            b.link(0x40 + 0xC, 0x80);
        });
        assert!(err(&v, &s).contains("shared"));
        // a constraint laid over a joint's bytes (joint 2's translation z holds the same words, so only the
        // sharing differs)
        let c = |over: bool| {
            mk(|b| {
                b.put(0x80 + 0x34, REFTYPE_LIMIT);
                let r = if over { 0x80 + 0x30 } else { b.blob(&[0u8; 12]) };
                b.put(r + 4, REFTYPE_LIMIT);
                b.link(0x3C, r);
            })
        };
        let (cv, cs) = (c(false), c(true));
        assert_eq!(check(&cv, &cv), Ok(3));
        assert_eq!(check(&cs, &cs), Ok(3));
        assert!(err(&cv, &cs).contains("share memory"));
    }

    /// Rule 4: HSD class names. A joint's must equal the costume's; a draw object's may be a tool's free-form name
    /// but not a registered class.
    #[test]
    fn class_names() {
        let v = mk(|_| {});
        let named = |n: &str| {
            let n = n.to_string();
            mk(move |b| {
                let s = b.blob(format!("{n}\0").as_bytes());
                b.link(0x40, s);
            })
        };
        assert!(err(&v, &named("hsd_jobj")).contains("class name"));
        assert_eq!(check(&named("hsd_jobj"), &named("hsd_jobj")), Ok(3));
        let draw = |n: &str| {
            let n = n.to_string();
            mk(move |b| {
                let s = b.blob(format!("{n}\0").as_bytes());
                let p = b.blob(&[0u8; 0x18]);
                let m = b.blob(&[0u8; 0x18]);
                let d = b.blob(&[0u8; 0x10]);
                b.link(d, s);
                b.link(d + 8, m);
                b.link(d + 0xC, p);
                b.link(0x40 + 0x10, d);
            })
        };
        assert_eq!(check(&v, &draw("SHELL")), Ok(3));
        assert_eq!(check(&v, &draw("Joint_0_Object_3")), Ok(3));
        for n in ["hsd_dobj", "ft_mobj", "geno_pal_pobj_v1", "JOBJ", "refract_dobj", "sima_jobj", "hsd_class"] {
            assert!(err(&v, &draw(n)).contains("class"), "{n}");
        }
        assert!(class_like(b"hsd_pobj") && class_like(b"refract_pobj") && class_like(b"x_obj_v2"));
        for n in ["LO POLY", "eyeR", "Joint_0_Object_3", "SHELL-ARM", "torso.lp", "Object_0", "o", "sh"] {
            assert!(!class_like(n.as_bytes()), "{n}");
        }
    }

    /// The tgg-hsd oracle (its MEP-1 Tier A `check_costume`; tgg-hsd =0.1.1, MIT, a dev-dependency only, never shipped)
    /// over a local skin corpus: ours must agree with it on every file (what it calls cosmetic-only passes ours, and
    /// nothing it refuses passes ours). Needs `MELEE_SKIN_CORPUS` (a
    /// folder of costume .dat files; real skins are never committed) and `GW_ISO_VANILLA`:
    /// `cargo test -p melee --bin melee -- --ignored tgg_oracle --nocapture`. Prints one line per file and every
    /// disagreement either way; every vanilla costume on the disc must also pass both against itself.
    #[test]
    #[ignore]
    fn tgg_oracle() {
        use tgg_hsd::safety::check_costume;
        let (Some(dir), Some(iso)) = (std::env::var_os("MELEE_SKIN_CORPUS"), std::env::var("GW_ISO_VANILLA").ok()) else {
            eprintln!("tgg_oracle: MELEE_SKIN_CORPUS / GW_ISO_VANILLA not set - skipped");
            return;
        };
        let mut disc = melee_engine::gcm::Gcm::open(&iso).expect("the disc image");
        let mut bad = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "dat")).collect();
        files.sort();
        let (mut ok, mut refused, mut theirs_ok) = (0, 0, 0);
        for p in &files {
            let d = std::fs::read(p).unwrap();
            let name = p.file_stem().unwrap().to_string_lossy();
            let Ok((fk, _, col)) = crate::nucleus::install::dat_costume(&d) else {
                println!("oracle {name}: not a costume");
                continue;
            };
            let col = if col.is_empty() { "Nr".to_string() } else { col };
            let Some(slot) = crate::nucleus::catalog::colour_index(fk, &col).and_then(|c| crate::skin_share::slot_file(fk as i32, c as i32)) else {
                println!("oracle {name}: colour {col} is not a retail slot");
                continue;
            };
            let v = disc.read(&slot).expect("the vanilla costume");
            seen.insert(slot.clone());
            let (ours, theirs) = (check(&v, &d), check_costume(&v, &d));
            println!("oracle {name} {slot}: ours {ours:?} | tgg {theirs:?}");
            if ours.is_ok() { ok += 1 } else { refused += 1 }
            if theirs.is_cosmetic() {
                theirs_ok += 1;
                if ours.is_err() {
                    bad.push(format!("{name} {slot}: tgg cosmetic, ours {ours:?}"));
                }
            } else if ours.is_ok() {
                println!("oracle DISAGREE ours passes, tgg refuses: {name} {slot}: ours {ours:?}, tgg {theirs:?}");
                bad.push(format!("{name} {slot}: ours passes, tgg {theirs:?}"));
            }
        }
        for slot in &seen {
            let v = disc.read(slot).unwrap();
            assert!(check(&v, &v).is_ok() && check_costume(&v, &v).is_cosmetic(), "{slot} against itself");
        }
        println!("oracle: {} files, ours {ok} pass / {refused} refused, tgg {theirs_ok} cosmetic, {} disagreements", files.len(), bad.len());
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn slot_names() {
        assert_eq!(slot_of("PlFxNr.dat").as_deref(), Some("plfxnr"));
        assert_eq!(slot_of("/x/PLCAGR.DAT").as_deref(), Some("plcagr"));
        assert_eq!(slot_of("PlFx.dat"), None);
        assert_eq!(slot_of("GrNBa.dat"), None);
        assert_eq!(slot_file("plfxnr"), "PlFxNr.dat");
    }
}
