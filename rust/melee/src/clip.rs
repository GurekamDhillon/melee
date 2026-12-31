//! `melee clip`: stretches of a Slippi replay rendered headless on the GPU and encoded by the GPU's hardware encoder
//! (the highlight-clips proof of concept). Offline only: nothing here runs unless the command is invoked.
//!
//! * **Playback** is `melee play --replay`'s path (slp_play.rs): the same display setup (widescreen in the renderer mode,
//!   so the simulation is a 4:3 session's, as the viewer's), `slp_open`, `replay_modes_active`, `Engine::boot_vs`,
//!   `install_replay`, the same audio boot, and per tick `replay_frame` then `Engine::tick`. No window, no pacing.
//!   Rendering never touches the simulation: ticks outside the clips are simulated and simply not drawn.
//! * **Replay check** (the replay tier's, [`crate::slpcheck::Verify`]): every frame's fighters against the file's
//!   Post-Frame rows, to the end of the replay. A desync stops the run and no clip is written ("replay desynced at
//!   frame N", exit 4).
//! * **Render**: the headless wgpu renderer, NVIDIA only (anything else, a CPU adapter included, fails loudly). Each
//!   frame is drawn as the presenter draws it: perspective draws widened for the content aspect (melee_gx `interp::
//!   Widen`, the solver's patch), then the EFB blitted (scaled) into an output texture of `--size` (default 1920x1080).
//! * **Video**: the output texture goes through the frame dump's async readback ring ([`crate::frame_dump::Dump::pipe`])
//!   into an ffmpeg child's stdin as raw RGB0, encoded by `h264_nvenc` (`--codec hevc|av1` for the others). No
//!   software encoder fallback: a missing ffmpeg, encoder or NVIDIA GPU stops the run with a message.
//! * **Audio**: the headless mix of the same ticks, muxed in as AAC (second ffmpeg pass, `-c:v copy`).
//! * **`--auto`**: picks the moments itself from the file's Post-Frame rows ([`moments`], [`pick`]): conversions by
//!   damage, hits and kill, early kills. Nothing over the bar: no file, "no clip-worthy moment found", exit 3.
//!
//! Frame numbers are the replay's own (Slippi frames, the first being -123).
use std::io::Read;
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

fn log(m: &str) {
    eprintln!("clip: {m}");
}

const USAGE: &str = "usage: melee clip --iso DISC.iso --replay FILE.slp (--auto [--max N] [--min-score S] | --from F --to F | --last SECS) --out CLIP.mp4|DIR [--size 1920x1080] [--scale N] [--fps 60] [--codec h264|hevc|av1] [--bitrate 20M] [--msaa N] [--hash-out CSV] [--music on|off|file:TRACK] [--include-cpu] [--throw-followups N] [--hide-names] [--hide-hud] [--skins MAP.json] | --replay FILE.slp --moments [--moments-n N] (numbers only)";

/// Exit codes: nothing clip-worthy (`--auto`), and a replay that does not play back exactly.
pub const EXIT_NOTHING: u8 = 3;
pub const EXIT_DESYNC: u8 = 4;
/// A CPU game (any port's Game Start player type is CPU): skipped without --include-cpu.
pub const EXIT_CPU: u8 = 6;
/// The encoder accepted no frame for WATCHDOG_S seconds (the watchdog stopped the run).
pub const EXIT_STALL: i32 = 5;

/// Frames drawn (not captured) before a clip, so the EFB copies and the widening's previous frame exist.
const WARM: i32 = 10;

// ---------------------------------------------------------------------------------------------------------------
// Moments: conversions from the Post-Frame rows (the Slippi stats' rules: a conversion starts when the victim is hit
// out of a neutral state, goes on while they are in hitstun / grabbed, and ends 45 frames after they are free again or
// when they lose a stock)

/// Action states (Slippi stats' ranges): damaged, the tumble fall, grabbed, command-grabbed, dead.
fn in_punish(a: u16) -> bool {
    use melee_types as t;
    let s = a as i32;
    // dying (ftCo_MS_DeadDown 0 ..= ftCo_MS_DeadUpFallHitCameraIce 10: the stock goes when it ends), thrown
    // (ftCo_MS_ThrownF 239 ..= ftCo_MS_ThrownlwWomen 243), frozen (ftCo_MS_DamageIce 325 ..= ftCo_MS_DamageIceJump 326)
    (t::ftCo_MS_DeadDown..=t::ftCo_MS_DeadUpFallHitCameraIce).contains(&s)
        || (t::ftCo_MS_ThrownF..=t::ftCo_MS_ThrownlwWomen).contains(&s)
        || (t::ftCo_MS_DamageIce..=t::ftCo_MS_DamageIceJump).contains(&s)
        || (0x4B..=0x5B).contains(&a) || a == 0x26 || (0xDF..=0xE8).contains(&a) || ((0x10A..=0x130).contains(&a) && a != 0x125) || (0x147..=0x152).contains(&a)
}

/// Frames free of hitstun after which a conversion is over.
const RESET_FRAMES: u32 = 45;

#[derive(Clone, Debug, PartialEq)]
pub struct Moment {
    /// "kill-combo", "early-kill", "combo", "kill"
    pub kind: &'static str,
    /// The victim's port (0..3).
    pub victim: usize,
    /// The opening hit's frame and the last hit's (or the kill's).
    pub start: i32,
    pub end: i32,
    pub damage: f32,
    pub hits: u32,
    pub kill: bool,
    /// The victim's percent when the stock was lost (kills).
    pub kill_pct: Option<f32>,
    pub score: f64,
}

/// One conversion's raw numbers (before kind and score).
#[derive(Clone, Debug)]
pub struct Conv {
    pub victim: usize,
    pub start: i32,
    pub end: i32,
    pub damage: f32,
    pub hits: u32,
    pub kill: bool,
    pub kill_pct: Option<f32>,
    /// Damage from pummels and throws (not in `damage` under the strict rules).
    pub grab_damage: f32,
    /// The first damage was a throw (a combo then needs [`THROW_FOLLOWUPS`] real hits after it).
    pub opened_by_throw: bool,
}

/// The score; 100 is the bar the owner set: a conversion of 40% or more, a kill ending a conversion of 3+ hits, or a
/// kill under 60%.
pub fn score(c: &Conv) -> f64 {
    // damage carries the bar (40% = 100); hits only rank (a long low-damage string does not clear it alone)
    let mut s = 2.5 * c.damage as f64 + 0.5 * c.hits as f64;
    if c.kill && (c.hits > 0 || c.grab_damage > 0.0) {
        s += if c.kill_pct.is_some_and(|p| p < 60.0) || c.hits >= 3 { 100.0 } else { 30.0 };
    }
    s
}

fn kind(c: &Conv) -> &'static str {
    let caused = c.hits > 0 || c.grab_damage > 0.0;
    match (c.kill, caused && c.kill_pct.is_some_and(|p| p < 60.0), c.hits >= 3) {
        (true, true, _) => "early-kill",
        (true, _, true) => "kill-combo",
        (true, _, _) => "kill",
        _ => "combo",
    }
}

pub fn moment(c: Conv) -> Moment {
    Moment { kind: kind(&c), victim: c.victim, start: c.start, end: c.end, damage: c.damage, hits: c.hits, kill: c.kill, kill_pct: c.kill_pct, score: score(&c) }
}

/// Real hits a conversion opened by a throw needs after it to count (`--throw-followups`).
pub const THROW_FOLLOWUPS: u32 = 2;

/// What the victim's motion state says about a percent gain: a grab's pummel, a throw, or neither (a real hit).
/// Ranges from the engine's own motion-state table (melee_types gen.rs, `ftCommon_MotionState`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum GrabPart {
    Pummel,
    Throw,
}

fn grab_part(a: u16) -> Option<GrabPart> {
    use melee_types as t;
    let a = a as i32;
    // held: ftCo_MS_CapturePulledHi (223) ..= ftCo_MS_CaptureFoot (232); the pummel lands in CaptureDamageHi/Lw
    if (t::ftCo_MS_CapturePulledHi..=t::ftCo_MS_CaptureFoot).contains(&a) {
        return Some(GrabPart::Pummel);
    }
    // thrown: ftCo_MS_ThrownF (239) ..= ftCo_MS_ThrownlwWomen (243), ftCo_MS_ThrownFF (271) ..= ftCo_MS_ThrownFLw (274),
    // and the command grabs ftCo_MS_CaptureCaptain (275) ..= ftCo_MS_ThrownKirby (292), ftCo_MS_CaptureMewtwo (301) ..=
    // ftCo_MS_ThrownMewtwoAir (304); not BarrelWait, Bury*, DamageSong*, DamageBind (293 ..= 300) between them
    if (t::ftCo_MS_ThrownF..=t::ftCo_MS_ThrownlwWomen).contains(&a) || (t::ftCo_MS_ThrownFF..=t::ftCo_MS_ThrownFLw).contains(&a) || (t::ftCo_MS_CaptureCaptain..=t::ftCo_MS_ThrownKirby).contains(&a) || (t::ftCo_MS_CaptureMewtwo..=t::ftCo_MS_ThrownMewtwoAir).contains(&a) {
        return Some(GrabPart::Throw);
    }
    None
}

/// The detector's rules: `strict` = pummels and throws are not combo hits, a throw only opens a combo
/// (`throw_followups` real hits must follow); not strict = every percent gain is a hit (the first detector).
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub strict: bool,
    pub throw_followups: u32,
}

impl Default for Rules {
    fn default() -> Self {
        Rules { strict: true, throw_followups: THROW_FOLLOWUPS }
    }
}

/// Every conversion in the file (per victim port), from its Post-Frame rows.
pub fn conversions(file: &melee_data::slp::Slp) -> Vec<Conv> {
    conversions_with(file, Rules::default())
}

pub fn conversions_with(file: &melee_data::slp::Slp, rules: Rules) -> Vec<Conv> {
    let keep = |c: &Conv| {
        if c.kill {
            return true;
        }
        if !rules.strict {
            return c.hits > 0;
        }
        // a grab and throw (or chain grabs) alone is not a combo; a throw opener needs its follow-ups
        c.hits > 0 && !(c.opened_by_throw && c.hits < rules.throw_followups)
    };
    let open = |port: usize, frame: i32| Conv { victim: port, start: frame, end: frame, damage: 0.0, hits: 0, kill: false, kill_pct: None, grab_damage: 0.0, opened_by_throw: false };
    let mut out = Vec::new();
    for port in 0..4 {
        let rows = file.post_by_port(port);
        if rows.iter().all(Option::is_none) {
            continue;
        }
        let mut cur: Option<Conv> = None;
        let mut free = 0u32;
        let mut prev: Option<melee_data::slp::Post> = None;
        for p in rows.iter().flatten() {
            let Some(q) = prev.replace(*p) else { continue };
            let gained = p.percent - q.percent;
            let lost_stock = p.stocks < q.stocks;
            if lost_stock {
                if let Some(mut c) = cur.take() {
                    c.kill = true;
                    c.kill_pct = Some(q.percent);
                    c.end = p.frame;
                    out.push(c);
                } else {
                    // a kill with no conversion open (a self-destruct or a one-hit kill from far): a one-hit "conversion"
                    out.push(Conv { kill: true, kill_pct: Some(q.percent), ..open(port, p.frame) });
                }
                free = 0;
                continue;
            }
            let punished = in_punish(p.action);
            if gained > 0.0 {
                let c = cur.get_or_insert_with(|| open(port, p.frame));
                c.end = p.frame;
                // the victim's state this frame or the one before: a throw's damage lands as Thrown* ends
                let part = match (grab_part(q.action), grab_part(p.action)) {
                    (Some(GrabPart::Throw), _) | (_, Some(GrabPart::Throw)) => Some(GrabPart::Throw),
                    (a, b) => a.or(b),
                };
                if part.is_some() {
                    c.grab_damage += gained;
                }
                match part {
                    Some(g) if rules.strict => {
                        if g == GrabPart::Throw && c.hits == 0 {
                            c.opened_by_throw = true;
                        }
                    }
                    _ => {
                        c.damage += gained;
                        c.hits += 1;
                    }
                }
            } else if punished && cur.is_none() && !in_punish(q.action) {
                // grabbed (no damage yet): the conversion opens at the grab
                cur = Some(open(port, p.frame));
            }
            if punished || gained > 0.0 {
                free = 0;
            } else if cur.is_some() {
                free += 1;
                if free > RESET_FRAMES {
                    out.extend(cur.take().filter(keep));
                    free = 0;
                }
            }
        }
        out.extend(cur.take().filter(keep));
    }
    out
}

/// The moments to clip: those scoring at least `min_score`, best first, at most `max`, whose spans (`pre` frames
/// before the opening, `post` after the end) do not overlap. Also the best moment overall (for the "nothing" line).
pub fn pick(convs: Vec<Conv>, min_score: f64, max: usize, pre: i32, post: i32) -> (Vec<Moment>, Option<Moment>) {
    let mut ms: Vec<Moment> = convs.into_iter().map(moment).collect();
    ms.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal).then(a.start.cmp(&b.start)));
    let best = ms.first().cloned();
    let mut chosen: Vec<Moment> = Vec::new();
    for m in ms {
        if chosen.len() >= max || m.score < min_score {
            break;
        }
        let (a, b) = (m.start - pre, m.end + post);
        if chosen.iter().all(|c| b < c.start - pre || a > c.end + post) {
            chosen.push(m);
        }
    }
    (chosen, best)
}

// ---------------------------------------------------------------------------------------------------------------
// The encoder

/// ffmpeg: `MELEE_FFMPEG`, else `ffmpeg(.exe)` on PATH.
fn find_ffmpeg() -> Result<std::path::PathBuf, String> {
    if let Some(p) = std::env::var_os("MELEE_FFMPEG").filter(|v| !v.is_empty()) {
        let p = std::path::PathBuf::from(p);
        return if p.is_file() { Ok(p) } else { Err(format!("MELEE_FFMPEG={} is not a file", p.display())) };
    }
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    std::env::var_os("PATH")
        .and_then(|path| std::env::split_paths(&path).map(|d| d.join(exe)).find(|p| p.is_file()))
        .ok_or_else(|| "ffmpeg not found: put it on PATH or set MELEE_FFMPEG (the NVENC encoders are required)".to_string())
}

fn ffmpeg_run(ff: &std::path::Path, args: &[String]) -> Result<(), String> {
    let out = Command::new(ff).args(args).stdin(Stdio::null()).output().map_err(|e| format!("{}: {e}", ff.display()))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("ffmpeg exited with {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// The hardware encoder really opens here: a tenth of a second of black through it.
fn nvenc_preflight(ff: &std::path::Path, enc: &str) -> Result<(), String> {
    let a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=black:s=256x144:r=60:d=0.1", "-pix_fmt", "rgb0", "-c:v", enc, "-f", "null", "-"].iter().map(|s| s.to_string()).collect();
    ffmpeg_run(ff, &a).map_err(|e| format!("the hardware encoder {enc} did not open (an NVIDIA GPU with NVENC and an ffmpeg built with it are required; no software fallback): {e}"))
}

/// One clip to make.
struct Job {
    from: i32,
    to: i32,
    out: String,
    note: String,
}

/// A clip being encoded.
struct Active {
    job: usize,
    child: std::process::Child,
    stderr: std::thread::JoinHandle<String>,
    dump: crate::frame_dump::Dump,
    a0: usize,
    t0: Instant,
    frames: u32,
}

/// Seconds a clip being encoded may go without accepting a frame before the run is stopped.
const WATCHDOG_S: u64 = 10;

/// The encoder watchdog's view of the game thread (see `clip`): the clip being encoded, its frames, the last progress.
#[derive(Default)]
struct Watch {
    active: std::sync::atomic::AtomicBool,
    /// the watchdog fired: whatever the main thread sees next (a dead pipe, ffmpeg's exit), the run is a stall
    fired: std::sync::atomic::AtomicBool,
    clip: std::sync::atomic::AtomicU32,
    frame: std::sync::atomic::AtomicU32,
    pid: std::sync::atomic::AtomicU32,
    /// ms since `epoch` at the last accepted frame
    last_ms: std::sync::atomic::AtomicU64,
    epoch: std::sync::OnceLock<Instant>,
}

impl Watch {
    fn now_ms(&self) -> u64 {
        self.epoch.get_or_init(Instant::now).elapsed().as_millis() as u64
    }
    fn start(&self, clip: u32) {
        use std::sync::atomic::Ordering::Relaxed;
        self.clip.store(clip, Relaxed);
        self.frame.store(0, Relaxed);
        self.last_ms.store(self.now_ms(), Relaxed);
        self.active.store(true, Relaxed);
    }
    fn progress(&self, frames: u32) {
        use std::sync::atomic::Ordering::Relaxed;
        self.frame.store(frames, Relaxed);
        self.last_ms.store(self.now_ms(), Relaxed);
    }
    fn stop(&self) {
        self.active.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    /// The watchdog thread: a stall stops the encoder and the whole run, and removes the half-made files.
    fn run(&self, parts: Vec<String>) {
        use std::sync::atomic::Ordering::Relaxed;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if !self.active.load(Relaxed) || self.now_ms().saturating_sub(self.last_ms.load(Relaxed)) < WATCHDOG_S * 1000 {
                continue;
            }
            self.fired.store(true, Relaxed);
            println!("encoder stalled at clip {} frame {} (no frame accepted for {WATCHDOG_S} s); stopping, no clip written", self.clip.load(Relaxed), self.frame.load(Relaxed));
            let pid = self.pid.load(Relaxed);
            if pid != 0 {
                #[cfg(windows)]
                let _ = Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
                #[cfg(not(windows))]
                let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
            for p in &parts {
                let _ = std::fs::remove_file(p);
            }
            std::process::exit(EXIT_STALL);
        }
    }
}

/// A finished clip's video (audio muxed later, once the whole replay checked out).
struct Encoded {
    job: usize,
    frames: u32,
    a0: usize,
    a1: usize,
    secs: f64,
    stages: String,
}

/// `MELEE_CAM_LOG=<frame>`: the game camera and the projection at that replay frame (`melee play --replay` logs it too):
/// the clip's view must equal the viewer's.
pub(crate) fn cam_log(fr: i32) {
    let Some(want) = std::env::var("MELEE_CAM_LOG").ok().and_then(|v| v.trim().parse::<i32>().ok()) else { return };
    if fr != want {
        return;
    }
    let c = unsafe { &*std::ptr::addr_of!(melee_world::tu::camera::game_camera) };
    let t = &c.transform;
    let a = melee_engine::view::aspect();
    eprintln!(
        "CAMLOG f{fr} pos {:.4} {:.4} {:.4} interest {:.4} {:.4} {:.4} fov {:.4} | content aspect {a:.4} renderer widen {} factor {:.4} sim aspect {:.4}",
        t.position.x, t.position.y, t.position.z, t.interest.x, t.interest.y, t.interest.z, t.fov,
        melee_engine::view::renderer_widen(),
        melee_gx::interp::Widen::for_aspect(a).map_or(1.0, |w| w.factor),
        f32::from_bits(melee_engine::view::aspect_bits() as u32),
    );
}

fn parse_size(v: &str) -> Option<(u32, u32)> {
    let (w, h) = v.trim().split_once(['x', 'X'])?;
    let (w, h) = (w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?);
    (w >= 64 && h >= 64 && w <= 7680 && h <= 4320).then_some((w & !1, h & !1))
}

/// The director camera's options (director.rs), printed after the usage.
const USAGE_CAMERA: &str = "camera (presentation only): [--camera game|auto] [--camera-script SCRIPT.json] [--camera-moments SWINGS.json] [--director-rules RULES.json] [--camera-script-out SCRIPT.json] [--camera-log CSV]";

pub fn clip(args: &[String]) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let has = |k: &str| args.iter().any(|a| a == k);
    let fail = |m: String| {
        eprintln!("clip: FAILED: {m}");
        ExitCode::FAILURE
    };
    if has("--selftest") {
        return match selftest() {
            Ok(()) => {
                println!("clip: selftest: picker checks pass");
                ExitCode::SUCCESS
            }
            Err(e) => fail(format!("selftest: {e}")),
        };
    }
    if has("--batch") {
        return batch(args);
    }
    if has("--pick-stats") {
        return pick_stats(args);
    }
    let (Some(path), Some(out)) = (get("--replay"), get("--out").or_else(|| has("--moments").then(String::new))) else {
        eprintln!("{USAGE}\n{USAGE_CAMERA}");
        return ExitCode::from(2);
    };
    // a CPU game is skipped before anything starts (Game Start alone), unless --include-cpu
    if !has("--include-cpu") && !has("--moments") {
        match melee_data::slp::read_replay(&path) {
            Ok(d) if cpu_file(&d) => {
                eprintln!("clip: skip: CPU game ({path}; --include-cpu keeps it)");
                return ExitCode::from(EXIT_CPU);
            }
            _ => {}
        }
    }
    // --scan: the batch's first stage (pick, then play the whole replay with the check, no drawing, no GPU);
    // --verified: a batch render of a game the scan already verified (stops after its last clip)
    let scan = has("--scan");
    let verified = has("--verified");
    let auto = has("--auto") || scan || has("--moments");
    let from: Option<i32> = get("--from").and_then(|v| v.parse().ok());
    let to: Option<i32> = get("--to").and_then(|v| v.parse().ok());
    let last_secs: Option<f64> = get("--last").and_then(|v| v.parse().ok());
    if !auto && (from.is_none() || to.is_none()) && last_secs.is_none() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let Some(size) = get("--size").map_or(Some((1920, 1080)), |v| parse_size(&v)) else {
        return fail("--size: want WxH, e.g. 1920x1080".into());
    };
    // the EFB at least as tall as the output (480 lines per scale step), so the blit only scales down
    let scale: u32 = get("--scale").and_then(|v| v.parse().ok()).unwrap_or(size.1.div_ceil(480)).clamp(1, melee_gx::render::Renderer::MAX_SCALE);
    let fps: u32 = get("--fps").and_then(|v| v.parse().ok()).filter(|&f| f > 0).unwrap_or(60);
    let enc = match get("--codec").as_deref().unwrap_or("h264") {
        "h264" | "h264_nvenc" => "h264_nvenc",
        "hevc" | "h265" | "hevc_nvenc" => "hevc_nvenc",
        "av1" | "av1_nvenc" => "av1_nvenc",
        o => return fail(format!("--codec {o}: want h264, hevc or av1 (NVENC only)")),
    };
    let bitrate = get("--bitrate");
    // --music: on (the game's), off (no background music: the mixer's music-stream gain at 0, every sound effect,
    // voice and crowd kept), file:TRACK (the game's music off, the owner's track looped / trimmed under the SFX)
    let music = match get("--music").as_deref().unwrap_or("on") {
        "on" => Music::On,
        "off" => Music::Off,
        m if m.starts_with("file:") => {
            let f = std::path::PathBuf::from(&m[5..]);
            if !f.is_file() {
                return fail(format!("--music {m}: no such file"));
            }
            Music::File(f)
        }
        o => return fail(format!("--music {o}: want on, off or file:TRACK")),
    };
    let max: usize = get("--max").and_then(|v| v.parse().ok()).unwrap_or(3).max(1);
    let min_score: f64 = get("--min-score").and_then(|v| v.parse().ok()).unwrap_or(100.0);
    let rules = Rules { strict: true, throw_followups: get("--throw-followups").and_then(|v| v.parse().ok()).unwrap_or(THROW_FOLLOWUPS) };

    // the encoder first: no point playing a replay we cannot encode
    let ff = if scan || has("--moments") {
        std::path::PathBuf::new()
    } else {
        let ff = match find_ffmpeg() {
            Ok(f) => f,
            Err(e) => return fail(e),
        };
        if let Err(e) = nvenc_preflight(&ff, enc) {
            return fail(e);
        }
        log(&format!("ffmpeg {} ({enc} opens)", ff.display()));
        ff
    };

    let data = match melee_data::slp::read_replay(&path) {
        Ok(d) => d,
        Err(e) => return fail(format!("--replay {path}: {e}")),
    };
    let file = match melee_data::slp::parse(&data, true) {
        Ok(f) => f,
        Err(e) => return fail(format!("--replay {path}: {e}")),
    };
    let last = file.last_frame;
    // --name: the batch's unique name for the game (two folders can hold the same file name)
    let game = get("--name").unwrap_or_else(|| std::path::Path::new(&path).file_stem().map_or("clip".into(), |s| s.to_string_lossy().to_string()));
    // the clips to make
    let mut jobs: Vec<Job> = Vec::new();
    if auto {
        let (pre, post) = (2 * fps as i32, (1.5 * fps as f64) as i32);
        let convs = conversions_with(&file, rules);
        let n = convs.len();
        // --moments: every conversion's numbers (no engine, no video), best first
        if has("--moments") {
            let mut ms: Vec<Moment> = convs.iter().cloned().map(moment).collect();
            ms.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
            for m in ms.iter().take(get("--moments-n").and_then(|v| v.parse().ok()).unwrap_or(10)) {
                println!("MOMENT score {:.1} {} victim p{} frames {}..{} damage {:.2} hits {} kill {} kill_pct {:?}", m.score, m.kind, m.victim + 1, m.start, m.end, m.damage, m.hits, m.kill, m.kill_pct);
            }
            if let Some(m) = ms.first() {
                for p in file.post_by_port(m.victim as usize).iter().flatten().filter(|p| p.frame >= m.start - 3 && p.frame <= m.end + 3) {
                    println!("ROW f {} pct {:.2} stocks {} action 0x{:X}", p.frame, p.percent, p.stocks, p.action);
                }
            }
            return ExitCode::SUCCESS;
        }
        let (chosen, best) = pick(convs, min_score, max, pre, post);
        if chosen.is_empty() {
            match best {
                Some(b) => println!("no clip-worthy moment found (best: {} {:.0})", b.kind, b.score),
                None => println!("no clip-worthy moment found (best: none, no conversion in the replay)"),
            }
            return ExitCode::from(EXIT_NOTHING);
        }
        log(&format!("{n} conversions; {} clip-worthy picked (min score {min_score})", chosen.len()));
        std::fs::create_dir_all(&out).ok();
        for (i, m) in chosen.iter().enumerate() {
            let (a, b) = ((m.start - pre).max(-123), (m.end + post).min(last));
            let name = format!("{game}_{}_{}_{a}-{b}.mp4", i + 1, m.kind);
            let note = format!("#{} {} damage {:.0}% hits {} frames {a}..{b}{} score {:.0}", i + 1, m.kind, m.damage, m.hits, m.kill_pct.map_or(String::new(), |p| format!(" kill at {p:.0}%")), m.score);
            jobs.push(Job { from: a, to: b, out: std::path::Path::new(&out).join(name).to_string_lossy().to_string(), note });
        }
    } else {
        let (a, b) = match (from, to) {
            (Some(a), Some(b)) => (a, b),
            _ => (last - (last_secs.unwrap_or(20.0) * fps as f64).round() as i32 + 1, last),
        };
        // the recording stops on the tick of the last stock; its blast is in the ticks after
        let (a, b) = (a.max(-123), b.min(last + 90));
        if b < a {
            return fail(format!("empty range {a}..{b} (the replay's frames are -123..{last})"));
        }
        jobs.push(Job { from: a, to: b, out: out.clone(), note: format!("frames {a}..{b}") });
    }
    jobs.sort_by_key(|j| j.from);
    for j in &jobs {
        log(&format!("to make: {} -> {}", j.note, j.out));
    }

    let Ok(iso) = crate::iso_path(args) else {
        return fail("no disc image (--iso or GW_ISO_VANILLA)".into());
    };
    crate::crash::note_disc(&iso);
    // `melee play --replay`'s setup, in its order. The display first: widescreen in the renderer mode at the output's
    // shape (the session's sim view stays 4:3, as the viewer's; the presenter-side widening draws it wide).
    // `MELEE_WIDESCREEN=0`: a true 4:3 reference (no widening; the 4:3 picture fitted 4:3 into the output, never
    // stretched or squeezed by a saved `aspect`); use a 4:3 `--size` for a frame without pillarbox bars.
    let wide = std::env::var("MELEE_WIDESCREEN").map_or(true, |v| v.trim() != "0");
    // a clip waits for every pipeline: the live path's "skip the draw until it is compiled" loses an effect's first frames
    // SAFETY: single-threaded start-up, before the renderer reads it.
    unsafe { std::env::set_var("MELEE_PIPE_ASYNC", "0") };
    if !wide {
        // SAFETY: single-threaded start-up, before the display reads it.
        unsafe { std::env::set_var("MELEE_ASPECT", "4:3") };
        log("display: MELEE_WIDESCREEN=0, a 4:3 reference render");
    }
    let mut dargs: Vec<String> = vec![if wide { "--widescreen" } else { "--no-widescreen" }.into(), "--widescreen-mode".into(), "renderer".into(), "--window".into(), format!("{}x{}", size.0, size.1), "--render-scale".into(), scale.to_string()];
    if let Some(m) = get("--msaa") {
        dargs.extend(["--msaa".into(), m]);
    }
    if let Err(e) = crate::display::setup(&dargs) {
        return fail(e);
    }
    // `--skins MAP.json` (alias `--skin-map`, skin_map.rs): the render map's skins installed (fetched: the box map lists
    // approved skins only) and the per-port override set, before the mods mount
    // no mods folder set: one made for this run (removed when the clip returns)
    let (args_m, _skin_tmp) = crate::skin_map::ensure_mods_dir(args);
    let args = &args_m[..];
    let margs = match crate::skin_map::apply_args(args, &path, true) {
        None => args.to_vec(),
        Some(Ok(ids)) => crate::skin_map::with_enabled(args, &ids),
        Some(Err(e)) => return fail(format!("--skins: {e}")),
    };
    if let Err(er) = crate::set_engine_mods(&margs) {
        return fail(format!("mods: {er}"));
    }
    let mut audio = match crate::audio::Audio::boot(&iso, true) {
        Ok(a) => {
            crate::engine_audio::attach(false);
            // the mixer's music-stream gain (melee_audio::ax: the HPS stream voices only), not a filter afterwards
            if music != Music::On {
                melee_audio::sim::with(|s| s.ax.set_music_volume(0));
                log(&format!("music: the game's music off{}", if let Music::File(f) = &music { format!(", the bed {}", f.display()) } else { String::new() }));
            }
            // SAFETY: single-threaded start-up, before the engine reads it (slp_play: the stage BGM pick's draw)
            unsafe { std::env::set_var("MELEE_ENGINE_PRE_DRAWS", "0") };
            a
        }
        Err(e) => return fail(format!("audio: {e}")),
    };
    let (pl, scn, seed) = match crate::slp_open(&path, None) {
        Ok(x) => x,
        Err(e) => return fail(format!("--replay {path}: {e}")),
    };
    // SAFETY: single-threaded start-up, before the engine reads them.
    unsafe {
        std::env::set_var("MELEE_TEST_SEED", seed.to_string());
        if std::env::var_os("MELEE_ENGINE_PRE_DRAWS").is_none() {
            std::env::set_var("MELEE_ENGINE_PRE_DRAWS", "1");
        }
        // a scan draws nothing: no GX frames (the simulation does not read them: slpcheck without --render hashes as
        // `play --replay` does, row for row)
        melee_engine::engine::RENDER = !scan;
    }
    if melee_engine::view::sim_view().is_none() {
        melee_engine::view::set_sim_view((1920.0f32 / 1080.0f32).to_bits());
    }
    crate::replay_modes_active(pl.slippi_version());
    // the director camera (director.rs; --camera auto | --camera-script FILE): drawn frames only, presentation only
    if !scan {
        match crate::director::from_args(args, &file, "clip") {
            Ok(_) => crate::director::set_aspect(size.0 as f32 / size.1 as f32),
            Err(er) => return fail(er),
        }
    }
    // the replay tier's check (observation only), routed before the boot as slpcheck does
    let mut verify = match crate::slpcheck::Verify::new(&data) {
        Ok(v) => v,
        Err(e) => return fail(format!("--replay {path}: {e}")),
    };
    // --hide-names / --hide-hud (hide.rs): render-callback masks only, set before the boot binds the seams
    crate::hide::apply(args, "clip");
    let booted = crate::engine_disc(&iso).and_then(|disc| melee_engine::Engine::boot_vs(disc, 64 << 20, melee_platform::PadSystem::headless(), scn));
    crate::install_replay(pl);
    let mut e = match booted {
        Ok(e) => e,
        Err(er) => return fail(format!("boot: {er}")),
    };
    crate::engine_audio::start_stage_bgm();
    if scan {
        // the whole replay with the check, nothing drawn
        let t0 = Instant::now();
        loop {
            crate::hang::beat();
            verify.begin();
            crate::slp_play::replay_frame();
            let alive = e.tick();
            let fr = unsafe { crate::r_in() }.frame;
            if alive && fr <= last {
                if let Some(d) = verify.check(fr) {
                    println!("replay desynced at frame {fr} ({d})");
                    return ExitCode::from(EXIT_DESYNC);
                }
            }
            audio.tick();
            if !alive {
                if fr < last {
                    println!("replay desynced at frame {fr} (the match ended {} frames before the recording)", last - fr);
                    return ExitCode::from(EXIT_DESYNC);
                }
                break;
            }
            if fr >= last {
                break;
            }
        }
        println!("SCAN verified {} clips in {:.1} s ({} frames)", jobs.len(), t0.elapsed().as_secs_f64(), last + 124);
        for j in &jobs {
            println!("SCAN clip {}", j.note);
        }
        return ExitCode::SUCCESS;
    }

    // the GPU: an NVIDIA adapter, nothing else
    let mut r = match melee_gx::render::Renderer::new(640, 480) {
        Ok(r) => r,
        Err(er) => return fail(format!("renderer: {er} (an NVIDIA GPU is required; no software rendering)")),
    };
    let ai = r.adapter_info.clone();
    if ai.vendor != 0x10DE || ai.device_type == wgpu::DeviceType::Cpu {
        return fail(format!("the renderer's adapter is {} (vendor {:04x}, {:?}, {:?}): clips render on an NVIDIA GPU only", ai.name, ai.vendor, ai.device_type, ai.backend));
    }
    log(&format!("GPU {} ({:?}, driver {}); output {}x{}, EFB scale {scale}", ai.name, ai.backend, ai.driver_info, size.0, size.1));
    // GX decode on its thread (slp_play / slpcheck); wait_frame: each tick's own frame
    if std::env::var_os("MELEE_GX_SYNC").is_none() {
        melee_engine::gxbridge::enable_async();
        let sh = melee_engine::gxbridge::shim();
        sh.gx.set_pipe_factory(r.pipe_factory());
        sh.wait_frame = true;
    }
    // the output picture: the EFB blitted into it at --size, as the window shows it
    let out_fmt = wgpu::TextureFormat::Rgba8Unorm;
    let out_tex = r.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("clip output"),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: out_fmt,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let out_view = out_tex.create_view(&Default::default());
    let mut solver = melee_gx::interp::Solver::default();
    solver.match_scene = true;
    let mut prev: Option<melee_gx::interp::Frame> = None;

    let mut hash_out = get("--hash-out").and_then(|p| std::fs::File::create(p).ok()).map(std::io::BufWriter::new);
    if let Some(w) = hash_out.as_mut() {
        use std::io::Write;
        let _ = w.write_all(crate::slp_play::CSV_HEADER.as_bytes());
    }
    // half-made files live in <out dir>\.partial\ with a `.part` extension (no player opens them as video); a clip moves
    // into the output folder only once the whole game verified and its mux finished
    let tmp = |j: &Job, ext: &str| {
        let o = std::path::Path::new(&j.out);
        let dir = o.parent().map_or_else(|| std::path::PathBuf::from(".partial"), |d| d.join(".partial"));
        let _ = std::fs::create_dir_all(&dir);
        dir.join(format!("{}.{ext}.part", o.file_name().map_or("clip".into(), |n| n.to_string_lossy()))).to_string_lossy().to_string()
    };
    // the watchdog: a clip being encoded that accepts no frame for WATCHDOG_S stops the run (it never hangs silently)
    let watch = std::sync::Arc::new(Watch::default());
    {
        let w = watch.clone();
        let parts: Vec<String> = jobs.iter().flat_map(|j| [tmp(j, "mp4"), tmp(j, "wav"), tmp(j, "mux")]).collect();
        let _ = std::thread::Builder::new().name("clip watchdog".into()).spawn(move || w.run(parts));
    }
    let mut active: Option<Active> = None;
    let mut done: Vec<Encoded> = Vec::new();
    let mut next = 0usize;
    let first_draw = jobs.first().map_or(i32::MAX, |j| j.from - WARM);
    let last_clip = jobs.iter().map(|j| j.to).max().unwrap_or(last);
    let t_start = Instant::now();
    let mut err: Option<String> = None;
    let mut desync: Option<(i32, String)> = None;
    let mut ended_at = None;
    loop {
        crate::hang::beat();
        verify.begin();
        let f = e.frames;
        // ticks nobody sees (before the first clip, after the last) are simulated and not drawn
        let coming = unsafe { crate::r_in() }.frame + 1;
        crate::play_net::set_quiet(coming < first_draw || coming > last_clip);
        crate::slp_play::replay_frame();
        let alive = e.tick();
        let fr = unsafe { crate::r_in() }.frame;
        if let (true, Some(w)) = (alive, hash_out.as_mut()) {
            use std::io::Write;
            let _ = w.write_all(crate::slp_play::csv_row(f as usize, &e.neutral_row()).as_bytes());
        }
        cam_log(fr);
        if alive && fr <= last {
            if let Some(d) = verify.check(fr) {
                desync = Some((fr, d));
                break;
            }
        }
        let frame = melee_engine::gxbridge::take_frame();
        let packed = melee_engine::gxbridge::shim().gx.packed.take();
        let pose = melee_engine::gxbridge::shim().gx.pose.take();
        // a clip starts at this tick: its audio starts before this tick's mix
        let starting = active.is_none() && jobs.get(next).is_some_and(|j| j.from == fr);
        let a_before = audio.capture.as_ref().map_or(0, Vec::len);
        audio.tick();
        let a_after = audio.capture.as_ref().map_or(0, Vec::len);
        // draw: from a little before the first clip to the end of the last (the presenter's path, no window)
        let mut render_us = 0;
        let mut drew = false;
        if fr >= first_draw && fr <= last_clip {
            if let Some(draws) = frame {
                let t = Instant::now();
                let aspect = melee_engine::view::aspect();
                r.set_target(scale, aspect);
                let widen = if melee_engine::view::renderer_widen() { melee_gx::interp::Widen::for_aspect(aspect) } else { None };
                r.fx_widen = widen.map_or(1.0, |w| w.factor);
                if let Some(pk) = packed {
                    r.set_packed(pk);
                }
                let state = &melee_engine::gxbridge::shim().gx.state;
                let cur = melee_gx::interp::Frame { draws, pose, packed: None };
                r.prepare(state, &cur.draws);
                r.pin(&cur.draws);
                solver.plan(prev.as_ref(), &cur, widen.is_some());
                if widen.is_some() {
                    let sv = &mut solver;
                    let mut fill = |i: usize, out: &mut [u8]| sv.patch(&cur, i, out, widen, false);
                    r.draw_prepared(state, &cur.draws, Some(&mut fill));
                } else {
                    r.draw_prepared(state, &cur.draws, None);
                }
                r.blit_to(&out_view, out_fmt, size.0, size.1);
                if let Some(old) = prev.replace(cur) {
                    r.forget(&old.draws);
                }
                render_us = t.elapsed().as_micros() as u32;
                drew = true;
            }
        }
        if let Some(g) = r.gpu_fault() {
            err = Some(format!("GPU error: {g}"));
            break;
        }
        if starting {
            let j = &jobs[next];
            let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb0"].iter().map(|s| s.to_string()).collect();
            a.extend(["-video_size".into(), format!("{}x{}", size.0, size.1), "-framerate".into(), fps.to_string(), "-i".into(), "-".into()]);
            a.extend(["-c:v", enc, "-preset", "p5", "-tune", "hq", "-rc", "vbr"].iter().map(|s| s.to_string()));
            match &bitrate {
                Some(b) => a.extend(["-b:v".into(), b.clone()]),
                None => a.extend(["-cq", "19", "-b:v", "0"].iter().map(|s| s.to_string())),
            }
            a.extend(["-an".into(), "-f".into(), "mp4".into(), tmp(j, "mp4")]);
            watch.start(next as u32 + 1);
            let mut c = match Command::new(&ff).args(&a).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn() {
                Ok(c) => c,
                Err(er) => {
                    err = Some(format!("ffmpeg: {er}"));
                    break;
                }
            };
            let stdin = c.stdin.take().expect("ffmpeg stdin");
            let mut se = c.stderr.take().expect("ffmpeg stderr");
            let rd = std::thread::spawn(move || {
                let mut s = String::new();
                let _ = se.read_to_string(&mut s);
                s
            });
            log(&format!("encoding {} ({}x{} from EFB {}x{}) with {enc}", j.note, size.0, size.1, r.width, r.height));
            watch.pid.store(c.id(), std::sync::atomic::Ordering::Relaxed);
            active = Some(Active { job: next, child: c, stderr: rd, dump: crate::frame_dump::Dump::pipe(Box::new(stdin), size.0, size.1), a0: a_before, t0: Instant::now(), frames: 0 });
            next += 1;
        }
        if let Some(act) = active.as_mut() {
            if !drew && act.frames == 0 && alive {
                err = Some(format!("no picture at the clip's first frame {fr}"));
                break;
            }
            // a tick with no new GX frame shows the previous picture again (the output texture still holds it)
            if let Err(er) = act.dump.capture_src(&r, Some((&out_tex, size.0, size.1)), render_us, act.frames) {
                err = Some(format!("capture: {er}"));
                break;
            }
            act.frames += 1;
            watch.progress(act.frames);
            if fr >= jobs[act.job].to {
                // the watchdog stays armed until ffmpeg has the tail and has finished: a stall there is a stall too
                let mut act = active.take().unwrap();
                let fin = act.dump.finish_r(Some(&r));
                let stages = act.dump.stages.clone();
                drop(act.dump);
                let st = act.child.wait();
                let se = act.stderr.join().unwrap_or_default();
                watch.stop();
                if let Err(er) = fin {
                    err = Some(format!("frame pipe: {er}"));
                    break;
                }
                match st {
                    Ok(s) if s.success() => {}
                    Ok(s) => {
                        err = Some(format!("ffmpeg ({enc}) exited with {s}: {}", se.trim()));
                        break;
                    }
                    Err(er) => {
                        err = Some(format!("ffmpeg: {er}"));
                        break;
                    }
                }
                done.push(Encoded { job: act.job, frames: act.frames, a0: act.a0, a1: a_after, secs: act.t0.elapsed().as_secs_f64(), stages });
                println!("{} of {} clips encoded ({}){}", done.len(), jobs.len(), jobs[act.job].note, if done.len() == jobs.len() && !verified { "; checking the rest of the game" } else { "" });
                if verified && done.len() == jobs.len() {
                    break; // the scan checked the whole game already
                }
            }
        }
        if !alive {
            ended_at = Some(fr);
            break;
        }
        if fr >= last.max(last_clip) {
            break;
        }
    }
    let t_all = t_start.elapsed().as_secs_f64();
    if let Some(w) = hash_out.as_mut() {
        use std::io::Write;
        let _ = w.flush();
    }
    // whatever went wrong, nothing half-made stays behind
    let cleanup = |jobs: &[Job]| {
        for j in jobs {
            let _ = std::fs::remove_file(tmp(j, "mp4"));
            let _ = std::fs::remove_file(tmp(j, "wav"));
            let _ = std::fs::remove_file(tmp(j, "mux"));
        }
    };
    if let Some(mut act) = active.take() {
        // stopped mid-clip (an error, a GPU fault, a desync): the clip is dropped, so the encoder goes first (its
        // pipe breaks, the writers stop), no wait on a GPU that may be lost; the watchdog stays armed meanwhile
        watch.progress(act.frames);
        let _ = act.child.kill();
        let _ = act.dump.finish_r(None);
        drop(act.dump);
        let _ = act.child.wait();
        let _ = act.stderr.join();
    }
    watch.stop();
    if let Some((fr, what)) = desync {
        cleanup(&jobs);
        println!("replay desynced at frame {fr} ({what}); no clip written (verified {} fighter-frames before it)", verify.compared);
        return ExitCode::from(EXIT_DESYNC);
    }
    if watch.fired.load(std::sync::atomic::Ordering::Relaxed) {
        // the watchdog stopped the encoder: exit as a stall (5), whichever thread gets here first
        cleanup(&jobs);
        std::process::exit(EXIT_STALL);
    }
    if let Some(er) = err {
        cleanup(&jobs);
        return fail(er);
    }
    if let Some(fr) = ended_at.filter(|&f| f < last) {
        // the engine's match ended before the recording did: the playback is not the recorded game
        cleanup(&jobs);
        println!("replay desynced at frame {fr} (the match ended {} frames before the recording); no clip written", last - fr);
        return ExitCode::from(EXIT_DESYNC);
    }
    if done.len() < jobs.len() {
        cleanup(&jobs);
        return fail(format!("the match was over at frame {ended_at:?}, before the clip's last"));
    }
    if verified {
        log(&format!("played -123..{last_clip} exactly ({} fighter-frames checked; the scan verified the whole game) in {t_all:.1} s", verify.compared));
    } else {
        log(&format!("the whole replay played back exactly (-123..{last}, {} fighter-frames checked) in {t_all:.1} s", verify.compared));
    }
    // the director camera's framing check per clip (every fighter in view, the eye in front of the stage)
    for j in &jobs {
        if let Some(sm) = crate::director::summary(j.from, j.to) {
            println!("{sm}");
        }
    }
    // mux each clip with its audio (s16 stereo, 32 kHz -> AAC 48 kHz)
    let cap = audio.capture.take().unwrap_or_default();
    for d in &done {
        let j = &jobs[d.job];
        let (s0, s1) = (d.a0 & !1, d.a1.min(cap.len()) & !1);
        let mut mux: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].iter().map(|s| s.to_string()).collect();
        mux.extend(["-f".into(), "mp4".into(), "-i".into(), tmp(j, "mp4")]);
        if s1 > s0 {
            if let Err(er) = crate::write_wav(&tmp(j, "wav"), &cap[s0..s1]) {
                cleanup(&jobs);
                return fail(format!("{}: {er}", tmp(j, "wav")));
            }
            mux.extend(["-f".into(), "wav".into(), "-i".into(), tmp(j, "wav")]);
            // MELEE_CLIP_RMS: the clip's audio level per quarter second (numbers only, for checks)
            if std::env::var_os("MELEE_CLIP_RMS").is_some() {
                for (k, w) in cap[s0..s1].chunks(16000).enumerate() {
                    let rms = (w.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / w.len().max(1) as f64).sqrt();
                    println!("RMS clip {} t {:.2} {:.1}", j.from, k as f64 * 0.25, rms);
                }
            }
            if let Music::File(f) = &music {
                // the owner's track: looped, cut at the clip's end, at -10 dB under the game's sound
                mux.extend(["-stream_loop".into(), "-1".into(), "-i".into(), f.to_string_lossy().to_string()]);
                mux.extend(["-filter_complex".into(), "[2:a]aresample=48000,aformat=channel_layouts=stereo,volume=0.32[bed];[1:a]aresample=48000[fx];[fx][bed]amix=inputs=2:duration=first:normalize=0[a]".into(), "-map".into(), "0:v:0".into(), "-map".into(), "[a]".into()]);
            } else {
                mux.extend(["-map".into(), "0:v:0".into(), "-map".into(), "1:a:0".into()]);
            }
            mux.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into(), "-ar".into(), "48000".into()]);
        } else {
            log("WARNING: no audio was captured for the clip; it is silent");
        }
        mux.extend(["-c:v".into(), "copy".into(), "-movflags".into(), "+faststart".into(), "-f".into(), "mp4".into(), tmp(j, "mux")]);
        // the finished clip moves into the output folder in one rename (a player never sees it half-written)
        let res = ffmpeg_run(&ff, &mux).and_then(|()| {
            let _ = std::fs::remove_file(&j.out);
            std::fs::rename(tmp(j, "mux"), &j.out).map_err(|e| format!("{} -> {}: {e}", tmp(j, "mux"), j.out))
        });
        let _ = std::fs::remove_file(tmp(j, "mp4"));
        let _ = std::fs::remove_file(tmp(j, "wav"));
        if let Err(er) = res {
            cleanup(&jobs);
            return fail(format!("mux: {er}"));
        }
        let mb = std::fs::metadata(&j.out).map_or(0.0, |m| m.len() as f64 / 1e6);
        log(&format!("stages: {}", d.stages));
        println!(
            "clip: {} | {} frames, {:.2} s, encode {:.1} fps, {mb:.2} MB, {}x{} {enc}{} -> {}",
            j.note,
            d.frames,
            d.frames as f64 / fps as f64,
            if d.secs > 0.0 { d.frames as f64 / d.secs } else { 0.0 },
            size.0,
            size.1,
            if s1 > s0 { " + aac" } else { "" },
            j.out
        );
    }
    ExitCode::SUCCESS
}

// ---------------------------------------------------------------------------------------------------------------
// Batch: many games, two stages. Scan workers (`clip --scan`, one game per process: the engine is a process-wide
// singleton) pick and verify each game with no drawing and no GPU; a game whose whole replay played back exactly is
// queued for a render worker (`clip --auto --verified`), which plays it again up to its last clip and encodes. Renders
// re-simulate from frame -123 (undrawn, ~300+ ticks/s): resuming from a savestate taken by the scan would need the
// rollback snapshot to be written to disk and loaded into a fresh process, which it is not built for.

/// Concurrent render+NVENC workers by default (measured on the RTX 5070: see CLIPS-REPORT.md).
pub const DEFAULT_RENDER_JOBS: usize = 4;
/// RAM one scan worker needs (MB, measured with headroom).
const SCAN_MB: u64 = 900;

/// Physical cores and free RAM (MB), from WMI (Windows); None when unknown.
fn machine() -> (Option<usize>, Option<u64>) {
    #[cfg(windows)]
    {
        let q = "(Get-CimInstance Win32_Processor | Measure-Object NumberOfCores -Sum).Sum; (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory";
        if let Ok(o) = Command::new("powershell").args(["-NoProfile", "-Command", q]).stdin(Stdio::null()).stderr(Stdio::null()).output() {
            let t = String::from_utf8_lossy(&o.stdout).to_string();
            let mut l = t.lines().map(str::trim).filter(|l| !l.is_empty());
            let cores = l.next().and_then(|v| v.parse::<usize>().ok());
            let free = l.next().and_then(|v| v.parse::<u64>().ok()).map(|kb| kb / 1024);
            return (cores, free);
        }
    }
    (None, None)
}

/// The owner is in a game (scratch/owner-play.sh holds the light-run lock as "owner-play"): start nothing new.
fn owner_playing() -> bool {
    std::env::var_os("MELEE_OWNER_PLAY_LOCK").filter(|v| !v.is_empty()).is_some_and(|p| std::fs::read_to_string(p).is_ok_and(|t| t.trim() == "owner-play"))
}

struct Worker {
    game: usize,
    child: std::process::Child,
    lines: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    fps: std::sync::Arc<std::sync::Mutex<f64>>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

/// The `raw` element's events (to its declared length; a file still being written runs to the end).
fn raw_events(d: &[u8]) -> Option<&[u8]> {
    const KEY: &[u8] = b"U\x03raw[$U#l";
    let at = d.windows(KEY.len()).position(|w| w == KEY)? + KEY.len();
    let declared = u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize;
    let start = at + 4;
    let end = if declared == 0 { d.len() } else { (start + declared).min(d.len()) };
    d.get(start..end)
}

/// A game's identity: Event Payloads plus the whole Game Start event (players, characters, stage, seed).
fn game_key(raw: &[u8]) -> Option<&[u8]> {
    if raw.first() != Some(&0x35) {
        return None;
    }
    let psize = *raw.get(1)? as usize;
    let table = raw.get(2..1 + psize)?;
    let gs = table.chunks_exact(3).find(|e| e[0] == 0x36).map(|e| u16::from_be_bytes([e[1], e[2]]) as usize)?;
    let gs_at = 1 + psize;
    if raw.get(gs_at) != Some(&0x36) {
        return None;
    }
    raw.get(..gs_at + 1 + gs)
}

/// Slippi sometimes saves one game twice: a full copy and an early-cut one whose events are a prefix of
/// the full copy's. For each file, the index of the copy kept in its place (the longest), or None.
/// `load` gives a file's bytes; every file is read once for its key, and only files that share a key again.
#[cfg_attr(not(test), allow(dead_code))]
fn duplicates(n: usize, load: &dyn Fn(usize) -> Option<Vec<u8>>) -> Vec<Option<usize>> {
    let keys: Vec<Option<(Vec<u8>, usize)>> = (0..n).map(|i| load(i).and_then(|d| head(&d)).map(|h| (h.key, h.len))).collect();
    dup_groups(&keys, load)
}

/// What the batch reads of every file before anything runs: its game key, its events' length, a CPU in it.
struct Head {
    key: Vec<u8>,
    len: usize,
    cpu: bool,
}

fn head(d: &[u8]) -> Option<Head> {
    let raw = raw_events(d)?;
    let key = game_key(raw)?;
    Some(Head { key: key.to_vec(), len: raw.len(), cpu: cpu_game(key) })
}

/// Game Start's player types (Game Info Block +0x60 + 0x24 * slot + 1: 0 human, 1 CPU, 2 demo, 3 empty):
/// any CPU port makes it a CPU game. `key` is [`game_key`]'s slice (Event Payloads, then Game Start).
fn cpu_game(key: &[u8]) -> bool {
    let Some(&psize) = key.get(1) else { return false };
    let info = 1 + psize as usize + 5;
    (0..4).any(|i| key.get(info + 0x60 + 0x24 * i + 1) == Some(&1))
}

/// A whole replay file is a CPU game (the single-clip check; read from Game Start alone).
fn cpu_file(d: &[u8]) -> bool {
    raw_events(d).and_then(game_key).is_some_and(cpu_game)
}

fn dup_groups(keys: &[Option<(Vec<u8>, usize)>], load: &dyn Fn(usize) -> Option<Vec<u8>>) -> Vec<Option<usize>> {
    let n = keys.len();
    let mut out = vec![None; n];
    let mut seen = vec![false; n];
    for i in 0..n {
        let Some((k, _)) = &keys[i] else { continue };
        if seen[i] {
            continue;
        }
        let group: Vec<usize> = (i..n).filter(|&j| keys[j].as_ref().is_some_and(|(kj, _)| kj == k)).collect();
        for &j in &group {
            seen[j] = true;
        }
        if group.len() < 2 {
            continue;
        }
        // longest first (ties: the first file); each shorter copy is a duplicate of the longest one it prefixes
        let mut order = group.clone();
        order.sort_by_key(|&j| (std::cmp::Reverse(keys[j].as_ref().map_or(0, |x| x.1)), j));
        let raws: Vec<Option<Vec<u8>>> = order.iter().map(|&j| load(j).and_then(|d| raw_events(&d).map(<[u8]>::to_vec))).collect();
        for (a, &ja) in order.iter().enumerate() {
            let Some(ra) = &raws[a] else { continue };
            if let Some(b) = (0..a).find(|&b| out[order[b]].is_none() && raws[b].as_ref().is_some_and(|rb| rb.starts_with(ra))) {
                out[ja] = Some(order[b]);
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
enum Music {
    On,
    Off,
    File(std::path::PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
enum Game {
    Cpu,
    Duplicate(usize),
    Waiting,
    Scanning,
    Nothing(String),
    Desync(String),
    Queued(usize),
    Rendering(usize),
    Done(usize),
    Failed(String),
}

fn spawn_worker(exe: &std::path::Path, args: &[String], game: usize, log_path: std::path::PathBuf) -> Result<Worker, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_4000 | 0x0800_0000); // BELOW_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let fps = std::sync::Arc::new(std::sync::Mutex::new(0.0f64));
    let (so, se) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let l2 = lines.clone();
    let t1 = std::thread::spawn(move || {
        use std::io::BufRead;
        for l in std::io::BufReader::new(so).lines().map_while(Result::ok) {
            l2.lock().unwrap().push(l);
        }
    });
    let f2 = fps.clone();
    let t2 = std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        let mut log = std::fs::File::create(&log_path).ok().map(std::io::BufWriter::new);
        for l in std::io::BufReader::new(se).lines().map_while(Result::ok) {
            // "play: frame dump: 120 captured: last 60 at 211.9/s; ..."
            if let Some(v) = l.split(" last 60 at ").nth(1).and_then(|r| r.split('/').next()).and_then(|v| v.parse::<f64>().ok()) {
                *f2.lock().unwrap() = v;
            }
            if let Some(w) = log.as_mut() {
                let _ = writeln!(w, "{l}");
            }
        }
    });
    Ok(Worker { game, child, lines, fps, threads: vec![t1, t2] })
}

/// `melee clip --batch --out DIR --replay FILE|FOLDER [--replay ..] [--scan-jobs N] [--render-jobs K] [clip options]`.
pub fn batch(args: &[String]) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let Some(out) = get("--out") else {
        eprintln!("usage: melee clip --batch --out DIR --replay FILE|FOLDER [--replay ..] [--scan-jobs N] [--render-jobs K] [--iso ..] [--max N] [--min-score S] [--size WxH] [--codec ..]");
        return ExitCode::from(2);
    };
    // the games: each --replay, a folder's .slp / .slpz files
    let mut games: Vec<std::path::PathBuf> = Vec::new();
    for (i, a) in args.iter().enumerate() {
        if a != "--replay" {
            continue;
        }
        let Some(p) = args.get(i + 1).map(std::path::PathBuf::from) else { continue };
        if p.is_dir() {
            let mut v: Vec<_> = std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()).filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("slp") || e.eq_ignore_ascii_case("slpz"))).collect();
            v.sort();
            games.extend(v);
        } else {
            games.push(p);
        }
    }
    if games.is_empty() {
        eprintln!("clip: batch: no .slp files given");
        return ExitCode::from(2);
    }
    let Ok(exe) = std::env::current_exe() else { return ExitCode::FAILURE };
    // what every worker gets
    let mut pass: Vec<String> = Vec::new();
    for k in ["--iso", "--size", "--scale", "--fps", "--codec", "--bitrate", "--msaa", "--max", "--min-score", "--music", "--throw-followups"] {
        if let Some(v) = get(k) {
            pass.extend([k.to_string(), v]);
        }
    }
    for k in ["--include-cpu", "--hide-names", "--hide-hud"] {
        if args.iter().any(|a| a == k) {
            pass.push(k.into());
        }
    }
    let (cores, free_mb) = machine();
    let by_ram = free_mb.map_or(8, |m| (m.saturating_sub(4096) / SCAN_MB).max(1) as usize);
    let n_scan = get("--scan-jobs").and_then(|v| v.parse::<usize>().ok()).unwrap_or_else(|| cores.unwrap_or(4).saturating_sub(2).max(1).min(by_ram)).max(1);
    let k_render = get("--render-jobs").and_then(|v| v.parse::<usize>().ok()).unwrap_or(DEFAULT_RENDER_JOBS).max(1);
    // the director camera (director.rs): every game gets its own auto script (a hand-written script is one game's)
    for k in ["--camera", "--director-rules"] {
        if let Some(v) = get(k) {
            pass.extend([k.to_string(), v]);
        }
    }
    let logs = std::path::Path::new(&out).join(".partial").join("logs");
    let _ = std::fs::create_dir_all(&logs);
    eprintln!("clip: batch: {} games; {n_scan} scan workers ({} cores, {} MB free), {k_render} render workers; low priority", games.len(), cores.map_or("?".into(), |c| c.to_string()), free_mb.map_or("?".into(), |m| m.to_string()));
    let stems = unique_stems(&games);
    let name_of = |i: usize| stems[i].clone();
    let mut state = vec![Game::Waiting; games.len()];
    let include_cpu = args.iter().any(|a| a == "--include-cpu");
    // the same game saved twice: keep the longest copy only
    // CPU games first (Game Start alone, before any scan): skipped unless --include-cpu
    let heads: Vec<Option<Head>> = games.iter().map(|g| melee_data::slp::read_replay(g).ok().and_then(|d| head(&d))).collect();
    let mut n_cpu = 0usize;
    if !include_cpu {
        for (i, h) in heads.iter().enumerate() {
            if h.as_ref().is_some_and(|h| h.cpu) {
                state[i] = Game::Cpu;
                n_cpu += 1;
            }
        }
        if n_cpu > 0 {
            eprintln!("clip: batch: {n_cpu} CPU games: skipped (--include-cpu keeps them)");
        }
    }
    let keys: Vec<Option<(Vec<u8>, usize)>> = heads.iter().zip(&state).map(|(h, st)| h.as_ref().filter(|_| *st != Game::Cpu).map(|h| (h.key.clone(), h.len))).collect();
    drop(heads);
    let dups = dup_groups(&keys, &|i| melee_data::slp::read_replay(&games[i]).ok());
    for (i, d) in dups.iter().enumerate() {
        if let Some(j) = d {
            state[i] = Game::Duplicate(*j);
        }
    }
    let n_dups = dups.iter().flatten().count();
    if n_dups > 0 {
        eprintln!("clip: batch: {n_dups} duplicate files (the same game saved twice): skipped");
    }
    let mut scans: Vec<Worker> = Vec::new();
    let mut renders: Vec<Worker> = Vec::new();
    let (mut found, mut rendered) = (0usize, 0usize);
    let t0 = Instant::now();
    let mut last_line = Instant::now() - std::time::Duration::from_secs(10);
    let mut paused_said = false;
    loop {
        // finished workers
        for w in std::mem::take(&mut scans) {
            let mut w = w;
            match w.child.try_wait() {
                Ok(None) => scans.push(w),
                st => {
                    for t in w.threads.drain(..) {
                        let _ = t.join();
                    }
                    let lines = w.lines.lock().unwrap().clone();
                    let last = lines.iter().rev().find(|l| !l.starts_with("SCAN clip")).cloned().unwrap_or_default();
                    let code = st.ok().flatten().and_then(|s| s.code()).unwrap_or(-1);
                    state[w.game] = match code {
                        0 => {
                            let n = lines.iter().filter(|l| l.starts_with("SCAN clip")).count();
                            found += n;
                            Game::Queued(n)
                        }
                        3 => Game::Nothing(last),
                        6 => Game::Cpu,
                        4 => Game::Desync(last),
                        c => Game::Failed(format!("scan exit {c}: {last}")),
                    };
                }
            }
        }
        for w in std::mem::take(&mut renders) {
            let mut w = w;
            match w.child.try_wait() {
                Ok(None) => renders.push(w),
                st => {
                    for t in w.threads.drain(..) {
                        let _ = t.join();
                    }
                    let lines = w.lines.lock().unwrap().clone();
                    let code = st.ok().flatten().and_then(|s| s.code()).unwrap_or(-1);
                    let n = match &state[w.game] {
                        Game::Rendering(n) => *n,
                        _ => 0,
                    };
                    state[w.game] = match code {
                        0 => Game::Done(n),
                        c => Game::Failed(format!("render exit {c}: {}", lines.last().cloned().unwrap_or_default())),
                    };
                }
            }
        }
        // clips encoded so far: the workers' "k of M clips encoded" lines
        let live: usize = renders.iter().map(|w| w.lines.lock().unwrap().iter().filter(|l| l.contains(" clips encoded")).count()).sum();
        let finished: usize = state.iter().map(|g| if let Game::Done(n) = g { *n } else { 0 }).sum();
        rendered = rendered.max(finished + live);
        // new work, unless the owner is in a game
        let paused = owner_playing();
        if paused && !paused_said {
            eprintln!("\nclip: batch: the owner is playing: nothing new starts until the game closes");
        }
        paused_said = paused;
        if !paused {
            while renders.len() < k_render {
                let Some(g) = state.iter().position(|s| matches!(s, Game::Queued(_))) else { break };
                let Game::Queued(n) = state[g] else { break };
                let mut a = vec!["clip".to_string(), "--auto".into(), "--verified".into(), "--replay".into(), games[g].to_string_lossy().to_string(), "--name".into(), name_of(g), "--out".into(), out.clone()];
                a.extend(pass.iter().cloned());
                match spawn_worker(&exe, &a, g, logs.join(format!("{}.render.log", name_of(g)))) {
                    Ok(w) => {
                        state[g] = Game::Rendering(n);
                        renders.push(w);
                    }
                    Err(e) => state[g] = Game::Failed(e),
                }
            }
            while scans.len() < n_scan {
                let Some(g) = state.iter().position(|s| *s == Game::Waiting) else { break };
                let mut a = vec!["clip".to_string(), "--scan".into(), "--replay".into(), games[g].to_string_lossy().to_string(), "--name".into(), name_of(g), "--out".into(), out.clone()];
                a.extend(pass.iter().cloned());
                match spawn_worker(&exe, &a, g, logs.join(format!("{}.scan.log", name_of(g)))) {
                    Ok(w) => {
                        state[g] = Game::Scanning;
                        scans.push(w);
                    }
                    Err(e) => state[g] = Game::Failed(e),
                }
            }
        }
        let scanned = state.iter().filter(|s| !matches!(s, Game::Waiting | Game::Scanning)).count();
        let total_clips: usize = state.iter().map(|g| match g { Game::Queued(n) | Game::Rendering(n) | Game::Done(n) => *n, _ => 0 }).sum();
        let busy = !scans.is_empty() || !renders.is_empty() || state.iter().any(|s| matches!(s, Game::Waiting | Game::Queued(_)));
        if last_line.elapsed().as_secs_f64() >= 2.0 || !busy {
            let fps: f64 = renders.iter().map(|w| *w.fps.lock().unwrap()).sum();
            eprint!("\rgames scanned {scanned}/{}, clips found {found}, clips rendered {rendered}/{total_clips}, {fps:.0} fps, {:.0} s   ", games.len(), t0.elapsed().as_secs_f64());
            last_line = Instant::now();
        }
        if !busy {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    eprintln!();
    let secs = t0.elapsed().as_secs_f64();
    let count = |f: &dyn Fn(&Game) -> bool| state.iter().filter(|g| f(g)).count();
    println!("batch: {} games in {:.0} s ({:.1} games/min): clips made {rendered}, games with clips {}, nothing clip-worthy {}, desynced {}, failed {}, duplicates skipped: {n_dups}, CPU games skipped: {n_cpu}", games.len(), secs, games.len() as f64 / secs * 60.0, count(&|g| matches!(g, Game::Done(_))), count(&|g| matches!(g, Game::Nothing(_))), count(&|g| matches!(g, Game::Desync(_))), count(&|g| matches!(g, Game::Failed(_))));
    for (i, st) in state.iter().enumerate() {
        let g = i;
        match st {
            Game::Done(n) => println!("  {}: {n} clips", name_of(g)),
            Game::Nothing(l) | Game::Desync(l) => println!("  {}: {l}", name_of(g)),
            Game::Failed(l) => println!("  {}: FAILED: {l}", name_of(g)),
            Game::Cpu => println!("  {}: skip: CPU game", name_of(g)),
            Game::Duplicate(j) => println!("  {}: duplicate of {}", name_of(g), games[*j].file_name().map_or(String::new(), |f| f.to_string_lossy().to_string())),
            _ => {}
        }
    }
    ExitCode::from(batch_exit(&state, rendered))
}

/// The batch's exit code: 1 when a game failed, 0 when clips were made, 4 when the games played only desynced
/// (none came out nothing-clip-worthy), else 3 (nothing clip-worthy).
fn batch_exit(state: &[Game], rendered: usize) -> u8 {
    if state.iter().any(|g| matches!(g, Game::Failed(_))) {
        1
    } else if rendered == 0 && state.iter().any(|g| matches!(g, Game::Desync(_))) && !state.iter().any(|g| matches!(g, Game::Nothing(_))) {
        EXIT_DESYNC
    } else if rendered == 0 {
        EXIT_NOTHING
    } else {
        0
    }
}

/// Each game's name in the batch's logs and clip names: its file stem, or where two games share one (the same
/// name in two folders, foo.slp next to foo.slpz), the stem plus its folder, its extension, then its index.
fn unique_stems(games: &[std::path::PathBuf]) -> Vec<String> {
    let stem = |g: &std::path::PathBuf| g.file_stem().map_or("game".into(), |s| s.to_string_lossy().to_string());
    let count = |names: &[String], n: &String| names.iter().filter(|m| m.eq_ignore_ascii_case(n)).count();
    let plain: Vec<String> = games.iter().map(stem).collect();
    let mut out: Vec<String> = games
        .iter()
        .zip(&plain)
        .map(|(g, n)| {
            if count(&plain, n) < 2 {
                return n.clone();
            }
            let dir = g.parent().and_then(|d| d.file_name()).map_or(String::new(), |d| format!("_{}", d.to_string_lossy()));
            let ext = g.extension().filter(|e| !e.eq_ignore_ascii_case("slp")).map_or(String::new(), |e| format!("_{}", e.to_string_lossy()));
            format!("{n}{dir}{ext}")
        })
        .collect();
    let snapshot = out.clone();
    for (i, n) in out.iter_mut().enumerate() {
        if count(&snapshot, n) > 1 {
            *n = format!("{n}_{}", i + 1);
        }
    }
    out
}

/// The picker's checks on hand-built conversions (`melee clip --selftest`, and `cargo test`): which clear the bar.
pub fn selftest() -> Result<(), String> {
    macro_rules! ck {
        ($c:expr) => { if !$c { return Err(format!("check failed: {}", stringify!($c))); } };
        ($c:expr, $($m:tt)*) => { if !$c { return Err(format!("check failed: {}: {}", stringify!($c), format!($($m)*))); } };
    }
    macro_rules! ck_eq {
        ($a:expr, $b:expr) => { if $a != $b { return Err(format!("check failed: {} == {} ({:?} vs {:?})", stringify!($a), stringify!($b), $a, $b)); } };
    }

    fn conv(damage: f32, hits: u32, kill: bool, kill_pct: Option<f32>, start: i32) -> Conv {
        Conv { victim: 1, start, end: start + 60, damage, hits, kill, kill_pct, grab_damage: 0.0, opened_by_throw: false }
    }

    fn the_bar() -> Result<(), String> {
        let bar = 100.0;
        // over: a 40% conversion; a 3-hit conversion ending in a kill; a kill under 60%
        ck!(score(&conv(40.0, 1, false, None, 0)) >= bar);
        ck!(score(&conv(55.0, 6, false, None, 0)) >= bar);
        ck!(score(&conv(18.0, 3, true, Some(130.0), 0)) >= bar);
        ck!(score(&conv(12.0, 1, true, Some(45.0), 0)) >= bar);
        // under: a 25% three-hit string, a two-hit kill at 110%, a lone hit, a 1-hit kill at high percent
        ck!(score(&conv(25.0, 3, false, None, 0)) < bar);
        ck!(score(&conv(20.0, 2, true, Some(110.0), 0)) < bar);
        ck!(score(&conv(14.0, 1, false, None, 0)) < bar);
        ck!(score(&conv(17.0, 1, true, Some(140.0), 0)) < bar);
        ck!(score(&conv(26.0, 9, false, None, 0)) < bar);
        ck_eq!(kind(&conv(12.0, 1, true, Some(45.0), 0)), "early-kill");
        ck_eq!(kind(&conv(18.0, 3, true, Some(130.0), 0)), "kill-combo");
        ck_eq!(kind(&conv(55.0, 6, false, None, 0)), "combo");
        Ok(())
    }

    fn pick_best_without_overlap() -> Result<(), String> {
        let cs = vec![
            conv(45.0, 4, false, None, 1000),        // 114.5, overlaps the kill-combo below
            conv(30.0, 4, true, Some(120.0), 1100),  // 75 + 2 + 100 = 177
            conv(60.0, 7, false, None, 3000),        // 153.5
            conv(41.0, 2, false, None, 5000),        // 103.5
            conv(20.0, 2, false, None, 7000),        // 51: under the bar
        ];
        let (chosen, best) = pick(cs.clone(), 100.0, 3, 120, 90);
        let starts: Vec<i32> = chosen.iter().map(|m| m.start).collect();
        ck_eq!(starts, vec![1100, 3000, 5000]);
        ck_eq!(best.as_ref().map(|m| m.start), Some(1100));
        let (one, _) = pick(cs.clone(), 100.0, 1, 120, 90);
        ck_eq!(one.len(), 1);
        // nothing over the bar: no clip, the best still named
        let (none, best) = pick(vec![conv(20.0, 2, false, None, 0), conv(14.0, 1, false, None, 500)], 100.0, 3, 120, 90);
        ck!(none.is_empty());
        ck_eq!(best.as_ref().map(|m| m.kind), Some("combo"));
        // --min-score lowers the bar
        let (low, _) = pick(vec![conv(20.0, 2, false, None, 0)], 50.0, 3, 120, 90);
        ck_eq!(low.len(), 1);
        Ok(())
    }

    fn conversions_from_rows() -> Result<(), String> {
        use melee_data::slp::{Post, Slp};
        let row = |frame: i32, action: u16, percent: f32, stocks: u8| Post { frame, port: 1, follower: false, char_id: 0, action, x: 0.0, y: 0.0, facing: 1.0, percent, shield: 60.0, last_attack: 0, combo: 0, last_hit_by: 0, stocks, state_frame: None, flags: None, misc_as: None, airborne: None, jumps: None, hitlag: None };
        let mut post = Vec::new();
        let mut pct = 0.0;
        for f in -123..600 {
            // three hits at 100, 120, 140 (12% each), hitstun between; free from 160; a kill at 400 (one hit at 390)
            let (mut act, mut stocks) = (0x0E, 4); // Wait
            if [100, 120, 140, 390].contains(&f) {
                pct += 12.0;
            }
            if (100..160).contains(&f) || (390..400).contains(&f) {
                act = 0x4B;
            }
            if f >= 400 {
                stocks = 3;
                act = 0x0E;
                if f == 400 {
                    pct = 0.0;
                }
            }
            post.push(row(f, act, pct, stocks));
        }
        let file = Slp { version: [3, 18, 0, 0], info: None, seed: 0, dashback: [0; 4], shield_drop: [0; 4], pal: false, frozen_ps: false, minor_scene: 0, major_scene: 0, gecko: Vec::new(), sizes: Vec::new(), first_frame: -123, last_frame: 599, post, truncated: false, match_id: None };
        let cs = conversions(&file);
        ck_eq!(cs.len(), 2usize);
        ck_eq!((cs[0].start, cs[0].end, cs[0].hits, cs[0].kill), (100, 140, 3, false));
        ck!((cs[0].damage - 36.0).abs() < 1e-3);
        ck!(cs[1].kill && cs[1].hits == 1 && cs[1].kill_pct == Some(48.0));
        ck_eq!(moment(cs[1].clone()).kind, "early-kill");
        Ok(())
    }
    fn grabs_are_not_combos() -> Result<(), String> {
        use melee_data::slp::{Post, Slp};
        use melee_types as t;
        let row = |frame: i32, action: i32, percent: f32| Post { frame, port: 1, follower: false, char_id: 0, action: action as u16, x: 0.0, y: 0.0, facing: 1.0, percent, shield: 60.0, last_attack: 0, combo: 0, last_hit_by: 0, stocks: 4, state_frame: None, flags: None, misc_as: None, airborne: None, jumps: None, hitlag: None };
        // grabbed at 100, five pummels (3% each, 110..150), a forward throw (8% at 170), then `hits` aerial hits (10%
        // each, every 15 frames from 185) in DamageAir1 hitstun, then free
        let game = |hits: i32| {
            let mut post = Vec::new();
            let mut pct = 0.0;
            for f in -123..700 {
                let mut act = 0x0E; // Wait
                if (100..160).contains(&f) {
                    act = if (110..=150).contains(&f) && f % 10 == 0 { t::ftCo_MS_CaptureDamageHi } else { t::ftCo_MS_CaptureWaitHi };
                    if (110..=150).contains(&f) && f % 10 == 0 {
                        pct += 3.0;
                    }
                }
                if (160..=170).contains(&f) {
                    act = t::ftCo_MS_ThrownF;
                    if f == 170 {
                        pct += 8.0;
                    }
                }
                if (171..185 + 15 * hits).contains(&f) {
                    act = if f <= 184 { t::ftCo_MS_DamageFlyN } else { t::ftCo_MS_DamageAir1 };
                    if f >= 185 && (f - 185) % 15 == 0 {
                        pct += 10.0;
                    }
                }
                post.push(row(f, act, pct));
            }
            Slp { version: [3, 18, 0, 0], info: None, seed: 0, dashback: [0; 4], shield_drop: [0; 4], pal: false, frozen_ps: false, minor_scene: 0, major_scene: 0, gecko: Vec::new(), sizes: Vec::new(), first_frame: -123, last_frame: 699, post, truncated: false, match_id: None }
        };
        // grab + 5 pummels + throw: no combo (the first detector made it a 6-hit, 23% one)
        ck_eq!(conversions(&game(0)).len(), 0usize);
        let old = conversions_with(&game(0), Rules { strict: false, throw_followups: 0 });
        ck_eq!((old.len(), old[0].hits), (1usize, 6u32));
        // a throw then one aerial: under the two follow-ups, still no combo
        ck_eq!(conversions(&game(1)).len(), 0usize);
        // a throw then three aerials: a combo of 3 hits and their 30%, the grab's 23% kept apart
        let cs = conversions(&game(3));
        ck_eq!(cs.len(), 1usize);
        ck_eq!((cs[0].hits, cs[0].opened_by_throw, cs[0].start), (3u32, true, 100));
        ck!((cs[0].damage - 30.0).abs() < 1e-3 && (cs[0].grab_damage - 23.0).abs() < 1e-3);
        ck_eq!(moment(cs[0].clone()).kind, "combo");
        Ok(())
    }
    fn review_dec5() -> Result<(), String> {
        use melee_data::slp::{Post, Slp};
        use melee_types as t;
        let row = |frame: i32, action: i32, percent: f32, stocks: u8| Post { frame, port: 1, follower: false, char_id: 0, action: action as u16, x: 0.0, y: 0.0, facing: 1.0, percent, shield: 60.0, last_attack: 0, combo: 0, last_hit_by: 0, stocks, state_frame: None, flags: None, misc_as: None, airborne: None, jumps: None, hitlag: None };
        let slp = |post: Vec<Post>| Slp { version: [3, 18, 0, 0], info: None, seed: 0, dashback: [0; 4], shield_drop: [0; 4], pal: false, frozen_ps: false, minor_scene: 0, major_scene: 0, gecko: Vec::new(), sizes: Vec::new(), first_frame: -123, last_frame: 699, post, truncated: false, match_id: None };
        let mut fails: Vec<String> = Vec::new();
        let r: Result<(), String> = (|| {
        // (5) a 3-hit string into a star KO: ~70 frames of DeadUpStar before the stock goes; one killing conversion
        let mut post = Vec::new();
        let mut pct = 20.0;
        for f in -123..700 {
            let (mut act, mut stocks) = (0x0E, 4);
            if [100, 115, 130].contains(&f) {
                pct += 15.0;
            }
            if (100..131).contains(&f) {
                act = t::ftCo_MS_DamageFlyN;
            }
            if (131..200).contains(&f) {
                act = t::ftCo_MS_DeadUpStar;
            }
            if f >= 200 {
                stocks = 3;
                if f == 200 {
                    pct = 0.0;
                }
            }
            post.push(row(f, act, pct, stocks));
        }
        let cs = conversions(&slp(post));
        ck_eq!(cs.len(), 1usize);
        ck_eq!((cs[0].hits, cs[0].kill, cs[0].start), (3u32, true, 100));
            Ok(())
        })();
        if let Err(e) = r {
            fails.push(e);
        }
        let r: Result<(), String> = (|| {
        // (6) hit out of Sing (DamageSongWait): a real hit, not a throw
        let mut post = Vec::new();
        let mut pct = 0.0;
        for f in -123..700 {
            let mut act = 0x0E;
            if (100..141).contains(&f) {
                act = t::ftCo_MS_DamageSongWait;
            }
            if [141, 156, 171].contains(&f) {
                pct += 12.0;
            }
            if (141..190).contains(&f) {
                act = t::ftCo_MS_DamageFlyN;
            }
            post.push(row(f, act, pct, 4));
        }
        let cs = conversions(&slp(post));
        ck_eq!(cs.len(), 1usize);
        ck_eq!((cs[0].hits, cs[0].opened_by_throw), (3u32, false));
            Ok(())
        })();
        if let Err(e) = r {
            fails.push(e);
        }
        let r: Result<(), String> = (|| {
        // (7) a self-destruct from neutral at 30%: no clip-worthy moment
        let post: Vec<Post> = (-123..700).map(|f| row(f, 0x0E, if f < 300 { 30.0 } else { 0.0 }, if f < 300 { 4 } else { 3 })).collect();
        let (picked, _) = pick(conversions(&slp(post)), 100.0, 3, 120, 90);
        ck!(picked.is_empty(), "an SD at 30% was picked: {picked:?}");
            Ok(())
        })();
        if let Err(e) = r {
            fails.push(e);
        }
        let r: Result<(), String> = (|| {
        // (9) a batch where every game desynced: exit 4 (EXIT_DESYNC), not 3
        ck_eq!(batch_exit(&[Game::Desync("d".into()), Game::Desync("d".into()), Game::Cpu], 0), EXIT_DESYNC);
        ck_eq!(batch_exit(&[Game::Desync("d".into()), Game::Nothing("n".into())], 0), EXIT_NOTHING);
        ck_eq!(batch_exit(&[Game::Done(2), Game::Desync("d".into())], 2), 0u8);
            Ok(())
        })();
        if let Err(e) = r {
            fails.push(e);
        }
        let r: Result<(), String> = (|| {
        // (3) the same stem in two folders, and foo.slp next to foo.slpz: distinct names
        let games: Vec<std::path::PathBuf> = ["a/day1/Game_1.slp", "a/day2/Game_1.slp", "b/foo.slp", "b/foo.slpz", "c/x.slp"].iter().map(std::path::PathBuf::from).collect();
        let st = unique_stems(&games);
        let mut u = st.clone();
        u.sort();
        u.dedup();
        ck_eq!(u.len(), 5usize);
        ck_eq!(st[4], "x".to_string());
            Ok(())
        })();
        if let Err(e) = r {
            fails.push(e);
        }
        if fails.is_empty() { Ok(()) } else { Err(format!("{} review checks failed: {}", fails.len(), fails.join(" | "))) }
    }
    fn duplicate_files() -> Result<(), String> {
        // a synthetic .slp: Event Payloads (0x36 -> 8 bytes, 0x38 -> 4 bytes), Game Start with a seed, `frames` posts
        fn file(seed: u8, frames: usize, cut: usize, finalised: bool) -> Vec<u8> {
            let mut raw = vec![0x35, 7, 0x36, 0x00, 0x08, 0x38, 0x00, 0x04];
            raw.extend([0x36, 3, 18, 0, 0, 2, 9, 31, seed]);
            for f in 0..frames {
                raw.extend([0x38, f as u8, (f >> 8) as u8, 7, 1]);
            }
            raw.truncate(raw.len() - cut);
            let mut d = b"{U\x03raw[$U#l".to_vec();
            d.extend((if finalised { raw.len() as u32 } else { 0 }).to_be_bytes());
            d.extend(raw);
            if finalised {
                d.extend(b"Umetadata{}}");
            }
            d
        }
        let files = [
            file(1, 300, 2, false), // game A, cut early mid-event (not finalised)
            file(1, 900, 0, true),  // game A in full
            file(2, 900, 0, true),  // game B: same players and stage, another seed
            file(1, 500, 0, false), // game A again, cut at 500
            file(3, 400, 0, true),  // game C, alone
            b"not a replay".to_vec(),
        ];
        let d = duplicates(files.len(), &|i| Some(files[i].clone()));
        ck_eq!(d, vec![Some(1usize), None, None, Some(1), None, None]);
        // the same start but different frames is two games, not a copy
        let mut other = file(1, 900, 0, true);
        let n = other.len();
        other[n - 20] ^= 0xFF;
        let two = [file(1, 900, 0, true), other];
        ck_eq!(duplicates(2, &|i| Some(two[i].clone())), vec![None::<usize>, None]);
        Ok(())
    }
    fn cpu_games() -> Result<(), String> {
        // Event Payloads (0x36 -> 5 + 312 bytes), then Game Start with the four slots' player types
        fn file(types: [u8; 4]) -> Vec<u8> {
            let gs = 5 + 312;
            let mut raw = vec![0x35, 4, 0x36, (gs >> 8) as u8, gs as u8];
            let mut ev = vec![0u8; 1 + gs];
            ev[0] = 0x36;
            ev[1..5].copy_from_slice(&[3, 18, 0, 0]);
            for (i, t) in types.iter().enumerate() {
                ev[5 + 0x60 + 0x24 * i + 1] = *t;
            }
            raw.extend(ev);
            let mut d = b"{U\x03raw[$U#l".to_vec();
            d.extend(0u32.to_be_bytes());
            d.extend(raw);
            d
        }
        ck!(cpu_file(&file([0, 1, 3, 3])), "human vs CPU is a CPU game");
        ck!(cpu_file(&file([1, 1, 3, 3])), "CPU vs CPU is a CPU game");
        ck!(cpu_file(&file([0, 0, 3, 1])), "a CPU on port 4");
        ck!(!cpu_file(&file([0, 0, 3, 3])), "human vs human is not");
        ck!(!cpu_file(&file([3, 0, 0, 3])), "humans on ports 2 and 3 are not");
        ck!(!cpu_file(b"not a replay"));
        Ok(())
    }
    the_bar()?;
    cpu_games()?;
    pick_best_without_overlap()?;
    conversions_from_rows()?;
    grabs_are_not_combos()?;
    review_dec5()?;
    duplicate_files()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn picker() {
        super::selftest().unwrap();
    }
}

/// `clip --pick-stats --replay DIR|FILE.. [--limit N]`: the picker's numbers over many replays (3.x, no CPU games),
/// the first detector against the strict one. Rows only: no engine, no video.
fn pick_stats(args: &[String]) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let limit: usize = get("--limit").and_then(|v| v.parse().ok()).unwrap_or(200);
    let n_follow: u32 = get("--throw-followups").and_then(|v| v.parse().ok()).unwrap_or(THROW_FOLLOWUPS);
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for (i, a) in args.iter().enumerate() {
        if a != "--replay" {
            continue;
        }
        let Some(p) = args.get(i + 1).map(std::path::PathBuf::from) else { continue };
        if p.is_dir() {
            let mut stack = vec![p];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let f = e.path();
                    if f.is_dir() {
                        stack.push(f);
                    } else if f.extension().is_some_and(|x| x.eq_ignore_ascii_case("slp")) {
                        files.push(f);
                    }
                }
            }
        } else {
            files.push(p);
        }
    }
    files.sort();
    let (pre, post) = (120, 90);
    let (mut games, mut cpu, mut old_v, mut skipped) = (0usize, 0usize, 0usize, 0usize);
    let (mut before, mut after, mut old_combos, mut old_grabby, mut games_before, mut games_after) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut kinds_before, mut kinds_after) = (std::collections::BTreeMap::new(), std::collections::BTreeMap::new());
    for f in &files {
        if games >= limit {
            break;
        }
        let Ok(d) = melee_data::slp::read_replay(f) else { skipped += 1; continue };
        if cpu_file(&d) {
            cpu += 1;
            continue;
        }
        let Ok(file) = melee_data::slp::parse(&d, true) else { skipped += 1; continue };
        if file.version[0] < 3 {
            old_v += 1;
            continue;
        }
        games += 1;
        let old = conversions_with(&file, Rules { strict: false, throw_followups: 0 });
        let new = conversions_with(&file, Rules { strict: true, throw_followups: n_follow });
        let (pb, _) = pick(old.clone(), 100.0, 3, pre, post);
        let (pa, _) = pick(new, 100.0, 3, pre, post);
        before += pb.len();
        after += pa.len();
        games_before += usize::from(!pb.is_empty());
        games_after += usize::from(!pa.is_empty());
        for m in &pb {
            *kinds_before.entry(m.kind).or_insert(0usize) += 1;
            if m.kind.contains("combo") {
                old_combos += 1;
                if let Some(c) = old.iter().find(|c| c.victim == m.victim && c.start == m.start) {
                    if c.grab_damage * 2.0 > c.damage {
                        old_grabby += 1;
                    }
                }
            }
        }
        for m in &pa {
            *kinds_after.entry(m.kind).or_insert(0usize) += 1;
        }
    }
    println!("STATS games {games} (3.x, human only; skipped: {cpu} CPU, {old_v} pre-3.0, {skipped} unreadable), throw follow-ups {n_follow}");
    println!("STATS clip-worthy moments before {before} (in {games_before} games) after {after} (in {games_after} games)");
    println!("STATS kinds before {kinds_before:?} after {kinds_after:?}");
    println!("STATS old picked combos {old_combos}, mostly grab/pummel/throw damage {old_grabby}");
    ExitCode::SUCCESS
}
