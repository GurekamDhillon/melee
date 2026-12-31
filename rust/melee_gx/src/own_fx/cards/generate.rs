//! Deterministic `WG1` procedural seed generator for all five Workshop presets.
use super::super::Drawing;
use super::{from_text, PRESETS};

/// Simple deterministic PRNG (SplitMix64) so identical seeds produce byte-identical `.fx`.
struct Rng(u64);

impl Rng {
    fn from_seed(slot: usize, seed: &str) -> Self {
        let mut h = 0xcbf2_9ce4_8422_2325u64 ^ (slot as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        for b in seed.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        Self(h)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn f32(&mut self, lo: f32, hi: f32) -> f32 {
        let t = ((self.next_u64() >> 40) as f32) / ((1u64 << 24) as f32);
        lo + (hi - lo) * t
    }

    fn pick(&mut self, n: usize) -> usize {
        (self.next_u64() as usize) % n
    }
}

fn r(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

fn normalize_seed(seed: &str) -> Result<&str, String> {
    let trimmed = seed.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("seed must be 1..128 printable UTF-8 bytes".into());
    }
    if let Some(rest) = trimmed.strip_prefix("WG1:") {
        if rest.is_empty() {
            return Err("empty WG1: seed".into());
        }
        return Ok(rest);
    }
    if trimmed.starts_with("WG") && trimmed.contains(':') {
        return Err(format!("unsupported generator seed version in {trimmed:?}"));
    }
    if trimmed.starts_with("FX1:") {
        return Err("use decode_seed for FX1: codes".into());
    }
    Ok(trimmed)
}

/// Generates a deterministic, validated, editable `.fx` source for `PRESETS[slot]`.
pub fn generate_preset(slot: usize, seed: &str) -> Result<String, String> {
    let (name, family, _, built_in) = PRESETS.get(slot).copied().ok_or_else(|| format!("invalid preset slot {slot}"))?;
    let clean = normalize_seed(seed)?;
    let mut rng = Rng::from_seed(slot, clean);
    let variant = rng.pick(3);

    let mut out = format!("fx 1\n# Generated {name} (WG1:{clean})\n");
    match family {
        Drawing::Shine => {
            let main_r = r(rng.f32(0.56, 0.80));
            let inner_r = r(rng.f32(0.28, 0.46));
            let e_lo = r(rng.f32(0.012, 0.022));
            let e_hi = r(rng.f32(0.032, 0.060));
            let g_lo = r(rng.f32(0.20, 0.45));
            let g_hi = r(rng.f32(0.85, 1.35));
            let reps = [4, 6, 8][variant];
            let spin = r(rng.f32(0.03, 0.11));
            out.push_str(&format!(
                "hex {main_r}\nedge width:{e_lo}:{e_hi}\nfill front 1 1\nglow back 0.25 glow:{g_lo}:{g_hi}\n"
            ));
            match variant {
                0 => out.push_str(&format!(
                    "spin -{spin}\nring {inner_r} age:0.015:0.055\nfill back 0.65 0.9\n"
                )),
                1 => out.push_str(&format!(
                    "reset_uv\nspin {spin}\nrepeat {reps}\noffset {} 0\nscale 0.34 0.14\nhex 0.52\nfill front 1.25 0.9\n",
                    r(rng.f32(0.56, 0.78))
                )),
                _ => out.push_str(&format!(
                    "reset_uv\nspin {spin}\nrepeat {reps}\noffset {} 0\ndisk {}\nfill front 1.55 0.95\n",
                    r(rng.f32(0.62, 0.82)),
                    r(rng.f32(0.06, 0.11))
                )),
            }
            out.push_str("reset_uv\nrotate trail:0:1.6\nhex 0.32\nedge 0.018\nfill back 0.85 0.85\n");
        }
        Drawing::Laser => {
            let w_lo = r(rng.f32(0.11, 0.20));
            let w_hi = r(rng.f32(0.24, 0.42));
            let g_lo = r(rng.f32(0.35, 0.60));
            let g_hi = r(rng.f32(1.00, 1.65));
            let freq = r(rng.f32(2.0, 5.5));
            let amp = r(rng.f32(0.03, 0.11));
            out.push_str(&format!(
                "beam width:{w_lo}:{w_hi}\nfill back 1.8 1\nglow back 1.1 glow:{g_lo}:{g_hi}\n"
            ));
            match variant {
                0 => out.push_str(&format!(
                    "warp trail:{freq}:{} age:{amp}:{}\nbeam {}\nedge 0.02\nfill back 0.75 0.9\n",
                    r(freq + 3.0),
                    r(amp + 0.05),
                    r(rng.f32(0.28, 0.48))
                )),
                1 => out.push_str(&format!(
                    "reset_uv\nscroll age:0:{} 0\nbeam {}\nglow back 0.45 glow:0.2:0.9\nfill back 0.35 0.5\n",
                    r(rng.f32(0.28, 0.55)),
                    r(rng.f32(0.55, 0.85))
                )),
                _ => out.push_str(&format!(
                    "reset_uv\nrepeat 2\noffset 0 {}\nbeam age:{w_lo}:{w_hi}\nedge trail:0.012:0.036\nfill back 0.85 0.8\n",
                    r(rng.f32(0.18, 0.34))
                )),
            }
        }
        Drawing::FireBird => {
            let sx = r(rng.f32(0.70, 1.05));
            let sy = r(rng.f32(1.10, 1.45));
            let wing = r(rng.f32(0.36, 0.56));
            let rot = r(rng.f32(0.30, 0.62));
            let r_lo = r(rng.f32(0.22, 0.34));
            let r_hi = r(rng.f32(0.46, 0.68));
            out.push_str(&format!(
                "scale {sx} {sy}\noffset 0 -0.1\nhex 0.42\nfill back 1.6 1\nglow back 1.0 glow:0.45:1.35\n"
            ));
            match variant {
                0 => out.push_str(&format!(
                    "reset_uv\nrepeat 2\noffset {wing} 0.08\nrotate {rot}\nscale 0.46 1.25\nhex 0.36\nfill back 0.95 0.9\n"
                )),
                1 => out.push_str(&format!(
                    "reset_uv\nrepeat 4\noffset {wing} 0.0\nrotate {rot}\ndisk {}\nfill back 1.15 0.85\n",
                    r(rng.f32(0.09, 0.16))
                )),
                _ => out.push_str(&format!(
                    "reset_uv\nscale 0.65 1.55\noffset 0 0.18\ndisk 0.28\nedge 0.026\nfill back 1.3 0.9\n"
                )),
            }
            out.push_str(&format!("reset_uv\nring age:{r_lo}:{r_hi} trail:0.02:0.06\nfill back 0.65 0.65\n"));
        }
        Drawing::Aura => {
            let blades = [6, 8, 10][variant];
            let spin = r(rng.f32(0.05, 0.14));
            let r_lo = r(rng.f32(0.16, 0.26));
            let r_hi = r(rng.f32(0.28, 0.44));
            out.push_str(&format!(
                "ring age:{r_lo}:{r_hi} trail:0.02:0.058\nfill back 1.75 1\nglow back 1.05 glow:0.35:1.25\n"
            ));
            match variant {
                0 => out.push_str(&format!(
                    "spin -{spin}\nrepeat {blades}\noffset {} 0\nscale 0.52 0.14\ndisk 0.48\nfill back 1.0 0.9\n",
                    r(rng.f32(0.42, 0.58))
                )),
                1 => out.push_str(&format!(
                    "spin {spin}\nrepeat {blades}\noffset {} 0\nhex 0.18\nedge 0.018\nfill back 1.15 0.85\n",
                    r(rng.f32(0.46, 0.64))
                )),
                _ => out.push_str(&format!(
                    "reset_uv\nspin {spin}\nrotate 0.393\nrepeat {blades}\noffset {} 0\ndisk 0.075\nfill back 1.6 0.95\n",
                    r(rng.f32(0.56, 0.78))
                )),
            }
        }
        _ => return Err("slot is not a generator family".into()),
    }

    if out == built_in {
        out.push_str("# variant\n");
    }
    from_text(&out)?;
    Ok(out)
}
