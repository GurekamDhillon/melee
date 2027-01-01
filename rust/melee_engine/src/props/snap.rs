//! 3D raycast surface snapping for the Toy Box Prop Editor.
//!
//! Casts a world-space ray from the Toy Box camera (driven either by mouse click/hover or the
//! controller surface-aim reticle) against the fighter's live animated calibrated [`SocketProfile`]
//! ellipsoids, returning the closest surface hit point, nearest bone socket, and surface-aligned
//! orientation so props snap naturally onto any part of the fighter's body.

use super::model::{normalize3, quat_from_euler_deg, Mat4, SocketId};
use super::{profile, render::collect_preorder};
use melee_runtime::jobj::JOBJ_MTX_DIRTY;
use melee_runtime::tu::jobj;
use melee_types::{HSD_JObj, Mtx};
use std::vec::Vec;

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn transform_vec(m: &Mat4, v: [f32; 3]) -> [f32; 3] {
    [
        m.0[0][0] * v[0] + m.0[0][1] * v[1] + m.0[0][2] * v[2],
        m.0[1][0] * v[0] + m.0[1][1] * v[1] + m.0[1][2] * v[2],
        m.0[2][0] * v[0] + m.0[2][1] * v[1] + m.0[2][2] * v[2],
    ]
}

/// Result of raycasting onto a fighter's calibrated anatomical surface.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceHit {
    pub socket: SocketId,
    /// Offset in canonical socket space (`+X` left, `+Y` up, `+Z` forward).
    pub local_pos: [f32; 3],
    /// Euler rotation `[pitch, yaw, roll]` in degrees aligning the prop's `+Y` axis with the surface normal.
    pub rotation_deg: [f32; 3],
    /// World-space contact point (for drawing the live 3D snap reticle).
    pub world_pos: [f32; 3],
    /// Unit world-space outward surface normal.
    pub world_normal: [f32; 3],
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

/// Intersect a ray `(ro, rd)` with an origin-centered axis-aligned ellipsoid of radii `rad`.
/// Returns `(t, hit_point, outward_unit_normal)` for the closest positive hit.
pub fn ray_ellipsoid(ro: [f32; 3], rd: [f32; 3], rad: [f32; 3]) -> Option<(f32, [f32; 3], [f32; 3])> {
    let rx = rad[0].max(0.15);
    let ry = rad[1].max(0.15);
    let rz = rad[2].max(0.15);
    let q_o = [ro[0] / rx, ro[1] / ry, ro[2] / rz];
    let q_d = [rd[0] / rx, rd[1] / ry, rd[2] / rz];

    let a = dot3(q_d, q_d);
    if a < 1e-8 {
        return None;
    }
    let b = 2.0 * dot3(q_o, q_d);
    let c = dot3(q_o, q_o) - 1.0;
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return None;
    }
    let s = disc.sqrt();
    let t0 = (-b - s) / (2.0 * a);
    let t1 = (-b + s) / (2.0 * a);
    let t = if t0 > 0.01 {
        t0
    } else if t1 > 0.01 {
        t1
    } else {
        return None;
    };
    let hit = [ro[0] + rd[0] * t, ro[1] + rd[1] * t, ro[2] + rd[2] * t];
    let normal = normalize3([hit[0] / (rx * rx), hit[1] / (ry * ry), hit[2] / (rz * rz)]);
    Some((t, hit, normal))
}

/// Compute Euler `[pitch, yaw, roll]` in degrees (Z * Y * X convention matching [`Mat4::from_euler_deg`])
/// that rotates canonical `+Y` (`[0, 1, 0]`) onto `unit_normal`.
pub fn align_up_to_normal_deg(unit_normal: [f32; 3]) -> [f32; 3] {
    let n = normalize3(unit_normal);
    // In Z * Y * X, rotating [0, 1, 0] with yaw=0 yields:
    //   X(p) * [0, 1, 0] = [0, cos p, sin p]
    //   Z(r) * [0, cos p, sin p] = [-sin r * cos p, cos r * cos p, sin p]
    // So sin(p) = n.z, and atan2(-n.x, n.y) = r!
    let pitch = n[2].clamp(-1.0, 1.0).asin();
    let roll = (-n[0]).atan2(n[1]);
    [pitch.to_degrees(), 0.0, roll.to_degrees()]
}

fn mtx_to_mat4(m: &Mtx) -> Mat4 {
    Mat4([
        [m[0][0], m[0][1], m[0][2], m[0][3]],
        [m[1][0], m[1][1], m[1][2], m[1][3]],
        [m[2][0], m[2][1], m[2][2], m[2][3]],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// Raycast from `(view, fov_deg, aspect, ndc_x, ndc_y)` against all calibrated anatomical sockets
/// of the fighter's live `HSD_JObj` tree. Skips `Root` and `Face` (preferring physical body parts:
/// Head, Chest, Waist, Arms, Hands, Legs, Feet, Tail, Weapon) unless nothing else hits.
pub unsafe fn raycast_fighter(
    fk: usize,
    root: *mut HSD_JObj,
    view: &Mtx,
    fov_deg: f32,
    aspect: f32,
    ndc_x: f32,
    ndc_y: f32,
) -> Option<SurfaceHit> {
    if root.is_null() {
        return None;
    }
    let prof = profile::by_fk(fk)?;
    let (ray_o, ray_d) = camera_ray(view, fov_deg, aspect, ndc_x, ndc_y);
    let mut joints: Vec<*mut HSD_JObj> = Vec::new();
    collect_preorder(root, &mut joints);

    let mut best: Option<(f32, SurfaceHit)> = None;
    for sock_id in prof.available_sockets() {
        // Skip abstract virtual sockets that overlap physical body parts during surface picking.
        if matches!(sock_id, SocketId::Root | SocketId::Face) {
            continue;
        }
        let Some(sp) = prof.socket(sock_id) else { continue };
        let Some(&bone_j) = joints.get(sp.bone as usize) else { continue };
        if bone_j.is_null() {
            continue;
        }
        if (*bone_j).flags & JOBJ_MTX_DIRTY != 0 {
            jobj::HSD_JObjSetupMatrix(bone_j);
        }
        let bone_world = mtx_to_mat4(&(*bone_j).mtx);
        let sock_world = bone_world.mul(&sp.local);
        let Some(inv) = sock_world.inverse() else { continue };

        let ro_l = inv.transform_point(ray_o);
        let rd_l = transform_vec(&inv, ray_d);
        let rad = [sp.dimensions[0] * 0.54, sp.dimensions[1] * 0.54, sp.dimensions[2] * 0.54];
        let Some((t, local_pos, local_n)) = ray_ellipsoid(ro_l, rd_l, rad) else { continue };

        // Distance in world units for fair comparison across differently scaled bones.
        let world_pos = sock_world.transform_point(local_pos);
        let dx = world_pos[0] - ray_o[0];
        let dy = world_pos[1] - ray_o[1];
        let dz = world_pos[2] - ray_o[2];
        let world_dist = (dx * dx + dy * dy + dz * dz).sqrt();
        if t <= 0.0 || best.is_some_and(|(d, _)| world_dist >= d) {
            continue;
        }
        let world_normal = normalize3(transform_vec(&sock_world, local_n));
        let rotation_deg = align_up_to_normal_deg(local_n);
        best = Some((
            world_dist,
            SurfaceHit {
                socket: sock_id,
                local_pos,
                rotation_deg,
                world_pos,
                world_normal,
            },
        ));
    }

    best.map(|(_, hit)| hit)
}

/// Build an orthonormal tangent basis `(tangent, bitangent)` around `unit_normal` (for drawing the snap ring).
pub fn tangent_basis(unit_normal: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let n = normalize3(unit_normal);
    let helper = if n[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let t = normalize3(cross3(helper, n));
    let b = normalize3(cross3(n, t));
    (t, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_hits_ellipsoid_and_aligns_normal() {
        let (t, hit, n) = ray_ellipsoid([0.0, 0.0, 10.0], [0.0, 0.0, -1.0], [2.0, 3.0, 1.5]).unwrap();
        assert!((t - 8.5).abs() < 1e-4);
        assert!((hit[2] - 1.5).abs() < 1e-4);
        assert!((n[2] - 1.0).abs() < 1e-4);

        // Verify Euler alignment maps [0, 1, 0] back to the surface normal.
        for test_n in [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [-0.577, 0.577, 0.577]] {
            let un = normalize3(test_n);
            let deg = align_up_to_normal_deg(un);
            let rot = Mat4::from_trs([0.0; 3], quat_from_euler_deg(deg), [1.0; 3]);
            let mapped = transform_vec(&rot, [0.0, 1.0, 0.0]);
            for i in 0..3 {
                assert!(
                    (mapped[i] - un[i]).abs() < 1e-3,
                    "normal {un:?} -> deg {deg:?} -> {mapped:?}"
                );
            }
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
