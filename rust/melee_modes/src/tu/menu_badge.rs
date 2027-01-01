//! Native GameCube L/R shoulder-button badge for switching between Main Menu and Melee.rs.
//! Renders a supersampled RGBA8 texture directly onto a translucent, unlit HSD quad
//! matching Melee's slanted glass bezel, metallic trigger caps, and diagonal `///` ticks.
#![allow(non_snake_case, static_mut_refs, clippy::missing_safety_doc)]

use super::menu_parts::{glyphs, gobj_free, i4, model_new, Picture};
use super::mnevent::ext::HSD_JObjLoadJoint;
use super::mnmain::{mn_804A04F0, DRAW_BITS};
use super::nucleus_card::CardSink;
use super::nucleus_page::rgba_to_gx;
use core::ptr::null_mut;
use melee_runtime::dat::DatBuilder;
use melee_runtime::tu::sislib_font::{HSD_SisLib_FontAtlas, HSD_SISLIB_FONT_GLYPHS};
use melee_types::*;
use std::vec::Vec;

const W: usize = 320;
const H: usize = 48;
/// Quad size in menu units (aspect matches W:H).
const QUAD_H: f32 = 1.16;
const QUAD_W: f32 = QUAD_H * (W as f32 / H as f32);
/// Quiet top-right anchor inside the frame, clear of the preview box and cursor ring.
const BADGE_X: f32 = 8.65;
const BADGE_Y: f32 = 8.42;
const BADGE_Z: f32 = 18.6;

const GX_TF_RGBA8: u32 = 6;
const GX_TG_TEX0: u32 = 4;
const GX_LINEAR: u32 = 1;
const GX_VA_POS: u32 = 9;
const GX_VA_TEX0: u32 = 13;
const GX_VA_NULL: u32 = 0xFF;
const GX_DIRECT: u32 = 1;
const GX_POS_XYZ: u32 = 1;
const GX_TEX_ST: u32 = 1;
const GX_F32: u32 = 4;
const GX_QUADS: u8 = 0x80;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    ToMeleeRs,
    WithYouGame,
    ToMainMenu,
}

static mut BADGE_GOBJ: *mut HSD_GObj = null_mut();
static mut BADGE_KIND: Option<Kind> = None;
static mut BADGE_PIC_RS: Option<Picture> = None;
static mut BADGE_PIC_YG: Option<Picture> = None;
static mut BADGE_PIC_MAIN: Option<Picture> = None;
static mut BADGE_JOINT: *mut HSD_Joint = null_mut();
static mut BADGE_MAT: *mut HSD_Material = null_mut();
static mut BADGE_FRAME: u32 = 0;

pub unsafe fn show(kind: Kind) {
    if BADGE_KIND != Some(kind) {
        BADGE_FRAME = 0;
        BADGE_KIND = Some(kind);
    }
    if BADGE_GOBJ.is_null() {
        let joint = badge_joint();
        if joint.is_null() {
            return;
        }
        let tree = HSD_JObjLoadJoint(joint);
        if tree.is_null() {
            return;
        }
        // Cache live material so we can drive smooth fade-in without rebuilding geometry.
        if !(*tree).u.dobj.is_null() && !(*(*tree).u.dobj).mobj.is_null() {
            BADGE_MAT = (*(*(*tree).u.dobj).mobj).mat;
            let tobj = (*(*(*tree).u.dobj).mobj).tobj;
            if !tobj.is_null() {
                (*tobj).imagedesc = picture_for(kind).desc();
            }
        }
        model_new(&raw mut BADGE_GOBJ, tree);
    } else {
        let tree: *mut HSD_JObj = (*BADGE_GOBJ).hsd_obj.cast();
        if !tree.is_null() && !(*tree).u.dobj.is_null() && !(*(*tree).u.dobj).mobj.is_null() {
            let tobj = (*(*(*tree).u.dobj).mobj).tobj;
            if !tobj.is_null() {
                (*tobj).imagedesc = picture_for(kind).desc();
            }
            BADGE_MAT = (*(*(*tree).u.dobj).mobj).mat;
        }
    }

    if BADGE_GOBJ.is_null() {
        return;
    }
    let tree: *mut HSD_JObj = (*BADGE_GOBJ).hsd_obj.cast();
    if tree.is_null() {
        return;
    }
    (*tree).flags |= DRAW_BITS;

    BADGE_FRAME = BADGE_FRAME.saturating_add(1);
    let fade = (BADGE_FRAME as f32 / 5.0).min(1.0);
    if !BADGE_MAT.is_null() {
        (*BADGE_MAT).alpha = fade;
    }
    super::hsd::HSD_JObjSetTranslateX(tree, BADGE_X);
    super::hsd::HSD_JObjSetTranslateY(tree, BADGE_Y);
    super::hsd::HSD_JObjSetTranslateZ(tree, BADGE_Z);
    super::hsd::HSD_JObjSetScaleX(tree, 1.0);
    super::hsd::HSD_JObjSetScaleY(tree, 1.0);
    super::hsd::HSD_JObjSetScaleZ(tree, 1.0);
}

pub unsafe fn free() {
    if !BADGE_GOBJ.is_null() {
        gobj_free(BADGE_GOBJ);
        BADGE_GOBJ = null_mut();
    }
    BADGE_MAT = null_mut();
    BADGE_KIND = None;
    BADGE_FRAME = 0;
}

unsafe fn picture_for(kind: Kind) -> &'static mut Picture {
    let slot = match kind {
        Kind::ToMeleeRs => &mut BADGE_PIC_RS,
        Kind::WithYouGame => &mut BADGE_PIC_YG,
        Kind::ToMainMenu => &mut BADGE_PIC_MAIN,
    };
    slot.get_or_insert_with(|| {
        let mut p = Picture::new(W, H, GX_TF_RGBA8);
        let rgba = render_badge(kind);
        p.write(&rgba_to_gx(&rgba, W, H));
        p
    })
}

unsafe fn badge_joint() -> *mut HSD_Joint {
    if !BADGE_JOINT.is_null() {
        return BADGE_JOINT;
    }
    let mut b = DatBuilder::new();
    let _ = DatBuilder::alloc(&mut b, 32, 32);

    // Placeholder 4x4 RGBA8 image (swapped to live Picture immediately on attach).
    let pixels = CardSink::alloc(&mut b, 64);
    b.bytes(pixels, &[0u8; 64]);
    let image = CardSink::alloc(&mut b, 24);
    b.ptr(image, pixels);
    b.word(image + 4, (4 << 16) | 4);
    b.word(image + 8, GX_TF_RGBA8);

    // HSD_TObjDesc: clamp edges, linear filter, color replace + alpha modulate.
    let tex = CardSink::alloc(&mut b, 0x5c);
    b.word(tex + 12, GX_TG_TEX0);
    for p in [0x1c, 0x20, 0x24, 0x44] {
        b.float(tex + p, 1.0);
    }
    b.bytes(tex + 0x3c, &[1, 1]); // tobj->repeat_s && tobj->repeat_t required by tobj.c:589
    b.word(tex + 0x40, 0x45_0010);
    b.word(tex + 0x48, GX_LINEAR);
    b.ptr(tex + 0x4c, image);

    // HSD_Material
    let mat = CardSink::alloc(&mut b, 20);
    b.word(mat, 0xffff_ffff);
    b.word(mat + 4, 0xffff_ffff);
    b.word(mat + 8, 0xffff_ffff);
    b.float(mat + 12, 1.0);
    b.float(mat + 16, 1.0);

    // HSD_MObjDesc: RENDER_XLU | RENDER_NO_ZUPDATE (unlit alpha-blended sprite).
    let mo = CardSink::alloc(&mut b, 24);
    b.word(mo + 4, (RENDER_XLU | RENDER_NO_ZUPDATE) as u32);
    b.ptr(mo + 8, tex);
    b.ptr(mo + 12, mat);

    // Vertex descriptor: POS + TEX0 f32 direct.
    let verts = CardSink::alloc(&mut b, 72);
    for (i, (attr, cnt)) in [(GX_VA_POS, GX_POS_XYZ), (GX_VA_TEX0, GX_TEX_ST)].iter().enumerate() {
        let p = verts + i as u32 * 24;
        for (off, v) in [(0, *attr), (4, GX_DIRECT), (8, *cnt), (12, GX_F32)] {
            b.word(p + off, v);
        }
    }
    b.word(verts + 48, GX_VA_NULL);

    let (hw, hh) = (QUAD_W * 0.5, QUAD_H * 0.5);
    let mut dl = vec![GX_QUADS, 0, 4];
    for (v, uv) in [
        ([-hw, -hh, 0.0], [0.0, 1.0]),
        ([hw, -hh, 0.0], [1.0, 1.0]),
        ([hw, hh, 0.0], [1.0, 0.0]),
        ([-hw, hh, 0.0], [0.0, 0.0]),
    ] {
        for f in v.iter().chain(uv.iter()) {
            dl.extend_from_slice(&f.to_be_bytes());
        }
    }
    let blocks = dl.len().div_ceil(32);
    let display = CardSink::alloc(&mut b, blocks * 32);
    b.bytes(display, &dl);

    let po = CardSink::alloc(&mut b, 24);
    b.ptr(po + 8, verts);
    b.word(po + 12, blocks as u32);
    b.ptr(po + 16, display);

    let dobj = CardSink::alloc(&mut b, 16);
    b.ptr(dobj + 8, mo);
    b.ptr(dobj + 12, po);

    let j = CardSink::alloc(&mut b, 64);
    b.word(j + 4, (JOBJ_ROOT_XLU | JOBJ_XLU) as u32);
    b.ptr(j + 0x10, dobj);
    // rotation at 0x14..0x20 stays 0; scale at 0x20..0x2c is 1; position at 0x2c..0x38
    for p in [0x20, 0x24, 0x28] {
        b.float(j + p, 1.0);
    }
    b.float(j + 0x2c, BADGE_X);
    b.float(j + 0x30, BADGE_Y);
    b.float(j + 0x34, BADGE_Z);

    let sym = "MeleeRsBadge_joint";
    b.public(sym, j);
    let data = b.finish();
    let Ok(a) = melee_runtime::dat::DatArchive::parse(&data) else { return null_mut() };
    let Some(off) = a.public_offset(sym) else { return null_mut() };
    let raw: &'static [u8] = Box::leak(a.data.clone().into_boxed_slice());
    let mut d = a.decoder();
    d.set_raw_base(raw.as_ptr() as usize);
    let root = d.object::<HSD_Joint>(off);
    let (arena, _) = d.finish();
    core::mem::forget(arena);
    BADGE_JOINT = root;
    root
}

// ---- procedural 2D SDF rendering into RGBA8 ----

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn blend(dst: &mut [f32; 4], src: [f32; 4]) {
    let sa = clamp01(src[3]);
    let da = dst[3];
    let oa = sa + da * (1.0 - sa);
    if oa <= 1e-6 {
        return;
    }
    for c in 0..3 {
        dst[c] = (src[c] * sa + dst[c] * da * (1.0 - sa)) / oa;
    }
    dst[3] = oa;
}

/// Quiet, flat 2D GameCube shoulder-cap silhouette (diegetic to Melee's wireframe chrome).
fn sd_trigger_cap(x: f32, y: f32, cx: f32, cy: f32, is_right: bool) -> f32 {
    let mut lx = x - cx;
    let ly = y - cy;
    if is_right {
        lx = -lx;
    }
    let slope = if lx < 0.0 { 0.14 } else { 0.06 };
    let hw = 18.5;
    let hh = 11.2;
    let r = if ly < 0.0 && lx < 0.0 { 8.5 } else { 4.2 };
    let dx = lx + ly * slope;
    let qx = dx.abs() - (hw - r);
    let qy = ly.abs() - (hh - r);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

/// Signed distance to a line segment (ax, ay)-(bx, by).
fn sd_seg(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay)).clamp(0.0, 1.0);
    ((pax - bax * h).powi(2) + (pay - bay * h).powi(2)).sqrt()
}

/// Crisp stencil 'L' or 'R' glyph distance for flat GameCube trigger caps.
fn sd_cap_letter(px: f32, py: f32, cx: f32, cy: f32, is_r: bool) -> f32 {
    let x = (px - cx) + (py - cy) * 0.12;
    let y = py - cy;
    if !is_r {
        let d1 = sd_seg(x, y, -3.6, -5.0, -3.6, 5.0);
        let d2 = sd_seg(x, y, -3.6, 5.0, 4.4, 5.0);
        d1.min(d2) - 1.35
    } else {
        let stem = sd_seg(x, y, -4.1, -5.0, -4.1, 5.0);
        let top = sd_seg(x, y, -4.1, -5.0, 1.5, -5.0);
        let mid = sd_seg(x, y, -4.1, -0.1, 1.5, -0.1);
        let curve1 = sd_seg(x, y, 1.5, -5.0, 3.8, -3.3);
        let curve2 = sd_seg(x, y, 3.8, -3.3, 3.8, -1.7);
        let curve3 = sd_seg(x, y, 3.8, -1.7, 1.5, -0.1);
        let leg = sd_seg(x, y, 0.2, -0.1, 4.3, 5.0);
        stem.min(top).min(mid).min(curve1).min(curve2).min(curve3).min(leg) - 1.25
    }
}

/// Rasterize label text using Melee's own disc font atlas onto a flat alpha mask.
unsafe fn raster_disc_text(words: &str, height_px: usize) -> (Vec<u8>, usize) {
    if HSD_SisLib_FontAtlas.is_null() {
        return (Vec::new(), 0);
    }
    let font = core::slice::from_raw_parts(HSD_SisLib_FontAtlas, HSD_SISLIB_FONT_GLYPHS);
    let mut cols: Vec<[u8; 32]> = Vec::new();
    for word in words.split(' ') {
        if !cols.is_empty() {
            cols.extend([[0; 32]; 7]);
        }
        for (tile, l, r) in glyphs(word) {
            let texel = |x, y| {
                font.get(tile).filter(|_| x < 32).map_or(0, |t| {
                    let (at, sh) = i4(32, x, y);
                    (t.data[at] >> sh) & 15
                })
            };
            cols.extend((l - 1..33 - r).map(|x| core::array::from_fn(|y| texel(x as usize, y))));
        }
    }
    if cols.is_empty() {
        return (Vec::new(), 0);
    }
    let scale = height_px as f32 / 26.0;
    let out_w = ((cols.len() as f32 * scale).ceil() as usize).max(1);
    let mut mask = vec![0u8; out_w * height_px];
    for y in 0..height_px {
        let src_y = (y as f32 / scale + 2.0) as usize;
        if src_y >= 32 {
            continue;
        }
        for x in 0..out_w {
            let src_x = (x as f32 / scale) as usize;
            if let Some(col) = cols.get(src_x) {
                mask[y * out_w + x] = col[src_y] * 17;
            }
        }
    }
    (mask, out_w)
}

unsafe fn render_badge(kind: Kind) -> Vec<u8> {
    // Muted, diegetic ink matching Melee's own header tab (`Main Menu`) and `NEXT SCREEN` text:
    // no neon box, no shiny chrome, no pulsing bloom.
    let (cap_stroke, cap_fill, text_col, label) = match kind {
        Kind::ToMeleeRs | Kind::WithYouGame => (
            [0.48, 0.72, 0.80],
            [0.42, 0.62, 0.72],
            [0.64, 0.80, 0.86],
            if kind == Kind::WithYouGame { "L: YouGame   Melee.rs" } else { "Melee.rs" },
        ),
        Kind::ToMainMenu => (
            [0.78, 0.70, 0.48],
            [0.68, 0.60, 0.42],
            [0.84, 0.78, 0.62],
            "Main Menu",
        ),
    };

    let (text_mask, text_w) = raster_disc_text(label, 21);
    let text_h = 21usize;

    // Right-align the directional prompt inside x: 0..W-10:
    //   Main Menu -> Melee.rs:   `Melee.rs [R]`
    //   Melee.rs  -> Main Menu:  `[L] Main Menu`
    let right_edge = W as f32 - 10.0;
    let text_y0 = 13.5f32;
    let cap_cy = 24.0f32;
    let (cap_cx, is_r, text_x0) = match kind {
        Kind::ToMeleeRs | Kind::WithYouGame => {
            let cap_cx = right_edge - 20.0;
            let text_x0 = cap_cx - 28.0 - text_w as f32;
            (cap_cx, true, text_x0)
        }
        Kind::ToMainMenu => {
            let text_x0 = right_edge - text_w as f32;
            let cap_cx = text_x0 - 28.0;
            (cap_cx, false, text_x0)
        }
    };

    let mut out = vec![0u8; W * H * 4];
    for y in 0..H {
        for x in 0..W {
            let mut acc = [0.0f32; 4];
            for sy in 0..2 {
                for sx in 0..2 {
                    let px = x as f32 + (sx as f32 + 0.5) * 0.5;
                    let py = y as f32 + (sy as f32 + 0.5) * 0.5;
                    let mut col = [0.0f32; 4];

                    // 1. Quiet flat wireframe GameCube L or R trigger cap matching direction.
                    let dc = sd_trigger_cap(px, py, cap_cx, cap_cy, is_r);
                    let dl_let = sd_cap_letter(px, py, cap_cx, cap_cy, is_r);
                    if dc < 1.0 {
                        let body_a = clamp01(0.5 - dc);
                        // Knock out the letter so the dark menu background shows cleanly through it.
                        let letter_cut = clamp01(0.55 - dl_let);
                        let fill_a = body_a * (1.0 - letter_cut * 0.85) * 0.30;
                        blend(&mut col, [cap_fill[0], cap_fill[1], cap_fill[2], fill_a]);
                        // Subtle 1.25px wireframe edge stroke matching the panel outline weight.
                        let rim = (dc.abs() - 0.55).min(1.0);
                        if rim < 1.0 {
                            let ea = clamp01(0.65 - rim * 0.65) * 0.72;
                            blend(&mut col, [cap_stroke[0], cap_stroke[1], cap_stroke[2], ea]);
                        }
                        // Faint engraved inner letter shadow for readability over bright grid lines.
                        if dl_let < 0.7 {
                            blend(&mut col, [0.03, 0.05, 0.09, clamp01(0.55 - dl_let) * 0.45]);
                        }
                    }

                    // 2. Unboxed slanted disc-font label (quiet, matching `Main Menu` tab).
                    if text_w > 0 {
                        let ly = py - text_y0;
                        if ly >= 0.0 && ly < text_h as f32 {
                            let slant_x = (ly - text_h as f32 * 0.5) * 0.24;
                            let tx = px - text_x0 + slant_x;
                            let sample = |ox: f32, oy: f32| -> f32 {
                                let ix = (tx + ox) as isize;
                                let iy = (ly + oy) as isize;
                                if ix >= 0 && iy >= 0 && (ix as usize) < text_w && (iy as usize) < text_h {
                                    text_mask[iy as usize * text_w + ix as usize] as f32 / 255.0
                                } else {
                                    0.0
                                }
                            };
                            let sh = sample(-1.0, -1.0);
                            if sh > 0.05 {
                                blend(&mut col, [0.0, 0.02, 0.05, sh * 0.55]);
                            }
                            let fg = sample(0.0, 0.0);
                            if fg > 0.04 {
                                blend(&mut col, [text_col[0], text_col[1], text_col[2], fg * 0.86]);
                            }
                        }
                    }

                    for c in 0..3 {
                        acc[c] += col[c] * col[3];
                    }
                    acc[3] += col[3];
                }
            }
            let a = acc[3] * 0.25;
            let o = (y * W + x) * 4;
            if a > 1e-5 {
                out[o] = (clamp01(acc[0] / acc[3]) * 255.0 + 0.5) as u8;
                out[o + 1] = (clamp01(acc[1] / acc[3]) * 255.0 + 0.5) as u8;
                out[o + 2] = (clamp01(acc[2] / acc[3]) * 255.0 + 0.5) as u8;
                out[o + 3] = (clamp01(a) * 255.0 + 0.5) as u8;
            }
        }
    }
    out
}

/// Called every frame from `menu_rows::hint_tick()` so badge follows the active menu cleanly.
pub unsafe fn tick() {
    if !super::menu_rows::nucleus_enabled() {
        return free();
    }
    let cur = mn_804A04F0.cur_menu as u8;
    if cur == MENU_KIND_MAIN as u8 {
        show(if super::menu_rows::yougame_available() { Kind::WithYouGame } else { Kind::ToMeleeRs });
    } else if cur == super::menu_rows::PLATES {
        show(Kind::ToMainMenu);
    } else {
        free();
    }
}
