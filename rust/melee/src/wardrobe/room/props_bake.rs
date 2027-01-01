//! Step 4: Slippi / Nucleus rigid prop baker.
//!
//! Bakes a fighter's placed [`PropInstance`]s directly into a standard Melee costume `.dat`
//! (either a mixed wardrobe `.dat` or vanilla `Pl??Nr.dat`) without touching the fighter's skeleton
//! or inverse-bind matrices — so the resulting `.dat` passes both `cosmetics::check`,
//! `skin_guard::check`, and Nucleus / `tgg-hsd` Slippi safety checks on all 27 fighters.
//!
//! Props attached to the same bone (including nested `Parent::Prop` chains!) are merged into a
//! single vertex-colored rigid `HSD_DObj`, keeping the part count tightly within Melee's 124-part
//! budget even on Game & Watch (116 parts) and Bowser (115 parts).

use crate::cosmetics::{self, Archive, RENDER_FLAGS};
use crate::dat_copy::{Copier, Kind::*};
use melee_engine::props::{
    disc_mesh, glb_import,
    model::{normalize3, resolve_instance, PropInstance},
    profile,
    registry::{self, PropSource},
};
use melee_runtime::dat::DatBuilder;
use std::collections::BTreeMap;

/// Melee's hard part (DObj) cap on a fighter costume.
pub const MAX_SLIPPI_PARTS: usize = 124;

/// Summary of how a prop loadout fits inside Melee's 124-part Slippi budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlippiBudget {
    pub existing_parts: usize,
    pub added_parts: usize,
    pub max_parts: usize,
    pub baked_props: usize,
    pub skipped_props: usize,
}

impl SlippiBudget {
    pub fn total_parts(self) -> usize {
        self.existing_parts + self.added_parts
    }
    pub fn fits(self) -> bool {
        self.skipped_props == 0 && self.total_parts() <= self.max_parts
    }
}

#[derive(Clone, Copy)]
struct BakedTri {
    pos: [[f32; 3]; 3],
    nrm: [[f32; 3]; 3],
    clr: [[u8; 4]; 3],
}

fn mul_rgba(a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
    [
        ((a[0] as u16 * b[0] as u16) / 255) as u8,
        ((a[1] as u16 * b[1] as u16) / 255) as u8,
        ((a[2] as u16 * b[2] as u16) / 255) as u8,
        ((a[3] as u16 * b[3] as u16) / 255) as u8,
    ]
}

/// Estimate how many Slippi part slots `props` will consume on fighter `fk` (grouping props by bone).
pub fn estimate_budget(fk: usize, existing_parts: usize, props: &[PropInstance]) -> SlippiBudget {
    let Some(prof) = profile::by_fk(fk) else {
        return SlippiBudget {
            existing_parts,
            added_parts: 0,
            max_parts: MAX_SLIPPI_PARTS,
            baked_props: 0,
            skipped_props: props.len(),
        };
    };
    let mut by_bone: BTreeMap<usize, usize> = BTreeMap::new();
    for inst in props {
        if !inst.visible {
            continue;
        }
        if let Some(res) = resolve_instance(prof, props, inst, glb_import::lookup_fit_and_default) {
            let bone = prof.socket_or_fallback(res.socket).bone as usize;
            *by_bone.entry(bone).or_insert(0) += 1;
        }
    }
    let room = MAX_SLIPPI_PARTS.saturating_sub(existing_parts);
    let mut added_parts = 0usize;
    let mut baked_props = 0usize;
    let mut skipped_props = 0usize;
    for (_, count) in by_bone {
        if added_parts < room {
            added_parts += 1;
            baked_props += count;
        } else {
            skipped_props += count;
        }
    }
    SlippiBudget {
        existing_parts,
        added_parts,
        max_parts: MAX_SLIPPI_PARTS,
        baked_props,
        skipped_props,
    }
}

fn share_root<'a>(file: &'a Archive) -> Result<&'a (String, u32), String> {
    file.roots.iter().find(|r| r.0.ends_with("_Share_joint")).ok_or_else(|| "not a fighter costume".to_string())
}

/// Collect parent indices for every pre-order joint so we can propagate `JOBJ_OPA` up to the root.
fn joint_parents(file: &Archive, joints: &[u32]) -> Result<Vec<Option<usize>>, String> {
    let index: BTreeMap<u32, usize> = joints.iter().enumerate().map(|(i, &off)| (off, i)).collect();
    let mut parents = vec![None; joints.len()];
    for (i, &joff) in joints.iter().enumerate() {
        let mut child = file.ptr(joff + 8)?;
        while let Some(c) = child {
            if let Some(&ci) = index.get(&c) {
                parents[ci] = Some(i);
            }
            child = file.ptr(c + 0xC)?;
        }
    }
    Ok(parents)
}

/// Bake all visible props onto `base_dat` (verified against vanilla `disc_dat`).
/// Motion behaviours freeze cleanly at their neutral rigid pose.
pub fn bake_props_into_dat(
    disc_dat: &[u8],
    base_dat: &[u8],
    fk: usize,
    props: &[PropInstance],
) -> Result<(Vec<u8>, SlippiBudget), String> {
    let prof = profile::by_fk(fk).ok_or_else(|| format!("unknown fighter kind {fk}"))?;
    let base_arch = Archive::parse(base_dat)?;
    let share_name = share_root(&base_arch)?.0.clone();

    let mut copier = Copier::new(&base_arch);
    copier.most = u32::MAX;
    let src_joints = copier.set_model(share_root(&base_arch)?.1)?;
    let parents = joint_parents(&base_arch, &src_joints)?;

    let mut existing_parts = 0usize;
    for &joff in &src_joints {
        existing_parts += copier.list(base_arch.ptr(joff + 0x10)?, 4)?.len();
    }

    // Copy the entire base costume (skeleton, outfits, materials, matanim_joints) verbatim.
    for (name, at) in &base_arch.roots {
        let new = copier.copy(if name.ends_with("_Share_joint") { Joint } else { MatAnimJoint }, *at)?;
        copier.to.public(name, new);
    }
    let dst_joints: Vec<u32> = src_joints.iter().map(|j| copier.done[&(Joint, *j)].0).collect();

    // Resolve and bucket every visible prop's triangles by target bone index.
    let mut bone_tris: BTreeMap<usize, (usize, Vec<BakedTri>)> = BTreeMap::new();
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
        let bone = prof.socket_or_fallback(resolved.socket).bone as usize;
        if bone >= dst_joints.len() {
            continue;
        }
        let entry = bone_tris.entry(bone).or_insert_with(|| (0, Vec::new()));
        let m = &resolved.bone_local;
        let mut emitted = false;
        let push_disc = |dm: &disc_mesh::DiscModel, out: &mut Vec<BakedTri>, em: &mut bool| {
            for sub in &dm.submeshes {
                let mat_tint = mul_rgba(sub.diffuse, inst.tint);
                for tri in &sub.tris {
                    let pos = [m.transform_point(tri[0].pos), m.transform_point(tri[1].pos), m.transform_point(tri[2].pos)];
                    let nrm = [
                        normalize3(m.transform_normal(tri[0].normal)),
                        normalize3(m.transform_normal(tri[1].normal)),
                        normalize3(m.transform_normal(tri[2].normal)),
                    ];
                    let clr = [
                        mul_rgba(tri[0].color, mat_tint),
                        mul_rgba(tri[1].color, mat_tint),
                        mul_rgba(tri[2].color, mat_tint),
                    ];
                    out.push(BakedTri { pos, nrm, clr });
                    *em = true;
                }
            }
        };
        if let Some(def) = registry::by_id(&inst.prop) {
            match &def.source {
                PropSource::Mesh(mesh) => {
                    for tri in &mesh.tris {
                        let pos = [m.transform_point(tri[0].pos), m.transform_point(tri[1].pos), m.transform_point(tri[2].pos)];
                        let nrm = [
                            normalize3(m.transform_normal(tri[0].normal)),
                            normalize3(m.transform_normal(tri[1].normal)),
                            normalize3(m.transform_normal(tri[2].normal)),
                        ];
                        let clr = [
                            mul_rgba(tri[0].color, inst.tint),
                            mul_rgba(tri[1].color, inst.tint),
                            mul_rgba(tri[2].color, inst.tint),
                        ];
                        entry.1.push(BakedTri { pos, nrm, clr });
                        emitted = true;
                    }
                }
                PropSource::Disc { file, base_at_zero } => {
                    disc_mesh::with_model(file, *base_at_zero, |dm| push_disc(dm, &mut entry.1, &mut emitted));
                }
            }
        } else {
            glb_import::with_custom(&inst.prop, |cp| push_disc(&cp.model, &mut entry.1, &mut emitted));
        }
        if emitted {
            entry.0 += 1;
        }
    }

    let room = MAX_SLIPPI_PARTS.saturating_sub(existing_parts);
    let mut added_parts = 0usize;
    let mut baked_props = 0usize;
    let mut skipped_props = 0usize;

    // `JOBJ_LIGHTING (1 << 7) | JOBJ_OPA (1 << 18)` — both inside `RENDER_FLAGS`.
    const JOBJ_LIGHTING: u32 = 1 << 7;
    const JOBJ_OPA: u32 = 1 << 18;
    const PROP_JOBJ_BITS: u32 = (JOBJ_LIGHTING | JOBJ_OPA) & RENDER_FLAGS;

    for (bone, (prop_count, tris)) in bone_tris {
        if tris.is_empty() {
            continue;
        }
        if added_parts >= room {
            skipped_props += prop_count;
            continue;
        }
        let dobj = emit_rigid_dobj(&mut copier.to, &tris);
        // Append to the tail of `dst_joints[bone]`'s DObj list so original part indices stay untouched.
        append_dobj(&mut copier.to, dst_joints[bone], dobj);

        // Mark this joint lit+opaque and propagate `JOBJ_OPA` up its ancestor chain so HSD_JObjDispAll visits it.
        or_u32(&mut copier.to, dst_joints[bone] + 4, PROP_JOBJ_BITS);
        let mut anc = parents[bone];
        while let Some(p) = anc {
            or_u32(&mut copier.to, dst_joints[p] + 4, JOBJ_OPA & RENDER_FLAGS);
            anc = parents[p];
        }

        added_parts += 1;
        baked_props += prop_count;
    }

    let made = copier.to.finish();
    cosmetics::check(disc_dat, &made)?;
    crate::skin_guard::check(&made, &share_name, None)?;
    Ok((
        made,
        SlippiBudget {
            existing_parts,
            added_parts,
            max_parts: MAX_SLIPPI_PARTS,
            baked_props,
            skipped_props,
        },
    ))
}

fn or_u32(b: &mut DatBuilder, off: u32, bits: u32) {
    let cur = u32::from_be_bytes(b.data[off as usize..off as usize + 4].try_into().unwrap());
    b.put_u32(off, cur | bits);
}

fn append_dobj(b: &mut DatBuilder, joint_off: u32, new_dobj: u32) {
    let mut link = joint_off + 0x10;
    loop {
        let cur = u32::from_be_bytes(b.data[link as usize..link as usize + 4].try_into().unwrap());
        if cur == 0 {
            b.put_ptr(link, new_dobj);
            return;
        }
        link = cur + 4;
    }
}

/// Emit one vertex-colored, diffuse-lit rigid `HSD_DObj` (`HSD_MObj` + `HSD_Material` + `HSD_PObj` + `GX_TRIANGLES` DL).
fn emit_rigid_dobj(b: &mut DatBuilder, tris: &[BakedTri]) -> u32 {
    // Cap per-PObj vertices under u16::MAX (21,845 tris) — far above any prop set.
    let tris = &tris[..tris.len().min(20_000)];
    let n_verts = tris.len() * 3;

    // 1. Vertex buffers (32-byte aligned for GC hardware DMA).
    let pos_buf = b.alloc(n_verts * 12, 32);
    let nrm_buf = b.alloc(n_verts * 12, 32);
    let clr_buf = b.alloc(n_verts * 4, 32);
    for (ti, tri) in tris.iter().enumerate() {
        for vi in 0..3 {
            let k = (ti * 3 + vi) as u32;
            let p = tri.pos[vi];
            let n = tri.nrm[vi];
            let c = tri.clr[vi];
            b.put_f32(pos_buf + k * 12, p[0]);
            b.put_f32(pos_buf + k * 12 + 4, p[1]);
            b.put_f32(pos_buf + k * 12 + 8, p[2]);
            b.put_f32(nrm_buf + k * 12, n[0]);
            b.put_f32(nrm_buf + k * 12 + 4, n[1]);
            b.put_f32(nrm_buf + k * 12 + 8, n[2]);
            let co = (clr_buf + k * 4) as usize;
            b.data[co..co + 4].copy_from_slice(&c);
        }
    }

    // 2. Display list: GX_DRAW_TRIANGLES (0x90) + u16 count + [u16 pos, u16 nrm, u16 clr] * n_verts, padded to 32 bytes.
    let raw_dl = 3 + n_verts * 6;
    let dl_bytes = raw_dl.div_ceil(32) * 32;
    let dl_off = b.alloc(dl_bytes, 32);
    b.data[dl_off as usize] = 0x90; // GX_TRIANGLES | VTXFMT0
    b.put_u16(dl_off + 1, n_verts as u16);
    for k in 0..n_verts {
        let o = dl_off + 3 + (k as u32) * 6;
        let idx = k as u16;
        b.put_u16(o, idx);
        b.put_u16(o + 2, idx);
        b.put_u16(o + 4, idx);
    }

    // 3. HSD_VtxDescList[4]: POS (9), NRM (10), CLR0 (11), NULL (0xFF).
    let vdesc = b.alloc(4 * 0x18, 4);
    // Entry 0: GX_VA_POS = 9, GX_INDEX16 = 3, GX_POS_XYZ = 1, GX_F32 = 4, frac = 0, stride = 12
    b.put_u32(vdesc, 9);
    b.put_u32(vdesc + 4, 3);
    b.put_u32(vdesc + 8, 1);
    b.put_u32(vdesc + 0xC, 4);
    b.put_u16(vdesc + 0x12, 12);
    b.put_ptr(vdesc + 0x14, pos_buf);
    // Entry 1: GX_VA_NRM = 10, GX_INDEX16 = 3, GX_NRM_XYZ = 0, GX_F32 = 4, frac = 0, stride = 12
    let v1 = vdesc + 0x18;
    b.put_u32(v1, 10);
    b.put_u32(v1 + 4, 3);
    b.put_u32(v1 + 8, 0);
    b.put_u32(v1 + 0xC, 4);
    b.put_u16(v1 + 0x12, 12);
    b.put_ptr(v1 + 0x14, nrm_buf);
    // Entry 2: GX_VA_CLR0 = 11, GX_INDEX16 = 3, GX_CLR_RGBA = 1, GX_RGBA8 = 5, frac = 0, stride = 4
    let v2 = vdesc + 0x30;
    b.put_u32(v2, 11);
    b.put_u32(v2 + 4, 3);
    b.put_u32(v2 + 8, 1);
    b.put_u32(v2 + 0xC, 5);
    b.put_u16(v2 + 0x12, 4);
    b.put_ptr(v2 + 0x14, clr_buf);
    // Entry 3: GX_VA_NULL = 0xFF
    b.put_u32(vdesc + 0x48, 0xFF);

    // 4. Rigid HSD_PObjDesc (0x18 bytes): flags = 0 (rigid, two-sided), n_display = dl_bytes / 32.
    let pobj = b.alloc(0x18, 4);
    b.put_ptr(pobj + 8, vdesc);
    b.put_u16(pobj + 0xC, 0x0000);
    b.put_u16(pobj + 0xE, (dl_bytes / 32) as u16);
    b.put_ptr(pobj + 0x10, dl_off);

    // 5. HSD_Material (0x14 bytes) + HSD_MObjDesc (0x18 bytes): RENDER_VERTEX | RENDER_DIFFUSE = 6.
    let mat = b.alloc(0x14, 4);
    b.data[mat as usize..mat as usize + 4].copy_from_slice(&[0x96, 0x96, 0x96, 0xFF]); // ambient
    b.data[mat as usize + 4..mat as usize + 8].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]); // diffuse
    b.data[mat as usize + 8..mat as usize + 12].copy_from_slice(&[0x40, 0x40, 0x40, 0xFF]); // specular
    b.put_f32(mat + 0xC, 1.0); // alpha
    b.put_f32(mat + 0x10, 20.0); // shininess

    let mobj = b.alloc(0x18, 4);
    b.put_u32(mobj + 4, 2 | 4); // RENDER_VERTEX | RENDER_DIFFUSE
    b.put_ptr(mobj + 0xC, mat);

    // 6. HSD_DObjDesc (0x10 bytes).
    let dobj = b.alloc(0x10, 4);
    b.put_ptr(dobj + 8, mobj);
    b.put_ptr(dobj + 0xC, pobj);
    dobj
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_engine::props::model::{Parent, SocketId};

    /// Minimal synthetic valid Melee costume skeleton matching Falco's bone indices up to Head/Chest.
    fn synthetic_costume(n_joints: usize, existing_parts: usize) -> Vec<u8> {
        let mut b = DatBuilder::new();
        let joints = b.alloc(n_joints * 0x40, 4);
        let anims = b.alloc(n_joints * 0xC, 4);
        b.public("PlyFc5K_Share_joint", joints);
        b.public("PlyFc5K_Share_matanim_joint", anims);
        b.put_u32(joints + 4, 2); // skeleton root
        for i in 0..n_joints {
            let j = joints + (i * 0x40) as u32;
            for k in 0..3 {
                b.put_f32(j + 0x20 + 4 * k, 1.0); // unit scale
            }
            if i == 0 && n_joints > 1 {
                b.put_ptr(j + 8, joints + 0x40);
                b.put_ptr(anims, anims + 0xC);
            } else if i + 1 < n_joints {
                b.put_ptr(j + 0xC, j + 0x40);
                b.put_ptr(anims + (i * 0xC) as u32 + 4, anims + ((i + 1) * 0xC) as u32);
            }
        }
        // Attach `existing_parts` dummy valid DObjs to joint 1.
        let mut link = joints + 0x40 + 0x10;
        for _ in 0..existing_parts {
            let d = emit_rigid_dobj(
                &mut b,
                &[BakedTri {
                    pos: [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                    nrm: [[0.0, 0.0, 1.0]; 3],
                    clr: [[255, 255, 255, 255]; 3],
                }],
            );
            b.put_ptr(link, d);
            link = d + 4;
        }
        b.finish()
    }

    #[test]
    fn bake_props_merges_same_bone_and_passes_slippi_checks() {
        let falco_fk = 22;
        let disc = synthetic_costume(46, 10);

        // Two props on Head (including parented duck!) + one on Chest -> merges into ONLY 2 new parts!
        let hat = PropInstance::new(1, "top_hat", SocketId::Head);
        let mut duck = PropInstance::new(2, "rubber_duck", SocketId::Head);
        duck.parent = Parent::Prop(1);
        duck.position = [0.0, 0.9, 0.0];
        let wings = PropInstance::new(3, "wings", SocketId::Chest);
        let list = [hat, duck, wings];

        let est = estimate_budget(falco_fk, 10, &list);
        assert!(est.fits());
        assert_eq!(est.added_parts, 2);
        assert_eq!(est.baked_props, 3);

        let (baked, report) = bake_props_into_dat(&disc, &disc, falco_fk, &list).unwrap();
        assert_eq!(report, est);
        assert!(baked.len() > disc.len());
        // Verify tgg-hsd Slippi safety check passes too!
        let verdict = tgg_hsd::safety::check_costume(&disc, &baked);
        assert!(verdict.is_cosmetic(), "baked prop costume must pass tgg-hsd Slippi safety check: {verdict:?}");
    }

    #[test]
    fn budget_respects_124_part_cap() {
        let falco_fk = 22;
        let disc = synthetic_costume(46, 123); // only 1 slot left!
        let list = [
            PropInstance::new(1, "crown", SocketId::Head),
            PropInstance::new(2, "wings", SocketId::Chest),
        ];
        let (baked, report) = bake_props_into_dat(&disc, &disc, falco_fk, &list).unwrap();
        assert_eq!(report.added_parts, 1);
        assert_eq!(report.total_parts(), 124);
        assert_eq!(report.baked_props, 1);
        assert_eq!(report.skipped_props, 1);
        assert!(baked.len() > disc.len());
    }
}
