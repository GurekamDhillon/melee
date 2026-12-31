//! A costume's own drawing in place of an effect's model: a quad in the GX stream whose shader ends in a function of
//! `own_fx.wgsl` instead of the TEV's colour. So the depth test, the draw order, the widening and the pictures between
//! ticks are the game's. [`quad`] marks its draw with an alpha compare that passes always and that no game code uses.
use crate::api::GxColor;
use crate::consts::*;
use crate::shader::{build_shader_source, PipelineConfig, ShaderConfig};
use crate::shim::GxShim;

pub mod cards;

/// The function of `own_fx.wgsl` that draws.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Drawing {
    Shine,
    Laser,
    FireBird,
    Aura,
    /// A card program: its place in [`cards::PRESETS`].
    Card0,
    Card1,
    Card2,
    Card3,
    Card4,
}
const CARDS: [Drawing; cards::PRESETS.len()] = [Drawing::Card0, Drawing::Card1, Drawing::Card2, Drawing::Card3, Drawing::Card4];
/// Each with the `front` it is drawn with.
const DRAWINGS: [(Drawing, bool); 12] = [
    (Drawing::Shine, false), (Drawing::Shine, true), (Drawing::Laser, false), (Drawing::FireBird, false),
    (Drawing::Aura, false), (Drawing::Card0, false), (Drawing::Card0, true), (Drawing::Card1, false), (Drawing::Card1, true),
    (Drawing::Card2, false), (Drawing::Card3, false), (Drawing::Card4, false),
];

const MARK: u32 = 0xF1;
pub const PRESET_COUNT: usize = cards::PRESETS.len();
pub type PortPrograms = [Option<cards::Program>; PRESET_COUNT];

pub fn compile_seed(seed: &str) -> Result<cards::Program, String> {
    cards::seed_program(seed)
}

/// Match-only instructions, indexed by port and preset. The GX frame keeps its own buffer reference.
pub struct MatchPrograms {
    present: [[bool; PRESET_COUNT]; 4],
    buffer: std::sync::Arc<[u8]>,
}

impl MatchPrograms {
    pub fn new(ports: &[PortPrograms; 4]) -> Self {
        // Bank zero is reserved for the Workshop. Matches use banks one through four.
        let mut table = vec![[0u32; 8]; 5 * PRESET_COUNT];
        let present = std::array::from_fn(|port| {
            std::array::from_fn(|index| {
                let Some(p) = &ports[port][index] else { return false };
                table[(port + 1) * PRESET_COUNT + index] = [table.len() as u32, p.len() as u32, 0, 0, 0, 0, 0, 0];
                table.extend_from_slice(&p.ops);
                true
            })
        });
        Self { present, buffer: bytemuck::cast_slice(table.as_slice()).into() }
    }

    pub fn quad(&self, s: &mut GxShim, q: &Quad, port: u8) {
        draw_quad(s, q, Some((self, port)));
    }
}

pub struct Quad {
    pub drawing: Drawing,
    pub colors: [GxColor; 3],
    /// Frames since the start.
    pub age: u16,
    /// The shine: frames since it was hit (0: not). The laser: half its length, in 1/256 of half its height.
    /// The Fire Bird: 1 in flight.
    pub state: u16,
    /// Over everything drawn so far, or behind what stands before it.
    pub front: bool,
    /// The corners in the space of matrix 0, each with its x and y in the drawing (0..1, y up), both times `k`, and `k`: 1,
    /// or how much nearer the camera it is on its line of sight, so that the drawing looks the same from there.
    pub at: [([f32; 3], [f32; 3]); 4],
}

/// A whole drawing's corners.
pub const CORNERS: [[f32; 3]; 4] = [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]];

/// Draw `q` with the matrix loaded in slot 0. The caller's idea of the GX state is stale afterwards.
pub fn quad(s: &mut GxShim, q: &Quad) {
    draw_quad(s, q, None);
}

fn draw_quad(s: &mut GxShim, q: &Quad, program: Option<(&MatchPrograms, u8)>) {
    s.set_cull_mode(GX_CULL_NONE);
    let mut k0 = q.colors[0];
    let mut drawing = q.drawing;
    // an alpha of 255 is the disc's own colours, not a tune
    let mut bank = 0;
    if k0.a != 255 {
        if let Some(index) = cards::PRESETS.iter().position(|p| p.1 == drawing && p.2 == k0.a >> 4) {
            let available = if let Some((programs, port)) = program {
                if programs.present[port as usize][index] {
                    bank = port + 1;
                    s.gx.frame_fx.get_or_insert_with(|| programs.buffer.clone());
                    true
                } else {
                    false
                }
            } else {
                cards::program(drawing, k0.a >> 4).is_some()
            };
            if available {
                drawing = CARDS[index];
            } else {
                k0.a &= 15; // the move's first style, keeping the user's width
            }
        }
    }
    s.set_alpha_compare(GX_NEVER, MARK as u8, GX_AOP_XNOR, GX_NEVER, drawing as u8);
    s.set_z_comp_loc(true);
    s.set_z_mode(true, if q.front { GX_ALWAYS } else { GX_LEQUAL }, false);
    s.set_blend_mode(GX_BM_BLEND, GX_BL_ONE, GX_BL_INVSRCALPHA, GX_LO_CLEAR);
    s.set_color_update(true);
    s.set_alpha_update(false);
    s.set_dst_alpha(false, 0);
    s.set_num_chans(1);
    s.set_chan_ctrl(GX_COLOR0A0, false, GX_SRC_REG, GX_SRC_VTX, GX_LIGHT_NULL, GX_DF_NONE, GX_AF_NONE);
    s.set_num_tex_gens(0);
    s.set_num_ind_stages(0);
    // a stage for each constant the drawing reads
    s.set_num_tev_stages(4);
    let ([a, b], [c, d]) = (q.age.to_le_bytes(), q.state.to_le_bytes());
    static SHOT: std::sync::OnceLock<Option<u8>> = std::sync::OnceLock::new();
    let mut k1 = q.colors[1];
    let mut k2 = q.colors[2];
    if q.drawing == Drawing::Laser && k0.a == 255 {
        if let Some(shape) = *SHOT.get_or_init(|| match std::env::var("MELEE_TOY_SHOT").as_deref() {
            Ok("comet") => Some(1),
            Ok("arc") => Some(2),
            _ => None,
        }) {
            k0.a = shape * 16 + 4;
            k1.a = 4 * 16 + 4;
            k2.a = 4;
        }
    }
    let k = [k0, k1, k2, GxColor::new(a, b, c, d)];
    for (i, k) in (0..).zip(k) {
        s.set_tev_order(i, GX_TEXCOORD_NULL, GX_TEXMAP_NULL, GX_COLOR0A0);
        s.set_tev_op(i, GX_PASSCLR);
        s.set_tev_color_in(i, GX_CC_RASC, GX_CC_ZERO, GX_CC_ZERO, GX_CC_KONST);
        s.set_tev_swap_mode(i, 0, 0);
        s.set_tev_kcolor_sel(i, GX_TEV_KCSEL_K0 + i);
        s.set_tev_kcolor(i, k);
    }
    s.clear_vtx_desc();
    s.set_vtx_desc(GX_VA_POS, GX_DIRECT);
    s.set_vtx_desc(GX_VA_CLR0, GX_DIRECT);
    s.set_vtx_attr_fmt(GX_VTXFMT0, GX_VA_POS, GX_POS_XYZ, GX_F32, 0);
    s.set_vtx_attr_fmt(GX_VTXFMT0, GX_VA_CLR0, GX_CLR_RGBA, GX_RGBA8, 0);
    s.begin(GX_QUADS, GX_VTXFMT0, 4);
    for (p, xyk) in q.at {
        let [x, y, k] = xyk.map(|v| (v * 255.0).round() as u8);
        s.gx.position3f32(p[0], p[1], p[2]);
        s.gx.color4u8(x, y, if q.front { 248 | bank } else { bank }, k);
    }
    s.end();
}

/// The shader of `c`: the generated one, ending in the drawing's function if [`quad`] made the draw.
pub(crate) fn shader_source(c: &ShaderConfig) -> String {
    let a = c.alpha_compare;
    if (a.comp0, a.ref0, a.op, a.comp1) != (GX_NEVER, MARK, GX_AOP_XNOR, GX_NEVER) {
        return build_shader_source(c, u32::MAX);
    }
    // the same shader on every stage: a drawing takes no fog
    let c = ShaderConfig { fog_type: GX_FOG_NONE as u8, fog_range_enabled: false, tcgs: Default::default(), tev_swap_table: ShaderConfig::default().tev_swap_table, ..c.clone() };
    let end = "return prev;";
    let src = build_shader_source(&c, u32::MAX);
    debug_assert_eq!(src.matches(end).count(), 1);
    let input = format!("own_input({}u, rast0, ubuf.kcolor0, ubuf.kcolor1, ubuf.kcolor2, ubuf.kcolor3)", a.ref1);
    let (vm, call) = if let Some(n) = CARDS.iter().position(|&d| d as u32 == a.ref1) {
        // the quad's space is its family's
        let family = cards::PRESETS[n].1 as u32;
        let input = format!("own_input({family}u, rast0, ubuf.kcolor0, ubuf.kcolor1, ubuf.kcolor2, ubuf.kcolor3)");
        (include_str!("own_fx/cards.wgsl"), format!("own_cards({n}u + (u32(round(rast0.b * 255.0)) & 7u) * {PRESET_COUNT}u, {input})"))
    } else {
        ("", format!("own_fx({}u, {input})", a.ref1))
    };
    src.replace("\n@fragment\n", &format!("\n{}{vm}\n@fragment\n", include_str!("own_fx.wgsl")))
        .replace(end, &format!("prev = {call};\n    {end}"))
}

/// Every drawing's pipeline, to have before a match: a draw without one is left out.
pub(crate) fn pipelines() -> Vec<PipelineConfig> {
    let mut s = GxShim::new();
    let c = GxColor::new(0, 0, 0, 0);
    for (drawing, front) in DRAWINGS {
        quad(&mut s, &Quad { drawing, colors: [c; 3], age: 0, state: 0, front, at: [([0.0; 3], CORNERS[0]); 4] });
    }
    s.gx.draw_done();
    s.gx.state.take_draws().iter().map(|d| (*d.config).clone()).collect()
}

pub mod check {
    use super::*;

    #[cfg_attr(test, test)]
    fn shaders_are_valid() {
        let all = pipelines();
        assert_eq!(all.len(), DRAWINGS.len());
        for (pc, (d, _)) in all.iter().zip(DRAWINGS) {
            let src = shader_source(&pc.shader);
            let family = CARDS.iter().position(|&c| c == d).map_or(d, |n| cards::PRESETS[n].1);
            assert!(src.contains(&format!("own_input({}u,", family as u8)));
            // `var<immediate>` is this wgpu's push constant
            let m = wgpu::naga::front::wgsl::parse_str(&crate::render::adapt_wgsl(&src)).map_err(|e| e.emit_to_string(&src));
            let m = m.unwrap_or_else(|e| panic!("{e}"));
            wgpu::naga::valid::Validator::new(wgpu::naga::valid::ValidationFlags::all(), wgpu::naga::valid::Capabilities::all()).validate(&m).unwrap_or_else(|e| panic!("{e:?}"));
            // a stage's fog is no other shader
            let foggy = ShaderConfig { fog_type: 2, ..pc.shader.clone() };
            assert_eq!(shader_source(&foggy), src);
        }
    }

    #[cfg_attr(test, test)]
    fn other_draws_keep_their_shader() {
        let c = ShaderConfig { alpha_compare: Default::default(), ..pipelines()[0].shader.clone() };
        assert_eq!(shader_source(&c), build_shader_source(&c, u32::MAX));
    }

    #[cfg_attr(test, test)]
    fn compiler_limits() {
        use cards::from_text;
        let valid = "disk 0.6\nfill back 1 1";
        for bad in [
            "fx 2", "fx 1\nwarp 5 NaN", "fx 1\nring age:0:inf 0.1", "fx 1\ndisk -1",
            "fx 1\nwarp 2 0.1 extra", "fx 1\nmask 1", "fx 1\ndisk distance:0.1:1",
            "fx 1\ndisk noise:0.1:1", "fx 1\nrotate r99:0:1", "fx 1\nremap 0 1", "fx 1\nfill front 0 1",
        ] {
            assert!(from_text(&format!("{bad}\n{valid}")).is_err(), "accepted {bad}");
        }
        assert!(from_text("fx 1\ndisk 1").is_err());
        let limit = format!("fx 1\n{}{valid}", "reset_uv\n".repeat(62));
        assert_eq!(from_text(&limit).unwrap().len(), 64);
        assert!(from_text(&limit.replace("disk 0.6", "disk age:1:0.1")).err().unwrap().contains("instructions"));
        assert!(from_text(&format!("fx 1\n{}{valid}", "warp 4 0.1\n".repeat(6))).err().unwrap().contains("cost"));
        let p = from_text("fx 1\nring age:1:0.1 width:0.01:0.1\nfill front 0 1").unwrap();
        assert_eq!(&p.ops[0][..3], &[1, 13, 1]);
        assert_eq!(&p.ops[1][..3], &[1, 14, 6]);
        assert_eq!(&p.ops[2][..4], &[7, 0, 13, 14]);
        assert_eq!(p.cost, 7);
    }

    fn match_ports(r: &mut crate::render::Renderer, s: &mut GxShim) -> Result<(), String> {
        let colors = [GxColor::new(35, 240, 212, 52); 3];
        let at = CORNERS.map(|c| ([(c[0] - 0.5) * 0.8, (c[1] - 0.5) * 0.8, -0.5], c));
        let q = Quad { drawing: Drawing::Shine, colors, age: 16, state: 0, front: false, at };
        let programs = |radii: [f32; 2]| {
            std::array::from_fn(|port| std::array::from_fn(|i| {
                (port < 2 && i == 0).then(|| {
                    cards::from_text(&format!("fx 1\ndisk {}\nfill back 1 1", radii[port])).unwrap()
                })
            }))
        };
        let a = MatchPrograms::new(&programs([0.25, 0.8]));
        let b = MatchPrograms::new(&programs([0.8, 0.25]));
        let mut frame = |fx: &MatchPrograms, port| {
            fx.quad(s, &q, port);
            s.copy_disp(false);
            s.take_frame().unwrap()
        };
        // Prepare the first two frames only after the next match has submitted one.
        let first = frame(&a, 0);
        let second = frame(&a, 1);
        let next = frame(&b, 0);
        let lit = |pixels: Vec<u8>| pixels.chunks_exact(4).filter(|p| p[1] > 32).count();
        let a0 = lit(r.render(&s.gx.state, &first));
        let a1 = lit(r.render(&s.gx.state, &second));
        let b0 = lit(r.render(&s.gx.state, &next));
        if !(a0 > 0 && a1 > 2 * a0 && a1 == b0) {
            return Err(format!("port-specific program readback mismatch ({a0}, {a1}, {b0})"));
        }
        println!("PASS distinct per-port GPU programs and queued frame isolation");
        Ok(())
    }

    /// `melee fx-check` runs without a disc: the checks, then each preset beside the move's first style, on the GPU.
    /// `MELEE_FX_SHEET=DIR` keeps the pictures (raw RGBA, 640x480).
    pub fn run() -> Result<(), String> {
        use crate::{gputime, render::Renderer};
        cards::check_workshop()?;
        compiler_limits();
        shaders_are_valid();
        other_draws_keep_their_shader();
        println!("PASS compiler limits, remaps and {} GX shader configurations", DRAWINGS.len());
        let sheet = std::env::var_os("MELEE_FX_SHEET").map(std::path::PathBuf::from);
        let mut r = Renderer::new(640, 480).expect("offscreen GPU");
        assert!(r.pipe_factory().set_sync());
        println!("{} {:?} {}x{} MSAA {}x", r.adapter_info.name, r.adapter_info.backend, r.width, r.height, r.samples);
        let mut s = GxShim::new();
        s.set_copy_clear(GxColor::new(0, 0, 0, 255), 0xFF_FFFF);
        s.set_viewport(0., 0., 640., 480., 0., 1.);
        s.set_scissor(0, 0, 640, 480);
        let m = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]];
        s.load_pos_mtx_imm(&m, GX_PNMTX0);
        s.set_projection(&[m[0], m[1], [0., 0., -1., -1.], [0., 0., 0., 1.]], GX_ORTHOGRAPHIC);
        for (name, family, card, _) in cards::PRESETS {
            let program = cards::program(family, card).unwrap_or_else(|| panic!("invalid {name}"));
            println!("{name}: {} ops, cost {}", program.len, program.cost);
            // the quad's half size in pixels, and the state the family reads
            let ((w, h), state) = match family {
                Drawing::Laser => ((160., 60.), 1280),
                Drawing::FireBird => ((90., 88.), 0),
                _ => ((110., 110.), 0),
            };
            let fronts: &[bool] = if family == Drawing::Shine { &[false, true] } else { &[false] };
            let mut images = Vec::new();
            for (style, count, age) in [(0, 1, 40), (card, 1, 40), (card, 1, 52), (card, 4, 40), (0, 4, 40)] {
                for _ in 0..count {
                    for &front in fronts {
                        let colors = [GxColor::new(35, 76, 212, style * 16 + 4), GxColor::new(55, 178, 182, 69), GxColor::new(68, 242, 162, 4)];
                        let at = CORNERS.map(|c| ([(c[0] - 0.5) * w / 160., (c[1] - 0.5) * h / 120., -0.5], c));
                        quad(&mut s, &Quad { drawing: family, colors, age, state, front, at });
                    }
                }
                s.gx.draw_done();
                let draws = s.gx.state.take_draws();
                assert_eq!(draws.len(), fronts.len() * count);
                let image = r.render(&s.gx.state, &draws);
                assert!(r.shader_errors.is_empty(), "{}", r.shader_errors.join("\n"));
                assert!(r.gpu_fault().is_none(), "{:?}", r.gpu_fault());
                assert!(image.chunks_exact(4).any(|p| p[1] > 32), "{name}: empty effect");
                if let Some(dir) = &sheet {
                    std::fs::write(dir.join(format!("{name}-{style}-{count}-{age}.rgba")), &image).expect("sheet");
                }
                images.push(image);
                if gputime::on() && age == 40 {
                    for _ in 0..32 {
                        r.render_frame(&s.gx.state, &draws);
                    }
                    gputime::take_times();
                    for _ in 0..300 {
                        r.render_frame(&s.gx.state, &draws);
                    }
                    let kind = if style == card { "cards" } else { "first style" };
                    println!("  {kind} x{count} {}", gputime::summary(&gputime::take_times()));
                }
            }
            assert!(images[0] != images[1], "{name}: matched the first style");
            assert!(images[1] != images[2], "{name}: does not move with age");
        }
        println!("PASS GPU readback, age and overlap");
        match_ports(&mut r, &mut s)
    }
}
