//! The render check of a skin costume at mount: whether every envelope (skinned) mesh drawn on its joints can be
//! skinned without the retail halt (`pobj.c:1896 HSD_ASSERT(jp->envelopemtx)`, live in the shipped DOL).
//!
//! Two meshes draw on a costume's joints: the costume's own, and the fighter's second mesh in `PlXx.dat` (`ftData`
//! +0x5C: the metal box / cloaking device model `ft_800C85B8` attaches to the costume's joints by depth-first index,
//! the same index `ftParts_SetupParts` gives the costume's joints, both skipping PlCo's part list the same way). A
//! blended envelope, or any envelope under a joint that is not a skeleton root, needs each of its joints' inverse
//! bind matrix (`HSD_Joint` +0x38). Model tools drop the matrices of joints the skin's own mesh does not weight, and
//! the retail second mesh may still blend some of them: Monochrome Animelee DK (37f5d409..) drops joints 66-69 and 72
//! and aborted under the cloak.
//!
//! At draw time `melee_runtime::envelope_bind` stands in the joint's rest-pose inverse, which is what retail data
//! stores there. So a skin is accepted (with one log line) when that rest-pose inverse can be computed for every joint
//! the retail mesh needs, and refused (the retail costume stays) only when it cannot: a needed joint index past the
//! skin's tree, a cyclic or truncated tree, a singular or non-finite rest matrix, an envelope under a joint with no
//! skeleton joint above it, or a gap in the skin's own mesh (an envelope joint outside its tree, or one without an
//! inverse its own mesh needs: never seen in the corpus, retail would halt on it every frame).
//!
//! This is the render check only; it never feeds the skeleton verdict (skin_share.rs: whether a skin may go online).
use melee_types::HSD_Joint;
use std::collections::HashMap;

/// The largest costume / fighter file checked (as skin_share).
const MAX_DAT: usize = 8 << 20;
const MAX_JOINTS: usize = 4096;
const JOBJ_SKELETON: u32 = 1 << 0;
const JOBJ_SKELETON_ROOT: u32 = 1 << 1;
const JOBJ_PTCL: u32 = 1 << 5;
const JOBJ_INSTANCE: u32 = 1 << 12;
const JOBJ_SPLINE: u32 = 1 << 14;
const POBJ_TYPE_MASK: u16 = 0x3000;
const POBJ_ENVELOPE: u16 = 0x2000;

/// An HSD archive's data section and root symbols, every read bounds-checked.
struct Dat<'a> {
    body: &'a [u8],
    roots: Vec<(String, usize)>,
    /// The relocation table: data offsets holding a pointer. A pointer field is set when it is listed here (its
    /// value may be data offset 0) or non-zero.
    relocs: std::collections::HashSet<usize>,
}

impl<'a> Dat<'a> {
    fn parse(d: &'a [u8]) -> Result<Dat<'a>, String> {
        let be = |o: usize| d.get(o..o + 4).map(|s| u32::from_be_bytes(s.try_into().unwrap()) as usize);
        let (file, data, nrel, nroot, nref) = (be(0), be(4), be(8), be(12), be(16));
        let (Some(file), Some(data), Some(nrel), Some(nroot), Some(nref)) = (file, data, nrel, nroot, nref) else {
            return Err("too short for an HSD archive".into());
        };
        if file != d.len() || 0x20 + data > d.len() {
            return Err("not an HSD archive".into());
        }
        let roots = 0x20 + data + nrel * 4;
        let strings = roots + (nroot + nref) * 8;
        if strings > d.len() {
            return Err("root table past the end".into());
        }
        let relocs = (0..nrel).map(|i| be(0x20 + data + i * 4).unwrap()).collect();
        let mut v = Vec::new();
        for i in 0..nroot {
            let off = be(roots + i * 8).unwrap();
            let no = be(roots + i * 8 + 4).unwrap();
            let s = d.get(strings + no..).ok_or("root name past the end")?;
            let name = String::from_utf8_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]).into_owned();
            v.push((name, off));
        }
        Ok(Dat { body: &d[0x20..0x20 + data], roots: v, relocs })
    }
    fn u32(&self, o: usize) -> Result<u32, String> {
        self.body.get(o..o + 4).map(|s| u32::from_be_bytes(s.try_into().unwrap())).ok_or_else(|| format!("offset {o:#x} past the data"))
    }
    fn u16(&self, o: usize) -> Result<u16, String> {
        self.body.get(o..o + 2).map(|s| u16::from_be_bytes(s.try_into().unwrap())).ok_or_else(|| format!("offset {o:#x} past the data"))
    }
    fn f32(&self, o: usize) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32(o)?))
    }
    /// The pointer at `o`: None when it is not set (zero and not relocated).
    fn ptr(&self, o: usize) -> Result<Option<usize>, String> {
        let v = self.u32(o)? as usize;
        Ok((v != 0 || self.relocs.contains(&o)).then_some(v))
    }
    fn root(&self, f: impl Fn(&str) -> bool) -> Option<usize> {
        self.roots.iter().find(|(n, _)| f(n)).map(|r| r.1)
    }
}

/// A joint tree walked as HSD loads it (child first, then next): each joint's offset, parent index, flags and
/// inverse-bind pointer.
struct Tree {
    off: Vec<usize>,
    parent: Vec<Option<usize>>,
    flags: Vec<u32>,
    inv: Vec<u32>,
    index: HashMap<usize, usize>,
}

/// `instance_leaf`: a JOBJ_INSTANCE joint's children are not walked (ftParts_SetupParts, for a costume); the x5C
/// mesh is walked by ftAnim_GetNextJointInTree, which descends every child.
fn tree(d: &Dat, top: usize, instance_leaf: bool) -> Result<Tree, String> {
    let mut t = Tree { off: vec![], parent: vec![], flags: vec![], inv: vec![], index: HashMap::new() };
    let mut stack = vec![(top, None::<usize>)];
    while let Some((o, p)) = stack.pop() {
        if t.index.contains_key(&o) {
            return Err(format!("joint tree is cyclic (joint at {o:#x} reached twice)"));
        }
        if t.off.len() >= MAX_JOINTS {
            return Err("joint tree too large".into());
        }
        let i = t.off.len();
        t.index.insert(o, i);
        t.off.push(o);
        t.parent.push(p);
        let flags = d.u32(o + 4)?;
        t.flags.push(flags);
        t.inv.push(u32::from(d.ptr(o + 0x38)?.is_some()));
        if let Some(next) = d.ptr(o + 0xC)? {
            stack.push((next, p));
        }
        if let Some(child) = d.ptr(o + 8)? {
            if !(instance_leaf && flags & JOBJ_INSTANCE != 0) {
                stack.push((child, Some(i)));
            }
        }
    }
    Ok(t)
}

/// One envelope of an envelope PObj: (its joints' offsets, blended?).
type Env = (Vec<usize>, bool);

/// Every envelope of every envelope PObj on joint `j` of `t`.
fn envelopes(d: &Dat, t: &Tree, j: usize) -> Result<Vec<Env>, String> {
    let mut out = Vec::new();
    if t.flags[j] & (JOBJ_SPLINE | JOBJ_PTCL) != 0 {
        return Ok(out);
    }
    let mut guard = 0;
    let mut too_long = || {
        guard += 1;
        if guard > 1 << 16 { Err::<(), String>("mesh lists too long or cyclic".into()) } else { Ok(()) }
    };
    let mut dobj = d.ptr(t.off[j] + 0x10)?;
    while let Some(dob) = dobj {
        too_long()?;
        let mut pobj = d.ptr(dob + 0xC)?;
        while let Some(pob) = pobj {
            too_long()?;
            if d.u16(pob + 0xC)? & POBJ_TYPE_MASK == POBJ_ENVELOPE {
                let list = d.ptr(pob + 0x14)?;
                let mut k = 0;
                while let Some(list) = list {
                    let Some(ed) = d.ptr(list + 4 * k)? else { break };
                    let (mut js, mut first_w, mut m) = (Vec::new(), 0.0f32, 0);
                    loop {
                        let Some(jj) = d.ptr(ed + 8 * m)? else { break };
                        if m == 0 {
                            first_w = d.f32(ed + 4)?;
                        }
                        js.push(jj);
                        m += 1;
                    }
                    // pobj.c: a first weight of 1 is drawn from that joint alone, anything else is blended
                    let blended = !js.is_empty() && !(first_w >= 1.0);
                    out.push((js, blended));
                    k += 1;
                }
            }
            pobj = d.ptr(pob + 4)?;
        }
        dobj = d.ptr(dob + 4)?;
    }
    Ok(out)
}

/// `HSD_JObjFindSkeleton`: the joint itself or its nearest ancestor with a skeleton flag.
fn skeleton_of(t: &Tree, mut j: usize) -> Option<usize> {
    loop {
        if t.flags[j] & (JOBJ_SKELETON | JOBJ_SKELETON_ROOT) != 0 {
            return Some(j);
        }
        j = t.parent[j]?;
    }
}

/// Whether joint `i` of the skin can be skinned: its own inverse bind matrix, or a usable rest-pose inverse
/// (melee_runtime::envelope_bind, the same matrix the draw computes). Some(true): the fallback stands in.
fn bindable(d: &Dat, t: &Tree, i: usize) -> Result<bool, String> {
    if t.inv[i] != 0 {
        return Ok(false);
    }
    let chain: Vec<u32> = std::iter::successors(Some(i), |&k| t.parent[k]).map(|k| t.off[k] as u32).collect();
    match rest_inverse(&chain, |at| d.f32(at as usize))? {
        Some(_) => Ok(true),
        None => Err(format!("joint {i} has no inverse bind matrix and its rest pose is singular or not finite")),
    }
}

/// `envelope_bind::rest_inverse_of_chain` for a file's joints: `chain` is the joint's offset, its parent's and so on.
pub fn rest_inverse(chain: &[u32], f: impl Fn(u32) -> Result<f32, String>) -> Result<Option<melee_runtime::mtx::Mtx>, String> {
    let mut joints = Vec::new();
    for o in chain.iter().rev() {
        let v = |b: u32| -> Result<melee_types::Vec, String> { Ok(melee_types::Vec { x: f(o + b)?, y: f(o + b + 4)?, z: f(o + b + 8)? }) };
        let mut j = HSD_Joint::zeroed();
        j.rotation = v(0x14)?;
        j.scale = v(0x20)?;
        j.position = v(0x2C)?;
        joints.push(j);
    }
    Ok(melee_runtime::envelope_bind::rest_inverse_of_chain(&joints.iter().collect::<Vec<_>>()))
}

/// The render check of one costume file against its fighter's `PlXx.dat` (None: not on hand, the second mesh is not
/// checked). Ok(n): accepted, `n` joints drawn through the rest-pose fallback. Err: why it is refused.
/// `joint`: the costume's declared joint symbol (mod.json), the root the game loads.
/// Its verdicts are cached by the skin's SHA-256: a change to what passes here bumps
/// `melee_engine::skin_checks::CHECK_VERSION`.
pub fn check(skin: &[u8], joint: &str, fighter: Option<&[u8]>) -> Result<usize, String> {
    // it refuses two symbols of the same name: the game would take the other one
    crate::cosmetics::Archive::parse(skin)?;
    // before the lists below are read. The worker that decodes files ahead would not get through it either
    if crate::stage_check::costume_endless(skin, joint) {
        return Err("the game could not load it: a list runs in a circle, or it has too many joints, meshes or pictures, or something that no costume has".into());
    }
    let sd = Dat::parse(skin)?;
    let top = sd.root(|n| n == joint).ok_or_else(|| format!("no {joint} root in the file"))?;
    let st = tree(&sd, top, true)?;
    // the skin's own mesh: every envelope joint in its tree, and every joint it needs with its own inverse
    for j in 0..st.off.len() {
        for (js, blended) in envelopes(&sd, &st, j)? {
            let root = st.flags[j] & JOBJ_SKELETON_ROOT != 0;
            if !root {
                // _HSD_mkEnvelopeModelNodeMtx: the skeleton joint's inverse, unless it is a skeleton root
                match skeleton_of(&st, j) {
                    None => return Err(format!("its mesh on joint {j} has no skeleton joint above it")),
                    Some(x) if (x == j || st.flags[x] & JOBJ_SKELETON_ROOT == 0) && st.inv[x] == 0 => {
                        return Err(format!("its own mesh needs joint {x}'s inverse bind matrix, which it lacks"));
                    }
                    Some(_) => {}
                }
            }
            for o in js {
                let i = *st.index.get(&o).ok_or_else(|| format!("its mesh on joint {j} weights a joint outside its skeleton"))?;
                if (blended || !root) && st.inv[i] == 0 {
                    return Err(format!("its own mesh needs joint {i}'s inverse bind matrix, which it lacks"));
                }
            }
        }
    }
    let Some(fd) = fighter else { return Ok(0) };
    let fd = Dat::parse(fd).map_err(|e| format!("fighter file: {e}"))?;
    let ftd = fd.root(|n| n.starts_with("ftData")).ok_or("fighter file has no ftData")?;
    let Some(x5c) = fd.ptr(ftd + 0x5C)? else { return Ok(0) };
    let mt = tree(&fd, x5c, false).map_err(|e| format!("fighter file: {e}"))?;
    let mut fallback = std::collections::BTreeSet::new();
    for j in 0..mt.off.len() {
        let envs = envelopes(&fd, &mt, j)?;
        if envs.is_empty() {
            continue;
        }
        // ft_800C85B8 hangs this mesh on the costume's joint j: the costume's flags decide its node matrix
        if j >= st.off.len() {
            return Err(format!("the metal/cloak mesh hangs on joint {j}, past its {} joints", st.off.len()));
        }
        let root = st.flags[j] & JOBJ_SKELETON_ROOT != 0;
        if !root {
            match skeleton_of(&st, j) {
                None => return Err(format!("the metal/cloak mesh hangs on joint {j}, which has no skeleton joint above it")),
                Some(x) if x == j || st.flags[x] & JOBJ_SKELETON_ROOT == 0 => {
                    if bindable(&sd, &st, x)? {
                        fallback.insert(x);
                    }
                }
                Some(_) => {}
            }
        }
        for (js, blended) in envs {
            if !(blended || !root) {
                continue;
            }
            for o in js {
                // the ID table maps the mesh's own joint to the costume's joint of the same index
                let Some(&i) = mt.index.get(&o) else { continue };
                if i >= st.off.len() {
                    return Err(format!("the metal/cloak mesh weights joint {i}, past its {} joints", st.off.len()));
                }
                if bindable(&sd, &st, i)? {
                    fallback.insert(i);
                }
            }
        }
    }
    Ok(fallback.len())
}

/// Point skins_host's render check at the disc at `iso` (each fighter's `PlXx.dat`, read once per fighter).
pub fn install(iso: Option<String>) {
    let cache: std::sync::Mutex<HashMap<String, Option<Vec<u8>>>> = Default::default();
    melee_engine::skins_host::set_render_guard(Some(Box::new(move |fk: i32, file: &std::path::Path, joint: &str| {
        // the verdict is cached by the skin's hash (melee_engine skin_checks.rs) unless it rests on a read that failed
        let skin = match melee_core::inlimits::read_capped(file, MAX_DAT) {
            Ok(b) => b,
            Err(e) => return (Err(format!("{}: {e}", file.display())), false),
        };
        let pl = usize::try_from(fk).ok().and_then(|k| crate::nucleus::catalog::FIGHTERS.get(k)).map(|f| format!("Pl{}.dat", f.pl));
        let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
        let fighter = match &pl {
            Some(name) => c
                .entry(name.clone())
                .or_insert_with(|| iso.as_deref().and_then(|p| melee_engine::gcm::Gcm::open(p).ok()).and_then(|mut d| d.read(name).ok()))
                .clone(),
            None => None,
        };
        // a retail fighter whose PlXx.dat the disc did not give is checked without it: not a verdict to keep
        let cacheable = pl.is_none() || fighter.is_some();
        (check(&skin, joint, fighter.as_deref()), cacheable)
    })));
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_runtime::dat::DatBuilder;

    const J: &str = "PlyTest5K_Share_joint";

    /// A tiny archive builder: joints (flags, parent, inverse?, rotation z, translation y) and envelope meshes.
    struct B {
        body: Vec<u8>,
    }
    impl B {
        fn alloc(&mut self, n: usize) -> usize {
            let o = self.body.len();
            self.body.resize(o + n, 0);
            o
        }
        fn w(&mut self, o: usize, v: u32) {
            self.body[o..o + 4].copy_from_slice(&v.to_be_bytes());
        }
        fn wf(&mut self, o: usize, v: f32) {
            self.w(o, v.to_bits());
        }
        /// A chain of joints; `inv[i]` gives joint i an inverse matrix; `scale0` the first joint's x scale.
        fn chain(&mut self, flags: &[u32], inv: &[bool], scale0: f32) -> Vec<usize> {
            let js: Vec<usize> = flags.iter().map(|_| self.alloc(0x40)).collect();
            for (i, &o) in js.iter().enumerate() {
                self.w(o + 4, flags[i]);
                if i + 1 < js.len() {
                    self.w(o + 8, js[i + 1] as u32);
                }
                for k in 0..3 {
                    self.wf(o + 0x20 + 4 * k, if i == 0 && k == 0 { scale0 } else { 1.0 });
                }
                self.wf(o + 0x30, 2.0 * i as f32);
                if inv[i] {
                    let m = self.alloc(48);
                    self.wf(m, 1.0);
                    self.w(o + 0x38, m as u32);
                }
            }
            js
        }
        /// An envelope mesh on `owner` over `joints`, all of weight `w`.
        fn mesh(&mut self, owner: usize, joints: &[usize], w: f32) {
            let ed = self.alloc(8 * (joints.len() + 1));
            for (m, &j) in joints.iter().enumerate() {
                self.w(ed + 8 * m, j as u32);
                self.wf(ed + 8 * m + 4, w);
            }
            let list = self.alloc(8);
            self.w(list, ed as u32);
            let pobj = self.alloc(0x18);
            self.body[pobj + 0xC..pobj + 0xE].copy_from_slice(&POBJ_ENVELOPE.to_be_bytes());
            self.w(pobj + 0x14, list as u32);
            let dobj = self.alloc(0x10);
            self.w(dobj + 0xC, pobj as u32);
            self.w(owner + 0x10, dobj as u32);
        }
        fn finish(mut self, root_name: &str, root: usize) -> Vec<u8> {
            while self.body.len() % 4 != 0 {
                self.body.push(0);
            }
            let mut d = vec![0u8; 0x20];
            let data = self.body.len();
            d.extend_from_slice(&self.body);
            d.extend_from_slice(&(root as u32).to_be_bytes());
            d.extend_from_slice(&0u32.to_be_bytes());
            d.extend_from_slice(root_name.as_bytes());
            d.push(0);
            let n = d.len() as u32;
            d[0..4].copy_from_slice(&n.to_be_bytes());
            d[4..8].copy_from_slice(&(data as u32).to_be_bytes());
            d[12..16].copy_from_slice(&1u32.to_be_bytes());
            d
        }
    }

    /// A skin: root (skeleton root) + 3 joints; `inv` per joint; its own mesh blends joints 1 and 2.
    fn skin(inv: [bool; 4], scale0: f32) -> Vec<u8> {
        let mut b = B { body: vec![0; 4] };
        let js = b.chain(&[JOBJ_SKELETON_ROOT, JOBJ_SKELETON, JOBJ_SKELETON, JOBJ_SKELETON], &inv, scale0);
        b.mesh(js[0], &[js[1], js[2]], 0.5);
        b.finish("PlyTest5K_Share_joint", js[0])
    }

    /// A fighter file whose x5C mesh (on joint 0) blends joints `blend` of a 4-joint tree (`n` joints long).
    fn fighter(n: usize, blend: &[usize]) -> Vec<u8> {
        let mut b = B { body: vec![0; 4] };
        let js = b.chain(&vec![0u32; n], &vec![true; n], 1.0);
        let pick: Vec<usize> = blend.iter().map(|&i| js[i]).collect();
        b.mesh(js[0], &pick, 0.5);
        let ftd = b.alloc(0x60);
        b.w(ftd + 0x5C, js[0] as u32);
        b.finish("ftDataTest", ftd)
    }

    #[test]
    fn vanilla_shaped_skin_passes() {
        assert_eq!(check(&skin([true; 4], 1.0), J, Some(&fighter(4, &[1, 3]))), Ok(0));
    }

    /// The DK case: the skin dropped joint 3's inverse, which only the retail second mesh blends: accepted, one
    /// joint through the rest-pose fallback.
    #[test]
    fn dropped_inverse_on_retail_mesh_joint_uses_fallback() {
        assert_eq!(check(&skin([true, true, true, false], 1.0), J, Some(&fighter(4, &[1, 3]))), Ok(1));
        assert_eq!(check(&skin([true, true, true, false], 1.0), J, None), Ok(0));
    }

    /// Refused: a needed joint past the skin's tree; a singular rest pose; a gap in the skin's own mesh.
    #[test]
    fn refusals() {
        let e = check(&skin([true; 4], 1.0), J, Some(&fighter(6, &[1, 5]))).unwrap_err();
        assert!(e.contains("past its 4 joints"), "{e}");
        let e = check(&skin([true, true, true, false], 0.0), J, Some(&fighter(4, &[1, 3]))).unwrap_err();
        assert!(e.contains("singular"), "{e}");
        let e = check(&skin([true, false, true, true], 1.0), J, None).unwrap_err();
        assert!(e.contains("own mesh needs joint 1"), "{e}");
        assert!(check(b"not a dat", J, None).is_err());
    }

    /// A first weight of 1 is drawn from that joint alone and needs no inverse; the largest number below 1 is blended.
    #[test]
    fn just_under_one_is_blended() {
        let skin = |w: f32| {
            let mut b = B { body: vec![0; 4] };
            let js = b.chain(&[JOBJ_SKELETON_ROOT, JOBJ_SKELETON], &[true, false], 1.0);
            b.mesh(js[0], &[js[1]], w);
            b.finish(J, js[0])
        };
        assert_eq!(check(&skin(1.0), J, None), Ok(0));
        assert!(check(&skin(f32::from_bits(0x3F7F_FFFF)), J, None).unwrap_err().contains("needs joint 1"));
    }

    /// A joint tree whose next pointer loops back is refused, not walked forever.
    #[test]
    fn cyclic_tree_is_refused() {
        let mut b = B { body: vec![0; 4] };
        let js = b.chain(&[JOBJ_SKELETON_ROOT, JOBJ_SKELETON], &[true, true], 1.0);
        b.w(js[1] + 0xC, js[0] as u32);
        let d = b.finish("PlyTest5K_Share_joint", js[0]);
        assert!(check(&d, J, None).unwrap_err().contains("cyclic"));
        assert!(check(&d, "PlyOther5K_Share_joint", None).unwrap_err().contains("no PlyOther5K_Share_joint"));
    }

    #[test]
    fn two_joints_of_one_name_are_refused() {
        let costume = |second: &str| {
            let mut b = DatBuilder::new();
            for name in [J, second] {
                let joint = b.alloc(0x40, 4);
                b.put_u32(joint + 4, JOBJ_SKELETON_ROOT);
                b.public(name, joint);
            }
            b.finish()
        };
        assert_eq!(check(&costume("PlyTest5K_Share_matanim_joint"), J, None), Ok(0));
        assert!(check(&costume(J), J, None).unwrap_err().contains("two symbols"));
    }

    /// Lists in a circle, and what a list makes when many name it. Real costumes have at most 118 joints and 800 things.
    #[test]
    fn what_the_game_would_not_finish_loading_is_refused() {
        // two joints, a mesh with a material and a picture on the second; its material's animation, which follows a joint
        let costume = |change: &dyn Fn(&mut DatBuilder, [u32; 6])| {
            let mut b = DatBuilder::new();
            let [root, joint, mesh, material, picture, anims, record, change_of, anim, follows] =
                [0x40, 0x40, 0x10, 0x18, 0x5C, 0xC, 0xC, 0x10, 0x10, 0x40].map(|n| b.alloc(n, 4));
            b.put_u32(root + 4, JOBJ_SKELETON_ROOT);
            for (at, to) in [(root + 8, joint), (joint + 0x10, mesh), (mesh + 8, material), (material + 8, picture)] {
                b.put_ptr(at, to);
            }
            for (at, to) in [(anims, record), (record + 8, change_of), (change_of + 4, anim), (anim + 0xC, follows)] {
                b.put_ptr(at, to);
            }
            b.public(J, root);
            b.public("PlyTest5K_Share_matanim_joint", anims);
            change(&mut b, [joint, mesh, material, picture, change_of, follows]);
            b.finish()
        };
        let refused = |change: &dyn Fn(&mut DatBuilder, [u32; 6])| check(&costume(change), J, None).is_err_and(|e| e.contains("circle"));
        assert_eq!(check(&costume(&|_, _| ()), J, None), Ok(0));
        assert!(refused(&|b, [_, mesh, ..]| b.put_ptr(mesh + 4, mesh)), "meshes");
        assert!(refused(&|b, [_, _, _, picture, ..]| b.put_ptr(picture + 4, picture)), "pictures");
        assert!(refused(&|b, [_, _, _, _, change_of, _]| b.put_ptr(change_of, change_of)), "a material's animations");
        assert!(refused(&|b, [_, _, _, _, _, follows]| b.put_ptr(follows + 8, follows)), "the joint that one follows");
        assert!(refused(&|b, [joint, _, _, picture, ..]| b.put_ptr(joint + 0x3C, picture)), "a constraint, which leads to lists of its own");
        // so many pictures on one material, which `meshes` name
        let shared = |meshes: usize, pictures: usize| {
            refused(&|b, [_, mut mesh, material, mut picture, ..]| {
                for _ in 1..pictures {
                    let next = b.alloc(0x5C, 4);
                    b.put_ptr(picture + 4, next);
                    picture = next;
                }
                for _ in 1..meshes {
                    let next = b.alloc(0x10, 4);
                    b.put_ptr(next + 8, material);
                    b.put_ptr(mesh + 4, next);
                    mesh = next;
                }
            })
        };
        assert_eq!([shared(120, 130), shared(120, 140)], [false, true]);
        assert_eq!([shared(124, 1), shared(125, 1)], [false, true], "meshes, as the fighter code has room for");
        // the second joint is one deep below the root
        let more = |at: usize, n: usize| {
            refused(&|b, [mut joint, ..]| {
                for _ in 0..n {
                    let next = b.alloc(0x40, 4);
                    b.put_ptr(joint + at as u32, next);
                    joint = next;
                }
            })
        };
        assert_eq!([more(8, 28), more(8, 29)], [false, true], "joints below each other");
        assert_eq!([more(0xC, 253), more(0xC, 254)], [false, true], "joints");
    }

    /// The corpus, when it is on this machine (MELEE_SKIN_CORPUS=<dir of .dat files>, plus GW_ISO_VANILLA for the
    /// fighter files): every skin is accepted; prints the fallback counts. Skips without them.
    #[test]
    fn corpus_when_present() {
        let (Ok(dir), Ok(iso)) = (std::env::var("MELEE_SKIN_CORPUS"), std::env::var("GW_ISO_VANILLA")) else { return };
        let mut disc = melee_engine::gcm::Gcm::open(&iso).expect("disc");
        let mut refused = vec![];
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let b = std::fs::read(&p).unwrap();
            let sd = match Dat::parse(&b) {
                Ok(d) => d,
                Err(e) => {
                    refused.push(format!("{}: {e}", p.display()));
                    continue;
                }
            };
            let Some(name) = sd.roots.iter().map(|r| r.0.clone()).find(|n| n.ends_with("_Share_joint")) else {
                refused.push(format!("{}: no *_Share_joint root", p.display()));
                continue;
            };
            let stem = name.trim_start_matches("Ply").split("5K").next().unwrap().to_string();
            let Some(f) = crate::nucleus::catalog::FIGHTERS.iter().find(|f| {
                disc.read(&format!("Pl{}Nr.dat", f.pl)).ok().and_then(|v| Dat::parse(&v).ok().and_then(|d| d.roots.iter().find(|r| r.0.ends_with("_Share_joint")).map(|r| r.0.trim_start_matches("Ply").split("5K").next().unwrap() == stem))).unwrap_or(false)
            }) else { continue };
            let fd = disc.read(&format!("Pl{}.dat", f.pl)).ok();
            n += 1;
            match check(&b, &name, fd.as_deref()) {
                Ok(k) if k > 0 => eprintln!("{}: Pl{} {k} joint(s) via rest-pose fallback", &p.file_name().unwrap().to_string_lossy()[..8], f.pl),
                Ok(_) => {}
                Err(e) => refused.push(format!("{}: {e}", p.display())),
            }
        }
        eprintln!("corpus: {n} skins checked, {} refused", refused.len());
        assert!(refused.is_empty(), "{refused:#?}");
    }
}
