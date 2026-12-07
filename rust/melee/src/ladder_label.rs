//! The online menu's ladder row label (owner, Dec 6): Slippi's Ranked row is our ladder, so its label reads Ladder (the owner's word; mixed case like the other rows).
//! The label is baked into Slippi's MnMaAll art (an IA4 strip: white glyphs in the intensity, a dilated outline in the
//! alpha, coloured by the plate's material, gold at rest and dark on the hovered plate). Nothing of Slippi's or the
//! disc's art is copied or kept: the text is rasterized here, at run time, from our own bundled font (Inter Bold,
//! SIL OFL), and only the strip's text box is measured from the loaded image (its height, its centre and its
//! outline's width) so Ladder sits where Ranked sat, at the same size, weight of outline and alignment. The loaded
//! file's copy in memory is redrawn (`slippi_online::ranked_label`); the file on disk is never touched.

use melee_engine::arena::SysStatic;

pub const TEXT: &str = "Ladder";
/// GX_TF_IA4.
const IA4: u32 = 2;

/// The last strip drawn (a second menu entry finds the same bytes: nothing to do).
static LAST: SysStatic<Option<Vec<u8>>> = SysStatic::new(|| None);

/// Install the painter for the online menu (slippi_online::LABEL_PAINTER). Called once at start.
pub fn install() {
    let _ = melee_modes::tu::slippi_online::LABEL_PAINTER.set(paint);
}

/// The glyphs' stem width: the median horizontal run of glyph pixels (runs of 2 or more), in pixels.
pub fn stem(w: usize, h: usize, v: &[u8]) -> f32 {
    let mut runs = Vec::new();
    for y in 0..h {
        let mut n = 0;
        for x in 0..=w {
            if x < w && v[y * w + x] >= 8 {
                n += 1;
            } else {
                if n >= 2 {
                    runs.push(n);
                }
                n = 0;
            }
        }
    }
    runs.sort_unstable();
    runs.get(runs.len() / 2).map_or(0.0, |&n| n as f32)
}

/// The strip's text box: `(top, bottom, centre x, outline px)` of its glyphs (intensity) and their outline (alpha).
pub fn measure(w: usize, h: usize, i: &[u8], a: &[u8]) -> Option<(usize, usize, f32, usize)> {
    let bbox = |v: &[u8]| {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..h {
            for x in 0..w {
                if v[y * w + x] >= 8 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
        (x0 != usize::MAX).then_some((x0, y0, x1, y1))
    };
    let (gx0, gy0, gx1, gy1) = bbox(i)?;
    let outline = bbox(a).map_or(1, |(ax0, _, ax1, _)| ((ax1 - ax0).saturating_sub(gx1 - gx0) / 2).clamp(1, 3));
    Some((gy0, gy1, (gx0 + gx1) as f32 * 0.5, outline))
}

/// The strip as `(intensity, alpha)` 0..15 per pixel, row-major, for Ladder at the measured box (pure, tested).
/// `stem`: the original's stem width; ours is made as heavy (grown sideways) when the font's is lighter.
pub fn render(w: usize, h: usize, top: usize, bottom: usize, cx: f32, outline: usize, stem_px: f32) -> Option<(Vec<u8>, Vec<u8>)> {
    let room = w.saturating_sub(2 * outline + 4) as f32;
    let mut cap = (bottom + 1 - top) as f32;
    let (mut cw, mut ch, mut base, mut cov) = melee_gx::ui_font::coverage(melee_gx::ui_font::FACE_SANS_BOLD, TEXT, cap)?;
    // the ink's own height (ascender to baseline: "Ladder" has no descender) against the original's text rows
    let ink = |cw: usize, ch: usize, cov: &[f32]| (0..ch).filter(|&y| (0..cw).any(|x| cov[y * cw + x] > 0.5)).count();
    let got = ink(cw, ch, &cov);
    if got > 0 && got != bottom + 1 - top {
        cap *= (bottom + 1 - top) as f32 / got as f32;
        (cw, ch, base, cov) = melee_gx::ui_font::coverage(melee_gx::ui_font::FACE_SANS_BOLD, TEXT, cap)?;
    }
    if cw as f32 > room {
        // too wide for the strip: smaller, same baseline
        cap *= room / cw as f32;
        (cw, ch, base, cov) = melee_gx::ui_font::coverage(melee_gx::ui_font::FACE_SANS_BOLD, TEXT, cap)?;
    }
    // as heavy as the original: Inter Bold's stems are lighter than the menu art's, so they grow sideways
    let q: Vec<u8> = cov.iter().map(|c| (c * 15.0).round() as u8).collect();
    let grow = ((stem_px - stem(cw, ch, &q)) / 2.0).round().clamp(0.0, 1.0) as usize;
    if grow > 0 {
        let src = cov.clone();
        for y in 0..ch {
            for x in 0..cw {
                let lo = x.saturating_sub(grow);
                let hi = (x + grow).min(cw - 1);
                cov[y * cw + x] = (lo..=hi).map(|k| src[y * cw + k]).fold(0.0, f32::max);
            }
        }
    }
    // the coverage's own text box, for the centring
    let (mut x0, mut x1) = (cw, 0);
    for y in 0..ch {
        for x in 0..cw {
            if cov[y * cw + x] > 0.5 {
                x0 = x0.min(x);
                x1 = x1.max(x);
            }
        }
    }
    if x0 > x1 {
        return None;
    }
    let dx = (cx - (x0 + x1) as f32 * 0.5).round() as i32;
    let dy = bottom as i32 + 1 - base as i32;
    let mut g = vec![0.0f32; w * h];
    for y in 0..ch {
        for x in 0..cw {
            let (tx, ty) = (x as i32 + dx, y as i32 + dy);
            if tx >= 0 && ty >= 0 && (tx as usize) < w && (ty as usize) < h {
                g[ty as usize * w + tx as usize] = cov[y * cw + x];
            }
        }
    }
    // the outline: the glyphs grown by `outline` pixels (a disc), as the strip's alpha
    let r = outline as i32;
    let mut a = vec![0u8; w * h];
    let mut i = vec![0u8; w * h];
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let mut m = 0.0f32;
            for oy in -r..=r {
                for ox in -r..=r {
                    let d = ((ox * ox + oy * oy) as f32).sqrt();
                    if d > r as f32 + 0.5 {
                        continue;
                    }
                    let (sx, sy) = (x + ox, y + oy);
                    if sx >= 0 && sy >= 0 && (sx as usize) < w && (sy as usize) < h {
                        let fall = (r as f32 + 0.5 - d).clamp(0.0, 1.0);
                        m = m.max(g[sy as usize * w + sx as usize] * fall);
                    }
                }
            }
            let k = y as usize * w + x as usize;
            a[k] = (m * 15.0).round() as u8;
            i[k] = (g[k] * 15.0).round() as u8;
        }
    }
    Some((i, a))
}

/// IA4 in GX's 8x4 tiles: a byte per pixel, alpha in the high nibble.
fn encode_ia4(w: usize, h: usize, i: &[u8], a: &[u8], out: &mut [u8]) {
    let mut k = 0;
    for ty in 0..h.div_ceil(4) {
        for tx in 0..w.div_ceil(8) {
            for y in 0..4 {
                for x in 0..8 {
                    let (px, py) = (tx * 8 + x, ty * 4 + y);
                    let v = if px < w && py < h { (a[py * w + px] << 4) | i[py * w + px] } else { 0 };
                    if let Some(o) = out.get_mut(k) {
                        *o = v;
                    }
                    k += 1;
                }
            }
        }
    }
}

fn decode_ia4(w: usize, h: usize, px: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let (mut i, mut a) = (vec![0u8; w * h], vec![0u8; w * h]);
    let mut k = 0;
    for ty in 0..h.div_ceil(4) {
        for tx in 0..w.div_ceil(8) {
            for y in 0..4 {
                for x in 0..8 {
                    let (x2, y2) = (tx * 8 + x, ty * 4 + y);
                    let b = px.get(k).copied().unwrap_or(0);
                    if x2 < w && y2 < h {
                        a[y2 * w + x2] = b >> 4;
                        i[y2 * w + x2] = b & 15;
                    }
                    k += 1;
                }
            }
        }
    }
    (i, a)
}

/// slippi_online's painter: the Ranked strip redrawn as Ladder in place (IA4 only; anything else is left alone).
pub fn paint(w: u16, h: u16, fmt: u32, px: &mut [u8]) -> bool {
    let _s = melee_engine::arena::SysScope::enter();
    if fmt != IA4 {
        eprintln!("ladder label: the strip is format {fmt}, not IA4: left as it is");
        return false;
    }
    if LAST.with(|l| l.as_deref() == Some(&*px)) {
        return true;
    }
    let (w, h) = (w as usize, h as usize);
    let (i, a) = decode_ia4(w, h, px);
    let Some((top, bottom, cx, outline)) = measure(w, h, &i, &a) else { return false };
    let Some((ni, na)) = render(w, h, top, bottom, cx, outline, stem(w, h, &i)) else { return false };
    encode_ia4(w, h, &ni, &na, px);
    eprintln!("ladder label: the ladder row reads {TEXT} ({w}x{h}, text rows {top}..{bottom}, outline {outline} px)");
    LAST.with(|l| *l = Some(px.to_vec()));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strip with a box of text: Ladder is drawn in the same rows, centred on the same column, outlined, and the
    /// tiles round-trip.
    #[test]
    fn ladder_fills_the_box() {
        let (w, h) = (176usize, 30usize);
        let (mut i, mut a) = (vec![0u8; w * h], vec![0u8; w * h]);
        for y in 5..=24 {
            for x in 50..=126 {
                i[y * w + x] = 15;
            }
            for x in 48..=128 {
                a[y * w + x] = 15;
            }
        }
        let (top, bottom, cx, outline) = measure(w, h, &i, &a).unwrap();
        assert_eq!((top, bottom, cx, outline), (5, 24, 88.0, 2));
        let (ni, na) = render(w, h, top, bottom, cx, outline, 4.0).unwrap();
        assert!(stem(w, h, &ni) >= 3.0, "stems as heavy as asked: {}", stem(w, h, &ni));
        let (gt, gb, gcx, _) = measure(w, h, &ni, &na).unwrap();
        assert!(gt.abs_diff(top) <= 1 && gb.abs_diff(bottom) <= 1, "rows {gt}..{gb}");
        assert!((gcx - cx).abs() <= 1.0, "centre {gcx}");
        // the outline covers every glyph pixel and more
        assert!(ni.iter().zip(na.iter()).all(|(i, a)| a >= i));
        assert!(na.iter().filter(|&&v| v > 7).count() > ni.iter().filter(|&&v| v > 7).count());
        let mut px = vec![0u8; melee_modes::tu::slippi_online::gx_image_bytes(w as u16, h as u16, IA4).unwrap()];
        encode_ia4(w, h, &ni, &na, &mut px);
        assert_eq!(decode_ia4(w, h, &px), (ni, na));
    }
}
