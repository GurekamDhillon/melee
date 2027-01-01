//! Step 4: Slippi / Nucleus rigid prop baker.
//!
//! Bakes a fighter's placed [`PropInstance`]s into a standard Melee costume `.dat` (a mixed wardrobe `.dat` or the disc's
//! `Pl??Nr.dat`) without touching the skeleton, so the result passes `cosmetics::check`, `skin_guard::check` and
//! Nucleus / `tgg-hsd`'s Slippi check.
//!
//! The game numbers a costume's parts from joint to joint (`ftParts_SetupParts`), and the fighter's tables hide and show
//! them by that number (`ftParts_80074D7C`): a part in front of others hides the wrong ones. So the props are parts behind
//! every other, one for each picture, and their meshes follow their bones by weight (`SetupEnvelopeModelMtx`).

use crate::cosmetics::{self, Archive};
use crate::dat_copy::{Copier, Kind::*};
use melee_engine::props::{
    disc_mesh::{self, DiscTex},
    glb_import,
    model::{normalize3, resolve_instance, Mat4, PropInstance},
    profile,
    registry::{self, PropSource},
};
use melee_runtime::dat::DatBuilder;
use std::collections::{BTreeMap, HashMap};

const JOBJ_SKELETON: u32 = 1 << 0;
const JOBJ_SKELETON_ROOT: u32 = 1 << 1;
const JOBJ_LIGHTING: u32 = 1 << 7;
const JOBJ_OPA: u32 = 1 << 18;
const JOBJ_TEXEDGE: u32 = 1 << 20;
const JOBJ_ROOT_OPA: u32 = 1 << 28;
const JOBJ_ROOT_TEXEDGE: u32 = 1 << 30;

/// Melee's hard part (DObj) cap on a fighter costume.
pub const MAX_SLIPPI_PARTS: usize = 124;

#[derive(Clone, Copy)]
struct BakedTri {
    pos: [[f32; 3]; 3],
    nrm: [[f32; 3]; 3],
    clr: [[u8; 4]; 3],
    uv: [[f32; 2]; 3],
}

/// What one part wears: a model's own picture with its colour (the key tells them apart), or the [`Paint`] of them all.
type Look = Option<([u64; 3], [u8; 4])>;

/// The triangles of one look by their bone.
#[derive(Default)]
struct Part {
    tex: Option<DiscTex>,
    bones: BTreeMap<usize, Vec<BakedTri>>,
}

fn mul_rgba(a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
    [
        ((a[0] as u16 * b[0] as u16) / 255) as u8,
        ((a[1] as u16 * b[1] as u16) / 255) as u8,
        ((a[2] as u16 * b[2] as u16) / 255) as u8,
        ((a[3] as u16 * b[3] as u16) / 255) as u8,
    ]
}

fn share_root<'a>(file: &'a Archive) -> Result<&'a (String, u32), String> {
    file.roots.iter().find(|r| r.0.ends_with("_Share_joint")).ok_or_else(|| "not a fighter costume".to_string())
}

/// The parent of every joint.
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
) -> Result<Vec<u8>, String> {
    let prof = profile::by_fk(fk).ok_or_else(|| format!("unknown fighter kind {fk}"))?;
    let base_arch = Archive::parse(base_dat)?;
    let share_name = share_root(&base_arch)?.0.clone();

    let mut copier = Copier::new(&base_arch);
    copier.most = u32::MAX;
    let src_joints = copier.set_model(share_root(&base_arch)?.1)?;
    let parents = joint_parents(&base_arch, &src_joints)?;

    // how many parts there are, and the joint of the last one
    let (mut existing_parts, mut last) = (0, 0);
    for (i, &joff) in src_joints.iter().enumerate() {
        let here = copier.list(base_arch.ptr(joff + 0x10)?, 4)?.len();
        if here > 0 {
            (existing_parts, last) = (existing_parts + here, i);
        }
    }
    // Copy the entire base costume (skeleton, outfits, materials, matanim_joints) verbatim.
    for (name, at) in &base_arch.roots {
        let new = copier.copy(if name.ends_with("_Share_joint") { Joint } else { MatAnimJoint }, *at)?;
        copier.to.public(name, new);
    }
    let dst_joints: Vec<u32> = src_joints.iter().map(|j| copier.done[&(Joint, *j)].0).collect();

    // Resolve and bucket every visible prop's triangles by look and target bone index.
    let mut looks: BTreeMap<Look, Part> = BTreeMap::new();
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
        let m = &resolved.bone_local;
        let mut add = |tris: &mut dyn Iterator<Item = [([f32; 3], [f32; 3], [u8; 4], [f32; 2]); 3]>, colour, tex: Option<&DiscTex>| {
            let part = looks.entry(tex.map(|t| ([t.guest_key, t.wrap_s as u64, t.wrap_t as u64], colour))).or_default();
            part.tex = tex.cloned();
            part.bones.entry(bone).or_default().extend(tris.map(|tri| BakedTri {
                pos: tri.map(|v| m.transform_point(v.0)),
                nrm: tri.map(|v| normalize3(m.transform_normal(v.1))),
                clr: tri.map(|v| mul_rgba(v.2, colour)),
                uv: tri.map(|v| v.3),
            }));
        };
        let mut add_model = |dm: &disc_mesh::DiscModel| {
            for sub in &dm.submeshes {
                let tris = sub.tris.iter().map(|tri| tri.map(|v| (v.pos, v.normal, v.color, v.uv)));
                add(&mut { tris }, mul_rgba(sub.diffuse, inst.tint), sub.tex.as_ref());
            }
        };
        match registry::by_id(&inst.prop).map(|def| &def.source) {
            Some(PropSource::Mesh(mesh)) => add(&mut mesh.tris.iter().map(|tri| tri.map(|v| (v.pos, v.normal, v.color, [0.0; 2]))), inst.tint, None),
            Some(PropSource::Disc { file, base_at_zero }) => {
                disc_mesh::with_model(file, *base_at_zero, add_model);
            }
            None => {
                glb_import::with_custom(&inst.prop, |cp| add_model(&cp.model));
            }
        }
    }

    looks.values_mut().for_each(|part| part.bones.retain(|_, tris| !tris.is_empty()));
    looks.retain(|_, part| !part.bones.is_empty());
    if existing_parts + looks.len() > MAX_SLIPPI_PARTS {
        return Err("Too many parts for Slippi. Take a prop or a piece off".into());
    }
    if !looks.is_empty() {
        // `_HSD_mkEnvelopeModelNodeMtx`: under a skeleton's root a mesh that follows one bone is in the bone's space, on
        // another joint of the skeleton in that joint's own
        let on = |i: usize| -> Result<Option<Mat4>, String> {
            let flags = base_arch.word(src_joints[i] + 4)?;
            Ok(match inverse_bind(&base_arch, src_joints[i])? {
                _ if flags & JOBJ_SKELETON_ROOT != 0 => None,
                Some(m) if flags & JOBJ_SKELETON != 0 => Some(m),
                _ => return Err("no joint for the props".into()),
            })
        };
        let (owner, own) = (last..src_joints.len()).find_map(|i| Some((i, on(i).ok()?))).ok_or("This costume has no joint for props")?;

        // from a bone's space to the owner's
        let mut into: BTreeMap<usize, Mat4> = BTreeMap::new();
        for &bone in looks.values().flat_map(|part| part.bones.keys()) {
            let Some(own) = own.filter(|_| !into.contains_key(&bone)) else { continue };
            let bind = match inverse_bind(&base_arch, src_joints[bone])? {
                Some(m) => m,
                None => {
                    let chain: Vec<u32> = std::iter::successors(Some(bone), |&i| parents[i]).map(|i| src_joints[i]).collect();
                    let m = crate::skin_guard::rest_inverse(&chain, |at| base_arch.word(at).map(f32::from_bits))?.ok_or("a bone without a size")?;
                    let at = copier.to.alloc(0x30, 4);
                    m.iter().flatten().zip(0..).for_each(|(v, k)| copier.to.put_f32(at + 4 * k, *v));
                    copier.to.put_ptr(dst_joints[bone] + 0x38, at);
                    Mat4([m[0], m[1], m[2], [0.0, 0.0, 0.0, 1.0]])
                }
            };
            into.insert(bone, own.mul(&bind.inverse().ok_or("a bone without a size")?));
        }
        for (look, part) in looks {
            let mut meshes: Vec<(u32, Vec<BakedTri>)> = Vec::new();
            for (bone, mut tris) in part.bones {
                if let Some(to) = into.get(&bone) {
                    for tri in &mut tris {
                        tri.pos = tri.pos.map(|p| to.transform_point(p));
                        tri.nrm = tri.nrm.map(|n| normalize3(to.transform_normal(n)));
                    }
                }
                meshes.push((dst_joints[bone], tris));
            }
            let dobj = emit_dobj(&mut copier.to, &mut meshes, look.map(|l| l.1).zip(part.tex.as_ref()));
            append_dobj(&mut copier.to, dst_joints[owner], dobj);
        }

        // drawn and lit, and `HSD_JObjDispAll` comes by
        or_u32(&mut copier.to, dst_joints[owner] + 4, JOBJ_LIGHTING | JOBJ_OPA | JOBJ_TEXEDGE);
        for p in std::iter::successors(parents[owner], |&p| parents[p]) {
            or_u32(&mut copier.to, dst_joints[p] + 4, JOBJ_ROOT_OPA | JOBJ_ROOT_TEXEDGE);
        }
    }

    let made = copier.to.finish();
    cosmetics::check(disc_dat, &made)?;
    crate::skin_guard::check(&made, &share_name, None)?;
    Ok(made)
}

fn inverse_bind(file: &Archive, joint: u32) -> Result<Option<Mat4>, String> {
    let Some(at) = file.ptr(joint + 0x38)? else { return Ok(None) };
    let mut m = Mat4::IDENTITY;
    for k in 0..12 {
        m.0[k / 4][k % 4] = f32::from_bits(file.word(at + 4 * k as u32)?);
    }
    Ok(Some(m))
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

/// The colours of all triangles in one RGB565 picture, a square of four texels for each three colours: three of them in
/// the corners and the fourth so that the filter between them blends as vertex colours do. The game has no light on
/// vertex colours (`MObjMakeTExp` with RENDER_VERTEX and RENDER_DIFFUSE), and no costume of the disc asks for it.
#[derive(Default)]
struct Paint {
    at: HashMap<[[u8; 3]; 3], u32>,
    squares: Vec<[[u8; 3]; 3]>,
}

impl Paint {
    fn new(meshes: &[(u32, Vec<BakedTri>)]) -> Self {
        let mut paint = Paint::default();
        for tri in meshes.iter().flat_map(|m| &m.1) {
            paint.at.entry(rgb565(tri)).or_insert_with_key(|k| {
                paint.squares.push(*k);
                paint.squares.len() as u32 - 1
            });
        }
        paint
    }

    /// The picture's size in tiles of 4x4 texels, which have four squares each.
    fn tiles(&self) -> [u32; 2] {
        let n = self.squares.len().div_ceil(4) as u32;
        let wide = ((n as f32).sqrt().ceil() as u32).next_power_of_two();
        [wide, n.div_ceil(wide).next_power_of_two()]
    }

    /// Where the triangle's three colours are.
    fn uv(&self, tri: &BakedTri) -> [[f32; 2]; 3] {
        let (i, [w, h]) = (self.at[&rgb565(tri)], self.tiles());
        let (x, y) = (i / 4 % w * 4 + i % 2 * 2, i / 4 / w * 4 + i % 4 / 2 * 2);
        [[0, 0], [1, 0], [0, 1]].map(|[u, v]| [((x + u) as f32 + 0.5) / (4 * w) as f32, ((y + v) as f32 + 0.5) / (4 * h) as f32])
    }

    fn emit(&self, b: &mut DatBuilder) -> u32 {
        let [w, h] = self.tiles();
        let texels = b.alloc((w * h * 32) as usize, 32);
        for (i, &[c, right, below]) in (0..).zip(&self.squares) {
            let last = std::array::from_fn(|k| (right[k] + below[k]).saturating_sub(c[k]).min([31, 63, 31][k]));
            for (k, [r, g, b_]) in (0..).zip([c, right, below, last]) {
                let texel = (i % 4 / 2 * 2 + k / 2) * 4 + i % 2 * 2 + k % 2;
                b.put_u16(texels + i / 4 * 32 + texel * 2, (r as u16) << 11 | (g as u16) << 5 | b_ as u16);
            }
        }
        emit_image(b, texels, [4 * w as u16, 4 * h as u16], 4) // GX_TF_RGB565
    }
}

/// An `HSD_ImageDesc`.
fn emit_image(b: &mut DatBuilder, texels: u32, [w, h]: [u16; 2], format: u32) -> u32 {
    let image = b.alloc(0x18, 4);
    b.put_ptr(image, texels);
    b.put_u16(image + 4, w);
    b.put_u16(image + 6, h);
    b.put_u32(image + 8, format);
    image
}

fn emit_bytes(b: &mut DatBuilder, bytes: &[u8]) -> u32 {
    let at = b.alloc(bytes.len(), 32);
    b.data[at as usize..][..bytes.len()].copy_from_slice(bytes);
    at
}

fn rgb565(tri: &BakedTri) -> [[u8; 3]; 3] {
    tri.clr.map(|[r, g, b, _]| [r >> 3, g >> 2, b >> 3])
}

/// One lit part: a mesh for every bone, in a model's own picture or in the paint of its colours.
fn emit_dobj(b: &mut DatBuilder, meshes: &mut [(u32, Vec<BakedTri>)], worn: Option<([u8; 4], &DiscTex)>) -> u32 {
    let tobj = b.alloc(0x5C, 4); // HSD_TObjDesc; GX_CLAMP both ways
    let image = match worn {
        Some((_, tex)) => {
            b.put_u32(tobj + 0x34, tex.wrap_s);
            b.put_u32(tobj + 0x38, tex.wrap_t);
            if let Some((colours, format, n)) = &tex.tlut {
                let (colours, tlut) = (emit_bytes(b, colours), b.alloc(0x10, 4)); // HSD_TlutDesc
                b.put_ptr(tlut, colours);
                b.put_u32(tlut + 4, *format);
                b.put_u16(tlut + 0xC, *n);
                b.put_ptr(tobj + 0x50, tlut);
            }
            let texels = emit_bytes(b, &tex.data);
            emit_image(b, texels, [tex.width, tex.height], tex.format)
        }
        None => {
            let paint = Paint::new(meshes);
            meshes.iter_mut().flat_map(|m| &mut m.1).for_each(|tri| tri.uv = paint.uv(tri));
            paint.emit(b)
        }
    };
    b.put_u32(tobj + 0xC, 4); // GX_TG_TEX0
    (0..3).for_each(|k| b.put_f32(tobj + 0x1C + 4 * k, 1.0)); // scale
    (0..2).for_each(|k| b.put_u8(tobj + 0x3C + k, 1)); // repeats
    b.put_u32(tobj + 0x40, 3 << 20 | 4 << 16 | 1 << 4); // TEX_ALPHAMAP_MODULATE | TEX_COLORMAP_MODULATE | TEX_LIGHTMAP_DIFFUSE
    b.put_f32(tobj + 0x44, 1.0); // blending
    b.put_u32(tobj + 0x48, 1); // GX_LINEAR
    b.put_ptr(tobj + 0x4C, image);

    let dobj = b.alloc(0x10, 4);
    let mut link = dobj + 0xC;
    for (bone, tris) in meshes.iter() {
        let pobj = emit_mesh(b, *bone, tris);
        b.put_ptr(link, pobj);
        link = pobj + 4;
    }

    let mat = b.alloc(0x14, 4); // HSD_Material
    let colour = worn.map_or([255; 4], |w| w.0);
    for (at, colour) in [(0, 0x7F7F_7FFF), (4, u32::from_be_bytes(colour)), (8, 0xFFFF_FFFF)] {
        b.put_u32(mat + at, colour); // ambient, diffuse, specular
    }
    b.put_f32(mat + 0xC, colour[3] as f32 / 255.0); // alpha
    b.put_f32(mat + 0x10, 50.0); // shininess

    let mobj = b.alloc(0x18, 4);
    // RENDER_DIFFUSE | RENDER_TEX0, and RENDER_XLU where a picture can have holes
    b.put_u32(mobj + 4, 1 << 2 | 1 << 4 | (worn.is_some() as u32) << 30);
    b.put_ptr(mobj + 8, tobj);
    b.put_ptr(mobj + 0xC, mat);
    b.put_ptr(dobj + 8, mobj);
    dobj
}

/// Each value once in a table of 16-bit numbers, as fine as the largest allows (but 14 bits behind the point, which is what
/// GX takes for a normal): the table, the bits behind the point, and where each value is.
fn shorts<const N: usize>(b: &mut DatBuilder, values: impl Iterator<Item = [f32; N]> + Clone) -> (u32, u8, Vec<u16>) {
    let most = values.clone().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
    let frac = (0..=14).rev().find(|f| most * (1 << f) as f32 <= 32767.0).unwrap_or(0);
    let (mut seen, mut bytes) = (HashMap::new(), Vec::new());
    let at = values.map(|v| {
        let v = v.map(|x| (x * (1 << frac) as f32).round() as i16);
        let next = seen.len() as u16;
        *seen.entry(v).or_insert_with(|| {
            bytes.extend(v.iter().flat_map(|x| x.to_be_bytes()));
            next
        })
    }).collect();
    (emit_bytes(b, &bytes), frac, at)
}

/// An `HSD_PObjDesc` that follows `bone` with a weight of one.
fn emit_mesh(b: &mut DatBuilder, bone: u32, tris: &[BakedTri]) -> u32 {
    // the count of a display list is a u16
    let tris = &tris[..tris.len().min(20_000)];
    let corners = || tris.iter().flat_map(|t| (0..3).map(move |k| (t.pos[k], t.nrm[k], t.uv[k])));
    let (pos, pos_frac, at) = shorts(b, corners().map(|c| c.0));
    let (nrm, nrm_frac, towards) = shorts(b, corners().map(|c| c.1.map(|v| v.clamp(-1.0, 1.0))));
    let (tex, tex_frac, seen) = shorts(b, corners().map(|c| c.2));

    // the display list, in blocks of 32 bytes: a matrix and three numbers for each corner
    let size = (3 + at.len() * 7).next_multiple_of(32);
    let list = b.alloc(size, 32);
    b.put_u8(list, 0x90); // GX_TRIANGLES | GX_VTXFMT0
    b.put_u16(list + 1, at.len() as u16);
    for (k, corner) in (0..).zip(at.iter().zip(&towards).zip(&seen)) {
        let ((p, n), t) = corner;
        [p, n, t].into_iter().zip(0..).for_each(|(i, j)| b.put_u16(list + 4 + 7 * k + 2 * j, *i));
    }

    // HSD_VtxDescList: {attribute, GX_DIRECT 1 or GX_INDEX16 3, components, type, fraction, stride, table}, GX_VA_NULL at the end
    let vdesc = b.alloc(5 * 0x18, 4);
    let descs = [
        (0, 1, 0, 0, 0, 0, None),                // GX_VA_PNMTXIDX: the first weight of the list
        (9, 3, 1, 3, pos_frac, 6, Some(pos)),    // GX_VA_POS, XYZ, S16
        (10, 3, 0, 3, nrm_frac, 6, Some(nrm)),   // GX_VA_NRM, XYZ, S16
        (13, 3, 1, 3, tex_frac, 4, Some(tex)),   // GX_VA_TEX0, ST, S16
        (0xFF, 0, 0, 0, 0, 0, None),
    ];
    for (i, (attr, how, count, ty, frac, stride, table)) in descs.into_iter().enumerate() {
        let at = vdesc + 0x18 * i as u32;
        [attr, how, count, ty].into_iter().zip(0..).for_each(|(v, k)| b.put_u32(at + 4 * k, v));
        b.put_u8(at + 0x10, frac);
        b.put_u16(at + 0x12, stride);
        if let Some(table) = table {
            b.put_ptr(at + 0x14, table);
        }
    }

    // the weights: one, all on the bone
    let (weight, weights) = (b.alloc(0x10, 4), b.alloc(8, 4));
    b.put_ptr(weight, bone);
    b.put_f32(weight + 4, 1.0);
    b.put_ptr(weights, weight);

    // HSD_PObjDesc: POBJ_ENVELOPE, both sides drawn
    let pobj = b.alloc(0x18, 4);
    b.put_ptr(pobj + 8, vdesc);
    b.put_u16(pobj + 0xC, 0x2000);
    b.put_u16(pobj + 0xE, (size / 32) as u16);
    b.put_ptr(pobj + 0x10, list);
    b.put_ptr(pobj + 0x14, weights);
    pobj
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_engine::props::model::{Parent, SocketId};

    /// A skeleton of joints side by side under a root, and `parts` on the last one.
    fn costume(joints: u32, parts: usize) -> Vec<u8> {
        let mut b = DatBuilder::new();
        let (at, anims) = (b.alloc(joints as usize * 0x40, 4), b.alloc(joints as usize * 0xC, 4));
        b.public("PlyFc5K_Share_joint", at);
        b.public("PlyFc5K_Share_matanim_joint", anims);
        for i in 0..joints {
            (0..3).for_each(|k| b.put_f32(at + 0x40 * i + 0x20 + 4 * k, 1.0));
            if i + 1 < joints {
                let (next, anim) = if i == 0 { (8, 0) } else { (0xC, 4) };
                b.put_ptr(at + 0x40 * i + next, at + 0x40 * (i + 1));
                b.put_ptr(anims + 0xC * i + anim, anims + 0xC * (i + 1));
            }
        }
        let last = at + 0x40 * (joints - 1);
        b.put_u32(at + 4, JOBJ_SKELETON_ROOT);
        b.put_u32(last + 4, JOBJ_SKELETON);
        let bind = b.alloc(0x30, 4);
        (0..3).for_each(|k| b.put_f32(bind + 20 * k, 1.0));
        b.put_ptr(last + 0x38, bind);
        let tri = BakedTri { pos: [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], nrm: [[0.0, 0.0, 1.0]; 3], clr: [[255; 4]; 3], uv: [[0.0; 2]; 3] };
        for _ in 0..parts {
            let part = emit_dobj(&mut b, &mut [(last, vec![tri])], None);
            append_dobj(&mut b, last, part);
        }
        b.finish()
    }

    /// Every part in the game's order: its joint, and how many meshes it has.
    fn parts(dat: &[u8]) -> Vec<(usize, usize)> {
        let file = Archive::parse(dat).unwrap();
        let mut copier = Copier::new(&file);
        let joints = copier.set_model(share_root(&file).unwrap().1).unwrap();
        let meshes = |part: u32| copier.list(file.ptr(part + 0xC).unwrap(), 4).unwrap().len();
        let on = |j: u32| copier.list(file.ptr(j + 0x10).unwrap(), 4).unwrap();
        joints.iter().enumerate().flat_map(|(i, &j)| on(j).into_iter().map(move |p| (i, p))).map(|(i, p)| (i, meshes(p))).collect()
    }

    fn props() -> [PropInstance; 3] {
        let mut duck = PropInstance::new(2, "rubber_duck", SocketId::Head);
        duck.parent = Parent::Prop(1);
        duck.position = [0.0, 0.9, 0.0];
        [PropInstance::new(1, "top_hat", SocketId::Head), duck, PropInstance::new(3, "wings", SocketId::Chest)]
    }

    /// The fighter's tables know the parts by their number: ours is behind them all, one for two bones.
    #[test]
    fn props_are_one_part_behind_the_others() {
        let disc = costume(46, 10);
        let made = bake_props_into_dat(&disc, &disc, 22, &props()).unwrap();
        assert_eq!(parts(&made), [vec![(45, 1); 10], vec![(45, 2)]].concat());
        let verdict = tgg_hsd::safety::check_costume(&disc, &made);
        assert!(verdict.is_cosmetic(), "{verdict:?}");

        let full = costume(46, MAX_SLIPPI_PARTS);
        assert!(bake_props_into_dat(&full, &full, 22, &props()).is_err());
    }

    #[test]
    fn a_triangle_finds_its_colours() {
        let tri = |i: u8| BakedTri { pos: [[0.0; 3]; 3], nrm: [[0.0; 3]; 3], clr: [0, 1, 2].map(|k| [8 * i, 80 * k, 248 - 8 * i, 255]), uv: [[0.0; 2]; 3] };
        let tris: Vec<_> = (0..30).map(tri).collect();
        let (meshes, mut b) = ([(0, tris.clone()), (0, tris.clone())], DatBuilder::new());
        let paint = Paint::new(&meshes);
        assert_eq!(paint.squares.len(), 30);
        let image = paint.emit(&mut b);
        let (texels, [w, h]) = (b.data[image as usize - paint.tiles().iter().product::<u32>() as usize * 32..].to_vec(), paint.tiles());
        for t in &tris {
            for (uv, want) in paint.uv(t).into_iter().zip(rgb565(t)) {
                let (x, y) = ((uv[0] * (4 * w) as f32) as usize, (uv[1] * (4 * h) as f32) as usize);
                let at = (y / 4 * w as usize + x / 4) * 32 + (y % 4 * 4 + x % 4) * 2;
                let got = u16::from_be_bytes([texels[at], texels[at + 1]]);
                assert_eq!([got >> 11, got >> 5 & 63, got & 31], want.map(u16::from));
            }
        }
    }

    /// A model's own picture comes along with its colours and its edges, and a vertex is there once.
    #[test]
    fn a_model_keeps_its_picture() {
        let tex = DiscTex { data: vec![7; 32].into(), width: 8, height: 4, format: 9, wrap_s: 1, wrap_t: 2, guest_key: 1, tlut: Some((vec![9; 32].into(), 2, 16)) };
        let tri = BakedTri { pos: [[-3.5, 0.0, 0.25], [100.0, 0.0, 0.0], [0.0, 1.0, 0.0]], nrm: [[0.0, 0.0, -1.0]; 3], clr: [[255; 4]; 3], uv: [[2.5, -1.0], [0.0; 2], [0.0; 2]] };
        let mut b = DatBuilder::new();
        let dobj = emit_dobj(&mut b, &mut [(0, vec![tri; 9])], Some(([10, 20, 30, 255], &tex)));
        let word = |at: u32| u32::from_be_bytes(b.data[at as usize..][..4].try_into().unwrap());
        let short = |at: u32| i16::from_be_bytes(b.data[at as usize..][..2].try_into().unwrap());
        let mobj = word(dobj + 8);
        let (tobj, mat) = (word(mobj + 8), word(mobj + 0xC));
        assert_eq!((word(mat + 4), word(tobj + 0x34), word(tobj + 0x38)), (0x0A14_1EFF, 1, 2));
        let (image, tlut) = (word(tobj + 0x4C), word(tobj + 0x50));
        assert_eq!((word(word(image)), word(image + 4), word(image + 8)), (0x0707_0707, 8 << 16 | 4, 9));
        assert_eq!((word(word(tlut)), word(tlut + 4), short(tlut + 0xC)), (0x0909_0909, 2, 16));

        let pobj = word(dobj + 0xC);
        let (attrs, list) = (word(pobj + 8), word(pobj + 0x10));
        assert_eq!(short(list + 1), 27);
        for (k, want) in [(1, &tri.pos[0][..]), (2, &tri.nrm[0]), (3, &tri.uv[0])] {
            let at = attrs + 0x18 * k;
            // the last triangle's first corner
            let i = short(list + 4 + 7 * 24 + 2 * (k - 1)) as u32;
            assert!(i < 3);
            let scale = (1 << b.data[at as usize + 0x10]) as f32;
            let got: Vec<f32> = (0..want.len() as u32).map(|c| short(word(at + 0x14) + i * want.len() as u32 * 2 + 2 * c) as f32 / scale).collect();
            assert_eq!(got, want);
        }
    }

    /// Needs the disc (`GW_ISO_VANILLA`): the same for every fighter's own costume.
    #[test]
    fn every_fighter_takes_props() {
        let Ok(iso) = std::env::var("GW_ISO_VANILLA") else { return };
        let mut files = melee_engine::gcm::Gcm::open(&iso).unwrap();
        for (fk, f) in crate::wardrobe::FIGHTERS.iter().enumerate().filter(|(fk, _)| profile::by_fk(*fk).is_some()) {
            let disc = files.read_vanilla(&format!("Pl{}Nr.dat", f.pl)).unwrap();
            let made = bake_props_into_dat(&disc, &disc, fk, &props()).unwrap_or_else(|e| panic!("{}: {e}", f.pl));
            let (before, after) = (parts(&disc), parts(&made));
            assert_eq!(after[..before.len()], before, "{}", f.pl);
            assert_eq!(after.len(), before.len() + 1, "{}", f.pl);
            let verdict = tgg_hsd::safety::check_costume(&disc, &made);
            assert!(verdict.is_cosmetic(), "{} {verdict:?}", f.pl);
        }
    }
}
