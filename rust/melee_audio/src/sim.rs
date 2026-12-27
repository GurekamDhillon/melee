//! The sound the simulation talks to: one process-wide [`Sound`] (the C's file statics), the
//! `lbAudioAx_*` functions the ported game code reaches through its hook tables (`melee_fighter::
//! hooks::LBAUDIOAX_800237A8` and friends take these as plain `fn` pointers), and [`Output`], the
//! once-per-video-frame tick that runs the 5 ms AX callbacks and feeds the device.
//!
//! Before [`install`] every call answers as a sound system with nothing loaded would: a start
//! returns -1, setters return false/0. The game logic then still runs, but a voice handle it
//! stores (`Fighter.x2160`) is -1 where the C build has a real handle; matching those needs the
//! sound booted from the same disc and ticked on the same schedule as the C build.

use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::output::{on_host_heap, Driver, DriverConfig, HostHeap};
use crate::Sound;

/// The sound, in a block of its own on the system heap; the static is only the pointer, set once at boot. A rollback
/// load restores the game arena and the executable's statics (this crate's too, in an exe with no `.snapmask` beside
/// it), and must not wind the sound back: what played has played. As `melee_engine::arena::SysStatic`, which this
/// crate cannot depend on.
static SOUND: OnceLock<Box<Mutex<Option<Sound>>>> = OnceLock::new();

/// The sound, held: this thread's allocations go to the system heap meanwhile. MELEE_AUDIO_DBG: a hold over 8 ms is
/// logged with its caller (the device's mixer thread waits behind every hold).
struct Held {
    g: MutexGuard<'static, Option<Sound>>,
    t: Option<(std::time::Instant, &'static std::panic::Location<'static>)>,
    _heap: HostHeap,
}
impl std::ops::Deref for Held {
    type Target = Option<Sound>;
    fn deref(&self) -> &Option<Sound> {
        &self.g
    }
}
impl std::ops::DerefMut for Held {
    fn deref_mut(&mut self) -> &mut Option<Sound> {
        &mut self.g
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        if let Some((t, at)) = self.t {
            let ms = t.elapsed().as_secs_f64() * 1e3;
            if ms >= 8.0 {
                eprintln!("audio: sound held {ms:.1} ms by {}:{} ({})", at.file(), at.line(), std::thread::current().name().unwrap_or("?"));
            }
        }
    }
}

/// None before the first [`install`].
#[track_caller]
fn lock() -> Option<Held> {
    static DBG: OnceLock<bool> = OnceLock::new();
    let at = std::panic::Location::caller();
    let _heap = HostHeap::enter();
    let g = SOUND.get()?.lock().unwrap_or_else(|e| e.into_inner());
    Some(Held { g, t: DBG.get_or_init(|| std::env::var_os("MELEE_AUDIO_DBG").is_some()).then(|| (std::time::Instant::now(), at)), _heap })
}

/// Make `s` the sound the game calls. Replaces any previous one.
pub fn install(s: Sound) {
    SOUND.get_or_init(|| on_host_heap(|| Box::new(Mutex::new(None))));
    *lock().unwrap() = Some(s);
}

/// Take the installed sound back out.
pub fn uninstall() -> Option<Sound> {
    lock()?.take()
}

pub fn is_installed() -> bool {
    lock().is_some_and(|g| g.is_some())
}

/// Run `f` on the installed sound.
#[track_caller]
pub fn with<R>(f: impl FnOnce(&mut Sound) -> R) -> Option<R> {
    lock()?.as_mut().map(f)
}

/// `lbAudioAx_800237A8(sfx, vol, pan)`: start a sound effect; the voice handle or -1.
pub fn lbaudioax_800237a8(sfx: i32, vol: i32, pan: i32) -> i32 {
    with(|s| s.lb_audio_ax_800237a8(sfx, vol, pan)).unwrap_or(-1)
}

/// `lbAudioAx_80023870(sfx, vol, pan, track)`.
pub fn lbaudioax_80023870(sfx: i32, vol: i32, pan: i32, track: i32) -> i32 {
    with(|s| s.lb_audio_ax_80023870(sfx, vol, pan, track)).unwrap_or(-1)
}

/// `lbAudioAx_80024B94(handle, pitch)`.
pub fn lbaudioax_80024b94(handle: i32, pitch: i32) -> i32 {
    with(|s| s.lb_audio_ax_80024b94(handle, pitch)).unwrap_or(0)
}

/// `HSD_AudioSFXKeyOff(handle)`.
pub fn sfx_key_off(handle: i32) -> bool {
    with(|s| s.audio_sfx_key_off(handle)).unwrap_or(false)
}

/// `HSD_AudioSFXCheck(handle)`.
pub fn sfx_check(handle: i32) -> bool {
    with(|s| s.audio_sfx_check(handle)).unwrap_or(false)
}

/// Start a BGM file (`menu01.hps`) from the disc's /audio/, as lbAudioAx_80023F28 does.
pub fn play_bgm(file: &str) -> bool {
    with(|s| s.lb_play_bgm_file(file, 0x7F, 1)).unwrap_or(false)
}

/// `lbAudioAx_800233EC(id)`: Kirby's copy-ability voice remap. Without a sound, the id unchanged
/// (as the C answers with kirbytm.ssm not loaded and `id` outside bank 0x21).
pub fn lbaudioax_800233ec(id: i32) -> i32 {
    with(|s| s.lb_audio_ax_800233ec(id)).unwrap_or(id)
}

/// `lbAudioAx_80024DC4(id)`: defer a sound effect.
pub fn lbaudioax_80024dc4(id: i32) {
    with(|s| s.lb_audio_ax_80024dc4(id));
}
pub fn lbaudioax_80024fdc() {
    with(|s| s.lb_audio_ax_80024fdc());
}
pub fn lbaudioax_80024ff4() {
    with(|s| s.lb_audio_ax_80024ff4());
}
pub fn lbaudioax_8002500c(n: i32) {
    with(|s| s.lb_audio_ax_8002500c(n));
}
pub fn lbaudioax_80025038(n: i32) {
    with(|s| s.lb_audio_ax_80025038(n));
}

/// `lbAudioAx_800230C8` with the hook's `&mut` out-parameters.
pub fn lbaudioax_800230c8(i: i32, lo: &mut i32, hi: &mut i32) -> i32 {
    crate::lbaudio::lb_800230c8(i, Some(lo), Some(hi))
}

/// Start BGM `id` (`lbAudioAx_80023F28`); 1 = nothing started.
pub fn play_bgm_id(id: i32) -> i32 {
    with(|s| s.lb_audio_ax_80023f28(id)).unwrap_or(1)
}

/// `gm_LoadAnnouncer`: nr_vs.ssm for the VS scene.
pub fn load_announcer() {
    with(|s| s.lb_load_announcer());
}

/// `lbAudioAx_8002785C` (VS): load the players' and the stage's SSM banks.
pub fn load_match_banks(ckinds: &[i32], stkind: i32, grkind: i32) {
    with(|s| s.lb_load_match_banks(ckinds, stkind, grkind));
}

/// One game frame of audio: `lbAudioAx_80027DF8` (deferred sfx, the two loop voices).
pub fn game_frame() {
    with(|s| {
        if !s.objs_external {
            s.step_sound_objs();
        }
        s.lb_audio_ax_80027df8()
    });
}

/// The sound objects' proc phase on its own (the engine runs it after the GObj procs, where the C's `HSD_GOBJ_PLINK_AUDIO_AX` procs
/// run); from the first call on, [`game_frame`] leaves the objects to it.
pub fn sound_obj_procs() {
    with(|s| {
        s.objs_external = true;
        s.step_sound_objs()
    });
}

static VCLOCK: Mutex<u32> = Mutex::new(0);
// ------------------------------------------------------------------------------------------------ rollback

/// Netplay rollback without doubled sounds (Slippi Dolphin's rule: the sound that played is never played again).
///
/// The sound is host state a snapshot load leaves alone ([`SOUND`]). A rollback's resimulated frames call the
/// game's sound starts again, and before Dec 2026 each one started a second voice of a sound already playing (every
/// rollback re-fired the window's SFX, ~70% of frames rolled back at 83 ms: the online crackle). Starts are now kept
/// per game frame: a resimulated frame's start that the first run of that frame made too is answered with that run's
/// handle and starts nothing; a start the corrected inputs add plays from then on (late, as Slippi's); a start of the
/// rolled-back run that the resimulation does not repeat is keyed off at the next new frame.
///
/// Game thread only; a thread_local with a fixed table (no heap: it is written inside the game scope).
#[derive(Clone, Copy)]
struct NetStart {
    frame: i32,
    id: i32,
    track: i32,
    handle: i32,
    tentative: bool,
}

const NET_STARTS: usize = 192;

struct NetLedger {
    on: bool,
    cur: i32,
    cur_resim: bool,
    newest: i32,
    starts: [Option<NetStart>; NET_STARTS],
    next: usize,
    /// resimulated starts answered from the ledger, starts made during a resimulation, mispredicted starts cut
    pub deduped: u64,
    pub late: u64,
    pub cut: u64,
    pub resim_frames: u64,
    pub new_frames: u64,
}

thread_local! {
    static NET: std::cell::RefCell<NetLedger> = const {
        std::cell::RefCell::new(NetLedger { on: false, cur: 0, cur_resim: false, newest: i32::MIN, starts: [None; NET_STARTS], next: 0, deduped: 0, late: 0, cut: 0, resim_frames: 0, new_frames: 0 })
    };
}

/// A rollback game is running (`dedupe`: answer resimulated starts from the ledger; false: count them only, the old
/// behaviour). Off: every start plays, as offline.
pub fn net_audio_on(on: bool, dedupe: bool) {
    NET.with(|n| {
        let mut n = n.borrow_mut();
        if !on {
            *n = NetLedger { on: false, cur: 0, cur_resim: false, newest: i32::MIN, starts: [None; NET_STARTS], next: 0, deduped: 0, late: 0, cut: 0, resim_frames: 0, new_frames: 0 };
            return;
        }
        n.on = dedupe;
        if n.newest == i32::MIN {
            n.newest = i32::MIN + 1;
        }
    });
}

/// Before the game runs frame `f` (`resim`: a rollback's rerun of a frame that ran before).
pub fn net_frame_begin(f: i32, resim: bool) {
    let cut: Option<[i32; NET_STARTS]> = NET.with(|n| {
        let mut n = n.borrow_mut();
        if n.newest == i32::MIN {
            return None;
        }
        if resim {
            n.resim_frames += 1;
        } else {
            n.new_frames += 1;
            if n.new_frames % 1200 == 0 {
                eprintln!(
                    "audio: rollback sound: {} new frames, {} resimulated; {} repeated starts {}, {} starts made in a resimulation, {} mispredicted starts cut",
                    n.new_frames, n.resim_frames, n.deduped, if n.on { "skipped" } else { "PLAYED AGAIN (old)" }, n.late, n.cut
                );
            }
        }
        if f <= n.newest {
            for e in n.starts.iter_mut().flatten() {
                if e.frame >= f {
                    e.tentative = true;
                }
            }
        }
        n.cur = f;
        n.cur_resim = resim;
        n.newest = n.newest.max(f);
        if resim {
            return None;
        }
        // a new frame: the resimulation is over; what it did not start again is cut
        let mut out = [-1; NET_STARTS];
        let mut k = 0;
        let on = n.on;
        let mut cut = 0;
        for slot in n.starts.iter_mut() {
            if slot.is_some_and(|e| e.tentative) {
                if on {
                    out[k] = slot.unwrap().handle;
                    k += 1;
                    cut += 1;
                }
                *slot = None;
            }
        }
        n.cut += cut;
        (k > 0).then_some(out)
    });
    if let Some(hs) = cut {
        with(|s| {
            for &h in hs.iter().filter(|&&h| h >= 0) {
                s.audio_sfx_key_off(h);
            }
        });
    }
}

/// A rollback snapshot's copy of the sound objects (None before [`install`]). See [`Sound::save_objs`].
pub fn save_sound_objs() -> Option<crate::posobj::SoundObjsSave> {
    with(|s| s.save_objs())
}

/// A rollback load: the sound objects as [`save_sound_objs`] saw them. The voices are not touched (the ledger above
/// cuts what the corrected timeline does not start again).
pub fn load_sound_objs(snap: &crate::posobj::SoundObjsSave) {
    with(|s| s.load_objs(snap));
}

/// A sound start (`lb_start`) during a rollback game: whether it repeats a start of the frame's first run, and (when
/// deduplicating) that run's handle to answer with instead of starting a voice. Called with the sound held.
pub(crate) fn net_start_repeat(id: i32, track: i32) -> (bool, Option<i32>) {
    NET.with(|n| {
        let mut n = n.borrow_mut();
        if n.newest == i32::MIN {
            return (false, None);
        }
        let cur = n.cur;
        let on = n.on;
        let hit = n.starts.iter_mut().flatten().find(|e| e.tentative && e.frame == cur && e.id == id && e.track == track).map(|e| {
            e.tentative = false;
            e.handle
        });
        match hit {
            Some(h) => {
                n.deduped += 1;
                (true, on.then_some(h))
            }
            None => {
                if n.cur_resim {
                    n.late += 1;
                }
                (false, None)
            }
        }
    })
}

/// Whether the voice `handle` is a start the running resimulation has not come to (again) yet. A fighter's voice first
/// stops its track (ft0881 `voice`): the rerun of that stop would silence the voice the first run started right after it,
/// and the start that follows is only answered with its handle.
pub(crate) fn net_start_pending(handle: i32) -> bool {
    NET.with(|n| n.borrow().starts.iter().flatten().any(|e| e.tentative && e.handle == handle))
}

/// Record a start made in the current frame (after [`net_start_repeat`] found none). Repeats counted in the old mode
/// are not recorded again.
pub(crate) fn net_start_made(id: i32, track: i32, handle: i32, repeat: bool) {
    NET.with(|n| {
        let mut n = n.borrow_mut();
        if n.newest == i32::MIN || repeat {
            return;
        }
        let i = n.next;
        let cur = n.cur;
        n.starts[i] = Some(NetStart { frame: cur, id, track, handle, tentative: false });
        n.next = (i + 1) % NET_STARTS;
    });
}


/// A deterministic DSP schedule for headless runs: 10 sub-frames per 3 video frames (5 ms
/// against 1/60 s), no device. The C build paces AX by the device or the wall clock instead, so
/// a handle that depends on when a voice was freed can differ from a C run; this keeps the
/// native run itself reproducible. Returns the sub-frames run.
pub fn virtual_frame() -> u32 {
    let mut c = VCLOCK.lock().unwrap_or_else(|e| e.into_inner());
    *c += 10;
    let n = *c / 3;
    *c %= 3;
    with(|s| {
        for _ in 0..n {
            s.sub_frame();
        }
    });
    n
}

/// [`virtual_frame`] that also appends each sub-frame's 160 interleaved s16 stereo samples (the
/// mix `shim_ax.c` clips and writes to `MELEE_AUDIO_DUMP`) to `out`.
pub fn virtual_frame_into(out: &mut Vec<i16>) -> u32 {
    let mut c = VCLOCK.lock().unwrap_or_else(|e| e.into_inner());
    *c += 10;
    let n = *c / 3;
    *c %= 3;
    with(|s| {
        for _ in 0..n {
            out.extend_from_slice(&s.sub_frame());
        }
    });
    n
}

/// The output side: the frame driver (device clock, WAV dump, turbo mute) over the installed
/// sound. Call [`Output::tick`] once per video frame on the game thread.
///
/// Once the device is playing, the mix moves to its own thread (`melee-audio-mixer`): it wakes every millisecond or two and
/// tops the ring up to its cushion under the sound lock, so a slow or stalled game frame (a scene load, a hitch) no longer
/// starves the device. The game thread's `tick` then only reports. `MELEE_AUDIO_GAME_THREAD=1` keeps the C's
/// mix-on-the-game-thread pacing; a `MELEE_AUDIO_DUMP` capture keeps it too (the WAV writer lives on the game thread).
pub struct Output {
    pub driver: Driver,
    mixer: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)>,
}

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

impl Output {
    pub fn new(cfg: DriverConfig) -> Self {
        Output { driver: Driver::new(cfg), mixer: None }
    }

    /// Whether the mix runs on the mixer thread.
    pub fn threaded(&self) -> bool {
        self.mixer.is_some()
    }

    /// gw_ax_frame_tick: generate the sub-frames the device (or the wall clock) is owed.
    /// Returns how many 5 ms sub-frames ran (0 once the mixer thread owns the mix).
    pub fn tick(&mut self) -> u32 {
        if self.mixer.is_some() {
            return 0;
        }
        let n = {
            let mut g = lock();
            let Some(s) = g.as_mut().and_then(|g| g.as_mut()) else { return 0 };
            let registered = s.ax_callback_registered;
            // Driver::tick wants the Ax and a closure over it; the closure needs the whole Sound,
            // so lend the Ax out and run the synth around it.
            let mut ax = std::mem::take(&mut s.ax);
            let n = self.driver.tick(&mut ax, registered, |ax| {
                std::mem::swap(&mut s.ax, ax);
                let out = s.sub_frame();
                std::mem::swap(&mut s.ax, ax);
                out
            });
            s.ax = ax;
            n
        };
        if self.driver.device_open() && self.driver.cfg.dump.is_none() && std::env::var_os("MELEE_AUDIO_GAME_THREAD").is_none() {
            on_host_heap(|| self.start_mixer());
        }
        n
    }

    fn start_mixer(&mut self) {
        let stop = Arc::new(AtomicBool::new(false));
        let ring = self.driver.ring.clone();
        let st = stop.clone();
        let h = std::thread::Builder::new().name("melee-audio-mixer".into()).spawn(move || {
            raise_mixer_priority();
            // Everything this loop touches is preallocated: the ring, the Sound's voices / ARAM; a sub-frame is a fixed array.
            while !st.load(Ordering::Relaxed) {
                // the cushion is the ring's (adaptive: the device callback widens it after an underrun)
                let buffered = ring.len() / crate::FRAME_SAMPLES as u32;
                let n = ring.fill_to().saturating_sub(buffered).min(crate::output::MAX_BURST);
                if n > 0 {
                    with(|s| {
                        for _ in 0..n {
                            let out = s.sub_frame();
                            ring.push(&out);
                        }
                    });
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        if let Ok(h) = h {
            self.mixer = Some((stop, h));
        }
    }
}

/// The mixer is the one thread that must not wait behind the game: time-critical within the process's class (a game started at
/// idle / below-normal priority would otherwise starve it), and a 1 ms timer so its 1 ms sleeps are 1 ms.
#[cfg(windows)]
pub fn raise_mixer_priority() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(h: isize, p: i32) -> i32;
    }
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn timeBeginPeriod(ms: u32) -> u32;
    }
    const THREAD_PRIORITY_TIME_CRITICAL: i32 = 15;
    // SAFETY: plain Win32 calls on the current thread's pseudo-handle.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        timeBeginPeriod(1);
    }
}
#[cfg(not(windows))]
pub fn raise_mixer_priority() {}

impl Drop for Output {
    fn drop(&mut self) {
        if let Some((stop, h)) = self.mixer.take() {
            stop.store(true, Ordering::Relaxed);
            let _ = h.join();
        }
    }
}

/// Set what the positional sound objects read from the game (class, positions, camera, RNG).
pub fn set_env(env: crate::posobj::PosEnv) {
    with(|s| s.lb.env = env);
}

/// `lbAudioAx_800263E8(...)`: start a sound object owned by `owner` (a GObj pointer as an
/// integer); the object's handle as an i32 (0 where the C returns NULL).
#[allow(clippy::too_many_arguments)]
pub fn lbaudioax_800263e8(
    f1: f32, owner: usize, mode: i32, sfx: i32, start_vol: i32, end_vol: i32, pan_left: i32,
    pan_right: i32, end_frame: i32, track: i32, voice: i32,
) -> i32 {
    with(|s| s.lb_audio_ax_800263e8(f1, owner, mode, sfx, start_vol, end_vol, pan_left, pan_right, end_frame, track, voice))
        .flatten()
        .map(|h| h as i32)
        .unwrap_or(0)
}

/// `lbAudioAx_800264E4(obj)`: the object's voice handle (-1 for none).
pub fn lbaudioax_800264e4(handle: i32) -> i32 {
    with(|s| s.lb_audio_ax_800264e4((handle > 0).then_some(handle as usize))).unwrap_or(-1)
}

/// `lbAudioAx_80026510(owner)`.
pub fn lbaudioax_80026510(owner: usize) -> bool {
    with(|s| s.lb_audio_ax_80026510(owner)).unwrap_or(false)
}

/// `lbAudioAx_800265C4(owner, voice)`.
pub fn lbaudioax_800265c4(owner: usize, voice: i32) -> bool {
    with(|s| s.lb_audio_ax_800265c4(owner, voice)).unwrap_or(false)
}

/// The volume settings the menus and the pause code reach (`lbAudioAx_800245D4` music,
/// `800245F4` sfx, `80024614` voice, `80025064` voice/sfx on-off, `80024E84` pause duck,
/// `80024E50` BGM pause, `80024F08` / `80024F6C` full silence on/off, `80024C84` scene reset).
pub fn set_music_volume(v: i32) {
    with(|s| s.lb_audio_ax_800245d4(v));
}
pub fn set_sfx_volume(v: i32) -> i32 {
    with(|s| s.lb_audio_ax_800245f4(v)).unwrap_or(0)
}
pub fn set_voice_volume(v: i32) {
    with(|s| s.lb_audio_ax_80024614(v));
}
pub fn set_voice_sfx_on(a: bool, b: bool) {
    with(|s| s.lb_audio_ax_80025064(a, b));
}
pub fn set_pause_duck(on: bool) {
    with(|s| s.lb_audio_ax_80024e84(on));
}
pub fn pause_bgm(pause: bool) {
    with(|s| s.lb_audio_ax_80024e50(pause));
}
pub fn silence(on: bool) {
    with(|s| if on { s.lb_audio_ax_80024f08() } else { s.lb_audio_ax_80024f6c() });
}
pub fn scene_reset() {
    with(|s| s.lb_audio_ax_80024c84());
}
pub fn scene_init() {
    with(|s| s.lb_audio_ax_80028690());
}
