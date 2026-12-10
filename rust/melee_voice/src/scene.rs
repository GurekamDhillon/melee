//! Where a player's voice sits and how loud it is, from fighter positions alone. No I/O and no state: shared by the
//! mixer and the tests. Hero's `voice_scene.h` (Melee Unlocked, GPL-2.0-or-later), as his doc
//! (`docs/voice-chat.md`, "How loud, from where") states it, which is YouGame's own `YouGame.voice.proximity`:
//!
//! - full volume within a quarter of the range,
//! - then `(1 - (d - near) / (range - near))^2` down to silence at the range,
//! - pan = horizontal offset / range, at most 80% to one side.
//!
//! (His 1.0.64 code has since moved `near` to 15% of the range and keeps a floor of 12% in a match; the brief for
//! this port is his doc's curve, so [`NEAR_SHARE`] is the quarter.)

/// A stage position (stage units).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

/// volume 0..1; pan -1 (left) .. 1 (right); distance 0..1 of the range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub volume: f32,
    pub pan: f32,
    pub distance: f32,
}

impl Default for Placement {
    /// Centred at full volume (the menus).
    fn default() -> Self {
        Placement { volume: 1.0, pan: 0.0, distance: 0.0 }
    }
}

/// Stage units: opposite blast zones of a legal stage are silent.
pub const DEFAULT_RANGE: f32 = 260.0;
/// Full volume within this share of the range (his doc: a quarter).
pub const NEAR_SHARE: f32 = 0.25;
/// A voice never sits in one ear only.
pub const PAN_CAP: f32 = 0.8;

fn clamp_unit(v: f32) -> f32 {
    v.clamp(-1.0, 1.0)
}

/// Hero's `place(me, other, range, near)`.
pub fn place_near(me: Vec2, other: Vec2, range: f32, near: f32) -> Placement {
    let range = if range > 0.0 { range } else { DEFAULT_RANGE };
    let near = near.clamp(0.0, range);
    let (dx, dy) = (other.x - me.x, other.y - me.y);
    let d = (dx * dx + dy * dy).sqrt();
    if !d.is_finite() {
        return Placement { volume: 0.0, pan: 0.0, distance: 1.0 };
    }
    let v = if d <= near {
        1.0
    } else if d >= range || range <= near {
        0.0
    } else {
        1.0 - (d - near) / (range - near)
    };
    Placement { volume: v * v, pan: clamp_unit(dx / range) * PAN_CAP, distance: (d / range).min(1.0) }
}

/// [`place_near`] with `near` a quarter of the range.
pub fn place(me: Vec2, other: Vec2, range: f32) -> Placement {
    place_near(me, other, range, range * NEAR_SHARE)
}

/// Constant power: the centre plays at 1 in both ears, a full pan at sqrt(2) in one and 0 in the other.
pub fn ears(pan: f32) -> (f32, f32) {
    let a = (clamp_unit(pan) + 1.0) * std::f32::consts::FRAC_PI_4;
    (a.cos() * std::f32::consts::SQRT_2, a.sin() * std::f32::consts::SQRT_2)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// YouGame's formula, written out independently.
    fn formula(d: f32, range: f32) -> f32 {
        let near = range / 4.0;
        if d <= near {
            1.0
        } else if d >= range {
            0.0
        } else {
            (1.0 - (d - near) / (range - near)).powi(2)
        }
    }

    #[test]
    fn placement_follows_the_formula() {
        let me = Vec2 { x: 0.0, y: 0.0 };
        for range in [60.0f32, 260.0, 400.0, 1000.0] {
            for i in 0..=200 {
                let d = range * 1.25 * i as f32 / 200.0;
                for (dx, dy) in [(d, 0.0), (-d, 0.0), (0.6 * d, 0.8 * d)] {
                    let p = place(me, Vec2 { x: dx, y: dy }, range);
                    assert!((p.volume - formula(d, range)).abs() < 1e-5, "range {range} d {d}: {} vs {}", p.volume, formula(d, range));
                    let pan = (dx / range).clamp(-1.0, 1.0) * 0.8;
                    assert!((p.pan - pan).abs() < 1e-6);
                    assert!(p.pan.abs() <= 0.8 + 1e-6);
                }
            }
        }
    }

    #[test]
    fn landmarks_with_the_default_range() {
        let o = Vec2::default();
        // within a quarter (65 units): full
        assert_eq!(place(o, Vec2 { x: 65.0, y: 0.0 }, DEFAULT_RANGE).volume, 1.0);
        // the far side of Final Destination (ledges ~ +-68, so ~136 apart): a murmur
        let fd = place(o, Vec2 { x: 136.0, y: 0.0 }, DEFAULT_RANGE).volume;
        assert!(fd > 0.3 && fd < 0.45, "{fd}");
        // blast zone to blast zone (FD: -246..246): silent
        assert_eq!(place(Vec2 { x: -246.0, y: 0.0 }, Vec2 { x: 246.0, y: 0.0 }, DEFAULT_RANGE).volume, 0.0);
        // pan: the other on the right is right, capped at 80%
        assert!(place(o, Vec2 { x: 1000.0, y: 0.0 }, DEFAULT_RANGE).pan == 0.8);
        assert!(place(o, Vec2 { x: -130.0, y: 0.0 }, DEFAULT_RANGE).pan == -0.4);
        assert_eq!(place(o, Vec2 { x: f32::NAN, y: 0.0 }, DEFAULT_RANGE).volume, 0.0);
    }

    #[test]
    fn ears_constant_power() {
        let (l, r) = ears(0.0);
        assert!((l - 1.0).abs() < 1e-6 && (r - 1.0).abs() < 1e-6);
        let (l, r) = ears(1.0);
        assert!(l.abs() < 1e-6 && (r - std::f32::consts::SQRT_2).abs() < 1e-6);
        for i in -10..=10 {
            let (l, r) = ears(i as f32 / 10.0);
            assert!((l * l + r * r - 2.0).abs() < 1e-5);
        }
    }
}
