//! Universal prop registry and procedural low-poly GameCube-style mesh builders.
//!
//! Props are authored once in canonical socket space (`+X` fighter's left, `+Y` up, `+Z` forward,
//! unit reference width ~1.0) so every prop automatically scales and orients across all 27 fighters
//! via [`super::model::FitMode`].
//!
//! Catalog layout (17 items = 2 Toy Box shelf pages):
//! - 12 sculpted starter props spanning Head, Face, Chest/Back, Weapon/Hand, and Novelty/Decorative
//! - 5 geometric construction primitives (Cube, Sphere, Cylinder, Cone, Ring)

use crate::arena::SysStatic;
use super::model::{normalize3, quat_from_euler_deg, FitMode, Mat4, PropCategory, SocketId};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug)]
pub struct PropVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub color: [u8; 4],
}

#[derive(Clone, Debug)]
pub struct PropMesh {
    pub tris: Vec<[PropVertex; 3]>,
    /// Bounding center and radius for shelf pedestal framing.
    pub center: [f32; 3],
    pub radius: f32,
}

impl PropMesh {
    pub fn from_tris(tris: Vec<[PropVertex; 3]>) -> Self {
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for tri in &tris {
            for v in tri {
                for i in 0..3 {
                    lo[i] = lo[i].min(v.pos[i]);
                    hi[i] = hi[i].max(v.pos[i]);
                }
            }
        }
        let center = if tris.is_empty() {
            [0.0; 3]
        } else {
            [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]), 0.5 * (lo[2] + hi[2])]
        };
        let radius = if tris.is_empty() {
            0.5
        } else {
            let dx = 0.5 * (hi[0] - lo[0]);
            let dy = 0.5 * (hi[1] - lo[1]);
            let dz = 0.5 * (hi[2] - lo[2]);
            (dx * dx + dy * dy + dz * dz).sqrt().max(0.25)
        };
        Self { tris, center, radius }
    }
}

#[derive(Clone, Debug)]
pub enum PropSource {
    /// Built-in procedural vertex-coloured mesh.
    Mesh(PropMesh),
    /// Real Melee item/trophy `.dat` streamed lazily from the player's own disc.
    Disc { file: &'static str, base_at_zero: bool },
}

#[derive(Clone, Debug)]
pub struct PropDef {
    pub id: &'static str,
    pub name: &'static str,
    pub category: PropCategory,
    pub default_socket: SocketId,
    pub default_offset: [f32; 3],
    pub default_rotation_deg: [f32; 3],
    pub default_scale: [f32; 3],
    pub fit: FitMode,
    pub source: PropSource,
}

impl PropDef {
    pub fn default_matrix(&self) -> Mat4 {
        Mat4::from_trs(self.default_offset, quat_from_euler_deg(self.default_rotation_deg), self.default_scale)
    }
}

/// Leaked, and made off the arena: a match may be the first to ask for it, and roll back.
static CATALOG: SysStatic<&'static [PropDef]> = SysStatic::new(|| build_catalog().leak());

pub fn all() -> &'static [PropDef] {
    CATALOG.with(|c| *c)
}

pub fn by_id(id: &str) -> Option<&'static PropDef> {
    all().iter().find(|p| p.id == id)
}

fn build_catalog() -> Vec<PropDef> {
    vec![
        // ---- 12 Starter Props ----
        PropDef {
            id: "traffic_cone",
            name: "Traffic Cone",
            category: PropCategory::Headwear,
            default_socket: SocketId::Head,
            default_offset: [0.0, 0.0, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [1.0, 1.0, 1.0],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_traffic_cone()),
        },
        PropDef {
            id: "crown",
            name: "Royal Crown",
            category: PropCategory::Headwear,
            default_socket: SocketId::Head,
            default_offset: [0.0, 0.02, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [1.05, 1.05, 1.05],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_crown()),
        },
        PropDef {
            id: "top_hat",
            name: "Top Hat",
            category: PropCategory::Headwear,
            default_socket: SocketId::Head,
            default_offset: [0.0, 0.0, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [1.15, 1.15, 1.15],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_top_hat()),
        },
        PropDef {
            id: "cowboy_hat",
            name: "Cowboy Hat",
            category: PropCategory::Headwear,
            default_socket: SocketId::Head,
            default_offset: [0.0, -0.04, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [1.35, 1.35, 1.35],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_cowboy_hat()),
        },
        PropDef {
            id: "sunglasses",
            name: "Sunglasses",
            category: PropCategory::Eyewear,
            default_socket: SocketId::Face,
            default_offset: [0.0, 0.02, 0.10],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [1.15, 1.15, 1.15],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_sunglasses()),
        },
        PropDef {
            id: "monocle",
            name: "Monocle",
            category: PropCategory::Eyewear,
            default_socket: SocketId::Face,
            default_offset: [-0.26, 0.04, 0.12],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [0.95, 0.95, 0.95],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_monocle()),
        },
        PropDef {
            id: "rubber_duck",
            name: "Rubber Duck",
            category: PropCategory::Novelty,
            default_socket: SocketId::Head,
            default_offset: [0.0, 0.0, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [1.05, 1.05, 1.05],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_rubber_duck()),
        },
        PropDef {
            id: "wings",
            name: "Angel Wings",
            category: PropCategory::Back,
            default_socket: SocketId::Chest,
            default_offset: [0.0, 0.14, -0.35],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [1.15, 1.15, 1.15],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_wings()),
        },
        PropDef {
            id: "horns",
            name: "Devil Horns",
            category: PropCategory::Decorative,
            default_socket: SocketId::Head,
            default_offset: [0.0, -0.06, 0.06],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [1.20, 1.20, 1.20],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_horns()),
        },
        PropDef {
            id: "halo",
            name: "Floating Halo",
            category: PropCategory::Atmospheric,
            default_socket: SocketId::Head,
            default_offset: [0.0, 0.72, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [1.15, 1.15, 1.15],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_halo()),
        },
        PropDef {
            id: "sword",
            name: "Knight Sword",
            category: PropCategory::Handheld,
            default_socket: SocketId::Weapon,
            default_offset: [0.0, 0.0, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [2.4, 2.4, 2.4],
            fit: FitMode::MatchLargestDimension,
            source: PropSource::Mesh(mesh_sword()),
        },
        PropDef {
            id: "skateboard",
            name: "Skateboard",
            category: PropCategory::Back,
            default_socket: SocketId::Chest,
            default_offset: [0.0, 0.05, -0.72],
            default_rotation_deg: [0.0, 0.0, 18.0],
            default_scale: [1.45, 1.45, 1.45],
            fit: FitMode::MatchHeight,
            source: PropSource::Mesh(mesh_skateboard()),
        },
        // ---- 20 Iconic Melee Disc Item Props (loaded lazily from player's own ISO) ----
        disc_prop("melee_bunny_hood", "Bunny Hood", "TyUsahat.dat", SocketId::Head, [0.0, -0.04, 0.0], 1.25, FitMode::MatchWidth, true),
        disc_prop("melee_mr_saturn", "Mr. Saturn", "TyDosei.dat", SocketId::Head, [0.0, 0.0, 0.0], 1.10, FitMode::MatchWidth, true),
        disc_prop("melee_sandbag", "Sandbag", "TySndbag.dat", SocketId::Head, [0.0, 0.0, 0.0], 1.10, FitMode::MatchWidth, true),
        disc_prop("melee_pokeball", "Poke Ball", "TyMsBall.dat", SocketId::Head, [0.0, 0.0, 0.0], 0.95, FitMode::MatchWidth, true),
        disc_prop("melee_super_star", "Super Star", "TyStar.dat", SocketId::Head, [0.0, 0.05, 0.0], 1.05, FitMode::MatchWidth, true),
        disc_prop("melee_warp_star", "Warp Star", "TyWpStar.dat", SocketId::Head, [0.0, 0.05, 0.0], 1.15, FitMode::MatchWidth, true),
        disc_prop("melee_mushroom", "Super Mushroom", "TyMuroom.dat", SocketId::Head, [0.0, 0.0, 0.0], 1.05, FitMode::MatchWidth, true),
        disc_prop("melee_fire_flower", "Fire Flower", "TyFFlowr.dat", SocketId::Head, [0.0, 0.0, 0.0], 1.05, FitMode::MatchWidth, true),
        disc_prop("melee_tomato", "Maxim Tomato", "TyMTomat.dat", SocketId::Head, [0.0, 0.0, 0.0], 1.00, FitMode::MatchWidth, true),
        disc_prop("melee_heart", "Heart Container", "TyHeart.dat", SocketId::Chest, [0.0, 0.0, -0.55], 0.85, FitMode::MatchWidth, false),
        disc_prop("melee_green_shell", "Green Shell", "TyGShell.dat", SocketId::Chest, [0.0, 0.0, -0.60], 1.05, FitMode::MatchWidth, false),
        disc_prop("melee_red_shell", "Red Shell", "TyRShell.dat", SocketId::Chest, [0.0, 0.0, -0.60], 1.05, FitMode::MatchWidth, false),
        // the trophies lie or stand as they like: how each is turned to point up, and where it is held
        disc_weapon("melee_beam_sword", "Beam Sword", "TyBSword.dat", [0.0, 0.0, -28.7], [0.33, 0.13, 0.0], 2.20),
        disc_weapon("melee_master_sword", "Master Sword", "TyMSword.dat", [180.0, 0.0, 0.0], [0.0, 1.35, 0.0], 2.20),
        disc_weapon("melee_homerun_bat", "Home-Run Bat", "TyHomBat.dat", [0.0, 0.0, -42.0], [0.36, 0.15, 0.0], 2.10),
        disc_weapon("melee_hammer", "Hammer", "TyHammer.dat", [10.5, 0.0, -38.2], [0.36, 0.15, 0.11], 2.00),
        disc_weapon("melee_star_rod", "Star Rod", "TyStarod.dat", [0.0, 0.0, -47.0], [0.40, 0.11, 0.0], 1.95),
        disc_weapon("melee_ray_gun", "Ray Gun", "TyRaygun.dat", [0.0, 0.0, 0.0], [0.20, 0.25, -0.03], 1.75),
        disc_prop("melee_crate", "Wooden Crate", "TyBox.dat", SocketId::Head, [0.0, 0.0, 0.0], 1.05, FitMode::MatchWidth, true),
        disc_prop("melee_bucket", "Bucket", "TyBacket.dat", SocketId::Head, [0.0, -0.05, 0.0], 1.15, FitMode::MatchWidth, true),
        // ---- 5 Construction Primitives ----
        PropDef {
            id: "prim_cube",
            name: "Cube",
            category: PropCategory::Primitive,
            default_socket: SocketId::Head,
            default_offset: [0.0, 0.35, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [0.7, 0.7, 0.7],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_cube([230, 234, 244, 255])),
        },
        PropDef {
            id: "prim_sphere",
            name: "Sphere",
            category: PropCategory::Primitive,
            default_socket: SocketId::Head,
            default_offset: [0.0, 0.4, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [0.75, 0.75, 0.75],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_sphere(12, 8, [230, 234, 244, 255])),
        },
        PropDef {
            id: "prim_cylinder",
            name: "Cylinder",
            category: PropCategory::Primitive,
            default_socket: SocketId::Head,
            default_offset: [0.0, 0.0, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [0.75, 0.85, 0.75],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_cylinder(14, [230, 234, 244, 255])),
        },
        PropDef {
            id: "prim_cone",
            name: "Cone",
            category: PropCategory::Primitive,
            default_socket: SocketId::Head,
            default_offset: [0.0, 0.0, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [0.8, 1.0, 0.8],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_cone(14, [230, 234, 244, 255])),
        },
        PropDef {
            id: "prim_torus",
            name: "Ring",
            category: PropCategory::Primitive,
            default_socket: SocketId::Head,
            default_offset: [0.0, 0.35, 0.0],
            default_rotation_deg: [0.0, 0.0, 0.0],
            default_scale: [0.95, 0.95, 0.95],
            fit: FitMode::MatchWidth,
            source: PropSource::Mesh(mesh_torus(16, 8, 0.42, 0.10, [230, 234, 244, 255])),
        },
    ]
}

fn disc_prop(
    id: &'static str,
    name: &'static str,
    file: &'static str,
    default_socket: SocketId,
    default_offset: [f32; 3],
    scale: f32,
    fit: FitMode,
    base_at_zero: bool,
) -> PropDef {
    PropDef {
        id,
        name,
        category: PropCategory::MeleeItem,
        default_socket,
        default_offset,
        default_rotation_deg: [0.0, 0.0, 0.0],
        default_scale: [scale, scale, scale],
        fit,
        source: PropSource::Disc { file, base_at_zero },
    }
}

/// One that is held: `turn` points it up, and `grip` of its model is in the hand.
fn disc_weapon(id: &'static str, name: &'static str, file: &'static str, turn: [f32; 3], grip: [f32; 3], scale: f32) -> PropDef {
    let held = Mat4::from_trs([0.0; 3], quat_from_euler_deg(turn), [scale; 3]).transform_point(grip);
    PropDef { default_rotation_deg: turn, ..disc_prop(id, name, file, SocketId::Weapon, held.map(|v| -v), scale, FitMode::MatchLargestDimension, true) }
}

// ---- Reusable geometry builders ----

fn flat_tri(tris: &mut Vec<[PropVertex; 3]>, a: [f32; 3], b: [f32; 3], c: [f32; 3], color: [u8; 4]) {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = normalize3([
        ab[1] * ac[2] - ab[2] * ac[1],
        ab[2] * ac[0] - ab[0] * ac[2],
        ab[0] * ac[1] - ab[1] * ac[0],
    ]);
    tris.push([
        PropVertex { pos: a, normal: n, color },
        PropVertex { pos: b, normal: n, color },
        PropVertex { pos: c, normal: n, color },
    ]);
}

fn flat_quad(tris: &mut Vec<[PropVertex; 3]>, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], color: [u8; 4]) {
    flat_tri(tris, a, b, c, color);
    flat_tri(tris, a, c, d, color);
}

fn add_box(tris: &mut Vec<[PropVertex; 3]>, center: [f32; 3], half: [f32; 3], color: [u8; 4]) {
    let [cx, cy, cz] = center;
    let [hx, hy, hz] = half;
    let p = |sx: f32, sy: f32, sz: f32| [cx + sx * hx, cy + sy * hy, cz + sz * hz];
    flat_quad(tris, p(-1., -1., 1.), p(1., -1., 1.), p(1., 1., 1.), p(-1., 1., 1.), color);
    flat_quad(tris, p(1., -1., -1.), p(-1., -1., -1.), p(-1., 1., -1.), p(1., 1., -1.), color);
    flat_quad(tris, p(1., -1., 1.), p(1., -1., -1.), p(1., 1., -1.), p(1., 1., 1.), color);
    flat_quad(tris, p(-1., -1., -1.), p(-1., -1., 1.), p(-1., 1., 1.), p(-1., 1., -1.), color);
    flat_quad(tris, p(-1., 1., 1.), p(1., 1., 1.), p(1., 1., -1.), p(-1., 1., -1.), color);
    flat_quad(tris, p(-1., -1., -1.), p(1., -1., -1.), p(1., -1., 1.), p(-1., -1., 1.), color);
}

fn add_ellipsoid(
    tris: &mut Vec<[PropVertex; 3]>,
    center: [f32; 3],
    radii: [f32; 3],
    segs: usize,
    rings: usize,
    color: [u8; 4],
) {
    let pt = |ri: usize, si: usize| {
        let phi = PI * ri as f32 / rings as f32;
        let theta = TAU * si as f32 / segs as f32;
        let nx = phi.sin() * theta.sin();
        let ny = phi.cos();
        let nz = phi.sin() * theta.cos();
        let n = normalize3([nx / radii[0].max(1e-4), ny / radii[1].max(1e-4), nz / radii[2].max(1e-4)]);
        PropVertex {
            pos: [center[0] + radii[0] * nx, center[1] + radii[1] * ny, center[2] + radii[2] * nz],
            normal: n,
            color,
        }
    };
    for ri in 0..rings {
        for si in 0..segs {
            let (a, b, c, d) = (pt(ri, si), pt(ri + 1, si), pt(ri + 1, si + 1), pt(ri, si + 1));
            if ri > 0 {
                tris.push([a, b, d]);
            }
            if ri + 1 < rings {
                tris.push([d, b, c]);
            }
        }
    }
}

/// Lathe a stack of `(y, radius, color)` rings around the Y axis, optionally capping bottom & top.
fn add_lathe(tris: &mut Vec<[PropVertex; 3]>, segs: usize, rings: &[(f32, f32, [u8; 4])], cap_bot: bool, cap_top: bool) {
    for w in rings.windows(2) {
        let ((y0, r0, col), (y1, r1, _)) = (w[0], w[1]);
        for i in 0..segs {
            let a = TAU * i as f32 / segs as f32;
            let b = TAU * (i + 1) as f32 / segs as f32;
            let p = |t: f32, r: f32, y: f32| [r * t.sin(), y, r * t.cos()];
            flat_quad(tris, p(a, r0, y0), p(b, r0, y0), p(b, r1, y1), p(a, r1, y1), col);
        }
    }
    if cap_bot {
        if let Some(&(y0, r0, col)) = rings.first() {
            if r0 > 1e-4 {
                for i in 0..segs {
                    let a = TAU * i as f32 / segs as f32;
                    let b = TAU * (i + 1) as f32 / segs as f32;
                    flat_tri(tris, [r0 * b.sin(), y0, r0 * b.cos()], [r0 * a.sin(), y0, r0 * a.cos()], [0.0, y0, 0.0], col);
                }
            }
        }
    }
    if cap_top {
        if let Some(&(y1, r1, col)) = rings.last() {
            if r1 > 1e-4 {
                for i in 0..segs {
                    let a = TAU * i as f32 / segs as f32;
                    let b = TAU * (i + 1) as f32 / segs as f32;
                    flat_tri(tris, [r1 * a.sin(), y1, r1 * a.cos()], [r1 * b.sin(), y1, r1 * b.cos()], [0.0, y1, 0.0], col);
                }
            }
        }
    }
}

fn add_torus_at(
    tris: &mut Vec<[PropVertex; 3]>,
    center: [f32; 3],
    major_segs: usize,
    minor_segs: usize,
    major_r: f32,
    minor_r: f32,
    axis_z: bool,
    color: [u8; 4],
) {
    let pt = |i: usize, j: usize| {
        let u = TAU * i as f32 / major_segs as f32;
        let v = TAU * j as f32 / minor_segs as f32;
        let (su, cu) = u.sin_cos();
        let (sv, cv) = v.sin_cos();
        let rad = major_r + minor_r * cv;
        let (lx, ly, lz, nx, ny, nz) = if axis_z {
            (rad * cu, rad * su, minor_r * sv, cv * cu, cv * su, sv)
        } else {
            (rad * su, minor_r * sv, rad * cu, cv * su, sv, cv * cu)
        };
        PropVertex {
            pos: [center[0] + lx, center[1] + ly, center[2] + lz],
            normal: normalize3([nx, ny, nz]),
            color,
        }
    };
    for i in 0..major_segs {
        for j in 0..minor_segs {
            let (a, b, c, d) = (pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1));
            tris.push([a, b, c]);
            tris.push([a, c, d]);
        }
    }
}

/// Sweep a tube along a sequence of `(center, radius)` points.
fn add_tube(tris: &mut Vec<[PropVertex; 3]>, path: &[([f32; 3], f32)], segs: usize, color: [u8; 4]) {
    let rings: Vec<Vec<[f32; 3]>> = path
        .iter()
        .enumerate()
        .map(|(idx, &(pt, rad))| {
            let prev = path[idx.saturating_sub(1)].0;
            let next = path[(idx + 1).min(path.len() - 1)].0;
            let tan = normalize3([next[0] - prev[0], next[1] - prev[1], next[2] - prev[2]]);
            let up = if tan[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
            let u = normalize3([
                tan[1] * up[2] - tan[2] * up[1],
                tan[2] * up[0] - tan[0] * up[2],
                tan[0] * up[1] - tan[1] * up[0],
            ]);
            let v = [
                tan[1] * u[2] - tan[2] * u[1],
                tan[2] * u[0] - tan[0] * u[2],
                tan[0] * u[1] - tan[1] * u[0],
            ];
            (0..segs)
                .map(|s| {
                    let a = TAU * s as f32 / segs as f32;
                    let (sa, ca) = a.sin_cos();
                    [
                        pt[0] + rad * (ca * u[0] + sa * v[0]),
                        pt[1] + rad * (ca * u[1] + sa * v[1]),
                        pt[2] + rad * (ca * u[2] + sa * v[2]),
                    ]
                })
                .collect()
        })
        .collect();
    for w in rings.windows(2) {
        for s in 0..segs {
            let s1 = (s + 1) % segs;
            flat_quad(tris, w[0][s], w[0][s1], w[1][s1], w[1][s], color);
        }
    }
    if let (Some(&(tip, _)), Some(last)) = (path.last(), rings.last()) {
        for s in 0..segs {
            let s1 = (s + 1) % segs;
            flat_tri(tris, last[s], last[s1], tip, color);
        }
    }
}

// ---- 12 Sculpted Starter Props ----

/// 1. Traffic Cone: orange base + tapered cone with two crisp reflective white bands.
fn mesh_traffic_cone() -> PropMesh {
    let orange = [255, 96, 20, 255];
    let white = [245, 245, 248, 255];
    let mut tris = Vec::with_capacity(144);
    let (s, h) = (0.5, 0.07);
    let sides = [((-s, s), (s, s)), ((s, s), (s, -s)), ((s, -s), (-s, -s)), ((-s, -s), (-s, s))];
    for ((ax, az), (bx, bz)) in sides {
        flat_quad(&mut tris, [ax, 0.0, az], [bx, 0.0, bz], [bx, h, bz], [ax, h, az], orange);
    }
    flat_quad(&mut tris, [-s, h, s], [s, h, s], [s, h, -s], [-s, h, -s], orange);
    flat_quad(&mut tris, [-s, 0.0, -s], [s, 0.0, -s], [s, 0.0, s], [-s, 0.0, s], orange);
    add_lathe(
        &mut tris,
        12,
        &[
            (h, 0.36, orange),
            (0.42, 0.26, white),
            (0.68, 0.19, orange),
            (0.88, 0.135, white),
            (1.02, 0.10, orange),
            (1.25, 0.04, orange),
        ],
        false,
        true,
    );
    PropMesh::from_tris(tris)
}

/// 2. Royal Crown: thick golden circlet, 6 flared points with gold orbs, velvet cushion, and jewels.
fn mesh_crown() -> PropMesh {
    let gold = [255, 206, 54, 255];
    let gold_hi = [255, 232, 118, 255];
    let velvet = [182, 24, 42, 255];
    let ruby = [235, 32, 62, 255];
    let sapphire = [42, 128, 255, 255];
    let emerald = [42, 214, 120, 255];
    let mut tris = Vec::with_capacity(220);

    // Velvet inner cap
    add_ellipsoid(&mut tris, [0.0, 0.24, 0.0], [0.40, 0.22, 0.40], 12, 6, velvet);

    // Outer & inner golden band + 6 scalloped points
    let segs = 12usize;
    let (r_out0, r_out1, r_in) = (0.45, 0.50, 0.39);
    for i in 0..segs {
        let a = TAU * i as f32 / segs as f32;
        let b = TAU * (i + 1) as f32 / segs as f32;
        let y_a = if i % 2 == 0 { 0.62 } else { 0.30 };
        let y_b = if (i + 1) % 2 == 0 { 0.62 } else { 0.30 };
        let p = |t: f32, r: f32, y: f32| [r * t.sin(), y, r * t.cos()];
        // Outer wall
        flat_quad(&mut tris, p(a, r_out0, 0.0), p(b, r_out0, 0.0), p(b, r_out1, y_b), p(a, r_out1, y_a), gold);
        // Inner wall
        flat_quad(&mut tris, p(b, r_in, 0.0), p(a, r_in, 0.0), p(a, r_in, y_a), p(b, r_in, y_b), gold);
        // Top rim bevel
        flat_quad(&mut tris, p(a, r_out1, y_a), p(b, r_out1, y_b), p(b, r_in, y_b), p(a, r_in, y_a), gold_hi);
        // Bottom rim
        flat_quad(&mut tris, p(b, r_out0, 0.0), p(a, r_out0, 0.0), p(a, r_in, 0.0), p(b, r_in, 0.0), gold);
        // Golden orb at each of the 6 peaks + alternating jewels on the band
        if i % 2 == 0 {
            add_ellipsoid(&mut tris, [r_out1 * a.sin(), 0.66, r_out1 * a.cos()], [0.065, 0.065, 0.065], 6, 4, gold_hi);
            let gem = [ruby, sapphire, emerald][(i / 2) % 3];
            add_ellipsoid(&mut tris, [(r_out0 + 0.03) * a.sin(), 0.17, (r_out0 + 0.03) * a.cos()], [0.075, 0.075, 0.05], 6, 4, gem);
        }
    }
    PropMesh::from_tris(tris)
}

/// 3. Top Hat: wide curled brim, crimson ribbon with gold buckle, and slightly flared tall silk crown.
fn mesh_top_hat() -> PropMesh {
    let silk = [36, 38, 48, 255];
    let silk_hi = [54, 58, 72, 255];
    let band = [208, 36, 48, 255];
    let buckle = [255, 210, 74, 255];
    let mut tris = Vec::with_capacity(180);

    add_lathe(
        &mut tris,
        14,
        &[
            (0.00, 0.42, silk),
            (0.02, 0.68, silk),
            (0.07, 0.70, silk_hi),
            (0.07, 0.44, silk),
            (0.09, 0.445, band),
            (0.24, 0.455, band),
            (0.25, 0.445, silk),
            (0.96, 0.50, silk_hi),
        ],
        true,
        true,
    );
    // Front gold buckle on the ribbon
    add_box(&mut tris, [0.0, 0.165, 0.465], [0.10, 0.085, 0.03], buckle);
    PropMesh::from_tris(tris)
}

/// 4. Cowboy Hat: upturned side-curled wide brim, leather hatband, and creased pinched crown.
fn mesh_cowboy_hat() -> PropMesh {
    let suede = [178, 122, 68, 255];
    let suede_hi = [198, 142, 84, 255];
    let leather = [74, 42, 24, 255];
    let buckle = [242, 206, 92, 255];
    let mut tris = Vec::with_capacity(200);

    // Sculpted curled brim (curls up on +/-X sides, dips slightly in front/back +/-Z)
    let segs = 16usize;
    let brim_pt = |t: f32, r_frac: f32| {
        let rx = 0.40 + 0.44 * r_frac;
        let rz = 0.46 + 0.48 * r_frac;
        let curl = (0.18 * t.sin().powi(2) - 0.05 * t.cos().powi(2)) * r_frac * r_frac;
        [rx * t.sin(), 0.04 + curl, rz * t.cos()]
    };
    for i in 0..segs {
        let a = TAU * i as f32 / segs as f32;
        let b = TAU * (i + 1) as f32 / segs as f32;
        let (a0, b0) = (brim_pt(a, 0.0), brim_pt(b, 0.0));
        let (a1, b1) = (brim_pt(a, 0.55), brim_pt(b, 0.55));
        let (a2, b2) = (brim_pt(a, 1.0), brim_pt(b, 1.0));
        flat_quad(&mut tris, a0, b0, b1, a1, suede);
        flat_quad(&mut tris, a1, b1, b2, a2, suede_hi);
        // Underside thickness
        let drop = |p: [f32; 3]| [p[0], p[1] - 0.04, p[2]];
        flat_quad(&mut tris, drop(b0), drop(a0), drop(a2), drop(b2), leather);
    }

    // Leather band + crown with front pinch and center crease
    let crown_pt = |t: f32, h: f32| {
        let pinch = 1.0 - 0.22 * h * t.cos().max(0.0);
        let rx = (0.41 - 0.10 * h) * pinch;
        let rz = 0.47 - 0.09 * h;
        let crease = -0.08 * h * (1.0 - t.sin().abs()).powi(2);
        [rx * t.sin(), 0.04 + 0.48 * h + crease, rz * t.cos()]
    };
    for i in 0..segs {
        let a = TAU * i as f32 / segs as f32;
        let b = TAU * (i + 1) as f32 / segs as f32;
        flat_quad(&mut tris, crown_pt(a, 0.0), crown_pt(b, 0.0), crown_pt(b, 0.22), crown_pt(a, 0.22), leather);
        flat_quad(&mut tris, crown_pt(a, 0.22), crown_pt(b, 0.22), crown_pt(b, 0.65), crown_pt(a, 0.65), suede);
        flat_quad(&mut tris, crown_pt(a, 0.65), crown_pt(b, 0.65), crown_pt(b, 1.0), crown_pt(a, 1.0), suede_hi);
        flat_tri(&mut tris, crown_pt(a, 1.0), crown_pt(b, 1.0), [0.0, 0.44, 0.0], suede);
    }
    add_box(&mut tris, [0.0, 0.10, 0.46], [0.08, 0.055, 0.03], buckle);
    PropMesh::from_tris(tris)
}

/// 5. Sunglasses: iconic thick dark frames, glossy cool-tinted lenses, nose bridge, and temple arms.
fn mesh_sunglasses() -> PropMesh {
    let frame = [28, 30, 38, 255];
    let lens = [20, 48, 86, 255];
    let glint = [110, 210, 255, 255];
    let mut tris = Vec::with_capacity(140);

    // Nose bridge & top brow bar
    add_box(&mut tris, [0.0, 0.06, 0.02], [0.14, 0.04, 0.035], frame);
    add_box(&mut tris, [0.0, 0.14, 0.02], [0.54, 0.035, 0.035], frame);

    for side in [-1.0f32, 1.0] {
        let cx = side * 0.27;
        // Frame backing + tinted lens slightly proud in +Z + diagonal specular glint stripe
        add_box(&mut tris, [cx, 0.0, 0.0], [0.22, 0.15, 0.03], frame);
        add_box(&mut tris, [cx, 0.0, 0.022], [0.18, 0.115, 0.018], lens);
        flat_quad(
            &mut tris,
            [cx - 0.11, -0.08, 0.043],
            [cx - 0.05, -0.08, 0.043],
            [cx + 0.08, 0.08, 0.043],
            [cx + 0.02, 0.08, 0.043],
            glint,
        );
        // Temple arm extending back (-Z) toward the ears
        add_box(&mut tris, [side * 0.49, 0.08, -0.34], [0.025, 0.035, 0.36], frame);
        add_box(&mut tris, [side * 0.49, -0.01, -0.70], [0.025, 0.085, 0.03], frame);
    }
    PropMesh::from_tris(tris)
}

/// 6. Monocle: polished gold circular frame, sky-tinted crystal lens, and dangling gold chain.
fn mesh_monocle() -> PropMesh {
    let gold = [255, 210, 74, 255];
    let glass = [165, 232, 255, 255];
    let glint = [240, 252, 255, 255];
    let mut tris = Vec::with_capacity(180);

    add_torus_at(&mut tris, [0.0, 0.0, 0.0], 16, 6, 0.21, 0.028, true, gold);
    // Translucent-looking crystal disc
    let segs = 14usize;
    for i in 0..segs {
        let a = TAU * i as f32 / segs as f32;
        let b = TAU * (i + 1) as f32 / segs as f32;
        flat_tri(&mut tris, [0.0, 0.0, 0.008], [0.19 * a.cos(), 0.19 * a.sin(), 0.008], [0.19 * b.cos(), 0.19 * b.sin(), 0.008], glass);
        flat_tri(&mut tris, [0.0, 0.0, -0.008], [0.19 * b.cos(), 0.19 * b.sin(), -0.008], [0.19 * a.cos(), 0.19 * a.sin(), -0.008], glass);
    }
    flat_quad(&mut tris, [-0.09, -0.06, 0.016], [-0.04, -0.06, 0.016], [0.09, 0.09, 0.016], [0.04, 0.09, 0.016], glint);

    // Delicate hanging chain draping down-outer-back
    add_tube(
        &mut tris,
        &[
            ([-0.22, 0.0, 0.0], 0.018),
            ([-0.26, -0.18, -0.04], 0.015),
            ([-0.24, -0.38, -0.10], 0.015),
            ([-0.18, -0.56, -0.14], 0.015),
        ],
        5,
        gold,
    );
    PropMesh::from_tris(tris)
}

/// 7. Rubber Duck: bright yellow body & head, orange duck bill, cute wings, tail tuft, and shiny eyes.
fn mesh_rubber_duck() -> PropMesh {
    let yellow = [255, 222, 42, 255];
    let yellow_wing = [245, 200, 24, 255];
    let orange = [255, 118, 22, 255];
    let eye = [24, 24, 30, 255];
    let mut tris = Vec::with_capacity(260);

    // Plump oval body (base near y = 0)
    add_ellipsoid(&mut tris, [0.0, 0.30, -0.05], [0.36, 0.28, 0.48], 12, 8, yellow);
    // Upturned tail tuft at -Z
    flat_tri(&mut tris, [-0.14, 0.38, -0.44], [0.14, 0.38, -0.44], [0.0, 0.62, -0.64], yellow);
    flat_tri(&mut tris, [0.14, 0.38, -0.44], [-0.14, 0.38, -0.44], [0.0, 0.24, -0.54], yellow);
    flat_tri(&mut tris, [-0.14, 0.38, -0.44], [0.0, 0.24, -0.54], [0.0, 0.62, -0.64], yellow_wing);
    flat_tri(&mut tris, [0.14, 0.38, -0.44], [0.0, 0.62, -0.64], [0.0, 0.24, -0.54], yellow_wing);
    // Little side wings
    for side in [-1.0f32, 1.0] {
        add_ellipsoid(&mut tris, [side * 0.34, 0.33, -0.06], [0.09, 0.14, 0.24], 8, 5, yellow_wing);
    }
    // Round head perched at +Z
    add_ellipsoid(&mut tris, [0.0, 0.68, 0.20], [0.26, 0.25, 0.26], 10, 7, yellow);
    // Flat orange bill sticking out forward (+Z)
    add_ellipsoid(&mut tris, [0.0, 0.63, 0.47], [0.15, 0.065, 0.16], 8, 5, orange);
    // Dark bead eyes
    for side in [-1.0f32, 1.0] {
        add_ellipsoid(&mut tris, [side * 0.14, 0.74, 0.40], [0.045, 0.055, 0.04], 6, 4, eye);
    }
    PropMesh::from_tris(tris)
}

/// 8. Angel Wings: twin layered feathered wings sweeping outward and upward from the back.
fn mesh_wings() -> PropMesh {
    let white = [248, 250, 255, 255];
    let cream = [226, 234, 248, 255];
    let gold = [255, 214, 92, 255];
    let mut tris = Vec::with_capacity(180);

    // Small gold spine clasp connecting the pair
    add_box(&mut tris, [0.0, 0.05, 0.0], [0.12, 0.16, 0.06], gold);

    for side in [-1.0f32, 1.0] {
        // Upper primary wing arch
        let p0 = [side * 0.08, 0.12, 0.0];
        let p1 = [side * 0.58, 0.52, -0.18];
        let p2 = [side * 1.18, 0.72, -0.32];
        let p3 = [side * 0.92, 0.12, -0.26];
        let p4 = [side * 0.44, -0.10, -0.14];
        let p5 = [side * 0.08, -0.06, 0.0];
        let thick = [0.0, 0.0, 0.07];
        let off = |p: [f32; 3]| [p[0] + thick[0], p[1] + thick[1], p[2] + thick[2]];
        // Front & back wing planes
        flat_quad(&mut tris, p0, p1, p4, p5, white);
        flat_quad(&mut tris, p1, p2, p3, p4, white);
        flat_quad(&mut tris, off(p5), off(p4), off(p1), off(p0), cream);
        flat_quad(&mut tris, off(p4), off(p3), off(p2), off(p1), cream);
        // Leading edge thickness
        flat_quad(&mut tris, p0, off(p0), off(p1), p1, gold);
        flat_quad(&mut tris, p1, off(p1), off(p2), p2, white);

        // 4 sculpted trailing feather blades fanning down-outward
        let feathers = [
            (0.92, 0.12, 1.24, 0.36, -0.32),
            (0.76, 0.02, 1.08, -0.12, -0.28),
            (0.56, -0.06, 0.84, -0.36, -0.22),
            (0.36, -0.10, 0.54, -0.46, -0.15),
        ];
        for (bx, by, tx, ty, tz) in feathers {
            let base_a = [side * bx, by + 0.07, tz + 0.06];
            let base_b = [side * (bx - 0.14), by - 0.05, tz + 0.08];
            let tip = [side * tx, ty, tz];
            flat_tri(&mut tris, base_a, base_b, tip, white);
            flat_tri(&mut tris, [base_b[0], base_b[1], base_b[2] - 0.05], [base_a[0], base_a[1], base_a[2] - 0.05], tip, cream);
        }
    }
    PropMesh::from_tris(tris)
}

/// 9. Devil Horns: curved crimson-to-obsidian twin horns sweeping outward, back, and sharply upward.
fn mesh_horns() -> PropMesh {
    let dark_red = [188, 26, 38, 255];
    let bright_red = [232, 48, 52, 255];
    let mut tris = Vec::with_capacity(180);

    for side in [-1.0f32, 1.0] {
        let path = [
            ([side * 0.24, 0.00, 0.04], 0.13),
            ([side * 0.42, 0.14, 0.00], 0.11),
            ([side * 0.54, 0.34, -0.04], 0.085),
            ([side * 0.50, 0.58, -0.02], 0.055),
            ([side * 0.38, 0.80, 0.04], 0.015),
        ];
        add_tube(&mut tris, &path, 8, bright_red);
        // Collar ring at base
        add_ellipsoid(&mut tris, [side * 0.24, 0.0, 0.04], [0.15, 0.06, 0.15], 8, 4, dark_red);
    }
    PropMesh::from_tris(tris)
}

/// 10. Floating Halo: luminous golden double-beveled halo ring with subtle star accents.
fn mesh_halo() -> PropMesh {
    let gold = [255, 224, 78, 255];
    let glow = [255, 248, 178, 255];
    let mut tris = Vec::with_capacity(220);

    add_torus_at(&mut tris, [0.0, 0.0, 0.0], 20, 8, 0.44, 0.065, false, gold);
    add_torus_at(&mut tris, [0.0, 0.02, 0.0], 20, 6, 0.44, 0.032, false, glow);
    PropMesh::from_tris(tris)
}

/// 11. Knight Sword: leather grip, golden pommel & flared crossguard, and double-edged beveled steel blade.
fn mesh_sword() -> PropMesh {
    let steel = [214, 224, 240, 255];
    let edge = [244, 248, 255, 255];
    let gold = [244, 194, 58, 255];
    let grip = [78, 46, 28, 255];
    let gem = [48, 144, 255, 255];
    let mut tris = Vec::with_capacity(140);

    // Pommel + grip (centered at hand origin y = 0)
    add_ellipsoid(&mut tris, [0.0, -0.22, 0.0], [0.065, 0.065, 0.065], 8, 5, gold);
    add_box(&mut tris, [0.0, -0.06, 0.0], [0.038, 0.14, 0.038], grip);

    // Crossguard + center sapphire
    add_box(&mut tris, [0.0, 0.11, 0.0], [0.24, 0.045, 0.055], gold);
    add_ellipsoid(&mut tris, [0.0, 0.11, 0.055], [0.045, 0.045, 0.025], 6, 4, gem);
    add_ellipsoid(&mut tris, [0.0, 0.11, -0.055], [0.045, 0.045, 0.025], 6, 4, gem);

    // Diamond-section beveled blade from y = 0.155 to tip y = 1.45
    let (y0, y1, yt) = (0.155, 1.20, 1.48);
    let (w0, w1) = (0.095, 0.068);
    let (t0, t1) = (0.034, 0.022);
    let tip = [0.0, yt, 0.0];
    // Four longitudinal beveled faces + 4 tip faces
    flat_quad(&mut tris, [0.0, y0, t0], [w0, y0, 0.0], [w1, y1, 0.0], [0.0, y1, t1], edge);
    flat_quad(&mut tris, [-w0, y0, 0.0], [0.0, y0, t0], [0.0, y1, t1], [-w1, y1, 0.0], steel);
    flat_quad(&mut tris, [w0, y0, 0.0], [0.0, y0, -t0], [0.0, y1, -t1], [w1, y1, 0.0], steel);
    flat_quad(&mut tris, [0.0, y0, -t0], [-w0, y0, 0.0], [-w1, y1, 0.0], [0.0, y1, -t1], edge);

    flat_tri(&mut tris, [0.0, y1, t1], [w1, y1, 0.0], tip, edge);
    flat_tri(&mut tris, [-w1, y1, 0.0], [0.0, y1, t1], tip, steel);
    flat_tri(&mut tris, [w1, y1, 0.0], [0.0, y1, -t1], tip, steel);
    flat_tri(&mut tris, [0.0, y1, -t1], [-w1, y1, 0.0], tip, edge);

    PropMesh::from_tris(tris)
}

/// 12. Skateboard: kicktail deck with grip tape, bold graphic stripes, metal trucks, and 4 bright wheels.
fn mesh_skateboard() -> PropMesh {
    let grip = [38, 40, 48, 255];
    let deck = [232, 62, 74, 255];
    let stripe = [64, 224, 208, 255];
    let metal = [184, 194, 210, 255];
    let wheel = [255, 206, 56, 255];
    let mut tris = Vec::with_capacity(200);

    // Main flat deck oriented vertically along Y (ready to strap on the back, or rotate 90° for feet!)
    add_box(&mut tris, [0.0, 0.0, 0.012], [0.22, 0.56, 0.014], grip);
    add_box(&mut tris, [0.0, 0.0, -0.012], [0.22, 0.56, 0.014], deck);
    add_box(&mut tris, [0.0, 0.0, -0.028], [0.16, 0.34, 0.006], stripe);

    // Upturned nose & tail kicktails
    for sign in [-1.0f32, 1.0] {
        let y0 = sign * 0.56;
        let y1 = sign * 0.78;
        let z_tip = 0.095;
        flat_quad(&mut tris, [-0.21, y0, 0.026], [0.21, y0, 0.026], [0.15, y1, z_tip], [-0.15, y1, z_tip], grip);
        flat_quad(&mut tris, [0.21, y0, -0.026], [-0.21, y0, -0.026], [-0.15, y1, z_tip - 0.035], [0.15, y1, z_tip - 0.035], deck);
    }

    // Two metal trucks + four wheels facing -Z (away from fighter's back)
    for ty in [-0.36f32, 0.36] {
        add_box(&mut tris, [0.0, ty, -0.06], [0.07, 0.06, 0.04], metal);
        add_box(&mut tris, [0.0, ty, -0.105], [0.21, 0.025, 0.025], metal);
        for wx in [-0.19f32, 0.19] {
            add_ellipsoid(&mut tris, [wx, ty, -0.105], [0.055, 0.075, 0.075], 8, 5, wheel);
        }
    }
    PropMesh::from_tris(tris)
}

// ---- 5 Construction Primitives ----

fn mesh_cube(color: [u8; 4]) -> PropMesh {
    let mut tris = Vec::with_capacity(12);
    add_box(&mut tris, [0.0, 0.0, 0.0], [0.5, 0.5, 0.5], color);
    PropMesh::from_tris(tris)
}

fn mesh_sphere(segs: usize, rings: usize, color: [u8; 4]) -> PropMesh {
    let mut tris = Vec::with_capacity(segs * rings * 2);
    add_ellipsoid(&mut tris, [0.0, 0.0, 0.0], [0.5, 0.5, 0.5], segs, rings, color);
    PropMesh::from_tris(tris)
}

fn mesh_cylinder(segs: usize, color: [u8; 4]) -> PropMesh {
    let mut tris = Vec::with_capacity(segs * 4);
    let r = 0.5;
    for i in 0..segs {
        let a = TAU * i as f32 / segs as f32;
        let b = TAU * (i + 1) as f32 / segs as f32;
        let (sa, ca) = a.sin_cos();
        let (sb, cb) = b.sin_cos();
        let (na, nb) = ([sa, 0.0, ca], [sb, 0.0, cb]);
        let v00 = PropVertex { pos: [r * sa, 0.0, r * ca], normal: na, color };
        let v10 = PropVertex { pos: [r * sb, 0.0, r * cb], normal: nb, color };
        let v11 = PropVertex { pos: [r * sb, 1.0, r * cb], normal: nb, color };
        let v01 = PropVertex { pos: [r * sa, 1.0, r * ca], normal: na, color };
        tris.push([v00, v10, v11]);
        tris.push([v00, v11, v01]);
        flat_tri(&mut tris, [r * sa, 1.0, r * ca], [r * sb, 1.0, r * cb], [0.0, 1.0, 0.0], color);
        flat_tri(&mut tris, [r * sb, 0.0, r * cb], [r * sa, 0.0, r * ca], [0.0, 0.0, 0.0], color);
    }
    PropMesh::from_tris(tris)
}

fn mesh_cone(segs: usize, color: [u8; 4]) -> PropMesh {
    let mut tris = Vec::with_capacity(segs * 2);
    add_lathe(&mut tris, segs, &[(0.0, 0.5, color), (1.0, 0.005, color)], true, true);
    PropMesh::from_tris(tris)
}

fn mesh_torus(major_segs: usize, minor_segs: usize, major_r: f32, minor_r: f32, color: [u8; 4]) -> PropMesh {
    let mut tris = Vec::with_capacity(major_segs * minor_segs * 2);
    add_torus_at(&mut tris, [0.0, 0.0, 0.0], major_segs, minor_segs, major_r, minor_r, false, color);
    PropMesh::from_tris(tris)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_12_starter_props_20_melee_items_and_5_primitives() {
        let cat = all();
        assert_eq!(cat.len(), 37);
        let primitives = cat.iter().filter(|p| p.category == PropCategory::Primitive).count();
        let melee_items = cat.iter().filter(|p| p.category == PropCategory::MeleeItem).count();
        let sculpted = cat.len() - primitives - melee_items;
        assert_eq!((sculpted, melee_items, primitives), (12, 20, 5));

        let mut ids = std::collections::HashSet::new();
        for p in cat {
            assert!(ids.insert(p.id), "duplicate prop id {}", p.id);
            match &p.source {
                PropSource::Mesh(mesh) => {
                    assert!(!mesh.tris.is_empty(), "empty mesh for {}", p.id);
                    assert!(mesh.radius > 0.0 && mesh.radius.is_finite());
                    for tri in &mesh.tris {
                        for v in tri {
                            assert!(v.pos.iter().all(|x| x.is_finite()), "NaN pos in {}", p.id);
                            assert!(v.normal.iter().all(|x| x.is_finite()), "NaN normal in {}", p.id);
                        }
                    }
                }
                PropSource::Disc { file, .. } => {
                    assert!(file.starts_with("Ty") && file.ends_with(".dat"), "bad disc file {file}");
                }
            }
        }
        assert!(by_id("traffic_cone").is_some());
        assert!(by_id("melee_bunny_hood").is_some());
        assert!(by_id("melee_mr_saturn").is_some());
    }
}
