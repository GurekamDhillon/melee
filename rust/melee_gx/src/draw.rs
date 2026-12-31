//! One decoded draw: what Aurora's `push_gx_draw` hands the renderer (`DrawData`), resolved
//! against the state at the moment of the draw. Port of `command_processor.cpp`'s
//! `prepare_idx_buffer`, `calc_vtx_size`, `max_index_for_attr` (as `index_maxima`) and the parts of `push_gx_draw`
//! that are not caching.
use crate::consts::*;
use crate::resources::GxData;
use crate::shader::{self, PipelineConfig, ShaderInfo};
use crate::state::*;

/// A vertex array as a draw sees it: the bytes `[0, needed)` of the array are what the shader may
/// read (Aurora uploads exactly that much, or more).
#[derive(Clone, Debug)]
pub struct ArraySnap {
    pub data: GxData,
    /// The array's first byte inside `data`; `needed` counts from here.
    pub offset: u32,
    pub needed: u32,
}

/// A draw's uniform block, shared by the draws that carry the same bytes.
pub type UBlock = std::sync::Arc<Vec<u8>>;

#[derive(Clone, Debug)]
pub struct DrawCmd {
    pub prim: u32,
    pub fmt: u32,
    /// Shared with the previous draw when equal (the record is ~2.8 KB; most consecutive draws share one).
    pub config: std::sync::Arc<PipelineConfig>,
    pub info: ShaderInfo,
    /// Shared by the draws between two state commands (build_draw's reuse; `GxState::last_uniform`): one ~2.7 KB
    /// block per state change instead of a copy per draw.
    pub uniform: UBlock,
    /// Draws with the same nonzero id carry byte-equal `uniform` blocks (build_draw reused one; see
    /// `GxState::last_uniform`). 0: no id. Different ids say nothing: the bytes may still be equal.
    pub uniform_id: u64,
    /// Raw vertex bytes from the command stream (big-endian GC layout).
    pub verts: Vec<u8>,
    pub vtx_count: u32,
    /// 16-bit indices into this draw's vertices (Aurora's index buffer), when the stream gave them; empty and
    /// `gen_idx` 0 = plain triangles.
    pub indices: Vec<u16>,
    /// Nonzero: the primitive whose index list [`gen_indices`] makes (a strip, fan, quad list or line/point
    /// quad), written straight into the frame's index buffer by the packer instead of a Vec per draw.
    pub gen_idx: u32,
    pub instance_count: u32,
    /// Indexed attribute arrays, by attribute (POS..TEX7 -> 0..11).
    pub arrays: [Option<ArraySnap>; MAX_INDEX_ATTR],
    pub current_pn_mtx: u32,
    /// Texture objects bound to each map at draw time (only sampled ones matter).
    pub textures: std::sync::Arc<[TexObj; MAX_TEXTURES]>,
    /// The TLUT table at draw time, shared by the draws between two TLUT writes (`GxState::tlut_gen`).
    pub tluts: std::sync::Arc<Vec<TlutObj>>,
    pub render_viewport: Viewport,
    pub render_scissor: ClipRect,
    /// Not a draw: GXCopyTex at this point of the frame (everything else in the record is a placeholder).
    pub copy: Option<Box<EfbCopy>>,
    /// The PC matrix palette this draw reads (`config.shader.pn_palette`), 24 floats a slot.
    pub palette: Option<std::sync::Arc<Vec<f32>>>,
    /// Render-only pose tags of the position matrix slots and the camera (see `GxState::pose_tags`).
    pub pose: [u32; 10],
    pub cam: u32,
    /// Render-only draw class (silhouette mode): 0 the world, n a fighter of port n (`GxState::draw_class`).
    pub class: u32,
    /// The first draw carries the match FX buffer for the frame, including queued frames from a previous match.
    pub(crate) match_fx: Option<std::sync::Arc<[u8]>>,
}

/// One GXCopyTex: the EFB rectangle `src` (x, y, w, h in EFB pixels) to a `dst_w` x `dst_h` texture of copy format
/// `fmt` at guest address `dest` (`half`: the 2:1 box-filtered mip copy), then, with `clear`, the EFB is cleared to the
/// copy-clear colour and depth. On the GPU the copy stays a texture keyed by `dest`; later draws whose texture object
/// points at `dest` sample it (the GC reads the bytes the copy wrote to main memory).
#[derive(Clone, Debug)]
pub struct EfbCopy {
    pub dest: u64,
    pub src: [u32; 4],
    pub dst_w: u32,
    pub dst_h: u32,
    pub fmt: u32,
    pub half: bool,
    pub clear: bool,
    pub clear_color: Vec4,
    pub clear_depth: f32,
    /// The EFB keeps alpha (RGBA6_Z24); otherwise copies read alpha as 1.
    pub efb_alpha: bool,
}

impl DrawCmd {
    /// The draw-list entry of an EFB copy.
    pub fn copy_marker(config: std::sync::Arc<PipelineConfig>, c: EfbCopy) -> Self {
        DrawCmd {
            prim: 0,
            fmt: 0,
            config,
            info: ShaderInfo::default(),
            uniform: UBlock::default(),
            uniform_id: 0,
            verts: Vec::new(),
            vtx_count: 0,
            indices: Vec::new(),
            gen_idx: 0,
            instance_count: 0,
            arrays: Default::default(),
            current_pn_mtx: 0,
            textures: Default::default(),
            tluts: Default::default(),
            render_viewport: Viewport::default(),
            render_scissor: ClipRect::default(),
            copy: Some(Box::new(c)),
            palette: None,
            pose: [0; 10],
            cam: 0,
            class: 0,
            match_fx: None,
        }
    }
}

/// Aurora `calc_vtx_size`.
pub fn calc_vtx_size(st: &GxState, fmt: u32) -> u32 {
    let vf = &st.vtx_fmts[fmt as usize];
    let mut n = 0u32;
    for i in GX_VA_PNMTXIDX..=GX_VA_TEX7 {
        let af = vf[i as usize];
        match st.vtx_desc[i as usize] {
            GX_DIRECT => n += shader::comp_type_size(i, af.ty) as u32 * shader::comp_cnt_count(i, af.cnt) as u32,
            GX_INDEX8 => n += if i == GX_VA_NRM && af.cnt == GX_NRM_NBT3 { 3 } else { 1 },
            GX_INDEX16 => n += if i == GX_VA_NRM && af.cnt == GX_NRM_NBT3 { 6 } else { 2 },
            _ => {}
        }
    }
    n
}

fn attr_stream_offset(st: &GxState, attr: u32, fmt: u32) -> u32 {
    let vf = &st.vtx_fmts[fmt as usize];
    let mut off = 0;
    for i in GX_VA_PNMTXIDX..attr {
        let af = vf[i as usize];
        match st.vtx_desc[i as usize] {
            GX_DIRECT => off += shader::comp_type_size(i, af.ty) as u32 * shader::comp_cnt_count(i, af.cnt) as u32,
            GX_INDEX8 => off += if i == GX_VA_NRM && af.cnt == GX_NRM_NBT3 { 3 } else { 1 },
            GX_INDEX16 => off += if i == GX_VA_NRM && af.cnt == GX_NRM_NBT3 { 6 } else { 2 },
            _ => {}
        }
    }
    off
}

/// The largest index each indexed attribute (POS..TEX7, by `attr - GX_VA_POS`) reads in `verts` (`n` vertices of
/// format `fmt`): Aurora's per-attribute `max_index_for_attr`, done in one pass over the vertices for all of them
/// (the stream offsets as [`attr_stream_offset`] counts them). An attribute that is not indexed stays 0.
fn index_maxima(st: &GxState, fmt: u32, verts: &[u8], n: u16) -> [u32; MAX_INDEX_ATTR] {
    let mut max = [0u32; MAX_INDEX_ATTR];
    // (slot, stream offset, 16-bit, index count: 3 for an NBT3 normal)
    let mut at = [(0usize, 0usize, false, 0usize); MAX_INDEX_ATTR];
    let mut k = 0;
    let vf = &st.vtx_fmts[fmt as usize];
    let mut off = 0usize;
    for i in GX_VA_PNMTXIDX..=GX_VA_TEX7 {
        let af = vf[i as usize];
        let nbt3 = i == GX_VA_NRM && af.cnt == GX_NRM_NBT3;
        let sub = if nbt3 { 3 } else { 1 };
        match st.vtx_desc[i as usize] {
            GX_DIRECT => off += shader::comp_type_size(i, af.ty) as usize * shader::comp_cnt_count(i, af.cnt) as usize,
            t @ (GX_INDEX8 | GX_INDEX16) => {
                if i >= GX_VA_POS {
                    at[k] = ((i - GX_VA_POS) as usize, off, t == GX_INDEX16, sub);
                    k += 1;
                }
                off += if t == GX_INDEX16 { 2 * sub } else { sub };
            }
            _ => {}
        }
    }
    let vs = calc_vtx_size(st, fmt) as usize;
    if k == 0 || vs == 0 {
        return max;
    }
    let at = &at[..k];
    for v in verts.chunks_exact(vs).take(n as usize) {
        for &(slot, o, idx16, sub) in at {
            let m = &mut max[slot];
            for c in 0..sub {
                let idx = if idx16 { u16::from_be_bytes([v[o + c * 2], v[o + c * 2 + 1]]) as u32 } else { v[o + c] as u32 };
                *m = (*m).max(idx);
            }
        }
    }
    max
}

/// Aurora `prepare_idx_buffer` (vtxStart = 0).
pub fn prepare_idx_buffer(prim: u32, vtx_count: u16) -> Vec<u16> {
    prepare_idx_buffer_in(prim, vtx_count, Vec::new())
}

/// [`prepare_idx_buffer`] into `b` (emptied first; a spare Vec keeps its allocation).
pub fn prepare_idx_buffer_in(prim: u32, vtx_count: u16, mut b: Vec<u16>) -> Vec<u16> {
    b.clear();
    // sized up front: growing it index by index was ~40% of all allocations in a 4-CPU Temple tick
    b.reserve(gen_index_count(prim, vtx_count) as usize);
    gen_indices(prim, vtx_count, |i| b.push(i));
    b
}

/// How many indices [`gen_indices`] makes.
pub fn gen_index_count(prim: u32, vtx_count: u16) -> u32 {
    let n = vtx_count as u32;
    match prim {
        GX_QUADS => n.div_ceil(4) * 6,
        GX_TRIANGLEFAN | GX_TRIANGLESTRIP => n.min(3) + 3 * n.saturating_sub(3),
        GX_LINES | GX_LINESTRIP | GX_POINTS => 6,
        _ => n,
    }
}

/// Aurora's index list for `vtx_count` vertices of `prim`, one index at a time (the one generator of
/// [`prepare_idx_buffer_in`] and of the packer's [`DrawCmd::write_indices`]).
#[inline]
pub fn gen_indices(prim: u32, vtx_count: u16, mut f: impl FnMut(u16)) {
    match prim {
        GX_QUADS => {
            let mut v = 0u16;
            while v < vtx_count {
                for i in [v, v + 1, v + 2, v + 2, v + 3, v] {
                    f(i);
                }
                v += 4;
            }
        }
        GX_TRIANGLES => (0..vtx_count).for_each(f),
        GX_TRIANGLEFAN => {
            for v in 0..vtx_count {
                if v < 3 {
                    f(v);
                } else {
                    f(0);
                    f(v - 1);
                    f(v);
                }
            }
        }
        GX_TRIANGLESTRIP => {
            for v in 0..vtx_count {
                if v < 3 {
                    f(v);
                } else if v & 1 == 0 {
                    f(v - 2);
                    f(v - 1);
                    f(v);
                } else {
                    f(v - 1);
                    f(v - 2);
                    f(v);
                }
            }
        }
        GX_LINES | GX_LINESTRIP | GX_POINTS => [0, 1, 3, 3, 2, 0].into_iter().for_each(f),
        _ => panic!("unsupported primitive type {prim}"),
    }
}

impl DrawCmd {
    /// Whether the draw is indexed (given or generated indices).
    #[inline]
    pub fn indexed(&self) -> bool {
        self.gen_idx != 0 || !self.indices.is_empty()
    }
    /// Its index count (0 when not indexed).
    #[inline]
    pub fn index_count(&self) -> u32 {
        if self.gen_idx != 0 { gen_index_count(self.gen_idx, self.vtx_count as u16) } else { self.indices.len() as u32 }
    }
    /// Its largest index (0 when not indexed).
    pub fn max_index(&self) -> u32 {
        let mut m = 0u16;
        if self.gen_idx != 0 {
            gen_indices(self.gen_idx, self.vtx_count as u16, |i| m = m.max(i));
        } else {
            m = self.indices.iter().copied().max().unwrap_or(0);
        }
        m as u32
    }
    /// Append its indices plus `base` as little-endian u16 to `out`.
    #[inline]
    pub fn write_indices(&self, base: u32, out: &mut Vec<u8>) {
        if self.gen_idx != 0 {
            out.reserve(self.index_count() as usize * 2);
            gen_indices(self.gen_idx, self.vtx_count as u16, |i| out.extend_from_slice(&((i as u32 + base) as u16).to_le_bytes()));
        } else {
            for &i in &self.indices {
                out.extend_from_slice(&((i as u32 + base) as u16).to_le_bytes());
            }
        }
    }
}

/// Configs build_draw keeps besides the last one (see `GxState::recent_configs`).
pub const RECENT_CONFIGS: usize = 6;

/// The config and shader info a draw of `prim` / `fmt` resolves to in this state: the last one's, a recent one's
/// (the same Arc again, so the pipeline lookup matches it by pointer) or a new one.
fn resolve_config(st: &mut GxState, prim: u32, fmt: u32) -> (std::sync::Arc<PipelineConfig>, ShaderInfo) {
    let config = shader::populate_pipeline_config(st, prim, fmt);
    if let Some((c, info)) = st.last_config.as_ref() {
        if shader::same_config(c, &config) {
            return (c.clone(), *info);
        }
    }
    // a config met a few draws ago: the same Arc and info again; else a new one. The last config moves
    // to the front of the recent list either way.
    let hit = st.recent_configs.iter().position(|(c, _)| shader::same_config(c, &config));
    let e = match hit {
        Some(k) => st.recent_configs.remove(k),
        None => {
            let info = shader::build_shader_info(&config.shader);
            (std::sync::Arc::new(config), info)
        }
    };
    if let Some(last) = st.last_config.replace(e.clone()) {
        if st.recent_configs.len() >= RECENT_CONFIGS {
            st.recent_configs.pop();
        }
        st.recent_configs.insert(0, last);
    }
    e
}

/// Build a draw from the current state (Aurora `push_gx_draw` + `handle_draw_unmerged`) onto `st.draws`; false when
/// there is none (no vertices, an indexed attribute without its array).
pub fn build_draw(
    st: &mut GxState,
    prim: u32,
    fmt: u32,
    vtx_count: u16,
    verts: Vec<u8>,
    indices: Option<Vec<u16>>,
) -> bool {
    if vtx_count == 0 {
        return false;
    }
    let mut arrays: [Option<ArraySnap>; MAX_INDEX_ATTR] = Default::default();
    let maxima = index_maxima(st, fmt, &verts, vtx_count);
    for i in GX_VA_POS..=GX_VA_TEX7 {
        let t = st.vtx_desc[i as usize];
        if t != GX_INDEX8 && t != GX_INDEX16 {
            continue;
        }
        let af = st.vtx_fmts[fmt as usize][i as usize];
        let a = &st.arrays[i as usize];
        let needed = maxima[(i - GX_VA_POS) as usize] * a.stride as u32
            + shader::comp_type_size(i, af.ty) as u32 * shader::comp_cnt_count(i, af.cnt) as u32;
        let Some(data) = a.data.clone() else {
            st.warnings.push(format!("indexed attr {i} has no array"));
            return false;
        };
        assert!(needed <= a.size, "indexed attr {i} references {needed} bytes, array is {} bytes", a.size);
        arrays[(i - GX_VA_POS) as usize] = Some(ArraySnap { data, offset: a.offset, needed });
    }
    // the same state, primitive and format as the last draw's: its config (`GxState::last_config_key`)
    let fast = st.last_config_key == (st.state_gen, prim, fmt);
    let (config, info) = match st.last_config.as_ref() {
        Some((c, info)) if fast => (c.clone(), *info),
        _ => resolve_config(st, prim, fmt),
    };
    st.last_config_key = (st.state_gen, prim, fmt);
    let palette = if config.shader.pn_palette { st.palette.clone() } else { None };
    let textures = shared_textures(st);
    // No command since the last draw built and the same config: its uniform block again, the same bytes (the block is
    // a function of the state and the config's shader info only; `GxState::last_uniform`), shared, not copied.
    let same = st.last_uniform_gen == st.state_gen && st.last_uniform_cfg.as_ref().is_some_and(|c| std::sync::Arc::ptr_eq(c, &config));
    let (uniform, uniform_id) = if same {
        (st.last_uniform.clone(), st.last_uniform_id)
    } else {
        let ub = st.spares.ubytes(info.uniform_size as usize);
        let u = UBlock::new(shader::fill_uniform_in(st, &info, &textures, ub));
        st.last_uniform = u.clone();
        st.last_uniform_cfg = Some(config.clone());
        st.last_uniform_id += 1;
        st.last_uniform_gen = st.state_gen;
        (u, st.last_uniform_id)
    };
    // a strip's, fan's, quad list's or line's indices are made by the packer, straight into the frame's index buffer
    let (indices, gen_idx) = match indices {
        Some(i) => (i, 0),
        None if prim != GX_TRIANGLES => (Vec::new(), prim),
        None => (Vec::new(), 0),
    };
    let instance_count = match prim {
        GX_LINES => vtx_count as u32 / 2,
        GX_LINESTRIP => vtx_count as u32 - 1,
        GX_POINTS => vtx_count as u32,
        _ => 1,
    };
    let tluts = shared_tluts(st);
    // pushed as built: the ~600-byte record goes straight into the list (returned, it was copied out and in again)
    st.draws.push(DrawCmd {
        prim,
        fmt,
        config,
        info,
        uniform,
        uniform_id,
        verts,
        vtx_count: vtx_count as u32,
        indices,
        gen_idx,
        instance_count,
        arrays,
        current_pn_mtx: st.current_pn_mtx,
        textures,
        tluts,
        render_viewport: st.render_viewport,
        render_scissor: st.render_scissor,
        copy: None,
        palette,
        pose: st.pose_tags,
        cam: st.pose_cam,
        class: st.draw_class,
        match_fx: None,
    });
    true
}

/// `loaded_tluts` as a shared list: the last one made while the state has not changed since (`GxState::shared_tluts`).
fn shared_tluts(st: &mut GxState) -> std::sync::Arc<Vec<TlutObj>> {
    match &st.shared_tluts {
        Some((g, t)) if *g == st.tlut_gen => t.clone(),
        _ => {
            let t = std::sync::Arc::new(st.loaded_tluts.to_vec());
            st.shared_tluts = Some((st.tlut_gen, t.clone()));
            t
        }
    }
}

/// `loaded_textures` as a shared table: the last one made while no texture register was written since
/// (`GxState::shared_textures`).
fn shared_textures(st: &mut GxState) -> std::sync::Arc<[TexObj; MAX_TEXTURES]> {
    match &st.shared_textures {
        Some((g, t)) if *g == st.tex_gen => t.clone(),
        _ => {
            let t = std::sync::Arc::new(st.loaded_textures.clone());
            st.shared_textures = Some((st.tex_gen, t.clone()));
            t
        }
    }
}
