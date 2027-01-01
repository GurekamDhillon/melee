//! Core data model and 3D transform math for the Toy Box Props construction system.
//!
//! Designed as a construction kit from day 1: universal props attach to standardized fighter sockets
//! OR parent to other placed props (`Parent::Prop`), with 9-DOF spatial controls, fit modes,
//! colour tinting, and deterministic recipe serialization.

use super::profile::FighterProfile;
use std::collections::HashSet;

pub const MAX_PROPS_PER_FIGHTER: usize = 32;
/// A prop as large as on a head is eight times its scale on some hands.
pub const MIN_PROP_SCALE: f32 = 0.005;
pub const MAX_PROP_SCALE: f32 = 40.0;
pub const MAX_PROP_OFFSET: f32 = 24.0;
/// Competitive online bounds preventing giant or far-detached props from obscuring attacks/hurtboxes.
pub const ONLINE_MAX_POS: f32 = 6.0;
pub const ONLINE_MIN_SCALE: f32 = 0.15;
pub const ONLINE_MAX_SCALE: f32 = 2.2;

/// Standardized virtual attachment sockets exposed by every fighter's [`super::profile::FighterProfile`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum SocketId {
    Root = 0,
    Waist = 1,
    Chest = 2,
    Neck = 3,
    Head = 4,
    Face = 5,
    UpperArmL = 6,
    UpperArmR = 7,
    ForearmL = 8,
    ForearmR = 9,
    HandL = 10,
    HandR = 11,
    ThighL = 12,
    ThighR = 13,
    ShinL = 14,
    ShinR = 15,
    FootL = 16,
    FootR = 17,
    Tail = 18,
    Weapon = 19,
}

impl SocketId {
    pub const COUNT: usize = 20;

    pub const ALL: [SocketId; Self::COUNT] = [
        Self::Root,
        Self::Waist,
        Self::Chest,
        Self::Neck,
        Self::Head,
        Self::Face,
        Self::UpperArmL,
        Self::UpperArmR,
        Self::ForearmL,
        Self::ForearmR,
        Self::HandL,
        Self::HandR,
        Self::ThighL,
        Self::ThighR,
        Self::ShinL,
        Self::ShinR,
        Self::FootL,
        Self::FootR,
        Self::Tail,
        Self::Weapon,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Waist => "waist",
            Self::Chest => "chest",
            Self::Neck => "neck",
            Self::Head => "head",
            Self::Face => "face",
            Self::UpperArmL => "upper_arm_l",
            Self::UpperArmR => "upper_arm_r",
            Self::ForearmL => "forearm_l",
            Self::ForearmR => "forearm_r",
            Self::HandL => "hand_l",
            Self::HandR => "hand_r",
            Self::ThighL => "thigh_l",
            Self::ThighR => "thigh_r",
            Self::ShinL => "shin_l",
            Self::ShinR => "shin_r",
            Self::FootL => "foot_l",
            Self::FootR => "foot_r",
            Self::Tail => "tail",
            Self::Weapon => "weapon",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Root => "Root",
            Self::Waist => "Waist",
            Self::Chest => "Chest",
            Self::Neck => "Neck",
            Self::Head => "Head",
            Self::Face => "Face",
            Self::UpperArmL => "Upper Arm L",
            Self::UpperArmR => "Upper Arm R",
            Self::ForearmL => "Forearm L",
            Self::ForearmR => "Forearm R",
            Self::HandL => "Hand L",
            Self::HandR => "Hand R",
            Self::ThighL => "Thigh L",
            Self::ThighR => "Thigh R",
            Self::ShinL => "Shin L",
            Self::ShinR => "Shin R",
            Self::FootL => "Foot L",
            Self::FootR => "Foot R",
            Self::Tail => "Tail",
            Self::Weapon => "Weapon",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }

    /// Left/right counterpart for symmetrical duplication.
    pub const fn mirror(self) -> Self {
        match self {
            Self::UpperArmL => Self::UpperArmR,
            Self::UpperArmR => Self::UpperArmL,
            Self::ForearmL => Self::ForearmR,
            Self::ForearmR => Self::ForearmL,
            Self::HandL => Self::HandR,
            Self::HandR => Self::HandL,
            Self::ThighL => Self::ThighR,
            Self::ThighR => Self::ThighL,
            Self::ShinL => Self::ShinR,
            Self::ShinR => Self::ShinL,
            Self::FootL => Self::FootR,
            Self::FootR => Self::FootL,
            other => other,
        }
    }
}

/// Calibrated virtual socket on a specific fighter's skeleton.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SocketProfile {
    /// Pre-order `HSD_JObj` index inside `Pl??Nr.dat` (Toy Box and the Slippi export).
    pub bone: u8,
    /// `Fighter.parts[]` index inside a live match (differs from `bone` on Kirby, Link, Young Link).
    pub part: u8,
    /// Socket space (`+X` the fighter's left, `+Y` up, `+Z` forward, at the anchor) into the bone's own space.
    pub local: Mat4,
    /// Approximate anatomical dimensions `[width, height, depth]` in canonical space (Melee units).
    pub dimensions: [f32; 3],
}

/// How a universal prop automatically adapts its default size to a fighter's [`SocketProfile`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitMode {
    Absolute,
    MatchWidth,
    MatchHeight,
    MatchDepth,
    MatchLargestDimension,
    StretchToFit,
}

impl FitMode {
    pub fn scale_for(self, dims: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Absolute => [1.0, 1.0, 1.0],
            Self::MatchWidth => [dims[0]; 3],
            Self::MatchHeight => [dims[1]; 3],
            Self::MatchDepth => [dims[2]; 3],
            Self::MatchLargestDimension => [dims[0].max(dims[1]).max(dims[2]); 3],
            Self::StretchToFit => dims,
        }
    }
}

/// Browsing categories for the universal prop catalog. Purely organizational: any prop fits any socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PropCategory {
    Headwear,
    Eyewear,
    Jewellery,
    Back,
    Handheld,
    Novelty,
    Decorative,
    Primitive,
    Animated,
    Atmospheric,
    MeleeItem,
}

impl PropCategory {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Headwear => "Headwear",
            Self::Eyewear => "Eyewear",
            Self::Jewellery => "Jewellery",
            Self::Back => "Back",
            Self::Handheld => "Handheld",
            Self::Novelty => "Novelty",
            Self::Decorative => "Decorative",
            Self::Primitive => "Primitive",
            Self::Animated => "Animated",
            Self::Atmospheric => "Atmospheric",
            Self::MeleeItem => "Melee Item",
        }
    }
}

/// What a placed prop is attached to: either a standardized fighter socket or another placed prop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Parent {
    Socket(SocketId),
    Prop(u32),
}

/// Cosmetic attachment behaviour (strictly render-side, never touches simulation).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Behaviour {
    #[default]
    Rigid,
    Spin,
    Hover,
    Orbit,
    Spring,
    Pendulum,
}

impl Behaviour {
    pub const ALL: [Self; 6] = [
        Self::Rigid,
        Self::Spin,
        Self::Hover,
        Self::Orbit,
        Self::Spring,
        Self::Pendulum,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Rigid => "Still",
            Self::Spin => "Spin",
            Self::Hover => "Hover",
            Self::Orbit => "Orbit",
            Self::Spring => "Spring",
            Self::Pendulum => "Swing",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Rigid => "rigid",
            Self::Spin => "spin",
            Self::Hover => "hover",
            Self::Orbit => "orbit",
            Self::Spring => "spring",
            Self::Pendulum => "pendulum",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.key() == s)
    }

    pub fn step(self, dir: i32) -> Self {
        let cur = Self::ALL.iter().position(|&b| b == self).unwrap_or(0) as i32;
        Self::ALL[(cur + dir).rem_euclid(Self::ALL.len() as i32) as usize]
    }
}

/// One placed prop instance in a fighter's cosmetic loadout.
#[derive(Clone, Debug, PartialEq)]
pub struct PropInstance {
    pub id: u32,
    pub prop: String,
    pub parent: Parent,
    /// Offset in parent space (canonical Melee units for sockets, or parent-local units for child props).
    pub position: [f32; 3],
    /// Euler rotation `[pitch, yaw, roll]` in degrees (applied Z * Y * X).
    pub rotation_deg: [f32; 3],
    /// Per-axis scale multipliers relative to the prop's fitted size.
    pub scale: [f32; 3],
    /// Multiplicative RGBA colour tint (`[255, 255, 255, 255]` preserves authored prop colours).
    pub tint: [u8; 4],
    pub visible: bool,
    pub behaviour: Behaviour,
}

impl PropInstance {
    pub fn new(id: u32, prop: impl Into<String>, socket: SocketId) -> Self {
        Self {
            id,
            prop: prop.into(),
            parent: Parent::Socket(socket),
            position: [0.0, 0.0, 0.0],
            rotation_deg: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            tint: [255, 255, 255, 255],
            visible: true,
            behaviour: Behaviour::Rigid,
        }
    }

    pub fn clamped(mut self) -> Self {
        for i in 0..3 {
            if !self.position[i].is_finite() {
                self.position[i] = 0.0;
            }
            self.position[i] = self.position[i].clamp(-MAX_PROP_OFFSET, MAX_PROP_OFFSET);
            if !self.rotation_deg[i].is_finite() {
                self.rotation_deg[i] = 0.0;
            }
            self.rotation_deg[i] = (self.rotation_deg[i] + 180.0).rem_euclid(360.0) - 180.0;
            if !self.scale[i].is_finite() {
                self.scale[i] = 1.0;
            }
            let sign = if self.scale[i] < 0.0 { -1.0 } else { 1.0 };
            self.scale[i] = sign * self.scale[i].abs().clamp(MIN_PROP_SCALE, MAX_PROP_SCALE);
        }
        self
    }

    pub fn with_behaviour(mut self, behaviour: Behaviour) -> Self {
        self.behaviour = behaviour;
        self
    }

    /// Tighter competitive bounds applied to online/opponent prop recipes so oversized or detached
    /// props can never obscure a fighter's hurtbox or attacks during netplay.
    pub fn clamp_online(mut self, on: &FighterProfile) -> Self {
        self = self.clamped();
        let (reach, fit) = (on.reach(), on.fit(&self.prop, self.parent));
        for i in 0..3 {
            self.position[i] = self.position[i].clamp(-reach, reach);
            let sign = if self.scale[i] < 0.0 { -1.0 } else { 1.0 };
            self.scale[i] = sign * (self.scale[i].abs() * fit[i]).clamp(ONLINE_MIN_SCALE, ONLINE_MAX_SCALE) / fit[i];
        }
        self
    }

    /// Local TRS matrix for this instance's manual transform.
    pub fn local_matrix(&self) -> Mat4 {
        let q = quat_from_euler_deg(self.rotation_deg);
        Mat4::from_trs(self.position, q, self.scale)
    }
}

/// Resolved bone-space placement of a [`PropInstance`] after walking any `Parent::Prop` chain.
#[derive(Clone, Copy, Debug)]
pub struct ResolvedProp {
    pub socket: SocketId,
    /// Full transform from prop-mesh space into the target bone's local space.
    pub bone_local: Mat4,
}

/// Resolve an instance's root socket and full bone-local transform, guarding against cycles or missing parents.
pub fn resolve_instance(
    profile: &super::profile::FighterProfile,
    all: &[PropInstance],
    inst: &PropInstance,
    prop_fit: impl Fn(&str) -> (FitMode, Mat4),
) -> Option<ResolvedProp> {
    // Walk up the parent chain (with cycle protection) to build [root_most .. inst].
    let mut chain: Vec<&PropInstance> = Vec::with_capacity(8);
    let mut seen: HashSet<u32> = HashSet::new();
    let mut cur = inst;
    let root_socket = loop {
        if !seen.insert(cur.id) {
            return None; // cycle
        }
        chain.push(cur);
        match cur.parent {
            Parent::Socket(s) => break s,
            Parent::Prop(pid) => {
                cur = all.iter().find(|p| p.id == pid)?;
            }
        }
    };
    let sock = profile.socket_or_fallback(root_socket);
    let mut m = sock.local;
    for (depth, node) in chain.into_iter().rev().enumerate() {
        let (fit_mode, default_mtx) = prop_fit(&node.prop);
        let node_local = node.local_matrix();
        // Only the root prop (attached directly to the socket) applies the socket's FitMode scale;
        // child props inherit their parent's already-fitted coordinate frame so nested props don't compound-scale.
        m = if depth == 0 {
            let fit = fit_mode.scale_for(sock.dimensions);
            m.mul(&node_local).mul(&Mat4::from_scale(fit)).mul(&default_mtx)
        } else {
            m.mul(&node_local).mul(&default_mtx)
        };
    }
    Some(ResolvedProp { socket: root_socket, bone_local: m })
}

// ---- Minimal, zero-dependency 3D math (row-major 4x4, unit quaternions [x, y, z, w]) ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Mat4 {
    pub const IDENTITY: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    pub fn from_scale(s: [f32; 3]) -> Self {
        Self([
            [s[0], 0.0, 0.0, 0.0],
            [0.0, s[1], 0.0, 0.0],
            [0.0, 0.0, s[2], 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    pub fn from_trs(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> Self {
        let r = quat_to_mat3(q);
        Self([
            [r[0][0] * s[0], r[0][1] * s[1], r[0][2] * s[2], t[0]],
            [r[1][0] * s[0], r[1][1] * s[1], r[1][2] * s[2], t[1]],
            [r[2][0] * s[0], r[2][1] * s[1], r[2][2] * s[2], t[2]],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// A turn of `angle` radians about a unit axis.
    pub fn turn([x, y, z]: [f32; 3], angle: f32) -> Self {
        let (s, c) = (0.5 * angle).sin_cos();
        Self::from_trs([0.0; 3], [x * s, y * s, z * s, c], [1.0; 3])
    }

    pub fn mul(&self, rhs: &Self) -> Self {
        let mut out = [[0.0f32; 4]; 4];
        for r in 0..4 {
            for c in 0..4 {
                out[r][c] = self.0[r][0] * rhs.0[0][c]
                    + self.0[r][1] * rhs.0[1][c]
                    + self.0[r][2] * rhs.0[2][c]
                    + self.0[r][3] * rhs.0[3][c];
            }
        }
        Self(out)
    }

    /// Invert a general affine 4x4 matrix `[A | t; 0 0 0 1]` (using 3x3 cofactor inverse).
    pub fn inverse(&self) -> Option<Self> {
        let a = self.0;
        let c00 = a[1][1] * a[2][2] - a[1][2] * a[2][1];
        let c01 = -(a[1][0] * a[2][2] - a[1][2] * a[2][0]);
        let c02 = a[1][0] * a[2][1] - a[1][1] * a[2][0];

        let det = a[0][0] * c00 + a[0][1] * c01 + a[0][2] * c02;
        if det.abs() < 1e-7 {
            return None;
        }
        let inv_det = 1.0 / det;

        let c10 = -(a[0][1] * a[2][2] - a[0][2] * a[2][1]);
        let c11 = a[0][0] * a[2][2] - a[0][2] * a[2][0];
        let c12 = -(a[0][0] * a[2][1] - a[0][1] * a[2][0]);

        let c20 = a[0][1] * a[1][2] - a[0][2] * a[1][1];
        let c21 = -(a[0][0] * a[1][2] - a[0][2] * a[1][0]);
        let c22 = a[0][0] * a[1][1] - a[0][1] * a[1][0];

        let r = [
            [c00 * inv_det, c10 * inv_det, c20 * inv_det],
            [c01 * inv_det, c11 * inv_det, c21 * inv_det],
            [c02 * inv_det, c12 * inv_det, c22 * inv_det],
        ];
        let t = [a[0][3], a[1][3], a[2][3]];
        let it = [
            -(r[0][0] * t[0] + r[0][1] * t[1] + r[0][2] * t[2]),
            -(r[1][0] * t[0] + r[1][1] * t[1] + r[1][2] * t[2]),
            -(r[2][0] * t[0] + r[2][1] * t[1] + r[2][2] * t[2]),
        ];
        Some(Self([
            [r[0][0], r[0][1], r[0][2], it[0]],
            [r[1][0], r[1][1], r[1][2], it[1]],
            [r[2][0], r[2][1], r[2][2], it[2]],
            [0.0, 0.0, 0.0, 1.0],
        ]))
    }

    pub fn transform_point(&self, p: [f32; 3]) -> [f32; 3] {
        [
            self.0[0][0] * p[0] + self.0[0][1] * p[1] + self.0[0][2] * p[2] + self.0[0][3],
            self.0[1][0] * p[0] + self.0[1][1] * p[1] + self.0[1][2] * p[2] + self.0[1][3],
            self.0[2][0] * p[0] + self.0[2][1] * p[1] + self.0[2][2] * p[2] + self.0[2][3],
        ]
    }

    /// Transform a direction/normal using the inverse-transpose (cofactor) of the upper 3x3,
    /// so non-uniform scaling and negative-scale mirroring preserve valid outward normals.
    pub fn transform_normal(&self, n: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
        let c01 = -(m[1][0] * m[2][2] - m[1][2] * m[2][0]);
        let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
        let c10 = -(m[0][1] * m[2][2] - m[0][2] * m[2][1]);
        let c11 = m[0][0] * m[2][2] - m[0][2] * m[2][0];
        let c12 = -(m[0][0] * m[2][1] - m[0][1] * m[2][0]);
        let c20 = m[0][1] * m[1][2] - m[0][2] * m[1][1];
        let c21 = -(m[0][0] * m[1][2] - m[0][2] * m[1][0]);
        let c22 = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
        let sign = if det < 0.0 { -1.0 } else { 1.0 };
        let v = [
            sign * (c00 * n[0] + c01 * n[1] + c02 * n[2]),
            sign * (c10 * n[0] + c11 * n[1] + c12 * n[2]),
            sign * (c20 * n[0] + c21 * n[1] + c22 * n[2]),
        ];
        normalize3(v)
    }
}

pub fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-6 { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 1.0, 0.0] }
}

/// Convert Euler angles `[pitch_x, yaw_y, roll_z]` in degrees to a unit quaternion `[x, y, z, w]`
/// with intrinsic Z * Y * X order.
pub fn quat_from_euler_deg(deg: [f32; 3]) -> [f32; 4] {
    let [rx, ry, rz] = deg.map(|d| d.to_radians() * 0.5);
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    let q = [
        sx * cy * cz - cx * sy * sz,
        cx * sy * cz + sx * cy * sz,
        cx * cy * sz - sx * sy * cz,
        cx * cy * cz + sx * sy * sz,
    ];
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l > 1e-6 { q.map(|v| v / l) } else { [0.0, 0.0, 0.0, 1.0] }
}

/// The `[pitch, yaw, roll]` in degrees that [`quat_from_euler_deg`] turns into this rotation matrix.
pub fn euler_deg(m: &Mat4) -> [f32; 3] {
    let r = &m.0;
    [r[2][1].atan2(r[2][2]), (-r[2][0]).clamp(-1.0, 1.0).asin(), r[1][0].atan2(r[0][0])].map(f32::to_degrees)
}

pub fn quat_to_mat3([x, y, z, w]: [f32; 4]) -> [[f32; 3]; 3] {
    let (xx, yy, zz) = (x * x, y * y, z * z);
    let (xy, xz, yz) = (x * y, x * z, y * z);
    let (wx, wy, wz) = (w * x, w * y, w * z);
    [
        [1.0 - 2.0 * (yy + zz), 2.0 * (xy - wz), 2.0 * (xz + wy)],
        [2.0 * (xy + wz), 1.0 - 2.0 * (xx + zz), 2.0 * (yz - wx)],
        [2.0 * (xz - wy), 2.0 * (yz + wx), 1.0 - 2.0 * (xx + yy)],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::props::profile::by_fk;

    #[test]
    fn socket_keys_round_trip_and_mirror() {
        for s in SocketId::ALL {
            assert_eq!(SocketId::from_key(s.key()), Some(s));
            assert_eq!(s.mirror().mirror(), s);
        }
        assert_eq!(SocketId::HandL.mirror(), SocketId::HandR);
        assert_eq!(SocketId::Head.mirror(), SocketId::Head);
    }

    #[test]
    fn parenting_chain_moves_children_and_blocks_cycles() {
        let falco = by_fk(22).unwrap();
        let mut hat = PropInstance::new(1, "traffic_cone", SocketId::Head);
        hat.position = [0.0, 1.0, 0.0];
        let mut duck = PropInstance::new(2, "traffic_cone", SocketId::Head);
        duck.parent = Parent::Prop(1);
        duck.position = [0.0, 0.5, 0.0];
        let list = [hat.clone(), duck.clone()];
        let r_hat = resolve_instance(falco, &list, &list[0], |_| (FitMode::MatchWidth, Mat4::IDENTITY)).unwrap();
        let r_duck = resolve_instance(falco, &list, &list[1], |_| (FitMode::MatchWidth, Mat4::IDENTITY)).unwrap();
        assert_eq!(r_hat.socket, SocketId::Head);
        assert_eq!(r_duck.socket, SocketId::Head);
        // Duck sits above hat in bone-local Y and does NOT double-multiply the socket's FitMode scale.
        assert!(r_duck.bone_local.0[1][3] > r_hat.bone_local.0[1][3]);
        let hat_sx = (r_hat.bone_local.0[0][0].powi(2) + r_hat.bone_local.0[1][0].powi(2) + r_hat.bone_local.0[2][0].powi(2)).sqrt();
        let duck_sx = (r_duck.bone_local.0[0][0].powi(2) + r_duck.bone_local.0[1][0].powi(2) + r_duck.bone_local.0[2][0].powi(2)).sqrt();
        assert!((duck_sx - hat_sx).abs() < 1e-4, "child scale {duck_sx} should match parent scale {hat_sx}");

        // Cycle protection: 1 -> 2 -> 1 returns None instead of looping.
        let mut cyc = list.clone();
        cyc[0].parent = Parent::Prop(2);
        assert!(resolve_instance(falco, &cyc, &cyc[0], |_| (FitMode::Absolute, Mat4::IDENTITY)).is_none());
    }

    #[test]
    fn angles_come_back_from_their_matrix() {
        for deg in [[0.0, 0.0, 0.0], [20.0, -35.0, 110.0], [-70.0, 80.0, -15.0]] {
            let back = euler_deg(&Mat4::from_trs([0.0; 3], quat_from_euler_deg(deg), [1.0; 3]));
            assert!((0..3).all(|i| (back[i] - deg[i]).abs() < 0.01), "{deg:?} {back:?}");
        }
    }

    #[test]
    fn negative_scale_keeps_outward_normal() {
        let m = Mat4::from_scale([-1.0, 1.0, 1.0]);
        let n = m.transform_normal([1.0, 0.0, 0.0]);
        assert!((n[0] + 1.0).abs() < 1e-5 && n[1].abs() < 1e-5 && n[2].abs() < 1e-5);
    }

    #[test]
    fn online_clamp_bounds_oversized_props() {
        let mut p = PropInstance::new(1, "prim_cube", SocketId::Head);
        p.position = [18.0, -15.0, 2.5];
        p.scale = [3.8, -3.5, 0.06];
        let c = p.clamp_online(super::super::profile::by_fk(0).unwrap());
        assert_eq!(c.position, [ONLINE_MAX_POS, -ONLINE_MAX_POS, 2.5]);
        assert!((c.scale[0] - ONLINE_MAX_SCALE).abs() < 1e-5);
        assert!((c.scale[1] + ONLINE_MAX_SCALE).abs() < 1e-5);
        assert!((c.scale[2] - ONLINE_MIN_SCALE).abs() < 1e-5);
    }
}
