//! The CONTROLS page's live views (controls_page.rs opens them from its rows; settings_overlay.rs draws them in its
//! panel's body and hands them the presses):
//! * **Sticks and triggers** (a gamepad family): the control stick's gate with the deadzone and full-push rings, the
//!   live dot and where the stick has reached; the C-stick with its deadzone; L and R bars that fill with the press,
//!   marked where the shield starts and where the digital click registers, coloured by what the game got; the raw
//!   values beside the game's. Up / down picks Deadzone, Full push or Trigger press, left / right moves it (the
//!   profile values the page's rows always set).
//! * **Input check** (a GameCube controller on the adapter): the same drawing, the game's values only, no settings:
//!   GC input reaches the game console-exact (adapter/decode.rs).
//! * **Calibrate stick** (a gamepad family): let go of everything (the rest drift), each of the eight directions
//!   (hold it, A; B steps back), then trace the rim (the real reach); the result is written as the family's
//!   `stick_deadzone` / `stick_radius` (and `cstick_deadzone`, only ever raised).
//!
//! Input safety: the views only read (PadSystem::last_raw, the tick's pads) and write the existing profile values
//! through controls_page::write_profile, the rows' own path. Nothing here is on the sim path.
use crate::controls_page::{self as cp, State};
use melee_gx::ui::Atlas;
use melee_modhost::ui::cmd::{self as cmd, Batch, Pen};
use melee_platform::aurora::NativeButton;
use melee_platform::controls::{self as ctl, Device};
use melee_platform::pad::*;
use melee_platform::profiles::{Family, Profile, Target};
use melee_platform::{PadSystem, Source};
use melee_types::PADStatus;

// gd-ui-v1 text roles (cmd::ROLES), as settings_overlay.rs's
const ROLE_VALUE: i32 = 1;
const ROLE_BODY: i32 = 2;
/// Small sentence-case text (the label role is capitals) and the raw values' monospace, both 11 px.
const SMALL: i32 = ROLE_VALUE | 11 << 16;
const MONO: i32 = ROLE_VALUE | cmd::TEXT_MONO | 11 << 16;

/// Sectors the live view keeps the stick's reach in.
pub const TRACE: usize = 32;
/// Ticks the rest step samples the sticks for.
pub const SETTLE_TICKS: u32 = 45;
/// The GameCube view's stick scale: raw units from the origin at the view's edge, and a stock gate's notch.
const GC_VIEW: f32 = 110.0;
const GC_NOTCH: f32 = 100.0;
/// The full-push colour (the dot at the rim, the click marker), the C-stick's yellow.
const YELLOW: u32 = 0xF2C94C_FF;

pub enum View {
    Live(Live),
    Calib(Calib),
}

/// Sticks and triggers / input check.
pub struct Live {
    /// The setting up / down picks: 0 deadzone, 1 full push, 2 trigger press.
    pub sel: usize,
    /// Ticks B has been held (the input check's way back).
    pub hold_b: u32,
    /// The control stick's furthest reach per sector since the view opened.
    pub reach: [f32; TRACE],
}

/// A step of guided recalibration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// Let go of everything, then A.
    Rest,
    /// Sampling the rest (ticks left).
    Settle(u32),
    /// Hold [`ctl::DIRECTIONS`]`[i]`, then A.
    Dir(usize),
    /// Trace the rim, then A.
    Rim,
    /// The values; A saves them.
    Done(ctl::Calibrated),
}

pub struct Calib {
    pub step: Step,
    pub m: ctl::Measured,
}

impl View {
    pub fn live() -> View {
        View::Live(Live { sel: 0, hold_b: 0, reach: [0.0; TRACE] })
    }
    pub fn calib() -> View {
        View::Calib(Calib { step: Step::Rest, m: ctl::Measured::default() })
    }
}

/// What the views draw, taken each tick.
#[derive(Clone, Copy)]
pub struct Snap {
    pub device: Device,
    /// The port the device plays on.
    pub port: Option<usize>,
    /// A gamepad's own values (x, y up, -1..1; triggers 0..1); None for a GameCube controller (its values are the game's).
    pub raw: Option<Raw>,
    /// What the game gets from that port this tick.
    pub out: PADStatus,
    pub rings: Rings,
    /// The port plays with a profile other than the family's own section (a `[port N]` choice, a `match_name`
    /// profile): the views' changes would not reach it, so they say so instead of writing.
    pub other_profile: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Raw {
    pub l: (f32, f32),
    pub c: (f32, f32),
    pub tl: f32,
    pub tr: f32,
}

/// The settings that shape a gamepad's input, as fractions of the raw travel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rings {
    pub dz: f32,
    pub radius: f32,
    pub cdz: f32,
    /// Trigger travel read as none.
    pub tdz: f32,
    /// Where analog L / R also clicks (0: never).
    pub click: f32,
    /// The left / right trigger feeds an L / R travel (bound to another button it does not).
    pub feeds: [bool; 2],
    /// From a controller profile (false: Aurora's mapping, no profile for the pad).
    pub profile: bool,
    /// The stick deadzones are per axis (Aurora's: a cross, not a circle).
    pub axial: bool,
}

impl Rings {
    pub fn of(p: &Profile) -> Rings {
        let feeds = |b| matches!(p.target(b), Target::None | Target::Pad(PAD_TRIGGER_L | PAD_TRIGGER_R));
        Rings {
            dz: p.stick_deadzone,
            radius: p.stick_radius.min(1.0),
            cdz: p.cstick_deadzone,
            tdz: p.trigger_deadzone,
            click: p.trigger_threshold,
            feeds: [feeds(NativeButton::LeftTrigger2), feeds(NativeButton::RightTrigger2)],
            profile: true,
            axial: false,
        }
    }
    /// Aurora's mapping (aurora.rs `aurora_read`): its stick deadzones, the trigger activation.
    pub fn aurora(d: &melee_platform::aurora::DeadZones) -> Rings {
        let f = |v: u16, on: bool| if on { v as f32 / 32767.0 } else { 0.0 };
        Rings {
            dz: f(d.stick, d.use_deadzones),
            radius: 1.0,
            cdz: f(d.substick, d.use_deadzones),
            tdz: 0.0,
            // the two triggers' activations are the same in every Aurora config this port writes; the left one's is shown
            click: f(d.left_trigger_activation, d.emulate_triggers),
            feeds: [true, true],
            profile: false,
            axial: true,
        }
    }
    /// The trigger travel from which the game's byte shields ([`ctl::SHIELD_START`]).
    pub fn shield_at(&self) -> f32 {
        (ctl::SHIELD_START as f32 / 255.0).max(self.tdz)
    }
}

impl Default for Rings {
    fn default() -> Rings {
        Rings::of(&Profile::new(""))
    }
}

/// The port `device` plays on for the views, a press-to-bind and their mask: a gamepad of that family whose port the
/// game reads from it (not a slot the GC adapter took over); once picked (`prefer`) it stays while it is one, so another
/// pad of the family (player 2) never takes the view, the measurement or the mask over; a first pick takes the
/// overlay's owner if it is one, else the pad in use, else the first. A GC adapter port: the one that opened the check
/// (`prefer` / `owner`) and no other (a pad script's port stands in for one in test runs: the same console format).
pub fn device_port(pads: &PadSystem, device: Device, prefer: Option<usize>, owner: Option<usize>) -> Option<usize> {
    match device {
        Device::Pad(f) => {
            let ours = |i: usize| pads.sources[i] == Source::Gamepad && pads.last_raw[i].as_ref().is_some_and(|r| r.family == f);
            let busy = |i: usize| {
                pads.last_raw[i].as_ref().is_some_and(|g| {
                    let m = |x: i16, y: i16| mag(ctl::stick_unit(x, y));
                    !g.buttons.is_empty() || m(g.left_x, g.left_y) > 0.3 || m(g.right_x, g.right_y) > 0.3 || g.trigger_l > 9830 || g.trigger_r > 9830
                })
            };
            let cand: Vec<usize> = (0..4).filter(|&i| ours(i)).collect();
            if let Some(p) = prefer {
                // the picked pad went away (unplugged, or the adapter took its port): no other pad takes its place
                return cand.contains(&p).then_some(p);
            }
            owner
                .filter(|p| cand.contains(p))
                .or_else(|| cand.iter().copied().find(|&i| busy(i)))
                .or(cand.first().copied())
        }
        Device::GameCube => {
            let adapter: Vec<usize> = (0..4).filter(|&i| pads.sources[i] == Source::Adapter).collect();
            let cand = if adapter.is_empty() { (0..4).filter(|&i| pads.sources[i] == Source::Script).collect() } else { adapter };
            // the port that opened the check (or its pick) only: never another player's
            prefer.or(owner).filter(|p| cand.contains(p))
        }
        Device::Keyboard => None,
    }
}

/// The values the views show for `device` on its port ([`device_port`]).
pub fn take_snap(pads: &PadSystem, live: &[PADStatus; 4], device: Device, prefer: Option<usize>, owner: Option<usize>) -> Snap {
    let mut s = Snap { device, port: None, raw: None, out: PADStatus::zeroed(), rings: Rings::default(), other_profile: false };
    let port = device_port(pads, device, prefer, owner);
    match device {
        Device::Pad(f) => {
            let Some(i) = port else { return s };
            let Some(g) = pads.last_raw[i].as_ref() else { return s };
            s.port = Some(i);
            s.raw = Some(Raw {
                l: ctl::stick_unit(g.left_x, g.left_y),
                c: ctl::stick_unit(g.right_x, g.right_y),
                tl: (g.trigger_l.max(0) as f32 / 32767.0).min(1.0),
                tr: (g.trigger_r.max(0) as f32 / 32767.0).min(1.0),
            });
            s.out = live[i];
            s.rings = match pads.profiles.as_ref().and_then(|set| set.for_port(i, g)) {
                Some(p) => {
                    s.other_profile = !p.name.eq_ignore_ascii_case(f.name());
                    Rings::of(p)
                }
                None => Rings::aurora(&pads.dead_zones),
            };
        }
        Device::GameCube => {
            if let Some(i) = port {
                s.port = Some(i);
                s.out = live[i];
            }
        }
        Device::Keyboard => {}
    }
    s
}

fn mag((x, y): (f32, f32)) -> f32 {
    (x * x + y * y).sqrt()
}

/// One tick of the open view: its presses (`State::nav`, edges of PAD_* bits), its sampling, its writes.
pub fn tick(o: &mut crate::settings_overlay::Overlay, pads: &mut PadSystem, live: &[PADStatus; 4]) {
    let dev = o.controls.device.unwrap_or(Device::Keyboard);
    let snap = take_snap(pads, live, dev, o.controls.view_port, o.owner_port());
    o.controls.snap = Some(snap);
    o.controls.view_port = snap.port;
    let nav = std::mem::take(&mut o.controls.nav);
    let kb = std::mem::take(&mut o.controls.nav_kb);
    let leave = nav & PAD_BUTTON_START != 0;
    let Some(view) = o.controls.view.as_mut() else { return };
    match view {
        View::Live(v) => {
            if let Some(r) = snap.raw {
                let m = mag(r.l);
                if m > 0.05 {
                    let s = ctl::sector(r.l.0, r.l.1, TRACE);
                    v.reach[s] = v.reach[s].max(m.min(1.0));
                }
            }
            if dev == Device::GameCube {
                // the input check shows B and Start too: Escape, or B held a second, goes back
                // B held on the checked port (the one that opened it), not any port's
                let held = snap.port.is_some_and(|i| live[i].err == PAD_ERR_NONE && live[i].button & PAD_BUTTON_B != 0);
                v.hold_b = if held { v.hold_b + 1 } else { 0 };
                // nothing to check: the pad that opened it leaves at once
                let nothing = snap.port.is_none() && (leave || nav & PAD_BUTTON_B != 0);
                if nothing || kb & PAD_BUTTON_B != 0 || v.hold_b >= 60 {
                    o.controls.view = None;
                }
                return;
            }
            if leave || nav & PAD_BUTTON_B != 0 {
                o.controls.view = None;
                return;
            }
            let Device::Pad(f) = dev else { return };
            if nav & PAD_BUTTON_UP != 0 {
                v.sel = (v.sel + 2) % 3;
            }
            if nav & PAD_BUTTON_DOWN != 0 {
                v.sel = (v.sel + 1) % 3;
            }
            let d = if nav & PAD_BUTTON_RIGHT != 0 { 1 } else if nav & PAD_BUTTON_LEFT != 0 { -1 } else { 0 };
            if d != 0 && snap.other_profile {
                o.set_notice("This port has its own profile");
            } else if d != 0 && snap.port.is_some() {
                let sel = v.sel;
                step_setting(o, pads, f, &snap.rings, sel, d);
            }
        }
        View::Calib(c) => {
            if leave {
                o.controls.view = None;
                return;
            }
            let Device::Pad(f) = dev else {
                o.controls.view = None;
                return;
            };
            let Some(raw) = snap.raw else {
                if nav & PAD_BUTTON_B != 0 {
                    o.controls.view = None;
                }
                return;
            };
            let (a, b) = (nav & PAD_BUTTON_A != 0, nav & PAD_BUTTON_B != 0);
            let mut notice: Option<String> = None;
            match c.step {
                Step::Rest if b => {
                    o.controls.view = None;
                    return;
                }
                Step::Rest if a => {
                    c.m.rest = 0.0;
                    c.m.c_rest = 0.0;
                    c.step = Step::Settle(SETTLE_TICKS);
                }
                Step::Settle(_) if b => c.step = Step::Rest,
                Step::Settle(n) => {
                    if mag(raw.l) > 0.5 || mag(raw.c) > 0.5 {
                        // a stick was moved: the rest is not a rest
                        c.step = Step::Rest;
                        notice = Some("Let go of everything".into());
                    } else {
                        c.m.rest = c.m.rest.max(mag(raw.l));
                        c.m.c_rest = c.m.c_rest.max(mag(raw.c));
                        c.step = if n <= 1 { Step::Dir(0) } else { Step::Settle(n - 1) };
                        if n <= 1 && c.m.rest.max(c.m.c_rest) > ctl::DRIFT_MAX {
                            // past what the deadzone choices can cover: the stick is worn, the values stop at 30%
                            notice = Some("Drifts a lot: deadzone capped".into());
                        }
                    }
                }
                Step::Dir(i) if b => c.step = if i == 0 { Step::Rest } else { Step::Dir(i - 1) },
                Step::Dir(i) if a => match ctl::direction_sample(i, raw.l.0, raw.l.1) {
                    Ok(r) => {
                        c.m.reach[i] = r;
                        if i + 1 < 8 {
                            c.step = Step::Dir(i + 1);
                        } else {
                            c.m.rim = [0.0; ctl::RIM_SECTORS];
                            c.step = Step::Rim;
                        }
                    }
                    Err(ctl::SampleErr::Further) => notice = Some("Push it all the way".into()),
                    Err(ctl::SampleErr::Direction) => notice = Some(format!("That's not {}", ctl::DIRECTIONS[i].0)),
                },
                Step::Rim if b => c.step = Step::Dir(7),
                Step::Rim => {
                    if mag(raw.l) > 0.3 {
                        let s = ctl::sector(raw.l.0, raw.l.1, ctl::RIM_SECTORS);
                        c.m.rim[s] = c.m.rim[s].max(mag(raw.l).min(1.0));
                    }
                    if a {
                        if ctl::rim_traced(&c.m.rim) {
                            c.step = Step::Done(ctl::calibrate(&c.m));
                        } else {
                            notice = Some("Go all the way around".into());
                        }
                    }
                }
                Step::Done(_) if b => {
                    c.m.rim = [0.0; ctl::RIM_SECTORS];
                    c.step = Step::Rim;
                }
                Step::Done(_) if a && snap.other_profile => notice = Some("This port has its own profile".into()),
                Step::Done(r) if a => {
                    let save = o.save || o.controls.bindings_file.is_some();
                    let mut p = o.controls.own_profile(f).unwrap_or_else(|| Profile::builtin(f));
                    p.stick_deadzone = r.deadzone as f32 / 100.0;
                    p.stick_radius = r.radius as f32 / 100.0;
                    p.cstick_deadzone = p.cstick_deadzone.max(r.c_deadzone as f32 / 100.0);
                    cp::write_profile(&mut o.controls, pads, f, Some(&p), save);
                    eprintln!("controls: {} calibrated: deadzone {}%, full push {}%, C-stick deadzone {}%", f.name(), r.deadzone, r.radius, ctl::pct(p.cstick_deadzone));
                    o.controls.view = Some(View::live());
                    o.set_notice("Calibrated");
                    return;
                }
                _ => {}
            }
            if let Some(n) = notice {
                o.set_notice(&n);
            }
        }
    }
}

/// Move setting `sel` (0 deadzone, 1 full push, 2 trigger press) one step from what the pad uses now (`rings`), into
/// the family's own profile (the built-in one when it has none yet).
fn step_setting(o: &mut crate::settings_overlay::Overlay, pads: &mut PadSystem, f: Family, rings: &Rings, sel: usize, d: i32) {
    let mut p = o.controls.own_profile(f).unwrap_or_else(|| Profile::builtin(f));
    match sel {
        0 => p.stick_deadzone = (ctl::pct(rings.dz) + d).clamp(*ctl::DEADZONE_PCT.start(), *ctl::DEADZONE_PCT.end()) as f32 / 100.0,
        1 => p.stick_radius = (ctl::pct(rings.radius) + d).clamp(*ctl::RADIUS_PCT.start(), *ctl::RADIUS_PCT.end()) as f32 / 100.0,
        _ => p.trigger_threshold = next_threshold(ctl::pct(rings.click), d) as f32 / 100.0,
    }
    let save = o.save || o.controls.bindings_file.is_some();
    cp::write_profile(&mut o.controls, pads, f, Some(&p), save);
}

/// The trigger press choice one step from `cur` percent (pure, tested): from a value between choices (Aurora's 95%
/// is one) the next choice that way; no wrap, Off (0) is the low end.
pub fn next_threshold(cur: i32, d: i32) -> i32 {
    let t = ctl::threshold_pcts();
    let i = if d > 0 { t.iter().position(|&v| v > cur).unwrap_or(t.len() - 1) } else { t.iter().rposition(|&v| v < cur).unwrap_or(0) };
    t[i]
}

/// The view's line under the panel's rule (in place of a row's help).
pub fn hint(st: &State) -> String {
    match st.view.as_ref() {
        Some(View::Live(_)) if st.device == Some(Device::GameCube) => "Hold B to go back. Or press Esc.".into(),
        Some(View::Live(_)) => "Up, down: pick. Left, right: change. B: back.".into(),
        Some(View::Calib(c)) => match c.step {
            Step::Rest => "A: start. B: back.".into(),
            Step::Settle(_) => "Hold still...".into(),
            Step::Dir(_) | Step::Rim => "A: next. B: back.".into(),
            Step::Done(_) => "A: save. B: the rim again.".into(),
        },
        None => String::new(),
    }
}

/// The colours the views use, and the font of their words (a role's bits).
#[derive(Clone, Copy)]
pub struct Ink {
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub div: u32,
    pub font: i32,
}

fn with_alpha(c: u32, a: u32) -> u32 {
    c & 0xFFFF_FF00 | a
}

fn disc(b: &mut Batch, p: &Pen, cx: f32, cy: f32, r: f32, rgba: u32) {
    b.shape(p, melee_gx::ui::SHAPE_BOX, cx - r, cy - r, 2.0 * r, 2.0 * r, r, 0.0, 0.0, rgba, 0);
}

fn ring(b: &mut Batch, p: &Pen, cx: f32, cy: f32, r: f32, w: f32, rgba: u32) {
    if r > w {
        b.shape(p, melee_gx::ui::SHAPE_BOX, cx - r, cy - r, 2.0 * r, 2.0 * r, r, w, 0.0, 0, rgba);
    }
}

/// A `w` thick line from (x0, y0) to (x1, y1) (a rect turned about its start).
fn line(b: &mut Batch, a: &Atlas, p: &Pen, (x0, y0): (f32, f32), (x1, y1): (f32, f32), w: f32, rgba: u32) {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.5 {
        return;
    }
    let mut q = *p;
    q.rot = dy.atan2(dx);
    q.piv = [x0, y0];
    b.rect(&q, a, x0, y0 - w * 0.5, len, w, rgba, 0.0);
}

/// A stick's drawing: a round or octagonal gate of radius `r` about (cx, cy), the settings' rings, the reach trace,
/// the live dot.
struct StickPic<'a> {
    cx: f32,
    cy: f32,
    r: f32,
    octagon: bool,
    /// The gate's radius as a fraction of `r` (the GameCube view keeps headroom past the notches).
    gate: f32,
    /// The deadzone is per axis (a cross).
    axial: bool,
    /// (deadzone, full push) as fractions of the travel; the highlighted one (0 / 1), if any.
    rings: Option<(f32, f32, Option<usize>)>,
    trace: &'a [f32],
    /// The dot (x, y up, of the travel) and its colour.
    dot: Option<((f32, f32), u32)>,
}

fn draw_stick(b: &mut Batch, a: &Atlas, p: &Pen, k: Ink, s: &StickPic) {
    let (cx, cy, r) = (s.cx, s.cy, s.r);
    disc(b, p, cx, cy, r + 4.0, with_alpha(k.div, 0x90));
    line(b, a, p, (cx - r, cy), (cx + r, cy), 1.0, with_alpha(k.muted, 0x40));
    line(b, a, p, (cx, cy - r), (cx, cy + r), 1.0, with_alpha(k.muted, 0x40));
    let g = r * s.gate;
    if s.octagon {
        let v: Vec<(f32, f32)> = ctl::DIRECTIONS.iter().map(|d| (cx + d.1 * g, cy - d.2 * g)).collect();
        for i in 0..8 {
            line(b, a, p, v[i], v[(i + 1) % 8], 2.0, k.muted);
        }
    } else {
        ring(b, p, cx, cy, g, 2.0, k.muted);
    }
    if let Some((dz, full, hi)) = s.rings {
        // the deadzone: filled (travel read as neutral; Aurora's is per axis, a cross); the full push: a ring
        let fill = with_alpha(k.muted, if hi == Some(0) { 0x90 } else { 0x50 });
        if s.axial {
            b.rect(p, a, cx - r, cy - dz * r, 2.0 * r, 2.0 * dz * r, fill, 0.0);
            b.rect(p, a, cx - dz * r, cy - r, 2.0 * dz * r, 2.0 * r, fill, 0.0);
        } else {
            disc(b, p, cx, cy, dz * r, fill);
            if hi == Some(0) {
                ring(b, p, cx, cy, dz * r, 1.5, k.accent);
            }
        }
        ring(b, p, cx, cy, full * r, if hi == Some(1) { 2.5 } else { 1.5 }, if hi == Some(1) { k.accent } else { with_alpha(k.accent, 0xA0) });
    }
    let n = s.trace.len();
    for (i, &m) in s.trace.iter().enumerate() {
        if m > 0.05 {
            let ang = i as f32 / n as f32 * std::f32::consts::TAU;
            disc(b, p, cx + ang.sin() * m * r, cy - ang.cos() * m * r, 1.5, with_alpha(k.text, 0xB0));
        }
    }
    if let Some(((x, y), c)) = s.dot {
        let (dx, dy) = (cx + x.clamp(-1.0, 1.0) * r, cy - y.clamp(-1.0, 1.0) * r);
        line(b, a, p, (cx, cy), (dx, dy), 2.0, with_alpha(c, 0x70));
        disc(b, p, dx, dy, 6.0, c);
        ring(b, p, dx, dy, 6.0, 1.0, 0x000000_A0);
    }
}

/// A trigger bar: `fill` of the travel, the shield and click markers (fractions; None: not drawn), `c` the fill.
#[allow(clippy::too_many_arguments)]
fn draw_trigger(b: &mut Batch, a: &Atlas, p: &Pen, k: Ink, x: f32, y: f32, w: f32, h: f32, fill: f32, shield: Option<f32>, click: Option<f32>, c: u32, label: &str) {
    b.rect(p, a, x, y, w, h, with_alpha(k.div, 0xC0), 0.0);
    let f = fill.clamp(0.0, 1.0) * h;
    b.rect(p, a, x, y + h - f, w, f, c, 0.0);
    if let Some(s) = shield {
        b.rect(p, a, x - 3.0, y + h - s * h - 1.0, w + 6.0, 2.0, k.text, 0.0);
    }
    if let Some(cl) = click.filter(|&c| c > 0.0) {
        b.rect(p, a, x - 3.0, y + h - cl * h - 1.0, w + 6.0, 2.0, YELLOW, 0.0);
    }
    b.text(p, a, x + w * 0.5, y + h + 4.0, cmd::ROLE_LABEL | k.font, k.text, cmd::ALIGN_CENTER, 0.0, label);
}

/// A stick dot's colour: grey while the game reads it as neutral, yellow past the full-push ring, else the text colour.
fn dot_colour(k: Ink, out: (i8, i8), full: bool) -> u32 {
    if out == (0, 0) {
        0x8C8C8C_FF
    } else if full {
        YELLOW
    } else {
        k.text
    }
}

/// A trigger's fill colour from the game's byte and button: muted, the accent once it shields, yellow on the click.
fn trigger_colour(k: Ink, byte: u8, clicked: bool) -> u32 {
    if clicked {
        YELLOW
    } else if byte >= ctl::SHIELD_START {
        k.accent
    } else {
        with_alpha(k.muted, 0xC0)
    }
}

/// A 0..1 travel as `.42` (`1.0` at the end).
fn frac(v: f32) -> String {
    if v >= 0.995 { "1.0".into() } else { format!("{:.2}", v)[1..].to_string() }
}

fn signed(v: f32) -> String {
    format!("{}{:.2}", if v < 0.0 { "-" } else { "+" }, v.abs())
}

/// Draw the open view into the panel's body (x, y, w, h).
#[allow(clippy::too_many_arguments)]
pub fn draw(st: &State, b: &mut Batch, a: &Atlas, p: &Pen, k: Ink, x: f32, y: f32, w: f32, h: f32) {
    let Some(view) = st.view.as_ref() else { return };
    let Some(s) = st.snap.as_ref() else { return };
    // nothing past the panel's body
    let mut clip = *p;
    clip.push_clip(x, y - 4.0, w, h + 4.0);
    let p = &clip;
    let small = |b: &mut Batch, tx: f32, ty: f32, c: u32, align: i32, t: &str| b.text(p, a, tx, ty, SMALL | k.font, c, align, 0.0, t);
    let cap = |b: &mut Batch, tx: f32, ty: f32, c: u32, t: &str| b.text(p, a, tx, ty, cmd::ROLE_LABEL | k.font, c, cmd::ALIGN_LEFT, 0.0, t);
    let mono = |b: &mut Batch, tx: f32, ty: f32, c: u32, t: &str| b.text(p, a, tx, ty, MONO, c, cmd::ALIGN_LEFT, 0.0, t);
    let name = s.device.label();
    match view {
        View::Live(v) => {
            let gc = s.device == Device::GameCube;
            cap(b, x + 14.0, y, k.accent, if gc { "INPUT CHECK" } else { "STICKS AND TRIGGERS" });
            small(b, x + w - 14.0, y, k.muted, cmd::ALIGN_RIGHT, &match s.port {
                Some(i) => format!("{name}  P{}", i + 1),
                None => format!("{name}: not connected"),
            });
            let top = y + 18.0;
            let o = s.out;
            let hi = Some(v.sel).filter(|&i| i < 2 && !gc);
            // the control stick
            let (stick, cstick, tl, tr) = match s.raw {
                Some(r) => (r.l, r.c, r.tl, r.tr),
                None => {
                    let u = |v: i8| v as f32 / GC_VIEW;
                    ((u(o.stickX), u(o.stickY)), (u(o.substickX), u(o.substickY)), o.triggerLeft as f32 / 255.0, o.triggerRight as f32 / 255.0)
                }
            };
            let connected = s.port.is_some();
            let octagon = gc || matches!(s.device, Device::Pad(Family::Phob));
            let gate = if gc { GC_NOTCH / GC_VIEW } else { 1.0 };
            let axial = !gc && s.rings.axial;
            let sp = StickPic {
                cx: x + 82.0,
                cy: top + 66.0,
                r: 60.0,
                octagon,
                gate,
                axial,
                rings: (!gc).then_some((s.rings.dz, s.rings.radius, hi)),
                trace: if gc { &[] } else { &v.reach },
                dot: connected.then(|| (stick, dot_colour(k, (o.stickX, o.stickY), !gc && mag(stick) >= s.rings.radius - 0.005))),
            };
            draw_stick(b, a, p, k, &sp);
            small(b, sp.cx, top + 132.0, k.muted, cmd::ALIGN_CENTER, "Control stick");
            let cp_ = StickPic {
                cx: x + 196.0,
                cy: top + 46.0,
                r: 38.0,
                octagon,
                gate,
                axial,
                rings: (!gc).then_some((s.rings.cdz, 1.0, None)),
                trace: &[],
                dot: connected.then(|| (cstick, dot_colour(k, (o.substickX, o.substickY), false))),
            };
            draw_stick(b, a, p, k, &cp_);
            small(b, cp_.cx, top + 92.0, k.muted, cmd::ALIGN_CENTER, "C-stick");
            // the triggers
            let (ll, rl) = match s.device {
                Device::Pad(f) => (ctl::source_label(f, NativeButton::LeftTrigger2), ctl::source_label(f, NativeButton::RightTrigger2)),
                _ => ("L", "R"),
            };
            let (bx, by, bw, bh) = (x + 264.0, top + 6.0, 16.0, 112.0);
            let shield = |i: usize| (gc || s.rings.feeds[i]).then(|| if gc { ctl::SHIELD_START as f32 / 255.0 } else { s.rings.shield_at() });
            let click = |i: usize| (!gc && s.rings.feeds[i]).then_some(s.rings.click);
            if connected {
                draw_trigger(b, a, p, k, bx, by, bw, bh, tl, shield(0), click(0), trigger_colour(k, o.triggerLeft, o.button & PAD_TRIGGER_L != 0), ll);
                draw_trigger(b, a, p, k, bx + 38.0, by, bw, bh, tr, shield(1), click(1), trigger_colour(k, o.triggerRight, o.button & PAD_TRIGGER_R != 0), rl);
            } else {
                draw_trigger(b, a, p, k, bx, by, bw, bh, 0.0, shield(0), click(0), 0, ll);
                draw_trigger(b, a, p, k, bx + 38.0, by, bw, bh, 0.0, shield(1), click(1), 0, rl);
            }
            // the settings (a gamepad) or the GameCube note
            let mut ly = top + 150.0;
            if gc {
                small(b, x + 14.0, ly, k.text, cmd::ALIGN_LEFT, "Reaches the game as read: nothing to set.");
                ly += 16.0;
                small(b, x + 14.0, ly, k.muted, cmd::ALIGN_LEFT, "White mark: the shield starts. Yellow: clicked.");
                ly += 22.0;
            } else {
                let own = st.own_section;
                let tag = if own { "" } else { "  (default)" };
                let rows: [(&str, String, u32); 3] = [
                    ("Deadzone", format!("{}%", ctl::pct(s.rings.dz)), with_alpha(k.muted, 0xC0)),
                    ("Full push", format!("{}%", ctl::pct(s.rings.radius)), k.accent),
                    ("Trigger press", if s.rings.click > 0.0 { format!("{}%", ctl::pct(s.rings.click)) } else { "Off".into() }, YELLOW),
                ];
                for (i, (label, val, sw)) in rows.iter().enumerate() {
                    let sel = i == v.sel;
                    if sel {
                        b.rect(p, a, x + 8.0, ly - 3.0, w - 16.0, 18.0, with_alpha(k.accent, 0x38), 0.0);
                        b.rect(p, a, x + 8.0, ly - 3.0, 3.0, 18.0, k.accent, 0.0);
                    }
                    disc(b, p, x + 22.0, ly + 6.5, 4.0, *sw);
                    b.text(p, a, x + 34.0, ly, ROLE_BODY | k.font, if sel { k.text } else { with_alpha(k.text, 0xC0) }, cmd::ALIGN_LEFT, 0.0, label);
                    let shown = if sel { format!("◀ {val}{tag} ▶") } else { val.clone() };
                    b.text(p, a, x + w - 16.0, ly, ROLE_VALUE | k.font, if sel { k.accent } else { k.text }, cmd::ALIGN_RIGHT, 0.0, &shown);
                    ly += 18.0;
                }
                ly += 4.0;
            }
            // the raw values beside the game's: a stick that never reaches its gate is worn, one that reaches it and
            // still reads short is a setting
            b.rect(p, a, x + 10.0, ly - 3.0, w - 20.0, 1.0, k.div, 0.0);
            cap(b, x + 14.0, ly + 1.0, k.accent, if gc { "GAME INPUT" } else { "RAW INPUT" });
            ly += 15.0;
            if !connected {
                small(b, x + 14.0, ly, k.muted, cmd::ALIGN_LEFT, "No controller of this kind is connected.");
                return;
            }
            if let Some(r) = s.raw {
                let reach = v.reach.iter().copied().filter(|&m| m > 0.5).fold(f32::MAX, f32::min);
                mono(b, x + 14.0, ly, k.text, &format!("Raw   {} {}  C {} {}  {ll:>2} {}  {rl:>2} {}", signed(r.l.0), signed(r.l.1), signed(r.c.0), signed(r.c.1), frac(r.tl), frac(r.tr)));
                mono(b, x + 14.0, ly + 14.0, k.muted, &format!("Game  {:+5} {:+5}  C {:+5} {:+5}   L {:3}   R {:3}", o.stickX, o.stickY, o.substickX, o.substickY, o.triggerLeft, o.triggerRight));
                let line = if v.reach.iter().filter(|&&m| m > 0.5).count() >= TRACE - 2 {
                    format!("Least reach around the rim: {}%", ctl::pct(reach))
                } else {
                    "Roll the stick to see its reach.".into()
                };
                small(b, x + w - 14.0, ly - 14.0, k.muted, cmd::ALIGN_RIGHT, &line);
            } else {
                mono(b, x + 14.0, ly, k.text, &format!("Stick {:+4} {:+4}   C {:+4} {:+4}   L {:3}  R {:3}", o.stickX, o.stickY, o.substickX, o.substickY, o.triggerLeft, o.triggerRight));
                let held: Vec<&str> = PRESS_NAMES.iter().filter(|(bit, _)| o.button & bit != 0).map(|(_, n)| *n).collect();
                small(b, x + 14.0, ly + 14.0, k.muted, cmd::ALIGN_LEFT, &format!("Buttons: {}", if held.is_empty() { "none".to_string() } else { held.join(" ") }));
            }
        }
        View::Calib(c) => {
            cap(b, x + 14.0, y, k.accent, "CALIBRATE STICK");
            small(b, x + w - 14.0, y, k.muted, cmd::ALIGN_RIGHT, &match s.port {
                Some(i) => format!("{name}  P{}", i + 1),
                None => format!("{name}: not connected"),
            });
            let top = y + 18.0;
            let (cx, cy, r) = (x + 100.0, top + 92.0, 78.0);
            let octagon = matches!(s.device, Device::Pad(Family::Phob));
            let rim: Vec<f32> = c.m.rim.to_vec();
            let (title, body): (String, Vec<String>) = match c.step {
                Step::Rest => ("Let go of everything".into(), vec!["Sticks and triggers".into(), "at rest, then A.".into()]),
                Step::Settle(_) => ("Hold still".into(), vec!["Measuring the rest...".into()]),
                Step::Dir(i) => (format!("{} of 8: {}", i + 1, ctl::DIRECTIONS[i].0), vec!["Hold the stick there,".into(), "then press A.".into()]),
                Step::Rim => ("Trace the rim".into(), vec!["Roll the stick around".into(), "the edge, then A.".into()]),
                Step::Done(r) => ("Done".into(), vec![format!("Weakest: {} {}%", ctl::DIRECTIONS[r.weakest.0].0, r.weakest.1)]),
            };
            let rings = match c.step {
                Step::Done(r) => Some((r.deadzone as f32 / 100.0, r.radius as f32 / 100.0, None)),
                _ => None,
            };
            let trace: &[f32] = if matches!(c.step, Step::Rim | Step::Done(_)) { &rim } else { &[] };
            let dot = s.raw.map(|raw| (raw.l, if matches!(c.step, Step::Settle(_)) { k.accent } else { k.text }));
            draw_stick(b, a, p, k, &StickPic { cx, cy, r, octagon, gate: 1.0, axial: false, rings, trace, dot });
            // the eight notches: done, asked now (the arrow points there), still to come
            if let Step::Dir(now) = c.step {
                let (_, dx, dy) = ctl::DIRECTIONS[now];
                let blink = st.blink / 15 % 2 == 0;
                line(b, a, p, (cx + dx * 14.0, cy - dy * 14.0), (cx + dx * (r - 20.0), cy - dy * (r - 20.0)), 4.0, with_alpha(YELLOW, 0xD0));
                let tip = (cx + dx * (r - 16.0), cy - dy * (r - 16.0));
                let mut q = *p;
                q.rot = (-dy).atan2(dx) + std::f32::consts::FRAC_PI_4;
                q.piv = [tip.0, tip.1];
                b.shape(&q, melee_gx::ui::SHAPE_BOX, tip.0 - 6.0, tip.1 - 6.0, 12.0, 12.0, 1.0, 0.0, 0.0, if blink { YELLOW } else { with_alpha(YELLOW, 0x90) }, 0);
            }
            if matches!(c.step, Step::Dir(_) | Step::Rim | Step::Done(_)) {
                for (i, d) in ctl::DIRECTIONS.iter().enumerate() {
                    let done = match c.step {
                        Step::Dir(now) => i < now,
                        _ => true,
                    };
                    let m = if done && c.m.reach[i] > 0.0 { c.m.reach[i] } else { 1.0 };
                    disc(b, p, cx + d.1 * m * r, cy - d.2 * m * r, 3.0, if done { k.accent } else { with_alpha(k.muted, 0xA0) });
                }
            }
            // the step's words, right of the gate
            let tx = x + 194.0;
            b.text(p, a, tx, top + 30.0, ROLE_VALUE | k.font, k.text, cmd::ALIGN_LEFT, w - 204.0, &title);
            for (i, l) in body.iter().enumerate() {
                small(b, tx, top + 50.0 + i as f32 * 14.0, k.muted, cmd::ALIGN_LEFT, l);
            }
            match c.step {
                Step::Settle(n) => {
                    let f = 1.0 - n as f32 / SETTLE_TICKS as f32;
                    b.rect(p, a, tx, top + 84.0, 120.0, 4.0, k.div, 0.0);
                    b.rect(p, a, tx, top + 84.0, 120.0 * f, 4.0, k.accent, 0.0);
                }
                Step::Rim => {
                    let n = c.m.rim.iter().filter(|&&m| m > 0.5).count();
                    small(b, tx, top + 84.0, k.muted, cmd::ALIGN_LEFT, &format!("Traced {} of {}", n, ctl::RIM_SECTORS));
                }
                Step::Done(r) => {
                    small(b, tx, top + 84.0, k.text, cmd::ALIGN_LEFT, &format!("Deadzone {}%", r.deadzone));
                    small(b, tx, top + 100.0, k.text, cmd::ALIGN_LEFT, &format!("Full push {}%", r.radius));
                    small(b, tx, top + 116.0, k.muted, cmd::ALIGN_LEFT, &format!("C-stick: at least {}%", r.c_deadzone));
                }
                _ => {}
            }
            // the steps as pips under the gate: rest, eight directions, rim
            let at = match c.step {
                Step::Rest | Step::Settle(_) => 0,
                Step::Dir(i) => 1 + i,
                Step::Rim => 9,
                Step::Done(_) => 10,
            };
            for i in 0..10 {
                let px = x + 30.0 + i as f32 * 16.0;
                b.rect(p, a, px, top + 186.0, 12.0, 4.0, if i < at { k.accent } else if i == at { k.text } else { k.div }, 0.0);
            }
            if s.raw.is_none() {
                small(b, tx, top + 130.0, k.muted, cmd::ALIGN_LEFT, "Not connected.");
            }
        }
    }
}

/// The GameCube buttons the input check names when held.
const PRESS_NAMES: [(u16, &str); 12] = [
    (PAD_BUTTON_A, "A"),
    (PAD_BUTTON_B, "B"),
    (PAD_BUTTON_X, "X"),
    (PAD_BUTTON_Y, "Y"),
    (PAD_TRIGGER_Z, "Z"),
    (PAD_TRIGGER_L, "L"),
    (PAD_TRIGGER_R, "R"),
    (PAD_BUTTON_START, "Start"),
    (PAD_BUTTON_UP, "D-Up"),
    (PAD_BUTTON_DOWN, "D-Down"),
    (PAD_BUTTON_LEFT, "D-Left"),
    (PAD_BUTTON_RIGHT, "D-Right"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rings_follow_the_profile_and_aurora() {
        let mut p = Profile::builtin(Family::XInput);
        p.stick_radius = 0.9;
        p.trigger_deadzone = 0.3;
        let r = Rings::of(&p);
        assert_eq!((r.dz, r.radius, r.click, r.feeds), (0.08, 0.9, 0.85, [true, true]));
        assert_eq!(r.shield_at(), 0.3, "a trigger deadzone past the shield start moves it");
        p.trigger_deadzone = 0.0;
        assert!((Rings::of(&p).shield_at() - 43.0 / 255.0).abs() < 1e-6);
        // a trigger bound to Z feeds no travel: no markers
        ctl::bind_pad(&mut p, 4, Some(NativeButton::LeftTrigger2));
        assert_eq!(Rings::of(&p).feeds, [false, true]);
        assert_eq!((next_threshold(85, -1), next_threshold(85, 1), next_threshold(95, -1), next_threshold(95, 1)), (80, 90, 90, 100));
        assert_eq!((next_threshold(97, 1), next_threshold(100, 1), next_threshold(30, -1), next_threshold(0, -1), next_threshold(0, 1)), (100, 100, 0, 0, 30));
        let a = Rings::aurora(&melee_platform::aurora::DeadZones::default());
        assert!(!a.profile && (a.dz - 8000.0 / 32767.0).abs() < 1e-6 && (a.click - 31150.0 / 32767.0).abs() < 1e-6);
    }
}
