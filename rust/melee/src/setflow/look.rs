//! The set-flow screens' look: colours, the plates' skew, the slash angle, and the 4:3 band helper.
//! Values from the approved mockups' tokens (menu/pipeline/setflow/setflow.py `:root`), as RGBA. The drawing tasks
//! (9-14) use the ones the skeleton does not yet.
#![allow(dead_code)]

/// Page ground (`--bg`).
pub const BG: u32 = 0x0A0C0E_FF;
/// Raised panel (`--raised`).
pub const RAISED: u32 = 0x12161B_FF;
/// Hairlines (`--rule`, `--line`).
pub const RULE: u32 = 0x1B1F24_FF;
pub const LINE: u32 = 0x2A3038_FF;
/// Neutral plate (`--steel`, `--chart`).
pub const STEEL: u32 = 0x3A4250_FF;
/// Text (`--text`), secondary (`--text2`), muted (`--muted`).
pub const TEXT: u32 = 0xE9EDF5_FF;
pub const TEXT2: u32 = 0x8A93A6_FF;
pub const MUTED: u32 = 0x808997_FF;
/// This player's colour (the mockups' orange) and the opponent's (`--them`).
pub const ME: u32 = 0xFF5A36_FF;
/// The face of this player's plates under the orange (`--me-face`).
pub const ME_FACE: u32 = 0xB33A1E_FF;
pub const THEM: u32 = 0xE9EDF5_FF;
/// The live / problem red (`--live`).
pub const LIVE: u32 = 0xE0262F_FF;

/// The plates' skew (`.pl`, `.tb`, `.cut`, `.order`, `.dots`: `skewX(-14deg)`): x offset per unit of height, for
/// `Batch::rect`'s `shear`.
pub const SHEAR: f32 = 0.249_328; // tan(14°)
/// The struck tile's slash, in degrees (`.slash`: `rotate(32deg)`).
pub const SLASH_DEG: f32 = 32.0;

/// The 4:3 band in band units (the gd-ui canvas: 640x480).
pub const BAND: [f32; 4] = [0.0, 0.0, 640.0, 480.0];

/// The window's whole width in band units, `(x0, x1)`: a wide window reaches past the band on both sides (negative x0,
/// x1 past 640), a 4:3 one is the band exactly (melee_gx `band_in`: the band is the largest centred 4:3 rect).
pub fn window_x(win_w: f32, win_h: f32) -> (f32, f32) {
    let b = melee_gx::ui::band_in([0.0, 0.0, win_w.max(1.0), win_h.max(1.0)]);
    let s = b[2] / 640.0;
    (-b[0] / s, (win_w - b[0]) / s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn band_reaches_the_window_edges() {
        let (x0, x1) = window_x(1280.0, 720.0);
        assert!((x0 + 106.666).abs() < 0.01 && (x1 - 746.666).abs() < 0.01, "{x0} {x1}");
        assert_eq!(window_x(960.0, 720.0), (0.0, 640.0));
    }

    /// The plan's constraints on the tokens (setflow.py: plates skewX(-14deg), slash rotate(32deg), --me #ff5a36,
    /// --me-face #b33a1e).
    #[test]
    fn tokens() {
        assert!((SHEAR - 14f32.to_radians().tan()).abs() < 1e-5, "{SHEAR}");
        assert_eq!(SLASH_DEG, 32.0);
        assert_eq!(ME, 0xFF5A36FF);
        assert_eq!(ME_FACE, 0xB33A1EFF);
    }
}
