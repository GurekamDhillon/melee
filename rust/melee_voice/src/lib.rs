//! Proximity voice chat between the players of a YouGame match: a port of Hero's Melee Unlocked 1.0.64
//! `port/runtime/host/voice*` (GPL-2.0-or-later, used under GPL-3.0-or-later with his permission). His design, our
//! code:
//!
//! - Player to player over the match's own link (`melee_net::voice`, Melee Unlocked's `NP_MSG_MU_VOICE`), never through
//!   a server and never on a Slippi connection. Opt-in per player, off by default; two players hear each other only
//!   when both turned it on.
//! - Each game places the other players' voices from the fighters it simulates itself ([`scene`]), so no position
//!   travels with the sound; on the menus every voice plays centred at full volume.
//! - The listener keeps about 60 ms of voice per talker ([`jitter`]) and mixes it straight into the output device
//!   beside the music ([`mix`], called from the audio output callback): the game's own sound latency is unchanged.
//! - Encoding runs on the capture thread ([`capture`]), decoding on the audio output thread: never on the game thread.
//! - Voice never touches game memory, pads, checksums or replays.
//!
//! Not ported: his 3D placement (beta), version 2 frames (we send version 1 only, 24 kbit/s), voice in replays, the
//! "hear yourself" output of his launcher window (Test microphone plays through the game's own output here).

pub mod capture;
pub mod jitter;
pub mod scene;

use jitter::{Jitter, Out, Pull};
pub use scene::{Placement, Vec2};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// In-game ports.
pub const PLAYERS: usize = 4;
/// The stream slot of "Test microphone" (hear yourself).
pub const MONITOR: usize = PLAYERS;
const STREAMS: usize = PLAYERS + 1;
pub const SAMPLE_RATE: u32 = 48_000;
/// 20 ms.
pub const FRAME: usize = 960;
/// What every frame is sent at: one 20 ms frame of mono 48 kHz Opus at 24 kbit/s (his doc's figure; a version 1 frame).
pub const BITRATE: i32 = 24_000;

/// The settings (Hero's `voice::Settings`; the names are his settings keys without `voice_`).
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Off until the player turns it on.
    pub enabled: bool,
    /// The easy mute: nobody heard and the microphone not sent (saved).
    pub muted: bool,
    /// 0 push to talk (default), 1 open mic.
    pub mode: i32,
    /// The capture device by name; empty = the system default microphone.
    pub device: String,
    /// Microphone gain, percent (0..400).
    pub gain: i32,
    /// Open mic opens above this point of the signal meter (0..100).
    pub threshold: i32,
    /// The other players' voices, percent (0..200).
    pub volume: i32,
    /// Hearing range in stage units: silent from here out (60..1000).
    pub range: i32,
    /// D-pad Down on any controller is push to talk.
    pub dpad_down: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { enabled: false, muted: false, mode: 0, device: String::new(), gain: 100, threshold: 35, volume: 100, range: 260, dpad_down: true }
    }
}

impl Settings {
    /// Hero's `configure` clamps.
    pub fn clamped(mut self) -> Settings {
        self.mode = self.mode.clamp(0, 1);
        self.gain = self.gain.clamp(0, 400);
        self.threshold = self.threshold.clamp(0, 100);
        self.volume = self.volume.clamp(0, 200);
        self.range = self.range.clamp(60, 1000);
        self
    }
}

static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);
static ENABLED: AtomicBool = AtomicBool::new(false);
static MUTED_ALL: AtomicBool = AtomicBool::new(false);
static MONITOR_ON: AtomicBool = AtomicBool::new(false);
static VOLUME: AtomicI32 = AtomicI32::new(100);
static RANGE: AtomicI32 = AtomicI32::new(260);
static MUTE_FLIPS: AtomicU32 = AtomicU32::new(0);
/// `voice_host::tick`'s own memory (the mute key is down, the flips it saved, the session was on). It is here because a
/// rollback puts the `melee` crate's statics back, and a key held over one would count as a second press.
pub static MUTE_WAS: AtomicBool = AtomicBool::new(false);
pub static MUTE_SEEN: AtomicU32 = AtomicU32::new(0);
pub static SESSION_WAS: AtomicBool = AtomicBool::new(false);

pub fn configure(s: Settings) {
    let s = s.clamped();
    ENABLED.store(s.enabled, Ordering::Relaxed);
    MUTED_ALL.store(s.muted, Ordering::Relaxed);
    VOLUME.store(s.volume, Ordering::Relaxed);
    RANGE.store(s.range, Ordering::Relaxed);
    *SETTINGS.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
    capture::wake();
}

pub fn settings() -> Settings {
    SETTINGS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

/// The easy mute (F5 by default): flips [`Settings::muted`]; the caller saves it ([`mute_changed_since`]).
pub fn toggle_mute() {
    let mut s = settings();
    s.muted = !s.muted;
    configure(s);
    MUTE_FLIPS.fetch_add(1, Ordering::Relaxed);
}
/// The mute was flipped by its key since `seen` (the settings' cue to save).
pub fn mute_changed_since(seen: &mut u32) -> bool {
    let now = MUTE_FLIPS.load(Ordering::Relaxed);
    if *seen == now {
        return false;
    }
    *seen = now;
    true
}

/// A voiced link is up (both players have voice on in a YouGame match).
pub fn session_active() -> bool {
    melee_net::voice::session_active()
}
/// This game's port in the voice session, -1 with none.
pub fn local_player() -> i32 {
    melee_net::voice::session_port()
}

// ---- the scene (game thread) ---------------------------------------------------------------------------------------

static IN_MATCH: AtomicBool = AtomicBool::new(false);
static LOCAL: AtomicI32 = AtomicI32::new(-1);
static SEEN: AtomicU32 = AtomicU32::new(0);
static POS: [[AtomicU32; 2]; PLAYERS] = [const { [AtomicU32::new(0), AtomicU32::new(0)] }; PLAYERS];
static PLAYER_MUTED: [AtomicBool; PLAYERS] = [const { AtomicBool::new(false) }; PLAYERS];
static TALKING: [AtomicBool; STREAMS] = [const { AtomicBool::new(false) }; STREAMS];
static RECEIVED: AtomicU64 = AtomicU64::new(0);
/// Bit per port a frame came from in this session (the settings' "Players in this match" on the menus too).
static HEARD: AtomicU32 = AtomicU32::new(0);

/// A player of this session: a fighter in the match, or a voice heard since the session began.
pub fn player_present(player: usize) -> bool {
    player < PLAYERS && (SEEN.load(Ordering::Relaxed) | HEARD.load(Ordering::Relaxed)) & (1 << player) != 0
}
/// The session ended: nobody is in it any more.
pub fn forget_players() {
    HEARD.store(0, Ordering::Relaxed);
    SEEN.store(0, Ordering::Relaxed);
}

/// Each frame: `in_match` false on the menus (every voice centred at full volume). `present`: bit per port with a
/// fighter this frame; a fighter gone for a moment (dead offstage, respawning) keeps its last place.
pub fn set_scene(in_match: bool, positions: &[Vec2; PLAYERS], present: u32, local_player: i32) {
    for (i, p) in positions.iter().enumerate() {
        if present & (1 << i) != 0 {
            POS[i][0].store(p.x.to_bits(), Ordering::Relaxed);
            POS[i][1].store(p.y.to_bits(), Ordering::Relaxed);
        }
    }
    if in_match {
        SEEN.fetch_or(present & 0xF, Ordering::Relaxed);
    } else {
        SEEN.store(0, Ordering::Relaxed);
    }
    LOCAL.store(local_player, Ordering::Relaxed);
    IN_MATCH.store(in_match, Ordering::Relaxed);
}

fn pos(i: usize) -> Vec2 {
    Vec2 { x: f32::from_bits(POS[i][0].load(Ordering::Relaxed)), y: f32::from_bits(POS[i][1].load(Ordering::Relaxed)) }
}

/// Where the voice of `index` plays now (his `placement_of`, with his doc's menus: centred, full volume).
pub fn placement_of(index: usize) -> Placement {
    if index == MONITOR {
        return Placement::default();
    }
    if PLAYER_MUTED[index].load(Ordering::Relaxed) {
        return Placement { volume: 0.0, pan: 0.0, distance: 1.0 };
    }
    let local = LOCAL.load(Ordering::Relaxed);
    let seen = SEEN.load(Ordering::Relaxed);
    if !IN_MATCH.load(Ordering::Relaxed) || !(0..PLAYERS as i32).contains(&local) || index as i32 == local || seen & (1 << local) == 0 || seen & (1 << index) == 0 {
        return Placement::default();
    }
    let range = RANGE.load(Ordering::Relaxed).clamp(60, 1000) as f32;
    scene::place(pos(local as usize), pos(index), range)
}

pub fn set_player_muted(player: usize, muted: bool) {
    if player < PLAYERS {
        PLAYER_MUTED[player].store(muted, Ordering::Relaxed);
    }
}
pub fn player_muted(player: usize) -> bool {
    player < PLAYERS && PLAYER_MUTED[player].load(Ordering::Relaxed)
}
/// Their voice is playing now.
pub fn talking(player: usize) -> bool {
    player < STREAMS && TALKING[player].load(Ordering::Relaxed)
}
/// Frames taken from other players (log).
pub fn received_frames() -> u64 {
    RECEIVED.load(Ordering::Relaxed)
}

// ---- the streams ---------------------------------------------------------------------------------------------------

struct Decode {
    decoder: Option<opus_pure::OpusDecoder>,
    /// Decoded mono at 48 kHz.
    fifo: Vec<f32>,
    read: usize,
    /// Fractional read position past `read`.
    position: f64,
    active: bool,
    gain_l: f32,
    gain_r: f32,
    out: Box<Out>,
}

struct Stream {
    /// Packets: the network thread (or the capture thread, for the monitor) writes, the output thread reads.
    jitter: Mutex<Jitter>,
    pending: AtomicBool,
    /// Output thread only.
    dec: Mutex<Decode>,
}

fn streams() -> &'static [Stream; STREAMS] {
    static S: OnceLock<[Stream; STREAMS]> = OnceLock::new();
    S.get_or_init(|| {
        std::array::from_fn(|_| Stream {
            jitter: Mutex::new(Jitter::default()),
            pending: AtomicBool::new(false),
            dec: Mutex::new(Decode { decoder: None, fifo: Vec::with_capacity(SAMPLE_RATE as usize), read: 0, position: 0.0, active: false, gain_l: 0.0, gain_r: 0.0, out: Box::default() }),
        })
    })
}

/// One frame from another player (`player` their in-game port 0..3), or the monitor's ([`MONITOR`]). Taken only while
/// voice chat is on (the monitor: while Test microphone is on). A short lock and a copy: any thread.
pub fn receive(player: usize, sequence: u16, flags: u8, opus: &[u8]) {
    if player >= STREAMS || opus.is_empty() || opus.len() > melee_net::voice::wire::MAX_OPUS {
        return;
    }
    if if player == MONITOR { !MONITOR_ON.load(Ordering::Relaxed) } else { !ENABLED.load(Ordering::Relaxed) } {
        return;
    }
    if player != MONITOR {
        RECEIVED.fetch_add(1, Ordering::Relaxed);
        HEARD.fetch_or(1 << player, Ordering::Relaxed);
    }
    let s = &streams()[player];
    s.jitter.lock().unwrap_or_else(|e| e.into_inner()).push(sequence, flags, opus);
    s.pending.store(true, Ordering::Relaxed);
}

/// Test microphone: your own microphone, through the codec, as the others hear it.
pub fn set_monitor(on: bool) {
    if MONITOR_ON.swap(on, Ordering::Relaxed) == on {
        return;
    }
    if !on {
        streams()[MONITOR].jitter.lock().unwrap_or_else(|e| e.into_inner()).reset();
    }
    capture::wake();
}
pub fn monitor() -> bool {
    MONITOR_ON.load(Ordering::Relaxed)
}

/// One more 20 ms frame into the stream's fifo. False: nothing to play.
fn decode_frame(s: &Stream, d: &mut Decode) -> bool {
    let mut kind = Pull::Idle;
    match s.jitter.try_lock() {
        Ok(mut j) => {
            kind = j.pull(&mut d.out);
            if kind == Pull::Idle && j.queued() == 0 {
                s.pending.store(false, Ordering::Relaxed);
            }
        }
        // a packet is landing this instant: bridge it, never wait on the output thread
        Err(_) if d.active => kind = Pull::Conceal,
        Err(_) => {}
    }
    if kind == Pull::Idle {
        d.active = false;
        return false;
    }
    if d.decoder.is_none() {
        match opus_pure::OpusDecoder::new(SAMPLE_RATE as i32, 1) {
            Ok(dec) => d.decoder = Some(dec),
            Err(_) => {
                d.active = false;
                return false;
            }
        }
    }
    let dec = d.decoder.as_mut().unwrap();
    if d.out.restart {
        let _ = dec.reset_state();
    }
    let mut pcm = [0f32; FRAME];
    let got = match kind {
        Pull::Frame => dec.decode(d.out.bytes(), FRAME, &mut pcm),
        Pull::Fec => dec.decode_fec(d.out.bytes(), FRAME, &mut pcm),
        _ => dec.decode(&[], FRAME, &mut pcm),
    };
    // anything but one 20 ms frame (a damaged packet, another frame length): silence for its slot
    if !matches!(got, Ok(n) if n == FRAME) {
        pcm = [0.0; FRAME];
    }
    if d.read > 8192 {
        d.fifo.drain(..d.read);
        d.read = 0;
    }
    d.fifo.extend_from_slice(&pcm);
    d.active = true;
    true
}

/// Adds every playing voice to `out` (interleaved stereo, full scale 1.0) of `frames` frames at `rate`. `master` 0..1
/// scales the other players (muting the game mutes voices too); the monitor ignores it. Output thread.
pub fn mix(out: &mut [f32], rate: u32, master: f32) {
    if rate == 0 || out.len() < 2 {
        return;
    }
    let frames = out.len() / 2;
    let enabled = ENABLED.load(Ordering::Relaxed);
    let monitor = MONITOR_ON.load(Ordering::Relaxed);
    let muted_all = MUTED_ALL.load(Ordering::Relaxed);
    let volume = VOLUME.load(Ordering::Relaxed).clamp(0, 200) as f32 / 100.0;
    let step = SAMPLE_RATE as f64 / rate as f64;
    let glide = 1.0 - (-1.0 / (0.02 * rate as f32)).exp(); // 20 ms: a voice gets quieter at once
    let rise = 1.0 - (-1.0 / (0.35 * rate as f32)).exp(); // 0.35 s: it never jumps louder
    for (index, s) in streams().iter().enumerate() {
        let Ok(mut d) = s.dec.try_lock() else { continue };
        let d = &mut *d;
        if !d.active && !s.pending.load(Ordering::Relaxed) {
            TALKING[index].store(false, Ordering::Relaxed);
            continue;
        }
        let is_monitor = index == MONITOR;
        let need = (d.position + frames as f64 * step) as usize + 2;
        while d.fifo.len() - d.read < need {
            if !decode_frame(s, d) {
                break;
            }
        }
        let available = d.fifo.len() - d.read;
        let heard = if is_monitor { monitor } else { enabled && !muted_all };
        TALKING[index].store(available > 1 && heard, Ordering::Relaxed);
        if available < 2 {
            d.gain_l = 0.0;
            d.gain_r = 0.0;
            d.position = 0.0;
            continue;
        }
        let p = placement_of(index);
        let level = if !heard { 0.0 } else if is_monitor { 1.0 } else { p.volume * master * volume };
        let (el, er) = scene::ears(p.pan);
        let (tl, tr) = (level * el, level * er);
        for i in 0..frames {
            let at = d.position as usize;
            let mut v = 0.0;
            if at + 1 < available {
                let t = (d.position - at as f64) as f32;
                let f0 = d.fifo[d.read + at];
                let f1 = d.fifo[d.read + at + 1];
                v = f0 + (f1 - f0) * t;
            }
            d.position += step;
            d.gain_l += (tl - d.gain_l) * if tl > d.gain_l { rise } else { glide };
            d.gain_r += (tr - d.gain_r) * if tr > d.gain_r { rise } else { glide };
            out[i * 2] += v * d.gain_l;
            out[i * 2 + 1] += v * d.gain_r;
        }
        let used = (d.position as usize).min(available);
        d.read += used;
        d.position -= used as f64;
        if !d.active && d.fifo.len() - d.read < 2 {
            d.fifo.clear();
            d.read = 0;
            d.position = 0.0;
        }
    }
}

/// Anything playing or waiting (the output skips the voice mix otherwise; the talking marks are cleared then).
pub fn anything_to_mix() -> bool {
    let any = streams().iter().any(|s| s.pending.load(Ordering::Relaxed) || s.dec.try_lock().map_or(true, |d| d.active));
    if !any {
        for t in &TALKING {
            t.store(false, Ordering::Relaxed);
        }
    }
    any
}

/// Tests: back to a fresh process's state.
pub fn reset_for_tests() {
    for s in streams() {
        s.jitter.lock().unwrap().reset();
        s.pending.store(false, Ordering::Relaxed);
        let mut d = s.dec.lock().unwrap();
        d.fifo.clear();
        d.read = 0;
        d.position = 0.0;
        d.active = false;
        d.gain_l = 0.0;
        d.gain_r = 0.0;
        d.decoder = None;
    }
    for m in &PLAYER_MUTED {
        m.store(false, Ordering::Relaxed);
    }
    IN_MATCH.store(false, Ordering::Relaxed);
    SEEN.store(0, Ordering::Relaxed);
    LOCAL.store(-1, Ordering::Relaxed);
    MONITOR_ON.store(false, Ordering::Relaxed);
}

#[cfg(test)]
mod tests;
