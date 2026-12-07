//! Silhouette render mode (`MELEE_SILHOUETTE=1`, render-only, opt-in): every frame becomes a two-colour mask, the
//! world one flat chroma key and each fighter one flat matte colour, for tracing to vector shapes.
//!
//! * The fighter render callback (melee_fighter `ftDrawCommon_800805C8`) brackets the fighter's own model draws with
//!   a DRAW_CLASS subcommand (`Gx::draw_class`, port n -> class n); everything else is class 0, the world.
//! * Every kept draw runs its own generated shader with the final colour replaced by a constant (alpha compare
//!   discards stay, so cut-out texels stay cut out), blending off. A world draw is kept only when it is opaque and
//!   depth-tested and depth-writing (it can hide a fighter behind it); translucent world draws (effects, particles,
//!   shadows, fog planes, screen flashes, the HUD) are left out, they could only paint the key colour over a fighter.
//! * Effects and items (by their GObj class) have classes of their own. `MELEE_SILHOUETTE_LAYER=fighters` (default):
//!   they draw nothing, so an opaque effect (Fox's reflector) cannot paint the key over a fighter; `effects`: the
//!   fighters draw nothing and every effect and item draw is kept, in `MELEE_SILHOUETTE_FX_COLOR` (default #00FFFF)
//!   and `MELEE_SILHOUETTE_ITEM_COLOR` (default #FF8800; projectiles are items). A deterministic run (the pose rig)
//!   rendered once per layer gives the fighter alone, the effect alone, and (their union) both, with no holes.
//! * Every EFB clear is the key colour; MSAA and the post effects layer are off, so no pixel is a blend of two.
//!
//! With the mode off nothing here runs: no subcommand is encoded, no pipeline differs, the frame is byte-identical.
use crate::shader::PipelineConfig;

/// The most fighter ports with their own colour (class 1..=PORTS).
pub const PORTS: usize = 6;

/// The draw class of effects (HSD_GOBJ_CLASS_EFFECT) and of items (HSD_GOBJ_CLASS_ITEM, _ITEMLINK; projectiles).
pub const EFFECT: u32 = 0x100;
pub const ITEM: u32 = 0x101;

/// The draw class for a GObj of this classifier, before its render callback (a fighter's callback sets its own port).
pub fn gobj_class(classifier: u16) -> u32 {
    match classifier {
        6 | 7 => ITEM,
        8 => EFFECT,
        _ => 0,
    }
}

/// `MELEE_SILHOUETTE_LAYER`: what the frame shows besides the world's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// The fighters; effects and items draw nothing.
    Fighters,
    /// Effects and items; the fighters draw nothing.
    Effects,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Silhouette {
    /// The world's colour (`MELEE_SILHOUETTE_KEY`, default #00FF00).
    pub key: [u8; 3],
    /// Each port's fighter colour (`MELEE_SILHOUETTE_COLORS`, a comma list by port, falling back to
    /// `MELEE_SILHOUETTE_COLOR`, default #111111).
    pub ports: [[u8; 3]; PORTS],
    pub layer: Layer,
    /// The effects' and the items' colours (the effects layer).
    pub fx: [u8; 3],
    pub item: [u8; 3],
}

/// `#rrggbb` or `rrggbb` (case-insensitive).
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

impl Silhouette {
    pub const DEFAULT_KEY: [u8; 3] = [0x00, 0xFF, 0x00];
    pub const DEFAULT_COLOR: [u8; 3] = [0x11, 0x11, 0x11];
    pub const DEFAULT_FX: [u8; 3] = [0x00, 0xFF, 0xFF];
    pub const DEFAULT_ITEM: [u8; 3] = [0xFF, 0x88, 0x00];

    /// `MELEE_SILHOUETTE_LAYER` (`fighters`, `effects`) and the effect and item colours.
    pub fn with_layer(mut self, layer: Option<&str>, fx: Option<&str>, item: Option<&str>) -> Result<Self, String> {
        self.layer = match layer.map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty()).as_deref() {
            None | Some("fighters") | Some("fighter") => Layer::Fighters,
            Some("effects") | Some("effect") | Some("fx") => Layer::Effects,
            Some(v) => return Err(format!("MELEE_SILHOUETTE_LAYER={v}: wants fighters or effects")),
        };
        for (name, v, slot) in [("MELEE_SILHOUETTE_FX_COLOR", fx, &mut self.fx), ("MELEE_SILHOUETTE_ITEM_COLOR", item, &mut self.item)] {
            if let Some(v) = v.filter(|v| !v.trim().is_empty()) {
                *slot = parse_hex(v).ok_or_else(|| format!("{name}: '{v}' is not a #rrggbb colour"))?;
            }
        }
        if self.fx == self.key || self.item == self.key {
            return Err("silhouette: the effect or item colour equals the key".into());
        }
        Ok(self)
    }

    /// The mode from its variables' values (None: off). A malformed colour is an error, not a silent default.
    pub fn parse(on: Option<&str>, color: Option<&str>, colors: Option<&str>, key: Option<&str>) -> Result<Option<Self>, String> {
        if !on.is_some_and(|v| matches!(v.trim(), "1" | "on" | "true" | "yes")) {
            return Ok(None);
        }
        let col = |name: &str, v: &str| parse_hex(v).ok_or_else(|| format!("{name}: '{v}' is not a #rrggbb colour"));
        let key = match key.filter(|v| !v.trim().is_empty()) {
            Some(v) => col("MELEE_SILHOUETTE_KEY", v)?,
            None => Self::DEFAULT_KEY,
        };
        let base = match color.filter(|v| !v.trim().is_empty()) {
            Some(v) => col("MELEE_SILHOUETTE_COLOR", v)?,
            None => Self::DEFAULT_COLOR,
        };
        let mut ports = [base; PORTS];
        if let Some(list) = colors.filter(|v| !v.trim().is_empty()) {
            for (i, v) in list.split(',').enumerate().take(PORTS) {
                if !v.trim().is_empty() {
                    ports[i] = col("MELEE_SILHOUETTE_COLORS", v)?;
                }
            }
        }
        if ports.contains(&key) {
            return Err(format!("silhouette: a fighter colour equals the key #{:02x}{:02x}{:02x}", key[0], key[1], key[2]));
        }
        Ok(Some(Self { key, ports, layer: Layer::Fighters, fx: Self::DEFAULT_FX, item: Self::DEFAULT_ITEM }))
    }

    /// The mode from the environment, read once per process. A bad value is reported and the mode stays off.
    pub fn get() -> Option<&'static Silhouette> {
        static S: std::sync::OnceLock<Option<Silhouette>> = std::sync::OnceLock::new();
        S.get_or_init(|| {
            let v = |k: &str| std::env::var(k).ok();
            match Self::parse(v("MELEE_SILHOUETTE").as_deref(), v("MELEE_SILHOUETTE_COLOR").as_deref(), v("MELEE_SILHOUETTE_COLORS").as_deref(), v("MELEE_SILHOUETTE_KEY").as_deref())
                .and_then(|s| s.map(|s| s.with_layer(v("MELEE_SILHOUETTE_LAYER").as_deref(), v("MELEE_SILHOUETTE_FX_COLOR").as_deref(), v("MELEE_SILHOUETTE_ITEM_COLOR").as_deref())).transpose())
            {
                Ok(s) => {
                    if let Some(s) = &s {
                        eprintln!("gx: silhouette mode on: key {}, ports {}", hex(s.key), s.ports.iter().map(|c| hex(*c)).collect::<Vec<_>>().join(","));
                    }
                    s
                }
                Err(e) => {
                    eprintln!("gx: {e}; silhouette mode off");
                    None
                }
            }
        })
        .as_ref()
    }

    /// Whether the mode is on in this process.
    pub fn on() -> bool {
        Self::get().is_some()
    }

    /// The colour of a draw of class `class` (0 the world, n port n; past the list: the last port's).
    pub fn color_of(&self, class: u32) -> [u8; 3] {
        match class {
            0 => self.key,
            EFFECT => self.fx,
            ITEM => self.item,
            n => self.ports[(n as usize - 1).min(PORTS - 1)],
        }
    }

    /// Whether a draw is drawn at all in the mode: every fighter draw; a world draw only when it is opaque,
    /// colour-writing and depth-tested with depth writes (one that can stand in front of a fighter).
    pub fn keeps(&self, class: u32, pc: &PipelineConfig) -> bool {
        Self::keeps_class(self.layer, class, pc.blend_mode == crate::consts::GX_BM_NONE && pc.color_update && pc.depth_compare && pc.depth_update)
    }
    /// [`Self::keeps`] given the layer and whether the draw is opaque and depth-writing. A world draw only when
    /// opaque (it can hide what is behind it); the fighters in the fighters layer; effects and items in the effects
    /// layer (all of them: a translucent flame is still its shape).
    pub fn keeps_class(layer: Layer, class: u32, opaque_depth: bool) -> bool {
        match class {
            0 => opaque_depth,
            EFFECT | ITEM => layer == Layer::Effects,
            _ => layer == Layer::Fighters,
        }
    }

    /// The pixel class of an RGBA8 frame's pixel: Some(0) the key, Some(n) port n's colour (the first port with
    /// it), None anything else (a defect: a blended or shaded pixel).
    pub fn classify(&self, px: [u8; 3]) -> Option<u32> {
        if px == self.key {
            return Some(0);
        }
        self.ports.iter().position(|c| *c == px).map(|i| i as u32 + 1)
    }

    /// Pixel counts of an RGBA8 frame: [key, port 1..=PORTS], and the count of pixels in none of the colours.
    pub fn census(&self, rgba: &[u8]) -> ([u64; PORTS + 1], u64) {
        let mut n = [0u64; PORTS + 1];
        let mut other = 0;
        for p in rgba.chunks_exact(4) {
            match self.classify([p[0], p[1], p[2]]) {
                Some(c) => n[c as usize] += 1,
                None => other += 1,
            }
        }
        (n, other)
    }
}

pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// A generated GX shader with its fragment colour replaced by the constant `rgb` (opaque). The alpha compare
/// (`discard`) and a Z-texture depth write above the output stay. None: the source has no known output form.
pub fn flat_wgsl(src: &str, rgb: [u8; 3]) -> Option<String> {
    flat_wgsl_cut(src, rgb, Cut::None)
}

/// How a blended effect or item draw keeps only its visible shape: an effect is a textured card (a swing trail, a
/// puff of smoke) whose flat colour would otherwise fill the whole card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    /// Every fragment (opaque draws, fighters, the world).
    None,
    /// Alpha blending: fragments under [`CUT`] alpha are dropped.
    Alpha,
    /// Additive blending (dst factor one): what it adds, its brightest channel (times alpha if alpha-scaled).
    Additive { alpha: bool },
}

/// The coverage under which a cut fragment is dropped.
pub const CUT: f32 = 0.35;

impl Cut {
    /// The cut of a draw of class `class` with this pipeline: effects and items when blended.
    pub fn of(class: u32, pc: &PipelineConfig) -> Cut {
        Self::of_blend(class, pc.blend_mode, pc.blend_fac_src, pc.blend_fac_dst)
    }

    /// [`Self::of`] given the blend mode and factors.
    pub fn of_blend(class: u32, mode: u32, src: u32, dst: u32) -> Cut {
        use crate::consts::*;
        if !matches!(class, EFFECT | ITEM) || mode == GX_BM_NONE {
            return Cut::None;
        }
        if dst == GX_BL_ONE {
            Cut::Additive { alpha: src == GX_BL_SRCALPHA }
        } else {
            Cut::Alpha
        }
    }
}

/// [`flat_wgsl`] with fragments of low coverage dropped first ([`Cut`]).
pub fn flat_wgsl_cut(src: &str, rgb: [u8; 3], cut: Cut) -> Option<String> {
    let c = format!("vec4f({:?}, {:?}, {:?}, 1.0)", rgb[0] as f32 / 255.0, rgb[1] as f32 / 255.0, rgb[2] as f32 / 255.0);
    let test = match cut {
        Cut::None => String::new(),
        Cut::Alpha => format!("if (prev.a < {CUT:?}) {{ discard; }} "),
        Cut::Additive { alpha } => {
            let a = if alpha { " * prev.a" } else { "" };
            format!("if (max(prev.r, max(prev.g, prev.b)){a} < {CUT:?}) {{ discard; }} ")
        }
    };
    let fs = src.find("fn fs_main(")?;
    let (head, body) = src.split_at(fs);
    for (pat, rep) in [("out.color = prev;", format!("{test}out.color = {c};")), ("return prev;", format!("{test}return {c};"))] {
        if let Some(k) = body.rfind(pat) {
            return Some(format!("{head}{}{rep}{}", &body[..k], &body[k + pat.len()..]));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_and_items_never_draw() {
        use Layer::*;
        assert_eq!(gobj_class(8), EFFECT);
        assert_eq!(gobj_class(6), ITEM);
        assert_eq!(gobj_class(3), 0);
        assert!(!Silhouette::keeps_class(Fighters, EFFECT, true), "an opaque effect is dropped, not drawn as the key");
        assert!(!Silhouette::keeps_class(Fighters, ITEM, true));
        assert!(Silhouette::keeps_class(Fighters, 0, true), "an opaque world draw still hides a fighter behind it");
        assert!(!Silhouette::keeps_class(Fighters, 0, false));
        assert!(Silhouette::keeps_class(Fighters, 1, false), "every fighter draw is kept");
        assert!(Silhouette::keeps_class(Effects, EFFECT, false), "a translucent effect is its shape");
        assert!(Silhouette::keeps_class(Effects, ITEM, true));
        assert!(!Silhouette::keeps_class(Effects, 1, true), "no fighter in the effects layer");
        let s = Silhouette::parse(Some("1"), None, None, None).unwrap().unwrap();
        assert_eq!(s.layer, Fighters);
        let s = s.with_layer(Some("effects"), None, Some("#123456")).unwrap();
        assert_eq!((s.layer, s.color_of(EFFECT), s.color_of(ITEM)), (Effects, Silhouette::DEFAULT_FX, [0x12, 0x34, 0x56]));
        assert!(s.clone().with_layer(Some("both"), None, None).is_err());
        assert!(s.with_layer(None, Some("#00ff00"), None).is_err(), "an effect colour equal to the key is refused");
    }

    #[test]
    fn off_unless_set() {
        assert_eq!(Silhouette::parse(None, Some("#ff0000"), None, None), Ok(None));
        assert_eq!(Silhouette::parse(Some("0"), None, None, None), Ok(None));
    }

    #[test]
    fn defaults_and_lists() {
        let s = Silhouette::parse(Some("1"), None, None, None).unwrap().unwrap();
        assert_eq!(s.key, [0, 255, 0]);
        assert_eq!(s.ports, [[0x11; 3]; PORTS]);
        let s = Silhouette::parse(Some("1"), Some("#222222"), Some("#ff0000,,#0000FF"), Some("00ff00")).unwrap().unwrap();
        assert_eq!(s.color_of(0), [0, 255, 0]);
        assert_eq!(s.color_of(1), [255, 0, 0]);
        assert_eq!(s.color_of(2), [0x22; 3]);
        assert_eq!(s.color_of(3), [0, 0, 255]);
        assert_eq!(s.color_of(4), [0x22; 3]);
        assert_eq!(s.color_of(99), [0x22; 3]);
        assert!(Silhouette::parse(Some("1"), Some("#12345"), None, None).is_err());
        assert!(Silhouette::parse(Some("1"), Some("#00ff00"), None, None).is_err(), "a port colour equal to the key is refused");
    }

    #[test]
    fn census_counts() {
        let s = Silhouette::parse(Some("1"), None, Some("#111111,#ff0000"), None).unwrap().unwrap();
        let px = [0, 255, 0, 255, 0x11, 0x11, 0x11, 255, 255, 0, 0, 255, 1, 2, 3, 255];
        let (n, other) = s.census(&px);
        assert_eq!(&n[..3], &[1, 1, 1]);
        assert_eq!(other, 1);
    }

    #[test]
    fn flat_wgsl_replaces_the_output_only() {
        let src = "fn vs_main() {}\n@fragment\nfn fs_main(in: VertexOutput) -> @location(0) vec4f {\n    if (a) { discard; }\n    return prev;\n}\n";
        let w = flat_wgsl(src, [0x11, 0x11, 0x11]).unwrap();
        assert!(w.contains("discard;"));
        assert!(!w.contains("return prev;"));
        assert!(w.contains("return vec4f(0.06666667, 0.06666667, 0.06666667, 1.0);"), "{w}");
        let src2 = "fn fs_main(in: VertexOutput) -> FragmentOutput {\n    var out: FragmentOutput;\n    out.color = prev;\n    out.depth = 0.5;\n    return out;\n}\n";
        let w2 = flat_wgsl(src2, [0, 255, 0]).unwrap();
        assert!(w2.contains("out.color = vec4f(0.0, 1.0, 0.0, 1.0);") && w2.contains("out.depth = 0.5;"), "{w2}");
        let w3 = flat_wgsl_cut(src, [0, 255, 255], Cut::Alpha).unwrap();
        assert!(w3.contains("if (prev.a < 0.35) { discard; } return vec4f(0.0, 1.0, 1.0, 1.0);"), "{w3}");
        let w4 = flat_wgsl_cut(src2, [0, 255, 255], Cut::Additive { alpha: true }).unwrap();
        assert!(w4.contains("if (max(prev.r, max(prev.g, prev.b)) * prev.a < 0.35) { discard; } out.color ="), "{w4}");
    }

    #[test]
    fn blended_effects_are_cut_to_their_shape() {
        use crate::consts::*;
        let of = Cut::of_blend;
        assert_eq!(of(EFFECT, GX_BM_NONE, GX_BL_ONE, GX_BL_ZERO), Cut::None, "an opaque effect is whole");
        assert_eq!(of(EFFECT, GX_BM_BLEND, GX_BL_SRCALPHA, GX_BL_INVSRCALPHA), Cut::Alpha);
        assert_eq!(of(1, GX_BM_BLEND, GX_BL_SRCALPHA, GX_BL_INVSRCALPHA), Cut::None, "a fighter is never cut");
        assert_eq!(of(ITEM, GX_BM_BLEND, GX_BL_SRCALPHA, GX_BL_ONE), Cut::Additive { alpha: true });
        assert_eq!(of(EFFECT, GX_BM_BLEND, GX_BL_ONE, GX_BL_ONE), Cut::Additive { alpha: false });
    }
}
