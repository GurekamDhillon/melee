//! Silhouette mode (melee_gx `silhouette`) end to end on a synthetic scene: GX API -> FIFO decode (the DRAW_CLASS
//! subcommand) -> the flat pipelines -> wgpu, offscreen, read back. The captured frame must hold only the key and the
//! fighter colours: shading, vertex colours, blending and the game's clear colour all gone, edges hard.
//!
//! Its own test binary: the mode is read from the environment once per process, so it is set here before the
//! renderer is made and no other test shares the process. Needs a GPU adapter (skipped without one, as tests/render.rs).
#![allow(non_upper_case_globals)]
use melee_gx::api::{Gx, GxColor};
use melee_gx::consts::*;
use melee_gx::render::Renderer;
use melee_gx::silhouette::Silhouette;

/// A quad of two triangles with a vertex-colour gradient (shaded input the mode must flatten).
fn quad(gx: &mut Gx, x0: f32, y0: f32, x1: f32, y1: f32, a: u8) {
    let v = [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)];
    gx.begin(GX_TRIANGLES, GX_VTXFMT0, 6);
    for (i, (x, y)) in v.iter().enumerate() {
        gx.position3f32(*x, *y, -50.0);
        gx.color4u8(40 + i as u8 * 30, 200 - i as u8 * 25, 90, a);
    }
    gx.end();
}

fn scene(gx: &mut Gx) {
    // the game's clear colour is not the key: the mode replaces it
    gx.set_copy_clear(GxColor::new(32, 48, 64, 255), 0xFF_FFFF);
    gx.set_viewport(0.0, 0.0, 640.0, 480.0, 0.0, 1.0);
    gx.set_scissor(0, 0, 640, 480);
    let mut proj = [[0.0f32; 4]; 4];
    proj[0][0] = 2.0 / 640.0;
    proj[0][3] = -1.0;
    proj[1][1] = -2.0 / 480.0;
    proj[1][3] = 1.0;
    proj[2][2] = -1.0 / 100.0;
    proj[2][3] = -1.0;
    proj[3][3] = 1.0;
    gx.set_projection(&proj, GX_ORTHOGRAPHIC);
    let ident = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    gx.load_pos_mtx_imm(&ident, GX_PNMTX0);
    gx.set_current_mtx(GX_PNMTX0);
    gx.set_cull_mode(GX_CULL_NONE);
    gx.set_alpha_compare(GX_ALWAYS, 0, GX_AOP_AND, GX_ALWAYS, 0);
    gx.set_fog(GX_FOG_NONE, 0.0, 1.0, 0.1, 1.0, GxColor::new(0, 0, 0, 0));
    gx.set_num_ind_stages(0);
    gx.clear_vtx_desc();
    gx.set_vtx_desc(GX_VA_POS, GX_DIRECT);
    gx.set_vtx_desc(GX_VA_CLR0, GX_DIRECT);
    gx.set_vtx_attr_fmt(GX_VTXFMT0, GX_VA_POS, GX_POS_XYZ, GX_F32, 0);
    gx.set_vtx_attr_fmt(GX_VTXFMT0, GX_VA_CLR0, GX_CLR_RGBA, GX_RGBA8, 0);
    gx.set_num_chans(1);
    gx.set_chan_ctrl(GX_COLOR0A0, false, GX_SRC_REG, GX_SRC_VTX, GX_LIGHT_NULL, GX_DF_NONE, GX_AF_NONE);
    gx.set_num_tex_gens(0);
    gx.set_num_tev_stages(1);
    gx.set_tev_order(GX_TEVSTAGE0, GX_TEXCOORD_NULL, GX_TEXMAP_NULL, GX_COLOR0A0);
    gx.set_tev_op(GX_TEVSTAGE0, GX_PASSCLR);
    // draw order decides (compare on, ALWAYS): a world draw that the mode keeps must still hide a fighter
    gx.set_z_mode(true, GX_ALWAYS, true);
    gx.set_blend_mode(GX_BM_NONE, GX_BL_SRCALPHA, GX_BL_INVSRCALPHA, GX_LO_CLEAR);
    // the stage backdrop: opaque world
    quad(gx, 20.0, 20.0, 620.0, 460.0, 255);
    // port 1's fighter (with a translucent vertex alpha: still a solid silhouette)
    gx.draw_class(1);
    quad(gx, 100.0, 100.0, 260.0, 380.0, 120);
    // port 2's fighter
    gx.draw_class(2);
    quad(gx, 380.0, 100.0, 540.0, 380.0, 255);
    gx.draw_class(0);
    // a platform in front of port 2's lower half: opaque, depth-writing world -> key, and it hides the fighter
    quad(gx, 360.0, 300.0, 560.0, 340.0, 255);
    // an effect over port 1: blended world -> left out
    gx.set_blend_mode(GX_BM_BLEND, GX_BL_SRCALPHA, GX_BL_INVSRCALPHA, GX_LO_CLEAR);
    quad(gx, 80.0, 150.0, 280.0, 200.0, 128);
    // a HUD panel over port 1: opaque but no depth test -> left out
    gx.set_blend_mode(GX_BM_NONE, GX_BL_SRCALPHA, GX_BL_INVSRCALPHA, GX_LO_CLEAR);
    gx.set_z_mode(false, GX_ALWAYS, false);
    quad(gx, 120.0, 330.0, 240.0, 470.0, 255);
}

fn px(img: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * 640 + x) * 4) as usize;
    [img[i], img[i + 1], img[i + 2]]
}

#[test]
fn silhouette_frame_is_two_flat_colours() {
    std::env::set_var("MELEE_SILHOUETTE", "1");
    std::env::set_var("MELEE_SILHOUETTE_COLORS", "#111111,#a01020");
    std::env::remove_var("MELEE_SILHOUETTE_KEY");
    std::env::set_var("MELEE_MSAA", "4"); // asked for, and refused by the mode
    let sil = Silhouette::get().expect("mode on").clone();
    let mut r = match Renderer::new(640, 480) {
        Ok(r) if r.pipe_factory().set_sync() => r,
        Ok(_) => panic!("pipeline workers already running"),
        Err(e) if std::env::var("MELEE_GX_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("SKIPPED: no GPU renderer ({e})");
            return;
        }
        Err(e) => panic!("no GPU renderer: {e}"),
    };
    assert_eq!(r.samples, 1, "MSAA is off in silhouette mode");
    let mut gx = Gx::new();
    scene(&mut gx);
    gx.draw_done();
    let draws = gx.state.take_draws();
    assert!(gx.state.warnings.is_empty(), "{:?}", gx.state.warnings);
    assert_eq!(draws.iter().map(|d| d.class).collect::<Vec<_>>(), [0, 1, 2, 0, 0, 0]);
    let img = r.render(&gx.state, &draws);
    assert!(r.shader_errors.is_empty(), "{}", r.shader_errors.join("\n\n"));
    assert_eq!(img.len(), 640 * 480 * 4);

    let (n, other) = sil.census(&img);
    assert_eq!(other, 0, "every pixel is the key or a fighter colour");
    assert!(n[1] > 0 && n[2] > 0 && n[0] > 0, "{n:?}");
    // the fighters' interiors, under the left-out effect and HUD
    assert_eq!(px(&img, 180, 170), [0x11; 3], "a blended effect does not cover a fighter");
    assert_eq!(px(&img, 180, 360), [0x11; 3], "a HUD draw without depth does not cover a fighter");
    assert_eq!(px(&img, 460, 200), [0xa0, 0x10, 0x20]);
    // the platform hides port 2's fighter where it stands in front
    assert_eq!(px(&img, 460, 320), [0, 255, 0]);
    // the game's clear colour is replaced by the key outside the backdrop
    assert_eq!(px(&img, 5, 5), [0, 255, 0]);
    // port 1's rectangle is exactly its 160x280 pixels (hard edges: no partial pixels)
    let p1 = (0..480).flat_map(|y| (0..640).map(move |x| (x, y))).filter(|&(x, y)| px(&img, x, y) == [0x11; 3]).count();
    assert_eq!(p1, 160 * 280);
}
