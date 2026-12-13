//! The settings overlay's CONTROLS page, data side (the page itself is the bin's settings_overlay.rs / controls_page.rs):
//! which devices have a layout, the GameCube actions a layout binds, each device's button names, and the edits, made
//! on the existing layers only: a gamepad family's layout is its controller profile (profiles.rs `remap`, one
//! `[profile <family>]` section of `controllers.ini`), the keyboard's is the launcher's `key_*` table (bindings.rs).
//! Nothing here reads a device: everything works on the tables, so it is the same for every caller and test.
//!
//! Reference (behaviour only, reimplemented): Hero's Melee Unlocked Controls page (a device's table per GameCube
//! button, press-to-bind, per-device profiles).
use crate::aurora::{KeyboardBindings, NativeButton, PadAxis};
use crate::pad::*;
use crate::profiles::{Family, Profile, Target};
use winit::keyboard::KeyCode;

/// A device whose layout the page edits: the keyboard (port 1's `key_*` table) or one gamepad family (its profile).
/// `GameCube` is every controller on the GC adapter (stock, modded, a PhOB through it): shown, never processed here;
/// its sticks and triggers reach the game as the adapter decode gives them (adapter/decode.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Keyboard,
    GameCube,
    Pad(Family),
}

/// The page's device list, in order. Box controllers are left out: their layout is the box mode's (bindings `hid<n>`).
/// `Pad(Phob)` is a PhOB plugged in by USB as a PC gamepad (its HID mode, read through gilrs like any other pad);
/// through the GC adapter a PhOB is a GameCube controller like any other.
pub const DEVICES: [Device; 8] = [
    Device::Keyboard,
    Device::GameCube,
    Device::Pad(Family::XInput),
    Device::Pad(Family::Ds4),
    Device::Pad(Family::Ds5),
    Device::Pad(Family::SwitchPro),
    Device::Pad(Family::Phob),
    Device::Pad(Family::Generic),
];

impl Device {
    pub fn label(self) -> &'static str {
        match self {
            Device::Keyboard => "Keyboard",
            Device::GameCube => "GameCube controller",
            Device::Pad(Family::XInput) => "Xbox controller",
            Device::Pad(Family::Ds4) => "DualShock 4",
            Device::Pad(Family::Ds5) => "DualSense",
            Device::Pad(Family::SwitchPro) => "Switch Pro",
            Device::Pad(Family::Phob) => "PhOB (USB)",
            Device::Pad(Family::Box) => "Box controller",
            Device::Pad(Family::Generic) => "Other controller",
        }
    }
    /// The settings value (`keyboard`, or the family's profile name).
    pub fn id(self) -> &'static str {
        match self {
            Device::Keyboard => "keyboard",
            Device::GameCube => "gamecube",
            Device::Pad(f) => f.name(),
        }
    }
    pub fn from_id(s: &str) -> Option<Device> {
        DEVICES.into_iter().find(|d| d.id() == s)
    }
}

/// The GameCube buttons a gamepad layout binds (the sticks stay the pad's sticks), with their row labels.
pub const PAD_ACTIONS: [(&str, u16); 12] = [
    ("A", PAD_BUTTON_A),
    ("B", PAD_BUTTON_B),
    ("X", PAD_BUTTON_X),
    ("Y", PAD_BUTTON_Y),
    ("Z", PAD_TRIGGER_Z),
    ("L", PAD_TRIGGER_L),
    ("R", PAD_TRIGGER_R),
    ("Start", PAD_BUTTON_START),
    ("D-pad Up", PAD_BUTTON_UP),
    ("D-pad Down", PAD_BUTTON_DOWN),
    ("D-pad Left", PAD_BUTTON_LEFT),
    ("D-pad Right", PAD_BUTTON_RIGHT),
];

/// The keyboard's actions: the twelve buttons, then the control stick and C-stick made of keys. The index is
/// bindings::ACTIONS' (A .. DRight, CUp .. CRight, SUp .. SRight).
pub const KEY_ACTIONS: [&str; 20] = [
    "A", "B", "X", "Y", "Z", "Start", "L", "R", "D-pad Up", "D-pad Down", "D-pad Left", "D-pad Right", "C-stick Up",
    "C-stick Down", "C-stick Left", "C-stick Right", "Stick Up", "Stick Down", "Stick Left", "Stick Right",
];
/// The keyboard rows in page order (indices into [`KEY_ACTIONS`]): buttons, stick, C-stick.
pub const KEY_ROW_ORDER: [usize; 20] = [0, 1, 2, 3, 4, 6, 7, 5, 16, 17, 18, 19, 12, 13, 14, 15, 8, 9, 10, 11];

/// A gamepad's buttons a layout can use, in the order the page cycles them.
pub const PAD_SOURCES: [NativeButton; 19] = [
    NativeButton::South,
    NativeButton::East,
    NativeButton::West,
    NativeButton::North,
    NativeButton::LeftShoulder,
    NativeButton::RightShoulder,
    NativeButton::LeftTrigger2,
    NativeButton::RightTrigger2,
    NativeButton::Start,
    NativeButton::Back,
    NativeButton::Guide,
    NativeButton::LeftStick,
    NativeButton::RightStick,
    NativeButton::DpadUp,
    NativeButton::DpadDown,
    NativeButton::DpadLeft,
    NativeButton::DpadRight,
    NativeButton::C,
    NativeButton::Z,
];

/// A gamepad button's name on that family's pad (the face buttons by where they sit, gilrs' Xbox positions).
pub fn source_label(f: Family, b: NativeButton) -> &'static str {
    use NativeButton as N;
    let face = match f {
        Family::Ds4 | Family::Ds5 => ["Cross", "Circle", "Square", "Triangle", "L1", "R1", "L2", "R2", if f == Family::Ds5 { "Create" } else { "Share" }, "Options", "PS", "L3", "R3"],
        Family::SwitchPro => ["B", "A", "Y", "X", "L", "R", "ZL", "ZR", "Minus", "Plus", "Home", "L-stick", "R-stick"],
        Family::XInput => ["A", "B", "X", "Y", "LB", "RB", "LT", "RT", "View", "Menu", "Guide", "L-stick", "R-stick"],
        _ => ["South", "East", "West", "North", "L1", "R1", "L2", "R2", "Select", "Start", "Home", "L-stick", "R-stick"],
    };
    match b {
        N::South => face[0],
        N::East => face[1],
        N::West => face[2],
        N::North => face[3],
        N::LeftShoulder => face[4],
        N::RightShoulder => face[5],
        N::LeftTrigger2 => face[6],
        N::RightTrigger2 => face[7],
        N::Back => face[8],
        N::Start => face[9],
        N::Guide => face[10],
        N::LeftStick => face[11],
        N::RightStick => face[12],
        N::DpadUp => "D-pad Up",
        N::DpadDown => "D-pad Down",
        N::DpadLeft => "D-pad Left",
        N::DpadRight => "D-pad Right",
        N::C => "C",
        N::Z => "Z",
    }
}

/// Each [`PAD_ACTIONS`] entry's button in `p`: the first source (in [`PAD_SOURCES`] order) that presses it. An
/// unbound trigger is its own L / R (profiles::map gives it the travel), so L and R read as the triggers by default.
pub fn pad_layout(p: &Profile) -> [Option<NativeButton>; 12] {
    let mut lay: [Option<NativeButton>; 12] = std::array::from_fn(|a| PAD_SOURCES.into_iter().find(|&s| p.target(s) == Target::Pad(PAD_ACTIONS[a].1)));
    for (a, t) in [(5, NativeButton::LeftTrigger2), (6, NativeButton::RightTrigger2)] {
        if lay[a].is_none() && p.target(t) == Target::None {
            lay[a] = Some(t);
        }
    }
    lay
}

/// Bind `src` to action `a` (None: unbound). A button already on another action swaps: that action takes `a`'s old
/// button, so nothing is lost. The profile's `remap` is rewritten whole: every source says what it does, so the
/// default layout under it never leaks back. Box actions (box mode) are kept as they were.
pub fn bind_pad(p: &mut Profile, a: usize, src: Option<NativeButton>) {
    let mut lay = pad_layout(p);
    if let Some(s) = src {
        if let Some(j) = lay.iter().position(|x| *x == Some(s)).filter(|&j| j != a) {
            lay[j] = lay[a];
        }
    }
    lay[a] = src;
    let remap = PAD_SOURCES
        .into_iter()
        .map(|s| {
            let t = match lay.iter().position(|x| *x == Some(s)) {
                Some(i) => Target::Pad(PAD_ACTIONS[i].1),
                None => match p.target(s) {
                    t @ Target::Box(_) => t,
                    _ => Target::None,
                },
            };
            (s, t)
        })
        .collect();
    p.remap = remap;
}

/// Port 1's keyboard table as one key per [`KEY_ACTIONS`] entry (the first key bound to it).
pub fn key_layout(kb: &KeyboardBindings) -> [Option<KeyCode>; 20] {
    const BITS: [u16; 12] = [
        PAD_BUTTON_A, PAD_BUTTON_B, PAD_BUTTON_X, PAD_BUTTON_Y, PAD_TRIGGER_Z, PAD_BUTTON_START, PAD_TRIGGER_L, PAD_TRIGGER_R,
        PAD_BUTTON_UP, PAD_BUTTON_DOWN, PAD_BUTTON_LEFT, PAD_BUTTON_RIGHT,
    ];
    const AXES: [PadAxis; 8] = [
        PadAxis::RightYPos, PadAxis::RightYNeg, PadAxis::RightXNeg, PadAxis::RightXPos, PadAxis::LeftYPos, PadAxis::LeftYNeg,
        PadAxis::LeftXNeg, PadAxis::LeftXPos,
    ];
    std::array::from_fn(|i| {
        if i < 12 {
            kb.buttons.iter().find(|(_, b)| *b == BITS[i]).map(|(k, _)| *k)
        } else {
            kb.axes.iter().find(|(_, x)| *x == AXES[i - 12]).map(|(k, _)| *k)
        }
    })
}

/// Bind `key` to keyboard action `a` in `lay`, swapping as [`bind_pad`] does.
pub fn bind_key(lay: &mut [Option<KeyCode>; 20], a: usize, key: Option<KeyCode>) {
    if let Some(k) = key {
        if let Some(j) = lay.iter().position(|x| *x == Some(k)).filter(|&j| j != a) {
            lay[j] = lay[a];
        }
    }
    lay[a] = key;
}

/// A keyboard layout as the launcher's `key_<Action> <virtual-key>` lines (0: unbound), for bindings.rs to read back.
pub fn key_lines(lay: &[Option<KeyCode>; 20]) -> Vec<(String, String)> {
    lay.iter()
        .enumerate()
        .map(|(i, k)| (format!("key_{}", crate::bindings::ACTIONS[i]), k.and_then(crate::bindings::keycode_to_vk).unwrap_or(0).to_string()))
        .collect()
}

/// The keys the page cycles through (left / right on a keyboard row): every key bindings.rs can write, F-keys and
/// Escape left out (the game's hotkeys and the overlay's cancel).
pub fn key_choices() -> Vec<KeyCode> {
    let mut v: Vec<KeyCode> = Vec::new();
    for vk in (0x41..=0x5A).chain(0x30..=0x39).chain([0x20, 0x0D, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x09, 0x14, 0x08, 0x26, 0x28, 0x25, 0x27]).chain(0x60..=0x69).chain([0x6A, 0x6B, 0x6D, 0x6E, 0x6F, 0xBA, 0xBB, 0xBC, 0xBD, 0xBE, 0xBF, 0xC0, 0xDB, 0xDC, 0xDD, 0xDE, 0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22]) {
        if let Some(k) = crate::bindings::vk_to_keycode(vk) {
            if !v.contains(&k) {
                v.push(k);
            }
        }
    }
    v
}

/// The stick deadzone choices, percent (0..30), the outer radius (70..100) and the trigger press point (0 = off,
/// else 30..100 in fives): the page's rows store these as the profile's fractions.
pub const DEADZONE_PCT: std::ops::RangeInclusive<i32> = 0..=30;
pub const RADIUS_PCT: std::ops::RangeInclusive<i32> = 70..=100;
pub fn threshold_pcts() -> Vec<i32> {
    std::iter::once(0).chain((30..=100).step_by(5)).collect()
}

/// A fraction as a whole percent.
pub fn pct(f: f32) -> i32 {
    (f * 100.0).round() as i32
}

/// The analog trigger byte from which Melee shields (a light shield first): the trigger bars' first marker.
pub const SHIELD_START: u8 = 43;

/// The eight directions guided recalibration asks for, clockwise from up: (name, x, y up).
pub const DIRECTIONS: [(&str, f32, f32); 8] = [
    ("Up", 0.0, 1.0),
    ("Up-right", std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2),
    ("Right", 1.0, 0.0),
    ("Down-right", std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2),
    ("Down", 0.0, -1.0),
    ("Down-left", -std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2),
    ("Left", -1.0, 0.0),
    ("Up-left", -std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2),
];

/// Sectors the rim trace is kept in (each 360 / RIM_SECTORS degrees, the first centred on up, clockwise).
pub const RIM_SECTORS: usize = 16;

/// A gamepad stick as (x, y up), each -1..1 of the axis range (SDL's +Y is down).
pub fn stick_unit(x: i16, y_sdl: i16) -> (f32, f32) {
    ((x as f32 / 32767.0).clamp(-1.0, 1.0), (-(y_sdl as f32) / 32767.0).clamp(-1.0, 1.0))
}

/// The sector of `n` (clockwise from up) a stick position falls in.
pub fn sector(x: f32, y_up: f32, n: usize) -> usize {
    let a = x.atan2(y_up).rem_euclid(std::f32::consts::TAU);
    ((a / std::f32::consts::TAU * n as f32 + 0.5).floor() as usize) % n
}

/// Why a direction sample was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleErr {
    /// The stick is not pushed far enough to be a direction.
    Further,
    /// It points more than 30 degrees away from the one asked for.
    Direction,
}

/// A direction sample of guided recalibration: the stick's reach when it is held towards [`DIRECTIONS`]`[d]`.
pub fn direction_sample(d: usize, x: f32, y_up: f32) -> Result<f32, SampleErr> {
    let m = (x * x + y_up * y_up).sqrt();
    if m < 0.5 {
        return Err(SampleErr::Further);
    }
    let (_, dx, dy) = DIRECTIONS[d];
    if (x * dx + y_up * dy) / m < 30f32.to_radians().cos() {
        return Err(SampleErr::Direction);
    }
    Ok(m.min(1.0))
}

/// What guided recalibration measured: the sticks' largest drift at rest, each direction's reach, the rim trace's
/// reach per sector (0: not traced).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measured {
    pub rest: f32,
    pub c_rest: f32,
    pub reach: [f32; 8],
    pub rim: [f32; RIM_SECTORS],
}

/// The profile values guided recalibration writes (percent, the page's choices), and the weakest direction found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calibrated {
    /// Just past the drift at rest (`stick_deadzone`).
    pub deadzone: i32,
    /// Just inside the smallest reach, so every direction reaches a full push (`stick_radius`).
    pub radius: i32,
    /// The C-stick's drift at rest with the same margin (`cstick_deadzone` is raised to it, never lowered).
    pub c_deadzone: i32,
    /// The [`DIRECTIONS`] entry with the least reach, and that reach in percent.
    pub weakest: (usize, i32),
}

/// The rim trace covers the whole gate: at least all but two sectors were pushed past half travel.
pub fn rim_traced(rim: &[f32; RIM_SECTORS]) -> bool {
    rim.iter().filter(|&&r| r > 0.5).count() >= RIM_SECTORS - 2
}

/// Rest drift past this cannot be covered by the deadzone choices with the margin (the value stops at 30%).
pub const DRIFT_MAX: f32 = (*DEADZONE_PCT.end() - 3) as f32 / 100.0;

/// The values for what was measured (pure, tested): deadzone = drift at rest + 3 points (0..30), radius = the least
/// reach around the gate less 2 points (70..100). A direction's reach is the better of its A sample and the rim
/// trace in its sector (a thumb that relaxed as A went down does not shrink it); the other traced sectors count too.
pub fn calibrate(m: &Measured) -> Calibrated {
    let margin = |rest: f32| ((rest * 100.0).ceil() as i32 + 3).clamp(*DEADZONE_PCT.start(), *DEADZONE_PCT.end());
    let step = RIM_SECTORS / 8;
    let reach: [f32; 8] = std::array::from_fn(|d| m.reach[d].max(m.rim[d * step]));
    let between = m.rim.iter().enumerate().filter(|(i, &r)| i % step != 0 && r > 0.5).map(|(_, &r)| r);
    let least = reach.iter().copied().chain(between).fold(1.0f32, f32::min);
    let radius = ((least * 100.0).floor() as i32 - 2).clamp(*RADIUS_PCT.start(), *RADIUS_PCT.end());
    let w = (0..8).min_by(|&a, &b| reach[a].total_cmp(&reach[b])).unwrap_or(0);
    Calibrated { deadzone: margin(m.rest), radius, c_deadzone: margin(m.c_rest), weakest: (w, pct(reach[w])) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aurora::RawGamepad;
    use crate::profiles::{map, PortState};

    fn press(p: &Profile, b: &[NativeButton]) -> u16 {
        let g = RawGamepad { family: Family::XInput, buttons: b.iter().copied().collect(), ..Default::default() };
        map(p, &g, &mut PortState::default()).button
    }

    #[test]
    fn the_default_pad_layout_reads_back() {
        let lay = pad_layout(&Profile::builtin(Family::XInput));
        assert_eq!(lay[0], Some(NativeButton::South));
        assert_eq!(lay[4], Some(NativeButton::RightShoulder));
        assert_eq!((lay[5], lay[6]), (Some(NativeButton::LeftTrigger2), Some(NativeButton::RightTrigger2)), "L / R are the triggers");
        assert_eq!(lay[11], Some(NativeButton::DpadRight));
    }

    #[test]
    fn binding_a_used_button_swaps() {
        let mut p = Profile::builtin(Family::XInput);
        // A on East: B takes South
        bind_pad(&mut p, 0, Some(NativeButton::East));
        assert_eq!(press(&p, &[NativeButton::East]), PAD_BUTTON_A);
        assert_eq!(press(&p, &[NativeButton::South]), PAD_BUTTON_B);
        // Z on LB: RB, Z's old button, is free (Z had no other) and presses nothing
        bind_pad(&mut p, 4, Some(NativeButton::LeftShoulder));
        assert_eq!(press(&p, &[NativeButton::LeftShoulder]), PAD_TRIGGER_Z);
        assert_eq!(press(&p, &[NativeButton::RightShoulder]), 0);
        // unbinding Start
        bind_pad(&mut p, 7, None);
        assert_eq!(press(&p, &[NativeButton::Start]), 0);
        // the layout reads back what was bound
        let lay = pad_layout(&p);
        assert_eq!((lay[0], lay[1], lay[4], lay[7]), (Some(NativeButton::East), Some(NativeButton::South), Some(NativeButton::LeftShoulder), None));
    }

    #[test]
    fn a_trigger_bound_elsewhere_stops_pressing_l() {
        let mut p = Profile::builtin(Family::XInput);
        bind_pad(&mut p, 4, Some(NativeButton::LeftTrigger2));
        let g = RawGamepad { family: Family::XInput, buttons: [NativeButton::LeftTrigger2].into_iter().collect(), trigger_l: 32767, ..Default::default() };
        let s = map(&p, &g, &mut PortState::default());
        assert_eq!(s.button, PAD_TRIGGER_Z, "the trigger is Z now: no digital L");
        assert_eq!(s.triggerLeft, 0, "and no L travel");
        // an untouched profile keeps the analog trigger
        let s = map(&Profile::builtin(Family::XInput), &g, &mut PortState::default());
        assert!(s.button & PAD_TRIGGER_L != 0 && s.triggerLeft == 255);
        // L and R swapped: the left trigger's travel is R's, pressed at the threshold only
        let mut p = Profile::builtin(Family::XInput);
        bind_pad(&mut p, 5, Some(NativeButton::RightTrigger2));
        assert_eq!(pad_layout(&p)[6], Some(NativeButton::LeftTrigger2));
        let mut g = RawGamepad { family: Family::XInput, buttons: [NativeButton::LeftTrigger2].into_iter().collect(), trigger_l: 16000, ..Default::default() };
        let s = map(&p, &g, &mut PortState::default());
        assert_eq!((s.button, s.triggerLeft, s.triggerRight), (0, 0, 125), "light press: R travel, no click yet");
        g.trigger_l = 32767;
        let s = map(&p, &g, &mut PortState::default());
        assert_eq!((s.button, s.triggerRight), (PAD_TRIGGER_R, 255));
    }

    #[test]
    fn keyboard_layout_round_trips_through_the_launcher_table() {
        let kb = KeyboardBindings::preset_default();
        let mut lay = key_layout(&kb);
        assert_eq!(lay[0], Some(KeyCode::Space));
        assert_eq!(lay[19], Some(KeyCode::KeyD), "stick right");
        assert_eq!(lay[12], Some(KeyCode::KeyI), "C up");
        // X on Space: A takes F
        bind_key(&mut lay, 2, Some(KeyCode::Space));
        assert_eq!((lay[0], lay[2]), (Some(KeyCode::KeyF), Some(KeyCode::Space)));
        let text: String = key_lines(&lay).into_iter().map(|(k, v)| format!("{k} {v}\n")).collect();
        let back = crate::bindings::parse(&text).keyboard.unwrap();
        assert_eq!(key_layout(&back), lay);
    }

    #[test]
    fn guided_recalibration_values() {
        // directions: the right one, far enough
        assert_eq!(direction_sample(0, 0.0, 0.9), Ok(0.9));
        assert_eq!(direction_sample(0, 0.0, 0.3), Err(SampleErr::Further));
        assert_eq!(direction_sample(0, 0.8, 0.1), Err(SampleErr::Direction));
        assert!(direction_sample(1, 0.6, 0.62).is_ok());
        assert_eq!(direction_sample(6, -1.2, 0.0), Ok(1.0), "past the axis range reads as the rim");
        // sectors: up is 0, right a quarter round
        assert_eq!(sector(0.0, 1.0, 16), 0);
        assert_eq!(sector(1.0, 0.0, 16), 4);
        assert_eq!(sector(-0.01, 1.0, 16), 0);
        assert_eq!(sector(-1.0, 0.0, 8), 6);
        assert_eq!(stick_unit(32767, -32767), (1.0, 1.0));
        // a fresh stick: a small deadzone, the full radius
        let mut m = Measured { rest: 0.01, c_rest: 0.0, reach: [1.0; 8], rim: [1.0; RIM_SECTORS] };
        assert_eq!(calibrate(&m), Calibrated { deadzone: 4, radius: 98, c_deadzone: 3, weakest: (0, 100) });
        // a worn one: drift and a short down-left (sector 10) both in the A sample and the rim trace; the radius lets
        // down-left reach a full push
        m.rest = 0.12;
        m.reach[5] = 0.86;
        m.rim[10] = 0.86;
        let c = calibrate(&m);
        assert_eq!((c.deadzone, c.radius, c.weakest), (15, 84, (5, 86)));
        // an A sample taken with a relaxed thumb: the rim trace in that direction wins
        m.reach[2] = 0.6;
        assert_eq!(calibrate(&m).radius, 84);
        // a sector between the directions reads short: it counts
        m.rim[11] = 0.8;
        assert_eq!(calibrate(&m).radius, 78);
        m.rim[11] = 1.0;
        // a sector never traced does not pull the radius down; drift past the choices stops at 30
        m.rim[3] = 0.0;
        m.rest = 0.5;
        assert_eq!((calibrate(&m).deadzone, calibrate(&m).radius), (30, 84));
        assert!(rim_traced(&m.rim));
        m.rim[4] = 0.0;
        m.rim[5] = 0.2;
        assert!(!rim_traced(&m.rim));
        // a stick that barely moves: the radius stops at the page's floor
        m.reach = [0.6; 8];
        assert_eq!(calibrate(&m).radius, 70);
    }

    #[test]
    fn devices_and_choices() {
        for d in DEVICES {
            assert_eq!(Device::from_id(d.id()), Some(d));
        }
        let k = key_choices();
        assert!(k.contains(&KeyCode::KeyA) && k.contains(&KeyCode::Space) && k.contains(&KeyCode::ArrowUp));
        assert!(!k.contains(&KeyCode::F1) && !k.contains(&KeyCode::Escape));
        assert_eq!(source_label(Family::Ds4, NativeButton::South), "Cross");
        assert_eq!(source_label(Family::SwitchPro, NativeButton::East), "A");
        assert_eq!(threshold_pcts()[0], 0);
    }
}
