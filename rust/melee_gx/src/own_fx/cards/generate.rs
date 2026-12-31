use super::{PRESETS, from_text};
use melee_core::hash::StateHasher;

const SEED_VERSION: &str = "WG1";
const MAX_SEED_BYTES: usize = 128;

/// Generates editable, validated .fx source for a zero-based [`PRESETS`] slot.
/// Plain text selects the same layout as `WG1:<text>`. Seeds are case-sensitive, trimmed UTF-8
/// (1–128 bytes), and shared source from [`super::encode_seed`] round-trips byte for byte.
pub fn generate_preset(slot: usize, seed: &str) -> Result<String, String> {
    let &(name, ..) = PRESETS.get(slot).ok_or("invalid Workshop preset")?;
    let seed = seed.trim();
    let seed = match seed.split_once(':') {
        Some((SEED_VERSION, text)) => text.trim(),
        Some((version, _)) if version.starts_with("FX") && version[2..].bytes().all(|b| b.is_ascii_digit()) => {
            return Err("use FX1 share codes to import .fx source".into());
        }
        Some((version, _)) if version.starts_with("WG") && version[2..].bytes().all(|b| b.is_ascii_digit()) => {
            return Err("unsupported Workshop seed version".into());
        }
        _ => seed,
    };
    if seed.is_empty() || seed.len() > MAX_SEED_BYTES || seed.chars().any(char::is_control) {
        return Err("enter 1–128 bytes of seed text without control characters".into());
    }

    // Freeze the v1 recipes, hash inputs and RNG so a seed keeps its appearance across builds.
    let mut hash = StateHasher::new();
    for part in [SEED_VERSION, name, seed] {
        hash.write(part.as_bytes());
        hash.write(&[0]);
    }
    let mut rng = SeedRng(hash.finish());
    let motif = rng.pick(0, 2);
    let size = rng.hundredths(65, 76);
    let spin = rng.hundredths(3, 9) * if rng.pick(0, 1) == 0 { -1.0 } else { 1.0 };
    let tone = rng.hundredths(38, 92);
    let detail = match name {
        "reflector.fx" => reflector(motif, &mut rng, size, spin, tone),
        "prism.fx" => prism(motif, &mut rng, size, spin, tone),
        "plasma.fx" => plasma(motif, &mut rng, tone),
        "flame.fx" => flame(motif, &mut rng, size, spin, tone),
        "vortex.fx" => vortex(motif, &mut rng, size, spin, tone),
        _ => return Err("Workshop preset has no generator".into()),
    };
    let source = format!("fx 1\n# {SEED_VERSION} / {name}\n{detail}");
    from_text(&source)?;
    Ok(source)
}

struct SeedRng(u64);

impl SeedRng {
    fn pick(&mut self, min: u32, max: u32) -> u32 {
        // SplitMix64, with explicit wrapping and only integer draws.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let n = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        min + ((n ^ (n >> 31)) % u64::from(max - min + 1)) as u32
    }

    fn hundredths(&mut self, min: u32, max: u32) -> f32 {
        self.pick(min, max) as f32 / 100.0
    }
}

fn reflector(motif: u32, rng: &mut SeedRng, size: f32, spin: f32, tone: f32) -> String {
    let inner = rng.hundredths(34, 49);
    let inset = match motif {
        0 => format!("hex {inner:.2}\nedge 0.035"),
        1 => format!("ring {inner:.2} 0.045"),
        _ => format!("scale 0.68 1.12\nhex {inner:.2}\nedge 0.045"),
    };
    format!(
        "# Lattice rim\nhex {size:.2}\nedge width:0.018:0.05\nfill front 1.3 0.92\nglow back {tone:.2} glow:0.25:0.95\n\
         # Inset and moving corner ticks\nspin {spin:.2}\n{inset}\nfill back {tone:.2} age:0.94:0.62\n\
         reset_uv\nspin {spin:.2}\nrepeat 6\noffset {size:.2} 0\nscale 0.24 0.11\ndisk 0.46\nfill front 1.6 0.93\n"
    )
}

fn prism(motif: u32, rng: &mut SeedRng, size: f32, spin: f32, tone: f32) -> String {
    let count = [3, 5, 6][motif as usize];
    let stretch = rng.hundredths(25, 40);
    let crystal = ["hex 0.48\nedge 0.07", "hex 0.48", "disk 0.44\nedge 0.09"][motif as usize];
    format!(
        "# Prism eye\nring age:0.26:0.39 width:0.025:0.065\nfill back {tone:.2} 0.78\nglow back 0.95 glow:0.35:0.95\n\
         # Orbiting crystals\nspin {spin:.2}\nrepeat {count}\noffset {size:.2} 0\nrotate 0.33\nscale {stretch:.2} 0.20\n\
         {crystal}\nfill front 1.42 0.92\nedge 0.026\nfill front 1.85 cycle:0.6:0.95\n"
    )
}

fn plasma(motif: u32, rng: &mut SeedRng, tone: f32) -> String {
    let frequency = rng.hundredths(280, 720);
    let radius = rng.hundredths(24, 38);
    let shell = match motif {
        0 => format!("warp {frequency:.2} age:0.03:0.14\nbeam width:0.28:0.57\nedge 0.04\nfill back {tone:.2} 0.92"),
        1 => format!("offset 0 {radius:.2}\nbeam 0.066\nfill back {tone:.2} 0.84\n\
                      reset_uv\noffset 0 -{radius:.2}\nbeam 0.066\nfill back {tone:.2} 0.84"),
        _ => format!("noise {frequency:.2}\nbeam width:0.34:0.58\nfill back {tone:.2} noise:0.18:0.70"),
    };
    format!(
        "# Plasma sheath\n{shell}\nglow back {tone:.2} glow:0.25:0.75\n\
         # Unbroken beam core\nreset_uv\nbeam width:0.09:0.22\nfill back 1.55 cycle:0.72:0.98\n"
    )
}

fn flame(motif: u32, rng: &mut SeedRng, size: f32, spin: f32, tone: f32) -> String {
    let body = rng.hundredths(31, 44);
    let plume = match motif {
        0 => "repeat 2\noffset 0.47 0.05\nrotate 0.42\nscale 0.65 1.13\nhex 0.34",
        1 => "offset 0 -0.22\nscale 0.56 1.46\ndisk 0.44\nedge 0.05",
        _ => "repeat 3\noffset 0.46 0\nscale 0.84 0.32\nhex 0.38\nedge 0.06",
    };
    format!(
        "# Ember halo and flame plumes\nring age:0.39:{size:.2} width:0.02:0.05\nfill back {tone:.2} 0.59\n\
         reset_uv\nspin {spin:.2}\n{plume}\nfill back {tone:.2} trail:0.66:0.96\n\
         # Hot center\nreset_uv\nscale 0.73 1.21\nhex {body:.2}\nglow back 1.13 glow:0.4:0.9\nfill back 1.55 age:0.9:0.7\n"
    )
}

fn vortex(motif: u32, rng: &mut SeedRng, size: f32, spin: f32, tone: f32) -> String {
    let count = [4, 6, 8][motif as usize];
    let blade = ["disk 0.46", "ring 0.31 0.09", "hex 0.46"][motif as usize];
    let stretch = rng.hundredths(44, 59);
    let reverse = -spin;
    format!(
        "# Turbine blades\nspin {spin:.2}\nrepeat {count}\noffset 0.47 0.06\nrotate 0.43\nscale {stretch:.2} 0.22\n\
         {blade}\nfill back {tone:.2} trail:0.64:0.98\n\
         # Eye and counter-rotating beads\nreset_uv\nring age:0.17:0.30 width:0.022:0.062\n\
         fill back 1.59 0.92\nglow back 1.03 glow:0.4:1.0\n\
         spin {reverse:.2}\nrepeat {count}\noffset {size:.2} 0\ndisk 0.062\nfill back 1.34 cycle:0.59:0.91\n"
    )
}
