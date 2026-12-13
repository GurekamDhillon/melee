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

const TEXT_Z: f32 = 22.0;
const WHITE: [u8; 4] = [222, 243, 255, 255];
const GOLD: [u8; 4] = [255, 218, 94, 255];
const DIM: [u8; 4] = [150, 190, 225, 255];
const CYAN: [u8; 4] = [96, 220, 255, 255];

/// One mock SisLib label: menu-camera position (the z = TEXT_Z plane, +y down) and font scale.
struct Label {
    text: &'static str,
    x: f32,
    y: f32,
    size: f32,
    color: [u8; 4],
}
const fn lb(text: &'static str, x: f32, y: f32, size: f32, color: [u8; 4]) -> Label {
    Label { text, x, y, size, color }
}
const CARD_COLORS: [u16; 2] = [0x83ff, 0x9599]; // RGB5A3 opaque: cyan / cobalt placeholder
const PLATE_COLORS: [u16; 2] = [0x8cef, 0x88ab]; // RGB5A3 opaque: two navy tones

const TITLES: [&str; 7] = ["Cobalt Flight", "Sunset Pilot", "Arctic Signal", "Classic Flight", "Neon Horizon", "Copper Wing", "Midnight Ace"];
const NUMBERS: [&str; 7] = ["01", "02", "03", "04", "05", "06", "07"];

fn list(out: &mut Vec<Label>, x: f32, y: f32, step: f32, size: f32, gap: f32, first: [u8; 4]) {
    for i in 0..7 {
        let c = if i == 0 { first } else { WHITE };
        out.push(lb(NUMBERS[i], x, y + i as f32 * step, size, if i == 0 { GOLD } else { DIM }));
        out.push(lb(TITLES[i], x + gap, y + i as f32 * step, size, c));
    }
}

fn vault_layout() -> Vec<Label> {
    let mut v = vec![
        lb("NUCLEUS", -13.5, -10.0, 0.040, WHITE),
        lb("FIGHTERS", -13.5, -7.9, 0.018, GOLD),
        lb("STAGES   ITEMS ＆ SHOTS   EFFECTS", -9.45, -7.9, 0.018, DIM),
    ];
    // The selected row sits on MenMainConEv's gold highlight, so its title stays white.
    list(&mut v, -13.5, -5.4, 1.6, 0.024, 1.8, WHITE);
    v.extend([
        lb("Cobalt Flight", 1.8, 1.4, 0.028, WHITE),
        lb("Creator: Demo Artist", 1.8, 2.9, 0.020, DIM),
        lb("FOX - COSTUME", 1.8, 4.0, 0.020, DIM),
        lb("ONLINE SAFE - MOCK", 1.8, 5.1, 0.020, GOLD),
        lb("A: Preview   B: Close   L-R: Category", -13.5, 8.0, 0.018, WHITE),
        lb("SSBM NUCLEUS - ssbmnucleus.net", -13.5, 9.0, 0.016, DIM),
    ]);
    v
}

fn css_layout() -> Vec<Label> {
    let mut v = vec![lb("FOX - QUICK VAULT", 1.9, 1.1, 0.020, WHITE)];
    // The drawer lists the fighter's installed skins first, in the X / Y cycle order (FOX_SKINS), then Nucleus
    // entries; installed rows carry cyan numbers. A equips (an installed row: the door jumps to that costume).
    list(&mut v, 1.9, 2.1, 0.85, 0.016, 1.2, GOLD);
    for (i, s) in FOX_SKINS.iter().enumerate() {
        debug_assert_eq!(TITLES[i], s.name);
        v[1 + i * 2].color = CYAN;
    }
    v.extend([
        lb("INSTALLED", 9.5, 5.6, 0.013, CYAN),
        lb("ONLINE SAFE", 9.5, 6.5, 0.013, GOLD),
        lb("A: Equip   B: Close", 1.9, 8.4, 0.014, WHITE),
        lb("SSBM NUCLEUS", 9.5, 8.4, 0.014, DIM),
    ]);
    v
}

/// A mock installed skin (no Nucleus data): its name, the retail colour it stands in for (`like`, what a peer
/// without it sees) and whether it is marked online-safe.
struct MockSkin {
    mod_id: &'static str,
    name: &'static str,
    like: usize,
    safe: bool,
}
/// Fox's installed mock skins in the registry's cycle order (skins_host `sk_cmp`: fighter, partner row, mod.json
/// `order`, then mod id): appended after the fighter's own colours.
const FOX_SKINS: [MockSkin; 3] = [
    MockSkin { mod_id: "nuc-16054", name: "Cobalt Flight", like: 2, safe: true },
    MockSkin { mod_id: "nuc-16284", name: "Sunset Pilot", like: 1, safe: true },
    MockSkin { mod_id: "nuc-16421", name: "Arctic Signal", like: 0, safe: false },
];
/// Fox's own colours, from the game's table (`lbl_803D51A0[ckind][0]`, what gm_GetNumCostumesForCKind falls back to).
fn fox_vanilla() -> usize {
    melee_modes::tu::gm_1601::LBL_803D51A0[melee_types::gen::CKind_Fox as usize][0] as usize
}
/// `gm_GetNumCostumesForCKind` with skins: own colours plus the skin rows (skins_host `total`).
fn fox_total() -> usize {
    // equal `order`s: the registry sorts by mod id
    debug_assert!(FOX_SKINS.windows(2).all(|w| w[0].mod_id < w[1].mod_id));
    fox_vanilla() + FOX_SKINS.len()
}
/// The skin row of absolute costume `c` (skins_host `row`), None for a retail colour.
fn fox_skin(c: usize) -> Option<&'static MockSkin> {
    c.checked_sub(fox_vanilla()).and_then(|i| FOX_SKINS.get(i))
}

/// Door 1 (mncharsel door table row 0) opened on Fox in costume `c`, through the joints mnCharSel uses:
/// the door slide (0x85, opened), the P1 background (0x29, `mnCharSel_804D50D8[0]`), and the portrait (0x33) and
/// emblem (0x2E) at `ft_hudindex + colour * 0x1E` (mnCharSel_8025D5AC). A skin row shows its `like` colour's
/// portrait here: a real skin brings its own CSP, a mock has none.
fn open_fox_door(sa: &mut StageAnim, c: usize) {
    const MENU: u32 = 1;
    let colour = fox_skin(c).map_or(c, |s| s.like);
    let portrait = (melee_types::gen::ICONHUD_FOX as usize + colour * 0x1E) as f32;
    let p1_bg = 2.0; // mnCharSel_804D50D8[0]
    // 0xA6: the player indicator at `mnCharSel_804D50CC[p_kind 0]` (HMN), every track.
    for (joint, frame, door) in [(0x85u32, 30.0f32, true), (0xA6, 1.0, true), (0x29, p1_bg, false), (0x33, portrait, false), (0x2E, portrait, false)] {
        let Some(root) = sa.dfs_node(MENU, 0, joint) else { continue };
        if door {
            sa.req_joint(MENU, root, frame);
            sa.anim_all_at(MENU, root);
            continue;
        }
        let mut n = 0;
        while let Some(j) = sa.dfs_node(MENU, root, n) {
            sa.tobj_req(MENU, j, frame, 0.0);
            n += 1;
        }
    }
    // Free-for-all: the team box is hidden (door 1's team joint 0x38).
    if let Some(j) = sa.dfs_node(MENU, 0, 0x38) {
        sa.set_hidden_all(MENU, j, true);
    }
    // The table's third model is the 1P-mode door plate (HIGH SCORE / MAX COMBOS and its default fighter):
    // not part of a VS CSS.
    sa.set_hidden_all(2, 0, true);
}

/// Door 1's name plate: the fighter name, or for a skin its own name with a small online-safe mark. Under the door,
/// the drawer's button hint: DRAFT text, the button is not bound and awaits the owner (R on the VS / online CSS).
fn door_labels(out: &mut Vec<Label>, c: usize) {
    out.push(lb("DRAFT - R: QUICK VAULT", -12.6, 9.55, 0.012, DIM));
    match fox_skin(c) {
        None => out.push(lb("FOX", -11.9, 7.0, 0.030, WHITE)),
        Some(s) => {
            out.push(lb(s.name, -11.9, 7.45, 0.016, WHITE));
            out.push(if s.safe { lb("ONLINE SAFE", -11.9, 6.5, 0.012, GOLD) } else { lb("OFFLINE ONLY", -11.9, 6.5, 0.012, DIM) });
        }
    }
}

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
fn preview_card(d: &mut Vec<u8>, colors: [u16; 2]) -> u32 {
    let pixels = alloc(d, 8 * 8 * 2);
    // RGB5A3 tiled in 4x4 blocks, a cyan/cobalt placeholder rather than fake downloaded art.
    for tile in 0..4 {
        for y in 0..4 {
            for x in 0..4 {
                let n = tile * 16 + y * 4 + x;
                let col: u16 = colors[usize::from((tile + x + y) % 3 != 0)];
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
    // RENDER_CONSTANT (unlit): the card has no normals, so a lit (RENDER_DIFFUSE) material comes out black.
    word(d, mo + 4, 0);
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
    // Flags 0 (no POBJ_CULLBACK): the card is double-sided, so its winding cannot cull it away.
    word(d, po + 12, dl.len().div_ceil(32) as u32);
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

/// A far-plane quad that writes depth only (`HSD_EraseRect`'s depth erase without the Z8 texture): the
/// next layer's camera starts on a clear depth buffer, the colour already drawn stays.
fn reset_depth(shim: &mut GxShim, pose: &CamPose) {
    let z = pose.far * 0.99;
    let top = z * (pose.fov.to_radians() * 0.5).tan();
    let right = top * pose.aspect;
    shim.set_num_tex_gens(0);
    shim.set_num_tev_stages(1);
    shim.set_tev_order(GX_TEVSTAGE0, GX_TEXCOORD_NULL, GX_TEXMAP_NULL, GX_COLOR0A0);
    shim.set_tev_op(GX_TEVSTAGE0, GX_PASSCLR);
    shim.set_cull_mode(GX_CULL_NONE);
    shim.set_alpha_compare(GX_ALWAYS, 0, GX_AOP_OR, GX_ALWAYS, 0);
    shim.set_z_comp_loc(true);
    shim.set_z_mode(true, GX_ALWAYS, true);
    shim.set_blend_mode(GX_BM_NONE, GX_BL_ONE, GX_BL_ZERO, GX_LO_COPY);
    shim.set_color_update(false);
    shim.set_alpha_update(false);
    shim.set_num_chans(1);
    shim.set_chan_ctrl(GX_COLOR0A0, false, GX_SRC_REG, GX_SRC_VTX, 0, GX_DF_NONE, GX_AF_NONE);
    shim.clear_vtx_desc();
    shim.set_vtx_attr_fmt(GX_VTXFMT0, GX_VA_POS, GX_POS_XYZ, GX_F32, 0);
    shim.set_vtx_attr_fmt(GX_VTXFMT0, GX_VA_CLR0, GX_CLR_RGBA, GX_RGBA8, 0);
    shim.load_pos_mtx_imm(&[[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]], GX_PNMTX0);
    shim.set_current_mtx(GX_PNMTX0);
    shim.set_vtx_desc(GX_VA_POS, GX_DIRECT);
    shim.set_vtx_desc(GX_VA_CLR0, GX_DIRECT);
    shim.begin(GX_QUADS, GX_VTXFMT0, 4);
    for (x, y) in [(-right, top), (right, top), (right, -top), (-right, -top)] {
        shim.gx.position3f32(x, y, -z);
        shim.gx.color4u8(0, 0, 0, 255);
    }
    shim.end();
    shim.set_color_update(true);
    shim.set_alpha_update(true);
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
    let view = get("--view").unwrap_or_else(|| "vault".into());
    if !matches!(view.as_str(), "vault" | "css" | "cycle") {
        return Err("--view must be vault, css or cycle".into());
    }
    // css: the quick-vault drawer open over the CSS; cycle: the CSS after `--step` X presses on door 1.
    let css = view != "vault";
    let drawer = view == "css";
    let step: usize = get("--step")
        .as_deref()
        .map_or(Ok(fox_vanilla()), str::parse)
        .map_err(|_| "invalid --step")?;
    let frame: u32 = get("--frame")
        .as_deref()
        .unwrap_or("90")
        .parse()
        .map_err(|_| "invalid --frame")?;
    if frame > 3600 {
        return Err("--frame must be 0..3600".into());
    }
    let out = get("--out").unwrap_or_else(|| {
        format!("nucleus-{view}.png")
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
    if drawer {
        // The quick-vault drawer plate: the same clean-room bevel in opaque navy, behind the list.
        entries.push(preview_card(&mut dat, PLATE_COLORS));
    }
    entries.push(preview_card(&mut dat, CARD_COLORS));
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
    let card = sa.groups.len() as u32 - 1;
    if drawer {
        // Drawer slid in from the right edge over the lower-right door slots; the character grid stays clear.
        sa.set_translate(card - 1, 0, vec3(7.88, -5.2, TEXT_Z - 0.5));
        sa.set_scale(card - 1, 0, vec3(0.722, 0.73, 0.2));
        // The plate faces the camera square; only the card keeps its angled tilt (a tilted plate this wide
        // would swing its right half in front of the card).
        sa.set_rotate_yz(card - 1, 0, Some(0.0), None);
        sa.set_translate(card, 0, vec3(11.75, -3.6, TEXT_Z));
        sa.set_scale(card, 0, vec3(0.256, 0.256, 0.256));
    } else if !css {
        // Right column, above the metadata, on the text plane.
        sa.set_translate(card, 0, vec3(7.4, 3.2, TEXT_Z));
        sa.set_scale(card, 0, vec3(0.61, 0.61, 0.61));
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
        // Door 1 as a human player on Fox: the drawer view before an equip (colour 0), the cycle view
        // after `step` X presses.
        open_fox_door(&mut sa, if drawer { 0 } else { step % fox_total() });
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
    // Freeze the capsule at the list. Runtime-only transforms keep this isolated from retail menus.
    front.sa.set_scale(capsule, 0, vec3(0.62, 0.6, 1.0));
    front.sa.set_translate(capsule, 0, vec3(-10.03, -0.15, 16.0));
    // After the animation (its visibility tracks would show them again): the CSS drawer has no capsule; the
    // vault keeps MenMainConEv's highlight and scroll arrows and hides its Event Match furniture, the
    // record-time box (j9) and the SELECT CHARACTER button (j4).
    if css {
        front.sa.set_hidden_all(capsule, 0, true);
        if !drawer {
            front.sa.set_hidden_all(card, 0, true);
        }
    } else {
        front.sa.set_hidden_all(capsule, 4, true);
        front.sa.set_hidden_all(capsule, 9, true);
    }
    let mut layout = match view.as_str() {
        "css" => css_layout(),
        "cycle" => Vec::new(),
        _ => vault_layout(),
    };
    if css {
        door_labels(&mut layout, if drawer { 0 } else { step % fox_total() });
    }
    let atlas =
        disc.dol_bytes(retail::sis::ATLAS_ADDR, retail::sis::ATLAS_BYTES)?;
    let strings: Vec<&str> = layout.iter().map(|l| l.text).collect();
    let sis = SisArchive::probe_literals(&strings);
    let env = SisEnv {
        sis: &sis,
        atlas: &atlas,
    };
    let mut texts = Vec::new();
    for (idx, l) in layout.iter().enumerate() {
        let mut t = Text::new([l.x, l.y, TEXT_Z], [800., 50.]);
        t.font_size = [l.size, l.size];
        t.default_kerning = 1;
        // As HSD_SisLib_803A6B98's texts: with kerning on, the encoder's fixed-width digit runs (op 0xA) are
        // ignored; without this, digits, spaces and '.' / ':' collapse onto each other.
        t.alloc_data = true;
        t.text_color = l.color;
        t.set_string(&sis, idx as u32 + 2);
        texts.push(t);
    }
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
        // The front layer uses another camera: start it on a far-depth EFB so the CSS art cannot occlude it.
        reset_depth(&mut shim, &back.pose);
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
    fn x_cycles_through_the_colours_then_the_skins() {
        // Fox's own four colours (lbl_803D51A0), then the skins in mod-id order, then back to colour 0.
        assert_eq!(fox_vanilla(), 4);
        let names: Vec<_> = (0..=fox_total()).map(|s| fox_skin(s % fox_total()).map(|k| k.name)).collect();
        assert_eq!(names, [None, None, None, None, Some("Cobalt Flight"), Some("Sunset Pilot"), Some("Arctic Signal"), None]);
    }

    #[test]
    fn procedural_card_traverses_hsd_into_gx_without_disc_or_gpu() {
        let mut dat = vec![0; 32];
        let entry = preview_card(&mut dat, CARD_COLORS);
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
