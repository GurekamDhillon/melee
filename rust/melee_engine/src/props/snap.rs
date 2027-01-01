//! Sliding a prop over a fighter's body: the posed body's triangles, what a ray from the camera meets on them, and how a
//! prop is carried from one place on the body to another.

use super::measure::{self, Corner};
use super::model::{normalize3, Mat4, SocketId};
use super::{profile, render::collect_preorder};
use melee_runtime::jobj::JOBJ_MTX_DIRTY;
use melee_runtime::tu::jobj;
use melee_types::{HSD_JObj, Mtx};
use std::vec::Vec;

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

/// A place on the body, in the world.
#[derive(Clone, Copy, Debug)]
pub struct Contact {
    /// The socket that moves with it.
    pub socket: SocketId,
    pub at: [f32; 3],
    /// Outwards, smoothed over a tenth of the fighter's height around.
    pub normal: [f32; 3],
}

/// A fighter's body: its triangles, each corner in its joint's own space.
pub struct Skin {
    fk: usize,
    tris: Vec<[Corner; 3]>,
    parents: Vec<Option<usize>>,
}

/// The body as it stands now.
pub struct Posed<'a> {
    skin: &'a Skin,
    tris: Vec<[[f32; 3]; 3]>,
    /// Each triangle's normal, as long as twice its area.
    normals: Vec<[f32; 3]>,
    joints: Vec<Mat4>,
}

impl Skin {
    /// `dat`: the fighter's costume file; `hidden`: the parts that are not seen at rest, by number.
    pub fn read(fk: usize, dat: &[u8], hidden: &[bool]) -> Option<Skin> {
        let (tris, parents) = measure::skin(dat, hidden)?;
        Some(Skin { fk, tris, parents })
    }

    /// # Safety
    /// `root` is a live tree with this fighter's skeleton.
    pub unsafe fn posed(&self, root: *mut HSD_JObj) -> Posed<'_> {
        let mut joints = Vec::new();
        collect_preorder(root, &mut joints);
        let world = joints.into_iter().map(|j| {
            if (*j).flags & JOBJ_MTX_DIRTY != 0 {
                jobj::HSD_JObjSetupMatrix(j);
            }
            mtx_to_mat4(&(*j).mtx)
        });
        self.pose(world.collect())
    }

    fn pose(&self, joints: Vec<Mat4>) -> Posed<'_> {
        let place = |c: Corner| joints.get(c.joint).map_or(c.at, |m| m.transform_point(c.at));
        let tris: Vec<_> = self.tris.iter().map(|t| t.map(place)).collect();
        let mut normals: Vec<_> = tris.iter().map(|[a, b, c]| cross(sub(*b, *a), sub(*c, *a))).collect();
        // which way round the file winds them: the body's volume is positive when they point outwards
        let volume: f32 = tris.iter().zip(&normals).map(|(t, n)| dot(t[0], *n)).sum();
        if volume < 0.0 {
            normals.iter_mut().for_each(|n| *n = n.map(|v| -v));
        }
        Posed { skin: self, tris, normals, joints }
    }
}

impl Posed<'_> {
    /// Socket space into the world.
    pub fn socket(&self, id: SocketId) -> Option<Mat4> {
        let s = profile::by_fk(self.skin.fk)?.socket_or_fallback(id);
        Some(self.joints.get(s.bone as usize)?.mul(&s.local))
    }

    /// The body along a ray: its near side, or with `far` the far side, where a cape hangs.
    pub fn under(&self, from: [f32; 3], dir: [f32; 3], far: bool) -> Option<Contact> {
        let mut best: Option<(f32, usize)> = None;
        for (i, &[a, b, c]) in self.tris.iter().enumerate() {
            // Moller-Trumbore
            let (e1, e2) = (sub(b, a), sub(c, a));
            let p = cross(dir, e2);
            let det = dot(e1, p);
            if det.abs() < 1e-9 {
                continue;
            }
            let s = sub(from, a);
            let u = dot(s, p) / det;
            let q = cross(s, e1);
            let v = dot(dir, q) / det;
            let t = dot(e2, q) / det;
            if u < 0.0 || v < 0.0 || u + v > 1.0 || t <= 0.0 {
                continue;
            }
            if best.is_none_or(|(d, _)| if far { t > d } else { t < d }) {
                best = Some((t, i));
            }
        }
        let (t, i) = best?;
        Some(self.contact(i, std::array::from_fn(|k| from[k] + dir[k] * t)))
    }

    /// The corner of the body closest to a point.
    pub fn nearest(&self, p: [f32; 3]) -> Option<Contact> {
        let away = |q: [f32; 3]| dot(sub(q, p), sub(q, p));
        let corners = self.tris.iter().enumerate().flat_map(|(i, t)| t.iter().map(move |&q| (i, q)));
        let (i, q) = corners.min_by(|a, b| away(a.1).total_cmp(&away(b.1)))?;
        Some(self.contact(i, q))
    }

    fn contact(&self, tri: usize, at: [f32; 3]) -> Contact {
        let own = self.normals[tri];
        // the triangles around that face the same way: feathers and folds would throw a hat about
        let [low, high] = self.bounds();
        let reach = (0.1 * (high[1] - low[1])).max(0.1);
        let mut sum = own;
        for (t, n) in self.tris.iter().zip(&self.normals) {
            let d = sub(t[0], at);
            let w = 1.0 - dot(d, d) / (reach * reach);
            if w > 0.0 && dot(*n, own) > 0.0 {
                sum = std::array::from_fn(|i| sum[i] + n[i] * w);
            }
        }
        Contact { socket: self.socket_of(self.skin.tris[tri][0].joint, at), at, normal: normalize3(sum) }
    }

    /// The lowest and the highest corner of the box around it.
    pub fn bounds(&self) -> [[f32; 3]; 2] {
        let pick = |from: f32, of: fn(f32, f32) -> f32| std::array::from_fn(|i| self.tris.iter().flatten().map(|p| p[i]).fold(from, of));
        [pick(f32::MAX, f32::min), pick(f32::MIN, f32::max)]
    }

    /// The socket on the joint or the first one above it: a finger is the hand's, hair the head's.
    fn socket_of(&self, joint: usize, at: [f32; 3]) -> SocketId {
        let Some(p) = profile::by_fk(self.skin.fk) else { return SocketId::Root };
        let body = p.available_sockets().into_iter().filter(|s| !matches!(s, SocketId::Root | SocketId::Face | SocketId::Weapon));
        let sockets: Vec<_> = body.filter_map(|id| Some((id, p.socket(id)?.bone as usize))).collect();
        let away = |id: SocketId| self.socket(id).map_or(f32::MAX, |m| dot(sub([m.0[0][3], m.0[1][3], m.0[2][3]], at), sub([m.0[0][3], m.0[1][3], m.0[2][3]], at)));
        let closest = |of: &mut dyn Iterator<Item = SocketId>| of.min_by(|a, b| away(*a).total_cmp(&away(*b)));
        let mut up = Some(joint);
        while let Some(j) = up {
            if let Some(id) = closest(&mut sockets.iter().filter(|s| s.1 == j).map(|s| s.0)) {
                return id;
            }
            up = self.skin.parents.get(j).copied().flatten();
        }
        closest(&mut sockets.iter().map(|s| s.0)).unwrap_or(SocketId::Root)
    }
}

/// What moves a prop along when its place on the body goes from one contact to another: no more turn than the surface's.
pub fn carry(from: &Contact, to: &Contact) -> Mat4 {
    let axis = cross(from.normal, to.normal);
    let (s, c) = (dot(axis, axis).sqrt(), dot(from.normal, to.normal));
    let turn = if s < 1e-5 { Mat4::IDENTITY } else { Mat4::turn(axis.map(|v| v / s), s.atan2(c)) };
    about(from.at, to.at, &turn)
}

/// `turn` about a point that goes to another place.
pub fn about(from: [f32; 3], to: [f32; 3], turn: &Mat4) -> Mat4 {
    let back = turn.transform_point(from);
    let mut m = *turn;
    (0..3).for_each(|i| m.0[i][3] = to[i] - back[i]);
    m
}

/// Convert a camera view matrix (`HSD_CObj.view_mtx`), FOV (degrees), aspect ratio, and
/// viewport NDC (`ndc_x, ndc_y` in `[-1, 1]`, `+Y` up) into a world-space ray `(origin, unit_dir)`.
pub fn camera_ray(view: &Mtx, fov_deg: f32, aspect: f32, ndc_x: f32, ndc_y: f32) -> ([f32; 3], [f32; 3]) {
    // `view` is a rigid world->view 3x4 matrix [R | t], so inverse is [R^T | -R^T * t].
    let r = [
        [view[0][0], view[0][1], view[0][2]],
        [view[1][0], view[1][1], view[1][2]],
        [view[2][0], view[2][1], view[2][2]],
    ];
    let t = [view[0][3], view[1][3], view[2][3]];
    let origin = [
        -(r[0][0] * t[0] + r[1][0] * t[1] + r[2][0] * t[2]),
        -(r[0][1] * t[0] + r[1][1] * t[1] + r[2][1] * t[2]),
        -(r[0][2] * t[0] + r[1][2] * t[1] + r[2][2] * t[2]),
    ];
    let half_h = (fov_deg.to_radians() * 0.5).tan();
    let half_w = half_h * aspect;
    let dir_v = normalize3([ndc_x * half_w, ndc_y * half_h, -1.0]);
    let dir_w = normalize3([
        r[0][0] * dir_v[0] + r[1][0] * dir_v[1] + r[2][0] * dir_v[2],
        r[0][1] * dir_v[0] + r[1][1] * dir_v[1] + r[2][1] * dir_v[2],
        r[0][2] * dir_v[0] + r[1][2] * dir_v[1] + r[2][2] * dir_v[2],
    ]);
    (origin, dir_w)
}

fn mtx_to_mat4(m: &Mtx) -> Mat4 {
    Mat4([
        [m[0][0], m[0][1], m[0][2], m[0][3]],
        [m[1][0], m[1][1], m[1][2], m[1][3]],
        [m[2][0], m[2][1], m[2][2], m[2][3]],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// Build an orthonormal tangent basis `(tangent, bitangent)` around `unit_normal` (for drawing the snap ring).
pub fn tangent_basis(unit_normal: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let n = normalize3(unit_normal);
    let helper = if n[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let t = normalize3(cross(helper, n));
    let b = normalize3(cross(n, t));
    (t, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prop_is_carried_with_the_surface() {
        let on = |at, normal| Contact { socket: SocketId::Head, at, normal };
        let m = carry(&on([0.0, 2.0, 0.0], [0.0, 1.0, 0.0]), &on([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
        // a hat half above the top of a head is half beside its left
        let p = m.transform_point([0.0, 2.5, 0.0]);
        assert!((0..3).all(|i| (p[i] - [1.5, 0.0, 0.0][i]).abs() < 1e-5), "{p:?}");
    }

    /// Needs the disc (`GW_ISO_VANILLA`): from the front, a ray at every fighter's middle meets its front.
    #[test]
    fn every_body_can_be_touched() {
        let Ok(iso) = std::env::var("GW_ISO_VANILLA") else { return };
        let mut disc = crate::gcm::Gcm::open(&iso).unwrap();
        let co = disc.read_vanilla("PlCo.dat").unwrap();
        for p in profile::PROFILES.iter() {
            let dat = disc.read_vanilla(&format!("Pl{}Nr.dat", p.pl)).unwrap();
            measure::measure_from(p.fk, &co, &dat);
            let skin = Skin::read(p.fk, &dat, &[]).unwrap();
            let posed = skin.pose(measure::bind_pose(&dat).unwrap());
            // online, a prop stays where it was put: no part of the body is out of its reach
            for (t, c) in posed.tris.iter().zip(&skin.tris) {
                let back = posed.socket(posed.socket_of(c[0].joint, t[0])).unwrap().inverse().unwrap();
                assert!(back.transform_point(t[0]).iter().all(|v| v.abs() <= p.reach()), "{}", p.name);
            }
            let n = posed.tris.len() as f32;
            let middle = posed.tris.iter().fold([0.0; 3], |a, t| std::array::from_fn(|i| a[i] + t[0][i] / n));
            let hit = posed.under([middle[0], middle[1], 100.0], [0.0, 0.0, -1.0], false).unwrap_or_else(|| panic!("{}", p.name));
            assert!(hit.normal[2] > -0.5, "{} {hit:?}", p.name);
            let back = posed.under([hit.at[0], hit.at[1], 100.0], [0.0, 0.0, -1.0], true).unwrap();
            assert!(back.at[2] <= hit.at[2], "{}", p.name);
            let near = posed.nearest(hit.at).unwrap();
            assert!(dot(sub(near.at, hit.at), sub(near.at, hit.at)).sqrt() < 4.0, "{}", p.name);
        }
    }

    #[test]
    fn camera_ray_center_points_negative_z() {
        let view: Mtx = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, -5.0],
            [0.0, 0.0, 1.0, -30.0],
        ];
        let (o, d) = camera_ray(&view, 32.0, 4.0 / 3.0, 0.0, 0.0);
        assert!((o[1] - 5.0).abs() < 1e-4);
        assert!((o[2] - 30.0).abs() < 1e-4);
        assert!((d[2] + 1.0).abs() < 1e-4);
    }
}
