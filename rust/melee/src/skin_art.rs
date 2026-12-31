//! A Nucleus skin's portrait (CSP) and stock icon, carried into its skins_host mod: the PNG the Nucleus media host
//! serves, fitted to the retail size and encoded as the `.gxtex` container skins_host's `csp` / `stock` keys name
//! (`skins_host::ArtOpenCK` -> `geno_host::GxTex_OpenBlob`). The container and the RGB5A3 encoder are
//! `pc/tools/png2gx.py`'s (the port's one texture encoder): a 64-byte big-endian header ("GXTX", version 1, format,
//! width, height, TLUT format (0xFFFFFFFF: none), TLUT entries, image size, TLUT size, image offset, TLUT offset), then
//! the GX-tiled texels. RGB5A3 (16 bpp, 4x4 tiles) carries the portraits' cut-out alpha, and it is not paletted, which
//! the stock icon (the HUD and results) requires. No colour management: the 8-bit channel values are quantised as is.
//!
//! Sizes: the portrait is fitted to retail's 136x188, the stock icon to 24x24 (box filter when the source is larger,
//! nearest when smaller), so a skin's art costs what retail's does, whatever the upload's size.

/// GX_TF_RGB5A3.
pub const GX_TF_RGB5A3: u32 = 5;
/// The retail CSP size (MnSlChr's portraits) and the HUD stock icon's.
pub const CSP_SIZE: (u32, u32) = (136, 188);
pub const STOCK_SIZE: (u32, u32) = (24, 24);
/// The largest art a skin may bring (bytes of PNG).
pub const ART_MAX_BYTES: usize = 4 << 20;

/// One texel as its RGB5A3 word (png2gx.py `rgb5a3_encode`: round to the nearest the format holds; an alpha that
/// rounds to the full 3-bit step is opaque and takes the 5-bit colour path).
pub fn rgb5a3(r: u8, g: u8, b: u8, a: u8) -> u16 {
    let (r, g, b, a) = (r as u32, g as u32, b as u32, a as u32);
    let a3 = (a * 7 + 127) / 255;
    if a3 == 7 {
        (0x8000 | (((r * 31 + 127) / 255) << 10) | (((g * 31 + 127) / 255) << 5) | ((b * 31 + 127) / 255)) as u16
    } else {
        ((a3 << 12) | (((r * 15 + 127) / 255) << 8) | (((g * 15 + 127) / 255) << 4) | ((b * 15 + 127) / 255)) as u16
    }
}

/// `w` x `h` RGBA8 (top row first) as a v1 `.gxtex` in RGB5A3. `w` and `h` must be multiples of 4 (the tiles).
pub fn gxtex_rgb5a3(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    if w == 0 || h == 0 || w % 4 != 0 || h % 4 != 0 || w > 1024 || h > 1024 {
        return Err(format!("{w}x{h} is not a texture size (multiples of 4, at most 1024)"));
    }
    if rgba.len() != (w * h * 4) as usize {
        return Err("picture size mismatch".into());
    }
    let mut img = Vec::with_capacity((w * h * 2) as usize);
    for ty in (0..h).step_by(4) {
        for tx in (0..w).step_by(4) {
            for y in ty..ty + 4 {
                for x in tx..tx + 4 {
                    let p = ((y * w + x) * 4) as usize;
                    img.extend_from_slice(&rgb5a3(rgba[p], rgba[p + 1], rgba[p + 2], rgba[p + 3]).to_be_bytes());
                }
            }
        }
    }
    let mut out = Vec::with_capacity(64 + img.len());
    for v in [u32::from_be_bytes(*b"GXTX"), 1, GX_TF_RGB5A3, w, h, 0xFFFF_FFFF, 0, img.len() as u32, 0, 64, 64 + img.len() as u32] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.resize(64, 0);
    out.extend_from_slice(&img);
    Ok(out)
}

/// RGBA8 `sw` x `sh` resampled to `dw` x `dh`: each target texel averages the source texels its footprint covers
/// (colour weighted by alpha, so a cut-out's transparent texels do not darken its edge), or the nearest one when the
/// source is smaller.
pub fn fit(sw: u32, sh: u32, src: &[u8], dw: u32, dh: u32) -> Vec<u8> {
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    for y in 0..dh {
        let y0 = (y as u64 * sh as u64 / dh as u64) as u32;
        let y1 = (((y as u64 + 1) * sh as u64).div_ceil(dh as u64) as u32).clamp(y0 + 1, sh);
        for x in 0..dw {
            let x0 = (x as u64 * sw as u64 / dw as u64) as u32;
            let x1 = (((x as u64 + 1) * sw as u64).div_ceil(dw as u64) as u32).clamp(x0 + 1, sw);
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let p = ((sy * sw + sx) * 4) as usize;
                    let al = src[p + 3] as u64;
                    r += src[p] as u64 * al;
                    g += src[p + 1] as u64 * al;
                    b += src[p + 2] as u64 * al;
                    a += al;
                    n += 1;
                }
            }
            let q = ((y * dw + x) * 4) as usize;
            if a > 0 {
                out[q] = ((r + a / 2) / a) as u8;
                out[q + 1] = ((g + a / 2) / a) as u8;
                out[q + 2] = ((b + a / 2) / a) as u8;
            }
            out[q + 3] = ((a + n / 2) / n) as u8;
        }
    }
    out
}

/// A PNG as a `.gxtex` of `size` (the portrait's or the stock icon's).
pub fn png_to_gxtex(png: &[u8], size: (u32, u32)) -> Result<Vec<u8>, String> {
    if png.len() > ART_MAX_BYTES {
        return Err("picture too large".into());
    }
    let p = crate::cosmetics_import::decode_png_up_to(png, 2048)?;
    let px = if (p.w, p.h) == size { p.rgba } else { fit(p.w, p.h, &p.rgba, size.0, size.1) };
    gxtex_rgb5a3(size.0, size.1, &px)
}

/// A `.gxtex` of [`gxtex_rgb5a3`] as a PNG.
pub fn gxtex_to_png(g: &[u8]) -> Result<Vec<u8>, String> {
    let be = |o: usize| g.get(o..o + 4).map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap()));
    let (w, h) = (be(12), be(16));
    let texels = g.get(64..).filter(|t| be(8) == GX_TF_RGB5A3 && w <= 1024 && h <= 1024 && t.len() >= (w * h * 2) as usize);
    let px = melee_gx::texture::convert_texture(GX_TF_RGB5A3, w, h, 1, texels.ok_or("not a picture of ours")?);
    crate::frame_dump::encode_png(w, h, &px.data, false)
}

#[cfg(test)]
pub(crate) fn test_png(w: u32, h: u32, f: &dyn Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut v = Vec::new();
    {
        let mut e = png::Encoder::new(&mut v, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut wr = e.write_header().unwrap();
        let px: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| f(x, y))).collect();
        wr.write_image_data(&px).unwrap();
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be(b: &[u8], o: usize) -> u32 {
        u32::from_be_bytes(b[o..o + 4].try_into().unwrap())
    }

    #[test]
    fn rgb5a3_words_match_png2gx() {
        // png2gx.py rgb5a3_encode on the same texels
        assert_eq!(rgb5a3(255, 255, 255, 255), 0xFFFF);
        assert_eq!(rgb5a3(0, 0, 0, 255), 0x8000);
        assert_eq!(rgb5a3(255, 0, 0, 255), 0xFC00);
        assert_eq!(rgb5a3(0, 0, 0, 0), 0x0000);
        assert_eq!(rgb5a3(255, 255, 255, 128), 0x4FFF);
        assert_eq!(rgb5a3(16, 32, 48, 240), 0x8000 | (2 << 10) | (4 << 5) | 6);
        assert_eq!(rgb5a3(16, 32, 48, 228), 0x6123);
    }

    #[test]
    fn container_header_and_tiles() {
        // a 4x8 picture: two 4x4 tiles, the first texel of the second tile is (0, 4)
        let mut px = vec![0u8; 4 * 8 * 4];
        px[(4 * 4) * 4..(4 * 4) * 4 + 4].copy_from_slice(&[255, 0, 0, 255]);
        let g = gxtex_rgb5a3(4, 8, &px).unwrap();
        assert_eq!(&g[..4], b"GXTX");
        assert_eq!((be(&g, 4), be(&g, 8), be(&g, 12), be(&g, 16), be(&g, 20)), (1, 5, 4, 8, 0xFFFF_FFFF));
        assert_eq!((be(&g, 28), be(&g, 32), be(&g, 36), be(&g, 40)), (64, 0, 64, 128));
        assert_eq!(g.len(), 128);
        assert_eq!(&g[64 + 32..64 + 34], &[0xFC, 0x00]);
        assert!(gxtex_rgb5a3(6, 8, &[0; 6 * 8 * 4]).is_err());
    }

    #[test]
    fn png_is_fitted_to_the_retail_sizes() {
        let png = test_png(272, 376, &|x, _| if x < 136 { [255, 0, 0, 255] } else { [0, 0, 255, 255] });
        let g = png_to_gxtex(&png, CSP_SIZE).unwrap();
        assert_eq!((be(&g, 12), be(&g, 16), g.len()), (136, 188, 64 + 136 * 188 * 2));
        // the first tile is the red half, opaque
        assert_eq!(&g[64..66], &[0xFC, 0x00]);
        let s = png_to_gxtex(&test_png(8, 8, &|_, _| [0, 255, 0, 255]), STOCK_SIZE).unwrap();
        assert_eq!((be(&s, 12), be(&s, 16)), (24, 24));
        assert!(png_to_gxtex(b"not a png", CSP_SIZE).is_err());
    }

    /// The encoder against the renderer's own decoder (melee_gx::texture::convert_texture, Aurora's): every texel of
    /// a picture with opaque and translucent texels decodes back to what the RGB5A3 word holds (png2gx.py
    /// `rgb5a3_decode`, GX's bit-replicating expand), in place (the tiling is right).
    #[test]
    fn round_trips_through_the_renderers_decoder() {
        let (w, h) = (24u32, 16u32);
        let px: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [(x * 10) as u8, (y * 15) as u8, ((x + y) * 7) as u8, if (x + y) % 3 == 0 { 255 } else { (x * 9 + y) as u8 }])).collect();
        let g = gxtex_rgb5a3(w, h, &px).unwrap();
        let c = melee_gx::texture::convert_texture(GX_TF_RGB5A3, w, h, 1, &g[64..]);
        let expand = |v: u16| -> [u8; 4] {
            if v & 0x8000 != 0 {
                let (r, g, b) = ((v >> 10) & 31, (v >> 5) & 31, v & 31);
                [((r << 3) | (r >> 2)) as u8, ((g << 3) | (g >> 2)) as u8, ((b << 3) | (b >> 2)) as u8, 255]
            } else {
                let (a, r, g, b) = ((v >> 12) & 7, (v >> 8) & 15, (v >> 4) & 15, v & 15);
                [((r << 4) | r) as u8, ((g << 4) | g) as u8, ((b << 4) | b) as u8, ((a << 5) | (a << 2) | (a >> 1)) as u8]
            }
        };
        for i in 0..(w * h) as usize {
            let want = expand(rgb5a3(px[i * 4], px[i * 4 + 1], px[i * 4 + 2], px[i * 4 + 3]));
            assert_eq!(&c.data[i * 4..i * 4 + 4], &want, "texel {} {}", i as u32 % w, i as u32 / w);
        }
    }

    #[test]
    fn a_portrait_goes_to_a_png_and_back() {
        let g = png_to_gxtex(&test_png(24, 24, &|x, y| [x as u8 * 8, y as u8 * 8, 90, if x > y { 255 } else { 0 }]), STOCK_SIZE).unwrap();
        assert_eq!(png_to_gxtex(&gxtex_to_png(&g).unwrap(), STOCK_SIZE).unwrap(), g);
        assert!(gxtex_to_png(&g[..100]).is_err() && gxtex_to_png(b"GXTX").is_err());
    }

    #[test]
    fn transparent_texels_do_not_darken_an_edge() {
        // 2x1 -> 1x1: an opaque white and a transparent black average to white at half alpha
        let px = fit(2, 1, &[255, 255, 255, 255, 0, 0, 0, 0], 1, 1);
        assert_eq!(px, vec![255, 255, 255, 128]);
    }
}
