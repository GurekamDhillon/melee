//! wgpu backend: draws [`DrawCmd`]s into an offscreen colour + depth target, the way Aurora's
//! `gx::render` / `build_pipeline` (`lib/gx/gx.cpp`, `pipeline.cpp`) draw a `DrawData`.
//!
//! Same resource model as Aurora: one storage buffer of raw vertex bytes (`vbuf`), one of attribute
//! array snapshots (`abuf`), per-draw uniform blocks at 256-byte dynamic offsets, a 64-byte
//! immediate block (Aurora: Dawn immediates; here: push constants), texture group 2 with eight
//! texture/sampler pairs, reversed Z, clockwise front faces.
//!
//! The WGSL is Aurora's text (see [`crate::shader`]) put through [`adapt_wgsl`], two mechanical
//! rewrites naga needs and Dawn does not: `var<immediate>` -> `var<push_constant>`, and pointer
//! parameters into storage buffers (`ptr<storage, array<u32>>`, which naga rejects) -> a buffer
//! selector (0 = vbuf, 1 = abuf). Loads read the same words either way. It also drops the helper functions the
//! entry points never call ([`prune_unused_fns`]), which naga would otherwise keep in every module's IR.
use crate::consts::*;
use crate::draw::DrawCmd;
use crate::state::*;
use crate::resources::GxData;
use crate::texture;
use std::collections::HashMap;

type FxMap<K, V> = HashMap<K, V, rustc_hash::FxBuildHasher>;

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const IMMEDIATE_SIZE: u32 = 64;
const UNIFORM_ALIGN: u64 = 256;

/// No push constants on this device (`Features::PUSH_CONSTANTS` missing: WebGPU, some GLES / Metal setups), or
/// `MELEE_GX_NO_PUSH_CONSTANTS=1`: a draw's 64-byte immediate block is a uniform block at a dynamic offset in group 3
/// (one 256-byte slot per change of the block, written with the frame), and the EFB copy shaders read their 32 bytes
/// from a uniform buffer in their group 0. Same values, so the same pixels; set once, before any shader is built.
static IMM_UBO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn imm_ubo() -> bool {
    IMM_UBO.load(std::sync::atomic::Ordering::Relaxed)
}

/// The EFB copy shaders' parameter block: a push constant, or (no push constants) binding `b` of group 0.
fn copy_wgsl(src: &str, b: u32) -> String {
    if imm_ubo() { src.replace("var<push_constant> pc: P;", &format!("@group(0) @binding({b}) var<uniform> pc: P;")) } else { src.to_string() }
}

/// The bind group layout entry of an EFB copy shader's parameter block (no push constants).
fn copy_param_entry(b: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: b,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: std::num::NonZeroU64::new(32) },
        count: None,
    }
}

/// Rewrite Aurora's WGSL into the dialect naga/wgpu accepts (see the module docs), without the helper functions the
/// entry points never call ([`prune_unused_fns`]).
pub fn adapt_wgsl(src: &str) -> String {
    prune_unused_fns(&adapt_wgsl_whole(src))
}

/// [`adapt_wgsl`] keeping every function (tests compare the two).
pub fn adapt_wgsl_whole(src: &str) -> String {
    let mut s = src
        .replace("var<immediate>", if imm_ubo() { "@group(3) @binding(0) var<uniform>" } else { "var<push_constant>" })
        .replace("ptr<storage, array<u32>>", "u32")
        .replace("&vbuf", "0u")
        .replace("&abuf", "1u");
    let head = "fn load_word(p: u32, word_idx: u32) -> u32 {";
    if let Some(a) = s.find(head) {
        let b = a + s[a..].find("\n}\n").expect("load_word end") + 3;
        s.replace_range(
            a..b,
            "fn load_word(p: u32, word_idx: u32) -> u32 {\n  if (p == 0u) {\n    if (word_idx < arrayLength(&vbuf)) {\n      return vbuf[word_idx];\n    }\n    return 0u;\n  }\n  if (word_idx < arrayLength(&abuf)) {\n    return abuf[word_idx];\n  }\n  return 0u;\n}\n",
        );
    }
    // naga does not const-evaluate builtins over abstract floats, so an alpha combiner whose inputs
    // are all literals (`mix(0.0, 0.0, 0.0)`) leaves an abstract-typed runtime expression and fails
    // validation; Tint folds it. Typing the literals of alpha-combiner lines as f32 is value-exact
    // (every such literal - 0.0, 0.5, 1.0, k/8.0, 255.0... - is an exact f32).
    let mut out = String::with_capacity(s.len() + 1024);
    for line in s.split_inclusive('\n') {
        if line.trim_start().starts_with("prev.a = clamp(") || line.contains(".a = clamp((") {
            out.push_str(&type_float_literals(line));
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Drop the helper functions no entry point reaches. Aurora's text carries every vertex-fetch / TEV helper (~50
/// functions, most of the source) in every shader, and naga keeps unused functions (its WGSL front end compacts with
/// `KeepUnused::Yes`): each module then held the parsed and validated IR of all of them for as long as its pipelines
/// live (wgpu-hal's Vulkan modules keep the IR to compile each stage), a system-heap climb with every new pipeline in
/// a session (heapcreep). The pipeline code is the same: what is dropped is never called.
/// A function is a top-level `fn name(` line through the next line that is exactly `}` (how the text is emitted); a
/// helper is kept when its name appears as an identifier in a kept function; anything unexpected keeps the source.
pub fn prune_unused_fns(src: &str) -> String {
    fn ident(c: u8) -> bool {
        c.is_ascii_alphanumeric() || c == b'_'
    }
    fn idents(s: &str) -> std::collections::HashSet<&str> {
        let b = s.as_bytes();
        let mut out = std::collections::HashSet::new();
        let mut i = 0;
        while i < b.len() {
            if ident(b[i]) {
                let a = i;
                while i < b.len() && ident(b[i]) {
                    i += 1;
                }
                out.insert(&s[a..i]);
            } else {
                i += 1;
            }
        }
        out
    }
    // (name, byte range of the whole function including its closing line)
    let mut fns: Vec<(&str, std::ops::Range<usize>)> = Vec::new();
    let mut pos = 0;
    let mut open: Option<(&str, usize)> = None;
    for line in src.split_inclusive('\n') {
        let start = pos;
        pos += line.len();
        match open {
            None => {
                if let Some(rest) = line.strip_prefix("fn ") {
                    let Some(p) = rest.find('(') else { return src.to_string() };
                    let name = rest[..p].trim();
                    if name.is_empty() || !name.bytes().all(ident) {
                        return src.to_string();
                    }
                    if line.contains('}') {
                        return src.to_string(); // a one-line function: not how the text is emitted
                    }
                    open = Some((name, start));
                }
            }
            Some((name, a)) => {
                if line.trim_end() == "}" {
                    let body = &src[a..pos];
                    if body.matches('{').count() != body.matches('}').count() {
                        return src.to_string(); // braces at column 0 inside a function: not how the text is emitted
                    }
                    fns.push((name, a..pos));
                    open = None;
                } else if line.starts_with("fn ") {
                    return src.to_string();
                }
            }
        }
    }
    if open.is_some() || fns.is_empty() {
        return src.to_string();
    }
    let names: std::collections::HashSet<&str> = fns.iter().map(|f| f.0).collect();
    if names.len() != fns.len() {
        return src.to_string(); // overloads are not WGSL; keep it as it is
    }
    // roots: every function not a pure helper (the entry points, anything with an attribute line above it) and every
    // name the text outside functions mentions
    let mut outside = String::with_capacity(src.len());
    let mut last = 0;
    for (_, r) in &fns {
        outside.push_str(&src[last..r.start]);
        last = r.end;
    }
    outside.push_str(&src[last..]);
    let mut keep: std::collections::HashSet<&str> = idents(&outside).into_iter().filter(|n| names.contains(n)).collect();
    for (name, r) in &fns {
        // an entry point: an attribute line (`@vertex`, `@fragment`, `@compute @workgroup_size(..)`) right above it
        if src[..r.start].trim_end().rsplit('\n').next().is_some_and(|l| l.trim_start().starts_with('@')) {
            keep.insert(name);
        }
    }
    if keep.is_empty() {
        return src.to_string();
    }
    let mut work: Vec<&str> = keep.iter().copied().collect();
    while let Some(n) = work.pop() {
        let r = &fns.iter().find(|f| f.0 == n).unwrap().1;
        // the body (after the name) so a function's own name does not count as a call of itself
        for id in idents(&src[r.start + 3 + n.len()..r.end]) {
            if names.contains(id) && keep.insert(id) {
                work.push(id);
            }
        }
    }
    let mut out = String::with_capacity(src.len());
    let mut last = 0;
    for (name, r) in &fns {
        out.push_str(&src[last..r.start]);
        if keep.contains(name) {
            out.push_str(&src[r.clone()]);
        }
        last = r.end;
    }
    out.push_str(&src[last..]);
    out
}

/// Wrap every bare float literal (`12.5`) in `f32(...)`.
fn type_float_literals(line: &str) -> String {
    let b = line.as_bytes();
    let mut out = String::with_capacity(line.len() + 64);
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let prev_ident = i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_' || b[i - 1] == b'.');
        if c.is_ascii_digit() && !prev_ident {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < b.len() && b[i] == b'.' && b[i + 1].is_ascii_digit() {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                out.push_str("f32(");
                out.push_str(&line[start..i]);
                out.push(')');
            } else {
                out.push_str(&line[start..i]);
            }
            continue;
        }
        out.push(c as char);
        i += 1;
    }
    out
}

fn blend_factor(f: u32, is_dst: bool) -> wgpu::BlendFactor {
    use wgpu::BlendFactor as B;
    match f {
        GX_BL_ZERO => B::Zero,
        GX_BL_ONE => B::One,
        GX_BL_SRCCLR => {
            if is_dst {
                B::Src
            } else {
                B::Dst
            }
        }
        GX_BL_INVSRCCLR => {
            if is_dst {
                B::OneMinusSrc
            } else {
                B::OneMinusDst
            }
        }
        GX_BL_SRCALPHA => B::SrcAlpha,
        GX_BL_INVSRCALPHA => B::OneMinusSrcAlpha,
        GX_BL_DSTALPHA => B::DstAlpha,
        GX_BL_INVDSTALPHA => B::OneMinusDstAlpha,
        _ => panic!("invalid blend factor {f}"),
    }
}

/// Aurora `to_compare_function` (reversed Z).
fn compare(f: u32) -> wgpu::CompareFunction {
    use wgpu::CompareFunction as C;
    match f {
        GX_NEVER => C::Never,
        GX_LESS => C::Greater,
        GX_EQUAL => C::Equal,
        GX_LEQUAL => C::GreaterEqual,
        GX_GREATER => C::Less,
        GX_NEQUAL => C::NotEqual,
        GX_GEQUAL => C::LessEqual,
        GX_ALWAYS => C::Always,
        _ => panic!("invalid depth fn {f}"),
    }
}

/// Aurora `to_blend_state`.
fn blend_state(mode: u32, src: u32, dst: u32, op: u32, dst_alpha: u32) -> wgpu::BlendState {
    use wgpu::{BlendComponent as BC, BlendFactor as B, BlendOperation as O};
    let color = match mode {
        GX_BM_NONE => BC { operation: O::Add, src_factor: B::One, dst_factor: B::Zero },
        GX_BM_BLEND => BC { operation: O::Add, src_factor: blend_factor(src, false), dst_factor: blend_factor(dst, true) },
        GX_BM_SUBTRACT => BC { operation: O::ReverseSubtract, src_factor: B::One, dst_factor: B::One },
        GX_BM_LOGIC => match op {
            GX_LO_CLEAR => BC { operation: O::Add, src_factor: B::Zero, dst_factor: B::Zero },
            GX_LO_COPY => BC { operation: O::Add, src_factor: B::One, dst_factor: B::Zero },
            GX_LO_NOOP => BC { operation: O::Add, src_factor: B::Zero, dst_factor: B::One },
            // AND/OR/XOR/INV/SET and the rest need the destination in the shader (wgpu blending
            // has no logic ops). Melee's draws observed so far never rely on
            // them; draw as COPY and say so once per op instead of aborting the frame.
            _ => {
                static SEEN: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
                if SEEN.fetch_or(1 << (op & 15), std::sync::atomic::Ordering::Relaxed) & (1 << (op & 15)) == 0 {
                    eprintln!("gx: logic op {op} is drawn as GX_LO_COPY (not expressible as wgpu blending)");
                }
                BC { operation: O::Add, src_factor: B::One, dst_factor: B::Zero }
            }
        },
        _ => panic!("unsupported blend mode {mode}"),
    };
    let alpha =
        if dst_alpha != u32::MAX { BC { operation: O::Add, src_factor: B::Constant, dst_factor: B::Zero } } else { color };
    wgpu::BlendState { color, alpha }
}

fn address_mode(w: u32) -> wgpu::AddressMode {
    match w {
        GX_CLAMP => wgpu::AddressMode::ClampToEdge,
        GX_REPEAT => wgpu::AddressMode::Repeat,
        GX_MIRROR => wgpu::AddressMode::MirrorRepeat,
        _ => panic!("invalid wrap mode {w}"),
    }
}

/// (filter, mip filter or None) for a GX filter (Aurora `wgpu_filter_mode`).
fn filter_mode(f: u32) -> (wgpu::FilterMode, Option<wgpu::FilterMode>) {
    use wgpu::{FilterMode as F, FilterMode as M};
    match f {
        GX_NEAR => (F::Nearest, None),
        GX_LINEAR => (F::Linear, None),
        GX_NEAR_MIP_NEAR => (F::Nearest, Some(M::Nearest)),
        GX_LIN_MIP_NEAR => (F::Linear, Some(M::Nearest)),
        GX_NEAR_MIP_LIN => (F::Nearest, Some(M::Linear)),
        GX_LIN_MIP_LIN => (F::Linear, Some(M::Linear)),
        _ => panic!("invalid filter mode {f}"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SamplerKey {
    wrap_s: u32,
    wrap_t: u32,
    min: u32,
    mag: u32,
    min_lod: u32,
    max_lod: u32,
}

/// Aurora `TextureBind::get_descriptor` (no replacements; the anisotropy is the renderer's, `Renderer::aniso`).
fn sampler_key(o: &TexObj) -> SamplerKey {
    let (_, mip) = filter_mode(o.min_filter());
    let (min_lod, max_lod) = if mip.is_none() { (0.0f32, 0.0f32) } else { (o.min_lod(), o.max_lod()) };
    SamplerKey {
        wrap_s: o.wrap_s(),
        wrap_t: o.wrap_t(),
        min: o.min_filter(),
        mag: o.mag_filter(),
        min_lod: min_lod.to_bits(),
        max_lod: max_lod.to_bits(),
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct PipelineKey {
    wgsl_hash: u64,
    cull: u32,
    blend: (u32, u32, u32, u32, bool),
    depth: (bool, bool, u32),
    write: (bool, bool),
    bias: (u32, u32, u32),
}

/// Decoded-texture cache key: the texture's content identity (a 128-bit hash of the guest bytes and, for palette
/// formats, the TLUT bytes, plus shape, format and TLUT layout). NOT the GXTexObj id (the HSD layer re-inits a fresh
/// TexObj on every `load_texture`) and not the data's address: the same image handed over in a new buffer each frame
/// must hit the same decoded texture instead of being decoded and uploaded again.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct TexKey {
    hash: [u64; 2],
    len: usize,
    w: u32,
    h: u32,
    fmt: u32,
    mips: u32,
    tlut: (usize, u32, u16),
}

/// Where a texture's bytes live (data / TLUT `Arc` address and length) plus the shape fields of [`TexKey`]: the
/// per-frame fast path to the content key, so bytes that stay put are hashed once, not every frame.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct TexAddr {
    ptr: usize,
    len: usize,
    w: u32,
    h: u32,
    fmt: u32,
    mips: u32,
    tlut: (usize, usize, u32, u16),
}

/// An address -> content key alias; `_data` / `_tlut` keep the source `Arc`s alive so their addresses cannot be
/// reused by other bytes while the alias exists (an `Arc<[u8]>` is immutable, so the address pins the content).
struct TexAlias {
    key: TexKey,
    _data: GxData,
    _tlut: Option<GxData>,
    used: u64,
}

/// A cached decoded texture.
struct TexEntry {
    _tex: wgpu::Texture,
    view: wgpu::TextureView,
    /// GPU bytes (all mips, RGBA8).
    bytes: u64,
    /// The last [`Renderer::prepare`] count it was used at.
    used: std::cell::Cell<u64>,
    /// Uploaded ahead of its first draw ([`preload`]): kept whatever its age until a draw first uses it.
    pin: std::cell::Cell<bool>,
}

/// Textures uploaded before anything draws them: a caller that knows what a coming scene will draw (a Brawl map's
/// section textures, known when the stage is picked) queues them here, and [`Renderer::prepare`] converts and uploads
/// some each frame (`PRELOAD_MS`) under the same cache key its first draw will look up, so that draw finds it made.
/// Non-palette textures only. Presentation only.
pub mod preload {
    use crate::state::TexObj;
    use std::sync::Mutex;
    pub(crate) static Q: Mutex<Vec<TexObj>> = Mutex::new(Vec::new());
    /// Queue one texture (as the GX layer's `GXInitTexObj` + `GXInitTexObjLOD` made it).
    pub fn push(o: TexObj) {
        Q.lock().unwrap().push(o);
    }
    /// Every pinned texture may age out again (a match began: what it draws it has drawn; the rest goes).
    pub static UNPIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// Converted on the worker thread ([`start_worker`]), waiting for their upload by `preload_some`.
    pub(crate) static READY: Mutex<std::collections::VecDeque<(TexObj, crate::texture::Converted)>> = Mutex::new(std::collections::VecDeque::new());
    /// Being converted by the worker (counted in [`pending`]).
    static BUSY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    /// Textures still queued (to convert, being converted, or converted and not yet uploaded).
    pub fn pending() -> usize {
        Q.lock().unwrap().len() + READY.lock().unwrap().len() + BUSY.load(std::sync::atomic::Ordering::Relaxed)
    }
    /// The conversion (GX tiles / CMPR to RGBA8: nearly all of a texture's cost) runs on one thread of its own, so a
    /// frame only creates and uploads what is already converted. Before, `preload_some` converted ~1 MB of texels on
    /// the presenting thread each frame (2.5-4.7 ms), which landed in the match's first frames when the stage was
    /// picked quickly. Started by the renderer on its first preload frame (host thread, system heap).
    pub(crate) fn start_worker() {
        static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let _ = std::thread::Builder::new().name("gx-tex-preload".into()).spawn(|| loop {
            let o = {
                let mut q = Q.lock().unwrap();
                if q.is_empty() {
                    None
                } else {
                    BUSY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    Some(q.remove(0))
                }
            };
            let Some(o) = o else {
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            };
            if let Some(d) = o.data.as_ref().filter(|_| o.width() != 0 && o.height() != 0) {
                let c = crate::texture::convert_texture(o.format(), o.width(), o.height(), o.mip_count(), d);
                READY.lock().unwrap().push_back((o, c));
            }
            BUSY.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        });
    }
}
/// `MELEE_TEX_LOG=1`: one line per texture made (checks only).
fn tex_log() -> bool {
    static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *L.get_or_init(|| std::env::var_os("MELEE_TEX_LOG").is_some())
}

/// Time a frame spends on queued preloads (ms).
const PRELOAD_MS: f64 = 1.0;

/// An address alias not used for this many prepared frames is dropped (releasing the guest buffer it holds): a
/// buffer handed over anew every frame then pins at most a few frames' worth of bytes.
const ALIAS_KEEP: u64 = 4;
/// A decoded texture not used for this many prepared frames is dropped (with the bind groups that use it).
const TEX_KEEP: u64 = 120;
/// Over this many bytes of decoded textures, those not used in the last two frames are dropped oldest first.
const TEX_BUDGET: u64 = 256 << 20;

/// 128-bit content hash of `a` into `h` (two multiply-fold lanes over 16-byte blocks, length mixed in).
fn content_hash(a: &[u8], h: &mut [u64; 2]) {
    #[inline(always)]
    fn fold(a: u64, b: u64) -> u64 {
        let m = (a as u128).wrapping_mul(b as u128);
        (m as u64) ^ ((m >> 64) as u64)
    }
    const K: [u64; 4] = [0xa076_1d64_78bd_642f, 0xe703_7ed1_a0b4_28db, 0x8ebc_6af0_9c88_c6e3, 0x5899_65cc_7537_4cc3];
    let (mut x, mut y) = (h[0] ^ a.len() as u64, h[1].wrapping_add(a.len() as u64).rotate_left(17));
    let mut c = a.chunks_exact(16);
    for w in &mut c {
        let p = u64::from_le_bytes(w[..8].try_into().unwrap());
        let q = u64::from_le_bytes(w[8..].try_into().unwrap());
        x = fold(x ^ p ^ K[0], q ^ K[1]);
        y = fold(y ^ q ^ K[2], p.rotate_left(29) ^ K[3]);
    }
    let r = c.remainder();
    let mut t = [0u8; 16];
    t[..r.len()].copy_from_slice(r);
    let p = u64::from_le_bytes(t[..8].try_into().unwrap()) ^ r.len() as u64;
    let q = u64::from_le_bytes(t[8..].try_into().unwrap());
    x = fold(x ^ p ^ K[1], q ^ K[0]);
    y = fold(y ^ q ^ K[3], p ^ K[2]);
    h[0] = fold(x, K[2] ^ y);
    h[1] = fold(y, K[1] ^ x.rotate_left(31));
}

/// Set when the low-spec defaults apply (an integrated GPU on a double-click start, or MELEE_LOWSPEC=1): the auto render
/// scale is then capped, see [`lowspec_scale`]. Render-only; the simulation never reads it.
/// The EFB target's internal scale (pixels per 640x480 EFB unit, vertically) the last renderer set: the in-scene
/// set-flow screens raster their pictures at it (one texel a target pixel). Presentation only.
pub static EFB_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub static LOWSPEC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Does this adapter count as a weak integrated GPU (low-spec defaults)? `forced` is MELEE_LOWSPEC=1.
pub fn is_lowspec_adapter(device_type: wgpu::DeviceType, name: &str, forced: bool) -> bool {
    if forced || device_type == wgpu::DeviceType::IntegratedGpu {
        return true;
    }
    if matches!(device_type, wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::Cpu) {
        return false;
    }
    let n = name.to_ascii_lowercase();
    // names of integrated parts that some drivers report as "Other" / "Unknown"
    n.contains("intel") && (n.contains("hd graphics") || n.contains("uhd") || n.contains("iris")) || n.contains("radeon graphics") || n.contains("radeon(tm) graphics")
}

/// The auto render scale on a low-spec adapter: at most 2x, and not above the window (internal lines <= window lines
/// and columns <= window columns, never under 1x). `auto` is the normal auto scale, `lw` the logical width of a line.
pub fn lowspec_scale(auto: u32, w: u32, h: u32, lw: u32) -> u32 {
    lowspec_scale_capped(auto, w, h, lw, LOWSPEC_CAP.load(std::sync::atomic::Ordering::Relaxed))
}

/// [`lowspec_scale`] with an explicit cap (see [`lowspec_cap`]).
pub fn lowspec_scale_capped(auto: u32, w: u32, h: u32, lw: u32, cap: u32) -> u32 {
    let fit = (h / 480).min(w / lw.max(1)).max(1);
    auto.min(cap.clamp(1, 2)).min(fit)
}

/// The auto render scale cap of the current low-spec adapter (set with [`LOWSPEC`]).
pub static LOWSPEC_CAP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(2);

/// How far the auto render scale may go on a low-spec adapter. Intel "HD Graphics" / "UHD Graphics" parts (UHD 630
/// class, 24-32 EU) get 1x: measured on Iris Xe (Nov 28, notes/lowgpu.md) and scaled by the 2-2.5x gap, 2x at 1080p
/// would cost a UHD 630 about 12.6-20 ms a frame (p99 25-38), 1x about 8-14 ms. Iris and Radeon integrated parts keep 2x.
pub fn lowspec_cap(name: &str) -> u32 {
    let n = name.to_ascii_lowercase();
    if n.contains("intel") && !n.contains("iris") && (n.contains("uhd") || n.contains("hd graphics")) { 1 } else { 2 }
}

/// Low-spec decision for the adapter and the process environment: only on the double-click path (MELEE_DBLCLICK=1);
/// MELEE_LOWSPEC=1 forces it there, MELEE_LOWSPEC=0 turns it off.
pub fn lowspec_from_env(device_type: wgpu::DeviceType, name: &str) -> bool {
    if std::env::var("MELEE_DBLCLICK").map_or(true, |v| v != "1") {
        return false;
    }
    match std::env::var("MELEE_LOWSPEC").ok().as_deref() {
        Some("0") => false,
        Some("1") => true,
        _ => is_lowspec_adapter(device_type, name, false),
    }
}

/// How the EFB picture is fitted to the window (settings.cfg `aspect`, env `MELEE_ASPECT`; presentation only: nothing
/// the game computes sees it, so it cannot desync, and two players may pick different ones). It shapes 4:3 content
/// only: a widescreen frame (the renderer-side widening or the camera mode) is already drawn at its own aspect with
/// the camera corrected for it ([`crate::interp::Widen`]), so it keeps that aspect in every fitted mode.
///   `Wide`       the "16:9" entry: widescreen on (`melee play` turns it on from this value, display.rs), every frame
///                at its own shape: a match as wide as the window (Hor+, 4:3..32:9), the 4:3 menus at 4:3. `melee
///                play`'s default; it fits exactly as `FourThree` (only the widescreen switch differs).
///   `FourThree`  the EFB at its own shape: 4:3, or the wide content's aspect (this type's default: tools and
///                headless runs that never resolve the setting keep their pixels).
///   `Melee`      a 4:3 frame at 73:60, the shape Melee's cameras are authored for (cm/camera.c 1.2173333; the
///                console's VI and Slippi Dolphin's "Force 73:60 (Melee)"): round things are round. Wide frames as above.
///   `Stretch`    the whole window, no bars, whatever the shape (the old `MELEE_ASPECT=stretch`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresentAspect {
    Wide,
    #[default]
    FourThree,
    Melee,
    Stretch,
}

impl PresentAspect {
    /// The settings.cfg / `MELEE_ASPECT` value: `16:9` (also `16x9`, `169`, `wide`, `widescreen`), `4:3` (`auto`,
    /// `4x3`, `43`), `73:60` (`73x60`, `melee`, `native`) or `stretch`. None: not one of them.
    pub fn parse(v: &str) -> Option<Self> {
        match v.trim().to_ascii_lowercase().as_str() {
            "16:9" | "16x9" | "169" | "wide" | "widescreen" => Some(Self::Wide),
            "4:3" | "4x3" | "43" | "auto" | "default" => Some(Self::FourThree),
            "73:60" | "73x60" | "melee" | "native" => Some(Self::Melee),
            "stretch" | "fill" => Some(Self::Stretch),
            _ => None,
        }
    }

    /// The stored form ([`PresentAspect::parse`] reads it back).
    pub fn name(self) -> &'static str {
        match self {
            Self::Wide => "16:9",
            Self::FourThree => "4:3",
            Self::Melee => "73:60",
            Self::Stretch => "stretch",
        }
    }

    /// The "16:9" entry: widescreen on. The other three are a 4:3 frame (widescreen off), fitted their way.
    pub fn wide(self) -> bool {
        self == Self::Wide
    }

    /// The launch's choice ([`set_launch_aspect`]: `melee play` resolves settings.cfg `aspect` under `MELEE_ASPECT`),
    /// else `MELEE_ASPECT`, else the default (the headless tests and tools keep their pixels).
    pub fn from_env() -> Self {
        LAUNCH_ASPECT.get().copied().unwrap_or_else(|| std::env::var("MELEE_ASPECT").ok().and_then(|v| Self::parse(&v)).unwrap_or_default())
    }

    /// Where a picture of aspect `content` (w / h) lands in a `tw` x `th` window: (x, y, w, h), centred, whole pixels
    /// at the corners.
    pub fn fit(self, content: f32, tw: f32, th: f32) -> [f32; 4] {
        let (tw, th) = (tw.max(1.0), th.max(1.0));
        let aspect = match self {
            Self::Stretch => return [0.0, 0.0, tw, th],
            // only a 4:3 frame is squeezed: a wide one's camera is already corrected for its own shape
            Self::Melee if content <= 4.0 / 3.0 + 1e-3 => 73.0 / 60.0,
            _ => content,
        };
        let (w, h) = if tw / th > aspect { (th * aspect, th) } else { (tw, tw / aspect) };
        [((tw - w) * 0.5).floor(), ((th - h) * 0.5).floor(), w, h]
    }
}

#[cfg(test)]
mod present_aspect_tests {
    use super::PresentAspect;

    #[test]
    fn parse_and_names_round_trip() {
        for a in [PresentAspect::Wide, PresentAspect::FourThree, PresentAspect::Melee, PresentAspect::Stretch] {
            assert_eq!(PresentAspect::parse(a.name()), Some(a));
        }
        assert_eq!(PresentAspect::parse(" STRETCH "), Some(PresentAspect::Stretch));
        assert_eq!(PresentAspect::parse("auto"), Some(PresentAspect::FourThree));
        assert_eq!(PresentAspect::parse("73x60"), Some(PresentAspect::Melee));
        assert_eq!(PresentAspect::parse("16:9"), Some(PresentAspect::Wide));
        assert_eq!(PresentAspect::parse("16:10"), None);
        assert!(PresentAspect::Wide.wide() && !PresentAspect::FourThree.wide() && !PresentAspect::Stretch.wide());
        assert_eq!(PresentAspect::default(), PresentAspect::FourThree);
    }

    #[test]
    fn fit_per_mode_and_content() {
        let four3 = 4.0 / 3.0;
        // 4:3 frame, 16:9 window: 1440x1080 pillarboxed (the old default)
        assert_eq!(PresentAspect::FourThree.fit(four3, 1920.0, 1080.0), [240.0, 0.0, 1440.0, 1080.0]);
        // 73:60: narrower, still full height (1080 * 73 / 60 = 1314)
        let r = PresentAspect::Melee.fit(four3, 1920.0, 1080.0);
        assert!((r[2] - 1314.0).abs() < 1e-3 && r[3] == 1080.0 && r[0] == 303.0, "{r:?}");
        // a 4:3 window: 73:60 is narrower than 4:3, so it is pillarboxed there too (960 * 73 / 60 = 1168)
        let r = PresentAspect::Melee.fit(four3, 1280.0, 960.0);
        assert!((r[2] - 1168.0).abs() < 1e-3 && r[3] == 960.0, "{r:?}");
        // stretch: the whole window, any content
        assert_eq!(PresentAspect::Stretch.fit(four3, 1920.0, 1080.0), [0.0, 0.0, 1920.0, 1080.0]);
        assert_eq!(PresentAspect::Stretch.fit(16.0 / 9.0, 1280.0, 960.0), [0.0, 0.0, 1280.0, 960.0]);
        // widescreen content keeps its own aspect in the two fitted modes (its camera is already corrected)
        let wide = 16.0 / 9.0;
        assert_eq!(PresentAspect::Melee.fit(wide, 1920.0, 1080.0), PresentAspect::FourThree.fit(wide, 1920.0, 1080.0));
        assert_eq!(PresentAspect::FourThree.fit(wide, 1920.0, 1080.0), [0.0, 0.0, 1920.0, 1080.0]);
        // the 16:9 entry fits as 4:3 does: a wide match fills a wide window, a 4:3 menu keeps 4:3
        for (c, w, h) in [(wide, 1920.0, 1080.0), (wide, 2560.0, 1440.0), (four3, 1920.0, 1080.0), (950.0 / 577.0, 950.0, 577.0)] {
            assert_eq!(PresentAspect::Wide.fit(c, w, h), PresentAspect::FourThree.fit(c, w, h));
        }
        assert_eq!(PresentAspect::Wide.fit(wide, 2560.0, 1440.0), [0.0, 0.0, 2560.0, 1440.0]);
        // a zero-sized window never divides by zero
        assert!(PresentAspect::Melee.fit(four3, 0.0, 0.0).iter().all(|v| v.is_finite()));
    }
}

/// The fit `melee play` resolved at start-up (set once, before any renderer exists; a live change goes to the renderer
/// itself, [`Renderer::set_present_aspect`], so nothing here is rewound by a rollback load).
static LAUNCH_ASPECT: std::sync::OnceLock<PresentAspect> = std::sync::OnceLock::new();

/// Set the start-up fit every renderer begins with (once; later calls are ignored).
pub fn set_launch_aspect(a: PresentAspect) {
    let _ = LAUNCH_ASPECT.set(a);
}

/// Offscreen GX renderer.
pub struct Renderer {
    pub adapter: wgpu::Adapter,
    /// Microseconds the last `draw_prepared` spent in its `fill` callbacks (frame interpolation / widescreen patching).
    pub last_fill_us: u32,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter_info: wgpu::AdapterInfo,
    pub width: u32,
    pub height: u32,
    /// Internal resolution multiplier over the 640x480 EFB (`MELEE_RENDER_SCALE`): GX viewport / scissor
    /// coordinates are scaled by it (vertically; horizontally by `width / 640`, see `aspect`).
    pub scale: u32,
    /// The content aspect the target is shaped to ([`Renderer::set_target`]): 4:3 by default. Widescreen (the C
    /// build's AURORA_VIEWPORT_ASPECT policy) widens the target and maps the logical 640-wide GX viewport across it.
    pub aspect: f32,
    /// How the picture is fitted to the window ([`PresentAspect`]; `MELEE_ASPECT`, then [`Renderer::set_present_aspect`]
    /// live). Presentation only: the EFB, its copies, readbacks and hashes never change with it.
    pub present_aspect: PresentAspect,
    /// MSAA sample count of the EFB pass (`MELEE_MSAA`, 1 = off). `color` is always the single-sample (resolved)
    /// target that the EFB copies, the blit and the readback read.
    pub samples: u32,
    /// Anisotropic filtering of the game's textures (`MELEE_ANISOTROPY`, 1 = off; [`Renderer::set_anisotropy`] changes it
    /// live). Applied to samplers whose min, mag and mip filters are all linear (wgpu allows it only there).
    pub aniso: u32,
    /// The largest anisotropy this renderer uses ([`aniso_limit`]: the device's, 1 in low-spec mode).
    aniso_max: u32,
    /// The logical EFB size GX coordinates are in (the constructor's `width` x `height`: 640x480 for the game).
    base: (u32, u32),
    pub(crate) color: wgpu::Texture,
    pub(crate) depth: wgpu::Texture,
    /// The multisampled colour target the EFB pass draws into when `samples > 1` (resolved into `color` at the end
    /// of every pass, so an EFB copy between passes reads the resolved image).
    pub(crate) msaa: Option<wgpu::Texture>,
    bgl_storage: wgpu::BindGroupLayout,
    fx_ops: wgpu::Buffer,
    fx_ops_gen: u64,
    match_fx: Option<(std::sync::Arc<[u8]>, wgpu::Buffer)>,
    bgl_uniform: wgpu::BindGroupLayout,
    bgl_textures: wgpu::BindGroupLayout,
    /// Group 3, the immediates' uniform block, when there are no push constants ([`imm_ubo`]).
    bgl_imm: Option<wgpu::BindGroupLayout>,
    layout: wgpu::PipelineLayout,
    /// Pipelines by key, shared with the decode thread's warm-up ([`Renderer::pipe_factory`]).
    pipes: std::sync::Arc<PipeFactory>,
    tex_bgs: FxMap<[Option<(TexKey, SamplerKey)>; MAX_TEXTURES], wgpu::BindGroup>,
    /// Device lost / unexpected wgpu errors ([`Renderer::gpu_fault`]).
    gpu: std::sync::Arc<GpuHealth>,
    samplers: FxMap<SamplerKey, wgpu::Sampler>,
    textures: FxMap<TexKey, TexEntry>,
    /// Address aliases of `textures` keys ([`TexAlias`]).
    tex_alias: FxMap<TexAddr, TexAlias>,
    /// Sum of `textures`' `bytes`.
    tex_bytes: u64,
    /// Textures of the frame being prepared, converted ahead on several threads ([`Renderer::convert_ahead`]);
    /// `texture_view` takes its texture from here instead of converting it.
    tex_ready: FxMap<TexKey, texture::Converted>,
    /// Per draw of the frame `convert_ahead` walked: the index of its run of draws with [`same_textures`] state
    /// (consecutive, an equivalence), so `prepare` answers "same textures as an earlier draw of the run" without
    /// comparing the two records again. Empty when `convert_ahead` did not walk the frame.
    tex_run: Vec<u32>,
    /// The EFB targets of the previous shape (`set_target`): (width, height, samples) and color, depth, msaa.
    spare_targets: Option<((u32, u32, u32), (wgpu::Texture, wgpu::Texture, Option<wgpu::Texture>))>,
    /// `tex_override::generation()` the decoded textures were made under.
    ovr_gen: u64,
    /// [`Renderer::prepare`] calls so far (texture eviction clock).
    prepared: u64,
    /// A packing handed over by the decode thread for the next prepared frame ([`Renderer::set_packed`]).
    packed: Option<Packed>,
    empty_view: wgpu::TextureView,
    empty_sampler: wgpu::Sampler,
    /// WGSL sources that failed to compile, with naga's message.
    pub shader_errors: Vec<String>,
    pub(crate) blit: HashMap<wgpu::TextureFormat, (wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    blit_sampler: Option<wgpu::Sampler>,
    /// The HUD overlay's flat-colour quad pipeline per target format (`overlay_to`).
    overlay_pipes: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    /// The overlay's one persistent vertex buffer (grown, never shrunk), the quads and target size it holds, and its vertex count.
    overlay_vbuf: Option<(wgpu::Buffer, u64)>,
    overlay_held: (Vec<OverlayQuad>, u32, u32),
    /// The last [`Renderer::prepare`]d frame: persistent GPU buffers, per-draw pipeline / bind group / offsets.
    /// Two prepared frames: a prepare fills the slot the last one did not, so the frame drawn last stays drawable
    /// (a skipped frame's EFB copies are rendered without clobbering it, and a new frame can be prepared at one
    /// present and drawn at the next: [`Renderer::prepare`], [`Renderer::draw_prepared`]).
    frames: [FrameCache; 2],
    /// The slot the last [`Renderer::prepare`] filled.
    fc: usize,
    /// The presenter's current frame ([`Renderer::pin`]): a prepare of another frame never takes its slot.
    pinned: (usize, usize, usize, usize),
    /// EFB copies (GXCopyTex) by guest destination address: textures later draws sample.
    efb_copies: FxMap<u64, CopyTarget>,
    copy_pipe: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout, wgpu::Sampler)>,
    /// The depth-format EFB copy (reads the depth target).
    zcopy_pipe: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    /// The gd-ui-v1 batch (crate::ui): None until its first upload.
    pub(crate) ui: Option<crate::ui::UiGpu>,
    /// The batch being made at start-up (crate::ui `prepare_ui`).
    pub(crate) ui_build: Option<std::thread::JoinHandle<crate::ui::UiGpu>>,
    /// The Envoy effects layer (crate::fx): None until a run arms it; disarmed, every pass is skipped.
    pub(crate) fx: Option<Box<crate::fx::FxGpu>>,
    /// The effects layer being built at start-up (crate::fx `fx_prewarm_start`).
    pub(crate) fx_build: Option<std::thread::JoinHandle<Box<crate::fx::FxGpu>>>,
    /// Effects intensity (0 off, 0.5 subtle, 1 full): the UI quad effects and the fx layer.
    pub fx_intensity: f32,
    /// The presenter's true-widescreen x factor (interp::Widen; 1 = none): the fx world camera follows it.
    pub fx_widen: f32,
    /// The menu camera's tilt (yaw, pitch radians) for the UI batch: [0, 0] (the default) draws it untransformed.
    pub ui_tilt: [f32; 2],
    /// The interpolated present's phase for the fx world layer (None: draw the adopted tick as is).
    pub fx_phase: Option<crate::fx::FxPhase>,
    /// `MELEE_GX_GPUTIME`: timestamps around each frame's EFB passes (gputime.rs).
    gputime: Option<crate::gputime::GpuTimer>,
}

/// The GPU texture an EFB copy writes (at the internal resolution: `dst_w * scale` x `dst_h * scale`).
struct CopyTarget {
    _tex: wgpu::Texture,
    view: wgpu::TextureView,
    dst_w: u32,
    dst_h: u32,
    scale: u32,
    /// The [`Renderer::prepare`] count of the last frame that copied into it.
    copied: u64,
}

/// A copy target nobody copied into for this many prepared frames is dropped (its guest address may hold an ordinary
/// texture by then).
const COPY_KEEP: u64 = 120;

/// A depth copy's mode for a GXSetTexCopyDst Z format (see `ZCOPY_WGSL`): the texel bytes of the 24-bit EFB depth the
/// destination format keeps, laid out as the Z texture formats are read back (Z24X8: R, G, B = bits 23-16, 15-8, 7-0;
/// Z16: A high, R low; the 8-bit ones in every channel).
fn zcopy_mode(fmt: u32) -> Option<u32> {
    Some(match fmt {
        0x11 => 0,        // GX_TF_Z8: bits 23-16
        0x13 => 1,        // GX_TF_Z16: bits 23-8
        0x16 => 2,        // GX_TF_Z24X8
        0x30 => 3,        // GX_CTF_Z4: bits 23-20
        0x39 => 4,        // GX_CTF_Z8M: bits 15-8
        0x3A => 5,        // GX_CTF_Z8L: bits 7-0
        0x3C => 6,        // GX_CTF_Z16L: bits 15-0
        _ => return None,
    })
}

const ZCOPY_WGSL: &str = "
struct P { rect: vec4<f32>, mode: u32, reversed: u32, p0: u32, p1: u32 };
var<push_constant> pc: P;
@group(0) @binding(0) var efbz: texture_depth_2d;
struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VsOut;
    o.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}
@fragment fn fs_main(v: VsOut) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(efbz));
    let p = clamp(vec2<i32>((pc.rect.xy + v.uv * pc.rect.zw) * dims), vec2<i32>(0), vec2<i32>(dims) - vec2<i32>(1));
    var d = textureLoad(efbz, p, 0);
    if (pc.reversed != 0u) { d = 1.0 - d; }
    let z = u32(clamp(round(d * 16777215.0), 0.0, 16777215.0));
    let hi = f32((z >> 16u) & 255u) / 255.0;
    let mid = f32((z >> 8u) & 255u) / 255.0;
    let lo = f32(z & 255u) / 255.0;
    switch (pc.mode) {
        case 0u: { return vec4<f32>(hi, hi, hi, hi); }
        case 1u: { return vec4<f32>(mid, mid, mid, hi); }
        case 2u: { return vec4<f32>(hi, mid, lo, 1.0); }
        case 3u: { let n = f32((z >> 20u) & 15u) / 15.0; return vec4<f32>(n, n, n, n); }
        case 4u: { return vec4<f32>(mid, mid, mid, mid); }
        case 5u: { return vec4<f32>(lo, lo, lo, lo); }
        default: { return vec4<f32>(lo, lo, lo, mid); }
    }
}
";

/// The copy shader's mode for a GXSetTexCopyDst colour format (see `COPY_WGSL`); None: not a colour format.
fn copy_mode(fmt: u32) -> Option<u32> {
    Some(match fmt {
        0x0 | 0x1 => 1,          // I4, I8: luma
        0x2 | 0x3 => 2,          // IA4, IA8: luma + alpha
        0x4 => 10,               // RGB565
        0x5 | 0x6 => 0,          // RGB5A3, RGBA8
        0x20 | 0x28 => 3,        // R4, R8
        0x22 | 0x23 => 4,        // RA4, RA8
        0x26 => 0,               // YUVA8
        0x27 => 5,               // A8
        0x29 => 6,               // G8
        0x2A => 7,               // B8
        0x2B => 8,               // RG8
        0x2C => 9,               // GB8
        _ => return None,
    })
}

const COPY_WGSL: &str = "
struct P { rect: vec4<f32>, mode: u32, efb_alpha: u32, p0: u32, p1: u32 };
var<push_constant> pc: P;
@group(0) @binding(0) var efb: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VsOut;
    o.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}
@fragment fn fs_main(v: VsOut) -> @location(0) vec4<f32> {
    var c = textureSampleLevel(efb, smp, pc.rect.xy + v.uv * pc.rect.zw, 0.0);
    if (pc.efb_alpha == 0u) { c.a = 1.0; }
    let y = clamp(0.257 * c.r + 0.504 * c.g + 0.098 * c.b + 16.0 / 255.0, 0.0, 1.0);
    switch (pc.mode) {
        case 1u: { return vec4<f32>(y, y, y, y); }
        case 2u: { return vec4<f32>(y, y, y, c.a); }
        case 3u: { return vec4<f32>(c.r, c.r, c.r, c.r); }
        case 4u: { return vec4<f32>(c.r, c.r, c.r, c.a); }
        case 5u: { return vec4<f32>(c.a, c.a, c.a, c.a); }
        case 6u: { return vec4<f32>(c.g, c.g, c.g, c.g); }
        case 7u: { return vec4<f32>(c.b, c.b, c.b, c.b); }
        case 8u: { return vec4<f32>(c.r, c.r, c.r, c.g); }
        case 9u: { return vec4<f32>(c.g, c.g, c.g, c.b); }
        case 10u: { return vec4<f32>(c.rgb, 1.0); }
        default: { return c; }
    }
}
";

/// One draw of the prepared frame.
struct PreparedDraw {
    pipeline: Option<wgpu::RenderPipeline>,
    tex_bg: Option<wgpu::BindGroup>,
    imm: [u8; 64],
    uoff: u32,
    /// The immediates' slot in the frame's immediate buffer (no push constants: [`imm_ubo`]).
    ioff: u32,
    first_index: u32,
    /// This draw owns its uniform block (false: it shares the previous draw's identical block).
    owner: bool,
    /// Indices (indexed) or vertices drawn: this draw's own plus those of the later draws merged into it.
    count: u32,
    /// Merged into an earlier draw of the same state (see [`pack`]): not recorded on its own.
    merged: bool,
}

/// One draw's packing (a [`PreparedDraw`] before its pipeline and texture lookups).
#[derive(Clone, Copy)]
pub struct PackedDraw {
    imm: [u8; 64],
    uoff: u32,
    first_index: u32,
    owner: bool,
    count: u32,
    merged: bool,
}

/// The CPU half of [`Renderer::prepare`] for one frame ([`pack`]): built on the GX decode thread so the main thread only
/// uploads, looks up pipelines and draws. `key` is the draw list's allocation and length.
pub struct Packed {
    key: (usize, usize),
    draws: Vec<PackedDraw>,
    vbuf: Vec<u8>,
    abuf: Vec<u8>,
    ibuf: Vec<u8>,
    uoff: u32,
    max_uniform: usize,
    /// Per draw, its run of draws sampling the same textures ([`tex_runs`]), for `convert_ahead`: worked out on the
    /// decode thread with the packing instead of in the presenter's prepare.
    tex_run: Vec<u32>,
}

/// Per draw of `draws`, the index of its run of consecutive draws with [`same_textures`] state (each compared with
/// the run's first draw), into `out`.
pub fn tex_runs(draws: &[DrawCmd], out: &mut Vec<u32>) {
    out.clear();
    out.reserve(draws.len());
    let mut prev: Option<usize> = None;
    let mut run = 0u32;
    for (di, d) in draws.iter().enumerate() {
        if prev.is_some_and(|j| same_textures(&draws[j], d)) {
            out.push(run);
            continue;
        }
        if prev.is_some() {
            run += 1;
        }
        out.push(run);
        prev = Some(di);
    }
}

/// Pack every draw's vertices, array snapshots, indices and uniform layout (no GPU access: any thread).
pub fn pack(draws: &[DrawCmd]) -> Packed {
    pack_with(draws, PackBufs::default())
}

/// [`pack`] into the (emptied) buffers `b` of an earlier packing ([`Recycle::take_pack`]).
pub fn pack_with(draws: &[DrawCmd], b: PackBufs) -> Packed {
    let PackBufs { draws: mut pdraws, vbuf, abuf, ibuf } = b;
    pdraws.clear();
    pdraws.reserve(draws.len());
    let mut pk = Packed { key: (draws.as_ptr() as usize, draws.len()), draws: pdraws, vbuf, abuf, ibuf, uoff: 0, max_uniform: 16, tex_run: Vec::new() };
    if !crate::tex_override::active() {
        tex_runs(draws, &mut pk.tex_run);
    }
    pk.vbuf.clear();
    pk.abuf.clear();
    pk.ibuf.clear();
    let mut arr_max: FxMap<usize, usize> = FxMap::default();
    let mut arr_off: FxMap<usize, u32> = FxMap::default();
    // Draws share array snapshots (a model's vertex arrays): upload each one once per frame.
    // Keyed by the snapshot's allocation; the upload covers the most any draw this frame needs.
    for a in draws.iter().flat_map(|d| d.arrays.iter().flatten()) {
        let n = (a.needed as usize).min(a.data.len().saturating_sub(a.offset as usize));
        let e = arr_max.entry(a.data.as_ptr() as usize + a.offset as usize).or_insert(0);
        *e = (*e).max(n);
    }
    let mut prev_d: Option<&DrawCmd> = None;
    // The draw later draws may be merged into (index into pk.draws), its first vertex byte and the vertices it covers.
    let mut head: Option<(usize, u32, u32)> = None;
    let mut ibuf_end = 0usize; // ibuf length before the last draw's padding
    let batching = batching();
    for d in draws {
        // Batching: a draw that changes no state (same pipeline config, uniforms, matrix slot, arrays, textures,
        // viewport and scissor) and whose vertices follow the previous one's directly is drawn as part of it. Within
        // one draw call the primitives rasterise in order, so the output is the same as two back-to-back calls.
        if let (true, Some(p), Some((h, h_vtx, h_n))) = (batching, prev_d, head) {
            if can_merge(p, d) && pk.vbuf.len() as u32 == h_vtx + h_n * d.config.shader.vtx_stride as u32 {
                let indexed = d.indexed();
                let fits = !indexed || d.max_index() + h_n <= u16::MAX as u32;
                if fits {
                    pk.vbuf.extend_from_slice(&d.verts);
                    if indexed {
                        pk.ibuf.truncate(ibuf_end);
                        d.write_indices(h_n, &mut pk.ibuf);
                        ibuf_end = pk.ibuf.len();
                        pk.ibuf.resize(pk.ibuf.len().next_multiple_of(4), 0);
                    }
                    let hd = &mut pk.draws[h];
                    hd.count += if indexed { d.index_count() } else { d.vtx_count };
                    let last = pk.draws[h];
                    pk.draws.push(PackedDraw { imm: last.imm, uoff: last.uoff, first_index: last.first_index, owner: false, count: 0, merged: true });
                    head = Some((h, h_vtx, h_n + d.vtx_count));
                    prev_d = Some(d);
                    continue;
                }
            }
        }
        // (merged vertices are not padded one by one: a stride of 6 leaves half a word)
        pk.vbuf.resize(pk.vbuf.len().next_multiple_of(4), 0);
        let mut imm = [0u32; 16];
        imm[0] = pk.vbuf.len() as u32;
        imm[1] = d.current_pn_mtx;
        pk.vbuf.extend_from_slice(&d.verts);
        pk.vbuf.resize(pk.vbuf.len().next_multiple_of(4), 0);
        for (i, a) in d.arrays.iter().enumerate() {
            if let Some(a) = a {
                let k = a.data.as_ptr() as usize + a.offset as usize;
                if let Some(&o) = arr_off.get(&k) {
                    imm[4 + i] = o;
                    continue;
                }
                let n = arr_max[&k];
                imm[4 + i] = pk.abuf.len() as u32;
                arr_off.insert(k, pk.abuf.len() as u32);
                pk.abuf.extend_from_slice(&a.data[a.offset as usize..a.offset as usize + n]);
                pk.abuf.resize(pk.abuf.len().next_multiple_of(4) + 4, 0);
            }
        }
        // the PC matrix palette (Aurora: push_storage, `immediates._pad` = its abuf word offset)
        if let Some(p) = &d.palette {
            let k = std::sync::Arc::as_ptr(p) as usize;
            let o = match arr_off.get(&k) {
                Some(&o) => o,
                None => {
                    pk.abuf.resize(pk.abuf.len().next_multiple_of(4), 0);
                    let o = pk.abuf.len() as u32;
                    for x in p.iter() {
                        pk.abuf.extend_from_slice(&x.to_bits().to_le_bytes());
                    }
                    arr_off.insert(k, o);
                    o
                }
            };
            imm[3] = o / 4;
        }
        let first_index = (pk.ibuf.len() / 2) as u32;
        d.write_indices(0, &mut pk.ibuf);
        ibuf_end = pk.ibuf.len();
        pk.ibuf.resize(pk.ibuf.len().next_multiple_of(4), 0);
        let mut immb = [0u8; 64];
        for (k, w) in imm.iter().enumerate() {
            immb[k * 4..k * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        // Consecutive draws of one joint mostly carry identical uniform blocks: share one (same matrix slot and
        // skinning, so an interpolating `fill` of the owner covers them all).
        let share = prev_d.is_some_and(|p: &DrawCmd| {
            p.current_pn_mtx == d.current_pn_mtx && p.config.shader.attrs[0] == d.config.shader.attrs[0] && same_uniform(p, d)
        });
        let count = if d.indexed() { d.index_count() } else { d.vtx_count };
        // a head for later merges: plain-stride vertices (nothing padded after them)
        head = (d.copy.is_none() && d.config.shader.vtx_stride != 0 && d.verts.len() as u32 == d.vtx_count * d.config.shader.vtx_stride as u32)
            .then_some((pk.draws.len(), imm[0], d.vtx_count));
        if share {
            let u = pk.draws.last().unwrap().uoff;
            pk.draws.push(PackedDraw { imm: immb, uoff: u, first_index, owner: false, count, merged: false });
        } else {
            pk.draws.push(PackedDraw { imm: immb, uoff: pk.uoff, first_index, owner: true, count, merged: false });
            pk.uoff += (d.uniform.len() as u32).next_multiple_of(UNIFORM_ALIGN as u32);
            pk.max_uniform = pk.max_uniform.max(d.uniform.len());
        }
        prev_d = Some(d);
    }
    pk.vbuf.resize(pk.vbuf.len().next_multiple_of(4), 0);
    pk
}

/// `MELEE_GX_NOBATCH=1` turns the draw merging of [`pack`] off (A/B screenshots).
fn batching() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("MELEE_GX_NOBATCH").is_none())
}

/// `d` draws with exactly `p`'s state, so it can be appended to `p`'s draw call (see [`pack`]).
/// `p` and `d` sample the same textures through the same TLUTs (the texture half of [`can_merge`]): they can share
/// one texture bind group.
fn same_textures(p: &DrawCmd, d: &DrawCmd) -> bool {
    if p.info.sampled_textures != d.info.sampled_textures || p.info.sampled_ind_textures != d.info.sampled_ind_textures {
        return false;
    }
    // one shared texture table and TLUT list (build_draw: no texture or TLUT write between the two): equal
    if std::sync::Arc::ptr_eq(&p.textures, &d.textures) && std::sync::Arc::ptr_eq(&p.tluts, &d.tluts) {
        return true;
    }
    let ptr = |x: &Option<crate::resources::GxData>| x.as_ref().map(|v| (v.as_ptr() as usize, v.len()));
    let used = p.info.sampled_textures | p.info.sampled_ind_textures;
    for m in 0..MAX_TEXTURES {
        if used & (1 << m) == 0 {
            continue;
        }
        let (a, b) = (&p.textures[m], &d.textures[m]);
        if a.mode0 != b.mode0 || a.mode1 != b.mode1 || a.image0 != b.image0 || a.image3 != b.image3 || a.width != b.width || a.height != b.height
            || a.format != b.format || a.tlut != b.tlut || a.guest != b.guest || a.flags != b.flags || ptr(&a.data) != ptr(&b.data)
        {
            return false;
        }
    }
    p.tluts.len() == d.tluts.len()
        && p.tluts.iter().zip(d.tluts.iter()).all(|(a, b)| a.format == b.format && a.num_entries == b.num_entries && ptr(&a.data) == ptr(&b.data))
}

/// [`Renderer::draw_prepared`] calls that found their frame in no slot and prepared it first; `add` 0 reads.
pub fn repairs(add: u64) -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    N.fetch_add(add, std::sync::atomic::Ordering::Relaxed) + add
}

/// Frames [`Renderer::prepare`] had to pack on the calling thread (no decode-thread packing for them); `add` 0 reads.
pub fn main_packs(add: u64) -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    N.fetch_add(add, std::sync::atomic::Ordering::Relaxed) + add
}

/// Byte-equal uniform blocks: an equal nonzero `uniform_id` says so without reading the ~3 KB (build_draw copied the
/// block), else the bytes decide.
#[inline]
fn same_uniform(p: &DrawCmd, d: &DrawCmd) -> bool {
    let r = (p.uniform_id != 0 && p.uniform_id == d.uniform_id) || p.uniform == d.uniform;
    debug_assert_eq!(r, p.uniform == d.uniform);
    r
}

fn can_merge(p: &DrawCmd, d: &DrawCmd) -> bool {
    if p.copy.is_some() || d.copy.is_some() || p.instance_count != 1 || d.instance_count != 1 || p.info.line_mode != 0 || d.info.line_mode != 0 {
        return false;
    }
    // (silhouette mode: never across draw classes, a fighter's draw and the world's take different colours; always 0 otherwise)
    if p.indexed() != d.indexed() || p.fmt != d.fmt || p.current_pn_mtx != d.current_pn_mtx || p.class != d.class {
        return false;
    }
    // no merge across palettes (Aurora: a palette load dirties the immediates)
    match (&p.palette, &d.palette) {
        (None, None) => {}
        (Some(a), Some(b)) if std::sync::Arc::ptr_eq(a, b) => {}
        _ => return false,
    }
    if !(std::sync::Arc::ptr_eq(&p.config, &d.config) || *p.config == *d.config) || p.config.shader.vtx_stride == 0 {
        return false;
    }
    if d.verts.len() as u32 != d.vtx_count * d.config.shader.vtx_stride as u32 {
        return false;
    }
    if p.render_viewport != d.render_viewport || p.render_scissor != d.render_scissor || !same_uniform(p, d) {
        return false;
    }
    if p.info.sampled_textures != d.info.sampled_textures || p.info.sampled_ind_textures != d.info.sampled_ind_textures {
        return false;
    }
    let same_arr = p.arrays.iter().zip(d.arrays.iter()).all(|(a, b)| match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.data.as_ptr() == b.data.as_ptr() && a.offset == b.offset,
        _ => false,
    });
    if !same_arr {
        return false;
    }
    // one shared texture table and TLUT list (build_draw: no texture or TLUT write between the two): equal
    if std::sync::Arc::ptr_eq(&p.textures, &d.textures) && std::sync::Arc::ptr_eq(&p.tluts, &d.tluts) {
        return true;
    }
    let ptr = |x: &Option<crate::resources::GxData>| x.as_ref().map(|v| (v.as_ptr() as usize, v.len()));
    let used = p.info.sampled_textures | p.info.sampled_ind_textures;
    for m in 0..MAX_TEXTURES {
        if used & (1 << m) == 0 {
            continue;
        }
        let (a, b) = (&p.textures[m], &d.textures[m]);
        if a.mode0 != b.mode0 || a.mode1 != b.mode1 || a.image0 != b.image0 || a.image3 != b.image3 || a.width != b.width || a.height != b.height
            || a.format != b.format || a.tlut != b.tlut || a.guest != b.guest || a.flags != b.flags || ptr(&a.data) != ptr(&b.data)
        {
            return false;
        }
    }
    p.tluts.len() == d.tluts.len()
        && p.tluts.iter().zip(d.tluts.iter()).all(|(a, b)| a.format == b.format && a.num_entries == b.num_entries && ptr(&a.data) == ptr(&b.data))
}

/// GPU error routing. wgpu's error scopes are one stack per DEVICE, not per thread: the GX decode thread's
/// pipeline warm-up used to push a Validation scope, so an error raised meanwhile on the main thread (a failed
/// `create_texture`) was swallowed into that scope, and the next use of the invalid texture panicked in wgpu's
/// default handler ("Texture with 'GX texture' label is invalid", issue #42). The wgpu-core backend calls the
/// uncaptured-error handler synchronously on the thread that made the failing call, so [`guarded`] collects the
/// errors of one thread's calls exactly; every other error is recorded in [`GpuHealth`] (a clean exit, not a panic).
pub struct GpuHealth {
    fault: std::sync::Mutex<Option<String>>,
    lost: std::sync::atomic::AtomicBool,
}

impl GpuHealth {
    fn set_fault(&self, msg: String) {
        let mut f = self.fault.lock().unwrap();
        if f.is_none() {
            eprintln!("gx: GPU error: {msg}");
            *f = Some(msg);
        }
    }
}

thread_local! {
    static GUARD: std::cell::RefCell<Option<Vec<wgpu::Error>>> = const { std::cell::RefCell::new(None) };
}

/// Run `f` collecting the wgpu errors its calls raise on this thread (instead of reporting them as faults).
fn guarded<T>(f: impl FnOnce() -> T) -> (T, Vec<wgpu::Error>) {
    let outer = GUARD.with(|g| g.borrow_mut().replace(Vec::new()));
    let r = f();
    let errs = GUARD.with(|g| std::mem::replace(&mut *g.borrow_mut(), outer)).unwrap_or_default();
    (r, errs)
}

fn install_error_handling(device: &wgpu::Device) -> std::sync::Arc<GpuHealth> {
    let h = std::sync::Arc::new(GpuHealth { fault: Default::default(), lost: Default::default() });
    let hl = h.clone();
    device.set_device_lost_callback(move |reason, msg| {
        hl.lost.store(true, std::sync::atomic::Ordering::SeqCst);
        if reason != wgpu::DeviceLostReason::Destroyed {
            hl.set_fault(format!("GPU device lost ({reason:?}): {msg} (driver reset or out of video memory)"));
        }
    });
    let he = h.clone();
    device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
        let Some(e) = GUARD.with(|g| match g.borrow_mut().as_mut() {
            Some(v) => {
                v.push(e);
                None
            }
            None => Some(e),
        }) else {
            return;
        };
        if he.lost.load(std::sync::atomic::Ordering::SeqCst) {
            return; // consequences of the loss, already reported
        }
        let msg = match &e {
            wgpu::Error::OutOfMemory { .. } => format!("out of video memory: {e}"),
            _ => format!("{e}"),
        };
        he.set_fault(msg);
    }));
    h
}

/// The render pipelines by key (every config's WGSL is built once). Shared by the renderer and the GX decode thread:
/// a pipeline is a function of its key alone, so which thread creates it does not change what is drawn.
pub struct PipeFactory {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    samples: u32,
    pipelines: std::sync::Mutex<FxMap<PipelineKey, wgpu::RenderPipeline>>,
    wgsl_hashes: std::sync::Mutex<FxMap<crate::shader::ShaderConfig, u64>>,
    /// [`PipeFactory::warm`]'s keys by config Arc (the Arc kept, so its address names that config while listed): the
    /// decoder hands the same Arcs over frame after frame, and a key hashes the whole ~2.5 KB shader config.
    warm_keys: std::sync::Mutex<FxMap<usize, (std::sync::Arc<crate::shader::PipelineConfig>, PipelineKey)>>,
    /// Async creation (Dolphin's "skip drawing" mode): a miss on the frame path queues the pipeline on the
    /// compile workers and the draw is left out until it exists (a frame or two), instead of the frame stalling
    /// 5-10 ms per new pipeline. Rendering only; the simulation never reads it. MELEE_PIPE_ASYNC=0 turns it off.
    pub(crate) asyncq: std::sync::OnceLock<Option<std::sync::mpsc::Sender<crate::shader::PipelineConfig>>>,
    pub(crate) pending: std::sync::Mutex<FxMap<PipelineKey, ()>>,
    /// The driver's pipeline cache (Vulkan `VkPipelineCache`, [`warmlist::driver_cache_path`]): compiled pipelines
    /// kept across runs, so the start-up warm of a known list is a cache lookup instead of a full driver compile.
    cache: Option<wgpu::PipelineCache>,
    cache_path: Option<std::path::PathBuf>,
    /// Pipelines created since the driver cache was last written.
    unsaved: std::sync::atomic::AtomicUsize,
    /// Per-frame buffers handed back for the next frames (see [`Recycle`]).
    pub recycle: std::sync::Arc<Recycle>,
    /// Silhouette mode's pipelines ([`crate::silhouette`]), by (pipeline key, draw class): never made with the mode off.
    sil_pipelines: std::sync::Mutex<FxMap<(PipelineKey, u32), wgpu::RenderPipeline>>,
    /// The GX shader modules by WGSL hash ([`PipelineKey::wgsl_hash`]), shared by every pipeline of that source (configs
    /// that differ only in cull / blend / depth / write / bias state). A pipeline keeps its modules alive, and on Vulkan
    /// each module holds its whole naga IR (wgpu-hal keeps it to compile one entry point per stage): one module per
    /// pipeline kept that IR once per pipeline, a system-heap climb with every new pipeline in a session (heapcreep).
    modules: std::sync::Mutex<FxMap<u64, wgpu::ShaderModule>>,
}

/// Spare per-frame buffers on their way back to the thread that fills them: the packing's vertex / array / index / draw
/// buffers (from [`Renderer::prepare`] to [`pack_with`]) and a retired frame's draw list, vertex, uniform and index
/// Vecs (from the presenter's frame drop to the GX decode thread). Allocating them anew every frame was ~8% of an
/// online fight tick's samples (system allocations). Shared through [`PipeFactory`], an `Arc` on the system heap,
/// never a static (a rollback load rewrites statics). Bounded: a pool holds a few frames' worth at most.
#[derive(Default)]
pub struct Recycle {
    packs: std::sync::Mutex<Vec<PackBufs>>,
    bytes: std::sync::Mutex<Vec<Vec<u8>>>,
    /// Uniform block Vecs, apart from the vertex ones (`Spares::ubytes`).
    ubytes: std::sync::Mutex<Vec<Vec<u8>>>,
    idx: std::sync::Mutex<Vec<Vec<u16>>>,
    lists: std::sync::Mutex<Vec<Vec<DrawCmd>>>,
}

impl Packed {
    /// Its buffers, for a later packing ([`Recycle::put_pack`]): a frame dropped unseen gives them back.
    pub fn into_bufs(self) -> PackBufs {
        PackBufs { draws: self.draws, vbuf: self.vbuf, abuf: self.abuf, ibuf: self.ibuf }
    }
}

/// The buffers of one [`Packed`], emptied.
#[derive(Default)]
pub struct PackBufs {
    draws: Vec<PackedDraw>,
    vbuf: Vec<u8>,
    abuf: Vec<u8>,
    ibuf: Vec<u8>,
}

const RECYCLE_PACKS: usize = 4;
const RECYCLE_LISTS: usize = 3;
/// About two Japes frames' worth (~1,900 draws a frame): the pools only need to cover the frames in flight, and a
/// pool never gives memory back, so a larger cap kept the high-water mark of any burst for the rest of the run.
const RECYCLE_BYTES: usize = 4096;
const RECYCLE_IDX: usize = 2048;
/// A spare Vec larger than this is freed, not kept (one huge frame must not pin its memory).
const RECYCLE_MAX_BYTES: usize = 1 << 20;

impl Recycle {
    pub fn take_pack(&self) -> PackBufs {
        self.packs.lock().unwrap().pop().unwrap_or_default()
    }
    pub fn put_pack(&self, mut b: PackBufs) {
        b.draws.clear();
        b.vbuf.clear();
        b.abuf.clear();
        b.ibuf.clear();
        let mut p = self.packs.lock().unwrap();
        if p.len() < RECYCLE_PACKS {
            p.push(b);
        }
    }
    /// Fill `sp`'s vertex and uniform byte Vecs up to `want_bytes` each and its index Vecs up to `want_idx` from the spares
    /// (emptied; one lock per pool).
    pub fn take_spares(&self, sp: &mut crate::state::Spares, want_bytes: usize, want_idx: usize) {
        let (bytes, idx) = (&mut sp.bytes, &mut sp.idx);
        if sp.ubytes.len() < want_bytes {
            let mut p = self.ubytes.lock().unwrap();
            let n = (want_bytes - sp.ubytes.len()).min(p.len());
            let at = p.len() - n;
            sp.ubytes.extend(p.drain(at..));
        }
        if bytes.len() < want_bytes {
            let mut p = self.bytes.lock().unwrap();
            let n = (want_bytes - bytes.len()).min(p.len());
            let at = p.len() - n;
            bytes.extend(p.drain(at..));
        }
        if idx.len() < want_idx {
            let mut p = self.idx.lock().unwrap();
            let n = (want_idx - idx.len()).min(p.len());
            let at = p.len() - n;
            idx.extend(p.drain(at..));
        }
    }
    /// An empty draw list with room for `cap` draws, if one is spare.
    pub fn take_list(&self, cap: usize) -> Option<Vec<DrawCmd>> {
        let mut p = self.lists.lock().unwrap();
        let i = p.iter().position(|l| l.capacity() >= cap)?;
        Some(p.swap_remove(i))
    }
    /// Take a retired frame apart: its draw list and every draw's vertex, uniform and index Vecs become spares; the rest
    /// (Arcs of configs, arrays, textures) is dropped here. Call on a thread off the game's path (the frame drop thread).
    pub fn take_back(&self, mut draws: Vec<DrawCmd>) {
        let mut bytes = Vec::with_capacity(draws.len());
        let mut ubytes = Vec::with_capacity(draws.len());
        let mut idx = Vec::with_capacity(draws.len());
        for d in draws.drain(..) {
            let DrawCmd { mut verts, uniform, indices: i, .. } = d;
            if verts.capacity() > crate::state::VERT_SPARE_MAX {
                verts = Vec::new(); // freed: see VERT_SPARE_MAX
            }
            // a shared uniform block comes back once, from the last draw holding it
            let u = std::sync::Arc::try_unwrap(uniform).unwrap_or_default();
            for (v, to) in [(verts, &mut bytes), (u, &mut ubytes)] {
                if v.capacity() != 0 && v.capacity() <= RECYCLE_MAX_BYTES {
                    to.push(v);
                }
            }
            if i.capacity() != 0 && i.capacity() * 2 <= RECYCLE_MAX_BYTES {
                idx.push(i);
            }
        }
        for v in bytes.iter_mut().chain(ubytes.iter_mut()) {
            v.clear();
        }
        for v in idx.iter_mut() {
            v.clear();
        }
        {
            let mut p = self.bytes.lock().unwrap();
            let n = RECYCLE_BYTES.saturating_sub(p.len()).min(bytes.len());
            p.extend(bytes.drain(..n));
        }
        {
            let mut p = self.ubytes.lock().unwrap();
            let n = RECYCLE_BYTES.saturating_sub(p.len()).min(ubytes.len());
            p.extend(ubytes.drain(..n));
        }
        {
            let mut p = self.idx.lock().unwrap();
            let n = RECYCLE_IDX.saturating_sub(p.len()).min(idx.len());
            p.extend(idx.drain(..n));
        }
        if draws.capacity() != 0 {
            let mut p = self.lists.lock().unwrap();
            if p.len() < RECYCLE_LISTS {
                p.push(draws);
            }
        }
    }
}

impl PipeFactory {
    /// Create the pipelines `draws` need that do not exist yet (the decode thread, before handing the frame over).
    pub fn warm(self: &std::sync::Arc<Self>, draws: &[DrawCmd]) {
        let Some(q) = self.queue() else {
            // no compile thread: get_or_queue makes each new pipeline here
            let mut last: Option<&std::sync::Arc<crate::shader::PipelineConfig>> = None;
            for d in draws {
                if d.copy.is_some() || d.config.cull_mode == GX_CULL_ALL || last.is_some_and(|l| std::sync::Arc::ptr_eq(l, &d.config)) {
                    continue;
                }
                last = Some(&d.config);
                let _ = self.get_or_queue(&d.config);
            }
            return;
        };
        let mut keys = self.warm_keys.lock().unwrap();
        if keys.len() > 1024 {
            keys.clear();
        }
        let mut last: Option<&std::sync::Arc<crate::shader::PipelineConfig>> = None;
        for d in draws {
            if d.copy.is_some() || d.config.cull_mode == GX_CULL_ALL || last.is_some_and(|l| std::sync::Arc::ptr_eq(l, &d.config)) {
                continue;
            }
            last = Some(&d.config);
            let key = match keys.get(&(std::sync::Arc::as_ptr(&d.config) as usize)) {
                Some((_, k)) => k.clone(),
                None => {
                    let k = self.key(&d.config);
                    keys.insert(std::sync::Arc::as_ptr(&d.config) as usize, (d.config.clone(), k.clone()));
                    k
                }
            };
            // get_or_queue with the key known
            if self.pipelines.lock().unwrap().contains_key(&key) {
                continue;
            }
            if self.pending.lock().unwrap().insert(key, ()).is_none() {
                melee_core::frameprof::add(melee_core::frameprof::C::Pipes, 1);
                let _ = q.send((*d.config).clone());
            }
        }
    }

    pub fn len(&self) -> usize {
        self.pipelines.lock().unwrap().len()
    }

    /// Write the driver pipeline cache to disk when pipelines were made since the last write (temp file + rename,
    /// so a crash mid-write never leaves a torn cache; the driver also validates the blob's header on load).
    pub fn save_driver_cache(&self) {
        let (Some(c), Some(p)) = (self.cache.as_ref(), self.cache_path.as_ref()) else { return };
        if self.unsaved.swap(0, std::sync::atomic::Ordering::Relaxed) == 0 {
            return;
        }
        let Some(data) = c.get_data() else { return };
        let tmp = p.with_extension(format!("tmp{}", std::process::id()));
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        if std::fs::write(&tmp, &data).is_ok() && std::fs::rename(&tmp, p).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Compile the warm list (every config earlier runs needed) off the game thread: a few below-normal-priority
    /// workers share the list (notes/zero-hitch.md "Pipeline warm list"), so the game thread and its window keep
    /// running at full rate while it compiles; the driver cache is written when they are done and then every
    /// 10 s while new pipelines appear.
    fn start_warm(self: &std::sync::Arc<Self>) {
        let me = std::sync::Arc::downgrade(self);
        let _ = std::thread::Builder::new().name("pipeline warm".into()).spawn(move || {
            lower_thread_priority();
            let t = std::time::Instant::now();
            let mut list = warmlist::load();
            // no run has recorded these before the first costume with its own effects
            if std::env::var_os("MELEE_CLOSET_VS").is_some() || std::env::var_os("MELEE_CLOSET").is_some() {
                list.extend(crate::own_fx::pipelines());
            }
            let list = std::sync::Arc::new(list);
            let n = list.len();
            let workers = std::thread::available_parallelism().map_or(2, |p| (p.get() / 4).clamp(1, 4));
            let next = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let hs: Vec<_> = (0..if n > 0 { workers } else { 0 })
                .filter_map(|i| {
                    let (me, list, next) = (me.clone(), list.clone(), next.clone());
                    std::thread::Builder::new()
                        .name(format!("pipeline warm {i}"))
                        .spawn(move || {
                            lower_thread_priority();
                            warmlist::WARMING.with(|w| w.set(true));
                            loop {
                                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let (Some(pc), Some(f)) = (list.get(k), me.upgrade()) else { return };
                                let _ = f.get(pc);
                            }
                        })
                        .ok()
                })
                .collect();
            for h in hs {
                let _ = h.join();
            }
            let Some(f) = me.upgrade() else { return };
            if n > 0 {
                let on = if f.cache.is_some() { "on" } else { "off" };
                eprintln!("gx: pipeline warm: {n} recorded configs, {} pipelines, {:.0} ms ({workers} workers, driver cache {on})", f.len(), t.elapsed().as_secs_f64() * 1e3);
            }
            f.save_driver_cache();
            drop(f);
            loop {
                std::thread::sleep(std::time::Duration::from_secs(10));
                let Some(f) = me.upgrade() else { return };
                f.save_driver_cache();
            }
        });
    }

    /// The compile workers' queue (started on first use), or None when async creation is off.
    fn queue(self: &std::sync::Arc<Self>) -> Option<&std::sync::mpsc::Sender<crate::shader::PipelineConfig>> {
        self.asyncq
            .get_or_init(|| {
                if std::env::var("MELEE_PIPE_ASYNC").is_ok_and(|v| v == "0") {
                    return None;
                }
                let (tx, rx) = std::sync::mpsc::channel::<crate::shader::PipelineConfig>();
                let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
                let me = std::sync::Arc::downgrade(self);
                for i in 0..3 {
                    let (rx, me) = (rx.clone(), me.clone());
                    let _ = std::thread::Builder::new().name(format!("pipeline compile {i}")).spawn(move || {
                        warmlist::ASYNC.with(|w| w.set(true));
                        loop {
                            let Ok(pc) = rx.lock().unwrap().recv() else { return };
                            let Some(f) = me.upgrade() else { return };
                            let _ = f.get(&pc);
                            f.pending.lock().unwrap().remove(&f.key(&pc));
                        }
                    });
                }
                Some(tx)
            })
            .as_ref()
    }

    /// Create every pipeline on the calling thread from now on (no compile workers): for one-shot renders (tests,
    /// screenshot tools) whose single frame must not lose its draws to the async skip, and which must not exit
    /// while a detached worker is still inside the driver. Has no effect once the workers have started.
    pub fn set_sync(&self) -> bool {
        self.asyncq.set(None).is_ok()
    }

    /// The pipeline of `pc` if it exists; otherwise queued on the compile workers and None (the draw is skipped
    /// until it is made). Falls back to [`Self::get`] when async creation is off.
    pub fn get_or_queue(self: &std::sync::Arc<Self>, pc: &crate::shader::PipelineConfig) -> Result<Option<wgpu::RenderPipeline>, String> {
        let Some(q) = self.queue() else { return self.get(pc).map(Some) };
        let key = self.key(pc);
        if let Some(p) = self.pipelines.lock().unwrap().get(&key) {
            return Ok(Some(p.clone()));
        }
        if self.pending.lock().unwrap().insert(key, ()).is_none() {
            melee_core::frameprof::add(melee_core::frameprof::C::Pipes, 1);
            let _ = q.send(pc.clone());
        }
        Ok(None)
    }

    /// [`Self::get_or_queue`] for a config the decode thread handed over: its key from [`Self::warm`]'s list when there
    /// (the Arc is the one warm saw; no shader-config hash), the full path otherwise.
    pub fn get_or_queue_arc(self: &std::sync::Arc<Self>, pc: &std::sync::Arc<crate::shader::PipelineConfig>) -> Result<Option<wgpu::RenderPipeline>, String> {
        if self.queue().is_some() {
            let known = self.warm_keys.lock().unwrap().get(&(std::sync::Arc::as_ptr(pc) as usize)).map(|(_, k)| k.clone());
            if let Some(p) = known.and_then(|k| self.pipelines.lock().unwrap().get(&k).cloned()) {
                return Ok(Some(p));
            }
        }
        self.get_or_queue(pc)
    }

    fn key(&self, pc: &crate::shader::PipelineConfig) -> PipelineKey {
        let known = self.wgsl_hashes.lock().unwrap().get(&pc.shader).copied();
        let wgsl_hash = match known {
            Some(h) => h,
            None => {
                let h = fnv(crate::own_fx::shader_source(&pc.shader).as_bytes());
                self.wgsl_hashes.lock().unwrap().insert(pc.shader.clone(), h);
                h
            }
        };
        PipelineKey {
            wgsl_hash,
            cull: pc.cull_mode,
            blend: (pc.blend_mode, pc.blend_fac_src, pc.blend_fac_dst, pc.blend_op, pc.dst_alpha != u32::MAX),
            depth: (pc.depth_compare, pc.depth_update, pc.depth_func),
            write: (pc.color_update, pc.alpha_update),
            bias: (pc.polygon_offset.to_bits(), pc.polygon_offset_scale.to_bits(), pc.polygon_offset_clamp.to_bits()),
        }
    }

    /// Silhouette mode: the pipeline of `pc` drawing the flat colour of `class` (0 the world's key, n port n's),
    /// blending off; made synchronously (an async miss would leave a fighter out of its frame).
    pub fn get_sil(&self, pc: &crate::shader::PipelineConfig, class: u32, sil: &crate::silhouette::Silhouette) -> Result<wgpu::RenderPipeline, String> {
        let key = (self.key(pc), class);
        if let Some(p) = self.sil_pipelines.lock().unwrap().get(&key) {
            return Ok(p.clone());
        }
        let src = crate::own_fx::shader_source(&pc.shader);
        let flat = crate::silhouette::flat_wgsl_cut(&src, sil.color_of(class), crate::silhouette::Cut::of(class, pc)).ok_or_else(|| "silhouette: no fragment output to replace".to_string())?;
        let wgsl = adapt_wgsl(&flat);
        let (pipeline, errs) = guarded(|| {
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("GX silhouette shader"), source: wgpu::ShaderSource::Wgsl(wgsl.clone().into()) });
            let cull = match pc.cull_mode {
                GX_CULL_FRONT => Some(wgpu::Face::Front),
                GX_CULL_BACK => Some(wgpu::Face::Back),
                _ => None,
            };
            let mut write_mask = wgpu::ColorWrites::empty();
            if pc.color_update {
                write_mask |= wgpu::ColorWrites::ALL;
            }
            let bias_const = -pc.polygon_offset;
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("GX silhouette pipeline"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode: cull,
                    unclipped_depth: false,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: pc.depth_compare && pc.depth_update,
                    depth_compare: if pc.depth_compare { compare(pc.depth_func) } else { wgpu::CompareFunction::Always },
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState {
                        constant: if bias_const < 0.0 { bias_const.floor() as i32 } else { bias_const.ceil() as i32 },
                        slope_scale: -pc.polygon_offset_scale,
                        clamp: pc.polygon_offset_clamp,
                    },
                }),
                multisample: wgpu::MultisampleState { count: self.samples, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend: None, write_mask })],
                }),
                multiview: None,
                cache: self.cache.as_ref(),
            })
        });
        if let Some(e) = errs.first() {
            return Err(format!("{e}\n--- WGSL ---\n{wgsl}"));
        }
        self.sil_pipelines.lock().unwrap().insert(key, pipeline.clone());
        Ok(pipeline)
    }

    /// The pipeline of `pc` (created and cached on a miss; Err: the WGSL failed validation, with the source).
    pub fn get(&self, pc: &crate::shader::PipelineConfig) -> Result<wgpu::RenderPipeline, String> {
        // Generating the WGSL per draw per frame dominated render time: memoise its hash by config.
        let key = self.key(pc);
        let wgsl_hash = key.wgsl_hash;
        if let Some(p) = self.pipelines.lock().unwrap().get(&key) {
            return Ok(p.clone());
        }
        // the warm thread's start-up compiles are no frame's work: kept out of the frame profile
        let _z = melee_core::tracy::zone("pipeline create");
        let prof = (melee_core::frameprof::on() && !warmlist::WARMING.with(|w| w.get()) && !warmlist::ASYNC.with(|w| w.get())).then(std::time::Instant::now);
        let src = crate::own_fx::shader_source(&pc.shader);
        let wgsl = adapt_wgsl(&src);
        // one shader module per WGSL source, shared by every pipeline made from it (see `modules`)
        let shared = self.modules.lock().unwrap().get(&wgsl_hash).cloned();
        let ((pipeline, module), errs) = guarded(|| {
        let module = shared.clone().unwrap_or_else(|| {
            self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("GX shader"),
                source: wgpu::ShaderSource::Wgsl(wgsl.clone().into()),
            })
        });
        let cull = match pc.cull_mode {
            GX_CULL_FRONT => Some(wgpu::Face::Front),
            GX_CULL_BACK => Some(wgpu::Face::Back),
            _ => None,
        };
        let writes_depth = pc.depth_compare && pc.depth_update;
        let mut write_mask = wgpu::ColorWrites::empty();
        if pc.color_update {
            write_mask |= wgpu::ColorWrites::COLOR;
        }
        if pc.alpha_update {
            write_mask |= wgpu::ColorWrites::ALPHA;
        }
        let bias_const = -pc.polygon_offset;
        let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("GX pipeline"),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Cw,
                cull_mode: cull,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: writes_depth,
                depth_compare: if pc.depth_compare { compare(pc.depth_func) } else { wgpu::CompareFunction::Always },
                stencil: Default::default(),
                bias: wgpu::DepthBiasState {
                    constant: if bias_const < 0.0 { bias_const.floor() as i32 } else { bias_const.ceil() as i32 },
                    slope_scale: -pc.polygon_offset_scale,
                    clamp: pc.polygon_offset_clamp,
                },
            }),
            multisample: wgpu::MultisampleState { count: self.samples, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: Some(blend_state(pc.blend_mode, pc.blend_fac_src, pc.blend_fac_dst, pc.blend_op, pc.dst_alpha)),
                    write_mask,
                })],
            }),
            multiview: None,
            cache: self.cache.as_ref(),
        });
        (pipeline, module)
        });
        if let Some(e) = errs.first() {
            return Err(format!("{e}\n--- WGSL ---\n{wgsl}"));
        }
        if shared.is_none() {
            self.modules.lock().unwrap().entry(wgsl_hash).or_insert(module);
        }
        let fresh = self.pipelines.lock().unwrap().insert(key, pipeline.clone()).is_none();
        if fresh {
            warmlist::record(pc);
            self.unsaved.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        if std::env::var_os("MELEE_PIPE_LOG").is_some() && !warmlist::WARMING.with(|w| w.get()) {
            eprintln!("gx: pipe miss: thread {:?} fresh {fresh} wgsl {wgsl_hash:016x} key {:016x}", std::thread::current().name(), fnv(format!("{:?}", (pc.cull_mode, pc.blend_mode, pc.depth_compare, pc.color_update)).as_bytes()));
        }
        if let Some(t) = prof {
            melee_core::frameprof::add(melee_core::frameprof::C::Pipes, 1);
            melee_core::frameprof::add(melee_core::frameprof::C::PipeNs, t.elapsed().as_nanos() as u64);
        }
        Ok(pipeline)
    }
}

/// The pipeline warm list: every pipeline config this exe has ever needed, kept on disk next to the exe
/// (`gpucache/pipelines-<layout id>-<size>.bin`, or `MELEE_GPUCACHE=<dir>`) and compiled on a background thread at start-up, so a match does
/// not compile a pipeline on its frame path the second time it needs one. MELEE_PIPE_WARM=0 turns it off.
/// The records are the raw bytes of [`crate::shader::PipelineConfig`] (plain integers, bools and floats); the file name
/// carries the record layout's identity ([`LAYOUT_ID`]), so a file is only read back by a binary with the same layout.
pub mod warmlist {
    use crate::shader::PipelineConfig;
    use std::io::Write;
    use std::sync::Mutex;
    const SZ: usize = std::mem::size_of::<PipelineConfig>();
    static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);
    thread_local! {
        /// The warm thread: its pipelines are already in the file.
        pub static WARMING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// A compile worker (off the frame path: not counted in the frame profile, but recorded).
        pub static ASYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn dir() -> Option<std::path::PathBuf> {
        if std::env::var("MELEE_PIPE_WARM").is_ok_and(|v| v == "0") {
            return None;
        }
        Some(match std::env::var_os("MELEE_GPUCACHE") {
            Some(d) if !d.is_empty() => std::path::PathBuf::from(d),
            _ => std::env::current_exe().ok()?.parent()?.join("gpucache"),
        })
    }

    fn path() -> Option<std::path::PathBuf> {
        Some(dir()?.join(format!("pipelines-{:016x}-{SZ}.bin", LAYOUT_ID)))
    }

    /// The driver pipeline cache's file: keyed by the GPU (vendor, device: wgpu's `pipeline_cache_key`), not by the
    /// exe, so a new build keeps it. A driver update makes the driver reject the old blob (its header names the
    /// driver) and the cache starts empty. None on backends without one (only Vulkan has it) or with the warm list
    /// off (MELEE_PIPE_WARM=0); MELEE_PIPE_CACHE=0 turns off only this cache.
    pub fn driver_cache_path(info: &wgpu::AdapterInfo) -> Option<std::path::PathBuf> {
        if std::env::var("MELEE_PIPE_CACHE").is_ok_and(|v| v == "0") {
            return None;
        }
        Some(dir()?.join(format!("{}.bin", wgpu::util::pipeline_cache_key(info)?)))
    }

    /// The driver pipeline cache, seeded from disk when an earlier run wrote one.
    pub fn open_driver_cache(device: &wgpu::Device, info: &wgpu::AdapterInfo) -> (Option<wgpu::PipelineCache>, Option<std::path::PathBuf>) {
        if !device.features().contains(wgpu::Features::PIPELINE_CACHE) {
            return (None, None);
        }
        let Some(p) = driver_cache_path(info) else { return (None, None) };
        let data = std::fs::read(&p).ok();
        // SAFETY: the data is only ever a blob `PipelineCache::get_data` wrote for this adapter key; wgpu and the
        // driver validate its header (vendor, device, driver version, cache UUID), and `fallback` turns a rejected
        // blob into an empty cache instead of an error.
        let c = unsafe { device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor { label: Some("GX pipeline cache"), data: data.as_deref(), fallback: true }) };
        (Some(c), Some(p))
    }

    /// The identity of the record layout: the source of every struct a record holds (all `#[repr(C)]`, so the
    /// layout follows from the source alone). A rebuilt exe with the same config types keeps its list (the owner's
    /// list survives updates); any change to those types starts a new file.
    const LAYOUT_ID: u64 = {
        const fn fnv(mut h: u64, b: &[u8]) -> u64 {
            let mut i = 0;
            while i < b.len() {
                h = (h ^ b[i] as u64).wrapping_mul(0x100_0000_01b3);
                i += 1;
            }
            h
        }
        let h = fnv(0xcbf2_9ce4_8422_2325, include_str!("shader.rs").as_bytes());
        fnv(h, include_str!("state.rs").as_bytes())
    };

    fn checksum(b: &[u8]) -> u32 {
        b.iter().fold(0x811c9dc5u32, |h, &x| (h ^ x as u32).wrapping_mul(0x01000193))
    }

    /// Append one newly created pipeline's config (a record: the config bytes, then their FNV-1a).
    pub fn record(pc: &PipelineConfig) {
        if WARMING.with(|w| w.get()) {
            return;
        }
        let mut g = FILE.lock().unwrap();
        if g.is_none() {
            let Some(p) = path() else { return };
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            *g = std::fs::OpenOptions::new().create(true).append(true).open(p).ok();
        }
        if let Some(f) = g.as_mut() {
            // SAFETY: PipelineConfig is plain data (no pointers); the bytes are only read back by a binary with the same layout (LAYOUT_ID).
            let b = unsafe { std::slice::from_raw_parts(pc as *const PipelineConfig as *const u8, SZ) };
            let mut rec = b.to_vec();
            rec.extend_from_slice(&checksum(b).to_le_bytes());
            let _ = f.write_all(&rec);
        }
    }

    /// How many records the list holds (0 when there is none or the warm list is off).
    pub fn record_count() -> usize {
        path().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len() as usize / (SZ + 4))
    }

    /// The configs recorded by earlier runs of this exe (records whose checksum fails are skipped).
    pub fn load() -> Vec<PipelineConfig> {
        let Some(p) = path() else { return Vec::new() };
        let Ok(data) = std::fs::read(&p) else { return Vec::new() };
        let mut out = Vec::new();
        for rec in data.chunks_exact(SZ + 4) {
            let (b, c) = rec.split_at(SZ);
            if checksum(b).to_le_bytes() != c {
                continue;
            }
            let mut v = std::mem::MaybeUninit::<PipelineConfig>::uninit();
            // SAFETY: the bytes are a PipelineConfig a binary with the same repr(C) layout wrote (LAYOUT_ID in the file name, checksum).
            unsafe {
                std::ptr::copy_nonoverlapping(b.as_ptr(), v.as_mut_ptr() as *mut u8, SZ);
                out.push(v.assume_init());
            }
        }
        out
    }
}

/// A GPU buffer reused across frames (grown to the next power of two when a frame needs more).
struct GpuBuf {
    buf: wgpu::Buffer,
    cap: u64,
}

/// Identity of a prepared draw list: its allocation and length, plus two allocations inside it (a freed list's
/// address can be reused by the next frame's list of the same length; its draws' own buffers make that collision
/// practically impossible).
fn frame_key(draws: &[DrawCmd]) -> (usize, usize, usize, usize) {
    (draws.as_ptr() as usize, draws.len(), draws.first().map_or(0, |d| d.uniform.as_ptr() as usize), draws.last().map_or(0, |d| d.verts.as_ptr() as usize))
}

#[derive(Default)]
struct FrameCache {
    /// The draw list this slot holds ([`frame_key`]); the default: nothing prepared.
    key: (usize, usize, usize, usize),
    draws: Vec<PreparedDraw>,
    vbuf: Vec<u8>,
    abuf: Vec<u8>,
    ibuf: Vec<u8>,
    /// Bytes of uniform blocks of the prepared frame (the `gu` upload size).
    ubytes: u64,
    /// One block's scratch for a `fill` callback (it reads / writes plain memory, not the upload staging).
    uscratch: Vec<u8>,
    arr_max: FxMap<usize, usize>,
    arr_off: FxMap<usize, u32>,
    gv: Option<GpuBuf>,
    ga: Option<GpuBuf>,
    gi: Option<GpuBuf>,
    gu: Option<GpuBuf>,
    storage_bg: Option<wgpu::BindGroup>,
    fx_binding: Option<wgpu::Buffer>,
    uniform_bg: Option<(wgpu::BindGroup, u64)>,
    max_uniform: u64,
    /// No push constants ([`imm_ubo`]): the draws' immediate blocks, one 256-byte slot per change, its GPU copy and
    /// group 3 over it.
    ibuf_imm: Vec<u8>,
    gimm: Option<GpuBuf>,
    imm_bg: Option<wgpu::BindGroup>,
    /// The previous draw's pipeline config and its pipeline (consecutive draws mostly share one).
    last_pipe: Vec<(std::sync::Arc<crate::shader::PipelineConfig>, Option<wgpu::RenderPipeline>)>,
}

/// Pipeline configs [`Renderer::prepare`] remembers across draws (and frames) before asking the pipeline cache.
const RECENT_PIPES: usize = 8;

/// `a == b` (both from `populate_pipeline_config`): [`crate::shader::same_config`], which compares only the TEV stages
/// in use.
fn same_config(a: &crate::shader::PipelineConfig, b: &crate::shader::PipelineConfig) -> bool {
    crate::shader::same_config(a, b)
}

/// Make `slot` hold at least `size` bytes; true when the buffer was (re)created.
fn ensure_buf(device: &wgpu::Device, slot: &mut Option<GpuBuf>, size: u64, usage: wgpu::BufferUsages, label: &str) -> bool {
    if slot.as_ref().is_some_and(|b| b.cap >= size) {
        return false;
    }
    let cap = size.next_power_of_two().max(4096);
    let buf = device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: cap, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    *slot = Some(GpuBuf { buf, cap });
    true
}

/// `MELEE_GX_PROF`: print per-frame renderer timings.
fn prof() -> bool {
    static PROF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PROF.get_or_init(|| std::env::var_os("MELEE_GX_PROF").is_some())
}


fn fnv(d: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &b in d {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

impl Renderer {
    /// A headless renderer with a `width` x `height` target. Vulkan only; WGPU_BACKEND
    /// (e.g. `dx12`) overrides as in wgpu (tests and comparisons only).
    pub fn new(width: u32, height: u32) -> Result<Self, String> {
        Self::with_instance(&Self::instance(), None, width, height)
    }

    /// Largest internal scale (`MELEE_RENDER_SCALE`); the target is further capped by the device's texture limit.
    pub const MAX_SCALE: u32 = 8;

    /// `MELEE_RENDER_SCALE` (1..=8), when set to a number (`auto` or unset: follow the window).
    pub fn env_scale() -> Option<u32> {
        crate::run_setting("RENDER_SCALE").and_then(|v| v.trim().parse::<u32>().ok()).filter(|&s| s > 0).map(|s| s.clamp(1, Self::MAX_SCALE))
    }

    /// `MELEE_MSAA`: 1, 2, 4 or 8, an optional trailing `x`; other counts round down to one of them. Default 1 (off).
    pub fn env_msaa() -> u32 {
        let n = crate::run_setting("MSAA").and_then(|v| v.trim().trim_end_matches(['x', 'X']).parse::<u32>().ok()).unwrap_or(1);
        match n {
            0 | 1 => 1,
            2 | 3 => 2,
            4..=7 => 4,
            _ => 8,
        }
    }

    /// `MELEE_ANISOTROPY` (1, 2, 4, 8 or 16, an optional trailing `x`; other values round down to one of them), default 1
    /// (off: the headless tests and tools keep their pixels; `melee play` always names one, display.rs).
    pub fn env_aniso() -> u32 {
        let n = crate::run_setting("ANISOTROPY").and_then(|v| v.trim().trim_end_matches(['x', 'X']).parse::<u32>().ok()).unwrap_or(1);
        clamp_aniso(n, 16)
    }

    /// Change the anisotropic filtering (clamped to the device's): the cached samplers and texture bind groups are
    /// dropped, so every texture takes it from the next prepared frame. Returns the count now in effect.
    pub fn set_anisotropy(&mut self, want: u32) -> u32 {
        let n = clamp_aniso(want, self.aniso_max);
        if n != self.aniso {
            self.aniso = n;
            self.samplers.clear();
            self.tex_bgs.clear();
        }
        n
    }

    /// The internal scale that renders a 640x480 EFB at (at least) a `w` x `h` window's native resolution.
    pub fn scale_for_window(w: u32, h: u32) -> u32 {
        Self::scale_for_window_aspect(w, h, 4.0 / 3.0)
    }

    /// [`Renderer::scale_for_window`] for a target of content aspect `aspect` (480 logical lines, `480 * aspect` wide).
    pub fn scale_for_window_aspect(w: u32, h: u32, aspect: f32) -> u32 {
        let lw = (480.0 * aspect.max(0.1)).round().max(1.0) as u32;
        let auto = (w.div_ceil(lw)).max(h.div_ceil(480)).clamp(1, 4);
        if LOWSPEC.load(std::sync::atomic::Ordering::Relaxed) {
            return lowspec_scale(auto, w, h, lw);
        }
        auto
    }

    /// Target size in pixels for a logical `base` EFB at `scale` and content aspect `aspect`: `base.1 * scale` lines and
    /// `round(lines * aspect)` columns (exactly `base.0 * scale` at the base's own aspect), shrunk to fit `max` (the
    /// device's 2D texture limit).
    pub fn target_size(base: (u32, u32), scale: u32, aspect: f32, max: u32) -> (u32, u32) {
        let h = base.1 * scale;
        let native = base.0 as f32 / base.1.max(1) as f32;
        let w = if (aspect - native).abs() < 1e-6 { base.0 * scale } else { (h as f64 * aspect as f64).round() as u32 };
        if w <= max && h <= max {
            return (w.max(1), h);
        }
        let k = (max as f64 / w as f64).min(max as f64 / h as f64);
        (((w as f64 * k).floor() as u32).max(1), ((h as f64 * k).floor() as u32).max(1))
    }

    /// Change the internal resolution multiplier: recreates the colour / depth targets (contents are lost).
    pub fn set_scale(&mut self, scale: u32) {
        self.set_target(scale, self.aspect);
    }

    /// Change the scale and the content aspect (widescreen): recreates the targets when either changed. Returns
    /// true when they were recreated (their contents are lost).
    pub fn set_target(&mut self, scale: u32, aspect: f32) -> bool {
        let scale = scale.clamp(1, Self::MAX_SCALE);
        let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 4.0 / 3.0 };
        if scale == self.scale && aspect.to_bits() == self.aspect.to_bits() {
            return false;
        }
        let (w, h) = Self::target_size(self.base, scale, aspect, self.device.limits().max_texture_dimension_2d);
        // The targets being replaced are kept as the spare: a match's entry switches 4:3 -> 16:9 and its exit back, and
        // making the new targets anew (and freeing the old) landed in the match's setup frame. Presentation only.
        let (color, depth, msaa) = match self.spare_targets.take() {
            Some(((sw, sh, sn), t)) if (sw, sh, sn) == (w, h, self.samples) => t,
            _ => make_targets(&self.device, w, h, self.samples),
        };
        let old = (std::mem::replace(&mut self.color, color), std::mem::replace(&mut self.depth, depth), std::mem::replace(&mut self.msaa, msaa));
        self.spare_targets = Some(((self.width, self.height, self.samples), old));
        self.width = w;
        self.height = h;
        self.scale = scale;
        self.aspect = aspect;
        EFB_SCALE.store(h / self.base.1.max(1), std::sync::atomic::Ordering::Relaxed);
        true
    }

    /// Make the EFB targets for `scale` / `aspect` ahead as the spare, so the [`Renderer::set_target`] switching to
    /// them only swaps (no-op when they are current or already the spare).
    pub fn prewarm_target(&mut self, scale: u32, aspect: f32) {
        let scale = scale.clamp(1, Self::MAX_SCALE);
        let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 4.0 / 3.0 };
        let (w, h) = Self::target_size(self.base, scale, aspect, self.device.limits().max_texture_dimension_2d);
        let k = (w, h, self.samples);
        if (self.width, self.height) == (w, h) || self.spare_targets.as_ref().is_some_and(|s| s.0 == k) {
            return;
        }
        self.spare_targets = Some((k, make_targets(&self.device, w, h, self.samples)));
    }

    /// The wgpu instance [`Renderer::new`] uses (Vulkan; WGPU_BACKEND, then MELEE_GX_BACKEND, e.g. `gl` or `dx12`,
    /// overrides).
    pub fn instance() -> wgpu::Instance {
        let backends = wgpu::Backends::from_env()
            .or_else(|| std::env::var("MELEE_GX_BACKEND").ok().map(|v| wgpu::Backends::from_comma_list(&v)))
            .unwrap_or(wgpu::Backends::VULKAN);
        wgpu::Instance::new(&wgpu::InstanceDescriptor { backends, ..Default::default() })
    }

    /// A renderer on `instance` whose adapter can present to `surface` (when given). The EFB
    /// stays an offscreen `width` x `height` target; [`Renderer::blit_to`] scales it out.
    pub fn with_instance(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let scale = Self::env_scale().unwrap_or(1);
        let base = (width, height);
        let aspect = width as f32 / height.max(1) as f32;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: surface,
        }))
        .map_err(|e| format!("no adapter: {e}"))?;
        let adapter_info = adapter.get_info();
        let lowspec = lowspec_from_env(adapter_info.device_type, &adapter_info.name);
        LOWSPEC.store(lowspec, std::sync::atomic::Ordering::Relaxed);
        LOWSPEC_CAP.store(lowspec_cap(&adapter_info.name), std::sync::atomic::Ordering::Relaxed);
        let ubo = !adapter.features().contains(wgpu::Features::PUSH_CONSTANTS) || std::env::var("MELEE_GX_NO_PUSH_CONSTANTS").is_ok_and(|v| v == "1");
        IMM_UBO.store(ubo, std::sync::atomic::Ordering::Relaxed);
        if ubo {
            eprintln!("gx: no push constants on {} ({:?}): immediates go through a uniform buffer", adapter_info.name, adapter_info.backend);
        }
        let push = if ubo { wgpu::Features::empty() } else { wgpu::Features::PUSH_CONSTANTS };
        let limits = wgpu::Limits { max_push_constant_size: if ubo { 0 } else { IMMEDIATE_SIZE }, ..wgpu::Limits::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("melee_gx"),
            // the adapter's own format features (MSAA counts past WebGPU's guaranteed 1 / 4) when it has them
            required_features: push
                | (adapter.features() & (wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES | wgpu::Features::PIPELINE_CACHE))
                // MELEE_GX_GPUTIME (benchmarks): the frame's GPU time (gputime.rs)
                | (adapter.features() & if crate::gputime::on() { wgpu::Features::TIMESTAMP_QUERY } else { wgpu::Features::empty() }),
            required_limits: limits,
            // Performance (the default) has gpu-alloc start every memory type's free list at a 128 MB chunk: on
            // Vulkan the host-visible one (uniform and vertex uploads, ~1.3 MB a frame) is a 128 MB block of system
            // RAM with ~5 MB in use, plus 32 MB ones. MemoryUsage starts at 8 MB chunks (up to 64 MB).
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| format!("request_device: {e}"))?;
        let gpu = install_error_handling(&device);
        // MSAA: the largest count not above the request that every EFB attachment format supports on this device
        // (without TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES the device validates against WebGPU's guaranteed counts,
        // not the adapter's: an adapter-reported 8x then fails texture creation, "Sample count 8 is not supported").
        // silhouette mode: no MSAA (a resolved edge pixel would be a blend of the key and a fighter colour)
        let want = if crate::silhouette::Silhouette::on() { 1 } else { Self::env_msaa() };
        let mask = supported_msaa_mask(&adapter, device.features());
        SUPPORTED_MSAA.store(mask, std::sync::atomic::Ordering::Relaxed);
        let samples = clamp_msaa(want, mask);
        if samples != want {
            eprintln!("gx: MSAA {want}x not supported by {} for the EFB formats ({COLOR_FORMAT:?} / {DEPTH_FORMAT:?}): using {samples}x", adapter_info.name);
        }
        // low-spec: filtering stays off unless the player asked for it (MELEE_ANISO_EXPLICIT, the double-click start's)
        let device_aniso = adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::ANISOTROPIC_FILTERING);
        let aniso_max = aniso_limit(device_aniso, lowspec, std::env::var_os("MELEE_ANISO_EXPLICIT").is_some());
        SUPPORTED_ANISO.store(aniso_max, std::sync::atomic::Ordering::Relaxed);
        let aniso = clamp_aniso(Self::env_aniso(), aniso_max);
        let (width, height) = Self::target_size(base, scale, aspect, device.limits().max_texture_dimension_2d);
        EFB_SCALE.store(height / base.1.max(1), std::sync::atomic::Ordering::Relaxed);
        let (color, depth, msaa) = make_targets(&device, width, height, samples);
        let vs_fs = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let storage = |b| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: vs_fs,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let bgl_storage = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GX storage"),
            entries: &[storage(0), storage(1), storage(2)],
        });
        use wgpu::util::DeviceExt;
        let fx_ops_gen = crate::own_fx::cards::generation();
        let fx_ops = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Workshop instructions"),
            contents: &crate::own_fx::cards::buffer(),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let bgl_uniform = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GX uniform"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: vs_fs,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let mut tex_entries = Vec::new();
        for i in 0..MAX_TEXTURES as u32 {
            tex_entries.push(wgpu::BindGroupLayoutEntry {
                binding: i * 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            });
            tex_entries.push(wgpu::BindGroupLayoutEntry {
                binding: i * 2 + 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            });
        }
        let bgl_textures = device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("GX textures"), entries: &tex_entries });
        let bgl_imm = ubo.then(|| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("GX immediates"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: vs_fs,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: std::num::NonZeroU64::new(IMMEDIATE_SIZE as u64),
                    },
                    count: None,
                }],
            })
        });
        let layout = match bgl_imm.as_ref() {
            Some(bi) => device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("GX pipeline layout"),
                bind_group_layouts: &[&bgl_storage, &bgl_uniform, &bgl_textures, bi],
                push_constant_ranges: &[],
            }),
            None => device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("GX pipeline layout"),
                bind_group_layouts: &[&bgl_storage, &bgl_uniform, &bgl_textures],
                push_constant_ranges: &[wgpu::PushConstantRange { stages: vs_fs, range: 0..IMMEDIATE_SIZE }],
            }),
        };
        let empty = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Empty texture"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let empty_view = empty.create_view(&Default::default());
        let empty_sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());
        let (cache, cache_path) = warmlist::open_driver_cache(&device, &adapter_info);
        let pipes = std::sync::Arc::new(PipeFactory { device: device.clone(), layout: layout.clone(), samples, pipelines: Default::default(), wgsl_hashes: Default::default(), warm_keys: Default::default(), asyncq: Default::default(), pending: Default::default(), cache, cache_path, unsaved: Default::default(), recycle: Default::default(), sil_pipelines: Default::default(), modules: Default::default() });
        // compile every pipeline earlier runs needed, off the frame path, while the game boots
        pipes.start_warm();
        let mut r = Self {
            adapter,
            last_fill_us: 0,
            device,
            queue,
            gpu,
            adapter_info,
            width,
            height,
            scale,
            aspect,
            present_aspect: PresentAspect::from_env(),
            samples,
            aniso,
            aniso_max,
            base,
            color,
            depth,
            msaa,
            bgl_storage,
            fx_ops,
            fx_ops_gen,
            match_fx: None,
            bgl_uniform,
            bgl_textures,
            bgl_imm,
            layout,
            pipes,
            tex_bgs: FxMap::default(),
            samplers: FxMap::default(),
            textures: FxMap::default(),
            tex_alias: FxMap::default(),
            tex_bytes: 0,
            tex_ready: FxMap::default(),
            tex_run: Vec::new(),
            spare_targets: None,
            ovr_gen: crate::tex_override::generation(),
            prepared: 0,
            packed: None,
            empty_view,
            empty_sampler,
            shader_errors: Vec::new(),
            blit: HashMap::new(),
            blit_sampler: None,
            overlay_pipes: HashMap::new(),
            overlay_vbuf: None,
            overlay_held: (Vec::new(), 0, 0),
            frames: Default::default(),
            fc: 0,
            pinned: (0, 0, 0, 0),
            efb_copies: FxMap::default(),
            copy_pipe: None,
            zcopy_pipe: None,
            ui: None,
            ui_build: None,
            fx: None,
            fx_build: None,
            fx_intensity: 1.0,
            fx_widen: 1.0,
            ui_tilt: [0.0; 2],
            fx_phase: None,
            gputime: None,
        };
        r.gputime = crate::gputime::GpuTimer::new(&r.device, &r.queue);
        // The EFB copy pipelines are built here, at boot, not at their first use: the first copy comes a few ticks
        // into the first fight, and building them there (shader + pipeline creation) took 18-27 ms of that frame's
        // draw (Windows, Vulkan).
        let t = std::time::Instant::now();
        r.copy_pipeline();
        if prof() {
            eprintln!("gxprof EFB copy pipelines built at boot in {:?}", t.elapsed());
        }
        Ok(r)
    }

    /// A fatal GPU error (device lost, out of video memory, an unexpected wgpu error): the caller should stop
    /// with this message. Once set, frames are no longer prepared or drawn.
    pub fn gpu_fault(&self) -> Option<String> {
        self.gpu.fault.lock().unwrap().clone()
    }

    fn pipeline(&mut self, d: &DrawCmd) -> Option<wgpu::RenderPipeline> {
        match self.pipes.get_or_queue_arc(&d.config) {
            Ok(p) => p,
            Err(e) => {
                self.shader_errors.push(e);
                None
            }
        }
    }

    /// The pipeline cache, for [`crate::api::Gx::set_pipe_factory`]: the decode thread creates a frame's new pipelines
    /// before it hands the frame over, so the main thread's prepare finds them made.
    pub fn pipe_factory(&self) -> std::sync::Arc<PipeFactory> {
        self.pipes.clone()
    }

    /// The content key of `d`'s texture `map` (through the address alias; the bytes are hashed on a miss), or None
    /// without data.
    fn tex_key(&mut self, d: &DrawCmd, map: usize) -> Option<TexKey> {
        let o = &d.textures[map];
        let data = o.data.as_ref()?;
        let fmt = o.format();
        let pal = matches!(fmt, GX_TF_C4 | GX_TF_C8 | GX_TF_C14X2);
        let tl = if pal { d.tluts.get(o.tlut as usize) } else { None };
        let tld = tl.and_then(|t| t.data.as_ref());
        let (tfmt, tn) = match (tl, tld) {
            (Some(t), Some(_)) => (t.format, t.num_entries),
            _ => (0, 0),
        };
        let (w, h, mips) = (o.width(), o.height(), o.mip_count());
        let addr = TexAddr {
            ptr: data.as_ptr() as usize,
            len: data.len(),
            w,
            h,
            fmt,
            mips,
            tlut: tld.map_or((0, 0, 0, 0), |td| (td.as_ptr() as usize, td.len(), tfmt, tn)),
        };
        let now = self.prepared;
        if let Some(a) = self.tex_alias.get_mut(&addr) {
            a.used = now;
            return Some(a.key);
        }
        let mut hash = [0x243f_6a88_85a3_08d3, 0x1319_8a2e_0370_7344];
        content_hash(data, &mut hash);
        if let Some(td) = tld {
            hash[0] ^= 0x9e37_79b9_7f4a_7c15;
            content_hash(td, &mut hash);
        }
        let key = TexKey { hash, len: data.len(), w, h, fmt, mips, tlut: (tld.map_or(0, |t| t.len()), tfmt, tn) };
        self.tex_alias.insert(addr, TexAlias { key, _data: data.clone(), _tlut: tld.cloned(), used: now });
        Some(key)
    }

    /// The cache key `texture_view` would use for `map`, if the texture is already decoded.
    fn cached_tex_key(&mut self, d: &DrawCmd, map: usize) -> Option<TexKey> {
        let key = self.tex_key(d, map)?;
        let e = self.textures.get(&key)?;
        e.used.set(self.prepared);
        e.pin.set(false);
        Some(key)
    }

    /// The EFB copy `o` samples: its image address is a copy destination of the same size.
    fn copy_view(&self, o: &TexObj) -> Option<wgpu::TextureView> {
        if o.guest == 0 {
            return None;
        }
        let t = self.efb_copies.get(&o.guest)?;
        (t.dst_w == o.width() && t.dst_h == o.height()).then(|| t.view.clone())
    }

    fn ensure_copy_target(&mut self, c: &crate::draw::EfbCopy) {
        let now = self.prepared;
        if let Some(t) = self.efb_copies.get_mut(&c.dest) {
            if t.dst_w == c.dst_w && t.dst_h == c.dst_h && t.scale == self.scale {
                t.copied = now;
                return;
            }
        }
        if c.dst_w == 0 || c.dst_h == 0 {
            return;
        }
        let (w, h) = ((c.dst_w * self.scale).min(8192), (c.dst_h * self.scale).min(8192));
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("GX EFB copy"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        // cached bind groups may hold the replaced target's view
        self.tex_bgs.clear();
        self.efb_copies.insert(c.dest, CopyTarget { _tex: tex, view, dst_w: c.dst_w, dst_h: c.dst_h, scale: self.scale, copied: now });
    }

    fn copy_pipeline(&mut self) {
        if self.copy_pipe.is_some() {
            return;
        }
        let d = &self.device;
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("GX EFB copy"), source: wgpu::ShaderSource::Wgsl(copy_wgsl(COPY_WGSL, 2).into()) });
        let bgl = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GX EFB copy"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ]
            .into_iter()
            .chain(imm_ubo().then(|| copy_param_entry(2)))
            .collect::<Vec<_>>(),
        });
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("GX EFB copy"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: if imm_ubo() { &[] } else { &[wgpu::PushConstantRange { stages: wgpu::ShaderStages::FRAGMENT, range: 0..32 }] },
        });
        let pipe = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("GX EFB copy"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let smp = d.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("GX EFB copy"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        self.copy_pipe = Some((pipe, bgl, smp));
        // with MSAA the depth target is multisampled: the copy reads sample 0 (textureLoad's last argument)
        let ms = self.samples > 1;
        let src = copy_wgsl(&if ms { ZCOPY_WGSL.replace("texture_depth_2d", "texture_depth_multisampled_2d") } else { ZCOPY_WGSL.to_string() }, 1);
        // Built under `guarded`: a backend that cannot read a depth texture this way (GL: "textureLoad from depth
        // textures is not supported in GLSL") would otherwise raise an uncaptured error, i.e. a GPU fault that stops
        // every later frame. Without it a Z-format copy is skipped (logged once).
        let (made, errs) = guarded(|| {
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("GX EFB depth copy"), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let bgl = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GX EFB depth copy"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: ms },
                count: None,
            }]
            .into_iter()
            .chain(imm_ubo().then(|| copy_param_entry(1)))
            .collect::<Vec<_>>(),
        });
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("GX EFB depth copy"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: if imm_ubo() { &[] } else { &[wgpu::PushConstantRange { stages: wgpu::ShaderStages::FRAGMENT, range: 0..32 }] },
        });
        let pipe = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("GX EFB depth copy"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        (pipe, bgl)
        });
        if errs.is_empty() {
            self.zcopy_pipe = Some(made);
        } else {
            eprintln!("gx: EFB depth copies off on {:?}: {}", self.adapter_info.backend, errs[0]);
        }
    }

    /// A frame that brings many new textures at once (a match's first frame, a stage switch, a wave's new fighter, a
    /// big custom map: 50-67 textures / 15-18 MB on the SSE maps, 12-14 ms converted one after the other inside that
    /// one present) has them converted here first, on several threads: the conversion (GX tiles, CMPR, palettes to
    /// RGBA8) is nearly all of a new texture's cost and each one is independent. `texture_view` then finds its texture
    /// in `tex_ready` and only creates and uploads it. Same bytes, same cache keys, same order of GPU calls; a frame
    /// with few or small new textures converts them in place as before.
    fn convert_ahead(&mut self, draws: &[DrawCmd], pre: Option<&[u32]>) {
        self.tex_ready.clear();
        self.tex_run.clear();
        if crate::tex_override::active() {
            return; // a registered override replaces a texture by its key's bytes: left to the one path that looks it up
        }
        struct Job<'a> {
            key: TexKey,
            fmt: u32,
            w: u32,
            h: u32,
            mips: u32,
            data: &'a [u8],
            tlut: Option<(u32, u16, &'a [u8])>,
        }
        let t0 = melee_core::frameprof::on().then(std::time::Instant::now);
        let mut jobs: Vec<Job<'_>> = Vec::new();
        let mut bytes = 0usize;
        let mut prev: Option<usize> = None;
        let mut run = 0u32;
        self.tex_run.reserve(draws.len());
        for (di, d) in draws.iter().enumerate() {
            let same = match pre {
                Some(r) => prev.is_some_and(|j| r[j] == r[di]),
                None => prev.is_some_and(|j| same_textures(&draws[j], d)),
            };
            if same {
                self.tex_run.push(run);
                continue;
            }
            if prev.is_some() {
                run += 1;
            }
            self.tex_run.push(run);
            prev = Some(di);
            for i in 0..MAX_TEXTURES {
                if d.info.sampled_textures & (1 << i) == 0 && d.info.sampled_ind_textures & (1 << i) == 0 {
                    continue;
                }
                let o = &d.textures[i];
                if o.width() == 0 || o.height() == 0 || self.copy_view(o).is_some() {
                    continue;
                }
                let Some(data) = o.data.as_ref() else { continue };
                let fmt = o.format();
                let tlut = if matches!(fmt, GX_TF_C4 | GX_TF_C8 | GX_TF_C14X2) {
                    let Some(t) = d.tluts.get(o.tlut as usize) else { continue };
                    let Some(td) = t.data.as_deref() else { continue };
                    Some((t.format, t.num_entries, td))
                } else {
                    None
                };
                let Some(key) = self.tex_key(d, i) else { continue };
                if self.textures.contains_key(&key) || jobs.iter().any(|j| j.key == key) {
                    continue;
                }
                bytes += data.len();
                jobs.push(Job { key, fmt, w: o.width(), h: o.height(), mips: o.mip_count(), data: &data[..], tlut });
            }
        }
        // worth the threads only for a real burst
        if jobs.len() < 6 || bytes < 256 << 10 {
            return;
        }
        let n = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).clamp(2, 6).min(jobs.len());
        let next = std::sync::atomic::AtomicUsize::new(0);
        let out: Vec<std::sync::Mutex<Option<texture::Converted>>> = (0..jobs.len()).map(|_| std::sync::Mutex::new(None)).collect();
        let work = || loop {
            let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(j) = jobs.get(k) else { break };
            let c = match j.tlut {
                Some((tf, tn, td)) => texture::convert_texture_palette(j.fmt, j.w, j.h, j.mips, j.data, tf, tn, td),
                None => texture::convert_texture(j.fmt, j.w, j.h, j.mips, j.data),
            };
            *out[k].lock().unwrap() = Some(c);
        };
        std::thread::scope(|s| {
            for _ in 1..n {
                s.spawn(work);
            }
            work();
        });
        for (j, c) in jobs.iter().zip(out) {
            if let Some(c) = c.into_inner().unwrap() {
                self.tex_ready.insert(j.key, c);
            }
        }
        if let Some(t) = t0 {
            melee_core::frameprof::add(melee_core::frameprof::C::TexNs, t.elapsed().as_nanos() as u64);
        }
    }

    /// `tex_key` for a texture object outside a draw (no palette): the same key its draw will compute.
    fn tex_key_obj(&mut self, o: &TexObj) -> Option<TexKey> {
        let data = o.data.as_ref()?;
        let fmt = o.format();
        if matches!(fmt, GX_TF_C4 | GX_TF_C8 | GX_TF_C14X2) {
            return None;
        }
        let (w, h, mips) = (o.width(), o.height(), o.mip_count());
        let addr = TexAddr { ptr: data.as_ptr() as usize, len: data.len(), w, h, fmt, mips, tlut: (0, 0, 0, 0) };
        let now = self.prepared;
        if let Some(a) = self.tex_alias.get_mut(&addr) {
            a.used = now;
            return Some(a.key);
        }
        let mut hash = [0x243f_6a88_85a3_08d3, 0x1319_8a2e_0370_7344];
        content_hash(data, &mut hash);
        let key = TexKey { hash, len: data.len(), w, h, fmt, mips, tlut: (0, 0, 0) };
        self.tex_alias.insert(addr, TexAlias { key, _data: data.clone(), _tlut: None, used: now });
        Some(key)
    }

    /// Upload queued [`preload`] textures for at most `PRELOAD_MS` this frame (converted ahead on the worker thread),
    /// pinned until their first draw.
    fn preload_some(&mut self) {
        if preload::UNPIN.swap(false, std::sync::atomic::Ordering::Relaxed) {
            for e in self.textures.values() {
                e.pin.set(false);
            }
        }
        if preload::Q.lock().unwrap().is_empty() && preload::READY.lock().unwrap().is_empty() {
            return;
        }
        preload::start_worker();
        // a frame that already converts a burst of its own new textures uploads no preloads
        if !self.tex_ready.is_empty() {
            return;
        }
        let t0 = std::time::Instant::now();
        // the uploads only (converted on the worker): at most ~2 MB of RGBA8 or PRELOAD_MS a frame, checked before each
        let mut up = 0usize;
        loop {
            if up >= 2 << 20 || t0.elapsed().as_secs_f64() * 1e3 > PRELOAD_MS {
                break;
            }
            let Some((o, c)) = preload::READY.lock().unwrap().pop_front() else { break };
            let o = &o;
            let Some(key) = self.tex_key_obj(o) else { continue };
            let key = &key;
            if self.textures.contains_key(key) {
                continue;
            }
            up += c.data.len();
            let (w, h, mips) = (o.width(), o.height(), o.mip_count());
            let desc = wgpu::TextureDescriptor {
                label: Some("GX texture (preloaded)"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: mips,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            };
            let (tex, errs) = guarded(|| self.device.create_texture(&desc));
            if !errs.is_empty() {
                continue; // left to its draw, which handles a full video memory
            }
            let (mut mw, mut mh, mut off, mut bytes) = (w, h, 0usize, 0u64);
            for mip in 0..mips {
                let n = (mw * mh * 4) as usize;
                if off + n > c.data.len() {
                    break;
                }
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: mip, origin: wgpu::Origin3d::ZERO, aspect: Default::default() },
                    &c.data[off..off + n],
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(mw * 4), rows_per_image: Some(mh) },
                    wgpu::Extent3d { width: mw, height: mh, depth_or_array_layers: 1 },
                );
                off += n;
                bytes += n as u64;
                mw = (mw >> 1).max(1);
                mh = (mh >> 1).max(1);
            }
            let view = tex.create_view(&Default::default());
            self.tex_bytes += bytes;
            if tex_log() {
                eprintln!("gx tex: preloaded {:016x} len {} {}x{} fmt {} mips {} (frame {})", key.hash[0], key.len, key.w, key.h, key.fmt, key.mips, self.prepared);
            }
            self.textures.insert(*key, TexEntry { _tex: tex, view, bytes, used: std::cell::Cell::new(self.prepared), pin: std::cell::Cell::new(true) });
        }
        if melee_core::frameprof::on() {
            melee_core::frameprof::add(melee_core::frameprof::C::TexNs, t0.elapsed().as_nanos() as u64);
        }
    }

    fn texture_view(&mut self, d: &DrawCmd, map: usize) -> Option<wgpu::TextureView> {
        let o = &d.textures[map];
        let data = o.data.as_ref()?;
        let fmt = o.format();
        let (w, h, mips) = (o.width(), o.height(), o.mip_count());
        let pal = matches!(fmt, GX_TF_C4 | GX_TF_C8 | GX_TF_C14X2);
        let tl = if pal { d.tluts.get(o.tlut as usize) } else { None };
        let tlut_data = tl.and_then(|t| t.data.clone());
        let key = self.tex_key(d, map)?;
        if let Some(e) = self.textures.get(&key) {
            e.used.set(self.prepared);
            e.pin.set(false);
            return Some(e.view.clone());
        }
        if w == 0 || h == 0 {
            return None;
        }
        let ztex = melee_core::tracy::zone("texture decode + upload");
        let prof = melee_core::frameprof::on().then(std::time::Instant::now);
        // a registered override (cosmetics: a skin's portrait / stock icon) is uploaded instead, at its own size
        let ovr = if crate::tex_override::active() {
            let tl = if pal { tlut_data.as_deref().zip(d.tluts.get(o.tlut as usize)).map(|(t, s)| &t[..(s.num_entries as usize * 2).min(t.len())]) } else { None };
            crate::tex_override::lookup(&crate::tex_override::key(fmt, w, h, data, tl))
        } else {
            None
        };
        let (w, h, mips) = ovr.as_ref().map_or((w, h, mips), |p| (p.w, p.h, 1));
        let conv_data;
        let conv: &[u8] = if let Some(p) = ovr.as_ref() {
            &p.rgba
        } else {
            conv_data = if let Some(c) = self.tex_ready.remove(&key) {
                c // converted ahead (convert_ahead), from the same bytes
            } else if matches!(fmt, GX_TF_C4 | GX_TF_C8 | GX_TF_C14X2) {
                // a TLUT slot past the table (a file's texture names one) draws without its texture
                let t = d.tluts.get(o.tlut as usize)?;
                texture::convert_texture_palette(fmt, w, h, mips, data, t.format, t.num_entries, t.data.as_deref()?)
            } else {
                texture::convert_texture(fmt, w, h, mips, data)
            };
            &conv_data.data
        };
        let desc = wgpu::TextureDescriptor {
            label: Some("GX texture"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        };
        // Out of video memory: drop every cached texture (re-decoded on use) and try once more; a texture that
        // still fails is drawn as the empty one, and an error that is not memory is a fault.
        let (mut tex, mut errs) = guarded(|| self.device.create_texture(&desc));
        if !errs.is_empty() && errs.iter().all(|e| matches!(e, wgpu::Error::OutOfMemory { .. })) {
            eprintln!("gx: out of video memory creating a {w}x{h} texture ({} cached): evicting the texture cache", self.textures.len());
            self.tex_bgs.clear();
            self.textures.clear();
            self.tex_bytes = 0;
            (tex, errs) = guarded(|| self.device.create_texture(&desc));
            if errs.iter().all(|e| matches!(e, wgpu::Error::OutOfMemory { .. })) && !errs.is_empty() {
                eprintln!("gx: out of video memory again: drawing it untextured");
                return None;
            }
        }
        if let Some(e) = errs.first() {
            self.gpu.set_fault(format!("create_texture {w}x{h} mips {mips}: {e}"));
            return None;
        }
        let (mut mw, mut mh) = (w, h);
        let mut off = 0usize;
        for mip in 0..mips {
            let n = (mw * mh * 4) as usize;
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: mip, origin: wgpu::Origin3d::ZERO, aspect: Default::default() },
                &conv[off..off + n],
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(mw * 4), rows_per_image: Some(mh) },
                wgpu::Extent3d { width: mw, height: mh, depth_or_array_layers: 1 },
            );
            off += n;
            mw = (mw >> 1).max(1);
            mh = (mh >> 1).max(1);
        }
        let view = tex.create_view(&Default::default());
        let mut bytes = 0u64;
        let (mut mw, mut mh) = (w as u64, h as u64);
        for _ in 0..mips {
            bytes += mw * mh * 4;
            mw = (mw >> 1).max(1);
            mh = (mh >> 1).max(1);
        }
        self.tex_bytes += bytes;
        ztex.value(bytes);
        ztex.text(|| format!("{w}x{h} mips {mips} {} KB", bytes / 1024));
        if let Some(t) = prof {
            use melee_core::frameprof as fp;
            fp::add(fp::C::Textures, 1);
            fp::add(fp::C::TexBytes, bytes);
            fp::add(fp::C::TexNs, t.elapsed().as_nanos() as u64);
        }
        if tex_log() {
            eprintln!("gx tex: made at draw {:016x} len {} {}x{} fmt {} mips {} (frame {})", key.hash[0], key.len, key.w, key.h, key.fmt, key.mips, self.prepared);
        }
        self.textures.insert(key, TexEntry { _tex: tex, view: view.clone(), bytes, used: std::cell::Cell::new(self.prepared), pin: std::cell::Cell::new(false) });
        Some(view)
    }

    fn sampler(&mut self, o: &TexObj) -> wgpu::Sampler {
        let k = sampler_key(o);
        if let Some(s) = self.samplers.get(&k) {
            return s.clone();
        }
        let (min, mip) = filter_mode(k.min);
        let (mag, _) = filter_mode(k.mag);
        // anisotropy needs every filter linear (wgpu). Bilinear textures take it with a linear mip filter, as D3D's
        // anisotropic filter does (Melee Unlocked's renderer): a mipped one then blends its levels; an unmipped one's
        // LOD clamp is 0..0, so only level 0 is read and nothing else changes. Point-sampled textures stay as they are.
        let linear = min == wgpu::FilterMode::Linear && mag == wgpu::FilterMode::Linear;
        let aniso = if linear { self.aniso as u16 } else { 1 };
        let mip = if aniso > 1 { Some(wgpu::FilterMode::Linear) } else { mip };
        let s = self.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("GX sampler"),
            address_mode_u: address_mode(k.wrap_s),
            address_mode_v: address_mode(k.wrap_t),
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: mag,
            min_filter: min,
            mipmap_filter: mip.unwrap_or(wgpu::FilterMode::Nearest),
            lod_min_clamp: f32::from_bits(k.min_lod),
            lod_max_clamp: f32::from_bits(k.max_lod),
            compare: None,
            anisotropy_clamp: aniso,
            border_color: None,
        });
        self.samplers.insert(k, s.clone());
        s
    }

    /// Clear the target to `state`'s copy-clear colour / depth, draw `draws`, return RGBA8 pixels.
    pub fn render(&mut self, state: &GxState, draws: &[DrawCmd]) -> Vec<u8> {
        self.render_frame(state, draws);
        self.read_color()
    }

    /// [`Renderer::render`] without the readback: clear, draw, submit (the EFB stays on the GPU
    /// for [`Renderer::blit_to`] / [`Renderer::read_color`]).
    pub fn render_frame(&mut self, state: &GxState, draws: &[DrawCmd]) {
        self.prepare(state, draws);
        self.draw_prepared(state, draws, None);
    }

    /// The per-frame work that does not depend on the uniforms: pack and upload every draw's vertices, array
    /// snapshots and indices into the persistent buffers, look up its pipeline and texture bind group. A frame
    /// presented several times (interpolation) is prepared once; [`Renderer::draw_prepared`] then only rewrites
    /// the uniforms and records the pass.
    /// Use `p` when the next [`Renderer::prepare`] gets the draws it was packed from.
    pub fn set_packed(&mut self, p: Packed) {
        self.packed = Some(p);
    }

    /// Keep the prepared `draws` (the presenter's current frame) through prepares of other frames: a skipped frame's
    /// EFB copies, a screenshot's redraw of the previous frame.
    pub fn pin(&mut self, draws: &[DrawCmd]) {
        self.pinned = frame_key(draws);
    }

    /// `draws` is about to be freed: its slot, if any, no longer claims to hold it (its allocations may come back
    /// as another frame's; the key would then describe that frame).
    pub fn forget(&mut self, draws: &[DrawCmd]) {
        let key = frame_key(draws);
        for f in &mut self.frames {
            if f.key == key {
                f.key = Default::default();
            }
        }
        if self.pinned == key {
            self.pinned = Default::default();
        }
    }

    pub fn prepare(&mut self, _state: &GxState, draws: &[DrawCmd]) {
        if self.gpu_fault().is_some() {
            return;
        }
        let t0 = std::time::Instant::now();
        let fkey = frame_key(draws);
        let g = crate::tex_override::generation();
        if g == self.ovr_gen {
            if let Some(i) = self.frames.iter().position(|f| f.key == fkey) {
                // already prepared and untouched since (a screenshot's redraw of the previous frame, a frame drawn
                // again after a skipped frame's copies): its slot is still exactly this frame
                self.fc = i;
                return;
            }
        }
        self.prepared += 1;
        frame_stats(self.prepared, draws);
        if g != self.ovr_gen {
            // the override set changed: decode every texture again (a replaced one back to the game's, or anew)
            self.ovr_gen = g;
            self.tex_bgs.clear();
            self.textures.clear();
            self.tex_alias.clear();
            self.tex_bytes = 0;
        }
        self.evict_textures();
        // the texture runs the decode thread worked out with its packing of exactly these draws
        let pre = match self.packed.as_mut() {
            Some(p) if p.key == (draws.as_ptr() as usize, draws.len()) && p.tex_run.len() == draws.len() => Some(std::mem::take(&mut p.tex_run)),
            _ => None,
        };
        self.convert_ahead(draws, pre.as_deref());
        self.preload_some();
        if self.prepared % 600 == 0 && std::env::var_os("MELEE_GX_CACHE_LOG").is_some() {
            let f = &self.frames[self.fc];
            eprintln!("gx cache: prepared {} textures {} tex_bgs {} samplers {} pipelines {} efb_copies {} wgsl {} frame vecs {} {} {} {} draws {}", self.prepared, self.textures.len(), self.tex_bgs.len(), self.samplers.len(), self.pipes.len(), self.efb_copies.len(), self.pipes.wgsl_hashes.lock().unwrap().len(), f.vbuf.capacity(), f.abuf.capacity(), f.ibuf.capacity(), f.ubytes, f.draws.capacity());
        }
        // The slot: the one already holding this frame (prepared again in place, after an override change), else one
        // that is not the pinned frame's, the other than the last prepared when both qualify (see `frames`).
        self.fc = match self.frames.iter().position(|f| f.key == fkey) {
            Some(i) => i,
            None if self.frames[self.fc ^ 1].key != self.pinned || self.frames[self.fc].key == self.pinned => self.fc ^ 1,
            None => self.fc,
        };
        let mut fc = std::mem::take(&mut self.frames[self.fc]);
        fc.key = fkey;
        // the CPU packing, done on the GX decode thread when it handed one over for exactly these draws
        let key = (draws.as_ptr() as usize, draws.len());
        let pk = match self.packed.take() {
            Some(p) if p.key == key => p,
            _ => {
                main_packs(1);
                pack_with(draws, self.pipes.recycle.take_pack())
            }
        };
        // the slot's buffers of its last frame go back for a later packing (no per-frame allocation of them)
        let old = PackBufs {
            draws: pk.draws,
            vbuf: std::mem::replace(&mut fc.vbuf, pk.vbuf),
            abuf: std::mem::replace(&mut fc.abuf, pk.abuf),
            ibuf: std::mem::replace(&mut fc.ibuf, pk.ibuf),
        };
        fc.draws.clear();
        fc.draws.extend(old.draws.iter().map(|c| PreparedDraw { pipeline: None, tex_bg: None, imm: c.imm, uoff: c.uoff, ioff: 0, first_index: c.first_index, owner: c.owner, count: c.count, merged: c.merged }));
        self.pipes.recycle.put_pack(old);
        let uoff = pk.uoff;
        let max_uniform = pk.max_uniform;
        fc.max_uniform = (max_uniform as u64).next_multiple_of(16);
        let ubytes = uoff as u64 + fc.max_uniform;
        fc.ubytes = ubytes;
        let t1 = std::time::Instant::now();
        let st = wgpu::BufferUsages::STORAGE;
        let mut regroup = ensure_buf(&self.device, &mut fc.gv, fc.vbuf.len() as u64 + 4, st, "GX vbuf");
        regroup |= ensure_buf(&self.device, &mut fc.ga, fc.abuf.len() as u64 + 4, st, "GX abuf");
        ensure_buf(&self.device, &mut fc.gi, fc.ibuf.len() as u64 + 4, wgpu::BufferUsages::INDEX, "GX indices");
        let ugrown = ensure_buf(&self.device, &mut fc.gu, ubytes, wgpu::BufferUsages::UNIFORM, "GX uniforms");
        let zb = melee_core::tracy::zone("buffer upload (vertex/attr/index)");
        zb.value((fc.vbuf.len() + fc.abuf.len() + fc.ibuf.len()) as u64);
        for (g, b) in [(&fc.gv, &fc.vbuf), (&fc.ga, &fc.abuf), (&fc.gi, &fc.ibuf)] {
            if !b.is_empty() {
                self.queue.write_buffer(&g.as_ref().unwrap().buf, 0, b);
            }
        }
        drop(zb);
        let fx_gen = crate::own_fx::cards::generation();
        if fx_gen != self.fx_ops_gen {
            use wgpu::util::DeviceExt;
            self.fx_ops = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Workshop instructions"),
                contents: &crate::own_fx::cards::buffer(),
                usage: wgpu::BufferUsages::STORAGE,
            });
            self.fx_ops_gen = fx_gen;
            regroup = true;
        }
        let fx = if let Some(bytes) = draws.first().and_then(|d| d.match_fx.as_ref()) {
            if self.match_fx.as_ref().is_none_or(|(old, _)| !std::sync::Arc::ptr_eq(old, bytes)) {
                use wgpu::util::DeviceExt;
                let gpu = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Match Workshop instructions"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::STORAGE,
                });
                self.match_fx = Some((bytes.clone(), gpu));
            }
            &self.match_fx.as_ref().unwrap().1
        } else {
            &self.fx_ops
        };
        if regroup || fc.fx_binding.as_ref() != Some(fx) {
            fc.fx_binding = Some(fx.clone());
            fc.storage_bg = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("GX storage"),
                layout: &self.bgl_storage,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: fc.gv.as_ref().unwrap().buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: fc.ga.as_ref().unwrap().buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: fx.as_entire_binding() },
                ],
            }));
        }
        if ugrown || fc.uniform_bg.as_ref().is_none_or(|(_, m)| *m != fc.max_uniform) {
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("GX uniform"),
                layout: &self.bgl_uniform,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &fc.gu.as_ref().unwrap().buf,
                        offset: 0,
                        size: std::num::NonZeroU64::new(fc.max_uniform),
                    }),
                }],
            });
            fc.uniform_bg = Some((bg, fc.max_uniform));
        }
        if let Some(bgl_imm) = self.bgl_imm.as_ref() {
            // one slot per change of the block between consecutive draws (record_draws re-binds only on a change)
            let mut bytes = std::mem::take(&mut fc.ibuf_imm);
            bytes.clear();
            let mut last: Option<[u8; 64]> = None;
            for pd in fc.draws.iter_mut() {
                if last != Some(pd.imm) {
                    if last.is_some() {
                        bytes.resize(bytes.len().next_multiple_of(UNIFORM_ALIGN as usize), 0);
                    }
                    pd.ioff = bytes.len() as u32;
                    bytes.extend_from_slice(&pd.imm);
                    last = Some(pd.imm);
                } else {
                    pd.ioff = bytes.len() as u32 - IMMEDIATE_SIZE;
                }
            }
            if bytes.is_empty() {
                bytes.resize(IMMEDIATE_SIZE as usize, 0);
            }
            if ensure_buf(&self.device, &mut fc.gimm, bytes.len() as u64, wgpu::BufferUsages::UNIFORM, "GX immediates") || fc.imm_bg.is_none() {
                fc.imm_bg = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("GX immediates"),
                    layout: bgl_imm,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &fc.gimm.as_ref().unwrap().buf,
                            offset: 0,
                            size: std::num::NonZeroU64::new(IMMEDIATE_SIZE as u64),
                        }),
                    }],
                }));
            }
            self.queue.write_buffer(&fc.gimm.as_ref().unwrap().buf, 0, &bytes);
            fc.ibuf_imm = bytes;
        }
        let t2 = std::time::Instant::now();
        // Pipelines and texture groups (they borrow self mutably). Consecutive draws mostly share a config:
        // compare with the previous draw's before hashing.
        // EFB copy targets first: a draw may sample a copy made earlier in this frame (or in an earlier one).
        let now = self.prepared;
        // A copy's bytes stay in guest memory until overwritten (the results screen copies the winner's portrait once and
        // samples it every frame after): a target this frame's draws sample is kept as if copied now.
        if !self.efb_copies.is_empty() {
            for d in draws.iter().filter(|d| d.copy.is_none()) {
                for (i, o) in d.textures.iter().enumerate() {
                    if (d.info.sampled_textures | d.info.sampled_ind_textures) & (1 << i) == 0 || o.guest == 0 {
                        continue;
                    }
                    if let Some(t) = self.efb_copies.get_mut(&o.guest) {
                        if t.dst_w == o.width() && t.dst_h == o.height() {
                            t.copied = now;
                        }
                    }
                }
            }
        }
        self.efb_copies.retain(|_, t| now - t.copied < COPY_KEEP);
        for c in draws.iter().filter_map(|d| d.copy.as_deref()) {
            self.ensure_copy_target(c);
        }
        let mut last_pipe = std::mem::take(&mut fc.last_pipe);
        let (mut miss_pipe, mut miss_tex, mut n_pipe, mut n_tex, mut n_reuse) = (std::time::Duration::ZERO, std::time::Duration::ZERO, 0usize, 0usize, 0usize);
        // the previous unmerged draw: a run of draws over one material differs only in its uniforms (so the
        // batcher keeps them apart) and shares the texture bind group (8 maps of key hashing otherwise)
        let mut prev_tex: Option<usize> = None;
        let tex_run = std::mem::take(&mut self.tex_run);
        // MELEE_GX_PROF only (a clock read per draw is not free): time in pipeline / texture resolution, factory calls
        let profiling = prof();
        let (mut t_pipe, mut t_tex, mut n_factory) = (std::time::Duration::ZERO, std::time::Duration::ZERO, 0usize);
        for (i, d) in draws.iter().enumerate() {
            if d.copy.is_some() || fc.draws[i].merged {
                fc.draws[i].pipeline = None;
                fc.draws[i].tex_bg = None;
                continue;
            }
            let tq = profiling.then(std::time::Instant::now);
            let p = if d.config.cull_mode == GX_CULL_ALL {
                None
            } else if let Some(sil) = crate::silhouette::Silhouette::get() {
                // silhouette mode: the flat pipeline of the draw's class, or nothing (a translucent world draw)
                if sil.keeps(d.class, &d.config) {
                    match self.pipes.get_sil(&d.config, d.class, sil) {
                        Ok(p) => Some(p),
                        Err(e) => {
                            self.shader_errors.push(e);
                            None
                        }
                    }
                } else {
                    None
                }
            } else {
                // the few configs a frame alternates between, newest first: same Arc, else equal (cheap fields first)
                let hit = last_pipe.iter().position(|(cfg, _)| std::sync::Arc::ptr_eq(cfg, &d.config)).or_else(|| last_pipe.iter().position(|(cfg, _)| same_config(cfg, &d.config)));
                match hit {
                    Some(k) => {
                        let e = last_pipe.remove(k);
                        let p = e.1.clone();
                        last_pipe.insert(0, e);
                        p
                    }
                    None => {
                        n_factory += 1;
                        let (n0, tp) = (self.pipes.len(), std::time::Instant::now());
                        let p = self.pipeline(d);
                        if self.pipes.len() != n0 {
                            miss_pipe += tp.elapsed();
                            n_pipe += 1;
                        }
                        if p.is_some() {
                            last_pipe.truncate(RECENT_PIPES - 1);
                            last_pipe.insert(0, (d.config.clone(), p.clone()));
                        }
                        p
                    }
                }
            };
            fc.draws[i].pipeline = p;
            if let Some(t) = tq {
                t_pipe += t.elapsed();
            }
            let tq = profiling.then(std::time::Instant::now);
            // one run of convert_ahead: same textures by transitivity; else compare (a run broken only by skipped draws)
            let same_run = |j: usize| tex_run.len() == draws.len() && tex_run[j] == tex_run[i];
            if let Some(j) = prev_tex.filter(|&j| same_run(j) || same_textures(&draws[j], d)) {
                fc.draws[i].tex_bg = fc.draws[j].tex_bg.clone();
                n_reuse += 1;
            } else {
                let (n0, tt) = (self.textures.len(), std::time::Instant::now());
                fc.draws[i].tex_bg = Some(self.tex_bind_group(d));
                if self.textures.len() != n0 {
                    miss_tex += tt.elapsed();
                    n_tex += self.textures.len() - n0;
                }
            }
            if let Some(t) = tq {
                t_tex += t.elapsed();
            }
            prev_tex = Some(i);
        }
        self.tex_run = tex_run;
        fc.last_pipe = last_pipe;
        self.frames[self.fc] = fc;
        if prof() {
            let f = &self.frames[self.fc];
            eprintln!(
                "gxprof prepare n={} calls={} pack={:?} upload={:?} lookup={:?} vb={} ab={} ub={} newpipe={} pipe={:?} newtex={} tex={:?} texreuse={} tpipe={:?} ttex={:?} factory={}",
                draws.len(),
                f.draws.iter().filter(|d| !d.merged && d.pipeline.is_some()).count(),
                t1 - t0,
                t2 - t1,
                t2.elapsed(),
                f.vbuf.len(),
                f.abuf.len(),
                f.ubytes,
                n_pipe,
                miss_pipe,
                n_tex,
                miss_tex,
                n_reuse,
                t_pipe,
                t_tex,
                n_factory
            );
        }
    }

    /// Drop stale address aliases and decoded textures (see `ALIAS_KEEP`, `TEX_KEEP`, `TEX_BUDGET`), and the cached
    /// bind groups that use a dropped texture.
    fn evict_textures(&mut self) {
        let now = self.prepared;
        if self.tex_alias.len() > 64 || now % ALIAS_KEEP == 0 {
            self.tex_alias.retain(|_, a| now - a.used < ALIAS_KEEP);
        }
        let before = self.textures.len();
        if self.tex_bytes > TEX_BUDGET {
            // the last two frames' textures are in use: the budget is only enforced among older ones
            let mut ages: Vec<(u64, TexKey)> = self.textures.iter().filter(|(_, e)| now - e.used.get() > 1 && !e.pin.get()).map(|(k, e)| (e.used.get(), *k)).collect();
            ages.sort_unstable_by_key(|a| a.0);
            for (_, k) in ages {
                if self.tex_bytes <= TEX_BUDGET * 3 / 4 {
                    break;
                }
                if let Some(e) = self.textures.remove(&k) {
                    self.tex_bytes -= e.bytes;
                }
            }
        }
        if now % 16 == 0 {
            let mut freed = 0;
            self.textures.retain(|_, e| {
                let keep = now - e.used.get() < TEX_KEEP || e.pin.get();
                if !keep {
                    freed += e.bytes;
                }
                keep
            });
            self.tex_bytes -= freed;
        }
        if self.textures.len() != before {
            let t = &self.textures;
            self.tex_bgs.retain(|k, _| k.iter().flatten().all(|(tk, _)| t.contains_key(tk)));
        }
    }

    /// The texture bind group of `d` (cached by decoded texture and sampler per map).
    fn tex_bind_group(&mut self, d: &DrawCmd) -> wgpu::BindGroup {
        // Texture bind groups are cached by (decoded texture, sampler) per map: the decoded
        // texture cache never evicts, so its keys stay valid for the bind group's lifetime.
        let used = |i: usize| d.info.sampled_textures & (1 << i) != 0 || d.info.sampled_ind_textures & (1 << i) != 0;
        let mut bkey: [Option<(TexKey, SamplerKey)>; MAX_TEXTURES] = Default::default();
        let mut cacheable = true;
        for (i, k) in bkey.iter_mut().enumerate() {
            if used(i) && self.copy_view(&d.textures[i]).is_some() {
                cacheable = false;
            } else if used(i) {
                match self.cached_tex_key(d, i) {
                    Some(t) => *k = Some((t, sampler_key(&d.textures[i]))),
                    None => cacheable = false,
                }
            }
        }
        if cacheable {
            if let Some(bg) = self.tex_bgs.get(&bkey) {
                return bg.clone();
            }
        }
        let mut views = Vec::with_capacity(MAX_TEXTURES);
        let mut samplers = Vec::with_capacity(MAX_TEXTURES);
        for i in 0..MAX_TEXTURES {
            let v = if !used(i) {
                None
            } else if let Some(v) = self.copy_view(&d.textures[i]) {
                Some(v)
            } else {
                self.texture_view(d, i)
            };
            if let Some(v) = v {
                views.push(v);
                samplers.push(self.sampler(&d.textures[i]));
            } else {
                views.push(self.empty_view.clone());
                samplers.push(self.empty_sampler.clone());
            }
        }
        let mut entries = Vec::with_capacity(MAX_TEXTURES * 2);
        for i in 0..MAX_TEXTURES {
            entries.push(wgpu::BindGroupEntry { binding: (i * 2) as u32, resource: wgpu::BindingResource::TextureView(&views[i]) });
            entries.push(wgpu::BindGroupEntry { binding: (i * 2 + 1) as u32, resource: wgpu::BindingResource::Sampler(&samplers[i]) });
        }
        let tex_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("GX textures"), layout: &self.bgl_textures, entries: &entries });
        if cacheable {
            self.tex_bgs.insert(bkey, tex_bg.clone());
        }
        tex_bg
    }

    /// Draw the last [`Renderer::prepare`]d frame: `draws` must be that frame (same draws, same order). Each
    /// draw's uniform block is copied from `draws`, then `fill(i, block)` may rewrite it (interpolated
    /// matrices); the blocks are uploaded once and the pass is recorded with redundant state changes skipped.
    pub fn draw_prepared(&mut self, state: &GxState, draws: &[DrawCmd], mut fill: Option<&mut dyn FnMut(usize, &mut [u8])>) {
        if self.gpu_fault().is_some() {
            return;
        }
        let key = frame_key(draws);
        let slot = match self.frames.iter().position(|f| f.key == key && f.draws.len() == draws.len()) {
            Some(i) => i,
            None => {
                // not prepared (or its slot was taken since): prepare it now rather than draw another frame's data
                repairs(1);
                self.prepare(state, draws);
                self.fc
            }
        };
        let t0 = std::time::Instant::now();
        let fc = &mut self.frames[slot];
        assert!(fc.key == frame_key(draws) && fc.draws.len() == draws.len(), "draw_prepared: not a prepared frame");
        // Every presentation writes the uniform blocks straight into the upload staging: each owner's block from its
        // draw, then `fill(i, block)` may rewrite it (it must write every byte it ever changes, from its own inputs,
        // each time it is called). Alignment gaps are zeroed so the upload never carries stale staging bytes.
        if let Some(g) = fc.gu.as_ref().filter(|_| fc.ubytes > 0) {
            let zu = melee_core::tracy::zone("uniform upload");
            zu.value(fc.ubytes);
            let tf = std::time::Instant::now();
            let mut view = self.queue.write_buffer_with(&g.buf, 0, std::num::NonZeroU64::new(fc.ubytes).unwrap()).expect("uniform upload");
            let buf: &mut [u8] = &mut view; // write only: reading the staging through `view` panics
            let mut at = 0usize;
            for (i, d) in draws.iter().enumerate() {
                let pd = &fc.draws[i];
                if !pd.owner {
                    continue;
                }
                let o = pd.uoff as usize;
                let n = d.uniform.len();
                buf[at..o].fill(0);
                match fill.as_mut() {
                    Some(f) => {
                        fc.uscratch.clear();
                        fc.uscratch.extend_from_slice(&d.uniform);
                        f(i, &mut fc.uscratch);
                        buf[o..o + n].copy_from_slice(&fc.uscratch);
                    }
                    None => buf[o..o + n].copy_from_slice(&d.uniform),
                }
                at = o + n;
            }
            buf[at..].fill(0);
            drop(view);
            if fill.is_some() {
                self.last_fill_us = tf.elapsed().as_micros() as u32;
            }
        }
        let t1 = std::time::Instant::now();
        if draws.iter().any(|d| d.copy.is_some()) {
            self.copy_pipeline();
        }
        let color_view = self.color.create_view(&Default::default());
        let depth_view = self.depth.create_view(&Default::default());
        let msaa_view = self.msaa.as_ref().map(|t| t.create_view(&Default::default()));
        let gslot = match self.gputime.as_mut() { Some(g) => Some(g.begin(&self.device)), None => None };
        let mut enc = self.device.create_command_encoder(&Default::default());
        let fc = &self.frames[slot];
        let dims = (self.width, self.height, self.width as f32 / self.base.0 as f32, self.height as f32 / self.base.1 as f32);
        // One EFB pass per run of draws between EFB copies; a copy with `clear` starts the next pass cleared.
        let sil = crate::silhouette::Silhouette::get();
        // silhouette mode: every clear is the key colour (the world behind everything)
        let clear_rgba = |cc: [f32; 4]| match sil {
            Some(s) => wgpu::Color { r: s.key[0] as f64 / 255.0, g: s.key[1] as f64 / 255.0, b: s.key[2] as f64 / 255.0, a: 1.0 },
            None => wgpu::Color { r: cc[0] as f64, g: cc[1] as f64, b: cc[2] as f64, a: cc[3] as f64 },
        };
        let cc = state.clear_color;
        let mut clear = Some((clear_rgba(cc), state.clear_depth_value()));
        let mut start = 0;
        loop {
            let end = draws[start..].iter().position(|d| d.copy.is_some()).map_or(draws.len(), |k| start + k);
            {
                let (cload, dload) = match clear.take() {
                    Some((c, z)) => (wgpu::LoadOp::Clear(c), wgpu::LoadOp::Clear(z)),
                    None => (wgpu::LoadOp::Load, wgpu::LoadOp::Load),
                };
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("GX EFB"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: msaa_view.as_ref().unwrap_or(&color_view),
                        resolve_target: msaa_view.as_ref().map(|_| &color_view),
                        depth_slice: None,
                        ops: wgpu::Operations { load: cload, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations { load: dload, store: wgpu::StoreOp::Store }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: self.gputime.as_ref().filter(|_| start == 0 || end == draws.len()).map(|g| wgpu::RenderPassTimestampWrites {
                        query_set: &g.set,
                        beginning_of_pass_write_index: (start == 0).then_some(0),
                        end_of_pass_write_index: (end == draws.len()).then_some(1),
                    }),
                    occlusion_query_set: None,
                });
                record_draws(&mut pass, fc, draws, start..end, dims);
            }
            if end == draws.len() {
                break;
            }
            let c = draws[end].copy.as_deref().unwrap();
            // a Z-format copy (GXSetTexCopyDst GX_TF_Z*/GX_CTF_Z*) reads the depth target, as the hardware copies the
            // EFB's z buffer for those formats (gm_1832's costume snapshots: GX_TF_Z24X8 next to the colour copy)
            if let (Some(t), Some(mode), Some((pipe, bgl))) = (self.efb_copies.get(&c.dest), zcopy_mode(c.fmt), self.zcopy_pipe.as_ref()) {
                let zview = self.depth.create_view(&wgpu::TextureViewDescriptor { aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() });
                let (ew, eh) = (self.base.0 as f32, self.base.1 as f32); // copy rectangles are in logical EFB pixels
                let r = [c.src[0] as f32 / ew, c.src[1] as f32 / eh, c.src[2] as f32 / ew, c.src[3] as f32 / eh];
                let mut pc = [0u8; 32];
                for (k, v) in r.iter().enumerate() {
                    pc[k * 4..k * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
                pc[16..20].copy_from_slice(&mode.to_le_bytes());
                pc[20..24].copy_from_slice(&(crate::state::USE_REVERSED_Z as u32).to_le_bytes());
                // no push constants: the parameters as a uniform buffer in the group (`copy_wgsl`)
                let param = imm_ubo().then(|| {
                    let b = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("GX EFB copy params"), size: 32, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
                    self.queue.write_buffer(&b, 0, &pc);
                    b
                });
                let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("GX EFB depth copy"),
                    layout: bgl,
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&zview) }]
                        .into_iter()
                        .chain(param.as_ref().map(|b| wgpu::BindGroupEntry { binding: 1, resource: b.as_entire_binding() }))
                        .collect::<Vec<_>>(),
                });
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("GX EFB depth copy"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, &bg, &[]);
                if param.is_none() {
                    pass.set_push_constants(wgpu::ShaderStages::FRAGMENT, 0, &pc);
                }
                pass.draw(0..3, 0..1);
            } else if let (Some(t), Some(mode), Some((pipe, bgl, smp))) = (self.efb_copies.get(&c.dest), copy_mode(c.fmt), self.copy_pipe.as_ref()) {
                let (ew, eh) = (self.base.0 as f32, self.base.1 as f32); // copy rectangles are in logical EFB pixels
                let r = [c.src[0] as f32 / ew, c.src[1] as f32 / eh, c.src[2] as f32 / ew, c.src[3] as f32 / eh];
                let mut pc = [0u8; 32];
                for (k, v) in r.iter().enumerate() {
                    pc[k * 4..k * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
                pc[16..20].copy_from_slice(&mode.to_le_bytes());
                pc[20..24].copy_from_slice(&(c.efb_alpha as u32).to_le_bytes());
                // no push constants: the parameters as a uniform buffer in the group (`copy_wgsl`)
                let param = imm_ubo().then(|| {
                    let b = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("GX EFB copy params"), size: 32, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
                    self.queue.write_buffer(&b, 0, &pc);
                    b
                });
                let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("GX EFB copy"),
                    layout: bgl,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&color_view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(smp) },
                    ]
                        .into_iter()
                        .chain(param.as_ref().map(|b| wgpu::BindGroupEntry { binding: 2, resource: b.as_entire_binding() }))
                        .collect::<Vec<_>>(),
                });
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("GX EFB copy"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, &bg, &[]);
                if param.is_none() {
                    pass.set_push_constants(wgpu::ShaderStages::FRAGMENT, 0, &pc);
                }
                pass.draw(0..3, 0..1);
            }
            if c.clear {
                clear = Some((clear_rgba(c.clear_color), c.clear_depth));
            }
            start = end + 1;
        }
        if let (Some(g), Some(i)) = (self.gputime.as_ref(), gslot) {
            g.resolve(&mut enc, i);
        }
        self.queue.submit([enc.finish()]);
        if let (Some(g), Some(i)) = (self.gputime.as_mut(), gslot) {
            g.submitted(i);
        }
        if self.fx.is_some() && sil.is_none() {
            self.fx_world();
        }
        self.dump_copies();
        if prof() {
            eprintln!("gxprof draw n={} uniforms={:?} pass={:?}", draws.len(), t1 - t0, t1.elapsed());
        }
    }

    /// Where the EFB lands in a `tw` x `th` window (x, y, w, h): its own aspect (640x480 times the render scale)
    /// fitted inside and centred, as [`Renderer::present_aspect`] shapes it ([`PresentAspect::fit`]).
    fn blit_rect(&self, tw: u32, th: u32) -> [f32; 4] {
        self.present_aspect.fit(self.width as f32 / self.height.max(1) as f32, tw as f32, th as f32)
    }

    /// The rect the gd-ui band is the 4:3 centre of: the blit rect, but at 73:60 the rect 4:3 would give, so the UI (the
    /// set flow's screens, whose own layout uses the window's 4:3 band, setflow/look.rs) stays where it always was
    /// instead of shrinking into the narrower picture.
    fn ui_rect(&self, tw: u32, th: u32) -> [f32; 4] {
        match self.present_aspect {
            PresentAspect::Melee => PresentAspect::FourThree.fit(self.width as f32 / self.height.max(1) as f32, tw as f32, th as f32),
            _ => self.blit_rect(tw, th),
        }
    }

    /// Change how the picture is fitted to the window (the settings overlay's "Aspect ratio"): from the next present.
    pub fn set_present_aspect(&mut self, a: PresentAspect) {
        self.present_aspect = a;
    }

    /// Scale the EFB colour target onto `target` (a `tw` x `th` swapchain image of `format`). This
    /// is the display half of GXCopyDisp + VI: alpha is forced to 1 (the EFB's alpha is not the
    /// display's), filtering is linear like the XFB scaler. The EFB keeps its shape, centred with black
    /// bars, as [`Renderer::present_aspect`] fits it (73:60, or the whole window with `stretch`).
    pub fn blit_to(&mut self, target: &wgpu::TextureView, format: wgpu::TextureFormat, tw: u32, th: u32) {
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.blit_record(&mut enc, target, format, tw, th);
        self.queue.submit([enc.finish()]);
    }

    /// [`Renderer::blit_to`] then [`Renderer::overlay_to`] recorded into one encoder and submitted once (the present path).
    pub fn blit_overlay_to(&mut self, target: &wgpu::TextureView, format: wgpu::TextureFormat, tw: u32, th: u32, quads: &[OverlayQuad]) {
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.blit_record(&mut enc, target, format, tw, th);
        self.overlay_record(&mut enc, target, format, tw, th, quads);
        self.queue.submit([enc.finish()]);
    }

    fn blit_record(&mut self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, format: wgpu::TextureFormat, tw: u32, th: u32) {
        const BLIT_WGSL: &str = "
@group(0) @binding(0) var efb: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VsOut;
    o.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}
@fragment fn fs_main(v: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(efb, smp, v.uv).rgb, 1.0);
}
";
        if !self.blit.contains_key(&format) {
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("EFB blit"),
                source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
            });
            let bgl = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("EFB blit"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
            let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("EFB blit"),
                bind_group_layouts: &[&bgl],
                push_constant_ranges: &[],
            });
            let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("EFB blit"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview: None,
                cache: None,
            });
            self.blit.insert(format, (pipeline, bgl));
        }
        if self.blit_sampler.is_none() {
            self.blit_sampler = Some(self.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("EFB blit"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }));
        }
        let view = self.color.create_view(&Default::default());
        let post = if self.fx.is_some() {
            let smp = self.blit_sampler.clone().unwrap();
            self.fx_post(format, &view, &smp)
        } else {
            None
        };
        // gd-ui supersampling (uiremake): the UI batch into its own high-resolution target first; the window's
        // pass below blends it down over the game's picture instead of drawing the batch straight
        let ui_ss = self.ui.is_some() && {
            let band = crate::ui::band_in(self.ui_rect(tw, th));
            self.ui_ss_record(enc, format, tw.max(1), th.max(1), band)
        };
        let (pipeline, bgl) = &self.blit[&format];
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("EFB blit"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(self.blit_sampler.as_ref().unwrap()),
                },
            ],
        });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("EFB blit"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            let vp = self.blit_rect(tw, th);
            let (tw, th) = (tw.max(1) as f32, th.max(1) as f32);
            if vp != [0.0, 0.0, tw, th] {
                pass.set_viewport(vp[0], vp[1], vp[2], vp[3], 0.0, 1.0);
            }
            if !self.ui_hides_gx() {
                match post.as_ref().and_then(|(i, bg)| Some((self.fx_post_pipe(*i)?, bg))) {
                    // the Envoy post effects, fused into the blit (crate::fx): only while one is active
                    Some((pp, pbg)) => {
                        pass.set_pipeline(pp);
                        pass.set_bind_group(0, pbg, &[]);
                    }
                    None => {
                        pass.set_pipeline(pipeline);
                        pass.set_bind_group(0, &bg, &[]);
                    }
                }
                pass.draw(0..3, 0..1);
            }
            if self.ui.is_some() {
                // gd-ui-v1: the UI batch inside this same pass (one instanced draw). The band is the 4:3 area centred in the blit rect.
                let band = crate::ui::band_in(self.ui_rect(tw as u32, th as u32));
                if ui_ss {
                    if let Some(g) = self.ui.as_mut() {
                        g.ss_composite(&mut pass, format, tw, th);
                    }
                } else {
                    self.ui_record(&mut pass, format, tw, th, band);
                }
            }
        }
    }


    /// Draw `quads` (target pixels: x, y, w, h, RGBA8 straight alpha) alpha-blended over `target`, after
    /// [`Renderer::blit_to`]. The HUD overlay (fps, ping, rollbacks): it never touches the EFB, the GX state or any
    /// draw list, so the game's frames, their hashes and the EFB copies the game reads are unchanged.
    pub fn overlay_to(&mut self, target: &wgpu::TextureView, format: wgpu::TextureFormat, tw: u32, th: u32, quads: &[OverlayQuad]) {
        if quads.is_empty() {
            return;
        }
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.overlay_record(&mut enc, target, format, tw, th, quads);
        self.queue.submit([enc.finish()]);
    }

    /// Compile the overlay's pipeline for `format` now (swapchain creation), so the first frame with text never
    /// pays for it in the middle of a fight. `overlay_to` still builds it on demand for any other target format.
    pub fn prepare_overlay(&mut self, format: wgpu::TextureFormat) {
        const OVERLAY_WGSL: &str = "
struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) c: vec4<f32> };
@vertex fn vs_main(@location(0) p: vec2<f32>, @location(1) c: vec4<f32>) -> VsOut {
    var o: VsOut;
    o.pos = vec4<f32>(p, 0.0, 1.0);
    o.c = c;
    return o;
}
@fragment fn fs_main(v: VsOut) -> @location(0) vec4<f32> {
    return v.c;
}
";
        if !self.overlay_pipes.contains_key(&format) {
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("HUD overlay"), source: wgpu::ShaderSource::Wgsl(OVERLAY_WGSL.into()) });
            let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("HUD overlay"), bind_group_layouts: &[], push_constant_ranges: &[] });
            let attrs = [
                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 0, shader_location: 0 },
                wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm8x4, offset: 8, shader_location: 1 },
            ];
            let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("HUD overlay"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout { array_stride: 12, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attrs }],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::COLOR })],
                }),
                multiview: None,
                cache: None,
            });
            self.overlay_pipes.insert(format, pipeline);
        }
        if self.overlay_vbuf.is_none() {
            self.overlay_grow(OVERLAY_START_QUADS);
        }
    }

    fn overlay_grow(&mut self, quads: usize) {
        let size = (quads * 6 * 12) as u64;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("HUD overlay"), size, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        self.overlay_vbuf = Some((buf, size));
        self.overlay_held = (Vec::new(), 0, 0);
    }

    /// The overlay pass into `enc`. The quads become vertices only when they (or the target size) differ from the last
    /// call (the text changes a few times a second); the buffer is persistent and written with `write_buffer`.
    fn overlay_record(&mut self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, format: wgpu::TextureFormat, tw: u32, th: u32, quads: &[OverlayQuad]) {
        if quads.is_empty() {
            return;
        }
        self.prepare_overlay(format);
        let need = (quads.len() * 6 * 12) as u64;
        if self.overlay_vbuf.as_ref().is_none_or(|(_, size)| *size < need) {
            self.overlay_grow(quads.len().next_power_of_two());
        }
        if self.overlay_held.0 != quads || self.overlay_held.1 != tw || self.overlay_held.2 != th {
            // two triangles per quad, in clip space
            let (fw, fh) = (tw.max(1) as f32, th.max(1) as f32);
            let mut v: Vec<u8> = Vec::with_capacity(quads.len() * 6 * 12);
            for q in quads {
                let (x0, y0) = (q.x / fw * 2.0 - 1.0, 1.0 - q.y / fh * 2.0);
                let (x1, y1) = ((q.x + q.w) / fw * 2.0 - 1.0, 1.0 - (q.y + q.h) / fh * 2.0);
                for (px, py) in [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)] {
                    v.extend_from_slice(&px.to_le_bytes());
                    v.extend_from_slice(&py.to_le_bytes());
                    v.extend_from_slice(&q.c);
                }
            }
            self.queue.write_buffer(&self.overlay_vbuf.as_ref().unwrap().0, 0, &v);
            self.overlay_held = (quads.to_vec(), tw, th);
        }
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("HUD overlay"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.overlay_pipes[&format]);
        pass.set_vertex_buffer(0, self.overlay_vbuf.as_ref().unwrap().0.slice(..need));
        pass.draw(0..(quads.len() * 6) as u32, 0..1);
    }

    /// What the window shows at the EFB's size: the EFB blitted (alpha opaque) with `quads` drawn over it, read back
    /// as RGBA8 (screenshots with the HUD overlay).
    pub fn read_composed(&mut self, quads: &[OverlayQuad]) -> Vec<u8> {
        self.read_composed_size(self.width, self.height, quads)
    }

    /// [`Renderer::read_composed`] at a given target size (the window's: the gd_ui batch is laid out for it).
    pub fn read_composed_size(&mut self, w: u32, h: u32, quads: &[OverlayQuad]) -> Vec<u8> {
        let fmt = wgpu::TextureFormat::Rgba8Unorm;
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("HUD composed"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.blit_to(&view, fmt, w, h);
        self.overlay_to(&view, fmt, w, h, quads);
        read_texture(&self.device, &self.queue, &tex, w, h)
    }

    /// Copy the colour target back to the CPU (RGBA8, row-major, tight rows).
    pub fn read_color(&self) -> Vec<u8> {
        read_texture(&self.device, &self.queue, &self.color, self.width, self.height)
    }

    /// Start an asynchronous readback of the EFB as it stands (the frame the last present drew) into `ring`
    /// (readback.rs); returns the frames whose readback has finished meanwhile, oldest first.
    pub fn readback_submit(&self, ring: &mut crate::readback::Ring, tag: u32) -> Result<Vec<crate::readback::Captured>, String> {
        ring.submit(&self.device, &self.queue, &self.color, self.width, self.height, tag)
    }

    /// The same for what the last EFB copy to `dest` made, at the internal resolution.
    pub fn readback_copy(&self, ring: &mut crate::readback::Ring, dest: u64, tag: u32) -> Result<Vec<crate::readback::Captured>, String> {
        let t = &self.efb_copies.get(&dest).ok_or("no such copy")?._tex;
        ring.submit(&self.device, &self.queue, t, t.width(), t.height(), tag)
    }

    /// The finished readbacks of `ring` (`wait`: all of them, waiting for the GPU).
    pub fn readback_collect(&self, ring: &mut crate::readback::Ring, wait: bool) -> Result<Vec<crate::readback::Captured>, String> {
        ring.collect(&self.device, wait)
    }

    /// `MELEE_GX_COPYDUMP=<prepared frame>`: write every EFB copy target as `gxcopy_<dest>.ppm` in the working directory.
    fn dump_copies(&self) {
        let Some(n) = std::env::var("MELEE_GX_COPYDUMP").ok().and_then(|v| v.parse::<u64>().ok()) else { return };
        if self.prepared != n {
            return;
        }
        for (dest, t) in &self.efb_copies {
            let (w, h) = (t._tex.width(), t._tex.height());
            let px = read_texture(&self.device, &self.queue, &t._tex, w, h);
            let mut f = format!("P6
{w} {h}
255
").into_bytes();
            for p in px.chunks(4) {
                f.extend_from_slice(&p[..3]);
            }
            let _ = std::fs::write(format!("gxcopy_{dest:x}.ppm"), f);
        }
    }
}

/// Quads the overlay's vertex buffer holds from the start (the readout is a few hundred glyph rectangles).
const OVERLAY_START_QUADS: usize = 2048;

/// One HUD overlay rectangle in target pixels (see [`Renderer::overlay_to`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayQuad {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub c: [u8; 4],
}

/// Read back an RGBA8 texture.
fn read_texture(device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture, width: u32, height: u32) -> Vec<u8> {
    {
        let row = width * 4;
        let padded = row.div_ceil(256) * 256;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GX readback"),
            size: (padded * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: Default::default() },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(height) },
            },
            wgpu::Extent3d { width: width, height: height, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let data = slice.get_mapped_range();
        let mut out = Vec::with_capacity((row * height) as usize);
        for y in 0..height {
            let o = (y * padded) as usize;
            out.extend_from_slice(&data[o..o + row as usize]);
        }
        out
    }
}

impl Renderer {
}

/// `MELEE_GX_STATS=<csv path>` (or `1` for stderr): one row per prepared frame with the draw count, the
/// distinct sampled textures (by data address), the distinct pipeline configs (TEV + fixed-function
/// state, compared by value) and the config changes between consecutive draws. Comparable to the Source
/// Port's frames.csv `draws` column. Off by default; render-only.
fn frame_stats(frame: u64, draws: &[DrawCmd]) {
    use std::io::Write;
    use std::sync::OnceLock;
    static OUT: OnceLock<Option<std::sync::Mutex<Box<dyn Write + Send>>>> = OnceLock::new();
    let out = OUT.get_or_init(|| {
        let v = std::env::var("MELEE_GX_STATS").ok()?;
        let mut w: Box<dyn Write + Send> = if v == "1" {
            Box::new(std::io::stderr())
        } else {
            Box::new(std::io::BufWriter::new(std::fs::File::create(&v).ok()?))
        };
        let _ = writeln!(w, "frame,draws,textures,configs,config_changes,verts,batches,copies,missing_tex,direct_pos");
        Some(std::sync::Mutex::new(w))
    });
    let Some(out) = out else { return };
    let mut tex: std::collections::HashSet<(usize, u32, u32)> = Default::default();
    let mut cfgs: Vec<&std::sync::Arc<crate::shader::PipelineConfig>> = Vec::new();
    let mut changes = 0u32;
    let mut verts = 0u64;
    let mut prev: Option<&std::sync::Arc<crate::shader::PipelineConfig>> = None;
    // `batches`: draws left after merging each run of back-to-back draws that change no state (same pipeline config,
    // uniforms, textures, matrix slot, viewport and scissor), the Source Port's per-display-list primitive merge.
    let mut batches = 0u32;
    let mut copies = 0u32;
    let mut missing = 0u32;
    let mut direct = 0u32;
    let mut prev_d: Option<&DrawCmd> = None;
    let mut last_copy = 0usize;
    let dump = std::env::var("MELEE_GX_DRAWDUMP").ok().and_then(|v| v.parse::<u64>().ok()) == Some(frame);
    for (di, d) in draws.iter().enumerate() {
        if d.copy.is_none() && d.config.shader.attrs[GX_VA_POS as usize].attr_type == GX_DIRECT as u8 {
            direct += 1;
        }
        if dump {
            let f = |o: usize| if d.verts.len() >= o + 4 { f32::from_be_bytes([d.verts[o], d.verts[o + 1], d.verts[o + 2], d.verts[o + 3]]) } else { f32::NAN };
            eprintln!("DD {di} prim {:#x} n {} fmt {} vlen {} p0 {:.1} {:.1} {:.1} tex {:#x} t0 {}x{}f{} blend {} {} {} z {} {} acmp {:?} stages {} vp {:?} pnmtx {} attrs {:?}", d.prim, d.vtx_count, d.fmt, d.verts.len(), f(0), f(4), f(8), d.info.sampled_textures, d.textures[0].width(), d.textures[0].height(), d.textures[0].format(), d.config.blend_mode, d.config.blend_fac_src, d.config.blend_fac_dst, d.config.depth_compare, d.config.depth_func, d.config.shader.alpha_compare, d.config.shader.tev_stage_count, (d.render_viewport.left, d.render_viewport.width), d.current_pn_mtx, d.config.shader.attrs.iter().map(|a| a.attr_type).collect::<Vec<_>>());
        }
        if (d.prim == 0xA8 || d.prim == 0xB0 || d.prim == 0xB8) && frame % 120 == 0 && std::env::var_os("MELEE_GX_LINELOG").is_some() {
            eprintln!("gx line frame {frame} draw {di} prim {:#x} verts {} fmt {} line_mode {} tex {:#x} vtx {:02x?}", d.prim, d.vtx_count, d.fmt, d.info.line_mode, d.info.sampled_textures, &d.verts[..d.verts.len().min(64)]);
        }
        if let Some(c) = d.copy.as_deref() {
            copies += 1;
            prev_d = None;
            if std::env::var_os("MELEE_GX_COPYLOG").is_some() && frame % 120 == 0 {
                eprintln!("gx copy frame {frame} at draw {di} (+{}) dest {:#x} src {:?} dst {}x{} fmt {:#x} half {} clear {} alpha {}", di - last_copy, c.dest, c.src, c.dst_w, c.dst_h, c.fmt, c.half, c.clear, c.efb_alpha);
                for k in last_copy..di {
                    let e = &draws[k];
                    if e.copy.is_none() {
                        eprintln!("   draw {k} prim {:#x} verts {} tex {:#x} stages {} vp {:?} cull {} zcmp {} blend {}", e.prim, e.vtx_count, e.info.sampled_textures, e.config.shader.tev_stage_count, e.render_viewport, e.config.cull_mode, e.config.depth_compare, e.config.blend_mode);
                        if k == last_copy + 1 && std::env::var_os("MELEE_GX_COPYLOG_TEV").is_some() {
                            for t in 0..e.config.shader.tev_stage_count as usize { eprintln!("     TEV {t}: {:?}", e.config.shader.tev_stages[t]); }
                            eprintln!("     ALPHACMP {:?} blend {} {} {} chans {:?}", e.config.shader.alpha_compare, e.config.blend_fac_src, e.config.blend_fac_dst, e.config.blend_op, &e.config.shader.color_channels[..2]);
                            let t0 = &e.textures[0];
                            eprintln!("     TEX0 {}x{} fmt {} data {:?} guest {:#x} verts {:02x?} uniform {}", t0.width(), t0.height(), t0.format(), t0.data.as_ref().map(|d| d.len()), t0.guest, &e.verts[..e.verts.len().min(40)], e.uniform.len());
                        }
                    }
                }
            }
            last_copy = di + 1;
            continue;
        }
        let same = prev_d.is_some_and(|p| {
            (std::sync::Arc::ptr_eq(&p.config, &d.config) || *p.config == *d.config)
                && p.uniform == d.uniform
                && p.current_pn_mtx == d.current_pn_mtx
                && p.render_viewport == d.render_viewport
                && p.render_scissor == d.render_scissor
                && (0..MAX_TEXTURES).all(|m| p.textures[m].tex_obj_id == d.textures[m].tex_obj_id && p.textures[m].guest == d.textures[m].guest)
        });
        if !same {
            batches += 1;
        }
        prev_d = Some(d);
        verts += d.vtx_count as u64;
        for m in 0..MAX_TEXTURES {
            if d.info.sampled_textures & (1 << m) != 0 {
                let t = &d.textures[m];
                if t.data.is_none() {
                    missing += 1;
                    if std::env::var_os("MELEE_GX_MISSLOG").is_some() && frame % 60 == 0 {
                        eprintln!("gx missing tex frame {frame} map {m} {}x{} fmt {} guest {:#x}", t.width(), t.height(), t.format(), t.guest);
                    }
                }
                tex.insert((t.data.as_ref().map_or(0, |x| x.as_ptr() as usize), t.image0, t.tlut));
            }
        }
        if prev.map_or(true, |p| !std::sync::Arc::ptr_eq(p, &d.config) && **p != *d.config) {
            changes += 1;
        }
        prev = Some(&d.config);
        if !cfgs.iter().any(|c| std::sync::Arc::ptr_eq(c, &d.config) || ***c == *d.config) {
            cfgs.push(&d.config);
        }
    }
    if let Ok(mut w) = out.lock() {
        let _ = writeln!(w, "{frame},{},{},{},{changes},{verts},{batches},{copies},{missing},{direct}", draws.len() as u32 - copies, tex.len(), cfgs.len());
        let _ = w.flush();
    }
}

/// The MSAA counts (bit n = n samples) every EFB attachment format supports on the device the renderer created; 0
/// until a renderer exists. The settings overlay offers only these.
pub static SUPPORTED_MSAA: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Bit n set when n samples work for both EFB attachment formats on a device with `features` from `adapter`.
fn supported_msaa_mask(adapter: &wgpu::Adapter, features: wgpu::Features) -> u32 {
    let flags = |f: wgpu::TextureFormat| {
        if features.contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES) {
            adapter.get_texture_format_features(f).flags
        } else {
            f.guaranteed_format_features(features).flags
        }
    };
    let mut m = 1 << 1;
    for n in [2u32, 4, 8] {
        if [COLOR_FORMAT, DEPTH_FORMAT].iter().all(|&f| flags(f).sample_count_supported(n)) {
            m |= 1 << n;
        }
    }
    m
}

/// The largest anisotropy the renderer uses ([`aniso_limit`]: 16, or 1 without anisotropic filtering or in low-spec
/// mode); 0 until a renderer exists. The settings overlay offers only the levels up to it.
pub static SUPPORTED_ANISO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The renderer's anisotropy cap: 16 on a device with anisotropic filtering, 1 without; low-spec mode (integrated
/// GPUs, the double-click start) forces 1 unless the player named a level (`explicit`), as it does MSAA.
pub fn aniso_limit(device: bool, lowspec: bool, explicit: bool) -> u32 {
    if !device || (lowspec && !explicit) {
        1
    } else {
        16
    }
}

/// The largest power of two in 1..=16 not above `want` nor `max`; 1 for 0.
pub fn clamp_aniso(want: u32, max: u32) -> u32 {
    [16u32, 8, 4, 2, 1].into_iter().find(|&n| n <= want && n <= max.max(1)).unwrap_or(1)
}

/// The largest supported count (`mask` as [`SUPPORTED_MSAA`]) not above `want`; 1 when none is.
pub fn clamp_msaa(want: u32, mask: u32) -> u32 {
    [8u32, 4, 2, 1].into_iter().find(|&n| n <= want && mask >> n & 1 != 0).unwrap_or(1)
}

/// The EFB colour (single-sample: the resolve target with MSAA), the depth (`samples`) and, with MSAA, the
/// multisampled colour target, all `w` x `h`.
fn make_targets(device: &wgpu::Device, w: u32, h: u32, samples: u32) -> (wgpu::Texture, wgpu::Texture, Option<wgpu::Texture>) {
    let mk = |format, usage, label, n| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: n,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let color = mk(
        COLOR_FORMAT,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
        "GX EFB color",
        1,
    );
    let depth = mk(DEPTH_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, "GX EFB depth", samples);
    let msaa = (samples > 1).then(|| mk(COLOR_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT, "GX EFB color (MSAA)", samples));
    (color, depth, msaa)
}

/// Record `draws[range]` of the prepared frame `fc` into `pass` (an EFB pass; redundant state changes skipped).
fn record_draws(pass: &mut wgpu::RenderPass<'_>, fc: &FrameCache, draws: &[DrawCmd], range: std::ops::Range<usize>, (width, height, kx, ky): (u32, u32, f32, f32)) {
    let (Some(sbg), Some(gi), Some((ubg, _))) = (fc.storage_bg.as_ref(), fc.gi.as_ref(), fc.uniform_bg.as_ref()) else { return };
    if range.is_empty() {
        return;
    }
    pass.set_bind_group(0, sbg, &[]);
    pass.set_index_buffer(gi.buf.slice(..), wgpu::IndexFormat::Uint16);
    let (w, h) = (width as f32, height as f32);
    // Logical GX pixels -> target pixels: `kx == ky == scale` at 4:3; a widescreen target stretches x, as Aurora's
    // map_logical_viewport / map_logical_scissor do. Scissor edges snap outward to whole pixels.
    let edge = |v: i32, k: f32, up: bool, max: u32| -> u32 {
        let f = v as f32 * k;
        (if up { f.ceil() } else { f.floor() }).clamp(0.0, max as f32) as u32
    };
    let mut cur_vp = [f32::NAN; 6];
    let mut cur_sc = [u32::MAX; 4];
    let mut cur_pipe: Option<&wgpu::RenderPipeline> = None;
    let mut cur_tex: Option<&wgpu::BindGroup> = None;
    let mut cur_blend = f64::NAN;
    let mut cur_uoff = u32::MAX;
    let mut cur_imm: Option<&[u8; 64]> = None;
    for i in range {
        let d = &draws[i];
        let pd = &fc.draws[i];
        let (Some(p), Some(tex_bg)) = (pd.pipeline.as_ref(), pd.tex_bg.as_ref()) else { continue };
        let sc = d.render_scissor;
        let sx = edge(sc.x, kx, false, width);
        let sy = edge(sc.y, ky, false, height);
        let sw = edge(sc.x + sc.width.max(0), kx, true, width).saturating_sub(sx);
        let sh = edge(sc.y + sc.height.max(0), ky, true, height).saturating_sub(sy);
        if sw == 0 || sh == 0 {
            continue;
        }
        let vp = d.render_viewport;
        let left = (vp.left * kx).clamp(0.0, w);
        let top = (vp.top * ky).clamp(0.0, h);
        let v = [left, top, (vp.width * kx).min(w - left).max(1.0), (vp.height * ky).min(h - top).max(1.0), 1.0 - vp.zfar, 1.0 - vp.znear];
        if v.iter().zip(cur_vp.iter()).any(|(a, b)| a.to_bits() != b.to_bits()) {
            pass.set_viewport(v[0], v[1], v[2], v[3], v[4], v[5]);
            cur_vp = v;
        }
        if [sx, sy, sw, sh] != cur_sc {
            pass.set_scissor_rect(sx, sy, sw, sh);
            cur_sc = [sx, sy, sw, sh];
        }
        if cur_pipe.is_none_or(|c| c != p) {
            pass.set_pipeline(p);
            cur_pipe = Some(p);
            cur_imm = None;
        }
        if pd.uoff != cur_uoff {
            pass.set_bind_group(1, ubg, &[pd.uoff]);
            cur_uoff = pd.uoff;
        }
        if cur_tex.is_none_or(|c| c != tex_bg) {
            pass.set_bind_group(2, tex_bg, &[]);
            cur_tex = Some(tex_bg);
        }
        // push constants persist across draws; re-sent when they differ or a pipeline was bound
        if cur_imm != Some(&pd.imm) {
            match fc.imm_bg.as_ref() {
                Some(ibg) => pass.set_bind_group(3, ibg, &[pd.ioff]),
                None => pass.set_push_constants(wgpu::ShaderStages::VERTEX_FRAGMENT, 0, &pd.imm),
            }
            cur_imm = Some(&pd.imm);
        }
        if d.config.dst_alpha != u32::MAX {
            let a = d.config.dst_alpha as f64 / 255.0;
            if a.to_bits() != cur_blend.to_bits() {
                pass.set_blend_constant(wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a });
                cur_blend = a;
            }
        }
        if !d.indexed() {
            pass.draw(0..pd.count, 0..d.instance_count);
        } else {
            pass.draw_indexed(pd.first_index..pd.first_index + pd.count, 0, 0..d.instance_count);
        }
    }
}

/// Below-normal priority for a background compile thread: never ahead of the game thread or its window.
fn lower_thread_priority() {
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut core::ffi::c_void;
            fn SetThreadPriority(h: *mut core::ffi::c_void, p: i32) -> i32;
        }
        // SAFETY: plain Win32 calls on this thread's own pseudo-handle.
        unsafe { SetThreadPriority(GetCurrentThread(), -1) };
    }
}

#[cfg(test)]
mod lowspec_tests {
    use super::*;
    use wgpu::DeviceType::*;

    /// Draws of a stride that is no multiple of 4, joined into one (seen in the credits): the upload and the next
    /// draw's vertices still start on a word. wgpu refuses the write otherwise, and the game closes.
    #[test]
    fn joined_vertices_end_on_a_word() {
        let draw = |n: u32, class: u32| {
            let mut config = crate::shader::populate_pipeline_config(&crate::state::GxState::default(), GX_TRIANGLES, 0);
            config.shader.vtx_stride = 6;
            let copy = crate::draw::EfbCopy { dest: 0, src: [0; 4], dst_w: 0, dst_h: 0, fmt: 0, half: false, clear: false, clear_color: Default::default(), clear_depth: 0.0, efb_alpha: false };
            let mut d = DrawCmd::copy_marker(std::sync::Arc::new(config), copy);
            (d.copy, d.instance_count, d.class, d.vtx_count, d.verts) = (None, 1, class, n, vec![1; n as usize * 6]);
            d
        };
        let pk = pack(&[draw(4, 0), draw(3, 0), draw(4, 1), draw(3, 1)]);
        assert_eq!(pk.draws.iter().map(|d| d.merged).collect::<Vec<_>>(), [false, true, false, true]);
        assert_eq!(pk.draws[2].imm[..4], 44u32.to_le_bytes());
        assert_eq!(pk.vbuf.len(), 88);
    }

    #[test]
    fn picks_integrated_adapters() {
        assert!(is_lowspec_adapter(IntegratedGpu, "Intel(R) UHD Graphics 630", false));
        assert!(is_lowspec_adapter(Other, "Intel(R) UHD Graphics 630", false));
        assert!(is_lowspec_adapter(Other, "Intel(R) Iris(R) Xe Graphics", false));
        assert!(is_lowspec_adapter(Other, "AMD Radeon(TM) Graphics", false));
        assert!(!is_lowspec_adapter(DiscreteGpu, "NVIDIA GeForce RTX 5070", false));
        assert!(!is_lowspec_adapter(DiscreteGpu, "Intel(R) Arc(TM) A770", false));
        assert!(!is_lowspec_adapter(Other, "NVIDIA GeForce RTX 5070", false));
        assert!(!is_lowspec_adapter(Cpu, "llvmpipe", false));
        assert!(is_lowspec_adapter(DiscreteGpu, "anything", true));
    }

    /// Every GX filter pair makes a valid sampler at every anisotropy (wgpu rejects anisotropy on a non-linear filter),
    /// and a live change drops the cached samplers. Needs a GPU (skipped without one, as tests/render.rs).
    #[test]
    fn every_filter_takes_every_anisotropy() {
        let mut r = match Renderer::new(64, 64) {
            Ok(r) => r,
            Err(e) if std::env::var("MELEE_GX_REQUIRE_GPU").as_deref() != Ok("1") => return eprintln!("SKIPPED: no GPU renderer ({e})"),
            Err(e) => panic!("{e}"),
        };
        use crate::api::Gx;
        let filters = [GX_NEAR, GX_LINEAR, GX_NEAR_MIP_NEAR, GX_LIN_MIP_NEAR, GX_NEAR_MIP_LIN, GX_LIN_MIP_LIN];
        for n in [1, 2, 4, 8, 16] {
            let before = r.aniso;
            assert_eq!(r.set_anisotropy(n), clamp_aniso(n, r.aniso_max));
            assert!(r.aniso == before || r.samplers.is_empty(), "a change drops the cache");
            r.device.push_error_scope(wgpu::ErrorFilter::Validation);
            for &min in &filters {
                for &mag in &[GX_NEAR, GX_LINEAR] {
                    let mut o = TexObj::default();
                    Gx::init_tex_obj_lod(&mut o, min, mag, 0.0, 4.0, 0.0, false, false, crate::consts::GX_ANISO_1);
                    r.sampler(&o);
                }
            }
            let err = pollster::block_on(r.device.pop_error_scope());
            assert!(err.is_none(), "anisotropy {n}: {err:?}");
        }
    }

    #[test]
    fn anisotropy_rounds_down_to_a_level_the_device_takes() {
        assert_eq!([0, 1, 2, 3, 4, 7, 8, 15, 16, 64].map(|n| clamp_aniso(n, 16)), [1, 1, 2, 2, 4, 4, 8, 8, 16, 16]);
        // a device without anisotropic filtering (max 1), and a 0 (no renderer yet) max
        assert_eq!(clamp_aniso(16, 1), 1);
        assert_eq!(clamp_aniso(4, 0), 1);
        assert_eq!(clamp_aniso(16, 8), 8);
    }

    #[test]
    fn lowspec_forces_anisotropy_off_unless_asked() {
        assert_eq!(aniso_limit(true, false, false), 16);
        assert_eq!(aniso_limit(true, true, false), 1);
        assert_eq!(aniso_limit(true, true, true), 16);
        assert_eq!(aniso_limit(false, false, true), 1);
        // a saved 16x then runs (and shows) as off
        assert_eq!(clamp_aniso(16, aniso_limit(true, true, false)), 1);
    }

    #[test]
    fn scale_caps_at_two_and_fits_the_window() {
        // 1080p borderless widescreen (853 logical columns): auto 3 -> 2
        assert_eq!(lowspec_scale_capped(3, 1920, 1080, 853, 2), 2);
        // 1366x768: auto 2 would be 960 lines > 768 -> 1
        assert_eq!(lowspec_scale_capped(2, 1366, 768, 853, 2), 1);
        // 720p: 1
        assert_eq!(lowspec_scale_capped(2, 1280, 720, 853, 2), 1);
        // 4K: capped at 2
        assert_eq!(lowspec_scale_capped(4, 3840, 2160, 853, 2), 2);
        // tiny window never below 1
        assert_eq!(lowspec_scale_capped(1, 320, 240, 640, 2), 1);
        // UHD 630 class: 1x even at 1080p and 4K
        assert_eq!(lowspec_cap("Intel(R) UHD Graphics 630"), 1);
        assert_eq!(lowspec_cap("Intel(R) HD Graphics 4600"), 1);
        assert_eq!(lowspec_cap("Intel(R) UHD Graphics 770"), 1);
        assert_eq!(lowspec_cap("Intel(R) Iris(R) Xe Graphics"), 2);
        assert_eq!(lowspec_cap("AMD Radeon(TM) Graphics"), 2);
        assert_eq!(lowspec_scale_capped(3, 1920, 1080, 853, 1), 1);
        assert_eq!(lowspec_scale_capped(4, 3840, 2160, 853, 1), 1);
    }
}
