//! The in-scene screens' pictures: a small CPU painter at the select's internal resolution (one pixel a target pixel:
//! crisp at every output size), the disc's Sis font as signed distances (Melee's own lettering at any size, heavy
//! italic, outlined), the disc's menu pictures, and the GX RGBA8 tiles the select scene's render object draws.
//!
//! Coordinates are EFB units relative to the canvas origin; `s` pixels a unit. Colours are `RRGGBBAA`. The canvas is
//! premultiplied f32 while painting; [`Canvas::tiles`] turns it into straight-alpha GX RGBA8 blocks (<= 1024 a side).

use melee_modhost::ui::fighter_art::Pic;

#[derive(Clone)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub s: f32,
    px: Vec<[f32; 4]>,
}

fn rgba(c: u32) -> [f32; 4] {
    let b = c.to_be_bytes();
    [b[0] as f32 / 255.0, b[1] as f32 / 255.0, b[2] as f32 / 255.0, b[3] as f32 / 255.0]
}

fn lerp4(a: [f32; 4], b: [f32; 4], k: f32) -> [f32; 4] {
    [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * k)
}

impl Canvas {
    /// A clear canvas `w` x `h` EFB units at `s` pixels a unit.
    pub fn new(w: f32, h: f32, s: f32) -> Canvas {
        let (pw, ph) = ((w * s).ceil().max(1.0) as usize, (h * s).ceil().max(1.0) as usize);
        Canvas { w: pw, h: ph, s, px: vec![[0.0; 4]; pw * ph] }
    }

    /// Straight colour `c` at coverage `cov` over pixel (x, y).
    #[inline]
    fn blend(&mut self, x: usize, y: usize, c: [f32; 4], cov: f32) {
        let a = c[3] * cov;
        if a <= 0.0 {
            return;
        }
        let p = &mut self.px[y * self.w + x];
        for k in 0..3 {
            p[k] = c[k] * a + p[k] * (1.0 - a);
        }
        p[3] = a + p[3] * (1.0 - a);
    }

    /// The pixel box of an EFB box, clamped.
    fn pbox(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> (usize, usize, usize, usize) {
        let s = self.s;
        let c = |v: f32, m: usize| (v.max(0.0) as usize).min(m);
        (c((x0 * s).floor(), self.w), c((y0 * s).floor(), self.h), c((x1 * s).ceil(), self.w), c((y1 * s).ceil(), self.h))
    }

    /// Paint over a box by a signed distance (EFB units, negative inside) and a colour at a pixel's centre (EFB).
    fn field(&mut self, bx: [f32; 4], d: impl Fn(f32, f32) -> f32, col: impl Fn(f32, f32) -> [f32; 4]) {
        let (x0, y0, x1, y1) = self.pbox(bx[0] - 1.0, bx[1] - 1.0, bx[2] + 1.0, bx[3] + 1.0);
        let s = self.s;
        for y in y0..y1 {
            for x in x0..x1 {
                let (ex, ey) = ((x as f32 + 0.5) / s, (y as f32 + 0.5) / s);
                let cov = (0.5 - d(ex, ey) * s).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(x, y, col(ex, ey), cov);
                }
            }
        }
    }

    /// A rounded box (`r` 0: square), filled `fill`, with an inner edge `edge` `ew` wide.
    pub fn round_box(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, fill: u32, edge: u32, ew: f32) {
        let (cx, cy, hx, hy) = (x + w * 0.5, y + h * 0.5, w * 0.5, h * 0.5);
        let sd = move |px: f32, py: f32| {
            let (qx, qy) = ((px - cx).abs() - hx + r, (py - cy).abs() - hy + r);
            let o = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            o + qx.max(qy).min(0.0) - r
        };
        let f = rgba(fill);
        self.field([x, y, x + w, y + h], sd, |_, _| f);
        if ew > 0.0 && edge & 0xFF != 0 {
            let e = rgba(edge);
            self.field([x, y, x + w, y + h], move |px, py| { let d = sd(px, py); d.max(-(d + ew)) }, |_, _| e);
        }
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32) {
        self.round_box(x, y, w, h, 0.0, c, 0, 0.0);
    }

    /// A box with a vertical gradient `top` .. `bottom`, `mid` at the middle when given (the ribbon).
    pub fn vgrad(&mut self, x: f32, y: f32, w: f32, h: f32, edge: u32, mid: u32) {
        let (e, m) = (rgba(edge), rgba(mid));
        let sd = move |px: f32, py: f32| (x - px).max(px - x - w).max(y - py).max(py - y - h);
        self.field([x, y, x + w, y + h], sd, move |_, py| {
            let k = ((py - y - h * 0.5).abs() / (h * 0.5)).clamp(0.0, 1.0);
            lerp4(m, e, k)
        });
    }

    /// A disc: fill, edge.
    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, fill: u32, edge: u32, ew: f32) {
        let sd = move |px: f32, py: f32| ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r;
        let f = rgba(fill);
        self.field([cx - r, cy - r, cx + r, cy + r], sd, |_, _| f);
        if ew > 0.0 {
            let e = rgba(edge);
            self.field([cx - r, cy - r, cx + r, cy + r], move |px, py| { let d = sd(px, py); d.max(-(d + ew)) }, |_, _| e);
        }
    }

    /// Darken a box (`k` of black over it).
    pub fn dim(&mut self, x: f32, y: f32, w: f32, h: f32, k: f32) {
        self.rect(x, y, w, h, (k.clamp(0.0, 1.0) * 255.0) as u32);
    }

    /// A disc picture into the box `x, y, w, h`, fit to cover it (`cy`: the crop's vertical centre 0..1), bilinear;
    /// `grey`: desaturated; `dark`: darkened by that much. The picture's own pixels, scaled as the select scales its.
    pub fn pic(&mut self, p: &Pic, x: f32, y: f32, w: f32, h: f32, cy: f32, grey: bool, dark: f32) {
        if p.w == 0 || p.h == 0 || p.rgba.len() < (p.w * p.h * 4) as usize {
            return;
        }
        let (pw, ph) = (p.w as f32, p.h as f32);
        // cover: the picture's scale to the box, cropped centred (vertically at `cy`)
        let k = (w / pw).max(h / ph);
        let (sw, sh) = (w / k, h / k);
        let (u0, v0) = ((pw - sw) * 0.5, (ph - sh) * cy.clamp(0.0, 1.0));
        let (x0, y0, x1, y1) = self.pbox(x, y, x + w, y + h);
        let s = self.s;
        for yy in y0..y1 {
            for xx in x0..x1 {
                let (ex, ey) = ((xx as f32 + 0.5) / s, (yy as f32 + 0.5) / s);
                if ex < x || ex >= x + w || ey < y || ey >= y + h {
                    continue;
                }
                let (u, v) = (u0 + (ex - x) / k - 0.5, v0 + (ey - y) / k - 0.5);
                let mut c = sample_pic(p, u, v);
                if grey {
                    let l = c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114;
                    c = [l, l, l, c[3]];
                }
                for i in 0..3 {
                    c[i] *= 1.0 - dark;
                }
                self.blend(xx, yy, c, 1.0);
            }
        }
    }

    /// The canvas as GX RGBA8 tiles: `(texels, x px, y px, w, h)`, each <= 1024 a side, sides multiples of 4.
    pub fn tiles(&self) -> Vec<(Box<[u8]>, usize, usize, u16, u16)> {
        let mut out = Vec::new();
        let mut ty = 0;
        while ty < self.h {
            let th = (self.h - ty).min(1024);
            let mut tx = 0;
            while tx < self.w {
                let tw = (self.w - tx).min(1024);
                let (bw, bh) = (tw.div_ceil(4) * 4, th.div_ceil(4) * 4);
                let mut t = vec![0u8; bw * bh * 4].into_boxed_slice();
                let mut o = 0;
                for by in (0..bh).step_by(4) {
                    for bx in (0..bw).step_by(4) {
                        // a 4x4 block: 16 AR pairs, then 16 GB pairs
                        for i in 0..16 {
                            let (x, y) = (bx + i % 4, by + i / 4);
                            let p = if x < tw && y < th { self.px[(ty + y) * self.w + tx + x] } else { [0.0; 4] };
                            let a = p[3];
                            let un = |c: f32| if a > 0.0 { (c / a * 255.0 + 0.5).clamp(0.0, 255.0) as u8 } else { 0 };
                            t[o + i * 2] = (a * 255.0 + 0.5) as u8;
                            t[o + i * 2 + 1] = un(p[0]);
                            t[o + 32 + i * 2] = un(p[1]);
                            t[o + 32 + i * 2 + 1] = un(p[2]);
                        }
                        o += 64;
                    }
                }
                out.push((t, tx, ty, bw as u16, bh as u16));
                tx += tw;
            }
            ty += th;
        }
        out
    }

    /// The canvas as straight RGBA rows (tests, shots).
    pub fn rgba8(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(self.w * self.h * 4);
        for p in &self.px {
            let a = p[3];
            let un = |c: f32| if a > 0.0 { (c / a * 255.0 + 0.5).clamp(0.0, 255.0) as u8 } else { 0 };
            v.extend_from_slice(&[un(p[0]), un(p[1]), un(p[2]), (a * 255.0 + 0.5) as u8]);
        }
        v
    }
}

fn sample_pic(p: &Pic, u: f32, v: f32) -> [f32; 4] {
    let (w, h) = (p.w as i32, p.h as i32);
    let (x0, y0) = (u.floor() as i32, v.floor() as i32);
    let (fx, fy) = (u - x0 as f32, v - y0 as f32);
    let at = |x: i32, y: i32| {
        let (x, y) = (x.clamp(0, w - 1), y.clamp(0, h - 1));
        let o = ((y * w + x) * 4) as usize;
        let a = p.rgba[o + 3] as f32 / 255.0;
        // premultiplied for the filter
        [p.rgba[o] as f32 / 255.0 * a, p.rgba[o + 1] as f32 / 255.0 * a, p.rgba[o + 2] as f32 / 255.0 * a, a]
    };
    let top = lerp4(at(x0, y0), at(x0 + 1, y0), fx);
    let bot = lerp4(at(x0, y0 + 1), at(x0 + 1, y0 + 1), fx);
    let c = lerp4(top, bot, fy);
    if c[3] > 0.0 { [c[0] / c[3], c[1] / c[3], c[2] / c[3], c[3]] } else { [0.0; 4] }
}

// ---------------------------------------------------------------------------------------------------------------
// The disc's Sis font as signed distances

/// Distance-field texels a glyph side (the 32-texel glyph x 4).
const SDF_N: usize = 128;
const SDF_UP: f32 = 4.0;

/// One glyph: its signed distance (glyph texels, negative inside) and its kerning pair.
pub struct Glyph {
    sdf: Vec<f32>,
    pub k0: i32,
    pub k1: i32,
}

/// The font's glyphs by the character they draw (built on first use; the disc's atlas must be loaded).
pub struct Font {
    glyphs: std::collections::HashMap<char, Option<std::sync::Arc<Glyph>>>,
}

/// A character's Shift-JIS pair, as `HSD_SisLib_803A6478` maps ASCII (and the few marks the approved words use).
fn sjis(c: char) -> Option<(u8, u8)> {
    let b = c as u32;
    Some(match c {
        '0'..='9' | 'A'..='Z' => (0x82, (b + 0x1F) as u8),
        'a'..='z' => (0x82, (b + 0x20) as u8),
        ':' => (0x81, 0x46),
        '.' => (0x81, 0x44),
        ',' => (0x81, 0x43),
        '?' => (0x81, 0x48),
        '!' => (0x81, 0x49),
        '-' => (0x81, 0x7C),
        '(' => (0x81, 0x69),
        ')' => (0x81, 0x6A),
        '\'' => (0x81, 0x66),
        '#' => (0x81, 0x94),
        '&' => (0x81, 0x95),
        '/' => (0x81, 0x5E),
        '+' => (0x81, 0x7B),
        '·' => (0x81, 0x45),
        '_' => (0x81, 0x51),
        '$' => (0x81, 0x90),
        '%' => (0x81, 0x93),
        '*' => (0x81, 0x96),
        '@' => (0x81, 0x97),
        '[' => (0x81, 0x6D),
        ']' => (0x81, 0x6E),
        ';' => (0x81, 0x47),
        '<' => (0x81, 0x83),
        '=' => (0x81, 0x81),
        '>' => (0x81, 0x84),
        '"' => (0x81, 0x68),
        '~' => (0x81, 0x60),
        _ => return None,
    })
}

impl Font {
    pub fn new() -> Font {
        Font { glyphs: Default::default() }
    }

    /// The disc font is loaded (the boot read it).
    pub fn ready() -> bool {
        unsafe { !melee_runtime::tu::sislib_font::HSD_SisLib_FontAtlas.is_null() }
    }

    pub fn glyph(&mut self, c: char) -> Option<std::sync::Arc<Glyph>> {
        if let Some(g) = self.glyphs.get(&c) {
            return g.clone();
        }
        let g = Self::build(c).map(std::sync::Arc::new);
        self.glyphs.insert(c, g.clone());
        g
    }

    fn build(c: char) -> Option<Glyph> {
        use melee_runtime::tu::hsd_3A76::{lbl_8040C8C0, HSD_SisLib_8040C680, HSD_SisLib_8040CB00, HSD_SisLib_FontAtlas_COUNT};
        let (hi, lo) = sjis(c)?;
        let i = (0..HSD_SisLib_FontAtlas_COUNT).find(|&i| lbl_8040C8C0[i * 2] == hi && lbl_8040C8C0[i * 2 + 1] == lo)?;
        let code = u16::from_be_bytes([HSD_SisLib_8040C680[i * 2], HSD_SisLib_8040C680[i * 2 + 1]]) as i32;
        let t = code - 0x2000;
        if !(0..HSD_SisLib_FontAtlas_COUNT as i32).contains(&t) || !Font::ready() {
            return None;
        }
        let base = unsafe { (melee_runtime::tu::sislib_font::HSD_SisLib_FontAtlas as *const u8).add(t as usize * 0x200) };
        // the I4 glyph (8x8 blocks of 4-bit texels, high nibble first) as coverage
        let mut cov = [0f32; 32 * 32];
        for b in 0..16 {
            let (bx, by) = ((b % 4) * 8, (b / 4) * 8);
            for k in 0..64 {
                let byte = unsafe { *base.add(b * 32 + k / 2) };
                let v = if k % 2 == 0 { byte >> 4 } else { byte & 0xF };
                cov[(by + k / 8) * 32 + bx + k % 8] = v as f32 / 15.0;
            }
        }
        let kidx = (t as usize * 2) & 0x1FFFE;
        let (k0, k1) = (HSD_SisLib_8040CB00.get(kidx).copied().unwrap_or(0) as i32, HSD_SisLib_8040CB00.get(kidx + 1).copied().unwrap_or(0) as i32);
        Some(Glyph { sdf: sdf_of(&cov), k0, k1 })
    }
}

impl Default for Font {
    fn default() -> Self {
        Font::new()
    }
}

/// The coverage's signed distance on the [`SDF_N`] grid (in glyph texels): the coverage upsampled bilinearly, cut at
/// one half, then the exact distance to the other side (two-pass vector propagation, 8 neighbours).
fn sdf_of(cov: &[f32; 32 * 32]) -> Vec<f32> {
    let n = SDF_N;
    let at = |x: f32, y: f32| {
        let (x0, y0) = (x.floor() as i32, y.floor() as i32);
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let g = |x: i32, y: i32| if (0..32).contains(&x) && (0..32).contains(&y) { cov[(y * 32 + x) as usize] } else { 0.0 };
        let t = g(x0, y0) + (g(x0 + 1, y0) - g(x0, y0)) * fx;
        let b = g(x0, y0 + 1) + (g(x0 + 1, y0 + 1) - g(x0, y0 + 1)) * fx;
        t + (b - t) * fy
    };
    let inside: Vec<bool> = (0..n * n).map(|i| at((i % n) as f32 / SDF_UP - 0.5 + 0.5 / SDF_UP, (i / n) as f32 / SDF_UP - 0.5 + 0.5 / SDF_UP) >= 0.5).collect();
    let dist_to = |want: bool| -> Vec<f32> {
        // nearest pixel whose `inside` is `want`, as an offset
        const FAR: i32 = 1 << 14;
        let mut v: Vec<(i32, i32)> = (0..n * n).map(|i| if inside[i] == want { (0, 0) } else { (FAR, FAR) }).collect();
        let d2 = |p: (i32, i32)| p.0 as i64 * p.0 as i64 + p.1 as i64 * p.1 as i64;
        let mut pass = |v: &mut Vec<(i32, i32)>, x: usize, y: usize, dx: i32, dy: i32| {
            let (nx, ny) = (x as i32 + dx, y as i32 + dy);
            if nx < 0 || ny < 0 || nx >= n as i32 || ny >= n as i32 {
                return;
            }
            let o = v[ny as usize * n + nx as usize];
            let c = (o.0 + dx, o.1 + dy);
            if d2(c) < d2(v[y * n + x]) {
                v[y * n + x] = c;
            }
        };
        for y in 0..n {
            for x in 0..n {
                for (dx, dy) in [(-1, 0), (0, -1), (-1, -1), (1, -1)] {
                    pass(&mut v, x, y, dx, dy);
                }
            }
            for x in (0..n).rev() {
                pass(&mut v, x, y, 1, 0);
            }
        }
        for y in (0..n).rev() {
            for x in (0..n).rev() {
                for (dx, dy) in [(1, 0), (0, 1), (1, 1), (-1, 1)] {
                    pass(&mut v, x, y, dx, dy);
                }
            }
            for x in 0..n {
                pass(&mut v, x, y, -1, 0);
            }
        }
        v.iter().map(|&p| (d2(p) as f32).sqrt()).collect()
    };
    let to_in = dist_to(true);
    let to_out = dist_to(false);
    (0..n * n).map(|i| if inside[i] { -(to_out[i] - 0.5) / SDF_UP } else { (to_in[i] - 0.5) / SDF_UP }).collect()
}

impl Glyph {
    /// The distance at glyph texel (u, v) (0..32), bilinear; far outside past the glyph's box.
    fn at(&self, u: f32, v: f32) -> f32 {
        let n = SDF_N as i32;
        let (gx, gy) = (u * SDF_UP - 0.5, v * SDF_UP - 0.5);
        let (x0, y0) = (gx.floor() as i32, gy.floor() as i32);
        let (fx, fy) = (gx - x0 as f32, gy - y0 as f32);
        let g = |x: i32, y: i32| {
            let (cx, cy) = (x.clamp(0, n - 1), y.clamp(0, n - 1));
            // outside the grid: the edge's value plus the way out
            let extra = ((x - cx).abs() + (y - cy).abs()) as f32 / SDF_UP;
            self.sdf[(cy * n + cx) as usize] + extra
        };
        let t = g(x0, y0) + (g(x0 + 1, y0) - g(x0, y0)) * fx;
        let b = g(x0, y0 + 1) + (g(x0 + 1, y0 + 1) - g(x0, y0 + 1)) * fx;
        t + (b - t) * fy
    }
}

/// How a word is lettered.
#[derive(Clone, Copy, Debug)]
pub struct TextStyle {
    /// The em (a glyph's 32 texels), EFB units.
    pub size: f32,
    /// Fill, top and bottom of the em.
    pub top: u32,
    pub bottom: u32,
    /// Outline colour and width (EFB units; 0: none).
    pub outline: u32,
    pub ow: f32,
    /// Shear (x per y, the heavy italic), extra weight (EFB units), rotation (degrees, counter-clockwise, about the
    /// word's centre).
    pub shear: f32,
    pub bold: f32,
    pub rot: f32,
    pub space_em: f32,
    pub track_em: f32,
}

impl TextStyle {
    pub fn plain(size: f32, c: u32) -> TextStyle {
        TextStyle { size, top: c, bottom: c, outline: 0, ow: 0.0, shear: 0.0, bold: 0.0, rot: 0.0, space_em: 0.38, track_em: 0.0 }
    }
}

/// Laid-out glyphs: (glyph, pen x in texels) and the word's width in texels.
fn layout(f: &mut Font, s: &str, st: &TextStyle) -> (Vec<(std::sync::Arc<Glyph>, f32)>, f32) {
    let mut pen = 0.0f32;
    let mut out = Vec::new();
    let mut right = 0.0f32;
    // the font has no ellipsis (agy rv56 #3): three dots
    let expanded: String = s.replace('…', "...");
    for c in expanded.chars() {
        if c == ' ' {
            pen += 32.0 * st.space_em;
            continue;
        }
        let Some(g) = f.glyph(c) else {
            pen += 32.0 * st.space_em;
            continue;
        };
        let x = pen - (g.k0 - 1) as f32;
        let adv = 32.0 - (g.k0 + g.k1 - 2) as f32 + 32.0 * st.track_em;
        right = right.max(pen + adv);
        out.push((g, x));
        pen += adv;
    }
    (out, right.max(pen))
}

/// A word's width (EFB units), unrotated and unsheared.
pub fn measure(f: &mut Font, s: &str, st: &TextStyle) -> f32 {
    layout(f, s, st).1 * st.size / 32.0
}

impl Canvas {
    /// Letter `s` with its box's top-left at (x, y) (EFB, before the rotation, which turns about the box's centre).
    /// Returns its width.
    pub fn text(&mut self, f: &mut Font, s: &str, x: f32, y: f32, st: &TextStyle) -> f32 {
        let (gl, wt) = layout(f, s, st);
        if gl.is_empty() {
            return wt * st.size / 32.0;
        }
        let k = st.size / 32.0;
        let (w, h) = (wt * k, st.size);
        // the italic leans right from the baseline: the box grows by shear * h
        let lean = st.shear * h;
        let (cx, cy) = (x + (w + lean) * 0.5, y + h * 0.5);
        let (sn, cs) = st.rot.to_radians().sin_cos();
        let pad = st.ow + st.bold + 1.0;
        let r = ((w + lean) * 0.5 + pad).hypot(h * 0.5 + pad);
        let (fill_t, fill_b, oc) = (rgba(st.top), rgba(st.bottom), rgba(st.outline));
        let dist = |ex: f32, ey: f32| -> (f32, f32) {
            // undo the rotation (screen y down: a counter-clockwise turn on screen)
            let (dx, dy) = (ex - cx, ey - cy);
            let (lx, ly) = (cx + dx * cs - dy * sn, cy + dx * sn + dy * cs);
            // undo the shear (leaning right above the baseline)
            let ty = ly - y;
            let tx = lx - x - st.shear * (h - ty);
            let (u, v) = (tx / k, ty / k);
            let mut d = f32::MAX;
            for (g, gx) in &gl {
                let gu = u - gx;
                if gu < -8.0 || gu > 40.0 {
                    continue;
                }
                d = d.min(g.at(gu, v));
            }
            (d * k - st.bold, ty / h)
        };
        let (x0, y0, x1, y1) = self.pbox(cx - r, cy - r, cx + r, cy + r);
        let sc = self.s;
        for yy in y0..y1 {
            for xx in x0..x1 {
                let (ex, ey) = ((xx as f32 + 0.5) / sc, (yy as f32 + 0.5) / sc);
                let (d, ty) = dist(ex, ey);
                if st.ow > 0.0 {
                    let co = (0.5 - (d - st.ow) * sc).clamp(0.0, 1.0);
                    if co > 0.0 {
                        self.blend(xx, yy, oc, co);
                    }
                }
                let cf = (0.5 - d * sc).clamp(0.0, 1.0);
                if cf > 0.0 {
                    self.blend(xx, yy, lerp4(fill_t, fill_b, ty.clamp(0.0, 1.0)), cf);
                }
            }
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A filled square's distance: negative inside, positive outside, about zero on the edge.
    #[test]
    fn sdf_of_a_square() {
        let mut cov = [0f32; 1024];
        for y in 8..24 {
            for x in 8..24 {
                cov[y * 32 + x] = 1.0;
            }
        }
        let g = Glyph { sdf: sdf_of(&cov), k0: 0, k1: 0 };
        assert!(g.at(16.0, 16.0) < -6.0, "{}", g.at(16.0, 16.0));
        assert!(g.at(2.0, 16.0) > 4.0, "{}", g.at(2.0, 16.0));
        assert!(g.at(8.0, 16.0).abs() < 0.6, "the edge: {}", g.at(8.0, 16.0));
    }

    /// The GX RGBA8 block order: a 4x4 block's AR pairs, then its GB pairs; straight alpha.
    #[test]
    fn tiles_are_gx_rgba8() {
        let mut c = Canvas::new(2.0, 2.0, 2.0);
        c.rect(0.0, 0.0, 0.5, 0.5, 0xFF8040FF);
        let t = c.tiles();
        assert_eq!(t.len(), 1);
        let (px, x, y, w, h) = &t[0];
        assert_eq!((*x, *y, *w, *h), (0, 0, 4, 4));
        assert_eq!(&px[0..2], &[0xFF, 0xFF], "texel 0: A, R");
        assert_eq!(&px[32..34], &[0x80, 0x40], "texel 0: G, B");
        assert_eq!(px[2], 0, "texel 1 is clear");
    }

    /// A canvas wider than 1024 pixels comes in several tiles covering it.
    #[test]
    fn wide_canvases_split() {
        let c = Canvas::new(640.0, 50.0, 3.0);
        let t = c.tiles();
        assert_eq!(t.len(), 2);
        assert_eq!(t.iter().map(|t| t.3 as usize).sum::<usize>(), 1920);
        assert!(t.iter().all(|t| t.3 <= 1024 && t.4 <= 1024));
    }

    #[test]
    fn approved_words_map_to_sjis() {
        for w in ["LOCK IN?", "(A) Yes (B) No", "LOCKED IN", "GAME 3", "2-1", "COUNTING GAME 2…", "YOUR STRIKE", "WINNER"] {
            for c in w.replace('…', "...").chars().filter(|&c| c != ' ') {
                assert!(sjis(c).is_some(), "{c:?} in {w}");
            }
        }
    }
}
