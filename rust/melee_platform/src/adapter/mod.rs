//! The raw GameCube controller adapter (WUP-028, 057E:0337). Port of `pc/platform/gc_adapter.c`.
//!
//! Same structure as the C: a reader thread parks in a blocking (20 ms bounded) device read and
//! stores the newest 37-byte report under a lock; the game thread only copies that report out and
//! decodes it ([`decode::gc_decode`]), so a frame never waits on USB. A hotplug scanner thread
//! reopens the device (plugged in later, or after a resume). Ownership follows focus: suspend
//! closes the device so another program can claim it, resume reopens it. `MELEE_PAD_IGNORE_ADAPTER=1`
//! or `MELEE_UNATTENDED=1` forbid every open (`gc_adapter_policy.h`).
//!
//! Transports, tried in the C's order: WinUSB ([`win_usb`], Zadig-bound adapters), then the
//! Windows HID class driver ([`win_hid`], the stock no-Zadig path). Linux: usbfs ([`linux_usb`],
//! the C's `gc_adapter_linux.inc` without libusb). Other platforms: none. Tests inject a fake [`Device`] through
//! [`Adapter::with_opener`] (the C's `gw_gc_test_open`).
pub mod decode;
#[cfg(target_os = "linux")]
pub mod linux_usb;
#[cfg(windows)]
pub mod win_hid;
#[cfg(windows)]
pub mod win_usb;
pub mod yg_mirror;

use crate::pad::*;
use crate::plog;
use decode::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

pub const GC_ADAPTER_VID: u16 = 0x057E;
pub const GC_ADAPTER_PID: u16 = 0x0337;

/// One blocking read's outcome (`gw_gc_read_blocking`: 1 / 0 / -1).
pub enum ReadResult {
    Report([u8; GC_PAYLOAD_SIZE]),
    Timeout,
    Lost,
}

/// An open adapter. `read` is called only from the reader thread; `rumble` and `cancel` from
/// others.
pub trait Device: Send + Sync {
    fn read(&self) -> ReadResult;
    /// Send `{0x11, p0, p1, p2, p3}`.
    fn rumble(&self, cmd: &[u8; 5]);
    /// Abort a pending read (shutdown).
    fn cancel(&self) {}
    fn name(&self) -> &str {
        "device"
    }
}

pub type Opener = Box<dyn Fn() -> Option<Arc<dyn Device>> + Send + Sync>;

/// `gw_gc_env_on`.
pub fn env_on(key: &str) -> bool {
    std::env::var(key).map(|v| v.starts_with('1')).unwrap_or(false)
}
/// `gw_gc_forbidden`.
pub fn forbidden() -> bool {
    env_on("MELEE_PAD_IGNORE_ADAPTER") || env_on("MELEE_UNATTENDED")
}
/// `gw_gc_policy_allows`.
pub fn policy_allows(ignored: bool, unattended: bool, focused: bool) -> bool {
    !ignored && !unattended && focused
}

struct Shared {
    payload: Mutex<Option<[u8; GC_PAYLOAD_SIZE]>>,
    quit: AtomicBool,
    lost: AtomicBool,
    reports: AtomicU32,
}

struct Open {
    dev: Arc<dyn Device>,
    shared: Arc<Shared>,
    reader: Option<JoinHandle<()>>,
}

struct Inner {
    open: Option<Open>,
}

struct Core {
    inner: Mutex<Inner>, // gw_gc_init_srw
    opener: Opener,
    forbidden: bool,
    focused: AtomicBool,
    suspended: AtomicBool,
    recal: AtomicBool,
    scan_quit: AtomicBool,
    scan_wake: (Mutex<bool>, Condvar),
    rumble_state: Mutex<[u8; GC_PORTS]>,
    /// The game thread's calibration (origins) and a change counter: the early-input sampler's peek decodes with
    /// the same origins, also after an F9 / Recalibrate mid-match.
    cal: Mutex<(u32, Calibration)>,
    /// Opens so far: a reopened adapter (replugged, a focus resume) takes every port's origin again, as Dolphin's
    /// `GCAdapter::Reset` clears its port states (GCAdapter.cpp:799).
    opens: AtomicU32,
}

impl Core {
    fn allowed(&self) -> bool {
        policy_allows(self.forbidden, false, self.focused.load(Ordering::SeqCst))
    }

    /// `gw_gc_init_locked` + `gw_gc_open_locked`.
    fn open_locked(&self, inner: &mut Inner, quiet: bool) -> bool {
        if inner.open.is_some() {
            return true;
        }
        if !self.allowed() || self.suspended.load(Ordering::SeqCst) {
            return false;
        }
        let Some(dev) = (self.opener)() else {
            if !quiet {
                plog!("gw: gc adapter: no WUP-028 adapter found; using the gamepad path instead.");
            }
            return false;
        };
        let shared = Arc::new(Shared {
            payload: Mutex::new(None),
            quit: AtomicBool::new(false),
            lost: AtomicBool::new(false),
            reports: AtomicU32::new(0),
        });
        let (d2, s2) = (dev.clone(), shared.clone());
        let reader = std::thread::Builder::new()
            .name("gc-adapter-reader".into())
            .spawn(move || {
                while !s2.quit.load(Ordering::SeqCst) {
                    match d2.read() {
                        ReadResult::Report(r) => {
                            *s2.payload.lock().unwrap() = Some(r);
                            s2.reports.fetch_add(1, Ordering::SeqCst);
                        }
                        ReadResult::Timeout => {}
                        ReadResult::Lost => {
                            s2.lost.store(true, Ordering::SeqCst);
                            break;
                        }
                    }
                }
            })
            .ok();
        inner.open = Some(Open { dev, shared, reader });
        self.opens.fetch_add(1, Ordering::SeqCst);
        // An open never survives a suspend that raced it.
        if !self.allowed() || self.suspended.load(Ordering::SeqCst) {
            plog!("gw: gc adapter: opened while suspended - closing it again");
            Self::shutdown_locked(inner);
            return false;
        }
        true
    }

    /// `gw_gc_shutdown_locked`.
    fn shutdown_locked(inner: &mut Inner) {
        if let Some(mut o) = inner.open.take() {
            o.shared.quit.store(true, Ordering::SeqCst);
            o.dev.cancel();
            if let Some(h) = o.reader.take() {
                let _ = h.join();
            }
        }
    }

    fn wake_scanner(&self) {
        let (m, c) = &self.scan_wake;
        *m.lock().unwrap() = true;
        c.notify_all();
    }
}

/// The adapter's polling rate from its report count (the settings overlay's readout): reports over at least
/// [`RateMeter::WINDOW`] of wall time. Slippi players check an overclocked adapter here (stock: 125 Hz).
#[derive(Clone, Copy, Debug, Default)]
pub struct RateMeter {
    start: Option<(std::time::Instant, u32)>,
    hz: Option<f32>,
}

impl RateMeter {
    pub const WINDOW: Duration = Duration::from_millis(500);

    /// Take the report count at `now`; returns the rate of the last whole window (None until one passed, or when no
    /// report came in it). A count that went back (the adapter reopened) starts over.
    pub fn sample(&mut self, now: std::time::Instant, count: u32) -> Option<f32> {
        match self.start {
            Some((t0, n0)) if count >= n0 => {
                let dt = now.saturating_duration_since(t0);
                if dt >= Self::WINDOW {
                    let n = count - n0;
                    self.hz = (n > 0).then(|| n as f32 / dt.as_secs_f32());
                    self.start = Some((now, count));
                }
            }
            _ => {
                self.start = Some((now, count));
                self.hz = None;
            }
        }
        self.hz
    }
}

/// The adapter: owns the reader and scanner threads.
pub struct Adapter {
    core: Arc<Core>,
    cal: Calibration,
    /// The open whose origins `cal` holds ([`Core::opens`]).
    cal_open: u32,
    /// Per port: reads in a row with X+Y+Start held (the controller's own recalibration combo, Dolphin's
    /// `HandleButtonCombos`: three seconds).
    combo: [u16; GC_PORTS],
    scanner: Option<JoinHandle<()>>,
    rate: RateMeter,
}

impl Adapter {
    /// The real device ([`win_usb::open`]/[`win_hid::open`] on Windows, [`linux_usb::open`] on Linux;
    /// nothing elsewhere). Respects the env policy.
    pub fn new_system() -> Self {
        #[cfg(windows)]
        let opener: Opener = Box::new(|| {
            // The YouGame app's pad mirror when it handed us one (its sandbox has no USB), then WinUSB (Zadig-bound
            // adapters), then the HID class driver, as in the C.
            if let Some(m) = yg_mirror::open() {
                return Some(m as Arc<dyn Device>);
            }
            if let Some(d) = win_usb::open() {
                return Some(d as Arc<dyn Device>);
            }
            win_hid::open().map(|d| d as Arc<dyn Device>)
        });
        #[cfg(target_os = "linux")]
        let opener: Opener = Box::new(|| linux_usb::open().map(|d| d as Arc<dyn Device>));
        #[cfg(not(any(windows, target_os = "linux")))]
        let opener: Opener = Box::new(|| None);
        Self::with_opener(opener, forbidden())
    }

    /// Any device source (tests: the C's `gw_gc_test_open`).
    pub fn with_opener(opener: Opener, forbidden: bool) -> Self {
        Self {
            core: Arc::new(Core {
                inner: Mutex::new(Inner { open: None }),
                opener,
                forbidden,
                focused: AtomicBool::new(true),
                suspended: AtomicBool::new(false),
                recal: AtomicBool::new(false),
                scan_quit: AtomicBool::new(false),
                scan_wake: (Mutex::new(false), Condvar::new()),
                rumble_state: Mutex::new([0; GC_PORTS]),
                cal: Mutex::new((0, Calibration::default())),
                opens: AtomicU32::new(0),
            }),
            cal: Calibration::default(),
            cal_open: 0,
            combo: [0; GC_PORTS],
            scanner: None,
            rate: RateMeter::default(),
        }
    }

    /// `gw_gc_adapter_init`: one open attempt now.
    pub fn init(&self) -> bool {
        let mut inner = self.core.inner.lock().unwrap();
        self.core.open_locked(&mut inner, false)
    }

    /// `gw_gc_adapter_start_hotplug`: retry the open once a second (and at once on resume).
    pub fn start_hotplug(&mut self) {
        if self.core.forbidden || self.scanner.is_some() {
            return;
        }
        let core = self.core.clone();
        self.scanner = std::thread::Builder::new()
            .name("gc-adapter-scan".into())
            .spawn(move || loop {
                {
                    let (m, c) = &core.scan_wake;
                    let mut woke = m.lock().unwrap();
                    if !*woke {
                        woke = c.wait_timeout(woke, Duration::from_secs(1)).unwrap().0;
                    }
                    *woke = false;
                }
                if core.scan_quit.load(Ordering::SeqCst) {
                    break;
                }
                if core.suspended.load(Ordering::SeqCst) || !core.allowed() {
                    continue;
                }
                let mut inner = core.inner.lock().unwrap();
                core.open_locked(&mut inner, true);
            })
            .ok();
    }

    /// `gw_gc_adapter_present`.
    pub fn present(&self) -> bool {
        self.core.inner.lock().unwrap().open.is_some()
    }
    /// `gw_gc_adapter_suspended`.
    pub fn suspended(&self) -> bool {
        self.core.suspended.load(Ordering::SeqCst)
    }
    /// Window focus, the C's `gw_gc_allowed` foreground test.
    pub fn set_focused(&self, focused: bool) {
        self.core.focused.store(focused, Ordering::SeqCst);
    }
    /// Reports received since the current open.
    pub fn report_count(&self) -> u32 {
        let inner = self.core.inner.lock().unwrap();
        inner.open.as_ref().map(|o| o.shared.reports.load(Ordering::SeqCst)).unwrap_or(0)
    }

    /// The measured polling rate (reports per second), None with no adapter open or before half a second of reports.
    pub fn poll_hz(&mut self) -> Option<f32> {
        if !self.present() {
            self.rate = RateMeter::default();
            return None;
        }
        let n = self.report_count();
        self.rate.sample(std::time::Instant::now(), n)
    }

    /// `gw_gc_adapter_suspend`. Returns whether an open adapter was released.
    pub fn suspend(&self) -> bool {
        let mut inner = self.core.inner.lock().unwrap();
        self.core.suspended.store(true, Ordering::SeqCst);
        let was = inner.open.is_some();
        Core::shutdown_locked(&mut inner);
        plog!(
            "gw: gc adapter: suspended (window in the background) - {}",
            if was { "adapter released for other programs" } else { "no adapter was open; scanner paused" }
        );
        was
    }

    /// `gw_gc_adapter_resume`: the scanner reopens off the game thread. Calibration is kept.
    pub fn resume(&self) {
        if !self.core.allowed() {
            return;
        }
        if !self.core.suspended.swap(false, Ordering::SeqCst) {
            return;
        }
        plog!("gw: gc adapter: resumed (window focused) - reclaiming");
        self.core.wake_scanner();
    }

    /// `gw_gc_adapter_recalibrate`.
    pub fn recalibrate(&self) {
        self.core.recal.store(true, Ordering::SeqCst);
        plog!("gw: gc adapter: recalibrating on the next poll -- release everything now");
    }

    /// `gw_gc_adapter_shutdown`.
    pub fn shutdown(&self) {
        let mut inner = self.core.inner.lock().unwrap();
        Core::shutdown_locked(&mut inner);
    }

    /// `gw_gc_adapter_read`: decode the newest report into `st` (only ports with a controller
    /// in the adapter are written). Returns whether any port was written.
    pub fn read(&mut self, st: &mut [PADStatus; PAD_CHANMAX]) -> bool {
        let snap = {
            let mut inner = self.core.inner.lock().unwrap();
            if !self.core.allowed() {
                Core::shutdown_locked(&mut inner);
                return false;
            }
            if inner.open.is_some() && self.core.suspended.load(Ordering::SeqCst) {
                plog!("gw: gc adapter: BUG open while suspended - closing it");
                Core::shutdown_locked(&mut inner);
                return false;
            }
            let Some(o) = inner.open.as_ref() else { return false };
            if o.shared.lost.load(Ordering::SeqCst) {
                plog!("gw: gc adapter: device went away; reverting to the gamepad path");
                Core::shutdown_locked(&mut inner);
                return false;
            }
            let p = *o.shared.payload.lock().unwrap();
            match p {
                Some(p) => p,
                None => return false,
            }
        };
        let opens = self.core.opens.load(Ordering::SeqCst);
        if opens != self.cal_open {
            self.cal_open = opens;
            self.cal.have_origin = [false; GC_PORTS];
        }
        let mut recal = if self.core.recal.swap(false, Ordering::SeqCst) { 0xF } else { 0 };
        recal |= combo_recal(&mut self.combo, &snap);
        let any = gc_decode(&mut self.cal, &snap, st, recal);
        // a new origin (a connection, a recalibration) goes to the peeks too
        let mut c = self.core.cal.lock().unwrap();
        if c.1 != self.cal {
            c.0 = c.0.wrapping_add(1);
            c.1 = self.cal.clone();
        }
        any
    }

    /// `gw_gc_adapter_rumble`: only state changes are sent.
    pub fn rumble(&self, chan: usize, on: bool) {
        if chan >= GC_PORTS {
            return;
        }
        let inner = self.core.inner.lock().unwrap();
        let Some(o) = inner.open.as_ref() else { return };
        if !self.core.allowed() {
            return;
        }
        let mut state = self.core.rumble_state.lock().unwrap();
        let v = on as u8;
        if state[chan] == v {
            return;
        }
        state[chan] = v;
        let cmd = [0x11, state[0], state[1], state[2], state[3]];
        o.dev.rumble(&cmd);
    }
}

/// A read-only view of the adapter for another thread (early inputs' sampler): the newest report decoded with its own
/// copy of the calibration. It never opens, closes or recalibrates the device.
pub struct AdapterPeek {
    core: Arc<Core>,
    cal: Calibration,
    /// The game thread's calibration counter this peek took last.
    cal_seen: u32,
}

impl Adapter {
    pub fn peeker(&self) -> AdapterPeek {
        let seen = self.core.cal.lock().unwrap().0;
        AdapterPeek { core: self.core.clone(), cal: self.cal.clone(), cal_seen: seen }
    }
}

impl AdapterPeek {
    pub fn read(&mut self, st: &mut [PADStatus; PAD_CHANMAX]) -> bool {
        let snap = {
            let inner = self.core.inner.lock().unwrap();
            if !self.core.allowed() || self.core.suspended.load(Ordering::SeqCst) {
                return false;
            }
            let Some(o) = inner.open.as_ref() else { return false };
            if o.shared.lost.load(Ordering::SeqCst) {
                return false;
            }
            let p = *o.shared.payload.lock().unwrap();
            match p {
                Some(p) => p,
                None => return false,
            }
        };
        {
            // the game thread's origins once it has taken any (a recalibration there is one here too)
            // also when only the peek's copy moved (a dropout too short for the game thread to see made it take an
            // origin of its own): the game thread's origins are the ones the pads are read with
            let c = self.core.cal.lock().unwrap();
            if c.0 != self.cal_seen || (c.0 != 0 && self.cal != c.1) {
                self.cal_seen = c.0;
                self.cal = c.1.clone();
            }
        }
        gc_decode(&mut self.cal, &snap, st, 0)
    }
}

/// Reads (game ticks) X+Y+Start must be held for the controller's recalibration: Dolphin's three seconds.
pub const COMBO_TICKS: u16 = 180;

/// X+Y+Start (and no A or B) held on a port for [`COMBO_TICKS`] reads: that port's bit, to take its origin again
/// (SI_DeviceGCController.cpp:262-304: `(button & 0xff00) == Y | X | Start`; held on, it fires every three seconds).
pub fn combo_recal(held: &mut [u16; GC_PORTS], snap: &[u8; GC_PAYLOAD_SIZE]) -> u8 {
    let mut bits = 0;
    for (chan, n) in held.iter_mut().enumerate() {
        let p = &snap[1 + chan * 9..1 + chan * 9 + 9];
        let on = p[0] & 0x30 != 0 && p[1] & 0x0F == GC_BTN_X | GC_BTN_Y && p[2] & GC_BTN2_START != 0;
        *n = if on { n.saturating_add(1) } else { 0 };
        if *n > COMBO_TICKS {
            *n = 0;
            bits |= 1 << chan;
            plog!("gw: gc adapter: ch{chan} X+Y+Start held: recalibrating that port");
        }
    }
    bits
}

impl Drop for Adapter {
    fn drop(&mut self) {
        self.core.scan_quit.store(true, Ordering::SeqCst);
        self.core.wake_scanner();
        if let Some(h) = self.scanner.take() {
            let _ = h.join();
        }
        self.shutdown();
    }
}

#[cfg(test)]
mod peek_tests {
    use super::*;
    use std::sync::atomic::AtomicU8;

    /// A fake adapter whose port 1 stick X byte is set by the test.
    struct Fake(Arc<AtomicU8>);
    impl Device for Fake {
        fn read(&self) -> ReadResult {
            std::thread::sleep(Duration::from_millis(1));
            let mut r = [0u8; GC_PAYLOAD_SIZE];
            r[0] = 0x21;
            r[1] = 0x10;
            r[4] = self.0.load(Ordering::SeqCst);
            r[5] = 128;
            r[6] = 128;
            r[7] = 128;
            ReadResult::Report(r)
        }
        fn rumble(&self, _cmd: &[u8; 5]) {}
    }

    fn settle() {
        std::thread::sleep(Duration::from_millis(30));
    }

    /// A recalibration on the game thread moves the early-input peek's origin too.
    #[test]
    fn x_y_start_held_three_seconds_recalibrates_that_port() {
        let mut held = [0u16; GC_PORTS];
        let mut r = [0u8; GC_PAYLOAD_SIZE];
        r[0] = 0x21;
        r[1 + 9] = 0x10;
        r[1 + 9 + 1] = GC_BTN_X | GC_BTN_Y | GC_BTN_DUP; // the D-pad does not count against it (Dolphin's mask)
        r[1 + 9 + 2] = GC_BTN2_START;
        let fired: Vec<u8> = (0..=COMBO_TICKS).map(|_| combo_recal(&mut held, &r)).collect();
        assert!(fired[..COMBO_TICKS as usize].iter().all(|&b| b == 0));
        assert_eq!(fired[COMBO_TICKS as usize], 0b10);
        // with A held too it is not the combo
        r[1 + 9 + 1] |= GC_BTN_A;
        assert!((0..=COMBO_TICKS).all(|_| combo_recal(&mut held, &r) == 0));
    }

    #[test]
    fn a_peek_after_recalibration_uses_the_new_origin() {
        let x = Arc::new(AtomicU8::new(140));
        let x2 = x.clone();
        let mut a = Adapter::with_opener(Box::new(move || Some(Arc::new(Fake(x2.clone())) as Arc<dyn Device>)), false);
        assert!(a.init());
        settle();
        let mut st = [pad_disconnected(); PAD_CHANMAX];
        assert!(a.read(&mut st));
        let mut peek = a.peeker();
        let mut ps = [pad_disconnected(); PAD_CHANMAX];
        assert!(peek.read(&mut ps));
        assert_eq!((st[0].stickX, ps[0].stickX), (0, 0), "both took 140 as the origin");
        // the stick rests at 100 now; recalibrate on the game thread
        x.store(100, Ordering::SeqCst);
        settle();
        a.recalibrate();
        a.read(&mut st);
        assert_eq!(st[0].stickX, 0);
        peek.read(&mut ps);
        assert_eq!(ps[0].stickX, 0, "the peek decodes with the new origin");
        x.store(110, Ordering::SeqCst);
        settle();
        a.read(&mut st);
        peek.read(&mut ps);
        assert_eq!((st[0].stickX, ps[0].stickX), (10, 10));
    }
}

#[cfg(test)]
mod rate_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn rate_over_a_window() {
        let mut m = RateMeter::default();
        let t = Instant::now();
        assert_eq!(m.sample(t, 0), None);
        assert_eq!(m.sample(t + Duration::from_millis(200), 200), None, "no whole window yet");
        // 1000 Hz (an overclocked adapter): 500 reports in half a second
        let hz = m.sample(t + Duration::from_millis(500), 500).unwrap();
        assert!((hz - 1000.0).abs() < 1.0, "{hz}");
        // stock 125 Hz; the last rate holds between windows
        assert_eq!(m.sample(t + Duration::from_millis(700), 520), Some(hz));
        let hz = m.sample(t + Duration::from_millis(1500), 625).unwrap();
        assert!((hz - 125.0).abs() < 0.5, "{hz}");
        // reopened (count back to 0): starts over; nothing received: none
        assert_eq!(m.sample(t + Duration::from_millis(1600), 3), None);
        assert_eq!(m.sample(t + Duration::from_millis(2200), 3), None);
    }

    /// A fake adapter reporting every 2 ms: the rate comes out in the hundreds, from the reader thread's count.
    #[test]
    fn rate_from_a_fake_adapter() {
        struct Fake;
        impl Device for Fake {
            fn read(&self) -> ReadResult {
                std::thread::sleep(Duration::from_millis(2));
                let mut r = [0u8; GC_PAYLOAD_SIZE];
                r[0] = 0x21;
                ReadResult::Report(r)
            }
            fn rumble(&self, _cmd: &[u8; 5]) {}
        }
        let mut a = Adapter::with_opener(Box::new(|| Some(Arc::new(Fake) as Arc<dyn Device>)), false);
        assert_eq!(a.poll_hz(), None, "not open");
        assert!(a.init());
        assert_eq!(a.poll_hz(), None);
        std::thread::sleep(Duration::from_millis(600));
        let hz = a.poll_hz().expect("a rate after a window");
        assert!((50.0..=600.0).contains(&hz), "{hz}");
    }
}
