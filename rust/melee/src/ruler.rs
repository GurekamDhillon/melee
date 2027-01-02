//! `MELEE_RULER=wide|std|tall`: one of the three pictures of a tick that `tools/rust-port/widescreen_ruler.py` measures
//! widescreen with.
//! * `wide`: the 16:9 picture as played.
//! * `std`: the 4:3 picture (run with widescreen off): it must equal the middle of `wide`.
//! * `tall`: the 4:3 picture from the same eye through a lens tall enough that its 73:60 frame is as wide as the 16:9 one
//!   (widescreen off too). The game's own 4:3 path draws all of it, so its middle band is what `wide` has to be.
//!
//! All three clear to magenta, so a part of the picture nothing covers is visible. Measuring only: drawn through the
//! present camera, the simulation never sees the lens.
use melee_world::tu::camera::{game_camera, PresentPose, PRESENT_CAMERA};

/// How much wider 16:9 is than the cameras' authored 73:60 (cm/camera.c `1.2173333`).
const WIDER: f32 = (16.0 / 9.0) * (60.0 / 73.0);

static mut INNER: Option<fn(&mut PresentPose) -> bool> = None;
static mut TALL: bool = false;

fn hook(pose: &mut PresentPose) -> bool {
    // SAFETY: the render callback's thread; written once at start-up (`install`)
    unsafe {
        if let Some(inner) = INNER {
            inner(pose);
        }
        let c = &mut *std::ptr::addr_of_mut!(game_camera);
        (c.background_color.r, c.background_color.g, c.background_color.b) = (255, 0, 255);
        if TALL {
            pose.fov = 2.0 * ((pose.fov.to_radians() * 0.5).tan() * WIDER).atan().to_degrees();
        }
    }
    true
}

/// The shape the director frames for in every one of the three (None: no ruler).
pub fn aspect() -> Option<f32> {
    std::env::var_os("MELEE_RULER").map(|_| 16.0 / 9.0)
}

/// Over whatever present camera is installed (the director's), before the first tick.
pub fn install() {
    let Ok(v) = std::env::var("MELEE_RULER") else { return };
    eprintln!("ruler: {v}");
    // SAFETY: single-threaded start-up
    unsafe {
        TALL = v.trim() == "tall";
        // the pictures `wide` is held against are a console's whatever the replay was recorded with: with its own
        // widescreen code (82% of one player's Slippi replays have it) in all three, a fault of that code is in all three
        if v.trim() != "wide" {
            melee_core::codes::set_replay_widescreen(None);
        }
        INNER = PRESENT_CAMERA;
        PRESENT_CAMERA = Some(hook);
    }
}
