//! Creator drop-in binary glTF 2.0 (`.glb`) prop importer & CS2-Workshop-style budget validator.
//!
//! Creators export a standard `.glb` directly from Blender (with optional companion `<stem>.json`
//! metadata: `name`, `author`, `socket`, `fit`, `scale`) into `<toybox>/custom_props/`.
//! Every imported model is validated against strict geometry/texture budgets, auto-normalized to
//! canonical socket space (`+X` left, `+Y` up, `+Z` forward), converted to a rollback-safe
//! `SysStatic` [`DiscModel`] (supporting both vertex colours and embedded RGBA8 textures tiled in
//! GameCube `GX_TF_RGBA8` 4x4 blocks), and exposed in the Toy Box Prop Cupboard and local matches.
//!
//! Unapproved local `.glb` IDs (`custom:<stem>`) are automatically filtered out of online netplay
//! recipes (`props::mod::sanitize_online_recipe`), keeping netplay strictly curated/signed-only.

use super::disc_mesh::{DiscModel, DiscSubmesh, DiscTex, DiscVertex};
use super::model::{normalize3, FitMode, Mat4, SocketId};
use super::registry;
use crate::arena::SysStatic;
use melee_gx::consts as gxc;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Hard Workshop budgets enforced at import time.
pub const MAX_CUSTOM_GLB_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_CUSTOM_TRIS: usize = 2_500;
pub const MAX_CUSTOM_TEX_DIM: u32 = 256;

pub type ImageDecoder = fn(&[u8]) -> Option<(u32, u32, Vec<u8>)>;

/// Metadata summary returned to UI / Toy Box shelves without locking the static cache.
#[derive(Clone, Debug)]
pub struct CustomPropInfo {
    pub id: String,
    pub name: String,
    pub author: String,
    pub default_socket: SocketId,
    pub fit: FitMode,
    pub default_scale: [f32; 3],
    pub tri_count: usize,
}

/// One validated custom `.glb` prop living on the system heap (`SysStatic`, rollback-safe).
pub struct CustomProp {
    pub id: String,
    pub name: String,
    pub author: String,
    pub default_socket: SocketId,
    pub fit: FitMode,
    pub default_scale: [f32; 3],
    pub model: DiscModel,
    pub tri_count: usize,
}

impl CustomProp {
    pub fn default_matrix(&self) -> Mat4 {
        Mat4::from_scale(self.default_scale)
    }
}

static CUSTOM_PROPS: SysStatic<Vec<CustomProp>> = SysStatic::new(Vec::new);

/// Scan `<dir>/*.glb` (typically `<toybox>/custom_props`), validate each against Workshop budgets,
/// and replace the live custom prop list. Returns `(loaded_count, errors)`.
pub fn load_custom_dir(dir: &Path, decode_img: Option<ImageDecoder>) -> (usize, Vec<String>) {
    let mut loaded = Vec::new();
    let mut errors = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        CUSTOM_PROPS.with(|v| v.clear());
        return (0, errors);
    };
    let mut files: Vec<_> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("glb")))
        .collect();
    files.sort();

    for path in files {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        let clean_stem: String = stem
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c.to_ascii_lowercase() } else { '_' })
            .collect();
        if clean_stem.is_empty() {
            continue;
        }
        let id = format!("custom:{clean_stem}");
        let meta_path = path.with_extension("json");
        let meta_str = std::fs::read_to_string(&meta_path).ok();
        match std::fs::read(&path)
            .map_err(|e| format!("{}: {e}", path.display()))
            .and_then(|bytes| import_glb_prop(&id, stem, &bytes, meta_str.as_deref(), decode_img))
        {
            Ok(prop) => loaded.push(prop),
            Err(e) => errors.push(format!("{stem}.glb: {e}")),
        }
    }
    let count = loaded.len();
    CUSTOM_PROPS.with(|v| *v = loaded);
    (count, errors)
}

pub fn list_summaries() -> Vec<CustomPropInfo> {
    CUSTOM_PROPS.with(|v| {
        v.iter()
            .map(|p| CustomPropInfo {
                id: p.id.clone(),
                name: p.name.clone(),
                author: p.author.clone(),
                default_socket: p.default_socket,
                fit: p.fit,
                default_scale: p.default_scale,
                tri_count: p.tri_count,
            })
            .collect()
    })
}

pub fn with_custom<R>(id: &str, f: impl FnOnce(&CustomProp) -> R) -> Option<R> {
    CUSTOM_PROPS.with(|v| v.iter().find(|p| p.id == id).map(f))
}

/// Unified lookup across built-in/disc props (`registry`) and local custom `.glb` props.
pub fn exists_any(id: &str) -> bool {
    registry::by_id(id).is_some() || with_custom(id, |_| ()).is_some()
}

pub fn lookup_fit_and_default(id: &str) -> (FitMode, Mat4) {
    if let Some(d) = registry::by_id(id) {
        return (d.fit, d.default_matrix());
    }
    with_custom(id, |c| (c.fit, c.default_matrix())).unwrap_or((FitMode::Absolute, Mat4::IDENTITY))
}

pub fn lookup_name(id: &str) -> Option<String> {
    if let Some(d) = registry::by_id(id) {
        return Some(d.name.to_string());
    }
    with_custom(id, |c| c.name.clone())
}

pub fn lookup_default_socket(id: &str) -> Option<SocketId> {
    if let Some(d) = registry::by_id(id) {
        return Some(d.default_socket);
    }
    with_custom(id, |c| c.default_socket)
}

/// The middle of a prop's model, in the model's own space.
pub fn lookup_center(id: &str) -> [f32; 3] {
    use registry::PropSource;
    match registry::by_id(id).map(|d| &d.source) {
        Some(PropSource::Mesh(mesh)) => Some(mesh.center),
        Some(PropSource::Disc { file, base_at_zero }) => super::disc_mesh::with_model(file, *base_at_zero, |m| m.center),
        None => with_custom(id, |c| c.model.center),
    }
    .unwrap_or_default()
}

fn prettify_stem(stem: &str) -> String {
    stem.split(['_', '-'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut ch = w.chars();
            match ch.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), ch.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_fit(s: &str) -> FitMode {
    match s.to_ascii_lowercase().as_str() {
        "absolute" => FitMode::Absolute,
        "height" => FitMode::MatchHeight,
        "depth" => FitMode::MatchDepth,
        "largest" => FitMode::MatchLargestDimension,
        "stretch" => FitMode::StretchToFit,
        _ => FitMode::MatchWidth,
    }
}

/// Parse & validate a binary glTF 2.0 (`.glb`) buffer + optional companion JSON metadata.
pub fn import_glb_prop(
    id: &str,
    stem: &str,
    glb: &[u8],
    meta_json: Option<&str>,
    decode_img: Option<ImageDecoder>,
) -> Result<CustomProp, String> {
    if glb.len() > MAX_CUSTOM_GLB_BYTES {
        return Err(format!("exceeds {} MiB limit", MAX_CUSTOM_GLB_BYTES / (1024 * 1024)));
    }
    if glb.len() < 20 {
        return Err("file too small to be a GLB".into());
    }
    let magic = u32::from_le_bytes(glb[0..4].try_into().unwrap());
    let version = u32::from_le_bytes(glb[4..8].try_into().unwrap());
    let total_len = u32::from_le_bytes(glb[8..12].try_into().unwrap()) as usize;
    if magic != 0x4654_6C67 || version != 2 {
        return Err("not a glTF 2.0 binary (.glb)".into());
    }
    if total_len > glb.len() {
        return Err("truncated GLB header".into());
    }

    let mut off = 12usize;
    let mut json_chunk: Option<&[u8]> = None;
    let mut bin_chunk: &[u8] = &[];
    while off + 8 <= total_len {
        let clen = u32::from_le_bytes(glb[off..off + 4].try_into().unwrap()) as usize;
        let ctype = u32::from_le_bytes(glb[off + 4..off + 8].try_into().unwrap());
        off += 8;
        if off + clen > total_len {
            return Err("truncated GLB chunk".into());
        }
        let payload = &glb[off..off + clen];
        match ctype {
            0x4E4F_534A => json_chunk = Some(payload), // "JSON"
            0x004E_4942 => bin_chunk = payload,        // "BIN\0"
            _ => {}
        }
        off += clen;
    }
    let json_bytes = json_chunk.ok_or("GLB missing JSON chunk")?;
    let json_str = std::str::from_utf8(json_bytes).map_err(|_| "GLB JSON is not UTF-8")?;
    let root = parse_json(json_str)?;

    let bvs = root.get("bufferViews").and_then(JVal::arr).unwrap_or(&[]);
    let accs = root.get("accessors").and_then(JVal::arr).unwrap_or(&[]);
    let mats = root.get("materials").and_then(JVal::arr).unwrap_or(&[]);
    let texs = root.get("textures").and_then(JVal::arr).unwrap_or(&[]);
    let imgs = root.get("images").and_then(JVal::arr).unwrap_or(&[]);
    let meshes = root.get("meshes").and_then(JVal::arr).ok_or("GLB has no meshes")?;

    // Optional companion metadata.
    let mut name = prettify_stem(stem);
    let mut author = String::from("Custom");
    let mut default_socket = SocketId::Head;
    let mut fit = FitMode::MatchWidth;
    let mut default_scale = [1.05, 1.05, 1.05];
    if let Some(mstr) = meta_json {
        if let Ok(m) = parse_json(mstr) {
            if let Some(s) = m.get("name").and_then(JVal::str).filter(|s| !s.trim().is_empty()) {
                name = s.trim().chars().take(32).collect();
            }
            if let Some(s) = m.get("author").and_then(JVal::str).filter(|s| !s.trim().is_empty()) {
                author = s.trim().chars().take(32).collect();
            }
            if let Some(s) = m.get("socket").and_then(JVal::str).and_then(SocketId::from_key) {
                default_socket = s;
            }
            if let Some(s) = m.get("fit").and_then(JVal::str) {
                fit = parse_fit(s);
            }
            if let Some(sc) = m.get("scale").and_then(JVal::num) {
                let s = (sc as f32).clamp(0.15, 3.0);
                default_scale = [s, s, s];
            }
        }
    }

    let mut submeshes = Vec::new();
    let mut total_tris = 0usize;
    let mut min_p = [f32::INFINITY; 3];
    let mut max_p = [f32::NEG_INFINITY; 3];
    let mut decoded_tex_cache: HashMap<usize, Option<DiscTex>> = HashMap::new();

    for mesh in meshes {
        let Some(prims) = mesh.get("primitives").and_then(JVal::arr) else { continue };
        for prim in prims {
            // Only triangles (mode omitted or 4).
            let mode = prim.get("mode").and_then(JVal::usize).unwrap_or(4);
            if mode != 4 {
                continue;
            }
            let Some(attrs) = prim.get("attributes") else { continue };
            let Some(pos_idx) = attrs.get("POSITION").and_then(JVal::usize) else { continue };
            let positions = read_vec3_f32(accs, bvs, bin_chunk, pos_idx)?;
            if positions.is_empty() {
                continue;
            }
            let normals = attrs
                .get("NORMAL")
                .and_then(JVal::usize)
                .and_then(|i| read_vec3_f32(accs, bvs, bin_chunk, i).ok());
            let uvs = attrs
                .get("TEXCOORD_0")
                .and_then(JVal::usize)
                .and_then(|i| read_vec2_f32(accs, bvs, bin_chunk, i).ok());
            let colors = attrs
                .get("COLOR_0")
                .and_then(JVal::usize)
                .and_then(|i| read_color_rgba(accs, bvs, bin_chunk, i).ok());
            let indices: Vec<usize> = if let Some(idx_acc) = prim.get("indices").and_then(JVal::usize) {
                read_indices(accs, bvs, bin_chunk, idx_acc)?
            } else {
                (0..positions.len()).collect()
            };

            let tri_n = indices.len() / 3;
            total_tris += tri_n;
            if total_tris > MAX_CUSTOM_TRIS {
                return Err(format!("exceeds {MAX_CUSTOM_TRIS} triangle Workshop budget ({total_tris} tris)"));
            }

            // Material diffuse & optional embedded base-color texture.
            let mut diffuse = [255u8; 4];
            let mut tex: Option<DiscTex> = None;
            if let Some(mat_idx) = prim.get("material").and_then(JVal::usize) {
                if let Some(pbr) = mats.get(mat_idx).and_then(|m| m.get("pbrMetallicRoughness")) {
                    if let Some(fac) = pbr.get("baseColorFactor").and_then(JVal::arr) {
                        if fac.len() >= 3 {
                            let c = |i: usize| ((fac.get(i).and_then(JVal::num).unwrap_or(1.0) as f32).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                            diffuse = [c(0), c(1), c(2), if fac.len() >= 4 { c(3) } else { 255 }];
                        }
                    }
                    if let (Some(dec), Some(ti)) = (decode_img, pbr.get("baseColorTexture").and_then(|t| t.get("index")).and_then(JVal::usize)) {
                        tex = decoded_tex_cache
                            .entry(ti)
                            .or_insert_with(|| decode_glb_texture(id, ti, texs, imgs, bvs, bin_chunk, dec))
                            .clone();
                    }
                }
            }

            let mut tris = Vec::with_capacity(tri_n);
            for chunk in indices.chunks_exact(3) {
                let (i0, i1, i2) = (chunk[0], chunk[1], chunk[2]);
                if i0 >= positions.len() || i1 >= positions.len() || i2 >= positions.len() {
                    continue;
                }
                let p0 = positions[i0];
                let p1 = positions[i1];
                let p2 = positions[i2];
                for p in [p0, p1, p2] {
                    for a in 0..3 {
                        min_p[a] = min_p[a].min(p[a]);
                        max_p[a] = max_p[a].max(p[a]);
                    }
                }
                let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
                let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
                let flat_n = normalize3([
                    e1[1] * e2[2] - e1[2] * e2[1],
                    e1[2] * e2[0] - e1[0] * e2[2],
                    e1[0] * e2[1] - e1[1] * e2[0],
                ]);
                let mk = |idx: usize, pos: [f32; 3]| DiscVertex {
                    pos,
                    normal: normals.as_ref().and_then(|v| v.get(idx).copied()).map(normalize3).unwrap_or(flat_n),
                    color: colors.as_ref().and_then(|v| v.get(idx).copied()).unwrap_or([255, 255, 255, 255]),
                    uv: uvs.as_ref().and_then(|v| v.get(idx).copied()).unwrap_or([0.0, 0.0]), slot: 0
                };
                tris.push([mk(i0, p0), mk(i1, p1), mk(i2, p2)]);
            }
            if !tris.is_empty() {
                submeshes.push(DiscSubmesh { tris, diffuse, tex });
            }
        }
    }

    if total_tris == 0 || submeshes.is_empty() {
        return Err("GLB contains no triangle geometry".into());
    }

    // Normalize bounding box into canonical unit prop space (base at Y = 0, centered X/Z, max span = 1.0).
    let span = [
        (max_p[0] - min_p[0]).max(1e-4),
        (max_p[1] - min_p[1]).max(1e-4),
        (max_p[2] - min_p[2]).max(1e-4),
    ];
    let norm_scale = 1.0 / span[0].max(span[1]).max(span[2]);
    let cx = 0.5 * (min_p[0] + max_p[0]);
    let cz = 0.5 * (min_p[2] + max_p[2]);
    let y0 = min_p[1];
    let mut nmin = [f32::INFINITY; 3];
    let mut nmax = [f32::NEG_INFINITY; 3];
    for sub in &mut submeshes {
        for tri in &mut sub.tris {
            for v in tri {
                v.pos = [
                    (v.pos[0] - cx) * norm_scale,
                    (v.pos[1] - y0) * norm_scale,
                    (v.pos[2] - cz) * norm_scale,
                ];
                for a in 0..3 {
                    nmin[a] = nmin[a].min(v.pos[a]);
                    nmax[a] = nmax[a].max(v.pos[a]);
                }
            }
        }
    }
    let center = [0.5 * (nmin[0] + nmax[0]), 0.5 * (nmin[1] + nmax[1]), 0.5 * (nmin[2] + nmax[2])];
    let dx = nmax[0] - center[0];
    let dy = nmax[1] - center[1];
    let dz = nmax[2] - center[2];
    let radius = (dx * dx + dy * dy + dz * dz).sqrt().max(0.35);

    Ok(CustomProp {
        id: id.to_string(),
        name,
        author,
        default_socket,
        fit,
        default_scale,
        model: DiscModel { submeshes, center, radius },
        tri_count: total_tris,
    })
}

fn decode_glb_texture(
    prop_id: &str,
    tex_idx: usize,
    texs: &[JVal],
    imgs: &[JVal],
    bvs: &[JVal],
    bin: &[u8],
    decode_img: ImageDecoder,
) -> Option<DiscTex> {
    let img_idx = texs.get(tex_idx)?.get("source")?.usize()?;
    let bv_idx = imgs.get(img_idx)?.get("bufferView")?.usize()?;
    let bytes = buffer_view_slice(bvs, bin, bv_idx).ok()?;
    let (mut w, mut h, mut rgba) = decode_img(bytes)?;
    if w == 0 || h == 0 || rgba.len() < (w * h * 4) as usize {
        return None;
    }
    // Enforce Workshop texture cap (<= 256x256, aligned to 4x4 GC RGBA8 blocks).
    let target_w = w.min(MAX_CUSTOM_TEX_DIM).max(4) & !3;
    let target_h = h.min(MAX_CUSTOM_TEX_DIM).max(4) & !3;
    if target_w != w || target_h != h {
        rgba = resize_rgba_nearest(&rgba, w, h, target_w, target_h);
        w = target_w;
        h = target_h;
    }
    let tiled = encode_gc_rgba8(&rgba, w, h);
    let mut hash = 0xC057_0E00_1234_5678u64 ^ (tex_idx as u64);
    for b in prop_id.bytes() {
        hash = hash.wrapping_mul(1099511628211).wrapping_add(b as u64);
    }
    Some(DiscTex {
        data: Arc::from(tiled.into_boxed_slice()),
        width: w as u16,
        height: h as u16,
        format: gxc::GX_TF_RGBA8,
        wrap_s: gxc::GX_REPEAT,
        wrap_t: gxc::GX_REPEAT,
        guest_key: hash,
        tlut: None,
    })
}

fn resize_rgba_nearest(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    for y in 0..dh {
        let sy = (y * sh) / dh;
        for x in 0..dw {
            let sx = (x * sw) / dw;
            let si = ((sy * sw + sx) * 4) as usize;
            let di = ((y * dw + x) * 4) as usize;
            out[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
    out
}

/// Encode linear RGBA8 pixels (`w`, `h` multiples of 4) into GameCube `GX_TF_RGBA8` 4x4 tile blocks.
fn encode_gc_rgba8(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for ty in (0..h).step_by(4) {
        for tx in (0..w).step_by(4) {
            // First 32 bytes: 16 pixels of [A, R].
            for dy in 0..4 {
                for dx in 0..4 {
                    let i = (((ty + dy) * w + (tx + dx)) * 4) as usize;
                    out.push(rgba[i + 3]);
                    out.push(rgba[i]);
                }
            }
            // Next 32 bytes: 16 pixels of [G, B].
            for dy in 0..4 {
                for dx in 0..4 {
                    let i = (((ty + dy) * w + (tx + dx)) * 4) as usize;
                    out.push(rgba[i + 1]);
                    out.push(rgba[i + 2]);
                }
            }
        }
    }
    out
}

// ---- Accessor binary readers ----

fn buffer_view_slice<'a>(bvs: &[JVal], bin: &'a [u8], bv_idx: usize) -> Result<&'a [u8], String> {
    let bv = bvs.get(bv_idx).ok_or("bufferView out of bounds")?;
    let off = bv.get("byteOffset").and_then(JVal::usize).unwrap_or(0);
    let len = bv.get("byteLength").and_then(JVal::usize).ok_or("bufferView missing byteLength")?;
    bin.get(off..off + len).ok_or_else(|| "bufferView exceeds BIN chunk".into())
}

fn accessor_slice<'a>(accs: &[JVal], bvs: &[JVal], bin: &'a [u8], acc_idx: usize) -> Result<(&'a [u8], usize, usize, usize, u32), String> {
    let acc = accs.get(acc_idx).ok_or("accessor out of bounds")?;
    let bv_idx = acc.get("bufferView").and_then(JVal::usize).ok_or("accessor missing bufferView")?;
    let bv = bvs.get(bv_idx).ok_or("bufferView out of bounds")?;
    let bv_off = bv.get("byteOffset").and_then(JVal::usize).unwrap_or(0);
    let bv_len = bv.get("byteLength").and_then(JVal::usize).ok_or("bufferView missing byteLength")?;
    let acc_off = acc.get("byteOffset").and_then(JVal::usize).unwrap_or(0);
    let count = acc.get("count").and_then(JVal::usize).ok_or("accessor missing count")?;
    let comp_type = acc.get("componentType").and_then(JVal::usize).ok_or("accessor missing componentType")? as u32;
    let stride = bv.get("byteStride").and_then(JVal::usize).unwrap_or(0);
    let start = bv_off + acc_off;
    let end = bv_off + bv_len;
    let slice = bin.get(start..end).ok_or("accessor slice exceeds BIN chunk")?;
    Ok((slice, count, stride, acc.get("type").and_then(JVal::str).map_or(1, type_comps), comp_type))
}

fn type_comps(t: &str) -> usize {
    match t {
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        _ => 1,
    }
}

fn read_vec3_f32(accs: &[JVal], bvs: &[JVal], bin: &[u8], idx: usize) -> Result<Vec<[f32; 3]>, String> {
    let (data, count, stride, comps, comp_type) = accessor_slice(accs, bvs, bin, idx)?;
    if comps < 3 || comp_type != 5126 {
        return Err("expected VEC3 f32 accessor".into());
    }
    let step = stride.max(12);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let o = i * step;
        if o + 12 > data.len() {
            break;
        }
        out.push([
            f32::from_le_bytes(data[o..o + 4].try_into().unwrap()),
            f32::from_le_bytes(data[o + 4..o + 8].try_into().unwrap()),
            f32::from_le_bytes(data[o + 8..o + 12].try_into().unwrap()),
        ]);
    }
    Ok(out)
}

fn read_vec2_f32(accs: &[JVal], bvs: &[JVal], bin: &[u8], idx: usize) -> Result<Vec<[f32; 2]>, String> {
    let (data, count, stride, comps, comp_type) = accessor_slice(accs, bvs, bin, idx)?;
    if comps < 2 || comp_type != 5126 {
        return Err("expected VEC2 f32 accessor".into());
    }
    let step = stride.max(8);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let o = i * step;
        if o + 8 > data.len() {
            break;
        }
        out.push([
            f32::from_le_bytes(data[o..o + 4].try_into().unwrap()),
            f32::from_le_bytes(data[o + 4..o + 8].try_into().unwrap()),
        ]);
    }
    Ok(out)
}

fn read_color_rgba(accs: &[JVal], bvs: &[JVal], bin: &[u8], idx: usize) -> Result<Vec<[u8; 4]>, String> {
    let (data, count, stride, comps, comp_type) = accessor_slice(accs, bvs, bin, idx)?;
    let elem_sz = match comp_type {
        5121 => 1,
        5123 => 2,
        5126 => 4,
        _ => return Err("unsupported COLOR_0 componentType".into()),
    };
    let step = stride.max(comps * elem_sz);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let o = i * step;
        if o + comps * elem_sz > data.len() {
            break;
        }
        let read_ch = |c: usize| -> u8 {
            if c >= comps {
                return 255;
            }
            let co = o + c * elem_sz;
            match comp_type {
                5121 => data[co],
                5123 => (u16::from_le_bytes(data[co..co + 2].try_into().unwrap()) >> 8) as u8,
                5126 => (f32::from_le_bytes(data[co..co + 4].try_into().unwrap()).clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                _ => 255,
            }
        };
        out.push([read_ch(0), read_ch(1), read_ch(2), read_ch(3)]);
    }
    Ok(out)
}

fn read_indices(accs: &[JVal], bvs: &[JVal], bin: &[u8], idx: usize) -> Result<Vec<usize>, String> {
    let (data, count, stride, _, comp_type) = accessor_slice(accs, bvs, bin, idx)?;
    let (sz, mut out) = (
        match comp_type {
            5121 => 1,
            5123 => 2,
            5125 => 4,
            _ => return Err("unsupported index componentType".into()),
        },
        Vec::with_capacity(count),
    );
    let step = stride.max(sz);
    for i in 0..count {
        let o = i * step;
        if o + sz > data.len() {
            break;
        }
        let v = match comp_type {
            5121 => data[o] as usize,
            5123 => u16::from_le_bytes(data[o..o + 2].try_into().unwrap()) as usize,
            5125 => u32::from_le_bytes(data[o..o + 4].try_into().unwrap()) as usize,
            _ => 0,
        };
        out.push(v);
    }
    Ok(out)
}

// ---- Minimal zero-dependency JSON parser for GLB headers & companion prop.json ----

#[derive(Debug)]
enum JVal {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<JVal>),
    Obj(HashMap<String, JVal>),
}

impl JVal {
    fn get(&self, k: &str) -> Option<&JVal> {
        match self {
            JVal::Obj(m) => m.get(k),
            _ => None,
        }
    }
    fn arr(&self) -> Option<&[JVal]> {
        match self {
            JVal::Arr(v) => Some(v),
            _ => None,
        }
    }
    fn str(&self) -> Option<&str> {
        match self {
            JVal::Str(s) => Some(s),
            _ => None,
        }
    }
    fn num(&self) -> Option<f64> {
        match self {
            JVal::Num(n) => Some(*n),
            _ => None,
        }
    }
    fn usize(&self) -> Option<usize> {
        self.num().filter(|&n| n >= 0.0).map(|n| n as usize)
    }
}

fn parse_json(s: &str) -> Result<JVal, String> {
    let mut p = JParser { b: s.as_bytes(), i: 0 };
    p.val(0)
}

struct JParser<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> JParser<'a> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\r' | b'\n') {
            self.i += 1;
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.b.get(self.i).copied()
    }
    fn val(&mut self, depth: usize) -> Result<JVal, String> {
        if depth > 48 {
            return Err("JSON too deep".into());
        }
        match self.peek().ok_or("unexpected EOF")? {
            b'{' => self.obj(depth + 1),
            b'[' => self.arr(depth + 1),
            b'"' => Ok(JVal::Str(self.string()?)),
            b't' => self.lit(b"true", JVal::Bool(true)),
            b'f' => self.lit(b"false", JVal::Bool(false)),
            b'n' => self.lit(b"null", JVal::Null),
            _ => self.number(),
        }
    }
    fn lit(&mut self, kw: &[u8], v: JVal) -> Result<JVal, String> {
        if self.b.get(self.i..self.i + kw.len()) == Some(kw) {
            self.i += kw.len();
            Ok(v)
        } else {
            Err("invalid JSON literal".into())
        }
    }
    fn string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err("expected string".into());
        }
        self.i += 1;
        let mut out = String::new();
        while self.i < self.b.len() {
            let c = self.b[self.i];
            self.i += 1;
            if c == b'"' {
                return Ok(out);
            }
            if c == b'\\' && self.i < self.b.len() {
                let esc = self.b[self.i];
                self.i += 1;
                match esc {
                    b'"' | b'\\' | b'/' => out.push(esc as char),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' if self.i + 4 <= self.b.len() => {
                        if let Ok(hex) = std::str::from_utf8(&self.b[self.i..self.i + 4]) {
                            if let Ok(code) = u32::from_str_radix(hex, 16) {
                                if let Some(ch) = char::from_u32(code) {
                                    out.push(ch);
                                }
                            }
                        }
                        self.i += 4;
                    }
                    _ => out.push(esc as char),
                }
            } else {
                out.push(c as char);
            }
        }
        Err("unterminated string".into())
    }
    fn number(&mut self) -> Result<JVal, String> {
        let start = self.i;
        while self.i < self.b.len() && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
            self.i += 1;
        }
        let s = std::str::from_utf8(&self.b[start..self.i]).map_err(|_| "bad number")?;
        s.parse::<f64>().map(JVal::Num).map_err(|_| format!("invalid number '{s}'"))
    }
    fn arr(&mut self, depth: usize) -> Result<JVal, String> {
        self.i += 1;
        let mut out = Vec::new();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Ok(JVal::Arr(out));
        }
        loop {
            out.push(self.val(depth)?);
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(JVal::Arr(out));
                }
                _ => return Err("expected ',' or ']'".into()),
            }
        }
    }
    fn obj(&mut self, depth: usize) -> Result<JVal, String> {
        self.i += 1;
        let mut out = HashMap::new();
        if self.peek() == Some(b'}') {
            self.i += 1;
            return Ok(JVal::Obj(out));
        }
        loop {
            let k = self.string()?;
            if self.peek() != Some(b':') {
                return Err("expected ':'".into());
            }
            self.i += 1;
            let v = self.val(depth)?;
            out.insert(k, v);
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(JVal::Obj(out));
                }
                _ => return Err("expected ',' or '}'".into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a valid glTF 2.0 `.glb` containing `tri_count` triangles (for unit testing).
    fn make_test_glb(tri_count: usize) -> Vec<u8> {
        let mut bin = Vec::new();
        for t in 0..tri_count {
            let y = (t as f32) * 0.01;
            for p in [[0.0f32, y, 0.0], [1.0, y, 0.0], [0.5, y + 1.0, 0.2]] {
                for f in p {
                    bin.extend_from_slice(&f.to_le_bytes());
                }
            }
        }
        let pos_len = bin.len();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let vcount = tri_count * 3;
        let json = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":{},"type":"VEC3"}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[0.2,0.85,1.0,1.0]}}}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}]}}"#,
            bin.len(),
            pos_len,
            vcount
        );
        let mut jb = json.into_bytes();
        while jb.len() % 4 != 0 {
            jb.push(b' ');
        }
        let total = 12 + 8 + jb.len() + 8 + bin.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(jb.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        out.extend_from_slice(&jb);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        out.extend_from_slice(&bin);
        out
    }

    #[test]
    fn glb_import_normalizes_and_enforces_workshop_budget() {
        let ok_glb = make_test_glb(4);
        let meta = r#"{"name":"Crystal Gem","author":"Creator","socket":"head","fit":"width","scale":1.2}"#;
        let prop = import_glb_prop("custom:crystal_gem", "crystal_gem", &ok_glb, Some(meta), None).unwrap();
        assert_eq!(prop.name, "Crystal Gem");
        assert_eq!(prop.author, "Creator");
        assert_eq!(prop.default_socket, SocketId::Head);
        assert_eq!(prop.tri_count, 4);
        assert_eq!(prop.model.submeshes.len(), 1);
        assert_eq!(prop.model.submeshes[0].diffuse, [51, 217, 255, 255]);

        // Exceeding MAX_CUSTOM_TRIS (2,500) must be rejected cleanly by the Workshop budget gate.
        let huge_glb = make_test_glb(MAX_CUSTOM_TRIS + 10);
        let err = import_glb_prop("custom:too_big", "too_big", &huge_glb, None, None).err().unwrap();
        assert!(err.contains("triangle Workshop budget"), "{err}");
    }
}
