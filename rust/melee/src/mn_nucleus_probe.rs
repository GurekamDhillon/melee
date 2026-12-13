//! Phase 0 only: a standalone HSD scene, deliberately absent from retail navigation.
//! StageAnim owns the JObj arena; HsdRender traverses JObj/DObj/MObj/TObj descriptors.
//! All retail descriptors and the SisLib atlas are read from the supplied ISO at runtime.
use crate::gx_backend::{DataCache, ShimBackend};
use crate::menu_support::{AnimLights, CamPose};
use crate::retail::{
    self, be32, bef,
    sis::{GlyphCache, SisArchive, SisEnv, Text},
};
use crate::stage_anim::StageAnim;
use melee_gx::{consts::*, shim::GxShim};
use melee_runtime::{
    dat::DatArchive,
    mtx::Vec3,
    tu::{
        displayfunc::DispModel,
        state::{Dat, HsdRender},
    },
};
use std::{process::ExitCode, sync::Arc};

const LABELS: &[&str] = &[
    "NUCLEUS",
    "FIGHTERS   STAGES   ITEMS & SHOTS   EFFECTS",
    "FOX / QUICK VAULT",
    "01  Cobalt Flight",
    "02  Sunset Pilot",
    "03  Arctic Signal",
    "04  Classic Flight",
    "05  Neon Horizon",
    "06  Copper Wing",
    "07  Midnight Ace",
    "Cobalt Flight",
    "Creator: Demo Artist",
    "FOX / COSTUME",
    "ONLINE SAFE / MOCK",
    "Preview art: procedural",
    "A: Preview   B: Close   L/R: Category",
    "SSBM NUCLEUS / ssbmnucleus.net",
    "VISUAL PROBE / NO DOWNLOADS",
    "INSTALLED / MOCK",
    "CUSTOM RIG / MOCK",
];

fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}
fn word(d: &mut [u8], p: u32, v: u32) {
    d[p as usize..p as usize + 4].copy_from_slice(&v.to_be_bytes());
}
fn float(d: &mut [u8], p: u32, v: f32) {
    word(d, p, v.to_bits());
}
fn alloc(d: &mut Vec<u8>, n: usize) -> u32 {
    while d.len() % 32 != 0 {
        d.push(0);
    }
    let p = d.len() as u32;
    d.resize(d.len() + n, 0);
    p
}
fn record(d: &mut Vec<u8>, j: u32, a: u32, m: u32, s: u32) -> u32 {
    let p = alloc(d, 28);
    for (i, v) in [j, p + 16, p + 20, p + 24, a, m, s].iter().enumerate() {
        word(d, p + i as u32 * 4, *v);
    }
    p
}
fn camera(d: &[u8], c: u32) -> CamPose {
    let v = |p| [bef(d, p + 4), bef(d, p + 8), bef(d, p + 12)];
    CamPose {
        eye: v(be32(d, c + 0x18)),
        interest: v(be32(d, c + 0x1c)),
        fov: bef(d, c + 0x30),
        near: bef(d, c + 0x28),
        far: bef(d, c + 0x2c),
        aspect: bef(d, c + 0x34),
    }
}

/// Clean-room card mesh, including a raised bevel and a TObj with a generated GX RGB5A3
/// image. Nothing is extracted or saved from the disc. The DObj/MObj/TObj path is the
/// same one used by mngallery's animated photo cards (mngallery.rs:434).
fn preview_card(d: &mut Vec<u8>) -> u32 {
    let pixels = alloc(d, 8 * 8 * 2);
    // RGB5A3 tiled in 4x4 blocks, a cyan/cobalt placeholder rather than fake downloaded art.
    for tile in 0..4 {
        for y in 0..4 {
            for x in 0..4 {
                let n = tile * 16 + y * 4 + x;
                let col: u16 = if (tile + x + y) % 3 == 0 {
                    0x83ff
                } else {
                    0x842a
                };
                d[pixels as usize + n * 2..pixels as usize + n * 2 + 2]
                    .copy_from_slice(&col.to_be_bytes());
            }
        }
    }
    let image = alloc(d, 24);
    word(d, image, pixels);
    word(d, image + 4, (8 << 16) | 8);
    word(d, image + 8, GX_TF_RGB5A3);
    let tex = alloc(d, 0x5c);
    word(d, tex + 12, GX_TG_TEX0);
    for p in [0x1c, 0x20, 0x24, 0x44] {
        float(d, tex + p, 1.0);
    }
    d[tex as usize + 0x3c] = 1;
    d[tex as usize + 0x3d] = 1;
    word(d, tex + 0x40, 0x45_0010); // diffuse colour/alpha replace, UV coordinates
    word(d, tex + 0x48, GX_LINEAR);
    word(d, tex + 0x4c, image);
    let mat = alloc(d, 20);
    word(d, mat, 0xffff_ffff);
    word(d, mat + 4, 0xffff_ffff);
    word(d, mat + 8, 0xc0e8_ffff);
    float(d, mat + 12, 1.0);
    float(d, mat + 16, 32.0);
    let mo = alloc(d, 24);
    word(d, mo + 4, 4);
    word(d, mo + 8, tex);
    word(d, mo + 12, mat);
    let verts = alloc(d, 72);
    for (i, (attr, cnt)) in [(GX_VA_POS, GX_POS_XYZ), (GX_VA_TEX0, GX_TEX_ST)]
        .iter()
        .enumerate()
    {
        let p = verts + i as u32 * 24;
        for (off, v) in [(0, *attr), (4, GX_DIRECT), (8, *cnt), (12, GX_F32)] {
            word(d, p + off, v);
        }
    }
    word(d, verts + 48, GX_VA_NULL);
    let mut dl = vec![GX_QUADS as u8, 0, 20];
    let mut quad = |points: [[f32; 3]; 4]| {
        for (v, uv) in
            points.iter().zip([[0., 0.], [1., 0.], [1., 1.], [0., 1.]])
        {
            for f in v.iter().chain(uv.iter()) {
                dl.extend_from_slice(&f.to_be_bytes());
            }
        }
    };
    // Inset image and four sloped rim faces, all genuine 3D geometry.
    quad([[-8., -5., 1.], [8., -5., 1.], [8., 5., 1.], [-8., 5., 1.]]);
    quad([[-9., -6., 0.], [9., -6., 0.], [8., -5., 1.], [-8., -5., 1.]]);
    quad([[8., -5., 1.], [9., -6., 0.], [9., 6., 0.], [8., 5., 1.]]);
    quad([[-8., 5., 1.], [8., 5., 1.], [9., 6., 0.], [-9., 6., 0.]]);
    quad([[-9., -6., 0.], [-8., -5., 1.], [-8., 5., 1.], [-9., 6., 0.]]);
    let display = alloc(d, dl.len().div_ceil(32) * 32);
    d[display as usize..display as usize + dl.len()].copy_from_slice(&dl);
    let po = alloc(d, 24);
    word(d, po + 8, verts);
    word(d, po + 12, 0x8000_0000 | (dl.len().div_ceil(32) as u32));
    word(d, po + 16, display);
    let dobj = alloc(d, 16);
    word(d, dobj + 8, mo);
    word(d, dobj + 12, po);
    let j = alloc(d, 64);
    word(d, j + 4, 0x40001);
    word(d, j + 16, dobj);
    for p in [0x20, 0x24, 0x28] {
        float(d, j + p, 1.0);
    }
    float(d, j + 0x18, -0.12);
    float(d, j + 0x2c, 12.0);
    float(d, j + 0x30, 2.0);
    float(d, j + 0x34, 18.0);
    record(d, j, 0, 0, 0)
}

struct Layer {
    dat: Arc<Vec<u8>>,
    sa: StageAnim,
    pose: CamPose,
    lights: AnimLights,
}
impl Layer {
    fn draw(
        &mut self,
        shim: &mut GxShim,
        render: &mut HsdRender,
        cache: &mut DataCache,
    ) {
        let (view, proj) = crate::menu_support::camera(&self.pose);
        shim.set_projection(&proj, GX_PERSPECTIVE);
        let mut g = ShimBackend { shim, cache };
        render.invalidate_all();
        render.lobj_setup_init_with(
            &mut g,
            &Dat(&self.dat),
            &self.lights.ins(),
            &view,
        );
        let overrides = self.sa.overrides();
        for id in 0..self.sa.groups.len() as u32 {
            let dm = DispModel::new(&self.dat, self.sa.disp_joints(id))
                .with_mat_anim(&overrides);
            render.clear_vtx_desc(&mut g);
            render.jobj_disp_all(&mut g, &dm, &view, 7, 0);
        }
    }
}

fn capture(args: &[String]) -> Result<(), String> {
    let get = |k: &str| {
        args.iter()
            .position(|v| v == k)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let iso = get("--iso")
        .or_else(|| std::env::var("GW_ISO_VANILLA").ok())
        .ok_or("use --iso DISC.iso or GW_ISO_VANILLA")?;
    let css = match get("--view").as_deref().unwrap_or("vault") {
        "vault" => false,
        "css" => true,
        _ => return Err("--view must be vault or css".into()),
    };
    let frame: u32 = get("--frame")
        .as_deref()
        .unwrap_or("90")
        .parse()
        .map_err(|_| "invalid --frame")?;
    if frame > 3600 {
        return Err("--frame must be 0..3600".into());
    }
    let out = get("--out").unwrap_or_else(|| {
        format!("nucleus-{}.png", if css { "css" } else { "vault" })
    });
    let mut disc = crate::disc::Disc::open(&iso)?;
    let a = DatArchive::parse(&disc.read("MnMaAll.usd")?)
        .map_err(|e| e.to_string())?;
    let mut dat = a.data.clone();
    let mut entries = Vec::new();
    if !css {
        entries.extend(retail::clone_model(
            &mut dat,
            &a,
            "MenMainBack_Top",
            1,
        )?);
        entries.extend(retail::clone_model(
            &mut dat,
            &a,
            "MenMainPanel_Top",
            1,
        )?);
    }
    let capsule = entries.len() as u32;
    entries.extend(retail::clone_model(&mut dat, &a, "MenMainConEv_Top", 1)?);
    entries.push(preview_card(&mut dat));
    let pose = camera(
        &dat,
        a.public_offset("ScMenMain_cam_int1_camera")
            .ok_or("missing menu camera")?,
    );
    let lights = AnimLights::new_scene(
        &dat,
        a.public_offset("ScMenMain_scene_lights")
            .ok_or("missing menu lights")?,
    );
    let dat = Arc::new(dat);
    let mut sa = StageAnim::new_scene(dat.clone(), entries);
    for id in 0..sa.groups.len() as u32 {
        sa.start_anim_set(id, 0, true);
        sa.req_joint(id, 0, 0.0);
        sa.anim_all_at(id, 0);
    }
    // Freeze a settled capsule pose. Runtime-only transforms keep this isolated from retail menus.
    sa.set_scale(capsule, 0, vec3(0.62, 0.72, 1.0));
    sa.set_translate(
        capsule,
        0,
        vec3(if css { 10.0 } else { -12.0 }, -1.0, 16.0),
    );
    if css {
        let card = sa.groups.len() as u32 - 1;
        sa.set_translate(card, 0, vec3(-12.0, 0.0, 18.0));
        sa.set_scale(card, 0, vec3(0.8, 0.8, 0.8));
    }
    let mut front = Layer {
        dat,
        sa,
        pose,
        lights,
    };
    let mut background = if css {
        let a = DatArchive::parse(&disc.read("MnSlChr.usd")?)
            .map_err(|e| e.to_string())?;
        let table = a
            .public_offset("MnSelectChrDataTable")
            .ok_or("missing CSS table")?;
        let mut dat = a.data.clone();
        let mut entries = Vec::new();
        // Native CSS background, menu and door plate (StaticModelDesc table).
        for off in [0x10, 0x40, 0x90] {
            entries.push(record(
                &mut dat,
                be32(&a.data, table + off),
                be32(&a.data, table + off + 4),
                be32(&a.data, table + off + 8),
                be32(&a.data, table + off + 12),
            ));
        }
        // Wrap CSS's LightDesc pointers as AnimLights LightList entries (no animation).
        let list = alloc(&mut dat, 12);
        for i in 0..2 {
            let ll = alloc(&mut dat, 8);
            word(&mut dat, ll, be32(&a.data, table + 4 + i * 4));
            word(&mut dat, list + i * 4, ll);
        }
        let lights = AnimLights::new_scene(&dat, list);
        let pose = camera(&dat, be32(&dat, table));
        let dat = Arc::new(dat);
        let mut sa = StageAnim::new_scene(dat.clone(), entries);
        for id in 0..3 {
            sa.start_anim_set(id, 0, true);
            sa.req_joint(id, 0, 0.0);
            sa.anim_all_at(id, 0);
        }
        Some(Layer {
            dat,
            sa,
            pose,
            lights,
        })
    } else {
        None
    };
    for _ in 0..frame {
        front.lights.step();
        for l in &mut front.lights.lights {
            if l.flags & 3 == 2 {
                l.color = [32, 162, 240, 255];
            }
        }
        if !css {
            front.sa.anim_all_at(0, 0);
        }
        // AnimLoop is this HSD runtime's AnimLoopSettings frame-window equivalent.
        retail::anim_loop_at(
            &mut front.sa,
            capsule,
            0,
            &retail::AnimLoop {
                start: 0.0,
                end: 199.0,
                loop_to: 0.0,
            },
        );
    }
    front.sa.set_scale(capsule, 0, vec3(0.62, 0.72, 1.0));
    front.sa.set_translate(
        capsule,
        0,
        vec3(if css { 10.0 } else { -12.0 }, -1.0, 16.0),
    );
    let atlas =
        disc.dol_bytes(retail::sis::ATLAS_ADDR, retail::sis::ATLAS_BYTES)?;
    let sis = SisArchive::probe_literals(LABELS);
    let env = SisEnv {
        sis: &sis,
        atlas: &atlas,
    };
    let mut texts = Vec::new();
    let mut label = |idx: usize, x, y, size| {
        let mut t = Text::new([x, y, 22.0], [800., 50.]);
        t.font_size = [size, size];
        t.default_kerning = 1;
        t.text_color = if idx == 3 {
            [255, 218, 94, 255]
        } else {
            [222, 243, 255, 255]
        };
        t.set_string(&sis, idx as u32 + 2);
        texts.push(t);
    };
    label(if css { 2 } else { 0 }, -23., -17., 0.11);
    label(1, -23., -13., 0.045);
    for i in 0..7 {
        label(
            i + 3,
            if css { 0.0 } else { -23.0 },
            -8.0 + i as f32 * 2.6,
            0.065,
        );
    }
    if !css {
        for (i, y) in [(10, 8.), (11, 10.5), (12, 13.), (13, 15.5)] {
            label(i, 4., y, 0.055);
        }
    }
    label(15, -23., 19., 0.045);
    label(16, -23., 21., 0.04);
    label(17, -23., 23., 0.04);
    let mut shim = GxShim::new();
    let mut render = HsdRender::new();
    let mut cache = DataCache::default();
    shim.set_copy_clear(
        melee_gx::api::GxColor::new(6, 12, 28, 255),
        0xff_ffff,
    );
    shim.set_viewport(0., 0., 640., 480., 0., 1.);
    shim.set_scissor(0, 0, 640, 480);
    if let Some(back) = background.as_mut() {
        back.draw(&mut shim, &mut render, &mut cache);
    }
    front.draw(&mut shim, &mut render, &mut cache);
    let (view, proj) = crate::menu_support::camera(&front.pose);
    shim.set_projection(&proj, GX_PERSPECTIVE);
    let mut glyphs = GlyphCache::default();
    for text in &mut texts {
        text.draw(&mut shim, &env, &view, &mut glyphs);
    }
    shim.copy_disp(true);
    let draws = shim.take_frame().ok_or("probe produced no GX frame")?;
    let mut renderer = melee_gx::render::Renderer::new(640, 480)?;
    // One-shot render: without sync pipelines every draw is lost to the async skip (a blank,
    // clear-colour PNG) and the exit can land while a compile worker is inside the driver.
    if !renderer.pipe_factory().set_sync() {
        return Err("renderer pipeline workers already running".into());
    }
    let pixels = renderer.render(&shim.gx.state, &draws);
    melee_platform::gfx::write_png(
        std::path::Path::new(&out),
        640,
        480,
        &pixels,
    )
    .map_err(|e| e.to_string())?;
    eprintln!(
        "mnNucleus visual probe: {out} ({} HSD/GX draws); owner review required",
        draws.len()
    );
    Ok(())
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    match capture(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nucleus-probe: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_card_traverses_hsd_into_gx_without_disc_or_gpu() {
        let mut dat = vec![0; 32];
        let entry = preview_card(&mut dat);
        let joint = be32(&dat, entry);
        let dobj = be32(&dat, joint + 16);
        let mobj = be32(&dat, dobj + 8);
        let tobj = be32(&dat, mobj + 8);
        let image = be32(&dat, tobj + 0x4c);
        assert_eq!(be32(&dat, image + 4), 0x0008_0008);
        assert_eq!(be32(&dat, image + 8), GX_TF_RGB5A3);
        let lights = AnimLights::new_scene(&dat, 0);
        let dat = Arc::new(dat);
        let sa = StageAnim::new_scene(dat.clone(), vec![entry]);
        let pose = CamPose {
            eye: [0., 0., 60.],
            interest: [0., 0., 0.],
            fov: 45.,
            near: 1.,
            far: 1000.,
            aspect: 4. / 3.,
        };
        let mut layer = Layer {
            dat,
            sa,
            pose,
            lights,
        };
        let mut shim = GxShim::new();
        layer.draw(
            &mut shim,
            &mut HsdRender::new(),
            &mut DataCache::default(),
        );
        shim.copy_disp(true);
        let draws = shim.take_frame().expect("GX frame");
        assert!(!draws.is_empty(), "HSD must emit the bevelled card mesh");
        assert!(
            draws
                .iter()
                .any(|d| d.vtx_count == 20 && d.info.sampled_textures != 0),
            "card must render through its TObj"
        );
    }
}
