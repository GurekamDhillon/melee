//! `MELEE_POSE_RIG=1`: a fixed pose rig for frame extraction (silhouette renders, `MELEE_FRAME_DUMP`).
//!
//! Offline only. The run boots straight into a VS match with no menus (the `MELEE_SCENE` launch: every slot human,
//! no timer, no items) and then, each tick:
//! * **Input.** The rig writes the pads of P1..Pn itself, the in-engine way (no OS input, no pad script file):
//!   `run_right` flicks the stick to full right (a dash) and holds it, so each fighter dashes into Run and stays in
//!   Run's loop. A fighter caught walking or standing (a stick already held when the countdown ended) gets the stick
//!   back to neutral for two frames and a fresh flick. `walk_right` holds the stick at half tilt. `moves` (one
//!   fighter) stands still until the lock, then performs each move of `MELEE_POSE_RIG_MOVES` (`all`, or names
//!   separated by commas; [`MOVES`]) in turn: it waits for the fighter to stand facing right, plays the move's pad
//!   script, then holds neutral until the fighter stands again. Each move's locked frames (the dump's numbers) go to
//!   the log and to `moves.json` in the `MELEE_FRAME_DUMP` folder, and the run ends after the last move.
//! * **Pin.** After every step each fighter's x is put back on its rig spot (evenly spaced across the stage), so it
//!   runs on the spot. Its ground speed is left alone: Run's animation rate follows it.
//! * **Camera.** Once every fighter has looped its action for a while and the normal camera has settled on the four,
//!   the camera is frozen with the develop mode's debug free camera (`Camera_8003006C`, the "dev flight" camera of
//!   `db/dbcamera.c`): it keeps the current view, and nothing moves it after that (its fly controls are develop-mode
//!   only). From that frame the rig is "locked".
//! * **Frames.** `MELEE_POSE_RIG_FRAMES` (default 600) locked frames run, then the process exits cleanly. A
//!   `MELEE_FRAME_DUMP` writes exactly the locked frames, numbered 1..N with no gap ([`DumpSeq`]): each locked tick
//!   holds the next tick back until the present has drawn that tick's own frame and its readback copy is queued right
//!   behind it on the GPU (frame_dump.rs), so a frame is never skipped, repeated or taken from another tick. Nothing else may render
//!   meanwhile: the first-run warm pass (warm_pass.rs) is not started while the rig or a frame dump is on.
//!
//! The log reports the lock and, at the end, a summary: per port the frames off the action, the largest position
//! drift from the lock frame (the drawn position: the step's own, before the pin), and the camera's largest drift.
//!
//! Nothing here runs unless `MELEE_POSE_RIG=1`. The rig refuses netplay, replays, SyncTest and hosted states.

use melee_types::PADStatus;

fn log(msg: &str) {
    eprintln!("play: pose rig: {msg}");
}

/// The input the rig holds on every rig port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// Dash, then Run, to the right (`ftCo_MS_Run`).
    RunRight,
    /// Walk to the right at half tilt (any of the three walks).
    WalkRight,
    /// One fighter performs a list of moves ([`MoveRun`]); before the lock it stands (Wait).
    Moves,
}

/// `ftCo_MS_*` (ftCommon_MotionState).
const MS_WAIT: i32 = melee_types::ftCo_MS_Wait as i32;
const MS_WALK_SLOW: i32 = melee_types::ftCo_MS_WalkSlow as i32;
const MS_WALK_FAST: i32 = melee_types::ftCo_MS_WalkFast as i32;
const MS_RUN: i32 = melee_types::ftCo_MS_Run as i32;

impl Held {
    pub const NAMES: &'static str = "run_right, walk_right, moves";

    pub fn parse(s: &str) -> Option<Held> {
        match s.trim().to_ascii_lowercase().as_str() {
            "run_right" | "run" => Some(Held::RunRight),
            "walk_right" | "walk" => Some(Held::WalkRight),
            "moves" => Some(Held::Moves),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Held::RunRight => "run_right",
            Held::WalkRight => "walk_right",
            Held::Moves => "moves",
        }
    }
    /// The fighter is in the action this input loops.
    pub fn in_action(self, motion: i32) -> bool {
        match self {
            Held::RunRight => motion == MS_RUN,
            Held::WalkRight => (MS_WALK_SLOW..=MS_WALK_FAST).contains(&motion),
            Held::Moves => motion == MS_WAIT,
        }
    }
}

/// The parsed environment.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub chars: Vec<String>,
    pub input: Held,
    pub stage: String,
    pub frames: u32,
    /// The rig spots (x), one per port.
    pub xs: Vec<f32>,
    /// `MELEE_POSE_RIG_FRAME`: how the camera is set at the lock.
    pub frame: Frame,
    /// `MELEE_POSE_RIG_MARGIN`: the empty border around the subject box, as a fraction of its height (each side).
    pub margin: f32,
    /// `MELEE_POSE_RIG_ZOOM`: a multiplier on the fit (1.0 = the fit).
    pub zoom: f32,
    /// `MELEE_POSE_RIG_MOVES` (input `moves` only).
    pub moves: Vec<&'static MoveDef>,
}

/// The camera framing of the locked frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    /// The game's settled VS camera, frozen as it is.
    Game,
    /// The frozen camera is moved so the fighters' box fills the frame (straight-on, margin and zoom applied).
    Fit,
}

/// Extra reach of the model beyond the ECB (arms, legs, a sword), added on every side of a fighter's box.
const MODEL_PAD_X: f32 = 5.0;
const MODEL_PAD_Y: f32 = 0.7;
/// The model stands well above a running fighter's ECB (it is crouched): the top gets this share of the ECB height too.
const MODEL_TOP_SHARE: f32 = 0.6;

/// A `moves` run's box around the standing fighter (stage units): at least this half width (or this many fighter
/// heights), this height above the ground (or this many heights), and this much below it.
const MOVES_HALF_W: f32 = 40.0;
const MOVES_W_PER_H: f32 = 2.2;
const MOVES_TALL: f32 = 90.0;
const MOVES_TALL_PER_H: f32 = 5.0;
const MOVES_BELOW: f32 = 3.0;

/// The camera distance (straight-on, eye at +z) that fits a box of `w` x `h` with `margin` on every side at the vertical
/// `fov` (degrees), assuming the frame is at least `min_aspect` (w/h) wide, and then `zoom`.
pub fn fit_distance(w: f32, h: f32, fov_deg: f32, margin: f32, zoom: f32, min_aspect: f32) -> f32 {
    let t = (fov_deg.to_radians() * 0.5).tan();
    let by_h = h * (1.0 + 2.0 * margin) * 0.5 / t;
    let by_w = w * (1.0 + 2.0 * margin) * 0.5 / (t * min_aspect);
    by_h.max(by_w) / zoom
}

pub const DEFAULT_CHARS: &str = "fox,marth,falcon,falco";
pub const DEFAULT_FRAMES: u32 = 600;
/// The locked-frame ceiling of a `moves` run (it ends after its last move).
pub const MOVES_FRAMES_MAX: u32 = 216_000;

/// The rig spots: `n` fighters evenly spaced over the stage's middle (FD's ledges are at about +-85.6, Battlefield's
/// +-68.4; other stages a narrower span), the outer ones well inside the ledges.
pub fn default_xs(n: usize, stage: &str) -> Vec<f32> {
    let half = match stage {
        "fd" | "final" | "finaldestination" => 60.0,
        "bf" | "battle" | "battlefield" => 48.0,
        _ => 40.0,
    };
    if n <= 1 {
        return vec![0.0; n];
    }
    let step = 2.0 * half / (n - 1) as f32;
    (0..n).map(|i| -half + step * i as f32).collect()
}

impl Config {
    /// `on` is `MELEE_POSE_RIG`; None (off) unless it is `1`. The other arguments are the optional variables.
    pub fn parse(on: Option<&str>, chars: Option<&str>, input: Option<&str>, stage: Option<&str>, frames: Option<&str>, xs: Option<&str>) -> Result<Option<Config>, String> {
        if on.map(str::trim) != Some("1") {
            return Ok(None);
        }
        let chars: Vec<String> = chars.filter(|v| !v.trim().is_empty()).unwrap_or(DEFAULT_CHARS).split(',').map(|c| c.trim().to_ascii_lowercase()).collect();
        if chars.is_empty() || chars.len() > 4 || chars.iter().any(|c| c.is_empty() || c.contains(['/', ';', '='])) {
            return Err(format!("MELEE_POSE_RIG_CHARS wants 1 to 4 fighter names separated by commas, got {:?}", chars.join(",")));
        }
        let input = match input.filter(|v| !v.trim().is_empty()) {
            None => Held::RunRight,
            Some(v) => Held::parse(v).ok_or_else(|| format!("MELEE_POSE_RIG_INPUT={v}: not one of {}", Held::NAMES))?,
        };
        let stage = stage.filter(|v| !v.trim().is_empty()).unwrap_or("fd").trim().to_ascii_lowercase();
        if melee_engine::scenario::stage_by_name(&stage).is_none() {
            return Err(format!("MELEE_POSE_RIG_STAGE={stage}: not a stage name the scene launch knows (fd, bf, dl, ys, fod, ps)"));
        }
        if input == Held::Moves && chars.len() != 1 {
            return Err(format!("MELEE_POSE_RIG_INPUT=moves wants one fighter, got {:?}", chars.join(",")));
        }
        let frames = match frames.filter(|v| !v.trim().is_empty()) {
            // moves: the run ends after the last move; this is only the ceiling
            None if input == Held::Moves => MOVES_FRAMES_MAX,
            None => DEFAULT_FRAMES,
            Some(v) => v.trim().parse::<u32>().ok().filter(|n| (1..=216_000).contains(n)).ok_or_else(|| format!("MELEE_POSE_RIG_FRAMES={v}: wants 1..216000"))?,
        };
        let xs = match xs.filter(|v| !v.trim().is_empty()) {
            None => default_xs(chars.len(), &stage),
            Some(v) => {
                let xs: Vec<f32> = v.split(',').map(|x| x.trim().parse::<f32>().ok().filter(|x| x.is_finite() && x.abs() < 300.0)).collect::<Option<_>>().ok_or_else(|| format!("MELEE_POSE_RIG_X={v}: wants numbers"))?;
                if xs.len() != chars.len() {
                    return Err(format!("MELEE_POSE_RIG_X has {} spots for {} fighters", xs.len(), chars.len()));
                }
                xs
            }
        };
        let frame = if chars.len() == 1 { Frame::Fit } else { Frame::Game };
        let moves = if input == Held::Moves { MOVES.iter().collect() } else { Vec::new() };
        Ok(Some(Config { chars, input, stage, frames, xs, frame, margin: 0.12, zoom: 1.0, moves }))
    }

    /// `MELEE_POSE_RIG_FRAME` (`fit`, `game`), `_MARGIN` (0..=1) and `_ZOOM` (> 0).
    pub fn with_framing(mut self, frame: Option<&str>, margin: Option<&str>, zoom: Option<&str>) -> Result<Config, String> {
        match frame.map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty()).as_deref() {
            None => {}
            Some("fit") => self.frame = Frame::Fit,
            Some("game") => self.frame = Frame::Game,
            Some(v) => return Err(format!("MELEE_POSE_RIG_FRAME={v}: wants fit or game")),
        }
        if let Some(v) = margin.filter(|v| !v.trim().is_empty()) {
            self.margin = v.trim().parse::<f32>().ok().filter(|m| (0.0..=1.0).contains(m)).ok_or_else(|| format!("MELEE_POSE_RIG_MARGIN={v}: wants 0..1"))?;
        }
        if let Some(v) = zoom.filter(|v| !v.trim().is_empty()) {
            self.zoom = v.trim().parse::<f32>().ok().filter(|z| z.is_finite() && *z > 0.0 && *z <= 50.0).ok_or_else(|| format!("MELEE_POSE_RIG_ZOOM={v}: wants a number above 0"))?;
        }
        Ok(self)
    }

    /// `MELEE_POSE_RIG_MOVES` (input `moves` only; `all` or unset: every move).
    pub fn with_moves(mut self, moves: Option<&str>) -> Result<Config, String> {
        if self.input == Held::Moves {
            self.moves = parse_moves(moves)?;
        }
        Ok(self)
    }

    /// From `MELEE_POSE_RIG*`; a bad value is logged and leaves the rig off.
    pub fn from_env() -> Option<Config> {
        let v = |k: &str| std::env::var(k).ok();
        match Config::parse(v("MELEE_POSE_RIG").as_deref(), v("MELEE_POSE_RIG_CHARS").as_deref(), v("MELEE_POSE_RIG_INPUT").as_deref(), v("MELEE_POSE_RIG_STAGE").as_deref(), v("MELEE_POSE_RIG_FRAMES").as_deref(), v("MELEE_POSE_RIG_X").as_deref()) {
            Ok(Some(c)) => match c.with_framing(v("MELEE_POSE_RIG_FRAME").as_deref(), v("MELEE_POSE_RIG_MARGIN").as_deref(), v("MELEE_POSE_RIG_ZOOM").as_deref()).and_then(|c| c.with_moves(v("MELEE_POSE_RIG_MOVES").as_deref())) {
                Ok(c) => Some(c),
                Err(e) => {
                    log(&format!("off: {e}"));
                    None
                }
            },
            Ok(None) => None,
            Err(e) => {
                log(&format!("off: {e}"));
                None
            }
        }
    }

    /// The `MELEE_SCENE` string of the rig's match: every slot human (the rig drives their pads), no timer (time match,
    /// 0 minutes), no items, pause off.
    pub fn scene(&self) -> String {
        let mut s = String::new();
        for (i, c) in self.chars.iter().enumerate() {
            s.push_str(&format!("p{}={c}/human;", i + 1));
        }
        s.push_str(&format!("stage={};match=time;minutes=0;items=off;pause=0", self.stage));
        s
    }
}

/// One port's stick program.
#[derive(Clone, Copy, Debug, Default)]
struct Stick {
    /// Neutral frames still owed before the next flick.
    neutral: u8,
    /// Frames the stick has been held since the last flick.
    held: u32,
}

/// Full right on the main stick (the PAD range; the game clamps it).
const FULL: i8 = 127;
/// Half tilt: a walk.
const HALF: i8 = 50;

impl Stick {
    /// The pad for this frame, from the motion the fighter ended the last frame in (None: no fighter yet).
    fn pad(&mut self, held: Held, motion: Option<i32>) -> PADStatus {
        let mut p = PADStatus::zeroed();
        p.err = 0;
        match held {
            Held::WalkRight => p.stickX = HALF,
            Held::Moves => {}
            Held::RunRight => {
                if self.neutral > 0 {
                    self.neutral -= 1;
                    return p;
                }
                // a held stick that did not dash (it was already over when the countdown ended, or the fighter is
                // standing): back to neutral, then a fresh flick
                let walking = motion.is_some_and(|m| (MS_WALK_SLOW..=MS_WALK_FAST).contains(&m));
                let standing = motion == Some(MS_WAIT) && self.held >= 4;
                if walking || standing {
                    self.neutral = 1;
                    self.held = 0;
                    return p;
                }
                self.held += 1;
                p.stickX = FULL;
            }
        }
        p
    }
}

/// What a tick's observation led to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// Freeze the camera now (the debug free camera keeps this frame's view).
    Lock,
    /// The locked frames are done: exit.
    Done,
    /// No lock in time.
    Fail,
}

/// Frames every fighter must already have looped its action before the camera may lock.
const LOOP_FRAMES: u32 = 30;
/// The camera counts as settled after this many frames in a row moving less than [`CAM_STILL`].
const STILL_FRAMES: u32 = 10;
const CAM_STILL: f32 = 0.005;
/// Lock anyway after this many frames of looping (a camera that keeps breathing with the animation).
const SETTLE_MAX: u32 = 240;
/// Give up when no lock comes within this many match frames (the countdown is about 3 seconds).
const WARM_MAX: u32 = 1800;
/// Ticks after the last locked frame before the exit, so the presenter shows (and a dump writes) the last one.
const TAIL: u32 = 3;

/// The lock and the measurements: pure, so the tests drive it.
#[derive(Clone, Debug, Default)]
pub struct Tracker {
    pub warm: u32,
    loop_streak: u32,
    still: u32,
    last_cam: Option<[f32; 7]>,
    /// (positions, camera) at the lock.
    reference: Option<(Vec<[f32; 2]>, [f32; 7])>,
    /// Locked frames observed so far (the lock frame is 0).
    pub locked: u32,
    pub max_pos_dev: Vec<f32>,
    pub max_cam_dev: f32,
    pub off_action: Vec<u32>,
    /// The last measured frame's positions (the summary prints them).
    pub last_pos: Vec<[f32; 2]>,
}

fn dev(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()))
}

impl Tracker {
    /// Frames in a row every fighter has been in the action (0 while any is not).
    pub fn loop_streak(&self) -> u32 {
        self.loop_streak
    }

    /// The camera the lock now expects (the framing moved it after the lock was taken).
    pub fn rebase_cam(&mut self, cam: [f32; 7]) {
        if let Some(r) = self.reference.as_mut() {
            r.1 = cam;
        }
    }

    pub fn is_locked(&self) -> bool {
        self.reference.is_some()
    }

    /// A frame's state after its step: each port's motion and position (None: no fighter) and the camera (eye xyz,
    /// interest xyz, fov). `frames` is the locked-frame budget.
    pub fn observe(&mut self, held: Held, frames: u32, motions: &[Option<i32>], pos: &[Option<[f32; 2]>], cam: [f32; 7]) -> Event {
        let n = motions.len();
        if self.max_pos_dev.len() != n {
            self.max_pos_dev = vec![0.0; n];
            self.off_action = vec![0; n];
        }
        if let Some((rp, rc)) = self.reference.as_ref() {
            self.locked += 1;
            if self.locked <= frames {
                for i in 0..n {
                    let in_act = motions[i].is_some_and(|m| held.in_action(m));
                    self.off_action[i] += (!in_act) as u32;
                    match pos[i] {
                        Some(p) => self.max_pos_dev[i] = self.max_pos_dev[i].max(dev(&p, &rp[i])),
                        None => self.max_pos_dev[i] = f32::INFINITY,
                    }
                }
                self.last_pos = pos.iter().map(|p| p.unwrap_or([f32::NAN; 2])).collect();
                self.max_cam_dev = self.max_cam_dev.max(dev(&cam, rc));
            }
            return if self.locked >= frames + TAIL { Event::Done } else { Event::None };
        }
        self.warm += 1;
        let all = motions.iter().all(|m| m.is_some_and(|m| held.in_action(m)));
        self.loop_streak = if all { self.loop_streak + 1 } else { 0 };
        self.still = match self.last_cam {
            Some(l) if dev(&l, &cam) < CAM_STILL => self.still + 1,
            _ => 0,
        };
        self.last_cam = Some(cam);
        if self.loop_streak >= LOOP_FRAMES && (self.still >= STILL_FRAMES || self.loop_streak >= LOOP_FRAMES + SETTLE_MAX) {
            if let Some(p) = pos.iter().copied().collect::<Option<Vec<_>>>() {
                self.reference = Some((p, cam));
                return Event::Lock;
            }
        }
        if self.warm >= WARM_MAX {
            return Event::Fail;
        }
        Event::None
    }

    /// A dump may write this frame: the locked frames only (1..=frames after the lock).
    pub fn dump_open(&self, frames: u32) -> bool {
        self.is_locked() && self.locked >= 1 && self.locked <= frames
    }
}

/// Presents in a row that may fail to show a pending locked frame before the run fails (it never happens when the
/// decode hands each tick's frame to its present; a wrong frame is a failure, never a silent skip).
const DUMP_STALL_MAX: u32 = 30;

/// The rig's frame dump: locked frame k (1..=N) is requested by its tick and written by the present that drew it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DumpSeq {
    /// (locked frame, tick) waiting for its present.
    pub pending: Option<(u32, u64)>,
    /// Frames written: always 1..=written, in order.
    pub written: u32,
    stalls: u32,
}

impl DumpSeq {
    /// Locked frame `k` was stepped at `tick`. It must be the next one, with the previous one written.
    pub fn request(&mut self, k: u32, tick: u64) -> Result<(), String> {
        if let Some((p, _)) = self.pending {
            return Err(format!("frame dump: locked frame {k} came before frame {p} was written"));
        }
        if k != self.written + 1 {
            return Err(format!("frame dump: locked frame {k} after {} written", self.written));
        }
        self.pending = Some((k, tick));
        Ok(())
    }
    /// The present drew the frame of `presented` (None: no new frame). Some(k): write locked frame k now.
    pub fn ready(&mut self, presented: Option<u64>) -> Result<Option<u32>, String> {
        let Some((k, tick)) = self.pending else { return Ok(None) };
        if presented == Some(tick) {
            self.stalls = 0;
            return Ok(Some(k));
        }
        self.stalls += 1;
        if self.stalls > DUMP_STALL_MAX {
            return Err(format!("frame dump: locked frame {k} (tick {tick}) was not drawn in {DUMP_STALL_MAX} presents (last drawn: {presented:?})"));
        }
        Ok(None)
    }
    /// Locked frame `k` is on disk.
    pub fn wrote(&mut self, k: u32) {
        debug_assert_eq!(self.pending.map(|p| p.0), Some(k));
        self.pending = None;
        self.written = k;
    }
}

/// Connected components (8-neighbour) of the pixels that are not `key` in an RGBA buffer: (components of at least
/// `min_area` pixels, smaller ones). The silhouette check: one component per fighter.
pub fn blobs(rgba: &[u8], w: usize, h: usize, key: [u8; 3], min_area: usize) -> (usize, usize) {
    let fg = |i: usize| rgba[i * 4..i * 4 + 3] != key;
    let mut seen = vec![false; w * h];
    let (mut big, mut small) = (0, 0);
    let mut stack = Vec::new();
    for start in 0..w * h {
        if seen[start] || !fg(start) {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let mut area = 0usize;
        while let Some(i) = stack.pop() {
            area += 1;
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    let (nx, ny) = (x + dx, y + dy);
                    if (dx, dy) == (0, 0) || nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if !seen[j] && fg(j) {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        if area >= min_area {
            big += 1;
        } else {
            small += 1;
        }
    }
    (big, small)
}

/// The bounding box of the pixels that are not `key`: (x0, y0, x1, y1) inclusive, None when there are none.
pub fn fg_bbox(rgba: &[u8], w: usize, h: usize, key: [u8; 3]) -> Option<(usize, usize, usize, usize)> {
    let mut b: Option<(usize, usize, usize, usize)> = None;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if rgba[i * 4..i * 4 + 3] != key {
                b = Some(match b {
                    None => (x, y, x, y),
                    Some((a, c, d, e)) => (a.min(x), c.min(y), d.max(x), e.max(y)),
                });
            }
        }
    }
    b
}

/// The rig while a run uses it.
pub struct Rig {
    pub cfg: Config,
    sticks: Vec<Stick>,
    pub tracker: Tracker,
    /// The fighters were put on their spots once (the first pin also resets their previous position).
    placed: Vec<bool>,
    lock_frame: u32,
    done: bool,
    /// `MELEE_FRAME_DUMP` is on: each locked frame is requested from the present ([`DumpSeq`]).
    pub dumping: bool,
    pub dump: DumpSeq,
    /// The fighters' box over the run loop (x0, y0, x1, y1), ECB extents plus the model pad.
    bbox: Option<[f32; 4]>,
    /// Input `moves`: the move driver.
    pub moverun: Option<MoveRun>,
    /// The `MELEE_FRAME_DUMP` folder (moves.json goes there).
    pub dump_dir: Option<std::path::PathBuf>,
    /// SPIKE (wardrobe look test, throwaway): `MELEE_POSE_RIG_VIEWS=yaw,pitch,dist,aimy[,aimx];...`, one camera per
    /// kept frame in turn, aimed at fighter 1; yaw 0 is the game's side view, 90 looks at its face, -90 at its back.
    views: Vec<[f32; 5]>,
    /// SPIKE: `MELEE_POSE_RIG_KEEP=idle:20-26,fsmash:12-14` (frames of a move, from its first input) or `*:5-9`.
    keep: Vec<(String, u32, u32)>,
}

fn spike_views() -> Vec<[f32; 5]> {
    std::env::var("MELEE_POSE_RIG_VIEWS").unwrap_or_default().split(';').filter_map(|v| {
        let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (n.len() >= 4).then(|| [n[0], n[1], n[2], n[3], n.get(4).copied().unwrap_or(0.0)])
    }).collect()
}

fn spike_keep() -> Vec<(String, u32, u32)> {
    std::env::var("MELEE_POSE_RIG_KEEP").unwrap_or_default().split(',').filter_map(|v| {
        let (m, r) = v.trim().split_once(':')?;
        let (a, b) = r.split_once('-').unwrap_or((r, r));
        Some((m.to_string(), a.parse().ok()?, b.parse().ok()?))
    }).collect()
}

impl Rig {
    pub fn new(cfg: Config) -> Rig {
        let n = cfg.chars.len();
        log(&format!("on: {} on {}, input {}, {} locked frames, spots {:?}", cfg.chars.join(","), cfg.stage, cfg.input.name(), cfg.frames, cfg.xs));
        let moverun = (cfg.input == Held::Moves).then(|| MoveRun::new(cfg.moves.clone()));
        if let Some(m) = &moverun {
            log(&format!("moves: {}", m.moves.iter().map(|m| m.name).collect::<Vec<_>>().join(", ")));
        }
        if std::env::var("MELEE_POSE_RIG_NOHUD").is_ok_and(|v| v == "1") {
            melee_engine::present_mask::set(true, true);
        }
        Rig { views: spike_views(), keep: spike_keep(), sticks: vec![Stick::default(); n], tracker: Tracker::default(), placed: vec![false; n], lock_frame: 0, done: false, dumping: false, dump: DumpSeq::default(), bbox: None, moverun, dump_dir: None, cfg }
    }

    pub fn dump_open(&self) -> bool {
        self.tracker.dump_open(self.cfg.frames)
    }

    /// SPIKE: the kept range locked frame `k` is in, as its place in that range (None: not kept).
    fn kept(&self, k: u32) -> Option<usize> {
        let (name, off) = match &self.moverun {
            Some(m) => m.now(k)?,
            None => ("*", k),
        };
        self.keep.iter().find(|(n, a, b)| n == name && (*a..=*b).contains(&off)).map(|(_, a, _)| (off - a) as usize)
    }
    pub fn keep_frame(&self, k: u32) -> bool {
        self.keep.is_empty() || self.kept(k).is_some()
    }
    /// SPIKE: the camera for locked frame `k`, set before its step.
    fn aim_view(&mut self, k: u32) {
        if self.views.is_empty() {
            return;
        }
        let i = self.kept(k).unwrap_or(0) % self.views.len();
        let [yaw, pitch, dist, ay, ax] = self.views[i];
        unsafe {
            let Some(f) = fighter(0) else { return };
            let cam = &mut melee_world::tu::camera::cm_80453004;
            let (x, y) = (self.cfg.xs[0] + ax, f.cur_pos.y + ay);
            let (sy, cy) = yaw.to_radians().sin_cos();
            let (sp, cp) = pitch.to_radians().sin_cos();
            cam.free_int_pos.x = x;
            cam.free_int_pos.y = y;
            cam.free_int_pos.z = 0.0;
            cam.free_eye_pos.x = x + dist * sy * cp;
            cam.free_eye_pos.y = y + dist * sp;
            cam.free_eye_pos.z = dist * cy * cp;
        }
    }

    /// Before a match step: the rig ports' pads.
    pub fn pads(&mut self, four: &mut [PADStatus; 4]) {
        if let Some(m) = &self.moverun {
            four[0] = m.pad(self.tracker.is_locked()).to_pad();
            return;
        }
        for i in 0..self.cfg.chars.len() {
            let m = unsafe { fighter(i as i32) }.map(|f| f.motion_id as i32);
            four[i] = self.sticks[i].pad(self.cfg.input, m);
        }
    }

    /// After a match step at `tick`: measure, then pin, lock the camera, request the locked frame's dump, and say when
    /// the run is over: (quit, failed).
    pub fn after_step(&mut self, frame: u32, tick: u64) -> (bool, bool) {
        if self.done {
            return (true, false);
        }
        let n = self.cfg.chars.len();
        let mut motions = Vec::with_capacity(n);
        let mut pos = Vec::with_capacity(n);
        for i in 0..n {
            let f = unsafe { fighter(i as i32) };
            motions.push(f.as_ref().map(|f| f.motion_id as i32));
            pos.push(f.as_ref().map(|f| [f.cur_pos.x, f.cur_pos.y]));
        }
        let cam = unsafe { camera() };
        if !self.tracker.is_locked() && self.tracker.loop_streak() > 0 {
            for i in 0..n {
                if let Some(f) = unsafe { fighter(i as i32) } {
                    let e = &f.coll_data.ecb;
                    let (x, y) = (f.cur_pos.x, f.cur_pos.y);
                    let b = [x + e.left.x.min(e.right.x) - MODEL_PAD_X, y + e.bottom.y.min(e.top.y) - MODEL_PAD_Y, x + e.left.x.max(e.right.x) + MODEL_PAD_X, y + e.bottom.y.max(e.top.y) + MODEL_PAD_Y + MODEL_TOP_SHARE * (e.top.y - e.bottom.y).abs()];
                    self.bbox = Some(match self.bbox {
                        None => b,
                        Some(o) => [o[0].min(b[0]), o[1].min(b[1]), o[2].max(b[2]), o[3].max(b[3])],
                    });
                }
            }
        }
        let ev = self.tracker.observe(self.cfg.input, self.cfg.frames, &motions, &pos, cam);
        if self.dumping && self.dump_open() {
            if let Err(e) = self.dump.request(self.tracker.locked, tick) {
                log(&format!("FAILED: {e}"));
                self.done = true;
                return (true, true);
            }
        }
        if let Some(mr) = self.moverun.as_mut() {
            let k = self.tracker.locked;
            if self.tracker.is_locked() && k >= 1 && k <= self.cfg.frames && !mr.done() {
                let f = unsafe { fighter(0) };
                let motion = f.as_ref().map(|f| f.motion_id as i32);
                let grounded = f.as_ref().is_some_and(|f| f.ground_or_air == melee_types::GA_Ground);
                let facing = f.as_ref().map_or(1.0, |f| f.facing_dir);
                mr.observe(k, motion, grounded, facing);
                if mr.done() {
                    // the last move's last frame is the last locked frame: the run ends TAIL ticks later
                    self.cfg.frames = k;
                    let ok = mr.records.iter().filter(|r| r.ok).count();
                    log(&format!("moves: {ok} of {} ended on their own; {k} locked frames", mr.records.len()));
                    if let Some(dir) = &self.dump_dir {
                        let p = dir.join("moves.json");
                        if let Err(e) = std::fs::write(&p, mr.json(&self.cfg.chars[0])) {
                            log(&format!("moves.json: not written: {e}"));
                        }
                    }
                }
            }
        }
        if self.tracker.is_locked() && ev != Event::Lock {
            self.aim_view(self.tracker.locked + 1);
        }
        // the pin, for the next frame's step (the drawn position is the step's: the spot plus one frame of run speed)
        for i in 0..n {
            unsafe { self.pin(i) };
        }
        match ev {
            Event::None => (false, false),
            Event::Lock => {
                unsafe {
                    let _g = melee_engine::arena::GameScope::enter();
                    melee_world::tu::camera::Camera_8003006C();
                }
                self.lock_frame = frame;
                if self.cfg.frame == Frame::Fit {
                    self.fit_camera();
                }
                self.aim_view(1);
                let cam2 = unsafe { camera() };
                let p: Vec<String> = pos.iter().map(|p| p.map_or("-".into(), |p| format!("({:.3}, {:.3})", p[0], p[1]))).collect();
                log(&format!(
                    "locked at match frame {frame} after {} warm-up frames: camera eye ({:.3}, {:.3}, {:.3}) interest ({:.3}, {:.3}, {:.3}) fov {:.3} (debug free camera, mode {}); positions {}",
                    self.tracker.warm, cam2[0], cam2[1], cam2[2], cam2[3], cam2[4], cam2[5], cam2[6], unsafe { melee_world::tu::camera::game_camera.mode }, p.join(" ")
                ));
                (false, false)
            }
            Event::Fail => {
                let m: Vec<String> = motions.iter().map(|m| m.map_or("-".into(), |m| m.to_string())).collect();
                log(&format!("FAILED: no lock after {} match frames (motions {})", self.tracker.warm, m.join(",")));
                self.done = true;
                (true, true)
            }
            Event::Done => {
                self.summary(frame);
                self.done = true;
                if self.dumping {
                    let d = &self.dump;
                    if d.written != self.cfg.frames || d.pending.is_some() {
                        log(&format!("FAILED: frame dump wrote {} of {} locked frames", d.written, self.cfg.frames));
                        return (true, true);
                    }
                    log(&format!("frame dump: {} locked frames captured, 00001..{:05} (written by the end of the run)", d.written, d.written));
                }
                (true, false)
            }
        }
    }

    /// Frame the frozen debug camera on the fighters' box: interest at its centre, eye straight out on +z (the stage
    /// is seen face-on), distance from the box height (or its width when that is wider than 4:3) with the margin and zoom.
    fn fit_camera(&mut self) {
        let Some([mut x0, mut y0, mut x1, mut y1]) = self.bbox else {
            log("fit: no fighter box measured, camera left as the game's");
            return;
        };
        if self.cfg.input == Held::Moves {
            let h = (y1 - y0).max(1.0);
            let cx = (x0 + x1) * 0.5;
            let half = MOVES_HALF_W.max(MOVES_W_PER_H * h);
            x0 = cx - half;
            x1 = cx + half;
            y0 -= MOVES_BELOW;
            y1 = y1.max(y0 + MOVES_TALL.max(MOVES_TALL_PER_H * h));
        }
        unsafe {
            let cam = &mut melee_world::tu::camera::cm_80453004;
            let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
            let d = fit_distance(x1 - x0, y1 - y0, cam.free_fov, self.cfg.margin, self.cfg.zoom, 4.0 / 3.0);
            cam.free_int_pos.x = cx;
            cam.free_int_pos.y = cy;
            cam.free_int_pos.z = 0.0;
            cam.free_eye_pos.x = cx;
            cam.free_eye_pos.y = cy;
            cam.free_eye_pos.z = d;
            self.tracker.rebase_cam([cx, cy, d, cx, cy, 0.0, cam.free_fov]);
            log(&format!("fit: box x {x0:.2}..{x1:.2} y {y0:.2}..{y1:.2}, margin {}, zoom {}: eye ({cx:.3}, {cy:.3}, {d:.3}) interest ({cx:.3}, {cy:.3}, 0)", self.cfg.margin, self.cfg.zoom));
        }
    }

    fn summary(&self, frame: u32) {
        let t = &self.tracker;
        let f = self.cfg.frames;
        let mut ok = t.max_cam_dev <= 0.01;
        let mut ports = Vec::new();
        if let Some(m) = &self.moverun {
            let bad: Vec<&str> = m.records.iter().filter(|r| !r.ok).map(|r| r.name).collect();
            ok &= bad.is_empty();
            log(&format!("{}: {f} locked frames (match frames {}..{}); {} {}: {} moves, not ended on their own: [{}]; camera drift {:.5}", if ok { "DONE ok" } else { "DONE with notes" }, self.lock_frame + 1, self.lock_frame + f, self.cfg.chars[0], self.cfg.input.name(), m.records.len(), bad.join(", "), t.max_cam_dev));
            let _ = frame;
            return;
        }
        for i in 0..self.cfg.chars.len() {
            ok &= t.off_action[i] == 0 && t.max_pos_dev[i] <= 0.01;
            let p = t.last_pos.get(i).copied().unwrap_or([f32::NAN; 2]);
            ports.push(format!("P{} {} in {} {}/{} pos ({:.3}, {:.3}) drift {:.5}", i + 1, self.cfg.chars[i], self.cfg.input.name(), f - t.off_action[i], f, p[0], p[1], t.max_pos_dev[i]));
        }
        log(&format!("{}: {} locked frames (match frames {}..{}); {}; camera drift {:.5}", if ok { "DONE ok" } else { "DONE with drift" }, f, self.lock_frame + 1, self.lock_frame + f, ports.join("; "), t.max_cam_dev));
        let _ = frame;
    }

    /// Put fighter `i` back on its spot (x only: the ground keeps its y).
    unsafe fn pin(&mut self, i: usize) {
        let x = self.cfg.xs[i];
        let _g = melee_engine::arena::GameScope::enter();
        let Some(fp) = fighter_mut(i as i32) else { return };
        fp.cur_pos.x = x;
        fp.coll_data.cur_pos.x = x;
        if !self.placed[i] {
            self.placed[i] = true;
            fp.prev_pos.x = x;
            fp.coll_data.prev_pos.x = x;
            fp.coll_data.last_pos.x = x;
        }
    }
}

unsafe fn fighter(slot: i32) -> Option<&'static melee_types::Fighter> {
    fighter_mut(slot).map(|f| &*f)
}

unsafe fn fighter_mut(slot: i32) -> Option<&'static mut melee_types::Fighter> {
    let g = melee_fighter::player::get_entity(slot);
    if g.is_null() || (*g).user_data.is_null() {
        return None;
    }
    Some(&mut *((*g).user_data as *mut melee_types::Fighter))
}

/// The main camera's view as drawn: eye, interest, fov (zeros before the camera exists).
unsafe fn camera() -> [f32; 7] {
    let c = melee_world::tu::camera::Camera_PCMainCObj();
    if c.is_null() {
        return [0.0; 7];
    }
    let mut eye: melee_types::Vec = core::mem::zeroed();
    let mut int: melee_types::Vec = core::mem::zeroed();
    melee_runtime::tu::cobj_world::HSD_CObjGetEyePosition(c, &mut eye);
    melee_runtime::tu::cobj_world::HSD_CObjGetInterest(c, &mut int);
    let fov = melee_runtime::tu::cobj_world::HSD_CObjGetFov(c);
    [eye.x, eye.y, eye.z, int.x, int.y, int.z, fov]
}

// ---------------------------------------------------------------- moves: one fighter performs a list of moves

/// One frame's pad in a move script: buttons, main stick, C-stick, analog R (a stick unit of 80 is 1.0).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct P {
    pub b: u16,
    pub x: i8,
    pub y: i8,
    pub cx: i8,
    pub cy: i8,
    pub r: u8,
}

const BA: u16 = 0x100;
const BB: u16 = 0x200;
const BX: u16 = 0x400;
const BZ: u16 = 0x10;
const BR: u16 = 0x20;
const BDUP: u16 = 0x8;

const NEU: P = P { b: 0, x: 0, y: 0, cx: 0, cy: 0, r: 0 };
const fn bt(b: u16) -> P {
    P { b, x: 0, y: 0, cx: 0, cy: 0, r: 0 }
}
const fn st(b: u16, x: i8, y: i8) -> P {
    P { b, x, y, cx: 0, cy: 0, r: 0 }
}
const fn cs(cx: i8, cy: i8) -> P {
    P { b: 0, x: 0, y: 0, cx, cy, r: 0 }
}
const SHIELD: P = P { b: BR, x: 0, y: 0, cx: 0, cy: 0, r: 255 };
const fn sh(x: i8, y: i8) -> P {
    P { b: BR, x, y, cx: 0, cy: 0, r: 255 }
}

/// A step of a move script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// This pad for n frames.
    Hold(u16, P),
    /// This pad until the fighter is airborne (at most [`UNTIL_AIR_MAX`] frames).
    UntilAir(P),
}
use Step::{Hold, UntilAir};

const UNTIL_AIR_MAX: u32 = 20;

/// A named move: its script, run from a standing, right-facing fighter. After the script the pad is neutral until the
/// fighter stands again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MoveDef {
    pub name: &'static str,
    pub steps: &'static [Step],
}

const fn mv(name: &'static str, steps: &'static [Step]) -> MoveDef {
    MoveDef { name, steps }
}

/// Every move, in the order `all` runs them. The ones that leave something behind (Peach's turnip, Link's bomb,
/// Zelda's change to Sheik) come last.
pub const MOVES: &[MoveDef] = &[
    mv("idle", &[Hold(90, NEU)]),
    mv("jab", &[Hold(1, bt(BA))]),
    mv("ftilt", &[Hold(1, st(BA, 45, 0))]),
    // a slow tilt up (under the tap-jump flick), then A
    mv("utilt", &[Hold(6, st(0, 0, 30)), Hold(1, st(BA, 0, 56))]),
    // crouch first, then A with the stick still down: a down tilt, never a down smash
    mv("dtilt", &[Hold(6, st(0, 0, -80)), Hold(1, st(BA, 0, -80))]),
    mv("dash_attack", &[Hold(5, st(0, 127, 0)), Hold(1, st(BA, 127, 0))]),
    mv("fsmash", &[Hold(1, cs(127, 0))]),
    mv("usmash", &[Hold(1, cs(0, 127))]),
    mv("dsmash", &[Hold(1, cs(0, -127))]),
    mv("crouch", &[Hold(40, st(0, 0, -80))]),
    mv("shield", &[Hold(40, SHIELD)]),
    mv("spotdodge", &[Hold(3, SHIELD), Hold(4, sh(0, -80))]),
    mv("roll_f", &[Hold(3, SHIELD), Hold(4, sh(80, 0))]),
    mv("roll_b", &[Hold(3, SHIELD), Hold(4, sh(-80, 0))]),
    mv("grab", &[Hold(1, bt(BZ))]),
    mv("taunt", &[Hold(1, bt(BDUP))]),
    mv("jump", &[UntilAir(bt(BX)), Hold(6, bt(BX))]),
    mv("shorthop", &[Hold(1, bt(BX))]),
    mv("nair", &[UntilAir(bt(BX)), Hold(3, NEU), Hold(1, bt(BA))]),
    mv("fair", &[UntilAir(bt(BX)), Hold(3, NEU), Hold(1, cs(127, 0))]),
    mv("bair", &[UntilAir(bt(BX)), Hold(3, NEU), Hold(1, cs(-127, 0))]),
    mv("uair", &[UntilAir(bt(BX)), Hold(3, NEU), Hold(1, cs(0, 127))]),
    mv("dair", &[UntilAir(bt(BX)), Hold(3, NEU), Hold(1, cs(0, -127))]),
    mv("airdodge", &[UntilAir(bt(BX)), Hold(4, NEU), Hold(1, SHIELD)]),
    mv("neutral_b", &[Hold(1, bt(BB))]),
    mv("side_b", &[Hold(1, st(BB, 127, 0))]),
    mv("up_b", &[Hold(1, st(BB, 0, 127))]),
    mv("down_b", &[Hold(1, st(BB, 0, -127))]),
    // Z in the air: the tether characters' Z-air (Link's and Young Link's hookshot, Samus's grapple beam; items,
    // so the effects layer). Last, so the frames of the moves before it are the same with or without it.
    mv("zair", &[UntilAir(bt(BX)), Hold(3, NEU), Hold(1, bt(BZ))]),
];

pub fn move_by_name(s: &str) -> Option<&'static MoveDef> {
    MOVES.iter().find(|m| m.name == s)
}

/// `MELEE_POSE_RIG_MOVES`: `all` (default) or names separated by commas.
pub fn parse_moves(v: Option<&str>) -> Result<Vec<&'static MoveDef>, String> {
    match v.map(str::trim).filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("all")) {
        None => Ok(MOVES.iter().collect()),
        Some(v) => v
            .split(',')
            .map(|n| {
                let n = n.trim().to_ascii_lowercase();
                move_by_name(&n).ok_or_else(|| format!("MELEE_POSE_RIG_MOVES: {n:?} is not a move ({})", MOVES.iter().map(|m| m.name).collect::<Vec<_>>().join(", ")))
            })
            .collect(),
    }
}

/// Frames the fighter must stand (Wait, on the ground) before a move starts.
const PRE_WAIT: u32 = 8;
/// A move that has not ended (the fighter standing again) this many frames after its first input is cut there.
const MOVE_MAX: u32 = 480;
/// Waiting this long for the fighter to stand before a move: tap the shield every [`NUDGE_EVERY`] frames (it cancels
/// a held charge) ...
const NUDGE_AFTER: u32 = 180;
const NUDGE_EVERY: u32 = 60;
/// ... and give the move up after this many.
const PRE_MAX: u32 = 900;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Neutral until the fighter has stood for [`PRE_WAIT`] frames.
    Settle,
    /// One frame of a light tilt to the right: a fighter facing left turns round.
    Turn,
    /// The script.
    Script,
    /// Neutral until the fighter stands again.
    Finish,
    Done,
}

/// One move's result: locked frames `start..=end` (the dump's numbering) hold it, from its first input to the first
/// frame standing again.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveRecord {
    pub name: &'static str,
    pub start: u32,
    pub end: u32,
    /// It ended on its own (false: cut at [`MOVE_MAX`], or skipped when the fighter never stood).
    pub ok: bool,
    pub note: &'static str,
    /// The motion states it passed through, in order (each once per stretch).
    pub motions: Vec<i32>,
    /// The fighter left the ground during it.
    pub air: bool,
}

/// The move driver: pure, so the tests drive it with made-up motions.
#[derive(Clone, Debug)]
pub struct MoveRun {
    pub moves: Vec<&'static MoveDef>,
    idx: usize,
    phase: Phase,
    step: usize,
    step_frames: u32,
    frames_in: u32,
    wait_streak: u32,
    pre: u32,
    start: u32,
    /// The first frame of the move off Wait (a script that starts with a slow stick tilt stands a few frames first).
    first_active: Option<u32>,
    motions: Vec<i32>,
    air: bool,
    pub records: Vec<MoveRecord>,
}

impl MoveRun {
    pub fn new(moves: Vec<&'static MoveDef>) -> MoveRun {
        MoveRun { moves, idx: 0, phase: Phase::Settle, step: 0, step_frames: 0, frames_in: 0, wait_streak: 0, pre: 0, start: 0, first_active: None, motions: Vec::new(), air: false, records: Vec::new() }
    }

    pub fn done(&self) -> bool {
        self.phase == Phase::Done || self.idx >= self.moves.len()
    }

    /// SPIKE: the move under way and how many frames in locked frame `k` is.
    pub fn now(&self, k: u32) -> Option<(&'static str, u32)> {
        (matches!(self.phase, Phase::Script | Phase::Finish) && self.frames_in > 0 && k >= self.start).then(|| (self.moves[self.idx].name, k - self.start))
    }

    /// The move under way (or next), for the log.
    pub fn current(&self) -> Option<&'static str> {
        self.moves.get(self.idx).map(|m| m.name)
    }

    /// The pad for the next step. `locked`: the camera is frozen (no move starts before).
    pub fn pad(&self, locked: bool) -> P {
        if !locked {
            return NEU;
        }
        match self.phase {
            Phase::Settle => {
                if self.pre >= NUDGE_AFTER && self.pre % NUDGE_EVERY == 0 {
                    SHIELD
                } else {
                    NEU
                }
            }
            Phase::Turn => st(0, 40, 0),
            Phase::Script => match self.moves[self.idx].steps.get(self.step) {
                Some(Hold(_, p)) | Some(UntilAir(p)) => *p,
                None => NEU,
            },
            Phase::Finish | Phase::Done => NEU,
        }
    }

    fn close(&mut self, end: u32, ok: bool, note: &'static str) {
        let name = self.moves[self.idx].name;
        if let Some(a) = self.first_active.take() {
            self.start = self.start.max(a.min(end));
        }
        log(&format!("move {name}: frames {}..{end}{}", self.start, if ok { String::new() } else { format!(" ({note})") }));
        self.records.push(MoveRecord { name, start: self.start, end, ok, note, motions: std::mem::take(&mut self.motions), air: self.air });
        self.idx += 1;
        self.phase = if self.idx >= self.moves.len() { Phase::Done } else { Phase::Settle };
        self.wait_streak = 0;
        self.pre = 0;
    }

    /// After a locked step: the fighter's state after it, and the locked frame it was (the dump's number).
    pub fn observe(&mut self, locked: u32, motion: Option<i32>, grounded: bool, facing: f32) {
        if self.done() {
            self.phase = Phase::Done;
            return;
        }
        let standing = motion == Some(MS_WAIT) && grounded;
        match self.phase {
            Phase::Settle => {
                self.wait_streak = if standing { self.wait_streak + 1 } else { 0 };
                self.pre += 1;
                if self.wait_streak >= PRE_WAIT {
                    if facing < 0.0 {
                        self.phase = Phase::Turn;
                    } else {
                        self.phase = Phase::Script;
                        self.step = 0;
                        self.step_frames = 0;
                        self.frames_in = 0;
                        self.air = false;
                        self.first_active = None;
                        self.motions.clear();
                    }
                } else if self.pre >= PRE_MAX {
                    self.start = locked;
                    self.close(locked, false, "skipped: the fighter never stood still");
                }
            }
            Phase::Turn => {
                self.phase = Phase::Settle;
                self.wait_streak = 0;
            }
            Phase::Script | Phase::Finish => {
                if self.phase == Phase::Script && self.step == 0 && self.step_frames == 0 {
                    self.start = locked;
                }
                self.frames_in += 1;
                self.air |= !grounded;
                if self.first_active.is_none() && motion.is_some_and(|m| m != MS_WAIT) {
                    self.first_active = Some(locked);
                }
                if let Some(m) = motion {
                    if self.motions.last() != Some(&m) {
                        self.motions.push(m);
                    }
                }
                if self.phase == Phase::Script {
                    self.step_frames += 1;
                    let next = match self.moves[self.idx].steps.get(self.step) {
                        Some(Hold(n, _)) => self.step_frames >= *n as u32,
                        Some(UntilAir(_)) => !grounded || self.step_frames >= UNTIL_AIR_MAX,
                        None => true,
                    };
                    if next {
                        self.step += 1;
                        self.step_frames = 0;
                    }
                    if self.step >= self.moves[self.idx].steps.len() {
                        self.phase = Phase::Finish;
                    }
                } else if standing {
                    self.close(locked, true, "");
                    return;
                }
                if self.frames_in >= MOVE_MAX {
                    self.close(locked, false, "cut: still going after the frame limit");
                }
            }
            Phase::Done => {}
        }
    }

    /// moves.json: the character and each move's frame range.
    pub fn json(&self, chara: &str) -> String {
        let mut s = format!("{{\"char\": \"{chara}\", \"moves\": [");
        for (i, r) in self.records.iter().enumerate() {
            let ms: Vec<String> = r.motions.iter().map(|m| m.to_string()).collect();
            s.push_str(&format!(
                "{}\n  {{\"name\": \"{}\", \"start\": {}, \"end\": {}, \"frames\": {}, \"ok\": {}, \"air\": {}, \"note\": \"{}\", \"motions\": [{}]}}",
                if i == 0 { "" } else { "," },
                r.name,
                r.start,
                r.end,
                r.end + 1 - r.start.min(r.end),
                r.ok,
                r.air,
                r.note,
                ms.join(", ")
            ));
        }
        s.push_str("\n]}\n");
        s
    }
}

impl P {
    pub fn to_pad(self) -> PADStatus {
        let mut p = PADStatus::zeroed();
        p.err = 0;
        p.button = self.b;
        p.stickX = self.x;
        p.stickY = self.y;
        p.substickX = self.cx;
        p.substickY = self.cy;
        p.triggerRight = self.r;
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(on: &str, chars: Option<&str>, input: Option<&str>, stage: Option<&str>, frames: Option<&str>, xs: Option<&str>) -> Result<Option<Config>, String> {
        Config::parse(Some(on), chars, input, stage, frames, xs)
    }

    #[test]
    fn off_unless_one() {
        assert_eq!(Config::parse(None, None, None, None, None, None), Ok(None));
        assert_eq!(parse("0", None, None, None, None, None), Ok(None));
        assert_eq!(parse("", Some("fox"), None, None, None, None), Ok(None));
    }

    #[test]
    fn defaults() {
        let c = parse("1", None, None, None, None, None).unwrap().unwrap();
        assert_eq!(c.chars, ["fox", "marth", "falcon", "falco"]);
        assert_eq!(c.input, Held::RunRight);
        assert_eq!(c.stage, "fd");
        assert_eq!(c.frames, 600);
        assert_eq!(c.xs, [-60.0, -20.0, 20.0, 60.0]);
        assert_eq!(c.scene(), "p1=fox/human;p2=marth/human;p3=falcon/human;p4=falco/human;stage=fd;match=time;minutes=0;items=off;pause=0");
        // the scene string is one the scene launch takes: four human slots on FD, no timer, no items
        let s = melee_engine::scenario::Scenario::parse(&c.scene()).unwrap();
        assert_eq!(s.stage, 32);
        assert_eq!(s.rule_match, 0);
        assert_eq!(s.rule_minutes, 0);
        assert_eq!(s.item_freq, -2);
        assert!(s.players[..4].iter().all(|p| p.is_some_and(|p| p.slot_type == 0)));
        assert!(s.players[4..].iter().all(|p| p.is_none()));
    }

    #[test]
    fn options_and_errors() {
        let c = parse("1", Some(" Fox, Falco "), Some("walk_right"), Some("BF"), Some("120"), Some("-10,10")).unwrap().unwrap();
        assert_eq!(c.chars, ["fox", "falco"]);
        assert_eq!(c.input, Held::WalkRight);
        assert_eq!(c.stage, "bf");
        assert_eq!(c.frames, 120);
        assert_eq!(c.xs, [-10.0, 10.0]);
        assert!(parse("1", Some("a,b,c,d,e"), None, None, None, None).is_err());
        assert!(parse("1", Some("fox;stage=bf"), None, None, None, None).is_err());
        assert!(parse("1", None, Some("moonwalk"), None, None, None).is_err());
        assert!(parse("1", None, None, Some("hyrule"), None, None).is_err());
        assert!(parse("1", None, None, None, Some("0"), None).is_err());
        assert!(parse("1", None, None, None, Some("x"), None).is_err());
        assert!(parse("1", None, None, None, None, Some("1,2")).is_err());
        assert!(parse("1", None, None, None, None, Some("1,2,3,nan")).is_err());
    }

    #[test]
    fn spots_are_even_and_inside_the_ledges() {
        assert_eq!(default_xs(1, "fd"), [0.0]);
        assert_eq!(default_xs(2, "fd"), [-60.0, 60.0]);
        let x = default_xs(3, "bf");
        assert_eq!(x, [-48.0, 0.0, 48.0]);
        for n in 1..=4 {
            assert!(default_xs(n, "fd").iter().all(|x| x.abs() < 85.0));
        }
    }

    #[test]
    fn run_stick_flicks_and_reflicks_a_walk() {
        let mut s = Stick::default();
        // no fighter yet / entry: full right
        assert_eq!(s.pad(Held::RunRight, None).stickX, FULL);
        assert_eq!(s.pad(Held::RunRight, Some(MS_RUN)).stickX, FULL);
        assert_eq!(s.pad(Held::RunRight, Some(MS_RUN)).err, 0);
        // a walk (the stick was held through the countdown): two neutral frames, then the flick
        assert_eq!(s.pad(Held::RunRight, Some(MS_WALK_FAST)).stickX, 0);
        assert_eq!(s.pad(Held::RunRight, Some(MS_WALK_FAST)).stickX, 0);
        assert_eq!(s.pad(Held::RunRight, Some(MS_WAIT)).stickX, FULL);
        // standing with the stick held for a few frames (the countdown): the same
        for _ in 0..3 {
            assert_eq!(s.pad(Held::RunRight, Some(MS_WAIT)).stickX, FULL);
        }
        assert_eq!(s.pad(Held::RunRight, Some(MS_WAIT)).stickX, 0);
        // the walk input just holds
        let mut w = Stick::default();
        for m in [None, Some(MS_WAIT), Some(MS_WALK_SLOW)] {
            assert_eq!(w.pad(Held::WalkRight, m).stickX, HALF);
        }
    }

    fn cam(x: f32) -> [f32; 7] {
        [x, 10.0, 200.0, x, 5.0, 0.0, 30.0]
    }

    #[test]
    fn tracker_locks_after_the_loop_and_a_still_camera() {
        let h = Held::RunRight;
        let mut t = Tracker::default();
        let run = [Some(MS_RUN); 4];
        let p = [Some([-58.0, 0.0]), Some([-18.2, 0.0]), Some([22.3, 0.0]), Some([61.5, 0.0])];
        // entry and countdown: not in Run
        for _ in 0..100 {
            assert_eq!(t.observe(h, 5, &[Some(MS_WAIT); 4], &p, cam(0.0)), Event::None);
        }
        // in Run, the camera still easing
        let mut ev = Event::None;
        let mut n = 0;
        while ev == Event::None {
            ev = t.observe(h, 5, &run, &p, cam(if n < 50 { 50.0 - n as f32 } else { 0.0 }));
            n += 1;
            assert!(n < 400);
        }
        assert_eq!(ev, Event::Lock);
        assert!(n >= LOOP_FRAMES as usize && n >= 50 + STILL_FRAMES as usize);
        assert!(!t.dump_open(5));
        // five locked frames, a dump each, then the tail and the exit
        for i in 1..=5 {
            assert_eq!(t.observe(h, 5, &run, &p, cam(0.0)), Event::None);
            assert!(t.dump_open(5), "frame {i}");
        }
        assert_eq!(t.observe(h, 5, &run, &p, cam(0.0)), Event::None);
        assert!(!t.dump_open(5));
        assert_eq!(t.observe(h, 5, &run, &p, cam(0.0)), Event::None);
        assert_eq!(t.observe(h, 5, &run, &p, cam(0.0)), Event::Done);
        assert_eq!(t.max_pos_dev, [0.0; 4]);
        assert_eq!(t.off_action, [0; 4]);
        assert_eq!(t.max_cam_dev, 0.0);
    }

    #[test]
    fn tracker_measures_drift_and_off_action() {
        let h = Held::RunRight;
        let mut t = Tracker::default();
        let run = [Some(MS_RUN); 2];
        let p = [Some([-60.0, 0.0]), Some([60.0, 0.0])];
        while t.observe(h, 3, &run, &p, cam(0.0)) != Event::Lock {}
        t.observe(h, 3, &[Some(MS_RUN), Some(MS_WAIT)], &[Some([-60.0, 0.0]), Some([60.5, 0.0])], cam(0.25));
        assert_eq!(t.off_action, [0, 1]);
        assert_eq!(t.max_pos_dev, [0.0, 0.5]);
        assert_eq!(t.max_cam_dev, 0.25);
    }

    #[test]
    fn dump_seq_is_contiguous_and_takes_only_its_own_tick() {
        let mut d = DumpSeq::default();
        assert_eq!(d.ready(Some(5)), Ok(None)); // nothing pending: nothing written
        d.request(1, 100).unwrap();
        // a present of an older tick (or none) does not write frame 1
        assert_eq!(d.ready(Some(99)), Ok(None));
        assert_eq!(d.ready(None), Ok(None));
        assert_eq!(d.ready(Some(100)), Ok(Some(1)));
        d.wrote(1);
        // the next tick before frame 2 was written, a skipped number, or a repeat: errors
        d.request(2, 101).unwrap();
        assert!(d.request(3, 102).is_err());
        assert_eq!(d.ready(Some(101)), Ok(Some(2)));
        d.wrote(2);
        assert!(d.request(4, 103).is_err());
        assert!(d.request(2, 103).is_err());
        d.request(3, 103).unwrap();
        for _ in 0..DUMP_STALL_MAX {
            assert_eq!(d.ready(Some(102)), Ok(None));
        }
        assert!(d.ready(Some(102)).is_err());
        assert_eq!(d.written, 2);
    }

    fn img(w: usize, h: usize, rects: &[(usize, usize, usize, usize)]) -> Vec<u8> {
        let mut px = [0u8, 255, 0, 255].repeat(w * h);
        for &(x0, y0, rw, rh) in rects {
            for y in y0..y0 + rh {
                for x in x0..x0 + rw {
                    px[(y * w + x) * 4..(y * w + x) * 4 + 3].copy_from_slice(&[0x11, 0x11, 0x11]);
                }
            }
        }
        px
    }

    #[test]
    fn blobs_count_connected_shapes() {
        let key = [0, 255, 0];
        assert_eq!(blobs(&img(40, 20, &[]), 40, 20, key, 4), (0, 0));
        // four separate shapes, one speck
        let px = img(40, 20, &[(1, 1, 4, 10), (8, 2, 3, 3), (15, 5, 5, 5), (30, 0, 2, 20), (36, 18, 1, 1)]);
        assert_eq!(blobs(&px, 40, 20, key, 4), (4, 1));
        // touching diagonally: one shape (8-neighbour)
        let px = img(10, 10, &[(0, 0, 3, 3), (3, 3, 3, 3)]);
        assert_eq!(blobs(&px, 10, 10, key, 4), (1, 0));
    }

    #[test]
    fn tracker_gives_up_without_a_lock() {
        let mut t = Tracker::default();
        let mut ev = Event::None;
        for _ in 0..WARM_MAX {
            ev = t.observe(Held::RunRight, 10, &[Some(MS_WAIT)], &[Some([0.0, 0.0])], cam(0.0));
        }
        assert_eq!(ev, Event::Fail);
    }

    #[test]
    fn moves_parse() {
        let c = parse("1", Some("fox"), Some("moves"), None, None, None).unwrap().unwrap();
        assert_eq!(c.input, Held::Moves);
        assert_eq!(c.frames, MOVES_FRAMES_MAX);
        assert_eq!(c.moves.len(), MOVES.len());
        assert!(parse("1", Some("fox,marth"), Some("moves"), None, None, None).is_err());
        let c = c.with_moves(Some("jab, fair")).unwrap();
        assert_eq!(c.moves.iter().map(|m| m.name).collect::<Vec<_>>(), ["jab", "fair"]);
        assert!(parse_moves(Some("jab,moonwalk")).is_err());
        let names: std::collections::HashSet<_> = MOVES.iter().map(|m| m.name).collect();
        assert_eq!(names.len(), MOVES.len(), "move names are unique");
    }

    #[test]
    fn move_driver_runs_each_move_once_and_records_its_frames() {
        let mut m = MoveRun::new(vec![move_by_name("jab").unwrap(), move_by_name("nair").unwrap()]);
        assert_eq!(m.pad(false), NEU);
        let mut k = 0;
        let mut step = |m: &mut MoveRun, motion: i32, grounded: bool, facing: f32| {
            k += 1;
            m.observe(k, Some(motion), grounded, facing);
            k
        };
        // facing left: it settles, turns, settles again
        for _ in 0..PRE_WAIT {
            step(&mut m, MS_WAIT, true, -1.0);
        }
        assert_eq!(m.pad(true), st(0, 40, 0));
        step(&mut m, 18, true, 1.0);
        for _ in 0..PRE_WAIT {
            step(&mut m, MS_WAIT, true, 1.0);
        }
        // jab: A for one frame, then neutral until it stands
        assert_eq!(m.pad(true), bt(BA));
        let s = step(&mut m, 44, true, 1.0);
        assert_eq!(m.pad(true), NEU);
        for _ in 0..10 {
            step(&mut m, 44, true, 1.0);
        }
        let e = step(&mut m, MS_WAIT, true, 1.0);
        assert_eq!(m.records.len(), 1);
        assert_eq!((m.records[0].start, m.records[0].end, m.records[0].ok), (s, e, true));
        assert_eq!(m.records[0].motions, [44, MS_WAIT]);
        // nair: jump held until airborne, three neutral frames, then A
        for _ in 0..PRE_WAIT {
            step(&mut m, MS_WAIT, true, 1.0);
        }
        assert_eq!(m.pad(true), bt(BX));
        step(&mut m, 24, true, 1.0);
        assert_eq!(m.pad(true), bt(BX));
        step(&mut m, 25, false, 1.0);
        for _ in 0..3 {
            assert_eq!(m.pad(true), NEU);
            step(&mut m, 25, false, 1.0);
        }
        assert_eq!(m.pad(true), bt(BA));
        step(&mut m, 65, false, 1.0);
        step(&mut m, 42, true, 1.0);
        assert!(!m.done());
        step(&mut m, MS_WAIT, true, 1.0);
        assert!(m.done());
        assert!(m.records[1].air && m.records[1].ok);
        assert!(m.json("fox").contains("\"name\": \"nair\""));
    }

    #[test]
    fn a_move_starts_at_its_first_frame_off_wait() {
        let mut m = MoveRun::new(vec![move_by_name("utilt").unwrap()]);
        let mut k = 0;
        for _ in 0..PRE_WAIT {
            k += 1;
            m.observe(k, Some(MS_WAIT), true, 1.0);
        }
        for _ in 0..6 {
            k += 1;
            m.observe(k, Some(MS_WAIT), true, 1.0);
        }
        k += 1;
        m.observe(k, Some(56), true, 1.0);
        let s = k;
        k += 1;
        m.observe(k, Some(MS_WAIT), true, 1.0);
        assert_eq!((m.records[0].start, m.records[0].end), (s, k));
    }

    #[test]
    fn move_driver_cuts_a_move_that_never_ends_and_skips_one_that_never_starts() {
        let mut m = MoveRun::new(vec![move_by_name("neutral_b").unwrap(), move_by_name("jab").unwrap()]);
        let mut k = 0;
        for _ in 0..PRE_WAIT {
            k += 1;
            m.observe(k, Some(MS_WAIT), true, 1.0);
        }
        for _ in 0..MOVE_MAX {
            k += 1;
            m.observe(k, Some(300), true, 1.0);
        }
        assert_eq!(m.records.len(), 1);
        assert!(!m.records[0].ok);
        // stuck: the shield is tapped now and then, then the move is given up
        let mut nudged = false;
        for _ in 0..PRE_MAX {
            nudged |= m.pad(true) == SHIELD;
            k += 1;
            m.observe(k, Some(300), true, 1.0);
        }
        assert!(nudged);
        assert!(m.done());
        assert_eq!(m.records[1].note, "skipped: the fighter never stood still");
    }
}
