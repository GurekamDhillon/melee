//! The set-flow screens' motion vocabulary (set-flow screens plan, Task 8): five short curves, each at most 250 ms
//! (15 ticks at 60 Hz). Pure: a motion is only a number the drawing reads; nothing here reads or writes an input mask,
//! so no motion can ever gate the player's input.
//!
//! Curve sources: `BannerSweep` takes `toast_in`'s length (13 frames) from `menu/out_kit/kit_motion.json` (without the
//! kit's 4-unit overshoot, so it stays monotone); `Shake` takes the `bump` event's direction-alternating shape
//! (0, +3, -1, 0) stretched into a damped swing over `SHAKE_FRAMES`. Slash, StampDrop and ScoreTick have no match in the
//! kit and are our own.
use melee_modes::tu::setflow_opt::SHAKE_FRAMES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Slash,
    BannerSweep,
    StampDrop,
    ScoreTick,
    Shake,
}

pub const ALL: [Motion; 5] = [Motion::Slash, Motion::BannerSweep, Motion::StampDrop, Motion::ScoreTick, Motion::Shake];

/// Length in logic ticks (60 Hz); every one is <= 15 (250 ms).
pub const fn frames(m: Motion) -> u16 {
    match m {
        Motion::Slash => 10,
        Motion::BannerSweep => 13,
        Motion::StampDrop => 12,
        Motion::ScoreTick => 8,
        Motion::Shake => SHAKE_FRAMES,
    }
}

/// Progress 0..=1 at tick `t` (clamped to the motion's length). Monotone non-decreasing, 0 at t=0 and 1 at the end,
/// except `Shake`, whose progress is its linear time (use [`shake_dx`] for the offset).
pub fn ease(m: Motion, t: u16) -> f32 {
    let n = frames(m);
    let u = f32::from(t.min(n)) / f32::from(n);
    match m {
        Motion::Slash => u * u * (3.0 - 2.0 * u),
        Motion::BannerSweep => 1.0 - (1.0 - u).powi(3),
        Motion::StampDrop => {
            // fast fall to the plate, no bounce (monotone)
            1.0 - (1.0 - u).powi(4)
        }
        Motion::ScoreTick => u,
        Motion::Shake => u,
    }
}

/// The shake's horizontal offset in logical pixels at tick `t`: a damped swing, exactly 0.0 at `SHAKE_FRAMES` and after.
pub fn shake_dx(t: u16) -> f32 {
    if t >= SHAKE_FRAMES {
        return 0.0;
    }
    let u = f32::from(t) / f32::from(SHAKE_FRAMES);
    6.0 * (1.0 - u) * (u * 3.0 * std::f32::consts::TAU).sin()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_motions_at_most_250ms() {
        for m in ALL {
            assert!(frames(m) <= 15, "{m:?}");
            assert!(frames(m) > 0);
        }
    }

    #[test]
    fn ease_ends_at_one() {
        for m in ALL {
            assert_eq!(ease(m, 0), 0.0, "{m:?}");
            assert_eq!(ease(m, frames(m)), 1.0, "{m:?}");
            assert_eq!(ease(m, frames(m) + 50), 1.0, "{m:?} clamps");
            if m != Motion::Shake {
                let mut prev = 0.0;
                for t in 0..=frames(m) {
                    let e = ease(m, t);
                    assert!(e >= prev && (0.0..=1.0).contains(&e), "{m:?} t={t}");
                    prev = e;
                }
            }
        }
    }

    #[test]
    fn shake_returns_to_zero() {
        assert_eq!(shake_dx(SHAKE_FRAMES), 0.0);
        assert_eq!(shake_dx(SHAKE_FRAMES + 9), 0.0);
        assert!((1..SHAKE_FRAMES).any(|t| shake_dx(t) != 0.0));
    }

    /// `ALL` lists every variant: this match is exhaustive, so a new variant fails to compile until it is added here
    /// and (by the count) to `ALL`.
    #[test]
    fn all_lists_every_variant() {
        let mut n = 0;
        for m in ALL {
            match m {
                Motion::Slash | Motion::BannerSweep | Motion::StampDrop | Motion::ScoreTick | Motion::Shake => n += 1,
            }
        }
        assert_eq!(n, 5);
        for (i, a) in ALL.iter().enumerate() {
            assert!(!ALL[..i].contains(a), "{a:?} twice");
        }
    }

    /// No setflow source (every `*.rs` in the directory, read at test time, so later files are covered) writes or
    /// returns an input mask. The needles are built with `concat!` so this file's own text does not contain them.
    #[test]
    fn input_never_gated() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/setflow");
        let mut seen = 0;
        for e in std::fs::read_dir(dir).expect("setflow dir") {
            let path = e.unwrap().path();
            if path.extension().and_then(|x| x.to_str()) != Some("rs") {
                continue;
            }
            let src = std::fs::read_to_string(&path).unwrap();
            for needle in [concat!("trigger", " &"), concat!("held", " &")] {
                assert!(!src.contains(needle), "{} contains {needle:?}", path.display());
            }
            seen += 1;
        }
        assert!(seen >= 4, "read only {seen} files");
    }
}
