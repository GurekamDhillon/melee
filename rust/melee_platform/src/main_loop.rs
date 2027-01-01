//! Window + main loop. Logic runs at exactly 60 Hz (the C build's pacing: "the simulation stays
//! at exactly 60 Hz", shim_vi.c) on a fixed-step clock; presentation runs whenever winit redraws
//! and gets the fraction of a tick elapsed (`alpha`) for interpolation. Headless mode runs ticks
//! back to back with no window and no timing (the C's turbo).
//!
//! The game calls `PADRead` itself (as `HSD_PadRenewRawStatus` does), through the
//! [`PadSystem`] handed to [`Game::tick`]; the platform never reads pads behind its back.
use crate::pad_read::PadSystem;
use crate::plog;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

pub const TICK_HZ: u64 = 60;
const NS: u64 = 1_000_000_000;
/// Most ticks run per wake before the clock drops the backlog (a stall, a debugger break).
pub const MAX_CATCH_UP: u32 = 5;
/// A tick at least this long is a load (see `run_due_ticks`): the time it took is not caught up.
pub const LOAD_TICK: Duration = Duration::from_millis(50);
/// A paced loop runs a tick due within this much at once instead of sleeping up to it (see `about_to_wait`).
const EARLY_TICK: Duration = Duration::from_micros(1500);

/// The mouse for the Toy Box, outside of the simulation: where it is in the 4:3 picture (`[-1, 1]`, `+Y` up), whether the
/// left button is down, and the wheel's notches since the last call.
#[derive(Clone, Copy, Debug, Default)]
pub struct Mouse {
    pub at: [f32; 2],
    pub held: bool,
    pub wheel: i32,
}

static MOUSE_NDC_X: AtomicU32 = AtomicU32::new(0);
static MOUSE_NDC_Y: AtomicU32 = AtomicU32::new(0);
static MOUSE_HELD: AtomicBool = AtomicBool::new(false);
static MOUSE_WHEEL: AtomicI32 = AtomicI32::new(0);

fn record_cursor_pos(px: f64, py: f64, win_w: f64, win_h: f64) {
    if win_w <= 1.0 || win_h <= 1.0 {
        return;
    }
    // Map physical window coordinates into the centered 4:3 GX viewport (matching wgpu letterbox/pillarbox).
    let target_aspect = 4.0 / 3.0;
    let win_aspect = win_w / win_h;
    let (vp_x, vp_y, vp_w, vp_h) = if win_aspect > target_aspect {
        let w = win_h * target_aspect;
        ((win_w - w) * 0.5, 0.0, w, win_h)
    } else {
        let h = win_w / target_aspect;
        (0.0, (win_h - h) * 0.5, win_w, h)
    };
    let nx = (((px - vp_x) / vp_w) * 2.0 - 1.0).clamp(-1.5, 1.5) as f32;
    let ny = (1.0 - ((py - vp_y) / vp_h) * 2.0).clamp(-1.5, 1.5) as f32;
    MOUSE_NDC_X.store(nx.to_bits(), Ordering::Relaxed);
    MOUSE_NDC_Y.store(ny.to_bits(), Ordering::Relaxed);
}

pub fn poll_mouse() -> Mouse {
    Mouse {
        at: [&MOUSE_NDC_X, &MOUSE_NDC_Y].map(|v| f32::from_bits(v.load(Ordering::Relaxed))),
        held: MOUSE_HELD.load(Ordering::Relaxed),
        wheel: MOUSE_WHEEL.swap(0, Ordering::Relaxed),
    }
}

/// What the platform drives.
pub trait Game {
    /// One 60 Hz logic frame.
    fn tick(&mut self, pads: &mut PadSystem);
    /// Draw. `alpha` in [0,1): how far into the next tick real time is.
    fn present(&mut self, _window: &Arc<Window>, _alpha: f64) {}
    /// Render-only interpolation switched on/off (MELEE_INTERP=1; off by default). Returns what the game applied: a
    /// game may refuse to turn it on (a rollback run whose GX decode is on its thread), and the loop then keeps it off.
    fn set_interp(&mut self, on: bool) -> bool {
        on
    }
    /// The window's client area changed (physical pixels); reconfigure a swapchain here.
    fn resized(&mut self, _width: u32, _height: u32) {}
    /// Return true to end the loop (checked after every tick).
    fn should_quit(&self) -> bool {
        false
    }
    /// Return true to present before the next tick runs (a screenshot of this tick's frame is pending).
    fn present_now(&self) -> bool {
        false
    }
    /// False while boot work the first ticks need is still in flight (the asset worker's boot hints): the loop keeps
    /// presenting the loading frame and starts the tick clock once this is true (or after [`BOOT_WAIT_MAX`]).
    fn boot_ready(&mut self) -> bool {
        true
    }
    /// Extra state for the MELEE_SHOW_FPS title line (netplay: ping, rollbacks), asked once a second.
    fn status_line(&mut self) -> Option<String> {
        None
    }
    /// The game's lines for the HUD overlay (netplay: ping, delay, rollbacks, health), asked a few times a second
    /// while it is on. Read-only: nothing here may change the simulation.
    fn overlay_lines(&mut self) -> Vec<crate::overlay::Line> {
        Vec::new()
    }
    /// The HUD overlay's lines to draw from now on (None: off); a game with a Presenter puts them in `Presenter::hud`.
    fn set_hud(&mut self, _lines: Option<Vec<crate::overlay::Line>>) {}
    /// A request to switch the HUD overlay on / off (the game's settings overlay), taken once; it is `_on` now.
    fn take_hud_request(&mut self, _on: bool) -> Option<bool> {
        None
    }
    /// Ctrl+F: the FPS / ping readout (Dolphin's top-left "FPS" and netplay ping) on or off for the current context;
    /// the game keeps and saves the choice.
    fn perf_toggle(&mut self) {}
    /// The FPS / ping readout: None while it is off; `Some(ping)` while on (`ping` None offline, `Some(0)` online
    /// before the link has measured one). Read-only: display only, never the simulation.
    fn perf_readout(&mut self) -> Option<Option<u32>> {
        None
    }
    /// The tick clock's rate off 1.0, in parts per million (netplay time sync: Slippi's emulation-speed nudge, at most
    /// +1 % / -0.5 %), read after every tick. Pacing only: each due slot still runs exactly one tick.
    fn tick_speed_ppm(&mut self) -> i32 {
        0
    }
    /// A live change of the frame pacing (the game's settings overlay), taken once. Presentation only.
    fn take_pacing(&mut self) -> Option<Pacing> {
        None
    }
    /// The swapchain's frame statistics (frames shown, display refreshes, seconds), for VRR detection
    /// (`Presenter::frame_stats`).
    /// A short note on the presenter's state for the present-gap log (skipped acquires, the last acquire error).
    fn present_note(&mut self) -> String {
        String::new()
    }
    fn display_stats(&mut self) -> Option<(u64, u64, f64)> {
        None
    }
}

/// A live pacing change: each field that is Some replaces the loop's value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pacing {
    /// Presented frames per second (0: no cap).
    pub fps_cap: Option<f64>,
    pub vsync: Option<bool>,
    /// Render-side interpolation on/off (off by default; one rendered frame per tick).
    pub interp: Option<bool>,
}

/// `--vrr` / `MELEE_VRR`: whether the display follows the frames (G-Sync / FreeSync).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VrrMode {
    Auto,
    On,
    Off,
}

impl VrrMode {
    pub fn parse(v: &str) -> Option<Self> {
        match v.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Some(Self::Auto),
            "1" | "on" | "yes" | "true" => Some(Self::On),
            "0" | "off" | "no" | "false" => Some(Self::Off),
            _ => None,
        }
    }
}

/// The frame rate that keeps a variable-refresh display inside its range without ever waiting on a sync: a little
/// under the refresh, more so the faster the panel (144 Hz: 138, 240 Hz: 224).
pub fn vrr_cap(hz: f64) -> f64 {
    hz * (1.0 - hz / 3600.0)
}

/// One second of swapchain statistics while frames come slower than the refresh: a fixed-rate display keeps
/// refreshing at its full rate (showing some frames twice), a variable one refreshes once per frame.
/// Some(true): variable, Some(false): fixed, None: cannot tell (frames as fast as the refresh look the same on both).
pub fn judge_vrr(shown_per_s: f64, refreshes_per_s: f64, hz: f64) -> Option<bool> {
    if hz < 75.0 || shown_per_s < 30.0 || shown_per_s > 0.93 * hz {
        return None;
    }
    if refreshes_per_s > 0.97 * hz {
        return Some(false);
    }
    if (refreshes_per_s - shown_per_s).abs() <= 0.05 * shown_per_s {
        return Some(true);
    }
    None
}

/// Wait until `t`: a high-resolution waitable timer for most of it, then a spin for the last 0.6 ms (a plain sleep can
/// wake late by most of a millisecond: the hidden window's presents landed at 16.8-17.5 ms instead of 16.67).
pub fn sleep_until(t: Instant) {
    const SPIN: Duration = Duration::from_micros(600);
    loop {
        let now = Instant::now();
        if now >= t {
            return;
        }
        let left = t - now;
        if left > SPIN {
            precise_sleep(left - SPIN);
        } else {
            std::hint::spin_loop();
        }
    }
}

/// The longest the tick clock waits at boot for [`Game::boot_ready`].
const BOOT_WAIT_MAX: Duration = Duration::from_millis(600);

/// One timer wait of `d`: on Windows a per-thread CREATE_WAITABLE_TIMER_HIGH_RESOLUTION timer (no timeBeginPeriod
/// needed), elsewhere `thread::sleep`.
#[cfg(windows)]
fn precise_sleep(d: Duration) {
    use windows_sys::Win32::System::Threading::{
        CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE,
    };
    const TIMER_ALL_ACCESS: u32 = 0x1F0003;
    thread_local! {
        static TIMER: isize = unsafe {
            CreateWaitableTimerExW(core::ptr::null(), core::ptr::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS) as isize
        };
    }
    static NO_THROTTLE: std::sync::Once = std::sync::Once::new();
    NO_THROTTLE.call_once(|| unsafe {
        // Windows 11 power-throttles a process with no visible window (MELEE_WINDOW_HIDDEN, a minimized or occluded
        // game): timer resolution requests are ignored, so a high-resolution wait could wake a whole 15.6 ms timer
        // tick late (quiet hidden run: 3 frames of 18-31 ms, "pacing sleep overshoot" then ~14 ms unaccounted).
        // Opt out of timer-resolution and execution-speed (EcoQoS) throttling.
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, ProcessPowerThrottling, SetProcessInformation, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
        };
        let st = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &st as *const _ as *const core::ffi::c_void, core::mem::size_of_val(&st) as u32);
    });
    let h = TIMER.with(|h| *h);
    if h == 0 {
        std::thread::sleep(d);
        return;
    }
    // relative due time in 100 ns units (negative = relative)
    let due: i64 = -((d.as_nanos() / 100) as i64).max(1);
    unsafe {
        if SetWaitableTimer(h as _, &due, 0, None, core::ptr::null(), 0) == 0 {
            std::thread::sleep(d);
            return;
        }
        WaitForSingleObject(h as _, INFINITE);
    }
}

#[cfg(not(windows))]
fn precise_sleep(d: Duration) {
    std::thread::sleep(d);
}

/// Fixed 60 Hz step clock in exact integer arithmetic (no drift: time is kept in ns * 60).
#[derive(Clone, Debug, Default)]
pub struct FixedStep {
    acc: u64, // ns * TICK_HZ
    pub ticks: u64,
    pub dropped: u64,
    /// the clock's rate off 1.0 in ppm (netplay time sync's speed nudge; 0 normally), and the sub-unit remainder of
    /// the scaled time (millionths of an `acc` unit) so a nudged clock does not drift either
    pub speed_ppm: i32,
    frac: u64,
}

impl FixedStep {
    /// Add elapsed real time; return how many ticks are due (at most [`MAX_CATCH_UP`]).
    pub fn advance(&mut self, dt: Duration) -> u32 {
        let dt = dt * melee_core::dbgenv::speed();
        if self.speed_ppm == 0 {
            self.acc += dt.as_nanos() as u64 * TICK_HZ;
        } else {
            let t = dt.as_nanos() * TICK_HZ as u128 * (1_000_000 + self.speed_ppm as i64) as u128 + self.frac as u128;
            self.acc += (t / 1_000_000) as u64;
            self.frac = (t % 1_000_000) as u64;
        }
        let due = self.acc / NS;
        self.acc %= NS;
        let run = due.min(MAX_CATCH_UP as u64);
        self.dropped += due - run;
        self.ticks += run;
        run as u32
    }
    /// Fraction of a tick accumulated.
    pub fn alpha(&self) -> f64 {
        self.acc as f64 / NS as f64
    }
    /// Fraction of a tick accumulated plus `extra` real time not yet added, clamped below 1.
    pub fn alpha_after(&self, extra: Duration) -> f64 {
        let a = (self.acc as u128 + (extra * melee_core::dbgenv::speed()).as_nanos() * TICK_HZ as u128) as f64 / NS as f64;
        a.min(0.999_999)
    }
    /// Drop the fraction accumulated (a long load tick: its wall time is not owed to the sim).
    pub fn forgive(&mut self) {
        self.acc = 0;
    }
    /// Time until the next tick is due.
    pub fn until_next(&self) -> Duration {
        if self.speed_ppm == 0 {
            return Duration::from_nanos((NS - self.acc).div_ceil(TICK_HZ)) / melee_core::dbgenv::speed();
        }
        let rate = TICK_HZ as u128 * (1_000_000 + self.speed_ppm as i64) as u128;
        Duration::from_nanos(((NS - self.acc) as u128 * 1_000_000).div_ceil(rate) as u64) / melee_core::dbgenv::speed()
    }
    /// Set the clock's rate (clamped to +-5 %; the time sync asks at most +1 % / -0.5 %).
    pub fn set_speed_ppm(&mut self, ppm: i32) {
        self.speed_ppm = ppm.clamp(-50_000, 50_000);
        self.frac = 0;
    }
}

#[cfg(test)]
mod display_tests {
    use super::*;

    #[test]
    fn a_nudged_clock_runs_one_tick_per_due_slot_at_the_scaled_rate() {
        let mut c = FixedStep::default();
        // 10 s in 1 ms steps: 600 ticks at 1.0, 606 at +1 %, 597 at -0.5 %; never more than one tick per 1 ms step
        for (ppm, want) in [(0, 600), (10_000, 606), (-5_000, 597)] {
            c = FixedStep::default();
            c.set_speed_ppm(ppm);
            let mut n = 0;
            for _ in 0..10_000 {
                let k = c.advance(Duration::from_millis(1));
                assert!(k <= 1);
                n += k;
            }
            assert_eq!(n, want, "ppm {ppm}");
        }
        c.set_speed_ppm(10_000);
        assert!(c.until_next() < Duration::from_nanos(16_666_667));
    }

    #[test]
    fn fullscreen_parse_and_toggle() {
        assert_eq!(FullscreenMode::parse("exclusive"), Some(FullscreenMode::Exclusive));
        assert_eq!(FullscreenMode::parse("1"), Some(FullscreenMode::Borderless));
        assert_eq!(FullscreenMode::parse("Off"), Some(FullscreenMode::Off));
        assert_eq!(FullscreenMode::parse("maybe"), None);
        use FullscreenMode::*;
        assert_eq!(FullscreenMode::toggled(Off, Off), Borderless);
        assert_eq!(FullscreenMode::toggled(Off, Exclusive), Exclusive);
        assert_eq!(FullscreenMode::toggled(Borderless, Borderless), Off);
        assert_eq!(FullscreenMode::toggled(Exclusive, Exclusive), Off);
    }

    #[test]
    fn exclusive_mode_choice() {
        let m = [(1920, 1080, 60000, 32), (2560, 1440, 59950, 32), (2560, 1440, 143998, 32), (1280, 720, 240000, 32)];
        assert_eq!(choose_video_mode(&m), Some(2));
        assert_eq!(choose_video_mode(&[]), None);
    }
}

/// Run `frames` ticks with no window (the C's turbo / headless test mode). Returns ticks run.
pub fn run_headless<G: Game>(game: &mut G, pads: &mut PadSystem, frames: u64) -> u64 {
    let mut n = 0;
    while n < frames {
        game.tick(pads);
        n += 1;
        if game.should_quit() {
            break;
        }
    }
    n
}

/// How the window fills the screen (`--fullscreen`, `MELEE_FULLSCREEN`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FullscreenMode {
    /// A normal window.
    #[default]
    Off,
    /// Borderless fullscreen on the window's monitor (the desktop's mode; no mode switch).
    Borderless,
    /// Exclusive fullscreen: the monitor's largest video mode (highest refresh at that size). Falls back to
    /// borderless when the monitor reports no modes.
    Exclusive,
}

impl FullscreenMode {
    /// `0/off/no/false/windowed` -> Off, `1/on/yes/true/borderless` -> Borderless, `exclusive` -> Exclusive.
    pub fn parse(v: &str) -> Option<Self> {
        Some(match v.trim().to_ascii_lowercase().as_str() {
            "" | "0" | "off" | "no" | "false" | "windowed" => Self::Off,
            "1" | "on" | "yes" | "true" | "borderless" => Self::Borderless,
            "2" | "exclusive" => Self::Exclusive,
            _ => return None,
        })
    }

    /// The mode Alt+Enter switches to from `current` (`preferred`: the configured fullscreen kind, borderless when Off).
    pub fn toggled(current: Self, preferred: Self) -> Self {
        match current {
            Self::Off => if preferred == Self::Off { Self::Borderless } else { preferred },
            _ => Self::Off,
        }
    }
}

/// The video mode exclusive fullscreen picks from `modes` (width, height, refresh in mHz, bit depth): the largest area,
/// then the highest refresh, then the deepest colour. Its index.
pub fn choose_video_mode(modes: &[(u32, u32, u32, u16)]) -> Option<usize> {
    (0..modes.len()).max_by_key(|&i| {
        let (w, h, r, b) = modes[i];
        (w as u64 * h as u64, r, b)
    })
}

pub struct WindowConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
    /// false: create the window without taking focus (scripted / test runs, so the user's keyboard stays where it is).
    pub active: bool,
    /// Start fullscreen (Alt+Enter toggles at run time). Ignored under MELEE_WINDOW_UNFOCUSED (test runs never take
    /// the user's screen).
    pub fullscreen: FullscreenMode,
    /// The HUD overlay is on at start (F3 toggles it at run time).
    pub overlay: bool,
}
impl Default for WindowConfig {
    fn default() -> Self {
        Self { title: "GD's Melee".into(), width: 1280, height: 960, active: true, fullscreen: FullscreenMode::Off, overlay: false }
    }
}

/// `MELEE_WINDOW_HIDDEN=1` (agents' test runs; `0` opts out): the window is created invisible, never focused, never on
/// the taskbar, never fullscreen, and nothing shows it later. It still renders every frame (shots, GIFs and frame-time
/// logs work), offscreen unless MELEE_WINDOW_OFFSCREEN=0 ([`offscreen_present`]); the game's audio takes the headless
/// mix (no output device). `MELEE_WINDOW_UNFOCUSED=hidden` is the
/// older spelling of the same.
pub fn window_hidden() -> bool {
    match std::env::var("MELEE_WINDOW_HIDDEN") {
        Ok(v) => !matches!(v.trim(), "" | "0" | "false" | "off" | "no"),
        Err(_) => std::env::var("MELEE_WINDOW_UNFOCUSED").is_ok_and(|v| v == "hidden"),
    }
}

/// Offscreen present: on whenever [`window_hidden`] is (every agent and test run, the warm pass's helpers), unless
/// `MELEE_WINDOW_OFFSCREEN` says no (`0`/`false`/`off`/`no`). Presents go to an offscreen texture and the window's
/// surface never gets a swapchain (gfx.rs `Presenter::offscreen`). A hidden window alone is not hidden everywhere: on
/// Wayland `set_visible(false)` is a no-op and a surface is mapped (shown) as soon as it commits a buffer, which every
/// swapchain present does (Dec 6: the helpers' CPU matches covered the player's game on Hyprland; Dec 7: a repo
/// script's hidden test window covered the owner's screen). Without a swapchain nothing is ever committed, so the
/// window is never mapped. Screenshots read the EFB / composed target, so they still work. A run that measures
/// presenting itself (frame times with vsync, acquire timing, zero-hitch profiles) sets `MELEE_WINDOW_OFFSCREEN=0`.
/// Ignored without MELEE_WINDOW_HIDDEN: a window someone sees always presents (`MELEE_WINDOW_OFFSCREEN=1` alone does
/// nothing).
pub fn offscreen_present() -> bool {
    offscreen_from(window_hidden(), std::env::var("MELEE_WINDOW_OFFSCREEN").ok().as_deref())
}

fn offscreen_from(hidden: bool, v: Option<&str>) -> bool {
    hidden && !v.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
}

/// The winit fullscreen value for `mode` on `w`'s current monitor.
fn winit_fullscreen(w: &Window, mode: FullscreenMode) -> Option<Fullscreen> {
    match mode {
        FullscreenMode::Off => None,
        FullscreenMode::Borderless => Some(Fullscreen::Borderless(None)),
        FullscreenMode::Exclusive => {
            let mon = w.current_monitor().or_else(|| w.primary_monitor())?;
            let modes: Vec<_> = mon.video_modes().collect();
            let keys: Vec<_> = modes.iter().map(|m| (m.size().width, m.size().height, m.refresh_rate_millihertz(), m.bit_depth())).collect();
            match choose_video_mode(&keys) {
                Some(i) => {
                    let (a, b, r, _) = keys[i];
                    plog!("gw: video: exclusive fullscreen {a}x{b} @ {:.2} Hz", r as f64 / 1000.0);
                    Some(Fullscreen::Exclusive(modes[i].clone()))
                }
                None => Some(Fullscreen::Borderless(Some(mon))),
            }
        }
    }
}

/// MELEE_FRAME_TIMES' cpu column: the game thread's CPU ms since `cpu0` (empty without a thread clock).
fn cpu_ms(c: Option<&melee_core::threadcpu::ThreadCpu>, cpu0: Option<u64>) -> String {
    match (c.and_then(|c| c.now_ns()), cpu0) {
        (Some(b), Some(a)) => format!("{:.3}", b.saturating_sub(a) as f64 / 1e6),
        _ => String::new(),
    }
}

struct App<G: Game> {
    game: G,
    pads: PadSystem,
    cfg: WindowConfig,
    window: Option<Arc<Window>>,
    clock: FixedStep,
    last: Option<Instant>,
    focus_lost_at: Option<Instant>,
    focus_released: bool,
    quit: bool,
    /// Render as often as the swapchain allows instead of once per tick.
    decoupled: bool,
    /// MELEE_INTERP=1: interpolation explicitly on (testing); otherwise off.
    interp_env: bool,
    interp: bool,
    show_fps: bool,
    fps_t0: Option<Instant>,
    fps_frames: u64,
    fps_ticks0: u64,
    /// Alt held (Alt+Enter toggles fullscreen).
    mods: ModifiersState,
    /// The current fullscreen state (what the last switch asked for).
    fullscreen: FullscreenMode,
    /// Rendered frames over the whole run (for the exit log).
    pub frames: u64,
    run_t0: Option<Instant>,
    tick_time: Duration,
    present_time: Duration,
    /// MELEE_FRAME_TIMES=<csv>: one row per tick (T) and per present (P): kind, index, ms since the loop
    /// started, ms the call took, and the game thread's CPU ms inside the call (benchmarks; off by default; the
    /// cpu column is empty when the platform has no thread clock).
    trace: Option<std::io::BufWriter<std::fs::File>>,
    /// The thread-CPU clock for the trace's cpu column (made with the trace).
    trace_cpu: Option<melee_core::threadcpu::ThreadCpu>,
    /// MELEE_SHOW_FPS: every tick's duration and every frame's interval (µs), for the exit percentiles.
    tick_us: Vec<u32>,
    frame_us: Vec<u32>,
    last_frame: Option<Instant>,
    /// HUD overlay (F3): on/off, its refresh clock, and the frame intervals / frames / ticks since the last refresh.
    hud_on: bool,
    hud_t0: Option<Instant>,
    hud_frames: crate::overlay::FrameWindow,
    hud_last_frame: Option<Instant>,
    hud_n: (u64, u64),
    hud_shown: bool,
    /// The FPS / ping readout (Ctrl+F; drawn in the HUD's place while the F3 HUD is off): shown, its refresh clock
    /// and the frames counted since.
    perf_shown: bool,
    perf_t0: Option<Instant>,
    /// The F key's press belongs to Ctrl+F (kept from the pads until its release), see [`ctrl_f_route`].
    perf_key: bool,
    /// Ctrl+F was pressed: the next refresh runs at once (off clears the panel on the next present, not 0.5 s later).
    perf_now: bool,
    perf_n: u64,
    /// Pacing: the user's cap (0: none), vsync, VRR setting and verdict, the monitor's refresh.
    fps_cap: f64,
    /// MELEE_WINDOW_HIDDEN: the window is invisible (see [`window_hidden`]).
    hidden: bool,
    vsync: bool,
    vrr_mode: VrrMode,
    vrr: Option<bool>,
    refresh_hz: f64,
    /// The next scheduled present and the time the current one is for (the phase comes from it, not from when
    /// the present call happens to run).
    next_present: Option<Instant>,
    present_at: Option<Instant>,
    /// Paced: present before running the due tick (its slot was due within half a period after the tick).
    present_first: bool,
    /// The tick clock runs from the first present (a window's): the time from window creation to that present
    /// (device, swapchain, first pipelines) is not owed to the sim, so boot starts without a catch-up burst.
    clock_started: bool,
    /// The first present (the boot wait's start).
    boot_t0: Option<Instant>,
    boot_done: bool,
    /// VRR detection: the probe's end, the last statistics sample, verdicts in a row.
    vrr_probe_until: Option<Instant>,
    vrr_last: Option<(u64, u64, f64)>,
    vrr_votes: (Option<bool>, u32),
    /// Presents dropped because a tick came due first (their in-between pose was already stale).
    stale: u64,
    /// tick clock speed changes logged (the first 20)
    speed_logged: u32,
    /// Once-per-tick mode: the sim tick the last present showed (no redraw until a newer one exists).
    presented_tick: u64,
    /// When the pending redraw request was made (its RedrawRequested clears it): the present-gap log says how late
    /// the window's WM_PAINT answered (an adopted child window of another process can have it starved).
    redraw_asked: Option<Instant>,
    /// The last present's end and the ticks run since (the present-gap log: a gap over 100 ms names its cause).
    last_present_end: Option<Instant>,
    /// Per match: us between presents and us a present took, summarised in the log when the match ends.
    match_gaps: Vec<u32>,
    match_present: Vec<u32>,
    was_in_match: bool,
    ticks_at_present: u64,
    gaps_logged: u32,
    /// YouGame bridge: the Tab press was taken as Shift+Tab, so its release is ours too.
    yg_tab: bool,
    /// The YouGame player box (YOUGAME_EMBED=1): adoption state and the box commands held until then.
    ygbox: YgBox,
    /// The profiler's last display line (frameprof::info only when it changes).
    profile_line: String,
}

/// The `q` quantile of `v` (sorted in place).
fn quantile(v: &mut [u32], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_unstable();
    v[((v.len() - 1) as f64 * q).round() as usize] as f64 / 1e3
}

/// The loop's interpolation switch: `cur` the applied state, `want` the asked one (the fps sample's or a live pacing
/// change's); `set` asks the game, which returns what it applied. Returns (applied, wanted from now on): a refusal leaves
/// both off, so the next fps sample does not ask again and the loop's state matches the game's (rv45).
pub fn interp_switch(set: impl FnOnce(bool) -> bool, cur: bool, want: bool) -> (bool, bool) {
    if want == cur {
        return (cur, want);
    }
    let got = set(want);
    if got != want {
        plog!("gw: video: interpolation {}: the game kept it {}", if want { "on" } else { "off" }, if got { "on" } else { "off" });
    }
    (got, if got != want { got } else { want })
}

fn env_bool(k: &str) -> Option<bool> {
    std::env::var(k).ok().map(is_on)
}

fn is_on(v: String) -> bool {
    !matches!(v.to_ascii_lowercase().as_str(), "" | "0" | "off" | "false" | "no")
}

/// Render interpolation as this run starts with it.
pub fn interp_from_env() -> bool {
    melee_gx::run_setting("INTERP").is_some_and(is_on)
}

impl<G: Game> App<G> {
    /// The present period the pacer holds to (None: present as fast as presentation allows).
    fn cap_period(&self) -> Option<Duration> {
        if self.hidden {
            // nothing is shown: present (render, shots, frame-time logs) once per 60 Hz tick, never faster
            return Some(Duration::from_secs_f64(1.0 / 60.0) / melee_core::dbgenv::speed());
        }
        let mut cap = self.fps_cap;
        if self.vsync && self.refresh_hz >= 1.0 {
            if self.vrr_probe_until.is_some() {
                cap = 0.75 * self.refresh_hz; // VRR probe: frames slower than the refresh
            } else if self.vrr == Some(true) {
                let v = vrr_cap(self.refresh_hz);
                cap = if cap > 0.0 { cap.min(v) } else { v };
            }
        }
        (cap > 0.0).then(|| Duration::from_secs_f64(1.0 / cap))
    }

    /// During the VRR probe: sample the swapchain statistics once a second and vote.
    fn vrr_tick(&mut self) {
        let Some(until) = self.vrr_probe_until else { return };
        let now = Instant::now();
        if let Some(s) = self.game.display_stats() {
            match self.vrr_last {
                Some(l) if s.2 - l.2 >= 1.0 && s.0 >= l.0 && s.1 >= l.1 => {
                    let dt = s.2 - l.2;
                    let (shown, refr) = ((s.0 - l.0) as f64 / dt, (s.1 - l.1) as f64 / dt);
                    let v = judge_vrr(shown, refr, self.refresh_hz);
                    plog!("gw: video: VRR probe: {shown:.1} frames/s shown, {refr:.1} refreshes/s at {:.1} Hz -> {:?}", self.refresh_hz, v);
                    if v.is_some() && v == self.vrr_votes.0 {
                        self.vrr_votes.1 += 1;
                    } else {
                        self.vrr_votes = (v, 1);
                    }
                    self.vrr_last = Some(s);
                    if let (Some(x), 2..) = self.vrr_votes {
                        self.vrr = Some(x);
                        self.vrr_probe_until = None;
                    }
                }
                Some(l) if s.2 >= l.2 && s.0 >= l.0 && s.1 >= l.1 => {}
                _ => self.vrr_last = Some(s),
            }
        }
        if self.vrr_probe_until.is_some() && now >= until {
            self.vrr_probe_until = None;
            self.vrr = Some(false);
            plog!("gw: video: VRR probe: no verdict (statistics unavailable or inconclusive): fixed refresh assumed");
        }
        if self.vrr_probe_until.is_none() {
            let cap = self.cap_period().map_or(0.0, |p| 1.0 / p.as_secs_f64());
            plog!("gw: video: VRR {} -> {}", if self.vrr == Some(true) { "detected" } else { "not detected" }, if cap > 0.0 { format!("frame cap {cap:.1} fps") } else { "no frame cap".into() });
        }
    }

    /// A live pacing change: the cap and the vsync flag the pacer reads, the interpolation rule (the next fps
    /// sample applies an auto rule; a forced value applies now).
    fn apply_pacing(&mut self, p: Pacing) {
        if let Some(c) = p.fps_cap {
            self.fps_cap = c.max(0.0);
            self.next_present = None;
        }
        if let Some(v) = p.vsync {
            self.vsync = v;
            self.next_present = None;
        }
        if let Some(i) = p.interp {
            let game = &mut self.game;
            (self.interp, self.interp_env) = interp_switch(|on| game.set_interp(on), self.interp, i);
        }
        plog!("gw: video: pacing (live): fps cap {}, vsync {}, interp {}", if self.fps_cap > 0.0 { format!("{:.0}", self.fps_cap) } else { "none".into() }, if self.vsync { "on" } else { "off" }, if self.interp_env { "on" } else { "off" });
    }

    /// One present (the window's RedrawRequested; a hidden window gets none from Windows, so `ask_redraw` calls it).
    fn redraw(&mut self, el: &ActiveEventLoop) {
        if let Some(w) = self.window.clone() {
            // A tick that came due since the present was scheduled runs first: the in-between pose of the
            // older pair would be stale (shown after the frame it leads to exists).
            let before = self.clock.ticks;
            if !core::mem::take(&mut self.present_first) {
                self.run_due_ticks();
            }
            if self.clock.ticks != before {
                self.stale += 1;
            }
            if self.quit {
                el.exit();
                return;
            }
            // the phase of the time this present is scheduled for (the tick schedule), not of "now"
            let at = self.present_at.take().unwrap_or_else(Instant::now);
            let extra = self.last.map(|l| at.saturating_duration_since(l)).unwrap_or_default();
            let t = Instant::now();
            let cpu0 = self.trace_cpu.as_ref().and_then(|c| c.now_ns());
            let asked = self.redraw_asked.take();
            self.presented_tick = self.clock.ticks;
            let zp = melee_core::tracy::zone("present phase (prepare + draw + acquire + present)");
            melee_core::effprof::present_begin();
            self.game.present(&w, self.clock.alpha_after(extra));
            melee_core::effprof::present_end();
            drop(zp);
            if !self.game.should_quit() {
                crate::yougame::presented();
            }
            let d = t.elapsed();
            self.present_time += d;
            let end = Instant::now();
            let in_match = crate::script::IN_MATCH.load(std::sync::atomic::Ordering::Relaxed);
            if in_match {
                self.match_present.push(d.as_micros().min(u32::MAX as u128) as u32);
            } else if self.was_in_match {
                log_match_times(&mut self.match_gaps, &mut self.match_present);
            }
            self.was_in_match = in_match;
            if let Some(prev) = self.last_present_end.replace(end) {
                if in_match {
                    self.match_gaps.push((end - prev).as_micros().min(u32::MAX as u128) as u32);
                }
                // a present gap over 100 ms after boot: name its cause (ticks run meanwhile, how late the redraw
                // request was answered, how long this present took, acquires the presenter skipped) so a staging log
                // says why the screen froze
                let gap = end - prev;
                let ticks = self.clock.ticks.saturating_sub(self.ticks_at_present);
                if gap >= Duration::from_millis(100) && self.boot_done && self.gaps_logged < 200 {
                    self.gaps_logged += 1;
                    let late = asked.map_or(-1.0, |a| t.saturating_duration_since(a).as_secs_f64() * 1e3);
                    plog!(
                        "gw: present gap {:.0} ms: {} ticks ran, redraw answered after {:.1} ms, present took {:.1} ms, {}",
                        gap.as_secs_f64() * 1e3,
                        ticks,
                        late,
                        d.as_secs_f64() * 1e3,
                        self.game.present_note()
                    );
                }
            }
            self.ticks_at_present = self.clock.ticks;
            crate::script::PRESENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if !self.clock_started {
                self.clock_started = true;
                self.last = Some(Instant::now());
                self.clock.forgive();
            }
            if let (Some(f), Some(t0)) = (self.trace.as_mut(), self.run_t0) {
                use std::io::Write;
                let _ = writeln!(f, "P,{},{:.3},{:.3},{}", self.frames, (t - t0).as_secs_f64() * 1e3, d.as_secs_f64() * 1e3, cpu_ms(self.trace_cpu.as_ref(), cpu0));
            }
            if self.show_fps {
                let now = Instant::now();
                if let Some(l) = self.last_frame {
                    self.frame_us.push((now - l).as_micros().min(u32::MAX as u128) as u32);
                }
                self.last_frame = Some(now);
            }
            if melee_core::frameprof::on() {
                melee_core::frameprof::end_frame();
            }
            melee_core::tracy::frame_mark();
            melee_core::tracy::plot("present ms", d.as_secs_f64() * 1e3);
            self.frames += 1;
            self.fps_frames += 1;
            self.fps_tick(&w);
            if self.hud_on {
                self.hud_tick();
            } else {
                self.perf_tick();
            }
        }
    }

    /// Ask for a present: the window's redraw request, or under MELEE_WINDOW_HIDDEN the present itself, now (an
    /// invisible window is never sent RedrawRequested on Windows, which would stall the run at frame 0).
    fn ask_redraw(&mut self, el: &ActiveEventLoop) {
        if self.hidden {
            self.redraw(el);
        } else if let Some(w) = self.window.as_ref() {
            self.redraw_asked.get_or_insert_with(Instant::now);
            w.request_redraw();
        }
    }

    /// After the first present (the game may boot its host here, which queues the boot hints): hold the tick clock, presenting the
    /// loading frame, until [`Game::boot_ready`] or [`BOOT_WAIT_MAX`]; then restart it from now (no catch-up).
    /// Pacing only: the ticks are unchanged.
    fn boot_holding(&mut self) -> bool {
        if self.boot_done || self.window.is_none() || !self.clock_started {
            return false;
        }
        let t0 = *self.boot_t0.get_or_insert_with(Instant::now);
        if self.game.boot_ready() || t0.elapsed() >= BOOT_WAIT_MAX {
            self.boot_done = true;
            self.last = Some(Instant::now());
            self.clock.forgive();
            plog!("gw: boot: tick clock held {:.1} ms for the boot hints", t0.elapsed().as_secs_f64() * 1e3);
            return false;
        }
        true
    }

    fn run_due_ticks(&mut self) {
        self.run_due_ticks_at(Instant::now());
    }

    /// [`Self::run_due_ticks`] with the clock read as `now` (a tick due within [`EARLY_TICK`] runs at once, on the
    /// same 60 Hz grid: the clock counts it as run at its due time).
    fn run_due_ticks_at(&mut self, now: Instant) {
        if self.game.present_now() {
            // A present is owed first (a screenshot of the tick that asked for it): the redraw that follows a tick
            // loop calls here again, and a tick that had come due meanwhile would make the shot the NEXT frame's,
            // run to run as the load fell (Pokemon Stadium shots at one scene age differed by a tick). The time
            // stays in the clock; the ticks run right after the present.
            return;
        }
        if !self.clock_started && self.window.is_some() {
            return; // the first present starts the clock (pacing only: the ticks are unchanged)
        }
        if self.boot_holding() {
            return;
        }
        let dt = self.last.map(|l| now.saturating_duration_since(l)).unwrap_or_default();
        self.last = Some(now);
        for _ in 0..self.clock.advance(dt) {
            let ztick = melee_core::tracy::zone("tick");
            let t = Instant::now();
            let cpu0 = self.trace_cpu.as_ref().and_then(|c| c.now_ns());
            self.game.tick(&mut self.pads);
            if let Some(on) = self.game.take_hud_request(self.hud_on) {
                if on != self.hud_on {
                    self.hud_toggle();
                }
            }
            if let Some(p) = self.game.take_pacing() {
                self.apply_pacing(p);
            }
            let ppm = self.game.tick_speed_ppm();
            if ppm != self.clock.speed_ppm {
                if self.speed_logged < 20 {
                    self.speed_logged += 1;
                    plog!("gw: tick clock speed {:+.4} % (time sync)", ppm as f64 / 1e4);
                }
                self.clock.set_speed_ppm(ppm);
            }
            let el = t.elapsed();
            drop(ztick);
            melee_core::tracy::frame_mark_named("tick");
            self.tick_time += el;
            if melee_core::frameprof::on() {
                melee_core::frameprof::tick_done(el.as_nanos() as u64);
            }
            if let (Some(f), Some(t0)) = (self.trace.as_mut(), self.run_t0) {
                use std::io::Write;
                let _ = writeln!(f, "T,{},{:.3},{:.3},{}", self.clock.ticks, (t - t0).as_secs_f64() * 1e3, el.as_secs_f64() * 1e3, cpu_ms(self.trace_cpu.as_ref(), cpu0));
            }
            if self.show_fps {
                self.tick_us.push(el.as_micros().min(u32::MAX as u128) as u32);
            }
            if self.game.should_quit() {
                self.quit = true;
                break;
            }
            if self.game.present_now() {
                break; // the rest of the due time stays in the clock
            }
            if !self.boot_done && self.window.is_some() {
                break; // the boot hold decides when the next tick runs
            }
            if el >= LOAD_TICK {
                // A scene load (archive parse, device open): the real time it took is not owed to the sim. Without
                // this the next advance runs MAX_CATCH_UP ticks back to back (a fast-forward burst right after the
                // load, no presents in between). Pacing only: the ticks themselves are unchanged.
                self.last = Some(Instant::now());
                self.clock.forgive();
                break;
            }
        }
    }

    /// Once a second: measure render fps / sim tps, apply MELEE_INTERP, show MELEE_SHOW_FPS.
    fn fps_tick(&mut self, w: &Arc<Window>) {
        let now = Instant::now();
        let t0 = *self.fps_t0.get_or_insert(now);
        let dt = (now - t0).as_secs_f64();
        if dt < 1.0 {
            return;
        }
        let fps = self.fps_frames as f64 / dt;
        let tps = (self.clock.ticks - self.fps_ticks0) as f64 / dt;
        self.fps_t0 = Some(now);
        self.fps_frames = 0;
        self.fps_ticks0 = self.clock.ticks;
        let (sim_ms, ren_ms) = (std::mem::take(&mut self.tick_time).as_secs_f64() * 1e3, std::mem::take(&mut self.present_time).as_secs_f64() * 1e3);
        // interpolation is off unless forced on (MELEE_INTERP=1): one rendered frame per sim tick
        let game = &mut self.game;
        (self.interp, self.interp_env) = interp_switch(|on| game.set_interp(on), self.interp, self.interp_env);
        if melee_core::frameprof::on() {
            self.profile_pacing(fps);
        }
        if self.show_fps {
            plog!("gw: fps: render {fps:.1} sim {tps:.1} tps (interp {}; sim {:.0} ms, render {:.0} ms of {:.0})", if self.interp { "on" } else { "off" }, sim_ms, ren_ms, dt * 1e3);
            let extra = self.game.status_line().map_or(String::new(), |x| format!(" - {x}"));
            if !extra.is_empty() {
                plog!("gw: status:{extra}");
            }
            if !crate::yougame::embedded() {
                w.set_title(&format!("{} - {fps:.0} fps / {tps:.1} tps{extra}", self.cfg.title));
            }
        }
    }

    /// The profiler's expected present interval (the cap, else the refresh with vsync, else the measured rate) and
    /// the display facts for its report.
    fn profile_pacing(&mut self, fps: f64) {
        let exp = match self.cap_period() {
            Some(p) => p.as_secs_f64() * 1e6,
            None if self.vsync && self.refresh_hz >= 1.0 => 1e6 / self.refresh_hz,
            None => 1e6 / fps.max(1.0),
        };
        melee_core::frameprof::set_pacing(exp as u64, self.interp);
        let line = format!(
            "{:.0} Hz refresh, vsync {}, fps cap {}, VRR {}, interpolation {} ({}), window {}x{}, fullscreen {:?}, expected frame interval {:.2} ms",
            self.refresh_hz, if self.vsync { "on" } else { "off" }, if self.fps_cap > 0.0 { format!("{:.0}", self.fps_cap) } else { "none".into() },
            match self.vrr { Some(true) => "detected", Some(false) => "no", None => "probing" }, if self.interp { "on" } else { "off" },
            if self.interp_env { "explicit on" } else { "default off" },
            self.window.as_ref().map_or(0, |w| w.inner_size().width), self.window.as_ref().map_or(0, |w| w.inner_size().height), self.fullscreen, exp / 1e3
        );
        if line != self.profile_line {
            melee_core::frameprof::info("pacing", &line);
            self.profile_line = line;
        }
    }

    /// Twice a second while the overlay is on: fps, frame time (mean / worst), sim rate, then the game's lines.
    fn hud_tick(&mut self) {
        let now = Instant::now();
        if let Some(l) = self.hud_last_frame.replace(now) {
            self.hud_frames.push((now - l).as_micros().min(u32::MAX as u128) as u32);
        }
        let t0 = *self.hud_t0.get_or_insert(now);
        let dt = (now - t0).as_secs_f64();
        if dt < 0.5 && self.hud_shown {
            return;
        }
        self.hud_t0 = Some(now);
        let (frames, ticks) = (self.frames - self.hud_n.0, self.clock.ticks - self.hud_n.1);
        self.hud_n = (self.frames, self.clock.ticks);
        let (mean, worst) = self.hud_frames.take();
        let (fps, tps) = if dt > 0.0 { (frames as f64 / dt, ticks as f64 / dt) } else { (0.0, 0.0) };
        use crate::overlay::*;
        let mut lines = vec![
            (format!("{fps:.0} fps  {mean:.1} ms (worst {worst:.1})"), if worst > 34.0 { WARN } else { WHITE }),
            (format!("sim {tps:.1} tps{}", if self.interp { "  interp" } else { "" }), if dt > 0.0 && (tps - 60.0).abs() > 1.5 { WARN } else { DIM }),
        ];
        lines.extend(self.game.overlay_lines());
        self.hud_shown = true;
        self.game.set_hud(Some(lines));
    }

    /// Twice a second while the F3 HUD is off: the FPS / ping readout, when the game wants it (top left, as Dolphin's).
    fn perf_tick(&mut self) {
        let now = Instant::now();
        let t0 = *self.perf_t0.get_or_insert(now);
        let dt = (now - t0).as_secs_f64();
        if !std::mem::take(&mut self.perf_now) && dt < 0.5 && (self.perf_shown || dt > 0.0) {
            return;
        }
        let Some(ping) = self.game.perf_readout() else {
            if std::mem::take(&mut self.perf_shown) {
                self.game.set_hud(None);
            }
            self.perf_t0 = Some(now);
            self.perf_n = self.frames;
            return;
        };
        let frames = self.frames - self.perf_n;
        self.perf_t0 = Some(now);
        self.perf_n = self.frames;
        // the first refresh has no interval yet: the line waits for the next one rather than read 0
        if dt <= 0.0 {
            return;
        }
        let lines = perf_lines(frames as f64 / dt, ping);
        self.perf_shown = true;
        self.game.set_hud(Some(lines));
    }

    fn hud_toggle(&mut self) {
        self.perf_shown = false;
        self.perf_t0 = None;
        self.hud_on = !self.hud_on;
        plog!("gw: overlay {}", if self.hud_on { "on" } else { "off" });
        if !self.hud_on {
            self.hud_shown = false;
            self.game.set_hud(None);
        } else {
            self.hud_t0 = None;
            self.hud_last_frame = None;
            self.hud_frames.take();
            self.hud_n = (self.frames, self.clock.ticks);
        }
    }

    /// `gw_pad_focus_tick`: a loss acts after 100 ms, a gain at once.
    fn focus_tick(&mut self) {
        let want_release = self.focus_lost_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(100));
        if want_release && !self.focus_released {
            self.focus_released = true;
            self.pads.set_focus(false);
        } else if !want_release && self.focus_released {
            self.focus_released = false;
            self.pads.set_focus(true);
        }
    }
}

impl<G: Game> ApplicationHandler for App<G> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title(self.cfg.title.clone())
            .with_active(self.cfg.active)
            .with_inner_size(winit::dpi::LogicalSize::new(self.cfg.width, self.cfg.height));
        // MELEE_WINDOW_UNFOCUSED=1 (test harnesses): never take the user's keyboard focus.
        // MELEE_WINDOW_UNFOCUSED=hidden also leaves the window invisible (EFB shots still work).
        if let Ok(v) = std::env::var("MELEE_WINDOW_UNFOCUSED") {
            attrs = attrs.with_active(false);
            if v == "hidden" {
                attrs = attrs.with_visible(false);
            } else {
                attrs = attrs.with_window_level(winit::window::WindowLevel::AlwaysOnBottom);
            }
        }
        if crate::yougame::embedded() {
            attrs = yougame_box_attrs(attrs);
        }
        let hidden = window_hidden();
        if hidden {
            attrs = attrs.with_active(false).with_visible(false);
            #[cfg(windows)]
            {
                use winit::platform::windows::WindowAttributesExtWindows;
                attrs = attrs.with_skip_taskbar(true);
            }
            plog!("gw: video: hidden window (MELEE_WINDOW_HIDDEN): renders, never shown");
        }
        let unattended = hidden || std::env::var_os("MELEE_WINDOW_UNFOCUSED").is_some();
        if self.cfg.fullscreen != FullscreenMode::Off && unattended {
            plog!("gw: video: fullscreen ignored under MELEE_WINDOW_UNFOCUSED (a test run never takes the screen)");
        }
        match el.create_window(attrs) {
            Ok(w) => {
                if self.cfg.fullscreen != FullscreenMode::Off && !unattended {
                    w.set_fullscreen(winit_fullscreen(&w, self.cfg.fullscreen));
                    self.fullscreen = self.cfg.fullscreen;
                    plog!("gw: video: fullscreen {:?}", self.fullscreen);
                }
                let sz = w.inner_size();
                self.game.resized(sz.width, sz.height);
                self.refresh_hz = std::env::var("MELEE_REFRESH_HZ").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| {
                    w.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map_or(0.0, |r| r as f64 / 1000.0)
                });
                self.vrr = match self.vrr_mode {
                    VrrMode::On => Some(true),
                    VrrMode::Off => Some(false),
                    VrrMode::Auto => None,
                };
                if self.vrr.is_none() {
                    if self.vsync && !self.hidden && self.refresh_hz >= 75.0 && self.decoupled {
                        self.vrr_probe_until = Some(Instant::now() + Duration::from_secs(6));
                    } else {
                        self.vrr = Some(false);
                    }
                }
                plog!("gw: video: refresh {:.2} Hz, vsync {}, VRR {:?}{}, fps cap {}", self.refresh_hz, if self.vsync { "on" } else { "off" }, self.vrr_mode,
                    if self.vrr_probe_until.is_some() { " (probing)" } else { "" }, if self.fps_cap > 0.0 { format!("{:.1}", self.fps_cap) } else { "none".into() });
                self.window = Some(Arc::new(w));
            }
            Err(e) => {
                plog!("gw: video: window creation failed: {e}");
                el.exit();
            }
        }
        self.last = Some(Instant::now());
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(sz) => {
                if melee_core::frameprof::on() {
                    profile_window(melee_core::frameprof::Text::new().s("resize ").n(sz.width as i64).s("x").n(sz.height as i64));
                }
                self.game.resized(sz.width, sz.height)
            }
            WindowEvent::Occluded(o) if melee_core::frameprof::on() => profile_window(melee_core::frameprof::Text::new().s(if o { "window hidden (occluded)" } else { "window visible again" })),
            WindowEvent::Moved(_) if melee_core::frameprof::on() => profile_window(melee_core::frameprof::Text::new().s("window moved")),
            WindowEvent::Focused(f) => {
                if !f {
                    // the window loses the key's release with the focus: a Ctrl+F press owned now would keep the next
                    // plain F (X) from the pads (Nov 29 reviews); a Ctrl released while unfocused is never reported
                    // either, so the modifiers go too (the next ModifiersChanged restores them)
                    self.perf_key = false;
                    self.mods = ModifiersState::empty();
                }
                if melee_core::frameprof::on() {
                    profile_window(melee_core::frameprof::Text::new().s(if f { "focus gained" } else { "focus lost" }));
                }
                if f {
                    self.focus_lost_at = None;
                    self.pads.focused = true;
                } else {
                    self.focus_lost_at = Some(Instant::now());
                    self.pads.focused = false;
                    crate::yougame::focus_lost();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(w) = self.window.as_ref() {
                    let sz = w.inner_size();
                    record_cursor_pos(position.x, position.y, sz.width as f64, sz.height as f64);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64,
                    MouseScrollDelta::PixelDelta(p) => p.y,
                };
                MOUSE_WHEEL.fetch_add((y > 0.0) as i32 - (y < 0.0) as i32, Ordering::Relaxed);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button == MouseButton::Left {
                    MOUSE_HELD.store(state == ElementState::Pressed, Ordering::Relaxed);
                }
                if state != ElementState::Pressed {
                    return;
                }
                if crate::yougame::embedded() {
                    // a child window does not take the keyboard by itself: a click into the box does
                    if let Some(w) = self.window.as_ref() {
                        ygwin::focus(w, true);
                    }
                }
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(k) = event.physical_key {
                    if crate::yougame::active() {
                        // YouGame shortcuts (notes/yougame.md): Shift+Esc goes to the app, Shift+Tab opens the menu.
                        let down = event.state == ElementState::Pressed;
                        if k == KeyCode::Escape && self.mods.shift_key() {
                            if down && !event.repeat {
                                crate::yougame::relay_escape();
                            }
                            return;
                        }
                        if k == KeyCode::Tab && ((down && self.mods.shift_key()) || (!down && self.yg_tab)) {
                            self.yg_tab = down;
                            crate::yougame::shift_tab(down, event.repeat);
                            return;
                        }
                    }
                    let enter = matches!(k, KeyCode::Enter | KeyCode::NumpadEnter);
                    if enter && self.mods.alt_key() && crate::yougame::embedded() {
                        return; // the page owns full screen in the player box; winit's style change would undo WS_CHILD
                    }
                    if enter && self.mods.alt_key() {
                        // Alt+Enter: fullscreen <-> window (the key never reaches the pads)
                        if event.state == ElementState::Pressed && !event.repeat {
                            if let Some(w) = self.window.as_ref() {
                                let next = FullscreenMode::toggled(self.fullscreen, self.cfg.fullscreen);
                                w.set_fullscreen(winit_fullscreen(w, next));
                                self.fullscreen = next;
                                plog!("gw: video: Alt+Enter -> fullscreen {next:?}");
                                if melee_core::frameprof::on() {
                                    profile_window(melee_core::frameprof::Text::new().s("Alt+Enter: fullscreen switch"));
                                }
                            }
                        }
                        return;
                    }
                    if k == KeyCode::KeyF {
                        // Ctrl+F: the FPS / ping readout on/off. Only the press that toggled is kept from the pads (F is
                        // X by default), with its own repeats and release; an F pressed without Ctrl reaches them, its
                        // release too, whatever Ctrl does meanwhile (the Shift+Tab ownership rule).
                        let down = event.state == ElementState::Pressed;
                        let (toggle, swallow, owned) = ctrl_f_route(self.perf_key, down, event.repeat, self.mods.control_key(), self.mods.alt_key());
                        self.perf_key = owned;
                        if toggle {
                            self.game.perf_toggle();
                            self.perf_t0 = None;
                            self.perf_now = true;
                        }
                        if swallow {
                            return;
                        }
                    }
                    if k == KeyCode::F3 {
                        // F3: the HUD overlay on/off (the key never reaches the pads)
                        if event.state == ElementState::Pressed && !event.repeat {
                            self.hud_toggle();
                        }
                        return;
                    }
                    // text chat (the bin's chat.rs) sees a key before the pads and any UI mod: an open line takes every
                    // press; Y / U / Enter open one where chat is available
                    if let Some(h) = CHAT_KEY.get() {
                        let down = event.state == ElementState::Pressed;
                        let text = if down { event.text.as_deref().unwrap_or("") } else { "" };
                        let bound = self.pads.key_bound(k);
                        match h(&format!("{k:?}"), down, text, self.mods.control_key(), self.mods.alt_key(), bound) {
                            KeyVerdict::Pass => {}
                            KeyVerdict::Swallow => return,
                            KeyVerdict::Opened => {
                                // every key the pads hold is let go: nothing typed from here reaches a fighter
                                for held in self.pads.keys_down.clone() {
                                    self.pads.key_event(held, false);
                                }
                                return;
                            }
                        }
                    }
                    let down = event.state == ElementState::Pressed;
                    if self.pads.ui_keys.is_some() {
                        // a UI holds the keyboard: its events, never the pads
                        self.pads.key_event_while_ui_holds(k, down, event.repeat, event.text.as_deref().unwrap_or(""));
                        return;
                    }
                    if event.repeat && self.pads.ui_key_pressed == Some(k) {
                        return; // the key that closed a UI, still held: Enter confirms a search and is Start on the pads
                    }
                    self.pads.key_event(k, down);
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw(el);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.focus_tick();
        if crate::yougame::active() {
            if crate::yougame::quit_requested() {
                self.quit = true;
            }
            if let Some(w) = self.window.as_ref() {
                let w = Arc::clone(w);
                self.ygbox.run(&w, crate::yougame::take_box_commands());
            }
        }
        if !self.present_first {
            self.run_due_ticks();
        }
        if self.quit {
            el.exit();
            return;
        }
        self.vrr_tick();
        if self.boot_holding() {
            // boot: the loading frame until the boot work is in (pacing only; no tick runs meanwhile)
            sleep_until(Instant::now() + Duration::from_millis(4));
            self.ask_redraw(el);
            el.set_control_flow(ControlFlow::Poll);
            return;
        }
        if let (Some(period), true) = (self.cap_period(), self.decoupled && self.window.is_some()) {
            // paced: present on a fixed grid; sleep to the next slot, or to the next tick if that comes first
            let now = Instant::now();
            let target = *self.next_present.get_or_insert(now);
            if now + Duration::from_micros(200) >= target {
                // the next slot is one period on, unless we fell behind by more than a period (then from now)
                let next = target + period;
                self.next_present = Some(if next + period < now { now + period } else { next });
                self.present_at = Some(target.max(now));
                self.ask_redraw(el);
            } else {
                let tick_due = self.last.map_or(target, |l| l + self.clock.until_next());
                if tick_due < target && target - tick_due < period / 2 && !self.game.present_now() {
                    // the next slot comes soon after the next tick: present at the tick's time, then run it. A long
                    // tick (a scene load) then starts right after a present instead of mid-slot, so the present after
                    // it is one tick's length later instead of the slot phase plus the tick. Pacing only.
                    melee_core::frameprof::time(melee_core::frameprof::C::SleepNs, || sleep_until(tick_due));
                    self.next_present = Some(Instant::now());
                    self.present_first = true;
                } else if tick_due < target && tick_due <= now + EARLY_TICK && !self.present_first && !self.game.present_now() {
                    // the next tick comes before the next present slot and is nearly due: run it now instead of
                    // sleeping up to it (a long tick, a scene load, then still lands in this present slot instead of
                    // pushing the present past it by the sleep). Pacing only: the clock counts it at its due time.
                    self.run_due_ticks_at(tick_due);
                    if self.quit {
                        el.exit();
                        return;
                    }
                } else {
                    melee_core::frameprof::time(melee_core::frameprof::C::SleepNs, || sleep_until(target.min(tick_due)));
                }
            }
            el.set_control_flow(ControlFlow::Poll);
            return;
        }
        // pacing: present only when a new tick exists (or the game asks / decoupled), one frame per 60 Hz tick
        if self.decoupled || self.clock.ticks != self.presented_tick || self.game.present_now() {
            self.ask_redraw(el);
        }
        if self.decoupled {
            // Render as fast as presentation allows (vsync on: blocks in present at the refresh
            // rate; off: uncapped). The fixed-step clock still runs exactly 60 ticks a second.
            el.set_control_flow(ControlFlow::Poll);
        } else if self.clock.ticks != self.presented_tick || self.game.present_now() {
            // a new tick is waiting for its present: draw it now
            el.set_control_flow(ControlFlow::Poll);
        } else {
            // Once per tick: sleep precisely to the next tick. The event loop's own timed wait (WaitUntil) wakes on
            // the OS timer's coarse grid and woke up to ~15 ms late (frames of 20-30 ms in a 60 Hz present stream).
            // Window events that arrive meanwhile are handled right after (the pads are read per tick anyway).
            let due = self.last.map_or_else(Instant::now, |l| l + self.clock.until_next());
            melee_core::frameprof::time(melee_core::frameprof::C::SleepNs, || sleep_until(due));
            el.set_control_flow(ControlFlow::Poll);
        }
    }
}

/// A window event for the profiler.
fn profile_window(t: melee_core::frameprof::Text) {
    melee_core::frameprof::add(melee_core::frameprof::C::WindowEvents, 1);
    melee_core::frameprof::event(melee_core::frameprof::Kind::Window, t, 0, 0);
}

/// The YouGame player box (YOUGAME_EMBED=1): the class and caption the app's launcher finds the window by, no frame,
/// hidden until the page says `show`; a child of YOUGAME_EMBED_PARENT when the app passes one (unverified on Windows).
fn yougame_box_attrs(mut attrs: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    attrs = attrs.with_title("Melee Unlocked").with_decorations(false).with_visible(false);
    #[cfg(windows)]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        attrs = attrs.with_class_name("MeleePortWindow");
        if let Some(h) = std::env::var("YOUGAME_EMBED_PARENT").ok().and_then(|v| v.trim().parse::<isize>().ok()).and_then(std::num::NonZeroIsize::new) {
            let raw = winit::raw_window_handle::RawWindowHandle::Win32(winit::raw_window_handle::Win32WindowHandle::new(h));
            // SAFETY: the app guarantees the parent outlives us; winit only passes it to CreateWindowEx.
            attrs = unsafe { attrs.with_parent_window(Some(raw)) };
            plog!("yougame: player box: parent window from YOUGAME_EMBED_PARENT");
        }
    }
    attrs
}

/// How long the window waits for the app's launcher to adopt it before showing itself on its own (Hero's is 30 s too).
const YG_ADOPT_WAIT: Duration = Duration::from_secs(30);

/// The player box's commands, on the window thread: `rect x y w h`, `show` / `hide`, `focus` / `blur` (`view`,
/// `scale`, ... are ignored; `volume` never comes here, the stdin thread applies it). The launcher (yougame-sandbox.exe) makes our window a child of the app's
/// (WS_CHILD, then SetParent) from outside the process. winit's own setters rewrite GWL_STYLE from its flags
/// (set_visible), which dropped WS_CHILD and tore the window back out to the desktop, and its focus_window fakes
/// an Alt key press. So the box is driven with plain Win32 calls on the HWND, and winit's flags are left alone.
#[derive(Default)]
struct YgBox {
    t0: Option<Instant>,
    adopted: bool,
    standalone: bool,
    held: Vec<String>,
}

impl YgBox {
    fn run(&mut self, w: &Window, cmds: Vec<String>) {
        if window_hidden() {
            return; // a hidden run is never shown or focused
        }
        let t0 = *self.t0.get_or_insert_with(Instant::now);
        if !self.adopted && !self.standalone {
            if ygwin::adopted(w) {
                self.adopted = true;
                plog!("yougame: window: in the YouGame player box (adopted after {} ms)", t0.elapsed().as_millis());
            } else if t0.elapsed() >= YG_ADOPT_WAIT {
                self.standalone = true;
                self.held.clear();
                plog!("yougame: window: the app did not take the window into its player box; showing it on its own");
                w.set_decorations(true);
                w.set_visible(true);
            } else {
                // Not adopted yet: a rect is parent-relative, so applying it now would put the window on the desktop.
                self.held.extend(cmds);
                if self.held.len() > 64 {
                    let n = self.held.len() - 64;
                    self.held.drain(..n);
                }
                return;
            }
        }
        if self.standalone {
            return;
        }
        let cmds = if self.held.is_empty() {
            cmds
        } else {
            let mut h = std::mem::take(&mut self.held);
            h.extend(cmds);
            h
        };
        for c in cmds {
            let mut it = c.split_whitespace();
            let verb = it.next().unwrap_or("");
            let n: Vec<i32> = it.map_while(|v| v.parse().ok()).collect();
            match verb {
                "rect" if n.len() == 4 && n[2] > 0 && n[3] > 0 => ygwin::place(w, n[0], n[1], n[2].min(16384), n[3].min(16384)),
                "show" => ygwin::show(w, true),
                "hide" => ygwin::show(w, false),
                "focus" => ygwin::focus(w, true),
                "blur" => ygwin::focus(w, false),
                _ => plog!("yougame: player box command ignored: {}", c.chars().take(60).collect::<String>()),
            }
        }
    }
}

/// Win32 calls on our own HWND for the player box (other platforms: winit's, which keep no style of their own).
#[cfg(windows)]
mod ygwin {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetDesktopWindow, GetWindowLongPtrW, SetWindowPos, ShowWindow, GA_PARENT, GWL_STYLE, HWND_TOP, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNA, WS_CHILD,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    fn hwnd(w: &Window) -> Option<HWND> {
        match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
            _ => None,
        }
    }

    /// Adopted = WS_CHILD and a real parent (the launcher sets WS_CHILD before SetParent; a parent alone is no proof).
    pub fn adopted(w: &Window) -> bool {
        let Some(h) = hwnd(w) else { return false };
        // SAFETY: plain queries on our own live window.
        unsafe {
            let p = GetAncestor(h, GA_PARENT);
            !p.is_null() && p != GetDesktopWindow() && (GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CHILD) != 0
        }
    }

    /// Parent-relative physical pixels, as the app sends them. WM_SIZE follows synchronously (winit's Resized).
    pub fn place(w: &Window, x: i32, y: i32, cw: i32, ch: i32) {
        let Some(h) = hwnd(w) else { return };
        // SAFETY: our own window, on its own thread.
        unsafe { SetWindowPos(h, std::ptr::null_mut(), x, y, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    pub fn show(w: &Window, on: bool) {
        let Some(h) = hwnd(w) else { return };
        // SAFETY: as above. SW_SHOWNA: shown without taking activation; a hide while holding the keys hands them back.
        unsafe {
            if !on && GetFocus() == h {
                SetFocus(GetAncestor(h, GA_PARENT));
            }
            ShowWindow(h, if on { SW_SHOWNA } else { SW_HIDE });
            if on {
                SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    /// The keyboard to the game (`focus`, a click) or back to the app (`blur`). SetFocus works across the two
    /// processes because a child's input queue is attached to its parent's; no synthesized input.
    pub fn focus(w: &Window, on: bool) {
        let Some(h) = hwnd(w) else { return };
        // SAFETY: as above.
        unsafe {
            if on {
                if GetFocus() != h {
                    SetFocus(h);
                }
            } else if GetFocus() == h {
                SetFocus(GetAncestor(h, GA_PARENT));
            }
        }
    }
}

#[cfg(not(windows))]
mod ygwin {
    use winit::window::Window;
    pub fn adopted(_: &Window) -> bool {
        true
    }
    pub fn place(w: &Window, x: i32, y: i32, cw: i32, ch: i32) {
        w.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
        let _ = w.request_inner_size(winit::dpi::PhysicalSize::new(cw as u32, ch as u32));
    }
    pub fn show(w: &Window, on: bool) {
        w.set_visible(on);
    }
    pub fn focus(w: &Window, on: bool) {
        if on {
            w.focus_window();
        }
    }
}

thread_local! {
    static EVENT_LOOP: std::cell::RefCell<Option<EventLoop<()>>> = const { std::cell::RefCell::new(None) };
}

/// The process's winit event loop (winit allows one per process): made on first use and kept, so a window run
/// before the game (the bin's setup window) and the game's own window share it (`run_app_on_demand`).
pub fn with_event_loop<R>(f: impl FnOnce(&mut EventLoop<()>) -> R) -> Result<R, winit::error::EventLoopError> {
    EVENT_LOOP.with(|c| {
        let mut slot = c.borrow_mut();
        if slot.is_none() {
            *slot = Some(EventLoop::new()?);
        }
        Ok(f(slot.as_mut().expect("event loop")))
    })
}

/// Open a window and run until it closes or the game quits. Returns (ticks run, ticks dropped).
pub fn run_windowed<G: Game>(game: G, pads: PadSystem, cfg: WindowConfig) -> Result<(u64, u64), winit::error::EventLoopError> {
    let hud_on = cfg.overlay || env_bool("MELEE_OVERLAY").unwrap_or(false);
    let mut app = App {
        game,
        pads,
        cfg,
        window: None,
        clock: FixedStep::default(),
        last: None,
        focus_lost_at: None,
        focus_released: false,
        quit: false,
        // MELEE_RENDER_DECOUPLED=0 restores the old once-per-tick redraw.
        // Default: one present per sim tick (no interpolation). MELEE_INTERP=1 (or MELEE_RENDER_DECOUPLED=1)
        // brings back rendering at the display rate.
        decoupled: env_bool("MELEE_RENDER_DECOUPLED").unwrap_or(interp_from_env()),
        presented_tick: u64::MAX,
        interp_env: interp_from_env(),
        interp: false,
        show_fps: env_bool("MELEE_SHOW_FPS").unwrap_or(false),
        fps_t0: None,
        fps_frames: 0,
        fps_ticks0: 0,
        mods: ModifiersState::empty(),
        fullscreen: FullscreenMode::Off,
        frames: 0,
        run_t0: Some(Instant::now()),
        tick_time: Duration::ZERO,
        present_time: Duration::ZERO,
        trace: std::env::var_os("MELEE_FRAME_TIMES").and_then(|p| std::fs::File::create(p).ok()).map(|f| std::io::BufWriter::with_capacity(1 << 20, f)),
        trace_cpu: std::env::var_os("MELEE_FRAME_TIMES").map(|_| melee_core::threadcpu::ThreadCpu::new()),
        tick_us: Vec::new(),
        frame_us: Vec::new(),
        last_frame: None,
        hud_on,
        hud_t0: None,
        hud_frames: Default::default(),
        hud_last_frame: None,
        hud_n: (0, 0),
        hud_shown: false,
        perf_shown: false,
        perf_t0: None,
        perf_key: false,
        perf_now: false,
        perf_n: 0,
        hidden: window_hidden(),
        fps_cap: melee_gx::run_setting("FPS_CAP").and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| *v > 0.0).unwrap_or(0.0),
        vsync: crate::gfx::vsync_from_env(),
        vrr_mode: melee_gx::run_setting("VRR").and_then(|v| VrrMode::parse(&v)).unwrap_or(VrrMode::Auto),
        vrr: None,
        refresh_hz: 0.0,
        next_present: None,
        present_at: None,
        present_first: false,
        clock_started: false,
        boot_t0: None,
        boot_done: false,
        vrr_probe_until: None,
        vrr_last: None,
        vrr_votes: (None, 0),
        stale: 0,
        speed_logged: 0,
        redraw_asked: None,
        last_present_end: None,
        match_gaps: Vec::new(),
        match_present: Vec::new(),
        was_in_match: false,
        ticks_at_present: 0,
        gaps_logged: 0,
        yg_tab: false,
        ygbox: YgBox::default(),
        profile_line: String::new(),
    };
    if let Some(f) = app.trace.as_mut() {
        use std::io::Write;
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let _ = writeln!(f, "S,0,{:.3},0,", unix.as_secs_f64() * 1e3);
    }
    // the startup switch as every later one: the loop follows what the game applied (rv46)
    let game = &mut app.game;
    (app.interp, app.interp_env) = interp_switch(|on| game.set_interp(on), app.interp, app.interp_env);
    // run_app is run_app_on_demand on Windows / X11 / Wayland; on demand, the loop survives for reuse
    with_event_loop(|el| {
        use winit::platform::run_on_demand::EventLoopExtRunOnDemand;
        el.run_app_on_demand(&mut app)
    })??;
    melee_core::frameprof::finish();
    if let Some(f) = app.trace.as_mut() {
        use std::io::Write;
        let _ = f.flush();
    }
    if app.show_fps {
        let secs = app.run_t0.map(|t| t.elapsed().as_secs_f64()).unwrap_or(1.0).max(1e-9);
        plog!("gw: fps: run total: {} frames, {} ticks in {secs:.2}s = render {:.1} fps, sim {:.2} tps", app.frames, app.clock.ticks, app.frames as f64 / secs, app.clock.ticks as f64 / secs);
        let (mut t, mut f) = (std::mem::take(&mut app.tick_us), std::mem::take(&mut app.frame_us));
        // 1% low: the frame rate of the slowest 1% of frames (their mean interval)
        let low = {
            let mut g = f.clone();
            g.sort_unstable_by(|a, b| b.cmp(a));
            let n = (g.len() / 100).max(1).min(g.len());
            let mean = g[..n].iter().map(|&x| x as f64).sum::<f64>() / n.max(1) as f64;
            if mean > 0.0 { 1e6 / mean } else { 0.0 }
        };
        plog!("gw: pacing: {} presents dropped stale (a tick came due first)", app.stale);
        plog!(
            "gw: perf: tick p50 {:.2} ms p99 {:.2} ms max {:.2} ms ({} ticks); frame p50 {:.2} ms p99 {:.2} ms max {:.2} ms, 1% low {:.0} fps ({} frames)",
            quantile(&mut t, 0.5), quantile(&mut t, 0.99), quantile(&mut t, 1.0), t.len(),
            quantile(&mut f, 0.5), quantile(&mut f, 0.99), quantile(&mut f, 1.0), low, f.len()
        );
    }
    Ok((app.clock.ticks, app.clock.dropped))
}

/// The per-match frame-time summary: the gap between presents (what the player sees as frame time) and the time the
/// present call itself took, with mean / p99 / worst and how many went over 20 ms and over 33 ms. (Not 16.7: a steady
/// 60 Hz cadence reads 16.66 or 16.70, so half of all smooth frames count as "over 16.7"; notes/lowgpu.md.) Clears both lists.
fn log_match_times(gaps: &mut Vec<u32>, present: &mut Vec<u32>) {
    fn stats(v: &mut Vec<u32>) -> Option<String> {
        if v.is_empty() {
            return None;
        }
        v.sort_unstable();
        let n = v.len();
        let mean = v.iter().map(|&x| x as f64).sum::<f64>() / n as f64 / 1e3;
        let p99 = v[((n - 1) as f64 * 0.99) as usize] as f64 / 1e3;
        let worst = v[n - 1] as f64 / 1e3;
        let late = v.iter().filter(|&&x| x > 20_000).count();
        let missed = v.iter().filter(|&&x| x > 33_000).count();
        Some(format!("{n} presents, mean {mean:.2} ms, p99 {p99:.2} ms, worst {worst:.2} ms, {late} over 20 ms, {missed} over 33 ms"))
    }
    if let (Some(g), Some(p)) = (stats(gaps), stats(present)) {
        plog!("gw: perf: match frame times: present gap: {g}; present call: {}", p.split_once(", ").map_or(p.as_str(), |x| x.1));
    }
    gaps.clear();
    present.clear();
}

/// The FPS / ping readout's lines: "FPS: 60", then "Ping: 42 ms" online (Dolphin's top-left OSD wording).
pub fn perf_lines(fps: f64, ping: Option<u32>) -> Vec<crate::overlay::Line> {
    use crate::overlay::*;
    let mut l = vec![(format!("FPS: {:.0}", fps.max(0.0)), if fps > 0.0 && fps < 55.0 { WARN } else { WHITE })];
    if let Some(p) = ping {
        l.push((if p == 0 { "Ping: --".to_string() } else { format!("Ping: {p} ms") }, if p > 120 { WARN } else { WHITE }));
    }
    l
}

/// The F key with the Ctrl+F toggle: (toggle now, keep this event from the pads, the press owned by Ctrl+F after it).
/// A fresh Ctrl+F press toggles and is owned; the owned press's repeats and its release stay away from the pads (Ctrl
/// let go or not); every other F event (a press without Ctrl, its repeats and its release, Ctrl or not) is the pads'.
pub fn ctrl_f_route(owned: bool, down: bool, repeat: bool, ctrl: bool, alt: bool) -> (bool, bool, bool) {
    if down && !repeat && ctrl && !alt {
        return (true, true, true);
    }
    if owned {
        return (false, true, down);
    }
    (false, false, false)
}

#[cfg(test)]
mod offscreen_tests {
    use super::offscreen_from;

    #[test]
    fn a_hidden_window_is_offscreen_unless_the_flag_says_no() {
        // hidden implies offscreen: unset, empty or any true value
        for v in [None, Some(""), Some("1"), Some("on"), Some("true"), Some("yes")] {
            assert!(offscreen_from(true, v), "{v:?}");
        }
        // an explicit no (timing runs that measure the real present)
        for v in [Some("0"), Some("off"), Some("false"), Some("no"), Some(" OFF "), Some("False")] {
            assert!(!offscreen_from(true, v), "{v:?}");
        }
        // a window someone sees always presents, whatever the flag says
        for v in [None, Some(""), Some("1"), Some("0")] {
            assert!(!offscreen_from(false, v), "{v:?}");
        }
    }
}

#[cfg(test)]
mod ctrl_f_tests {
    use super::ctrl_f_route;

    #[test]
    fn only_the_toggling_press_is_kept_from_the_pads() {
        // Ctrl+F: toggles, swallowed; its repeats (Ctrl let go too) and its release swallowed; then F is the pads' again
        assert_eq!(ctrl_f_route(false, true, false, true, false), (true, true, true));
        assert_eq!(ctrl_f_route(true, true, true, false, false), (false, true, true));
        assert_eq!(ctrl_f_route(true, false, false, false, false), (false, true, false));
        assert_eq!(ctrl_f_route(false, true, false, false, false), (false, false, false));
        // F held as X, then Ctrl: the repeats and the release reach the pads (X is let go)
        assert_eq!(ctrl_f_route(false, true, true, true, false), (false, false, false));
        assert_eq!(ctrl_f_route(false, false, false, true, false), (false, false, false));
        // Ctrl+Alt+F is not the toggle
        assert_eq!(ctrl_f_route(false, true, false, true, true), (false, false, false));
    }
}

/// What the chat hook does with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyVerdict {
    /// not chat's: the pads (or a UI mod) get it
    Pass,
    /// chat's: nothing else sees it
    Swallow,
    /// chat's, and a line just opened: every key the pads hold is let go
    Opened,
}

/// The text chat's key hook (set once by the bin): `(KeyCode name, down, typed text, ctrl, alt, the key drives a pad)`.
pub static CHAT_KEY: std::sync::OnceLock<fn(&str, bool, &str, bool, bool, bool) -> KeyVerdict> = std::sync::OnceLock::new();
