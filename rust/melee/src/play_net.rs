//! `melee play` netplay, replays and an in-play SyncTest (docs/rust-port/notes/net.md "netplay in melee play").
//!
//! * [`ModesGame`]: the retail mode loop's engine under the rollback session (`melee_net::session::RbGame`). The session
//!   governs the VS match scene only; the frame counter is the scene's (`Engine::frames`, 0 at the scene's start), so
//!   `frame()` is `FIRST - 1` when the match scene begins, as `gw_Replay_Frame` once the match is armed.
//! * [`Replay`]: the native replay format (`.mrpl`): the play options that set the boot up, then one record per engine
//!   tick from the boot on (the four pads the engine read, and the neutral hash after the tick when it was a match
//!   frame). A playback feeds the same pads to the same boot and compares every hash.
//! * [`NetDriver`]: one peer of a 2-player rollback match over UDP (`melee_net::app::room` direct connect, the same
//!   HELLO / ACCEPT / scene blob as `melee netplay` and the C build's gw_netplay.c), wired into the retail flow.
//!
//! Memory rule of a rollback run: a snapshot load rewrites the game arena, so nothing play keeps across ticks may live
//! there. The newest frame's draw list is copied to the system heap after each frame and the arena original freed inside
//! a `GameScope`; the arena trim and the GX decode thread are off (`prepare_rollback_run`).
use melee_engine::snapshot::{Base, SnapRef};
use melee_engine::Engine;
use melee_net::pad::RbInput;
use melee_net::session::{RbGame, FIRST, SLOTS};
use melee_types::PADStatus;
use std::cell::RefCell;

/// A hard checksum mismatch (`hard`: how many so far, this one included): the first 30 are logged, then a count every 60
/// frames. The first also dumps the state (per fighter position, percent, action state; stocks per slot) with both
/// checksums and the frame, and saves the match's live .slp (`slp_export`). Logging and saving only.
pub(crate) fn desync_report(tag: &str, fr: i32, lv: u32, rv: u32, hard: u64, cur: i32, stats: &melee_net::session::RbStats, bits: &dyn Fn() -> String) {
    crate::desynccap::on_compare(melee_core::slippi_online::Compare::Hard, tag, fr, lv, rv, cur, stats, bits);
    if hard <= 30 {
        log(&format!("netplay {tag}: DESYNC at online frame {fr}: local {lv:08x} remote {rv:08x}"));
    } else if fr % 60 == 0 {
        log(&format!("netplay {tag}: DESYNC count {hard} (latest at online frame {fr}: local {lv:08x} remote {rv:08x})"));
    }
    if hard == 1 {
        log(&format!("netplay {tag}: DESYNC state at online frame {fr} (session now at {cur}; local {lv:08x} remote {rv:08x}): {}", melee_fighter::slippi_online::state_dump()));
    }
}

fn log(msg: &str) {
    eprintln!("play: {msg}");
}
pub fn log_line(msg: &str) {
    log(msg);
}

/// The scene kind of the VS match (`GS_VS`, scene_name "vs").
pub const SCENE_VS: u8 = 2;

/// Allocator / renderer modes a run that snapshots the engine needs (and a replay of such a run repeats). The returned
/// guard marks the process's run as a rollback run until it drops (the caller holds it for the whole run).
#[must_use]
pub fn prepare_rollback_run(headless: bool) -> RollbackRun {
    ROLLBACK_RUN.store(true, std::sync::atomic::Ordering::Relaxed);
    melee_engine::arena::set_trim(false);
    rollback_gx_mode(headless);
    // the sound is game state (a static, its buffers in the arena) a load restores: the mix stays on the game thread
    // (the mixer thread would hold the sound's lock while a snapshot copies it)
    std::env::set_var("MELEE_AUDIO_GAME_THREAD", "1");
    RollbackRun(())
}

/// A rollback run in progress ([`prepare_rollback_run`]); dropping it ends it ([`is_rollback_run`] false again).
pub struct RollbackRun(());

impl Drop for RollbackRun {
    fn drop(&mut self) {
        ROLLBACK_RUN.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The GX decode mode of a run that takes rollback snapshots, decided once here for every such path (the play flow's
/// netplay, Slippi, synctest, Lab, hosted states, seekable replays and in-process online loop through
/// [`prepare_rollback_run`]; `melee synctest`), with one log line: the statics' host mask source, the exe's file name and
/// the mode. Sets MELEE_GX_SYNC to what the decode setup reads (`1`: in the tick; unset: on the thread).
///
/// On the thread (async): every drawn frame has a ticket and the present takes exactly its tick's shown frame
/// (`ModesGame::take_tick_frame`); a quiet resimulation is decoded on the thread in order for its state only and closes no
/// frame (`Gx::discard`); the thread's jobs wait out every snapshot save and load (`arena::bg_job_begin`), and a load
/// leaves the host-only statics alone. Without that mask (a Windows exe with neither its .pdb nor its .snapmask, a
/// stripped Linux exe without a sidecar) a load would rewrite the thread's flags and std's locks: in the tick (rv25 M5).
/// Returns true for the thread.
///
/// Render interpolation on (MELEE_INTERP, which `display::setup` exports from --interp / the saved settings before the
/// run is prepared): in the tick, decided here up front; a live switch to it later is refused in a run already on the
/// thread ([`pose_capture_allowed`]).
pub fn rollback_gx_mode(headless: bool) -> bool {
    let src = melee_engine::snapmask::source();
    let env = std::env::var("MELEE_GX_SYNC").ok();
    let interp = interp_setting();
    let thread = melee_gx::api::rollback_async_decode(env.as_deref(), src != melee_engine::snapmask::MaskSource::None, headless, interp);
    if thread {
        std::env::remove_var("MELEE_GX_SYNC");
    } else {
        std::env::set_var("MELEE_GX_SYNC", "1");
    }
    let exe = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "?".into());
    let why = match (headless, env.as_deref(), src) {
        (true, _, _) => "headless",
        _ if interp => "render interpolation on",
        (_, Some("1"), _) => "MELEE_GX_SYNC=1",
        (_, Some("0"), _) => "MELEE_GX_SYNC=0",
        (_, _, melee_engine::snapmask::MaskSource::None) => "no host mask: a load would rewrite the decode thread's statics",
        _ => "host mask present",
    };
    log(&format!(
        "rollback run: statics host mask from {} ({exe}); GX decode {} ({why})",
        src.name(),
        if thread { "on its thread, presented by ticket" } else { "in the tick" }
    ));
    thread
}

/// Render interpolation as the platform loop will start it (MELEE_INTERP, read as its `env_bool`).
pub fn interp_setting() -> bool {
    std::env::var("MELEE_INTERP").is_ok_and(|v| !matches!(v.to_ascii_lowercase().as_str(), "" | "0" | "off" | "false" | "no"))
}

/// This process runs rollback (set by [`prepare_rollback_run`], the one entry of every snapshotting play path: netplay,
/// Slippi, synctest, Lab, hosted states, seekable replays, the in-process online loop). Not arena trim: a run without trim
/// (MELEE_ARENA_NO_TRIM=1, slp playback) is not a rollback run (rv45 H1).
static ROLLBACK_RUN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn is_rollback_run() -> bool {
    ROLLBACK_RUN.load(std::sync::atomic::Ordering::Relaxed)
}

/// The decision: interpolation is refused exactly when asked on in a rollback run whose GX decode is on its thread.
pub fn interp_refused(on: bool, rollback_run: bool, decode_on_thread: bool) -> bool {
    on && rollback_run && decode_on_thread
}

/// This run cannot switch interpolation on: a rollback run whose GX decode is on its thread (the shim is only read in a
/// rollback run).
pub fn interp_locked() -> bool {
    is_rollback_run() && melee_engine::gxbridge::shim().gx.is_async()
}

/// Whether render interpolation's pose capture may turn on now: not in a rollback run whose GX decode is on its thread,
/// the combination whose decode lost its place in the FIFO. [`rollback_gx_mode`] keeps such a run in the tick when
/// interpolation is on from the start; a later switch (the settings overlay's pacing) is refused here, so the run stays
/// as it is (interpolation off, decode on the thread), and the game reports it off to the loop (`Game::set_interp`).
pub fn pose_capture_allowed(on: bool, tag: &str) -> bool {
    if !interp_refused(on, is_rollback_run(), on && interp_locked()) {
        return true;
    }
    log(&format!("{tag}: render interpolation stays off: this rollback run's GX decode is on its thread (interpolation decodes in the tick; set it before the run)"));
    false
}

/// Every game's `set_interp` (RetailPlay, play's engine match, SlpPlay): pose capture on when allowed, the GX chunks to
/// it (no mid-frame chunks while it captures); returns what was applied.
pub fn apply_interp(on: bool, tag: &str) -> bool {
    let on = on && pose_capture_allowed(on, tag);
    melee_runtime::pose_capture::ON.store(on, std::sync::atomic::Ordering::Relaxed);
    melee_engine::gxbridge::apply_chunk();
    on
}

/// The settings overlay's interpolation row in a run that cannot switch it on (`locked`): saved for the next launch
/// instead of applied, with a note why, so the overlay never shows a live switch the run did not make (rv45 M2).
pub fn sync_interp_row(o: &mut crate::settings_overlay::Overlay, locked: bool) {
    let live = o.row_state("interp").is_some_and(|r| r.0);
    if live == !locked {
        return;
    }
    o.set_live("interp", !locked);
    o.set_note("interp", if locked { "Next launch: this rollback run decodes GX on its thread".into() } else { String::new() });
}

/// `melee interp-switch-check` (gate, no GPU, no disc): the interpolation refusal on the real decision, statics and GX
/// shim; the overlay's row and the loop's state when it refuses (rv45).
pub fn interp_switch_check() -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    // the decode on its thread for real, outside a rollback run, without arena trim (slp playback, offline RetailPlay
    // with MELEE_ARENA_NO_TRIM=1)
    if is_rollback_run() {
        return Err("a fresh process is not a rollback run".into());
    }
    melee_engine::arena::set_trim(false);
    melee_engine::gxbridge::enable_async();
    if !melee_engine::gxbridge::shim().gx.is_async() {
        return Err("the GX decode did not go to its thread".into());
    }
    if !pose_capture_allowed(true, "check") || interp_locked() {
        return Err("a run that is not rollback (no trim, decode on its thread) refused interpolation".into());
    }
    let mut o = crate::settings_overlay::Overlay::new(40);
    o.save = false;
    sync_interp_row(&mut o, interp_locked());
    if o.row_state("interp").map(|r| r.0) != Some(true) {
        return Err("outside rollback the overlay's interpolation row is not live".into());
    }
    // the games' shared set_interp outside rollback: on, pose capture on, mid-frame chunks off while it captures
    if !apply_interp(true, "check") || !melee_runtime::pose_capture::on() || melee_engine::gxbridge::shim().gx.chunk != 0 {
        return Err("outside rollback the games' set_interp did not turn capture on with whole-frame jobs".into());
    }
    if apply_interp(false, "check") || melee_runtime::pose_capture::on() {
        return Err("the games' set_interp did not turn capture off".into());
    }
    out.push("ok   outside rollback, no trim, decode on its thread: interpolation allowed (capture on, whole-frame jobs), its row live".into());
    // a rollback run decoding in the tick allows it (the decision; this process's decode is on its thread)
    if interp_refused(true, true, false) || interp_refused(false, true, true) || !interp_refused(true, true, true) || interp_refused(true, false, true) {
        return Err("the decision table (on, rollback run, decode on its thread)".into());
    }
    out.push("ok   decision: refused only on + rollback run + decode on its thread (a rollback run in the tick allows it)".into());
    // the same process as a rollback run: the real prepare_rollback_run guard (its GX mode is the thread already)
    let run = prepare_rollback_run(false);
    if !interp_locked() || pose_capture_allowed(true, "check") || !pose_capture_allowed(false, "check") || apply_interp(true, "check") || melee_runtime::pose_capture::on() {
        return Err("a rollback run on the decode thread did not refuse interpolation (or refused turning it off)".into());
    }
    out.push("ok   rollback run, decode on its thread: interpolation refused (the games' set_interp too), off allowed".into());
    // the live switch: the overlay's row saves for the next launch, its change is not live (RetailPlay applies live ones only)
    sync_interp_row(&mut o, interp_locked());
    let before = o.row_state("interp").ok_or("no interpolation row")?;
    o.step_row("interp", 1);
    let ch = o.take_changes();
    if before.0 || ch.iter().any(|c| c.key == "interp" && c.live) || !ch.iter().any(|c| c.key == "interp") || !before.2.contains("Next launch") {
        return Err(format!("the overlay's interpolation row in a locked run: {before:?}, changes {ch:?}"));
    }
    out.push("ok   locked run: the overlay's interpolation row saves for the next launch (no live change), with its note".into());
    // the loop: a game that refuses leaves the loop's applied and wanted states off (no re-ask on the next fps sample)
    let mut asked = 0;
    let (cur, want) = melee_platform::main_loop::interp_switch(|on| { asked += 1; on && pose_capture_allowed(on, "check") }, false, true);
    let (cur2, want2) = melee_platform::main_loop::interp_switch(|_| { asked += 1; true }, cur, want);
    if (cur, want, cur2, want2, asked) != (false, false, false, false, 1) {
        return Err(format!("the loop after a refusal: applied {cur} wanted {want}, then {cur2} {want2}, asked {asked} times"));
    }
    let (c3, w3) = melee_platform::main_loop::interp_switch(|on| on, false, true);
    if (c3, w3) != (true, true) {
        return Err("the loop with a game that accepts did not turn interpolation on".into());
    }
    out.push("ok   the loop keeps interpolation off after the game refused it (and asks no more); on when accepted".into());
    // the run ends: a later run of the same process (links.rs: a match, then a replay) allows it again
    drop(run);
    if is_rollback_run() || interp_locked() || !apply_interp(true, "check") {
        return Err("after the rollback run's guard dropped, interpolation was still refused".into());
    }
    let _ = apply_interp(false, "check");
    out.push("ok   the rollback run's guard dropped: the next run of the process allows interpolation".into());
    Ok(out)
}

// ------------------------------------------------------------------------------------------------ frames

/// A copy of a drawn frame that shares nothing with the game arena: every Vec on the system heap and every `Arc` (the
/// pipeline configs, texture / TLUT / array data) re-created, so the presenter's clones and drops never touch an
/// ArcInner a snapshot load rewrites. Call outside the game scope; the original is freed inside it.
pub fn detach_frame(f: Vec<melee_gx::draw::DrawCmd>) -> Vec<melee_gx::draw::DrawCmd> {
    Detacher::default().detach(f)
}

/// [`detach_frame`] with the copies kept from frame to frame, by content. The renderer caches its decoded GPU
/// textures by the data `Arc`'s address: fresh copies every frame made every texture a cache miss, ~100 new GPU
/// textures a frame kept alive until the 600-frame eviction (60k textures, ~2.7 GB of video memory per windowed
/// rollback peer: issue #42, the device was lost with a few games open). Identical bytes now detach to the same
/// `Arc`, so the texture cache hits as it does offline.
///
/// Rollback rule: this cache must be owned by a value on the system heap (it is a field of [`ModesGame`] / the
/// retail flow), never a static: a snapshot load rewrites every static, so a static map's header would be put back
/// pointing at buckets the system heap has since freed or reused.
#[derive(Default)]
pub struct Detacher {
    datas: std::collections::HashMap<(u64, u64, usize), (melee_gx::resources::GxData, u64)>,
    frame: u64,
}

impl Detacher {
    /// [`detach_frame`]. Call outside the game scope; the original is freed inside it.
    pub fn detach(&mut self, f: Vec<melee_gx::draw::DrawCmd>) -> Vec<melee_gx::draw::DrawCmd> {
        // The GX shim's state and its frames live on the system heap, outside the snapshot (gxbridge): a frame shares
        // nothing a load rewrites, so it is handed over as it is (no copy). The cross-frame cache stays for its
        // fields' sake (callers own a Detacher) but holds nothing.
        self.frame += 1;
        self.datas.clear();
        let _s = melee_engine::arena::SysScope::enter();
        drop(melee_engine::gxbridge::shim().gx.packed.take());
        f
    }
}

// ------------------------------------------------------------------------------------------------ pads

pub fn pad_of(i: &Option<RbInput>, port: usize) -> PADStatus {
    let mut st = PADStatus::zeroed();
    match i {
        Some(i) => {
            st.button = i.buttons as u16;
            st.stickX = i.raw[0];
            st.stickY = i.raw[1];
            st.substickX = i.raw[2];
            st.substickY = i.raw[3];
            st.triggerLeft = i.pad_l;
            st.triggerRight = i.pad_r;
            st.analogA = i.pad_a;
            st.analogB = i.pad_b;
        }
        // the netplay ports are 1 and 2; 3 and 4 are unplugged
        None => st.err = if port < 2 { 0 } else { -1 },
    }
    st
}

pub fn input_of(p: &PADStatus) -> RbInput {
    RbInput {
        present: 1,
        is_raw: 1,
        confirmed: 1,
        buttons: p.button as u32,
        raw: [p.stickX, p.stickY, p.substickX, p.substickY],
        pad_l: p.triggerLeft,
        pad_r: p.triggerRight,
        pad_a: p.analogA,
        pad_b: p.analogB,
        ..RbInput::default()
    }
}

/// The pads a netplay run feeds outside the session (before the match scene): neutral, ports 1-2 plugged.
pub fn neutral_pads() -> [PADStatus; 4] {
    let mut p = [PADStatus::zeroed(); 4];
    p[2].err = -1;
    p[3].err = -1;
    p
}

// ------------------------------------------------------------------------------------------------ the game

/// MELEE_NP_OLD_BLACK_FRAMES=1 (tests only, the before/after check): the pre-Nov 28 behaviour, where a tick whose
/// newest frame was resimulated handed the presenter that frame with its draws suppressed (a black frame).
fn old_black_frames() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("MELEE_NP_OLD_BLACK_FRAMES").is_ok_and(|v| v == "1"))
}

/// `MELEE_NP_OLD_RESIM_AUDIO=1`: a rollback's resimulated frames start their sounds again (every rollback doubled the
/// window's SFX; before Dec 2026). Counted, for the before/after check (`audio: rollback sound:` lines).
fn old_resim_audio() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("MELEE_NP_OLD_RESIM_AUDIO").is_ok_and(|v| v == "1"))
}

/// The sound's rollback ledger (`melee_audio::sim::net_frame_begin`) is on while a rollback game lives.
pub struct NetAudio(());
impl NetAudio {
    fn on() -> Self {
        melee_audio::sim::net_audio_on(true, !old_resim_audio());
        NetAudio(())
    }
}
impl Drop for NetAudio {
    fn drop(&mut self) {
        melee_audio::sim::net_audio_on(false, false);
    }
}

pub struct ModesGame {
    pub e: Engine,
    base: RefCell<Option<Base>>,
    /// `Engine::frames` when the session took the engine (its frame `FIRST - 1`)
    f0: u32,
    /// the newest drawn frame, still in the arena; taken (detached) before the next snapshot load can happen
    raw: Option<Vec<melee_gx::draw::DrawCmd>>,
    /// a detached frame waiting for `take_frame` (a frozen redraw's)
    held: Option<Vec<melee_gx::draw::DrawCmd>>,
    /// Async GX decode: the ticket of the newest drawn frame (`gxbridge::last_ticket`) and the game frame it was tagged
    /// with. Only this frame is ever presented ([`TickFrame::Ticket`]); frames closed before it are dropped unseen.
    want: Option<(u64, u64)>,
    /// The ticket check of the frames taken here (`take_frame`); the present's are the caller's.
    pub tickets: TicketCheck,
    detach: Detacher,
    /// A Slippi-wire match (`play --slippi-mm`): the online seed-bit mix and desync checksum per frame, as
    /// `netmatch::engine_game::EngineGame` keeps them for the headless `slippi-netplay`.
    pub slippi: Option<Box<SlippiSim>>,
    /// `RbGame::show_next_frame`: the next `run_frame` is the tick's newest frame and is drawn even when resimulated.
    show_next: bool,
    /// Resimulated frames drawn as their tick's newest (rollbacks in ticks that ran no new frame).
    pub shown_resim: u64,
    /// `state_hash` ran and nothing has run since: the next `save` may skip the host block's write-watch scan
    /// (`Base::save_after_hash`). Cleared by everything that runs or loads the game.
    hashed: core::cell::Cell<bool>,
    /// Resimulated frames do not start their sounds again (audio is never rolled back, as Slippi's).
    _net_audio: NetAudio,
    /// This game takes rollback snapshots: while it lives, host threads leave the online select's state alone
    /// (`slippi_css::with_session`). Made in `new`, before the first snapshot. It is the LAST field on purpose: fields
    /// drop in declaration order, so on a plain drop it goes after `base` (the snapshots); `into_engine` drops the
    /// base itself first. Keep it last (`live_guard_drops_last`).
    _live: melee_modes::tu::slippi_css::RollbackLive,
}

/// Slippi online state a [`ModesGame`] keeps per session frame (on the system heap: never rolled back).
#[derive(Default)]
pub struct SlippiSim {
    /// the desync checksum of the state entering each online frame (online frame 1 = session `FIRST`)
    pub ck: std::collections::BTreeMap<i32, u32>,
    /// the desync-recovery record (timer, stocks, percent) of the same states
    pub rec: std::collections::BTreeMap<i32, melee_core::slippi_online::SyncedState>,
    /// a Hard desync was detected: the game ends as a quit-out by this player (`FN_END_GAME`), the writes repeated on
    /// every frame run (a rollback load rewinds them)
    pub hard_end: Option<i8>,
    /// StartEngineLoop.asm's game-over check (ODB_GAME_END_FRAME / ODB_IS_GAME_OVER): run before every frame,
    /// resimulated ones included, and never rewound; once over, the session neither stalls nor rolls back
    pub over: melee_core::slippi_online::GameOverWatch,
    /// byte 8 of each port's pad per session frame (a missing or predicted pad counts 0)
    pub bits: std::collections::BTreeMap<i32, [u8; 4]>,
    /// each port's external character, for the seed-bit mix
    pub chars: [u32; 4],
    /// the frames whose seed-bit mix read pad bytes, with the bytes it read
    pub mixed: std::collections::BTreeMap<i32, [u8; 4]>,
    /// the local and remote ports of a Slippi-wire match (for the seed-bits log line); None outside one
    pub ports: Option<(usize, usize)>,
    /// online frames already logged with non-zero seed bits, and the counts of them: all, those whose mix read the
    /// peer's pad byte (our side rolled: a forced resim when the byte comes), those the peer rolled (its seed read ours)
    pub seed_logged: std::collections::BTreeSet<i32>,
    pub seed_count: u32,
    pub seed_peer_byte: u32,
    pub seed_peer_roll: u32,
}

impl SlippiSim {
    /// TriggerSendInput section 11 mixed pad bytes for online frame `of` (`rolling` = the ports that rolled: a fresh
    /// Peach/Luigi/G&W B press). When the seed bits are non-zero and every byte the mix read is a real one (the peer's
    /// byte counts 0 until its pad comes; that frame is resimulated, and logged, then), log it once per frame: the
    /// owner's real games then show every random special whose seed came from the other side's pad.
    pub fn note_seed_bits(&mut self, of: i32, rolling: u8, bytes: [u8; 4]) {
        let Some((lp, rp)) = self.ports else { return };
        let used = if rolling & rolling.wrapping_sub(1) != 0 { 0xF } else { 0xF & !rolling };
        let peer_byte = used & (1 << (rp & 3)) != 0;
        if peer_byte && bytes[rp & 3] == 0 {
            return;
        }
        let bits = (0..4).filter(|p| used & (1 << p) != 0).fold(0u8, |a, p| a ^ bytes[p]);
        if bits == 0 || !self.seed_logged.insert(of) {
            return;
        }
        // keep the set small: frames more than a rollback window behind are never mixed again
        while self.seed_logged.len() > 64 {
            self.seed_logged.pop_first();
        }
        self.seed_count += 1;
        self.seed_peer_byte += peer_byte as u32;
        let peer_roll = rolling & (1 << (rp & 3)) != 0;
        self.seed_peer_roll += peer_roll as u32;
        let who = match (rolling & (1 << (lp & 3)) != 0, peer_roll) {
            (true, true) => "both sides",
            (true, false) => "our side",
            _ => "the peer",
        };
        if self.seed_count <= 40 || self.seed_count % 100 == 0 {
            log(&format!(
                "netplay: Slippi: non-zero seed bits {bits:02X} at online frame {of}: {who} rolled (ports mask {rolling:X}), bytes ours {:02X} peer {:02X}{}; {} such frames this game",
                bytes[lp & 3],
                bytes[rp & 3],
                if peer_byte { ", the peer's byte in the mix" } else { "" },
                self.seed_count
            ));
        }
    }
}

#[derive(Clone)]
pub struct ModesSnap {
    mem: SnapRef,
    frames: u32,
    ended: bool,
    /// The sound objects (host state the memory snapshot skips), put back by a load as Slippi's savestate puts back
    /// their GObjs: an object of a mispredicted frame never outlives the rollback with an owner the load took away.
    /// Shared (an Arc): a snapshot clone copies nothing, wherever it runs.
    snd: Option<std::sync::Arc<melee_audio::posobj::SoundObjsSave>>,
}

/// The sound objects for a snapshot, copied on the system heap (the snapshot outlives any arena state).
pub(crate) fn save_sound_objs() -> Option<std::sync::Arc<melee_audio::posobj::SoundObjsSave>> {
    let _s = melee_engine::arena::SysScope::enter();
    melee_audio::sim::save_sound_objs().map(std::sync::Arc::new)
}

/// A load: the sound objects as [`save_sound_objs`] copied them.
pub(crate) fn load_sound_objs(snd: &Option<std::sync::Arc<melee_audio::posobj::SoundObjsSave>>) {
    let _s = melee_engine::arena::SysScope::enter();
    if let Some(snd) = snd {
        melee_audio::sim::load_sound_objs(snd);
    }
}

impl ModesSnap {
    /// Page bytes held (the Lab's savestate / ring cost).
    pub fn bytes(&self) -> usize {
        self.mem.bytes()
    }
}

impl ModesGame {
    pub fn new(e: Engine) -> Self {
        // the snapshot base is captured at the match's first frames: its copy buffers are made ahead (helper thread)
        melee_engine::snapshot::prewarm();
        ModesGame { f0: e.frames, _live: melee_modes::tu::slippi_css::rollback_live(), e, base: RefCell::new(None), raw: None, held: None,
            want: None,
            tickets: TicketCheck::default(), detach: Detacher::default(), slippi: None, show_next: false, shown_resim: 0, hashed: Default::default(), _net_audio: NetAudio::on() }
    }
    fn with_base<R>(&self, f: impl FnOnce(&Base) -> R) -> R {
        if self.base.borrow().is_none() {
            *self.base.borrow_mut() = Some(Base::capture());
        }
        f(self.base.borrow().as_ref().unwrap())
    }
    /// Give the engine back (the snapshot base is released: its copy-on-write watch ends).
    pub fn into_engine(mut self) -> (Engine, Option<Vec<melee_gx::draw::DrawCmd>>) {
        if self.shown_resim > 0 {
            log(&format!("netplay: {} ticks ended on a resimulated frame (a rollback with no new frame): drawn and shown", self.shown_resim));
        }
        let f = self.take_frame();
        self.tickets.report("in-tick takes");
        drop(self.base.into_inner());
        (self.e, f)
    }
    /// One engine tick with these pads; the frame it drew is kept on the system heap.
    pub fn step(&mut self, pads: [PADStatus; 4]) {
        self.hashed.set(false);
        self.held = None;
        self.e.set_pads(Some(pads));
        let tag = self.e.frames as u64 + 1;
        melee_engine::gxbridge::shim().gx.frame_tag = tag;
        let before = melee_engine::gxbridge::last_ticket();
        self.e.tick();
        if melee_engine::gxbridge::shim().gx.is_async() {
            // async decode: the frame is decoded on the GX thread in order (a quiet resimulation's for its state only,
            // closing no frame). A drawn frame closes one: remember its ticket, the newest replaces the older (which is
            // then dropped unseen when the present asks for this one: never "the newest the thread happens to have").
            // Only a ticket closed by THIS step: a tick that closes none (the match-end tick, engine.rs `!more`) must
            // not take the last one back after the present already fetched it (rv25 H2).
            let after = melee_engine::gxbridge::last_ticket();
            self.want = melee_gx::api::latch_ticket(self.want, before, after, tag);
            return;
        }
        let f = {
            let _s = melee_engine::arena::GameScope::enter();
            melee_engine::gxbridge::take_frame()
        };
        if let Some(f) = f {
            if melee_engine::gxbridge::shim().suppress_draws && !old_black_frames() {
                // a frame drawn with its display lists skipped (a resimulated one) is never shown: it is nearly empty
                // (the EFB clear and little else), a black frame on screen. The previous present's frame stays up.
                let _s = melee_engine::arena::SysScope::enter();
                melee_engine::gxbridge::shim().gx.recycle_frame(f);
                return;
            }
            // only the newest frame of a tick is shown: detach (copy) it lazily, at the end of the tick
            if let Some(old) = self.raw.replace(f) {
                let _s = melee_engine::arena::SysScope::enter();
                // freed (and its Vecs reused) on the GX decode thread, off the rollback tick
                melee_engine::gxbridge::shim().gx.recycle_frame(old);
            }
        }
    }

    /// A snapshot sharing `prev`'s unchanged pages (the Lab's rewind ring), and the bytes newly copied.
    pub fn save_after(&self, prev: Option<&ModesSnap>) -> (ModesSnap, usize) {
        let (mem, n) = self.with_base(|b| b.save_after(prev.map(|p| &*p.mem)));
        (ModesSnap { mem, frames: self.e.frames, ended: self.e.ended, snd: save_sound_objs() }, n)
    }

    /// Distinct page bytes held by a set of snapshots.
    pub fn distinct_bytes<'a>(snaps: impl Iterator<Item = &'a ModesSnap>) -> usize {
        let mut set = std::collections::HashSet::new();
        for s in snaps {
            set.extend(s.mem.page_ids());
        }
        set.len() * 4096
    }

    /// Debug: where two snapshots differ.
    pub fn snap_diff(&self, a: &ModesSnap, b: &ModesSnap, max: usize) -> Vec<String> {
        self.with_base(|base| base.diff(&a.mem, &b.mem, max))
    }

    /// Lets go of the tick's newest frame without copying it (its blocks are the arena's, freed in the game scope).
    pub fn drop_frame(&mut self) {
        self.want = None; // its ticket's frame is dropped with the next one asked for
        if let Some(f) = self.raw.take() {
            let _s = melee_engine::arena::SysScope::enter();
            melee_engine::gxbridge::shim().gx.recycle_frame(f);
        }
    }

    /// The tick's newest frame as a detached copy (after the session's frames of this tick). Async decode: waits for
    /// exactly that frame (see [`Self::take_tick_frame`] to wait at the present instead).
    pub fn take_frame(&mut self) -> Option<Vec<melee_gx::draw::DrawCmd>> {
        match self.take_tick_frame()? {
            TickFrame::Ready(f) => Some(f),
            TickFrame::Ticket { ticket, tag, newest } => {
                let Some((f, gt, gg)) = melee_engine::gxbridge::take_frame_ticket(ticket, true) else {
                    self.tickets.missing += 1;
                    return None;
                };
                self.tickets.note((gt, gg), (ticket, tag), newest);
                Some(f)
            }
        }
    }

    /// The tick's newest frame: ready (sync decode: a detached copy; a frozen redraw's), or under async decode the
    /// ticket of the frame the GX thread is decoding, for the present to wait on (`gxbridge::take_frame_ticket`). The
    /// frame is on the system heap (the thread allocates there), so a snapshot load cannot touch it.
    pub fn take_tick_frame(&mut self) -> Option<TickFrame> {
        if let Some(f) = self.held.take() {
            self.want = None;
            return Some(TickFrame::Ready(f));
        }
        if let Some((ticket, tag)) = self.want.take() {
            return Some(TickFrame::Ticket { ticket, tag, newest: melee_engine::gxbridge::last_ticket() });
        }
        self.raw.take().map(|f| TickFrame::Ready(self.detach.detach(f)))
    }

    /// Draw the current state without advancing it (the LAB's frozen redraw after a load / rewind / position change):
    /// a render-only tick (gmscene `RENDER_ONLY`, no logic frames) between a save and a load of the state, so the
    /// pass leaves no trace in the game (hash-neutral); its frame is detached before the load and is what
    /// `take_frame` hands out next.
    pub fn redraw(&mut self, pads: [PADStatus; 4]) {
        self.hashed.set(false);
        if self.e.ended {
            return;
        }
        let s = RbGame::save(self);
        unsafe { melee_modes::tu::gmscene::RENDER_ONLY = true };
        // async decode: take exactly this redraw's frame (by its ticket)
        let wait = std::mem::replace(&mut melee_engine::gxbridge::shim().wait_frame, true);
        self.want = None;
        self.step(pads);
        melee_engine::gxbridge::shim().wait_frame = wait;
        unsafe { melee_modes::tu::gmscene::RENDER_ONLY = false };
        let f = match self.want.take() {
            Some((t, _)) => melee_engine::gxbridge::take_frame_ticket(t, true).map(|(f, _, _)| f),
            None => self.raw.take().map(|f| self.detach.detach(f)),
        };
        RbGame::load(self, &s);
        if f.is_some() {
            self.held = f;
        }
    }
}

/// [`ModesGame::take_tick_frame`]'s answer.
pub enum TickFrame {
    Ready(Vec<melee_gx::draw::DrawCmd>),
    /// Async decode: the frame of `ticket`, closed by game frame `tag`; `newest` is the newest ticket the GX thread had
    /// been given when the tick handed it out (the tick's shown frame is the newest drawn one: `ticket == newest`).
    Ticket { ticket: u64, tag: u64, newest: u64 },
}

/// The ticket check (async decode in a rollback run): every presented frame must be the one its tick asked for, closed
/// by the tick's newest game frame. Kept in values on the system heap (a load rewinds statics), logged by `report`.
#[derive(Default)]
pub struct TicketCheck {
    pub presented: u64,
    pub mismatched: u64,
    pub missing: u64,
    pub superseded: u64,
    pub wait_us: u64,
    pub wait_max_us: u64,
}
impl TicketCheck {
    /// A frame was handed out: asked for `want` (ticket, tag) when the newest frame closed was ticket `newest`; it
    /// carried `got` (ticket, tag). All must agree: the frame is the one asked for, and that is the tick's newest drawn.
    pub fn note(&mut self, got: (u64, u64), want: (u64, u64), newest: u64) {
        self.presented += 1;
        if got != want || want.0 != newest {
            self.mismatched += 1;
            debug_assert!(false, "async GX: presented ticket/frame {got:?}, asked {want:?}, newest ticket {newest}");
            if self.mismatched <= 5 {
                log(&format!("gx ticket check: MISMATCH: presented ticket/game frame {got:?}, asked for {want:?}, the newest ticket {newest}"));
            }
        }
    }
}
impl TicketCheck {
    /// One log line with the counters since the last one (none when nothing was counted), and a fresh count.
    pub fn report(&mut self, who: &str) {
        let c = std::mem::take(self);
        if c.presented + c.missing + c.superseded == 0 {
            return;
        }
        log(&format!(
            "gx ticket check ({who}): {} frames presented by ticket, {} mismatches, {} missing, {} superseded unseen; waited {:.2} ms in all (max {:.2} ms)",
            c.presented, c.mismatched, c.missing, c.superseded, c.wait_us as f64 / 1e3, c.wait_max_us as f64 / 1e3
        ));
    }
}

impl RbGame for ModesGame {
    type Snapshot = ModesSnap;
    fn frame(&self) -> i32 {
        self.e.frames as i32 - self.f0 as i32 - 1 + FIRST
    }
    fn live(&self) -> bool {
        true
    }
    fn port_human(&self, port: usize) -> bool {
        port < 2
    }
    fn peek_input(&self, _slot: usize, _frame: i32) -> Option<RbInput> {
        None
    }
    fn save(&self) -> ModesSnap {
        let _zh = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 300, "netplay: snapshot save");
        let after_hash = self.hashed.replace(false);
        ModesSnap { mem: self.with_base(|b| if after_hash { b.save_after_hash() } else { b.save() }), frames: self.e.frames, ended: self.e.ended, snd: save_sound_objs() }
    }
    fn load(&mut self, s: &ModesSnap) {
        self.hashed.set(false);
        let _z = melee_core::tracy::zone("netplay snapshot load (rollback)");
        let _zh = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 300, "netplay: snapshot load");
        // the held frame is render state on the system heap (gxbridge), outside the snapshot: freed as usual
        {
            let _s = melee_engine::arena::SysScope::enter();
            drop(self.raw.take());
        }
        self.with_base(|b| b.load(&s.mem));
        self.e.frames = s.frames;
        self.e.ended = s.ended;
        load_sound_objs(&s.snd);
    }
    fn state_hash(&self) -> u32 {
        let _zh = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 300, "netplay: state hash");
        let h = self.with_base(|b| b.page_hash());
        self.hashed.set(true);
        h
    }
    fn game_hash(&self) -> u32 {
        // the session hash: NHV1 with the sim mods' gd_hash_word mixed in when they gave one (NHV1 itself stays the
        // cross-engine format the goldens and oracles read)
        // MELEE_NP_TEST_HASHWORD=<game frame>: this peer's mod word is perturbed from that frame on, the game itself
        // untouched (the gd_hash_word desync test: only the mods' state differs, and the session must catch it)
        static TEST_WORD: std::sync::OnceLock<Option<i32>> = std::sync::OnceLock::new();
        let w = melee_modhost::hash_word();
        let w = match *TEST_WORD.get_or_init(|| std::env::var("MELEE_NP_TEST_HASHWORD").ok().and_then(|v| v.parse().ok())) {
            Some(f) if w != 0 && self.frame() - FIRST >= f => w ^ 0x5A5A_5A5A | 1,
            _ => w,
        };
        melee_modhost::session_hash_with(self.e.neutral_row()[0], w)
    }
    fn show_next_frame(&mut self) {
        self.show_next = true;
    }
    fn run_frame(&mut self, inputs: &[Option<RbInput>; SLOTS], resim: bool) {
        self.hashed.set(false);
        let _z = melee_core::tracy::zone(if resim { "netplay resim frame" } else { "netplay frame" });
        let _zh = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 500, if resim { "netplay: resim frame" } else { "netplay: frame" });
        if self.e.ended {
            return;
        }
        let mut p = [PADStatus::zeroed(); 4];
        for (port, slot) in p.iter_mut().enumerate() {
            *slot = pad_of(&inputs[port * 2], port);
        }
        // a resimulated frame is never shown: its render pass runs (the game state it touches stays the same as a
        // shown frame's) but the display lists are not decoded (gw_gx_suppress_draws, as the C build's resim).
        // Except the tick's newest frame (`show_next_frame`): a rollback in a tick that runs no new frame (a time-sync
        // wait, a stall) ends on a resimulated frame, and that one is what the present shows. Suppressed, it was a
        // black frame on screen (the owner's online fights, Nov 28).
        let shown = std::mem::take(&mut self.show_next) && !old_black_frames();
        let quiet = resim && !shown;
        if resim && shown {
            self.shown_resim += 1;
        }
        // and its GX FIFO is decoded for state only (no draws, no frame): the frame is never seen, but the next shown
        // frame starts from the GX state it left (the shadow registers and HSD's state caches dedupe against it).
        // Cleared at the end of the frame, on unwind too.
        let _quiet = QuietGuard::set(quiet);
        // MELEE_NP_TEST_DESYNC=<game frame>: this peer's logic RNG is perturbed before that frame (the desync check's test)
        static TEST_DESYNC: std::sync::OnceLock<Option<i32>> = std::sync::OnceLock::new();
        if let Some(f) = *TEST_DESYNC.get_or_init(|| std::env::var("MELEE_NP_TEST_DESYNC").ok().and_then(|v| v.parse().ok())) {
            if self.frame() + 1 - FIRST == f {
                let rs = melee_runtime::tu::random::global::state();
                rs.set_logic_seed(0x0BAD_5EED);
            }
        }
        // a Slippi-wire match: MELEE_NP_TEST_DESYNC=<game frame>[:<count>] is `slippi-netplay`'s test (netmatch.rs): the sim
        // sees both ports' sticks reversed and Y pressed for <count> (30) frames while the pads sent are unchanged
        if self.slippi.is_some() {
            static TEST_PADS: std::sync::OnceLock<Option<(i32, i32)>> = std::sync::OnceLock::new();
            if let Some((f0, n)) = *TEST_PADS.get_or_init(|| {
                let v = std::env::var("MELEE_NP_TEST_DESYNC").ok()?;
                let mut it = v.split(':');
                Some((it.next()?.parse().ok()?, it.next().and_then(|n| n.parse().ok()).unwrap_or(30)))
            }) {
                let g = self.frame() + 1 - FIRST;
                if g >= f0 && g < f0 + n {
                    for q in p.iter_mut().take(2) {
                        q.stickX = if q.stickX >= 0 { -100 } else { 100 };
                        q.button |= 0x0800;
                    }
                }
            }
        }
        // the define audio's start ledger (geno_host: real-time clips, keyed by start frame)
        melee_engine::geno_host::net_frame(self.frame() + 1, resim);
        // the sound starts' ledger: a resimulated frame's repeats start nothing, a new frame cuts what was mispredicted
        melee_audio::sim::net_frame_begin(self.frame() + 1, resim);
        // Slippi online: the pads TriggerSendInput section 11 mixes for this frame (as EngineGame::run_frame)
        if let (Some(sl), Some(st)) = (self.slippi.as_ref(), melee_core::slippi_online::state()) {
            let bits = sl.bits.get(&(self.frame() + 1)).copied().unwrap_or([0; 4]);
            for port in 0..4 {
                st.pending[port] = melee_core::slippi_online::PadBits {
                    buttons: p[port].button,
                    stick_x: p[port].stickX,
                    stick_y: p[port].stickY,
                    rng_bits: bits[port],
                    ext_char: sl.chars[port],
                };
            }
        }
        // a live .slp (the Slippi-wire match): this frame's events wait under its session frame until confirmed
        crate::slp_export::begin_frame(self.frame() + 1, &p);
        if let Some(pauser) = self.slippi.as_ref().and_then(|sl| sl.hard_end) {
            melee_fighter::slippi_online::end_game_now(pauser);
        }
        if self.slippi.is_some() {
            let of = self.frame() + 1 - FIRST + 1;
            let id = melee_fighter::slippi_online::game_end_id();
            let _s = melee_engine::arena::SysScope::enter();
            let sl = self.slippi.as_mut().unwrap();
            if sl.over.step(of, id) {
                log(&format!("netplay: Slippi: the game is over at online frame {of} (game end id {id} since frame {}): no more stalls or rollbacks", sl.over.end_frame));
            }
        }
        self.step(p);
        crate::slp_export::end_frame();
        if self.slippi.is_some() && melee_core::slippi_online::state().is_some() {
            let sf = self.frame();
            let rmask = melee_core::slippi_online::state().map_or(0, |st| st.last_rolling);
            let rolling = rmask != 0;
            let ck = melee_fighter::slippi_online::checksum();
            let rec = melee_fighter::slippi_online::synced_state();
            let _s = melee_engine::arena::SysScope::enter();
            let sl = self.slippi.as_mut().unwrap();
            if rolling {
                let b = sl.bits.get(&sf).copied().unwrap_or([0; 4]);
                sl.mixed.insert(sf, b);
                sl.note_seed_bits(sf + 1 - FIRST + 1, rmask, b);
            } else {
                sl.mixed.remove(&sf);
            }
            sl.ck.insert(sf + 1 - FIRST + 1, ck);
            sl.rec.insert(sf + 1 - FIRST + 1, rec);
        }
    }
}

/// A frame nobody sees (a quiet resimulation, a Lab rewind or lookahead frame): its display lists are skipped
/// (`gx_suppress_draws`, the shim's `suppress_draws`) and its GX FIFO is decoded for state only, closing no frame
/// (`Gx::discard`: under async decode a drawn-but-suppressed frame would otherwise queue a whole frame nobody takes).
pub fn set_quiet(on: bool) {
    let s = melee_engine::gxbridge::shim();
    s.set_suppress_draws(on);
    s.set_discard_frame(on);
    unsafe { melee_runtime::tu::pobj::ext::gx_suppress_draws = on as i32 };
}

/// [`set_quiet`] for a scope: everything back to drawn when it ends, on unwind too (a frame left discarding would
/// decode every later frame for state only, nothing drawn).
pub struct QuietGuard;
impl QuietGuard {
    pub fn set(on: bool) -> QuietGuard {
        set_quiet(on);
        QuietGuard
    }
    /// Only the clean-up (the scope switches quiet on and off itself, e.g. across snapshot loads).
    pub fn clear_on_drop() -> QuietGuard {
        QuietGuard
    }
}
impl Drop for QuietGuard {
    fn drop(&mut self) {
        set_quiet(false);
    }
}

// ------------------------------------------------------------------------------------------------ replay

/// The native replay file (`.mrpl`), little-endian:
/// ```text
/// "MRPL" u16 version (1) u16 flags (bit 0: rollback allocator modes)
/// u32 header length, header: UTF-8 lines "key=value" (args = the play options, one per line as "arg=<word>";
///     seed, build, note)
/// u32 record count, then per engine tick: 4 x pad (u16 button, i8 stick x/y, i8 c-stick x/y, u8 L, u8 R,
///     u8 analog A, u8 analog B, i8 err, u8 0, u32 extButton) = 64 bytes, then u32 hash (neutral hash | 1 after a
///     match frame, 0 for a tick outside the match scene)
/// ```
#[derive(Default, Clone)]
pub struct Replay {
    pub flags: u16,
    pub args: Vec<String>,
    pub meta: Vec<(String, String)>,
    pub ticks: Vec<([PADStatus; 4], u32)>,
}

const PAD_BYTES: usize = 16;
pub const REC_BYTES: usize = 4 * PAD_BYTES + 4;

/// The `controls` entry of a netplay recording: the session's agreed fighter-controls words (host, guest), which its
/// playback freezes again (the local preferences of whoever replays it are not the match's).
pub fn controls_meta() -> Option<(String, String)> {
    match melee_engine::fighter_controls::session() {
        melee_engine::fighter_controls::Session::Netplay(w) => Some(("controls".into(), format!("netplay:{}:{}", w[0], w[1]))),
        _ => None,
    }
}

/// The `sim_view` entry of every recording: the session's sim view (melee_engine view.rs), which its playback adopts.
pub fn view_meta() -> (String, String) {
    ("sim_view".into(), melee_engine::view::encode_sim_view(melee_engine::view::sim_view().unwrap_or(0)))
}

/// Playback: the recorded sim view (a recording without the entry predates it: 4:3, what a play run then simulated
/// unless it ran in the camera widescreen mode).
pub fn apply_view_meta(r: &Replay) {
    let v = r.meta("sim_view").and_then(melee_engine::view::parse_sim_view).unwrap_or(0);
    melee_engine::view::set_sim_view(v);
}

/// Playback of a recording with a `controls` entry: the match freezes the recorded words.
pub fn apply_controls_meta(r: &Replay) {
    let Some(v) = r.meta("controls").and_then(|v| v.strip_prefix("netplay:")) else { return };
    let w: Vec<u32> = v.split(':').filter_map(|x| x.parse().ok()).collect();
    if let [a, b] = w[..] {
        melee_engine::fighter_controls::set_session(melee_engine::fighter_controls::Session::Netplay([a, b]));
    }
}

impl Replay {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut h = String::new();
        for a in &self.args {
            h += &format!("arg={a}\n");
        }
        for (k, v) in &self.meta {
            h += &format!("{k}={v}\n");
        }
        let mut o = Vec::with_capacity(16 + h.len() + self.ticks.len() * REC_BYTES);
        o.extend_from_slice(b"MRPL");
        o.extend_from_slice(&1u16.to_le_bytes());
        o.extend_from_slice(&self.flags.to_le_bytes());
        o.extend_from_slice(&(h.len() as u32).to_le_bytes());
        o.extend_from_slice(h.as_bytes());
        o.extend_from_slice(&(self.ticks.len() as u32).to_le_bytes());
        for (pads, hash) in &self.ticks {
            encode_tick(pads, *hash, &mut o);
        }
        o
    }

    pub fn parse(d: &[u8]) -> Result<Replay, String> {
        let u16at = |o: usize| d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or("truncated");
        let u32at = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or("truncated");
        if d.get(..4) != Some(b"MRPL") {
            return Err("not a melee replay (MRPL)".into());
        }
        let ver = u16at(4)?;
        if ver != 1 {
            return Err(format!("replay version {ver} (this build reads 1)"));
        }
        let mut r = Replay { flags: u16at(6)?, ..Default::default() };
        let hl = u32at(8)? as usize;
        let h = std::str::from_utf8(d.get(12..12 + hl).ok_or("truncated header")?).map_err(|_| "header is not UTF-8")?;
        for l in h.lines() {
            if let Some((k, v)) = l.split_once('=') {
                if k == "arg" {
                    r.args.push(v.to_string());
                } else {
                    r.meta.push((k.to_string(), v.to_string()));
                }
            }
        }
        let mut o = 12 + hl;
        let n = u32at(o)? as usize;
        o += 4;
        if d.len() < o + n * REC_BYTES {
            return Err(format!("replay truncated: {n} records announced, {} present", (d.len() - o) / REC_BYTES));
        }
        r.ticks.reserve(n);
        for _ in 0..n {
            r.ticks.push(decode_tick(&d[o..o + REC_BYTES]));
            o += REC_BYTES;
        }
        Ok(r)
    }


    pub fn meta(&self, k: &str) -> Option<&str> {
        self.meta.iter().find(|m| m.0 == k).map(|m| m.1.as_str())
    }

    pub fn write(&self, path: &str) -> Result<(), String> {
        if let Some(d) = std::path::Path::new(path).parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::write(path, self.to_bytes()).map_err(|e| format!("{path}: {e}"))
    }
}

/// Ticks a `Recorder` hands its writer at once (~70 KB, about 17 s of engine ticks).
const REC_CHUNK: usize = 1024;

/// The `--record` replay being made. A run records one file for its whole connection (every menu and match of an
/// `--np-css` session), so the log is not kept: the header and the newest ticks stay in memory, older ticks go in
/// chunks to a writer thread that streams them to `<path>.<pid>.part`, and `finish` patches the record count in and renames
/// the file to `path` (the same bytes `Replay::write` made of the whole log). The tail keeps at least one chunk, so the
/// spectator server, which reads the new ticks once per tick (`since`), always finds them. An empty path: kept only for
/// the spectators, nothing is written.
pub struct Recorder {
    pub path: String,
    head: Replay,
    /// tick index of `tail[0]`
    base: usize,
    tail: Vec<([PADStatus; 4], u32)>,
    chunk: usize,
    /// the writer (None: no path, or its thread did not start and `finish` writes the whole log itself)
    out: Option<std::sync::mpsc::Sender<RecMsg>>,
    writer: Option<std::thread::JoinHandle<Result<(), String>>>,
    head_sent: bool,
}

enum RecMsg {
    Bytes(Vec<u8>),
    /// the record count, at byte `at` of the header; the file is complete
    End { at: u64, n: u32 },
}

impl Recorder {
    pub fn new(path: String, head: Replay) -> Recorder {
        Recorder::with_chunk(path, head, REC_CHUNK)
    }

    fn with_chunk(path: String, mut head: Replay, chunk: usize) -> Recorder {
        let tail = std::mem::take(&mut head.ticks);
        let (mut out, mut writer) = (None, None);
        if !path.is_empty() {
            let (tx, rx) = std::sync::mpsc::channel();
            let p = path.clone();
            match std::thread::Builder::new().name("replay writer".into()).spawn(move || rec_writer(&p, rx)) {
                Ok(h) => (out, writer) = (Some(tx), Some(h)),
                Err(e) => log(&format!("replay: no writer thread ({e}): the log stays in memory until the end")),
            }
        }
        Recorder { path, head, base: 0, tail, chunk: chunk.max(1), out, writer, head_sent: false }
    }

    /// Ticks recorded so far.
    pub fn len(&self) -> usize {
        self.base + self.tail.len()
    }

    /// The header (flags, args, meta; no ticks).
    pub fn head(&self) -> &Replay {
        &self.head
    }

    /// The ticks from index `i` on; None when some of them were already handed to the writer (a reader more than a
    /// chunk behind `len`).
    pub fn since(&self, i: usize) -> Option<&[([PADStatus; 4], u32)]> {
        let k = i.checked_sub(self.base)?;
        Some(&self.tail[k.min(self.tail.len())..])
    }

    #[cfg(test)]
    fn resident(&self) -> usize {
        self.tail.len()
    }

    pub fn push(&mut self, pads: [PADStatus; 4], hash: u32) {
        self.tail.push((pads, hash));
        if self.tail.len() >= 2 * self.chunk && (self.path.is_empty() || self.out.is_some()) {
            if let Some(tx) = &self.out {
                let mut b = Vec::with_capacity(self.chunk * REC_BYTES);
                if !self.head_sent {
                    self.head_sent = true;
                    b = self.head.to_bytes();
                }
                for (p, h) in &self.tail[..self.chunk] {
                    encode_tick(p, *h, &mut b);
                }
                let _ = tx.send(RecMsg::Bytes(b));
            }
            self.tail.drain(..self.chunk);
            self.base += self.chunk;
        }
    }

    /// The end of the run: the rest of the log out, the file complete. Ok(ticks written).
    pub fn finish(mut self) -> Result<usize, String> {
        let n = self.len();
        if self.path.is_empty() {
            return Ok(n);
        }
        let (Some(tx), Some(h)) = (self.out.take(), self.writer.take()) else {
            let r = Replay { ticks: std::mem::take(&mut self.tail), ..std::mem::take(&mut self.head) };
            return r.write(&self.path).map(|_| n);
        };
        let hb = self.head.to_bytes();
        let at = (hb.len() - 4) as u64;
        let mut b = if self.head_sent { Vec::with_capacity(self.tail.len() * REC_BYTES) } else { hb };
        for (p, h) in &self.tail {
            encode_tick(p, *h, &mut b);
        }
        let _ = tx.send(RecMsg::Bytes(b));
        let _ = tx.send(RecMsg::End { at, n: n as u32 });
        drop(tx);
        h.join().map_err(|_| format!("{}: the writer thread panicked", self.path))?.map(|_| n)
    }
}

/// The `Recorder`'s writer thread: the chunks into `<path>.<pid>.part` (opened at the first; per process, so two runs
/// recording to one name, `--record auto` in the same second, do not write one file), at `End` the count patched in
/// and the file renamed to `path`. After an error it drains the rest and reports that error.
fn rec_writer(path: &str, rx: std::sync::mpsc::Receiver<RecMsg>) -> Result<(), String> {
    use std::io::{Seek, Write};
    let part = format!("{path}.{}.part", std::process::id());
    let mut f: Option<std::io::BufWriter<std::fs::File>> = None;
    let mut err: Option<String> = None;
    let fail = |e: std::io::Error| format!("{part}: {e}");
    while let Ok(m) = rx.recv() {
        if err.is_some() {
            continue;
        }
        match m {
            RecMsg::Bytes(b) => {
                if f.is_none() {
                    if let Some(d) = std::path::Path::new(path).parent().filter(|d| !d.as_os_str().is_empty()) {
                        if let Err(e) = std::fs::create_dir_all(d) {
                            err = Some(format!("{}: {e}", d.display()));
                            continue;
                        }
                    }
                    match std::fs::File::create(&part) {
                        Ok(file) => f = Some(std::io::BufWriter::with_capacity(256 << 10, file)),
                        Err(e) => {
                            err = Some(fail(e));
                            continue;
                        }
                    }
                }
                if let Err(e) = f.as_mut().map_or(Ok(()), |w| w.write_all(&b)) {
                    err = Some(fail(e));
                }
            }
            RecMsg::End { at, n } => {
                let Some(w) = f.take() else { break };
                let r = w.into_inner().map_err(|e| fail(e.into_error())).and_then(|mut file| {
                    file.seek(std::io::SeekFrom::Start(at)).map_err(fail)?;
                    file.write_all(&n.to_le_bytes()).map_err(fail)?;
                    drop(file);
                    std::fs::rename(&part, path).map_err(|e| format!("{path}: {e}"))
                });
                if let Err(e) = r {
                    let _ = std::fs::remove_file(&part);
                    return Err(e);
                }
                return Ok(());
            }
        }
    }
    if err.is_some() {
        f = None;
        let _ = std::fs::remove_file(&part);
    }
    drop(f);
    err.map_or(Ok(()), Err)
}

/// One tick record (REC_BYTES): the four pads and the hash.
pub fn encode_tick(pads: &[PADStatus; 4], hash: u32, o: &mut Vec<u8>) {
    for p in pads {
        o.extend_from_slice(&p.button.to_le_bytes());
        o.extend_from_slice(&[p.stickX as u8, p.stickY as u8, p.substickX as u8, p.substickY as u8, p.triggerLeft, p.triggerRight, p.analogA, p.analogB, p.err as u8, 0]);
        o.extend_from_slice(&p.extButton.to_le_bytes());
    }
    o.extend_from_slice(&hash.to_le_bytes());
}

pub fn decode_tick(d: &[u8]) -> ([PADStatus; 4], u32) {
    let mut pads = [PADStatus::zeroed(); 4];
    for (i, p) in pads.iter_mut().enumerate() {
        let b = &d[i * PAD_BYTES..(i + 1) * PAD_BYTES];
        p.button = u16::from_le_bytes([b[0], b[1]]);
        p.stickX = b[2] as i8;
        p.stickY = b[3] as i8;
        p.substickX = b[4] as i8;
        p.substickY = b[5] as i8;
        p.triggerLeft = b[6];
        p.triggerRight = b[7];
        p.analogA = b[8];
        p.analogB = b[9];
        p.err = b[10] as i8;
        p.extButton = u32::from_le_bytes([b[12], b[13], b[14], b[15]]);
    }
    let o = 4 * PAD_BYTES;
    (pads, u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]))
}

thread_local! {
    /// `--slp` on a run that rolls back (netplay): the .slp is made from the `--record` file once it is written.
    pub static SLP_AFTER: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// A rollback run's `.slp`: play its `.mrpl` back headless in a child process (the playback runs linearly, so the
/// exporter's hooks see each frame once) with `--slp`.
pub fn slp_from_replay(mrpl: &str, iso: &str) {
    let Some(spec) = SLP_AFTER.with(|c| c.borrow_mut().take()) else { return };
    if melee_platform::yougame::refuse_child("slp export") {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    log(&format!("slp: exporting {mrpl} to {spec} (headless playback)"));
    let st = std::process::Command::new(exe)
        .args(["play", "--iso", iso, "--replay", mrpl, "--headless", "--no-audio", "--slp", &spec])
        .env("MELEE_WINDOW_UNFOCUSED", "1")
        .status();
    match st {
        Ok(s) if s.success() => log("slp: export done"),
        Ok(s) => log(&format!("slp: export playback failed ({s})")),
        Err(e) => log(&format!("slp: {e}")),
    }
}

/// The play options a replay keeps (they decide the boot: intro, presets, the seeded match).
pub fn replay_args(args: &[String]) -> Vec<String> {
    // a netplay match is set up by its agreed scene (the np_scene header line), not by the peer's own --match
    let netplay = args.iter().any(|a| a == "--netplay");
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "--skip-intro" | "--teams" => out.push(a.clone()),
            "--match" if netplay => i += 1,
            // not --mods: its value is a local path (the user's folders) and goes into every .mrpl and to spectators; no
            // reader uses it (validate::replay_args_allowed drops it). The mods digest is in the netplay handshake.
            "--stocks" | "--time-secs" | "--items" | "--match" => {
                if let Some(v) = args.get(i + 1) {
                    out.push(a.clone());
                    out.push(v.clone());
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Playback state: the file's records, fed one per engine tick.
pub struct ReplayFeed {
    pub r: Replay,
    pub at: usize,
    pub hashed: u32,
    pub bad: u32,
    pub first_bad: Option<(usize, u32, u32)>,
    pub last_hash: u32,
    /// ticks hashed before (a seek back re-plays them): compared again, counted apart
    pub checked_to: usize,
    pub rehashed: u32,
    pub rebad: u32,
}

impl ReplayFeed {
    pub fn new(r: Replay) -> Self {
        ReplayFeed { r, at: 0, hashed: 0, bad: 0, first_bad: None, last_hash: 0, checked_to: 0, rehashed: 0, rebad: 0 }
    }
    pub fn check(&mut self, i: usize, got: u32) {
        let want = self.r.ticks[i].1;
        if i < self.checked_to {
            if want != 0 || got != 0 {
                self.rehashed += 1;
                self.last_hash = got;
                if want != got {
                    if self.rebad == 0 {
                        log(&format!("replay: hash mismatch at re-played tick {i}: file {want:08X}, playback {got:08X}"));
                    }
                    self.rebad += 1;
                }
            }
            return;
        }
        self.checked_to = i + 1;
        if want != 0 || got != 0 {
            self.hashed += 1;
            self.last_hash = got;
            if want != got {
                self.bad += 1;
                if self.first_bad.is_none() {
                    self.first_bad = Some((i, want, got));
                    log(&format!("replay: hash mismatch at tick {i}: file {want:08X}, playback {got:08X}"));
                }
            }
        }
    }
    pub fn summary(&self) -> String {
        format!(
            "replay: {} ticks played, {} match frames hashed, {} mismatches{}, final hash {:08X} (file {:08X}){}",
            self.at,
            self.hashed,
            self.bad,
            self.first_bad.map_or(String::new(), |b| format!(" (first at tick {})", b.0)),
            self.last_hash,
            self.r.ticks.iter().rev().find(|t| t.1 != 0).map_or(0, |t| t.1),
            if self.rehashed > 0 { format!("; after seeks {} frames re-played, {} re-play mismatches", self.rehashed, self.rebad) } else { String::new() }
        )
    }
}

// ------------------------------------------------------------------------------------------------ netplay

use melee_net::app::room::{Phase, Room, RoomEnv, RoomSettings};
use melee_net::app::scene::{parse_scene, ParsedScene};
use melee_net::net::Net;
use melee_net::rollback::{NetAdapter, NetLog};
use melee_net::session::{run_tick, InputSource, RbConfig, RbSession, SyncTest};
use melee_net::transport::{Transport, UdpTransport};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// This install's identities for the direct room: every VS fighter (`ck:N` = the external character id the
/// scenario launcher takes) and every VS stage (`ext:N`). The handshake's "global data" word is the mounted mod set
/// (`mods_hash`, described by `mods_desc`); the engine build is the separate exe word (`build_hash`).
#[derive(Clone, Default)]
pub struct PlayEnv {
    pub mods_hash: u64,
    pub mods_desc: String,
}

/// The engine build both peers must share (the sim is compared bit for bit): the git commit this exe was built from,
/// mixed with the digest of its uncommitted changes when the tree was dirty (build.rs `MELEE_GIT_DIRTY`), so two
/// builds of one commit with different local edits refuse each other instead of pairing.
pub fn build_hash() -> u64 {
    if let Some(h) = std::env::var("MELEE_NP_BUILD_HASH").ok().and_then(|v| u64::from_str_radix(&v, 16).ok()) {
        return h; // test hook: pretend to be another build
    }
    let mut h = u64::from_str_radix(&env!("MELEE_GIT_HASH").chars().filter(|c| c.is_ascii_hexdigit()).take(15).collect::<String>(), 16).unwrap_or(0);
    if let Ok(d) = u64::from_str_radix(env!("MELEE_GIT_DIRTY"), 16) {
        // keep it within the 15 hex digits the log prints; the top bit of those marks a dirty build
        h = (h ^ d.rotate_left(17)) & 0x0FFF_FFFF_FFFF_FFFF | 0x0800_0000_0000_0000;
    }
    if h == 0 {
        1
    } else {
        h
    }
}

/// "" for a clean build, "+dirty:<digest>" when it was built with uncommitted changes (for titles, logs, replay metadata).
pub fn dirty_suffix() -> &'static str {
    const D: &str = env!("MELEE_GIT_DIRTY");
    if D.is_empty() {
        ""
    } else {
        concat!("+dirty:", env!("MELEE_GIT_DIRTY"))
    }
}

/// The mounted mod set (`--mods DIR [--enable ..]`, else settings / MELEE_MODS_DIR) as the handshake's digest and
/// description: 0 / "no mods" for vanilla.
pub fn mods_identity(args: &[String]) -> Result<(u64, String), String> {
    mods_identity_mode(args, melee_data::netid::Mode::Cached)
}

/// The content identity of every mounted mod's folder (melee_data::netid): every file's bytes, not their sizes.
/// `Force` re-reads every byte (netplay connect); `Cached` trusts `<mods>/.netid-cache` (path + size + mtime).
pub fn mods_content(m: &crate::mods::Mods, mode: melee_data::netid::Mode) -> Result<Vec<melee_data::netid::ModId>, String> {
    mods_content_for(m, &m.set.order, mode)
}

fn mods_content_for(m: &crate::mods::Mods, order: &[usize], mode: melee_data::netid::Mode) -> Result<Vec<melee_data::netid::ModId>, String> {
    use melee_data::netid;
    let t0 = Instant::now();
    let mut cache = netid::Cache::load(&m.dir);
    let mut out = Vec::new();
    for &i in order {
        let md = &m.set.mods[i];
        let root = if md.payload_is_mod_dir { md.payload.clone() } else { md.payload.parent().map(|p| p.to_path_buf()).unwrap_or_default() };
        let id = md.id_str();
        out.push(netid::hash_mod(&id, &root, &mut cache, mode).map_err(|e| format!("netplay: cannot read mod {id} to hash it: {e}"))?);
    }
    cache.save();
    let n: usize = out.iter().map(|x| x.files.len()).sum();
    log(&format!("netid: {} mod(s), {n} file(s), {} read, {} from cache, {:.1} ms ({mode:?})", out.len(), cache.hashed, cache.hits, t0.elapsed().as_secs_f64() * 1e3));
    for x in &out {
        for f in &x.files {
            log(&format!("netid file {}/{} {:016x}", x.id, f.rel, f.hash));
        }
    }
    Ok(out)
}

/// Rule-4-shareable pure skin mods (no gameplay overrides, no geno.json, no non-`skins/` disc files) and stage files
/// that pass the looks-only check are cosmetic only and excluded from GD-netplay and spectate identity matching. So is
/// a pure mod of local skins, whatever its skeleton: two players with different old skins must still match, and neither
/// may learn of the other's.
fn is_cosmetic_mod(m: &crate::mods::Mods, idx: usize, iso: Option<&str>) -> bool {
    let md = &m.set.mods[idx];
    if !matches!(md.kind_str().as_str(), "skin" | "stage") || !md.anim_overrides.is_empty() || !md.script_overrides.is_empty() {
        return false;
    }
    let root = if md.payload_is_mod_dir {
        md.payload.clone()
    } else {
        md.payload.parent().map(|p| p.to_path_buf()).unwrap_or_default()
    };
    if root.join("geno.json").exists() {
        return false;
    }
    if md.kind_str() == "stage" {
        return crate::stage_check::mod_is_looks_only(&m.dir, &md.id_str(), &mut crate::stage_looks::disc_of(iso));
    }
    if !m.files_in_skins_only(idx) {
        return false;
    }
    let own = crate::skin_store::costume_sources(&root);
    let local = !own.is_empty() && own.iter().all(|s| s.is_some_and(|s| s.is_local()));
    local || crate::skin_share::mod_is_shareable(&m.dir, &md.id_str(), iso)
}

/// Thaws the netplay content lock when the session's scope ends (normal end, error or unwind).
struct NetidThaw;
impl Drop for NetidThaw {
    fn drop(&mut self) {
        melee_data::netid::thaw();
    }
}

/// `mods_identity` with an explicit cache mode; netplay connect passes `Force`.
pub fn mods_identity_mode(args: &[String], mode: melee_data::netid::Mode) -> Result<(u64, String), String> {
    let m = crate::mods::Mods::from_args(args)?;
    // the online lab: both peers must run a lab session with the same command version (a lab peer and a plain one
    // never match: one would run the match in lockstep, the other under rollback)
    let lab = args.iter().any(|a| a == "--np-lab").then(|| format!("lab cmd v{}", melee_modhost::lab::LAB_CMD_VERSION));
    let wasm = match (melee_modhost::dir_from_env().and_then(|dir| wasm_mods_identity(&dir, lab.is_some())), lab) {
        (Some(w), Some(l)) => Some(format!("{w}; {l}")),
        (None, Some(l)) => Some(l),
        (w, None) => w,
    };
    let no_mods = || {
        Ok(match wasm.as_ref() {
            None => (0, "no mods".into()),
            Some(w) => (melee_net::hash64(format!("|wasm {w}").as_bytes(), 0), format!("code mods {w}")),
        })
    };
    let Some(m) = m.filter(|m| !m.active.is_empty()) else {
        return no_mods();
    };
    let iso = crate::iso_path(args).ok();
    let order = || m.set.order.iter().copied();
    let counted: Vec<usize> = order().filter(|&idx| !is_cosmetic_mod(&m, idx, iso.as_deref())).collect();
    // a look over a file of one that counts takes the place of that file
    let kept: Vec<usize> = order().filter(|&idx| counted.contains(&idx) || m.shares_a_name(idx, &counted)).collect();
    if kept.is_empty() {
        return no_mods();
    }
    let id_strings: Vec<String> = kept.iter().map(|&idx| m.set.mods[idx].id_str()).collect();
    let ids: Vec<&str> = id_strings.iter().map(String::as_str).collect();
    // content, not path + size (the old m.set.fingerprint()): every byte of every file each mod folder contributes
    let content = mods_content_for(&m, &kept, mode)?;
    let fp = melee_data::netid::set_digest(&content);
    let mut shorts: Vec<String> = content.iter().map(|c| c.short()).collect();
    shorts.sort_by_key(|s| s.to_ascii_lowercase());
    let w = wasm.map(|w| format!("|wasm {w}")).unwrap_or_default();
    // Geno: each overlaid fighter's profile salt and each define's content id (gw_mexid.c), so two installs whose
    // geno.json differ in content (not only in the files' sizes) do not match
    let geno = melee_engine::geno_host::netplay_identity(&m.dir, &ids);
    let g = if geno != 0 { format!("|geno {geno:016x}") } else { String::new() };
    let h = melee_net::hash64(format!("{}|{fp:016x}{w}{g}", ids.join(",")).as_bytes(), 0);
    Ok((h, format!("mods {} ({fp:016x}){}{}", shorts.join(", "), w.replace("|wasm ", "; code mods "), g.replace("|geno ", "; geno "))))
}

/// This machine's slice-0 content token for the handshake (empty without Brawl content).
pub fn sse_token() -> String {
    if melee_modes::tu::explore::content_mask() == 0 { String::new() } else { melee_modes::tu::explore::content_token() }
}

/// The replay header's SSE line (`sse` meta): the GD stage pick, the mask played, the map digest.
pub fn sse_meta() -> (String, String) {
    ("sse".into(), melee_modes::tu::explore::header_token())
}

/// The gameplay codes (melee_core::codes) enter the same handshake word: both peers must run the same codes, and the
/// refusal names them. No codes leaves the word as it was (vanilla peers of older builds still match).
pub fn with_codes((h, d): (u64, String)) -> (u64, String) {
    let (w, l) = (melee_core::codes::word(), melee_core::codes::lgl_limit());
    if w == 0 {
        return (h, d);
    }
    (melee_net::hash64(format!("{h:016x}|codes {}", melee_core::codes::encode(w, l)).as_bytes(), 0), format!("{d}; gameplay codes {}", melee_core::codes::describe(w, l)))
}

/// The wasm code mods in `dir` (`MELEE_WASM_MODS`, notes/modhost.md), as "file#fnv64, ..." sorted by file name; None
/// without any. Both peers must run the same sim code mods, so they enter the handshake digest (read before boot).
/// Presentation-only mods (gd-ui-v1: they import `gd_ui` and have no sim hooks) are sim-inert and are not hashed, so a
/// different menu or HUD mod never splits two peers (wasm-ui-lab-api.md section 0). Lab mods (they import `gd_lab`)
/// are hashed in an online lab session (`lab`), where both peers must load the same Lab mods (the 2-player amendment).
fn wasm_mods_identity(dir: &std::path::Path, lab: bool) -> Option<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wasm")))
        .filter_map(|p| {
            let b = std::fs::read(&p).ok()?;
            if melee_modhost::ui::is_presentation(&b) && !(lab && melee_modhost::lab::imports_lab(&b)) {
                return None;
            }
            let h = b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &x| (h ^ x as u64).wrapping_mul(0x100_0000_01b3));
            Some(format!("{}#{:08x}", p.file_stem()?.to_string_lossy(), h as u32))
        })
        .collect();
    v.sort();
    (!v.is_empty()).then(|| v.join(", "))
}

impl melee_net::app::lobby::LobbyEnv for PlayEnv {
    fn stage_available(&self, ext: i32) -> bool {
        (1..=32).contains(&ext)
    }
    fn all_stages(&self) -> Vec<i32> {
        vec![31, 32]
    }
    fn peer_ready(&self) -> bool {
        true
    }
    fn token_for_ext(&self, ext: i32) -> String {
        format!("ext:{ext}")
    }
    fn ext_for_token(&self, t: &str) -> i32 {
        t.strip_prefix("ext:").and_then(|n| n.parse().ok()).unwrap_or(-1)
    }
}

impl RoomEnv for PlayEnv {
    fn token_for_ck(&self, ck: i32) -> String {
        format!("ck:{ck}")
    }
    fn ck_for_token(&self, tok: &str) -> i32 {
        tok.strip_prefix("ck:").and_then(|n| n.parse().ok()).unwrap_or(-1)
    }
    fn global_hash(&self) -> u64 {
        self.mods_hash
    }
    fn global_describe(&self) -> String {
        self.mods_desc.clone()
    }
    fn scene_check(&self, p: &ParsedScene) -> Result<(), String> {
        for t in [&p.host_tok, &p.guest_tok] {
            if !np_fighter_ok(self.ck_for_token(t)) {
                return Err(format!("fighter {t} is not a VS fighter"));
            }
        }
        if !(1..=32).contains(&melee_net::app::lobby::LobbyEnv::ext_for_token(self, &p.stage_tok)) {
            return Err(format!("stage {} is not a VS stage", p.stage_tok));
        }
        // the host's rules (stocks, timer, items, CPU seats) within the rules menu's ranges, the CPUs VS fighters
        if !melee_net::validate::STOCKS.contains(&p.stocks) || !(0..=99).contains(&p.minutes) || !(0..=0x3F).contains(&p.host_color) || !(0..=0x3F).contains(&p.guest_color) {
            return Err(format!("rules: {} stocks, {} minutes, colours {} {}", p.stocks, p.minutes, p.host_color, p.guest_color));
        }
        for (t, colour) in [(&p.host_tok, p.host_color), (&p.guest_tok, p.guest_color)] {
            if past_retail(t, colour) {
                return Err(format!("fighter {t} has no colour {colour}"));
            }
        }
        if p.extras.iter().any(|e| e.starts_with("np_rules=")) {
            let r = HostRules::from_scene(p).ok_or("the host's rules do not parse")?;
            melee_net::validate::check_rules(r.stocks, r.time_secs, r.items.as_deref(), &r.cpus, &np_fighter_ok).map_err(|e| format!("the host's rules: {e}"))?;
        }
        Ok(())
    }
}

/// A fighter of our netplay: a retail VS fighter, or a mounted Geno define (the mods identity check made both peers
/// mount the same).
pub fn np_fighter_ok(ck: i32) -> bool {
    (0..=25).contains(&ck) || ((34..=melee_engine::scenario::MAX_CKIND).contains(&ck) && melee_engine::geno_host::DefineBaseCK(ck) >= 0)
}

/// The host's rules as the agreed scene carries them (`;np_rules=s<stocks>,t<secs>,i<items>`, `-` = the default):
/// the guest adopts these, so the two need not pass the same options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostRules {
    pub stocks: Option<i32>,
    pub time_secs: Option<i32>,
    /// the `--items` text (`_` for spaces)
    pub items: Option<String>,
    /// CPU seats on ports 3 and 4 (`--cpu fighter[/level][,fighter[/level]]`, level 1-9, default 9): (CharacterKind,
    /// level), resolved by the host; the guest takes them from the agreed scene like the rest of the rules
    pub cpus: Vec<(i32, i32)>,
    /// The session's sim view (melee_engine view.rs: 0 = 4:3, else the wide content aspect's f32 bits): the host's,
    /// which the guest adopts for the simulation whatever its own window or display options (`v<hex>`, only when wide;
    /// no field = 4:3).
    pub view: Option<u32>,
}

impl HostRules {
    pub fn from_args(args: &[String]) -> HostRules {
        HostRules {
            stocks: arg(args, "--stocks").and_then(|s| s.parse().ok()),
            time_secs: arg(args, "--time-secs").and_then(|s| s.parse().ok()),
            items: arg(args, "--items").map(|s| s.trim().replace(' ', "_")),
            cpus: Vec::new(),
            view: None,
        }
    }
    pub fn encode(&self) -> String {
        let o = |v: &Option<String>| v.clone().unwrap_or_else(|| "-".into());
        let mut e = format!(";np_rules=s{},t{},i{}", o(&self.stocks.map(|x| x.to_string())), o(&self.time_secs.map(|x| x.to_string())), o(&self.items));
        // the CPU seats only when there are any, so a two-human scene string is what it always was
        if !self.cpus.is_empty() {
            e += &format!(",c{}", self.cpus.iter().map(|(ck, l)| format!("{ck}.{l}")).collect::<Vec<_>>().join("+"));
        }
        // the sim view only when wide, so a 4:3 scene string is what it always was
        if let Some(v) = self.view.filter(|&v| v != 0) {
            e += &format!(",v{v:08x}");
        }
        e
    }
    pub fn from_scene(p: &ParsedScene) -> Option<HostRules> {
        let v = p.extras.iter().find_map(|e| e.strip_prefix("np_rules="))?;
        let mut r = HostRules::default();
        for f in v.split(',') {
            let (k, x) = f.split_at(1.min(f.len()));
            if x == "-" || x.is_empty() {
                continue;
            }
            match k {
                "s" => r.stocks = x.parse().ok(),
                "t" => r.time_secs = x.parse().ok(),
                "i" => r.items = Some(x.to_string()),
                "v" => r.view = u32::from_str_radix(x, 16).ok(),
                "c" => {
                    r.cpus = x.split('+').map(|c| c.split_once('.').and_then(|(k, l)| Some((k.parse().ok()?, l.parse().ok()?)))).collect::<Option<Vec<_>>>()?;
                }
                _ => {}
            }
        }
        Some(r)
    }
    pub fn describe(&self) -> String {
        let cpus = if self.cpus.is_empty() { String::new() } else {
            format!(", CPUs {}", self.cpus.iter().map(|(ck, l)| format!("ck {ck} level {l}")).collect::<Vec<_>>().join(" + "))
        };
        let view = match self.view {
            Some(v) if v != 0 => format!(", sim view {}", melee_engine::view::encode_sim_view(v)),
            _ => String::new(),
        };
        format!(
            "stocks {}, time {}, items {}{cpus}{view}",
            self.stocks.map_or("default".into(), |x| x.to_string()),
            self.time_secs.map_or("default".into(), |x| format!("{x} s")),
            self.items.clone().unwrap_or_else(|| "default".into())
        )
    }
    /// `--cpu fighter[/level][,...]`: at most two seats (ports 3 and 4), level 1-9 (default 9)
    pub fn parse_cpus(spec: &str, ck_of: &dyn Fn(&str) -> Option<i32>) -> Result<Vec<(i32, i32)>, String> {
        let v = spec.split(',').map(str::trim).filter(|s| !s.is_empty()).map(|c| {
            let (name, lvl) = c.split_once('/').unwrap_or((c, "9"));
            let ck = ck_of(name).ok_or_else(|| format!("--cpu: unknown fighter '{name}'"))?;
            let l: i32 = lvl.trim_start_matches("cpu").parse().ok().filter(|l| (1..=9).contains(l)).ok_or_else(|| format!("--cpu {c}: level 1-9"))?;
            Ok((ck, l))
        }).collect::<Result<Vec<_>, String>>()?;
        if v.len() > 2 {
            return Err("--cpu: at most two CPU seats (ports 3 and 4)".into());
        }
        Ok(v)
    }
}

/// A netem-like simulated network on the inbound side of the socket (`--np-lag-ms`, `--np-jitter-ms`,
/// `--np-loss-pct`, `--np-dup-pct`, `--np-reorder-pct`): each datagram is dropped, delayed by lag + a random part of
/// the jitter, held back an extra lag/2 + 10 ms (reordered behind its successors) or delivered twice.
pub struct Degraded {
    pub inner: Box<dyn Transport>,
    pub lag: Duration,
    pub jitter: Duration,
    pub loss_pct: u32,
    pub dup_pct: u32,
    pub reorder_pct: u32,
    pub rng: u32,
    /// (release time, from, datagram, simulated arrival: the real arrival plus the hold, for the displayed round trip)
    pub q: Vec<(Instant, melee_net::transport::Addr, Vec<u8>, Instant)>,
    pub stats: [u64; 4],
}

impl Degraded {
    pub fn new(inner: Box<dyn Transport>, n: &Netem, seed: u32) -> Degraded {
        Degraded { inner, lag: n.lag, jitter: n.jitter, loss_pct: n.loss, dup_pct: n.dup, reorder_pct: n.reorder, rng: seed | 1, q: Vec::new(), stats: [0; 4] }
    }
    fn roll(&mut self) -> u32 {
        self.rng = self.rng.wrapping_mul(1664525).wrapping_add(1013904223);
        self.rng >> 8
    }
    fn delay(&mut self) -> Duration {
        let j = self.jitter.as_micros() as u32;
        let extra = if j > 0 { self.roll() % (j + 1) } else { 0 };
        self.lag + Duration::from_micros(extra as u64)
    }
}

/// The simulated network's settings.
#[derive(Clone, Copy, Debug, Default)]
pub struct Netem {
    pub lag: Duration,
    pub jitter: Duration,
    pub loss: u32,
    pub dup: u32,
    pub reorder: u32,
}

impl Netem {
    pub fn from_args(args: &[String]) -> Netem {
        let num = |k: &str| arg(args, k).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        Netem {
            lag: Duration::from_millis(num("--np-lag-ms")),
            jitter: Duration::from_millis(num("--np-jitter-ms")),
            loss: num("--np-loss-pct").min(100) as u32,
            dup: num("--np-dup-pct").min(100) as u32,
            reorder: num("--np-reorder-pct").min(100) as u32,
        }
    }
}

impl Transport for Degraded {
    fn send(&mut self, to: &melee_net::transport::Addr, data: &[u8]) -> i32 {
        self.inner.send(to, data)
    }
    fn recv(&mut self, from: &mut melee_net::transport::Addr, buf: &mut [u8]) -> i32 {
        let mut tmp = [0u8; 2048];
        loop {
            let mut a = melee_net::transport::Addr::default();
            let n = self.inner.recv(&mut a, &mut tmp);
            if n <= 0 {
                break;
            }
            let d = tmp[..n as usize].to_vec();
            if self.loss_pct > 0 && self.roll() % 100 < self.loss_pct {
                self.stats[0] += 1;
                continue;
            }
            let arrived = melee_net::transport::rx_stamp().unwrap_or_else(Instant::now);
            let pushed = Instant::now();
            let mut at = Instant::now() + self.delay();
            if self.reorder_pct > 0 && self.roll() % 100 < self.reorder_pct {
                at += self.lag / 2 + Duration::from_millis(10);
                self.stats[1] += 1;
            }
            if self.dup_pct > 0 && self.roll() % 100 < self.dup_pct {
                let at2 = Instant::now() + self.delay();
                self.q.push((at2, a, d.clone(), arrived + at2.saturating_duration_since(pushed)));
                self.stats[2] += 1;
            }
            self.q.push((at, a, d, arrived + at.saturating_duration_since(pushed)));
        }
        // the earliest due datagram (jitter and the reorder hold make the queue unordered)
        let now = Instant::now();
        let Some(i) = (0..self.q.len()).filter(|&i| self.q[i].0 <= now).min_by_key(|&i| self.q[i].0) else { return 0 };
        let (_, a, d, vat) = self.q.remove(i);
        melee_net::transport::set_rx_stamp(Some(vat));
        *from = a;
        let n = d.len().min(buf.len());
        buf[..n].copy_from_slice(&d[..n]);
        self.stats[3] += 1;
        n as i32
    }
    fn local_port(&self) -> u16 {
        self.inner.local_port()
    }
    fn thread_sender(&self) -> Option<melee_net::transport::ThreadSender> {
        self.inner.thread_sender()
    }
}

pub type Sess = RbSession<ModesGame>;

/// Whether `colour` is past a retail fighter's own: one machine's skin, which another may not have.
fn past_retail(tok: &str, colour: i32) -> bool {
    melee_net::validate::costume_count(PlayEnv::default().ck_for_token(tok)).is_some_and(|n| colour >= n as i32)
}

/// An agreed scene string as a scenario (port 1 the host's fighter, port 2 the guest's; a stock match with the time
/// limit of `minutes`).
pub fn scenario_of_scene(sc: &str) -> Result<melee_engine::scenario::Scenario, String> {
    scenario_of(&parse_scene(sc).ok_or_else(|| format!("netplay scene does not parse: {sc}"))?)
}

/// [`scenario_of_scene`] for a recording, never for a match to be played: a skin's colour, which a room now refuses,
/// becomes the fighter's first.
pub fn scenario_of_replay(sc: &str) -> Result<melee_engine::scenario::Scenario, String> {
    let mut p = parse_scene(sc).ok_or_else(|| format!("netplay scene does not parse: {sc}"))?;
    for (tok, colour) in [(&p.host_tok, &mut p.host_color), (&p.guest_tok, &mut p.guest_color)] {
        if past_retail(tok, *colour) {
            *colour = 0;
        }
    }
    scenario_of(&p)
}

fn scenario_of(p: &ParsedScene) -> Result<melee_engine::scenario::Scenario, String> {
    use melee_engine::scenario::{PlayerSpec, Scenario};
    PlayEnv::default().scene_check(p)?;
    let ck = |t: &str| PlayEnv::default().ck_for_token(t);
    let spec = |c: i32, color: i32| PlayerSpec { ckind: c, slot_type: 0, cpu_level: -1, color, team: -1, stocks: -1, handicap: -1, cpu_idle: false, sub_color: -1, spawn_pos: -1 };
    let mut players = [None; 6];
    players[0] = Some(spec(ck(&p.host_tok), p.host_color));
    players[1] = Some(spec(ck(&p.guest_tok), p.guest_color));
    // the host's CPU seats (np_rules c): ports 3 and 4, in the order given
    for (i, &(c, level)) in HostRules::from_scene(p).map(|r| r.cpus).unwrap_or_default().iter().enumerate().take(2) {
        if !np_fighter_ok(c) || !(1..=9).contains(&level) {
            return Err(format!("netplay scene: bad CPU seat ck {c} level {level}"));
        }
        players[2 + i] = Some(PlayerSpec { slot_type: 1, cpu_level: level, ..spec(c, -1) });
    }
    Ok(Scenario {
        stage: melee_net::app::lobby::LobbyEnv::ext_for_token(&PlayEnv::default(), &p.stage_tok),
        players,
        rule_match: 1,
        rule_minutes: -1,
        item_freq: -2,
        teams: 0,
        time_limit: HostRules::from_scene(p).and_then(|r| r.time_secs).map_or(p.minutes * 60, |s| s.max(1)),
        rule_stocks: p.stocks,
        friendly_fire: -1,
        pause: -1,
        onep_mode: -1,
        onep_step: -1,
        onep_level: -1, game_mode: -1, entry_state: -1,
    })
}

/// The agreed match, as the room settled it.
pub struct Agreed {
    pub scene: ParsedScene,
    pub scene_str: String,
    pub seed: u32,
    pub delay: i32,
    pub host: bool,
}

pub enum NetPhase {
    /// Booting / loading: the engine runs with neutral pads until the match scene starts.
    PreMatch,
    /// The match scene under the session.
    InMatch(Box<ModesGame>),
    /// The match is over (or the session failed); the engine is back in `RetailPlay`.
    Done,
}

#[cfg(feature = "real-net")]
#[path = "mu_play.rs"]
mod mu_play;
#[cfg(feature = "real-net")]
pub type MuBox = Box<mu_play::MuRun>;
#[cfg(not(feature = "real-net"))]
pub type MuBox = Box<()>;

pub struct NetDriver {
    /// holds the netplay content lock (melee_data::netid::freeze) for as long as this session exists
    _frozen: NetidThaw,
    pub host: bool,
    pub sess: Rc<RefCell<Sess>>,
    pub log: Rc<RefCell<NetLog>>,
    pub room: Option<Room>,
    pub net: Option<Net>,
    pub agreed: Agreed,
    /// the host's rules (the guest adopts them)
    pub host_rules: HostRules,
    pub phase: NetPhase,
    pub started_at: Option<Instant>,
    /// final hashes by session frame (start-of-frame checksums, `RbSession::checksum`)
    pub finals: Vec<(i32, u32)>,
    pub hash_out: Option<String>,
    /// frames of the session already written to the replay
    pub rec_next: i32,
    /// the end of the match: when the scene ended (session frame) and since when we linger for the peer
    pub end_frame: Option<i32>,
    pub linger: u32,
    pub error: Option<String>,
    /// for the title line: rollback count a second ago, its delta, the deepest of the last second
    last_rb: (i32, i32, i32),
    pub ticks: u64,
    pub held_ticks: u64,
    /// `--np-css`: the menus' lockstep channel
    pub ls: Option<crate::np_lockstep::Lockstep>,
    /// `--np-lab` (with --np-css): an online Lab session (`LabNetplay`). The match stays in lockstep too, and lab
    /// commands ride the lockstep stream (np_lockstep.rs MLS2).
    pub lab: bool,
    params: Option<RoomParams>,
    /// `play --slippi-mm`: the match runs over the Slippi wire (slippi_np.rs) instead of a room
    pub slippi: Option<Box<SlippiRun>>,
    /// `play --p2p-*`: a P2P Direct match over mu_net (mu_play.rs)
    pub mu: Option<MuBox>,
    /// MELEE_INPUTLAT_CSV: the input-latency probe (inputlat.rs)
    pub lat: Option<Box<crate::inputlat::LatProbe>>,
    /// matches played on this connection before the current one
    pub match_no: u32,
    /// the final hashes of the earlier matches
    pub all_finals: Vec<Vec<(i32, u32)>>,
    /// early inputs (np_early.rs): enabled for this run, and the sampler of the current match
    pub early_on: bool,
    pub early: Option<crate::np_early::EarlySender>,
    early_logged: bool,
    /// MELEE_NP_LATE_SEND=1: send the local input at the next tick's poll (the old timing, for measurements)
    late_send: bool,
}

/// What a room is opened with (kept for the rematches of `--np-css`).
pub struct RoomParams {
    host: bool,
    rcfg: RbConfig,
    timeout: u64,
    settings: RoomSettings,
    env: PlayEnv,
    /// the run's one socket (np_mux.rs): room 0, the lockstep, the rematch rooms
    mux: crate::np_mux::MuxRef,
    /// the rendezvous client below the mux (`--np-server`)
    rdv: Option<melee_net::app::rdv::RdvRef>,
    /// the guest's way to the host (direct address, or the server's introduction); the host learns the guest's
    peer: Option<melee_net::transport::Addr>,
}

/// The reason shown when the connection wait times out: the room's own status line, or (it is empty until the first
/// message arrives) what was being waited for.
pub fn timeout_reason(status: &str, host: bool, rendezvous: bool) -> String {
    if !status.trim().is_empty() {
        return status.trim().to_string();
    }
    match (host, rendezvous) {
        (true, false) => "waiting for the guest's first packet: none arrived".into(),
        (true, true) => "waiting for the guest through the rendezvous server: no guest arrived".into(),
        (false, false) => "waiting for the host's answer: no reply to our hello".into(),
        (false, true) => "waiting for the host through the rendezvous server: no answer".into(),
    }
}

/// Open a room on mux channel `ch` (HELLO / ACCEPT / the scene blob) and wait until it is connected. The first room
/// (`code`: Some for a match-code guest, "" for a match-code host) goes through the rendezvous server when there is one.
fn open_room(p: &mut RoomParams, ch: u32, code: Option<String>) -> Result<(Room, Rc<RefCell<Sess>>, Rc<RefCell<NetLog>>), String> {
    let sess: Rc<RefCell<Sess>> = Rc::new(RefCell::new(Sess::new(p.rcfg.clone())));
    let nlog = Rc::new(RefCell::new(NetLog::default()));
    let inner = Box::new(NetAdapter::new(sess.clone(), nlog.clone(), None));
    let tp: Box<dyn Transport> = Box::new(crate::np_mux::Chan { core: p.mux.clone(), ch });
    let host_port = tp.local_port();
    let mut settings = p.settings.clone();
    settings.peer = p.peer;
    let rdv = if code.is_some() { p.rdv.clone() } else { None };
    let room_code = code.filter(|c| !c.is_empty());
    let mut room = Room::begin(settings, Box::new(p.env.clone()), inner, tp, rdv, room_code, false, host_port)?;
    let tag = if p.host { "host" } else { "guest" };
    let t0 = Instant::now();
    let mut shown = String::new();
    loop {
        if t0.elapsed().as_secs() > p.timeout {
            let st = timeout_reason(&room.sh.borrow().status, p.host, p.rdv.is_some());
            let hint = if p.host {
                "nobody connected; check that the guest has your address and port, that UDP to it is allowed through the firewall / forwarded by the router, or use a match code (--np-server)"
            } else {
                "the host did not answer; check the address and port, the host's firewall / port forward, or use a match code (--np-server)"
            };
            return Err(format!("netplay {tag}: no connection after {} s ({st}): {hint}", p.timeout));
        }
        match room.phase() {
            Phase::Working => {
                room.poll();
                let c = room.code();
                if p.host && !c.is_empty() && c != shown {
                    log(&format!("netplay host: MATCH CODE {c} (give it to the other player)"));
                    shown = c;
                }
                if let Some(r) = &p.rdv {
                    for m in r.borrow_mut().log.drain(..) {
                        log(&format!("netplay {tag}: {m}"));
                    }
                }
            }
            Phase::Connected => break,
            Phase::Lobby => return Err("netplay: the peer asked for a lobby (not offered by melee play)".into()),
            _ => return Err(format!("netplay {tag}: {}", room.sh.borrow().status)),
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    if let Some(r) = p.rdv.as_ref().filter(|_| ch == 0) {
        let r = r.borrow();
        if r.have_peer && p.peer.is_none() && !p.host {
            p.peer = Some(r.peer);
        }
        log(&format!("netplay {tag}: path {}", if r.relay { "RELAYED through the server" } else { "direct (hole punched)" }));
    }
    Ok((room, sess, nlog))
}

fn arg(args: &[String], k: &str) -> Option<String> {
    args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned()
}

/// A match code: 4 characters of the server's alphabet (dashes and case ignored).
fn looks_like_code(s: &str) -> bool {
    let c: String = s.chars().filter(|c| *c != '-').collect::<String>().to_ascii_uppercase();
    c.len() == 4 && c.chars().all(|ch| melee_net::app::rdv::NP_ALPHABET.contains(ch))
}

impl NetDriver {
    /// `--netplay host [--np-port P]` / `--netplay join ADDR[:PORT] | CODE`: connect (blocking, before the window) and
    /// agree the match. The host's `--match a,b,STAGE` gives its own fighter (the first) and the stage; the guest's
    /// `--match a,..` its own fighter (the first). The host's `--stocks N` / `--time-secs S` / `--items F` are the rules
    /// (the guest adopts them). `--np-server HOST[:PORT]` = match codes through a rendezvous server (melee_relay).
    pub fn connect(args: &[String], ck_of: &dyn Fn(&str) -> Option<i32>, stage_of: &dyn Fn(&str) -> Option<i32>) -> Result<NetDriver, String> {
        use melee_net::app::rdv::{Rdv, RdvTransport};
        let mode = arg(args, "--netplay").ok_or("--netplay host|join ADDR")?;
        let host = match mode.as_str() {
            "host" => true,
            "join" => false,
            m => return Err(format!("--netplay {m}: host or join")),
        };
        let target = if host { None } else { Some(args.iter().position(|a| a == "--netplay").and_then(|i| args.get(i + 2)).cloned().ok_or("--netplay join ADDR[:PORT] or CODE")?) };
        let num = |k: &str, d: i64| arg(args, k).and_then(|s| s.parse::<i64>().ok()).unwrap_or(d);
        let (delay, auto) = crate::np_hud::parse_delay(arg(args, "--np-delay").as_deref());
        crate::np_hud::AUTO_DELAY.store(auto, std::sync::atomic::Ordering::Relaxed);
        let maxb = num("--np-rollback", 7) as i32;
        let netem = Netem::from_args(args);
        let early_on = crate::np_early::enabled(args);
        let timeout = num("--np-timeout", 60) as u64;
        let server = arg(args, "--np-server").or_else(|| std::env::var("MELEE_NP_SERVER").ok().filter(|s| !s.is_empty()));
        // the own fighter: the first of --match (default Falcon / Fox); the host's stage: the --match stage (default FD)
        let spec = arg(args, "--match").unwrap_or_else(|| if host { "falcon,fox,32".into() } else { "fox".into() });
        let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
        let ck = ck_of(parts[0]).ok_or_else(|| format!("--match: unknown fighter '{}'", parts[0]))?;
        let stage_ext = parts.iter().skip(1).find_map(|p| stage_of(p)).unwrap_or(32);
        // a GD stage (`jungle`, `lake` / `sse`) rides on Final Destination (the default ext above); the host dictates it
        let gd_pick = parts.iter().skip(1).find_map(|p| melee_modes::tu::explore::gd_by_word(p));
        let mut rules = HostRules::from_args(args);
        if host {
            if let Some(c) = arg(args, "--cpu") {
                rules.cpus = HostRules::parse_cpus(&c, ck_of)?;
            }
            // the host's sim view (its display options, decided when `play` started) is the session's
            rules.view = Some(melee_engine::view::sim_view().unwrap_or_else(melee_engine::view::local_sim_view));
        }
        let stocks = rules.stocks.unwrap_or(4);
        let minutes = rules.time_secs.map_or(8, |s| (s.max(1) + 59) / 60);
        let local_port = if host { 0 } else { 1 };
        let tag = if host { "host" } else { "guest" };
        // where the guest goes: a match code (with a server) or an address (IPv4, [IPv6], host name; port 51500 default)
        let code = match (&target, &server) {
            (Some(t), Some(_)) if looks_like_code(t) => Some(t.chars().filter(|c| *c != '-').collect::<String>().to_ascii_uppercase()),
            (None, Some(_)) => Some(String::new()),
            _ => None,
        };
        let peer = match (&target, &code) {
            (Some(t), None) => Some(melee_net::addr_resolve(t, 51500, arg(args, "--np-bind").map_or(false, |b| b.contains(':'))).map_err(|e| format!("--netplay join {t}: {e}"))?),
            _ => None,
        };
        // the socket: all interfaces (IPv4 + IPv6) unless --np-bind; the host on --np-port (default 51500), the guest on
        // --np-port or an ephemeral port
        let bind_port = num("--np-port", if host { 51500 } else { 0 }) as u16;
        let udp = match arg(args, "--np-bind") {
            Some(b) => {
                let ip: std::net::IpAddr = b.trim_matches(['[', ']']).parse().map_err(|_| format!("--np-bind {b}: not an IP address"))?;
                UdpTransport::open_at(ip, bind_port).map_err(|e| format!("bind {b} port {bind_port}: {e}"))?
            }
            None => UdpTransport::open(0, bind_port).map_err(|e| format!("bind UDP port {bind_port}: {e} (is another copy running?)"))?,
        };
        let mut udp = udp;
        // arrival stamps for the displayed round trip (what the frame polls see is unchanged)
        if let Err(e) = udp.stamp_arrivals() {
            eprintln!("melee: netplay: no arrival stamps ({e}): the ping shown includes frame-poll waits");
        }
        let port = udp.local_port();
        let v6 = udp.has_v6();
        let deg: Box<dyn Transport> = Box::new(Degraded::new(Box::new(udp), &netem, 0x1234_5678 ^ local_port as u32));
        let (rdv, base): (Option<melee_net::app::rdv::RdvRef>, Box<dyn Transport>) = match &server {
            Some(sv) => {
                let r = Rdv::new(sv, deg)?;
                if arg(args, "--np-bind").map_or(false, |b| b.contains(':')) {
                    r.borrow_mut().lan_override = Some(0); // an IPv6-only socket: no IPv4 LAN address to offer
                }
                if let Some(l) = arg(args, "--np-lan") {
                    let a = melee_net::addr_parse(&l, 1).ok_or_else(|| format!("--np-lan {l}: an IPv4 address"))?;
                    r.borrow_mut().lan_override = Some(a.ip);
                }
                r.borrow_mut().force_relay = args.iter().any(|a| a == "--np-relay");
                log(&format!("netplay {tag}: rendezvous server {}", r.borrow().srv));
                (Some(r.clone()), Box::new(RdvTransport(r)))
            }
            None => (None, deg),
        };
        if host {
            log(&format!(
                "netplay: hosting on UDP port {port} ({}), waiting for the guest{}",
                match arg(args, "--np-bind") { Some(b) => format!("bound to {b}"), None => format!("all interfaces, {}", if v6 { "IPv4 and IPv6" } else { "IPv4" }) },
                if server.is_some() { " (match code from the server)" } else { "; the guest joins YOUR-PUBLIC-IP:PORT (UDP port forwarded) or YOUR-LAN-IP:PORT" }
            ));
        } else if let Some(p) = &peer {
            log(&format!("netplay: joining {p} from UDP port {port}"));
        } else {
            log(&format!("netplay: joining match code {} from UDP port {port}", code.clone().unwrap_or_default()));
        }
        // connect: every byte re-read (the cache is never trusted here), then the files are locked: no hot reload may
        // change what was hashed until this session ends (`_frozen` lives in the NetDriver: dropping the session, or an error return here, thaws)
        let (mods_hash, mods_desc) = with_codes(mods_identity_mode(args, melee_data::netid::Mode::Force)?);
        melee_data::netid::freeze();
        let _frozen = NetidThaw;
        let env = PlayEnv { mods_hash, mods_desc: mods_desc.clone() };
        log(&format!("netplay {tag}: build {:015x}{}, {mods_desc}", build_hash(), dirty_suffix()));
        let mut rp = RoomParams {
            host,
            rcfg: RbConfig { net: true, local_port, delay, maxb, src: InputSource::Live, ..RbConfig::default() },
            timeout,
            settings: RoomSettings {
                host,
                ck,
                color: num("--np-color", 0) as i32,
                stocks,
                minutes,
                delay,
                stage_ext,
                use_lobby: false,
                peer,
                name: arg(args, "--np-name").unwrap_or_default(),
                seed: arg(args, "--np-seed").and_then(|s| s.parse().ok()),
                exe_hash: build_hash(),
                scene_extra: if host { rules.encode() } else { String::new() },
                caps: if early_on { melee_net::early::CAP_EARLY } else { 0 },
                // gw_Netplay: this peer's fighter-controls word for its fighter
                controls: melee_engine::fighter_controls::Get(0, ck as i32),
                // slice 0: this peer's Brawl content (the host ANDs both and dictates the result); waits for the map
                // loaders, before any match
                sse: sse_token(),
                sse_pick: if host { gd_pick.unwrap_or(0) } else { 0 },
                ..RoomSettings::default()
            },
            env,
            mux: crate::np_mux::new(base),
            rdv,
            peer,
        };
        let t0 = Instant::now();
        let (room, sess, nlog) = open_room(&mut rp, 0, code)?;
        let (scene_str, seed, adelay) = {
            let b = room.sh.borrow();
            (b.scene.clone(), b.seed, b.s.delay)
        };
        let scene = parse_scene(&scene_str).ok_or_else(|| format!("netplay: the agreed scene does not parse: {scene_str}"))?;
        // slice 0: both peers play the host's `;sse=pick.mask` (the AND of the two machines' content); no extra = none
        let sse = scene.extras.iter().find_map(|e| e.strip_prefix("sse=")).and_then(|v| {
            let (p, m) = v.split_once('.')?;
            Some((i32::from_str_radix(p, 16).ok()?, u32::from_str_radix(m, 16).ok()?))
        });
        melee_modes::tu::explore::apply_netplay(sse);
        log(&format!("netplay {tag}: content {}", melee_modes::tu::explore::header_token()));
        // both peers freeze the same words: player 1 the host's, player 2 the guest's (the room's agreed `J` pair)
        melee_engine::fighter_controls::set_session(melee_engine::fighter_controls::Session::Netplay(room.sh.borrow().controls));
        log(&format!("netplay {tag}: match agreed after {:.2}s: \"{scene_str}\" (seed {seed}, delay {adelay}, rollback window {maxb})", t0.elapsed().as_secs_f32()));
        let host_rules = HostRules::from_scene(&scene).unwrap_or_default();
        // the sim view: the host's (no field = 4:3), whatever this peer's window; the picture is fitted locally
        let view = host_rules.view.unwrap_or(0);
        if !host && melee_engine::view::sim_view().unwrap_or_else(melee_engine::view::local_sim_view) != view {
            log(&format!("netplay guest: the host's sim view {} wins (yours: {}); the picture is fitted to your window", melee_engine::view::encode_sim_view(view), melee_engine::view::encode_sim_view(melee_engine::view::sim_view().unwrap_or(0))));
        }
        melee_engine::view::set_sim_view(view);
        log(&format!("netplay {tag}: sim view {}", melee_engine::view::encode_sim_view(view)));
        if !host {
            let mine = HostRules { view: host_rules.view, ..rules.clone() };
            if mine != HostRules::default() && (HostRules { view: None, ..mine.clone() }) != (HostRules { view: None, ..host_rules.clone() }) {
                log(&format!("netplay guest: the host's rules win: {} (yours: {})", host_rules.describe(), rules.describe()));
            } else {
                log(&format!("netplay guest: the host's rules: {}", host_rules.describe()));
            }
        }
        sess.borrow_mut().set_delay(adelay);
        // --np-css: the character / stage select and the results run in lockstep (mux channel 1), and every match after
        // the first is a new room on mux channel 2 + k
        let lab = args.iter().any(|a| a == "--np-lab");
        let css = lab || args.iter().any(|a| a == "--np-css");
        let ls = css.then(|| {
            let tp: Box<dyn Transport> = Box::new(crate::np_mux::Chan { core: rp.mux.clone(), ch: 1 });
            let mut l = crate::np_lockstep::Lockstep::new(tp, rp.peer, host, adelay.max(1) as u32);
            l.lab = lab;
            l
        });
        if lab {
            log(&format!("netplay {tag}: online lab (LabNetplay): the match runs in lockstep, lab commands v{} ride the input stream", melee_modhost::lab::LAB_CMD_VERSION));
        }
        Ok(NetDriver {
            _frozen,
            host,
            sess,
            log: nlog,
            room: Some(room),
            net: None,
            agreed: Agreed { scene, scene_str: scene_str.clone(), seed, delay: adelay, host },
            host_rules,
            phase: NetPhase::PreMatch,
            started_at: None,
            finals: Vec::new(),
            hash_out: arg(args, "--np-hash-out"),
            rec_next: FIRST,
            end_frame: None,
            linger: 0,
            error: None,
            last_rb: (0, 0, 0),
            ticks: 0,
            held_ticks: 0,
            ls,
            lab,
            params: Some(rp),
            slippi: None,
            mu: None,
            lat: None,
            match_no: 0,
            all_finals: Vec::new(),
            early_on,
            early: None,
            early_logged: false,
            late_send: std::env::var("MELEE_NP_LATE_SEND").map_or(false, |v| v == "1"),
        })
    }

    /// `--np-css`: the menus run in lockstep (np_lockstep.rs).
    pub fn css(&self) -> bool {
        self.ls.is_some()
    }

    /// The player's port in the match.
    pub fn local_port(&self) -> usize {
        self.sess.borrow().cfg.local_port
    }

    /// The match after the first (`--np-css`): a new room (and session) on the next mux channel of the same socket; both
    /// peers get here on the same lockstep frame (the VS scene's first frame). Blocking, like the first connection.
    pub fn next_room(&mut self) -> Result<(), String> {
        self.match_no += 1;
        if self.match_no > 250 {
            return Err("netplay: too many matches on one connection".into());
        }
        if self.host && crate::np_hud::AUTO_DELAY.load(std::sync::atomic::Ordering::Relaxed) {
            // --np-delay auto: this match's delay from the ping of the last one (the guest adopts the host's)
            let d = crate::np_hud::auto_delay(self.net.as_ref().map_or(0, |n| n.rtt_ms()));
            log(&format!("netplay host: auto delay {d} for match {}", self.match_no + 1));
            let p = self.params.as_mut().ok_or("netplay: no room parameters")?;
            p.settings.delay = d;
            p.rcfg.delay = d;
        }
        let t0 = Instant::now();
        let (room, sess, nlog) = open_room(self.params.as_mut().ok_or("netplay: no room parameters")?, 2 + self.match_no, None)?;
        let adelay = room.sh.borrow().s.delay;
        sess.borrow_mut().set_delay(adelay);
        log(&format!("netplay {}: match {} connected after {:.2}s", self.tag(), self.match_no + 1, t0.elapsed().as_secs_f32()));
        self.all_finals.push(std::mem::take(&mut self.finals));
        self.sess = sess;
        self.log = nlog;
        self.room = Some(room);
        self.net = None;
        self.started_at = None;
        self.rec_next = FIRST;
        self.end_frame = None;
        self.linger = 0;
        self.last_rb = (0, 0, 0);
        self.early = None;
        self.early_logged = false;
        Ok(())
    }

    pub fn scene_string(&self) -> String {
        self.agreed.scene_str.clone()
    }

    /// The match scene began: hand the session the game, release the room (loaded, ready).
    pub fn begin_match(&mut self, e: Engine) {
        self.sess.borrow_mut().scene_begin(SCENE_VS as i32);
        if let Some(mut room) = self.room.take() {
            room.release();
            self.net = room.net.take();
        }
        melee_engine::geno_host::net_begin();
        let mut g = ModesGame::new(e);
        // MELEE_NP_TEST_START_DELAY_MS=<ms>: this peer "loads" the match that much longer before its first frame (the
        // wait screen's engine-pair test: the other side holds its start as against a Slippi Dolphin)
        if let Some(ms) = std::env::var("MELEE_NP_TEST_START_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
            log(&format!("netplay: test start delay {ms} ms"));
            std::thread::sleep(Duration::from_millis(ms));
        }
        if let Some(sr) = self.slippi.as_mut() {
            let mut s = self.sess.borrow_mut();
            s.set_local_port(sr.local_port as usize);
            s.set_delay(sr.delay);
            g.slippi = Some(Box::new(SlippiSim { chars: sr.chars, ports: Some((sr.local_port as usize, sr.remote_port as usize)), ..Default::default() }));
            sr.link.start_game();
            sr.loop_t = Some(Instant::now());
        }
        #[cfg(feature = "real-net")]
        if self.mu.is_some() {
            self.begin_mu(&mut g);
        }
        self.phase = NetPhase::InMatch(Box::new(g));
        log(&format!("netplay {}: match scene, waiting for the peer", self.tag()));
    }

    pub fn tag(&self) -> &'static str {
        if self.host { "host" } else { "guest" }
    }

    fn fail(&mut self, msg: String) {
        if self.error.is_none() {
            log(&format!("netplay {}: ERROR: {msg}", self.tag()));
            self.error = Some(msg);
        }
    }

    /// Right after the game read the controllers for a tick (retail_flow `tick`): start the early-inputs sampler
    /// once the match runs with a peer that announced them, and tell it this tick's poll.
    pub fn pre_tick(&mut self, pads: &melee_platform::PadSystem) {
        if let Some(l) = self.lat.as_mut() {
            l.sample_us = crate::inputlat::now_us(); // the controllers were read just before this call
        }
        #[cfg(feature = "real-net")]
        if self.mu.is_some() {
            self.pre_tick_mu(pads);
            return;
        }
        if let Some(sr) = self.slippi.as_mut() {
            // the scene boot: keep the ENet link serviced (acks, pings) until the match takes it
            if !matches!(self.phase, NetPhase::InMatch(_)) {
                sr.link.poll();
                crate::chat::pump(&mut sr.link);
                return;
            }
            // early inputs over the Slippi wire (Melee Unlocked's 0xE1): with a peer that announced them, the sampler
            // sends this side's controller changes between polls; its early pads predict (tick_slippi)
            if !self.early_on || self.end_frame.is_some() || !sr.link.early_both() {
                return;
            }
            let tag = if self.host { "decider" } else { "guest" };
            self.sess.borrow_mut().hints_on = true;
            // the send path follows the link the pads use (the decider switches to the one the peer's pads arrive on)
            let link = sr.link.active_link();
            if self.early.is_none() || link != sr.early_link {
                sr.early_link = link;
                let tx = sr.link.early_tx();
                if tx.is_none() && !self.early_logged {
                    self.early_logged = true;
                    log(&format!("netplay {tag}: early inputs: no thread send path; receiving only"));
                }
                *sr.early_tx.lock().unwrap() = tx;
                if self.early.is_none() {
                    log(&format!("netplay {tag}: early inputs on with the peer (Slippi wire, 0xE1)"));
                    self.early = Some(crate::np_early::EarlySender::start_slippi(pads.sampler(), sr.early_tx.clone(), FIRST));
                } else {
                    log(&format!("netplay {tag}: early inputs follow the match's link to ENet peer {link:?}"));
                }
            }
            // the test lead (MELEE_TEST_EARLY_LEAD_MS): the Slippi match takes its script by game frame inside this
            // tick (np_script_in), after this call, so the pad of the NEXT tick's frame is the script's second frame
            // from here (a copy of the script stepped twice; only with the test switch set)
            static LEAD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            let next = if *LEAD.get_or_init(|| std::env::var_os("MELEE_TEST_EARLY_LEAD_MS").is_some()) {
                pads.script.as_ref().map(|sc| {
                    let mut sc = sc.clone();
                    let mut st = [PADStatus::zeroed(); melee_platform::pad::PAD_CHANMAX];
                    sc.apply(&mut st);
                    st = [PADStatus::zeroed(); melee_platform::pad::PAD_CHANMAX];
                    sc.apply(&mut st);
                    st[0]
                })
            } else {
                None
            };
            if let Some(e) = self.early.as_mut() {
                e.note_poll(next);
            }
            return;
        }
        if !self.early_on || !matches!(self.phase, NetPhase::InMatch(_)) || self.end_frame.is_some() {
            return;
        }
        if self.early.is_none() {
            let Some(net) = self.net.as_ref().filter(|n| n.started()) else { return };
            if net.peer_caps() & melee_net::early::CAP_EARLY == 0 {
                if !self.early_logged {
                    self.early_logged = true;
                    log(&format!("netplay {}: early inputs off for this match: the peer does not announce them", self.tag()));
                }
                return;
            }
            let Some(tx) = self.params.as_ref().and_then(|p| p.mux.borrow().thread_sender()) else {
                if !self.early_logged {
                    self.early_logged = true;
                    log(&format!("netplay {}: early inputs off: no thread send path", self.tag()));
                }
                return;
            };
            let port = if self.host { 0 } else { 1 };
            self.sess.borrow_mut().hints_on = true;
            self.early = Some(crate::np_early::EarlySender::start(pads.sampler(), tx, net.peer_addr(), self.match_no as u8, port));
        }
        let next = pads.script.as_ref().and_then(|s| s.peek_next()).map(|g| {
            let mut p = PADStatus::zeroed();
            p.button = g.buttons;
            p.stickX = g.sx;
            p.stickY = g.sy;
            p.triggerLeft = g.tl;
            p.triggerRight = g.tr;
            p
        });
        if let Some(e) = self.early.as_mut() {
            e.note_poll(next);
        }
    }

    /// The early pads that came in: to the session, as predictions for the remote port.
    fn take_hints(&mut self) {
        let remote = if self.host { 1u8 } else { 0 };
        let mut s = self.sess.borrow_mut();
        if !s.hints_on {
            return;
        }
        let Some(p) = self.params.as_ref() else { return };
        while let Some(d) = p.mux.borrow_mut().take(crate::np_mux::EARLY_CH) {
            if let Some((ch, target, port, pad)) = melee_net::early::decode(&d) {
                if ch == self.match_no as u8 && port == remote {
                    s.submit_hint(remote as usize * 2, target, &pad);
                }
            }
        }
    }

    /// One render tick in the match: the network, the local pad, the session's frames. Returns false while the session
    /// holds (not started yet).
    pub fn tick_match(&mut self, local: &PADStatus, rec: Option<&mut Recorder>) -> bool {
        self.ticks += 1;
        if !matches!(self.phase, NetPhase::InMatch(_)) {
            return false;
        }
        if self.slippi.is_some() {
            let _ = rec;
            return self.tick_slippi(local);
        }
        #[cfg(feature = "real-net")]
        if self.mu.is_some() {
            return self.tick_mu(local);
        }
        let Some(net) = self.net.as_mut() else {
            self.error = Some("no connection".into());
            return false;
        };
        NetAdapter::tick(net, &self.sess);
        if matches!(net.state(), melee_net::net::State::Refused | melee_net::net::State::Dead) {
            let r = net.last_reason().to_string();
            if self.end_frame.is_none() {
                self.fail(format!("connection lost: {r} (the other player quit, or the network dropped)"));
            }
            return false;
        }
        if !net.started() {
            self.held_ticks += 1;
            return false;
        }
        if self.started_at.is_none() {
            self.started_at = Some(Instant::now());
            if !self.host {
                if let Some(rc) = net.remote_config() {
                    self.sess.borrow_mut().set_delay(rc.input_delay as i32);
                }
            }
            log(&format!("netplay {}: started (delay {}, match {}, stage ext {})", if self.host { "host" } else { "guest" }, self.sess.borrow().cfg.delay, self.match_no + 1, unsafe { melee_world::tu::stage::Stage_80225194() }));
        }
        self.take_hints();
        let NetPhase::InMatch(g) = &mut self.phase else { return false };
        let mut s = self.sess.borrow_mut();
        let p = local;
        s.pad_latch(0, p.button as i32, p.stickX as i32, p.stickY as i32, p.substickX as i32, p.substickY as i32, p.triggerLeft as i32, p.triggerRight as i32, p.analogA as i32, p.analogB as i32, 0);
        run_tick(&mut s, g, None);
        melee_engine::geno_host::net_confirmed(s.confirmed_frame());
        if let Some(e) = self.early.as_mut() {
            let slot = if self.host { 0 } else { 2 };
            let newest = s.current_frame() + s.cfg.delay + 1;
            let ss = &*s;
            e.after_tick(newest, &|f| {
                ss.local_input_for_send(slot, f).map(|i| {
                    let mut b = [0u8; melee_net::NP_PAYLOAD];
                    melee_net::np_encode(&i, &mut b);
                    b
                })
            });
        }
        // send this tick's local input now, not at the next tick's poll (the callbacks borrow the session)
        let cur = s.current_frame();
        drop(s);
        // MELEE_NP_LATE_SEND=1 (tests): the old timing, sent at the next tick's poll
        if let (false, Some(net)) = (self.late_send, self.net.as_mut()) {
            net.send_local_now(cur);
        }
        let NetPhase::InMatch(g) = &mut self.phase else { return false };
        let s = self.sess.borrow_mut();
        // final checksums (start of frame f = the state after frame f - 1)
        let next = self.finals.last().map_or(FIRST, |x| x.0 + 1);
        for fr in next..=s.current_frame() {
            let h = s.checksum(fr);
            if h == 0 {
                break;
            }
            self.finals.push((fr, h));
        }
        // the replay: confirmed frames with their final inputs and the hash after them
        if let Some(rec) = rec {
            while self.rec_next < s.current_frame() {
                let fr = self.rec_next;
                let h = s.checksum(fr + 1);
                if h == 0 || fr > s.confirmed_frame() {
                    break;
                }
                let mut pads = [PADStatus::zeroed(); 4];
                for (port, pd) in pads.iter_mut().enumerate() {
                    *pd = pad_of(&if port < 2 { s.input_any(port, fr).copied() } else { None }, port);
                }
                rec.push(pads, h);
                self.rec_next += 1;
            }
        }
        let lg = self.log.borrow();
        if let Some(&(f, a, b)) = lg.desyncs.first() {
            let m = format!("DESYNC at frame {} (game frame {}): local hash {a:08X}, peer hash {b:08X}", f, f - FIRST);
            drop(lg);
            drop(s);
            self.fail(m);
            return true;
        }
        if s.stats.desyncs > 0 {
            drop(lg);
            drop(s);
            self.fail("DESYNC: a correction's snapshot was gone (rolled back past the window)".into());
            return true;
        }
        drop(lg);
        // the match's end: the scene ended on a frame every input of which is confirmed
        if g.e.ended {
            let endf = g.frame();
            if s.confirmed_frame() >= endf && self.finals.last().map_or(false, |x| x.0 >= endf) {
                self.end_frame.get_or_insert(endf);
            }
        }
        true
    }

    /// The match is over: the frames the replay has not taken yet, through the one the scene ended on (it has no
    /// start-of-next-frame checksum, so `tick_match` never records it), each with the hash after it; `last` is the
    /// engine's hash after the end frame.
    pub fn flush_rec(&mut self, rec: &mut Recorder, last: u32) {
        let Some(endf) = self.end_frame else { return };
        let s = self.sess.borrow();
        while self.rec_next <= endf {
            let fr = self.rec_next;
            let h = if fr == endf { last } else { s.checksum(fr + 1) };
            let mut pads = [PADStatus::zeroed(); 4];
            for (port, pd) in pads.iter_mut().enumerate() {
                *pd = pad_of(&if port < 2 { s.input_any(port, fr).copied() } else { None }, port);
            }
            rec.push(pads, h);
            self.rec_next += 1;
        }
    }

    /// Ticks to keep polling after the end (the peer still needs our last inputs and checksums).
    pub fn lingering(&mut self) -> bool {
        if self.end_frame.is_some() {
            self.linger += 1;
            return self.linger < 90;
        }
        false
    }

    /// A read-only snapshot for the HUD overlay (np_hud.rs).
    pub fn hud(&self) -> crate::np_hud::NetHud {
        let s = self.sess.borrow();
        let st = s.stats;
        let net = self.net.as_ref().or_else(|| self.room.as_ref().and_then(|r| r.net.as_ref()));
        let phase = if self.error.is_some() {
            "error"
        } else if self.end_frame.is_some() {
            "match over"
        } else if self.started_at.is_some() {
            "match"
        } else if matches!(self.phase, NetPhase::InMatch(_)) {
            "connecting"
        } else {
            "menus"
        };
        crate::np_hud::NetHud {
            host: self.host,
            ping_ms: self.slippi.as_ref().map_or_else(|| net.map_or(0, |n| n.net_rtt_ms()), |sr| (sr.shown_ping_us() / 1000) as u32),
            auto_rtt_ms: net.map_or(0, |n| n.rtt_ms()),
            silent_ms: net.map_or(0, |n| n.silent_ms()),
            delay: s.cfg.delay,
            auto: crate::np_hud::AUTO_DELAY.load(std::sync::atomic::Ordering::Relaxed),
            rollbacks: st.rollbacks,
            resim: st.resim,
            depth_max: st.depth_max,
            stall_ticks: st.stall_ticks,
            phase,
            frame: self.started_at.map(|_| s.current_frame() - FIRST),
            lockstep: self.ls.as_ref().filter(|_| phase == "menus").map(|l| (l.frame, l.stalls)),
            error: self.error.clone(),
        }
    }

    /// The match start held for the peer's first inputs: for how long, and whether the link has a ping (the peer is
    /// there, still loading). Display only (the wait screen, retail_flow `WaitScreen`).
    pub fn start_wait(&self) -> Option<(std::time::Duration, bool)> {
        let s = self.sess.try_borrow().ok()?;
        let d = s.start_wait()?;
        let ping = match &self.slippi {
            Some(sr) => sr.shown_ping_us() > 0,
            None => self.net.as_ref().is_some_and(|n| n.net_rtt_ms() > 0),
        };
        Some((d, ping || s.link_ping_ms > 0))
    }

    /// The MELEE_SHOW_FPS title line part.
    pub fn status(&mut self) -> String {
        let s = self.sess.borrow();
        let st = s.stats;
        let ping = match &self.slippi {
            Some(sr) => (sr.shown_ping_us() / 1000) as u64,
            None => self.net.as_ref().map_or(0, |n| n.net_rtt_ms() as u64),
        };
        let d = st.rollbacks - self.last_rb.0;
        self.last_rb = (st.rollbacks, d, st.depth_max);
        let state = if let Some(e) = &self.error {
            format!("ERROR {}", e.chars().take(48).collect::<String>())
        } else if self.started_at.is_none() {
            "connecting".into()
        } else if self.end_frame.is_some() {
            "match over".into()
        } else {
            format!("frame {}", s.current_frame() - FIRST)
        };
        format!("netplay {} | ping {ping} ms | delay {} | rollbacks {d}/s (total {}, max {} frames) | {state}", self.tag(), s.cfg.delay, st.rollbacks, st.depth_max)
    }

    pub fn summary(&self) -> String {
        let s = self.sess.borrow();
        let st = s.stats;
        let lg = self.log.borrow();
        // a Slippi-wire match keeps its final checksums (by online frame) and its link in the SlippiRun, not in
        // `finals` / `net` (empty there: the line said "0 final hashes ... ping 0 ms")
        let (nfin, last_fin, ping_ms, sync) = match &self.slippi {
            Some(sr) => (
                sr.finals.len(),
                sr.finals.keys().next_back().map_or(-1, |&k| k - 2),
                (sr.shown_ping_us() / 1000) as u64,
                format!(
                    "; Slippi: compared {} ({} soft, {} HARD); start hold {} ticks; stall runs {} (longest {} ticks); time sync ({} rule) held {} advanced {} frames, speed {:.4}..{:.4} ({} changes)",
                    sr.compared, sr.soft, sr.hard, st.start_hold, st.stall_runs, st.stall_max, sr.ts.rule.name(), sr.ts.held, sr.ts.advanced, sr.ts.speed_min, sr.ts.speed_max, sr.ts.nudges
                ),
            ),
            None => (self.finals.len(), self.finals.last().map_or(-1, |x| x.0 - 1 - FIRST), self.net.as_ref().map_or(0, |n| n.net_rtt_ms() as u64), String::new()),
        };
        format!(
            "netplay {}: {} final hashes (through game frame {}), rollbacks {} (max depth {}, resim {}), stalls {}, waits {}, session desyncs {}, checksum desyncs {}, ping {} ms, input arrived {:.2} frames after due; net {:?}{}",
            self.tag(),
            nfin,
            last_fin,
            st.rollbacks,
            st.depth_max,
            st.resim,
            st.stall_ticks,
            st.waits,
            st.desyncs,
            lg.desyncs.len(),
            ping_ms,
            if st.arrive_n > 0 { st.arrive_sum as f64 / st.arrive_n as f64 } else { 0.0 },
            self.net.as_ref().map(|n| n.stats()),
            sync
        ) + &self.early_summary(&s)
    }

    fn early_summary(&self, s: &Sess) -> String {
        if !s.hints_on {
            return format!("; early inputs {}", if self.early_on { "not used (peer without them)" } else { "off" });
        }
        let h = s.hint_stats;
        let t = s.hint_trust.iter().find(|t| t.guesses > 0).copied().unwrap_or_default();
        let snd = self.early.as_ref().map(|e| e.stats()).unwrap_or_default();
        format!(
            "; early inputs: sent {} changes ({} follow-ups, {} after a skip, {} packets, {} samples), received {}, predicted {} frames from them: right {} wrong {} (helped {}, hurt {}); repeat-last right {} wrong {}{}",
            snd.changes, snd.follow_ups, snd.resent_after_skip, snd.packets, snd.samples, h.received, h.predicted, h.right, h.wrong, h.helped, h.hurt, h.plain_right, h.plain_wrong,
            if t.distrusted { format!("; the peer's early pads were IGNORED (wrong {} of {})", t.wrong, t.guesses) } else { String::new() }
        )
    }

    /// The run ends while a match is still going (`--max-frames`, a closed window): its evidence is written all the
    /// same, the end-of-match summary and the hash CSVs, as the normal end does.
    pub fn write_evidence_at_exit(&self) {
        if !matches!(self.phase, NetPhase::InMatch(_)) {
            return;
        }
        log(&format!("netplay {}: the run ended mid-match; writing the evidence", self.tag()));
        log(&self.summary());
        self.write_hashes();
        if let Some(sr) = &self.slippi {
            sr.write_out();
        }
    }

    pub fn write_hashes(&self) {
        if let Some(p) = &self.hash_out {
            let mut t = String::from("frame,hash\n");
            // match k > 0 of an --np-css connection: its frames are keyed k * 1000000 + frame
            for (k, fin) in self.all_finals.iter().chain(std::iter::once(&self.finals)).enumerate() {
                for &(f, h) in fin {
                    t += &format!("{},{:08X}\n", k as i64 * 1_000_000 + (f - 1 - FIRST) as i64, h);
                }
            }
            // a Slippi-wire match: its final checksums by online frame
            if let Some(sr) = &self.slippi {
                for (&f, &h) in &sr.finals {
                    t += &format!("{f},{h:08X}\n");
                }
            }
            if let Err(e) = std::fs::write(p, t) {
                log(&format!("{p}: {e}"));
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------ Slippi wire

/// The round trip to show: the live ENet figure, else the newest one seen (the link's own reads 0 once it closed).
pub fn shown_ping(live_us: i64, seen_us: i64) -> i64 {
    if live_us > 0 { live_us } else { seen_us.max(0) }
}

/// A rendered match over the Slippi wire (`play --slippi-mm ...`): the headless `slippi-netplay` frame loop's network
/// half, driven one render tick at a time by the retail flow (the window, renderer, audio and pads stay the game's).
pub struct SlippiRun {
    pub link: melee_net::slippi::Client,
    pub local_port: u8,
    pub remote_port: u8,
    pub delay: i32,
    pub chars: [u32; 4],
    rnd: u32,
    last_sent: i32,
    last_local: i32,
    finals: std::collections::BTreeMap<i32, u32>,
    compared: u32,
    compared_upto: i32,
    soft: u32,
    hard: u32,
    /// StartEngineLoop.asm's desync check (frames > 84 only; a Hard ends the game and stops the check)
    watch: melee_core::slippi_online::DesyncWatch,
    /// time sync (melee_net::time_sync): holds when ahead, extra frames when behind; local pacing only
    ts: melee_net::time_sync::TimeSync,
    last_rx: Option<Instant>,
    pub loop_t: Option<Instant>,
    /// test hooks: stop after this many final checksums, write them here (`frame,checksum`, as slippi-netplay --out),
    /// the session's pad generator instead of the local pad
    frames: Option<i32>,
    out: Option<String>,
    padgen: Option<u32>,
    /// `--padgen bot[:SEED]` (MELEE_SLIPPI_NP_PADGEN=bot): the test-only pad bot plays this side (pad_bot.rs)
    /// shared with the session's `frame_input` (a catch-up frame live_sample reaches first gets the same pad)
    #[cfg(feature = "pad-bot")]
    bot: Option<std::rc::Rc<std::cell::RefCell<crate::pad_bot::Feed>>>,
    #[cfg(feature = "pad-bot")]
    bot_fi: bool,
    /// test hook `MELEE_NP_START_AT=N`: Start held on online frames N..N+3, logged once (a field, not a static: the
    /// rollback snapshot covers every static, so a static flag rewinds with the game and logs again)
    start_at: Option<i32>,
    start_logged: bool,
    /// test hook `MELEE_NP_LRAS_AT=N`: this side's client pause, then L+R+A+Start (a quit-out)
    lras_at: Option<i32>,
    done_at: Option<Instant>,
    /// the peer is gone (ENet disconnect, a dead link, or silence): Slippi's ODB_IS_DISCONNECTED. The game ends through
    /// FN_END_GAME as a quit-out by this player (StartEngineLoop.asm 258-294) instead of failing the run
    disc: Option<String>,
    /// early inputs: the sampler's send path, and the link it was made for
    early_tx: std::sync::Arc<std::sync::Mutex<Option<melee_net::slippi::EarlyTx>>>,
    early_link: Option<usize>,
    /// the newest non-zero ENet round trip (us): the link's own figure resets with the peer entry when the link closes,
    /// which is before the end-of-match summary is written (the host, closing first, read 0 ms)
    ping_seen_us: i64,
    /// tick work (poll + session frames + send): max, and ticks over 16 ms
    work_max_us: u64,
    work_slow: u32,
    work_n: u64,
}

impl NetDriver {
    /// The tick clock's rate off 1.0 in ppm (Slippi's speed nudge, `melee_net::time_sync`): non-zero only while a
    /// Slippi-wire match is running. Pacing only: the main loop still runs one tick per due slot.
    pub fn tick_speed_ppm(&self) -> i32 {
        match (&self.phase, self.slippi.as_ref()) {
            (NetPhase::InMatch(_), Some(sr)) if self.end_frame.is_none() && self.error.is_none() && sr.done_at.is_none() => sr.ts.speed_ppm(),
            _ => 0,
        }
    }

    /// A Slippi-wire match's checksum comparisons so far: (soft, hard) desyncs (Hero's "Desync Risk" / "DESYNC DETECTED").
    pub fn slippi_desyncs(&self) -> Option<(u32, u32)> {
        #[cfg(feature = "real-net")]
        if self.mu.is_some() {
            return self.mu_desyncs();
        }
        self.slippi.as_ref().map(|sr| (sr.soft, sr.hard))
    }
}

impl SlippiRun {
    /// `--slippi-out`: the final checksums (`frame,checksum`)
    pub fn write_out(&self) {
        if let Some(p) = &self.out {
            let mut t = String::from("frame,checksum
");
            for (f, v) in &self.finals {
                t += &format!("{f},{v:08X}
");
            }
            if let Err(e) = std::fs::write(p, t) {
                log(&format!("{p}: {e}"));
            }
        }
    }

    fn note_ping(&mut self) {
        let p = self.link.net_ping_us();
        if p > 0 {
            self.ping_seen_us = p;
        }
    }
    pub fn shown_ping_us(&self) -> i64 {
        shown_ping(self.link.net_ping_us(), self.ping_seen_us)
    }
}

impl NetDriver {
    /// The pad bot plays this match's local side (`--slippi-padgen bot`): it feeds the session itself.
    pub fn bot_drives(&self) -> bool {
        #[cfg(feature = "pad-bot")]
        return self.slippi.as_ref().is_some_and(|s| s.bot.is_some());
        #[cfg(not(feature = "pad-bot"))]
        false
    }

    /// `play --slippi-mm URL --slippi-port P --slippi-code C [--slippi-mm-mode direct|unranked] [--slippi-search C]
    /// [--slippi-delay D] [--slippi-frames N --slippi-out CSV] [--slippi-max-seconds S]`: matchmaking (a loopback
    /// mock unless --slippi-mm-real), the Slippi connection and the selections, before the window. Returns the driver
    /// and the match scenario the retail flow boots. Every `--slippi-K V` is `slippi-netplay`'s `--K V`.
    pub fn connect_slippi(args: &[String]) -> Result<(NetDriver, melee_engine::scenario::Scenario), String> {
        let mut sub: Vec<String> = vec!["slippi-netplay".into()];
        let mut i = 0;
        while i < args.len() {
            if let Some(k) = args[i].strip_prefix("--slippi-").filter(|k| *k != "menus") {
                sub.push(format!("--{k}"));
                if k != "mm-real" && k != "mm-lan" && k != "host" && k != "stage-unset" {
                    if let Some(v) = args.get(i + 1) {
                        sub.push(v.clone());
                        i += 1;
                    }
                }
            }
            i += 1;
        }
        let num = |k: &str, d: i64| arg(&sub, k).and_then(|s| s.parse::<i64>().ok()).unwrap_or(d);
        let max_s = num("--max-seconds", 600) as u64;
        // no --slippi-delay: the settings overlay's online delay (np_hud::online_delay_setting, default 2)
        let delay = crate::np_hud::slippi_delay(&sub, crate::np_hud::online_delay_setting());
        let mut l = crate::slippi_np::establish(&sub, Instant::now(), max_s).map_err(|(_, m)| m)?;
        let tag = if l.decider { "decider" } else { "guest" };
        melee_core::slippi_online::enable(l.rng_offset);
        apply_name_tags();
        if std::env::var_os("MELEE_SLIPPI_NO_ONLINE_CODES").is_none() {
            crate::slippi_np::online_codes(l.by_port.iter().map(|s| s.alt_stage_mode).max().unwrap_or(0));
        }
        let mut chars = [u32::MAX; 4];
        for (i, s) in l.by_port.iter().enumerate() {
            chars[i] = s.character_id as u32;
        }
        if let Some(st) = melee_core::slippi_online::state() {
            st.pending = Default::default();
            for p in 0..4 {
                st.pending[p].ext_char = chars[p];
            }
        }
        // the skin exchange (skin_exchange.rs): the local player's own skin and the peer's, as the presentation
        // override for the scene launch; the exchange closes here
        {
            let theirs = l.by_port[l.remote_port as usize & 1];
            let mods = arg(args, "--mods").map(std::path::PathBuf::from).or_else(crate::skin_store::mods_dir);
            crate::skin_exchange::at_match_launch(&mut l.cl, l.local_port, (l.remote_port, theirs.character_id, theirs.character_color), crate::skin_exchange::own_from_env(), mods.as_deref());
        }
        let scn = melee_engine::scenario::Scenario::parse(&format!("mode=vs;at=match;{}", l.scene))?;
        // the room-format scene (the HUD / replay meta only; the boot takes `scn`)
        let room_scene = melee_net::app::scene::build_scene(
            &format!("ck:{}", l.by_port[0].character_id),
            l.by_port[0].character_color as i32,
            &format!("ck:{}", l.by_port[1].character_id),
            l.by_port[1].character_color as i32,
            &format!("ext:{}", l.stage),
            4,
            8,
            0,
        );
        let scene = parse_scene(&room_scene).ok_or("slippi: the match scene does not parse")?;
        log(&format!("netplay {tag}: Slippi wire match: rng_offset {:#06x}, delay {delay}, scene {}", l.rng_offset, l.scene));
        let local_port = l.local_port as usize;
        let early_on = l.cl.early_local;
        log(&format!("netplay {tag}: early inputs {} here; the peer {}", if early_on { "on" } else { "off" }, if l.cl.peer_takes_early() { "takes them" } else { "does not announce them" }));
        let rcfg = RbConfig { net: true, local_port, delay, src: InputSource::Live, remote_sends_delay_frames: true, ..RbConfig::default() };
        let sess: Rc<RefCell<Sess>> = Rc::new(RefCell::new(Sess::new(rcfg)));
        melee_data::netid::freeze();
        #[cfg(not(feature = "pad-bot"))]
        crate::slippi_np::no_pad_bot(&sub, tag);
        let run = SlippiRun {
            rnd: l.rng_offset.wrapping_mul(2654435761) ^ (l.local_port as u32 + 1),
            link: l.cl,
            local_port: l.local_port,
            remote_port: l.remote_port,
            delay,
            chars,
            last_sent: FIRST - 1,
            last_local: FIRST - 1,
            finals: Default::default(),
            compared: 0,
            compared_upto: 0,
            soft: 0,
            hard: 0,
            ts: melee_net::time_sync::TimeSync::with_rule(melee_net::time_sync::slippi_rule()),
            last_rx: None,
            loop_t: None,
            frames: arg(&sub, "--frames").and_then(|v| v.parse().ok()),
            out: arg(&sub, "--out"),
            padgen: arg(&sub, "--padgen").and_then(|v| v.parse().ok()),
            #[cfg(feature = "pad-bot")]
            bot: crate::pad_bot::for_netplay(&sub, l.local_port, l.remote_port, tag).map(|b| std::rc::Rc::new(std::cell::RefCell::new(crate::pad_bot::Feed::new(b, tag)))),
            #[cfg(feature = "pad-bot")]
            bot_fi: false,
            start_at: std::env::var("MELEE_NP_START_AT").ok().and_then(|v| v.parse().ok()),
            start_logged: false,
            lras_at: std::env::var("MELEE_NP_LRAS_AT").ok().and_then(|v| v.parse().ok()),
            done_at: None,
            disc: None,
            early_tx: Default::default(),
            early_link: None,
            ping_seen_us: 0,
            work_max_us: 0,
            work_slow: 0,
            watch: Default::default(),
            work_n: 0,
        };
        let nd = NetDriver {
            _frozen: NetidThaw,
            host: l.decider,
            sess,
            log: Rc::new(RefCell::new(NetLog::default())),
            room: None,
            net: None,
            agreed: Agreed { scene, scene_str: room_scene, seed: l.rng_offset, delay, host: l.decider },
            host_rules: HostRules::default(),
            phase: NetPhase::PreMatch,
            started_at: None,
            finals: Vec::new(),
            // --np-hash-out: the per-frame final hashes, as a native match writes them (scripted runs compare them)
            hash_out: arg(args, "--np-hash-out"),
            rec_next: FIRST,
            end_frame: None,
            linger: 0,
            error: None,
            last_rb: (0, 0, 0),
            ticks: 0,
            held_ticks: 0,
            ls: None,
            lab: false,
            params: None,
            slippi: Some(Box::new(run)),
            mu: None,
            lat: crate::inputlat::LatProbe::from_env(),
            match_no: 0,
            all_finals: Vec::new(),
            early_on,
            early: None,
            early_logged: false,
            late_send: false,
        };
        Ok((nd, scn))
    }

    /// One render tick of a Slippi-wire match: the link's notes, the local pad (sent with its seed byte), Slippi's
    /// skip rule, the session's frames, the finalized checksums and the ASM's compare with the peer's.
    fn tick_slippi(&mut self, local: &PADStatus) -> bool {
        use melee_core::slippi_online::{compare, Compare};
        use melee_net::slippi::{pad_bytes, pad_input, Note, Status, PAD_WIRE};
        if self.end_frame.is_some() || self.error.is_some() {
            return false;
        }
        let work = Instant::now();
        let tag = self.tag();
        let sess = |f: i32| f + FIRST - 1;
        let online = |s: i32| s - FIRST + 1;
        let NetPhase::InMatch(g) = &mut self.phase else { return false };
        let sr = self.slippi.as_mut().unwrap();
        let lat = &mut self.lat;
        let mut s = self.sess.borrow_mut();
        let (lp, rp) = (sr.local_port as usize, sr.remote_port as usize);
        let mut err: Option<String> = None;
        // the game is over for good (StartEngineLoop.asm ODB_IS_GAME_OVER), or the peer has moved on (its next lock-in is
        // held): the peer may leave the scene before our GAME! ends, so silence or its leaving is the end, not an error
        let over = g.slippi.as_ref().is_some_and(|sl| sl.over.over) || sr.link.has_next_selections();
        let mut lost: Option<String> = None;
        // test hook (loopback test pairs only): MELEE_SLIPPI_TEST_OPEN_HOLD_MS=<ms> holds the match's first tick that long
        // before reading the link, so the peer's first pads are in before this side's session opens (the lower-delay
        // peer's frame-1 press of slippi_script_check's asymmetric pairs, rv31)
        if sr.last_local == FIRST - 1 && crate::slippi_np::TEST_LOOPBACK.load(std::sync::atomic::Ordering::Relaxed) {
            if let Some(ms) = std::env::var("MELEE_SLIPPI_TEST_OPEN_HOLD_MS").ok().and_then(|v| v.trim().parse::<u64>().ok()) {
                log(&format!("netplay {tag}: MELEE_SLIPPI_TEST_OPEN_HOLD_MS: the first match tick waits {ms} ms"));
                // polling the link meanwhile (the pads queue as notes, read below): a link not read during the hold
                // took the peer's pads in only after it, then (with a lag shim) a lag later, after the open (rv36)
                let t = Instant::now();
                while t.elapsed() < std::time::Duration::from_millis(ms.min(2000)) {
                    sr.link.poll();
                    std::thread::sleep(std::time::Duration::from_millis(4));
                }
            }
        }
        sr.link.poll();
        crate::chat::pump(&mut sr.link);
        while let Some(n) = sr.link.next_note() {
            match n {
                Note::Pad { frame, pad, .. } => {
                    sr.last_rx = Some(Instant::now());
                    let sf = sess(frame);
                    let sl = g.slippi.as_mut().unwrap();
                    {
                        let _h = melee_engine::arena::SysScope::enter();
                        sl.bits.entry(sf).or_default()[rp & 3] = pad[8];
                    }
                    s.submit_remote_input(rp * 2, sf, &pad_input(&pad));
                    if let Some(l) = lat.as_mut() {
                        l.push(b'R', frame, crate::inputlat::now_us(), online(s.current_frame()) as i64);
                    }
                    if sl.mixed.get(&sf).is_some_and(|b| b[rp & 3] != pad[8]) {
                        s.force_resim_from(rp * 2, sf);
                    }
                }
                Note::Disconnected { reason } => {
                    if over && sr.done_at.is_none() {
                        log(&format!("netplay {tag}: the peer left after the game was over (reason {reason}); our GAME! goes on"));
                    } else if sr.done_at.is_none() && sr.disc.is_none() {
                        lost = Some(format!("the peer disconnected (reason {reason})"));
                    }
                }
                _ => {}
            }
        }
        // the peer's early pads (0xE1): predictions for its frames not confirmed yet; the confirmed pad always decides
        if s.hints_on {
            for (_, target, pad) in sr.link.take_early_pads().collect::<Vec<_>>() {
                let mut h = [0u8; melee_net::NP_PAYLOAD];
                h[..8].copy_from_slice(&pad);
                s.submit_hint(rp * 2, sess(target), &h);
            }
        }
        if lost.is_none() && sr.disc.is_none() && sr.done_at.is_none() && !over && matches!(sr.link.status, Status::Failed | Status::Disconnected) {
            lost = Some(format!("link {:?}", sr.link.status));
        }
        // a peer still loading gets FIRST_PAD_S (the start hold waits for it); after its first pad, SILENCE_S
        let (first_s, quiet_s) = if !sr.ts.hero_start() { (120, 10) } else { (melee_net::time_sync::FIRST_PAD_S, melee_net::time_sync::SILENCE_S) };
        let silent = match sr.last_rx {
            Some(t) => t.elapsed() > Duration::from_secs(quiet_s),
            None => sr.loop_t.is_some_and(|t| t.elapsed() > Duration::from_secs(first_s)),
        };
        if lost.is_none() && sr.disc.is_none() && silent && sr.done_at.is_none() && !over {
            lost = Some("no pads from the peer".into());
        }
        // Slippi: a lost peer ends the game, in every mode (ssbm-asm 9817968): FN_END_GAME (a quit-out by the local player,
        // a 90-frame GAME!), the pads of the peer no longer awaited; the .slp and the report are written as for any end
        if let Some(why) = lost {
            log(&format!("netplay {tag}: DISCONNECTED at online frame {}: {why}; the game ends (quit-out by port {}, GAME! {} frames)", online(s.current_frame()), sr.local_port, melee_core::slippi_online::END_GAME_THINK_FRAMES));
            g.slippi.as_mut().unwrap().hard_end = Some(sr.local_port as i8);
            sr.disc = Some(why);
        }
        let over = over || sr.disc.is_some();
        if self.started_at.is_none() && sr.last_rx.is_some() {
            self.started_at = Some(Instant::now());
            log(&format!("netplay {tag}: Slippi match started (delay {})", sr.delay));
            room_report("start");
        }
        // test hook: this side quits mid-match (the room's void case)
        if let Some(q) = std::env::var("MELEE_SLIPPI_NP_QUIT_AT").ok().and_then(|v| v.parse::<i32>().ok()) {
            if online(s.current_frame()) >= q {
                log(&format!("netplay {tag}: MELEE_SLIPPI_NP_QUIT_AT {q}: quitting the match"));
                std::process::exit(3);
            }
        }
        // the match's first tick runs before the session's first frame: current_frame() is still FIRST - 1 (online 0)
        // there, so the local pads went up to online delay only and online delay + 1 was sampled by live_sample, then
        // overwritten by the next tick's pad (a live pad lost, a script shifted a frame, the wire's delay + 1 a tick
        // late; rv30). Slippi Dolphin sends 1..=delay + 1 on frame 1.
        let f = s.current_frame().max(FIRST);
        // start in step: online frame 2 waits for the peer's first pad (a peer still loading the stage)
        s.start_hold = sr.ts.hero_start() && sr.last_rx.is_none();
        let step = {
            let link = &sr.link;
            sr.ts.step(online(f), || link.time_offset_us())
        };
        if step.hold > 0 {
            s.request_wait(step.hold);
        }
        let extra = step.advance as i32;
        // the pad bot feeds the session's live sample too (once per match; np_script_begin leaves it alone), so a
        // catch-up frame sampled before this loop reaches it gets the bot's pad, the one sent (the closure's box on the
        // system heap: this runs in the game's scope)
        #[cfg(feature = "pad-bot")]
        if let (Some(b), false) = (sr.bot.as_ref(), sr.bot_fi) {
            let _h = melee_engine::arena::SysScope::enter();
            let b = b.clone();
            let d = sr.delay;
            s.frame_input = Some(Box::new(move |ff| if online(ff) <= d { melee_net::session::rb_neutral_raw() } else { b.borrow_mut().pad(ff) }));
            sr.bot_fi = true;
        }
        for ff in (sr.last_local + 1).max(f)..=f + sr.delay + extra {
            let mut i = match (sr.padgen, s.frame_input.as_mut()) {
                // the delay frames (online 1..=delay) are neutral, as Slippi Dolphin (and mu_play) send them: the peer
                // never gets ours for them, so our own record must not hold another pad (rv29 H2)
                _ if online(ff) <= sr.delay => melee_net::session::rb_neutral_raw(),
                // the pad bot reads the match as it stands (frame f) for this pad (f + delay)
                #[cfg(feature = "pad-bot")]
                _ if sr.bot.is_some() => sr.bot.as_ref().map_or_else(melee_net::session::rb_neutral_raw, |b| b.borrow_mut().pad(ff)),
                (Some(gs), _) => melee_net::session::rb_gen(gs, lp * 2, ff),
                // a pad script by game frame (RetailPlay::np_script_in), once per local frame in order (rv26 M3)
                (None, Some(f)) => f(ff),
                (None, None) => input_of(local),
            };
            // test hook: MELEE_NP_START_AT=N holds Start (PAD_BUTTON_START 0x1000) on online frames N..N+3 (a stray
            // Start: in Unranked the match must not pause; see slippi_np's online_scene pause_allowed)
            if let Some(n) = sr.start_at.filter(|&n| (n..n + 4).contains(&online(ff))) {
                i.buttons |= 0x1000;
                if !std::mem::replace(&mut sr.start_logged, true) {
                    log(&format!("netplay {tag}: MELEE_NP_START_AT: Start held on online frames {n}..{}", n + 3));
                }
            }
            // test hook: MELEE_NP_LRAS_AT=N quits the game through the client pause (InitPause.asm ClientPause): Start on
            // online frames N..N+3 (this side's view pauses), then L+R+A held from N+30 and Start with them from N+40 to
            // N+100 (the quit-out on the synced pads); the generated pads are replaced by these for N..N+100
            if let Some(n) = sr.lras_at.filter(|&n| (n..=n + 100).contains(&online(ff))) {
                let k = online(ff) - n;
                i = melee_net::session::rb_neutral_raw();
                if k < 4 || k >= 40 {
                    i.buttons |= 0x1000;
                }
                if k >= 30 {
                    i.buttons |= 0x0160;
                    i.pad_l = 255;
                    i.pad_r = 255;
                }
                if k == 0 {
                    log(&format!("netplay {tag}: MELEE_NP_LRAS_AT: client pause at online frame {n}, L+R+A from {}, Start from {}", n + 30, n + 40));
                }
            }
            s.submit_local_input(lp * 2, ff, &i);
            sr.last_local = ff;
        }
        let (ckf, ck) = sr.finals.iter().next_back().map_or((0, 0), |(a, b)| (*a, *b));
        let sent_before = sr.last_sent;
        for ff in (sr.last_sent + 1)..=(f + sr.delay + extra) {
            let Some(i) = s.local_input_for_send(lp * 2, ff) else { break };
            let mut p = [0u8; PAD_WIRE];
            p[..8].copy_from_slice(&pad_bytes(&i));
            sr.rnd ^= sr.rnd << 13;
            sr.rnd ^= sr.rnd >> 17;
            sr.rnd ^= sr.rnd << 5;
            p[8] = sr.rnd as u8;
            {
                let _h = melee_engine::arena::SysScope::enter();
                g.slippi.as_mut().unwrap().bits.entry(ff).or_default()[lp & 3] = p[8];
            }
            sr.link.send_pad(online(ff), p, ckf, ck);
            sr.last_sent = ff;
        }
        // early inputs: the local frames this tick scheduled (or a skip), the sampler's baseline
        if let Some(e) = self.early.as_mut() {
            let ss = &*s;
            e.after_tick(sr.last_sent, &|f| {
                ss.local_input_for_send(lp * 2, f).map(|i| {
                    let mut b = [0u8; melee_net::NP_PAYLOAD];
                    b[..8].copy_from_slice(&pad_bytes(&i));
                    b
                })
            });
        }
        // a stalled tick (no new local pad) sends the unacked pads again, as Slippi Dolphin's skipped frame does
        // (`SendSlippiPad(nullptr)`): a lost newest packet is repaired by nothing else
        if sr.last_sent == sent_before {
            sr.link.resend_pads();
        }
        sr.link.flush();
        if let Some(l) = lat.as_mut() {
            let t = crate::inputlat::now_us();
            for ff in (sent_before + 1)..=sr.last_sent {
                l.push(b'S', online(ff), l.sample_us, t);
            }
            l.push(b'T', online(f), l.sample_us, t);
        }
        if sr.disc.is_some() {
            s.game_over = true; // the lost peer's pads are not awaited
        }
        if sr.done_at.is_none() {
            sr.note_ping();
            s.link_ping_ms = (sr.shown_ping_us() / 1000) as u32;
            run_tick(&mut s, &mut **g, None);
            // behind the peer: one extra frame this tick (only when this tick ran its new frame)
            if extra > 0 && s.current_frame() > f {
                run_tick(&mut s, &mut **g, None);
            }
            if let Some((slot, wrong, guesses)) = s.hint_distrusted_note.take() {
                log(&format!("netplay {tag}: the peer's early pads are IGNORED for this match (slot {slot}: {wrong} of {guesses} early guesses wrong)"));
            }
            if !s.game_over && over {
                s.game_over = true;
                if sr.disc.is_none() && !g.slippi.as_ref().is_some_and(|sl| sl.over.over) {
                    log(&format!("netplay {tag}: the peer locked in for the next game before our game was over (online frame {}): playing out the end without its pads", online(s.current_frame())));
                }
            }
        }
        let conf = s.confirmed_frame();
        let from = sr.finals.keys().next_back().map_or(2, |k| k + 1);
        {
            let sl = g.slippi.as_ref().unwrap();
            let _h = melee_engine::arena::SysScope::enter();
            for of in from..=online(conf) + 1 {
                match sl.ck.get(&of) {
                    Some(&v) if s.checksum(sess(of)) != 0 => {
                        sr.finals.insert(of, v);
                    }
                    _ => break,
                }
            }
        }
        // the live .slp takes the frames whose every input is final
        crate::slp_export::confirm(conf);
        for (&fr, &rv) in sr.link.remote_checksums.range((sr.compared_upto + 1).max(2)..) {
            let Some(&lv) = sr.finals.get(&fr) else { break };
            if sr.watch.hard_at.is_some() {
                break;
            }
            sr.compared += 1;
            sr.compared_upto = fr;
            let sl = g.slippi.as_ref().unwrap();
            if sr.watch.synced.is_none() {
                sr.watch.set_initial(sl.rec.values().next().copied().unwrap_or_default());
            }
            let rec = sl.rec.get(&fr).copied();
            let earlier: Vec<u32> = sr.finals.range(fr - 3..fr).map(|(_, &v)| v).collect();
            let stale_before = sr.watch.stale;
            let c = sr.watch.check_with_earlier(fr, lv, rv, &earlier, rec);
            if sr.watch.stale != stale_before {
                log(&format!("netplay {tag}: stale remote checksum at online frame {fr}: remote {rv:08x} is our checksum of an earlier frame (local {lv:08x}); not compared ({} so far)", sr.watch.stale));
            }
            match c {
                None | Some(Compare::Same) => {}
                Some(Compare::Soft) => {
                    sr.soft += 1;
                    crate::desynccap::on_compare(Compare::Soft, &tag, fr, lv, rv, online(s.current_frame()), &s.stats, &|| g.slippi.as_ref().map_or(String::new(), |sl| crate::desynccap::bits_text(sl.mixed.iter().map(|(a, b)| (*a, *b)))));
                }
                // Slippi (StartEngineLoop.asm HARD_DESYNC_DETECTED, in every mode since ssbm-asm 9817968): "DESYNC DETECTED"
                // (the retail_flow notice), the error sound, and FN_END_GAME: the game ends as a quit-out by the local
                // player with a 90-frame GAME! screen; nothing is compared after it
                Some(Compare::Hard) => {
                    sr.hard += 1;
                    // the peer's last reports next to ours: a stale report (an older frame's value under a newer frame) or a
                    // one-frame offset shows here
                    let recent: String = sr.link.remote_checksums.range(..=fr).rev().take(6).map(|(&f, &r)| format!(" {f}: remote {r:08x} local {}", sr.finals.get(&f).map_or("-".to_string(), |v| format!("{v:08x}")))).collect::<Vec<_>>().join(";");
                    log(&format!("netplay {tag}: DESYNC remote reports up to online frame {fr}:{recent}"));
                    crate::play_net::desync_report(&tag, fr, lv, rv, sr.hard as u64, online(s.current_frame()), &s.stats, &|| g.slippi.as_ref().map_or(String::new(), |sl| crate::desynccap::bits_text(sl.mixed.iter().map(|(a, b)| (*a, *b)))));
                    log(&format!("netplay {tag}: DESYNC DETECTED at online frame {fr}: the game ends (quit-out by port {}, GAME! {} frames)", sr.local_port, melee_core::slippi_online::END_GAME_THINK_FRAMES));
                    g.slippi.as_mut().unwrap().hard_end = Some(sr.local_port as i8);
                }
            }
        }
        // a frame-capped match ends on a confirmed frame (no predicted input in the state the winner is read from)
        let reached = sr.frames.is_some_and(|n| sr.finals.keys().next_back().is_some_and(|&k| k >= n)) && (conf >= s.current_frame() || sr.finals.len() as i32 > sr.frames.unwrap_or(0) + 120);
        if (reached || g.e.ended) && sr.done_at.is_none() {
            sr.done_at = Some(Instant::now());
            crate::desynccap::end_game(&|| g.slippi.as_ref().map_or(String::new(), |sl| crate::desynccap::bits_text(sl.mixed.iter().map(|(a, b)| (*a, *b)))));
            // the live .slp ends here: the frames after it are the peer's linger, not the match
            crate::slp_export::stop();
        }
        let us = work.elapsed().as_micros() as u64;
        sr.work_n += 1;
        sr.work_max_us = sr.work_max_us.max(us);
        if us > 16_000 {
            sr.work_slow += 1;
            // which tick (the first few): the profile has no other trace of a single slow tick
            if sr.work_slow <= 10 {
                log(&format!("netplay {tag}: slow tick {} us at online frame {} (tick {} of the match)", us, s.current_frame(), sr.work_n));
            }
        }
        let end_now = sr.done_at.is_some_and(|t| t.elapsed() > Duration::from_millis(slippi_linger_ms()));
        let cur = s.current_frame();
        drop(s);
        if end_now || err.is_some() {
            crate::desynccap::end_game(&|| String::new());
            crate::slp_export::stop();
            if let Some(sl) = g.slippi.as_ref() {
                log(&format!(
                    "netplay {tag}: Slippi: {} frames with non-zero seed bits ({} read the peer's pad byte, {} the peer's own rolls)",
                    sl.seed_count, sl.seed_peer_byte, sl.seed_peer_roll
                ));
            }
            if self.sess.borrow().hints_on || self.early_on {
                let es = self.early_summary(&self.sess.borrow());
                let sr = self.slippi.as_ref().unwrap();
                log(&format!("netplay {tag}: Slippi{es}; early pad messages received {}, dropped {}", sr.link.early_received, sr.link.early_dropped));
            }
            if let Some(e) = self.early.as_mut() {
                e.stop();
            }
            let sr = self.slippi.as_mut().unwrap();
            sr.write_out();
            log(&format!(
                "netplay {tag}: Slippi: {} final checksums, {} compared with the peer: {} soft, {} HARD desyncs; tick work max {} us, {} of {} ticks over 16 ms",
                sr.finals.len(),
                sr.compared,
                sr.soft,
                sr.hard,
                sr.work_max_us,
                sr.work_slow,
                sr.work_n
            ));
            let compared = sr.compared;
            let disc = sr.disc.clone();
            // a Direct set's game: the link stays for the next game (Slippi Dolphin keeps one client through the set;
            // retail_flow hands it back to the select), else it closes
            let won = if (err.is_some() && !end_now) || sr.hard > 0 || sr.disc.is_some() { -1 } else { match_winner() };
            // a ladder set's score as played here, before the set decides whether its link is kept
            crate::ladder_client::record_game(won, sr.local_port as i32);
            if end_now && err.is_none() && compared > 0 && disc.is_none() && crate::slippi_css_host::set_goes_on() {
                sr.link.end_game();
            } else {
                sr.link.disconnect(0);
            }
            sr.out = None;
            LAST_WINNER.store(won, std::sync::atomic::Ordering::Relaxed);
            room_report(&format!("end {won}"));
            // a ladder set's game goes to the site (ladder_client.rs: queued here, uploaded off this thread); how it
            // ended as Slippi rules it: a hard desync is replayed, the peer gone is their loss
            let sr = self.slippi.as_ref().unwrap();
            let end = if sr.hard > 0 {
                "desync"
            } else if sr.disc.is_some() || (err.is_some() && !end_now) {
                "left"
            } else {
                "game"
            };
            // the between-games wait's reason (ladder_ranked.rs): the opponent gone, our link, a desync
            crate::ladder_client::note_drop(if sr.hard > 0 {
                crate::ladder_client::DROP_DESYNC
            } else if sr.disc.is_some() {
                crate::ladder_client::DROP_OPPONENT
            } else if end == "left" {
                crate::ladder_client::DROP_OURS
            } else {
                0
            });
            crate::ladder_client::game_over(end, sr.remote_port as usize);
            // the Melee Unlocked lobby's match history (a --lobby-direct game only)
            crate::lobby_status::publish_result(won, sr.local_port as i32);
            if let Some(e) = err.filter(|_| !end_now) {
                self.fail(e);
            } else if compared == 0 && disc.is_none() {
                self.fail("Slippi: no clean compare".into());
            } else {
                self.end_frame = Some(cur);
                self.linger = 90;
            }
        }
        true
    }
}

/// The last Slippi match's winning port (0-based; -1 none or not clean): the online select's next stage pick.
/// Slippi online's name tags over the fighters (Slippi Dolphin and Hero show the players' names in an online match):
/// the select's `MELEE_SLIPPI_TAGS` (port order, tab-separated), set before the match's first snapshot.
pub fn apply_name_tags() {
    let tags = std::env::var("MELEE_SLIPPI_TAGS").unwrap_or_default();
    let mut f = tags.split(char::from(9));
    for slot in 0..4 {
        melee_world::tu::ifnametag::set_online_tag(slot, f.next().unwrap_or(""));
    }
}

/// The name tags off (the online match is over; offline matches keep the retail plates).
pub fn clear_name_tags() {
    for slot in 0..4 {
        melee_world::tu::ifnametag::set_online_tag(slot, "");
    }
}

pub static LAST_WINNER: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// The YouGame room this match plays for (`MELEE_ROOM_REPORT`, set by the menu process that keeps the room:
/// `room_keeper`): one line per event, `start` and `end W`.
fn room_report(line: &str) {
    // the room kept by this process, the match in this window (room_keeper::attach_inprocess)
    if crate::room_keeper::inprocess_attached() {
        crate::room_keeper::report(line);
        log(&format!("room report: {line} (in-process)"));
        return;
    }
    let Some(p) = std::env::var_os("MELEE_ROOM_REPORT") else { return };
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "{line}");
    }
    log(&format!("room report: {line}"));
}

/// The winner of a 1v1 by Melee's order: more stocks, then less damage; -1 when even (no single winner).
fn match_winner() -> i32 {
    let st = |p: i32| melee_fighter::stale::stocks(p);
    let dmg = |p: i32| melee_fighter::player::get_damage(p);
    let (a, b) = ((st(0), -dmg(0)), (st(1), -dmg(1)));
    log(&format!("match end: P1 {} stocks {}%, P2 {} stocks {}%", a.0, -a.1, b.0, -b.1));
    match a.cmp(&b) {
        std::cmp::Ordering::Greater => 0,
        std::cmp::Ordering::Less => 1,
        std::cmp::Ordering::Equal => -1,
    }
}

/// How long a Slippi match lingers after its end for the peer's last frames (1.5 s). Tests:
/// `MELEE_SLIPPI_TEST_LINGER_MS` stretches one side's so the other is back on its select and locks in while this side
/// is still in its match, as a Slippi Dolphin peer does (its VSSceneDecide returns to the CSS at once).
fn slippi_linger_ms() -> u64 {
    static MS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MS.get_or_init(|| std::env::var("MELEE_SLIPPI_TEST_LINGER_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(1500))
}

// ------------------------------------------------------------------------------------------------ synctest

/// `MELEE_PLAY_SYNCTEST=K`: every match frame of `melee play` runs GGPO's SyncTest (save, step, roll back K frames,
/// resimulate, compare the whole-state and neutral hashes). The local pads drive the frame.
pub struct PlaySync {
    pub st: SyncTest<ModesGame>,
    pub g: Option<Box<ModesGame>>,
}

impl PlaySync {
    pub fn tick(&mut self, pads: [PADStatus; 4]) {
        let Some(g) = self.g.as_mut() else { return };
        if g.e.ended {
            return;
        }
        let mut a = [None; SLOTS];
        for p in 0..4 {
            if pads[p].err == 0 {
                a[p * 2] = Some(input_of(&pads[p]));
            }
        }
        self.st.tick(g, &mut |_| a);
    }
}

/// A failure of the run (netplay error, replay divergence) for the exit code after the window loop.
pub static RUN_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
mod lab_identity_tests {
    /// Presentation-only mods are sim-inert: they never enter the handshake digest; Lab mods do, in an online lab.
    #[test]
    fn presentation_mods_are_not_hashed() {
        let dir = std::env::temp_dir().join(format!("melee_wasm_ident_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let hdr = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
        let ty = [0x01, 0x04, 0x01, 0x60, 0x00, 0x00];
        let ui_imp = [0x05, b'g', b'd', b'_', b'u', b'i', 0x01, b'f', 0x00, 0x00];
        let lab_imp = [0x06, b'g', b'd', b'_', b'l', b'a', b'b', 0x01, b'g', 0x00, 0x00];
        let sim: Vec<u8> = hdr.to_vec();
        let ui: Vec<u8> = [&hdr[..], &ty[..], &[0x02, 0x0b, 0x01], &ui_imp[..]].concat();
        let lab: Vec<u8> = [&hdr[..], &ty[..], &[0x02, 0x16, 0x02], &ui_imp[..], &lab_imp[..]].concat();
        std::fs::write(dir.join("a_sim.wasm"), &sim).unwrap();
        std::fs::write(dir.join("b_menu.wasm"), &ui).unwrap();
        std::fs::write(dir.join("c_lab.wasm"), &lab).unwrap();
        assert!(melee_modhost::ui::is_presentation(&ui) && melee_modhost::ui::is_presentation(&lab));
        assert!(melee_modhost::lab::imports_lab(&lab) && !melee_modhost::lab::imports_lab(&ui));
        let plain = super::wasm_mods_identity(&dir, false).unwrap();
        let online_lab = super::wasm_mods_identity(&dir, true).unwrap();
        assert!(plain.starts_with("a_sim#") && !plain.contains("b_menu") && !plain.contains("c_lab"), "{plain}");
        assert!(online_lab.contains("a_sim#") && online_lab.contains("c_lab#") && !online_lab.contains("b_menu"), "{online_lab}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// CPU seats in a netplay match (Envoy M0): the host's `--cpu` rides in the agreed scene's np_rules and becomes CPU
/// players on ports 3 and 4; a scene without it is the two-human scene it always was.
#[cfg(test)]
mod cpu_seat_tests {
    use super::*;

    #[test]
    fn cpu_seats_round_trip_into_the_scenario() {
        let ck = |n: &str| match n { "fox" => Some(2), "falco" => Some(20), "peach" => Some(12), _ => None };
        assert_eq!(HostRules::parse_cpus("falco/9, peach/3", &ck), Ok(vec![(20, 9), (12, 3)]));
        assert_eq!(HostRules::parse_cpus("fox", &ck), Ok(vec![(2, 9)]));
        assert!(HostRules::parse_cpus("mewthree/9", &ck).is_err());
        assert!(HostRules::parse_cpus("fox/0", &ck).is_err() && HostRules::parse_cpus("fox/10", &ck).is_err());
        assert!(HostRules::parse_cpus("fox,falco,peach", &ck).is_err(), "two seats at most");

        let base = melee_net::app::scene::build_scene("ck:0", 0, "ck:2", 0, "ext:32", 4, 8, 0);
        let plain = HostRules { stocks: Some(4), ..HostRules::default() };
        assert!(!plain.encode().contains(",c"), "no CPUs: the rules text is unchanged");
        let s0 = scenario_of_scene(&format!("{base}{}", plain.encode())).unwrap();
        assert!(s0.players[2].is_none() && s0.players[3].is_none());

        let r = HostRules { cpus: vec![(20, 9), (12, 3)], ..plain };
        let s = scenario_of_scene(&format!("{base}{}", r.encode())).unwrap();
        let p = |i: usize| s.players[i].map(|x| (x.ckind, x.slot_type, x.cpu_level));
        assert_eq!((p(0), p(1), p(2), p(3)), (Some((0, 0, -1)), Some((2, 0, -1)), Some((20, 1, 9)), Some((12, 1, 3))));
        let back = HostRules::from_scene(&melee_net::app::scene::parse_scene(&format!("{base}{}", r.encode())).unwrap()).unwrap();
        assert_eq!(back.cpus, vec![(20, 9), (12, 3)]);
        assert!(back.describe().contains("CPUs ck 20 level 9 + ck 12 level 3"));
    }
}

#[cfg(test)]
mod live_guard_tests {
    /// Round 3 review: `ModesGame`'s rollback guard must drop after its snapshot base on every path. Fields drop in
    /// declaration order, so the guard is declared last; this keeps a later field from going in after it unseen.
    #[test]
    fn live_guard_drops_last() {
        let src = include_str!("play_net.rs").replace("\r\n", "\n"); // CRLF when checked out on Windows
        let at = src.find("pub struct ModesGame {").expect("the struct");
        let body = &src[at..at + src[at..].find("\n}\n").expect("its end")];
        let last = body.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("//")).last().unwrap();
        assert!(last.starts_with("_live:"), "the RollbackLive guard is ModesGame's last field (found {last:?})");
        assert!(body.find("base:").unwrap() < body.find("_live:").unwrap());
    }
}

#[cfg(test)]
mod netedge_tests {
    use super::*;

    /// The 61 s connection timeout printed "()" when the room had no status line yet.
    #[test]
    fn timeout_reason_is_never_empty() {
        for host in [true, false] {
            for rdv in [true, false] {
                assert!(!timeout_reason("", host, rdv).trim().is_empty());
                assert!(!timeout_reason("  \n", host, rdv).trim().is_empty());
            }
        }
        assert_eq!(timeout_reason("Waiting for an opponent to join...", true, true), "Waiting for an opponent to join...");
        assert!(timeout_reason("", true, false).contains("guest"));
        assert!(timeout_reason("", false, false).contains("host"));
    }

    /// The host closes its link first; the link's own round trip reads 0 from then on, and the summary said "ping 0 ms".
    #[test]
    fn ping_survives_the_link_closing() {
        assert_eq!(shown_ping(0, 1500), 1500);
        assert_eq!(shown_ping(2000, 1500), 2000);
        assert_eq!(shown_ping(0, 0), 0);
    }
}

#[cfg(test)]
mod replay_args_tests {
    /// The --mods path is not recorded (security audit L6); the boot options are.
    #[test]
    fn mods_path_not_recorded() {
        let a: Vec<String> = ["play", "--mods", "C:/Users/someone/mods", "--stocks", "4", "--skip-intro"].iter().map(|s| s.to_string()).collect();
        let r = super::replay_args(&a);
        assert_eq!(r, ["--stocks", "4", "--skip-intro"]);
        assert!(!r.iter().any(|x| x.contains("Users") || x == "--mods"));
    }
}

#[cfg(test)]
mod recorder_tests {
    use super::*;

    fn tick(i: u32) -> ([PADStatus; 4], u32) {
        let mut pads = [PADStatus::zeroed(); 4];
        for (k, p) in pads.iter_mut().enumerate() {
            let x = i.wrapping_mul(2654435761).rotate_left(k as u32 * 7);
            p.button = x as u16;
            p.stickX = (x >> 8) as i8;
            p.substickY = (x >> 16) as i8;
            p.triggerRight = (x >> 24) as u8;
            p.err = -(k as i8);
            p.extButton = x ^ 0x5A5A;
        }
        (pads, if i % 3 == 0 { 0 } else { i.wrapping_mul(0x9E37_79B9) | 1 })
    }

    fn head() -> Replay {
        Replay { flags: 1, args: vec!["--stocks".into(), "4".into()], meta: vec![("seed".into(), "42".into()), ("np_role".into(), "host".into())], ticks: Vec::new() }
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("melee_rec_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// The streamed file is the one `Replay::write` made from the whole log: byte for byte, at every length around the
    /// chunk boundaries (none, under one chunk, exact multiples, a remainder).
    #[test]
    fn streamed_file_is_byte_identical() {
        let d = tmp("ident");
        for n in [0usize, 1, 63, 64, 128, 129, 1000, 5000] {
            let path = d.join(format!("sub/r{n}.mrpl"));
            let mut rec = Recorder::with_chunk(path.display().to_string(), head(), 64);
            let mut whole = head();
            for i in 0..n as u32 {
                let (p, h) = tick(i);
                rec.push(p, h);
                whole.ticks.push((p, h));
                assert!(rec.resident() <= 2 * 64, "{} ticks in memory", rec.resident());
            }
            assert_eq!(rec.len(), n);
            assert_eq!(rec.finish(), Ok(n));
            assert!(std::fs::read(&path).unwrap() == whole.to_bytes(), "{n} ticks: the file differs");
            assert!(std::fs::read_dir(d.join("sub")).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part")));
            assert_eq!(Replay::parse(&std::fs::read(&path).unwrap()).unwrap().ticks.len(), n);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The spectator server reads the ticks it has not streamed yet once per tick: `since` always has them, also right
    /// after a spill to the writer, and a recorder kept only for the spectators (no path) writes nothing.
    #[test]
    fn since_keeps_the_unread_ticks() {
        let mut rec = Recorder::with_chunk(String::new(), head(), 16);
        let mut got = Vec::new();
        for i in 0..1000u32 {
            let (p, h) = tick(i);
            rec.push(p, h);
            if i % 3 == 0 {
                rec.push(p, h ^ 2);
            }
            got.extend_from_slice(rec.since(got.len()).unwrap());
            assert_eq!(got.len(), rec.len());
            assert!(rec.resident() <= 2 * 16 + 1);
        }
        assert!(rec.since(0).is_none(), "the written-out ticks are not offered as unread");
        assert_eq!(got[3].1, tick(2).1);
        assert_eq!(got[1].1, tick(0).1 ^ 2);
        assert_eq!(rec.finish(), Ok(got.len()));
    }

    /// A write error (the directory is a file) is the finish's error, as `Replay::write`'s was; nothing is left behind.
    #[test]
    fn write_error_is_reported() {
        let d = tmp("err");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("f"), b"x").unwrap();
        let mut rec = Recorder::with_chunk(d.join("f/r.mrpl").display().to_string(), head(), 8);
        for i in 0..100 {
            let (p, h) = tick(i);
            rec.push(p, h);
        }
        assert!(rec.finish().is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod skin_identity_tests {
    use super::*;

    /// A skin only one player has is past the fighter's own colours, and nothing in the handshake names it.
    #[test]
    fn a_scene_takes_retail_colours_only() {
        let ok = |fox: i32, falcon: i32| scenario_of_scene(&melee_net::app::scene::build_scene("ck:2", fox, "ck:0", falcon, "ext:32", 4, 8, 0)).is_ok();
        assert!(ok(3, 5));
        assert!(!ok(4, 0) && !ok(0, 6));
        // a recording that has one opens, in the fighter's first colour
        let scene = melee_net::app::scene::build_scene("ck:2", 4, "ck:0", 5, "ext:32", 4, 8, 0);
        let file = Replay { flags: 0, args: Vec::new(), meta: vec![("np_scene".into(), scene)], ticks: Vec::new() }.to_bytes();
        let s = scenario_of_replay(Replay::parse(&file).unwrap().meta("np_scene").unwrap()).unwrap();
        assert_eq!([0, 1].map(|p| s.players[p].unwrap().color), [0, 5]);
    }

    #[test]
    fn shareable_pure_skins_are_excluded_from_mods_identity() {
        let d = std::env::temp_dir().join(format!("melee_skin_netid_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mk = |id: &str, rel_file: &str, bytes: &[u8], (nm, nf): (i64, i64)| {
            let md = d.join(id);
            let full = md.join("files").join(rel_file);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(&full, bytes).unwrap();
            let sha = melee_engine::skins_host::hex32(&melee_data::sysfiles::sha256(bytes));
            let mj = format!("{{\"kind\": \"skin\", \"skin\": {{\"format\": 1, \"target\": {{\"retail\": \"fox\"}}, \"costumes\": [{{\"file\": \"{rel_file}\", \"like\": 0, \"source\": {{\"nucleus_mod\": {nm}, \"nucleus_file\": {nf}, \"sha256\": \"{sha}\"}}}}]}}}}");
            std::fs::write(md.join("mod.json"), mj).unwrap();
            sha
        };
        let sha_ok = mk("skins-ok", "skins/ok/skin.dat", b"shareable-dat", (1, 2));
        let sha_bad = mk("skins-bad", "skins/bad/skin.dat", b"local-dat", (1, 2));
        let sha_disc = mk("skins-disc", "PlFxNr.dat", b"disc-dat", (1, 2));
        // the same failing bytes as a local skin; and one that claims to be local but replaces a disc file
        mk("skins-local-bad", "skins/bad/skin.dat", b"local-dat", (0, 0));
        mk("skins-local-disc", "PlFxNr.dat", b"disc-dat", (0, 0));
        let mut cache = crate::skin_share::Cache::default();
        for sha in [&sha_ok, &sha_disc] {
            cache.entries.insert(sha.clone(), crate::skin_share::Entry { ok: true, note: "ok".into(), slot: "PlFxNr.dat".into(), partner: String::new() });
        }
        cache.entries.insert(sha_bad, crate::skin_share::Entry { ok: false, note: "fail".into(), slot: "PlFxNr.dat".into(), partner: String::new() });
        cache.save(&d.join(".skins/verdicts.json"), crate::skin_share::SHARE_RULE);

        let hash = |id: &str| mods_identity_mode(&["--mods".into(), d.display().to_string(), "--enable".into(), id.into()], melee_data::netid::Mode::Force).unwrap();
        for id in ["skins-ok", "skins-local-bad"] {
            assert_eq!(hash(id), (0, "no mods".into()), "{id}");
        }
        for id in ["skins-bad", "skins-disc", "skins-local-disc"] {
            assert_ne!(hash(id).0, 0, "{id}");
        }

        // a stage's look is only this machine's; the same file mounted by hand is checked
        for (id, none) in [("nucleus-5-stage-grnba", true), ("by-hand", false)] {
            std::fs::create_dir_all(d.join(id).join("files")).unwrap();
            std::fs::write(d.join(id).join("files/GrNBa.dat"), b"no stage at all").unwrap();
            std::fs::write(d.join(id).join("mod.json"), r#"{"kind":"stage","nucleus":{"id":5}}"#).unwrap();
            let args = vec!["--mods".into(), d.display().to_string(), "--enable".into(), id.into()];
            assert_eq!(mods_identity_mode(&args, melee_data::netid::Mode::Force).unwrap().0 == 0, none, "{id}");
        }

        let _ = std::fs::remove_dir_all(&d);
    }

    /// The order of the mods says which of two files the game reads.
    #[test]
    fn a_look_over_another_mods_stage_counts() {
        use crate::{skin_share::{Cache, Entry}, stage_check::STAGE_RULE};
        let t = crate::nucleus::installed::tests::Tmp::new("look-over");
        for (id, text) in [("big", "other ground"), ("look-1", "a look"), ("look-2", "a look")] {
            t.put(&format!("{id}/mod.json"), r#"{"kind":"stage"}"#);
            t.put(&format!("{id}/files/GrNBa.dat"), text);
        }
        // the look has passed the check, without a disc
        let hex = |text: &str| melee_engine::skins_host::hex32(&melee_data::sysfiles::sha256(text.as_bytes()));
        let mut cache = Cache::default();
        cache.entries.insert(hex("a look"), Entry { ok: true, note: String::new(), slot: "GrNBa".into(), partner: hex("") });
        cache.save(&t.0.join(".looks/stage-checks.json"), STAGE_RULE);
        let identity = |on: &str| {
            let args = ["--mods", t.0.to_str().unwrap(), "--enable", on, "--iso", "none"].map(String::from);
            mods_identity_mode(&args, melee_data::netid::Mode::Force).unwrap().0
        };
        assert_eq!(identity("look-1,look-2"), 0, "two looks");
        assert_ne!(identity("big,look-1"), identity("big"));
    }
}
