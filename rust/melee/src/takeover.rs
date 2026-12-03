//! "Take over from here" (postgame suite, private coach feature; off by default, never in ranked or online).
//!
//! While a `.slp` replay plays (`melee play --slp FILE`), the owner presses a pad chord and gets his character at that
//! exact frame in a normal playable session; the opponent goes on as its recorded inputs, the native behaviour model
//! (GMBEHV01 through the M2 macros, `sim_macros::PolicyDriver`) or a level-9 CPU. Another chord rewinds to the takeover
//! frame (a snapshot load), as many times as wanted. Replay controls: pause, frame step, back/forward 5 s (seek
//! snapshots every 300 ticks), jump to the next lowlight of a `--moments FILE` (CF/REQ/score JSON: its "frame" keys).
//!
//! Controls (the owner's pad; chords use Z so no gameplay input is lost except Z on that one frame):
//! * replay: Z + D-pad up take over · Start pause · D-pad left / right back / forward 5 s (paused: right steps one
//!   frame) · Z + D-pad right next lowlight;
//! * your control: Z + D-pad down rewind to the takeover frame · Start pause (not passed to the game).
//!
//! Enabled by `MELEE_TAKEOVER=1` or settings.cfg `takeover=1` (Settings -> OVERLAYS); refused in ranked. Opponent
//! mode `MELEE_TAKEOVER_OPP=recorded|model|cpu` (default model, recorded without a behaviour model), its rating
//! `MELEE_TAKEOVER_RATING` (default 1500). Own port: `MELEE_TAKEOVER_PORT=1..4`, else the replay port whose connect code
//! is `MELEE_TAKEOVER_CODE` / the Slippi user's code, else the first player. A takeover is a local offline session: no
//! .slp is written, the memory card is not touched, no netplay path runs. Tests drive it with `MELEE_PAD_SCRIPT`.
//!
//! The snapshots are the rollback machinery's (`snapshot::Base`, as retail_flow's seek and sim.rs's session): the
//! playback runs in the rollback allocator mode when the feature is on (`play_net::prepare_rollback_run`).

use crate::behavior_model::{BehaviorModel, DecisionHistoryTracker};
use crate::sim_macros::PolicyDriver;
use melee_engine::snapshot::{Base, SnapRef};
use melee_platform::overlay::{CoachLineView, TakeoverView, COACH_LINE_MAX};
use melee_types::PADStatus;
use std::sync::atomic::Ordering;
use std::time::Instant;

const D_LEFT: u16 = 0x0001;
const D_RIGHT: u16 = 0x0002;
const D_DOWN: u16 = 0x0004;
const D_UP: u16 = 0x0008;
const Z: u16 = 0x0010;
const START: u16 = 0x1000;
const A_BTN: u16 = 0x0100;
/// Ticks between replay-mode seek snapshots.
const SNAP_EVERY: u32 = 300;
/// 5 s back / forward.
const SEEK_TICKS: i64 = 300;

// Atlas tokens (menu/atlas/tokens.json): ivory, jade, sun.
const IVORY: [u8; 4] = [0xf1, 0xeb, 0xdc, 255];
const JADE: [u8; 4] = [0x4f, 0xd6, 0xaa, 255];
const SUN: [u8; 4] = [0xf2, 0xc1, 0x4e, 255];

fn log(m: &str) {
    eprintln!("takeover: {m}");
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OppMode {
    Recorded,
    Model,
    Cpu,
}

impl OppMode {
    fn label(self) -> &'static str {
        match self {
            OppMode::Recorded => "replay",
            OppMode::Model => "model",
            OppMode::Cpu => "CPU 9",
        }
    }
}

/// What the owner's chord asked for this tick.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    None,
    TakeOver,
    Rewind,
    Pause,
    Step,
    Seek(i64),
    NextMoment,
    /// the port picker: D-pad left/right swaps the pick, A confirms (and takes over)
    PickSwap,
    PickConfirm,
}

#[derive(Clone)]
struct Snap {
    mem: SnapRef,
    frames: u32,
    ended: bool,
    clock: u64,
    rframe: i32,
}

pub struct Takeover {
    pub own: usize,
    pub opp: usize,
    mode: OppMode,
    rating: f32,
    base: Option<Base>,
    seek_snaps: Vec<Snap>,
    anchor: Option<Snap>,
    anchor_row: [u32; 16],
    pub control: bool,
    /// the match ended in your control: frozen until a rewind
    pub over: bool,
    prev: u16,
    model: Option<&'static BehaviorModel>,
    driver: Option<PolicyDriver<'static>>,
    raw_stage: i32,
    rel: u32,
    moments: Vec<i32>,
    view: TakeoverView,
    pub rewinds: u32,
    pub rewind_ms_max: f64,
    snap_ms_max: f64,
    /// own port came from MELEE_TAKEOVER_PORT or a code match; false: ask at takeover time
    port_known: bool,
    pub picking: bool,
    /// the first replay frame whose post-frame state differed from the recording
    out_of_sync: Option<i32>,
    /// the physical pad channel the owner drives with: fixed by his first chord (never the replay port's channel)
    src: Option<usize>,
    cand: usize,
    trace: bool,
}

fn line(s: &str, color: [u8; 4]) -> CoachLineView {
    let mut text = [0u8; COACH_LINE_MAX];
    let b = s.as_bytes();
    let n = b.len().min(COACH_LINE_MAX);
    text[..n].copy_from_slice(&b[..n]);
    CoachLineView { text, len: n as u8, color }
}

/// Whether the feature is on for this run (env or settings.cfg; never in ranked).
pub fn enabled(args: &[String]) -> bool {
    let on = std::env::var("MELEE_TAKEOVER").is_ok_and(|v| v.trim() == "1") || crate::cfg::flag("takeover", false);
    if on && crate::evalbar::is_ranked(args) {
        log("disabled (never in ranked)");
        return false;
    }
    on
}

/// The "frame" / "t_dec" numbers of a CF / REQ / score JSON, sorted (a plain scan: any of those keys counts).
fn parse_moments(path: &str) -> Vec<i32> {
    let Ok(s) = std::fs::read_to_string(path) else {
        log(&format!("--moments {path}: unreadable, no lowlight list"));
        return Vec::new();
    };
    let mut out = Vec::new();
    for key in ["\"frame\"", "\"t_dec\""] {
        let mut rest = s.as_str();
        while let Some(i) = rest.find(key) {
            rest = &rest[i + key.len()..];
            let t = rest.trim_start().strip_prefix(':').unwrap_or("").trim_start();
            let n: String = t.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
            if let Ok(v) = n.parse::<i32>() {
                out.push(v);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

impl Takeover {
    /// `codes`: the replay's connect codes and display names per port (any form); `ports`: the ports in the match.
    pub fn new(args: &[String], codes: &[Vec<String>; 4], ports: &[usize]) -> Option<Takeover> {
        if ports.len() != 2 {
            log(&format!("off: needs a 1v1 replay ({} players)", ports.len()));
            return None;
        }
        let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
        let own_code = std::env::var("MELEE_TAKEOVER_CODE").ok().filter(|c| !c.trim().is_empty()).or_else(|| {
            let c = melee_modes::tu::slippi_css::user().1;
            (!c.trim().is_empty()).then_some(c)
        });
        let by_pref = std::env::var("MELEE_TAKEOVER_PORT").ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|p| (1..=4).contains(p)).map(|p| p - 1).filter(|p| ports.contains(p));
        let own_norm = own_code.as_deref().map(norm_code).filter(|c| !c.is_empty());
        let by_code = own_norm.as_deref().and_then(|own| ports.iter().copied().find(|&p| codes[p].iter().any(|c| norm_code(c) == own)));
        for &p in ports {
            // the owner's code by name; any other code only as a short hash
            let shown: Vec<String> = codes[p].iter().map(|c| if Some(norm_code(c)) == own_norm { "OWN CODE".to_string() } else { format!("#{:08x}", fnv(&norm_code(c))) }).collect();
            log(&format!("port {} carries {}", p + 1, if shown.is_empty() { "no code or name".to_string() } else { shown.join(", ") }));
        }
        let (own, how, port_known) = match (by_pref, by_code) {
            (Some(p), _) => (p, "MELEE_TAKEOVER_PORT", true),
            (None, Some(p)) => (p, "own connect code", true),
            _ => (ports[0], "not found: asks at takeover", false),
        };
        let opp = if ports[0] == own { ports[1] } else { ports[0] };
        let want = std::env::var("MELEE_TAKEOVER_OPP").unwrap_or_else(|_| "model".into());
        let mut mode = match want.trim() {
            "recorded" | "replay" => OppMode::Recorded,
            "cpu" | "cpu9" => OppMode::Cpu,
            _ => OppMode::Model,
        };
        let rating = std::env::var("MELEE_TAKEOVER_RATING").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1500.0);
        let model = if mode == OppMode::Model {
            let p = get("--behavior").map(std::path::PathBuf::from).unwrap_or_else(crate::behavior_model::default_behavior_model_path);
            match BehaviorModel::load_from_file(&p) {
                Ok(m) => Some(&*Box::leak(Box::new(m))),
                Err(e) => {
                    log(&format!("behaviour model {}: {e}; opponent plays its recorded inputs", p.display()));
                    mode = OppMode::Recorded;
                    None
                }
            }
        } else {
            None
        };
        let moments = get("--moments").map(|p| parse_moments(&p)).unwrap_or_default();
        log(&format!(
            "on: your port {} ({how}), opponent port {} as {}{}, {} lowlights",
            own + 1,
            opp + 1,
            mode.label(),
            if mode == OppMode::Model { format!(" {rating:.0}") } else { String::new() },
            moments.len()
        ));
        let mut t = Takeover {
            own,
            opp,
            mode,
            rating,
            base: None,
            seek_snaps: Vec::new(),
            anchor: None,
            anchor_row: [0; 16],
            control: false,
            over: false,
            prev: 0,
            model,
            driver: None,
            raw_stage: 31,
            rel: 0,
            moments,
            view: TakeoverView { label: line("", IVORY), hint: line("", [0; 4]) },
            rewinds: 0,
            rewind_ms_max: 0.0,
            snap_ms_max: 0.0,
            port_known,
            picking: false,
            out_of_sync: None,
            src: None,
            cand: 0,
            trace: std::env::var("MELEE_TAKEOVER_TRACE").is_ok_and(|v| v.trim() == "1"),
        };
        t.refresh_view(false);
        Some(t)
    }

    fn refresh_view(&mut self, paused: bool) {
        let (label, color) = if self.picking {
            (format!("Which port is you? D-pad to choose, A to confirm: port {}", self.own + 1), SUN)
        } else if self.control {
            let opp = match self.mode {
                OppMode::Model => format!("model {:.0}", self.rating),
                m => m.label().to_string(),
            };
            (format!("YOUR CONTROL - opp: {opp}{}", if self.over { " - GAME" } else if paused { " - PAUSED" } else { "" }), JADE)
        } else {
            (format!("REPLAY{}", if paused { " - PAUSED" } else { "" }), IVORY)
        };
        let label = match self.out_of_sync {
            Some(f) if !self.picking => format!("{label} - OUT OF SYNC at frame {f}"),
            _ => label,
        };
        self.view.label = line(&label, if paused || self.over || self.picking || self.out_of_sync.is_some() { SUN } else { color });
        let hint = if self.picking {
            "D-pad left/right: port  -  A: confirm and take over"
        } else if self.control {
            "Z+D-pad down: rewind  -  Start: pause"
        } else if !self.moments.is_empty() {
            "Z+D-pad up: take over  -  Start: pause  -  D-pad L/R: 5 s  -  Z+D-pad right: next lowlight"
        } else {
            "Z+D-pad up: take over  -  Start: pause  -  D-pad L/R: 5 s"
        };
        self.view.hint = line(hint, [0; 4]);
    }

    pub fn view(&self) -> TakeoverView {
        self.view
    }

    /// The owner's pad this tick, from his physical controller: the channel his first chord came from, else the
    /// first connected channel with input held, else the first connected one. Never the replay port's channel: the
    /// picked port says which fighter he plays, not which controller he holds.
    pub fn pick_pad(&mut self, st: &[PADStatus]) -> PADStatus {
        if let Some(c) = self.src.filter(|&c| st.get(c).is_some_and(|p| p.err == 0)) {
            return st[c];
        }
        let live = |p: &PADStatus| p.button != 0 || p.stickX.unsigned_abs() > 20 || p.stickY.unsigned_abs() > 20;
        let c = st.iter().position(|p| p.err == 0 && live(p)).or_else(|| st.iter().position(|p| p.err == 0));
        self.cand = c.unwrap_or(0);
        c.map_or_else(PADStatus::zeroed, |c| st[c])
    }

    /// Edge-detect the chords on the owner's pad; `pad` comes back with the chord's buttons taken out (what the game
    /// sees in your control).
    pub fn input(&mut self, pad: &mut PADStatus, paused: bool) -> Action {
        let b = pad.button;
        let new = b & !self.prev;
        self.prev = b;
        let z = b & Z != 0;
        let a = if self.picking {
            if new & (D_LEFT | D_RIGHT) != 0 {
                Action::PickSwap
            } else if new & A_BTN != 0 {
                Action::PickConfirm
            } else {
                Action::None
            }
        } else if self.control {
            if z && new & D_DOWN != 0 {
                Action::Rewind
            } else if new & START != 0 {
                Action::Pause
            } else {
                Action::None
            }
        } else if z && new & D_UP != 0 {
            Action::TakeOver
        } else if z && new & D_RIGHT != 0 {
            Action::NextMoment
        } else if new & START != 0 {
            Action::Pause
        } else if !z && new & D_LEFT != 0 {
            Action::Seek(-SEEK_TICKS)
        } else if !z && new & D_RIGHT != 0 {
            if paused { Action::Step } else { Action::Seek(SEEK_TICKS) }
        } else {
            Action::None
        };
        if self.src.is_none() && !matches!(a, Action::None) {
            self.src = Some(self.cand);
            log(&format!("your controller: pad channel {}", self.cand + 1));
        }
        // the chords never reach the game: Start always, Z + D-pad on the press
        pad.button &= !START;
        if self.picking {
            pad.button = 0;
        }
        if z && b & (D_UP | D_DOWN | D_LEFT | D_RIGHT) != 0 {
            pad.button &= !(Z | D_UP | D_DOWN | D_LEFT | D_RIGHT);
        }
        a
    }

    fn save(&mut self, e: &melee_engine::Engine) -> Snap {
        let base = self.base.get_or_insert_with(Base::capture);
        Snap {
            mem: base.save(),
            frames: e.frames,
            ended: e.ended,
            clock: melee_engine::seams::SIM_FRAMES.load(Ordering::Relaxed),
            rframe: unsafe { crate::r_in() }.frame,
        }
    }

    fn load(&self, e: &mut melee_engine::Engine, s: &Snap) {
        let Some(base) = self.base.as_ref() else { return };
        base.load(&s.mem);
        e.frames = s.frames;
        e.ended = s.ended;
        melee_engine::seams::SIM_FRAMES.store(s.clock, Ordering::Relaxed);
        unsafe { crate::r_in() }.frame = s.rframe;
    }

    /// Replay mode, after each tick: a seek snapshot every 300 ticks.
    pub fn after_replay_tick(&mut self, e: &melee_engine::Engine) {
        // the first playable tick (match start) too, so an early seek back has somewhere to land
        let first = self.seek_snaps.is_empty();
        if self.control || e.ended || e.frames == 0 || (!first && e.frames % SNAP_EVERY != 0) || self.seek_snaps.iter().any(|s| s.frames == e.frames) {
            return;
        }
        let t = Instant::now();
        let s = self.save(e);
        self.seek_snaps.push(s);
        self.seek_snaps.sort_by_key(|s| s.frames);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        if ms > self.snap_ms_max {
            self.snap_ms_max = ms;
            log(&format!("seek snapshot at tick {}: {ms:.2} ms (slowest so far), {} KiB", e.frames, self.seek_snaps.last().map_or(0, |s| s.mem.bytes() / 1024)));
        }
    }

    /// Seek back: load the nearest snapshot at or before `target` ticks (the earliest one when `target` is before it);
    /// the caller plays forward to it. False when there is none at all.
    pub fn seek_back(&mut self, e: &mut melee_engine::Engine, target: u32) -> bool {
        let Some(s) = self.seek_snaps.iter().rev().find(|s| s.frames <= target).or(self.seek_snaps.first()).cloned() else {
            log(&format!("seek back to tick {target}: no snapshot yet"));
            return false;
        };
        if s.frames >= e.frames {
            return false; // already at (or before) the earliest snapshot
        }
        self.load(e, &s);
        true
    }

    /// The engine tick of the next lowlight past the current replay frame (a second and a half before it).
    pub fn next_moment_tick(&self, e: &melee_engine::Engine) -> Option<u32> {
        let rf = unsafe { crate::r_in() }.frame;
        let m = *self.moments.iter().find(|&&m| m - 90 > rf)?;
        Some((e.frames as i64 + (m - 90 - rf) as i64).max(0) as u32)
    }

    fn apply_opp_kind(&self) {
        if self.mode == OppMode::Cpu {
            let p = self.opp as i32;
            melee_fighter::tu::player::Player_SetSlottype(p, melee_types::Gm_PKind_Cpu);
            melee_fighter::tu::player::Player_SetPlayerAndEntityCpuType(p, 4);
            melee_fighter::tu::player::Player_SetPlayerAndEntityCpuLevel(p, 9);
        }
    }

    fn reset_driver(&mut self) {
        self.rel = 0;
        self.driver = self.model.map(|m| PolicyDriver::new(m, self.raw_stage, unsafe { crate::r_in() }.frame, self.rating, self.rating, DecisionHistoryTracker::default(), None));
    }

    /// Takeover asked for: false (and the port picker up) while the own port is not known yet.
    pub fn ready_to_take_over(&mut self, paused: bool) -> bool {
        if self.port_known {
            return true;
        }
        self.picking = true;
        self.refresh_view(paused);
        false
    }

    pub fn pick_swap(&mut self, paused: bool) {
        std::mem::swap(&mut self.own, &mut self.opp);
        self.refresh_view(paused);
    }

    pub fn pick_confirm(&mut self) {
        self.picking = false;
        self.port_known = true;
        log(&format!("port picked: you are port {}, opponent port {}", self.own + 1, self.opp + 1));
    }

    /// The sync check found a mismatch (logged once by the caller).
    pub fn set_out_of_sync(&mut self, frame: i32, paused: bool) {
        if self.out_of_sync.is_none() {
            self.out_of_sync = Some(frame);
            self.refresh_view(paused);
        }
    }

    pub fn take_over(&mut self, e: &mut melee_engine::Engine) {
        if self.control || e.ended {
            return;
        }
        let t = Instant::now();
        self.raw_stage = crate::evalbar::capture_live_frame().map_or(31, |x| x.0.stage);
        let s = self.save(e);
        self.anchor_row = e.neutral_row();
        self.anchor = Some(s);
        self.control = true;
        self.over = false;
        self.apply_opp_kind();
        self.reset_driver();
        self.refresh_view(false);
        let opp_src = match self.mode {
            OppMode::Model => "model",
            OppMode::Cpu => "CPU 9",
            OppMode::Recorded => "recorded inputs",
        };
        log(&format!("routing: port {} <- your pad (channel {}), port {} <- {opp_src}", self.own + 1, self.src.map_or(self.cand, |c| c) + 1, self.opp + 1));
        log(&format!(
            "TAKEOVER at replay frame {} (engine tick {}): port {} is yours, opponent {} as {}; anchor hash {:08x} ({:.2} ms); {}",
            unsafe { crate::r_in() }.frame,
            e.frames,
            self.own + 1,
            self.opp + 1,
            self.mode.label(),
            row_hash(&self.anchor_row),
            t.elapsed().as_secs_f64() * 1e3,
            stocks_line(self.own, self.opp)
        ));
    }

    pub fn rewind(&mut self, e: &mut melee_engine::Engine) {
        let Some(a) = self.anchor.clone() else { return };
        let t = Instant::now();
        self.load(e, &a);
        self.apply_opp_kind();
        self.reset_driver();
        self.over = false;
        let ms = t.elapsed().as_secs_f64() * 1e3;
        self.rewinds += 1;
        self.rewind_ms_max = self.rewind_ms_max.max(ms);
        let row = e.neutral_row();
        log(&format!(
            "REWIND #{} to replay frame {} (engine tick {}) in {ms:.2} ms: hash {:08x} vs anchor {:08x} {}",
            self.rewinds,
            a.rframe,
            e.frames,
            row_hash(&row),
            row_hash(&self.anchor_row),
            if row == self.anchor_row { "MATCH" } else { "MISMATCH" }
        ));
        self.refresh_view(false);
    }

    /// Your control, before each engine tick: the input routing (the replay withholds the scripted ports, the pads
    /// come in through the engine's direct pads, as sim.rs's speculative branches do).
    pub fn pre_tick(&mut self, e: &mut melee_engine::Engine, own_pad: PADStatus) {
        let mut mask = 1u8 << self.own;
        if self.mode != OppMode::Recorded {
            mask |= 1 << self.opp;
        }
        // a load restores the statics: set again every tick
        crate::slpcheck::CPU_AI_PORTS.store(mask, Ordering::Relaxed);
        let mut pads = [PADStatus::zeroed(); 4];
        for (p, x) in pads.iter_mut().enumerate() {
            x.err = if p == self.own || p == self.opp { 0 } else { -1 };
        }
        pads[self.own] = PADStatus { err: 0, ..own_pad };
        if self.mode == OppMode::Model {
            let me = melee_engine::sim::read_fighter(self.opp);
            let you = melee_engine::sim::read_fighter(self.own);
            if let Some(d) = self.driver.as_mut() {
                pads[self.opp] = PADStatus { err: 0, ..d.pad(self.rel, me, you) };
            }
        }
        if self.trace && self.rel % 30 == 0 {
            let f = |p: usize| melee_engine::sim::read_fighter(p).map_or(String::from("-"), |x| format!("x {:.1} act {}", x.x, x.action));
            log(&format!(
                "trace rel {}: port {} pad btn {:04x} sx {} [{}]; port {} pad btn {:04x} sx {} [{}]",
                self.rel, self.own + 1, pads[self.own].button, pads[self.own].stickX, f(self.own),
                self.opp + 1, pads[self.opp].button, pads[self.opp].stickX, f(self.opp)
            ));
        }
        self.rel += 1;
        e.set_pads(Some(pads));
    }

    pub fn on_pause(&mut self, paused: bool) {
        self.refresh_view(paused);
    }

    pub fn on_over(&mut self, e: &melee_engine::Engine) {
        self.over = true;
        log(&format!("the match ended in your control at engine tick {} (replay frame {}); {}; Z+D-pad down rewinds", e.frames, unsafe { crate::r_in() }.frame, stocks_line(self.own, self.opp)));
        self.refresh_view(false);
    }

    pub fn summary(&self) {
        log(&format!(
            "summary: {} rewinds (slowest {:.2} ms), {} seek snapshots (slowest {:.2} ms)",
            self.rewinds,
            self.rewind_ms_max,
            self.seek_snaps.len(),
            self.snap_ms_max
        ));
    }
}

fn row_hash(r: &[u32; 16]) -> u32 {
    r.iter().fold(0x811c9dc5u32, |h, &x| (h ^ x).wrapping_mul(0x0100_0193))
}

/// A connect code or name in a comparable form: fullwidth forms to ASCII (Slippi writes codes as Shift-JIS
/// fullwidth, the fullwidth '#' included), upper case, no spaces or NULs.
pub fn norm_code(s: &str) -> String {
    s.chars()
        .map(|c| match c as u32 {
            0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            0x3000 => ' ',
            _ => c,
        })
        .filter(|c| !c.is_whitespace() && *c != '\0')
        .flat_map(|c| c.to_uppercase())
        .collect()
}

fn fnv(s: &str) -> u32 {
    s.bytes().fold(0x811c9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x01000193))
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_normalise() {
        assert_eq!(super::norm_code("\u{ff50}\u{ff45}\u{ff41}\u{ff43}\u{ff03}\u{ff14}\u{ff16}\u{ff16}"), "PEAC#466");
        assert_eq!(super::norm_code(" peac#466\0"), "PEAC#466");
    }
}

/// "you N stocks P%, opponent ..." from the fighters' state (the takeover and match-end logs).
fn stocks_line(own: usize, opp: usize) -> String {
    let f = |p: usize| match crate::slpcheck::cap_post(p) {
        Some((_, _, _, _, pct, st)) => format!("{st} stocks {pct:.0}%"),
        None => "?".into(),
    };
    format!("you {}, opponent {}", f(own), f(opp))
}
