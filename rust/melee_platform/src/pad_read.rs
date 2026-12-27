//! `PADRead` as the game sees it: port of `gw_PADRead_profile_body` (`pc/platform/shim_pad.c`).
//!
//! Order, as in the C:
//!  1. the Aurora layer ([`aurora::aurora_read`]: keyboard bindings + gilrs gamepads);
//!  2. input mode NONE, or the adapter suspended (window in the background): every port reads
//!     disconnected;
//!  3. F9 (focused, adapter present) -> adapter recalibration on the next poll;
//!  4. the raw GameCube adapter: a port with a controller in the adapter replaces the gamepad's;
//!  5. input mode NONE: port 0 is a controller at rest;
//!  6. the txt pad script overrides the channels it drives;
//!  7. the L+R+Y+X+Start release combo, which calls `PADRecalibrate(0xF0000000)`: in the C
//!     that is Aurora's no-op `PADRecalibrate` (it does NOT reach the adapter), kept as such.
//!
//! Not ported (C features layered on top, no effect on PADStatus unless configured): local
//! control remapping (`ctl_poll`, gw_controls_runtime.inc), the per-port stick dead-zone setting,
//! Lua/live/bot pads, mirroring, menu button masks, diagnostics/overlay mirrors, profiling.
//! The C's `button` byte swap (game memory is big-endian) has no counterpart: native order.
use crate::adapter::Adapter;
use crate::aurora::{self, DeadZones, KeyboardBindings, RawGamepad};
use crate::gamepads::Gamepads;
use crate::pad::*;
use crate::plog;
use crate::script::PadScript;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use winit::keyboard::KeyCode;

/// `GW_INPUT_GC` / `GW_INPUT_NONE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputMode {
    /// Every controller (the default).
    Devices,
    /// No devices (turbo / headless / `MELEE_INPUT=none`): port 0 is a controller at rest.
    None,
}

/// Where a port's value came from (`GW_SRC_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    None,
    Adapter,
    Gamepad,
    Idle,
    Script,
}

/// L R Y X Start (`GW_PAD_RESET_COMBO`).
pub const GW_PAD_RESET_COMBO: u16 = PAD_TRIGGER_L | PAD_TRIGGER_R | PAD_BUTTON_Y | PAD_BUTTON_X | PAD_BUTTON_START;

/// Where the gamepad layer's raw states come from.
pub enum GamepadSource {
    Gilrs(Gamepads),
    /// Fixed raw states (tests).
    Fixed([Option<RawGamepad>; PAD_CHANMAX]),
}

pub struct PadSystem {
    pub mode: InputMode,
    pub adapter: Option<Adapter>,
    pub gamepads: GamepadSource,
    pub keyboard: [KeyboardBindings; PAD_CHANMAX],
    pub keys_down: HashSet<KeyCode>,
    pub dead_zones: DeadZones,
    /// Remapped gilrs pads / adapter controllers per port (`bindings`, the launcher's tables); None = default.
    pub pad_maps: [crate::bindings::PortMaps; PAD_CHANMAX],
    pub gc_maps: [Option<crate::bindings::PadMap>; PAD_CHANMAX],
    /// The keyboard's box mode / stick modifier keys (port 1) and the stick modifier's push, percent (`bindings`).
    pub keyboard_extra: Option<crate::bindings::KeyboardExtra>,
    pub stick_mod_pct: u8,
    /// Box-mode (SOCD) history per port's HID pad and for the keyboard.
    bind_state: [crate::profiles::PortState; PAD_CHANMAX],
    kb_state: crate::profiles::PortState,
    /// The launcher's Rumble switch (`rumble 0` in port-settings.ini turns the motors off); on by default.
    pub rumble: bool,
    /// Which ports may rumble (`MELEE_RUMBLE_PORTS`, the launcher's Rumble switch is `rumble` above); all by default.
    pub rumble_ports: [bool; PAD_CHANMAX],
    rumble_logged: u8,
    /// Controller profiles (profiles.rs: `--controllers`, `controllers.ini`); None = Aurora default.
    pub profiles: Option<crate::profiles::ProfileSet>,
    profile_state: [crate::profiles::PortState; PAD_CHANMAX],
    /// Keep the adapter read while the window is in the background (`backgroundinput 1`).
    pub background_input: bool,
    pub script: Option<PadScript>,
    /// `MELEE_PAD_SCRIPT2` (other ports than the first script; test runs only).
    pub script2: Option<PadScript>,
    /// A test-only pad program applied after the pad scripts (the melee crate's MELEE_PAD_BOT, pad_bot.rs): it reads
    /// the match and writes the channels it drives (the returned mask). None in every player run; only in a `pad-bot`
    /// build.
    #[cfg(feature = "pad-bot")]
    pub bot: Option<Box<dyn FnMut(&mut [PADStatus; PAD_CHANMAX]) -> u32>>,
    /// gd-ui-v1 keyboard capture (GAP-14): Some while a UI mod holds a KEYBOARD capture. Key events then go here
    /// (`kind << 24 | value`, see melee_modhost::ui::KEY_*) instead of to the pads. None: the keys drive the pads.
    pub ui_keys: Option<Vec<u32>>,
    pub focused: bool,
    pub sources: [Source; PAD_CHANMAX],
    /// Per port: the controller that should play there, by name (the settings overlay's CONTROLS page); None:
    /// connection order. Set through [`PadSystem::set_port_prefs`].
    pub port_prefs: [Option<String>; PAD_CHANMAX],
    /// The gamepads' raw states of the last read (the CONTROLS page's press-to-bind).
    pub last_raw: [Option<RawGamepad>; PAD_CHANMAX],
    /// The last key pressed while a UI held the keyboard ([`PadSystem::ui_keys`]; the press-to-bind).
    pub ui_key_pressed: Option<KeyCode>,
    /// The mapping tables the early-input samplers read: a new copy after each CONTROLS change.
    controls: Arc<Mutex<(u32, SamplerTables)>>,
    /// What the game thread's UIs masked this tick, per port (see [`UiMask`]); the samplers share it.
    pub ui_mask: UiMask,
    ignore_adapter: bool,
    f9_was_down: bool,
    reset_armed: bool,
    /// Times the reset combo fired (`PADRecalibrate` calls).
    pub reset_combo_fired: u32,
    /// The keys held and the focus, for a [`PadSampler`] on another thread.
    shared_keys: Arc<Mutex<(HashSet<KeyCode>, bool)>>,
}

/// The mapping a [`PadSampler`] applies: a copy of the [`PadSystem`]'s, renewed when the CONTROLS page changes it.
#[derive(Clone, Default)]
struct SamplerTables {
    keyboard: [KeyboardBindings; PAD_CHANMAX],
    pad_maps: [crate::bindings::PortMaps; PAD_CHANMAX],
    gc_maps: [Option<crate::bindings::PadMap>; PAD_CHANMAX],
    keyboard_extra: Option<crate::bindings::KeyboardExtra>,
    stick_mod_pct: u8,
    profiles: Option<crate::profiles::ProfileSet>,
    port_prefs: [Option<String>; PAD_CHANMAX],
}

/// What the game thread's UIs (the settings overlay, a melee:// link prompt) took from each port this tick, for the
/// readers off the game thread ([`PadSystem::ui_mask`], shared with every [`PadSampler`]): the low 16 bits are the
/// buttons it lost (a menu's port, or buttons held from a close until released), [`MASK_ANALOG`] its sticks, triggers
/// and analog A / B too ([`MASK_KEEP_X`]: the main stick's X passed through, a gd-ui `pass`); [`MASK_FULL`] = neutral. The game thread
/// stores every port each tick (0: nothing masked); the early-input sampler applies it, so its hints carry what the
/// confirmed input will carry and never a menu's presses or a stick moved in a menu. A heap block, not a static: a
/// rollback load rewinds the executable's statics, and this must keep the game thread's latest value.
pub type UiMask = Arc<[AtomicU32; PAD_CHANMAX]>;
/// [`UiMask`]: the analog values zeroed too.
pub const MASK_ANALOG: u32 = 1 << 16;
/// [`UiMask`] with [`MASK_ANALOG`]: but the main stick's X kept.
pub const MASK_KEEP_X: u32 = 1 << 17;
/// [`UiMask`]: the whole pad neutral (connection state kept).
pub const MASK_FULL: u32 = MASK_ANALOG | 0xFFFF;
/// [`UiMask`]: a UI may take this port at its next read (the settings overlay opened from the keyboard, before a pad
/// moved in it): the pad reaches the game as read now, but no early-input hint is sent for it ([`PadSampler::hint_ok`]).
pub const MASK_PENDING: u32 = 1 << 18;

/// Apply a [`UiMask`] value to one port's pad. Masks combine with `|`, except that [`MASK_KEEP_X`] only holds where no
/// other mask took the stick: combine with [`merge_mask`].
pub fn apply_mask(p: &mut PADStatus, m: u32) {
    p.button &= !(m as u16);
    if m & MASK_ANALOG != 0 {
        let x = p.stickX;
        let (button, err) = (p.button, p.err);
        *p = PADStatus::zeroed();
        p.button = button;
        p.err = err;
        if m & MASK_KEEP_X != 0 {
            p.stickX = x;
        }
    }
}

/// Two [`UiMask`] values as one: buttons and analog taken by either; the stick's X kept only if both keep it (or the
/// one that zeroes the analog keeps it).
pub fn merge_mask(a: u32, b: u32) -> u32 {
    let keep = |m: u32| m & MASK_ANALOG == 0 || m & MASK_KEEP_X != 0;
    let m = (a | b) & !MASK_KEEP_X;
    if m & MASK_ANALOG != 0 && keep(a) && keep(b) { m | MASK_KEEP_X } else { m }
}

/// The controllers read off the game thread (early inputs' sampler, rust/melee/src/np_early.rs): the same pipeline as
/// [`PadSystem::read`] (keyboard, gamepads with their maps, the adapter) without the pad script, the reset combo or
/// the F9 recalibration. Its gamepad layer is its own gilrs instance, opened on first read (on the reading thread).
pub struct PadSampler {
    mode: InputMode,
    adapter: Option<crate::adapter::AdapterPeek>,
    ignore_adapter: bool,
    gamepads: Option<Gamepads>,
    use_gilrs: bool,
    keyboard: [KeyboardBindings; PAD_CHANMAX],
    dead_zones: DeadZones,
    pad_maps: [crate::bindings::PortMaps; PAD_CHANMAX],
    gc_maps: [Option<crate::bindings::PadMap>; PAD_CHANMAX],
    keyboard_extra: Option<crate::bindings::KeyboardExtra>,
    stick_mod_pct: u8,
    bind_state: [crate::profiles::PortState; PAD_CHANMAX],
    kb_state: crate::profiles::PortState,
    profiles: Option<crate::profiles::ProfileSet>,
    profile_state: [crate::profiles::PortState; PAD_CHANMAX],
    keys: Arc<Mutex<(HashSet<KeyCode>, bool)>>,
    port_prefs: [Option<String>; PAD_CHANMAX],
    controls: Arc<Mutex<(u32, SamplerTables)>>,
    controls_seen: u32,
    ui_mask: UiMask,
    /// The mask values the last `read` applied (one load per port per read).
    read_mask: [u32; PAD_CHANMAX],
}

impl PadSampler {
    /// Whether an early-input hint may be sent for `port` from the last `read`: no UI was about to take the port when
    /// it was read ([`MASK_PENDING`]), and the game thread's mask has not changed since (a UI that took the port after
    /// the read, e.g. a menu opened or a pad that became its owner: the bytes read are not what the game will get).
    /// Call it right before sending.
    pub fn hint_ok(&self, port: usize) -> bool {
        let m = self.read_mask[port];
        m & MASK_PENDING == 0 && self.ui_mask[port].load(Ordering::Acquire) == m
    }

    pub fn read(&mut self, st: &mut [PADStatus; PAD_CHANMAX]) {
        // the CONTROLS page changed the mapping: take the new tables (a counter compare, a copy only on a change)
        if let Ok(c) = self.controls.try_lock() {
            if c.0 != self.controls_seen {
                self.controls_seen = c.0;
                let t = c.1.clone();
                drop(c);
                self.keyboard = t.keyboard;
                self.pad_maps = t.pad_maps;
                self.gc_maps = t.gc_maps;
                self.keyboard_extra = t.keyboard_extra;
                self.stick_mod_pct = t.stick_mod_pct;
                self.profiles = t.profiles;
                self.port_prefs = t.port_prefs;
                if let Some(g) = self.gamepads.as_mut() {
                    g.set_prefs(self.port_prefs.clone());
                }
            }
        }
        let pads = if self.use_gilrs {
            let prefs = &self.port_prefs;
            self.gamepads
                .get_or_insert_with(|| {
                    let mut g = Gamepads::new();
                    g.set_prefs(prefs.clone());
                    g
                })
                .poll()
        } else {
            Default::default()
        };
        let keys = {
            let k = self.keys.lock().unwrap();
            if k.1 { k.0.clone() } else { HashSet::new() }
        };
        aurora::aurora_read(st, &keys, &self.keyboard, &pads, &self.dead_zones);
        for i in 0..PAD_CHANMAX {
            if let Some(p) = pads[i].as_ref() {
                self.pad_maps[i].apply(p, &mut self.bind_state[i], self.stick_mod_pct, &mut st[i]);
            }
        }
        if let (Some(e), true) = (self.keyboard_extra.as_ref(), st[0].err == 0) {
            crate::bindings::apply_keyboard(e, &keys, &mut self.kb_state, &mut st[0]);
        }
        if let Some(set) = self.profiles.as_ref() {
            set.apply(&pads, &mut self.profile_state, st);
        }
        if self.mode == InputMode::None {
            for s in st.iter_mut() {
                *s = pad_disconnected();
            }
        }
        if !self.ignore_adapter {
            if let Some(a) = self.adapter.as_mut() {
                let mut adp = [pad_disconnected(); PAD_CHANMAX];
                a.read(&mut adp);
                for i in 0..PAD_CHANMAX {
                    if adp[i].err == 0 {
                        if let Some(m) = self.gc_maps[i].as_ref() {
                            crate::bindings::apply_gc(m, self.stick_mod_pct, &mut adp[i]);
                        }
                        st[i] = adp[i];
                    }
                }
            }
        }
        if self.mode == InputMode::None {
            st[0] = pad_zero();
        }
        // what the game thread's UIs mask this tick (the overlay's port, a link prompt): never sent as a hint
        for i in 0..PAD_CHANMAX {
            let m = self.ui_mask[i].load(Ordering::Acquire);
            self.read_mask[i] = m;
            if m != 0 && st[i].err == 0 {
                apply_mask(&mut st[i], m);
            }
        }
    }
}

impl PadSystem {
    /// Interactive: gilrs + the system adapter (unless forbidden by env) + script from env.
    /// `MELEE_INPUT=n*` or `k*` (without '+') selects mode NONE, as in the C.
    pub fn interactive() -> Self {
        let v = std::env::var("MELEE_INPUT").unwrap_or_default();
        let none = matches!(v.bytes().next(), Some(b'n' | b'N')) || (matches!(v.bytes().next(), Some(b'k' | b'K')) && !v.contains('+'));
        let mode = if none { InputMode::None } else { InputMode::Devices };
        let mut adapter = None;
        if mode == InputMode::Devices && !crate::adapter::forbidden() {
            let mut a = Adapter::new_system();
            a.init();
            a.start_hotplug();
            adapter = Some(a);
        }
        plog!(
            "gw: input: {}",
            if mode == InputMode::Devices { "every controller; the keyboard is hotkeys only unless bound" } else { "no devices: port 1 is a controller at rest" }
        );
        Self::build(mode, adapter, GamepadSource::Gilrs(Gamepads::new()), PadScript::from_env())
    }

    /// Headless (the C's turbo): no devices, port 0 at rest, plus the env pad script if any.
    pub fn headless() -> Self {
        Self::build(InputMode::None, None, GamepadSource::Fixed(Default::default()), PadScript::from_env())
    }

    pub fn build(mode: InputMode, adapter: Option<Adapter>, gamepads: GamepadSource, script: Option<PadScript>) -> Self {
        let ignore_adapter = crate::adapter::forbidden() || mode == InputMode::None;
        Self {
            mode,
            adapter,
            gamepads,
            keyboard: Default::default(),
            keys_down: HashSet::new(),
            dead_zones: DeadZones::default(),
            pad_maps: Default::default(),
            gc_maps: Default::default(),
            keyboard_extra: None,
            stick_mod_pct: crate::bindings::STICK_MOD_DEFAULT,
            bind_state: Default::default(),
            kb_state: Default::default(),
            rumble: !matches!(std::env::var("MELEE_RUMBLE").as_deref(), Ok("0" | "off" | "false")),
            rumble_ports: rumble_ports_from(std::env::var("MELEE_RUMBLE_PORTS").ok().as_deref()),
            rumble_logged: 0,
            profiles: None,
            profile_state: Default::default(),
            background_input: false,
            script,
            script2: PadScript::from_env_second(),
            #[cfg(feature = "pad-bot")]
            bot: None,
            ui_keys: None,
            focused: true,
            sources: [Source::None; PAD_CHANMAX],
            port_prefs: Default::default(),
            last_raw: Default::default(),
            ui_key_pressed: None,
            controls: Default::default(),
            ui_mask: Default::default(),
            ignore_adapter,
            f9_was_down: false,
            reset_armed: false,
            reset_combo_fired: 0,
            shared_keys: Arc::new(Mutex::new((HashSet::new(), true))),
        }
    }

    /// Install a new pad script mid-run (a test harness's swap, e.g. a set's next game: retail_flow's PAD_SWAP). The
    /// host reports the scene and procedure cues the script's waits read ([`crate::script::forget_reports`]) only later
    /// in the tick, so they still hold the old script's: forgotten here, the new script waits for fresh ones.
    pub fn swap_script(&mut self, script: Option<PadScript>) {
        crate::script::forget_reports();
        self.script = script;
    }

    /// A reader of the same controllers for another thread (see [`PadSampler`]).
    pub fn sampler(&self) -> PadSampler {
        self.sync_keys();
        PadSampler {
            mode: self.mode,
            adapter: self.adapter.as_ref().map(|a| a.peeker()),
            ignore_adapter: self.ignore_adapter,
            gamepads: None,
            use_gilrs: matches!(self.gamepads, GamepadSource::Gilrs(_)),
            keyboard: self.keyboard.clone(),
            dead_zones: self.dead_zones,
            pad_maps: self.pad_maps.clone(),
            gc_maps: self.gc_maps.clone(),
            keyboard_extra: self.keyboard_extra.clone(),
            stick_mod_pct: self.stick_mod_pct,
            bind_state: Default::default(),
            kb_state: Default::default(),
            profiles: self.profiles.clone(),
            profile_state: Default::default(),
            keys: self.shared_keys.clone(),
            port_prefs: self.port_prefs.clone(),
            controls: self.controls.clone(),
            ui_mask: self.ui_mask.clone(),
            read_mask: [0; PAD_CHANMAX],
            controls_seen: self.controls.lock().map_or(0, |c| c.0),
        }
    }

    /// The CONTROLS page changed the mapping (keyboard, gamepad tables, profiles, port preferences): running
    /// samplers take the new tables at their next read.
    pub fn controls_changed(&self) {
        let t = SamplerTables {
            keyboard: self.keyboard.clone(),
            pad_maps: self.pad_maps.clone(),
            gc_maps: self.gc_maps.clone(),
            keyboard_extra: self.keyboard_extra.clone(),
            stick_mod_pct: self.stick_mod_pct,
            profiles: self.profiles.clone(),
            port_prefs: self.port_prefs.clone(),
        };
        if let Ok(mut c) = self.controls.lock() {
            c.0 = c.0.wrapping_add(1);
            c.1 = t;
        }
    }

    /// The ports' preferred controllers (by name); the gamepads move at once.
    pub fn set_port_prefs(&mut self, prefs: [Option<String>; PAD_CHANMAX]) {
        if let GamepadSource::Gilrs(g) = &mut self.gamepads {
            g.set_prefs(prefs.clone());
        }
        self.port_prefs = prefs;
    }

    /// Each port's gamepad name (not the GC adapter's controllers).
    pub fn pad_names(&self) -> [Option<String>; PAD_CHANMAX] {
        match &self.gamepads {
            GamepadSource::Gilrs(g) => g.names(),
            GamepadSource::Fixed(f) => std::array::from_fn(|i| f[i].as_ref().map(|p| p.name.clone())),
        }
    }

    /// Every connected gamepad's name, in connection order.
    pub fn connected_pad_names(&self) -> Vec<String> {
        match &self.gamepads {
            GamepadSource::Gilrs(g) => g.connected_names(),
            GamepadSource::Fixed(f) => f.iter().flatten().map(|p| p.name.clone()).collect(),
        }
    }

    /// Each port's gamepad family, from the last read.
    pub fn pad_families(&self) -> [Option<crate::profiles::Family>; PAD_CHANMAX] {
        std::array::from_fn(|i| self.last_raw[i].as_ref().map(|p| p.family))
    }

    /// The Rumble switch: off stops every motor at once.
    pub fn set_rumble_enabled(&mut self, on: bool) {
        self.rumble = on;
        if !on {
            for ch in 0..PAD_CHANMAX {
                self.control_motor(ch, PAD_MOTOR_STOP, false);
            }
        }
        plog!("gw: rumble: {}", if on { "on" } else { "off" });
    }

    /// The GC adapter's recalibration (as F9). False: no adapter open.
    pub fn recalibrate_adapter(&self) -> bool {
        match self.adapter.as_ref().filter(|a| a.present()) {
            Some(a) => {
                a.recalibrate();
                true
            }
            None => false,
        }
    }

    pub fn adapter_present(&self) -> bool {
        !self.ignore_adapter && self.adapter.as_ref().is_some_and(|a| a.present())
    }

    /// The GC adapter's measured polling rate (adapter::RateMeter), None without one.
    pub fn adapter_poll_hz(&mut self) -> Option<f32> {
        if self.ignore_adapter {
            return None;
        }
        self.adapter.as_mut().and_then(|a| a.poll_hz())
    }

    fn sync_keys(&self) {
        if let Ok(mut k) = self.shared_keys.lock() {
            k.0 = self.keys_down.clone();
            k.1 = self.focused;
        }
    }

    /// Force the adapter layer on/off regardless of env (tests).
    pub fn set_ignore_adapter(&mut self, v: bool) {
        self.ignore_adapter = v;
    }

    /// Window focus change. The C acts on a loss after 100 ms; here the caller debounces.
    pub fn set_focus(&mut self, focused: bool) {
        self.focused = focused;
        self.sync_keys();
        if let Some(a) = self.adapter.as_ref() {
            a.set_focused(focused || self.background_input);
            if focused || self.background_input { a.resume() } else { a.suspend(); }
        }
    }

    /// The key drives a pad (a port's keyboard binding or the box-mode extras).
    pub fn key_bound(&self, key: KeyCode) -> bool {
        self.keyboard.iter().any(|b| b.buttons.iter().any(|x| x.0 == key) || b.axes.iter().any(|x| x.0 == key))
            || self.keyboard_extra.as_ref().is_some_and(|e| e.keys.iter().any(|x| *x == Some(key)))
    }

    /// A UI takes the keyboard ([`PadSystem::ui_keys`]) or gives it back. Taking it lets go of every key the pads hold but
    /// `keep`: a key held before never keeps driving the keyboard's port (nor the sampler's copy) meanwhile.
    pub fn hold_keyboard(&mut self, on: bool, keep: Option<KeyCode>) {
        if on == self.ui_keys.is_some() {
            return;
        }
        self.ui_keys = on.then(|| Vec::with_capacity(64));
        if on {
            self.ui_key_pressed = None;
            for k in self.keys_down.clone().into_iter().filter(|&k| Some(k) != keep) {
                self.key_event(k, false);
            }
        }
    }

    /// A key event while a UI holds the keyboard ([`PadSystem::ui_keys`]): queued for it (melee_modhost::ui KEY_*).
    /// Presses never reach the pads, releases do (a key held when the UI opened would otherwise stay down after it closes).
    pub fn key_event_while_ui_holds(&mut self, key: KeyCode, down: bool, repeat: bool, text: &str) {
        let Some(q) = self.ui_keys.as_mut() else { return };
        if down && !repeat {
            // the settings overlay's press-to-bind reads the key itself
            self.ui_key_pressed = Some(key);
        } else if down && self.ui_key_pressed != Some(key) {
            return; // held since before the UI had the keyboard
        }
        let code = match key {
            KeyCode::Enter | KeyCode::NumpadEnter => 1,
            KeyCode::Escape => 2,
            KeyCode::Backspace => 3,
            KeyCode::ArrowUp => 4,
            KeyCode::ArrowDown => 5,
            KeyCode::ArrowLeft => 6,
            KeyCode::ArrowRight => 7,
            KeyCode::Tab => 8,
            _ => 0,
        };
        if code != 0 && q.len() < 256 {
            q.push((if down { 1 } else { 2 }) << 24 | code);
        }
        if down {
            for ch in text.chars().filter(|c| !c.is_control()) {
                if q.len() < 256 {
                    q.push(3 << 24 | (ch as u32 & 0xFF_FFFF));
                }
            }
        } else if self.keys_down.contains(&key) {
            self.key_event(key, false);
        }
    }

    pub fn key_event(&mut self, key: KeyCode, down: bool) {
        if down {
            self.keys_down.insert(key);
        } else {
            self.keys_down.remove(&key);
        }
        self.sync_keys();
    }

    /// `PADRead`. Returns Aurora's rumble-support mask, as the C does.
    pub fn read(&mut self, st: &mut [PADStatus; PAD_CHANMAX]) -> u32 {
        let pads = match &mut self.gamepads {
            GamepadSource::Gilrs(g) => g.poll(),
            GamepadSource::Fixed(f) => f.clone(),
        };
        let keys = if self.focused { self.keys_down.clone() } else { HashSet::new() };
        self.sync_keys();
        let ret = aurora::aurora_read(st, &keys, &self.keyboard, &pads, &self.dead_zones);
        for i in 0..PAD_CHANMAX {
            if let Some(p) = pads[i].as_ref() {
                self.pad_maps[i].apply(p, &mut self.bind_state[i], self.stick_mod_pct, &mut st[i]);
            }
        }
        if let (Some(e), true) = (self.keyboard_extra.as_ref(), st[0].err == 0) {
            crate::bindings::apply_keyboard(e, &keys, &mut self.kb_state, &mut st[0]);
        }
        // profiles replace Aurora's mapping for their ports; the result is plain PADStatus from here on
        if let Some(set) = self.profiles.as_ref() {
            set.apply(&pads, &mut self.profile_state, st);
        }

        let suspended = self.adapter.as_ref().is_some_and(|a| a.suspended());
        if self.mode == InputMode::None || suspended {
            for s in st.iter_mut() {
                *s = pad_disconnected();
            }
        }
        let mut src = [Source::None; PAD_CHANMAX];
        for i in 0..PAD_CHANMAX {
            src[i] = if st[i].err == 0 { Source::Gamepad } else { Source::None };
        }

        if let Some(a) = self.adapter.as_ref() {
            if a.present() {
                let f9 = self.focused && self.keys_down.contains(&KeyCode::F9);
                if f9 && !self.f9_was_down {
                    a.recalibrate();
                }
                self.f9_was_down = f9;
            }
        }

        if !self.ignore_adapter {
            if let Some(a) = self.adapter.as_mut() {
                let mut adp = [pad_disconnected(); PAD_CHANMAX];
                a.read(&mut adp);
                for i in 0..PAD_CHANMAX {
                    if adp[i].err == 0 {
                        if let Some(m) = self.gc_maps[i].as_ref() {
                            crate::bindings::apply_gc(m, self.stick_mod_pct, &mut adp[i]);
                        }
                        st[i] = adp[i];
                        src[i] = Source::Adapter;
                    }
                }
            }
        }

        if self.mode == InputMode::None {
            st[0] = pad_zero();
            src[0] = Source::Idle;
        }

        #[cfg(feature = "corev1")]
        if let Some(h) = HOST_PADS.get() {
            // core v1: the host's controllers (pad_read) are ports 1-4; a pad script still drives on top
            h(st);
            for i in 0..PAD_CHANMAX {
                src[i] = if st[i].err == 0 { Source::Gamepad } else { Source::None };
            }
        }
        for s in self.script.iter_mut().chain(self.script2.iter_mut()) {
            let driven = s.apply(st);
            for i in 0..PAD_CHANMAX {
                if driven & (1 << i) != 0 {
                    src[i] = if st[i].err == 0 { Source::Script } else { Source::None };
                }
            }
        }
        #[cfg(feature = "pad-bot")]
        if let Some(b) = self.bot.as_mut() {
            let driven = b(st);
            for i in 0..PAD_CHANMAX {
                if driven & (1 << i) != 0 {
                    src[i] = Source::Script;
                }
            }
        }

        self.reset_combo(st);
        for i in 0..PAD_CHANMAX {
            self.sources[i] = if st[i].err == 0 || src[i] == Source::Idle { src[i] } else { Source::None };
        }
        self.last_raw = pads;
        ret
    }

    /// `gw_pad_reset_combo`.
    fn reset_combo(&mut self, st: &[PADStatus; PAD_CHANMAX]) {
        let held = st.iter().any(|s| s.err == 0 && s.button & GW_PAD_RESET_COMBO == GW_PAD_RESET_COMBO);
        if held {
            self.reset_armed = true;
            return;
        }
        if self.reset_armed {
            self.reset_armed = false;
            plog!("gw: pad: L+R+Y+X+Start released - recalibrating all four channels");
            pad_recalibrate(0xF000_0000);
            self.reset_combo_fired += 1;
        }
    }

    /// `PADControlMotor`: a rumble command from the game (`PAD_MOTOR_*`), delivered to the device that port is read
    /// from: the adapter's motor, or the gamepad's force feedback. Output only: it never touches the game's state,
    /// the pad bytes or a checksum, and `resim` (a rollback re-simulation, a tick that already ran) is silent.
    pub fn control_motor(&mut self, chan: usize, cmd: u32, resim: bool) {
        if chan >= PAD_CHANMAX {
            return;
        }
        let Some(on) = motor_decision(cmd, self.rumble, self.rumble_ports[chan], resim) else { return };
        if self.rumble_logged < 6 {
            self.rumble_logged += 1;
            plog!("gw: rumble: port {} {} ({:?})", chan + 1, if on { "start" } else { "stop" }, self.sources[chan]);
        }
        match self.sources[chan] {
            Source::Adapter => {
                if let Some(a) = self.adapter.as_ref() {
                    a.rumble(chan, on);
                }
            }
            Source::Gamepad => {
                if let GamepadSource::Gilrs(g) = &mut self.gamepads {
                    g.set_rumble(chan, on);
                }
            }
            _ => {}
        }
        if !on {
            // a stop reaches both, whatever the port was last read from (a pad unplugged or swapped mid-rumble)
            if let Some(a) = self.adapter.as_ref() {
                a.rumble(chan, false);
            }
            if let GamepadSource::Gilrs(g) = &mut self.gamepads {
                g.set_rumble(chan, false);
            }
        }
    }
}

/// What a motor command does: `Some(true)` start, `Some(false)` stop, `None` nothing. A start needs the Rumble switch
/// and the port's own permission; a stop always goes through (turning Rumble off must silence a motor that runs);
/// nothing happens in a re-simulated tick.
pub fn motor_decision(cmd: u32, enabled: bool, port_ok: bool, resim: bool) -> Option<bool> {
    if resim {
        return None;
    }
    if cmd == PAD_MOTOR_RUMBLE {
        (enabled && port_ok).then_some(true)
    } else {
        Some(false)
    }
}

/// `MELEE_RUMBLE_PORTS`: the ports (1-4, comma or space separated) allowed to rumble; unset = all four.
pub fn rumble_ports_from(v: Option<&str>) -> [bool; PAD_CHANMAX] {
    let Some(v) = v.map(str::trim).filter(|v| !v.is_empty()) else { return [true; PAD_CHANMAX] };
    let mut out = [false; PAD_CHANMAX];
    for n in v.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|s| s.parse::<usize>().ok()) {
        if (1..=PAD_CHANMAX).contains(&n) {
            out[n - 1] = true;
        }
    }
    out
}

/// Aurora `PADRecalibrate`: returns true, does nothing.
pub fn pad_recalibrate(_mask: u32) -> bool {
    true
}
/// Aurora `PADReset`: returns true, does nothing.
pub fn pad_reset(_mask: u32) -> bool {
    true
}

/// Core v1 (feature `corev1`): the host's `pad_read`, replacing every device layer when set.
#[cfg(feature = "corev1")]
pub static HOST_PADS: std::sync::OnceLock<fn(&mut [PADStatus; PAD_CHANMAX])> = std::sync::OnceLock::new();

#[cfg(test)]
mod rumble_tests {
    use super::*;

    #[test]
    fn motor_commands_follow_the_switch_the_port_and_resim() {
        assert_eq!(motor_decision(PAD_MOTOR_RUMBLE, true, true, false), Some(true));
        assert_eq!(motor_decision(PAD_MOTOR_RUMBLE, false, true, false), None, "Rumble off: no start");
        assert_eq!(motor_decision(PAD_MOTOR_RUMBLE, true, false, false), None, "port not allowed");
        // a stop always goes through, so turning the switch off silences a motor that runs
        assert_eq!(motor_decision(PAD_MOTOR_STOP, false, false, false), Some(false));
        assert_eq!(motor_decision(PAD_MOTOR_STOP_HARD, true, true, false), Some(false));
        // a re-simulated tick is silent either way
        assert_eq!(motor_decision(PAD_MOTOR_RUMBLE, true, true, true), None);
        assert_eq!(motor_decision(PAD_MOTOR_STOP, true, true, true), None);
    }

    #[test]
    fn rumble_port_list() {
        assert_eq!(rumble_ports_from(None), [true; 4]);
        assert_eq!(rumble_ports_from(Some("")), [true; 4]);
        assert_eq!(rumble_ports_from(Some("1,3")), [true, false, true, false]);
        assert_eq!(rumble_ports_from(Some("2 4 9 x")), [false, true, false, true]);
        assert_eq!(rumble_ports_from(Some("0")), [false; 4]);
    }

    #[test]
    fn rumble_never_changes_what_the_game_reads() {
        // headless / fixed pads (no device): every rumble command is accepted and nothing about the pads moves
        let mut gp: [Option<RawGamepad>; PAD_CHANMAX] = Default::default();
        gp[0] = Some(RawGamepad { left_x: 20000, has_rumble: true, ..Default::default() });
        let mut p = PadSystem::build(InputMode::Devices, None, GamepadSource::Fixed(gp), None);
        p.set_ignore_adapter(true);
        let mut a = [pad_disconnected(); PAD_CHANMAX];
        p.read(&mut a);
        for (chan, cmd, resim) in [(0, PAD_MOTOR_RUMBLE, false), (0, PAD_MOTOR_STOP, false), (1, PAD_MOTOR_RUMBLE, true), (9, PAD_MOTOR_RUMBLE, false), (0, PAD_MOTOR_STOP_HARD, false)] {
            p.control_motor(chan, cmd, resim);
        }
        p.rumble = false;
        p.control_motor(0, PAD_MOTOR_RUMBLE, false);
        let mut b = [pad_disconnected(); PAD_CHANMAX];
        p.read(&mut b);
        for i in 0..PAD_CHANMAX {
            assert!(pad_eq(&a[i], &b[i]), "port {i}");
        }
        assert_eq!(a[0].stickX, b[0].stickX);
    }
}

#[cfg(test)]
mod ui_mask_tests {
    use super::*;

    /// The early-input sampler reads what the game thread's UIs leave of a port: neutral while one holds it, the
    /// swallowed buttons cleared after a close, the pad again once the mask clears.
    #[test]
    fn the_sampler_sends_what_the_ui_mask_leaves() {
        let mut p = PadSystem::build(InputMode::Devices, None, GamepadSource::Fixed(Default::default()), None);
        p.set_ignore_adapter(true);
        p.keyboard[0] = KeyboardBindings::preset_default();
        p.set_focus(true);
        p.key_event(KeyCode::Space, true);
        p.key_event(KeyCode::KeyD, true);
        let mut s = p.sampler();
        let read = |s: &mut PadSampler| {
            let mut st = [pad_disconnected(); PAD_CHANMAX];
            s.read(&mut st);
            st[0]
        };
        let a = read(&mut s);
        assert!(a.err == 0 && a.button & PAD_BUTTON_A != 0 && a.stickX > 0, "the keyboard's A and stick right");
        // the overlay holds port 1: neutral, still connected
        p.ui_mask[0].store(MASK_FULL, Ordering::Release);
        let m = read(&mut s);
        assert!(m.err == 0 && m.button == 0 && m.stickX == 0 && m.stickY == 0 && m.triggerLeft == 0, "neutral while masked");
        // after the close: only the swallowed A is cleared
        p.ui_mask[0].store(PAD_BUTTON_A as u32, Ordering::Release);
        let w = read(&mut s);
        assert!(w.button & PAD_BUTTON_A == 0 && w.stickX > 0);
        // a cleared mask gives the pad back; another port's mask leaves port 1 alone, and a port with no controller
        // stays one (the mask never connects it)
        p.ui_mask[0].store(0, Ordering::Release);
        p.ui_mask[1].store(MASK_FULL, Ordering::Release);
        assert!(read(&mut s).button & PAD_BUTTON_A != 0);
        let mut st = [pad_disconnected(); PAD_CHANMAX];
        s.read(&mut st);
        assert_eq!(st[1].err, pad_disconnected().err);
        // read, then the game thread masks the port before the send: the bytes read are not sent
        p.ui_mask[0].store(0, Ordering::Release);
        read(&mut s);
        assert!(s.hint_ok(0));
        p.ui_mask[0].store(MASK_FULL, Ordering::Release);
        assert!(!s.hint_ok(0), "masked after the read: no hint from it");
        // a menu nobody owned (pending) that a pad takes between the read and the send: no hint either
        p.ui_mask[0].store(MASK_PENDING, Ordering::Release);
        read(&mut s);
        assert!(!s.hint_ok(0));
        p.ui_mask[0].store(MASK_FULL, Ordering::Release);
        assert!(!s.hint_ok(0), "pending at the read, full now");
        // and the mask let go between read and send: the masked bytes are no hint of the pad either
        read(&mut s);
        p.ui_mask[0].store(0, Ordering::Release);
        assert!(!s.hint_ok(0));
    }

    /// A key held when a UI took the keyboard and let go while it held it does not stay down; a press then does not
    /// reach the pads.
    #[test]
    fn a_release_while_a_ui_holds_the_keyboard_reaches_the_pads() {
        let mut p = PadSystem::build(InputMode::Devices, None, GamepadSource::Fixed(Default::default()), None);
        p.key_event(KeyCode::Space, true);
        p.ui_keys = Some(Vec::new());
        p.key_event_while_ui_holds(KeyCode::Space, false, false, "");
        assert!(!p.keys_down.contains(&KeyCode::Space));
        p.key_event_while_ui_holds(KeyCode::KeyX, true, false, "x");
        assert!(!p.keys_down.contains(&KeyCode::KeyX));
    }

    #[test]
    fn taking_the_keyboard_lets_go_of_the_pads() {
        let mut p = PadSystem::headless();
        for k in [KeyCode::KeyZ, KeyCode::ArrowDown] {
            p.key_event(k, true);
        }
        p.hold_keyboard(true, None);
        assert!(p.keys_down.is_empty() && p.ui_keys.is_some());
        p.hold_keyboard(false, None);
        assert!(p.ui_keys.is_none());
        for k in [KeyCode::F1, KeyCode::ArrowDown] {
            p.key_event(k, true);
        }
        p.hold_keyboard(true, Some(KeyCode::F1));
        assert_eq!(p.keys_down, HashSet::from([KeyCode::F1]));
    }

    #[test]
    fn the_opening_key_is_not_typed() {
        let mut p = PadSystem::headless();
        p.ui_key_pressed = Some(KeyCode::KeyZ); // typed on an earlier visit
        p.key_event(KeyCode::KeyZ, true);
        p.hold_keyboard(true, None);
        p.key_event_while_ui_holds(KeyCode::KeyZ, true, true, "z");
        assert_eq!(p.ui_keys, Some(vec![]));
        p.key_event_while_ui_holds(KeyCode::KeyZ, false, false, "");
        for repeat in [false, true] {
            p.key_event_while_ui_holds(KeyCode::KeyZ, true, repeat, "z");
        }
        assert_eq!(p.ui_keys, Some(vec![3 << 24 | 'z' as u32; 2]));
    }
}
