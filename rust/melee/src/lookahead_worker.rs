//! Look-Ahead M3: shadow `melee sim-worker` subprocess, 68-byte SPSC input/rollback stream,
//! K=3 x H=18 look-ahead rollout loop inside the worker, and lock-free 13 KB `FutureThreatSnapshot`
//! triple-buffer back to the game thread.
//!
//! Strict safety invariants:
//! - Compile-time gated behind `--features private-lookahead` (off in public/release builds).
//! - Hard-off in Ranked (`evalbar::is_ranked` / `evalbar::is_ranked_now`) regardless of any flag/env/config.
//! - Offline, Replays, and Direct only by default; Unrated requires `MELEE_LOOKAHEAD_UNRATED=1` (off by default).
//! - Live game process NEVER executes speculative ticks or touches `Base`; nothing flows back except
//!   pointer-free `FutureThreatSnapshot` structs through a triple buffer.
//! - Zero statics, zero `thread_local!` (`rbstatics_lint.py`), zero C function name collisions (`lint_logic.py`).

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::process::ExitCode;

pub const MAX_FUTURE_BRANCHES: usize = 4;
pub const MAX_HORIZON_FRAMES: usize = 30;
pub const MAX_CAPS_PER_STEP: usize = 4;

pub const FUTURE_CAP_SWEPT: u8 = 1 << 0;
pub const FUTURE_CAP_GRAB: u8 = 1 << 1;
pub const FUTURE_CAP_BODY: u8 = 1 << 2;

pub const MSG_END_MATCH: u32 = 1 << 0;
pub const MSG_HAS_SEED: u32 = 1 << 1;
pub const MSG_REPLAY_HOOK: u32 = 1 << 2;
pub const MSG_PORTS_SET: u32 = 1 << 3;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FutureCap {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub radius: f32,
    pub flags: u8,
    pub _pad: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FutureStep {
    pub opp_x: f32,
    pub opp_y: f32,
    pub cap_len: u8,
    pub _pad: [u8; 3],
    pub caps: [FutureCap; MAX_CAPS_PER_STEP],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FutureBranch {
    pub act_id: u8,
    pub step_len: u8,
    pub _pad: [u8; 2],
    pub weight: f32,
    pub steps: [FutureStep; MAX_HORIZON_FRAMES],
}

impl Default for FutureBranch {
    fn default() -> Self {
        Self {
            act_id: 0,
            step_len: 0,
            _pad: [0; 2],
            weight: 0.0,
            steps: [FutureStep::default(); MAX_HORIZON_FRAMES],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FutureThreatSnapshot {
    pub seq: u64,
    pub origin_frame: i32,
    pub opp_port: u8,
    pub horizon: u8,
    pub branch_len: u8,
    pub flags: u8,
    pub worker_update_us: u32,
    pub _pad: u32,
    pub branches: [FutureBranch; MAX_FUTURE_BRANCHES],
}

impl Default for FutureThreatSnapshot {
    fn default() -> Self {
        Self {
            seq: 0,
            origin_frame: 0,
            opp_port: 0,
            horizon: 0,
            branch_len: 0,
            flags: 0,
            worker_update_us: 0,
            _pad: 0,
            branches: [FutureBranch::default(); MAX_FUTURE_BRANCHES],
        }
    }
}

const _: () = assert!(core::mem::size_of::<FutureCap>() == 24);
const _: () = assert!(core::mem::size_of::<FutureStep>() == 108);
const _: () = assert!(core::mem::size_of::<FutureBranch>() == 3248);
const _: () = assert!(core::mem::size_of::<FutureThreatSnapshot>() == 13016);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WirePad {
    pub button: u16,
    pub stick_x: i8,
    pub stick_y: i8,
    pub substick_x: i8,
    pub substick_y: i8,
    pub trigger_left: u8,
    pub trigger_right: u8,
    pub analog_a: u8,
    pub analog_b: u8,
    pub err: i8,
    pub pad0: u8,
}

impl WirePad {
    #[inline]
    pub fn from_pad(p: &melee_types::PADStatus) -> Self {
        Self {
            button: p.button,
            stick_x: p.stickX,
            stick_y: p.stickY,
            substick_x: p.substickX,
            substick_y: p.substickY,
            trigger_left: p.triggerLeft,
            trigger_right: p.triggerRight,
            analog_a: p.analogA,
            analog_b: p.analogB,
            err: p.err,
            pad0: 0,
        }
    }

    #[inline]
    pub fn to_pad(self) -> melee_types::PADStatus {
        let mut p = melee_types::PADStatus::zeroed();
        p.button = self.button;
        p.stickX = self.stick_x;
        p.stickY = self.stick_y;
        p.substickX = self.substick_x;
        p.substickY = self.substick_y;
        p.triggerLeft = self.trigger_left;
        p.triggerRight = self.trigger_right;
        p.analogA = self.analog_a;
        p.analogB = self.analog_b;
        p.err = self.err;
        p
    }
}

/// Exact 68-byte per-frame input/rollback record from game thread -> SPSC ring -> worker pipe.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WorkerFrameMsg {
    pub frame: i32,
    pub rollback_to: i32,
    pub nhv1_hash: u32,
    pub rng_seed: u32,
    pub flags: u32,
    pub pads: [WirePad; 4],
}

const _: () = assert!(core::mem::size_of::<WirePad>() == 12);
const _: () = assert!(core::mem::size_of::<WorkerFrameMsg>() == 68);

impl WorkerFrameMsg {
    #[inline]
    pub fn pack_ports(local_port: u8, opp_port: u8) -> u32 {
        MSG_PORTS_SET | (((opp_port as u32) & 3) << 8) | (((local_port as u32) & 3) << 12)
    }

    #[inline]
    pub fn from_pads(
        frame: i32,
        rollback_to: i32,
        nhv1_hash: u32,
        rng_seed: u32,
        flags: u32,
        pads: &[melee_types::PADStatus; 4],
    ) -> Self {
        Self {
            frame,
            rollback_to,
            nhv1_hash,
            rng_seed,
            flags,
            pads: [
                WirePad::from_pad(&pads[0]),
                WirePad::from_pad(&pads[1]),
                WirePad::from_pad(&pads[2]),
                WirePad::from_pad(&pads[3]),
            ],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LookaheadParams {
    pub horizon: usize,
    pub top_k: usize,
    pub update_every: i32,
    pub unrated_opt_in: bool,
}

impl LookaheadParams {
    pub fn from_env() -> Self {
        let env_u = |k: &str, d: usize, lo: usize, hi: usize| -> usize {
            std::env::var(k)
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok())
                .map_or(d, |v| v.clamp(lo, hi))
        };
        let unrated_opt_in = std::env::var("MELEE_LOOKAHEAD_UNRATED")
            .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on" | "yes"))
            || crate::cfg::flag("lookahead_unrated", false);
        Self {
            horizon: env_u("MELEE_LOOKAHEAD_H", 18, 4, MAX_HORIZON_FRAMES),
            top_k: env_u("MELEE_LOOKAHEAD_K", 3, 1, MAX_FUTURE_BRANCHES),
            update_every: env_u("MELEE_LOOKAHEAD_U", 4, 1, 16) as i32,
            unrated_opt_in,
        }
    }
}

#[inline]
pub fn lookahead_feature_enabled() -> bool {
    cfg!(feature = "private-lookahead")
}

pub fn is_unrated_args(args: &[String]) -> bool {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if (a == "--mm-mode" || a == "--slippi-mm-mode")
            && it.next().is_some_and(|v| v.eq_ignore_ascii_case("unranked"))
        {
            return true;
        }
        if a.eq_ignore_ascii_case("--mm-mode=unranked")
            || a.eq_ignore_ascii_case("--slippi-mm-mode=unranked")
        {
            return true;
        }
    }
    is_unrated_now()
}

pub fn is_unrated_now() -> bool {
    if std::env::var("MELEE_MM_MODE").is_ok_and(|v| v.trim().eq_ignore_ascii_case("unranked")) {
        return true;
    }
    if std::env::var("MELEE_SLIPPI_SET").is_ok_and(|v| v.trim_start().starts_with("1;")) {
        return true;
    }
    false
}

/// Determine whether live look-ahead is permitted in the current build & mode.
pub fn lookahead_allowed(args: &[String], unrated_opt_in: bool) -> (bool, Option<&'static str>) {
    if !cfg!(feature = "private-lookahead") {
        return (false, Some("disabled (requires --features private-lookahead)"));
    }
    if crate::evalbar::is_ranked(args) || crate::evalbar::is_ranked_now() {
        return (false, Some("disabled (never allowed in ranked)"));
    }
    if (is_unrated_args(args) || is_unrated_now()) && !unrated_opt_in {
        return (false, Some("disabled in unrated (MELEE_LOOKAHEAD_UNRATED=1 off by default)"));
    }
    (true, None)
}

#[repr(align(64))]
struct CachePadded<T>(T);

/// Lock-free single-producer single-consumer ring buffer for 68-byte `WorkerFrameMsg` records.
pub struct SpscRing<const N: usize = 128> {
    buf: Box<[UnsafeCell<WorkerFrameMsg>; N]>,
    head: CachePadded<AtomicUsize>,
    tail: CachePadded<AtomicUsize>,
    /// Set by a push that found the ring full (any producer: the client's `push_frame` or a rollback game holding the
    /// ring directly). The mirror has lost a frame; the client hides the overlay for the rest of the match.
    overflow: AtomicBool,
}

unsafe impl<const N: usize> Send for SpscRing<N> {}
unsafe impl<const N: usize> Sync for SpscRing<N> {}

impl<const N: usize> SpscRing<N> {
    pub fn new() -> Self {
        assert!(N.is_power_of_two());
        let v: Vec<UnsafeCell<WorkerFrameMsg>> = (0..N)
            .map(|_| UnsafeCell::new(WorkerFrameMsg::default()))
            .collect();
        let boxed: Box<[UnsafeCell<WorkerFrameMsg>; N]> = match v.into_boxed_slice().try_into() {
            Ok(b) => b,
            Err(_) => unreachable!(),
        };
        Self {
            buf: boxed,
            head: CachePadded(AtomicUsize::new(0)),
            tail: CachePadded(AtomicUsize::new(0)),
            overflow: AtomicBool::new(false),
        }
    }

    #[inline]
    pub fn try_push(&self, msg: WorkerFrameMsg) -> bool {
        let head = self.head.0.load(Ordering::Relaxed);
        let tail = self.tail.0.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= N {
            self.overflow.store(true, Ordering::Relaxed);
            return false;
        }
        let idx = head & (N - 1);
        // SAFETY: `head - tail < N` guarantees producer owns `idx`.
        unsafe { *self.buf[idx].get() = msg };
        self.head.0.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    #[inline]
    pub fn try_pop(&self) -> Option<WorkerFrameMsg> {
        let tail = self.tail.0.load(Ordering::Relaxed);
        let head = self.head.0.load(Ordering::Acquire);
        if tail == head {
            return None;
        }
        let idx = tail & (N - 1);
        // SAFETY: `tail != head` guarantees consumer owns `idx`.
        let msg = unsafe { *self.buf[idx].get() };
        self.tail.0.store(tail.wrapping_add(1), Ordering::Release);
        Some(msg)
    }
}

/// Wait-free 3-slot triple buffer for 13 KB `FutureThreatSnapshot`.
pub struct TripleBuf {
    slots: Box<[UnsafeCell<FutureThreatSnapshot>; 3]>,
    /// Bits `1..=2`: latest published slot (`0..=2`), bit `0`: dirty flag.
    state: AtomicU8,
}

unsafe impl Send for TripleBuf {}
unsafe impl Sync for TripleBuf {}

impl TripleBuf {
    pub fn new() -> Self {
        let v: Vec<UnsafeCell<FutureThreatSnapshot>> = (0..3)
            .map(|_| UnsafeCell::new(FutureThreatSnapshot::default()))
            .collect();
        let boxed: Box<[UnsafeCell<FutureThreatSnapshot>; 3]> = match v.into_boxed_slice().try_into() {
            Ok(b) => b,
            Err(_) => unreachable!(),
        };
        Self {
            slots: boxed,
            state: AtomicU8::new(0), // latest=0, dirty=0; producer starts back=1, consumer starts front=2
        }
    }

    #[inline]
    pub fn publish(&self, back: &mut u8, snap: &FutureThreatSnapshot) {
        let idx = (*back as usize).min(2);
        // SAFETY: producer exclusively owns `*back`.
        unsafe { *self.slots[idx].get() = *snap };
        let prev = self.state.swap(((*back) << 1) | 1, Ordering::AcqRel);
        *back = (prev >> 1) & 3;
    }

    #[inline]
    pub fn poll(&self, front: &mut u8) -> bool {
        if (self.state.load(Ordering::Acquire) & 1) == 0 {
            return false;
        }
        let prev = self.state.swap((*front) << 1, Ordering::AcqRel);
        *front = (prev >> 1) & 3;
        true
    }

    #[inline]
    pub fn current(&self, front: u8) -> &FutureThreatSnapshot {
        let idx = (front as usize).min(2);
        // SAFETY: consumer exclusively owns `front`.
        unsafe { &*self.slots[idx].get() }
    }
}

/// Boot configuration for launching `melee sim-worker` matching the live game.
#[derive(Clone, Debug)]
pub struct MatchBootSpec {
    pub iso: String,
    pub replay_slp: Option<String>,
    pub scenario: String,
    pub seed: u32,
    pub pre_draws: u32,
    pub codes_arg: Option<String>,
    pub sim_view: Option<u32>,
    pub local_port: u8,
    pub opp_port: u8,
    pub r_me: f32,
    pub r_opp: f32,
    /// Live follow mode (`sim-worker --follow ...`): the live boot's parameters; the worker then takes every tick.
    pub follow_args: Vec<String>,
}

impl MatchBootSpec {
    pub fn from_live_vs(
        iso: String,
        seed: u32,
        pre_draws: u32,
        local_port: u8,
        opp_port: u8,
    ) -> Option<Self> {
        let scenario = build_live_scenario_from_controller()?;
        let codes_arg = if melee_core::codes::word() != 0 {
            Some(melee_core::codes::encode(
                melee_core::codes::word(),
                melee_core::codes::lgl_limit(),
            ))
        } else {
            None
        };
        Some(Self {
            iso,
            replay_slp: None,
            scenario,
            seed,
            pre_draws,
            codes_arg,
            sim_view: melee_engine::view::sim_view(),
            local_port,
            opp_port,
            r_me: 1500.0,
            r_opp: 1500.0,
            follow_args: Vec::new(),
        })
    }
}

/// Reconstruct a `Scenario::parse` string from the live `gmvs_state::controller.start` and `player_slots`.
pub fn build_live_scenario_from_controller() -> Option<String> {
    unsafe {
        let ctrl = &*core::ptr::addr_of!(melee_runtime::tu::gmvs_state::controller);
        let r = &ctrl.start;
        let mut s = String::from("mode=vs;at=match;");
        let mut count = 0usize;
        for i in 0..4 {
            let p = melee_fighter::stale::player(i as i32);
            if p.pkind != melee_types::Gm_PKind_Human && p.pkind != melee_types::Gm_PKind_Cpu {
                s.push_str(&format!("p{}=none;", i + 1));
                continue;
            }
            count += 1;
            let role = if p.pkind == melee_types::Gm_PKind_Cpu {
                format!("cpu{}", p.cpu_level.clamp(1, 9))
            } else {
                "human".to_string()
            };
            let team = if r.is_teams != 0 {
                format!("/team{}", p.team)
            } else {
                String::new()
            };
            let shade = if p.sub_color != 0 {
                format!("/shade{}", p.sub_color)
            } else {
                String::new()
            };
            let stocks = if p.stocks > 0 {
                format!("/stocks{}", p.stocks)
            } else {
                String::new()
            };
            s.push_str(&format!(
                "p{}=ck:{}/{role}/c{}{shade}{team}{stocks};",
                i + 1,
                p.ckind as i32,
                p.costume_id
            ));
        }
        if count < 2 {
            return None;
        }
        let match_tok = if r.is_stock() != 0 { "stock" } else { "time" };
        let items_tok = if r.item_freq < 0 {
            "off".to_string()
        } else {
            r.item_freq.to_string()
        };
        let time_tok = if r.time_limit > 0 {
            format!("seconds={}", r.time_limit)
        } else {
            "minutes=0".to_string()
        };
        s.push_str(&format!(
            "stage=ext:{};match={match_tok};{time_tok};items={items_tok};teams={};teamattack={};pause={}",
            r.stkind,
            r.is_teams,
            r.friendly_fire(),
            if r.disable_pausing() != 0 { 0 } else { 1 }
        ));
        Some(s)
    }
}

/// Invert one step of Melee's LCG (`s' = s * 214013 + 2531011`).
#[inline]
pub fn invert_hsd_rand(seed_after: u32) -> u32 {
    seed_after.wrapping_sub(2_531_011).wrapping_mul(0xB9B3_3155)
}

#[inline]
pub fn current_logic_seed() -> u32 {
    let st = melee_runtime::tu::random::global::state();
    unsafe { *melee_runtime::tu::random::HSD_RandCurrentSeed(st) }
}

/// Game-thread handle to the warm shadow `melee sim-worker` child process.
#[cfg(feature = "private-lookahead")]
pub struct LookaheadClient {
    ring: std::sync::Arc<SpscRing<128>>,
    triple: std::sync::Arc<TripleBuf>,
    front_idx: u8,
    stop: std::sync::Arc<AtomicBool>,
    alive: std::sync::Arc<AtomicBool>,
    child_pid: u32,
    child: std::sync::Arc<std::sync::Mutex<std::process::Child>>,
    writer_thread: Option<std::thread::JoinHandle<()>>,
    reader_thread: Option<std::thread::JoinHandle<()>>,
    stderr_thread: Option<std::thread::JoinHandle<()>>,
    pub pushed_frames: u64,
    pub dropped_frames: u64,
    pub push_ns_total: u64,
    pub push_ns_max: u64,
    pub snapshots_seen: u64,
    last_seq: u64,
    /// A frame was dropped (ring full: the worker fell behind), so its mirror can no longer match the live match.
    /// The overlay goes away for the rest of the match; nothing waits and nothing restarts mid-fight.
    desynced: bool,
}

#[cfg(feature = "private-lookahead")]
impl LookaheadClient {
    pub fn start(spec: &MatchBootSpec, params: LookaheadParams) -> Result<Self, String> {
        if crate::evalbar::is_ranked_now() {
            return Err("refused in ranked".into());
        }
        if is_unrated_now() && !params.unrated_opt_in {
            return Err("refused in unrated".into());
        }
        let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("sim-worker")
            .arg("--iso")
            .arg(&spec.iso)
            .arg("--seed")
            .arg(spec.seed.to_string())
            .arg("--pre-draws")
            .arg(spec.pre_draws.to_string())
            .arg("--local-port")
            .arg(spec.local_port.to_string())
            .arg("--opp-port")
            .arg(spec.opp_port.to_string())
            .arg("--r-me")
            .arg(format!("{:.1}", spec.r_me))
            .arg("--r-opp")
            .arg(format!("{:.1}", spec.r_opp))
            .arg("--H")
            .arg(params.horizon.to_string())
            .arg("--K")
            .arg(params.top_k.to_string())
            .arg("--U")
            .arg(params.update_every.to_string());

        if let Some(ref slp) = spec.replay_slp {
            cmd.arg("--slp").arg(slp);
        } else if !spec.follow_args.is_empty() {
            cmd.args(&spec.follow_args);
        } else {
            cmd.arg("--scenario").arg(&spec.scenario);
        }
        if let Some(v) = spec.sim_view {
            cmd.arg("--sim-view")
                .arg(melee_engine::view::encode_sim_view(v));
        }
        if let Some(ref c) = spec.codes_arg {
            cmd.arg("--codes-raw").arg(c);
        }

        let bmodel = crate::behavior_model::default_behavior_model_path();
        if bmodel.exists() {
            cmd.arg("--behavior-model").arg(&bmodel);
        } else {
            let fallback = std::path::Path::new(
                r"E:\Projects\Melee Workspace\_build\coach-v0\part4-m3\export\behavior.bin",
            );
            if fallback.exists() {
                cmd.arg("--behavior-model").arg(fallback);
            }
        }

        cmd.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .env("MELEE_ENGINE_HEADLESS", "1")
            .env("MELEE_WINDOW_HIDDEN", "1")
            .env("MELEE_WINDOW_UNFOCUSED", "1")
            .env("MELEE_INPUT", "n")
            .env("MELEE_PAD_IGNORE_ADAPTER", "1")
            .env("MELEE_VOLUME", "0")
            .env_remove("MELEE_LOOKAHEAD")
            .env_remove("MELEE_THREATZONES")
            .env_remove("MELEE_EVALBAR")
            .env_remove("MELEE_PROFILE")
            .env_remove("MELEE_PAD_SCRIPT")
            // the live process's own debug checks: the mirror is verified by its NHV1 hash against the live one
            // instead (hash_ok / hash_bad), and a check panic in it must not be mistaken for a game fault
            .env_remove("MELEE_SNAP_CHECK")
            .env_remove("MELEE_HASH_VERIFY")
            .env_remove("MELEE_ENGINE_DUMP")
            .env_remove("MELEE_LOOKAHEAD_KILL_AT");

        if melee_core::codes::slippi_codeset() != 0 {
            cmd.env(
                "MELEE_SLIPPI_CODES",
                if melee_core::codes::slippi_codeset() == 2 {
                    "online"
                } else {
                    "recording"
                },
            );
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }

        let mut child = cmd.spawn().map_err(|e| format!("spawn sim-worker: {e}"))?;
        let pid = child.id();
        let stdin = child.stdin.take().ok_or("sim-worker stdin missing")?;
        let stdout = child.stdout.take().ok_or("sim-worker stdout missing")?;
        let stderr = child.stderr.take();

        let ring = std::sync::Arc::new(SpscRing::<128>::new());
        let triple = std::sync::Arc::new(TripleBuf::new());
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let alive = std::sync::Arc::new(AtomicBool::new(true));
        let kill_at: Option<i32> = std::env::var("MELEE_LOOKAHEAD_KILL_AT")
            .ok()
            .and_then(|v| v.trim().parse().ok());

        let child_arc = std::sync::Arc::new(std::sync::Mutex::new(child));

        let writer_thread = {
            let ring = ring.clone();
            let stop = stop.clone();
            let alive = alive.clone();
            let child_arc = child_arc.clone();
            std::thread::Builder::new()
                .name("la-writer".into())
                .spawn(move || {
                    melee_engine::arena::mark_foreign_thread();
                    // never touch stdio off the game thread: a rollback load rewrites the statics std's stderr lock
                    // lives in (melee_engine::logq); lines are queued and the game thread prints them
                    melee_engine::logq::mark_worker();
                    let _s = melee_engine::arena::SysScope::enter();
                    use std::io::Write;
                    let mut w = std::io::BufWriter::with_capacity(8192, stdin);
                    loop {
                        let mut wrote = false;
                        while let Some(msg) = ring.try_pop() {
                            if kill_at.is_some_and(|k| msg.frame >= k) {
                                melee_engine::logq::line(format!("lookahead: test hook MELEE_LOOKAHEAD_KILL_AT={} killing sim-worker pid={}", msg.frame, pid));
                                if let Ok(mut ch) = child_arc.lock() {
                                    let _ = ch.kill();
                                }
                                alive.store(false, Ordering::Release);
                                return;
                            }
                            let bytes = unsafe {
                                core::slice::from_raw_parts(
                                    (&msg as *const WorkerFrameMsg) as *const u8,
                                    core::mem::size_of::<WorkerFrameMsg>(),
                                )
                            };
                            if w.write_all(bytes).is_err() {
                                alive.store(false, Ordering::Release);
                                return;
                            }
                            wrote = true;
                            if (msg.flags & MSG_END_MATCH) != 0 {
                                let _ = w.flush();
                                return;
                            }
                        }
                        if wrote {
                            if w.flush().is_err() {
                                alive.store(false, Ordering::Release);
                                return;
                            }
                        }
                        if stop.load(Ordering::Acquire) {
                            let _ = w.flush();
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                })
                .ok()
        };

        let reader_thread = {
            let triple = triple.clone();
            let alive = alive.clone();
            std::thread::Builder::new()
                .name("la-reader".into())
                .spawn(move || {
                    melee_engine::arena::mark_foreign_thread();
                    melee_engine::logq::mark_worker();
                    let _s = melee_engine::arena::SysScope::enter();
                    use std::io::Read;
                    let mut r = std::io::BufReader::new(stdout);
                    let mut back = 1u8;
                    let snap_size = core::mem::size_of::<FutureThreatSnapshot>();
                    let mut raw = vec![0u8; snap_size];
                    loop {
                        let mut hdr = [0u8; 8];
                        if r.read_exact(&mut hdr).is_err() {
                            // Worker exited or died: clear snapshot immediately so overlay disappears cleanly.
                            alive.store(false, Ordering::Release);
                            let empty = FutureThreatSnapshot::default();
                            triple.publish(&mut back, &empty);
                            return;
                        }
                        if &hdr[0..4] != b"LA03" {
                            alive.store(false, Ordering::Release);
                            return;
                        }
                        let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
                        if len != snap_size {
                            alive.store(false, Ordering::Release);
                            return;
                        }
                        if r.read_exact(&mut raw).is_err() {
                            alive.store(false, Ordering::Release);
                            let empty = FutureThreatSnapshot::default();
                            triple.publish(&mut back, &empty);
                            return;
                        }
                        let mut snap = FutureThreatSnapshot::default();
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                raw.as_ptr(),
                                (&mut snap as *mut FutureThreatSnapshot) as *mut u8,
                                snap_size,
                            );
                        }
                        triple.publish(&mut back, &snap);
                    }
                })
                .ok()
        };

        let stderr_thread = stderr.and_then(|err| {
            std::thread::Builder::new()
                .name("la-stderr".into())
                .spawn(move || {
                    melee_engine::arena::mark_foreign_thread();
                    melee_engine::logq::mark_worker();
                    let _s = melee_engine::arena::SysScope::enter();
                    use std::io::BufRead;
                    let r = std::io::BufReader::new(err);
                    for line in r.lines().map_while(Result::ok) {
                        // the worker's engine chatter is dropped; its own lines (ready, mem, summary, mismatches) kept
                        if line.starts_with("sim-worker") || line.starts_with("la-diag") || line.starts_with("NHD") || line.contains("panicked") || line.starts_with("melee: crash") {
                            melee_engine::logq::line(format!("[sim-worker:{pid}] {line}"));
                        }
                    }
                })
                .ok()
        });

        eprintln!(
            "lookahead: started sim-worker pid={pid} H={} K={} U={} mode={}",
            params.horizon,
            params.top_k,
            params.update_every,
            if spec.replay_slp.is_some() { "replay" } else { "live" }
        );

        Ok(Self {
            ring,
            triple,
            front_idx: 2,
            stop,
            alive,
            child_pid: pid,
            child: child_arc,
            writer_thread,
            reader_thread,
            stderr_thread,
            pushed_frames: 0,
            dropped_frames: 0,
            push_ns_total: 0,
            push_ns_max: 0,
            snapshots_seen: 0,
            last_seq: 0,
            desynced: false,
        })
    }

    #[inline]
    pub fn ring_arc(&self) -> std::sync::Arc<SpscRing<128>> {
        self.ring.clone()
    }

    #[inline]
    pub fn is_worker_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    /// Game-thread non-blocking frame push (zero alloc, < 1 us).
    #[inline]
    pub fn push_frame(&mut self, msg: WorkerFrameMsg) {
        if self.desynced || !self.alive.load(Ordering::Relaxed) {
            return;
        }
        let t0 = std::time::Instant::now();
        if self.ring.try_push(msg) {
            self.pushed_frames += 1;
        } else {
            // a lost frame desyncs the mirror for good: stop feeding it and hide the overlay (no blocking, no retry)
            self.dropped_frames += 1;
            self.desynced = true;
        }
        let ns = t0.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        self.push_ns_total = self.push_ns_total.saturating_add(ns);
        if ns > self.push_ns_max {
            self.push_ns_max = ns;
        }
    }

    /// Game-thread wait-free triple-buffer poll (zero alloc). Returns `None` if worker died or no valid snapshot yet.
    #[inline]
    pub fn poll_snapshot(&mut self) -> Option<&FutureThreatSnapshot> {
        if self.triple.poll(&mut self.front_idx) {
            let s = self.triple.current(self.front_idx);
            if s.seq > self.last_seq && s.branch_len > 0 {
                self.last_seq = s.seq;
                self.snapshots_seen += 1;
            }
        }
        if self.ring.overflow.load(Ordering::Relaxed) {
            self.desynced = true;
        }
        if self.desynced || !self.alive.load(Ordering::Acquire) {
            return None;
        }
        let s = self.triple.current(self.front_idx);
        if s.seq > 0 && s.branch_len > 0 {
            Some(s)
        } else {
            None
        }
    }

    /// End the worker and wait for it (at most ~0.4 s, then it is killed): harness paths and process exit, where the
    /// summary lines are wanted. A match ending in the game uses [`Self::shutdown_detached`].
    pub fn shutdown(&mut self) {
        if let Some(r) = self.begin_shutdown() {
            r();
        }
        melee_engine::logq::drain();
    }

    /// End the worker without waiting on the game thread: the joins and the child's exit happen on a reaper thread
    /// (a match-to-results transition must not take the 0.1-0.4 s a wait can).
    pub fn shutdown_detached(&mut self) {
        if let Some(r) = self.begin_shutdown() {
            let _ = std::thread::Builder::new().name("la-reaper".into()).spawn(move || {
                melee_engine::arena::mark_foreign_thread();
                melee_engine::logq::mark_worker();
                let _s = melee_engine::arena::SysScope::enter();
                r();
            });
        }
    }

    fn begin_shutdown(&mut self) -> Option<impl FnOnce() + Send + 'static> {
        if self.stop.swap(true, Ordering::AcqRel) {
            return None;
        }
        let _ = self.ring.try_push(WorkerFrameMsg {
            flags: MSG_END_MATCH,
            ..Default::default()
        });
        let writer = self.writer_thread.take();
        let reader = self.reader_thread.take();
        let stderr = self.stderr_thread.take();
        let child = self.child.clone();
        Some(move || {
            if let Some(h) = writer {
                let _ = h.join();
            }
            if let Ok(mut ch) = child.lock() {
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(400);
                loop {
                    match ch.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) if std::time::Instant::now() < deadline => {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        _ => {
                            let _ = ch.kill();
                            let _ = ch.wait();
                            break;
                        }
                    }
                }
            }
            if let Some(h) = reader {
                let _ = h.join();
            }
            if let Some(h) = stderr {
                let _ = h.join();
            }
        })
    }
}

#[cfg(feature = "private-lookahead")]
impl Drop for LookaheadClient {
    fn drop(&mut self) {
        self.shutdown();
        let avg_ns = if self.pushed_frames > 0 {
            self.push_ns_total as f64 / self.pushed_frames as f64
        } else {
            0.0
        };
        eprintln!(
            "lookahead: client pid={} pushed={} dropped={} snapshots={} push_avg={:.0}ns push_max={}ns alive={} desynced={}",
            self.child_pid,
            self.pushed_frames,
            self.dropped_frames,
            self.snapshots_seen,
            avg_ns,
            self.push_ns_max,
            self.is_worker_alive(),
            self.desynced || self.ring.overflow.load(Ordering::Relaxed)
        );
    }
}

/// Run the opponent top-K x H look-ahead rollout from the current live `Engine` + `Base` state.
/// Restores the engine cleanly via `SimSession` before returning.
#[cfg(feature = "private-lookahead")]
pub fn compute_future_snapshot(
    engine: &mut melee_engine::Engine,
    base: &melee_engine::snapshot::Base,
    bmodel: &crate::behavior_model::BehaviorModel,
    hist: &crate::behavior_model::DecisionHistoryTracker,
    match_frame: i32,
    raw_stage: i32,
    local_port: usize,
    opp_port: usize,
    r_opp: f32,
    r_me: f32,
    last_local_pad: melee_types::PADStatus,
    errs: [i8; 4],
    replay_mode: bool,
    horizon: usize,
    top_k: usize,
    seq: u64,
    cps: f64,
) -> Option<(FutureThreatSnapshot, f64, f64)> {
    use crate::behavior_model::{BehaviorQuery, FighterInput};
    use crate::sim_macros::{self, ActionMacro, Spacing, TechDir};
    use melee_engine::sim::{self, InputScript, Sim, SimHitbox, SimSession, SimView};

    let opp = sim::read_fighter(opp_port)?;
    let me = sim::read_fighter(local_port)?;
    if opp.stocks <= 0 || opp.action <= 13 || (223..=246).contains(&opp.action) {
        return None;
    }

    let t0 = crate::frametime::mark();
    let lag_est = bmodel.lag_dur_lut
        [(opp.char_id.clamp(0, 38) as usize) * 1024 + (opp.action.clamp(0, 1023) as usize)];
    let lag_rem = (lag_est - opp.sframe).max(0.0);
    let opp_actionable = sim_macros::actionable(opp)
        || sim_macros::is_ledge_action(opp.action)
        || sim_macros::is_tumble_or_knockdown(opp);
    let committed = !opp_actionable && (lag_rem > 10.0 || opp.hitstun > 10.0);

    let mut chosen: Vec<(i32, f32)> = Vec::with_capacity(MAX_FUTURE_BRANCHES);
    if committed {
        let cur_act = bmodel.act_v2_of(opp.char_id, opp.action) as i32;
        chosen.push((cur_act, 1.0));
    } else {
        let q = BehaviorQuery {
            frame: match_frame,
            raw_stage,
            r_self: r_opp,
            r_opp: r_me,
            me: FighterInput::from(opp),
            opp: FighterInput::from(me),
            hist: hist.history_at(match_frame),
        };
        if let Some((_, probs)) = bmodel.eval_maia(&q) {
            chosen = sim_macros::top_k_legal_actions(&probs, opp, raw_stage, top_k, 0.08);
            chosen.retain(|&(a, _)| a != 26 && a != 36 && a != 37);
        }
        if chosen.is_empty() {
            chosen.push((0, 1.0));
        } else {
            let sum: f32 = chosen.iter().map(|x| x.1).sum();
            if sum > 0.0 {
                for x in &mut chosen {
                    x.1 /= sum;
                }
            }
        }
    }

    let mut snap = FutureThreatSnapshot {
        seq,
        origin_frame: match_frame,
        opp_port: opp_port as u8,
        horizon: horizon.min(MAX_HORIZON_FRAMES) as u8,
        branch_len: chosen.len().min(MAX_FUTURE_BRANCHES) as u8,
        flags: if committed { 1 } else { 0 },
        worker_update_us: 0,
        _pad: 0,
        branches: [FutureBranch::default(); MAX_FUTURE_BRANCHES],
    };

    if replay_mode {
        crate::slpcheck::set_reseed_pre(false);
    }
    let mut session = SimSession::enter(engine, base, errs);
    if replay_mode {
        session.set_pre_tick(|_, mask| {
            crate::slpcheck::CPU_AI_PORTS.store(mask, Ordering::Relaxed);
            crate::slp_play::replay_frame();
        });
    }

    let h_steps = snap.horizon as u32;
    let mut stick_only = last_local_pad;
    stick_only.button &= !(sim_macros::B_A | sim_macros::B_B | sim_macros::B_Z | sim_macros::B_L | sim_macros::B_R);

    for (bi, &(act_id, weight)) in chosen.iter().take(MAX_FUTURE_BRANCHES).enumerate() {
        let mut branch = FutureBranch {
            act_id: act_id.clamp(0, 37) as u8,
            step_len: 0,
            _pad: [0; 2],
            weight,
            steps: [FutureStep::default(); MAX_HORIZON_FRAMES],
        };

        let mut sim = Sim::from_live(&mut session);
        let me_hold = stick_only;
        sim.set_input(
            local_port,
            InputScript::Driver(Box::new(move |rel, _| {
                if rel < 4 {
                    me_hold
                } else {
                    melee_types::PADStatus::zeroed()
                }
            })),
        );

        if committed {
            sim.set_input(opp_port, InputScript::Neutral);
        } else {
            let mut mac = ActionMacro::new(
                act_id,
                Some(opp),
                Some(me),
                raw_stage,
                Spacing::In,
                TechDir::InPlace,
            );
            let mut started_at: Option<u32> = if opp_actionable { Some(0) } else { None };
            sim.set_input(
                opp_port,
                InputScript::Driver(Box::new(move |rel, v: &SimView| {
                    let of = v.fighters[opp_port];
                    let mf = v.fighters[local_port];
                    if started_at.is_none() {
                        if of.is_some_and(|f| {
                            sim_macros::actionable(f)
                                || sim_macros::is_ledge_action(f.action)
                                || sim_macros::is_tumble_or_knockdown(f)
                        }) {
                            started_at = Some(rel);
                        } else {
                            return melee_types::PADStatus::zeroed();
                        }
                    }
                    let m_rel = rel.saturating_sub(started_at.unwrap_or(0));
                    if mac.is_finished(m_rel, of) {
                        melee_types::PADStatus::zeroed()
                    } else {
                        mac.pad(m_rel, of, mf)
                    }
                })),
            );
        }

        let show_body = matches!(act_id, 1 | 2 | 5 | 7 | 27..=32);
        sim.step_with(h_steps, |rel, v| {
            let idx = (rel as usize).saturating_sub(1);
            if idx >= MAX_HORIZON_FRAMES {
                return false;
            }
            let mut step = FutureStep::default();
            if let Some(of) = v.fighters[opp_port] {
                step.opp_x = of.x;
                step.opp_y = of.y;
                let mut hbs = [SimHitbox::default(); 4];
                let nh = sim::read_hitboxes(opp_port, &mut hbs);
                for h in &hbs[..nh.min(MAX_CAPS_PER_STEP)] {
                    let mut flags = 0u8;
                    if h.swept {
                        flags |= FUTURE_CAP_SWEPT;
                    }
                    if h.is_grab {
                        flags |= FUTURE_CAP_GRAB;
                    }
                    step.caps[step.cap_len as usize] = FutureCap {
                        x0: h.x0,
                        y0: h.y0,
                        x1: h.x1,
                        y1: h.y1,
                        radius: h.radius,
                        flags,
                        _pad: [0; 3],
                    };
                    step.cap_len += 1;
                }
                if step.cap_len == 0 && show_body {
                    step.caps[0] = FutureCap {
                        x0: of.x,
                        y0: of.y + 8.0,
                        x1: of.x,
                        y1: of.y + 8.0,
                        radius: 4.5,
                        flags: FUTURE_CAP_BODY,
                        _pad: [0; 3],
                    };
                    step.cap_len = 1;
                }
            }
            branch.steps[idx] = step;
            branch.step_len = (idx + 1) as u8;
            true
        });

        snap.branches[bi] = branch;
    }

    drop(session);
    let t1 = crate::frametime::mark();
    let (wall_ms, cpu_ms) = crate::frametime::elapsed_ms(t0, t1, cps);
    snap.worker_update_us = (wall_ms * 1000.0).round().clamp(0.0, u32::MAX as f64) as u32;
    Some((snap, wall_ms, cpu_ms))
}

#[cfg(not(feature = "private-lookahead"))]
pub fn sim_worker_main(_args: &[String]) -> ExitCode {
    eprintln!("melee sim-worker: requires a build with --features private-lookahead");
    ExitCode::from(2)
}

/// A published snapshot waiting for the replay to reach the future it predicted.
#[cfg(feature = "private-lookahead")]
struct Pending {
    origin: i32,
    start_action: i32,
    decided: bool,
    snap: FutureThreatSnapshot,
}

/// Replay accuracy counters. Option: the opponent's next action change after the snapshot, as an ACT_GROUPS_V2
/// class, against the top branch / any of the top 3. Zone: each real active hitbox frame in the horizon, inside the
/// top branch's / any branch's predicted capsules at the same future frame (centre within the sum of radii).
#[cfg(feature = "private-lookahead")]
#[derive(Default)]
struct Accuracy {
    decisions: u64,
    opt_top1: u64,
    opt_top3: u64,
    hit_frames: u64,
    zone_top1: u64,
    zone_top3: u64,
    /// per predicted top class: (count, top-1 hits)
    by_class: Vec<(u64, u64)>,
}

#[cfg(feature = "private-lookahead")]
impl Accuracy {
    fn score_frame(
        &mut self,
        pending: &mut std::collections::VecDeque<Pending>,
        frame: i32,
        opp_port: usize,
        bmodel: &crate::behavior_model::BehaviorModel,
    ) {
        let Some(of) = melee_engine::sim::read_fighter(opp_port) else { return };
        let mut hbs = [melee_engine::sim::SimHitbox::default(); 4];
        let nh = melee_engine::sim::read_hitboxes(opp_port, &mut hbs);
        for p in pending.iter_mut() {
            let step = frame - p.origin;
            if step < 1 || step > p.snap.horizon as i32 {
                continue;
            }
            let nb = (p.snap.branch_len as usize).min(MAX_FUTURE_BRANCHES);
            if !p.decided && of.action != p.start_action {
                p.decided = true;
                let cls = bmodel.act_v2_of(of.char_id, of.action);
                let top = p.snap.branches[0].act_id;
                self.decisions += 1;
                let c = &mut self.by_class[(top as usize).min(37)];
                c.0 += 1;
                if cls == top {
                    self.opt_top1 += 1;
                    c.1 += 1;
                }
                if p.snap.branches[..nb].iter().any(|b| b.act_id == cls) {
                    self.opt_top3 += 1;
                }
            }
            let idx = (step - 1) as usize;
            for h in &hbs[..nh] {
                let (hx, hy) = ((h.x0 + h.x1) * 0.5, (h.y0 + h.y1) * 0.5);
                let inside = |b: &FutureBranch| {
                    if idx >= b.step_len as usize {
                        return false;
                    }
                    let st = &b.steps[idx];
                    st.caps[..(st.cap_len as usize).min(MAX_CAPS_PER_STEP)].iter().any(|c| {
                        seg_dist(hx, hy, c.x0, c.y0, c.x1, c.y1) <= c.radius + h.radius
                    })
                };
                self.hit_frames += 1;
                if nb > 0 && inside(&p.snap.branches[0]) {
                    self.zone_top1 += 1;
                }
                if p.snap.branches[..nb].iter().any(|b| inside(b)) {
                    self.zone_top3 += 1;
                }
            }
        }
        while pending.front().is_some_and(|p| frame - p.origin > p.snap.horizon as i32) {
            pending.pop_front();
        }
    }

    fn report(&self) {
        let pct = |a: u64, b: u64| if b > 0 { 100.0 * a as f64 / b as f64 } else { 0.0 };
        eprintln!(
            "sim-worker accuracy: option decisions={} top1={:.1}% top3={:.1}% | zone hitbox-frames={} top1={:.1}% top3={:.1}%",
            self.decisions,
            pct(self.opt_top1, self.decisions),
            pct(self.opt_top3, self.decisions),
            self.hit_frames,
            pct(self.zone_top1, self.hit_frames),
            pct(self.zone_top3, self.hit_frames)
        );
        let mut by: Vec<(usize, u64, u64)> =
            self.by_class.iter().enumerate().filter(|x| x.1 .0 > 0).map(|(i, x)| (i, x.0, x.1)).collect();
        by.sort_by(|a, b| b.1.cmp(&a.1));
        let s: Vec<String> = by.iter().take(10).map(|(i, n, h)| format!("{i}:{n}/{:.0}%", pct(*h, *n))).collect();
        eprintln!("sim-worker accuracy by predicted class (class:n/top1): {}", s.join(" "));
    }
}

#[cfg(feature = "private-lookahead")]
fn seg_dist(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 1e-6 { (((px - x0) * dx + (py - y0) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let (qx, qy) = (x0 + t * dx - px, y0 + t * dy - py);
    (qx * qx + qy * qy).sqrt()
}

/// One snapshot record on the worker's stdout: "LA03", the byte length, the pointer-free snapshot.
#[cfg(feature = "private-lookahead")]
fn write_snapshot(w: &mut impl std::io::Write, snap: &FutureThreatSnapshot) -> std::io::Result<()> {
    let snap_size = core::mem::size_of::<FutureThreatSnapshot>();
    let mut hdr = [0u8; 8];
    hdr[0..4].copy_from_slice(b"LA03");
    hdr[4..8].copy_from_slice(&(snap_size as u32).to_le_bytes());
    // SAFETY: FutureThreatSnapshot is #[repr(C)], Copy and holds no pointers
    let bytes = unsafe { core::slice::from_raw_parts((snap as *const FutureThreatSnapshot) as *const u8, snap_size) };
    w.write_all(&hdr)?;
    w.write_all(bytes)?;
    w.flush()
}

/// Entry point for `melee sim-worker`: headless shadow mirror process at below-normal priority.
#[cfg(feature = "private-lookahead")]
pub fn sim_worker_main(args: &[String]) -> ExitCode {
    if crate::evalbar::is_ranked(args) || crate::evalbar::is_ranked_now() {
        eprintln!("sim-worker: refused in ranked");
        return ExitCode::from(2);
    }

    #[cfg(windows)]
    let prio_hex = {
        extern "system" {
            fn GetCurrentProcess() -> *mut core::ffi::c_void;
            fn SetPriorityClass(h: *mut core::ffi::c_void, cls: u32) -> i32;
            fn GetPriorityClass(h: *mut core::ffi::c_void) -> u32;
        }
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        unsafe {
            let p = GetCurrentProcess();
            SetPriorityClass(p, BELOW_NORMAL_PRIORITY_CLASS);
            GetPriorityClass(p)
        }
    };
    #[cfg(not(windows))]
    let prio_hex = 0u32;

    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let Ok(iso) = crate::iso_path(args) else {
        eprintln!("sim-worker: missing --iso / GW_ISO_VANILLA");
        return ExitCode::from(2);
    };

    let bmodel_path = get("--behavior-model")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(crate::behavior_model::default_behavior_model_path);
    let bmodel = match crate::behavior_model::BehaviorModel::load_from_file(&bmodel_path) {
        Ok(m) if m.has_maia() => m,
        Ok(_) => {
            eprintln!("sim-worker: {} missing maia_skill submodel", bmodel_path.display());
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("sim-worker: failed to load {}: {e}", bmodel_path.display());
            return ExitCode::FAILURE;
        }
    };

    let mut local_port: usize = get("--local-port").and_then(|v| v.parse().ok()).unwrap_or(0).min(3);
    let mut opp_port: usize = get("--opp-port").and_then(|v| v.parse().ok()).unwrap_or(1).min(3);
    let r_me: f32 = get("--r-me").and_then(|v| v.parse().ok()).unwrap_or(1500.0);
    let r_opp: f32 = get("--r-opp").and_then(|v| v.parse().ok()).unwrap_or(1500.0);
    let horizon: usize = get("--H").and_then(|v| v.parse().ok()).unwrap_or(18).clamp(4, MAX_HORIZON_FRAMES);
    let top_k: usize = get("--K").and_then(|v| v.parse().ok()).unwrap_or(3).clamp(1, MAX_FUTURE_BRANCHES);
    let update_every: i32 = get("--U").and_then(|v| v.parse().ok()).unwrap_or(4).clamp(1, 16);

    if let Some(sv) = get("--sim-view").and_then(|v| melee_engine::view::parse_sim_view(&v)) {
        melee_engine::view::set_sim_view(sv);
    }
    if let Some(raw_codes) = get("--codes-raw") {
        if let Some((w, lgl)) = melee_core::codes::decode(&raw_codes) {
            melee_core::codes::set(w, lgl);
        }
    }
    // --follow: the worker boots the way the live game booted (Engine::boot_modes with the same boot statics) and is
    // then stepped tick by tick from the live game's first tick, menus included, so it never reconstructs a match
    let follow = args.iter().any(|a| a == "--follow");
    if let Some(seed_s) = get("--seed").filter(|_| !follow) {
        unsafe { std::env::set_var("MELEE_TEST_SEED", seed_s) };
    }
    if let Some(pd_s) = get("--pre-draws").filter(|_| !follow) {
        unsafe { std::env::set_var("MELEE_ENGINE_PRE_DRAWS", pd_s) };
    }
    unsafe { std::env::set_var("MELEE_ENGINE_HEADLESS", "1") };

    if let Err(e) = crate::set_engine_mods(args) {
        eprintln!("sim-worker: mods: {e}");
        return ExitCode::FAILURE;
    }

    let slp_path = get("--slp");
    let replay_mode = slp_path.is_some();
    let mut engine = if let Some(ref slp) = slp_path {
        let (pl, scn, seed) = match crate::slp_open(slp, None) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("sim-worker: slp_open {slp}: {e}");
                return ExitCode::FAILURE;
            }
        };
        if get("--seed").is_none() {
            unsafe { std::env::set_var("MELEE_TEST_SEED", seed.to_string()) };
        }
        crate::replay_modes_active(pl.slippi_version());
        let booted = crate::engine_disc(&iso).and_then(|disc| {
            melee_engine::Engine::boot_vs(
                disc,
                64 << 20,
                melee_platform::PadSystem::headless(),
                scn,
            )
        });
        crate::install_replay(pl);
        match booted {
            Ok(e) => e,
            Err(e) => {
                eprintln!("sim-worker: boot_vs replay: {e}");
                return ExitCode::FAILURE;
            }
        }
    } else if follow {
        match follow_boot(&iso, &get) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("sim-worker: follow boot: {e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        let scn_str = get("--scenario").unwrap_or_else(|| {
            "p1=falcon/human;p2=fox/human;p3=none;p4=none;stage=fd;match=time;minutes=0;items=off".into()
        });
        let scn = match melee_engine::scenario::Scenario::parse(&format!("mode=vs;at=match;{scn_str}")) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("sim-worker: scenario parse: {e}");
                return ExitCode::FAILURE;
            }
        };
        match crate::engine_disc(&iso).and_then(|disc| {
            melee_engine::Engine::boot_vs(
                disc,
                64 << 20,
                melee_platform::PadSystem::headless(),
                scn,
            )
        }) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("sim-worker: boot_vs: {e}");
                return ExitCode::FAILURE;
            }
        }
    };

    if std::env::var_os("MELEE_NO_RECLAIM").is_none() {
        melee_engine::archive::set_reclaim(true);
    }

    let cps = crate::frametime::calibrate_cps();
    // follow mode: the snapshot base is taken once the match scene is up (its first frame re-creates the host heap
    // block, which a base must not straddle: retail_flow's ARM_FRAMES) and dropped when the scene ends
    let mut base = (!follow).then(melee_engine::snapshot::Base::capture);
    let read_errs = || -> [i8; 4] {
        core::array::from_fn(|p| if melee_engine::sim::read_fighter(p).is_some() { 0 } else { -1 })
    };
    let mut errs: [i8; 4] = read_errs();
    let mut raw_stage = crate::evalbar::capture_live_frame().map_or(31, |x| x.0.stage);

    eprintln!(
        "sim-worker ready: prio={prio_hex:#x} H={horizon} K={top_k} U={update_every} replay={replay_mode} follow={follow} ports=({local_port},{opp_port}) stage={raw_stage}"
    );

    // Spawn a dedicated stdin reader thread so the worker always drains to the newest queued frame.
    let q_pair = std::sync::Arc::new((
        std::sync::Mutex::new((std::collections::VecDeque::<WorkerFrameMsg>::with_capacity(64), false)),
        std::sync::Condvar::new(),
    ));
    // `--accuracy` (replays only): no game feeds this worker; it clocks the replay itself, as fast as it can, and
    // prints the accuracy report instead of publishing snapshots (`melee sim-worker --slp F --accuracy`)
    let accuracy_only = replay_mode && args.iter().any(|a| a == "--accuracy");
    let _clock_thread = accuracy_only.then(|| {
        let q_pair = q_pair.clone();
        std::thread::Builder::new()
            .name("worker-clock".into())
            .spawn(move || {
                melee_engine::arena::mark_foreign_thread();
                let _s = melee_engine::arena::SysScope::enter();
                let (lock, cv) = &*q_pair;
                for f in 0..200_000i32 {
                    let mut g = lock.lock().unwrap();
                    while g.0.len() >= 8 && !g.1 {
                        g = cv.wait(g).unwrap();
                    }
                    if g.1 {
                        return;
                    }
                    g.0.push_back(WorkerFrameMsg { frame: f, rollback_to: -1, flags: MSG_REPLAY_HOOK, ..Default::default() });
                    cv.notify_all();
                }
            })
            .ok()
    });
    let _stdin_thread = (!accuracy_only).then(|| {
        let q_pair = q_pair.clone();
        std::thread::Builder::new()
            .name("worker-stdin".into())
            .spawn(move || {
                melee_engine::arena::mark_foreign_thread();
                let _s = melee_engine::arena::SysScope::enter();
                use std::io::Read;
                let mut stdin = std::io::stdin().lock();
                let mut buf = [0u8; core::mem::size_of::<WorkerFrameMsg>()];
                loop {
                    if stdin.read_exact(&mut buf).is_err() {
                        let (lock, cv) = &*q_pair;
                        if let Ok(mut g) = lock.lock() {
                            g.1 = true;
                        }
                        cv.notify_one();
                        return;
                    }
                    let mut msg = WorkerFrameMsg::default();
                    unsafe {
                        core::ptr::copy_nonoverlapping(
                            buf.as_ptr(),
                            (&mut msg as *mut WorkerFrameMsg) as *mut u8,
                            buf.len(),
                        );
                    }
                    let end = (msg.flags & MSG_END_MATCH) != 0;
                    let (lock, cv) = &*q_pair;
                    if let Ok(mut g) = lock.lock() {
                        g.0.push_back(msg);
                    }
                    cv.notify_one();
                    if end {
                        return;
                    }
                }
            })
            .ok()
    });

    const RING_SLOTS: usize = 16;
    let mut ring: Vec<Option<(i32, melee_engine::snapshot::SnapRef, u32, bool, [crate::behavior_model::DecisionHistoryTracker; 2])>> =
        vec![None; RING_SLOTS];
    let mut trackers = [crate::behavior_model::DecisionHistoryTracker::default(); 2];
    let mut stdout = std::io::BufWriter::new(std::io::stdout().lock());
    let mut last_pads = [melee_types::PADStatus::zeroed(); 4];
    let mut cur_frame = i32::MIN;
    let mut last_eval_frame = i32::MIN / 2;
    let mut seq = 0u64;
    let mut frames_stepped = 0u64;
    let mut rollbacks_synced = 0u64;
    let mut hash_ok = 0u64;
    let mut hash_bad = 0u64;
    // the mirror's last checked frame matched the live hash; while it does not, no zones are published (an empty
    // snapshot goes out once so the overlay clears) until a rollback correction brings it back in line
    let mut in_sync = true;
    let mut cleared = false;
    // replay accuracy (lookahead-m3-brief task 6; replays only, where the real future is known): each published
    // snapshot is scored over its horizon against what the opponent then really did
    let mut acc = Accuracy { by_class: vec![(0, 0); 38], ..Default::default() };
    let mut pending: std::collections::VecDeque<Pending> = std::collections::VecDeque::with_capacity(8);
    let mut wall_samples: Vec<f64> = Vec::with_capacity(4096);
    let mut cpu_samples: Vec<f64> = Vec::with_capacity(4096);

    let log_mem = |tag: &str| {
        let (rss, peak, arena_b, live_arc, ret_arc, cost_arc) = melee_engine::sim::mem_stats();
        eprintln!(
            "sim-worker mem [{tag}]: rss={:.1}MB peak={:.1}MB arena={:.1}MB archives=({live_arc} live, {ret_arc} retired, {:.1}MB) misuse={}",
            rss as f64 / (1024.0 * 1024.0),
            peak as f64 / (1024.0 * 1024.0),
            arena_b as f64 / (1024.0 * 1024.0),
            cost_arc as f64 / (1024.0 * 1024.0),
            melee_engine::arena::misuse_count(),
        );
    };
    log_mem("boot");

    let mut batch: Vec<WorkerFrameMsg> = Vec::with_capacity(32);
    'outer: loop {
        batch.clear();
        {
            let (lock, cv) = &*q_pair;
            let mut g = lock.lock().unwrap();
            while g.0.is_empty() && !g.1 {
                g = cv.wait(g).unwrap();
            }
            while let Some(m) = g.0.pop_front() {
                batch.push(m);
            }
            cv.notify_all();
            if batch.is_empty() && g.1 {
                break 'outer;
            }
        }

        for msg in &batch {
            if (msg.flags & MSG_END_MATCH) != 0 {
                break 'outer;
            }
            if (msg.flags & MSG_PORTS_SET) != 0 {
                opp_port = ((msg.flags >> 8) & 3) as usize;
                local_port = ((msg.flags >> 12) & 3) as usize;
            }
            let target_rb = if msg.rollback_to >= 0 {
                Some(msg.rollback_to)
            } else if cur_frame != i32::MIN && msg.frame <= cur_frame {
                Some(msg.frame)
            } else {
                None
            };
            if let (Some(rb_f), Some(base)) = (target_rb.filter(|_| !follow), base.as_ref()) {
                if let Some(slot) = ring[(rb_f.rem_euclid(RING_SLOTS as i32)) as usize].as_ref().filter(|x| x.0 == rb_f) {
                    base.load(&slot.1);
                    engine.frames = slot.2;
                    engine.ended = slot.3;
                    trackers = slot.4;
                    rollbacks_synced += 1;
                } else if rollbacks_synced == 0 {
                    eprintln!("sim-worker: rollback frame {rb_f} not in 16-slot ring (cur={cur_frame})");
                }
            }

            if let (false, false, Some(base)) = (replay_mode, follow, base.as_ref()) {
                let slot_idx = (msg.frame.rem_euclid(RING_SLOTS as i32)) as usize;
                ring[slot_idx] = Some((msg.frame, base.save(), engine.frames, engine.ended, trackers));
            }

            if (msg.flags & MSG_HAS_SEED) != 0 {
                melee_runtime::tu::random::global::state().set_logic_seed(msg.rng_seed);
            }

            if replay_mode || (msg.flags & MSG_REPLAY_HOOK) != 0 {
                crate::slp_play::replay_frame();
            } else {
                for i in 0..4 {
                    last_pads[i] = msg.pads[i].to_pad();
                }
                engine.set_pads(Some(last_pads));
            }

            let alive = if follow {
                let mode_before = engine.mode_scene().0;
                engine.tick_modes();
                // retail_flow's tick: the Envoy run disarms on the way back to the main menu
                let mode_now = engine.mode_scene().0;
                if mode_now == melee_types::GM_MENU as u8 && mode_before != melee_types::GM_MENU as u8 {
                    unsafe {
                        melee_modes::tu::envoy::ARMED = 0;
                        melee_modes::tu::envoy::LAB[0] = 0;
                        melee_modes::tu::envoy::LAB_TIME = [0; 2];
                    }
                }
                true
            } else {
                engine.tick()
            };
            frames_stepped += 1;
            if follow {
                let in_vs = !engine.ended && engine.mode_scene().1 == crate::play_net::SCENE_VS;
                if in_vs && base.is_none() && engine.frames >= 1 {
                    base = Some(melee_engine::snapshot::Base::capture());
                    errs = read_errs();
                    raw_stage = crate::evalbar::capture_live_frame().map_or(31, |x| x.0.stage);
                    trackers = [crate::behavior_model::DecisionHistoryTracker::default(); 2];
                    last_eval_frame = i32::MIN / 2;
                    eprintln!("sim-worker: follow: match scene up at tick {} (stage {raw_stage}), base captured", msg.frame);
                } else if !in_vs && base.is_some() {
                    base = None;
                    eprintln!("sim-worker: follow: match scene left at tick {}", msg.frame);
                }
            }
            cur_frame = msg.frame;
            if replay_mode && alive {
                acc.score_frame(&mut pending, cur_frame, opp_port, &bmodel);
            }

            if msg.frame < 8 && std::env::var_os("MELEE_LOOKAHEAD_DIAG").is_some() {
                eprintln!("la-diag worker f={} seed_in={:08X} flags={:#x} row={:08X?}", msg.frame, msg.rng_seed, msg.flags, engine.neutral_row());
            }
            if msg.nhv1_hash != 0 && alive {
                let got = engine.neutral_row()[0];
                if got == msg.nhv1_hash {
                    hash_ok += 1;
                    in_sync = true;
                } else {
                    hash_bad += 1;
                    in_sync = false;
                    if hash_bad <= 5 {
                        eprintln!(
                            "sim-worker: hash mismatch at frame {}: got {:08X}, live {:08X}",
                            msg.frame, got, msg.nhv1_hash
                        );
                    }
                }
            }

            if let (Some(lf), Some(of)) = (
                melee_engine::sim::read_fighter(local_port),
                melee_engine::sim::read_fighter(opp_port),
            ) {
                trackers[0].observe_step(
                    msg.frame,
                    raw_stage,
                    crate::behavior_model::FighterInput::from(lf),
                    crate::behavior_model::FighterInput::from(of),
                    &bmodel.act_v2_lut,
                );
                trackers[1].observe_step(
                    msg.frame,
                    raw_stage,
                    crate::behavior_model::FighterInput::from(of),
                    crate::behavior_model::FighterInput::from(lf),
                    &bmodel.act_v2_lut,
                );
            }

            if frames_stepped % 7200 == 0 {
                log_mem(&format!("f{frames_stepped}"));
            }

            if !follow && (!alive || engine.ended) {
                break 'outer;
            }
        }

        let match_frame = crate::evalbar::capture_live_frame().map_or(cur_frame, |x| x.0.frame);
        if !in_sync {
            if !cleared {
                cleared = true;
                seq += 1;
                let empty = FutureThreatSnapshot { seq, origin_frame: cur_frame, ..Default::default() };
                if !accuracy_only && write_snapshot(&mut stdout, &empty).is_err() {
                    break 'outer;
                }
            }
            continue;
        }
        let Some(base) = base.as_ref() else {
            // follow mode outside a match: nothing to look ahead at; the overlay is cleared once
            if !cleared {
                cleared = true;
                seq += 1;
                let empty = FutureThreatSnapshot { seq, origin_frame: cur_frame, ..Default::default() };
                if write_snapshot(&mut stdout, &empty).is_err() {
                    break 'outer;
                }
            }
            continue;
        };
        cleared = false;
        if cur_frame >= 0 && cur_frame >= last_eval_frame + update_every {
            last_eval_frame = cur_frame;
            seq += 1;
            if let Some((snap, wall_ms, cpu_ms)) = compute_future_snapshot(
                &mut engine,
                base,
                &bmodel,
                &trackers[1],
                match_frame,
                raw_stage,
                local_port,
                opp_port,
                r_opp,
                r_me,
                last_pads[local_port],
                errs,
                replay_mode,
                horizon,
                top_k,
                seq,
                cps,
            ) {
                if wall_samples.len() < 16_384 {
                    wall_samples.push(wall_ms);
                    cpu_samples.push(cpu_ms);
                }
                if replay_mode && snap.branch_len > 0 {
                    if let Some(of) = melee_engine::sim::read_fighter(opp_port) {
                        if pending.len() == pending.capacity() {
                            pending.pop_front();
                        }
                        pending.push_back(Pending { origin: cur_frame, start_action: of.action, decided: false, snap });
                    }
                }
                if !accuracy_only && write_snapshot(&mut stdout, &snap).is_err() {
                    break 'outer;
                }
            }
        }
    }

    {
        let (lock, cv) = &*q_pair;
        if let Ok(mut g) = lock.lock() {
            g.1 = true;
        }
        cv.notify_all();
    }
    log_mem("end");
    if replay_mode {
        acc.report();
    }
    let summarize = |v: &mut Vec<f64>| -> (f64, f64, f64, f64) {
        if v.is_empty() {
            return (0.0, 0.0, 0.0, 0.0);
        }
        v.sort_by(|a, b| a.total_cmp(b));
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        let q = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
        (mean, q(0.5), q(0.99), v[v.len() - 1])
    };
    let (wm, wp50, wp99, wmax) = summarize(&mut wall_samples);
    let (cm, cp50, cp99, cmax) = summarize(&mut cpu_samples);
    eprintln!(
        "sim-worker summary: stepped={frames_stepped} rb={rollbacks_synced} hash_ok={hash_ok} hash_bad={hash_bad} updates={} wall_ms(mean={wm:.2} p50={wp50:.2} p99={wp99:.2} max={wmax:.2}) cpu_ms(mean={cm:.2} p50={cp50:.2} p99={cp99:.2} max={cmax:.2})",
        seq
    );
    ExitCode::SUCCESS
}

/// `--follow`: boot as `retail_flow::boot` did in the live game (its boot statics and scenario come on the command line),
/// so the worker's engine starts as the live one did and is then stepped with every live tick's pads.
#[cfg(feature = "private-lookahead")]
fn follow_boot(iso: &str, get: &dyn Fn(&str) -> Option<String>) -> Result<melee_engine::Engine, String> {
    let num = |k: &str| get(k).and_then(|v| v.parse::<i64>().ok());
    let first = num("--first").ok_or("--first missing")? as u8;
    if let Some(hex) = get("--scn") {
        let bytes: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16))
            .collect::<Result<_, _>>()
            .map_err(|e| format!("--scn: {e}"))?;
        if bytes.len() != core::mem::size_of::<melee_engine::scenario::Scenario>() {
            return Err("--scn: size differs (another exe?)".into());
        }
        // the same exe as the live game (current_exe), so the plain-data struct's layout is the same
        let scn: melee_engine::scenario::Scenario =
            unsafe { core::ptr::read_unaligned(bytes.as_ptr() as *const melee_engine::scenario::Scenario) };
        melee_engine::scenario::install(scn);
    }
    unsafe {
        melee_engine::engine::RENDER = false;
        melee_engine::engine::PLAY_VIEW = true;
        melee_engine::engine::ENTRY_RUNS_FRAME = true;
        melee_engine::engine::SKIP_MEMCARD = num("--skip-memcard").unwrap_or(-1) as i32;
        melee_engine::engine::BOOT_GAME_MODE = num("--boot-game-mode").unwrap_or(-1) as i32;
        melee_engine::engine::CARD_ON = num("--card") == Some(1);
        melee_engine::engine::BOOT_SKIP_INTRO = num("--skip-intro") == Some(1);
    }
    if num("--audio-hooks") == Some(1) {
        crate::engine_audio::attach(false);
        unsafe { melee_modes::tu::ext_hook::AUDIO_ROUTE = Some(crate::engine_audio::route_by_name) };
    }
    let disc = crate::engine_disc(iso)?;
    let e = melee_engine::Engine::boot_modes(disc, 64 << 20, melee_platform::PadSystem::headless(), first)?;
    // retail_flow::apply_rules (the --stocks / --time-secs / --items presets)
    unsafe {
        let gr = melee_modes::tu::gmmain_lib::gmMainLib_GetGameRules();
        let gp = melee_modes::tu::gmmain_lib::gmMainLib_GetGamePrefs();
        if let Some(n) = num("--rules-stocks") {
            (*gr).mode = 1;
            (*gr).stock_count = n.clamp(1, 99) as u8;
        }
        if let Some(s) = num("--rules-time") {
            if num("--rules-stocks").is_none() {
                (*gr).mode = 0;
            }
            let minutes = ((s.max(1) + 59) / 60) as u8;
            (*gr).time_limit = minutes;
            (*gr).stock_time_limit = minutes;
        }
        if let Some(i) = num("--rules-items") {
            (*gp).item_freq = if i == 0 { 0xFF } else { (i - 1) as u8 };
        }
    }
    Ok(e)
}
