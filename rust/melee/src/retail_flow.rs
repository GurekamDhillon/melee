//! `melee play` on the retail scenes: the game's own mode loop (`gm_801A4510` -> `runGameMode` -> `gm_801A4014`,
//! `Engine::boot_modes` / `Engine::tick_modes`) runs from the boot on, so the opening movie, the title, the main menu,
//! the VS character select (`mnCharSel`), the stage select (`mnStageSel`), the match, the results (`gmResult`) and the
//! rules / name entry screens are the retail scenes, in the retail order. `MELEE_STANDIN_MENUS=1` keeps the older
//! stand-in flow (play.rs).
//!
//! Presets: `--stocks N` / `--time-secs N` / `--items F` are written into the saved VS rules (`GameRules` /
//! `GamePrefs`) the rules menu edits; `--match a,b/cpuN,..[,STAGE]` seeds the VS mode the way the C build's scene
//! launcher does (`SceneLaunch_SeedVs`: the first match starts at once), and after its results the retail CSS follows.
/// The render tick an Unranked match ended on, while its results are up (0: none); `slippi_after_back` follows.
static SLIPPI_AFTER_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
thread_local! {
    /// The ladder's notice for an offline fight (ladder_ranked.rs), for the ticker (game thread only).
    static LADDER_NOTICE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

use crate::settings_overlay::Opens;
use melee_platform::gfx::{write_png, Presenter};
use melee_platform::pad::*;
use melee_platform::{Game, PadSystem};
use std::path::PathBuf;
use std::sync::Arc;
use winit::window::Window;

/// A pad script change asked from inside a step (the in-process online loop: the match had none, the select after it
/// its own), applied at the next tick where the pads are: Some(None) drops the script, Some(Some(path)) loads one.
/// (Host state: on the system heap, never rewound by a rollback load; see `melee_engine::arena::SysStatic`.)
static PAD_SWAP: melee_engine::arena::SysStatic<Option<Option<String>>> = melee_engine::arena::SysStatic::new(|| None);
/// The in-process online loop's scene changes (select -> match, match -> select): the render ticks of the 300 after
/// each are timed; one over 16 ms is logged, and the window's worst when it closes (the zero-lag gate's figure).
/// (Host state off the snapshot: a rollback load had rewound this static to a freed String, `free(): double free`.)
static TRANSITION: melee_engine::arena::SysStatic<Option<(String, u64, std::time::Duration, u64)>> = melee_engine::arena::SysStatic::new(|| None);
pub(crate) fn transition_begin(what: &str) {
    if what == "select->match" {
        // the set flow covers every scene from here to the first presented VS frame (Task 12)
        crate::setflow::note_to_match();
    }
    TRANSITION.with(|g| *g = Some((what.to_string(), 0, std::time::Duration::ZERO, 0)));
}
fn transition_time(tick: u64, d: std::time::Duration) {
    TRANSITION.with(|g| transition_step(g, tick, d));
}
fn transition_step(g: &mut Option<(String, u64, std::time::Duration, u64)>, tick: u64, d: std::time::Duration) {
    let Some((what, n, worst, over)) = g.as_mut() else { return };
    *n += 1;
    *worst = (*worst).max(d);
    if d.as_micros() > 16_000 {
        *over += 1;
        log(&format!("transition {what}: tick {tick} took {:.1} ms", d.as_secs_f64() * 1e3));
    }
    if *n >= 300 {
        log(&format!("transition {what}: {n} ticks, worst {:.2} ms, {over} over 16 ms", worst.as_secs_f64() * 1e3));
        *g = None;
    }
}

/// Hero's in-match notices (mu_online.c hud_message): DISCONNECTED (red), DESYNC DETECTED and Desync Risk (amber),
/// drawn over the frame until the given render tick (0: for as long as it is set).
/// (Host state: on the system heap, never rewound by a rollback load.)
static NOTICE: melee_engine::arena::SysStatic<Vec<(String, [u8; 4], u64)>> = melee_engine::arena::SysStatic::new(Vec::new);
pub(crate) fn notice(text: &str, color: [u8; 4], until: u64) {
    NOTICE.with(|n| {
        if !n.iter().any(|l| l.0 == text) {
            log(&format!("notice: {text}"));
            n.push((text.to_string(), color, until));
        }
    });
}
pub(crate) fn clear_notices() {
    NOTICE.with(|n| n.clear());
}

pub(crate) fn set_pad_swap(script: Option<String>) {
    PAD_SWAP.with(|g| *g = Some(script));
}

/// The match scene's frames run before the session takes the engine.
const ARM_FRAMES: u32 = 1;

#[path = "browser.rs"]
mod browser;
#[path = "ladder_ranked.rs"]
pub(crate) mod ladder_ranked;
#[path = "link_host.rs"]
mod link_host;

fn log(msg: &str) {
    eprintln!("play: {msg}");
}

/// The tick ran a frame of a live VS match (the pose rig's after-step point).
fn entered_vs(rp: &RetailPlay) -> bool {
    rp.cur.1 == melee_types::GS_VS as u8 && rp.engine().is_some_and(|e| !e.ended && e.mode_scene().1 == crate::play_net::SCENE_VS)
}

pub fn scene_name(kind: u8) -> &'static str {
    match kind as u32 {
        0 => "title",
        1 => "menu",
        2 => "vs",
        3 => "suddendeath",
        5 => "results",
        8 => "css",
        9 => "sss",
        28 => "opening",
        40 => "progscan",
        42 => "memcard",
        _ => "scene",
    }
}

pub struct Presets {
    pub stocks: Option<i32>,
    pub time_secs: Option<i32>,
    /// 0 off, 1..5 very low..very high
    pub items: Option<i32>,
    pub scenario: Option<melee_engine::scenario::Scenario>,
}

/// Presents in a match, counted per heartbeat and per match (the black-frame / one-frame-per-tick check): fresh frames
/// handed to the presenter, repeat presents (no new frame: the last one shown again), ticks whose frame no present
/// showed, and "black" frames (a fresh frame with almost no draw commands: an EFB clear and little else, as a frame
/// whose display lists were suppressed). MELEE_PRESENT_CHECK=1 also logs every black frame.
#[derive(Default)]
struct PresentCheck {
    t0: Option<std::time::Instant>,
    fresh: u64,
    repeat: u64,
    unshown: u64,
    black: u64,
    min_draws: Option<usize>,
    /// every present since the last heartbeat, in any scene (the heartbeat's presents/s)
    presents_hb: u64,
    /// the match totals: fresh, repeat, unshown, black
    total: [u64; 4],
}

/// A fresh match frame with fewer draw commands than this is a black frame (a match frame has hundreds).
const BLACK_DRAWS: usize = 40;

impl PresentCheck {
    fn present(&mut self, draws: Option<usize>, tick: u64) {
        match draws {
            Some(n) => {
                self.fresh += 1;
                self.total[0] += 1;
                self.min_draws = Some(self.min_draws.map_or(n, |m| m.min(n)));
                if n < BLACK_DRAWS {
                    self.black += 1;
                    self.total[3] += 1;
                    static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                    if *LOG.get_or_init(|| std::env::var("MELEE_PRESENT_CHECK").is_ok_and(|v| v == "1")) || self.total[3] <= 10 {
                        log(&format!("present check: BLACK frame at tick {tick}: {n} draw commands"));
                    }
                }
            }
            None => {
                self.repeat += 1;
                self.total[1] += 1;
            }
        }
    }
    fn unshown(&mut self) {
        self.unshown += 1;
        self.total[2] += 1;
    }
    /// The heartbeat's part (and a reset): over the wall time since the last one.
    fn line(&mut self) -> String {
        let now = std::time::Instant::now();
        let ms = self.t0.replace(now).map_or(0.0, |t| (now - t).as_secs_f64() * 1e3);
        let l = format!(" | match presents: {} fresh, {} repeat, {} ticks unshown, {} black (min draws {}) in {ms:.0} ms", self.fresh, self.repeat, self.unshown, self.black, self.min_draws.map_or(-1, |m| m as i64));
        let t = self.total;
        let t0 = self.t0;
        let hb = self.presents_hb;
        *self = PresentCheck { t0, total: t, presents_hb: hb, ..Default::default() };
        l
    }
    fn match_line(&mut self) -> Option<String> {
        let t = std::mem::take(&mut self.total);
        (t[0] > 0).then(|| format!("present check: match totals: {} fresh frames, {} repeat presents, {} ticks unshown, {} BLACK frames", t[0], t[1], t[2], t[3]))
    }
}

/// The online match's wait screen: while the session holds the start for the peer's first inputs (a Slippi Dolphin
/// opponent loads the match about 2.5 s slower than this engine), the presents show a translucent black box in the
/// middle of the screen with "Waiting for opponent..." (or "Opponent is loading..." once the link has a ping) over the
/// frozen first frame, which stays visible around it.
/// Display only: the frame is still handed and counted (PresentCheck) and drawn under the box; nothing simulated,
/// hashed, recorded or timed reads it. It shows only after `WAIT_SHOW` of holding (an engine peer is ready within
/// milliseconds: nothing flashes) and drops on the first present after the peer's first input.
#[derive(Default)]
struct WaitScreen {
    own: Option<(melee_modhost::ui::cmd::Batch, melee_gx::ui::Atlas)>,
    /// the cover was set on the presenter by the last present
    shown: bool,
}

/// The FPS / ping readout's settings keys (see `perf_prefs`).
const PERF_KEY_ONLINE: &str = "perf_overlay_online";
const PERF_KEY_OFFLINE: &str = "perf_overlay_offline";

/// Hand a readout preference to the one writer thread, which stores it in settings.cfg in the order given (the key
/// press only updates the cached choice; the file I/O never lands inside a tick).
fn persist_perf_pref(key: &'static str, value: i32) {
    static TX: std::sync::OnceLock<std::sync::mpsc::Sender<(&'static str, i32)>> = std::sync::OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<(&'static str, i32)>();
        let _ = std::thread::Builder::new().name("perf-pref".into()).spawn(move || {
            for (k, v) in rx {
                crate::cfg::open().set_int(k, v);
            }
        });
        tx
    });
    let _ = tx.send((key, value));
}

const WAIT_SHOW: std::time::Duration = std::time::Duration::from_millis(250);
/// The wait screen's lines (the box fits the longest), text role, box padding (canvas units) and box colour (~69% black).
const WAIT_LINES: [&str; 2] = ["Waiting for opponent...", "Opponent is loading..."];
const WAIT_ROLE: i32 = 3;
const WAIT_PAD_X: f32 = 24.0;
const WAIT_PAD_Y: f32 = 14.0;
const WAIT_BOX_RGBA: u32 = 0x0000_00B0;

impl WaitScreen {
    /// The line for a start held `d` (None: no cover).
    fn text(wait: Option<(std::time::Duration, bool)>) -> Option<&'static str> {
        let (d, alive) = wait?;
        (d >= WAIT_SHOW && !std::env::var("MELEE_WAITSCREEN").is_ok_and(|v| v == "0")).then_some(if alive { WAIT_LINES[1] } else { WAIT_LINES[0] })
    }
    /// Set (or clear) the cover on the renderer for this present; after the UI layer's own frame, so it is on top.
    fn apply(&mut self, r: &mut melee_gx::render::Renderer, text: Option<&str>, ui_set: bool) {
        use melee_modhost::ui::cmd::{self as cmd, Batch, Pen};
        let Some(t) = text else {
            // off: clear the cover unless another UI frame already replaced it this present
            if std::mem::take(&mut self.shown) && !ui_set {
                if let Some(o) = self.own.as_mut() {
                    r.set_ui(None, &mut o.1);
                }
            }
            return;
        };
        let o = self.own.get_or_insert_with(|| (Batch::with_capacity(256), melee_gx::ui::Atlas::new()));
        o.0.begin();
        let mut p = Pen::new(0xFFFF);
        p.layer = cmd::LAYER_MODAL;
        // a translucent black box in the middle of the 640x480 canvas (the middle in either aspect), one size for both
        // lines (the longer one plus padding), the line over it as the online select's status text (white, the big role)
        let st = cmd::style(WAIT_ROLE);
        let w = WAIT_LINES.iter().map(|l| o.1.measure(l, st)).fold(0.0f32, f32::max).ceil() + 2.0 * WAIT_PAD_X;
        let h = st.size + 2.0 * WAIT_PAD_Y;
        let (x, y) = (320.0 - w * 0.5, 240.0 - h * 0.5);
        o.0.rect(&p, &o.1, x, y, w, h, WAIT_BOX_RGBA, 0.0);
        // the text's y is the top of its line (the caps sit centred in the line's `size`), so the box's middle is the
        // line's middle
        o.0.text(&p, &o.1, 320.0, 240.0 - st.size * 0.5, WAIT_ROLE, 0xFFFF_FFFF, cmd::ALIGN_CENTER, 0.0, t);
        // the game frame stays shown under the box (no hide_gx)
        o.0.finish(false);
        if !self.shown {
            log(&format!("wait screen: {t}"));
        }
        self.shown = true;
        r.set_ui(Some(&o.0.frame), &mut o.1);
    }
}

pub struct RetailPlay {
    /// The online match's wait screen (host state, see [`WaitScreen`]).
    wait: WaitScreen,
    /// melee:// links: the confirmation, a search / download in flight (link_host.rs; host state)
    links: link_host::Host,
    /// MELEE_SHOT_WAITSCREEN's state: 0 none yet, 1 the cover shot, 2 the first frame's
    wait_shot: u8,
    /// The practice aids (crate::practice), all off by default.
    pub practice: Option<crate::practice::Practice>,
    /// The in-game settings overlay (settings_overlay.rs; harness-owned, made on the first tick).
    pub settings: Option<crate::settings_overlay::Overlay>,
    /// The set-flow screens' layer (setflow/mod.rs; harness-owned, drawn on the online select only).
    setflow: crate::setflow::SetFlowLayer,
    /// Without UI mods: the batch and atlas the set-flow layer and the settings overlay share, built once at boot.
    shared: Option<crate::setflow::Shared>,
    hud_request: Option<bool>,
    /// The FPS / ping readout's choices (online, offline), read from settings.cfg on first use (`perf_prefs`).
    perf: Option<(bool, bool)>,
    /// Live video changes from the settings overlay: the pacer's (taken by the main loop) and the presenter's
    /// (applied at the next present). Presentation only.
    pacing: Option<melee_platform::main_loop::Pacing>,
    video: Vec<(String, String)>,
    iso: String,
    mods_dir: Option<String>,
    presets: Presets,
    e: Option<melee_engine::Engine>,
    frame: Option<Vec<melee_gx::draw::DrawCmd>>,
    /// The decode thread's packed vertex/index data for `frame` (async GX, see `boot`).
    packed: Option<melee_gx::render::Packed>,
    /// A rollback run under async GX decode: the ticket of the tick's shown frame (ticket, tag, the tick's newest game
    /// frame), fetched by the present (`play_net::TickFrame::Ticket`), so the decode runs off the tick.
    pending: Option<(u64, u64, u64)>,
    /// A scripted netplay match's pad script, fed by game frame (see `np_script_in`).
    np_script: Option<std::rc::Rc<std::cell::RefCell<melee_platform::script::PadScript>>>,
    /// The tick's local pad was taken by the settings overlay / a link confirmation / the UI (np_script_in).
    np_ui_took: std::rc::Rc<std::cell::Cell<bool>>,
    /// The pad script as it stood before this tick's poll, for a match that begins in this tick (np_script_begin).
    np_script_seed: Option<melee_platform::script::PadScript>,
    /// The pad script's position before this tick's poll (np_script_in).
    script_pos0: Option<(usize, i32, i32)>,
    /// The ticket check of the frames the present fetched (`fetch_pending`).
    tickets: crate::play_net::TicketCheck,
    presenter: Option<Presenter>,
    /// The content aspect of `frame` (melee_engine view::aspect when it was taken).
    frame_aspect: f32,
    headless: bool,
    tick_no: u64,
    /// The tick whose frame was last handed to the presenter (its `arrive_gap`).
    handed_tick: u64,
    /// The present check of a match (the heartbeat's `match presents` part): see [`PresentCheck`].
    pcheck: PresentCheck,
    age: u32,
    menu_at: Option<(u8, u16)>,
    /// (mode, scene kind) of the current scene
    cur: (u8, u8),
    /// scenes entered so far (the shot index)
    scene_no: u32,
    matches: u32,
    quit_after: Option<u32>,
    pub(crate) max_frames: Option<u64>,
    shot_dir: Option<PathBuf>,
    shot_ages: Vec<u32>,
    shot_pending: Option<String>,
    /// The last tick entered a scene (its setup ran in it: the match's setup tick is the longest of a match): that
    /// frame presents at once, and a tick its time left owing runs in the next frame instead of behind it in this
    /// one (pacing only; `present_now`).
    scene_tick: bool,
    /// the last stage-select hover logged (`tick N: sss hover K` on each change)
    sss_hover_logged: i32,
    quit: bool,
    pub failed: Option<String>,
    interp: bool,
    pub skip_intro: bool,
    /// Sound on (no --no-audio, audio.cfg on): melee_audio's sim, as the match (port/sfxparity), the menus' calls routed by name.
    pub audio_on: bool,
    audio: Option<crate::audio::Audio>,
    /// `--record FILE`: the replay being written (streamed to the file as it goes, play_net::Recorder).
    pub rec: Option<crate::play_net::Recorder>,
    /// `--replay FILE`: the replay being played back.
    pub feed: Option<crate::play_net::ReplayFeed>,
    /// `--netplay host|join ADDR`: the rollback peer.
    pub net: Option<crate::play_net::NetDriver>,
    /// `MELEE_PLAY_SYNCTEST=K`: SyncTest on every match frame.
    pub sync: Option<crate::play_net::PlaySync>,
    /// Savestates offered to a host (core v1.1 `state_*`): the match runs under a [`Hosted`] session.
    pub hosted: bool,
    pub hosted_g: Option<Hosted>,
    /// The run snapshots the engine (netplay, synctest, or a replay of such a run): frames are copied off the arena.
    pub rollback_mode: bool,
    /// Detached frame copies kept by content (see `play_net::Detacher`).
    detach: crate::play_net::Detacher,
    /// Offline input delay (practice parity, input_delay.rs): matches only, never under netplay / a replay feed.
    pub delay_line: crate::input_delay::DelayLine,
    /// The gd-ui capture masks of the last tick (PresHost::port_masks) and the buttons held from a capture's release,
    /// kept from the game until released (as the settings overlay's close swallows).
    ui_capture: [u32; 4],
    ui_swallow: [u16; 4],
    ui_guard: [u32; 4],
    hud_rates: crate::np_hud::HudRates,
    /// A match scene was entered: the session takes the engine at the next tick.
    arm: bool,
    /// gd-ui-v1 presentation mods (MELEE_WASM_MODS, modules importing gd_ui): harness-owned, never in the arena, so a
    /// savestate load or rollback never rewinds them. None with no UI mod: nothing runs and nothing is drawn.
    pub ui: Option<melee_modhost::ui::PresHost>,
    /// The Envoy effects layer's per-present inputs (crate::envoy_fx).
    envoy_fx: crate::envoy_fx::EnvoyFx,
    /// The menu camera's C-stick tilt for our own menu screens (crate::envoy_fx::MenuCam).
    menu_cam: crate::envoy_fx::MenuCam,
    /// gd-lab-v1: the lab match (the engine while a Lab mod runs a match), its overlay painter, the clock of the
    /// offline commands and this tick's commands.
    pub lab: Option<crate::lab::LabRun>,
    lab_gfx: Option<(crate::ui::Ui, melee_gx::shim::GxShim)>,
    lab_clock: i32,
    lab_cmds: Vec<melee_modhost::lab::LabCmd>,
    /// How many of `lab_cmds` are the host's (they come first); the rest are the guest's.
    lab_cmds_host: usize,
    /// The lockstep frame of this tick's pads (online lab: the desync check's key).
    lab_frame: Option<u32>,
    /// The lab RNG's seed (the agreed netplay seed, else the test seed).
    pub lab_seed: u32,
    /// The Lab is frozen and its sound is held (music paused, stage sfx ducked), so a frozen frame doesn't loop.
    lab_audio_held: bool,
    /// Launched as the LAB (`MELEE_SCENE=mode=lab..`, the browser's Modes / LAB relaunch): only then does a loaded Lab
    /// mod take the engine offline. Any other match with lab.wasm loaded is ordinary play (START pauses, no HUD).
    pub lab_launch: bool,
    /// MELEE_PRESENT_DUMP's count so far.
    dumped: u64,
    /// The game frame `MELEE_FRAME_DUMP` last wrote (a frame shown twice is dumped once).
    last_dump_frame: Option<u32>,
    /// presents outside a match so far (`MELEE_FRAME_DUMP_MENUS`)
    menu_presents: u32,
    dump_buf: Vec<(std::path::PathBuf, (u32, u32, Vec<u8>))>,
    /// `--np-spectate`: the match host's spectate service (spectate.rs).
    pub spec_server: Option<crate::spectate::SpecServer>,
    /// `--spectate`: this run is a spectator; the feed's records arrive from the host.
    pub spec_client: Option<crate::spectate::SpecClient>,
    /// Replay playback controls (replay_ctl.rs).
    pub ctl: Option<crate::replay_ctl::Ctl>,
    rticks: u64,
    seek_base: Option<melee_engine::snapshot::Base>,
    /// (feed tick, memory, frames, ended, the sound objects: host state the memory snapshot skips, as `ModesSnap`'s)
    seek_snaps: Vec<(usize, melee_engine::snapshot::SnapRef, u32, bool, Option<std::sync::Arc<melee_audio::posobj::SoundObjsSave>>)>,
    /// gd-ui-v1.2 host side of the in-game browser (browser.rs).
    browser: browser::State,
    /// The settings overlay's SESSION exit picked this tick (true: main menu, false: quit), run after the step.
    exit_req: Option<bool>,
    /// MELEE_BOOT_MENU=1 (a "Return to main menu" relaunch): leave the boot's opening / title for the main menu.
    boot_menu: bool,
    /// Set while relaunching for a match whose YouGame room this process keeps (`room_keeper`): the report file.
    pub(crate) room_report: Option<std::path::PathBuf>,
    /// `MELEE_POSE_RIG=1` (pose_rig.rs): the offline pose rig, None otherwise.
    pose_rig: Option<crate::pose_rig::Rig>,
    /// The tick whose frame `frame` holds, and the tick whose frame the last present drew (None: no new frame).
    frame_tick: u64,
    presented_tick: Option<u64>,
    /// The scene kind the held frame was drawn in (the set flow's cover and present log go by the presented frame's
    /// scene, not the scene after the latest tick).
    frame_scene: u8,
}

/// `MELEE_TEST_TYPE=<tick>:<text>`: what the real keyboard types on that tick, if the search has it (a line end is Enter).
/// Test only; compiled out of real-net builds.
#[cfg(not(feature = "real-net"))]
fn test_type(tick: u64, q: &mut Vec<u32>) {
    let Ok(v) = std::env::var("MELEE_TEST_TYPE") else { return };
    if let Some((_, text)) = v.split_once(':').filter(|(at, _)| at.parse() == Ok(tick)) {
        q.extend(text.chars().map(|c| if c == '\n' { 1 << 24 | 1 } else { 3 << 24 | c as u32 }));
    }
}

/// The game's settings pages are up: a real keyboard's keys press port 1's buttons there, except keys that are a pad's.
fn page_keys(pads: &PadSystem, port: &mut melee_types::PADStatus) {
    use winit::keyboard::KeyCode::*;
    let keys = [(Enter, PAD_BUTTON_A), (Escape, PAD_BUTTON_B), (Tab, PAD_TRIGGER_R), (ArrowUp, PAD_BUTTON_UP), (ArrowDown, PAD_BUTTON_DOWN), (ArrowLeft, PAD_BUTTON_LEFT), (ArrowRight, PAD_BUTTON_RIGHT)];
    for (_, b) in keys.into_iter().filter(|&(k, _)| pads.keys_down.contains(&k) && !pads.key_bound(k)) {
        (port.button, port.err) = (port.button | b, PAD_ERR_NONE);
    }
}

/// F1 is down. While a UI holds the keyboard the key goes there: to the search, or to what is `open`, where it stays
/// noted, or its repeat would open that again.
fn f1_down(pads: &mut PadSystem, open: bool, searching: bool) -> bool {
    use winit::keyboard::KeyCode::F1;
    (pads.focused && pads.keys_down.contains(&F1))
        || pads.ui_keys.is_some() && (open && pads.ui_key_pressed == Some(F1) || searching && pads.ui_key_pressed.take_if(|k| *k == F1).is_some())
}

/// The overlay has the keyboard; `opened` now, and a key a mod got before is no press in it.
fn take_keyboard(pads: &mut PadSystem, opened: bool) {
    // not F1 itself: its held state is the overlay's toggle edge, and its auto-repeat would reopen it
    pads.hold_keyboard(true, Some(winit::keyboard::KeyCode::F1));
    if opened {
        pads.ui_key_pressed = None;
    }
}

/// What F1 and the combo open in `scene`. `menu`: it is one made of plates; that value outlives the menus, so the scene
/// comes first.
fn opens(scene: u32, menu: impl Fn() -> bool) -> Opens {
    if scene == melee_types::GS_MENU && menu() { Opens::Page } else { Opens::List }
}

impl RetailPlay {
    /// The FPS / ping readout's choices: online matches on unless turned off, offline off unless turned on (Ctrl+F,
    /// settings.cfg `perf_overlay_online` / `perf_overlay_offline`, MELEE_PERF_OVERLAY_ONLINE / _OFFLINE).
    /// The readout's context is online while a session runs its match (not once it is over: the Unranked results
    /// fallback keeps `net` with its link taken, `MELEE_SLIPPI_AFTER`).
    fn perf_online(&self) -> bool {
        self.net.as_ref().is_some_and(|n| !matches!(n.phase, crate::play_net::NetPhase::Done)) && SLIPPI_AFTER_AT.load(std::sync::atomic::Ordering::Relaxed) == 0
    }

    fn perf_prefs(&mut self) -> (bool, bool) {
        *self.perf.get_or_insert_with(|| {
            let mut c = crate::cfg::open();
            (c.get_int(PERF_KEY_ONLINE, 1) != 0, c.get_int(PERF_KEY_OFFLINE, 0) != 0)
        })
    }

    pub fn new(iso: String, mods_dir: Option<String>, presets: Presets, headless: bool, shot_dir: Option<PathBuf>, shot_ages: Vec<u32>, quit_after: Option<u32>, max_frames: Option<u64>) -> RetailPlay {
        if !headless {
            crate::settings_overlay::prefetch_devices(); // off the match's first tick (the overlay is built there)
        }
        RetailPlay {
            iso, mods_dir, presets, e: None, frame: None, packed: None, pending: None, np_script: None, np_ui_took: Default::default(), np_script_seed: None, script_pos0: None, tickets: Default::default(), presenter: None, frame_aspect: 4.0 / 3.0, headless, tick_no: 0, handed_tick: 0, pcheck: PresentCheck::default(), wait: WaitScreen::default(), links: Default::default(), wait_shot: 0, age: 0, menu_at: None, cur: (0xFF, 0xFF), scene_no: 0,
            matches: 0, quit_after, max_frames, shot_dir,
            shot_ages: if shot_ages.is_empty() { vec![90] } else { shot_ages },
            shot_pending: None, scene_tick: false, sss_hover_logged: -1, quit: false, failed: None, interp: false, skip_intro: false, audio_on: false, audio: None,
            rec: None, feed: None, net: None, sync: None, hosted: false, hosted_g: None, rollback_mode: false, detach: Default::default(), delay_line: crate::input_delay::DelayLine::new(0), ui_capture: [0; 4], ui_swallow: [0; 4], ui_guard: [0; 4], hud_rates: Default::default(), arm: false, practice: None, settings: None, setflow: crate::setflow::SetFlowLayer::new(), shared: None, hud_request: None, perf: None, pacing: None, video: Vec::new(),
            lab: None, lab_gfx: None, lab_clock: 0, lab_cmds: Vec::new(), lab_cmds_host: 0, lab_frame: None, lab_seed: 12345, lab_audio_held: false, lab_launch: false, dumped: 0, last_dump_frame: None, menu_presents: 0, dump_buf: Vec::new(),
            spec_server: None, spec_client: None, ctl: None, rticks: 0, seek_base: None, seek_snaps: Vec::new(), browser: Default::default(), exit_req: None, room_report: None, pose_rig: None, frame_tick: 0, presented_tick: None, frame_scene: 0xFF, boot_menu: std::env::var("MELEE_BOOT_MENU").is_ok_and(|v| v == "1"),
            envoy_fx: Default::default(),
            menu_cam: Default::default(),
            ui: match melee_modhost::ui::PresHost::from_env() {
                Ok(h) => h,
                Err(e) => {
                    log(&format!("ui mods: {e}"));
                    None
                }
            },
        }
    }

    fn boot(&mut self) -> Result<melee_engine::Engine, String> {
        let mut margs: Vec<String> = self.mods_dir.iter().flat_map(|d| ["--mods".to_string(), d.clone()]).collect();
        margs.extend(["--iso".to_string(), self.iso.clone()]);
        crate::set_engine_mods(&margs)?;
        // HSD_SisLib_FontAtlas (main.dol) is loaded by Engine::boot_host.
        let t_boot = std::time::Instant::now();
        let disc = crate::engine_disc(&self.iso)?;
        let t_disc = t_boot.elapsed();
        unsafe {
            melee_engine::engine::RENDER = !self.headless;
            melee_engine::engine::PLAY_VIEW = true;
            // a scene's first frame runs in the tick that enters it, as the C build's scene loop (frame-exact vs its shots)
            melee_engine::engine::ENTRY_RUNS_FRAME = true;
        }
        if self.audio_on {
            match crate::audio::Audio::boot(&self.iso, self.headless) {
                Ok(au) => {
                    // the TU hooks (post-link) and the scene's per-frame update, before the engine links
                    crate::engine_audio::attach(false);
                    unsafe { melee_modes::tu::ext_hook::AUDIO_ROUTE = Some(crate::engine_audio::route_by_name) };
                    self.audio = Some(au);
                }
                Err(e) => log(&format!("audio off: {e}")),
            }
        }
        // The boot mode (gmboot.c) is the memory-card scene, which the port skips with no card (the C build's unattended
        // runs: SceneLaunch_SkipMemcard); its bootOnLoad then picks the mode: the opening movie, or the title when the
        // intro is skipped. MELEE_RETAIL_FIRST=<GameModeKind> starts elsewhere.
        let boot_pick = if self.skip_intro { melee_types::GM_TITLE } else { melee_types::GM_OPENING_MV } as u8;
        let mut first = std::env::var("MELEE_RETAIL_FIRST").ok().and_then(|v| v.parse::<u8>().ok()).unwrap_or(boot_pick);
        // MELEE_SCENE="mode=classic;p1=fox;step=N;difficulty=D" (the C build's 1P scene launch, gw_runtime.c): the mode's
        // OnLoad skips its character select and starts at stage N
        // MELEE_POSE_RIG=1 (pose_rig.rs): its own VS scene, ahead of MELEE_SCENE; offline only
        if let Some(cfg) = crate::pose_rig::Config::from_env() {
            if self.net.is_some() || self.sync.is_some() || self.feed.is_some() || self.hosted || self.spec_client.is_some() || self.rollback_mode {
                log("pose rig: refused: it is offline only (netplay, replay playback, SyncTest, spectating and hosted states run without it)");
            } else if self.presets.scenario.is_some() {
                log("pose rig: refused: a match preset (--match) is already set");
            } else {
                match melee_engine::scenario::Scenario::parse(&cfg.scene()) {
                    Ok(s) => {
                        log(&format!("MELEE_POSE_RIG: VS match (no menus): {}", cfg.scene()));
                        self.presets.scenario = Some(s);
                        let mut rig = crate::pose_rig::Rig::new(cfg);
                        rig.dumping = frame_dump().is_some();
                        rig.dump_dir = frame_dump().map(|d| d.0);
                        self.pose_rig = Some(rig);
                    }
                    Err(e) => log(&format!("pose rig: off: scene: {e}")),
                }
            }
        }
        if self.presets.scenario.is_none() {
            if let Ok(v) = std::env::var("MELEE_SCENE") {
                match melee_engine::scenario::Scenario::parse(&v) {
                    Ok(s) if s.onep_mode >= 0 => self.presets.scenario = Some(s),
                    // Geno's LAB (gw_sl_modes "lab": GM_LAB, its own mode row over VS's machinery). Its select screens
                    // are the port's kit screens, which the retail flow does not run: the scene launches its match only.
                    Ok(s) if s.game_mode == melee_modes::tu::geno_lab_mode::GM_LAB as i32 && matches!(s.entry_state, -1 | 2) => {
                        log("MELEE_SCENE: Geno LAB match (mode=lab)");
                        self.lab_launch = v.split(';').any(|kv| kv.trim().eq_ignore_ascii_case("mode=lab"));
                        self.presets.scenario = Some(s)
                    }
                    Ok(s) if s.game_mode == melee_modes::tu::geno_lab_mode::GM_LAB as i32 => log("MELEE_SCENE: mode=lab launches the LAB match only (its CSS/SSS are kit screens, not in the retail flow)"),
                    // a VS match straight from the boot (gw_runtime.c's VS scene launch, at=match): fighters by retail name,
                    // ck:, or an m-ex disc's own names / mexint:N / mexext:N (`p1=ultimatekirby`), resolved once the
                    // disc's MxDt.dat is read. Its CSS/SSS (at=css|sss) stay with the retail menus, so only the match.
                    Ok(s) if matches!(s.game_mode, -1 | 2) && matches!(s.entry_state, -1 | 2) => {
                        log("MELEE_SCENE: VS match (no menus)");
                        self.presets.scenario = Some(s)
                    }
                    Ok(_) => log("MELEE_SCENE: at=css|sss is the retail menus' job: only the match (at=match) launches this way"),
                    Err(e) => log(&format!("MELEE_SCENE: {e}")),
                }
            }
        }
        // The memory card (MELEE_CARD=0 turns it off; MELEE_CARD_PATH moves it): with it the boot mode is the real
        // memory-card scene (gmboot.c / gmscmemcard.c: load the save, or offer to create one), which then hands over
        // to the opening or the title. A scenario launch stays save-less (the C's scene launches skip the card).
        let mut card = false;
        if let Some(scn) = self.presets.scenario.take() {
            first = melee_engine::scenario::boot_mode(&scn);
            // `skipmemcard=0` opts a scene launch back into the card (gw_SceneLaunch_SkipMemcard)
            let skip = std::env::var("MELEE_SCENE").map(|v| melee_engine::scenario::skip_memcard(&v)).unwrap_or(-1);
            unsafe { melee_engine::engine::SKIP_MEMCARD = skip };
            card = skip == 0 && scn.onep_mode >= 0 && melee_engine::card::configured_base().is_some();
            if scn.onep_mode >= 0 {
                // as the C: the boot (memory-card) scene runs, skips its prompt and hands over to the mode
                unsafe { melee_engine::engine::BOOT_GAME_MODE = first as i32 };
                first = melee_types::GM_BOOT as u8;
            }
            melee_engine::scenario::install(scn);
        } else if melee_engine::card::configured_base().is_some() {
            card = true;
            if std::env::var_os("MELEE_RETAIL_FIRST").is_none() {
                first = melee_types::GM_BOOT as u8;
            }
        }
        unsafe {
            melee_engine::engine::CARD_ON = card;
            melee_engine::engine::BOOT_SKIP_INTRO = self.skip_intro;
        }
        self.stage_look_rules();
        let t_pre = t_boot.elapsed();
        let e = melee_engine::Engine::boot_modes(disc, 64 << 20, PadSystem::headless(), first)?;
        if std::env::var_os("MELEE_BOOT_TIMES").is_some() {
            let pn = melee_engine::archive::PARSE_NS.load(std::sync::atomic::Ordering::Relaxed);
            log(&format!("boot times: disc {:.1} ms, to engine {:.1} ms, engine boot {:.1} ms ({:.1} ms archive parse so far)", t_disc.as_secs_f64() * 1e3, t_pre.as_secs_f64() * 1e3, (t_boot.elapsed() - t_pre).as_secs_f64() * 1e3, pn as f64 / 1e6));
        }
        if self.audio.is_some() {
            // the menu TUs' sound hooks, over the seams' silent defaults (which the link above installs)
            crate::engine_audio_gen::install_menus();
        }
        self.apply_rules();
        // the character-select art for the presentation mods (the Envoy picker): decoded from the player's own MnSlChr
        // into host memory, outside the game arena, never read by the sim
        // ... and for the set-flow screens' cards and board, UI mods or not (agy #3: a plain run has the portraits)
        // Every run, on the system heap: a run with the online menus boots in the rollback modes, where the boot is in
        // the game scope (Dec 9 live test: the old `!arena` gate skipped the art there and every card drew DISC ART)
        // The files are read in this scope (a disc read records the file in the disc's tables, which live with the
        // game's statics: agy rv53 #3); only the pictures are built on the system heap, and the files dropped here.
        {
            let (mut chr, mut map) = (melee_engine::fighter_art::read_file(), melee_engine::stage_art::read_file());
            {
                let _h = SysHeap::enter();
                melee_engine::fighter_art::build_into_ui_from(chr.as_deref_mut());
                // the strike board's stage icons, previews and name plates (MnSlMap), the same way
                melee_engine::stage_art::build_into_ui_from(map.as_deref_mut(), &melee_modes::tu::slippi_css::ONLINE_STAGES);
                log(&crate::setflow::art_source_line());
            }
            drop((chr, map));
        }
        // without UI mods the native layers (set flow, settings overlay) share one batch and atlas, built now: never
        // lazily in a fight (agy #5), never in the arena
        if self.ui.is_none() && self.shared.is_none() {
            let _h = SysHeap::enter();
            self.shared = Some(crate::setflow::Shared::new());
        }
        // GX decode on its own thread, as play.rs does for its engine match (port/memfix): the windowed retail flow
        // never snapshots the arena (play turns trim on), so the thread's frames may hold its blocks. Without this the
        // FIFO decode and draw packing ran inside every tick (Temple 4P: tick p50 5.7 ms instead of ~2).
        // MELEE_GX_SYNC=1 keeps decoding in the tick; headless runs (golden, gate) never decode on a thread.
        // A rollback run (no trim) decodes on the thread too: its jobs wait out every snapshot save / load
        // (gxbridge::enable_async, notes/zero-hitch.md "Async decode in rollback runs").
        if !self.headless && std::env::var_os("MELEE_GX_SYNC").is_none() {
            melee_engine::gxbridge::enable_async();
            log(&format!("GX decode on its thread{}", if melee_engine::arena::trim() { "" } else { " (rollback run: jobs wait out snapshots)" }));
            // screenshots show exactly their tick: take each frame when it is decoded
            melee_engine::gxbridge::shim().wait_frame = (self.shot_dir.is_some() || frame_dump().is_some()) && std::env::var_os("MELEE_SHOT_NOWAIT").is_none();
        }
        Ok(e)
    }

    /// The mix captured since the last call (a capture-mode audio: headless, or a core v1.1 host's).
    pub fn take_audio(&mut self) -> Vec<i16> {
        self.audio.as_mut().and_then(|a| a.capture.as_mut()).map(std::mem::take).unwrap_or_default()
    }

    /// The engine wherever it is (the retail flow's, or under the netplay / synctest session).
    fn engine(&self) -> Option<&melee_engine::Engine> {
        use crate::play_net::NetPhase;
        if let Some(e) = self.e.as_ref() {
            return Some(e);
        }
        if let Some(NetPhase::InMatch(g)) = self.net.as_ref().map(|n| &n.phase) {
            return Some(&g.e);
        }
        if let Some(l) = self.lab.as_ref() {
            return Some(&l.g.e);
        }
        if let Some(h) = self.hosted_g.as_ref() {
            return Some(&h.g.e);
        }
        self.sync.as_ref().and_then(|s| s.g.as_ref()).map(|g| &g.e)
    }

    /// What a stage that loads now is for, before every step.
    fn stage_look_rules(&self) {
        let demo = matches!(self.cur.0 as u32, melee_types::GM_TITLE | melee_types::GM_OPENING_MV);
        // someone else has to come to the same match: a host with its own network, a replay that is played or recorded
        let others = self.feed.is_some() || self.hosted || HOSTED_STATES.load(std::sync::atomic::Ordering::Relaxed) || cfg!(feature = "corev1");
        let same = others || self.rec.is_some();
        // and to the same menus, where the cursors find the icons by their places in the file
        let same_menus = same || self.net.as_ref().is_some_and(|n| n.css());
        use crate::part_choice::Who;
        let who = match self.net.as_ref() {
            // which player is this one is not known
            _ if others || self.spec_client.is_some() => Who::Nobody,
            Some(n) => Who::Own(n.local_port()),
            None => Who::All,
        };
        crate::stage_looks::set_run(same || self.net.is_some() || self.spec_client.is_some(), demo, !same_menus, who);
    }

    /// One engine tick with these pads: the mode loop, or the match frame(s) under the netplay / synctest session.
    /// Returns whether a new scene was entered.
    fn step(&mut self, mut four: [melee_types::PADStatus; 4]) -> bool {
        use crate::play_net::*;
        if let Some(nd) = self.net.as_mut() {
            // the test's results presses outlast the results: a START that reaches the stage select picked the stage under
            // the cursor (Random), so match 2's stage changed from run to run. The scripts pick with A, so
            // MELEE_NP_SCRIPT_NO_START=1 drops START there too (the local pad, before it is sent and recorded)
            if self.cur.1 == melee_types::GS_SSS as u8 && std::env::var("MELEE_NP_SCRIPT_NO_START").map_or(false, |v| v == "1") {
                four[0].button &= !0x1000;
            }
            match nd.phase {
                NetPhase::InMatch(_) => {
                    // test pad scripts (css_pair.sh) are timed in render ticks; a START meant for the results that lands in
                    // the next match would pause it, so MELEE_NP_SCRIPT_NO_START=1 drops START in a match
                    if std::env::var("MELEE_NP_SCRIPT_NO_START").map_or(false, |v| v == "1") {
                        four[0].button &= !0x1000;
                    }
                    nd.tick_match(&four[0], self.rec.as_mut());
                    match nd.slippi_desyncs() {
                        Some((_, h)) if h > 0 => notice("DESYNC DETECTED", melee_platform::overlay::WARN, 0),
                        Some((sft, _)) if sft > 0 => notice("Desync Risk", melee_platform::overlay::WARN, 0),
                        _ => {}
                    }
                    if let NetPhase::InMatch(g) = &mut nd.phase {
                        if let Some(t) = g.take_tick_frame() {
                            if Self::hand_tick_frame(&mut self.frame, &mut self.pending, &mut self.tickets, t) {
                                self.pcheck.unshown();
                            }
                            // the frame's scene (a ticket's is set by `fetch_pending`; agy rv53 #5)
                            if self.frame.is_some() {
                                self.frame_scene = self.cur.1;
                            }
                            self.frame_aspect = melee_engine::view::aspect();
                        }
                    }
                    if let Some(err) = nd.error.clone() {
                        log(&nd.summary());
                        nd.write_hashes();
                        if crate::slippi_link::inprocess() && nd.slippi.is_some() {
                            // the online loop in this window (Slippi Dolphin and Hero: DISCONNECTED, then the select):
                            // the engine comes back from the session and the window goes on to the online select
                            log(&format!("online select: the match ended early ({err}); back to the online select"));
                            if let NetPhase::InMatch(g) = std::mem::replace(&mut nd.phase, NetPhase::Done) {
                                self.e = Some(g.into_engine().0);
                            }
                            let mode = melee_modes::tu::slippi_css::with(|o| o.mode).to_string();
                            if self.slippi_back_inprocess(("MELEE_SLIPPI_BACK", &mode), std::env::var("MELEE_SLIPPI_BACK_PAD_SCRIPT").ok()) {
                                notice("DISCONNECTED", melee_platform::overlay::BAD, self.tick_no as u64 + 240);
                                self.ui_status(1, "DISCONNECTED: the online match ended");
                                return false;
                            }
                        }
                        self.failed = Some(err);
                        self.quit = true;
                    } else if nd.end_frame.is_some() && !nd.lingering() {
                        log(&format!("netplay {}: match over at game frame {}", nd.tag(), nd.end_frame.unwrap() - melee_net::session::FIRST));
                        log(&nd.summary());
                        nd.write_hashes();
                        // P2P Direct with several games (mu_play.rs): the next match agreed over the same connection
                        // starts in this engine at once (Engine::next_vs), as the C mode loop's next VS scene
                        #[cfg(feature = "real-net")]
                        if nd.mu.is_some() {
                            if let NetPhase::InMatch(_) = &nd.phase {
                                let g = std::mem::replace(&mut nd.phase, NetPhase::Done);
                                if let Some(scn) = nd.mu_next_match() {
                                    if let NetPhase::InMatch(g) = g {
                                        let (mut e, _) = g.into_engine();
                                        match e.next_vs(scn) {
                                            Ok(()) => {
                                                self.e = Some(e);
                                                self.arm = true;
                                                return false;
                                            }
                                            Err(er) => {
                                                log(&format!("netplay: P2P: the next match did not load: {er}"));
                                                self.e = Some(e);
                                            }
                                        }
                                    }
                                } else {
                                    nd.phase = g;
                                }
                            }
                        }
                        // --np-css: back to the menus in lockstep (results -> CSS -> the next match); else one match
                        let next = if nd.css() { NetPhase::PreMatch } else { NetPhase::Done };
                        if let Some(ls) = nd.ls.as_mut() {
                            ls.resume();
                        }
                        if let NetPhase::InMatch(g) = std::mem::replace(&mut nd.phase, next) {
                            let (e, _) = g.into_engine();
                            log(&format!("netplay {}: final hash {:08X}", nd.tag(), melee_modhost::session_hash(e.neutral_row()[0]) | 1));
                            if let Some(r) = self.rec.as_mut() {
                                nd.flush_rec(r, melee_modhost::session_hash(e.neutral_row()[0]) | 1);
                            }
                            self.e = Some(e);
                        }
                        if !nd.css() {
                            // an online-select set (Direct): back to the select with the same opponent
                            let back = nd.slippi.is_some() && nd.error.is_none();
                            // the link goes with it (kept for the next game's select when the set goes on, else
                            // closed): its socket is released before the select's session binds the same port
                            let link = nd.slippi.take().map(|sr| sr.link).filter(|_| crate::slippi_css_host::set_goes_on());
                            if !(back && self.slippi_set_back(link)) {
                                if back && std::env::var("MELEE_SLIPPI_AFTER").is_ok_and(|v| !v.is_empty()) {
                                    // Unranked: this window shows the results (the game's own scene, played offline
                                    // now), then goes back to the online select (`slippi_after_back`)
                                    log("online select: the match is over; the results, then back to the online select");
                                    SLIPPI_AFTER_AT.store(self.tick_no.max(1) as u64, std::sync::atomic::Ordering::Relaxed);
                                } else {
                                    self.quit = true;
                                }
                            }
                        }
                    }
                    return false;
                }
                NetPhase::PreMatch if nd.css() => {
                    // the menus in lockstep: this tick's local pad is scheduled; a frame runs once the peer's is in
                    let host = nd.host;
                    let lab_on = nd.lab;
                    let ls = nd.ls.as_mut().unwrap();
                    let ready = if lab_on {
                        // GAP-13: this peer's queued lab commands ride with this tick's pad (they apply on its frame)
                        let lab_sh = self.ui.as_ref().and_then(|u| u.lab.clone());
                        let mine: Vec<[u8; 16]> = lab_sh.as_ref().map_or(Vec::new(), |sh| {
                            let mut s = sh.borrow_mut();
                            let n = s.outbox.len().min(melee_modhost::lab::LAB_CMDS_PER_FRAME);
                            s.outbox.drain(..n).map(|c| c.to_bytes()).collect()
                        });
                        ls.push_local_cmds(&four[0], mine);
                        if let Some(sh) = &lab_sh {
                            let mut s = sh.borrow_mut();
                            s.apply_frame = ls.next_push_frame() as i32;
                            s.issuer = if host { 0 } else { 1 };
                            s.delay = ls.delay();
                        }
                        ls.poll();
                        ls.ready_lab().map(|(l, r, lc, rc, fr)| {
                            // the host's commands first on both peers
                            let (hc, gc) = if host { (lc, rc) } else { (rc, lc) };
                            self.lab_cmds_host = hc.iter().filter(|b| melee_modhost::lab::LabCmd::from_bytes(&b[..]).is_some()).count();
                            self.lab_cmds = hc.iter().chain(gc.iter()).filter_map(|b| melee_modhost::lab::LabCmd::from_bytes(b)).collect();
                            self.lab_frame = Some(fr);
                            (l, r)
                        })
                    } else {
                        ls.push_local(&four[0]);
                        ls.poll();
                        ls.ready()
                    };
                    match ready {
                        Some((l, r)) => {
                            four = neutral_pads();
                            four[0] = if host { l } else { r };
                            four[1] = if host { r } else { l };
                            four[0].err = 0;
                            four[1].err = 0;
                        }
                        None => {
                            if ls.silent_secs() > 20 {
                                self.failed = Some("netplay: connection lost: no packets from the other player for 20 s in the menus (they quit, or the network dropped)".into());
                                self.quit = true;
                            }
                            return false;
                        }
                    }
                }
                NetPhase::PreMatch => four = neutral_pads(),
                NetPhase::Done => {
                    // tests (generated pads, MELEE_SLIPPI_NP_PADGEN; the match process has no pad script): a player
                    // on the results: A through the winner card, then Start once on the stats (each port's ready
                    // toggles on Start; a disconnected port is ready by itself). The pads are made connected.
                    let at = SLIPPI_AFTER_AT.load(std::sync::atomic::Ordering::Relaxed);
                    // (`bot` counts only in a `pad-bot` build: without one it is ignored, slippi_np::no_pad_bot)
                    let gen = std::env::var_os("MELEE_SLIPPI_NP_PADGEN")
                        .is_some_and(|v| cfg!(feature = "pad-bot") || v.to_str().is_some_and(|s| s.trim().parse::<u32>().is_ok()));
                    if at != 0 && gen {
                        let age = (self.tick_no as u64).saturating_sub(at);
                        let b = if age < 240 && age % 45 < 2 { 0x0100 } else if (300..302).contains(&age) { 0x1000 } else { 0 };
                        for p in four.iter_mut() {
                            p.err = 0;
                            p.button |= b;
                        }
                    }
                }
            }
        }
        if self.lab.is_some() {
            self.lab_step(four);
            return false;
        }
        if let Some(ps) = self.sync.as_mut() {
            if ps.g.is_some() {
                ps.tick(four);
                let g = ps.g.as_mut().unwrap();
                if let Some(t) = g.take_tick_frame() {
                    if Self::hand_tick_frame(&mut self.frame, &mut self.pending, &mut self.tickets, t) {
                        self.pcheck.unshown();
                    }
                    // the frame's scene (a ticket's is set by `fetch_pending`; agy rv53 #5)
                    if self.frame.is_some() {
                        self.frame_scene = self.cur.1;
                    }
                    self.frame_aspect = melee_engine::view::aspect();
                }
                if let Some(r) = self.rec.as_mut() {
                    r.push(four, melee_modhost::session_hash(g.e.neutral_row()[0]) | 1);
                }
                if self.tick_no % 600 == 0 {
                    let st = &ps.st;
                    let bad = st.mismatches.iter().filter(|m| m.3 != m.4).count();
                    log(&format!("synctest depth {} so far (match frame {}): {} passes, {} hash checks, {bad} neutral mismatches", st.k, g.e.frames, st.passes, st.checked));
                }
                if g.e.ended {
                    let st = &ps.st;
                    // the whole-state hash differs on a windowed run (a resimulated frame's display lists are not decoded, so
                    // the render pass leaves other bytes behind); the neutral (gameplay) hash is the one that must agree
                    let bad: Vec<_> = st.mismatches.iter().filter(|m| m.3 != m.4).collect();
                    log(&format!("synctest depth {}: {} passes, {} hash checks, {} NEUTRAL MISMATCHES ({} whole-state differences)", st.k, st.passes, st.checked, bad.len(), st.mismatches.len()));
                    for m in bad.iter().take(5) {
                        log(&format!("synctest:   mismatch frame {} full {:08x}/{:08x} neutral {:08x}/{:08x}", m.0, m.1, m.2, m.3, m.4));
                    }
                    if !bad.is_empty() {
                        self.failed = Some("synctest mismatches".into());
                    }
                    let (e, _) = ps.g.take().unwrap().into_engine();
                    self.e = Some(e);
                }
                return false;
            }
        }
        if let Some(h) = self.hosted_g.as_mut() {
            use melee_net::session::RbGame;
            // a frame run again after a load takes the pads it last ran with, unless the host gave others
            let next = h.g.frame() + 1;
            let pads = *h.inputs.entry(next).or_insert(four);
            h.g.step(pads);
            // under a core v1 host the frame went to the host through the transcoder: no detached copy (it hashes
            // every texture of the frame, ~12 ms a tick on Pokemon Stadium)
            #[cfg(feature = "corev1")]
            let shown = melee_gx::corev1::active();
            #[cfg(not(feature = "corev1"))]
            let shown = false;
            if shown {
                h.g.drop_frame();
            } else if let Some(f) = h.g.take_frame() {
                self.frame = Some(f);
                self.frame_scene = self.cur.1; // (a rollback / host-handed frame: the last tick's scene)
                // async decode: the thread's packing of exactly these draws (rv25 L6; a detached sync frame has none)
                self.packed = melee_engine::gxbridge::shim().gx.is_async().then(|| melee_engine::gxbridge::shim().gx.packed.take()).flatten();
                self.frame_aspect = melee_engine::view::aspect();
            }
            // each match tick once, as the plain path logs it (a re-run frame is not logged again)
            if h.g.e.frames > h.logged {
                h.logged = h.g.e.frames;
                hash_log(h.g.e.frames as u64, melee_modhost::session_hash(h.g.e.neutral_row()[0]) | 1);
            }
            if h.g.e.ended {
                let h = self.hosted_g.take().unwrap();
                log(&format!("hosted savestates: match over, {} states kept", h.keep.len()));
                let (e, _) = h.g.into_engine();
                self.e = Some(e);
            }
            return false;
        }
        let e = self.e.as_mut().unwrap();
        // the first frame of a match scene: the session takes the engine from here on
        // (after the scene's first frames: the scene's first frame re-creates the host heap block, which a snapshot base
        // must not straddle)
        // (engine frames, not render ticks: a lockstep stall must not move the hand-over)
        if self.arm && !e.ended && e.mode_scene().1 == SCENE_VS && e.frames >= ARM_FRAMES {
            self.arm = false;
            if let Some(nd) = self.net.as_mut() {
                if matches!(nd.phase, NetPhase::PreMatch) && nd.room.is_none() && nd.slippi.is_none() && nd.mu.is_none() {
                    if let Err(er) = nd.next_room() {
                        log(&format!("netplay: {er}"));
                        self.failed = Some(er);
                        self.quit = true;
                        return false;
                    }
                }
                if matches!(nd.phase, NetPhase::PreMatch) && nd.lab {
                    // LabNetplay: the match stays in lockstep; the lab takes the engine on both peers
                    if let Some(sh) = self.ui.as_ref().and_then(|u| u.lab.clone()) {
                        self.lab = Some(crate::lab::LabRun::new(ModesGame::new(self.e.take().unwrap()), sh, self.lab_seed));
                        log("lab: online lab match: the lab takes the engine (lockstep)");
                        self.lab_step(four);
                        return false;
                    }
                }
                if matches!(nd.phase, NetPhase::PreMatch) && !nd.lab {
                    nd.begin_match(self.e.take().unwrap());
                    // the script feed from this tick on: its first frame is the match's first (rv29 H2)
                    if self.np_script_wanted() {
                        self.np_script_begin(true);
                    }
                    return self.step(four);
                }
            } else if let Some(ps) = self.sync.as_mut() {
                ps.g = Some(Box::new(ModesGame::new(self.e.take().unwrap())));
                return self.step(four);
            } else if self.hosted && self.feed.is_none() {
                self.hosted_g = Some(Hosted { g: Box::new(ModesGame::new(self.e.take().unwrap())), keep: Default::default(), inputs: Default::default(), logged: 0 });
                log("hosted savestates: the match runs under the host's state calls");
                return self.step(four);
            } else if self.feed.is_none() && self.rollback_mode && self.lab_launch {
                if let Some(sh) = self.ui.as_ref().and_then(|u| u.lab.clone()) {
                    // offline Lab: the lab takes the engine for the match (snapshots need the rollback run modes)
                    self.lab = Some(crate::lab::LabRun::new(ModesGame::new(self.e.take().unwrap()), sh, self.lab_seed));
                    log("lab: lab match: the lab takes the engine");
                    self.lab_step(four);
                    return false;
                }
            }
        }
        let e = self.e.as_mut().unwrap();
        let vs_tick = !e.ended && e.mode_scene().1 == SCENE_VS;
        e.set_pads(Some(four));
        crate::slp_export::begin_tick(&four);
        let entered = e.tick_modes();
        crate::slp_export::end_tick(!e.ended && e.mode_scene().1 == SCENE_VS);
        let hash = if vs_tick { melee_modhost::session_hash(e.neutral_row()[0]) | 1 } else { 0 };
        if vs_tick {
            hash_log(e.frames as u64, hash);
        }
        if let Some(r) = self.rec.as_mut() {
            r.push(four, hash);
        }
        if let Some(f) = self.feed.as_mut() {
            let i = f.at;
            f.check(i, hash);
            f.at += 1;
        }
        entered
    }

    /// One command-clock frame of the lab match (offline: this tick; online: the lockstep frame that just became ready).
    fn lab_step(&mut self, four: [melee_types::PADStatus; 4]) {
        let online = self.net.as_ref().is_some_and(|n| n.lab);
        let cmds: Vec<melee_modhost::lab::LabCmd> = if online {
            std::mem::take(&mut self.lab_cmds)
        } else {
            let sh = self.lab.as_ref().unwrap().sh.clone();
            let mut s = sh.borrow_mut();
            let n = s.outbox.len().min(melee_modhost::lab::LAB_CMDS_PER_FRAME);
            let mut v: Vec<melee_modhost::lab::LabCmd> = s.outbox.drain(..n).collect();
            v.extend(crate::lab::script_cmds(self.lab_clock));
            self.lab_clock += 1;
            s.apply_frame = self.lab_clock + 1;
            v
        };
        if !online {
            // per-clip animation overrides: hot reload when a file changes (offline LAB only; anim_hot.rs)
            let replay_or_net = self.net.is_some() || self.feed.is_some() || self.spec_client.is_some() || self.ctl.is_some() || self.sync.is_some() || self.hosted_g.is_some();
            let ctx = crate::anim_hot::Ctx { offline_lab: self.lab_launch, replay_or_net };
            if let Some(m) = crate::anim_hot::poll(ctx, self.lab_clock) {
                log(&m);
            }
        }
        let lab = self.lab.as_mut().unwrap();
        {
            // who issued what this frame (gd_lab_applied: the other player's toasts); offline every command is ours
            let n_host = if online { self.lab_cmds_host.min(cmds.len()) } else { cmds.len() };
            let mut s = lab.sh.borrow_mut();
            s.applied.clear();
            s.applied.extend(cmds.iter().enumerate().map(|(i, c)| ((i >= n_host) as u8, *c)));
        }
        let ran = lab.tick(four, &cmds);
        lab.trace(self.lab_clock);
        // a frozen Lab holds the sound like the retail pause (music stream paused, stage sfx ducked); stepping keeps it held;
        let hold = lab.paused && !lab.g.e.ended;
        // re-applied every held frame: a slot load or rewind restores the sound state (it is a snapshotted static)
        if (hold || self.lab_audio_held) && self.audio.is_some() {
            self.lab_audio_held = hold;
            melee_audio::sim::pause_bgm(hold);
            melee_audio::sim::set_pause_duck(hold);
        }
        let hash = if ran { lab.frame_hash() } else { 0 };
        if let (true, Some(fr)) = (online, self.lab_frame.take()) {
            if let Some(ls) = self.net.as_mut().and_then(|n| n.ls.as_mut()) {
                ls.record_hash(fr, hash);
                if fr % 600 == 0 && hash != 0 {
                    log(&format!("lab netplay: lockstep frame {fr} match frame {} hash {hash:08X} ({} checked, {} desyncs)", lab.f, ls.checked, ls.desyncs));
                }
            }
        }
        if let Some(r) = self.rec.as_mut() {
            r.push(four, hash);
        }
        if let Some(f) = lab.take_frame() {
            let mut f = f;
            let gfx = self.lab_gfx.get_or_insert_with(|| (crate::ui::Ui::new(), melee_gx::shim::GxShim::new()));
            gfx.0.clear();
            if lab.overlay(&mut gfx.0) && gfx.0.len() > 0 {
                gfx.0.flush(&mut gfx.1);
                gfx.1.copy_disp(true);
                if let Some(d) = gfx.1.take_frame() {
                    f.extend(d);
                }
            }
            self.frame = Some(f);
            self.frame_scene = self.cur.1; // (a rollback / host-handed frame: the last tick's scene)
            self.frame_aspect = melee_engine::view::aspect();
        }
        if lab.g.e.ended {
            log(&lab.perf_line());
            if let Some(ls) = self.net.as_ref().and_then(|n| n.ls.as_ref()) {
                log(&format!("lab netplay: match over: {} hash checks, {} desyncs{}", ls.checked, ls.desyncs, ls.first_desync.map_or(String::new(), |f| format!(" (first at lockstep frame {f})"))));
                if ls.desyncs > 0 {
                    self.failed = Some("lab netplay desync".into());
                }
            }
            if std::mem::take(&mut self.lab_audio_held) {
                melee_audio::sim::pause_bgm(false);
                melee_audio::sim::set_pause_duck(false);
            }
            let lab = self.lab.take().unwrap();
            let (e, _) = lab.finish().into_engine();
            log(&format!("lab: match over, final hash {:08X}", melee_modhost::session_hash(e.neutral_row()[0]) | 1));
            self.e = Some(e);
        }
    }

    fn tick_once(&mut self, pads: &mut PadSystem) {
        let _sampled = crate::prof::Gate::enter();
        // test aid: MELEE_TEST_STALL="TICK,MS[,EVERY]" sleeps MS before tick TICK (and every EVERY ticks after), the
        // late tick a loaded machine makes (the interpolator's burst handling; wall time only, the sim never sees it)
        if let Ok(v) = std::env::var("MELEE_TEST_STALL") {
            let n: Vec<u64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if let [t, ms, ref rest @ ..] = n[..] {
                let every = rest.first().copied().unwrap_or(0);
                if self.tick_no == t || (every > 0 && self.tick_no > t && (self.tick_no - t) % every == 0) {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
            }
        }
        if self.quit {
            return;
        }
        if self.engine().is_none() {
            match self.boot() {
                Ok(e) => self.e = Some(e),
                Err(err) => {
                    log(&format!("retail boot failed: {err}"));
                    self.failed = Some(err);
                    self.quit = true;
                    return;
                }
            }
        }
        let mut st = [pad_disconnected(); PAD_CHANMAX];
        // a scripted netplay match takes its script by game frame (np_script_in): where the script was before this
        // tick's poll is where a match starting this tick starts it, and while one runs the poll does not move it (the
        // early-input peek below then sees the match's next frame, rv26 M5)
        self.script_pos0 = pads.script.as_ref().map(|s| s.pos());
        pads.read(&mut st);
        if let (Some(sc), Some(m)) = (pads.script.as_mut(), self.np_script.as_ref()) {
            sc.set_pos(m.borrow().pos());
        }
        if let Some(nd) = self.net.as_mut() {
            nd.pre_tick(pads);
        }
        let mut four = [melee_types::PADStatus::zeroed(); 4];
        four.copy_from_slice(&st[..4]);
        let live_pads = four;
        if let Some(f) = self.feed.as_mut() {
            if f.at >= f.r.ticks.len() {
                log(&f.summary());
                if f.bad > 0 || f.rebad > 0 {
                    self.failed = Some(format!("replay diverged at tick {}", f.first_bad.map_or(0, |b| b.0)));
                }
                self.quit = true;
                self.on_quit();
                return;
            }
            four = f.r.ticks[f.at].0;
        }
        let gameplay = matches!(self.cur.1, 2 | 3);
        four = self.delay_line.apply(four, gameplay && self.net.is_none() && self.feed.is_none() && self.sync.is_none());
        let in_vs = self.engine().is_some_and(|e| !e.ended && e.mode_scene().1 == crate::play_net::SCENE_VS);
        // proximity voice chat (voice_host.rs): push to talk, the mute key, the fighters' places; read only
        crate::voice_host::tick(pads, &live_pads, in_vs && self.net.is_some() && self.feed.is_none());
        // the pose rig drives its ports' pads in the match (pose_rig.rs); offline only, never with a session
        let rig_on = self.pose_rig.is_some() && self.net.is_none() && self.sync.is_none() && self.feed.is_none() && !self.hosted;
        if rig_on && in_vs {
            if let Some(r) = self.pose_rig.as_mut() {
                r.pads(&mut four);
            }
        }
        if let Some(pr) = self.practice.as_mut() {
            let _h = SysHeap::enter();
            pr.keys(pads);
            if self.net.is_some() || self.sync.is_some() || self.feed.is_some() {
                pr.forbid_helper("netplay / synctest / replay playback");
            }
            // the VS match only: player slot i is driven by port i in the retail VS mode
            if in_vs {
                pr.auto_lcancel(&mut four, |p| Some(p as i32));
            }
        }
        // gd-ui-v1 input boundary (A4): the same place as lcancel_helper, before set_pads and the rollback submit
        let pres_frame = melee_modhost::pres::PresFrame {
            session: if self.net.as_ref().is_some_and(|n| n.lab) { melee_modhost::pres::Session::LabNetplay } else if self.net.is_some() { melee_modhost::pres::Session::Netplay } else if self.sync.is_some() { melee_modhost::pres::Session::Synctest } else if self.feed.is_some() { melee_modhost::pres::Session::Replay } else { melee_modhost::pres::Session::Offline },
            scene: (self.cur.0 as i32, self.cur.1 as i32),
            match_frame: self.age as i32,
        };
        // the Item Lab's slow motion / pause / frame advance (offline only): a held tick is not run at all, and the
        // UI's synced signals wait for the next tick that runs (melee_modes envoy::LAB_HELD)
        let lab_hold = self.net.is_none() && self.sync.is_none() && self.feed.is_none() && gameplay && !unsafe { melee_modes::tu::envoy::lab_tick_runs(self.tick_no as u64) };
        unsafe { melee_modes::tu::envoy::LAB_HELD = lab_hold };
        // melee:// links (link_host.rs): an open confirmation takes the pads before the overlay and the game see them
        let link_owns = self.link_owns_pads();
        self.link_input(pads, &live_pads, &mut four);
        let overlay_keys = self.settings_input(pads, &live_pads, &mut four);
        if self.feed.is_none() && !link_owns && !overlay_keys && pads.focused && melee_modes::tu::mnsettings::up() {
            page_keys(pads, &mut four[0]);
        }
        let overlay_mask = self.settings.as_ref().map_or([0; 4], |o| o.masked);
        let mut chat_taken = [false; 4];
        // text chat (chat.rs): a controller typing reaches the game neutral, before the UI captures and the rollback
        // submit, so the peer and the replay see the same neutral pad this side plays
        if self.feed.is_none() {
            let _h = SysHeap::enter();
            let online_match = self.net.is_some() && in_vs;
            crate::chat::set_scene(online_match, melee_modes::tu::slippi_css::active());
            chat_taken = crate::chat::filter_pads(&mut four);
        }
        // the keyboard's owners, in order: a link's prompt (it reads the pads' keys), the settings overlay, a UI mod's
        // capture, the Nucleus page's search
        let searching = !link_owns && unsafe { melee_modes::tu::mnnucleus_search::active() };
        if let Some(u) = self.ui.as_mut() {
            u.set_native_modal(self.settings.as_ref().is_some_and(|o| o.open));
            u.set_session(pres_frame.session);
            u.retail_scene(self.cur.0 as i32, self.cur.1 as i32, gameplay);
            // GAP-14: the keyboard goes to a KEYBOARD capture instead of the pads while one exists
            match (u.keyboard_wanted(), pads.ui_keys.as_mut()) {
                (true, Some(q)) => {
                    u.push_keys(q);
                    q.clear();
                }
                (true, None) => pads.ui_keys = Some(Vec::with_capacity(256)),
                (false, _) => {
                    u.push_keys(&[]);
                    if !overlay_keys && !searching {
                        pads.hold_keyboard(false, None);
                    }
                }
            }
            let pre = four;
            u.input(&mut four, &pres_frame);
            // a capture let go (its B / A): the buttons still held stay from the game until released, as the overlay's
            // (and its sticks / triggers until back at rest, two seconds at most); never a replay feed's pads
            let now = u.port_masks();
            for p in 0..4 {
                let l = &pre[p];
                let rest = [l.stickX, l.stickY, l.substickX, l.substickY].iter().all(|v| v.unsigned_abs() < 40) && l.triggerLeft < 40 && l.triggerRight < 40;
                self.ui_swallow[p] &= l.button;
                self.ui_guard[p] = if rest { 0 } else { self.ui_guard[p].saturating_sub(1) };
                if self.feed.is_some() {
                    (self.ui_swallow[p], self.ui_guard[p]) = (0, 0);
                } else if self.ui_capture[p] & melee_platform::pad_read::MASK_ANALOG != 0 && now[p] & melee_platform::pad_read::MASK_ANALOG == 0 {
                    self.ui_swallow[p] = l.button;
                    self.ui_guard[p] = if rest { 0 } else { crate::settings_overlay::GUARD_TICKS };
                }
                let m = self.ui_swallow[p] as u32 | if self.ui_guard[p] > 0 { melee_platform::pad_read::MASK_ANALOG } else { 0 };
                melee_platform::pad_read::apply_mask(&mut four[p], m);
            }
            self.ui_capture = now;
        } else {
            // no UI host: nothing captures, nothing held from one (a stale capture would fake a release later)
            (self.ui_capture, self.ui_swallow, self.ui_guard) = ([0; 4], [0; 4], [0; 4]);
        }
        if self.feed.is_none() && !overlay_keys && self.ui.as_ref().is_none_or(|u| !u.keyboard_wanted()) {
            pads.hold_keyboard(searching, None);
            if let Some(q) = pads.ui_keys.as_mut() {
                #[cfg(not(feature = "real-net"))]
                test_type(self.tick_no, q);
                melee_modes::tu::name_keyboard::keys(q);
                q.clear();
            }
        }
        // the masks reach what holds input read before them (input_delay::compose_masks): the early-input sampler (its
        // hints carry what the confirmed input will, never a menu's presses) and the offline input delay's queue (a
        // menu's input queued there must not reach the match once the menu closes)
        let ui_ports: [u32; 4] = std::array::from_fn(|p| {
            let held = self.ui_swallow[p] as u32 | if self.ui_guard[p] > 0 { melee_platform::pad_read::MASK_ANALOG } else { 0 };
            melee_platform::pad_read::merge_mask(self.ui.as_ref().map_or(0, |_| self.ui_capture[p]), held)
        });
        let (queue_mask, sampler_mask) = crate::input_delay::compose_masks(self.feed.is_some(), link_owns, self.link_swallow(), overlay_mask, ui_ports, chat_taken);
        for (i, m) in sampler_mask.iter().enumerate() {
            pads.ui_mask[i].store(*m, std::sync::atomic::Ordering::Release);
        }
        self.delay_line.mask_queued(&queue_mask);
        if melee_core::frameprof::on() {
            melee_core::frameprof::test_tick(self.tick_no as u64);
        }
        let zstep = melee_core::tracy::zone("sim (engine step)");
        self.stage_look_rules();
        let t_step = std::time::Instant::now();
        // MELEE_BOOT_TIMES' slow-tick line counts the tick's page faults (one system call a tick, only then)
        static BOOT_TIMES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let flt0 = if *BOOT_TIMES.get_or_init(|| std::env::var_os("MELEE_BOOT_TIMES").is_some()) { melee_engine::archive::page_faults() as u64 } else { 0 };
        // the pad the game gets is not the polled one: an input owner (settings overlay, link confirmation, UI) took or
        // changed port 0 this tick; every field, as their masking zeroes C-stick, triggers and analog A/B too (rv29 M4)
        let ui_took = {
            let (a, b) = (&four[0], &live_pads[0]);
            (a.button, a.stickX, a.stickY, a.substickX, a.substickY, a.triggerLeft, a.triggerRight, a.analogA, a.analogB, a.err)
                != (b.button, b.stickX, b.stickY, b.substickX, b.substickY, b.triggerLeft, b.triggerRight, b.analogA, b.analogB, b.err)
        };
        self.np_script_in(pads, ui_took);
        let entered = if lab_hold { false } else { let _zh = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 2000, "tick: step"); self.step(four) };
        self.np_script_out(pads);
        self.scene_tick = entered && !self.headless;
        tick_log(self.tick_no, self.engine().map_or(0, |e| e.frames as u64), self.cur, &four);
        melee_engine::asset::scene_prefetch(self.cur.1 as i32);
        if self.cur.1 == melee_types::GS_SSS as u8 {
            // the stage under the cursor is hinted to the asset service (host side; the sim never sees it)
            let hover = unsafe { melee_modes::tu::mnstagesel::mnStageSel_HoverStKind() };
            melee_engine::asset::sss_hover(hover, crate::stage_looks::scans());
            melee_platform::script::HOVER.store(hover as i32, std::sync::atomic::Ordering::Relaxed);
            // test pads (`seekopen`, builds without real-net): steer to the nearest stage open to this player's step
            #[cfg(not(feature = "real-net"))]
            let open = melee_platform::script::OPEN_STAGES.load(std::sync::atomic::Ordering::Relaxed);
            #[cfg(feature = "real-net")]
            let open = 0u64;
            let steer = if open == 0 { None } else { unsafe { melee_modes::tu::mnstagesel::mnStageSel_TestSeekStick(open) } };
            let packed = steer.map_or(0, |(x, y)| 0x1_0000 | u32::from(x as u8) << 8 | u32::from(y as u8));
            melee_platform::script::SEEK_STICK.store(packed, std::sync::atomic::Ordering::Relaxed);
            if hover as i32 != self.sss_hover_logged {
                self.sss_hover_logged = hover as i32;
                log(&format!("tick {}: sss hover {}", self.tick_no, hover as i32));
            }
            melee_engine::asset::sss_random_pool(unsafe { melee_modes::tu::mnstagesel::mnStageSel_HoverRandomPool() });
            melee_engine::asset::sss_confirm_tick();
            // a hovered SSE map's textures go up a few per tick (vanilla stage select entry costs nothing)
            melee_modes::tu::explore::sss_preload(hover);
        } else {
            // off the stage select: no hover for the test pads' seeks (a stale one would end a seek at once)
            melee_platform::script::HOVER.store(-1, std::sync::atomic::Ordering::Relaxed);
            melee_platform::script::SEEK_STICK.store(0, std::sync::atomic::Ordering::Relaxed);
        }
        if melee_core::frameprof::on() {
            self.profile_test_stage();
        }
        self.session_exit();
        if melee_engine::skins_host::pending_skins() > 0 && !gameplay && self.net.is_none() && self.feed.is_none() && self.sync.is_none() && !melee_modes::tu::slippi_css::block_unselect() {
            let _h = SysHeap::enter();
            let _ = melee_engine::skins_host::drain_pending();
        }
        crate::stage_looks::tick();
        // the online menu's ladder row and the ladder's select (ladder_ranked.rs; nothing in an online fight)
        let fight = self.ladder_fight();
        let notice = self.ladder_ranked_tick(fight);
        LADDER_NOTICE.with(|n| *n.borrow_mut() = notice);
        self.slippi_online_pick();
        crate::slippi_css_host::poll();
        self.slippi_online_match();
        if let Some(pr) = self.practice.as_mut() {
            let _h = SysHeap::enter();
            pr.observe();
        }
        // the pose rig after its match frame: measure, pin, lock the camera, end the run
        if rig_on && entered_vs(self) {
            let frame = melee_modes::tu_ext::gm_GetFrameCount();
            let tick = self.tick_no as u64;
            let (quit, failed) = { let _h = SysHeap::enter(); self.pose_rig.as_mut().unwrap().after_step(frame, tick) };
            if failed {
                self.failed = Some("pose rig: no lock".into());
            }
            if quit {
                self.quit = true;
            }
        }
        let t_step = t_step.elapsed();
        drop(zstep);
        if melee_core::frameprof::on() {
            melee_core::frameprof::add(melee_core::frameprof::C::EngineNs, t_step.as_nanos() as u64);
        }
        if self.quit {
            self.on_quit();
            return;
        }
        // MELEE_MEM_EVERY=<ticks>: the play `mem after` line (and a heap-sampler section) every N ticks, for creep checks
        static MEM_EVERY: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
        if let Some(n) = *MEM_EVERY.get_or_init(|| std::env::var("MELEE_MEM_EVERY").ok().and_then(|v| v.parse::<u64>().ok()).filter(|&n| n > 0)) {
            if self.tick_no % n == 0 {
                crate::play::mem_line(self.matches, &format!("tick {}", self.tick_no));
            }
        }
        if let Some(au) = self.audio.as_mut() {
            // a rollback run ticks the audio inside the game scope. The sound itself is host state a load leaves alone
            // (melee_audio's statics are host-only, snapmask.rs): what of it must outlive a load is kept on the system
            // heap where it is made (the capture below, the sound objects' list, `output::on_host_heap`)
            let _s = self.rollback_mode.then(melee_engine::arena::GameScope::enter);
            let t = std::time::Instant::now();
            au.set_fight(matches!(self.cur.1, 2 | 3)); // vs, suddendeath (scene_name)
            { let _zh = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 300, "tick: audio tick"); au.tick(); }
            if melee_core::frameprof::on() {
                melee_core::frameprof::set_audio_underruns(au.underruns() as u64);
            }
            if std::env::var_os("MELEE_BOOT_TIMES").is_some() && (t_step + t.elapsed()).as_millis() >= 20 {
                log(&format!("slow tick {}: step {:.1} ms, audio {:.1} ms, {} page faults (archive::page_faults)", self.tick_no, t_step.as_secs_f64() * 1e3, t.elapsed().as_secs_f64() * 1e3, (melee_engine::archive::page_faults() as u64).saturating_sub(flt0)));
            }
        }
        let zcap = melee_core::tracy::zone("capture / decode");
        let _cap = melee_core::frameprof::on().then(std::time::Instant::now);
        let _zh_cap = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 300, "tick: frame capture");
        // a rollback game (netplay, synctest, Lab, hosted states) hands its tick's frame over itself (by ticket under async
        // decode): taking "the newest frame the thread finished" here would show another frame (the Nov 27 flicker)
        // (a pending ticket too: the game may have ended this tick, its frame still to be fetched by the present, rv25 M3)
        let rb_game = self.pending.is_some() || self.rb_game();
        if let Some(f) = (!rb_game).then(melee_engine::gxbridge::take_frame).flatten() {
            // a frame no present showed (several ticks ran first): its EFB copies still have to happen
            if let (Some(old), Some(p)) = (self.frame.take(), self.presenter.as_mut()) {
                p.render_copies(&melee_engine::gxbridge::shim().gx.state, &old, self.packed.take());
            }
            self.frame_tick = self.tick_no as u64;
            // the scene this tick's step drew the frame in: `Engine::tick_modes` enters a new scene and runs its first
            // frame in the same tick, so the scene after the step is the drawn frame's (the set flow's layer is ticked
            // with the same value below, so its UI frame and this game frame agree)
            self.frame_scene = self.engine().map_or(self.cur.1, |e| e.mode_scene().1);
            if self.rollback_mode {
                // a snapshot load rewrites the arena: keep a detached copy (no Vec or Arc shared with the arena)
                self.frame = Some(self.detach.detach(f));
            } else {
                self.frame = Some(f);
                self.packed = melee_engine::gxbridge::shim().gx.packed.take();
            }
            if let (Some(pr), Some(f)) = (self.practice.as_mut(), self.frame.as_mut()) {
                let _h = SysHeap::enter();
                if pr.decorate(f) {
                    self.packed = None; // the decode thread's packing was for the undecorated draws
                }
            }
            // the view the frame was drawn for (its cameras' projection and the target shape must agree)
            self.frame_aspect = melee_engine::view::aspect();
        }
        drop(_zh_cap);
        drop(zcap);
        if let Some(t) = _cap {
            melee_core::frameprof::add(melee_core::frameprof::C::CaptureNs, t.elapsed().as_nanos() as u64);
        }
        // gd-ui-v1 present (A3 order: events, gd_ui_frame, node trees), after the logic frame
        // the set-flow layer: the select's cells, once per logic tick (nothing outside the online select)
        {
            let _zh = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 300, "tick: setflow layer");
            let _h = SysHeap::enter();
            // this tick's scene (`cur` takes it only after the frame, below)
            let scene = self.engine().map_or(self.cur.1, |e| e.mode_scene().1);
            self.setflow.tick(scene);
        }
        let _zh_ui = melee_core::frameprof::SlowSpan::new(melee_core::frameprof::Kind::Note, 300, "tick: ui present (mod frame)");
        if let Some(u) = self.ui.as_mut() {
            // the native layers into the mods' batch: the set flow (MENU), then the settings overlay (MODAL)
            let (sf, ov) = (&mut self.setflow, self.settings.as_mut());
            // Z is the Nucleus menu page's while that is up: the browser mod must not open over its keyboard
            u.withhold_z(melee_modes::tu::mnnucleus::up());
            u.present_with(&pres_frame, |b, a| {
                // the layer's art cache grows on first use: the system heap, never the arena (a rollback run)
                let _h = SysHeap::enter();
                sf.draw(b, a);
                if let Some(o) = ov {
                    o.draw(b, a);
                }
            });
        } else if let Some(sh) = self.shared.as_mut() {
            // no UI mods: the shared batch, built here for every present until the next tick (presenter: `hand`)
            let _h = SysHeap::enter();
            sh.build(&mut self.setflow, self.settings.as_mut());
            if self.headless && self.settings.as_ref().is_some_and(|o| o.open) {
                // MELEE_OVERLAY_SHOT's CPU raster (headless); MELEE_OVERLAY_SHOT_SIZE=WxH rasters a window of that size
                // (the panel placed as the presenter places it), for reviews at 720p / 1080p
                if let Ok(path) = std::env::var("MELEE_OVERLAY_SHOT") {
                    let (f, a) = sh.ui_frame();
                    let size = std::env::var("MELEE_OVERLAY_SHOT_SIZE").ok().and_then(|v| v.split_once(['x', 'X']).and_then(|(a, b)| Some((a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?))));
                    let (w, h, px) = match size {
                        Some((w, h)) => (w, h, crate::setflow::raster(f, a, w, h)),
                        None => crate::settings_overlay::raster(f, a),
                    };
                    if write_png(std::path::Path::new(&path), w, h, &px).is_ok() {
                        log(&format!("settings overlay: shot {path} ({} quads)", f.quads.len()));
                    }
                }
            }
        }
        drop(_zh_ui);
        // MELEE_SETFLOW_SHOT (with a demo): the UI frame's CPU raster, once the demo's state settled
        if let Some((path, w, h)) = self.setflow.shot_due() {
            let px = match (self.ui.as_ref(), self.shared.as_mut()) {
                (Some(u), _) => Some(u.with_frame(|f, a| (f.quads.len(), crate::setflow::raster(f, a, w, h)))),
                (None, Some(sh)) => {
                    let (f, a) = sh.ui_frame();
                    Some((f.quads.len(), crate::setflow::raster(f, a, w, h)))
                }
                _ => None,
            };
            if let Some((n, px)) = px {
                match write_png(std::path::Path::new(&path), w, h, &px) {
                    Ok(()) => log(&format!("setflow: shot {path} ({w}x{h}, {n} quads, the layer's {})", self.setflow.last_quads)),
                    Err(e) => log(&format!("setflow: shot {path}: {e}")),
                }
            }
        }
        self.browser_tick();
        // MELEE_RETAIL_CSSDBG=N: every N ticks on the CSS, port 1's cursor (world units) and the four CPU levels
        if let Some(n) = std::env::var("MELEE_RETAIL_CSSDBG").ok().and_then(|v| v.parse::<u64>().ok()) {
            if self.cur.1 == melee_types::GS_CSS as u8 && n > 0 && self.tick_no % n == 0 {
                unsafe {
                    let c = melee_modes::tu::mncharsel::mnCharSel_804A0BC0[0];
                    let d = melee_modes::tu::mncharsel::mnCharSel_804D6CB0;
                    if !c.is_null() && !d.is_null() {
                        let lv: Vec<String> = (0..4).map(|i| format!("{}/{}/{}", (*d).vs.start.players[i].slot_type, (*d).vs.start.players[i].ckind, (*d).vs.start.players[i].cpu_level)).collect();
                        let mut knobs = Vec::new();
                        for i in 0..4 {
                            let mut j: *mut melee_types::HSD_JObj = core::ptr::null_mut();
                            let jt = melee_modes::tu::mncharsel::mnCharSel_803F0DFC.doors[i].cpuslider_joint as i32;
                            melee_runtime::tu::lbspdisplay::lb_80011E24(melee_modes::tu::mncharsel::mnCharSel_804D6CC0, &mut j, &[jt, -1]);
                            if !j.is_null() {
                                let mut p = melee_types::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
                                melee_runtime::tu::lb_00B0::lb_8000B1CC(j as _, core::ptr::null_mut(), &mut p as *mut _ as _);
                                knobs.push(format!("{:.2},{:.2}", -2.9 + p.x, 1.7 + p.y));
                            }
                        }
                        log(&format!("css knobs {}", knobs.join(" ")));
                        log(&format!("css age {} cursor {:.2},{:.2} x5 {} x6 {} slots {}", self.age, (*c).xC, (*c).x10, (*c).x5, (*c).x6, lv.join(" ")));
                    }
                }
            }
        }
        // a once-a-second heartbeat (tick, scene, presents since the last heartbeat, draw commands of the newest sim frame
        // still unpresented, 0 when this tick made none, e.g. a netplay stall): a stall shows as a stopped tick, a
        // render-only fault as a running tick with few presents
        melee_platform::script::IN_MATCH.store(matches!(self.cur.1, 2 | 3), std::sync::atomic::Ordering::Relaxed);
        melee_platform::script::SCENE.store(self.cur.1 as i32, std::sync::atomic::Ordering::Relaxed);
        if self.tick_no % 60 == 0 {
            let (dn, db, bn, bb, ev, cp) = melee_engine::gxbridge::data_cache_detail();
            // counted here (a field on the system heap), not by melee_platform's PRESENTS static: a rollback's snapshot
            // load rewrites every static, so that count was put back to an older value on every load (the online
            // heartbeats' 25..158 "presents/s" with a steady 60 on screen)
            let presents = std::mem::take(&mut self.pcheck.presents_hb);
            melee_platform::script::PRESENTS.store(0, std::sync::atomic::Ordering::Relaxed);
            let pc = if matches!(self.cur.1, 2 | 3) { self.pcheck.line() } else { self.pcheck.t0 = Some(std::time::Instant::now()); String::new() };
            log(&format!("heartbeat tick {} scene {} age {} presents/s {presents} draws/frame {} gxcache ptr {}/{} KB blocks {}/{} KB evicted {} copied {} MB{pc}", self.tick_no, scene_name(self.cur.1), self.age, self.frame.as_ref().map_or(0, |f| f.len()), dn, db >> 10, bn, bb >> 10, ev, cp >> 20));
            if !matches!(self.cur.1, 2 | 3) {
                if let Some(l) = self.pcheck.match_line() {
                    log(&l);
                }
            }
            if std::env::var_os("MELEE_RETAIL_DRAWDBG").is_some() {
                if let Some(f) = self.frame.as_ref() {
                    for (i, d) in f.iter().take(6).enumerate() {
                        log(&format!("  draw {i}: prim {:#x} verts {} vp {:?} sc {:?} pn {}", d.prim, d.vtx_count, d.render_viewport, d.render_scissor, d.current_pn_mtx));
                    }
                }
            }
        }
        self.tick_no += 1;
        crate::hang::beat();
        self.age += 1;
        let Some(e) = self.engine() else { return };
        let now = e.mode_scene();
        crate::lobby_status::on_frame(now.1);
        if melee_core::frameprof::on() {
            use melee_core::frameprof as fp;
            if entered || now != self.cur {
                fp::event(fp::Kind::Scene, fp::Text::new().s("scene ").s(scene_name(now.1)).s(" (mode ").n(now.0 as i64).s(")"), 0, (now.0 as u64) << 8 | now.1 as u64);
            }
            fp::set_scene(now.0, now.1, self.tick_no as u64);
        }
        if now.1 == 1 && std::env::var_os("MELEE_MENU_LOG").is_some() {
            // the main menu's cursor (mn_804A04F0): which list and entry a scripted run is on
            let m = unsafe { (melee_modes::tu::mnmain::mn_804A04F0.cur_menu, melee_modes::tu::mnmain::mn_804A04F0.hovered_selection) };
            if self.menu_at != Some(m) { self.menu_at = Some(m); log(&format!("tick {}: menu {} entry {}", self.tick_no, m.0, m.1)); }
        }
        if entered || now != self.cur {
            let prev = self.cur;
            self.cur = now;
            self.age = 0;
            self.scene_no += 1;
            // the 1P modes: the player's stocks left as the mode's record holds them (Classic keeps its record in the All-Star one)
            let onep = unsafe {
                match now.0 as u32 {
                    melee_types::GM_CLASSIC => Some((*melee_modes::tu::gm_17eb::gm_GetAllStarData()).x0.x0.stocks),
                    melee_types::GM_ADVENTURE => Some((*melee_modes::tu::gm_17e4::gm_GetAdventureData()).x0.x0.stocks),
                    melee_types::GM_ALLSTAR => Some((*core::ptr::addr_of!(melee_runtime::shared::gm_80473A18)).x0.x0.stocks),
                    _ => None,
                }
            };
            let onep = onep.map_or(String::new(), |n| format!(", 1P stocks {n}"));
            log(&format!("tick {}: scene {} (mode {}, scene kind {}, state {}{onep})", self.tick_no, scene_name(now.1), now.0, now.1, unsafe { melee_modes::tu::gm_1A3F::state_machine.routing.curr_state_id }));
            if now.0 == melee_types::GM_EVENT as u8 && std::env::var_os("MELEE_MENU_LOG").is_some() {
                // Event Match: which event (gmevent.c's level index, 0-based) the scene plays
                log(&format!("tick {}: event {}", self.tick_no, unsafe { (*melee_modes::tu::gmmain_lib::gmMainLib_804D3EE0).vs.unk_530.unk_535 }));
            }
            self.arm = now.1 == crate::play_net::SCENE_VS;
            // the Envoy run disarms on the way back to the main menu (envoy-redesign.md 1.3); VS from there is retail
            if now.0 == melee_types::GM_MENU as u8 && prev.0 != melee_types::GM_MENU as u8 {
                unsafe {
                    melee_modes::tu::envoy::ARMED = 0;
                    melee_modes::tu::envoy::LAB[0] = 0;
                    melee_modes::tu::envoy::LAB_TIME = [0; 2];
                }
            }
            if prev.1 == melee_types::GS_RESULTS as u8 && SLIPPI_AFTER_AT.swap(0, std::sync::atomic::Ordering::Relaxed) != 0 {
                if !self.slippi_after_back() {
                    self.quit = true;
                }
            }
            if prev.1 == melee_types::GS_RESULTS as u8 {
                self.matches += 1;
                if self.quit_after.is_some_and(|n| self.matches >= n) {
                    log(&format!("quit after {} matches", self.matches));
                    self.quit = true;
                }
            }
        }
        if self.net.is_none() && self.sync.is_none() && self.feed.is_none() && self.spec_client.is_none() {
            crate::envoy_store::sync();
        }
        // the results never came (or never ended): back to the online select after two minutes anyway
        let after = SLIPPI_AFTER_AT.load(std::sync::atomic::Ordering::Relaxed);
        if after != 0 && (self.tick_no as u64).saturating_sub(after) > 120 * 60 {
            SLIPPI_AFTER_AT.store(0, std::sync::atomic::Ordering::Relaxed);
            log(&format!("online select: no results after the match (scene {}); back to the online select", scene_name(self.cur.1)));
            if !self.slippi_after_back() {
                self.quit = true;
            }
        }
        if self.max_frames.is_some_and(|n| self.tick_no >= n) {
            log(&format!("max frames reached in {}", scene_name(self.cur.1)));
            self.quit = true;
        }
        self.on_quit();
        // MELEE_RETAIL_SHOT_TICKS="a-b,c": timeline shots (tick numbers from the first tick), for the transition captures
        if self.shot_dir.is_some() {
            if let Ok(v) = std::env::var("MELEE_RETAIL_SHOT_TICKS") {
                let t = self.tick_no as u64;
                let hit = v.split(',').any(|r| {
                    let mut it = r.split('-').map(|x| x.trim().parse::<u64>().unwrap_or(u64::MAX));
                    let a = it.next().unwrap_or(u64::MAX);
                    let b = it.next().unwrap_or(a);
                    t >= a && t <= b
                });
                if hit {
                    self.shot_pending = Some(format!("tl_{:05}", t));
                }
            }
        }
        if self.shot_dir.is_some() && self.shot_ages.contains(&self.age) {
            self.shot_pending = Some(format!("{:02}_{}_{:04}", self.scene_no, scene_name(self.cur.1), self.age));
        }
        // MELEE_SHOT_MATCH_FRAMES="a,b,..": a match shot at the first tick whose game frame (gm_GetFrameCount) reaches each
        // one, named by that frame: frame-exact captures across runs whose ticks differ (a rollback run's stalls, an
        // in-process match's entry vs a relaunched one's)
        if self.shot_dir.is_some() && self.cur.1 == 2 {
            if let Ok(v) = std::env::var("MELEE_SHOT_MATCH_FRAMES") {
                static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let f = melee_modes::tu_ext::gm_GetFrameCount();
                let last = NEXT.load(std::sync::atomic::Ordering::Relaxed);
                if let Some(t) = v.split(',').filter_map(|x| x.trim().parse::<u32>().ok()).filter(|&t| t > last && f >= t).max() {
                    NEXT.store(t, std::sync::atomic::Ordering::Relaxed);
                    self.shot_pending = Some(format!("{:02}_vs_f{:05}_at{:05}", self.scene_no, t, f));
                }
            }
        }
        // MELEE_SHOT_WAITSCREEN=1: a shot of the online start's wait screen a second into the hold, and of the first
        // present after it drops (the match's first shown game frame)
        if self.shot_dir.is_some() && matches!(self.cur.1, 2 | 3) && std::env::var("MELEE_SHOT_WAITSCREEN").is_ok_and(|v| v == "1") {
            let w = self.net.as_ref().and_then(|n| n.start_wait()).map(|(d, _)| d);
            let n = self.scene_no;
            match (w, self.wait_shot) {
                (Some(d), 0) if d >= std::time::Duration::from_secs(1) => {
                    self.wait_shot = 1;
                    self.shot_pending = Some(format!("{n:02}_waitscreen_t{:05}", self.tick_no));
                }
                (None, 1) => {
                    self.wait_shot = 2;
                    self.shot_pending = Some(format!("{n:02}_waitscreen_first_frame_t{:05}", self.tick_no));
                }
                (Some(_), 2) => self.wait_shot = 0,
                _ => {}
            }
        }
    }


    /// The settings overlay at the input boundary: open / navigate / mask, then the live changes. Returns whether it
    /// holds the keyboard (gd-ui key events).
    fn settings_input(&mut self, pads: &mut PadSystem, live: &[melee_types::PADStatus; 4], four: &mut [melee_types::PADStatus; 4]) -> bool {
        // harness state: everything the overlay allocates must be on the system heap, never in the arena a rollback
        // load rewrites (net.md's statics rule); the rollback tick may be inside the game scope here
        let _h = SysHeap::enter();
        self.settings_input_sys(pads, live, four)
    }

    fn settings_input_sys(&mut self, pads: &mut PadSystem, live: &[melee_types::PADStatus; 4], four: &mut [melee_types::PADStatus; 4]) -> bool {
        if self.settings.is_none() {
            log(&format!("settings overlay: ready (F1, or hold D-pad Down + Start){}", if melee_engine::arena::active() { " [arena!]" } else { "" }));
            let vol = self.audio.as_mut().map_or_else(melee_audio::output::load_volume, |a| a.volume());
            let mut o = crate::settings_overlay::Overlay::new(vol);
            if let Some(sh) = crate::cosmetics::booted() {
                for (slot, v) in sh.lock().unwrap().verdict.iter() {
                    o.set_note(&format!("skin_{slot}"), match v { Ok(n) => format!("mounted: {n} joints match"), Err(e) => format!("refused: {e}") });
                }
            }
            self.settings = Some(o);
        }
        // the ladder's rows and strip (ladder_client.rs: reads its thread's view without waiting; nothing but the
        // match flag while a fight is on)
        // only the fight itself: between the games of an online set the menus run and queued games upload; an
        // offline fight (training, a CPU) keeps the queue going (ladder_ranked.rs)
        let fight = self.ladder_fight();
        let notice = LADDER_NOTICE.with(|n| n.borrow_mut().take());
        let on_results = self.engine().map_or(self.cur.1, |e| e.mode_scene().1) as u32 == melee_types::GS_RESULTS;
        crate::ladder_client::ui_tick(self.settings.as_mut().unwrap(), fight, notice, on_results);
        let o = self.settings.as_mut().unwrap();
        // the CONTROLS live views write controllers.ini at each change: not while an online match is fought
        o.controls.online_fight = matches!(fight, crate::ladder_client::Fight::Online);
        // a rollback run whose GX decode is on its thread cannot switch interpolation on: its row saves for the next
        // launch instead of applying (rv45)
        crate::play_net::sync_interp_row(o, crate::play_net::interp_locked());
        if o.active() {
            o.sync_voice_players();
            o.set_note("check_updates_now", crate::updater::status_line());
            if let Some(pr) = self.practice.as_ref() {
                // F5, F6 and F7 switch them too
                o.set_value("input_display", pr.opts.input_display);
                o.set_value("lcancel_indicator", pr.opts.lcancel_indicator);
                o.set_value("no_screen_shake", pr.opts.no_screen_shake);
            }
        }
        o.voice_notice = crate::voice_host::notice();
        // the ladder's own select shows its state in Slippi's panel; elsewhere on a select the ticker sits low (the
        // select's BACK banner holds the top right)
        if melee_modes::tu::slippi_css::active() && melee_modes::tu::slippi_css::ladder().on {
            o.ticker = None;
        }
        o.ticker_low = self.cur.1 as u32 == melee_types::GS_CSS;
        let (was_open, searching) = (o.open, unsafe { melee_modes::tu::mnnucleus_search::active() });
        // Shift+Tab under YouGame (own window) opens this menu too: one F1 press.
        let f1 = f1_down(pads, was_open, searching) || melee_platform::yougame::take_menu_request();
        let keys: Vec<u32> = if was_open { pads.ui_keys.as_mut().map(std::mem::take).unwrap_or_default() } else { Vec::new() };
        o.opens = opens(self.cur.1 as u32, melee_modes::tu::mnsettings::takes_f1);
        let held = o.input(live, four, self.feed.is_none(), f1, &keys);
        if held {
            take_keyboard(pads, !was_open);
        } else if searching {
            if was_open {
                pads.ui_key_pressed = None; // the key that closed the overlay does not repeat into the search
            }
        } else if self.ui.as_ref().is_none_or(|u| !u.keyboard_wanted()) {
            pads.hold_keyboard(false, None);
        }
        crate::settings_page_host::tick(o);
        let changes = o.take_changes();
        // the CONTROLS page: its rows, its changes to the pads and its files (controls_page.rs)
        crate::controls_page::tick(o, pads, live, &changes);
        let offline = self.net.is_none() && !self.rollback_mode;
        for c in changes.into_iter().filter(|c| c.live) {
            let on = c.value == "1";
            if crate::voice_host::apply(&c.key, &c.value) {
                continue;
            }
            match c.key.as_str() {
                "volume" => {
                    let v: i32 = c.value.parse().unwrap_or(100);
                    if let Some(a) = self.audio.as_mut() {
                        a.set_volume(v);
                    }
                    if std::env::var_os("MELEE_VOLUME").is_none() {
                        let _ = melee_audio::output::save_volume(v);
                    }
                }
                "music" | "sfx" => {
                    let v: i32 = c.value.parse().unwrap_or(100);
                    if c.key == "music" {
                        melee_audio::ax::set_music_volume(v);
                    } else {
                        melee_audio::ax::set_sfx_volume(v);
                    }
                }
                k if k.starts_with("chat_") => {
                    crate::chat::setting_changed(k, &c.value);
                }
                crate::settings_overlay::LINK_HANDLER => {
                    let n = crate::links::apply_handler_row(on);
                    let o = self.settings.as_mut().unwrap();
                    o.set_value(&c.key, n.0);
                    o.set_note(&c.key, n.1);
                }
                // the window takes the new size at the next present (display.rs apply_window_size)
                "window" => self.video.push((c.key.clone(), c.value.clone())),
                "action:menu" => self.exit_req = Some(true),
                "action:quit" => self.exit_req = Some(false),
                "action:ladder_account" => crate::ladder_client::account_action(),
                "action:check_updates_now" => crate::updater::check_now(),
                crate::settings_overlay::SAVE_MY_REPLAYS => crate::ladder_client::send(crate::ladder_client::Cmd::SaveReplays(on)),
                "overlay" => self.hud_request = Some(on),
                // presentation only (the renderer's fit, and 16:9's widescreen: renderer-side only, the camera mode is
                // fixed for the run; the game's view hooks keep answering 4:3): the presenter takes it at its next present
                "aspect" => {
                    if !melee_engine::view::camera_mode() {
                        melee_engine::view::set_widescreen(melee_gx::render::PresentAspect::parse(&c.value).is_some_and(|a| a.wide()));
                    }
                    self.video.push((c.key.clone(), c.value.clone()));
                }
                "vsync" | "fps_cap" | "interp" => {
                    let p = self.pacing.get_or_insert_with(Default::default);
                    match c.key.as_str() {
                        "vsync" => {
                            p.vsync = Some(on);
                            self.video.push((c.key.clone(), c.value.clone()));
                        }
                        "fps_cap" => p.fps_cap = Some(c.value.parse().unwrap_or(0.0)),
                        _ => p.interp = Some(on),
                    }
                }
                "interp_mode" | "render_scale" | "anisotropy" => self.video.push((c.key.clone(), c.value.clone())),
                "input_display" | "lcancel_indicator" | "no_screen_shake" => {
                    if let Some(pr) = self.practice.as_mut() {
                        let mut op = pr.opts;
                        match c.key.as_str() {
                            "input_display" => op.input_display = on,
                            "lcancel_indicator" => op.lcancel_indicator = on,
                            _ => op.no_screen_shake = on,
                        }
                        pr.set_opts(op);
                    }
                }
                k if k.starts_with("portrait_") => {
                    // render-only (texture overrides): live everywhere, online included
                    let disc = &mut melee_engine::host::Host::get().disc;
                    let r = crate::cosmetics_import::apply_pictures(&mut |f| disc.read_vanilla(f).ok());
                    log(&format!("cosmetics: {k} = {} ({r})", c.value));
                    self.settings.as_mut().unwrap().set_note(k, r);
                }
                k if k.starts_with("skin_") => {
                    let slot = k[5..].to_string();
                    let o = self.settings.as_mut().unwrap();
                    // live only offline and only when the boot mounted the cosmetics overlay (it answers the slots)
                    let Some(sh) = crate::cosmetics::booted().filter(|_| offline) else {
                        o.set_note(k, "saved: applies at the next launch".into());
                        continue;
                    };
                    let path = if c.value == "none" { None } else { crate::cosmetics::list(&crate::cosmetics::dir()).into_iter().find(|s| s.slot == slot && s.name == c.value).map(|s| s.path) };
                    let disc = &mut melee_engine::host::Host::get().disc;
                    let r = crate::cosmetics::mount(&sh, &mut |f| disc.read_vanilla(f).ok(), &slot, path.as_deref());
                    disc.forget_replaced(&crate::cosmetics::slot_file(&slot));
                    let note = match (&r, path.is_some()) {
                        (_, false) => "vanilla from the next match".to_string(),
                        (Ok(n), _) => format!("mounted ({n} joints match): next match"),
                        (Err(e), _) => format!("refused: {e}"),
                    };
                    log(&format!("cosmetics: {} -> {} ({note})", crate::cosmetics::slot_file(&slot), c.value));
                    let pr = crate::cosmetics_import::apply_pictures(&mut |f| disc.read_vanilla(f).ok());
                    log(&format!("cosmetics: pictures: {pr}"));
                    o.set_note(k, note);
                }
                _ => {}
            }
        }
        held
    }

    /// The match host's spectate service: this tick's confirmed records out.
    fn spec_serve(&mut self) {
        if let (Some(ss), Some(r)) = (self.spec_server.as_mut(), self.rec.as_ref()) {
            let done = self.quit || self.net.as_ref().is_some_and(|n| matches!(n.phase, crate::play_net::NetPhase::Done));
            ss.update(r, done);
        }
    }

    /// A replay / spectator render tick: the stream in, the controls, then 0..n feed ticks.
    fn tick_playback(&mut self, pads: &mut PadSystem) {
        if self.quit {
            return;
        }
        if let (Some(sc), Some(f)) = (self.spec_client.as_mut(), self.feed.as_mut()) {
            sc.poll(&mut f.r.ticks);
            if sc.lost {
                log(&f.summary());
                self.failed = Some("spectate: the stream stopped".into());
                self.quit = true;
                self.on_quit();
                return;
            }
        }
        self.rticks += 1;
        let mut n = 1usize;
        let mut ff = false;
        if let Some(c) = self.ctl.as_mut() {
            c.on_tick(self.rticks);
            if self.ui.is_none() && !self.headless {
                match pads.ui_keys.as_mut() {
                    Some(q) => {
                        c.keys(q);
                        q.clear();
                    }
                    None => pads.ui_keys = Some(Vec::with_capacity(64)),
                }
            }
        }
        self.do_seek();
        if let Some(c) = self.ctl.as_mut() {
            if c.ff_to.is_some() {
                ff = true;
                n = if self.headless { usize::MAX } else { 240 };
            } else {
                n = c.steps();
            }
        }
        if let (Some(sc), Some(f)) = (self.spec_client.as_ref(), self.feed.as_ref()) {
            if !sc.ended() {
                // the delay buffer: never closer than `delay` ticks to the newest record
                let ready = f.r.ticks.len().saturating_sub(sc.delay);
                let behind = ready.saturating_sub(f.at);
                n = if behind > 2 { n.max(behind.min(sc.catch_up)) } else { n.min(behind) };
                if behind > 2 * sc.catch_up && self.rticks % 60 == 0 {
                    log(&format!("spectate: catching up, {behind} ticks behind"));
                }
            }
        }
        let mut k = 0;
        while k < n {
            if let (true, Some(c), Some(f)) = (ff, self.ctl.as_mut(), self.feed.as_ref()) {
                if c.ff_to.is_some_and(|t| f.at >= t || f.at >= f.r.ticks.len()) {
                    c.ff_to = None;
                    log(&format!("replay ctl: at tick {} ({})", f.at, c.state()));
                    break;
                }
            }
            if let Some(c) = self.ctl.as_ref() {
                if self.engine().is_some_and(|e| !e.ended && e.mode_scene().1 == crate::play_net::SCENE_VS) {
                    c.apply_camera();
                }
            }
            self.tick_once(pads);
            self.seek_snapshot();
            k += 1;
            if self.quit {
                break;
            }
        }
    }

    /// A seekable playback: a snapshot of the VS match every `snap_every` feed ticks (the base lives for one match).
    fn seek_snapshot(&mut self) {
        let Some(c) = self.ctl.as_ref() else { return };
        if !self.rollback_mode {
            return;
        }
        let every = c.snap_every;
        let in_vs = self.e.as_ref().is_some_and(|e| !e.ended && e.mode_scene().1 == crate::play_net::SCENE_VS && e.frames > ARM_FRAMES);
        if !in_vs {
            if self.seek_base.is_some() {
                self.seek_snaps.clear();
                self.seek_base = None;
            }
            return;
        }
        let Some(f) = self.feed.as_ref() else { return };
        let at = f.at;
        let due = self.seek_snaps.is_empty() || (at % every == 0 && !self.seek_snaps.iter().any(|s| s.0 == at));
        if !due {
            return;
        }
        let base = self.seek_base.get_or_insert_with(melee_engine::snapshot::Base::capture);
        let e = self.e.as_ref().unwrap();
        let snap = base.save();
        self.seek_snaps.push((at, snap, e.frames, e.ended, crate::play_net::save_sound_objs()));
        self.seek_snaps.sort_by_key(|s| s.0);
    }

    /// A pending seek: forward = play on unpaced; back = load the nearest snapshot at or before it, then forward.
    fn do_seek(&mut self) {
        use crate::replay_ctl::Seek;
        let (Some(c), Some(f)) = (self.ctl.as_mut(), self.feed.as_mut()) else { return };
        let Some(s) = c.seek.take() else { return };
        let at = f.at;
        let len = f.r.ticks.len();
        let target = match s {
            Seek::Tick(t) => t,
            Seek::Rel(d) => (at as i64 + d).max(0) as usize,
            Seek::First => self.seek_snaps.first().map_or(at, |x| x.0),
            Seek::MatchFrame(m) => match f.r.ticks.iter().enumerate().filter(|t| t.1 .1 != 0).nth(m as usize) {
                Some((i, _)) => i + 1,
                None => len,
            },
        }
        .min(len);
        if target >= at {
            c.ff_to = Some(target);
            log(&format!("replay ctl: seek to tick {target} (forward from {at})"));
            return;
        }
        let Some(sn) = self.seek_snaps.iter().rev().find(|x| x.0 <= target).cloned() else {
            let why = if !self.rollback_mode {
                "this playback is not seekable".to_string()
            } else if self.seek_snaps.is_empty() {
                "snapshots cover the VS match only".to_string()
            } else {
                format!("this match's snapshots start at tick {}", self.seek_snaps[0].0)
            };
            log(&format!("replay ctl: seek to tick {target}: no snapshot at or before it ({why}); staying at {at}"));
            return;
        };
        let (Some(base), Some(e)) = (self.seek_base.as_ref(), self.e.as_mut()) else { return };
        base.load(&sn.1);
        e.frames = sn.2;
        e.ended = sn.3;
        crate::play_net::load_sound_objs(&sn.4);
        f.at = sn.0;
        c.ff_to = Some(target);
        log(&format!("replay ctl: seek to tick {target}: snapshot of tick {} loaded (from {at})", sn.0));
    }

    /// The run ends: the replay is written, a failure is noted for the exit code.
    fn on_quit(&mut self) {
        if !self.quit {
            return;
        }
        self.tickets.report("present");
        if let (Some(ss), Some(r)) = (self.spec_server.as_mut(), self.rec.as_ref()) {
            ss.drain(r, 8);
        }
        if let Some(sc) = self.spec_client.as_ref() {
            sc.bye();
        }
        self.save_replay();
        // a run capped (--max-frames) or closed mid-match still writes its netplay summary and hash CSVs
        if let Some(nd) = self.net.as_ref() {
            static FLUSHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !FLUSHED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                nd.write_evidence_at_exit();
            }
        }
        crate::slp_export::finish();
        // MELEE_FRAME_DUMP: every frame in flight read back and written before the run ends
        if let Err(e) = crate::frame_dump::finish(self.presenter.as_ref()) {
            log(&format!("frame dump: FAILED: {e}"));
            self.failed.get_or_insert(format!("frame dump: {e}"));
        }
        if let Some(f) = &self.failed {
            log(&format!("failed: {f}"));
            crate::play_net::RUN_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Write the `--record` replay (at the end of the run).
    pub fn save_replay(&mut self) {
        if let Some(r) = self.rec.take() {
            if r.path.is_empty() {
                return; // kept only for the spectators
            }
            let p = r.path.clone();
            match r.finish() {
                Ok(n) => {
                    log(&format!("replay: {n} ticks written to {p}"));
                    crate::play_net::slp_from_replay(&p, &self.iso);
                }
                Err(e) => log(&format!("replay: {e}")),
            }
        }
    }

    /// The presets into the saved VS rules (what the rules menu edits and `gm_InitVsMode` reads).
    fn apply_rules(&self) {
        let p = &self.presets;
        unsafe {
            let gr = melee_modes::tu::gmmain_lib::gmMainLib_GetGameRules();
            let gp = melee_modes::tu::gmmain_lib::gmMainLib_GetGamePrefs();
            if let Some(n) = p.stocks {
                (*gr).mode = 1;
                (*gr).stock_count = n.clamp(1, 99) as u8;
            }
            if let Some(s) = p.time_secs {
                if p.stocks.is_none() {
                    (*gr).mode = 0;
                }
                let minutes = ((s.max(1) + 59) / 60) as u8;
                (*gr).time_limit = minutes;
                (*gr).stock_time_limit = minutes;
            }
            if let Some(i) = p.items {
                (*gp).item_freq = if i == 0 { 0xFF } else { (i - 1) as u8 };
            }
        }
    }

    /// `MELEE_FRAME_DUMP` in a match ([`frame_dump_present`]; frames numbered by `gm_GetFrameCount`).
    fn emit_frame_dump(&mut self) {
        // the pose rig dumps its locked frames only, numbered 1..N (pose_rig::DumpSeq): the frame its tick asked for,
        // read back right after the present that drew that very tick's frame
        if let Some(r) = self.pose_rig.as_mut() {
            let res = r.dump.ready(if self.cur.1 == 2 { self.presented_tick } else { None });
            let k = match res {
                Ok(Some(k)) => k,
                Ok(None) => return,
                Err(e) => {
                    log(&format!("pose rig: FAILED: {e}"));
                    self.failed = Some("pose rig: frame dump".into());
                    self.quit = true;
                    return;
                }
            };
            let Some(p) = self.presenter.as_mut() else { return };
            let Some((dir, _)) = frame_dump() else { return };
            match crate::frame_dump::capture(p, &dir, k) {
                Ok(()) => r.dump.wrote(k),
                Err(e) => {
                    log(&format!("pose rig: FAILED: frame dump: {e}"));
                    self.failed = Some("pose rig: frame dump".into());
                    self.quit = true;
                }
            }
            return;
        }
        if self.cur.1 != 2 {
            // MELEE_FRAME_DUMP_MENUS=1: every present outside a match, numbered by a present counter (frame_dump.rs)
            if frame_dump_menus() {
                self.menu_presents += 1;
                let k = self.menu_presents;
                if let (Some((dir, every)), Some(p)) = (frame_dump(), self.presenter.as_mut()) {
                    if crate::frame_dump::menu_present_wanted(true, k, every, frame_dump_range()) {
                        if let Err(e) = crate::frame_dump::capture(p, &dir, k | crate::frame_dump::MENU_BIT) {
                            log(&format!("frame dump: {e}"));
                        }
                    }
                }
            }
            return;
        }
        if let Some(p) = self.presenter.as_mut() {
            frame_dump_present(p, melee_modes::tu_ext::gm_GetFrameCount(), &mut self.last_dump_frame);
        }
    }

    fn emit_shot(&mut self) {
        let (Some(name), Some(dir), Some(p)) = (self.shot_pending.take(), self.shot_dir.as_ref(), self.presenter.as_mut()) else { return };
        // MELEE_SHOT_WINDOW=1: always the window as shown (the presenter's resample: what a player sees at that size)
        // with UI mods (or the wait screen's cover, or the settings overlay / ladder ticker) the shot is the window as shown (window-space panels sit outside the EFB)
        let (w, h, px) = if self.ui.is_some() || std::env::var("MELEE_SHOT_WINDOW").is_ok_and(|v| v == "1") || self.wait.shown || self.settings.as_ref().is_some_and(|o| o.shown) || self.shared.as_ref().is_some_and(|s| s.showing()) { p.screenshot_window() } else { (p.renderer.width, p.renderer.height, p.screenshot()) };
        let path = dir.join(format!("retail_{name}.png"));
        match write_png(&path, w, h, &px) {
            Ok(()) => log(&format!("screenshot {}", path.display())),
            Err(e) => log(&format!("screenshot: {e}")),
        }
    }
}

impl RetailPlay {
    /// Profiler test knob `MELEE_PROFILE_TEST_STAGE=<tick>:<ground kind>`: switch the stage once at that tick (in a
    /// match), between logic frames as the mod host does. It changes the game (a test of the report only).
    fn profile_test_stage(&mut self) {
        static AT: std::sync::OnceLock<Option<(u64, i32)>> = std::sync::OnceLock::new();
        let Some((at, kind)) = *AT.get_or_init(|| {
            let v = std::env::var("MELEE_PROFILE_TEST_STAGE").ok()?;
            let (a, b) = v.split_once(':')?;
            Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
        }) else { return };
        if self.tick_no + 1 == at {
            let rc = unsafe { melee_modes::tu::stage_hop::switch_to(kind) };
            log(&format!("profile test: stage switch to ground kind {kind} at tick {at}: rc {rc}"));
        }
    }

    /// A scripted netplay match (`MELEE_PAD_SCRIPT`): the session takes the script's frames by game frame, one per new
    /// local frame (`RbSession::frame_input`), not one per render tick through the poll latch, so the same script and
    /// seed play the same match whatever the timing (rv25: a tick that ran no new frame, a time-sync wait, or ran two,
    /// a catch-up, moved every later input). The script continues from where the match left it.
    /// MELEE_NP_SCRIPT_BY_TICK=1 keeps the per-tick latch.
    fn np_script_in(&mut self, pads: &PadSystem, ui_took: bool) {
        self.np_ui_took.set(ui_took);
        // the script as it was before this tick's poll: a match that begins inside this tick's step takes it from there
        // (np_script_begin, rv29 H2), a running one from the tick it is first seen in match
        self.np_script_seed = match (self.np_script.is_some(), pads.script.as_ref()) {
            (false, Some(sc)) if self.net.is_some() => {
                let mut sc = sc.clone();
                if let Some(p) = self.script_pos0 {
                    sc.set_pos(p);
                }
                Some(sc)
            }
            _ => None,
        };
        if self.np_script_wanted() {
            self.np_script_begin(false);
        } else {
            self.np_script_end();
        }
    }
    /// A netplay match that takes its script by frame runs: native netplay and Slippi wire (live_sample, tick_slippi);
    /// the MU Direct path submits its own pads, so its script stays on the poll (rv26 M3). MELEE_NP_SCRIPT_BY_TICK=1:
    /// never.
    fn np_script_wanted(&self) -> bool {
        self.net.as_ref().is_some_and(|n| matches!(n.phase, crate::play_net::NetPhase::InMatch(_)) && n.mu.is_none())
            && !std::env::var("MELEE_NP_SCRIPT_BY_TICK").is_ok_and(|v| v == "1")
    }
    /// Install the match's script feed (once per match) from the script as it stood before this tick's poll.
    fn np_script_begin(&mut self, at_start: bool) {
        if self.np_script.is_some() {
            return;
        }
        // the pad bot feeds the match itself (play_net tick_slippi): the script waits for the match's end
        if self.net.as_ref().is_some_and(|n| n.bot_drives()) {
            return;
        }
        let Some(sc) = self.np_script_seed.take() else { return };
        let shared = std::rc::Rc::new(std::cell::RefCell::new(sc));
        let f = shared.clone();
        let took = self.np_ui_took.clone();
        let no_start = std::env::var("MELEE_NP_SCRIPT_NO_START").is_ok_and(|v| v == "1");
        // which game frames the feed was asked for: the first one is logged (online frame: delay + 1 for a feed from
        // the match start), and a frame asked again or out of order is an error (np_det_check, slippi_script_check)
        let mut last = None::<i32>;
        if let Some(nd) = self.net.as_ref() {
            nd.sess.borrow_mut().frame_input = Some(Box::new(move |frame| {
                match last {
                    None => log(&format!("netplay: the pad script's first frame goes to online frame {}", frame - melee_net::session::FIRST + 1)),
                    Some(l) if frame != l + 1 => log(&format!("netplay: ERROR the pad script was asked for frame {} after {} (once each, in order)", frame - melee_net::session::FIRST + 1, l - melee_net::session::FIRST + 1)),
                    _ => {}
                }
                last = Some(frame);
                let mut st = [melee_types::PADStatus::zeroed(); 4];
                f.borrow_mut().apply(&mut st);
                let mut p = st[0];
                // what the tick's pad goes through on the poll path (rv26 M4): the settings overlay / link confirmation /
                // UI took the pad this tick (the game sees it neutral), MELEE_NP_SCRIPT_NO_START drops START in a match
                if took.get() {
                    p = melee_types::PADStatus::zeroed();
                }
                if no_start {
                    p.button &= !0x1000;
                }
                melee_net::session::RbSession::<crate::play_net::ModesGame>::input_of_pad(p.button, p.stickX, p.stickY, p.substickX, p.substickY, p.triggerLeft, p.triggerRight, p.analogA, p.analogB, p.err)
            }));
            log(&format!(
                "netplay: the pad script feeds the match by game frame from {} (MELEE_NP_SCRIPT_BY_TICK=1: by render tick)",
                if at_start { "the match start" } else { "mid-match" }
            ));
        }
        self.np_script = Some(shared);
    }
    /// The match's script feed ends (the match ended, a script swap): the session no longer asks for it.
    fn np_script_end(&mut self) {
        if self.np_script.take().is_some() {
            if let Some(nd) = self.net.as_ref() {
                nd.sess.borrow_mut().frame_input = None;
            }
        }
    }
    /// The main pad script follows the match's (see [`Self::np_script_in`]); when the match ended in this tick the feed
    /// ends here, not a tick later (rv29 M3: it rewound the main script once more).
    fn np_script_out(&mut self, pads: &mut PadSystem) {
        if !self.np_script_wanted() {
            if let (Some(m), Some(sc)) = (self.np_script.as_ref(), pads.script.as_mut()) {
                sc.set_pos(m.borrow().pos()); // the menus go on from where the match left the script
            }
            self.np_script_end();
            return;
        }
        if let (Some(m), Some(sc)) = (self.np_script.as_ref(), pads.script.as_mut()) {
            sc.set_pos(m.borrow().pos());
        }
    }

    /// A rollback game (netplay match, synctest, Lab, hosted states) runs: it hands its frames over itself.
    fn rb_game(&self) -> bool {
        self.lab.is_some()
            || self.hosted_g.is_some()
            || self.sync.as_ref().is_some_and(|p| p.g.is_some())
            || self.net.as_ref().is_some_and(|n| matches!(n.phase, crate::play_net::NetPhase::InMatch(_)))
    }

    /// A rollback tick's frame for the present: a ready one replaces `frame`; a ticket (async decode) is fetched by the
    /// present. True when an unpresented frame was replaced.
    /// (`frame` and `pending` of a RetailPlay: a free function, as the callers hold its session borrowed.)
    fn hand_tick_frame(frame: &mut Option<Vec<melee_gx::draw::DrawCmd>>, pending: &mut Option<(u64, u64, u64)>, tickets: &mut crate::play_net::TicketCheck, t: crate::play_net::TickFrame) -> bool {
        let had = frame.is_some() || pending.is_some();
        if pending.take().is_some() {
            tickets.superseded += 1;
        }
        match t {
            crate::play_net::TickFrame::Ready(f) => *frame = Some(f),
            crate::play_net::TickFrame::Ticket { ticket, tag, newest } => {
                *frame = None;
                *pending = Some((ticket, tag, newest));
            }
        }
        had
    }

    /// The present's frame under async decode: exactly the pending ticket's, waiting for the GX thread when it is not
    /// done yet (the tick did not wait: the decode ran alongside it). Checked: the frame must be the one asked for, and
    /// that the tick's newest drawn frame.
    fn fetch_pending(&mut self) {
        let Some((ticket, tag, newest)) = self.pending.take() else { return };
        let t0 = std::time::Instant::now();
        match melee_engine::gxbridge::take_frame_ticket(ticket, true) {
            Some((f, gt, gg)) => {
                let us = t0.elapsed().as_micros() as u64;
                let c = &mut self.tickets;
                c.note((gt, gg), (ticket, tag), newest);
                c.wait_us += us;
                c.wait_max_us = c.wait_max_us.max(us);
                self.frame = Some(f);
                self.frame_scene = self.cur.1; // (a rollback / host-handed frame: the last tick's scene)
                // the decode thread's packing of exactly these draws (they are not copied: system heap already)
                self.packed = melee_engine::gxbridge::shim().gx.packed.take();
            }
            None => self.tickets.missing += 1,
        }
    }

    fn present_inner(&mut self, window: &Arc<Window>, alpha: f64) {
        if self.presenter.is_none() {
            match Presenter::new(window.clone()) {
                Ok(mut p) => {
                    melee_engine::gxbridge::shim().gx.set_pipe_factory(p.renderer.pipe_factory());
                    p.offthread_drop = Some(|q| !melee_engine::arena::contains(q));
                    let want = melee_gx::render::Renderer::env_msaa();
                    if p.renderer.samples != want {
                        log(&format!("video: MSAA {want}x is not supported for the EFB formats on this GPU: clamped to {}x", p.renderer.samples));
                    }
                    if let Some(o) = self.settings.as_mut() {
                        o.refresh_msaa();
                    }
                    self.presenter = Some(p)
                }
                Err(e) => {
                    self.failed = Some(e);
                    self.quit = true;
                    return;
                }
            }
        }
        // A pending screenshot is of the newest sim frame, never an interpolated one (unless MELEE_SHOT_PHASE asks for
        // an in-between: the new frame drawn at that phase between it and the previous tick's)
        let shot_phase = std::env::var("MELEE_SHOT_PHASE").ok().and_then(|v| v.parse::<f64>().ok());
        // the pose rig's frames are its ticks' own frames, never an in-between pose
        let a = if self.pose_rig.is_some() { None } else if self.shot_pending.is_some() { shot_phase.filter(|_| self.interp) } else { self.interp.then_some(alpha) };
        if let Some(p) = self.presenter.as_mut() {
            p.force_phase = if self.shot_pending.is_some() { a } else { None };
            p.shot = self.shot_pending.is_some();
        }
        self.fetch_pending();
        if !self.rb_game() {
            // the rollback game ended and its last frame is fetched: one ticket line per match (rv25 L6)
            self.tickets.report("present");
        }
        let frame = self.frame.take();
        self.presented_tick = frame.is_some().then_some(self.frame_tick);
        self.pcheck.presents_hb += 1;
        if matches!(self.cur.1, 2 | 3) {
            self.pcheck.present(frame.as_ref().map(|f| f.len()), self.tick_no);
        }
        // (the pose record is the frame's copy on the system heap already: gxbridge::take_pose; rv26 H2 — the old copy
        // here dropped that Arc in the game scope, which leaks a system block per presented frame in a rollback run)
        let pose = if frame.is_some() { melee_engine::gxbridge::shim().gx.pose.take() } else { None };
        let p = self.presenter.as_mut().unwrap();
        if frame.is_some() {
            // ticks since the last handed frame: more than one after a stall (a burst kept only the newest frame)
            p.arrive_gap = self.tick_no.saturating_sub(self.handed_tick).clamp(1, u32::MAX as u64) as u32;
            if std::env::var("MELEE_INTERP_GAP_CUT").is_ok_and(|v| v == "0") {
                p.arrive_gap = 1; // the old behaviour, for comparison
            }
            self.handed_tick = self.tick_no;
        }
        for (k, v) in self.video.drain(..) {
            match k.as_str() {
                "window" => {
                    if !crate::display::apply_window_size(window, &v) {
                        log(&format!("video: window {v} not applied (fullscreen, or not a size)"));
                    }
                }
                "vsync" => p.set_vsync(v == "1"),
                "render_scale" => p.set_render_scale(v.parse().ok()),
                "anisotropy" => p.set_anisotropy(v.parse().unwrap_or(1)),
                "interp_mode" => p.set_interp_mode(melee_gx::interp::Mode::parse(&v).unwrap_or_default()),
                "aspect" => {
                    p.set_true_widescreen(melee_engine::view::renderer_widen());
                    p.renderer.set_present_aspect(melee_gx::render::PresentAspect::parse(&v).unwrap_or_default());
                }
                _ => {}
            }
            log(&format!("video: {k} = {v} (live)"));
        }
        p.set_match_scene(melee_engine::view::scene_wide(melee_engine::view::scene()));
        // the decode thread's packing travels with its frame (the presenter may prepare it at a later present)
        let packed = if frame.is_some() { self.packed.take() } else { None };
        // renderer-side widening only while the session's cameras are 4:3 (a camera-widescreen host's guest: none)
        p.set_true_widescreen(melee_engine::view::renderer_widen());
        p.set_content_aspect(self.frame_aspect);
        if self.cur.1 == melee_types::GS_SSS as u8 {
            // the match's EFB shape is made while the stage select is open, not in the match's setup frame
            p.prewarm_aspect(melee_engine::view::wide_aspect());
        }
        let mut ui_set = false;
        // --hide-names / --hide-hud on a replay or a spectated match (hide.rs): none of our window layers (the mods'
        // layer with chat, the set-flow plates, the ladder ticker) unless the settings overlay is open (asked for)
        let clean = self.feed.is_some() && melee_engine::present_mask::names() && !self.settings.as_ref().is_some_and(|o| o.open);
        if let Some(u) = self.ui.as_mut() {
            ui_set = true;
            let (w, h) = p.size();
            u.set_window(w, h);
            let _z = melee_core::tracy::zone("ui (gd_ui frame)");
            let t = std::time::Instant::now();
            u.with_frame(|f, a| p.renderer.set_ui(Some(f).filter(|_| !clean), a));
            u.stages[5].push(t.elapsed().as_nanos().min(u32::MAX as u128) as u32);
            if melee_core::frameprof::on() {
                melee_core::frameprof::add(melee_core::frameprof::C::UiNs, t.elapsed().as_nanos() as u64);
            }
        } else if let Some((f, a)) = self.shared.as_mut().and_then(|s| s.take_hand()) {
            // the native layers' shared batch (nothing at all while nothing shows; one empty frame after it goes, kept
            // due across ticks until a present hands it)
            ui_set = true;
            p.renderer.set_ui(Some(f).filter(|_| !clean), a);
        }
        // the online start's wait screen over everything (nothing unless the session holds the start for the peer)
        let wait = if matches!(self.cur.1, 2 | 3) { self.net.as_ref().and_then(|n| n.start_wait()) } else { None };
        let had = self.wait.shown;
        self.wait.apply(&mut p.renderer, WaitScreen::text(wait), ui_set);
        // a melee:// link's confirmation / status line over everything (nothing while neither is up)
        self.links.draw(&mut p.renderer, ui_set || self.wait.shown);
        if had && !self.wait.shown {
            log(&format!("wait screen: off at tick {} (the peer's first input in)", self.tick_no));
        }
        // the Envoy effects layer (envoy-fx.md): nothing unless a run or a queued drive / post arms it
        self.envoy_fx.present(&mut p.renderer, self.net.is_some(), self.ui.is_some());
        p.renderer.ui_tilt = self.menu_cam.update(self.ui.as_ref(), melee_gx::fx::intensity_from_env(self.net.is_some()));
        p.present_posed(&melee_engine::gxbridge::shim().gx.state, frame, pose, packed, a);
        // MELEE_PRESENT_DUMP="TICK,N": the window as shown for N consecutive presents from tick TICK, in-between
        // (interpolated) presents included: present_<tick>_<k>_<alpha>.png in the shot dir (interpolation evidence)
        if let (Some(dir), Ok(v)) = (self.shot_dir.clone(), std::env::var("MELEE_PRESENT_DUMP")) {
            let mut it = v.split(',').filter_map(|x| x.trim().parse::<u64>().ok());
            if let (Some(t0), Some(n)) = (it.next(), it.next()) {
                if self.tick_no as u64 >= t0 && self.dumped < n {
                    // kept in memory until the last one (a PNG per present would stretch the presents apart)
                    let shot = p.screenshot_window();
                    let path = dir.join(format!("present_{:05}_{:04}_{:.3}.png", self.tick_no, self.dumped, a.unwrap_or(-1.0)));
                    self.dump_buf.push((path, shot));
                    self.dumped += 1;
                    if self.dumped == n {
                        for (path, (w, h, px)) in self.dump_buf.drain(..) {
                            let _ = write_png(&path, w, h, &px);
                        }
                    }
                }
            }
        }
        self.emit_shot();
        self.emit_frame_dump();
        if let Some(p) = self.presenter.as_ref() {
            if let Err(e) = crate::frame_dump::pump(p) {
                log(&format!("frame dump: FAILED: {e}"));
                self.failed = Some(format!("frame dump: {e}"));
                self.quit = true;
            }
        }
        if let Some(e) = self.presenter.as_ref().and_then(|p| p.renderer.gpu_fault()) {
            self.failed = Some(format!("GPU error, stopping: {e}"));
            self.quit = true;
        }
    }
}

impl Game for RetailPlay {
    fn tick(&mut self, pads: &mut PadSystem) {
        if let Some(swap) = PAD_SWAP.with(|g| g.take()) {
            // a new script: a running match's feed of the old one ends (it would set the new one's position, rv29 M3)
            self.np_script_end();
            // swap_script: the new script does not see the old one's scene (still GS_VS here) or procedure cues
            pads.swap_script(swap.and_then(|p| {
                std::env::set_var("MELEE_PAD_SCRIPT", &p);
                melee_platform::script::PadScript::from_env()
            }));
            if pads.script.is_none() {
                std::env::remove_var("MELEE_PAD_SCRIPT");
            }
        }
        // the updater: in a match or not, on the main menu or not; the player's Update now quits for the swap
        if crate::updater::tick(matches!(self.cur.1, 2 | 3), self.cur.1 == 1) {
            self.quit = true;
        }
        if self.feed.is_none() {
            let t = std::time::Instant::now();
            self.tick_once(pads);
            self.spec_serve();
            transition_time(self.tick_no as u64, t.elapsed());
            return;
        }
        self.tick_playback(pads);
    }

    fn set_interp(&mut self, on: bool) -> bool {
        self.interp = crate::play_net::apply_interp(on, "play");
        self.interp
    }

    fn present(&mut self, window: &Arc<Window>, alpha: f64) {
        self.scene_tick = false;
        let t_present = std::time::Instant::now();
        // the online notices over whatever the HUD shows this frame
        let t = self.tick_no as u64;
        // --hide-hud on a replay or a spectated match: no notices (and no performance HUD, `set_hud`)
        let hide_hud = self.feed.is_some() && melee_engine::present_mask::hud();
        let notes: Vec<melee_platform::overlay::Line> = NOTICE.with(|n| {
            n.retain(|l| l.2 == 0 || l.2 > t);
            if hide_hud {
                return Vec::new();
            }
            n.iter().map(|l| (l.0.clone(), l.1)).collect()
        });
        let base = if notes.is_empty() { None } else { self.presenter.as_mut().map(|p| p.hud.take()) };
        if let (Some(b), Some(p)) = (base.as_ref(), self.presenter.as_mut()) {
            let mut l = notes;
            l.extend(b.iter().flatten().cloned());
            p.hud = Some(l);
        }
        // "Window size" is offered in windowed mode only (Alt+Enter can change that while the overlay is open)
        if let Some(o) = self.settings.as_mut().filter(|o| o.active()) {
            o.show_window_row(window.fullscreen().is_none());
        }
        self.present_inner(window, alpha);
        // the set flow's cover ends at the first presented VS frame; MELEE_SETFLOW_PRESENT_LOG's line (the cover audit)
        if let Some(t) = self.presented_tick {
            self.setflow.presented(self.frame_scene, t);
        }
        if let (Some(b), Some(p)) = (base, self.presenter.as_mut()) {
            p.hud = b;
        }
        // MELEE_PRESENT_SPIKE=<ms>: one line per present at least that long, with the presenter's stages (frame-time tail)
        static SPIKE: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
        if let (Some(ms), Some(p)) = (*SPIKE.get_or_init(|| std::env::var("MELEE_PRESENT_SPIKE").ok().and_then(|v| v.parse().ok())), self.presenter.as_ref()) {
            let el = t_present.elapsed().as_secs_f64() * 1e3;
            if el >= ms {
                log(&format!("slow present at tick {}: {el:.2} ms (prepare {:.2} draw {:.2} swap {:.2} adopt {:.2} (drop {:.2}) ms, fresh {})", self.tick_no, p.last[0] as f64 / 1e3, p.last[1] as f64 / 1e3, p.last[2] as f64 / 1e3, p.adopt_us as f64 / 1e3, p.drop_us as f64 / 1e3, p.last_fresh));
            }
        }
    }
    fn resized(&mut self, w: u32, h: u32) {
        melee_engine::view::set_window(w, h);
        if let Some(p) = self.presenter.as_mut() {
            p.resize(w, h);
        }
    }

    fn should_quit(&self) -> bool {
        self.quit
    }

    fn present_now(&self) -> bool {
        // a pose rig frame waiting for its dump holds the next tick back until it is written
        self.shot_pending.is_some() || self.scene_tick || self.pose_rig.as_ref().is_some_and(|r| r.dump.pending.is_some())
    }
    fn boot_ready(&mut self) -> bool {
        // boot the engine here, before the first tick (it would boot inside it): its boot hints then get the hold's
        // time on the worker, and tick 1's scene applies ready plans. The tick boots it as before if this fails.
        if self.engine().is_none() && !self.quit && self.failed.is_none() {
            match self.boot() {
                Ok(e) => self.e = Some(e),
                Err(_) => return true,
            }
            return false;
        }
        !melee_engine::asset::boot_hints_busy()
    }

    fn take_hud_request(&mut self, on: bool) -> Option<bool> {
        let r = self.hud_request.take();
        if let Some(o) = self.settings.as_mut().filter(|o| o.active() && r.is_none()) {
            o.set_value("overlay", on);
        }
        r
    }

    fn perf_toggle(&mut self) {
        let online = self.perf_online();
        let (on, off) = self.perf_prefs();
        let (key, now) = if online { (PERF_KEY_ONLINE, !on) } else { (PERF_KEY_OFFLINE, !off) };
        self.perf = Some(if online { (now, off) } else { (on, now) });
        // kept for the next run (settings.cfg beside the exe; MELEE_PERF_OVERLAY_* still wins when set)
        // written off the frame path (settings.cfg is read, rewritten and flushed): one worker keeps the order
        persist_perf_pref(key, now as i32);
        log(&format!("perf overlay: Ctrl+F: {} {}", if online { "online" } else { "offline" }, if now { "on" } else { "off" }));
    }

    fn perf_readout(&mut self) -> Option<Option<u32>> {
        let (on, off) = self.perf_prefs();
        let online = self.perf_online();
        match self.net.as_ref() {
            Some(n) if online && on => Some(Some(n.hud().ping_ms)),
            _ if !online && off => Some(None),
            _ => None,
        }
    }

    fn tick_speed_ppm(&mut self) -> i32 {
        self.net.as_ref().map_or(0, |n| n.tick_speed_ppm())
    }

    fn take_pacing(&mut self) -> Option<melee_platform::main_loop::Pacing> {
        self.pacing.take()
    }

    fn status_line(&mut self) -> Option<String> {
        self.net.as_mut().map(|n| n.status())
    }

    fn present_note(&mut self) -> String {
        // ticks since the sim last handed a frame: a netplay stall (no new game frame) shows here, not as a present fault
        let p = self.presenter.as_ref().map_or_else(|| "no presenter".to_string(), |p| p.present_note());
        format!("sim frame {} ticks old, {p}", self.tick_no.saturating_sub(self.handed_tick))
    }

    fn display_stats(&mut self) -> Option<(u64, u64, f64)> {
        self.presenter.as_ref().and_then(|p| p.frame_stats())
    }

    fn set_hud(&mut self, lines: Option<Vec<melee_platform::overlay::Line>>) {
        let hide_hud = self.feed.is_some() && melee_engine::present_mask::hud();
        if let Some(p) = self.presenter.as_mut() {
            p.hud = lines.filter(|_| !hide_hud);
        }
    }

    fn overlay_lines(&mut self) -> Vec<melee_platform::overlay::Line> {
        let Some(n) = self.net.as_ref() else {
            let d = self.delay_line.frames;
            return vec![(if d > 0 { format!("offline input delay {d}f") } else { "offline".into() }, melee_platform::overlay::DIM)];
        };
        let h = n.hud();
        self.hud_rates.update(&h);
        crate::np_hud::lines(&h, &self.hud_rates)
    }
}

/// Harness code that allocates (the practice aids, the settings overlay) runs on the system heap: the rollback tick
/// can be inside the game scope, and a harness-owned value holding arena blocks is corrupted by the next snapshot
/// load (net.md's statics rule). Seen as `execute at 0x0` crashes of headless netplay peers with the input display on.
struct SysHeap(bool);

impl SysHeap {
    fn enter() -> SysHeap {
        let was = melee_engine::arena::active();
        if was {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| eprintln!("play: harness code entered with the arena active; switched to the system heap"));
            melee_engine::arena::set_active(false);
        }
        SysHeap(was)
    }
}

impl Drop for SysHeap {
    fn drop(&mut self) {
        if self.0 {
            melee_engine::arena::set_active(true);
        }
    }
}

/// `MELEE_PAD_BOT` (test runs only, pad_bot.rs): the offline pad bot drives its channels in a match, after the pad script.
#[cfg(feature = "pad-bot")]
fn attach_pad_bot(pads: &mut PadSystem, headless: bool, netplay: bool) {
    if netplay {
        if std::env::var_os(crate::pad_bot::OFFLINE_ENV).is_some() {
            log("MELEE_PAD_BOT ignored: a netplay run (online the bot is MELEE_SLIPPI_NP_PADGEN=bot)");
        }
        return;
    }
    if let Some(mut b) = crate::pad_bot::Offline::from_env(headless) {
        pads.bot = Some(Box::new(move |st| b.apply(st)));
    }
}

/// Without the `pad-bot` feature (every release): `MELEE_PAD_BOT` is logged and ignored.
#[cfg(not(feature = "pad-bot"))]
fn attach_pad_bot(_pads: &mut PadSystem, _headless: bool, _netplay: bool) {
    if std::env::var_os("MELEE_PAD_BOT").is_some_and(|v| !v.is_empty()) {
        log("MELEE_PAD_BOT ignored: pad bot not in this build (a `--features pad-bot` test build only)");
    }
}

pub fn run(mut rp: RetailPlay, headless: bool) -> std::process::ExitCode {
    use std::process::ExitCode;
    #[cfg(feature = "corev1")]
    if crate::corev1::active() {
        // the host presents and paces (corev1.rs)
        crate::corev1::drive(&mut rp);
        return if rp.failed.is_some() { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    }
    if headless {
        let mut pads = PadSystem::headless();
        attach_pad_bot(&mut pads, true, rp.net.is_some() || rp.spec_client.is_some());
        let limit = rp.max_frames.unwrap_or(60 * 600);
        let ticks = if rp.net.is_some() || rp.spec_client.is_some() {
            // netplay is real time: one tick per 1/60 s
            let mut n = 0u64;
            let t0 = std::time::Instant::now();
            while n < limit && !rp.should_quit() {
                rp.tick(&mut pads);
                n += 1;
                let due = t0 + std::time::Duration::from_micros(n * 16_667);
                let now = std::time::Instant::now();
                if due > now {
                    std::thread::sleep(due - now);
                }
            }
            n
        } else {
            melee_platform::run_headless(&mut rp, &mut pads, limit)
        };
        rp.save_replay();
        log(&format!("headless: {ticks} ticks, {}", scene_name(rp.cur.1)));
        // MELEE_RETAIL_WAV=<path>: the headless mix as a WAV (the movie / menu sound checks against the C's MELEE_AUDIO_DUMP)
        if let (Ok(p), Some(cap)) = (std::env::var("MELEE_RETAIL_WAV"), rp.audio.as_ref().and_then(|a| a.capture.as_ref())) {
            if let Err(e) = crate::write_wav(&p, cap) {
                eprintln!("play: {p}: {e}");
            }
        }
        return if rp.failed.is_some() { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    }
    let scripted = std::env::var_os("MELEE_PAD_SCRIPT").is_some_and(|v| !v.is_empty());
    // play.rs window_title: MELEE_WINDOW_TITLE, else the build id ("melee [where hash]") and "retail menus"
    let title = std::env::var("MELEE_WINDOW_TITLE").unwrap_or_else(|_| format!("{} retail menus", crate::play::window_title(None)));
    let cfg = crate::display::current().window_config(title, !scripted);
    if scripted {
        std::env::set_var("MELEE_PAD_IGNORE_ADAPTER", "1");
    }
    let mut pads = PadSystem::interactive();
    if scripted {
        pads.set_ignore_adapter(true);
        pads.gamepads = melee_platform::pad_read::GamepadSource::Fixed(Default::default());
    }
    if !scripted && std::env::var("MELEE_KEYBOARD").map_or(true, |v| v != "0") {
        pads.keyboard[0] = melee_platform::aurora::KeyboardBindings::preset_default();
    }
    // the launcher's own controls, when it started us (launcher_compat.rs)
    crate::launcher_compat::apply_input(&mut pads);
    attach_pad_bot(&mut pads, false, rp.net.is_some() || rp.spec_client.is_some());
    match melee_platform::run_windowed(rp, pads, cfg) {
        Ok((ticks, _)) => {
            log(&format!("closed after {ticks} ticks"));
            if crate::play_net::RUN_FAILED.load(std::sync::atomic::Ordering::Relaxed) {
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("play: event loop: {e}");
            ExitCode::FAILURE
        }
    }
}

impl Drop for RetailPlay {
    /// A window closed by hand still writes its `--record` replay.
    fn drop(&mut self) {
        if let Some(u) = self.ui.as_ref() {
            let (dc, fr) = self.presenter.as_ref().map_or((0, 0), |p| p.renderer.ui_stats());
            log(&format!("{}; renderer: {dc} UI draw calls over {fr} presents with UI", u.stats_line()));
        }
        self.save_replay();
    }
}

/// `MELEE_HASH_LOG=<file>`: one line per match tick, `frame hash` (the NHV1 neutral hash), to compare two windowed runs
/// (display options on / off must simulate the same game).
fn hash_log(frame: u64, hash: u32) {
    use std::io::Write;
    static F: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    let f = F.get_or_init(|| std::env::var_os("MELEE_HASH_LOG").and_then(|p| std::fs::File::create(p).ok()).map(std::sync::Mutex::new));
    if let Some(f) = f {
        let _ = writeln!(f.lock().unwrap(), "{frame} {hash:08X}");
    }
}

/// `MELEE_TICK_LOG=<file>`: one line per tick in every scene: tick, engine frame, scene, the pads the sim got (after the
/// UI host's input boundary) and the logic random seed, to find the first tick two run modes (headless / windowed) part.
fn tick_log(tick: u64, frame: u64, cur: (u8, u8), four: &[melee_types::PADStatus; 4]) {
    use std::io::Write;
    static F: std::sync::OnceLock<Option<std::sync::Mutex<std::io::BufWriter<std::fs::File>>>> = std::sync::OnceLock::new();
    let f = F.get_or_init(|| std::env::var_os("MELEE_TICK_LOG").and_then(|p| std::fs::File::create(p).ok()).map(|f| std::sync::Mutex::new(std::io::BufWriter::new(f))));
    if let Some(f) = f {
        let seed = melee_runtime::tu::random::global::state().seed;
        let mut w = f.lock().unwrap();
        let _ = write!(w, "{tick} {frame} {:02X}{:02X} {seed:08X}", cur.0, cur.1);
        for p in four {
            let _ = write!(w, " {:04X}.{:02X}{:02X}.{:02X}{:02X}.{:02X}{:02X}.{:02X}", p.button, p.stickX as u8, p.stickY as u8, p.substickX as u8, p.substickY as u8, p.triggerLeft, p.triggerRight, p.err as u8);
        }
        let _ = writeln!(w);
        let _ = w.flush();
    }
}

/// Set before `melee play` by a core v1.1 entry whose host may call the state calls.
pub static HOSTED_STATES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A match whose states the host keeps by key (core v1.1 `state_save` / `state_load`, corev1.rs): the match engine
/// under the snapshot base, the kept states, and the pads each frame last ran with.
pub struct Hosted {
    pub g: Box<crate::play_net::ModesGame>,
    pub keep: std::collections::HashMap<i32, crate::play_net::ModesSnap>,
    pub inputs: std::collections::BTreeMap<i32, [melee_types::PADStatus; 4]>,
    logged: u32,
}

impl Hosted {
    /// The session frame the next game frame will have, counted from 0 at the hand-over.
    pub fn next_frame(&self) -> i32 {
        use melee_net::session::RbGame;
        self.g.frame() + 1 - melee_net::session::FIRST
    }
    pub fn save(&mut self, key: i32) -> bool {
        use melee_net::session::RbGame;
        let s = self.g.save();
        self.keep.insert(key, s);
        true
    }
    pub fn load(&mut self, key: i32) -> bool {
        use melee_net::session::RbGame;
        let Some(s) = self.keep.get(&key).cloned() else { return false };
        self.g.load(&s);
        true
    }
    pub fn drop_key(&mut self, key: i32) {
        self.keep.remove(&key);
        // the pads of the last minute are what a load can re-run (a rollback reaches back a few frames)
        use melee_net::session::RbGame;
        let keep_from = self.g.frame() - 3600;
        self.inputs = self.inputs.split_off(&keep_from);
    }
    pub fn state_hash(&self) -> u32 {
        melee_modhost::session_hash(self.g.e.neutral_row()[0]) | 1
    }
    pub fn set_input(&mut self, frame: i32, pads: [melee_types::PADStatus; 4]) {
        self.inputs.insert(frame + melee_net::session::FIRST, pads);
    }
}

/// After a match present: capture the frame if `MELEE_FRAME_DUMP` wants game frame `f` (every Nth, each frame once).
/// The EFB at the internal resolution (640x480 times `MELEE_RENDER_SCALE`) as `<dir>/<frame>.png` (frame_dump.rs:
/// read back, encoded and written off the game thread).
pub fn frame_dump_present(p: &mut Presenter, f: u32, last: &mut Option<u32>) {
    let Some((dir, every)) = frame_dump() else { return };
    if f == 0 || f % every != 0 || *last == Some(f) || frame_dump_range().is_some_and(|(a, b)| f < a || f > b) {
        return;
    }
    *last = Some(f);
    if let Err(e) = crate::frame_dump::capture(p, &dir, f) {
        log(&format!("frame dump: {e}"));
    }
}

/// `MELEE_FRAME_DUMP_RANGE=<a>-<b>`: only game frames a..=b (the dump's own numbers) are written; a replay
/// playback (slp_play.rs) ends once it is past b. None: every frame. A malformed value is logged and ignored.
pub fn frame_dump_range() -> Option<(u32, u32)> {
    static RANGE: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    *RANGE.get_or_init(|| {
        let v = std::env::var("MELEE_FRAME_DUMP_RANGE").ok().filter(|v| !v.trim().is_empty())?;
        let r = parse_dump_range(&v);
        if r.is_none() {
            log(&format!("MELEE_FRAME_DUMP_RANGE={v}: wants <first>-<last> (game frames, first <= last); ignored"));
        }
        r
    })
}

pub fn parse_dump_range(v: &str) -> Option<(u32, u32)> {
    let (a, b) = v.trim().split_once('-')?;
    let (a, b) = (a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?);
    (a >= 1 && a <= b).then_some((a, b))
}

/// `MELEE_FRAME_DUMP_MENUS=1`: also dump the presents outside a match (frame_dump.rs module doc).
pub fn frame_dump_menus() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("MELEE_FRAME_DUMP_MENUS").is_ok_and(|v| v.trim() == "1"))
}

/// `MELEE_FRAME_DUMP=<dir>` with `MELEE_FRAME_DUMP_EVERY=<n>` (default 1): the frame dump's folder and stride.
pub fn frame_dump() -> Option<(PathBuf, u32)> {
    static FRAME_DUMP: std::sync::OnceLock<Option<(PathBuf, u32)>> = std::sync::OnceLock::new();
    FRAME_DUMP.get_or_init(|| {
        let dir = std::env::var_os("MELEE_FRAME_DUMP").filter(|v| !v.is_empty())?;
        let every = std::env::var("MELEE_FRAME_DUMP_EVERY").ok().and_then(|v| v.trim().parse::<u32>().ok()).filter(|&n| n > 0).unwrap_or(1);
        Some((PathBuf::from(dir), every))
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menus_last_value_does_not_count_in_a_match() {
        assert_eq!(opens(melee_types::GS_MENU, || true), Opens::Page);
        assert_eq!(opens(melee_types::GS_MENU, || false), Opens::List, "a page of ours, the name entry");
        assert_eq!(opens(melee_types::GS_CSS, || panic!("asked outside the menus")), Opens::List);
    }

    /// F1 closes what it opened, though the keyboard is held then. Held on, it does not count again.
    #[test]
    fn f1_closes_on_a_keyboard_that_is_held() {
        use winit::keyboard::KeyCode::F1;
        let mut pads = PadSystem::build(melee_platform::pad_read::InputMode::Devices, None, melee_platform::pad_read::GamepadSource::Fixed(Default::default()), None);
        pads.key_event(F1, true);
        assert!(f1_down(&mut pads, false, false));
        take_keyboard(&mut pads, true);
        pads.key_event_while_ui_holds(F1, false, false, "");
        assert!(!f1_down(&mut pads, true, false));
        pads.key_event_while_ui_holds(F1, true, false, "");
        assert!(f1_down(&mut pads, true, false));
        pads.hold_keyboard(false, None);
        assert!(!f1_down(&mut pads, false, false) && pads.ui_key_pressed == Some(F1), "main_loop.rs drops its repeats");
        // F1 while a mod has the keyboard, then a pad opens the list
        pads.hold_keyboard(true, None);
        pads.key_event_while_ui_holds(F1, true, false, "");
        take_keyboard(&mut pads, true);
        assert!(!f1_down(&mut pads, true, false));
    }

    #[test]
    fn keys_that_are_no_pads_press_port_one() {
        use winit::keyboard::KeyCode;
        let mut pads = PadSystem::build(melee_platform::pad_read::InputMode::Devices, None, melee_platform::pad_read::GamepadSource::Fixed(Default::default()), None);
        pads.keyboard[0] = melee_platform::aurora::KeyboardBindings::preset_default();
        let mut press = |k| {
            pads.key_event(k, true);
            let mut port = melee_types::PADStatus { err: PAD_ERR_NO_CONTROLLER, ..melee_types::PADStatus::zeroed() };
            page_keys(&pads, &mut port);
            pads.key_event(k, false);
            (port.button, port.err)
        };
        assert_eq!(press(KeyCode::Escape), (PAD_BUTTON_B, PAD_ERR_NONE));
        assert_eq!(press(KeyCode::Tab), (PAD_TRIGGER_R, PAD_ERR_NONE));
        // that preset's Start, and its D-pad
        assert_eq!(press(KeyCode::Enter), (0, PAD_ERR_NO_CONTROLLER));
        assert_eq!(press(KeyCode::ArrowUp), (0, PAD_ERR_NO_CONTROLLER));
    }
}

#[cfg(test)]
mod dump_range_tests {
    use super::parse_dump_range;

    #[test]
    fn dump_range_parses_first_dash_last() {
        assert_eq!(parse_dump_range("100-140"), Some((100, 140)));
        assert_eq!(parse_dump_range(" 7 - 7 "), Some((7, 7)));
        assert_eq!(parse_dump_range("140-100"), None);
        assert_eq!(parse_dump_range("0-5"), None);
        assert_eq!(parse_dump_range("12"), None);
        assert_eq!(parse_dump_range("a-b"), None);
    }
}
