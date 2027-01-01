//! Render-only live prop drawing for both live matches and the Toy Box preview room.
//!
//! Draws directly via `GxShim` using standard opaque vertex-lit `GX_TRIANGLES` in the target bone's
//! matrix frame (`view * bone_jobj.mtx`), and tags each bone draw with `pose_capture::rigid` so
//! high-refresh-rate frame interpolation moves every prop in lockstep with the fighter's skeleton.
//! Never writes to simulation memory or rollback state.

use super::assembly::Assembly;
use super::disc_mesh::{self, DiscModel};
use super::glb_import;
use super::model::{normalize3, quat_from_euler_deg, resolve_instance, Behaviour, Mat4, Parent, PropInstance, SocketId};
use super::profile;
use super::registry::{self, PropDef, PropMesh, PropSource};
use super::snap::{tangent_basis, SurfaceHit};
use super::{active_props_for_fighter, PROPS_ENABLED};
use crate::arena::{SysScope, SysStatic};
use crate::gxbridge;
use melee_gx::consts as gxc;
use melee_gx::shim::GxShim;
use melee_runtime::jobj::{JOBJ_HIDDEN, JOBJ_MTX_DIRTY};
use melee_runtime::mtx::concat;
use melee_runtime::pose_capture;
use melee_runtime::tu::{cobj, displayfunc_native, jobj, pobj};
use melee_types::{Fighter, HSD_GObj, HSD_JObj, Mtx, HSD_GOBJ_CLASS_FIGHTER};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use std::time::Instant;
use std::vec::Vec;

/// Per-instance cosmetic spring/pendulum state on the system heap (render-only, never rolled back).
#[derive(Clone, Copy, Debug)]
struct MotionState {
    last_world: [f32; 3],
    lag: [f32; 3],
    vel: [f32; 3],
    last_t: f32,
}

static MOTION_STATES: SysStatic<HashMap<(u8, usize, u32), MotionState>> = SysStatic::new(HashMap::new);
static MOTION_EPOCH: OnceLock<Instant> = OnceLock::new();

fn motion_seconds() -> f32 {
    MOTION_EPOCH.get_or_init(Instant::now).elapsed().as_secs_f32()
}

/// Evaluate a render-only cosmetic motion matrix in pivot-local space for `behaviour`.
fn cosmetic_motion_matrix(key: (u8, usize, u32), behaviour: Behaviour, bone_mtx: &Mtx, t: f32) -> Mat4 {
    match behaviour {
        Behaviour::Rigid => Mat4::IDENTITY,
        Behaviour::Spin => {
            let yaw = (t * 175.0) % 360.0;
            Mat4::from_trs([0.0; 3], quat_from_euler_deg([0.0, yaw, 0.0]), [1.0; 3])
        }
        Behaviour::Hover => {
            let dy = 0.42 * (t * 2.8).sin();
            let roll = 6.5 * (t * 1.9).cos();
            let pitch = 4.0 * (t * 1.5).sin();
            Mat4::from_trs([0.0, dy, 0.0], quat_from_euler_deg([pitch, 0.0, roll]), [1.0; 3])
        }
        Behaviour::Orbit => {
            let ang = t * 2.2;
            let r = 1.65;
            let (sa, ca) = ang.sin_cos();
            let pos = [r * ca, 0.30 * (t * 3.3).sin(), r * sa];
            let spin = (t * 110.0) % 360.0;
            Mat4::from_trs(pos, quat_from_euler_deg([0.0, spin, 0.0]), [1.0; 3])
        }
        Behaviour::Spring | Behaviour::Pendulum => {
            let world_p = [bone_mtx[0][3], bone_mtx[1][3], bone_mtx[2][3]];
            let lag = MOTION_STATES.with(|map| {
                let st = map.entry(key).or_insert(MotionState {
                    last_world: world_p,
                    lag: [0.0; 3],
                    vel: [0.0; 3],
                    last_t: t,
                });
                let dt = (t - st.last_t).clamp(0.0, 0.05);
                if dt > 1e-4 {
                    let dx = [
                        (world_p[0] - st.last_world[0]).clamp(-4.0, 4.0),
                        (world_p[1] - st.last_world[1]).clamp(-4.0, 4.0),
                        (world_p[2] - st.last_world[2]).clamp(-4.0, 4.0),
                    ];
                    let (k, damp) = if behaviour == Behaviour::Spring { (110.0, 9.0) } else { (42.0, 4.5) };
                    for a in 0..3 {
                        st.lag[a] = (st.lag[a] - dx[a]).clamp(-3.0, 3.0);
                        let acc = -k * st.lag[a] - damp * st.vel[a];
                        st.vel[a] += acc * dt;
                        st.lag[a] = (st.lag[a] + st.vel[a] * dt).clamp(-3.0, 3.0);
                    }
                    st.last_world = world_p;
                    st.last_t = t;
                }
                st.lag
            });
            if behaviour == Behaviour::Spring {
                // Bobblehead elastic bounce + subtle idle wobble.
                let wobble_x = 4.5 * (t * 4.2).sin();
                let wobble_z = 4.5 * (t * 3.7).cos();
                let pitch = (lag[2] * 18.0 + wobble_x).clamp(-38.0, 38.0);
                let roll = (-lag[0] * 18.0 + wobble_z).clamp(-38.0, 38.0);
                let dy = (lag[1] * 0.35 + 0.08 * (t * 5.0).sin()).clamp(-0.8, 0.8);
                Mat4::from_trs([0.0, dy, 0.0], quat_from_euler_deg([pitch, 0.0, roll]), [1.0; 3])
            } else {
                // Gravity-driven dangling pendulum sway.
                let sway_z = 7.0 * (t * 2.4).sin();
                let roll = (-lag[0] * 24.0 + sway_z).clamp(-45.0, 45.0);
                let pitch = (lag[2] * 22.0 + 3.5 * (t * 1.9).cos()).clamp(-40.0, 40.0);
                Mat4::from_trs([0.0; 3], quat_from_euler_deg([pitch, 0.0, roll]), [1.0; 3])
            }
        }
    }
}

/// Optional editor overlay state drawn in the Toy Box preview room.
#[derive(Clone, Copy, Debug, Default)]
pub struct GizmoOverlay {
    pub selected_id: Option<u32>,
    /// Active axis highlight: `Some(0)` = X (red), `Some(1)` = Y (green), `Some(2)` = Z (blue), `None` = all.
    pub active_axis: Option<usize>,
    /// Active mode: 0 = Move, 1 = Rotate, 2 = Scale.
    pub mode: u8,
}

unsafe fn match_seen() -> bool {
    PROPS_ENABLED.load(Ordering::Relaxed) && !pobj::DISCARD_HEADLESS && pobj::ext::gx_suppress_draws == 0
}

/// Match draw hook installed in `melee_fighter::tu::ftdrawcommon::PROP_DRAW`.
/// Runs on the opaque fighter pass (`arg1 == 0`) immediately after `HSD_JObjDispAll`.
pub fn draw_in_match(g: *mut HSD_GObj) {
    unsafe {
        if !match_seen() || g.is_null() || (*g).classifier != HSD_GOBJ_CLASS_FIGHTER as u16 {
            return;
        }
        let fp = (*g).user_data as *mut Fighter;
        if fp.is_null() || (*fp).parts.is_null() {
            return;
        }
        let (port, fk) = ((*fp).player_idx, (*fp).kind as usize);
        let Some(props) = active_props_for_fighter(port, fk) else { return };
        if props.is_empty() {
            return;
        }
        let Some(prof) = profile::by_fk(fk) else { return };
        let cur_cam = cobj::HSD_CObjGetCurrent();
        if cur_cam.is_null() {
            return;
        }
        let _sys = SysScope::enter();
        let view = (*cur_cam).view_mtx;
        let parts_num = (**melee_fighter::hooks::ft_parts_table().add(fk)).parts_num as usize;

        draw_resolved(port, prof, &props, &view, GizmoOverlay::default(), |sock| {
            let pidx = sock.part as usize;
            if pidx >= parts_num {
                return None;
            }
            let bone_j = (*(*fp).parts.add(pidx)).joint;
            if bone_j.is_null() || ((*bone_j).flags & (JOBJ_MTX_DIRTY | JOBJ_HIDDEN)) != 0 {
                return None;
            }
            Some(bone_j)
        });
    }
}

/// Draw a fighter's placed props onto a standalone `HSD_JObj` tree (used in the Toy Box preview room).
/// Ensures every target bone's world matrix is up to date before drawing.
pub unsafe fn draw_on_jobj_tree(
    fk: usize,
    root: *mut HSD_JObj,
    view: &Mtx,
    props: &[PropInstance],
    gizmo: GizmoOverlay,
) {
    if root.is_null() || props.is_empty() {
        return;
    }
    let Some(prof) = profile::by_fk(fk) else { return };
    let mut joints: Vec<*mut HSD_JObj> = Vec::new();
    collect_preorder(root, &mut joints);
    let _sys = SysScope::enter();

    draw_resolved(255, prof, props, view, gizmo, |sock| {
        let &bone_j = joints.get(sock.bone as usize)?;
        if bone_j.is_null() {
            return None;
        }
        if (*bone_j).flags & JOBJ_MTX_DIRTY != 0 {
            jobj::HSD_JObjSetupMatrix(bone_j);
        }
        Some(bone_j)
    });
}

/// Draw a single prop (procedural or Melee disc item) as a 3D miniature on a Toy Box shelf/cubby.
pub unsafe fn draw_pedestal_prop(
    prop: &PropDef,
    view: &Mtx,
    pos: [f32; 3],
    scale: f32,
    yaw: f32,
    tint: [u8; 4],
) {
    let _sys = SysScope::enter();
    let s = gxbridge::shim();
    let identity_bone: Mtx = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let make_model = |c: [f32; 3], radius: f32| {
        let (sy, cy) = yaw.sin_cos();
        let norm_scale = scale / radius.max(0.35);
        Mat4([
            [cy * norm_scale, 0.0, sy * norm_scale, pos[0] - (cy * c[0] + sy * c[2]) * norm_scale],
            [0.0, norm_scale, 0.0, pos[1] - c[1] * norm_scale],
            [-sy * norm_scale, 0.0, cy * norm_scale, pos[2] - (-sy * c[0] + cy * c[2]) * norm_scale],
            [0.0, 0.0, 0.0, 1.0],
        ])
    };

    match &prop.source {
        PropSource::Mesh(mesh) => {
            if mesh.tris.is_empty() {
                return;
            }
            setup_prop_gx(s, true);
            s.set_current_mtx(0);
            s.load_pos_mtx_imm(view, 0);
            let model = make_model(mesh.center, mesh.radius);
            emit_mesh(s, mesh, &model, &identity_bone, tint);
        }
        PropSource::Disc { file, base_at_zero } => {
            disc_mesh::with_model(file, *base_at_zero, |dm| {
                s.set_current_mtx(0);
                s.load_pos_mtx_imm(view, 0);
                let model = make_model(dm.center, dm.radius);
                emit_disc_model(s, dm, &model, &identity_bone, tint);
            });
        }
    }
    displayfunc_native::ext::HSD_StateInvalidate(-1);
}

/// Draw a local custom `.glb` prop as a 3D miniature on a Toy Box Prop Cupboard cubby.
pub unsafe fn draw_pedestal_custom(
    id: &str,
    view: &Mtx,
    pos: [f32; 3],
    scale: f32,
    yaw: f32,
    tint: [u8; 4],
) {
    let _sys = SysScope::enter();
    let s = gxbridge::shim();
    let identity_bone: Mtx = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    glb_import::with_custom(id, |cp| {
        let dm = &cp.model;
        let (sy, cy) = yaw.sin_cos();
        let norm_scale = scale / dm.radius.max(0.35);
        let c = dm.center;
        let model = Mat4([
            [cy * norm_scale, 0.0, sy * norm_scale, pos[0] - (cy * c[0] + sy * c[2]) * norm_scale],
            [0.0, norm_scale, 0.0, pos[1] - c[1] * norm_scale],
            [-sy * norm_scale, 0.0, cy * norm_scale, pos[2] - (-sy * c[0] + cy * c[2]) * norm_scale],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        s.set_current_mtx(0);
        s.load_pos_mtx_imm(view, 0);
        emit_disc_model(s, dm, &model, &identity_bone, tint);
        displayfunc_native::ext::HSD_StateInvalidate(-1);
    });
}

fn mini_socket_origin(s: SocketId) -> [f32; 3] {
    match s {
        SocketId::Head => [0.0, 0.55, 0.0],
        SocketId::Face => [0.0, 0.45, 0.45],
        SocketId::Neck => [0.0, 0.25, 0.0],
        SocketId::Chest => [0.0, 0.0, 0.0],
        SocketId::Waist => [0.0, -0.35, 0.0],
        SocketId::HandL | SocketId::ForearmL | SocketId::UpperArmL => [0.75, -0.05, 0.15],
        SocketId::HandR | SocketId::ForearmR | SocketId::UpperArmR => [-0.75, -0.05, 0.15],
        SocketId::FootL | SocketId::ShinL | SocketId::ThighL => [0.35, -0.75, 0.0],
        SocketId::FootR | SocketId::ShinR | SocketId::ThighR => [-0.35, -0.75, 0.0],
        SocketId::Tail => [0.0, -0.35, -0.60],
        SocketId::Weapon => [-0.80, 0.10, 0.25],
        SocketId::Root => [0.0, -0.50, 0.0],
    }
}

/// Draw a complete multi-prop [`Assembly`] as a composite 3D miniature on a Prop Cupboard `SETS` cubby.
pub unsafe fn draw_assembly_miniature(
    assembly: &Assembly,
    view: &Mtx,
    pos: [f32; 3],
    scale: f32,
    yaw: f32,
) {
    if assembly.props.is_empty() {
        return;
    }
    let _sys = SysScope::enter();
    let s = gxbridge::shim();
    let identity_bone: Mtx = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let (sy, cy) = yaw.sin_cos();
    let root_scale = scale * 0.78;
    let cubby_xf = Mat4([
        [cy * root_scale, 0.0, sy * root_scale, pos[0]],
        [0.0, root_scale, 0.0, pos[1] - 0.18 * scale],
        [-sy * root_scale, 0.0, cy * root_scale, pos[2]],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    let mut drew = false;
    for inst in &assembly.props {
        if !inst.visible {
            continue;
        }
        let Some(root_sock_default) = glb_import::lookup_default_socket(&inst.prop) else { continue };
        // Walk parent chain in miniature mannequin space.
        let mut chain: Vec<&PropInstance> = Vec::with_capacity(4);
        let mut cur = inst;
        let mut root_sock = root_sock_default;
        for _ in 0..8 {
            chain.push(cur);
            match cur.parent {
                Parent::Socket(sk) => {
                    root_sock = sk;
                    break;
                }
                Parent::Prop(pid) => {
                    if let Some(p) = assembly.props.iter().find(|x| x.id == pid) {
                        cur = p;
                    } else {
                        break;
                    }
                }
            }
        }
        let anchor = mini_socket_origin(root_sock);
        let mut m = cubby_xf.mul(&Mat4::from_trs(anchor, [0.0, 0.0, 0.0, 1.0], [1.0; 3]));
        let mini_dims = [0.78, 0.78, 0.78];
        for (depth, node) in chain.iter().rev().enumerate() {
            let (fit, default_m) = glb_import::lookup_fit_and_default(&node.prop);
            let player = node.local_matrix();
            let fit_m = if depth == 0 {
                Mat4::from_scale(fit.scale_for(mini_dims))
            } else {
                Mat4::IDENTITY
            };
            m = m.mul(&player).mul(&fit_m).mul(&default_m);
        }

        if let Some(def) = registry::by_id(&inst.prop) {
            match &def.source {
                PropSource::Mesh(mesh) => {
                    if mesh.tris.is_empty() {
                        continue;
                    }
                    setup_prop_gx(s, true);
                    s.set_current_mtx(0);
                    s.load_pos_mtx_imm(view, 0);
                    emit_mesh(s, mesh, &m, &identity_bone, inst.tint);
                    drew = true;
                }
                PropSource::Disc { file, base_at_zero } => {
                    disc_mesh::with_model(file, *base_at_zero, |dm| {
                        s.set_current_mtx(0);
                        s.load_pos_mtx_imm(view, 0);
                        emit_disc_model(s, dm, &m, &identity_bone, inst.tint);
                        drew = true;
                    });
                }
            }
        } else {
            glb_import::with_custom(&inst.prop, |cp| {
                s.set_current_mtx(0);
                s.load_pos_mtx_imm(view, 0);
                emit_disc_model(s, &cp.model, &m, &identity_bone, inst.tint);
                drew = true;
            });
        }
    }
    if drew {
        displayfunc_native::ext::HSD_StateInvalidate(-1);
    }
}

/// Draw a glowing 3D surface-snap reticle (ring + outward normal spike) directly on the fighter's surface.
pub unsafe fn draw_snap_reticle(view: &Mtx, hit: &SurfaceHit, pulse: f32) {
    let _sys = SysScope::enter();
    let s = gxbridge::shim();
    setup_prop_gx(s, false);
    s.set_current_mtx(0);
    s.load_pos_mtx_imm(view, 0);

    let (t, b) = tangent_basis(hit.world_normal);
    let n = hit.world_normal;
    let p = [
        hit.world_pos[0] + n[0] * 0.08,
        hit.world_pos[1] + n[1] * 0.08,
        hit.world_pos[2] + n[2] * 0.08,
    ];
    let add = |a: [f32; 3], b: [f32; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
    let mul = |a: [f32; 3], k: f32| [a[0] * k, a[1] * k, a[2] * k];

    let r_out = 1.05 + 0.12 * pulse.sin();
    let r_in = r_out * 0.72;
    let segs = 16usize;
    let cyan = [88, 248, 240, 255];
    let gold = [255, 224, 92, 255];

    let mut verts: Vec<([f32; 3], [u8; 4])> = Vec::with_capacity(segs * 6 + 24);
    let pt = |ang: f32, r: f32| {
        let (sa, ca) = ang.sin_cos();
        add(p, add(mul(t, ca * r), mul(b, sa * r)))
    };
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
        let o0 = pt(a0, r_out);
        let o1 = pt(a1, r_out);
        let i0 = pt(a0, r_in);
        let i1 = pt(a1, r_in);
        verts.push((o0, cyan));
        verts.push((o1, cyan));
        verts.push((i1, cyan));
        verts.push((o0, cyan));
        verts.push((i1, cyan));
        verts.push((i0, cyan));
    }
    // Outward normal pointer pyramid in gold.
    let tip = add(p, mul(n, 2.2));
    let base = [pt(0.0, 0.28), pt(1.5708, 0.28), pt(3.1416, 0.28), pt(4.7124, 0.28)];
    for k in 0..4 {
        verts.push((base[k], gold));
        verts.push((base[(k + 1) % 4], gold));
        verts.push((tip, gold));
    }

    s.begin(gxc::GX_TRIANGLES, gxc::GX_VTXFMT0, verts.len() as u16);
    for (pos3, col) in verts {
        s.gx.position3f32(pos3[0], pos3[1], pos3[2]);
        s.gx.color4u8(col[0], col[1], col[2], col[3]);
    }
    s.end();
    displayfunc_native::ext::HSD_StateInvalidate(-1);
}

pub(super) unsafe fn collect_preorder(mut j: *mut HSD_JObj, out: &mut Vec<*mut HSD_JObj>) {
    while !j.is_null() {
        out.push(j);
        collect_preorder((*j).child, out);
        j = (*j).next;
    }
}

unsafe fn draw_resolved(
    port_key: u8,
    prof: &profile::FighterProfile,
    props: &[PropInstance],
    view: &Mtx,
    gizmo: GizmoOverlay,
    mut bone_lookup: impl FnMut(&super::model::SocketProfile) -> Option<*mut HSD_JObj>,
) {
    let s = gxbridge::shim();
    let mut drew_any = false;
    let mut gizmo_target: Option<(*mut HSD_JObj, Mat4, f32)> = None;
    let t_sec = motion_seconds();

    for inst in props {
        if !inst.visible {
            continue;
        }
        if !glb_import::exists_any(&inst.prop) {
            continue;
        }
        let Some(resolved) = resolve_instance(prof, props, inst, glb_import::lookup_fit_and_default) else {
            continue;
        };
        let sock = prof.socket_or_fallback(resolved.socket);
        let Some(bone_j) = bone_lookup(sock) else { continue };

        let bone_mtx = (*bone_j).mtx;
        let mv = concat(view, &bone_mtx);
        s.set_current_mtx(0);
        s.load_pos_mtx_imm(&mv, 0);
        pose_capture::rigid(0, view.as_ptr(), mv.as_ptr(), bone_j);

        let draw_local = if inst.behaviour == Behaviour::Rigid {
            resolved.bone_local
        } else {
            let mot = cosmetic_motion_matrix((port_key, prof.fk, inst.id), inst.behaviour, &bone_mtx, t_sec);
            // Apply motion around the prop's fitted local frame cleanly.
            resolved.bone_local.mul(&mot)
        };

        if let Some(def) = registry::by_id(&inst.prop) {
            match &def.source {
                PropSource::Mesh(mesh) => {
                    setup_prop_gx(s, true);
                    emit_mesh(s, mesh, &draw_local, &bone_mtx, inst.tint);
                }
                PropSource::Disc { file, base_at_zero } => {
                    disc_mesh::with_model(file, *base_at_zero, |dm| {
                        emit_disc_model(s, dm, &draw_local, &bone_mtx, inst.tint);
                    });
                }
            }
        } else {
            glb_import::with_custom(&inst.prop, |cp| {
                emit_disc_model(s, &cp.model, &draw_local, &bone_mtx, inst.tint);
            });
        }
        drew_any = true;

        if gizmo.selected_id == Some(inst.id) {
            let axis_len = sock.reference_size().clamp(1.6, 5.5) * 0.9;
            gizmo_target = Some((bone_j, resolved.pivot_bone_local, axis_len));
        }
    }

    if let Some((bone_j, pivot_local, axis_len)) = gizmo_target {
        setup_prop_gx(s, false);
        let bone_mtx = (*bone_j).mtx;
        let mv = concat(view, &bone_mtx);
        s.set_current_mtx(0);
        s.load_pos_mtx_imm(&mv, 0);
        emit_gizmo(s, &pivot_local, axis_len, gizmo.active_axis, gizmo.mode);
        drew_any = true;
    }

    if drew_any {
        displayfunc_native::ext::HSD_StateInvalidate(-1);
    }
}

fn setup_prop_gx(s: &mut GxShim, depth_test: bool) {
    // Two-sided rendering so negative-scale mirroring never turns props inside-out.
    s.set_cull_mode(gxc::GX_CULL_NONE);
    s.set_alpha_compare(gxc::GX_ALWAYS, 0, gxc::GX_AOP_AND, gxc::GX_ALWAYS, 0);
    s.set_z_comp_loc(true);
    if depth_test {
        s.set_z_mode(true, gxc::GX_LEQUAL, true);
    } else {
        s.set_z_mode(true, gxc::GX_ALWAYS, false);
    }
    s.set_blend_mode(gxc::GX_BM_NONE, gxc::GX_BL_ONE, gxc::GX_BL_ZERO, gxc::GX_LO_CLEAR);
    s.set_color_update(true);
    s.set_alpha_update(false);
    s.set_dst_alpha(false, 0);
    s.set_num_chans(1);
    s.set_chan_ctrl(gxc::GX_COLOR0A0, false, gxc::GX_SRC_REG, gxc::GX_SRC_VTX, gxc::GX_LIGHT_NULL, gxc::GX_DF_NONE, gxc::GX_AF_NONE);
    s.set_num_tex_gens(0);
    s.set_num_ind_stages(0);
    s.set_num_tev_stages(1);
    s.set_tev_order(0, gxc::GX_TEXCOORD_NULL, gxc::GX_TEXMAP_NULL, gxc::GX_COLOR0A0);
    s.set_tev_op(0, gxc::GX_PASSCLR);
    s.set_tev_swap_mode(0, 0, 0);
    s.clear_vtx_desc();
    s.set_vtx_desc(gxc::GX_VA_POS, gxc::GX_DIRECT);
    s.set_vtx_desc(gxc::GX_VA_CLR0, gxc::GX_DIRECT);
    s.set_vtx_attr_fmt(gxc::GX_VTXFMT0, gxc::GX_VA_POS, gxc::GX_POS_XYZ, gxc::GX_F32, 0);
    s.set_vtx_attr_fmt(gxc::GX_VTXFMT0, gxc::GX_VA_CLR0, gxc::GX_CLR_RGBA, gxc::GX_RGBA8, 0);
}

fn shade_color(base: [u8; 4], tint: [u8; 4], world_normal: [f32; 3]) -> [u8; 4] {
    // Studio key + subtle back fill light matching Melee's warm front-left illumination.
    const KEY: [f32; 3] = [-0.36, 0.72, 0.59];
    const FILL: [f32; 3] = [0.48, -0.18, -0.86];
    let ndl = world_normal[0] * KEY[0] + world_normal[1] * KEY[1] + world_normal[2] * KEY[2];
    let ndf = (world_normal[0] * FILL[0] + world_normal[1] * FILL[1] + world_normal[2] * FILL[2]).max(0.0);
    // Soft half-Lambert ramp keeps shadows clean without crushing colours to black.
    let key = (0.5 * ndl + 0.5).clamp(0.0, 1.0);
    let lum = (0.38 + 0.68 * key * key + 0.14 * ndf).clamp(0.25, 1.15);
    let ch = |b: u8, t: u8| ((b as f32 * (t as f32 / 255.0) * lum).clamp(0.0, 255.0) + 0.5) as u8;
    [ch(base[0], tint[0]), ch(base[1], tint[1]), ch(base[2], tint[2]), ((base[3] as u16 * tint[3] as u16) / 255) as u8]
}

fn bone_rotate_dir(m: &Mtx, d: [f32; 3]) -> [f32; 3] {
    normalize3([
        m[0][0] * d[0] + m[0][1] * d[1] + m[0][2] * d[2],
        m[1][0] * d[0] + m[1][1] * d[1] + m[1][2] * d[2],
        m[2][0] * d[0] + m[2][1] * d[1] + m[2][2] * d[2],
    ])
}

fn setup_textured_prop_gx(s: &mut GxShim) {
    s.set_cull_mode(gxc::GX_CULL_NONE);
    s.set_alpha_compare(gxc::GX_GREATER, 16, gxc::GX_AOP_AND, gxc::GX_ALWAYS, 0);
    s.set_z_comp_loc(false);
    s.set_z_mode(true, gxc::GX_LEQUAL, true);
    s.set_blend_mode(gxc::GX_BM_BLEND, gxc::GX_BL_SRCALPHA, gxc::GX_BL_INVSRCALPHA, gxc::GX_LO_NOOP);
    s.set_color_update(true);
    s.set_alpha_update(false);
    s.set_dst_alpha(false, 0);
    s.set_num_chans(1);
    s.set_chan_ctrl(gxc::GX_COLOR0A0, false, gxc::GX_SRC_REG, gxc::GX_SRC_VTX, gxc::GX_LIGHT_NULL, gxc::GX_DF_NONE, gxc::GX_AF_NONE);
    s.set_num_tex_gens(1);
    s.set_tex_coord_gen2(0, gxc::GX_TG_MTX2x4, gxc::GX_TG_TEX0, gxc::GX_IDENTITY, false, gxc::GX_PTIDENTITY);
    s.set_num_ind_stages(0);
    s.set_num_tev_stages(1);
    s.set_tev_order(0, gxc::GX_TEXCOORD0, gxc::GX_TEXMAP0, gxc::GX_COLOR0A0);
    s.set_tev_op(0, gxc::GX_MODULATE);
    s.set_tev_swap_mode(0, 0, 0);
    s.clear_vtx_desc();
    s.set_vtx_desc(gxc::GX_VA_POS, gxc::GX_DIRECT);
    s.set_vtx_desc(gxc::GX_VA_CLR0, gxc::GX_DIRECT);
    s.set_vtx_desc(gxc::GX_VA_TEX0, gxc::GX_DIRECT);
    s.set_vtx_attr_fmt(gxc::GX_VTXFMT0, gxc::GX_VA_POS, gxc::GX_POS_XYZ, gxc::GX_F32, 0);
    s.set_vtx_attr_fmt(gxc::GX_VTXFMT0, gxc::GX_VA_CLR0, gxc::GX_CLR_RGBA, gxc::GX_RGBA8, 0);
    s.set_vtx_attr_fmt(gxc::GX_VTXFMT0, gxc::GX_VA_TEX0, gxc::GX_TEX_ST, gxc::GX_F32, 0);
}

fn emit_disc_model(s: &mut GxShim, dm: &DiscModel, bone_local: &Mat4, bone_mtx: &Mtx, tint: [u8; 4]) {
    let mul_rgba = |a: [u8; 4], b: [u8; 4]| [
        ((a[0] as u16 * b[0] as u16) / 255) as u8,
        ((a[1] as u16 * b[1] as u16) / 255) as u8,
        ((a[2] as u16 * b[2] as u16) / 255) as u8,
        ((a[3] as u16 * b[3] as u16) / 255) as u8,
    ];
    for sub in &dm.submeshes {
        let total_verts = sub.tris.len() * 3;
        if total_verts == 0 || total_verts > u16::MAX as usize {
            continue;
        }
        let mat_tint = mul_rgba(sub.diffuse, tint);
        let textured = sub.tex.as_ref().is_some_and(|t| dm.bind_texture(s, t));
        if textured {
            setup_textured_prop_gx(s);
            s.begin(gxc::GX_TRIANGLES, gxc::GX_VTXFMT0, total_verts as u16);
            for tri in &sub.tris {
                for v in tri {
                    let p = bone_local.transform_point(v.pos);
                    let n_bone = bone_local.transform_normal(v.normal);
                    let n_world = bone_rotate_dir(bone_mtx, n_bone);
                    let col = shade_color(v.color, mat_tint, n_world);
                    s.gx.position3f32(p[0], p[1], p[2]);
                    s.gx.color4u8(col[0], col[1], col[2], col[3]);
                    s.gx.tex_coord2f32(v.uv[0], v.uv[1]);
                }
            }
            s.end();
        } else {
            setup_prop_gx(s, true);
            s.begin(gxc::GX_TRIANGLES, gxc::GX_VTXFMT0, total_verts as u16);
            for tri in &sub.tris {
                for v in tri {
                    let p = bone_local.transform_point(v.pos);
                    let n_bone = bone_local.transform_normal(v.normal);
                    let n_world = bone_rotate_dir(bone_mtx, n_bone);
                    let col = shade_color(v.color, mat_tint, n_world);
                    s.gx.position3f32(p[0], p[1], p[2]);
                    s.gx.color4u8(col[0], col[1], col[2], col[3]);
                }
            }
            s.end();
        }
    }
}

fn emit_mesh(s: &mut GxShim, mesh: &PropMesh, bone_local: &Mat4, bone_mtx: &Mtx, tint: [u8; 4]) {
    let total_verts = mesh.tris.len() * 3;
    if total_verts == 0 || total_verts > u16::MAX as usize {
        return;
    }
    s.begin(gxc::GX_TRIANGLES, gxc::GX_VTXFMT0, total_verts as u16);
    for tri in &mesh.tris {
        for v in tri {
            let p = bone_local.transform_point(v.pos);
            let n_bone = bone_local.transform_normal(v.normal);
            let n_world = bone_rotate_dir(bone_mtx, n_bone);
            let col = shade_color(v.color, tint, n_world);
            s.gx.position3f32(p[0], p[1], p[2]);
            s.gx.color4u8(col[0], col[1], col[2], col[3]);
        }
    }
    s.end();
}

/// Draw a clean 3D XYZ gizmo (arrows for Move, rings/diamonds for Rotate, blocks for Scale) at the prop's pivot.
fn emit_gizmo(s: &mut GxShim, pivot: &Mat4, len: f32, active_axis: Option<usize>, mode: u8) {
    let axes: [([f32; 3], [f32; 3], [f32; 3], [u8; 4]); 3] = [
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [255, 76, 76, 255]),   // X = Red
        ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [82, 240, 118, 255]),  // Y = Green
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [78, 178, 255, 255]),  // Z = Blue
    ];
    let mut verts: Vec<([f32; 3], [u8; 4])> = Vec::with_capacity(144);
    let mut push_tri = |a: [f32; 3], b: [f32; 3], c: [f32; 3], col: [u8; 4]| {
        verts.push((pivot.transform_point(a), col));
        verts.push((pivot.transform_point(b), col));
        verts.push((pivot.transform_point(c), col));
    };

    for (idx, (dir, u, v, base_col)) in axes.into_iter().enumerate() {
        let highlighted = active_axis.is_none() || active_axis == Some(idx);
        let col = if active_axis == Some(idx) {
            [255, 232, 92, 255]
        } else if highlighted {
            base_col
        } else {
            [base_col[0] / 3, base_col[1] / 3, base_col[2] / 3, 255]
        };
        let r = if active_axis == Some(idx) { len * 0.055 } else { len * 0.036 };
        let shaft = len * 0.78;
        let tip_len = len;
        let add3 = |a: [f32; 3], b: [f32; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
        let mul3 = |a: [f32; 3], k: f32| [a[0] * k, a[1] * k, a[2] * k];

        // 4-sided shaft prism
        let ring = [mul3(u, r), mul3(v, r), mul3(u, -r), mul3(v, -r)];
        let end_shaft = mul3(dir, shaft);
        for k in 0..4 {
            let a0 = ring[k];
            let b0 = ring[(k + 1) % 4];
            let a1 = add3(end_shaft, a0);
            let b1 = add3(end_shaft, b0);
            push_tri(a0, b0, b1, col);
            push_tri(a0, b1, a1, col);
        }

        // Mode-specific handle cap: pyramid arrowhead (Move), diamond ring (Rotate), cube handle (Scale)
        let hr = r * 2.5;
        let hring = [mul3(u, hr), mul3(v, hr), mul3(u, -hr), mul3(v, -hr)];
        let tip = mul3(dir, tip_len);
        match mode {
            2 => {
                // Scale cube at shaft end
                for k in 0..4 {
                    let a0 = add3(end_shaft, hring[k]);
                    let b0 = add3(end_shaft, hring[(k + 1) % 4]);
                    let a1 = add3(tip, hring[k]);
                    let b1 = add3(tip, hring[(k + 1) % 4]);
                    push_tri(a0, b0, b1, col);
                    push_tri(a0, b1, a1, col);
                    push_tri(tip, a1, b1, col);
                }
            }
            1 => {
                // Rotate diamond octahedron at shaft end
                let mid = mul3(dir, 0.5 * (shaft + tip_len));
                for k in 0..4 {
                    let a = add3(mid, hring[k]);
                    let b = add3(mid, hring[(k + 1) % 4]);
                    push_tri(a, b, tip, col);
                    push_tri(b, a, end_shaft, col);
                }
            }
            _ => {
                // Move arrowhead cone
                for k in 0..4 {
                    let a = add3(end_shaft, hring[k]);
                    let b = add3(end_shaft, hring[(k + 1) % 4]);
                    push_tri(a, b, tip, col);
                }
            }
        }
    }

    if !verts.is_empty() {
        s.begin(gxc::GX_TRIANGLES, gxc::GX_VTXFMT0, verts.len() as u16);
        for (p, col) in verts {
            s.gx.position3f32(p[0], p[1], p[2]);
            s.gx.color4u8(col[0], col[1], col[2], col[3]);
        }
        s.end();
    }
}
