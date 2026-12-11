//! The talking side: the microphone through gain, the signal meter and the gate (push to talk or open mic), then Opus,
//! then the match link (`melee_net::voice::queue_outbound`). Hero's `voice_capture.cpp`, ported.
//!
//! One worker thread, started the first time it is needed. The microphone is open only while voice chat is on in a
//! voice session, while the settings panel draws its signal meter, or while Test microphone is on. Encoding happens
//! here, never on the game thread.
//!
//! Tests never open a device: `MELEE_TEST_VOICE_TONE=<Hz>` is the microphone (a steady sine at -12 dB) and
//! `MELEE_TEST_VOICE_TALK=1` holds push to talk. A run with `MELEE_INPUT=n` (every agent and scripted run: no input
//! devices) refuses the real microphone outright, so no test can ever open one.

use crate::{settings, FRAME, MONITOR, SAMPLE_RATE};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Frames the gate stays open after the signal drops (260 ms).
pub const HOLD_OPEN_MIC: i32 = 13;
/// Frames after the button is released (160 ms): word ends are not cut.
pub const HOLD_PUSH_TO_TALK: i32 = 8;

struct State {
    wake: Condvar,
    wake_m: Mutex<()>,
    started: std::sync::Once,
    meter_until_ms: AtomicU64,
    pad_talk: AtomicBool,
    key_talk: AtomicBool,
    sending: AtomicBool,
    open: AtomicBool,
    level: AtomicU32,
    sent: AtomicU64,
    error: Mutex<String>,
}

fn st() -> &'static State {
    static S: OnceLock<State> = OnceLock::new();
    S.get_or_init(|| State {
        wake: Condvar::new(),
        wake_m: Mutex::new(()),
        started: std::sync::Once::new(),
        meter_until_ms: AtomicU64::new(0),
        pad_talk: AtomicBool::new(false),
        key_talk: AtomicBool::new(false),
        sending: AtomicBool::new(false),
        open: AtomicBool::new(false),
        level: AtomicU32::new(0),
        sent: AtomicU64::new(0),
        error: Mutex::new(String::new()),
    })
}

fn now_ms() -> u64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn wanted() -> bool {
    let s = st();
    if crate::monitor() || now_ms() < s.meter_until_ms.load(Ordering::Relaxed) {
        return true;
    }
    crate::session_active() && settings().enabled
}

/// Settings or session changed: start the worker if it is needed, or let it notice.
pub fn wake() {
    let s = st();
    if !wanted() && !s.open.load(Ordering::Relaxed) && !crate::session_active() {
        return;
    }
    s.started.call_once(|| {
        let _ = std::thread::Builder::new().name("voice capture".into()).spawn(worker);
    });
    s.wake.notify_all();
}

/// D-pad Down held on a controller (game thread, from the pads the game is given).
pub fn set_pad_talk(held: bool) {
    st().pad_talk.store(held, Ordering::Relaxed);
}
/// The push to talk key held while the game has focus (game thread).
pub fn set_key_talk(held: bool) {
    st().key_talk.store(held, Ordering::Relaxed);
}
/// This player's microphone is going out now.
pub fn sending() -> bool {
    st().sending.load(Ordering::Relaxed)
}
/// The meter, 0..1 over -60..0 dB, after gain.
pub fn mic_level() -> f32 {
    f32::from_bits(st().level.load(Ordering::Relaxed))
}
/// Call while the meter is drawn: keeps the microphone open 1.5 s more.
pub fn meter_keepalive() {
    st().meter_until_ms.store(now_ms() + 1500, Ordering::Relaxed);
    wake();
}
pub fn microphone_open() -> bool {
    st().open.load(Ordering::Relaxed)
}
/// Why the microphone is not open, for the panel ("" when fine).
pub fn microphone_error() -> String {
    st().error.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
fn set_error(e: &str) {
    *st().error.lock().unwrap_or_else(|e| e.into_inner()) = e.to_string();
}
/// Frames sent since the process started (log).
pub fn sent_frames() -> u64 {
    st().sent.load(Ordering::Relaxed)
}

/// The capture devices by name (empty without the `device` feature, or in a run without input devices).
pub fn list_microphones() -> Vec<String> {
    if no_input_devices() {
        return Vec::new();
    }
    #[cfg(feature = "device")]
    {
        use cpal::traits::{DeviceTrait, HostTrait};
        let mut v: Vec<String> = cpal::default_host().input_devices().map(|it| it.filter_map(|d| d.name().ok()).collect()).unwrap_or_default();
        v.dedup();
        v
    }
    #[cfg(not(feature = "device"))]
    Vec::new()
}

/// `MELEE_INPUT=n`: a run without input devices (agents, scripts). The microphone is one.
fn no_input_devices() -> bool {
    std::env::var("MELEE_INPUT").is_ok_and(|v| v.trim().eq_ignore_ascii_case("n"))
}

fn test_tone() -> f64 {
    std::env::var("MELEE_TEST_VOICE_TONE").ok().and_then(|v| v.trim().parse().ok()).filter(|&f: &f64| f > 0.0).unwrap_or(0.0)
}
fn test_talk() -> bool {
    std::env::var("MELEE_TEST_VOICE_TALK").is_ok_and(|v| v.trim() == "1")
}

/// The talking side's state between frames.
pub struct Talker {
    encoder: Option<opus_pure::OpusEncoder>,
    sequence: u16,
    monitor_sequence: u16,
    hold: i32,
    monitor_hold: i32,
    meter: f32,
}

impl Default for Talker {
    fn default() -> Self {
        Talker { encoder: None, sequence: 0, monitor_sequence: 0, hold: 0, monitor_hold: 0, meter: 0.0 }
    }
}

/// Hero's encoder: Opus "audio" tuned for voice, complexity 10, in-band FEC for 10% loss, no DTX, constant 24 kbit/s.
pub fn encoder() -> Option<opus_pure::OpusEncoder> {
    let mut e = opus_pure::OpusEncoder::new(SAMPLE_RATE as i32, 1, opus_pure::Application::Audio).ok()?;
    e.signal_type = Some(opus_pure::Signal::Voice);
    e.complexity = 10;
    e.use_inband_fec = true;
    e.packet_loss_perc = 10;
    e.use_dtx = false;
    e.bitrate_bps = crate::BITRATE;
    e.rate_control = opus_pure::RateControl::Cbr;
    Some(e)
}

/// What one frame turned into (for tests).
#[derive(Debug, Default, PartialEq)]
pub struct Sent {
    pub to_peer: Option<Vec<u8>>,
    pub to_monitor: bool,
}

/// One 20 ms frame from the microphone (Hero's `process`). `session`: a voiced link is up; `port` this game's port.
pub fn process(t: &mut Talker, frame: &mut [f32; FRAME], cfg: &crate::Settings, session: bool, port: i32, pressed: bool) -> Sent {
    let gain = cfg.gain as f32 / 100.0;
    let mut energy = 0f64;
    for v in frame.iter_mut() {
        *v = (*v * gain).clamp(-1.0, 1.0);
        energy += (*v as f64) * (*v as f64);
    }
    // the meter: RMS in dB over -60..0, quick up and slow down, so a threshold can be read off it
    let rms = (energy / FRAME as f64).sqrt();
    let point = ((20.0 * (rms + 1e-9).log10() + 60.0) / 60.0).clamp(0.0, 1.0) as f32;
    t.meter = point.max(t.meter * 0.86);
    st().level.store(t.meter.to_bits(), Ordering::Relaxed);
    let over = point * 100.0 >= cfg.threshold as f32;
    let open_mic = cfg.mode == 1;
    if if open_mic { over } else { pressed } {
        t.hold = if open_mic { HOLD_OPEN_MIC } else { HOLD_PUSH_TO_TALK };
    }
    let live = cfg.enabled && !cfg.muted && session && (0..4).contains(&port);
    let send = live && t.hold > 0;
    // Test microphone: open mic through its gate (the threshold is set by ear); push to talk all the time
    if !open_mic || over {
        t.monitor_hold = HOLD_OPEN_MIC;
    }
    let to_monitor = crate::monitor() && t.monitor_hold > 0;
    if t.hold > 0 {
        t.hold -= 1;
    }
    if t.monitor_hold > 0 {
        t.monitor_hold -= 1;
    }
    st().sending.store(send, Ordering::Relaxed);
    let mut out = Sent::default();
    if !send && !to_monitor {
        return out;
    }
    if t.encoder.is_none() {
        t.encoder = encoder();
    }
    let Some(enc) = t.encoder.as_mut() else { return out };
    let mut packet = [0u8; melee_net::voice::wire::MAX_OPUS_V1];
    let Ok(n) = enc.encode(&frame[..], FRAME, &mut packet) else { return out };
    if n == 0 {
        return out;
    }
    if send {
        let flags = if t.hold == 0 { melee_net::voice::wire::FLAG_END } else { 0 };
        out.to_peer = melee_net::voice::wire::encode(port as u8, t.sequence, flags, &packet[..n]);
        t.sequence = t.sequence.wrapping_add(1);
    }
    if to_monitor {
        let flags = if t.monitor_hold == 0 { melee_net::voice::wire::FLAG_END } else { 0 };
        crate::receive(MONITOR, t.monitor_sequence, flags, &packet[..n]);
        t.monitor_sequence = t.monitor_sequence.wrapping_add(1);
        out.to_monitor = true;
    }
    out
}

enum Source {
    Tone { phase: f64, hz: f64, next: Instant },
    #[cfg(feature = "device")]
    Mic(mic::Mic),
}

impl Source {
    /// One frame; None: the device is gone.
    fn next_frame(&mut self, f: &mut [f32; FRAME]) -> Option<bool> {
        match self {
            Source::Tone { phase, hz, next } => {
                *next += Duration::from_millis(20);
                let now = Instant::now();
                if *next > now {
                    std::thread::sleep(*next - now);
                } else if now - *next > Duration::from_millis(200) {
                    *next = now;
                }
                for v in f.iter_mut() {
                    *v = (0.25 * phase.sin()) as f32;
                    *phase += std::f64::consts::TAU * *hz / SAMPLE_RATE as f64;
                }
                Some(true)
            }
            #[cfg(feature = "device")]
            Source::Mic(m) => m.read(f),
        }
    }
}

fn worker() {
    let s = st();
    let tone = test_tone();
    let talk = test_talk();
    loop {
        {
            let g = s.wake_m.lock().unwrap_or_else(|e| e.into_inner());
            let _ = s.wake.wait_timeout_while(g, Duration::from_millis(250), |_| !wanted());
        }
        if !wanted() {
            continue;
        }
        let device = settings().device;
        let mut src = if tone > 0.0 {
            Source::Tone { phase: 0.0, hz: tone, next: Instant::now() }
        } else if no_input_devices() {
            set_error("No microphone in this run (no input devices).");
            eprintln!("voice: microphone refused: a run without input devices (MELEE_INPUT=n)");
            let g = s.wake_m.lock().unwrap_or_else(|e| e.into_inner());
            let _ = s.wake.wait_timeout(g, Duration::from_secs(5));
            continue;
        } else {
            #[cfg(feature = "device")]
            match mic::Mic::open(&device) {
                Ok(m) => Source::Mic(m),
                Err(e) => {
                    set_error(&e);
                    let g = s.wake_m.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = s.wake.wait_timeout(g, Duration::from_secs(1));
                    continue;
                }
            }
            #[cfg(not(feature = "device"))]
            {
                set_error("This build has no microphone support.");
                let g = s.wake_m.lock().unwrap_or_else(|e| e.into_inner());
                let _ = s.wake.wait_timeout(g, Duration::from_secs(5));
                continue;
            }
        };
        set_error("");
        s.open.store(true, Ordering::Relaxed);
        eprintln!("voice: microphone open{}", if tone > 0.0 { " (test tone)" } else { "" });
        let mut t = Talker::default();
        let mut frame = [0f32; FRAME];
        loop {
            let cfg = settings();
            if !wanted() || cfg.device != device {
                break;
            }
            match src.next_frame(&mut frame) {
                None => {
                    set_error("The microphone was disconnected.");
                    break;
                }
                Some(false) => continue,
                Some(true) => {}
            }
            let pressed = talk || (cfg.dpad_down && s.pad_talk.load(Ordering::Relaxed)) || s.key_talk.load(Ordering::Relaxed);
            let r = process(&mut t, &mut frame, &cfg, crate::session_active(), crate::local_player(), pressed);
            if let Some(p) = r.to_peer {
                melee_net::voice::queue_outbound(p);
                s.sent.fetch_add(1, Ordering::Relaxed);
            }
        }
        drop(src);
        s.open.store(false, Ordering::Relaxed);
        s.sending.store(false, Ordering::Relaxed);
        s.level.store(0, Ordering::Relaxed);
        eprintln!("voice: microphone closed ({} frames sent, {} received)", s.sent.load(Ordering::Relaxed), crate::received_frames());
    }
}

#[cfg(feature = "device")]
mod mic {
    //! The capture device (cpal input), mono at 48 kHz for the encoder: the device's own rate and channels are
    //! downmixed and resampled (linear) on the worker thread; the device callback only queues.
    use super::FRAME;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::collections::VecDeque;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    struct Shared {
        q: Mutex<(VecDeque<f32>, bool)>,
        cv: Condvar,
    }
    pub struct Mic {
        _stream: cpal::Stream,
        shared: Arc<Shared>,
        rate: u32,
        pos: f64,
        prev: f32,
    }

    impl Mic {
        pub fn open(name: &str) -> Result<Mic, String> {
            let host = cpal::default_host();
            let named = (!name.is_empty()).then(|| host.input_devices().ok().and_then(|mut it| it.find(|d| d.name().is_ok_and(|n| n == name)))).flatten();
            let dev = match named {
                Some(d) => d,
                None => host.default_input_device().ok_or("No microphone was found.")?,
            };
            let cfg = dev.default_input_config().map_err(|e| format!("The microphone could not be opened ({e})."))?;
            let rate = cfg.sample_rate().0;
            let ch = cfg.channels().max(1) as usize;
            let fmt = cfg.sample_format();
            let config: cpal::StreamConfig = cfg.into();
            let shared = Arc::new(Shared { q: Mutex::new((VecDeque::with_capacity(rate as usize), false)), cv: Condvar::new() });
            macro_rules! build {
                ($t:ty) => {{
                    let sh = shared.clone();
                    let sh2 = shared.clone();
                    dev.build_input_stream(
                        &config,
                        move |d: &[$t], _: &cpal::InputCallbackInfo| {
                            let mut q = sh.q.lock().unwrap_or_else(|e| e.into_inner());
                            for f in d.chunks(ch) {
                                let v: f32 = f.iter().map(|&s| <f32 as cpal::FromSample<$t>>::from_sample_(s)).sum::<f32>() / ch as f32;
                                q.0.push_back(v);
                            }
                            while q.0.len() > 48_000 {
                                q.0.pop_front();
                            }
                            drop(q);
                            sh.cv.notify_one();
                        },
                        move |e| {
                            eprintln!("voice: microphone error: {e}");
                            sh2.q.lock().unwrap_or_else(|e| e.into_inner()).1 = true;
                            sh2.cv.notify_one();
                        },
                        None,
                    )
                }};
            }
            let stream = match fmt {
                cpal::SampleFormat::F32 => build!(f32),
                cpal::SampleFormat::I16 => build!(i16),
                cpal::SampleFormat::U16 => build!(u16),
                cpal::SampleFormat::I32 => build!(i32),
                f => return Err(format!("The microphone's format ({f:?}) is not supported.")),
            }
            .map_err(|e| format!("The microphone could not be opened ({e})."))?;
            stream.play().map_err(|e| format!("The microphone could not be started ({e})."))?;
            Ok(Mic { _stream: stream, shared, rate, pos: 0.0, prev: 0.0 })
        }

        /// One 20 ms frame at 48 kHz. Some(false): nothing within 100 ms; None: the device is gone.
        pub fn read(&mut self, f: &mut [f32; FRAME]) -> Option<bool> {
            let step = self.rate as f64 / super::SAMPLE_RATE as f64;
            let need = ((FRAME as f64) * step + self.pos).ceil() as usize + 1;
            let mut q = self.shared.q.lock().unwrap_or_else(|e| e.into_inner());
            let t = std::time::Instant::now();
            while q.0.len() < need {
                if q.1 {
                    return None;
                }
                let (g, _) = self.shared.cv.wait_timeout(q, Duration::from_millis(20)).unwrap_or_else(|e| e.into_inner());
                q = g;
                if t.elapsed() > Duration::from_millis(100) {
                    return Some(false);
                }
            }
            for v in f.iter_mut() {
                let i = self.pos as usize;
                let fr = (self.pos - i as f64) as f32;
                let a = if i == 0 { self.prev } else { q.0[i - 1] };
                let b = q.0[i];
                *v = a + (b - a) * fr;
                self.pos += step;
            }
            let used = self.pos as usize;
            if used > 0 {
                self.prev = q.0[used - 1];
                q.0.drain(..used);
            }
            self.pos -= used as f64;
            Some(true)
        }
    }
}
