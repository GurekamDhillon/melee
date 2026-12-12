//! gilrs gamepads -> [`RawGamepad`] in SDL conventions, assigned to ports in connection order
//! (Aurora assigns by SDL player index, which SDL hands out in connection order too), except that a port may prefer
//! a controller by name (the settings overlay's CONTROLS page, [`assign_ports`]).
use crate::aurora::{NativeButton, RawGamepad};
use crate::pad::PAD_CHANMAX;
use crate::plog;
use gilrs::ff::{BaseEffect, BaseEffectType, Effect, EffectBuilder, Replay, Ticks};
use gilrs::{Axis, Button, GamepadId, Gilrs};

pub struct Gamepads {
    gilrs: Option<Gilrs>,
    ports: [Option<GamepadId>; PAD_CHANMAX],
    /// The force-feedback effect playing on each port (dropping one stops it).
    motors: [Option<Effect>; PAD_CHANMAX],
    /// Per port: the name of the controller that should play there (None: connection order).
    prefs: [Option<String>; PAD_CHANMAX],
}

/// Which connected pad sits on which port. `connected` is every pad (id, name) in gilrs' order, `current` the ports
/// now. A port that prefers a name takes the first such pad (the one already there first); every other pad keeps its
/// port when it is free, else takes the first free port, in connection order. No preferences: connection order, as
/// before (a pad keeps its port until it is unplugged). `claim` false (a pad plugged in, maybe mid-match): a preferred
/// port is taken only while nobody plays on it, so nobody is moved; true (the player changed a Port row) moves pads.
pub fn assign_ports<I: Copy + PartialEq>(prefs: &[Option<String>; PAD_CHANMAX], current: &[Option<I>; PAD_CHANMAX], connected: &[(I, String)], claim: bool) -> [Option<I>; PAD_CHANMAX] {
    let mut out: [Option<I>; PAD_CHANMAX] = [None; PAD_CHANMAX];
    let named = |id: I, n: &str| connected.iter().any(|c| c.0 == id && c.1 == n);
    let alive = |id: I| connected.iter().any(|c| c.0 == id);
    let seated = |id: I| current.contains(&Some(id));
    for p in 0..PAD_CHANMAX {
        let Some(n) = prefs[p].as_deref() else { continue };
        if !claim && current[p].is_some_and(|id| alive(id) && !named(id, n)) {
            continue;
        }
        let here = current[p].filter(|&id| named(id, n));
        let pick = here.or_else(|| connected.iter().find(|c| c.1 == n && !out.contains(&Some(c.0)) && (claim || !seated(c.0)) && !(0..PAD_CHANMAX).any(|q| q != p && prefs[q].as_deref() == Some(n) && current[q] == Some(c.0))).map(|c| c.0));
        if let Some(id) = pick.filter(|id| !out.contains(&Some(*id))) {
            out[p] = Some(id);
        }
    }
    for p in 0..PAD_CHANMAX {
        if let Some(id) = current[p] {
            if out[p].is_none() && !out.contains(&Some(id)) && connected.iter().any(|c| c.0 == id) {
                out[p] = Some(id);
            }
        }
    }
    for c in connected {
        if !out.contains(&Some(c.0)) {
            if let Some(p) = out.iter().position(|x| x.is_none()) {
                out[p] = Some(c.0);
            }
        }
    }
    out
}

/// The GameCube rumble motor is on or off; this is the same on a gamepad: both motors, the heavy one stronger.
const RUMBLE_STRONG: u16 = 42_000;
const RUMBLE_WEAK: u16 = 24_000;
/// A rumble the game never stops (a crash, a quit mid-rumble) ends by itself after this.
const RUMBLE_MAX_MS: u32 = 10_000;

/// gilrs axis value (-1..1, +Y up) -> SDL Sint16.
fn to_sdl(v: f32) -> i16 {
    (v * 32767.0).round().clamp(-32768.0, 32767.0) as i16
}

/// A raw controller's buttons and hat as his `hid<n>` mask reads them. Button N+1 is bit N: the WGI backend numbers
/// its raw buttons from 0 (kind 0 in the code's high half); elsewhere the n-th button the device has. The hat is a
/// switch (kind 2) as two axes, x then y, where gilrs gives WGI's y as down-positive. Not tried on a box.
pub fn hid_mask(state: &gilrs::ev::state::GamepadState) -> u32 {
    let mut m = 0u32;
    for (n, (code, d)) in state.buttons().enumerate() {
        if !d.is_pressed() {
            continue;
        }
        let c = code.into_u32();
        let idx = if cfg!(windows) {
            if c >> 16 != 0 {
                continue;
            }
            c as usize
        } else {
            n
        };
        if idx < 28 {
            m |= 1 << idx;
        }
    }
    let (mut hx, mut hy) = (0.0f32, 0.0f32);
    for (code, a) in state.axes() {
        let c = code.into_u32();
        if cfg!(windows) && c >> 16 == 2 && c & 0xFFFF < 2 {
            if c & 1 == 0 {
                hx = a.value();
            } else {
                hy = a.value();
            }
        }
    }
    m | hat_bits(hx, hy)
}

/// The hat switch from its two axes (-1..1; y negative is Up).
pub fn hat_bits(x: f32, y: f32) -> u32 {
    use crate::bindings::{HID_HAT_DOWN, HID_HAT_LEFT, HID_HAT_RIGHT, HID_HAT_UP};
    let mut m = 0;
    if y < -0.5 {
        m |= HID_HAT_UP;
    }
    if y > 0.5 {
        m |= HID_HAT_DOWN;
    }
    if x < -0.5 {
        m |= HID_HAT_LEFT;
    }
    if x > 0.5 {
        m |= HID_HAT_RIGHT;
    }
    m
}

impl Gamepads {
    pub fn new() -> Self {
        let gilrs = match Gilrs::new() {
            Ok(g) => Some(g),
            Err(gilrs::Error::NotImplemented(g)) => {
                plog!("gw: input: gilrs has no backend on this platform");
                Some(g)
            }
            Err(e) => {
                plog!("gw: input: gilrs failed to start: {e}");
                None
            }
        };
        let mut me = Self { gilrs, ports: [None; PAD_CHANMAX], motors: Default::default(), prefs: Default::default() };
        me.reassign(true);
        me
    }

    /// No gamepads at all (headless).
    pub fn none() -> Self {
        Self { gilrs: None, ports: [None; PAD_CHANMAX], motors: Default::default(), prefs: Default::default() }
    }

    /// The ports' preferred controllers (by name); the pads move at once.
    pub fn set_prefs(&mut self, prefs: [Option<String>; PAD_CHANMAX]) {
        if self.prefs != prefs {
            self.prefs = prefs;
            self.reassign(true);
        }
    }

    /// Each port's controller name (None: no gamepad there).
    pub fn names(&self) -> [Option<String>; PAD_CHANMAX] {
        let Some(g) = self.gilrs.as_ref() else { return Default::default() };
        std::array::from_fn(|i| self.ports[i].and_then(|id| g.connected_gamepad(id)).map(|gp| gp.name().to_string()))
    }

    /// Every connected controller's name, in connection order.
    pub fn connected_names(&self) -> Vec<String> {
        self.gilrs.as_ref().map_or_else(Vec::new, |g| g.gamepads().map(|(_, gp)| gp.name().to_string()).collect())
    }

    /// `claim`: see [`assign_ports`].
    fn reassign(&mut self, claim: bool) {
        let Some(g) = self.gilrs.as_ref() else { return };
        for p in self.ports.iter() {
            if let Some(id) = *p {
                if g.connected_gamepad(id).is_none() {
                    plog!("gw: input: gamepad {id} disconnected");
                }
            }
        }
        let connected: Vec<(GamepadId, String)> = g.gamepads().map(|(id, gp)| (id, gp.name().to_string())).collect();
        let new = assign_ports(&self.prefs, &self.ports, &connected, claim);
        for port in 0..PAD_CHANMAX {
            if new[port] == self.ports[port] {
                continue;
            }
            // a pad that left this port takes its rumble with it
            self.motors[port] = None;
            if let Some(gp) = new[port].and_then(|id| g.connected_gamepad(id)) {
                plog!(
                    "gw: input: gamepad \"{}\" ({}) -> port {}",
                    gp.name(),
                    crate::profiles::Family::detect(gp.vendor_id(), gp.product_id(), gp.name()).name(),
                    port + 1
                );
            }
        }
        self.ports = new;
    }

    /// Start (`on`) or stop the rumble of the pad on `port`. False when there is no such pad or it has no force
    /// feedback. Output only: nothing here is read back by the game.
    pub fn set_rumble(&mut self, port: usize, on: bool) -> bool {
        if port >= PAD_CHANMAX {
            return false;
        }
        if !on {
            // dropping the effect stops it
            return self.motors[port].take().is_some();
        }
        if self.motors[port].is_some() {
            return true;
        }
        let (Some(g), Some(id)) = (self.gilrs.as_mut(), self.ports[port]) else { return false };
        if !g.connected_gamepad(id).is_some_and(|gp| gp.is_ff_supported()) {
            return false;
        }
        let play_for = Replay { play_for: Ticks::from_ms(RUMBLE_MAX_MS), ..Default::default() };
        let built = EffectBuilder::new()
            .add_effect(BaseEffect { kind: BaseEffectType::Strong { magnitude: RUMBLE_STRONG }, scheduling: play_for, ..Default::default() })
            .add_effect(BaseEffect { kind: BaseEffectType::Weak { magnitude: RUMBLE_WEAK }, scheduling: play_for, ..Default::default() })
            .gamepads(&[id])
            .finish(g);
        match built {
            Ok(e) => {
                if let Err(err) = e.play() {
                    plog!("gw: input: rumble on port {} failed to start: {err}", port + 1);
                    return false;
                }
                self.motors[port] = Some(e);
                true
            }
            Err(err) => {
                plog!("gw: input: rumble on port {} not available: {err}", port + 1);
                false
            }
        }
    }

    /// Drain events (keeps gilrs' cached state current) and return each port's raw state.
    pub fn poll(&mut self) -> [Option<RawGamepad>; PAD_CHANMAX] {
        let mut changed = false;
        if let Some(g) = self.gilrs.as_mut() {
            while let Some(ev) = g.next_event() {
                if matches!(ev.event, gilrs::EventType::Connected | gilrs::EventType::Disconnected) {
                    changed = true;
                }
            }
        }
        if changed {
            self.reassign(false);
        }
        let mut out: [Option<RawGamepad>; PAD_CHANMAX] = Default::default();
        let Some(g) = self.gilrs.as_ref() else { return out };
        for (i, id) in self.ports.iter().enumerate() {
            let Some(gp) = id.and_then(|id| g.connected_gamepad(id)) else { continue };
            let mut r = RawGamepad::default();
            const MAP: [(Button, NativeButton); 19] = [
                (Button::South, NativeButton::South),
                (Button::East, NativeButton::East),
                (Button::West, NativeButton::West),
                (Button::North, NativeButton::North),
                (Button::Start, NativeButton::Start),
                (Button::Select, NativeButton::Back),
                (Button::Mode, NativeButton::Guide),
                (Button::LeftTrigger, NativeButton::LeftShoulder),
                (Button::RightTrigger, NativeButton::RightShoulder),
                (Button::LeftThumb, NativeButton::LeftStick),
                (Button::RightThumb, NativeButton::RightStick),
                (Button::DPadUp, NativeButton::DpadUp),
                (Button::DPadDown, NativeButton::DpadDown),
                (Button::DPadLeft, NativeButton::DpadLeft),
                (Button::DPadRight, NativeButton::DpadRight),
                (Button::LeftTrigger2, NativeButton::LeftTrigger2),
                (Button::RightTrigger2, NativeButton::RightTrigger2),
                (Button::C, NativeButton::C),
                (Button::Z, NativeButton::Z),
            ];
            for (b, nb) in MAP {
                if gp.is_pressed(b) {
                    r.buttons.insert(nb);
                }
            }
            r.left_x = to_sdl(gp.value(Axis::LeftStickX));
            r.left_y = to_sdl(-gp.value(Axis::LeftStickY));
            r.right_x = to_sdl(gp.value(Axis::RightStickX));
            r.right_y = to_sdl(-gp.value(Axis::RightStickY));
            let t = |b: Button| gp.button_data(b).map(|d| d.value()).unwrap_or(0.0);
            r.trigger_l = to_sdl(t(Button::LeftTrigger2).max(0.0));
            r.trigger_r = to_sdl(t(Button::RightTrigger2).max(0.0));
            r.has_rumble = gp.is_ff_supported();
            r.name = gp.name().to_string();
            r.family = crate::profiles::Family::detect(gp.vendor_id(), gp.product_id(), gp.name());
            // his "HID Pad": a generic / box device that is a raw controller, not an XInput-layout gamepad
            if matches!(r.family, crate::profiles::Family::Generic | crate::profiles::Family::Box) && gp.mapping_source() != gilrs::MappingSource::Driver {
                r.hid_raw = true;
                r.hid_buttons = hid_mask(gp.state());
            }
            out[i] = Some(r);
        }
        out
    }
}

impl Default for Gamepads {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::assign_ports;

    fn pads(v: &[(u32, &str)]) -> Vec<(u32, String)> {
        v.iter().map(|(i, n)| (*i, n.to_string())).collect()
    }

    #[test]
    fn no_preferences_is_connection_order_and_ports_stick() {
        let none = Default::default();
        let c = pads(&[(1, "Xbox"), (2, "DS4")]);
        assert_eq!(assign_ports(&none, &[None; 4], &c, false), [Some(1), Some(2), None, None]);
        // pad 1 unplugged: pad 2 keeps port 2; a new pad takes the first free port
        let c = pads(&[(2, "DS4"), (3, "Pro")]);
        assert_eq!(assign_ports(&none, &[Some(1), Some(2), None, None], &c, false), [Some(3), Some(2), None, None]);
    }

    #[test]
    fn a_preferred_name_takes_its_port() {
        let mut prefs: [Option<String>; 4] = Default::default();
        prefs[0] = Some("DS4".into());
        let c = pads(&[(1, "Xbox"), (2, "DS4")]);
        // the pads swap: the DS4 to port 1, the Xbox pad to the first free port
        assert_eq!(assign_ports(&prefs, &[Some(1), Some(2), None, None], &c, true), [Some(2), Some(1), None, None]);
        // plugged in mid-match (no claim): nobody is moved off a port they play on
        assert_eq!(assign_ports(&prefs, &[Some(1), None, None, None], &c, false), [Some(1), Some(2), None, None]);
        // the preferred port free: the DS4 takes it on its own
        assert_eq!(assign_ports(&prefs, &[None, Some(1), None, None], &c, false), [Some(2), Some(1), None, None]);
        // a preference whose controller is away leaves the port to the others
        let c = pads(&[(1, "Xbox")]);
        assert_eq!(assign_ports(&prefs, &[None; 4], &c, false), [Some(1), None, None, None]);
        // two of the same name: the one already on the port stays
        prefs[2] = Some("Xbox".into());
        let c = pads(&[(1, "Xbox"), (5, "Xbox")]);
        assert_eq!(assign_ports(&prefs, &[Some(1), None, Some(5), None], &c, false), [Some(1), None, Some(5), None]);
    }
}
