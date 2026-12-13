//! The inverse bind matrix an envelope (skinned) PObj needs from each of its joints (`jobj->envelopemtx`, the
//! `HSD_Joint` +0x38 `mtx` of the joint's descriptor), and what to do when a costume does not carry one.
//!
//! Retail (`pobj.c:1896 HSD_ASSERT(jp->envelopemtx)`, live in the shipped DOL) halts the game when a blended
//! envelope, or any envelope under a non-skeleton-root owner, reaches a joint without that matrix. Vanilla data never
//! does. A custom skin can: model tools drop the inverse bind matrices of joints the skin's own mesh does not weight,
//! but the fighter's second mesh in `PlXx.dat` (`ftData` +0x5C, the metal box / cloaking device model that
//! `ft_800C85B8` attaches to the costume's joints by index) still blends some of them. Monochrome Animelee DK
//! (37f5d409..) drops joints 66-69 and 72, which the metal/cloak mesh weights, and so aborted under the cloak.
//!
//! The retail data's inverse bind matrix is the inverse of the joint's rest-pose world matrix (the descriptor chain's
//! scale / rotation / translation composed from the root): checked against vanilla PlDkNr / PlMrNr / PlFxNr to ~2e-5
//! per element, within ~0.06 on a few hand chains of other fighters whose bind pose was exported slightly off rest.
//! So when the matrix is missing we compute exactly that ([`rest_inverse`]), per draw, into a caller buffer: nothing
//! is stored on the JObj, nothing is allocated, and only the matrices loaded for drawing change, never the joints'
//! own world matrices (hurtboxes, hitboxes, the sim). Vanilla data never takes this path.
//!
//! When even that is impossible (no descriptor, a cyclic or too-deep parent chain, a singular or non-finite rest
//! matrix, a null envelope joint) the PObj is not drawn this frame ([`skip_pending`]) and said once per PObj, instead
//! of the retail halt. The load-time check of a skin (`melee::skin_guard`) refuses skins that would get there.
use crate::mtx::{concat, inverse, Mtx, Vec3};
use melee_types::{HSD_JObj, HSD_Joint};

const JOBJ_CLASSICAL_SCALE: u32 = 1 << 3;
const IDENTITY: Mtx = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

/// Deeper parent chains than this are treated as cyclic (fighter skeletons are < 20 deep).
pub const MAX_DEPTH: usize = 256;

fn finite(m: &Mtx) -> bool {
    m.iter().flatten().all(|v| v.is_finite())
}

fn v3(v: &melee_types::Vec) -> Vec3 {
    Vec3 { x: v.x, y: v.y, z: v.z }
}

/// The inverse of a descriptor chain's rest-pose world matrix: `chain[0]` the root, the last the joint. Each joint's
/// local matrix as `HSD_JObjMakeMatrix` builds it from the descriptor's scale / rotation / translation: with the
/// parent's accumulated scale (`jobj->scl`: the scales multiplied down the chain, or the parent's own under
/// JOBJ_CLASSICAL_SCALE) passed to `HSD_MtxSRT`. None when a matrix is singular or not finite.
pub fn rest_inverse_of_chain(chain: &[&HSD_Joint]) -> Option<Mtx> {
    let mut w: Option<Mtx> = None;
    let mut scl: Option<Vec3> = None;
    for d in chain {
        let l = crate::hsd_mtx::srt(&v3(&d.scale), &v3(&d.rotation), &v3(&d.position), scl.as_ref());
        let n = match &w {
            Some(p) => concat(p, &l),
            None => l,
        };
        if !finite(&n) {
            return None;
        }
        w = Some(n);
        // HSD_JObjMakeMatrix's jobj->scl
        if d.flags & JOBJ_CLASSICAL_SCALE == 0 {
            scl = Some(match &scl {
                Some(p) => Vec3 { x: d.scale.x * p.x, y: d.scale.y * p.y, z: d.scale.z * p.z },
                None => v3(&d.scale),
            });
        }
    }
    let inv = inverse(&w?)?;
    finite(&inv).then_some(inv)
}

/// The inverse rest-pose world matrix of a loaded JObj, from its own descriptor (`jobj->id`, set by
/// `HSD_JObjLoadJoint`) and its parents'. None: a JObj in the chain has no descriptor, the chain is too deep
/// (cyclic), or the matrix is singular / not finite. No heap (it runs inside the draw, in the tick): the chain is
/// gathered on the stack.
pub unsafe fn rest_inverse(j: *const HSD_JObj) -> Option<Mtx> {
    let mut chain: [Option<&HSD_Joint>; MAX_DEPTH] = [None; MAX_DEPTH];
    let mut n = 0;
    let mut p = j;
    while !p.is_null() {
        if n >= MAX_DEPTH {
            return None;
        }
        let d = (*p).id as usize as *const HSD_Joint;
        if d.is_null() {
            return None;
        }
        chain[n] = Some(&*d);
        n += 1;
        p = (*p).parent;
    }
    if n == 0 {
        return None;
    }
    let mut refs: [&HSD_Joint; MAX_DEPTH] = [chain[0].unwrap(); MAX_DEPTH];
    for i in 0..n {
        refs[i] = chain[n - 1 - i].unwrap();
    }
    rest_inverse_of_chain(&refs[..n])
}

static mut SKIP: bool = false;
static mut FALLBACKS: [usize; 16] = [0; 16];

/// Clear the skip request before a PObj's matrix setup (HSD_PObjDisp).
pub fn skip_reset() {
    unsafe { SKIP = false };
}

/// Whether the setup just run asked for its PObj not to be drawn; clears the request.
pub fn skip_pending() -> bool {
    unsafe { core::mem::replace(&mut *core::ptr::addr_of_mut!(SKIP), false) }
}

/// Whether a skip was asked since the last reset (without clearing it): a skipped PObj's matrices are not cached.
pub fn skip_raised() -> bool {
    unsafe { SKIP }
}

/// Ask the caller not to draw the PObj being set up, and say so once per PObj.
pub unsafe fn skip(pobj: *const core::ffi::c_void, why: &str) {
    SKIP = true;
    // a fixed table, no heap: this runs inside the tick, where an allocation would land in the game arena a
    // rollback load rewinds. Past 64 distinct PObjs, the rest stay quiet.
    static mut SEEN: [usize; 64] = [0; 64];
    let seen = &mut *core::ptr::addr_of_mut!(SEEN);
    let key = pobj as usize;
    if let Some(slot) = seen.iter_mut().find(|s| **s == key || **s == 0) {
        if *slot == 0 {
            *slot = key;
            eprintln!("render: envelope PObj {pobj:p} not drawn: {why} (retail would halt here; said once per PObj)");
        }
    }
}

/// `jobj->envelopemtx` for drawing `pobj`: the joint's own matrix when it has one (always, for vanilla data); else
/// its rest-pose inverse written to `buf`; else identity in `buf` and the PObj is marked not to be drawn.
pub unsafe fn bind(pobj: *const core::ffi::c_void, j: *mut HSD_JObj, buf: &mut Mtx) -> *mut [f32; 4] {
    if j.is_null() {
        skip(pobj, "an envelope has no joint");
        *buf = IDENTITY;
        return buf.as_mut_ptr();
    }
    if !(*j).envelopemtx.is_null() {
        return (*j).envelopemtx.cast();
    }
    match rest_inverse(j) {
        Some(m) => {
            *buf = m;
            // once per joint (a fixed table, no heap: see skip), at most 16 joints
            let seen = &mut *core::ptr::addr_of_mut!(FALLBACKS);
            let key = j as usize;
            if let Some(slot) = seen.iter_mut().find(|s| **s == key || **s == 0) {
                if *slot == 0 {
                    *slot = key;
                    eprintln!("render: joint {j:p} has no inverse bind matrix (a skin dropped it); drawing with its rest-pose inverse");
                }
            }
        }
        None => {
            skip(pobj, "a joint has no inverse bind matrix and no usable rest pose");
            *buf = IDENTITY;
        }
    }
    buf.as_mut_ptr()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joint(s: [f32; 3], r: [f32; 3], t: [f32; 3]) -> HSD_Joint {
        let mut j = HSD_Joint::zeroed();
        j.scale = melee_types::Vec { x: s[0], y: s[1], z: s[2] };
        j.rotation = melee_types::Vec { x: r[0], y: r[1], z: r[2] };
        j.position = melee_types::Vec { x: t[0], y: t[1], z: t[2] };
        j
    }

    fn near_identity(m: &Mtx) -> bool {
        m.iter().enumerate().all(|(i, row)| row.iter().enumerate().all(|(k, v)| (v - if i == k { 1.0 } else { 0.0 }).abs() < 1e-4))
    }

    /// A three-joint chain: the fallback times the rest world is the identity, as a retail inverse bind matrix is.
    #[test]
    fn rest_inverse_undoes_the_rest_pose() {
        let a = joint([1.0; 3], [0.0, 0.0, 0.0], [0.0, 10.0, 0.0]);
        let b = joint([1.0; 3], [0.3, -0.2, 1.1], [2.0, 0.5, -1.0]);
        let c = joint([1.0, 1.0, 1.0], [-0.7, 0.4, 0.0], [0.0, 3.0, 0.25]);
        let inv = rest_inverse_of_chain(&[&a, &b, &c]).unwrap();
        let l = |d: &HSD_Joint| crate::hsd_mtx::srt(&v3(&d.scale), &v3(&d.rotation), &v3(&d.position), None);
        let w = concat(&concat(&l(&a), &l(&b)), &l(&c));
        assert!(near_identity(&concat(&inv, &w)));
    }

    /// Through loaded JObjs (`id` = descriptor, `parent` links): the same matrix; a JObj with an inverse bind matrix
    /// gets its own, untouched; a missing descriptor or a zero scale asks for the PObj to be skipped, never panics.
    #[test]
    fn bind_uses_own_then_rest_then_skips() {
        unsafe {
            let mut da = joint([1.0; 3], [0.0; 3], [0.0, 10.0, 0.0]);
            let mut db = joint([1.0; 3], [0.5, 0.0, 0.0], [1.0, 2.0, 3.0]);
            let mut ja = HSD_JObj::zeroed();
            let mut jb = HSD_JObj::zeroed();
            ja.id = (&mut da as *mut HSD_Joint) as usize as _;
            jb.id = (&mut db as *mut HSD_Joint) as usize as _;
            jb.parent = &mut ja;
            let pobj = 0x1234usize as *const core::ffi::c_void;
            let mut buf = [[0.0; 4]; 3];

            skip_reset();
            let p = bind(pobj, &mut jb, &mut buf);
            assert!(!skip_pending());
            let want = rest_inverse_of_chain(&[&da, &db]).unwrap();
            assert_eq!(*(p as *const Mtx), want);

            let mut own: Mtx = [[2.0, 0.0, 0.0, 1.0], [0.0, 2.0, 0.0, 1.0], [0.0, 0.0, 2.0, 1.0]];
            jb.envelopemtx = own.as_mut_ptr().cast();
            assert_eq!(bind(pobj, &mut jb, &mut buf), own.as_mut_ptr());
            assert!(!skip_pending());
            jb.envelopemtx = core::ptr::null_mut();

            ja.id = 0 as _;
            bind(pobj, &mut jb, &mut buf);
            assert!(skip_pending());
            assert_eq!(buf, IDENTITY);

            ja.id = (&mut da as *mut HSD_Joint) as usize as _;
            db.scale = melee_types::Vec { x: 0.0, y: 1.0, z: 1.0 };
            bind(pobj, &mut jb, &mut buf);
            assert!(skip_pending());

            bind(pobj, core::ptr::null_mut(), &mut buf);
            assert!(skip_pending());
            assert!(!skip_pending());
        }
    }

    /// A cyclic parent chain is refused, not walked forever.
    #[test]
    fn cyclic_chain_is_refused() {
        unsafe {
            let mut d = joint([1.0; 3], [0.0; 3], [0.0; 3]);
            let mut j = HSD_JObj::zeroed();
            j.id = (&mut d as *mut HSD_Joint) as usize as _;
            j.parent = &mut j;
            assert!(rest_inverse(&j).is_none());
        }
    }
}
