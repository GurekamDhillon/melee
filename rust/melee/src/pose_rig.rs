//! `MELEE_POSE_RIG=1`: a fixed pose rig for frame extraction (silhouette renders, `MELEE_FRAME_DUMP`).
//!
//! Offline only. The run boots straight into a VS match with no menus (the `MELEE_SCENE` launch: every slot human,
//! no timer, no items) and then, each tick:
//! * **Input.** The rig writes the pads of P1..Pn itself, the in-engine way (no OS input, no pad script file):
//!   `run_right` flicks the stick to full right (a dash) and holds it, so each fighter dashes into Run and stays in
//!   Run's loop. A fighter caught walking or standing (a stick already held when the countdown ended) gets the stick
//!   back to neutral for two frames and a fresh flick. `walk_right` holds the stick at half tilt.
//! * **Pin.** After every step each fighter's x is put back on its rig spot (evenly spaced across the stage), so it
//!   runs on the spot. Its ground speed is left alone: Run's animation rate follows it.
//! * **Camera.** Once every fighter has looped its action for a while and the normal camera has settled on the four,
//!   the camera is frozen with the develop mode's debug free camera (`Camera_8003006C`, the "dev flight" camera of
//!   `db/dbcamera.c`): it keeps the current view, and nothing moves it after that (its fly controls are develop-mode
//!   only). From that frame the rig is "locked".
//! * **Frames.** `MELEE_POSE_RIG_FRAMES` (default 600) locked frames run, then the process exits cleanly. A
//!   `MELEE_FRAME_DUMP` only writes locked frames.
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
}

/// `ftCo_MS_*` (ftCommon_MotionState).
const MS_WAIT: i32 = melee_types::ftCo_MS_Wait as i32;
const MS_WALK_SLOW: i32 = melee_types::ftCo_MS_WalkSlow as i32;
const MS_WALK_FAST: i32 = melee_types::ftCo_MS_WalkFast as i32;
const MS_RUN: i32 = melee_types::ftCo_MS_Run as i32;

impl Held {
    pub const NAMES: &'static str = "run_right, walk_right";

    pub fn parse(s: &str) -> Option<Held> {
        match s.trim().to_ascii_lowercase().as_str() {
            "run_right" | "run" => Some(Held::RunRight),
            "walk_right" | "walk" => Some(Held::WalkRight),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Held::RunRight => "run_right",
            Held::WalkRight => "walk_right",
        }
    }
    /// The fighter is in the action this input loops.
    pub fn in_action(self, motion: i32) -> bool {
        match self {
            Held::RunRight => motion == MS_RUN,
            Held::WalkRight => (MS_WALK_SLOW..=MS_WALK_FAST).contains(&motion),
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
}

pub const DEFAULT_CHARS: &str = "fox,marth,falcon,falco";
pub const DEFAULT_FRAMES: u32 = 600;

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
        let frames = match frames.filter(|v| !v.trim().is_empty()) {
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
        Ok(Some(Config { chars, input, stage, frames, xs }))
    }

    /// From `MELEE_POSE_RIG*`; a bad value is logged and leaves the rig off.
    pub fn from_env() -> Option<Config> {
        let v = |k: &str| std::env::var(k).ok();
        match Config::parse(v("MELEE_POSE_RIG").as_deref(), v("MELEE_POSE_RIG_CHARS").as_deref(), v("MELEE_POSE_RIG_INPUT").as_deref(), v("MELEE_POSE_RIG_STAGE").as_deref(), v("MELEE_POSE_RIG_FRAMES").as_deref(), v("MELEE_POSE_RIG_X").as_deref()) {
            Ok(c) => c,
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

/// The rig while a run uses it.
pub struct Rig {
    pub cfg: Config,
    sticks: Vec<Stick>,
    pub tracker: Tracker,
    /// The fighters were put on their spots once (the first pin also resets their previous position).
    placed: Vec<bool>,
    lock_frame: u32,
    done: bool,
}

impl Rig {
    pub fn new(cfg: Config) -> Rig {
        let n = cfg.chars.len();
        log(&format!("on: {} on {}, input {}, {} locked frames, spots {:?}", cfg.chars.join(","), cfg.stage, cfg.input.name(), cfg.frames, cfg.xs));
        Rig { sticks: vec![Stick::default(); n], tracker: Tracker::default(), placed: vec![false; n], lock_frame: 0, done: false, cfg }
    }

    pub fn dump_open(&self) -> bool {
        self.tracker.dump_open(self.cfg.frames)
    }

    /// Before a match step: the rig ports' pads.
    pub fn pads(&mut self, four: &mut [PADStatus; 4]) {
        for i in 0..self.cfg.chars.len() {
            let m = unsafe { fighter(i as i32) }.map(|f| f.motion_id as i32);
            four[i] = self.sticks[i].pad(self.cfg.input, m);
        }
    }

    /// After a match step: measure, then pin, lock the camera, and say when the run is over. Returns true to quit.
    pub fn after_step(&mut self, frame: u32) -> (bool, bool) {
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
        let ev = self.tracker.observe(self.cfg.input, self.cfg.frames, &motions, &pos, cam);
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
                (true, false)
            }
        }
    }

    fn summary(&self, frame: u32) {
        let t = &self.tracker;
        let f = self.cfg.frames;
        let mut ok = t.max_cam_dev <= 0.01;
        let mut ports = Vec::new();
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
    fn tracker_gives_up_without_a_lock() {
        let mut t = Tracker::default();
        let mut ev = Event::None;
        for _ in 0..WARM_MAX {
            ev = t.observe(Held::RunRight, 10, &[Some(MS_WAIT)], &[Some([0.0, 0.0])], cam(0.0));
        }
        assert_eq!(ev, Event::Fail);
    }
}
