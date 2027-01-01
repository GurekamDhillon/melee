//! Rollback-safe pure-Rust loader for Melee `Ty*.dat` item/trophy models.
//!
//! Reads vanilla `.dat` files from the player's own disc into system-heap (`SysStatic`) memory,
//! never touching Melee's `HSD_ObjAlloc` game heap or rollback snapshots. Extracts rigid joint
//! geometry, material diffuse colours, and native GameCube `GXTexObj` / `GXTlutObj` descriptors
//! (CMPR, RGB565, RGB5A3, RGBA8, I4/I8/IA4/IA8, CI4/CI8) so real Melee items render natively
//! as textured, lit, tintable props in both live matches and the Toy Box.

use super::model::{normalize3, Mat4};
use crate::arena::SysStatic;
use melee_gx::consts as gxc;
use melee_gx::shim::GxShim;
use melee_gx::state::{TexObj, TlutObj};
use melee_gx::GxData;
use melee_runtime::dat::DatArchive;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub struct DiscVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub color: [u8; 4],
    pub uv: [f32; 2],
    /// The matrix slot (PNMTXIDX / 3) of a skinned vertex; 0 on a rigid one.
    pub slot: u8,
}

#[derive(Clone)]
pub struct DiscTex {
    pub data: GxData,
    pub width: u16,
    pub height: u16,
    pub format: u32,
    pub wrap_s: u32,
    pub wrap_t: u32,
    pub guest_key: u64,
    pub tlut: Option<(GxData, u32, u16)>,
}

#[derive(Clone)]
pub struct DiscSubmesh {
    pub tris: Vec<[DiscVertex; 3]>,
    pub diffuse: [u8; 4],
    pub tex: Option<DiscTex>,
}

/// One cached Melee disc trophy/item model, normalized to canonical prop space
/// (max horizontal extent ~1.0, base at `y = 0` or centered).
pub struct DiscModel {
    pub submeshes: Vec<DiscSubmesh>,
    pub center: [f32; 3],
    pub radius: f32,
}

impl DiscModel {
    /// Bind a submesh's native GameCube texture (including CI4/CI8 TLUT if present) into `GX_TEXMAP0`.
    pub fn bind_texture(&self, s: &mut GxShim, tex: &DiscTex) -> bool {
        let mut to = TexObj::default();
        if let Some((ref tlut_data, tlut_fmt, entries)) = tex.tlut {
            let mut tl = TlutObj::default();
            s.init_tlut_obj(&mut tl, Some(tlut_data.clone()), tlut_fmt, entries);
            s.load_tlut(&tl, 0);
            s.init_tex_obj_ci(&mut to, Some(tex.data.clone()), tex.width, tex.height, tex.format, tex.wrap_s, tex.wrap_t, false, 0);
        } else {
            s.init_tex_obj(&mut to, Some(tex.data.clone()), tex.width, tex.height, tex.format, tex.wrap_s, tex.wrap_t, false);
        }
        to.guest = tex.guest_key;
        GxShim::init_tex_obj_lod(&mut to, gxc::GX_LINEAR, gxc::GX_LINEAR, 0.0, 0.0, 0.0, false, false, 0);
        s.load_tex_obj(&mut to, 0);
        true
    }
}

/// System-heap cache of loaded `Ty*.dat` models (keyed by filename, e.g. `"TyUsahat.dat"`).
static CACHE: SysStatic<HashMap<&'static str, Option<DiscModel>>> = SysStatic::new(HashMap::new);

/// Run `f` with the cached [`DiscModel`] for `file`, lazily loading & parsing it from the vanilla disc once.
pub fn with_model<R>(file: &'static str, base_at_zero: bool, f: impl FnOnce(&DiscModel) -> R) -> Option<R> {
    CACHE.with(|map| {
        if !map.contains_key(file) {
            let loaded = load_from_disc(file, base_at_zero);
            if loaded.is_none() {
                eprintln!("props: could not load disc item model {file}");
            }
            map.insert(file, loaded);
        }
        map.get(file)?.as_ref().map(f)
    })
}

fn load_from_disc(file: &str, base_at_zero: bool) -> Option<DiscModel> {
    let bytes = crate::host::Host::get().disc.read_vanilla(file).ok()?;
    let mut model = parse_dat(bytes, base_at_zero)?;
    if file == "TyMSword.dat" {
        // the rest is the stone it stands in
        model.submeshes.truncate(3);
    }
    Some(model)
}

/// Parse a `Ty*.dat` archive into a normalized [`DiscModel`] (pure Rust, zero game-heap allocations).
pub fn parse_dat(bytes: Vec<u8>, base_at_zero: bool) -> Option<DiscModel> {
    let raw: Box<[u8]> = bytes.into_boxed_slice();
    let dat = DatArchive::parse(&raw).ok()?;
    // First public symbol ending in `_joint` (skipping anim/matanim/shapeanim).
    let root_off = dat
        .publics
        .iter()
        .find(|p| {
            p.name.ends_with("_joint")
                && !p.name.ends_with("animjoint")
                && !p.name.ends_with("matanim_joint")
                && !p.name.ends_with("shapeanim_joint")
        })?
        .offset as usize;

    let r = Reader::new(&dat);
    let d = r.d;

    let joints = r.joints(root_off);

    let mut submeshes: Vec<DiscSubmesh> = Vec::new();
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);

    for JointAt { at: joff, world, .. } in joints {
        let flags = r.u32_at(joff + 4).unwrap_or(0);
        if flags & 0x4020 != 0 {
            continue; // hidden or spline/ptcl joint
        }
        let mut dobj = r.ptr_at(joff + 0x10);
        while let Some(doff) = dobj {
            let mut diffuse = [255u8, 255, 255, 255];
            let mut tex: Option<DiscTex> = None;
            let mut uv_scale = [1.0f32, 1.0];
            let mut uv_trans = [0.0f32, 0.0];

            if let Some(moff) = r.ptr_at(doff + 0x08) {
                if let Some(mat_off) = r.ptr_at(moff + 0x0C) {
                    if mat_off + 8 <= d.len() {
                        // HSD_Material: +0 ambient (4), +4 diffuse (4), +8 specular (4)
                        diffuse = [d[mat_off + 4], d[mat_off + 5], d[mat_off + 6], d[mat_off + 7]];
                    }
                }
                if let Some(toff) = r.ptr_at(moff + 0x08) {
                    if toff + 0x54 <= d.len() {
                        uv_scale = [r.f32_at(toff + 0x1C).unwrap_or(1.0), r.f32_at(toff + 0x20).unwrap_or(1.0)];
                        uv_trans = [r.f32_at(toff + 0x28).unwrap_or(0.0), r.f32_at(toff + 0x2C).unwrap_or(0.0)];
                        let wrap_s = r.u32_at(toff + 0x34).unwrap_or(gxc::GX_REPEAT);
                        let wrap_t = r.u32_at(toff + 0x38).unwrap_or(gxc::GX_REPEAT);
                        let rep_s = d.get(toff + 0x3C).copied().unwrap_or(1).max(1) as f32;
                        let rep_t = d.get(toff + 0x3D).copied().unwrap_or(1).max(1) as f32;
                        uv_scale[0] *= rep_s;
                        uv_scale[1] *= rep_t;
                        if let Some(idoff) = r.ptr_at(toff + 0x4C) {
                            if let Some(img_off) = r.ptr_at(idoff) {
                                let width = r.u16_at(idoff + 4).unwrap_or(0);
                                let height = r.u16_at(idoff + 6).unwrap_or(0);
                                let format = r.u32_at(idoff + 8).unwrap_or(0);
                                let tlut = r.ptr_at(toff + 0x50).and_then(|tloff| {
                                    let td = r.ptr_at(tloff)?;
                                    let tfmt = r.u32_at(tloff + 4)?;
                                    let n = r.u16_at(tloff + 12)?;
                                    let bytes_len = (n as usize * 2).min(d.len().saturating_sub(td));
                                    let slice: GxData = d.get(td..td + bytes_len)?.into();
                                    Some((slice, tfmt, n))
                                });
                                if width > 0 && height > 0 {
                                    let tex_bytes = gx_tex_byte_len(width, height, format).min(d.len().saturating_sub(img_off));
                                    if let Some(img_slice) = d.get(img_off..img_off + tex_bytes) {
                                        let data: GxData = img_slice.into();
                                        let guest_key = 0x5052_4F50_0000_0000u64 ^ ((img_off as u64) << 16) ^ ((width as u64) << 8) ^ (height as u64) ^ (d.len() as u64);
                                        tex = Some(DiscTex {
                                            data,
                                            width,
                                            height,
                                            format,
                                            wrap_s,
                                            wrap_t,
                                            guest_key,
                                            tlut,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let mut tris = Vec::new();
            let mut pobj = r.ptr_at(doff + 0x0C);
            while let Some(poff) = pobj {
                decode_pobj(&r, poff, &world, uv_scale, uv_trans, &mut tris);
                pobj = r.ptr_at(poff + 0x04);
            }

            for tri in &tris {
                for v in tri {
                    for i in 0..3 {
                        lo[i] = lo[i].min(v.pos[i]);
                        hi[i] = hi[i].max(v.pos[i]);
                    }
                }
            }
            if !tris.is_empty() {
                submeshes.push(DiscSubmesh { tris, diffuse, tex });
            }
            dobj = r.ptr_at(doff + 0x04);
        }
    }

    if submeshes.is_empty() || !lo[0].is_finite() {
        return None;
    }

    // Normalize model to canonical prop unit space (~1.0 horizontal width, centered X/Z, base at y=0 or centered Y).
    let ext = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let ref_dim = ext[0].max(ext[2]).max(ext[1] * 0.65).max(0.01);
    let inv = 1.0 / ref_dim;
    let cx = 0.5 * (lo[0] + hi[0]);
    let cy = if base_at_zero { lo[1] } else { 0.5 * (lo[1] + hi[1]) };
    let cz = 0.5 * (lo[2] + hi[2]);

    let (mut nlo, mut nhi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for sub in &mut submeshes {
        for tri in &mut sub.tris {
            for v in tri.iter_mut() {
                v.pos = [(v.pos[0] - cx) * inv, (v.pos[1] - cy) * inv, (v.pos[2] - cz) * inv];
                for i in 0..3 {
                    nlo[i] = nlo[i].min(v.pos[i]);
                    nhi[i] = nhi[i].max(v.pos[i]);
                }
            }
        }
    }
    let center = [0.5 * (nlo[0] + nhi[0]), 0.5 * (nlo[1] + nhi[1]), 0.5 * (nlo[2] + nhi[2])];
    let radius = (0.5 * (nhi[0] - nlo[0])).hypot(0.5 * (nhi[1] - nlo[1])).hypot(0.5 * (nhi[2] - nlo[2])).max(0.25);

    Some(DiscModel { submeshes, center, radius })
}

/// Bounds-checked big-endian reads of an archive's data block; a pointer only where the file relocates one.
pub(super) struct Reader<'a> {
    pub d: &'a [u8],
    relocs: std::collections::HashSet<usize>,
}

/// One joint of an `HSD_Joint` tree, in pre-order.
pub(super) struct JointAt {
    pub at: usize,
    pub parent: Option<usize>,
    pub world: Mat4,
}

impl<'a> Reader<'a> {
    pub fn new(dat: &'a DatArchive) -> Self {
        Reader { d: &dat.data, relocs: dat.relocs.iter().map(|&r| r as usize).collect() }
    }

    pub fn u32_at(&self, o: usize) -> Option<u32> {
        Some(u32::from_be_bytes(self.d.get(o..o + 4)?.try_into().ok()?))
    }

    pub fn u16_at(&self, o: usize) -> Option<u16> {
        Some(u16::from_be_bytes(self.d.get(o..o + 2)?.try_into().ok()?))
    }

    pub fn f32_at(&self, o: usize) -> Option<f32> {
        self.u32_at(o).map(f32::from_bits)
    }

    pub fn ptr_at(&self, o: usize) -> Option<usize> {
        let v = self.u32_at(o)? as usize;
        (self.relocs.contains(&o) && v < self.d.len()).then_some(v)
    }

    pub fn joints(&self, root: usize) -> Vec<JointAt> {
        fn walk(r: &Reader, mut o: Option<usize>, parent: Option<usize>, out: &mut Vec<JointAt>) {
            while let Some(at) = o {
                if at + 0x38 > r.d.len() || out.len() > 256 {
                    break;
                }
                let v: [f32; 9] = std::array::from_fn(|i| r.f32_at(at + 0x14 + 4 * i).unwrap_or(0.0));
                let local = hsd_srt([v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]);
                let world = parent.map_or(local, |p| out[p].world.mul(&local));
                let me = out.len();
                out.push(JointAt { at, parent, world });
                walk(r, r.ptr_at(at + 0x08), Some(me), out);
                o = r.ptr_at(at + 0x0C);
            }
        }
        let mut out = Vec::new();
        walk(self, Some(root), None, &mut out);
        out
    }
}

fn gx_tex_byte_len(w: u16, h: u16, fmt: u32) -> usize {
    let (w, h) = (w as usize, h as usize);
    let align = |n: usize, a: usize| (n + a - 1) & !(a - 1);
    match fmt {
        0 | 8 | 14 => align(w, 8) * align(h, 8) / 2,         // I4, CI4, CMPR (4 bpp)
        1 | 2 | 9 => align(w, 8) * align(h, 4),              // I8, IA4, CI8 (8 bpp)
        3 | 4 | 5 | 10 => align(w, 4) * align(h, 4) * 2,     // IA8, RGB565, RGB5A3, CI14X2 (16 bpp)
        6 => align(w, 4) * align(h, 4) * 4,                  // RGBA8 (32 bpp)
        _ => align(w, 4) * align(h, 4) * 2,
    }
}

fn hsd_srt(r: [f32; 3], s: [f32; 3], t: [f32; 3]) -> Mat4 {
    let (sx, cx) = r[0].sin_cos();
    let (sy, cy) = r[1].sin_cos();
    let (sz, cz) = r[2].sin_cos();
    // Z * Y * X * diag(s)
    let r00 = cy * cz;
    let r01 = sx * sy * cz - cx * sz;
    let r02 = cx * sy * cz + sx * sz;
    let r10 = cy * sz;
    let r11 = sx * sy * sz + cx * cz;
    let r12 = cx * sy * sz - sx * cz;
    let r20 = -sy;
    let r21 = sx * cy;
    let r22 = cx * cy;
    Mat4([
        [r00 * s[0], r01 * s[1], r02 * s[2], t[0]],
        [r10 * s[0], r11 * s[1], r12 * s[2], t[1]],
        [r20 * s[0], r21 * s[1], r22 * s[2], t[2]],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

struct VtxAttr {
    attr: u32,
    vtx_type: u32,
    comp_cnt: u32,
    comp_type: u32,
    frac: u8,
    stride: u16,
    base: Option<usize>,
}

pub(super) fn decode_pobj(
    r: &Reader,
    poff: usize,
    world: &Mat4,
    uv_scale: [f32; 2],
    uv_trans: [f32; 2],
    out: &mut Vec<[DiscVertex; 3]>,
) {
    let d = r.d;
    let Some(mut aoff) = r.ptr_at(poff + 0x08) else { return };
    let mut attrs = Vec::new();
    while let Some(attr) = r.u32_at(aoff) {
        if attr == 0xFF || attrs.len() > 32 {
            break;
        }
        let vtx_type = r.u32_at(aoff + 4).unwrap_or(0);
        let comp_cnt = r.u32_at(aoff + 8).unwrap_or(0);
        let comp_type = r.u32_at(aoff + 12).unwrap_or(0);
        let frac = d.get(aoff + 16).copied().unwrap_or(0);
        let stride = r.u16_at(aoff + 18).unwrap_or(0);
        let base = r.ptr_at(aoff + 20);
        attrs.push(VtxAttr { attr, vtx_type, comp_cnt, comp_type, frac, stride, base });
        aoff += 24;
    }

    let Some(dl_start) = r.ptr_at(poff + 0x10) else { return };
    let n_disp = r.u16_at(poff + 0x0E).unwrap_or(0) as usize;
    let dl_end = (dl_start + n_disp * 32).min(d.len());
    let mut p = dl_start;

    while p < dl_end {
        let cmd = d[p];
        if cmd == 0 {
            p += 1;
            continue;
        }
        if p + 3 > dl_end {
            break;
        }
        let vcount = r.u16_at(p + 1).unwrap_or(0) as usize;
        p += 3;
        let prim = cmd & 0xF8;
        let mut verts: Vec<DiscVertex> = Vec::with_capacity(vcount);

        for _ in 0..vcount {
            let mut pos = [0.0f32; 3];
            let mut nrm = [0.0f32, 1.0, 0.0];
            let mut col = [255u8; 4];
            let mut uv = [0.0f32; 2];
            let mut slot = 0;

            for a in &attrs {
                if a.vtx_type == 0 {
                    continue;
                }
                if a.attr < 9 {
                    if a.vtx_type == 1 {
                        if a.attr == gxc::GX_VA_PNMTXIDX {
                            slot = d.get(p).copied().unwrap_or(0) / 3;
                        }
                        p = (p + 1).min(dl_end);
                    }
                    continue;
                }
                let raw_off = if a.vtx_type == 1 {
                    let cur = p;
                    let size = direct_attr_size(a);
                    p = (p + size).min(dl_end);
                    Some(cur)
                } else {
                    let idx = if a.vtx_type == 2 {
                        let v = d.get(p).copied().unwrap_or(0) as usize;
                        p = (p + 1).min(dl_end);
                        v
                    } else {
                        let v = r.u16_at(p).unwrap_or(0) as usize;
                        p = (p + 2).min(dl_end);
                        v
                    };
                    a.base.map(|b| b + idx * a.stride as usize)
                };

                let Some(ro) = raw_off else { continue };
                match a.attr {
                    9 => {
                        let k = if a.comp_cnt != 0 { 3 } else { 2 };
                        let vals = read_floats(r, ro, k, a.comp_type, a.frac);
                        pos = [vals[0], vals[1], vals[2]];
                    }
                    10 => {
                        let vals = read_floats(r, ro, 3, a.comp_type, a.frac);
                        nrm = normalize3(vals);
                    }
                    11 => {
                        col = read_color(r, ro, a.comp_type);
                    }
                    13 => {
                        let k = if a.comp_cnt != 0 { 2 } else { 1 };
                        let vals = read_floats(r, ro, k, a.comp_type, a.frac);
                        uv = [vals[0] * uv_scale[0] + uv_trans[0], vals[1] * uv_scale[1] + uv_trans[1]];
                    }
                    _ => {}
                }
            }

            verts.push(DiscVertex {
                pos: world.transform_point(pos),
                normal: world.transform_normal(nrm),
                color: col,
                uv,
                slot,
            });
        }

        match prim {
            0x90 => {
                // GX_TRIANGLES
                for tri in verts.chunks_exact(3) {
                    out.push([tri[0], tri[1], tri[2]]);
                }
            }
            0x98 => {
                // GX_TRIANGLESTRIP
                for i in 2..verts.len() {
                    if i % 2 == 0 {
                        out.push([verts[i - 2], verts[i - 1], verts[i]]);
                    } else {
                        out.push([verts[i - 1], verts[i - 2], verts[i]]);
                    }
                }
            }
            0xA0 => {
                // GX_TRIANGLEFAN
                for i in 2..verts.len() {
                    out.push([verts[0], verts[i - 1], verts[i]]);
                }
            }
            0x80 => {
                // GX_QUADS
                for q in verts.chunks_exact(4) {
                    out.push([q[0], q[1], q[2]]);
                    out.push([q[0], q[2], q[3]]);
                }
            }
            _ => {}
        }
    }
}

fn direct_attr_size(a: &VtxAttr) -> usize {
    if a.attr == 11 || a.attr == 12 {
        return match a.comp_type {
            0 | 3 => 2, // RGB565 / RGBA4
            1 | 4 => 3, // RGB8 / RGBA6
            _ => 4,     // RGBX8 / RGBA8
        };
    }
    let k = match a.attr {
        9 => if a.comp_cnt != 0 { 3 } else { 2 },
        10 => 3,
        13..=20 => if a.comp_cnt != 0 { 2 } else { 1 },
        _ => 3,
    };
    let elem = match a.comp_type {
        0 | 1 => 1,
        2 | 3 => 2,
        _ => 4,
    };
    k * elem
}

fn read_floats(r: &Reader, ro: usize, k: usize, ty: u32, frac: u8) -> [f32; 3] {
    let d = r.d;
    let scale = if ty < 4 { 1.0 / ((1u32 << frac.min(30)) as f32) } else { 1.0 };
    let mut out = [0.0f32; 3];
    for i in 0..k.min(3) {
        out[i] = match ty {
            0 => d.get(ro + i).copied().unwrap_or(0) as f32 * scale,
            1 => d.get(ro + i).copied().unwrap_or(0) as i8 as f32 * scale,
            2 => r.u16_at(ro + 2 * i).unwrap_or(0) as f32 * scale,
            3 => r.u16_at(ro + 2 * i).unwrap_or(0) as i16 as f32 * scale,
            _ => r.f32_at(ro + 4 * i).unwrap_or(0.0),
        };
    }
    out
}

fn read_color(r: &Reader, ro: usize, ty: u32) -> [u8; 4] {
    let d = r.d;
    match ty {
        0 => {
            let v = r.u16_at(ro).unwrap_or(0xFFFF);
            [((v >> 11) as u8) << 3, (((v >> 5) & 0x3F) as u8) << 2, ((v & 0x1F) as u8) << 3, 255]
        }
        1 => [d.get(ro).copied().unwrap_or(255), d.get(ro + 1).copied().unwrap_or(255), d.get(ro + 2).copied().unwrap_or(255), 255],
        3 => {
            let v = r.u16_at(ro).unwrap_or(0xFFFF);
            [(((v >> 12) & 0xF) as u8) * 17, (((v >> 8) & 0xF) as u8) * 17, (((v >> 4) & 0xF) as u8) * 17, ((v & 0xF) as u8) * 17]
        }
        _ => [
            d.get(ro).copied().unwrap_or(255),
            d.get(ro + 1).copied().unwrap_or(255),
            d.get(ro + 2).copied().unwrap_or(255),
            d.get(ro + 3).copied().unwrap_or(255),
        ],
    }
}
