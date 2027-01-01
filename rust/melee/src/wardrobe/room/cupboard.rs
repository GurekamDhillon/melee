//! Fantastical wooden Curio & Prop Cupboard station for the Toy Box room.
//!
//! Sits on the far-right of the Melee bedroom table (`TyMnDisp.usd`) with warm carved walnut panels,
//! velvet-lined 3x3 open cubbies, brass corner hardware, an arched `CURIOS & PROPS` pediment,
//! and 3 spacious shelf plaques (`PROPS`, `MELEE`, `SHAPES`) — freeing the Toy Box lid from prop tabs.

use super::{rot_y, star, textured_quad};
use crate::setflow::paint::{measure, Canvas, Font, TextStyle};
use melee_types::*;

pub(super) const CUPBOARD_PIVOT: [f32; 3] = [19.6, 0.0, -2.6];
pub(super) const CUPBOARD_YAW: f32 = -0.24;

const SHELF_LABELS: [&str; 4] = ["PROPS", "MELEE", "SHAPES", "SETS"];

/// World-space center of each of the 9 cubbies (3 rows top-to-bottom, 3 columns left-to-right).
pub(super) fn cubby_spot(cell: usize) -> [f32; 3] {
    let row = (cell / 3).min(2);
    let col = cell % 3;
    let lx = CUPBOARD_PIVOT[0] + (col as f32 - 1.0) * 3.85;
    let ly = [8.55, 5.05, 1.55][row];
    let lz = CUPBOARD_PIVOT[2] + 0.35;
    rot_y([lx, ly, lz], CUPBOARD_PIVOT, CUPBOARD_YAW)
}

/// Top-center finial point on the arched pediment (where Melee's Super Star sits!).
pub(super) fn pediment_top() -> [f32; 3] {
    rot_y([CUPBOARD_PIVOT[0], 13.75, CUPBOARD_PIVOT[2] - 0.8], CUPBOARD_PIVOT, CUPBOARD_YAW)
}

/// Paint the 1024x1024 texture atlas for the Prop Cupboard wood, velvet cubbies, pediment sign, and 3 plaques.
pub(super) fn paint_texture() -> Box<[u8]> {
    let mut c = Canvas::new(1024., 1024., 1.);
    let mut font = Font::new();
    let gold = 0xffc84eff;
    let brass = 0xd69638ff;
    let dark_wood = 0x2b140dff;
    let mid_wood = 0x5c2b18ff;
    let warm_wood = 0x7c3e22ff;

    // 1. Pediment sign banner (0..640, 0..220): "CURIOS & PROPS"
    c.vgrad(0., 0., 640., 220., 0x4b2113ff, 0x7b3b20ff);
    c.round_box(8., 8., 624., 204., 22., 0x3b1a10ff, gold, 6.);
    c.round_box(22., 22., 596., 176., 14., 0x102924ff, brass, 4.);
    c.vgrad(30., 30., 580., 160., 0x0b211dff, 0x1c4a3fff);
    for (x, y, r) in [(72., 76., 24.), (568., 76., 24.), (114., 148., 13.), (526., 148., 13.)] {
        star(&mut c, x, y, r, gold);
    }
    let title = TextStyle { top: 0xfff8d8ff, bottom: gold, bold: 2.0, shear: 0.12, ..TextStyle::plain(58., 0) };
    let tw = measure(&mut font, "PROP CUPBOARD", &title);
    let tx = 320. - tw / 2.;
    for (dy, ow, outline) in [(6., 10., 0x07120fff), (0., 7., 0x3b1a10ff)] {
        c.text(&mut font, "PROP CUPBOARD", tx, 82. + dy, &TextStyle { ow, outline, ..title });
    }

    // 2. Warm walnut wood panel with subtle plank grain (0..640, 232..460)
    c.vgrad(0., 232., 640., 228., mid_wood, warm_wood);
    for i in 0..8 {
        let y = 236. + i as f32 * 28.;
        c.rect(0., y, 640., 2., 0x3d1b1055);
        c.rect(0., y + 12., 640., 1., 0x9c553033);
    }
    c.round_box(4., 236., 632., 220., 6., 0, dark_wood, 6.);
    // Brass corner studs
    for (sx, sy) in [(24., 256.), (616., 256.), (24., 436.), (616., 436.)] {
        c.disc(sx, sy, 9., gold, dark_wood, 2.5);
    }

    // 3. Deep emerald velvet cubby back-wall with diamond tufting (0..640, 472..780)
    c.vgrad(0., 472., 640., 308., 0x0d2822ff, 0x1a443aff);
    for row in 0..8 {
        for col in 0..16 {
            let x = 20. + col as f32 * 40. + (row % 2) as f32 * 20.;
            let y = 492. + row as f32 * 36.;
            c.disc(x, y, 3.2, 0x7ef2c848, 0, 0.);
        }
    }
    c.round_box(8., 480., 624., 292., 10., 0, brass, 5.);

    // 4. Polished brass moulding strip (0..640, 792..844)
    c.vgrad(0., 792., 640., 52., 0x8a4818ff, 0xffdf72ff);
    c.rect(0., 808., 640., 5., 0xfff8c8ff);

    // 5. Golden cubby glow highlight disc (0..220, 856..1020)
    for i in 0..12 {
        let r = 74. - i as f32 * 4.5;
        c.disc(110., 938., r, 0x5ef2b81c, 0, 0.);
    }
    c.disc(110., 938., 58., 0, 0xffdf72e0, 5.);

    // 6. Soft drop shadow (240..460, 856..1020)
    for i in 0..14 {
        c.disc(350., 938., 74. - i as f32 * 4., 0x160a141c, 0, 0.);
    }

    // 7. Four shelf plaques: PROPS, MELEE, SHAPES, SETS (660..1016, active left / inactive right)
    for (i, label) in SHELF_LABELS.into_iter().enumerate() {
        let y = 12. + i as f32 * 70.;
        // Active plaque (660..834)
        c.round_box(660., y, 174., 60., 11., 0xe4fff3ff, 0x14583aff, 4.);
        c.round_box(666., y + 5., 162., 50., 8., 0x56ebb0ff, 0xfff8d8d0, 2.5);
        let mut st = TextStyle { bold: 2.0, shear: 0.08, ..TextStyle::plain(32., 0x0b2d20ff) };
        st.size *= (146. / measure(&mut font, label, &st)).min(1.);
        let w = measure(&mut font, label, &st);
        c.text(&mut font, label, 747. - w / 2., y + 30. - st.size * 0.52, &st);

        // Inactive plaque (842..1016)
        c.round_box(842., y + 4., 174., 52., 10., 0x3b1b10ff, brass, 3.5);
        c.round_box(848., y + 9., 162., 42., 6., 0x24120bff, 0, 0.);
        let mut sti = TextStyle { bold: 1.5, shear: 0.07, ..TextStyle::plain(28., 0xf5dfb4ff) };
        sti.size *= (146. / measure(&mut font, label, &sti)).min(1.);
        let wi = measure(&mut font, label, &sti);
        c.text(&mut font, label, 929. - wi / 2., y + 30. - sti.size * 0.52, &sti);
    }

    let pixels = c.tiles().remove(0).0;
    melee_engine::gxbridge::register_host_range(pixels.as_ptr(), pixels.len());
    pixels
}

/// Draw the 3D carved wooden Prop Cupboard and its 3 shelf plaques.
pub(super) unsafe fn draw(
    tex_bytes: &[u8],
    active_shelf: Option<usize>, // 0 = PROPS, 1 = MELEE, 2 = SHAPES
    active_cell: Option<usize>,  // 0..9 cursor cubby when browsing cupboard
    pulse: f32,
    tray_pop: f32,
) {
    use melee_runtime::tu::hsd_3A76::ext as gx;
    if tex_bytes.is_empty() {
        return;
    }
    let mut ctex: GXTexObj = std::mem::zeroed();
    gx::GXInitTexObj(&mut ctex, tex_bytes.as_ptr().cast_mut(), 1024, 1024, GX_TF_RGBA8 as _, GX_CLAMP as _, GX_CLAMP as _, 0);
    gx::GXLoadTexObj(&mut ctex, 0);

    let cq = |pts: [[f32; 3]; 4], uv: [f32; 4]| {
        textured_quad(pts.map(|p| rot_y(p, CUPBOARD_PIVOT, CUPBOARD_YAW)), uv, 1024., 1024.);
    };

    let wood = [6., 238., 634., 454.];
    let velvet = [10., 482., 630., 770.];
    let brass = [6., 794., 634., 842.];
    let sign = [2., 2., 638., 218.];
    let glow = [36., 864., 184., 1012.];
    let shadow = [276., 864., 424., 1012.];

    let cx = CUPBOARD_PIVOT[0];
    let cz = CUPBOARD_PIVOT[2];
    let (l, r) = (cx - 6.15, cx + 6.15);
    let (z_back, z_front) = (cz - 1.65, cz + 1.85);
    let (y_bot, y_top) = (-1.14, 10.95);

    // Tabletop contact shadow under the cupboard
    cq([[l - 1.2, -1.13, z_back - 1.0], [r + 1.2, -1.13, z_back - 1.0], [r + 1.2, -1.13, z_front + 1.4], [l - 1.2, -1.13, z_front + 1.4]], shadow);

    // Velvet-lined back wall
    cq([[l, y_top, z_back], [r, y_top, z_back], [r, y_bot, z_back], [l, y_bot, z_back]], velvet);

    // Outer left & right walnut cheeks (with slight thickness frame)
    cq([[l, y_top, z_back], [l, y_top, z_front], [l, y_bot, z_front], [l, y_bot, z_back]], wood);
    cq([[r, y_top, z_front], [r, y_top, z_back], [r, y_bot, z_back], [r, y_bot, z_front]], wood);
    // Front edge brass trim rails on outer cheeks
    cq([[l - 0.12, y_top, z_front], [l + 0.22, y_top, z_front], [l + 0.22, y_bot, z_front], [l - 0.12, y_bot, z_front]], brass);
    cq([[r - 0.22, y_top, z_front], [r + 0.12, y_top, z_front], [r + 0.12, y_bot, z_front], [r - 0.22, y_bot, z_front]], brass);

    // Horizontal shelves (bottom plinth, 2 mid shelves, top roof)
    let shelf_ys = [0.18f32, 3.68, 7.18, y_top];
    for &sy in &shelf_ys {
        // Shelf top surface
        cq([[l, sy, z_back], [r, sy, z_back], [r, sy, z_front], [l, sy, z_front]], wood);
        // Front brass lip
        let lip = 0.28;
        cq([[l, sy, z_front], [r, sy, z_front], [r, sy - lip, z_front], [l, sy - lip, z_front]], brass);
    }
    // Solid lower base plinth skirt (y = -1.14 .. 0.18)
    cq([[l, 0.18, z_front], [r, 0.18, z_front], [r, y_bot, z_front], [l, y_bot, z_front]], wood);

    // Two inner vertical cubby dividers (creating 3x3 cubbies)
    for &dx in &[-1.95f32, 1.95] {
        let x = cx + dx;
        cq([[x, y_top, z_back], [x, y_top, z_front - 0.12], [x, 0.18, z_front - 0.12], [x, 0.18, z_back]], wood);
        cq([[x - 0.10, y_top, z_front - 0.10], [x + 0.10, y_top, z_front - 0.10], [x + 0.10, 0.18, z_front - 0.10], [x - 0.10, 0.18, z_front - 0.10]], brass);
    }

    // Crown pediment banner ("PROP CUPBOARD") rising above y_top
    cq([[l + 0.25, 13.75, z_back + 0.55], [r - 0.25, 13.75, z_back + 0.55], [r - 0.25, y_top + 0.05, z_front - 0.25], [l + 0.25, y_top + 0.05, z_front - 0.25]], sign);
    cq([[l + 0.10, 13.92, z_back + 0.45], [r - 0.10, 13.92, z_back + 0.45], [r - 0.10, 13.70, z_back + 0.60], [l + 0.10, 13.70, z_back + 0.60]], brass);

    // Four brass-framed shelf plaques along the cornice (PROPS / MELEE / SHAPES / SETS)
    for i in 0..4 {
        let on = active_shelf == Some(i);
        let px0 = l + 0.42 + i as f32 * 2.91;
        let px1 = px0 + 2.72;
        let py0 = y_top - 0.08;
        let py1 = py0 + if on { 1.15 + 0.10 * tray_pop } else { 0.92 };
        let pz = z_front + if on { 0.16 } else { 0.08 };
        let y_uv = 12. + i as f32 * 70.;
        let uv = if on { [660., y_uv, 834., y_uv + 60.] } else { [842., y_uv + 4., 1016., y_uv + 56.] };
        cq([[px0, py1, pz], [px1, py1, pz], [px1, py0, pz], [px0, py0, pz]], uv);
    }

    // Highlight glow under the currently selected cubby when browsing the Prop Cupboard
    if let Some(cell) = active_cell {
        let row = (cell / 3).min(2);
        let col = cell % 3;
        let gx0 = cx + (col as f32 - 1.0) * 3.85;
        let gy = [7.24, 3.74, 0.24][row];
        let rr = 1.48 + 0.08 * pulse.sin();
        cq([[gx0 - rr, gy, cz + 0.35 - rr], [gx0 + rr, gy, cz + 0.35 - rr], [gx0 + rr, gy, cz + 0.35 + rr], [gx0 - rr, gy, cz + 0.35 + rr]], glow);
    }
}
