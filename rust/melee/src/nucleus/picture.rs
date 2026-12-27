//! The site's pictures, in every format it takes: decoded and fitted to the card. They are outside input, so the size is
//! refused from the header, and a decoder that panics costs that picture only.
use super::{PIC_H, PIC_W};
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits};
use melee_gx::tex_override::Picture;
use std::cell::RefCell;
use std::sync::{mpsc, Once};

const FORMATS: [ImageFormat; 4] = [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP, ImageFormat::Gif];
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u32 = 9_000_000;

type Card = Result<Vec<u8>, String>;
thread_local! {
    /// Where a decoding thread's card goes.
    static ANSWER: RefCell<Option<mpsc::Sender<Card>>> = const { RefCell::new(None) };
}

/// A site picture of any format we take, fitted to the card: RGBA, PIC_W x PIC_H.
///
/// image-webp 0.2.5 indexes out of bounds on some broken animations, and the game is built with `panic = "abort"`, where
/// `catch_unwind` catches nothing. So each picture has a thread, and the panic hook answers for it and never returns.
/// (A hook that never returns blocks any later `set_hook` or `take_hook`; the game has none after its start.)
pub fn card(bytes: &[u8]) -> Card {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let others = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |p| match ANSWER.take() {
            None => others(p),
            Some(to) => {
                let _ = to.send(Err(format!("the decoder panicked: {p}").replace('\n', " ")));
                while cfg!(panic = "abort") {
                    std::thread::park();
                }
            }
        }));
    });
    let (to, answer) = mpsc::channel();
    let bytes = bytes.to_vec();
    let decoding = std::thread::Builder::new().name("nucleus-decode".into()).spawn(move || {
        melee_engine::arena::mark_foreign_thread();
        ANSWER.set(Some(to));
        let card = decode(&bytes, &FORMATS, MAX_SIDE).map(fitted);
        if let Some(to) = ANSWER.take() {
            let _ = to.send(card);
        }
    });
    decoding.map_err(|e| e.to_string())?;
    answer.recv().map_err(|e| e.to_string())?
}

/// Inside PIC_W x PIC_H: aspect kept, centred, clear around.
fn fitted(p: Picture) -> Vec<u8> {
    let s = (PIC_W as f32 / p.w as f32).min(PIC_H as f32 / p.h as f32);
    let (w, h) = (((p.w as f32 * s) as u32).clamp(1, PIC_W), ((p.h as f32 * s) as u32).clamp(1, PIC_H));
    let small = crate::skin_art::fit(p.w, p.h, &p.rgba, w, h);
    let mut out = vec![0; (PIC_W * PIC_H * 4) as usize];
    let left = ((PIC_W - w) / 2 * 4) as usize;
    let rows = out.chunks_exact_mut(PIC_W as usize * 4).skip(((PIC_H - h) / 2) as usize);
    for (row, px) in rows.zip(small.chunks_exact(w as usize * 4)) {
        row[left..left + px.len()].copy_from_slice(px);
    }
    out
}

/// A picture in one of `formats`, told by its bytes, as RGBA8: an animation's first frame. At most `side` a side.
pub fn decode(bytes: &[u8], formats: &[ImageFormat], side: u32) -> Result<Picture, String> {
    let format = image::guess_format(bytes).ok().filter(|f| formats.contains(f)).ok_or_else(|| format!("not a picture in {formats:?}"))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some(MAX_PIXELS as u64 * 8); // 16-bit RGBA
    let mut r = ImageReader::with_format(std::io::Cursor::new(bytes), format);
    r.limits(limits);
    let failed = |e| match e {
        ImageError::Limits(_) => format!("picture too large (at most {side}x{side})"),
        e => e.to_string(),
    };
    let d = r.into_decoder().map_err(failed)?;
    let (w, h) = d.dimensions();
    if w == 0 || h == 0 || w * h > MAX_PIXELS {
        return Err(format!("picture {w}x{h} (at most {MAX_PIXELS} pixels)"));
    }
    let rgba = DynamicImage::from_decoder(d).map_err(failed)?.into_rgba8().into_raw();
    Ok(Picture { w, h, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::{gif::GifEncoder, jpeg::JpegEncoder, webp::WebPEncoder};
    use image::{ExtendedColorType, Frame, Rgb, RgbImage, Rgba, RgbaImage};

    const W: u32 = 64;
    const H: u32 = 48;
    const COLOUR: [u8; 3] = [200, 80, 40];
    /// The two kinds the crate can't encode, made with Pillow. The animation is lossy with alpha; its second frame is blue.
    const LOSSY: &[u8] = include_bytes!("test_pics/lossy.webp");
    const ANIMATED: &[u8] = include_bytes!("test_pics/animated.webp");

    /// One colour with a clear corner.
    fn made_up([r, g, b]: [u8; 3]) -> RgbaImage {
        RgbaImage::from_fn(W, H, |x, y| if x < W / 4 && y < H / 4 { Rgba([0; 4]) } else { Rgba([r, g, b, 255]) })
    }

    /// The same picture in every format.
    fn pictures() -> Vec<(&'static str, Vec<u8>)> {
        let (mut jpeg, mut lossless, mut gif, mut moving) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        JpegEncoder::new(&mut jpeg).encode_image(&RgbImage::from_pixel(W, H, Rgb(COLOUR))).unwrap();
        WebPEncoder::new_lossless(&mut lossless).encode(&made_up(COLOUR), W, H, ExtendedColorType::Rgba8).unwrap();
        GifEncoder::new(&mut gif).encode_frame(Frame::new(made_up(COLOUR))).unwrap();
        GifEncoder::new(&mut moving).encode_frames([COLOUR, [0, 0, 255]].map(|c| Frame::new(made_up(c)))).unwrap();
        let png = crate::skin_art::test_png(W, H, &|x, y| made_up(COLOUR).get_pixel(x, y).0);
        vec![("PNG", png), ("JPEG", jpeg), ("lossy WebP", LOSSY.into()), ("lossless WebP", lossless), ("animated WebP", ANIMATED.into()), ("GIF", gif), ("animated GIF", moving)]
    }

    #[test]
    fn each_format_by_its_bytes() {
        for (name, bytes) in pictures() {
            let card = card(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(card.len(), (PIC_W * PIC_H * 4) as usize, "{name}");
            let middle = ((PIC_H / 2 * PIC_W + PIC_W / 2) * 4) as usize;
            for (got, want) in card[middle..].iter().zip([COLOUR[0], COLOUR[1], COLOUR[2], 255]) {
                assert!(got.abs_diff(want) <= 12, "{name}: {:?}", &card[middle..middle + 4]);
            }
        }
    }

    #[test]
    fn alpha_is_kept() {
        for (name, bytes) in pictures().iter().filter(|(n, _)| !["JPEG", "lossy WebP"].contains(n)) {
            assert_eq!(card(bytes).unwrap()[3], 0, "{name}");
        }
    }

    #[test]
    fn other_bytes_are_refused() {
        let bmp = [b"BM".as_slice(), &[0; 80]].concat();
        for b in [b"<!DOCTYPE html><html><body>Not found</body></html>".as_slice(), b"", &bmp] {
            assert!(card(b).is_err());
        }
        for (_, bytes) in pictures() {
            for n in 0..bytes.len() {
                let _ = card(&bytes[..n]);
            }
        }
    }

    #[test]
    fn a_huge_header_allocates_nothing() {
        let png = |w, h| {
            let mut v = Vec::new();
            png::Encoder::new(&mut v, w, h).write_header().unwrap().write_chunk(png::chunk::IDAT, &[]).unwrap();
            v
        };
        let [lo, hi] = 16000u16.to_le_bytes();
        // the size's place in a JPEG's frame header, a lossy WebP's and a GIF's
        let resized = |of: &[u8], mark: &[u8], skip: usize, size: [u8; 4]| {
            let at = of.windows(mark.len()).position(|w| w == mark).unwrap() + mark.len() + skip;
            let mut v = of.to_vec();
            v[at..at + 4].copy_from_slice(&size);
            v
        };
        let made: std::collections::HashMap<_, _> = pictures().into_iter().collect();
        for (name, bytes) in [
            ("PNG", png(16000, 16000)),
            ("PNG over 9 million pixels", png(3001, 3000)),
            ("JPEG", resized(&made["JPEG"], &[0xff, 0xc0], 3, [hi, lo, hi, lo])),
            ("WebP", resized(LOSSY, &[0x9d, 0x01, 0x2a], 0, [lo, hi, lo, hi])),
            ("GIF", resized(&made["GIF"], b"GIF89a", 0, [lo, hi, lo, hi])),
            ("GIF with no width", resized(&made["GIF"], b"GIF89a", 0, [0, 0, lo, 0])),
        ] {
            let t = std::time::Instant::now();
            let e = decode(&bytes, &FORMATS, MAX_SIDE).err().unwrap_or_else(|| panic!("{name} was read"));
            assert!(e.contains("at most"), "{name}: {e}");
            assert!(t.elapsed().as_millis() < 50, "{name}: {:?}", t.elapsed());
        }
    }

    #[test]
    fn noise_never_panics() {
        let (made, mut x) = (pictures(), 0x9e37_79b9u32);
        let mut random = |n: usize| {
            (x ^= x << 13, x ^= x >> 17, x ^= x << 5);
            x as usize % n
        };
        for i in 0..2000 {
            let mut b = made[i % made.len()].1.clone();
            for _ in 0..=random(4) {
                let at = random(b.len());
                b[at] = random(256) as u8;
            }
            let _ = card(&b);
        }
    }

    /// image-webp 0.2.5 panics on a frame that says it has no size. When it stops doing that, `card` may stop guarding.
    #[test]
    fn a_decoder_that_panics_costs_one_picture() {
        let mut b = ANIMATED.to_vec();
        let at = b.windows(3).position(|w| w == [0x9d, 0x01, 0x2a]).unwrap() + 3;
        b[at..at + 4].fill(0);
        assert!(card(&b).unwrap_err().contains("panicked"));
        assert!(card(ANIMATED).is_ok());
    }
}
