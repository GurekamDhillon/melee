//! The settings overlay's CONTROLS page (settings_overlay.rs draws it; melee_platform::controls has the tables).
//!
//! Rows: Rumble; the ports of the controllers that are not on the GC adapter (gilrs pads: a pad preferred by name
//! takes its port, the rest keep connection order); the adapter's measured polling rate and a recalibration; then a
//! device's layout: one row per GameCube button (A binds by press, left / right picks); for a gamepad the live views
//! Sticks and triggers (its stick deadzone, full push and trigger press point, on a live drawing) and Calibrate stick,
//! for a GameCube controller an Input check (controls_view.rs); and Remap all (each binding row in turn).
//!
//! Where each change goes, through the layers that already read them at startup (launcher_compat::apply_input):
//! * the keyboard's buttons and `rumble`: the launcher's `port-settings.ini` (`key_<Action>` lines, bindings.rs), the
//!   file `MELEE_PORT_SETTINGS` names, else [`bindings_path`]; every other line of it is kept (port_ini.rs);
//! * a gamepad family's layout and analog rows: its `[profile <family>]` section of `controllers.ini` (profiles.rs),
//!   the file `--controllers` / `MELEE_CONTROLLERS` names, else [`profiles_path`]; other sections are kept;
//! * the port preferences: settings.cfg `pad_port1` .. `pad_port4` (the overlay writes those itself).
//!
//! Sim safety: every change lands in the PadSystem's mapping, which runs before the recorder and the rollback submit
//! (pad_read.rs), so a replay or a netplay peer gets the mapped pad bytes as before; the early-input sampler takes the
//! same tables (`PadSystem::controls_changed`). Nothing here touches the game.
use crate::port_ini::PortIni;
use crate::settings_overlay::{Change, Overlay, Row};
use melee_platform::aurora::KeyboardBindings;
use melee_platform::controls::{self as ctl, Device, DEVICES, KEY_ACTIONS, KEY_ROW_ORDER, PAD_ACTIONS, PAD_SOURCES};
use melee_platform::profiles::{self, Family, Profile, ProfileSet};
use melee_platform::PadSystem;
use std::path::PathBuf;
use winit::keyboard::KeyCode;

/// The page's name in the overlay.
pub const PAGE: &str = "CONTROLS";
pub const DEVICE: &str = "ctl_device";
pub const POLL: &str = "ctl_poll";
pub const RECAL: &str = "ctl_recal";
pub const RESET: &str = "ctl_reset";
pub const BIND: &str = "ctl_bind_";
pub const DEADZONE: &str = "ctl_deadzone";
pub const RADIUS: &str = "ctl_radius";
pub const TRIGGER: &str = "ctl_trigger";
/// The live views and the remap pass (controls_view.rs): Sticks and triggers / Input check, Calibrate stick, Remap all.
pub const LIVE: &str = "ctl_live";
pub const CALIB: &str = "ctl_calib";
pub const REMAP: &str = "ctl_remap";
pub const RUMBLE: &str = "rumble";
pub const PORT: &str = "pad_port";
/// Rows drawn on one line, no "live" tag (the binding rows too): their help line says what they do.
pub const QUIET: [&str; 3] = [DEADZONE, RADIUS, TRIGGER];
/// Ticks a press-to-bind waits (five seconds).
pub const LISTEN_TICKS: u32 = 300;

/// The dot before a binding row: the GameCube controller's colour for that button (A green, B red, Z purple, the
/// C-stick yellow; the rest the grey of the pad).
pub fn button_colour(label: &str) -> u32 {
    match label {
        "A" => 0x1FC27A_FF,
        "B" => 0xE5383B_FF,
        "Z" => 0x8A5CF6_FF,
        "X" | "Y" | "Start" => 0xD9D9D9_FF,
        l if l.starts_with("C-stick") => 0xF2C94C_FF,
        l if l.starts_with("Stick") => 0xC8C8C8_FF,
        _ => 0x9A9A9A_FF,
    }
}

/// Rows whose value is kept in a file of this page's (never in settings.cfg).
pub fn own_file(key: &str) -> bool {
    key == RUMBLE || key.starts_with("ctl_")
}

/// The page's state (a field of the overlay: harness-owned, never in the arena).
#[derive(Default)]
pub struct State {
    pub device: Option<Device>,
    /// The rows need building again (first open, a change, a pad came or went).
    pub dirty: bool,
    /// The connected pads the rows were built with.
    names: Vec<String>,
    /// A press-to-bind in progress: the row, and whether every button was let go since it started.
    listen: Option<(String, bool)>,
    /// A recalibration waits until every button is released.
    recal_pending: Option<u32>,
    /// The files (tests set them; None: [`bindings_path`] / [`profiles_path`]).
    pub bindings_file: Option<PathBuf>,
    pub profiles_file: Option<PathBuf>,
    /// The open live view (Sticks and triggers, Input check, Calibrate stick), drawn in place of the rows.
    pub view: Option<crate::controls_view::View>,
    /// The view's presses since the last tick (PAD_* edges: the D-pad, A, B, Start; the overlay's input fills it).
    pub nav: u16,
    /// The same from the keyboard alone (the input check leaves on Escape: its pads' B is a button to check).
    pub nav_kb: u16,
    /// The port of the device a view or a press-to-bind reads: the overlay masks it from the game too (its stick is
    /// what the player moves), as it masks the port that opened it.
    pub mask_port: Option<usize>,
    /// The port the open view (or a press-to-bind) reads, kept between ticks (controls_view::device_port's `prefer`):
    /// a GameCube check starts on the port that opened the overlay.
    pub view_port: Option<usize>,
    /// An online match is being fought (the caller sets it each tick): the live views, calibration and Remap all write
    /// controllers.ini on the game thread at each change, which the in-fight frame budget does not allow, so they wait.
    pub online_fight: bool,
    /// What the view draws, taken each tick while it is open.
    pub snap: Option<crate::controls_view::Snap>,
    /// Ticks the view has been open (its blinking prompt).
    pub blink: u32,
    /// The device's family had its own section in controllers.ini when the rows were built (else "default").
    pub own_section: bool,
    /// Remap all: the index into the device's binding rows in page order of the one asked for now.
    remap: Option<usize>,
    /// Remap all: the last row timed out (a second time out in a row stops the pass: a pad has no Escape).
    remap_skipped: bool,
}

fn data_dir() -> PathBuf {
    if let Some(d) = melee_platform::yougame::data_dir() {
        return PathBuf::from(d);
    }
    let p = melee_data::settings::default_path();
    p.parent().map(PathBuf::from).unwrap_or_default()
}

/// The keyboard table and `rumble`: `MELEE_PORT_SETTINGS` (the launcher's file), else this page's own
/// `port-controls.ini` beside settings.cfg (the YouGame data folder when there is one), in the launcher's format. Not
/// `port-settings.ini`: the launcher keeps one in the game's folder, which a direct launch must not pick up.
pub fn bindings_path() -> PathBuf {
    std::env::var_os("MELEE_PORT_SETTINGS").filter(|p| !p.is_empty()).map(PathBuf::from).unwrap_or_else(|| data_dir().join("port-controls.ini"))
}

/// A pad-script run (tests, agents): the page's own files are not read at startup, so one run's edits never leak into
/// the next; files named on the command line or in the environment still are.
fn scripted() -> bool {
    std::env::var_os("MELEE_PAD_SCRIPT").is_some_and(|v| !v.is_empty())
}

/// The file the launch reads the keyboard table and `rumble` from: the launcher's, else this page's (not in a
/// pad-script run).
pub fn startup_bindings_path() -> Option<PathBuf> {
    match std::env::var_os("MELEE_PORT_SETTINGS").filter(|p| !p.is_empty()) {
        Some(p) => Some(PathBuf::from(p)),
        None => (!scripted()).then(bindings_path),
    }
}

/// The controller profiles: `--controllers <file>` / `MELEE_CONTROLLERS`, else `controllers.ini` beside settings.cfg.
/// The bool: the file was named (its set has the built-in family profiles, as `--controllers` always had).
pub fn profiles_path(args: &[String]) -> (PathBuf, bool) {
    let named = args.windows(2).filter(|w| w[0] == "--controllers").map(|w| w[1].clone()).last().or_else(|| std::env::var("MELEE_CONTROLLERS").ok()).filter(|v| !v.is_empty() && v != "default");
    match named {
        Some(p) => (PathBuf::from(p), true),
        None => (data_dir().join("controllers.ini"), false),
    }
}

/// The controller profiles for a run: what `--controllers` / `--pad-profile` / `--socd` ask for, with this page's
/// `controllers.ini` sections on top when no file was named (only its own sections: a family nobody edited keeps the
/// default input). Not the page's file in a pad-script run.
pub fn load_profiles(args: &[String]) -> Result<Option<ProfileSet>, String> {
    let set = profiles::from_args(args)?;
    let (p, named) = profiles_path(args);
    if named || scripted() {
        return Ok(set);
    }
    let own = std::fs::read_to_string(&p).ok().map(|t| ProfileSet::parse_own(&t)).filter(|s| !s.profiles.is_empty());
    Ok(match (set, own) {
        (Some(mut s), Some(o)) => {
            // the page's sections first: they win the match over the built-ins `--controllers default` loads
            let mut v = o.profiles;
            v.append(&mut s.profiles);
            s.profiles = v;
            Some(s)
        }
        (s, o) => s.or(o),
    })
}

/// settings.cfg's port preferences (`pad_port1` .. `pad_port4`, a controller's name).
pub fn port_prefs() -> [Option<String>; 4] {
    if scripted() {
        return Default::default();
    }
    std::array::from_fn(|i| crate::cfg::text(&format!("{PORT}{}", i + 1)).filter(|s| !s.trim().is_empty()))
}

impl State {
    /// A page to build at its first showing.
    pub fn new() -> State {
        State { dirty: true, ..Default::default() }
    }
    /// A view or a remap pass runs.
    pub fn busy(&self) -> bool {
        self.view.is_some() || self.remap.is_some()
    }
    /// Nothing reads a controller any more.
    pub fn stop(&mut self) {
        (self.listen, self.view, self.remap, self.mask_port) = Default::default();
    }
    fn bindings(&self) -> PathBuf {
        self.bindings_file.clone().unwrap_or_else(bindings_path)
    }
    fn profiles(&self) -> (PathBuf, bool) {
        match &self.profiles_file {
            Some(p) => (p.clone(), false),
            None => profiles_path(&std::env::args().collect::<Vec<_>>()),
        }
    }
    /// The family's own profile (its section of the file), if it has one.
    pub(crate) fn own_profile(&self, f: Family) -> Option<Profile> {
        let text = std::fs::read_to_string(self.profiles().0).ok()?;
        ProfileSet::parse_own(&text).profiles.into_iter().find(|p| p.name.eq_ignore_ascii_case(f.name()))
    }
}

/// Every row of the page for `device`, from what the pads use now.
fn build(st: &State, pads: &PadSystem, device: Device) -> Vec<Row> {
    let mut v = Vec::with_capacity(40);
    let mut r = Row::toggle_row(RUMBLE, "Rumble", pads.rumble, "Controllers shake when the game says so.");
    r.value = pads.rumble as i32;
    v.push(r);
    v.push(Row::header("PORTS"));
    let now = pads.pad_names();
    let connected = pads.connected_pad_names();
    let prefs = pads.port_prefs.clone();
    for p in 0..4 {
        let mut opts: Vec<(String, String)> = vec![("Auto".into(), String::new())];
        for n in &connected {
            if !opts.iter().any(|o| &o.1 == n) {
                opts.push((n.clone(), n.clone()));
            }
        }
        if let Some(n) = prefs[p].as_ref().filter(|n| !connected.contains(n)) {
            opts.push((format!("{n} (not connected)"), n.clone()));
        }
        let value = opts.iter().position(|o| Some(&o.1) == prefs[p].as_ref()).unwrap_or(0) as i32;
        let mut r = Row::choice_row(&format!("{PORT}{}", p + 1), &format!("Port {}", p + 1), opts, value, "Which controller plays here. The GC adapter keeps its own ports.");
        r.note = format!("Now: {}", now[p].as_deref().unwrap_or("none"));
        v.push(r);
    }
    v.push(Row::header("GC ADAPTER"));
    v.push(Row::readout(POLL, "Polling rate", "None", "Measured from the adapter's reports. Stock: 125 Hz."));
    v.push(Row::action(RECAL, "Recalibrate", "Let go of everything: sticks and triggers rest."));
    v.push(Row::header("LAYOUT"));
    let devs: Vec<(String, String)> = DEVICES.iter().map(|d| (d.label().to_string(), d.id().to_string())).collect();
    let mut r = Row::choice_row(DEVICE, "Device", devs, DEVICES.iter().position(|d| *d == device).unwrap_or(0) as i32, "The controller whose buttons these rows set.");
    r.note = connected_note(pads, device);
    v.push(r);
    let bind_help = "A, then press the button. Left or right picks one.";
    match device {
        Device::Keyboard => {
            v.push(Row::action(REMAP, "Remap all", "Press each key in turn."));
            let lay = ctl::key_layout(&keyboard_now(st, pads));
            let keys = ctl::key_choices();
            for &i in KEY_ROW_ORDER.iter() {
                let mut opts: Vec<(String, String)> = vec![("None".into(), "0".into())];
                opts.extend(keys.iter().map(|k| (crate::voice_host::key_label(Some(*k)), melee_platform::bindings::keycode_to_vk(*k).unwrap_or(0).to_string())));
                let value = lay[i].and_then(|k| keys.iter().position(|x| *x == k)).map_or(0, |p| p + 1) as i32;
                v.push(Row::choice_row(&format!("{BIND}{i}"), KEY_ACTIONS[i], opts, value, "A, then press the key. Left or right picks one."));
            }
        }
        Device::Pad(f) => {
            let own = st.own_profile(f);
            let p = own.clone().unwrap_or_else(|| Profile::builtin(f));
            // the sticks and triggers: a live view with the deadzone, full push and trigger press on it (controls_view.rs)
            v.push(Row::action(LIVE, "Sticks, triggers", "Live view. Set deadzone, full push, trigger press."));
            v.push(Row::action(CALIB, "Calibrate stick", "Rest, eight directions, the rim: sets the stick."));
            v.push(Row::action(REMAP, "Remap all", "Press each button in turn."));
            let lay = ctl::pad_layout(&p);
            for (i, (label, _)) in PAD_ACTIONS.iter().enumerate() {
                let mut opts: Vec<(String, String)> = vec![("None".into(), "none".into())];
                opts.extend(PAD_SOURCES.iter().map(|s| (ctl::source_label(f, *s).to_string(), format!("{s:?}"))));
                let value = lay[i].and_then(|s| PAD_SOURCES.iter().position(|x| *x == s)).map_or(0, |p| p + 1) as i32;
                v.push(Row::choice_row(&format!("{BIND}{i}"), label, opts, value, bind_help));
            }
        }
        Device::GameCube => {
            // nothing of ours touches a GameCube controller's sticks or triggers: a live check of what the game reads,
            // no settings
            v.push(Row::action(LIVE, "Input check", GC_NOTE));
            return v;
        }
    }
    v.push(Row::action(RESET, "Reset layout", "This device back to the default."));
    v
}

/// The notice when the controller a view, Remap all or a press-to-bind reads is unplugged (DRAFT string).
pub const GONE_NOTICE: &str = "Controller disconnected"; // PROVISIONAL string (owner review)

/// The notice when a live view, calibration or Remap all is asked for during an online fight (DRAFT string).
pub const FIGHT_NOTICE: &str = "Not during an online match"; // PROVISIONAL string (owner review)

/// The Input check row's line on a GameCube controller.
pub const GC_NOTE: &str = "Live input. GC input reaches the game as read.";

/// Port 1's keyboard table, or the layout a launch gives a fresh player (aurora's preset) when there is none yet: the
/// page edits that, so a first binding never leaves the other keys unbound (the settings window and pad-script runs
/// start with no keyboard table). Not when the file has `key_*` lines (a player who unbound every key keeps that) or
/// with `MELEE_KEYBOARD=0`.
fn keyboard_now(st: &State, pads: &PadSystem) -> KeyboardBindings {
    let fresh = !pads.keyboard[0].is_set()
        && std::env::var("MELEE_KEYBOARD").map_or(true, |v| v != "0")
        && !std::fs::read_to_string(st.bindings()).is_ok_and(|t| t.lines().any(|l| l.trim_start().starts_with("key_")));
    if fresh {
        KeyboardBindings::preset_default()
    } else {
        pads.keyboard[0].clone()
    }
}

fn connected_note(pads: &PadSystem, device: Device) -> String {
    match device {
        Device::Keyboard => if pads.keyboard[0].is_set() { "Port 1".into() } else { "Not in use".into() },
        Device::GameCube => if pads.adapter_present() { "On the GC adapter".into() } else { "No adapter".into() },
        Device::Pad(f) => {
            let ports: Vec<String> = pads.pad_families().iter().enumerate().filter(|(_, x)| **x == Some(f)).map(|(i, _)| format!("P{}", i + 1)).collect();
            if ports.is_empty() { "Not connected".into() } else { format!("Connected: {}", ports.join(", ")) }
        }
    }
}

/// The controller on the first port that has one (a GC adapter port: GameCube; a gamepad: its family), else the
/// keyboard: what the page shows first.
fn first_device(pads: &PadSystem) -> Device {
    let fam = pads.pad_families();
    (0..4)
        .find_map(|i| match pads.sources[i] {
            melee_platform::Source::Adapter => Some(Device::GameCube),
            melee_platform::Source::Gamepad => fam[i].map(Device::Pad).filter(|d| DEVICES.contains(d)),
            _ => None,
        })
        .unwrap_or(Device::Keyboard)
}

/// Each tick (the overlay's live changes this tick in `changes`): keep the page's rows current while it is open,
/// apply this page's changes to the pads and save them. Returns whether the launcher's file was written (the
/// settings window reloads its copy).
pub fn tick(o: &mut Overlay, pads: &mut PadSystem, live: &[melee_types::PADStatus; 4], changes: &[Change]) -> bool {
    let mut wrote = false;
    for c in changes {
        wrote |= apply(o, pads, c);
    }
    if let Some(t) = o.controls.recal_pending.as_mut() {
        // the adapter's controllers let go (their rest is what it takes), or three seconds: then it runs anyway
        *t = t.saturating_sub(1);
        let idle = (0..4).all(|i| pads.sources[i] != melee_platform::Source::Adapter || (live[i].button == 0 && live[i].triggerLeft < 30 && live[i].triggerRight < 30));
        if idle || *t == 0 {
            o.controls.recal_pending = None;
            let ok = pads.recalibrate_adapter();
            eprintln!("controls: adapter recalibration {}", if ok { "requested" } else { "skipped (no adapter)" });
            o.set_notice(if ok { "Recalibrated" } else { "No adapter" });
        }
    }
    if !o.active() {
        o.controls.stop();
        return wrote;
    }
    // an online fight: no view, remap pass or press-to-bind (they write controllers.ini); before the mask below, so a
    // cancelled one never masks the fighter's pad
    if o.controls.online_fight && (o.controls.view.is_some() || o.controls.remap.is_some()) {
        // an online fight started with a view or a remap pass open: they wait for the menus
        o.controls.view = None;
        if o.controls.remap.take().is_some() && o.listening().is_some() {
            o.finish_listen(None);
            o.controls.listen = None;
        }
        o.set_notice(FIGHT_NOTICE);
    }
    if o.controls.online_fight && o.listening().is_some() {
        // a press-to-bind writes its file too: not in an online fight
        o.finish_listen(None);
        o.controls.listen = None;
        o.set_notice(FIGHT_NOTICE);
    }
    // the device a view or a press-to-bind reads: masked from the game while it does (settings_overlay.rs input)
    o.controls.mask_port = if o.controls.view.is_some() || o.listening().is_some() || o.controls.remap.is_some() {
        let p = o.controls.device.and_then(|d| crate::controls_view::device_port(pads, d, o.controls.view_port, o.owner_port()));
        if p.is_none() && o.controls.view_port.is_some() {
            // the picked controller went away: the view, the pass or the press-to-bind ends (never a re-pick, which
            // would read another player's pad)
            o.controls.view = None;
            o.controls.remap = None;
            if o.listening().is_some() {
                o.finish_listen(None);
                o.controls.listen = None;
            }
            o.controls.dirty = true;
            o.set_notice(GONE_NOTICE);
        }
        // held from here on (the view and the press-to-bind read the same port)
        o.controls.view_port = p;
        p
    } else {
        o.controls.view_port = None;
        None
    };
    // press-to-bind
    match (o.listening().map(str::to_string), o.controls.listen.clone()) {
        (Some(k), None) => {
            // started this tick: the key or button that started it is not the answer
            pads.ui_key_pressed = None;
            o.controls.listen = Some((k, false));
        }
        (Some(k), Some((lk, armed))) if k == lk => {
            if let Some(v) = listen_poll(o, pads, armed) {
                match v {
                    Ok(idx) => {
                        o.finish_listen(Some(idx));
                        o.controls.remap = o.controls.remap.map(|i| i + 1);
                        o.controls.remap_skipped = false;
                    }
                    Err(why) => {
                        o.finish_listen(None);
                        o.set_notice(why);
                        o.controls.remap = None;
                    }
                }
                o.controls.listen = None;
                for c in o.take_changes() {
                    wrote |= apply(o, pads, &c);
                }
            }
        }
        (None, Some(_)) => {
            // the overlay ended it: Escape (stops a remap pass) or the time out (skips that button)
            o.controls.listen = None;
            if let Some(i) = o.controls.remap {
                if o.listen_escaped || o.controls.remap_skipped {
                    o.controls.remap = None;
                    o.controls.remap_skipped = false;
                    o.set_notice("Remap stopped");
                } else {
                    o.controls.remap = Some(i + 1);
                    o.controls.remap_skipped = true;
                    o.set_notice("Skipped. Wait again to stop");
                }
            }
        }
        _ => {}
    }
    if o.page_name() != PAGE {
        return wrote;
    }
    if o.controls.view.is_some() {
        o.controls.blink = o.controls.blink.wrapping_add(1);
        crate::controls_view::tick(o, pads, live);
        if o.controls.view.is_none() && !o.controls.online_fight {
            o.controls.dirty = true;
        }
    } else {
        o.controls.nav = 0;
    }
    let names = pads.connected_pad_names();
    if o.controls.names != names {
        o.controls.names = names;
        o.controls.dirty = true;
    }
    // (a rebuild reads controllers.ini: not on the game thread in an online fight, it waits for the menus)
    if o.controls.dirty && o.listening().is_none() && !o.controls.online_fight {
        o.controls.dirty = false;
        let dev = *o.controls.device.get_or_insert_with(|| first_device(pads));
        o.controls.own_section = matches!(dev, Device::Pad(f) if o.controls.own_profile(f).is_some());
        let rows = build(&o.controls, pads, dev);
        o.replace_rows(PAGE, rows);
    }
    // Remap all: the next binding row listens (after the rows were rebuilt with the last answer)
    if let (Some(i), None) = (o.controls.remap, o.listening()) {
        let keys = remap_keys(o.controls.device.unwrap_or(Device::Keyboard));
        match keys.get(i) {
            Some(k) => {
                o.start_listen(k);
            }
            None => {
                o.controls.remap = None;
                o.set_notice("Remap done");
            }
        }
    }
    if o.controls.device == Some(Device::GameCube) {
        // the adapter can come and go while the page is open (the rows rebuild on gilrs pads only)
        o.set_note(DEVICE, connected_note(pads, Device::GameCube));
    }
    let hz = pads.adapter_poll_hz();
    o.set_readout(POLL, &hz.map_or("None".to_string(), |h| format!("{} Hz", h.round() as i32)));
    o.set_note(POLL, if pads.adapter_present() { "GC adapter".into() } else { "No adapter".into() });
    wrote
}

/// A press-to-bind's answer this tick: Ok(choice index), Err (cancelled: the notice), None (still waiting).
fn listen_poll(o: &mut Overlay, pads: &mut PadSystem, armed: bool) -> Option<Result<i32, &'static str>> {
    let dev = o.controls.device.unwrap_or(Device::Keyboard);
    match dev {
        // no binding rows for a GameCube controller
        Device::GameCube => Some(Err("Cancelled")),
        Device::Keyboard => {
            let k = pads.ui_key_pressed?; // it stays: held on, it does not repeat into the pads afterwards
            if k == KeyCode::Escape {
                return Some(Err("Cancelled"));
            }
            ctl::key_choices().iter().position(|x| *x == k).map(|p| Ok(p as i32 + 1))
        }
        Device::Pad(f) => {
            // the pad on the port the game reads from it (not one the adapter took over), the one in use of two
            let port = crate::controls_view::device_port(pads, Device::Pad(f), o.controls.view_port, o.owner_port());
            o.controls.view_port = port;
            let Some(raw) = port.and_then(|i| pads.last_raw[i].as_ref()) else {
                return Some(Err("Not connected: pick with left or right"));
            };
            if !armed {
                if raw.buttons.is_empty() {
                    if let Some(l) = o.controls.listen.as_mut() {
                        l.1 = true;
                    }
                }
                return None;
            }
            let b = PAD_SOURCES.iter().position(|s| raw.buttons.contains(s))?;
            Some(Ok(b as i32 + 1))
        }
    }
}

/// One change of this page's: to the pads, then to its file. Returns whether the launcher's file was written.
fn apply(o: &mut Overlay, pads: &mut PadSystem, c: &Change) -> bool {
    let key = c.key.as_str();
    if !(own_file(key) || key.starts_with(PORT) || key.starts_with("action:ctl_")) {
        return false;
    }
    // nothing is written with saving off (the unit tests), unless a test named its own files
    let save = o.save || o.controls.bindings_file.is_some();
    if key == "action:ctl_recal" {
        o.controls.recal_pending = Some(180);
        o.set_notice("Let go of everything");
        return false;
    }
    if o.controls.online_fight && key != format!("action:{RECAL}") && (own_file(key) || key.starts_with(PORT) || key.starts_with("action:ctl_")) {
        // every edit of this page reads or writes its files (controllers.ini, port-controls.ini): not in an online
        // fight; the rows show the files' values again at the menus
        o.controls.dirty = true;
        o.set_notice(FIGHT_NOTICE);
        return false;
    }
    if key == format!("action:{LIVE}") || key == format!("action:{CALIB}") {
        o.controls.view = Some(if key.ends_with(LIVE) { crate::controls_view::View::live() } else { crate::controls_view::View::calib() });
        // the GC check starts on the port that opened the overlay; a gamepad's first pick prefers the owner itself
        // (device_port), so nothing is held yet
        // (an opener that is not a GC adapter port: the check shows no controller and reads, masks nothing)
        o.controls.view_port = if o.controls.device == Some(Device::GameCube) { crate::controls_view::device_port(pads, Device::GameCube, None, o.owner_port()) } else { None };
        o.controls.nav = 0;
        o.controls.blink = 0;
        return false;
    }
    if key == format!("action:{REMAP}") {
        o.controls.remap = Some(0);
        o.controls.remap_skipped = false;
        return false;
    }
    let st = &mut o.controls;
    if key == RUMBLE {
        let on = c.value == "1";
        pads.set_rumble_enabled(on);
        return save && save_bindings(st, &[("rumble".into(), (on as u8).to_string())]);
    }
    if let Some(p) = key.strip_prefix(PORT).and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=4).contains(n)) {
        let mut prefs = pads.port_prefs.clone();
        let name = (!c.value.is_empty()).then(|| c.value.clone());
        // a controller has one port: taking it here clears it elsewhere
        for (i, x) in prefs.iter_mut().enumerate() {
            if i != p - 1 && name.is_some() && *x == name {
                *x = None;
                if o.save {
                    let mut s = melee_data::settings::Settings::new(melee_data::settings::default_path());
                    s.set_str(&format!("{PORT}{}", i + 1), "");
                }
            }
        }
        prefs[p - 1] = name;
        pads.set_port_prefs(prefs);
        pads.controls_changed();
        o.controls.dirty = true;
        return false;
    }

    if key == DEVICE {
        st.device = Device::from_id(&c.value);
        st.dirty = true;
        return false;
    }
    let dev = st.device.unwrap_or(Device::Keyboard);
    let mut wrote = false;
    match dev {
        // a GameCube controller has nothing of ours to change (its rows are readouts)
        Device::GameCube => return false,
        Device::Keyboard => {
            let mut lay = ctl::key_layout(&keyboard_now(st, pads));
            if key == "action:ctl_reset" {
                lay = ctl::key_layout(&KeyboardBindings::preset_default());
            } else if let Some(i) = key.strip_prefix(BIND).and_then(|n| n.parse::<usize>().ok()).filter(|&i| i < 20) {
                let vk: i32 = c.value.parse().unwrap_or(0);
                ctl::bind_key(&mut lay, i, melee_platform::bindings::vk_to_keycode(vk));
            } else {
                return false;
            }
            wrote = save && save_bindings(st, &ctl::key_lines(&lay));
            // read back through the launcher's reader, as a launch would
            let text = std::fs::read_to_string(st.bindings()).unwrap_or_default();
            let b = melee_platform::bindings::parse(&text);
            if let Some(kb) = b.keyboard {
                pads.keyboard[0] = kb;
                pads.keyboard_extra = b.keyboard_extra;
            } else {
                // the file could not be written: the layout still applies for this run
                pads.keyboard[0] = keyboard_from(&lay);
            }
        }
        Device::Pad(f) => {
            let own = st.own_profile(f);
            let mut p = if key == "action:ctl_reset" { None } else { Some(own.clone().unwrap_or_else(|| Profile::builtin(f))) };
            if let Some(p) = p.as_mut() {
                let frac = |v: &str| v.parse::<i32>().ok().map(|n| n as f32 / 100.0);
                if let Some(i) = key.strip_prefix(BIND).and_then(|n| n.parse::<usize>().ok()).filter(|&i| i < PAD_ACTIONS.len()) {
                    let src = PAD_SOURCES.iter().copied().find(|s| format!("{s:?}") == c.value);
                    ctl::bind_pad(p, i, src);
                } else if own.is_some() {
                    // a row that showed Default took the family's own value on the first step (below)
                    match key {
                        DEADZONE => p.stick_deadzone = frac(&c.value).unwrap_or(p.stick_deadzone),
                        RADIUS => p.stick_radius = frac(&c.value).unwrap_or(p.stick_radius),
                        TRIGGER => p.trigger_threshold = frac(&c.value).unwrap_or(p.trigger_threshold),
                        _ => return false,
                    }
                } else if ![DEADZONE, RADIUS, TRIGGER].contains(&key) {
                    return false;
                }
            }
            write_profile(st, pads, f, p.as_ref(), save);
            return wrote;
        }
    }
    pads.controls_changed();
    o.controls.dirty = true;
    wrote
}

/// Remap all's line while a row listens: which button, how far along (None: no pass).
pub fn remap_prompt(st: &State, listening: Option<&str>) -> Option<String> {
    let i = st.remap?;
    let dev = st.device?;
    let keys = remap_keys(dev);
    let k = listening.filter(|l| keys.get(i).is_some_and(|x| x == l))?;
    let a: usize = k.strip_prefix(BIND)?.parse().ok()?;
    let name = match dev {
        Device::Keyboard => KEY_ACTIONS.get(a)?,
        _ => PAD_ACTIONS.get(a)?.0,
    };
    let stop = if dev == Device::Keyboard { "Esc stops" } else if st.remap_skipped { "Wait to stop" } else { "Wait to skip" };
    Some(format!("Remap all, {} of {}: press {name}. {stop}.", i + 1, keys.len()))
}

/// The binding rows Remap all asks for, in page order.
fn remap_keys(dev: Device) -> Vec<String> {
    match dev {
        Device::Keyboard => KEY_ROW_ORDER.iter().map(|i| format!("{BIND}{i}")).collect(),
        Device::Pad(_) => (0..PAD_ACTIONS.len()).map(|i| format!("{BIND}{i}")).collect(),
        Device::GameCube => Vec::new(),
    }
}

/// A gamepad family's profile (None: its section removed, the default input) into controllers.ini (when `save`) and
/// the pads, as a launch reads it; the rows rebuild. The page's rows and its live views both write through here.
pub(crate) fn write_profile(st: &mut State, pads: &mut PadSystem, f: Family, p: Option<&Profile>, save: bool) {
    let (path, _) = st.profiles();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let new = profiles::replace_profile_section(&text, f.name(), &p.map(Profile::to_section).unwrap_or_default());
    if !save {
        // nothing to read back: this run only
    } else if let Err(e) = write_atomic(&path, &new) {
        eprintln!("controls: cannot write {}: {e}", path.display());
    } else {
        eprintln!("controls: {} profile -> {}", f.name(), path.display());
    }
    // as a launch reads them (the command line's profiles first); a file of the caller's own (tests): its sections
    let own_file = || Some(ProfileSet::parse_own(&new)).filter(|s| !s.profiles.is_empty());
    pads.profiles = if st.profiles_file.is_none() { load_profiles(&std::env::args().collect::<Vec<_>>()).ok().flatten().or_else(own_file) } else { own_file() };
    pads.controls_changed();
    st.dirty = true;
}

/// A layout as Aurora keyboard bindings (the launcher reader's shape) when its file cannot be read back.
fn keyboard_from(lay: &[Option<KeyCode>; 20]) -> KeyboardBindings {
    let text: String = ctl::key_lines(lay).into_iter().map(|(k, v)| format!("{k} {v}\n")).collect();
    melee_platform::bindings::parse(&text).keyboard.unwrap_or_default()
}

fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("ini.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Set `lines` in the launcher's file (every other line kept). Returns whether it was written.
fn save_bindings(st: &State, lines: &[(String, String)]) -> bool {
    let path = st.bindings();
    let mut ini = PortIni::load(&path);
    let mut changed = false;
    for (k, v) in lines {
        changed |= ini.set(k, v);
    }
    if !changed {
        return false;
    }
    match ini.save(&path) {
        Ok(()) => {
            eprintln!("controls: {} line(s) -> {}", lines.len(), path.display());
            true
        }
        Err(e) => {
            eprintln!("controls: cannot write {}: {e}", path.display());
            false
        }
    }
}

/// The rows of `device` with nothing plugged in, for tests.
#[cfg(test)]
pub fn rows_of(device: Device) -> Vec<Row> {
    use melee_platform::pad_read::{GamepadSource, InputMode};
    let mut pads = PadSystem::build(InputMode::Devices, None, GamepadSource::Fixed(Default::default()), None);
    pads.set_ignore_adapter(true);
    build(&State::new(), &pads, device)
}
