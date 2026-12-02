//! The simulate-ahead core (look-ahead foundation, M1; `_build/agy-reviews/overnight/lookahead-foundation-plan.md`):
//! from the live state, run speculative branches of the one engine and put the live state back exactly.
//!
//! - [`SimSession::enter`] saves the live state (the anchor) with the sound taken out of its static, the newest GX
//!   frame detached and the process clock (`seams::SIM_FRAMES`) noted. Dropping it loads the anchor back, restores
//!   `Engine::frames` / `ended`, the clock, the speculative flag and draw suppression, and puts the sound back.
//! - [`Sim::from_snapshot`] loads a snapshot (the anchor or a split saved in the session) and steps the engine with
//!   per-port input scripts. Every speculative tick runs with `engine::speculative()` set, GX draws suppressed and the
//!   sound out; the flags are statics a load rewinds, so they are set again after every load.
//! - Nothing here is a static or a thread_local: the session, its snapshots and the scripts are instance-owned (on the
//!   system heap: every allocation here happens outside the engine's `GameScope`, so a load never rewinds it).
//! - The caller's own observers (golden rows, the eval bar, replay export, the hash log) never see a speculative tick:
//!   [`Sim::step`] calls `Engine::tick` directly. A host that drives inputs through its own hooks (a `.slp` replay's
//!   `Replay_*`) does that in the [`SimSession::set_pre_tick`] callback, which runs before each speculative tick.
//!
//! Isolation is proven in the gate (`golden --sim-isolation-every N`, `synctest --sim-isolation-every N`, the audio
//! golden with it): NHV1 rows, rollback hashes and the audio mix stay byte-identical to runs without it.

use crate::engine::Engine;
use crate::snapshot::{Base, SnapRef};
use melee_types::PADStatus;

/// A checkpoint of the whole game state plus the engine's counters.
#[derive(Clone)]
pub struct SimSnap {
    mem: SnapRef,
    frames: u32,
    ended: bool,
    clock: u64,
}

impl SimSnap {
    /// `Engine::frames` at the checkpoint.
    pub fn frames(&self) -> u32 {
        self.frames
    }
}

/// What a port's pad is during a speculative tick.
pub enum InputScript<'a> {
    /// No override: the host's own source (the pad feed, a replay's `Replay_*` hooks, the CPU).
    Host,
    /// A zeroed pad (`err` as given).
    Neutral,
    /// Fixed pads `pads[rel]`, then neutral (or the last pad held).
    Sequence { pads: &'a [PADStatus], hold_last: bool },
    /// A closed-loop driver called before each tick with the step index and the current state.
    Driver(Box<dyn FnMut(u32, &SimView) -> PADStatus + 'a>),
}

/// Read-only fighter state (the eval bar's `PlayerRaw` fields plus actionability; `Copy`, no pointers).
#[derive(Clone, Copy, Debug, Default)]
pub struct SimFighter {
    pub port: u8,
    pub char_id: i32,
    pub action: i32,
    pub x: f32,
    pub y: f32,
    pub facing: f32,
    pub percent: f32,
    pub shield: f32,
    pub stocks: i32,
    pub airborne: bool,
    pub jumps_left: i32,
    pub svx: f32,
    pub svy: f32,
    pub atkx: f32,
    pub atky: f32,
    pub grx: f32,
    pub sframe: f32,
    pub hitstun: f32,
    pub hitlag: f32,
    pub jumpsquat: f32,
    pub combo: i32,
    pub allow_interrupt: bool,
    /// Any hitbox active this frame.
    pub attacking: bool,
}

/// An active hitbox capsule (`fp.x914`).
#[derive(Clone, Copy, Debug, Default)]
pub struct SimHitbox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub radius: f32,
    pub dmg: f32,
    pub swept: bool,
    pub is_grab: bool,
}

/// The state a driver sees: the fighters of the four ports (leaders) after the previous tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct SimView {
    pub rel: u32,
    pub fighters: [Option<SimFighter>; 4],
}

/// Read one port's leader fighter (None: no fighter on that port).
pub fn read_fighter(port: usize) -> Option<SimFighter> {
    // SAFETY: read-only access to the live fighter entity of the game thread.
    unsafe {
        let g = melee_fighter::player::get_entity(port as i32);
        if g.is_null() || (*g).user_data.is_null() {
            return None;
        }
        let fp = &*((*g).user_data as *const melee_types::Fighter);
        Some(SimFighter {
            port: port as u8,
            char_id: fp.kind as i32,
            action: fp.motion_id as i32,
            x: fp.cur_pos.x,
            y: fp.cur_pos.y,
            facing: fp.facing_dir,
            percent: fp.dmg.x1830_percent,
            shield: fp.shield_health,
            stocks: melee_fighter::stale::stocks(port as i32),
            airborne: fp.ground_or_air != melee_types::GA_Ground,
            jumps_left: (fp.co_attrs.max_jumps - fp.x1968_jumpsUsed as i32).max(0),
            svx: fp.self_vel.x,
            svy: fp.self_vel.y,
            atkx: fp.x8c_kb_vel.x,
            atky: fp.x8c_kb_vel.y,
            grx: fp.gr_vel,
            sframe: fp.cur_anim_frame,
            hitstun: *(&fp.mv as *const _ as *const f32),
            hitlag: fp.dmg.x195c_hitlag_frames,
            jumpsquat: fp.co_attrs.jump_startup_time,
            combo: fp.x2090 as i32,
            allow_interrupt: fp.allow_interrupt() != 0,
            attacking: fp.x914.iter().any(|h| h.state != melee_types::HitCapsule_Disabled),
        })
    }
}

/// The active hitboxes of a port's leader into `out`; returns how many.
pub fn read_hitboxes(port: usize, out: &mut [SimHitbox; 4]) -> usize {
    // SAFETY: read-only, as `read_fighter`.
    unsafe {
        let g = melee_fighter::player::get_entity(port as i32);
        if g.is_null() || (*g).user_data.is_null() {
            return 0;
        }
        let fp = &*((*g).user_data as *const melee_types::Fighter);
        let scale_y = if fp.x34_scale.y.is_finite() && fp.x34_scale.y > 0.05 {
            fp.x34_scale.y
        } else {
            1.0
        };
        let mut n = 0;
        for h in &fp.x914 {
            if h.state == melee_types::HitCapsule_Disabled || n >= out.len() {
                continue;
            }
            let r_scale = if h.x43_b1() != 0 { 1.0 } else { scale_y };
            let radius = (h.scale * r_scale).clamp(0.1, 40.0);
            let swept = h.state == melee_types::HitCapsule_Unk3;
            let (x1, y1) = if swept { (h.x58.x, h.x58.y) } else { (h.x4C.x, h.x4C.y) };
            let is_grab = h.element == melee_types::HitElement_Catch as u32;
            out[n] = SimHitbox { x0: h.x4C.x, y0: h.x4C.y, x1, y1, radius, dmg: h.damage, swept, is_grab };
            n += 1;
        }
        n
    }
}

fn view(rel: u32) -> SimView {
    SimView { rel, fighters: core::array::from_fn(read_fighter) }
}

fn set_suppress(on: bool) {
    crate::gxbridge::shim().set_suppress_draws(on);
    unsafe { melee_runtime::tu::pobj::ext::gx_suppress_draws = on as i32 };
}

/// Debug / gate counters of one session.
#[derive(Clone, Copy, Debug, Default)]
pub struct SimStats {
    pub branches: u64,
    pub ticks: u64,
    /// Speculative ticks that ran with the sound installed (must stay 0).
    pub sound_leaks: u64,
}

/// The RAII guard: the live state is saved on entry and put back on drop, whatever ran in between.
pub struct SimSession<'e> {
    engine: &'e mut Engine,
    base: &'e Base,
    live: SimSnap,
    sound: Option<melee_audio::Sound>,
    frame: Option<Vec<melee_gx::draw::DrawCmd>>,
    packed: Option<melee_gx::render::Packed>,
    pose: Option<std::sync::Arc<melee_core::pose::PoseFrame>>,
    errs: [i8; 4],
    pre_tick: Option<Box<dyn FnMut(u32, u8) + 'e>>,
    pub stats: SimStats,
}

impl<'e> SimSession<'e> {
    /// Save the live state. Call between engine ticks (never inside one). `errs`: each port's pad `err` for neutral
    /// and scripted pads (0 plugged in, -1 unplugged).
    pub fn enter(engine: &'e mut Engine, base: &'e Base, errs: [i8; 4]) -> Self {
        let _s = crate::arena::SysScope::enter();
        // the newest drawn frame and its render records are outside the snapshot: a load would forget them
        let frame = crate::gxbridge::take_frame();
        let (packed, pose) = {
            let sh = crate::gxbridge::shim();
            (sh.gx.packed.take(), sh.gx.pose.take())
        };
        // the sound out before the anchor: every snapshot of the session holds "no sound" (melee_audio is a host crate
        // a load skips), and no speculative tick can queue a sound or move the mixer
        let sound = melee_audio::sim::uninstall();
        let live = SimSnap { mem: base.save(), frames: engine.frames, ended: engine.ended, clock: crate::seams::SIM_FRAMES.load(core::sync::atomic::Ordering::Relaxed) };
        SimSession { engine, base, live, sound, frame, packed, pose, errs, pre_tick: None, stats: SimStats::default() }
    }

    /// A callback run before each speculative tick with `(step, overridden ports mask)`: the host's own per-tick input
    /// step (a replay's `Replay_Tick`) and its input routing for the scripted ports.
    pub fn set_pre_tick(&mut self, f: impl FnMut(u32, u8) + 'e) {
        let _s = crate::arena::SysScope::enter();
        self.pre_tick = Some(Box::new(f));
    }

    pub fn live_snapshot(&self) -> &SimSnap {
        &self.live
    }

    /// Save the current (speculative) state as a split point other branches can start from.
    pub fn save_split(&self) -> SimSnap {
        let _s = crate::arena::SysScope::enter();
        SimSnap { mem: self.base.save(), frames: self.engine.frames, ended: self.engine.ended, clock: crate::seams::SIM_FRAMES.load(core::sync::atomic::Ordering::Relaxed) }
    }

    fn load(&mut self, s: &SimSnap) {
        let _s = crate::arena::SysScope::enter();
        self.base.load(&s.mem);
        self.engine.frames = s.frames;
        self.engine.ended = s.ended;
        crate::seams::SIM_FRAMES.store(s.clock, core::sync::atomic::Ordering::Relaxed);
    }

    /// The engine (read-only) for the host's own readers between steps.
    pub fn engine(&self) -> &Engine {
        self.engine
    }

    /// The detached live frame (the caller presents it after the session); dropped with the session otherwise.
    pub fn take_live_frame(&mut self) -> Option<Vec<melee_gx::draw::DrawCmd>> {
        self.frame.take()
    }
}

impl Drop for SimSession<'_> {
    fn drop(&mut self) {
        let live = self.live.clone();
        self.load(&live);
        crate::engine::set_speculative(false);
        set_suppress(false);
        let _s = crate::arena::SysScope::enter();
        if let Some(s) = self.sound.take() {
            melee_audio::sim::install(s);
        }
        let sh = crate::gxbridge::shim();
        if self.packed.is_some() {
            sh.gx.packed = self.packed.take();
        }
        if self.pose.is_some() {
            sh.gx.pose = self.pose.take();
        }
        if let Some(f) = self.frame.take() {
            sh.gx.recycle_frame(f);
        }
    }
}

/// One speculative branch.
pub struct Sim<'s, 'e> {
    s: &'s mut SimSession<'e>,
    scripts: [InputScript<'s>; 4],
    rel: u32,
}

impl<'s, 'e> Sim<'s, 'e> {
    /// Load `snap` (the session's anchor or a split) and start a branch there, every port on its host source.
    pub fn from_snapshot(s: &'s mut SimSession<'e>, snap: &SimSnap) -> Self {
        s.load(snap);
        // statics the load just rewound
        crate::engine::set_speculative(true);
        set_suppress(true);
        if std::env::var_os("MELEE_NO_RECLAIM").is_none() {
            crate::archive::set_reclaim(true);
        }
        s.stats.branches += 1;
        Sim { s, scripts: [InputScript::Host, InputScript::Host, InputScript::Host, InputScript::Host], rel: 0 }
    }

    /// From the live anchor.
    pub fn from_live(s: &'s mut SimSession<'e>) -> Self {
        let live = s.live.clone();
        Self::from_snapshot(s, &live)
    }

    pub fn set_input(&mut self, port: usize, script: InputScript<'s>) {
        self.scripts[port] = script;
    }

    /// Steps run so far in this branch.
    pub fn rel(&self) -> u32 {
        self.rel
    }

    pub fn ended(&self) -> bool {
        self.s.engine.ended
    }

    pub fn engine(&self) -> &Engine {
        self.s.engine
    }

    pub fn fighter(&self, port: usize) -> Option<SimFighter> {
        read_fighter(port)
    }

    pub fn hitboxes(&self, port: usize, out: &mut [SimHitbox; 4]) -> usize {
        read_hitboxes(port, out)
    }

    /// Save this branch's current state (a split later branches start from).
    pub fn save_split(&self) -> SimSnap {
        self.s.save_split()
    }

    /// Advance up to `n` frames (fewer when the scene ends); returns the frames stepped.
    pub fn step(&mut self, n: u32) -> u32 {
        self.step_with(n, |_, _| true)
    }

    /// Advance up to `n` frames, calling `on_frame(step, view)` after each; it returns false to stop early.
    pub fn step_with(&mut self, n: u32, mut on_frame: impl FnMut(u32, &SimView) -> bool) -> u32 {
        let mut done = 0;
        while done < n && !self.s.engine.ended {
            let mask = self.scripts.iter().enumerate().fold(0u8, |m, (p, sc)| if matches!(sc, InputScript::Host) { m } else { m | 1 << p });
            if let Some(f) = self.s.pre_tick.as_mut() {
                let _s = crate::arena::SysScope::enter();
                f(self.rel, mask);
            }
            if mask != 0 {
                let v = {
                    let _s = crate::arena::SysScope::enter();
                    view(self.rel)
                };
                let errs = self.s.errs;
                let rel = self.rel;
                let pads: [PADStatus; 4] = core::array::from_fn(|p| {
                    let mut z = PADStatus::zeroed();
                    z.err = errs[p];
                    let pad = match &mut self.scripts[p] {
                        InputScript::Host | InputScript::Neutral => z,
                        InputScript::Sequence { pads, hold_last } => match pads.get(rel as usize) {
                            Some(x) => *x,
                            None if *hold_last => pads.last().copied().unwrap_or(z),
                            None => z,
                        },
                        InputScript::Driver(f) => {
                            let _s = crate::arena::SysScope::enter();
                            f(rel, &v)
                        }
                    };
                    PADStatus { err: errs[p], ..pad }
                });
                self.s.engine.set_pads(Some(pads));
            }
            if melee_audio::sim::is_installed() {
                self.s.stats.sound_leaks += 1;
            }
            self.s.engine.tick();
            self.s.stats.ticks += 1;
            self.rel += 1;
            done += 1;
            let v = {
                let _s = crate::arena::SysScope::enter();
                view(self.rel)
            };
            if !on_frame(self.rel, &v) {
                break;
            }
        }
        done
    }
}

/// Process & engine memory diagnostics: `(rss_bytes, peak_rss_bytes, arena_used_bytes, live_archives, retired_archives, archive_arena_bytes)`.
pub fn mem_stats() -> (u64, u64, usize, usize, usize, usize) {
    let mut rss = 0u64;
    let mut peak_rss = 0u64;
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Pmc {
            cb: u32,
            page_faults: u32,
            peak_ws: usize,
            ws: usize,
            rest: [usize; 6],
        }
        extern "system" {
            fn GetCurrentProcess() -> *mut core::ffi::c_void;
            fn K32GetProcessMemoryInfo(p: *mut core::ffi::c_void, c: *mut Pmc, cb: u32) -> i32;
        }
        let mut c = Pmc { cb: core::mem::size_of::<Pmc>() as u32, page_faults: 0, peak_ws: 0, ws: 0, rest: [0; 6] };
        if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) } != 0 {
            rss = c.ws as u64;
            peak_rss = c.peak_ws as u64;
        }
    }
    let arena_used = crate::arena::used_range().1;
    let (live_arc, ret_arc, _raw_arc, cost_arc) = if crate::host::Host::is_booted() {
        crate::archive::stats()
    } else {
        (0, 0, 0, 0)
    };
    (rss, peak_rss, arena_used, live_arc, ret_arc, cost_arc)
}

/// The isolation probe the gate runs (`golden` / `synctest --sim-isolation-every N`): at the current state, run
/// `branches` speculative branches of `frames` frames each with distinct scripted pads on ports 0 and 1 (smash
/// attack, jump + airdodge, shield + roll, special), drop the session, and return whether the live state hashes
/// (`Base::page_hash`, the NHV1 row) are unchanged. `errs`: the pads' `err` per port.
pub fn isolation_probe(engine: &mut Engine, base: &Base, errs: [i8; 4], branches: u32, frames: u32) -> Result<SimStats, String> {
    let before = (base.page_hash(), engine.neutral_row());
    let stats;
    let mut moved = 0u32;
    {
        let mut s = SimSession::enter(engine, base, errs);
        for b in 0..branches {
            let mut sim = Sim::from_live(&mut s);
            for p in 0..2 {
                sim.set_input(p, InputScript::Driver(Box::new(move |rel, v: &SimView| probe_pad(b, p, rel, v))));
            }
            sim.step(frames);
            // the negative control: a branch that never moved the state would make the proof vacuous
            if sim.engine().neutral_row() != before.1 {
                moved += 1;
            }
        }
        stats = s.stats;
    }
    let after = (base.page_hash(), engine.neutral_row());
    if before != after {
        return Err(format!("state changed: page hash {:08x} -> {:08x}, NHV1 {:08x} -> {:08x}", before.0, after.0, before.1[0], after.1[0]));
    }
    if moved == 0 && branches > 0 && frames > 0 && !engine.ended {
        return Err("no speculative branch changed the state (the probe did not run)".into());
    }
    if stats.sound_leaks != 0 {
        return Err(format!("{} speculative ticks ran with the sound installed", stats.sound_leaks));
    }
    Ok(stats)
}

const BTN_A: u16 = 0x0100;
const BTN_B: u16 = 0x0200;
const BTN_X: u16 = 0x0400;
const BTN_R: u16 = 0x0020;
const BTN_L: u16 = 0x0040;

fn probe_pad(branch: u32, port: usize, rel: u32, v: &SimView) -> PADStatus {
    let mut p = PADStatus::zeroed();
    let face = v.fighters[port].map_or(1.0, |f| if f.facing < 0.0 { -1.0 } else { 1.0 });
    let toward = (face * 127.0) as i8;
    match (branch + port as u32) % 4 {
        // smash attack (C-stick forward)
        0 => {
            if rel < 2 {
                p.substickX = toward;
            }
        }
        // jump, then airdodge down-back once airborne
        1 => {
            if rel < 2 {
                p.button |= BTN_X;
            } else if v.fighters[port].is_some_and(|f| f.airborne) && rel < 12 {
                p.button |= BTN_L;
                p.triggerLeft = 255;
                p.stickX = -toward / 2;
                p.stickY = -90;
            }
        }
        // shield, then roll back
        2 => {
            p.button |= BTN_R;
            p.triggerRight = 255;
            if (8..10).contains(&rel) {
                p.stickX = -toward;
            }
        }
        // special (B, then up-B), random-heavy moves included
        _ => {
            if rel % 12 < 2 {
                p.button |= BTN_B;
                if rel >= 12 {
                    p.stickY = 127;
                }
            }
            if rel % 7 == 3 {
                p.button |= BTN_A;
            }
        }
    }
    p
}
