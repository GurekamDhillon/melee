//! Where a fighter's head, hands, feet... are, measured from the player's own disc: `Pl??Nr.dat`'s bind pose for the
//! sizes and PlCo's part tables for the bones. Each fighter is measured once, when a prop first needs it.

use super::disc_mesh::{decode_pobj, JointAt, Reader};
use super::model::{normalize3, Mat4, SocketId, SocketProfile};
use super::profile::{FIGHTER_COUNT, META};
use crate::arena::SysStatic;
use melee_runtime::dat::DatArchive;
use melee_types::*;
use std::vec::Vec;
use SocketId::*;

pub type Sockets = [Option<SocketProfile>; SocketId::COUNT];

/// The parts a socket may sit on, best first: not every fighter has every part.
const PARTS: [(SocketId, &[Fighter_Part]); 18] = [
    (Root, &[FtPart_TopN]),
    (Waist, &[FtPart_WaistN, FtPart_HipN]),
    (Chest, &[FtPart_BustN, FtPart_WaistN, FtPart_HipN]),
    (Neck, &[FtPart_NeckN, FtPart_HeadN, FtPart_BustN, FtPart_WaistN, FtPart_HipN]),
    (Head, &[FtPart_HeadN, FtPart_NeckN, FtPart_WaistN, FtPart_HipN]),
    (Face, &[FtPart_HeadN, FtPart_NeckN, FtPart_WaistN, FtPart_HipN]),
    (UpperArmL, &[FtPart_LShoulderJ, FtPart_LShoulderJA, FtPart_LShoulderN]),
    (UpperArmR, &[FtPart_RShoulderJ, FtPart_RShoulderJA, FtPart_RShoulderN]),
    (ForearmL, &[FtPart_LArmJ, FtPart_LShoulderJ]),
    (ForearmR, &[FtPart_RArmJ, FtPart_RShoulderJ]),
    (HandL, &[FtPart_LHandN, FtPart_LArmJ]),
    (HandR, &[FtPart_RHandN, FtPart_RArmJ]),
    (ThighL, &[FtPart_LLegJ, FtPart_LLegJA]),
    (ThighR, &[FtPart_RLegJ, FtPart_RLegJA]),
    (ShinL, &[FtPart_LKneeJ, FtPart_LLegJ]),
    (ShinR, &[FtPart_RKneeJ, FtPart_RLegJ]),
    (FootL, &[FtPart_LFootJ, FtPart_LFootJA, FtPart_LKneeJ]),
    (FootR, &[FtPart_RFootJ, FtPart_RFootJA, FtPart_RKneeJ]),
];

/// What the files do not say, found by looking at a hat on every fighter.
struct Look {
    /// The `parts[]` slot of the head, where the head part is a jaw or an empty joint.
    head: Option<usize>,
    /// Hat size and height against the measured head: ears, hair and a body that is all head throw the box off.
    hat: (f32, f32),
    /// The first tail joint; no part names it.
    tail: Option<usize>,
}

fn look(pl: &str) -> Look {
    let head = match pl { "Ys" => Some(38), "Gn" => Some(54), "Kb" => Some(5), "Pr" => Some(6), _ => None };
    let hat = match pl { "Fc" => (1.07, -0.34), "Kb" => (0.54, 0.107), "Pr" => (0.54, 0.10), "Gw" => (0.74, -0.105), _ => (1.0, 0.0) };
    let tail = match pl { "Fx" => Some(18), "Fc" => Some(17), "Pk" => Some(47), "Pc" => Some(43), "Mt" | "Ys" => Some(20), "Kp" => Some(25), _ => None };
    Look { head, hat, tail }
}

static MEASURED: SysStatic<[Option<&'static Sockets>; FIGHTER_COUNT]> = SysStatic::new(|| [None; FIGHTER_COUNT]);

/// Fighter `fk`'s sockets. Leaked once per fighter: a draw may hold them across a rollback load.
pub fn sockets(fk: usize) -> &'static Sockets {
    MEASURED.with(|m| {
        *m[fk].get_or_insert_with(|| {
            let read = |file: &str| crate::host::Host::try_get()?.disc.read_vanilla(file).ok();
            let measured = read("PlCo.dat").zip(read(&format!("Pl{}Nr.dat", META[fk].pl))).and_then(|(co, body)| measure(fk, &co, &body));
            Box::leak(Box::new(measured.unwrap_or_else(stand_in)))
        })
    })
}

/// Without a disc (unit tests): every socket on a joint of its own, one size.
fn stand_in() -> Sockets {
    std::array::from_fn(|i| (i < PARTS.len()).then(|| SocketProfile { bone: i as u8, part: i as u8, local: Mat4::IDENTITY, dimensions: [2.0; 3] }))
}

/// `parts[]` slot -> joint number. Kirby and the Links have slots with no joint of their own (`Fighter_804D6540`).
fn slot_joints(co: &Reader, common: usize, fk: usize, slots: usize) -> Option<Vec<Option<usize>>> {
    let skipped: Vec<usize> = match co.ptr_at(co.ptr_at(common + 0x14)? + 4 * fk) {
        Some(t) => {
            let list = co.ptr_at(t)?;
            (0..co.u32_at(t + 4)? as usize).filter_map(|i| co.d.get(list + 4 * i).map(|&p| p as usize)).collect()
        }
        None => Vec::new(),
    };
    let mut next = 0..;
    Some((0..slots).map(|p| if skipped.contains(&p) { None } else { next.next() }).collect())
}

struct Box3 {
    lo: [f32; 3],
    hi: [f32; 3],
}

impl Box3 {
    fn of<'a>(pts: impl Iterator<Item = &'a [f32; 3]>) -> Option<Self> {
        pts.fold(None, |b: Option<Self>, p| {
            let b = b.unwrap_or(Box3 { lo: *p, hi: *p });
            Some(Box3 { lo: std::array::from_fn(|i| b.lo[i].min(p[i])), hi: std::array::from_fn(|i| b.hi[i].max(p[i])) })
        })
    }

    fn size(&self) -> [f32; 3] {
        std::array::from_fn(|i| self.hi[i] - self.lo[i])
    }
}

/// The joint's bind matrix: the inverse of its inverse bind where the file has one.
fn binds(r: &Reader, joints: &[JointAt]) -> Vec<Mat4> {
    let inverse_bind = |j: &JointAt| {
        let m = r.ptr_at(j.at + 0x38)?;
        let row = |k: usize| Some([r.f32_at(m + 16 * k)?, r.f32_at(m + 16 * k + 4)?, r.f32_at(m + 16 * k + 8)?, r.f32_at(m + 16 * k + 12)?]);
        Mat4([row(0)?, row(1)?, row(2)?, [0.0, 0.0, 0.0, 1.0]]).inverse()
    };
    joints.iter().map(|j| inverse_bind(j).unwrap_or(j.world)).collect()
}

/// A corner of the body in the bind pose, and the joint that moves it most.
#[derive(Clone, Copy)]
pub(super) struct Corner {
    pub joint: usize,
    pub at: [f32; 3],
}

/// The body's triangles in the bind pose, without the parts that `hidden` names by their number.
fn body(r: &Reader, joints: &[JointAt], bind: &[Mat4], hidden: &[bool]) -> Vec<[Corner; 3]> {
    let mut out = Vec::new();
    let mut part = 0;
    for (i, j) in joints.iter().enumerate() {
        let flags = r.u32_at(j.at + 4).unwrap_or(0);
        let mut dobj = if flags & 0x4020 == 0 { r.ptr_at(j.at + 0x10) } else { None }; // JOBJ_SPLINE | JOBJ_PTCL
        while let Some(d) = dobj {
            let mut pobj = r.ptr_at(d + 0x0C).filter(|_| !hidden.get(part).is_some_and(|h| *h));
            part += 1;
            while let Some(p) = pobj {
                // POBJ_ENVELOPE: a list of envelopes, each (joint, weight) pairs; the heaviest joint owns the corner.
                let mut env = Vec::new();
                if r.u16_at(p + 0x0C).unwrap_or(0) & 0x3000 == 0x2000 {
                    let mut list = r.ptr_at(p + 0x14);
                    while let Some(mut pair) = list.and_then(|l| r.ptr_at(l)) {
                        let mut best = (0.0, i);
                        while let Some(jp) = r.ptr_at(pair) {
                            let w = r.f32_at(pair + 4).unwrap_or(0.0);
                            best = joints.iter().position(|k| k.at == jp).map_or(best, |k| if (w, k) > best { (w, k) } else { best });
                            pair += 8;
                        }
                        env.push(best);
                        list = list.map(|l| l + 4);
                    }
                }
                let mut tris = Vec::new();
                decode_pobj(r, p, &Mat4::IDENTITY, [1.0; 2], [0.0; 2], &mut tris);
                out.extend(tris.iter().map(|t| {
                    t.map(|v| {
                        let (w, joint) = if env.is_empty() { (1.0, i) } else { env.get(v.slot as usize).copied().unwrap_or((0.0, i)) };
                        // HSD_PObjSetupEnvelope: under the skeleton root one full weight is joint space, a blend model space.
                        let at = match (env.is_empty(), flags & 2 != 0) {
                            (false, true) if w >= 1.0 => bind[joint].transform_point(v.pos),
                            (false, true) => v.pos,
                            _ => bind[i].transform_point(v.pos),
                        };
                        Corner { joint, at }
                    })
                }));
                pobj = r.ptr_at(p + 0x04);
            }
            dobj = r.ptr_at(d + 0x04);
        }
    }
    out
}

/// A costume file's triangles, each corner in its joint's own space, and every joint's parent.
pub(super) fn skin(dat: &[u8], hidden: &[bool]) -> Option<(Vec<[Corner; 3]>, Vec<Option<usize>>)> {
    let dat = DatArchive::parse(dat).ok()?;
    let root = dat.publics.iter().find(|p| p.name.ends_with("_Share_joint"))?.offset as usize;
    let r = Reader::new(&dat);
    let joints = r.joints(root);
    let bind = binds(&r, &joints);
    let back: Vec<Mat4> = bind.iter().map(|b| b.inverse().unwrap_or(Mat4::IDENTITY)).collect();
    let tris = body(&r, &joints, &bind, hidden).into_iter().map(|t| t.map(|c| Corner { at: back[c.joint].transform_point(c.at), ..c })).collect();
    Some((tris, joints.iter().map(|j| j.parent).collect()))
}

/// Measure without a host, for the tests.
#[cfg(test)]
pub(super) fn measure_from(fk: usize, co: &[u8], costume: &[u8]) {
    let got = measure(fk, co, costume).unwrap();
    MEASURED.with(|m| m[fk] = Some(Box::leak(Box::new(got))));
}

#[cfg(test)]
pub(super) fn bind_pose(dat: &[u8]) -> Option<Vec<Mat4>> {
    let dat = DatArchive::parse(dat).ok()?;
    let root = dat.publics.iter().find(|p| p.name.ends_with("_Share_joint"))?.offset as usize;
    let r = Reader::new(&dat);
    Some(binds(&r, &r.joints(root)))
}

fn measure(fk: usize, co: &[u8], costume: &[u8]) -> Option<Sockets> {
    let (co, costume) = (DatArchive::parse(co).ok()?, DatArchive::parse(costume).ok()?);
    let root = |a: &DatArchive, end: &str| a.publics.iter().find(|p| p.name.ends_with(end)).map(|p| p.offset as usize);
    let common = root(&co, "ftLoadCommonData")?;
    let skeleton = root(&costume, "_Share_joint")?;
    let (co, r) = (Reader::new(&co), Reader::new(&costume));

    let table = co.ptr_at(co.ptr_at(common + 0x10)? + 4 * fk)?;
    let part_to_slot = co.ptr_at(table + 4)?;
    let joint_of = slot_joints(&co, common, fk, co.u32_at(table + 8)? as usize)?;
    let joints = r.joints(skeleton);
    let bind = binds(&r, &joints);
    let mut pts = vec![Vec::new(); joints.len()];
    body(&r, &joints, &bind, &[]).iter().flatten().for_each(|c| pts[c.joint].push(c.at));
    let whole = Box3::of(pts.iter().flatten())?;
    let tall = whole.size()[1].max(1.0);

    let on_part = |p: Fighter_Part| Some(*co.d.get(part_to_slot + p as usize)? as usize).filter(|&s| joint_of.get(s).copied().flatten().is_some());
    // The box of a joint's own corners, or of everything below it when it has fewer than `least` triangles.
    let box_of = |j: usize, least: usize| {
        if pts[j].len() >= 3 * least {
            return Box3::of(pts[j].iter());
        }
        let mut under = vec![false; joints.len()];
        under[j] = true;
        for k in j + 1..joints.len() {
            under[k] = joints[k].parent.is_some_and(|p| under[p]);
        }
        Box3::of(pts.iter().zip(&under).filter(|(_, u)| **u).flat_map(|(p, _)| p))
    };
    let place = |slot: usize, anchor: [f32; 3], size: [f32; 3]| {
        let j = joint_of[slot]?;
        let inv = bind.get(j)?.inverse()?;
        let mut local = inv.rotation();
        let at = inv.transform_point(anchor);
        (0..3).for_each(|i| local.0[i][3] = at[i]);
        Some(SocketProfile { bone: j as u8, part: slot as u8, local, dimensions: size.map(|d| d.max(0.5)) })
    };
    let at_bind = |j: usize| -> [f32; 3] { std::array::from_fn(|i| bind[j].0[i][3]) };

    let look = look(META[fk].pl);
    let mut out: Sockets = [None; SocketId::COUNT];
    for (id, parts) in PARTS {
        let mut slot = parts.iter().find_map(|&p| on_part(p)).unwrap_or(0);
        if matches!(id, Head | Face) {
            slot = look.head.unwrap_or(slot);
        }
        let j = (*joint_of.get(slot)?)?;
        let at = at_bind(j);
        out[id as usize] = match id {
            Root => place(slot, [0.0; 3], whole.size().map(|d| d.max(1.0))),
            Head | Face => {
                let b = box_of(j, 400).unwrap_or(Box3 { ..whole });
                let size = b.size();
                let (narrow, wide) = (size[0].min(size[2]), size[0].max(size[2]));
                let measured = 0.75 * if narrow > 0.5 { narrow } else { wide };
                let width = (measured * look.hat.0).max(0.8);
                if id == Head {
                    let y = b.hi[1] - (0.18 - look.hat.1) * measured;
                    place(slot, [at[0], y, 0.5 * (b.lo[2] + b.hi[2])], [width, (size[1] * look.hat.0).max(width), (size[2] * look.hat.0).max(0.75 * width)])
                } else {
                    let y = 0.5 * (b.lo[1] + b.hi[1]) + 0.08 * size[1];
                    place(slot, [at[0], y, b.hi[2]], [width, (0.5 * size[1]).max(0.6), (0.5 * size[2]).max(0.6)])
                }
            }
            _ => {
                // The hips' box is the whole body: keep a limb a limb.
                let most = tall * if matches!(id, Waist | Chest) { 0.45 } else { 0.28 };
                place(slot, at, box_of(j, 30).map_or([tall * 0.14; 3], |b| b.size().map(|d| d.clamp(0.6, most))))
            }
        };
    }
    if let Some(j) = look.tail {
        let slot = joint_of.iter().position(|&x| x == Some(j))?;
        out[Tail as usize] = place(slot, at_bind(j), box_of(j, 10)?.size().map(|d| d.clamp(0.8, tall * 0.35)));
    }
    if let Some(slot) = on_part(FtPart_RHandNb) {
        out[Weapon as usize] = place(slot, at_bind(joint_of[slot]?), [(tall * 0.16).max(1.2); 3]);
    }
    Some(out)
}

impl Mat4 {
    /// The nearest rotation to the upper 3x3 (polar decomposition, Higham's iteration).
    pub fn rotation(&self) -> Mat4 {
        let mut m = *self;
        (0..3).for_each(|i| m.0[i][3] = 0.0);
        for _ in 0..16 {
            let Some(inv) = m.inverse() else { break };
            let mut next = Mat4::IDENTITY;
            for i in 0..3 {
                for k in 0..3 {
                    next.0[i][k] = 0.5 * (m.0[i][k] + inv.0[k][i]);
                }
            }
            m = next;
        }
        for i in 0..3 {
            let v = normalize3([m.0[i][0], m.0[i][1], m.0[i][2]]);
            m.0[i][..3].copy_from_slice(&v);
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the disc (`GW_ISO_VANILLA`): every fighter has its eighteen sockets, sane ones.
    #[test]
    fn every_fighter_measures() {
        let Ok(iso) = std::env::var("GW_ISO_VANILLA") else { return };
        let mut disc = crate::gcm::Gcm::open(&iso).unwrap();
        let co = disc.read_vanilla("PlCo.dat").unwrap();
        for (fk, meta) in META.iter().enumerate() {
            let body = disc.read_vanilla(&format!("Pl{}Nr.dat", meta.pl)).unwrap();
            let got = measure(fk, &co, &body).unwrap_or_else(|| panic!("{}", meta.name));
            for (id, _) in PARTS {
                let s = got[id as usize].unwrap_or_else(|| panic!("{} {id:?}", meta.name));
                assert!(s.dimensions.iter().all(|d| (0.5..60.0).contains(d)), "{} {id:?} {:?}", meta.name, s.dimensions);
            }
            let world = |id: SocketId| got[id as usize].unwrap().dimensions[1];
            assert!(world(Root) >= world(Chest), "{}", meta.name);
        }
    }
}
