//! UI text: real fonts as signed-distance glyphs on the UI atlas (gd-ui-v1.1).
//!
//! A monochrome Noto Emoji subset supplies missing chat emoji for every face, including SIS.
//! Eight primary faces ship with the host (rust/melee_gx/assets/fonts, SIL OFL 1.1, subset by
//! tools/rust-port/fonts/subset_fonts.py): Inter Regular/Bold, JetBrains Mono Regular/Bold, and the `FACE_DISPLAY` ..
//! `FACE_TAG` faces below. Every glyph of the fixed set (ASCII, Latin-1, kit symbols and chat emoji) is rasterized once, when the atlas is built, at 2x supersampling and turned
//! into a single-channel SDF tile (`SDF_EM` texels per em, `SDF_RANGE` texels of spread) in the atlas alpha. The
//! shader decodes it with a linear sampler (instance flag [`crate::ui::Q_SDF`]), so one tile serves every size and DPI
//! and text stays inside the single UI batch.
//!
//! Layout is table lookups only: per-face advances, bearings and an ASCII kern table baked at build. Laying out a
//! string never allocates and never touches the font files again.

use crate::ui::{glyph_char, Atlas, AtlasRect, ATLAS, LEGACY_GLYPHS, N_GLYPHS};
use ab_glyph::{Font, FontRef, ScaleFont};

pub const FACE_SANS: usize = 0;
pub const FACE_SANS_BOLD: usize = 1;
pub const FACE_MONO: usize = 2;
pub const FACE_MONO_BOLD: usize = 3;
/// Envoy V3 (envoy-v3-ui.md): Bricolage Grotesque ExtraBold (names, numbers, headlines) and Source Sans 3 Bold
/// (sentences), both SIL OFL 1.1, selected by the style bits `TEXT_DISPLAY` / `TEXT_BODY`.
pub const FACE_DISPLAY: usize = 4;
pub const FACE_BODY: usize = 5;
/// The set flow's broadcast look: Barlow Condensed Bold (plates, prompts) and Hasklig Bold (numbers, tags), both SIL
/// OFL 1.1, selected by the style bits `TEXT_BROADCAST` / `TEXT_TAG`.
pub const FACE_BROADCAST: usize = 6;
pub const FACE_TAG: usize = 7;
/// Melee's own menu font (the SIS glyphs of the player's disc, `HSD_SisLib_FontAtlas`), selected by `TEXT_SIS`. Built
/// from the disc at run time ([`set_sis_source`], [`install_sis`]); until then (or without a disc) it is the sans face.
pub const FACE_SIS: usize = 8;
pub const N_FACES: usize = 9;
/// The faces made from bundled font files (every face but [`FACE_SIS`]).
const N_FILES: usize = 8;

static FONT_FILES: [&[u8]; N_FILES] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../assets/fonts/BricolageGrotesque-ExtraBold.ttf"),
    include_bytes!("../assets/fonts/SourceSans3-Bold.otf"),
    include_bytes!("../assets/fonts/BarlowCondensed-Bold.ttf"),
    include_bytes!("../assets/fonts/Hasklig-Bold.ttf"),
];

/// The bundled font file of face `face` (`FACE_*`): the bin's setup window draws its text with these too.
pub fn font_file(face: usize) -> &'static [u8] {
    FONT_FILES[face]
}

/// SDF tile resolution: texels per em, and the distance spread (texels each side of the edge).
/// 48 texels per em (uiquality; it was 24): large text (a 40-unit percent at 4K is 180 px) keeps its corners, and
/// small text is minified through the atlas mip chain instead of skipping texels. The supersampled raster is the same
/// 96 px per em as before, so building the faces costs the same.
pub const SDF_EM: f32 = 48.0;
pub const SDF_RANGE: f32 = 6.0;
const SS: usize = 2;

/// ASCII printable chars get pair kerning (index = char - 0x20).
const KN: usize = 95;

/// One glyph of one face, in em units relative to the pen on the baseline (y down).
#[derive(Clone, Copy, Debug, Default)]
pub struct Glyph {
    pub tile: AtlasRect,
    /// Tile top-left offset from the pen.
    pub ox: f32,
    pub oy: f32,
    pub adv: f32,
}

pub struct Face {
    pub glyphs: [Glyph; N_GLYPHS],
    /// Cap height (em), for centering text in its line box.
    pub cap: f32,
    kern: Box<[f32]>,
}

impl Face {
    #[inline]
    pub fn kern(&self, a: char, b: char) -> f32 {
        let (a, b) = (a as u32, b as u32);
        if self.kern.is_empty() || !(0x20..0x7F).contains(&a) || !(0x20..0x7F).contains(&b) {
            return 0.0;
        }
        self.kern[(a - 0x20) as usize * KN + (b - 0x20) as usize]
    }
}

/// A resolved text style: pixel size (line height), face, uppercase.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub face: usize,
    pub upper: bool,
}

impl TextStyle {
    pub fn new(size: f32, bold: bool, mono: bool) -> TextStyle {
        TextStyle { size, face: (mono as usize) * 2 + bold as usize, upper: false }
    }
}

/// Reusable scratch for building tiles (only used while the atlas is built).
#[derive(Default)]
struct Scratch {
    cov: Vec<f32>,
    f: Vec<f32>,
    din: Vec<f32>,
    dout: Vec<f32>,
    v: Vec<usize>,
    z: Vec<f32>,
    d1: Vec<f32>,
}

/// Felzenszwalb-Huttenlocher 1D squared distance transform of `f` (n values) into `d`.
fn edt1(f: &[f32], d: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let n = f.len();
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    for q in 1..n {
        loop {
            let p = v[k];
            let s = ((f[q] + (q * q) as f32) - (f[p] + (p * p) as f32)) / (2.0 * q as f32 - 2.0 * p as f32);
            if s <= z[k] && k > 0 {
                k -= 1;
                continue;
            }
            if s <= z[k] {
                // k == 0 and the new parabola dominates everywhere
                v[0] = q;
                z[0] = f32::NEG_INFINITY;
                z[1] = f32::INFINITY;
                break;
            }
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = f32::INFINITY;
            break;
        }
    }
    k = 0;
    for (q, dq) in d.iter_mut().enumerate().take(n) {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let p = v[k];
        let dx = q as f32 - p as f32;
        *dq = dx * dx + f[p];
    }
}

/// 2D squared EDT: distance of every cell to the nearest cell where `seed(i)` holds.
fn edt2(s: &mut Scratch, w: usize, h: usize, inside: bool, out_is_din: bool) {
    const BIG: f32 = 1.0e12;
    let n = w.max(h);
    s.f.resize(n, 0.0);
    s.d1.resize(n, 0.0);
    s.v.resize(n + 1, 0);
    s.z.resize(n + 2, 0.0);
    let mut out = std::mem::take(if out_is_din { &mut s.din } else { &mut s.dout });
    out.clear();
    out.resize(w * h, 0.0);
    for (i, o) in out.iter_mut().enumerate() {
        *o = if (s.cov[i] >= 0.5) == inside { 0.0 } else { BIG };
    }
    for x in 0..w {
        for y in 0..h {
            s.f[y] = out[y * w + x];
        }
        edt1(&s.f[..h], &mut s.d1[..h], &mut s.v, &mut s.z);
        for y in 0..h {
            out[y * w + x] = s.d1[y];
        }
    }
    for y in 0..h {
        s.f[..w].copy_from_slice(&out[y * w..y * w + w]);
        edt1(&s.f[..w], &mut s.d1[..w], &mut s.v, &mut s.z);
        out[y * w..y * w + w].copy_from_slice(&s.d1[..w]);
    }
    if out_is_din {
        s.din = out;
    } else {
        s.dout = out;
    }
}

/// The SDF tile of the coverage in `s.cov` (`w` x `h` supersampled px, a multiple of [`SS`]) on `atlas`.
fn sdf_tile(atlas: &mut Atlas, s: &mut Scratch, w: usize, h: usize) -> Option<AtlasRect> {
    let (tw, th) = (w / SS, h / SS);
    edt2(s, w, h, true, true); // distance to the nearest inside cell
    edt2(s, w, h, false, false); // distance to the nearest outside cell
    let r = atlas.alloc(tw as u16, th as u16)?;
    let range_hi = SDF_RANGE * SS as f32;
    for ty in 0..th {
        for tx in 0..tw {
            let mut acc = 0.0;
            for sy in 0..SS {
                for sx in 0..SS {
                    let o = (ty * SS + sy) * w + tx * SS + sx;
                    // signed distance in hi px, positive inside
                    acc += if s.cov[o] >= 0.5 { s.dout[o].sqrt() - 0.5 } else { 0.5 - s.din[o].sqrt() };
                }
            }
            let d = acc / (SS * SS) as f32;
            let a = (0.5 + d / (2.0 * range_hi)).clamp(0.0, 1.0);
            let o = (((r.y as usize + ty) * ATLAS as usize) + r.x as usize + tx) * 4;
            // premultiplied white: the page's format
            let a8 = (a * 255.0 + 0.5) as u8;
            atlas.px[o..o + 4].copy_from_slice(&[a8, a8, a8, a8]);
        }
    }
    atlas.mark_pub(r);
    Some(r)
}


/// One glyph's SDF tile, rasterized off the atlas (alpha, `tw` x `th`), and its placement in em units.
#[derive(Default)]
struct RasterGlyph {
    /// false: the face lacks the char (the fallback face's glyph is used).
    has: bool,
    tw: usize,
    th: usize,
    sdf: Vec<u8>,
    ox: f32,
    oy: f32,
    adv: f32,
}

/// A face rasterized but not yet on the atlas: the tiles are made in parallel, placed in face order after.
struct RasterFace {
    glyphs: Vec<RasterGlyph>,
    cap: f32,
    kern: Box<[f32]>,
}

fn raster_face(idx: usize, s: &mut Scratch) -> RasterFace {
    raster_font(FONT_FILES[idx], s)
}

fn raster_font(data: &[u8], s: &mut Scratch) -> RasterFace {
    let font = FontRef::try_from_slice(data).expect("bundled UI font");
    let upem = font.units_per_em().unwrap_or(1000.0);
    let hi = SDF_EM * SS as f32; // supersampled px per em
    let sf = font.as_scaled(ab_glyph::PxScale::from(hi * font.height_unscaled() / upem));
    let pad = (SDF_RANGE as usize + 1) * SS;
    let mut glyphs = Vec::with_capacity(N_GLYPHS);
    for i in 0..N_GLYPHS {
        let c = glyph_char(i);
        let gid = font.glyph_id(c);
        if gid.0 == 0 {
            glyphs.push(RasterGlyph::default());
            continue;
        }
        let adv = sf.h_advance(gid) / hi;
        let Some(og) = font.outline_glyph(gid.with_scale_and_position(sf.scale(), ab_glyph::point(0.0, 0.0))) else {
            glyphs.push(RasterGlyph { has: true, adv, ..Default::default() });
            continue;
        };
        let b = og.px_bounds();
        let (x0, y0) = (b.min.x.floor() as i32 - pad as i32, b.min.y.floor() as i32 - pad as i32);
        let bw = (b.max.x.ceil() as i32 - x0) as usize + pad;
        let bh = (b.max.y.ceil() as i32 - y0) as usize + pad;
        let (tw, th) = (bw.div_ceil(SS), bh.div_ceil(SS));
        let (w, h) = (tw * SS, th * SS);
        s.cov.clear();
        s.cov.resize(w * h, 0.0);
        let (offx, offy) = ((b.min.x.floor() as i32 - x0) as usize, (b.min.y.floor() as i32 - y0) as usize);
        og.draw(|x, y, v| {
            let (px, py) = (x as usize + offx, y as usize + offy);
            if px < w && py < h {
                s.cov[py * w + px] = v;
            }
        });
        edt2(s, w, h, true, true); // distance to the nearest inside cell
        edt2(s, w, h, false, false); // distance to the nearest outside cell
        let range_hi = SDF_RANGE * SS as f32;
        let mut sdf = vec![0u8; tw * th];
        for ty in 0..th {
            for tx in 0..tw {
                let mut acc = 0.0;
                for sy in 0..SS {
                    for sx in 0..SS {
                        let o = (ty * SS + sy) * w + tx * SS + sx;
                        // signed distance in hi px, positive inside
                        acc += if s.cov[o] >= 0.5 { s.dout[o].sqrt() - 0.5 } else { 0.5 - s.din[o].sqrt() };
                    }
                }
                let d = acc / (SS * SS) as f32;
                let a = (0.5 + d / (2.0 * range_hi)).clamp(0.0, 1.0);
                sdf[ty * tw + tx] = (a * 255.0 + 0.5) as u8;
            }
        }
        glyphs.push(RasterGlyph { has: true, tw, th, sdf, ox: x0 as f32 / hi, oy: y0 as f32 / hi, adv });
    }
    let cap = font.glyph_bounds(&ab_glyph::Glyph { id: font.glyph_id('H'), scale: sf.scale(), position: ab_glyph::point(0.0, 0.0) }).min.y / -hi;
    let mut kern;
    {
        let ids: Vec<_> = (0x20u8..0x7F).map(|c| font.glyph_id(c as char)).collect();
        let mut any = false;
        kern = vec![0.0f32; KN * KN];
        for (a, &ia) in ids.iter().enumerate() {
            for (b, &ib) in ids.iter().enumerate() {
                let k = sf.kern(ia, ib) / hi;
                any |= k != 0.0;
                kern[a * KN + b] = k;
            }
        }
        if !any {
            kern.clear();
        }
    }
    RasterFace { glyphs, cap, kern: kern.into_boxed_slice() }
}

/// Put a rasterized face's tiles on `atlas` (chars it lacks take `fallback`'s glyphs).
fn place_face(atlas: &mut Atlas, rf: &RasterFace, fallback: Option<&Face>) -> Face {
    let mut glyphs = [Glyph::default(); N_GLYPHS];
    for (i, (slot, g)) in glyphs.iter_mut().zip(&rf.glyphs).enumerate() {
        if !g.has {
            if let Some(fb) = fallback {
                *slot = fb.glyphs[i];
            }
            continue;
        }
        *slot = Glyph { adv: g.adv, ..Default::default() };
        if g.tw == 0 {
            continue;
        }
        let Some(r) = atlas.alloc(g.tw as u16, g.th as u16) else { continue };
        for ty in 0..g.th {
            for tx in 0..g.tw {
                let o = (((r.y as usize + ty) * ATLAS as usize) + r.x as usize + tx) * 4;
                // premultiplied white: the page's format
                let a8 = g.sdf[ty * g.tw + tx];
                atlas.px[o..o + 4].copy_from_slice(&[a8, a8, a8, a8]);
            }
        }
        atlas.mark_pub(r);
        *slot = Glyph { tile: r, ox: g.ox, oy: g.oy, adv: g.adv };
    }
    Face { glyphs, cap: rf.cap, kern: rf.kern.clone() }
}

/// Build the faces onto `atlas`. The tiles are rasterized on a few threads (one face per job; the eight faces cost
/// ~35 ms each on one core), then placed in a fixed order, so the page is the same as a one-thread build: mono first
/// (it carries the symbols the sans faces lack), then the faces that fall back to it.
pub fn build_faces(atlas: &mut Atlas) -> [Face; N_FACES] {
    build_faces_inner(atlas, true)
}

fn build_faces_inner(atlas: &mut Atlas, emoji: bool) -> [Face; N_FACES] {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out: Vec<std::sync::Mutex<Option<RasterFace>>> = (0..N_FILES).map(|_| std::sync::Mutex::new(None)).collect();
    let work = || {
        let mut s = Scratch::default();
        loop {
            let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if k >= N_FILES {
                break;
            }
            *out[k].lock().unwrap() = Some(raster_face(k, &mut s));
        }
    };
    let n = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(1).clamp(1, N_FILES);
    std::thread::scope(|sc| {
        for _ in 1..n {
            sc.spawn(work);
        }
        work();
    });
    let rf: Vec<RasterFace> = out.into_iter().map(|m| m.into_inner().unwrap().expect("face rasterized")).collect();
    let mono = place_face(atlas, &rf[FACE_MONO], None);
    let mono_b = place_face(atlas, &rf[FACE_MONO_BOLD], Some(&mono));
    let sans = place_face(atlas, &rf[FACE_SANS], Some(&mono));
    let sans_b = place_face(atlas, &rf[FACE_SANS_BOLD], Some(&mono_b));
    let disp = place_face(atlas, &rf[FACE_DISPLAY], Some(&sans_b));
    let body = place_face(atlas, &rf[FACE_BODY], Some(&sans_b));
    let bcast = place_face(atlas, &rf[FACE_BROADCAST], Some(&sans_b));
    let tag = place_face(atlas, &rf[FACE_TAG], Some(&mono_b));
    let sis = Face { glyphs: sans.glyphs, cap: sans.cap, kern: sans.kern.clone() };
    let mut faces = [sans, sans_b, mono, mono_b, disp, body, bcast, tag, sis];
    if emoji {
        // Append only after the original faces: existing UVs, metrics and pixels stay unchanged.
        // Each selected face gets first refusal; only missing scalar emoji use Noto.
        let rf_emoji = raster_font(include_bytes!("../assets/fonts/NotoEmoji-Regular.ttf"), &mut Scratch::default());
        let fallback = place_face(atlas, &rf_emoji, None);
        for (idx, face) in faces.iter_mut().enumerate() {
            let source = if idx == FACE_SIS { FACE_SANS } else { idx };
            for i in LEGACY_GLYPHS..N_GLYPHS {
                if !rf[source].glyphs[i].has {
                    face.glyphs[i] = fallback.glyphs[i];
                }
            }
        }
    }
    faces
}

/// The disc's menu font as read from main.dol: `tiles` the 287 I4 32x32 glyph textures (0x200 bytes each), `chars`
/// each character the face draws with its tile and its kerning pair (left, right; the SIS draw's `HSD_SisLib_803A84BC`
/// metrics: drawn `l - 1` px to the left, advancing `34 - l - r` px). Disc data: never stored outside the process.
pub struct SisSource {
    pub tiles: Vec<u8>,
    pub chars: Vec<(char, u16, u8, u8)>,
}

static SIS: std::sync::OnceLock<SisSource> = std::sync::OnceLock::new();

/// Hand the disc's font to every atlas (once, from the bin, after the disc is read).
pub fn set_sis_source(s: SisSource) {
    let _ = SIS.set(s);
}

/// Whether the disc's font is known ([`set_sis_source`]).
pub fn sis_available() -> bool {
    SIS.get().is_some()
}

/// One texel (0..1) of SIS tile `t` (GameCube I4: 8x8 blocks of 32 bytes, high nibble first).
fn i4(tiles: &[u8], t: usize, x: usize, y: usize) -> f32 {
    if x >= 32 || y >= 32 {
        return 0.0;
    }
    let block = (y / 8) * 4 + x / 8;
    let o = t * 0x200 + block * 32 + (y % 8) * 4 + (x % 8) / 2;
    let b = tiles.get(o).copied().unwrap_or(0);
    let v = if x % 2 == 0 { b >> 4 } else { b & 15 };
    v as f32 / 15.0
}

/// Build [`FACE_SIS`] on `atlas` from the disc's font, once (false when there is none yet, or it is built already).
/// The 32 px glyphs become SDF tiles like the bundled faces, so the text stays sharp at every size and resolution.
pub fn install_sis(atlas: &mut Atlas, built: &mut bool) -> bool {
    let Some(src) = SIS.get() else { return false };
    if *built {
        return false;
    }
    *built = true;
    let mut s = Scratch::default();
    let hi = SDF_EM * SS as f32; // supersampled px per em; an em is the glyph's 32 px
    let k = hi / 32.0; // supersampled px per glyph px
    let pad = (SDF_RANGE as usize + 1) * SS;
    let n = ((32.0 * k).ceil() as usize + 2 * pad).div_ceil(SS) * SS;
    let mut face = Face { glyphs: atlas.faces[FACE_SANS].glyphs, cap: 0.62, kern: Box::new([]) };
    // the sans face's Latin-1 and symbols stay where the disc has no glyph; their metrics are rescaled to the SIS line
    for &(c, tile, l, r) in &src.chars {
        let i = crate::ui::glyph_index(c);
        if crate::ui::glyph_char(i) != c {
            continue;
        }
        let adv = (34.0 - l as f32 - r as f32).max(1.0) / 32.0;
        if c == ' ' {
            face.glyphs[i] = Glyph { adv: 16.0 / 32.0, ..Default::default() };
            continue;
        }
        s.cov.clear();
        s.cov.resize(n * n, 0.0);
        for y in 0..n {
            for x in 0..n {
                // bilinear sample of the 32 px glyph at this supersampled px's centre
                let gx = (x as f32 - pad as f32 + 0.5) / k - 0.5;
                let gy = (y as f32 - pad as f32 + 0.5) / k - 0.5;
                if gx < -1.0 || gy < -1.0 || gx > 32.0 || gy > 32.0 {
                    continue;
                }
                let (x0, y0) = (gx.floor(), gy.floor());
                let (fx, fy) = (gx - x0, gy - y0);
                let at = |dx: f32, dy: f32| {
                    let (px, py) = (x0 + dx, y0 + dy);
                    if px < 0.0 || py < 0.0 {
                        0.0
                    } else {
                        i4(&src.tiles, tile as usize, px as usize, py as usize)
                    }
                };
                let v = at(0.0, 0.0) * (1.0 - fx) * (1.0 - fy) + at(1.0, 0.0) * fx * (1.0 - fy) + at(0.0, 1.0) * (1.0 - fx) * fy + at(1.0, 1.0) * fx * fy;
                s.cov[y * n + x] = v;
            }
        }
        let Some(rect) = sdf_tile(atlas, &mut s, n, n) else { break };
        // the tile's glyph px 0 sits `pad` supersampled px in; the glyph is drawn `l - 1` px left of the pen, its top
        // on the line top: the baseline is (1 + cap) / 2 em down (`baseline`)
        let ox = -(pad as f32) / hi - (l as f32 - 1.0) / 32.0;
        let oy = -(pad as f32) / hi - (1.0 + face.cap) * 0.5;
        face.glyphs[i] = Glyph { tile: rect, ox, oy, adv };
    }
    atlas.faces[FACE_SIS] = face;
    true
}

/// Line placement: baseline offset from the line top for a line box of `size` (cap height centred).
#[inline]
pub fn baseline(face: &Face, size: f32) -> f32 {
    (size + face.cap * size) * 0.5
}

/// Lay out `s` (one line). Returns (chars that fit, width). `max_w` <= 0: no limit.
pub fn fit(faces: &[Face; N_FACES], st: TextStyle, s: &str, max_w: f32) -> (usize, f32) {
    let f = &faces[st.face];
    let mut w = 0.0f32;
    let mut prev: Option<char> = None;
    let mut n = 0usize;
    for ch in s.chars() {
        if matches!(ch, '\u{fe0e}' | '\u{fe0f}') {
            // Presentation selectors are invisible; this renderer always uses monochrome outlines.
            n += 1;
            continue;
        }
        let ch = if st.upper { ch.to_ascii_uppercase() } else { ch };
        let k = prev.map_or(0.0, |p| f.kern(p, ch));
        let nw = w + (k + f.glyphs[crate::ui::glyph_index(ch)].adv) * st.size;
        if max_w > 0.0 && nw > max_w + 0.01 {
            break;
        }
        w = nw;
        n += 1;
        prev = Some(ch);
    }
    (n, w)
}

/// Emit the glyph quads of the first `n` chars of `s` with the pen at (x, line top y): `emit(rect, uv)`.
pub fn emit(faces: &[Face; N_FACES], st: TextStyle, s: &str, n: usize, x: f32, y: f32, mut out: impl FnMut([f32; 4], [f32; 4])) {
    let f = &faces[st.face];
    let by = y + baseline(f, st.size);
    let mut pen = x;
    let mut prev: Option<char> = None;
    let px = st.size / SDF_EM; // canvas units per tile texel
    for ch in s.chars().take(n) {
        if matches!(ch, '\u{fe0e}' | '\u{fe0f}') {
            continue;
        }
        let ch = if st.upper { ch.to_ascii_uppercase() } else { ch };
        if let Some(p) = prev {
            pen += f.kern(p, ch) * st.size;
        }
        let g = &f.glyphs[crate::ui::glyph_index(ch)];
        if g.tile.w > 0 {
            out([pen + g.ox * st.size, by + g.oy * st.size, g.tile.w as f32 * px, g.tile.h as f32 * px], g.tile.uv());
        }
        pen += g.adv * st.size;
        prev = Some(ch);
    }
}

/// Placeholder faces (no glyphs) while the atlas is being built.
pub fn empty_faces() -> [Face; N_FACES] {
    std::array::from_fn(|_| Face { glyphs: [Glyph::default(); N_GLYPHS], cap: 0.7, kern: Box::new([]) })
}

/// A line of text rasterized as coverage (0..1) in face `face` (`FACE_*`), sized so its capital height is `cap_px`
/// pixels: `(width, height, baseline row, coverage)`, row-major. For art drawn at run time from our own fonts (the
/// online menu's LADDER label, melee/src/ladder_label.rs); not used by the UI's own text, which is SDF.
pub fn coverage(face: usize, text: &str, cap_px: f32) -> Option<(usize, usize, usize, Vec<f32>)> {
    let font = FontRef::try_from_slice(FONT_FILES.get(face)?).ok()?;
    // at a scale of the font's own height, a pixel is a font unit
    let unit = ab_glyph::PxScale::from(font.height_unscaled());
    let cap_units = -font.glyph_bounds(&ab_glyph::Glyph { id: font.glyph_id('H'), scale: unit, position: ab_glyph::point(0.0, 0.0) }).min.y;
    if cap_units <= 0.0 || cap_px <= 0.0 {
        return None;
    }
    // PxScale is the font's height (ascent - descent) in pixels: the scale that gives `cap_px` capitals
    let height = cap_px * font.height_unscaled() / cap_units;
    let sf = font.as_scaled(ab_glyph::PxScale::from(height));
    let (asc, desc) = (sf.ascent().ceil(), (-sf.descent()).ceil());
    let mut pen = 1.0f32;
    let mut glyphs = Vec::new();
    let mut prev = None;
    for ch in text.chars() {
        let id = font.glyph_id(ch);
        if let Some(p) = prev {
            pen += sf.kern(p, id);
        }
        glyphs.push(id.with_scale_and_position(sf.scale(), ab_glyph::point(pen, asc)));
        pen += sf.h_advance(id);
        prev = Some(id);
    }
    let (w, h) = ((pen.ceil() as usize) + 2, (asc + desc) as usize + 2);
    let mut cov = vec![0.0f32; w * h];
    for g in glyphs {
        let Some(og) = font.outline_glyph(g) else { continue };
        let b = og.px_bounds();
        og.draw(|x, y, c| {
            let (px, py) = (b.min.x as i32 + x as i32, b.min.y as i32 + y as i32);
            if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                let v = &mut cov[py as usize * w + px as usize];
                *v = (*v + c).min(1.0);
            }
        });
    }
    Some((w, h, asc as usize, cov))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quads(faces: &[Face; N_FACES], st: TextStyle, text: &str) -> Vec<([f32; 4], [f32; 4])> {
        let mut q = Vec::new();
        let (n, _) = fit(faces, st, text, 0.0);
        emit(faces, st, text, n, 12.0, 20.0, |r, uv| q.push((r, uv)));
        q
    }

    #[test]
    fn chat_emoji_fallback_and_unchanged_ascii() {
        let mut old = Atlas::new();
        let mut new = Atlas::new();
        // Identical allocator starting points; the reference omits the fallback installation.
        let before = build_faces_inner(&mut old, false);
        let after = build_faces_inner(&mut new, true);
        assert_eq!(crate::ui::EMOJI_GLYPHS.chars().count(), N_GLYPHS - LEGACY_GLYPHS);
        let emoji = FontRef::try_from_slice(include_bytes!("../assets/fonts/NotoEmoji-Regular.ttf")).unwrap();
        for ch in crate::ui::EMOJI_GLYPHS.chars() {
            assert_ne!(emoji.glyph_id(ch).0, 0, "{ch}");
            assert_eq!(glyph_char(crate::ui::glyph_index(ch)), ch);
            // Every subset emoji got an atlas tile on every face (the page did not run out).
            for face in after.iter() {
                let g = face.glyphs[crate::ui::glyph_index(ch)];
                assert!(g.tile.w > 0 && g.tile.h > 0 && g.adv > 0.0, "{ch}");
            }
        }
        let ascii: String = (0x20u8..0x7f).map(char::from).collect();
        for face in 0..N_FACES {
            let st = TextStyle { size: 20.0, face, upper: false };
            let text = "gg 🔥👍";
            assert_eq!(fit(&after, st, text, 0.0).0, 5);
            let q = quads(&after, st, text);
            assert_eq!(q.len(), 4, "two letters and two visible emoji, face {face}");
            for (j, ch) in ['🔥', '👍'].into_iter().enumerate() {
                let g = after[face].glyphs[crate::ui::glyph_index(ch)];
                assert!(g.tile.w > 0 && g.tile.h > 0 && g.adv > 0.0);
                assert_ne!(g.tile, after[face].glyphs[crate::ui::glyph_index('?')].tile);
                assert_eq!(q[j + 2].1, g.tile.uv());
                assert!((g.tile.y..g.tile.y + g.tile.h).any(|y| {
                    (g.tile.x..g.tile.x + g.tile.w).any(|x| {
                        new.px[(y as usize * ATLAS as usize + x as usize) * 4 + 3] > 127
                    })
                }), "emoji has real ink: {ch}");
            }
            // The controller quick-word bar is emitted through the same gd-ui TEXT_SIS path.
            for text in [ascii.as_str(), "gg", "gl hf", "one more?", "nice"] {
                assert_eq!(fit(&before, st, text, 0.0), fit(&after, st, text, 0.0));
                assert_eq!(fit(&before, st, text, 60.0), fit(&after, st, text, 60.0));
                assert_eq!(quads(&before, st, text), quads(&after, st, text));
            }
            assert_eq!(fit(&after, st, "❤\u{fe0f}", 0.0).1, fit(&after, st, "❤", 0.0).1);
            assert_eq!(quads(&after, st, "❤\u{fe0f}"), quads(&after, st, "❤"));
        }
        // All legacy glyph tiles, including Latin-1/symbols, retain their exact pixels and metrics.
        for face in 0..N_FACES {
            for i in 0..LEGACY_GLYPHS {
                let (a, b) = (before[face].glyphs[i], after[face].glyphs[i]);
                assert_eq!((a.tile, a.ox, a.oy, a.adv), (b.tile, b.ox, b.oy, b.adv));
                for y in a.tile.y..a.tile.y + a.tile.h {
                    let start = (y as usize * ATLAS as usize + a.tile.x as usize) * 4;
                    let end = start + a.tile.w as usize * 4;
                    assert_eq!(old.px[start..end], new.px[start..end]);
                }
            }
        }
    }
}
