//! The director camera (owner approval Dec 11; the melee.rs trailer and Highlights clips): scripted and automatic
//! camera work for `.slp` replay playback (`melee play --replay`) and `melee clip`.
//!
//! **Presentation only.** The pose is applied in the main camera's render callback (`fn_800301D0`, melee_world
//! camera.rs `PRESENT_CAMERA`): the CObj draws one frame with the director's pose and is restored right after the
//! draw. `game_camera`, the logic's CObj, the simulation, its hashes and the replay check are the same with or without
//! a camera script (`--hash-out` with and without it compares row for row).
//!
//! **Frame exact.** Every pose is a pure function of the replay frame being drawn and of Melee's own camera on that
//! frame: keyframes are game frame numbers, interpolation is between camera keys only, subjects come from the file's
//! Post-Frame rows (smoothed by a critically damped spring run over the whole replay once at load), shake is seeded
//! sine noise. One output frame per game tick; nothing here changes the speed. The one exception is the script's
//! `motion` filter (off unless the script asks; the auto-director's scripts do): springs and rate limits run over
//! consecutive drawn frames and start again on any jump, so a seek draws the keys' pose exactly.
//!
//! **The auto-director** (`--camera auto`, `fn plan_shot`) plans each shot offline over its whole window, as a
//! broadcast director does: one framing per segment from the union box of every fighter (plus the knockback path and
//! lead room), every fighter in frame as a hard rule, hysteresis and minimum holds, rate-limited eased moves or a cut,
//! arriving before the first hit and still through every hit freeze, a gentle punch-in on kill hits only. The numbers
//! are `Rules` (`melee director --print-rules`); `melee director --metrics LOG.csv` measures a `--camera-log`.
//!
//! The script (JSON, `--camera-script FILE`):
//! ```json
//! { "version": 1,
//!   "safety": { "min_distance": 35, "min_eye_z": 45, "min_pitch": -15, "max_pitch": 45, "keep_in_frame": true },
//!   "keys": [
//!     { "frame": 600 },                                               // Melee's camera (no override)
//!     { "frame": 660, "target": "midpoint", "zoom": 0.8, "ease": "ease-in-out", "smooth": 10 },
//!     { "frame": 664, "target": "p2", "offset": [0, 4, 0], "distance": 70, "fov": 26, "ease": "cubic",
//!       "shake": { "amp": 1.5, "freq": 9, "frames": 14, "seed": 3 } },
//!     { "frame": 680, "eye": [0, 40, 220], "target": [0, 10, 0], "ease": "hold" },
//!     { "frame": 740, "ease": "ease-in-out" }                         // back to Melee's camera
//!   ] }
//! ```
//! A key starts from Melee's own pose on that frame (target, distance, yaw, pitch, fov) and overrides what it names:
//! `target` (`p1`..`p4` = Slippi port, `midpoint` = the living fighters' middle, `stage` = the camera bounds' middle,
//! or `[x, y, z]`) with `offset` and `smooth` (spring time in frames, subjects only), `distance` or `zoom` (x Melee's
//! distance), `yaw` / `pitch` (degrees, 0 = straight on, pitch > 0 looks down), `fov` (vertical degrees) or
//! `fov_scale`, `roll`, or a world `eye`. A key with none of them is Melee's camera. `ease` is how the camera gets to
//! this key from the previous one: `linear`, `ease-in-out` (default), `ease-in`, `ease-out`, `cubic`, `hold` (stay
//! on the previous key, cut on this frame). Before the first key, and on frames where both ends are Melee's camera,
//! nothing is overridden.
use crate::cosmetics_import::Json;
use std::collections::HashMap;
use std::sync::Mutex;

fn log(m: &str) {
    eprintln!("director: {m}");
}

// ---------------------------------------------------------------------------------------------------------------
// The script

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ease {
    Linear,
    InOut,
    In,
    Out,
    Cubic,
    Hold,
}

impl Ease {
    fn parse(s: &str) -> Option<Ease> {
        Some(match s {
            "linear" => Ease::Linear,
            "ease-in-out" | "smooth" | "inout" => Ease::InOut,
            "ease-in" | "in" => Ease::In,
            "ease-out" | "out" => Ease::Out,
            "cubic" => Ease::Cubic,
            "hold" | "cut" => Ease::Hold,
            _ => return None,
        })
    }
    fn name(self) -> &'static str {
        match self {
            Ease::Linear => "linear",
            Ease::InOut => "ease-in-out",
            Ease::In => "ease-in",
            Ease::Out => "ease-out",
            Ease::Cubic => "cubic",
            Ease::Hold => "hold",
        }
    }
    /// Weight of the next key at `t` in [0, 1).
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Ease::Linear => t,
            Ease::InOut => 0.5 - 0.5 * (std::f32::consts::PI * t).cos(),
            Ease::In => t * t,
            Ease::Out => 1.0 - (1.0 - t) * (1.0 - t),
            Ease::Cubic => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
            Ease::Hold => {
                if t >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Port(usize),
    Midpoint,
    Stage,
    World([f32; 3]),
}

impl Target {
    fn parse(j: &Json) -> Result<Target, String> {
        if let Some(v) = vec3(j) {
            return Ok(Target::World(v));
        }
        match j.str() {
            Some("midpoint") | Some("mid") => Ok(Target::Midpoint),
            Some("stage") => Ok(Target::Stage),
            Some(s) if s.len() == 2 && s.starts_with('p') && (b'1'..=b'4').contains(&s.as_bytes()[1]) => Ok(Target::Port((s.as_bytes()[1] - b'1') as usize)),
            _ => Err(format!("target: want p1..p4, midpoint, stage or [x, y, z], got {j:?}")),
        }
    }
    fn to_json(&self) -> String {
        match self {
            Target::Port(p) => format!("\"p{}\"", p + 1),
            Target::Midpoint => "\"midpoint\"".into(),
            Target::Stage => "\"stage\"".into(),
            Target::World(v) => fmt3(*v),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shake {
    /// World units at the start.
    pub amp: f32,
    /// Cycles per second (at 60 frames).
    pub freq: f32,
    /// How long it lasts (frames); it fades out over them.
    pub frames: u32,
    pub seed: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Key {
    pub frame: i32,
    pub ease: Option<Ease>,
    pub target: Option<Target>,
    pub offset: [f32; 3],
    /// Spring time (frames) for a subject target.
    pub smooth: f32,
    pub eye: Option<[f32; 3]>,
    /// A planned framing: the world box `[left, right, bottom, top]` on the stage plane that the view must hold
    /// (the auto-director's shots). The interest goes to its middle and the distance fits it at the output's aspect;
    /// yaw / pitch / fov stay Melee's unless the key names them. Absolute, so a held box is a still frame whatever
    /// Melee's own camera does.
    pub frame_box: Option<[f32; 4]>,
    pub distance: Option<f32>,
    pub zoom: Option<f32>,
    /// The closest this key's camera comes (after `distance` / `zoom`).
    pub min_distance: Option<f32>,
    pub yaw: Option<f32>,
    pub pitch: Option<f32>,
    pub fov: Option<f32>,
    pub fov_scale: Option<f32>,
    pub roll: Option<f32>,
    pub shake: Option<Shake>,
    /// Free text (the auto-director says why the key is there).
    pub note: Option<String>,
}

impl Key {
    /// Melee's camera, untouched.
    pub fn is_game(&self) -> bool {
        self.target.is_none() && self.eye.is_none() && self.frame_box.is_none() && self.distance.is_none() && self.zoom.is_none() && self.min_distance.is_none() && self.yaw.is_none() && self.pitch.is_none() && self.fov.is_none() && self.fov_scale.is_none() && self.roll.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Safety {
    pub min_distance: f32,
    pub min_eye_z: f32,
    pub min_pitch: f32,
    pub max_pitch: f32,
    pub min_fov: f32,
    pub max_fov: f32,
    /// A fighter out of view: back the camera out until it is in (`frame_all`: every living fighter inside the
    /// stage's camera bounds + `view_margin`, a hard rule; off: at least one).
    pub keep_in_frame: bool,
    pub frame_all: bool,
    /// The view's footprint on the stage plane (z = 0) stays inside the stage's camera bounds grown by this much
    /// (world units; negative = off): past it the backdrop ends and the void shows.
    pub view_margin: f32,
}

impl Default for Safety {
    fn default() -> Self {
        Safety { min_distance: 35.0, min_eye_z: 45.0, min_pitch: -15.0, max_pitch: 45.0, min_fov: 8.0, max_fov: 75.0, keep_in_frame: true, frame_all: true, view_margin: 40.0 }
    }
}

/// How the drawn camera moves between its poses (`"motion"` in the script; zero = off, a hand script's default):
/// zoom (log distance) and the interest are critically damped springs of their own (`zoom_smooth` / `pan_smooth`
/// frames), at most x`max_zoom_rate` per second and `max_pan_rate` view half-heights per second; a `hold` key is a
/// cut (no spring); the entry from and the exit to Melee's camera are eased blends with it (an entry too fast for
/// the limits is a cut, an exit is stretched until it is slow enough), outside the filter. The filter
/// runs over consecutive drawn frames and starts again on any jump (a seek, the next clip).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    pub max_zoom_rate: f32,
    pub max_pan_rate: f32,
    pub zoom_smooth: f32,
    pub pan_smooth: f32,
    /// An exit the limits cannot make within its keys cuts back to Melee's camera at its start instead of drifting
    /// back into Melee's own moving camera.
    pub exit_cut: bool,
    /// Never farther out than this x Melee's own distance on the frame unless a fighter would leave the view (0 = off),
    /// held in a dead band of `cap_band`: the cap steps down to Melee's distance only when Melee comes in by more
    /// than the band (up when it goes out by 1.5x the band), so Melee's own constant zooming does not shake the hold.
    pub max_distance_ratio: f32,
    pub cap_band: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Script {
    pub keys: Vec<Key>,
    pub safety: Safety,
    pub motion: Motion,
    /// Height of a fighter's middle above its Post-Frame position (the rows give the feet).
    pub center_y: f32,
    pub note: Option<String>,
}

fn num(j: &Json) -> Option<f32> {
    if let Json::Num(n) = j { Some(*n as f32) } else { None }
}

fn vec3(j: &Json) -> Option<[f32; 3]> {
    match j {
        Json::Arr(a) if a.len() == 3 => Some([num(&a[0])?, num(&a[1])?, num(&a[2])?]),
        _ => None,
    }
}

fn fmt3(v: [f32; 3]) -> String {
    format!("[{}, {}, {}]", fnum(v[0]), fnum(v[1]), fnum(v[2]))
}

fn fnum(v: f32) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r == r.trunc() { format!("{}", r as i64) } else { format!("{r}") }
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

impl Script {
    pub fn parse(text: &str) -> Result<Script, String> {
        let j = Json::parse(text)?;
        let mut s = Script { center_y: 8.0, ..Default::default() };
        if let Some(v) = j.get("center_y").and_then(num) {
            s.center_y = v;
        }
        s.note = j.get("note").and_then(|v| v.str()).map(str::to_string);
        if let Some(sf) = j.get("safety") {
            let g = |k: &str, d: f32| sf.get(k).and_then(num).unwrap_or(d);
            let d = Safety::default();
            s.safety = Safety {
                min_distance: g("min_distance", d.min_distance),
                min_eye_z: g("min_eye_z", d.min_eye_z),
                min_pitch: g("min_pitch", d.min_pitch),
                max_pitch: g("max_pitch", d.max_pitch),
                min_fov: g("min_fov", d.min_fov),
                max_fov: g("max_fov", d.max_fov),
                view_margin: g("view_margin", d.view_margin),
                keep_in_frame: sf.get("keep_in_frame").map_or(d.keep_in_frame, |v| !matches!(v, Json::Bool(false))),
                frame_all: sf.get("frame_all").map_or(d.frame_all, |v| !matches!(v, Json::Bool(false))),
            };
        }
        if let Some(m) = j.get("motion") {
            let g = |k: &str| m.get(k).and_then(num).unwrap_or(0.0);
            s.motion = Motion { max_zoom_rate: g("max_zoom_rate"), max_pan_rate: g("max_pan_rate"), zoom_smooth: g("zoom_smooth"), pan_smooth: g("pan_smooth"), exit_cut: matches!(m.get("exit_cut"), Some(Json::Bool(true))), max_distance_ratio: g("max_distance_ratio"), cap_band: g("cap_band") };
        }
        let Some(Json::Arr(keys)) = j.get("keys") else { return Err("no \"keys\" array".into()) };
        for (i, k) in keys.iter().enumerate() {
            let e = |m: String| format!("keys[{i}]: {m}");
            let frame = k.get("frame").and_then(num).ok_or_else(|| e("no frame".into()))?;
            let mut key = Key { frame: frame.round() as i32, ..Default::default() };
            if let Some(v) = k.get("ease") {
                key.ease = Some(v.str().and_then(Ease::parse).ok_or_else(|| e(format!("ease {v:?}: want linear, ease-in-out, ease-in, ease-out, cubic or hold")))?);
            }
            if let Some(t) = k.get("target") {
                key.target = Some(Target::parse(t).map_err(e)?);
            }
            if let Some(m) = k.get("mode").and_then(|v| v.str()) {
                if m != "game" && m != "director" {
                    return Err(e(format!("mode {m}: want game or director")));
                }
            }
            let opt3 = |n: &str| -> Result<Option<[f32; 3]>, String> {
                match k.get(n) {
                    None => Ok(None),
                    Some(v) => vec3(v).map(Some).ok_or_else(|| e(format!("{n}: want [x, y, z]"))),
                }
            };
            key.offset = opt3("offset")?.unwrap_or([0.0; 3]);
            key.eye = opt3("eye")?;
            key.frame_box = match k.get("box") {
                None => None,
                Some(Json::Arr(a)) if a.len() == 4 && a.iter().all(|v| num(v).is_some()) => Some([num(&a[0]).unwrap(), num(&a[1]).unwrap(), num(&a[2]).unwrap(), num(&a[3]).unwrap()]),
                Some(_) => return Err(e("box: want [left, right, bottom, top]".into())),
            };
            let f = |n: &str| k.get(n).and_then(num);
            key.smooth = f("smooth").unwrap_or(if matches!(key.target, Some(Target::Port(_)) | Some(Target::Midpoint)) { 8.0 } else { 0.0 }).max(0.0);
            key.distance = f("distance");
            key.zoom = f("zoom");
            key.min_distance = f("min_distance");
            key.yaw = f("yaw");
            key.pitch = f("pitch");
            key.fov = f("fov");
            key.fov_scale = f("fov_scale");
            key.roll = f("roll");
            key.note = k.get("note").and_then(|v| v.str()).map(str::to_string);
            if let Some(sh) = k.get("shake") {
                key.shake = Some(Shake {
                    amp: sh.get("amp").and_then(num).unwrap_or(1.0),
                    freq: sh.get("freq").and_then(num).unwrap_or(8.0),
                    frames: sh.get("frames").and_then(num).unwrap_or(20.0).max(1.0) as u32,
                    seed: sh.get("seed").and_then(num).unwrap_or(1.0) as u32,
                });
            }
            s.keys.push(key);
        }
        // a stable sort: two keys on one frame keep their order (the second wins from that frame on)
        s.keys.sort_by_key(|k| k.frame);
        Ok(s)
    }

    pub fn to_json(&self) -> String {
        let mut o = String::from("{\n  \"version\": 1,\n");
        if let Some(n) = &self.note {
            o += &format!("  \"note\": \"{}\",\n", esc(n));
        }
        let sf = &self.safety;
        o += &format!(
            "  \"center_y\": {},\n  \"safety\": {{ \"min_distance\": {}, \"min_eye_z\": {}, \"min_pitch\": {}, \"max_pitch\": {}, \"min_fov\": {}, \"max_fov\": {}, \"view_margin\": {}, \"keep_in_frame\": {}, \"frame_all\": {} }},\n",
            fnum(self.center_y),
            fnum(sf.min_distance),
            fnum(sf.min_eye_z),
            fnum(sf.min_pitch),
            fnum(sf.max_pitch),
            fnum(sf.min_fov),
            fnum(sf.max_fov),
            fnum(sf.view_margin),
            sf.keep_in_frame,
            sf.frame_all
        );
        let m = &self.motion;
        if *m != Motion::default() {
            o += &format!(
                "  \"motion\": {{ \"max_zoom_rate\": {}, \"max_pan_rate\": {}, \"zoom_smooth\": {}, \"pan_smooth\": {}, \"exit_cut\": {}, \"max_distance_ratio\": {}, \"cap_band\": {} }},\n",
                fnum(m.max_zoom_rate),
                fnum(m.max_pan_rate),
                fnum(m.zoom_smooth),
                fnum(m.pan_smooth),
                m.exit_cut,
                fnum(m.max_distance_ratio),
                fnum(m.cap_band)
            );
        }
        o += "  \"keys\": [\n";
        for (i, k) in self.keys.iter().enumerate() {
            let mut p = vec![format!("\"frame\": {}", k.frame)];
            if let Some(e) = k.ease {
                p.push(format!("\"ease\": \"{}\"", e.name()));
            }
            if let Some(t) = &k.target {
                p.push(format!("\"target\": {}", t.to_json()));
                if k.offset != [0.0; 3] {
                    p.push(format!("\"offset\": {}", fmt3(k.offset)));
                }
                p.push(format!("\"smooth\": {}", fnum(k.smooth)));
            }
            if let Some(v) = k.eye {
                p.push(format!("\"eye\": {}", fmt3(v)));
            }
            if let Some(b) = k.frame_box {
                p.push(format!("\"box\": [{}, {}, {}, {}]", fnum(b[0]), fnum(b[1]), fnum(b[2]), fnum(b[3])));
            }
            for (n, v) in [("distance", k.distance), ("zoom", k.zoom), ("min_distance", k.min_distance), ("yaw", k.yaw), ("pitch", k.pitch), ("fov", k.fov), ("fov_scale", k.fov_scale), ("roll", k.roll)] {
                if let Some(v) = v {
                    p.push(format!("\"{n}\": {}", fnum(v)));
                }
            }
            if let Some(s) = k.shake {
                p.push(format!("\"shake\": {{ \"amp\": {}, \"freq\": {}, \"frames\": {}, \"seed\": {} }}", fnum(s.amp), fnum(s.freq), s.frames, s.seed));
            }
            if let Some(n) = &k.note {
                p.push(format!("\"note\": \"{}\"", esc(n)));
            }
            o += &format!("    {{ {} }}{}\n", p.join(", "), if i + 1 < self.keys.len() { "," } else { "" });
        }
        o += "  ]\n}\n";
        o
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Subjects: the fighters from the Post-Frame rows

/// Dead / not in the match (`ftCo_MS_DeadDown` 0 ..= `ftCo_MS_Sleep` 11): the camera holds where the fighter was.
fn gone(action: u16) -> bool {
    (action as i32) <= melee_types::ftCo_MS_Sleep
}

pub struct Tracks {
    pub first: i32,
    /// Per port, per frame (index frame - first): the fighter's middle, `None` while gone or absent.
    raw: [Vec<Option<[f32; 3]>>; 4],
    /// Smoothed subjects, keyed by (subject, spring time in hundredths of a frame).
    smooth: HashMap<(i32, u32), Vec<[f32; 3]>>,
    /// Where fighters stood on the ground over the whole replay (middles: left, right, bottom, top): the stage the
    /// planner keeps a launched fighter near (`Rules::reach`).
    pub ground: Option<[f32; 4]>,
}

impl Tracks {
    pub fn new(file: &melee_data::slp::Slp, center_y: f32) -> Tracks {
        let mut raw: [Vec<Option<[f32; 3]>>; 4] = Default::default();
        for (port, r) in raw.iter_mut().enumerate() {
            *r = file.post_by_port(port).iter().map(|p| p.filter(|p| !gone(p.action)).map(|p| [p.x, p.y + center_y, 0.0])).collect();
        }
        // grounded rows (the file's airborne flag, or standing at y = 0 before 2.0.0)
        let ground = file.post.iter().filter(|p| !gone(p.action) && p.airborne.map_or(p.y.abs() < 0.5, |a| a == 0)).map(|p| [p.x, p.x, p.y + center_y, p.y + center_y]).reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].max(b[3])]);
        Tracks { first: file.first_frame, raw, smooth: HashMap::new(), ground }
    }

    fn len(&self) -> usize {
        self.raw[0].len()
    }

    pub fn present(&self) -> Vec<usize> {
        (0..4).filter(|&p| self.raw[p].iter().any(Option::is_some)).collect()
    }

    /// The subject's raw position at index `i` (held from the last frame it was there; `None` before it ever was).
    fn raw_at(&self, subj: i32, i: usize) -> Option<[f32; 3]> {
        let held = |p: usize| self.raw[p][..=i.min(self.len().saturating_sub(1))].iter().rev().flatten().next().copied();
        if subj >= 0 {
            return held(subj as usize);
        }
        // midpoint: the living fighters' middle; with nobody alive, the last held positions
        let live: Vec<[f32; 3]> = (0..4).filter_map(|p| self.raw[p].get(i).copied().flatten()).collect();
        let pts = if live.is_empty() { (0..4).filter(|&p| self.raw[p].iter().any(Option::is_some)).filter_map(held).collect() } else { live };
        if pts.is_empty() {
            return None;
        }
        let n = pts.len() as f32;
        Some([pts.iter().map(|p| p[0]).sum::<f32>() / n, pts.iter().map(|p| p[1]).sum::<f32>() / n, 0.0])
    }

    /// Run the spring for (subject, time) over the whole replay once (a pure function of the frame afterwards).
    fn prepare(&mut self, subj: i32, smooth: f32) {
        let k = (subj, (smooth * 100.0).round() as u32);
        if self.smooth.contains_key(&k) || self.len() == 0 {
            return;
        }
        let n = self.len();
        let first_seen = (0..n).find_map(|i| self.raw_at(subj, i)).unwrap_or([0.0; 3]);
        let mut x = first_seen;
        let mut v = [0.0f32; 3];
        let omega = if smooth > 0.0 { 4.0 / smooth } else { 0.0 };
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let t = self.raw_at(subj, i).unwrap_or(x);
            if omega == 0.0 {
                x = t;
            } else {
                // the critically damped spring's exact step (dt = 1 frame)
                let ex = (-omega).exp();
                for a in 0..3 {
                    let y = x[a] - t[a];
                    let c = v[a] + omega * y;
                    x[a] = t[a] + (y + c) * ex;
                    v[a] = (v[a] - omega * c) * ex;
                }
            }
            out.push(x);
        }
        self.smooth.insert(k, out);
    }

    pub fn at(&self, subj: i32, smooth: f32, frame: i32) -> Option<[f32; 3]> {
        let i = (frame - self.first).clamp(0, self.len() as i32 - 1) as usize;
        self.smooth.get(&(subj, (smooth * 100.0).round() as u32)).and_then(|v| v.get(i).copied()).or_else(|| self.raw_at(subj, i))
    }

    /// The living fighters at this frame (for the framing check).
    pub fn alive(&self, frame: i32) -> Vec<[f32; 3]> {
        let i = frame - self.first;
        if i < 0 || i as usize >= self.len() {
            return Vec::new();
        }
        (0..4).filter_map(|p| self.raw[p][i as usize]).collect()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Evaluation

/// A camera in orbit terms: the interest, then the eye at `dist` along yaw / pitch (degrees) from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    pub target: [f32; 3],
    pub dist: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub fov: f32,
    pub roll: f32,
}

impl Orbit {
    pub fn from_eye(eye: [f32; 3], target: [f32; 3], fov: f32, roll: f32) -> Orbit {
        let d = [eye[0] - target[0], eye[1] - target[1], eye[2] - target[2]];
        let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-3);
        Orbit { target, dist, yaw: d[0].atan2(d[2]).to_degrees(), pitch: (d[1] / dist).clamp(-1.0, 1.0).asin().to_degrees(), fov, roll }
    }
    pub fn eye(&self) -> [f32; 3] {
        let (y, p) = (self.yaw.to_radians(), self.pitch.to_radians());
        [self.target[0] + self.dist * y.sin() * p.cos(), self.target[1] + self.dist * p.sin(), self.target[2] + self.dist * y.cos() * p.cos()]
    }
    pub fn lerp(&self, b: &Orbit, w: f32) -> Orbit {
        let l = |a: f32, b: f32| a + (b - a) * w;
        let mut dy = b.yaw - self.yaw;
        while dy > 180.0 {
            dy -= 360.0;
        }
        while dy < -180.0 {
            dy += 360.0;
        }
        Orbit {
            target: [l(self.target[0], b.target[0]), l(self.target[1], b.target[1]), l(self.target[2], b.target[2])],
            // distance in log space: a push-in reads as an even move
            dist: (self.dist.ln() + (b.dist.ln() - self.dist.ln()) * w).exp(),
            yaw: self.yaw + dy * w,
            pitch: l(self.pitch, b.pitch),
            fov: l(self.fov, b.fov),
            roll: l(self.roll, b.roll),
        }
    }
}

/// The stage's camera bounds (left, right, top, bottom) on the running engine.
fn stage_bounds() -> [f32; 4] {
    let b = unsafe { &(*std::ptr::addr_of!(melee_world::tu::ground::stage_info)).cam_info.cam_bounds };
    [b.left, b.right, b.top, b.bottom]
}

pub struct Director {
    pub script: Script,
    pub tracks: Tracks,
    /// The framing / safety numbers per drawn frame.
    pub stats: Vec<FrameStat>,
    pub csv: Option<std::io::BufWriter<std::fs::File>>,
    /// The output's aspect (the framing check's horizontal extent).
    pub aspect: f32,
    /// The motion filter's state (consecutive drawn frames only).
    filt: Option<Filt>,
    /// The last drawn frame's pose (a frame drawn twice draws the same).
    last: Option<(i32, melee_world::tu::camera::PresentPose, bool)>,
    /// An entry the limits could not make in time is a cut: the camera is on the arriving key until its frame.
    cut_entry: Option<usize>,
    /// The exit being drawn: (its held key, its first frame, its length after the limits).
    exit: Option<(usize, i32, i32)>,
    /// The entry being drawn: (its game key, Melee's pose on its first frame).
    entry_from: Option<(usize, Orbit)>,
    /// Inside one held framing (between two equal box keys) the guard only ever widens: (the key, the distance).
    ratchet: Option<(usize, f32)>,
    /// The distance cap held in a dead band (Melee's own distance moves all the time; the cap steps only when it
    /// leaves the band), and the slide inside a held framing held in a dead zone.
    cap_hold: Option<f32>,
    slide: Option<[f32; 2]>,
}

/// The drawn camera's state between frames: log distance and the interest, each with its velocity (per frame).
#[derive(Clone, Copy, Debug)]
struct Filt {
    frame: i32,
    ld: f32,
    vld: f32,
    t: [f32; 3],
    vt: [f32; 3],
}

/// The critically damped spring's exact step (dt = 1 frame) of `x` (velocity `v`) toward `goal`, `smooth` frames to
/// settle (0 = there at once).
fn spring(x: &mut f32, v: &mut f32, goal: f32, smooth: f32) {
    if smooth <= 0.0 {
        *v = goal - *x;
        *x = goal;
        return;
    }
    let omega = 4.0 / smooth;
    let ex = (-omega).exp();
    let y = *x - goal;
    let c = *v + omega * y;
    *x = goal + (y + c) * ex;
    *v = (*v - omega * c) * ex;
}

impl Filt {
    fn at(frame: i32, o: &Orbit) -> Filt {
        Filt { frame, ld: o.dist.max(1e-3).ln(), vld: 0.0, t: o.target, vt: [0.0; 3] }
    }
    /// One frame toward `goal` within the limits.
    fn step(&mut self, goal: &Orbit, m: &Motion, frame: i32) {
        self.frame = frame;
        let (ld0, t0) = (self.ld, self.t);
        spring(&mut self.ld, &mut self.vld, goal.dist.max(1e-3).ln(), m.zoom_smooth);
        if m.max_zoom_rate > 1.0 {
            let lim = m.max_zoom_rate.ln() / 60.0;
            let d = (self.ld - ld0).clamp(-lim, lim);
            self.ld = ld0 + d;
            self.vld = d;
        }
        for a in 0..3 {
            spring(&mut self.t[a], &mut self.vt[a], goal.target[a], m.pan_smooth);
        }
        if m.max_pan_rate > 0.0 {
            let h = self.ld.exp() * (goal.fov.to_radians() / 2.0).tan();
            let lim = m.max_pan_rate * h / 60.0;
            let d = [self.t[0] - t0[0], self.t[1] - t0[1], self.t[2] - t0[2]];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if l > lim {
                for a in 0..3 {
                    self.t[a] = t0[a] + d[a] * lim / l;
                    self.vt[a] = d[a] * lim / l;
                }
            }
        }
    }
    fn orbit(&self, goal: &Orbit) -> Orbit {
        Orbit { target: self.t, dist: self.ld.exp(), ..*goal }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameStat {
    pub frame: i32,
    pub directed: bool,
    /// Living fighters, and how many of them are in view.
    pub alive: u8,
    pub in_view: u8,
    /// The ones the framing must hold (inside the stage's camera bounds + the view margin), and how many are in view.
    pub framed: u8,
    pub framed_in: u8,
    pub eye: [f32; 3],
    pub target: [f32; 3],
    pub fov: f32,
    pub eye_z: f32,
    pub dist: f32,
    /// Melee's own camera distance on the frame.
    pub game_dist: f32,
    pub guarded: bool,
}

/// Is the point inside the view (with a small margin) of a camera at `eye` looking at `target`?
pub fn in_view(eye: [f32; 3], target: [f32; 3], fov: f32, aspect: f32, p: [f32; 3]) -> bool {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let norm = |a: [f32; 3]| {
        let l = dot(a, a).sqrt().max(1e-6);
        [a[0] / l, a[1] / l, a[2] / l]
    };
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let f = norm(sub(target, eye));
    let r = norm(cross(f, [0.0, 1.0, 0.0]));
    let u = cross(r, f);
    let d = sub(p, eye);
    let z = dot(d, f);
    if z <= 1.0 {
        return false;
    }
    let th = (fov.to_radians() / 2.0).tan() * 0.95;
    (dot(d, u) / z).abs() <= th && (dot(d, r) / z).abs() <= th * aspect
}

impl Director {
    pub fn new(script: Script, file: &melee_data::slp::Slp) -> Director {
        let mut tracks = Tracks::new(file, script.center_y);
        for k in &script.keys {
            match k.target {
                Some(Target::Port(p)) => tracks.prepare(p as i32, k.smooth),
                Some(Target::Midpoint) => tracks.prepare(-1, k.smooth),
                _ => {}
            }
        }
        Director { script, tracks, stats: Vec::new(), csv: None, aspect: 16.0 / 9.0, filt: None, last: None, cut_entry: None, exit: None, entry_from: None, ratchet: None, cap_hold: None, slide: None }
    }

    fn subject(&self, t: &Target, smooth: f32, frame: i32, game: &Orbit) -> [f32; 3] {
        let p = match t {
            Target::World(v) => return *v,
            Target::Stage => {
                let b = stage_bounds();
                return [(b[0] + b[1]) / 2.0, (b[2] + b[3]) / 2.0, 0.0];
            }
            Target::Port(p) => self.tracks.at(*p as i32, smooth, frame),
            Target::Midpoint => self.tracks.at(-1, smooth, frame),
        };
        let Some(mut p) = p else { return game.target };
        // a fighter flying off to the blast zone pulls the camera no further than the stage's camera bounds
        let b = stage_bounds();
        if b[1] > b[0] && b[2] > b[3] {
            p[0] = p[0].clamp(b[0] - 20.0, b[1] + 20.0);
            p[1] = p[1].clamp(b[3] - 20.0, b[2] + 20.0);
        }
        p
    }

    /// One key's pose on `frame`, from Melee's pose on that frame.
    fn key_pose(&self, k: &Key, frame: i32, game: &Orbit) -> Orbit {
        let mut o = *game;
        if let Some(t) = &k.target {
            let s = self.subject(t, k.smooth, frame, game);
            o.target = [s[0] + k.offset[0], s[1] + k.offset[1], s[2] + k.offset[2]];
        }
        if let Some(e) = k.eye {
            o = Orbit::from_eye(e, o.target, o.fov, o.roll);
        }
        if let Some(d) = k.distance {
            o.dist = d;
        }
        if let Some(z) = k.zoom {
            o.dist *= z;
        }
        if let Some(m) = k.min_distance {
            o.dist = o.dist.max(m);
        }
        if let Some(v) = k.yaw {
            o.yaw = v;
        }
        if let Some(v) = k.pitch {
            o.pitch = v;
        }
        if let Some(v) = k.fov {
            o.fov = v;
        }
        if let Some(v) = k.fov_scale {
            o.fov *= v;
        }
        if let Some(b) = k.frame_box {
            // the planned framing: the box's middle, at the distance that holds it at this fov and the output's aspect
            o.target = [(b[0] + b[1]) / 2.0, (b[2] + b[3]) / 2.0, 0.0];
            o.dist = fit_distance(b, o.fov, self.aspect);
            if let Some(m) = k.min_distance {
                o.dist = o.dist.max(m);
            }
        }
        if let Some(v) = k.roll {
            o.roll = v;
        }
        o
    }

    /// The seeded shake offset (camera right / up, world units) of every key shaking on this frame.
    fn shake(&self, frame: i32) -> (f32, f32) {
        let (mut x, mut y) = (0.0f32, 0.0f32);
        for k in &self.script.keys {
            let Some(s) = k.shake else { continue };
            let age = frame - k.frame;
            if age < 0 || age >= s.frames as i32 {
                continue;
            }
            let fade = 1.0 - age as f32 / s.frames as f32;
            let t = age as f32 / 60.0;
            // three incommensurate sines per axis, phases from the seed: smooth, deterministic, never repeating soon
            let ph = |i: u32| {
                let h = (s.seed.wrapping_mul(2654435761).wrapping_add(i.wrapping_mul(40503))) ^ 0x9E37_79B9;
                (h % 6283) as f32 / 1000.0
            };
            let w = std::f32::consts::TAU * s.freq;
            x += s.amp * fade * ((w * t + ph(0)).sin() * 0.6 + (w * 1.73 * t + ph(1)).sin() * 0.3 + (w * 2.91 * t + ph(2)).sin() * 0.1);
            y += s.amp * fade * ((w * 1.11 * t + ph(3)).sin() * 0.6 + (w * 1.91 * t + ph(4)).sin() * 0.3 + (w * 3.07 * t + ph(5)).sin() * 0.1);
        }
        (x, y)
    }

    /// The keys' pose on `frame` (`None` = Melee's camera untouched) and whether a `hold` key cuts on this frame.
    fn keyed(&self, frame: i32, game: &Orbit) -> (Option<Orbit>, bool) {
        let keys = &self.script.keys;
        let cut = keys.iter().any(|k| k.frame == frame && k.ease == Some(Ease::Hold));
        let Some(i) = keys.iter().rposition(|k| k.frame <= frame) else { return (None, cut) };
        let a = &keys[i];
        let o = match keys.get(i + 1) {
            None => (!a.is_game()).then(|| self.key_pose(a, frame, game)),
            Some(b) => {
                let t = (frame - a.frame) as f32 / (b.frame - a.frame).max(1) as f32;
                let w = b.ease.unwrap_or(Ease::InOut).at(t);
                // wholly on Melee's camera: nothing overridden (the frame draws exactly as without a script)
                if (a.is_game() && b.is_game()) || (a.is_game() && w <= 0.0) || (b.is_game() && w >= 1.0) {
                    None
                } else {
                    let pa = self.key_pose(a, frame, game);
                    let pb = self.key_pose(b, frame, game);
                    Some(pa.lerp(&pb, w))
                }
            }
        };
        (o, cut)
    }

    /// The safety rules on a pose: pitch, fov, the closest distance, and the stage envelope (the view's footprint
    /// fits inside the camera bounds + view_margin: closer, then slid in).
    fn safe(&self, mut o: Orbit) -> Orbit {
        let sf = self.script.safety;
        o.pitch = o.pitch.clamp(sf.min_pitch, sf.max_pitch);
        o.fov = o.fov.clamp(sf.min_fov, sf.max_fov);
        o.dist = o.dist.max(sf.min_distance);
        let b = stage_bounds();
        if sf.view_margin >= 0.0 && b[1] > b[0] && b[2] > b[3] {
            let (l, r, t, bt) = (b[0] - sf.view_margin, b[1] + sf.view_margin, b[2] + sf.view_margin, b[3] - sf.view_margin);
            let th = (o.fov.to_radians() / 2.0).tan();
            let fit = |o: &Orbit| {
                let z = o.eye()[2].max(1.0);
                (z * th * self.aspect, z * th)
            };
            let (hw, hh) = fit(&o);
            let k = ((r - l) / (2.0 * hw)).min((t - bt) / (2.0 * hh)).min(1.0);
            if k < 1.0 {
                o.dist *= k;
            }
            let (hw, hh) = fit(&o);
            // the footprint's middle is the interest (on the stage plane): slide it inside
            o.target[0] = o.target[0].clamp(l + hw, (r - hw).max(l + hw));
            o.target[1] = o.target[1].clamp(bt + hh, (t - hh).max(bt + hh));
        }
        o
    }

    /// The hard framing rule on a pose: re-centre toward the fighters, then dolly out (in small steps), until every
    /// fighter the framing must hold is in view (or one, without `frame_all`). True when it moved.
    fn guard(&self, o: &mut Orbit, framed: &[[f32; 3]]) -> bool {
        let sf = self.script.safety;
        if !sf.keep_in_frame || framed.is_empty() {
            return false;
        }
        let ok = |o: &Orbit| {
            let eye = self.place(o);
            let v = |p: &[f32; 3]| in_view(eye, o.target, o.fov, self.aspect, *p);
            if sf.frame_all { framed.iter().all(v) } else { framed.iter().any(v) }
        };
        let mut moved = false;
        let bb = framed.iter().fold([f32::MAX, f32::MIN, f32::MAX, f32::MIN], |b, p| [b[0].min(p[0]), b[1].max(p[0]), b[2].min(p[1]), b[3].max(p[1])]);
        let c = [(bb[0] + bb[1]) / 2.0, (bb[2] + bb[3]) / 2.0];
        // as Melee's own camera does: toward the fighters' middle first (as little as fits), then out only as far as
        // still needed
        let t0 = o.target;
        for i in 1..=10 {
            if ok(o) {
                break;
            }
            moved = true;
            let w = i as f32 / 10.0;
            o.target[0] = t0[0] + (c[0] - t0[0]) * w;
            o.target[1] = t0[1] + (c[1] - t0[1]) * w;
        }
        for _ in 0..120 {
            if ok(o) {
                break;
            }
            moved = true;
            o.dist *= 1.015;
        }
        moved
    }

    /// The distance cap: never farther out than `max_distance_ratio` x Melee's own distance (the guard may still
    /// widen it for a fighter).
    fn capped(&self, mut o: Orbit, game: &Orbit) -> Orbit {
        let m = self.script.motion.max_distance_ratio;
        if m > 0.0 {
            o.dist = o.dist.min(game.dist * m).max(self.script.safety.min_distance);
        }
        o
    }

    /// The eye of a pose, kept in front of the stage plane.
    fn place(&self, o: &Orbit) -> [f32; 3] {
        let mut e = o.eye();
        e[2] = e[2].max(self.script.safety.min_eye_z);
        e
    }

    /// The fighters the framing must hold on `frame`: the living ones inside the stage's camera bounds (one flying
    /// out to the blast zone leaves the frame as it leaves Melee's own camera).
    fn framed_set(&self, frame: i32) -> Vec<[f32; 3]> {
        let b = stage_bounds();
        // the camera bounds themselves: what Melee's own camera keeps in view (the envelope lets the view reach past them)
        let m = 0.0;
        let ok = b[1] > b[0] && b[2] > b[3];
        self.tracks.alive(frame).into_iter().filter(|p| !ok || (p[0] >= b[0] - m && p[0] <= b[1] + m && p[1] >= b[3] - m && p[1] <= b[2] + m)).collect()
    }

    /// The pose for `frame` given Melee's (`pose` in, the director's out). False = draw Melee's camera unchanged.
    pub fn eval(&mut self, frame: i32, pose: &mut melee_world::tu::camera::PresentPose) -> bool {
        if let Some((f, p, d)) = self.last {
            if f == frame {
                if d {
                    *pose = p;
                }
                return d;
            }
        }
        let game = Orbit::from_eye(pose.eye, pose.interest, pose.fov, pose.roll);
        let (mut keyed, mut cut) = self.keyed(frame, &game);
        let mv = self.script.motion;
        let keys = &self.script.keys;
        let i = keys.iter().rposition(|k| k.frame <= frame);
        // frames an eased move between two poses takes within the limits (its peak is pi/2 x its mean)
        let need = |a: &Orbit, b: &Orbit| {
            if mv.max_zoom_rate <= 1.0 {
                return 0.0;
            }
            let zoom = (a.dist / b.dist).ln().abs() / mv.max_zoom_rate.ln();
            let h = a.dist.min(b.dist) * (a.fov.to_radians() / 2.0).tan();
            let pan = if mv.max_pan_rate > 0.0 { ((a.target[0] - b.target[0]).powi(2) + (a.target[1] - b.target[1]).powi(2)).sqrt() / (mv.max_pan_rate * h) } else { 0.0 };
            std::f32::consts::FRAC_PI_2 * zoom.max(pan) * 60.0
        };
        // entry and exit blend with Melee's camera, which moves on its own: no filter there (the limits would only
        // chase Melee); their length comes from the limits instead
        let mut blend = false;
        // the first frame of an entry: when the move to the arriving framing would break the limits before its key,
        // cut to that framing now and hold it (a cut, never a faster move)
        let entering = i.filter(|&i| keys[i].is_game() && keys.get(i + 1).is_some_and(|b| !b.is_game() && b.ease != Some(Ease::Hold)));
        if self.cut_entry.is_some() && self.cut_entry != entering.map(|i| i + 1) {
            self.cut_entry = None;
        }
        if self.entry_from.is_some_and(|(e, _)| Some(e) != entering) {
            self.entry_from = None;
        }
        if let Some(e) = entering {
            blend = true;
            // blend from Melee's pose as the entry starts, held still (Melee's own motion stays out of the move)
            if self.entry_from.is_none() {
                self.entry_from = Some((e, self.safe(game)));
            }
            if let Some((_, g0)) = self.entry_from {
                let (a, b) = (&keys[e], &keys[e + 1]);
                let w = b.ease.unwrap_or(Ease::InOut).at((frame - a.frame) as f32 / (b.frame - a.frame).max(1) as f32);
                keyed = Some(g0.lerp(&self.key_pose(b, frame, &game), w));
            }
            let fresh = self.filt.is_none_or(|f| f.frame != frame - 1);
            if fresh && self.cut_entry.is_none() {
                let b = &keys[e + 1];
                let pb = self.capped(self.safe(self.key_pose(b, frame, &game)), &game);
                if need(&pb, &self.safe(game)) + mv.zoom_smooth.max(mv.pan_smooth) > (b.frame - frame) as f32 {
                    self.cut_entry = Some(e + 1);
                    cut = true;
                }
            }
        }
        if let Some(j) = self.cut_entry {
            keyed = Some(self.key_pose(&keys[j], frame, &game));
            blend = false;
        }
        // an exit: from the held framing back to Melee's camera, stretched past its key when the limits need longer
        let exiting = i.filter(|&i| !keys[i].is_game() && keys.get(i + 1).is_some_and(|b| b.is_game()));
        if let Some(x) = exiting {
            if self.exit.is_none_or(|e| e.0 != x) {
                let pa = self.capped(self.safe(self.key_pose(&keys[x], frame, &game)), &game);
                let planned = (keys[x + 1].frame - keys[x].frame) as f32;
                let n = need(&pa, &self.safe(game));
                // len 0: a cut back to Melee's camera
                let len = if mv.exit_cut && n > planned { 0 } else { planned.max(n).ceil() as i32 };
                self.exit = Some((x, keys[x].frame, len));
            }
        }
        match self.exit {
            Some((x, start, 0)) if (i == Some(x) || (i == Some(x + 1) && entering.is_none())) && frame >= start && frame <= keys[x + 1].frame => {
                keyed = None;
            }
            Some((x, start, len)) if (i == Some(x) || (i == Some(x + 1) && entering.is_none())) && frame >= start && frame < start + len => {
                let w = keys[x + 1].ease.unwrap_or(Ease::InOut).at((frame - start) as f32 / len as f32);
                keyed = Some(self.key_pose(&keys[x], frame, &game).lerp(&game, w));
                blend = true;
            }
            Some(_) => self.exit = None,
            None => {}
        }
        let (sx, sy) = self.shake(frame);
        let framed = self.framed_set(frame);
        // the goal itself holds every fighter (the filter never pulls in against the hard rule)
        let mut pre_guard = false;
        let held = i.filter(|&i| !blend && self.cut_entry.is_none() && keys[i].frame_box.is_some() && keys.get(i + 1).is_some_and(|b| b.frame_box == keys[i].frame_box && b.ease != Some(Ease::Hold)));
        if self.ratchet.is_some_and(|(k, _)| Some(k) != held) {
            self.ratchet = None;
        }
        let mut desired = keyed.or((sx != 0.0 || sy != 0.0).then_some(game)).map(|o| self.safe(o));
        // the cap in a dead band: step down to Melee's distance when Melee comes in past the band, up when it goes out
        // past 1.5x the band; between steps the cap holds still
        if desired.is_none() {
            self.cap_hold = None;
            self.slide = None;
        }
        if let (Some(o), true) = (desired.as_mut(), mv.max_distance_ratio > 0.0) {
            let m = game.dist * mv.max_distance_ratio;
            let band = mv.cap_band.max(0.0);
            let c = match self.cap_hold {
                Some(c) if m * (1.0 + band) >= c && m <= c * (1.0 + 1.5 * band) => c,
                _ => m,
            };
            self.cap_hold = Some(c);
            o.dist = o.dist.min(c).max(self.script.safety.min_distance);
        }
        if let (Some(o), Some(b)) = (desired.as_mut(), held.and_then(|k| keys[k].frame_box)) {
            // the cap left the view smaller than the held framing: slide it inside the framing to keep the fighters in
            // its middle (a pan within the framing, no zoom; the filter limits its speed)
            if o.dist < fit_distance(b, o.fov, self.aspect) * 0.999 && !framed.is_empty() {
                let bb = framed.iter().fold([f32::MAX, f32::MIN, f32::MAX, f32::MIN], |q, p| [q[0].min(p[0]), q[1].max(p[0]), q[2].min(p[1]), q[3].max(p[1])]);
                let hh = o.dist * (o.fov.to_radians() / 2.0).tan() * 0.95;
                let hw = hh * self.aspect;
                let slide = |c: f32, lo: f32, hi: f32, half: f32| if hi - lo > 2.0 * half { c.clamp(lo + half, hi - half) } else { (lo + hi) / 2.0 };
                let want = [slide((bb[0] + bb[1]) / 2.0, b[0], b[1], hw), slide((bb[2] + bb[3]) / 2.0, b[2], b[3], hh)];
                // a dead zone: the view stays put while the fighters' middle is within 30% of it
                let at = match self.slide {
                    Some(p) if (want[0] - p[0]).abs() < 0.3 * hw && (want[1] - p[1]).abs() < 0.3 * hh => p,
                    _ => want,
                };
                self.slide = Some(at);
                o.target[0] = at[0];
                o.target[1] = at[1];
            }
        }
        if let Some(o) = desired.as_mut() {
            // the ratchet is the guard's own earlier widening (counted as guarded)
            // it lets go at half the zoom limit (back in smoothly once the fighter is back, no flicker)
            if let (Some((_, d)), true) = (self.ratchet.as_mut(), mv.max_zoom_rate > 1.0) {
                *d *= (-mv.max_zoom_rate.ln() / 120.0).exp();
            }
            let ratcheted = self.ratchet.is_some_and(|(_, d)| d > o.dist);
            if let Some((_, d)) = self.ratchet {
                o.dist = o.dist.max(d);
            }
            pre_guard = self.guard(o, &framed) || ratcheted;
            if let Some(k) = held.filter(|_| pre_guard) {
                self.ratchet = Some((k, o.dist));
            }
        }
        // the motion filter between planned framings: springs + rate limits over consecutive frames; a cut, a blend
        // with Melee's camera or a fresh start is exact (and the filter starts again from it)
        let prev = self.filt.take().filter(|f| f.frame == frame - 1);
        let o = match (desired, prev) {
            (Some(d), Some(mut f)) if !cut && !blend => {
                f.step(&d, &mv, frame);
                self.filt = Some(f);
                Some(f.orbit(&d))
            }
            (Some(d), p) => {
                let mut f = Filt::at(frame, &d);
                // keep the blend's own speed, so the filter takes over without a jolt
                if let Some(p) = p.filter(|_| !cut) {
                    f.vld = f.ld - p.ld;
                    f.vt = [f.t[0] - p.t[0], f.t[1] - p.t[1], f.t[2] - p.t[2]];
                }
                self.filt = Some(f);
                Some(d)
            }
            (None, _) => None,
        };
        let directed = o.is_some();
        let alive = self.tracks.alive(frame);
        let mut guarded = pre_guard;
        let (eye, target, fov, roll) = match o {
            Some(mut o) => {
                // the filtered pose may lag a fighter: the hard rule again, and the filter goes on from there
                let post = self.guard(&mut o, &framed);
                guarded |= post;
                if post {
                    if let Some(k) = held {
                        self.ratchet = Some((k, self.ratchet.map_or(o.dist, |(_, d)| d.max(o.dist))));
                    }
                    if let Some(f) = self.filt.as_mut() {
                        f.ld = f.ld.max(o.dist.ln());
                        f.vld = f.vld.max(0.0);
                        f.t = o.target;
                    }
                }
                let eye = self.place(&o);
                // shake: the eye and the interest move together along the camera's right and up
                let (sx, sy) = if desired.is_some() { (sx, sy) } else { (0.0, 0.0) };
                let f = {
                    let d = [o.target[0] - eye[0], o.target[1] - eye[1], o.target[2] - eye[2]];
                    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
                    [d[0] / l, d[1] / l, d[2] / l]
                };
                let r = {
                    let c = [-f[2], 0.0, f[0]];
                    let l = (c[0] * c[0] + c[2] * c[2]).sqrt().max(1e-6);
                    [c[0] / l, 0.0, c[2] / l]
                };
                let off = [r[0] * sx, sy, r[2] * sx];
                ([eye[0] + off[0], eye[1] + off[1], eye[2] + off[2]], [o.target[0] + off[0], o.target[1] + off[1], o.target[2] + off[2]], o.fov, o.roll)
            }
            None => (pose.eye, pose.interest, pose.fov, pose.roll),
        };
        let in_n = alive.iter().filter(|&&p| in_view(eye, target, fov, self.aspect, p)).count();
        let fr_n = framed.iter().filter(|&&p| in_view(eye, target, fov, self.aspect, p)).count();
        let d = [eye[0] - target[0], eye[1] - target[1], eye[2] - target[2]];
        self.stats.push(FrameStat {
            frame,
            directed,
            alive: alive.len() as u8,
            in_view: in_n as u8,
            framed: framed.len() as u8,
            framed_in: fr_n as u8,
            eye,
            target,
            fov,
            eye_z: eye[2],
            dist: (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt(),
            game_dist: game.dist,
            guarded,
        });
        if let Some(w) = self.csv.as_mut() {
            use std::io::Write;
            let _ = writeln!(
                w,
                "{frame},{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{},{},{},{},{}",
                directed as u8, pose.eye[0], pose.eye[1], pose.eye[2], pose.interest[0], pose.interest[1], pose.interest[2], pose.fov, eye[0], eye[1], eye[2], target[0], target[1], target[2], fov, alive.len(), in_n, guarded as u8, framed.len(), fr_n
            );
            // whole rows on disk even when the playback window is closed mid-replay
            if frame % 60 == 0 {
                let _ = w.flush();
            }
        }
        let out = melee_world::tu::camera::PresentPose { eye, interest: target, fov, roll };
        self.last = Some((frame, out, directed));
        if !directed {
            return false;
        }
        *pose = out;
        true
    }

    /// The framing / safety summary over [from, to].
    pub fn summary(&self, from: i32, to: i32) -> String {
        let s: Vec<&FrameStat> = self.stats.iter().filter(|s| s.frame >= from && s.frame <= to).collect();
        let lost: Vec<i32> = s.iter().filter(|s| s.alive > 0 && s.in_view == 0).map(|s| s.frame).collect();
        let partial = s.iter().filter(|s| s.alive > 1 && s.in_view > 0 && s.in_view < s.alive).count();
        let directed = s.iter().filter(|s| s.directed).count();
        let guarded = s.iter().filter(|s| s.guarded).count();
        let min_z = s.iter().filter(|s| s.directed).map(|s| s.eye_z).fold(f32::INFINITY, f32::min);
        let min_d = s.iter().filter(|s| s.directed).map(|s| s.dist).fold(f32::INFINITY, f32::min);
        format!(
            "DIRCAM frames {from}..{to}: {} drawn, {directed} directed, every fighter in view on {}, one of two on {partial}, none on {} {:?}; keep-in-frame pushed out {guarded}; directed min eye z {:.1} (safety {}), min distance {:.1}",
            s.len(),
            s.iter().filter(|s| s.alive > 0 && s.in_view == s.alive).count(),
            lost.len(),
            &lost[..lost.len().min(8)],
            if min_z.is_finite() { min_z } else { 0.0 },
            self.script.safety.min_eye_z,
            if min_d.is_finite() { min_d } else { 0.0 },
        ) + &format!("; motion: {}", metrics(&s.iter().map(|s| **s).collect::<Vec<_>>()))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The motion metrics (the GPU box's numbers, from a camera log or the drawn frames)

/// How the directed camera moved: zoom speed (x per second, from the eye-interest distance), reversals, cuts and
/// framing, over consecutive directed frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    pub frames: usize,
    pub directed: usize,
    /// Single-frame jumps (a zoom of over x1.25 or an interest move of over 0.3 view half-heights in one frame): cuts,
    /// left out of the speeds.
    pub cuts: usize,
    pub zoom_p50: f32,
    pub zoom_p95: f32,
    pub zoom_max: f32,
    /// Share of directed frames zooming faster than x1.4 per second.
    pub fast_share: f32,
    /// Zoom direction changes (moves slower than x1.02 per second do not count as a direction).
    pub reversals: usize,
    pub reversals_per_10s: f32,
    /// The interest's speed (view half-heights per second), p95 and max.
    pub pan_p95: f32,
    pub pan_max: f32,
    /// Directed frames with a living fighter out of view: any (`out_all`), and one the framing must hold (`out_framed`,
    /// the off-blast-zone exemption; the same as `out_all` for a log without the column).
    pub out_all: f32,
    pub out_framed: f32,
    /// The drawn distance over Melee's own (directed frames): median, p90, max, and the share farther than Melee.
    pub ratio_p50: f32,
    pub ratio_p90: f32,
    pub ratio_max: f32,
    pub farther: f32,
}

impl std::fmt::Display for Metrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} directed of {}; zoom x{:.2}/s median, x{:.2}/s p95, x{:.2}/s max, {:.1}% over x1.4/s; {} reversals ({:.1} per 10 s); {} cuts; pan p95 {:.2} max {:.2} view/s; out of view {:.1}% (framed {:.1}%); distance vs Melee x{:.2} median, x{:.2} p90, x{:.2} max, farther on {:.1}%",
            self.directed,
            self.frames,
            self.zoom_p50,
            self.zoom_p95,
            self.zoom_max,
            self.fast_share * 100.0,
            self.reversals,
            self.reversals_per_10s,
            self.cuts,
            self.pan_p95,
            self.pan_max,
            self.out_all * 100.0,
            self.out_framed * 100.0,
            self.ratio_p50,
            self.ratio_p90,
            self.ratio_max,
            self.farther * 100.0
        )
    }
}

pub fn metrics(rows: &[FrameStat]) -> Metrics {
    let mut m = Metrics { frames: rows.len(), directed: rows.iter().filter(|r| r.directed).count(), ..Default::default() };
    if m.directed == 0 {
        return m;
    }
    let dist = |r: &FrameStat| {
        let d = [r.eye[0] - r.target[0], r.eye[1] - r.target[1], r.eye[2] - r.target[2]];
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-3)
    };
    let (mut zs, mut ps) = (Vec::new(), Vec::new());
    let mut dir = 0i32;
    let dead = 1.02f32.ln() / 60.0;
    for w in rows.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        let jump = |a: &FrameStat, b: &FrameStat| {
            let dl = (dist(b) / dist(a)).ln();
            let h = dist(a) * (a.fov.to_radians() / 2.0).tan();
            (dl, ((b.target[0] - a.target[0]).powi(2) + (b.target[1] - a.target[1]).powi(2) + (b.target[2] - a.target[2]).powi(2)).sqrt() / h.max(1e-3))
        };
        if b.frame != a.frame + 1 || !b.directed {
            dir = 0;
            continue;
        }
        let (dl, step) = jump(a, b);
        let is_cut = dl.abs() > 1.25f32.ln() || step > 0.3;
        if !a.directed {
            // into a shot from Melee's camera: a cut when it jumps
            m.cuts += is_cut as usize;
            dir = 0;
            continue;
        }
        if is_cut {
            m.cuts += 1;
            dir = 0;
            continue;
        }
        zs.push((dl.abs() * 60.0).exp());
        ps.push(step * 60.0);
        let s = if dl.abs() < dead { 0 } else { dl.signum() as i32 };
        if s != 0 {
            if dir != 0 && s != dir {
                m.reversals += 1;
            }
            dir = s;
        }
    }
    let pct = |v: &mut Vec<f32>, q: f32| {
        if v.is_empty() {
            return 1.0;
        }
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        v[((v.len() - 1) as f32 * q).round() as usize]
    };
    m.zoom_p50 = pct(&mut zs, 0.5);
    m.zoom_p95 = pct(&mut zs, 0.95);
    m.zoom_max = zs.iter().copied().fold(1.0, f32::max);
    m.fast_share = zs.iter().filter(|&&z| z > 1.4).count() as f32 / m.directed as f32;
    m.pan_p95 = if ps.is_empty() { 0.0 } else { pct(&mut ps, 0.95) };
    m.pan_max = ps.iter().copied().fold(0.0, f32::max);
    m.reversals_per_10s = m.reversals as f32 / (m.directed as f32 / 600.0);
    let d: Vec<&FrameStat> = rows.iter().filter(|r| r.directed).collect();
    m.out_all = d.iter().filter(|r| r.in_view < r.alive).count() as f32 / d.len() as f32;
    m.out_framed = d.iter().filter(|r| r.framed_in < r.framed).count() as f32 / d.len() as f32;
    let mut rs: Vec<f32> = d.iter().filter(|r| r.game_dist > 1.0).map(|r| dist(r) / r.game_dist).collect();
    if !rs.is_empty() {
        m.farther = rs.iter().filter(|&&x| x > 1.0 + 1e-3).count() as f32 / rs.len() as f32;
        m.ratio_max = rs.iter().copied().fold(0.0, f32::max);
        m.ratio_p50 = pct(&mut rs, 0.5);
        m.ratio_p90 = pct(&mut rs, 0.9);
    }
    m
}

/// A `--camera-log` CSV back as frames (an older log without `framed` / `framed_in` counts every fighter as framed).
pub fn parse_camera_log(text: &str) -> Result<Vec<FrameStat>, String> {
    let mut lines = text.lines();
    let head: Vec<&str> = lines.next().ok_or("empty log")?.split(',').collect();
    let col = |n: &str| head.iter().position(|h| h.trim() == n);
    let need = |n: &str| col(n).ok_or_else(|| format!("no column {n}"));
    let (cf, cd, ce, ci, cv, ca, cn, cg) = (need("frame")?, need("directed")?, need("eye_x")?, need("int_x")?, need("fov")?, need("alive")?, need("in_view")?, col("guarded"));
    let (cfr, cfi) = (col("framed"), col("framed_in"));
    let (cge, cgi) = (col("game_eye_x"), col("game_int_x"));
    let mut v = Vec::new();
    for l in lines {
        let c: Vec<&str> = l.split(',').collect();
        let g = |i: usize| c.get(i).and_then(|s| s.trim().parse::<f32>().ok()).unwrap_or(0.0);
        if c.len() < head.len().min(19) {
            continue;
        }
        let eye = [g(ce), g(ce + 1), g(ce + 2)];
        let target = [g(ci), g(ci + 1), g(ci + 2)];
        let (alive, in_view) = (g(ca) as u8, g(cn) as u8);
        let d = [eye[0] - target[0], eye[1] - target[1], eye[2] - target[2]];
        v.push(FrameStat {
            frame: g(cf) as i32,
            directed: g(cd) != 0.0,
            alive,
            in_view,
            framed: cfr.map_or(alive, |i| g(i) as u8),
            framed_in: cfi.map_or(in_view, |i| g(i) as u8),
            eye,
            target,
            fov: g(cv),
            eye_z: eye[2],
            dist: (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt(),
            game_dist: match (cge, cgi) {
                (Some(e), Some(i)) => ((g(e) - g(i)).powi(2) + (g(e + 1) - g(i + 1)).powi(2) + (g(e + 2) - g(i + 2)).powi(2)).sqrt(),
                _ => 0.0,
            },
            guarded: cg.is_some_and(|i| g(i) != 0.0),
        });
    }
    Ok(v)
}

/// System heap only: filled before the boot and in the render callback under a `SysScope` (rbstatics_allow.tsv).
static DIRECTOR: Mutex<Option<Director>> = Mutex::new(None);

static BOUNDS_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn hook(pose: &mut melee_world::tu::camera::PresentPose) -> bool {
    if !BOUNDS_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let b = stage_bounds();
        log(&format!("stage camera bounds left {:.1} right {:.1} top {:.1} bottom {:.1}", b[0], b[1], b[2], b[3]));
    }
    // the frame being drawn: the replay player's (slp_play::replay_frame advanced it before this tick); past the
    // recording the last shot holds
    let Some(frame) = (unsafe { (*std::ptr::addr_of!(crate::REPLAY)).as_ref() }).map(|p| p.frame.min(p.r.last)) else { return false };
    // the director's bookkeeping (stats, the log) lives on the system heap, never in the game arena a rollback restores
    let _sys = melee_engine::arena::SysScope::enter();
    let Ok(mut g) = DIRECTOR.lock() else { return false };
    match g.as_mut() {
        Some(d) => {
            // the content's own aspect on this draw (Hor+ in the draw pass, 4:3 without widescreen): the boxes
            // fit and the framing check measure the picture actually drawn
            let a = crate::ruler::aspect().unwrap_or_else(melee_engine::view::aspect);
            if a.is_finite() && a > 0.5 {
                d.aspect = a;
            }
            d.eval(frame, pose)
        }
        None => false,
    }
}

/// Turn the director on for this playback (before the boot or any time after: the render callback reads it per draw).
pub fn install(mut d: Director, csv: Option<&str>) {
    if let Some(p) = csv {
        match std::fs::File::create(p) {
            Ok(f) => {
                let mut w = std::io::BufWriter::new(f);
                use std::io::Write;
                let _ = writeln!(w, "frame,directed,game_eye_x,game_eye_y,game_eye_z,game_int_x,game_int_y,game_int_z,game_fov,eye_x,eye_y,eye_z,int_x,int_y,int_z,fov,alive,in_view,guarded,framed,framed_in");
                d.csv = Some(w);
            }
            Err(e) => log(&format!("--camera-log {p}: {e}")),
        }
    }
    log(&format!("{} camera keys; presentation only (the simulation never sees the director's pose)", d.script.keys.len()));
    *DIRECTOR.lock().unwrap() = Some(d);
    unsafe { melee_world::tu::camera::PRESENT_CAMERA = Some(hook) };
}

pub fn set_aspect(a: f32) {
    if let Some(d) = DIRECTOR.lock().unwrap().as_mut() {
        d.aspect = a;
    }
}

pub fn summary(from: i32, to: i32) -> Option<String> {
    DIRECTOR.lock().unwrap().as_mut().map(|d| {
        if let Some(w) = d.csv.as_mut() {
            use std::io::Write;
            let _ = w.flush();
        }
        d.summary(from, to)
    })
}

// ---------------------------------------------------------------------------------------------------------------
// The auto-director

/// The rules, all numbers a person can tune (`--director-rules FILE.json`, `melee director --print-rules`).
///
/// The auto-director plans each shot offline over its whole window, as a broadcast director with the next seconds
/// in view would (Valve's HLTV director: shots of 2..8 s, look-ahead, a hold after a kill; Grundmann et al.'s
/// L1-optimal camera paths: static holds joined by eased constant-rate moves; Disney's PTZ work and MediaPipe
/// AutoFlip: hysteresis / a dead zone, one framing per segment; Keren's "Scroll Back": lead room, no sudden speed
/// changes). A shot is: enter from Melee's camera, arrive on one framing before the first hit (the union box of
/// every fighter over the segment plus a margin), hold it through the exchange (nothing moves during a hit freeze),
/// then follow the knockback on a second framing with lead room (an eased move, or a cut when a move at the rate
/// limits would lose someone), hold, and release to Melee's camera. Kill hits alone get a gentle punch-in.
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    /// The swings to direct (the biggest first) and the smallest |delta| a site swing needs.
    pub max_swings: usize,
    pub min_swing: f32,
    /// Without a moments file: a conversion's clip score (clip.rs) needed to count as a swing.
    pub min_score: f64,
    /// The longest look-back from a stock loss to the hit that caused it, and the longest gap (frames, from the end of
    /// one hit's freeze to the next hit) inside one exchange.
    pub kill_lookback: i32,
    pub chain_gap: i32,
    /// Framing: each side of the fighters' union box grows by `margin` x its size; a fighter is its middle
    /// +- `body_half_width` / `body_half_height` (world units); the view's half-height is never under
    /// `min_half_height`; the knockback framing gets `lead_room` x its width more on the launch side.
    pub margin: f32,
    pub body_half_width: f32,
    pub body_half_height: f32,
    pub min_half_height: f32,
    pub lead_room: f32,
    /// A launched fighter keeps the frame only this far past where anyone stood on the ground (world units; up:
    /// 1.5x): a sliver of the stage's surroundings, never the blast zone.
    pub reach: f32,
    /// A held framing splits when its union grows past `split_ratio` x the mean tight framing over it.
    pub split_ratio: f32,
    /// The drawn camera is never farther out than this x Melee's own distance on the frame, unless a fighter would
    /// leave the view (the script's `motion`; 0 = no cap).
    pub max_distance_ratio: f32,
    /// The cap's dead band (share of Melee's distance; see `Motion::cap_band`).
    pub cap_band: f32,
    /// The aspect the planner compares framings at (the output's own aspect fits the boxes at draw time).
    pub plan_aspect: f32,
    /// Timing (frames): the move in from Melee's camera, arriving `arrive_early` before the first hit; every framing
    /// holds at least `min_hold`; the knockback path after the last hit is `follow_frames` long; the release starts
    /// `release_after` the last hit's freeze (a KO: at least `ko_hold` after the stock loss) and takes `exit_frames`;
    /// two shots keep `min_gap` of Melee's camera between them; a planned move is never shorter than `min_move`.
    pub enter_frames: i32,
    pub arrive_early: i32,
    pub min_hold: i32,
    pub follow_frames: i32,
    pub release_after: i32,
    pub ko_hold: i32,
    pub exit_frames: i32,
    pub min_gap: i32,
    pub min_move: i32,
    /// A framing change smaller than this share (size or middle, of the view's half-height) is not made; a cut
    /// smaller than `cut_min` would be a jump cut: the exchange's framing is widened to hold the knockback instead.
    pub hysteresis: f32,
    pub cut_min: f32,
    /// Motion limits (the script's `motion`): zoom at most x`max_zoom_rate` per second, the interest at most
    /// `max_pan_rate` view half-heights per second; zoom and position are springs of their own (frames to settle);
    /// the entry from Melee's camera is a cut when the limits cannot make it in time; the exit then is a cut back
    /// (`exit_cut`) or is stretched until they can.
    pub max_zoom_rate: f32,
    pub max_pan_rate: f32,
    pub zoom_smooth: f32,
    pub pan_smooth: f32,
    pub exit_cut: bool,
    /// Kill hits only: a punch-in to `punch_zoom` x the held framing, eased over at least `punch_frames` and arriving
    /// on the hit (held through its freeze, then a cut to the knockback); never a move faster than the limits.
    pub punch_kills: bool,
    pub punch_zoom: f32,
    pub punch_frames: i32,
    /// A shake on the kill hit (off by default): `shake_per_damage` x damage world units, at most `shake_max`.
    pub shake: bool,
    pub shake_per_damage: f32,
    pub shake_max: f32,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            max_swings: 3,
            min_swing: 0.12,
            min_score: 100.0,
            kill_lookback: 300,
            chain_gap: 90,
            margin: 0.10,
            body_half_width: 7.0,
            body_half_height: 11.0,
            min_half_height: 20.0,
            lead_room: 0.2,
            reach: 100.0,
            split_ratio: 1.3,
            max_distance_ratio: 1.0,
            cap_band: 0.2,
            plan_aspect: 16.0 / 9.0,
            enter_frames: 120,
            arrive_early: 27,
            min_hold: 120,
            follow_frames: 45,
            release_after: 90,
            ko_hold: 60,
            exit_frames: 90,
            min_gap: 120,
            min_move: 30,
            hysteresis: 0.15,
            cut_min: 0.35,
            max_zoom_rate: 1.3,
            max_pan_rate: 0.6,
            zoom_smooth: 8.0,
            pan_smooth: 6.0,
            exit_cut: true,
            punch_kills: true,
            punch_zoom: 0.9,
            punch_frames: 30,
            shake: false,
            shake_per_damage: 0.08,
            shake_max: 1.6,
        }
    }
}

/// A rules value as JSON (numbers and booleans).
trait RuleVal: Sized {
    fn read(j: &Json) -> Option<Self>;
    fn show(&self) -> String;
}

macro_rules! rule_num {
    ($($t:ty),*) => { $( impl RuleVal for $t {
        fn read(j: &Json) -> Option<Self> { if let Json::Num(v) = j { Some(*v as $t) } else { None } }
        fn show(&self) -> String { format!("{}", self) }
    } )* };
}
rule_num!(usize, i32, f32, f64);

impl RuleVal for bool {
    fn read(j: &Json) -> Option<Self> {
        if let Json::Bool(v) = j { Some(*v) } else { None }
    }
    fn show(&self) -> String {
        format!("{self}")
    }
}

macro_rules! rules_fields {
    ($m:ident) => {
        $m!(max_swings, min_swing, min_score, kill_lookback, chain_gap, margin, body_half_width, body_half_height, min_half_height,
            lead_room, reach, split_ratio, max_distance_ratio, cap_band, plan_aspect, enter_frames, arrive_early, min_hold, follow_frames, release_after, ko_hold, exit_frames, min_gap,
            min_move, hysteresis, cut_min, max_zoom_rate, max_pan_rate, zoom_smooth, pan_smooth, exit_cut, punch_kills, punch_zoom,
            punch_frames, shake, shake_per_damage, shake_max)
    };
}

impl Rules {
    pub fn parse(text: &str) -> Result<Rules, String> {
        let j = Json::parse(text)?;
        let mut r = Rules::default();
        macro_rules! rd {
            ($($n:ident),*) => { $( if let Some(v) = j.get(stringify!($n)) { r.$n = RuleVal::read(v).ok_or_else(|| format!("{}: {v:?}", stringify!($n)))?; } )* };
        }
        rules_fields!(rd);
        Ok(r)
    }
    pub fn to_json(&self) -> String {
        let mut p = Vec::new();
        macro_rules! wr {
            ($($n:ident),*) => { $( p.push(format!("  \"{}\": {}", stringify!($n), self.$n.show())); )* };
        }
        rules_fields!(wr);
        format!("{{\n{}\n}}\n", p.join(",\n"))
    }
    pub fn motion(&self) -> Motion {
        Motion { max_zoom_rate: self.max_zoom_rate, max_pan_rate: self.max_pan_rate, zoom_smooth: self.zoom_smooth, pan_smooth: self.pan_smooth, exit_cut: self.exit_cut, max_distance_ratio: self.max_distance_ratio, cap_band: self.cap_band }
    }
}

/// A site swing (`from_frame`, `to_frame`, `by_port`, `kind`, `delta`: the win% swings stored per game).
#[derive(Clone, Debug, PartialEq)]
pub struct Swing {
    pub from: i32,
    pub to: i32,
    pub by_port: i32,
    pub kind: String,
    pub delta: f32,
}

/// The moments file: an array of swings, or an object with a `swings` array (and an optional `port_base` 0 / 1).
pub fn parse_moments(text: &str) -> Result<(Vec<Swing>, Option<i32>), String> {
    let j = Json::parse(text)?;
    let base = j.get("port_base").and_then(num).map(|v| v as i32);
    let arr = match (&j, j.get("swings")) {
        (Json::Arr(a), _) => a,
        (_, Some(Json::Arr(a))) => a,
        _ => return Err("want an array of swings or {\"swings\": [...]}".into()),
    };
    let mut v = Vec::new();
    for s in arr {
        let n = |k: &str| s.get(k).and_then(num);
        let (Some(from), Some(to)) = (n("from_frame"), n("to_frame")) else { continue };
        v.push(Swing { from: from as i32, to: to as i32, by_port: n("by_port").unwrap_or(-1.0) as i32, kind: s.get("kind").and_then(|k| k.str()).unwrap_or("").to_string(), delta: n("delta").unwrap_or(0.0) });
    }
    Ok((v, base))
}

/// One hit the director frames: the frame the victim took the damage (the freeze starts), its length, who and how much.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub frame: i32,
    pub hitlag: i32,
    pub victim: usize,
    pub attacker: Option<usize>,
    pub damage: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShotKind {
    Swing,
    Ko,
    FinalKo,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub kind: ShotKind,
    /// The exchange's hits on the victim, in order (a KO's: the chain that ends with the killing hit).
    pub hits: Vec<Hit>,
    /// The stock loss (KOs).
    pub death: Option<i32>,
    pub why: String,
}

/// Melee's hit freeze for `damage` when the file does not record it (before 3.8.0): floor(damage / 3 + 3), at most 20.
fn est_hitlag(damage: f32) -> i32 {
    ((damage / 3.0 + 3.0).floor() as i32).clamp(1, 20)
}

/// Every hit on `victim` within [a, b], in order (a stock loss's own frame is not a hit).
fn hits_on(file: &melee_data::slp::Slp, victim: usize, a: i32, b: i32) -> Vec<Hit> {
    let mut v = Vec::new();
    let mut prev: Option<melee_data::slp::Post> = None;
    for p in file.post_by_port(victim).iter().flatten() {
        let Some(q) = prev.replace(*p) else { continue };
        if p.frame < a || p.frame > b || p.stocks < q.stocks {
            continue;
        }
        let d = p.percent - q.percent;
        if d > 0.5 {
            let hitlag = p.hitlag.filter(|&h| h > 0.0).map_or(est_hitlag(d), |h| h.round() as i32 + 1);
            v.push(Hit { frame: p.frame, hitlag, victim, attacker: (p.last_hit_by < 4).then_some(p.last_hit_by as usize), damage: d });
        }
    }
    v
}

/// The chain of hits that ends with the last one: walk back while the gaps stay under `gap`.
fn chain_end(hits: &[Hit], gap: i32) -> Vec<Hit> {
    let Some(mut i) = hits.len().checked_sub(1) else { return Vec::new() };
    while i > 0 && hits[i].frame - (hits[i - 1].frame + hits[i - 1].hitlag) <= gap {
        i -= 1;
    }
    hits[i..].to_vec()
}

/// Every stock loss: (port, frame).
fn stock_losses(file: &melee_data::slp::Slp) -> Vec<(usize, i32)> {
    let mut v = Vec::new();
    for port in 0..4 {
        let mut prev: Option<melee_data::slp::Post> = None;
        for p in file.post_by_port(port).iter().flatten() {
            if let Some(q) = prev.replace(*p) {
                if p.stocks < q.stocks {
                    v.push((port, p.frame));
                }
            }
        }
    }
    v.sort_by_key(|x| x.1);
    v
}

/// The shots the replay asks for (before overlap is resolved), best first.
pub fn find_shots(file: &melee_data::slp::Slp, moments: Option<(&[Swing], Option<i32>)>, r: &Rules) -> Vec<Shot> {
    let present: Vec<usize> = (0..4).filter(|&p| file.post_by_port(p).iter().any(Option::is_some)).collect();
    let mut shots = Vec::new();
    let losses = stock_losses(file);
    let last_loss = losses.last().copied();
    for &(port, death) in &losses {
        let hits = chain_end(&hits_on(file, port, death - r.kill_lookback, death), r.chain_gap);
        let fin = Some((port, death)) == last_loss && file.post_by_port(port).iter().flatten().last().is_some_and(|p| p.stocks == 0);
        shots.push(Shot { kind: if fin { ShotKind::FinalKo } else { ShotKind::Ko }, hits, death: Some(death), why: format!("{} p{} at frame {death}", if fin { "final KO of" } else { "stock loss of" }, port + 1) });
    }
    let mut swings: Vec<Shot> = Vec::new();
    let biggest = |h: &[Hit]| h.iter().map(|h| h.damage).fold(0.0f32, f32::max);
    match moments {
        Some((ms, base)) => {
            // by_port's numbering: the moments file says, or whichever of 0- / 1-based names players in this replay
            let fits = |b: i32| ms.iter().all(|m| m.by_port < 0 || present.contains(&((m.by_port - b) as usize)));
            let base = base.unwrap_or(if fits(1) { 1 } else { 0 });
            let mut ms: Vec<&Swing> = ms.iter().filter(|m| m.delta.abs() >= r.min_swing).collect();
            ms.sort_by(|a, b| b.delta.abs().partial_cmp(&a.delta.abs()).unwrap_or(std::cmp::Ordering::Equal));
            for m in ms {
                let by = (m.by_port - base) as usize;
                let hits = present.iter().copied().filter(|&p| m.by_port < 0 || p != by).map(|v| hits_on(file, v, m.from, m.to)).max_by(|a, b| biggest(a).partial_cmp(&biggest(b)).unwrap_or(std::cmp::Ordering::Equal));
                if let Some(h) = hits.filter(|h| !h.is_empty()) {
                    swings.push(Shot { kind: ShotKind::Swing, why: format!("swing {:+.2} {} by p{} ({}..{}), {} hits, biggest {:.0}% on p{}", m.delta, m.kind, by + 1, m.from, m.to, h.len(), biggest(&h), h[0].victim + 1), hits: h, death: None });
                }
            }
        }
        None => {
            // the replay's own numbers: clip.rs's conversions (damage, hits, kill), the best non-kill ones
            let mut cs: Vec<crate::clip::Moment> = crate::clip::conversions(file).into_iter().map(crate::clip::moment).filter(|m| !m.kill && m.score >= r.min_score).collect();
            cs.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
            for m in cs {
                let h = hits_on(file, m.victim, m.start, m.end);
                if !h.is_empty() {
                    swings.push(Shot { kind: ShotKind::Swing, why: format!("{} on p{} ({:.0}%, {} hits, score {:.0}), biggest hit {:.0}%", m.kind, m.victim + 1, m.damage, m.hits, m.score, biggest(&h)), hits: h, death: None });
                }
            }
        }
    }
    // a swing that shares a hit with a KO is that KO's shot already
    swings.retain(|s| !shots.iter().any(|k| k.hits.iter().any(|h| s.hits.iter().any(|g| g.frame == h.frame && g.victim == h.victim))));
    swings.truncate(r.max_swings);
    // priority: the final KO, then the swings (best first), then the other stock losses
    let mut out: Vec<Shot> = shots.iter().filter(|s| s.kind == ShotKind::FinalKo).cloned().collect();
    out.extend(swings);
    out.extend(shots.into_iter().filter(|s| s.kind == ShotKind::Ko));
    out
}

// --- the planner's boxes: [left, right, bottom, top] on the stage plane

type Bx = [f32; 4];

fn bx_union(a: Bx, b: Bx) -> Bx {
    [a[0].min(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].max(b[3])]
}

fn bx_contains(o: Bx, i: Bx) -> bool {
    o[0] <= i[0] + 1e-3 && o[1] >= i[1] - 1e-3 && o[2] <= i[2] + 1e-3 && o[3] >= i[3] - 1e-3
}

/// The view's half-height that holds the box at `aspect`.
fn bx_h(b: Bx, aspect: f32) -> f32 {
    ((b[3] - b[2]) / 2.0).max((b[1] - b[0]) / 2.0 / aspect)
}

fn bx_c(b: Bx) -> [f32; 2] {
    [(b[0] + b[1]) / 2.0, (b[2] + b[3]) / 2.0]
}

/// The camera distance that holds `b` at `fov` (vertical degrees) and `aspect`, with the framing check's own 5%.
pub fn fit_distance(b: [f32; 4], fov: f32, aspect: f32) -> f32 {
    bx_h(b, aspect) / ((fov.to_radians() / 2.0).tan() * 0.95)
}

impl Tracks {
    /// The living fighters' bodies at `frame` (`None` when nobody is alive).
    pub fn need(&self, frame: i32, bw: f32, bh: f32) -> Option<Bx> {
        self.alive(frame).iter().map(|p| [p[0] - bw, p[0] + bw, p[1] - bh, p[1] + bh]).reduce(bx_union)
    }
    /// A port's raw middle at `frame` (`None` while gone).
    fn pos(&self, port: usize, frame: i32) -> Option<[f32; 3]> {
        let i = frame - self.first;
        if i < 0 {
            return None;
        }
        self.raw[port].get(i as usize).copied().flatten()
    }
}

/// The fighters' box as a framing: the margin on every side, at least `min_half_height` tall.
fn framed(raw: Bx, r: &Rules) -> Bx {
    let (w, h) = (raw[1] - raw[0], raw[3] - raw[2]);
    let mut b = [raw[0] - w * r.margin, raw[1] + w * r.margin, raw[2] - h * r.margin, raw[3] + h * r.margin];
    let c = bx_c(b);
    let hh = ((b[3] - b[2]) / 2.0).max(r.min_half_height);
    b[2] = c[1] - hh;
    b[3] = c[1] + hh;
    b
}

/// Frames for an eased move from `a` to `b` within the rate limits (an ease-in-out's peak speed is pi/2 x its mean).
fn move_frames(a: Bx, b: Bx, r: &Rules) -> i32 {
    rate_frames(a, b, r).max(r.min_move)
}

/// The same without the shortest-move floor.
fn rate_frames(a: Bx, b: Bx, r: &Rules) -> i32 {
    let (ha, hb) = (bx_h(a, r.plan_aspect), bx_h(b, r.plan_aspect));
    let zoom = if r.max_zoom_rate > 1.0 { (hb / ha).ln().abs() / r.max_zoom_rate.ln() } else { 0.0 };
    let (ca, cb) = (bx_c(a), bx_c(b));
    let pan = if r.max_pan_rate > 0.0 { ((ca[0] - cb[0]).hypot(ca[1] - cb[1])) / (r.max_pan_rate * ha.min(hb)) } else { 0.0 };
    (std::f32::consts::FRAC_PI_2 * zoom.max(pan) * 60.0).ceil() as i32
}

/// Is `b` a change worth making from `a` (past the hysteresis in size or middle)?
fn differs(a: Bx, b: Bx, r: &Rules) -> bool {
    differs_by(a, b, r.hysteresis, r.plan_aspect)
}

fn differs_by(a: Bx, b: Bx, by: f32, aspect: f32) -> bool {
    let (ha, hb) = (bx_h(a, aspect), bx_h(b, aspect));
    let (ca, cb) = (bx_c(a), bx_c(b));
    (hb / ha - 1.0).abs() > by || (ca[0] - cb[0]).hypot(ca[1] - cb[1]) > by * ha
}

/// One held framing of a shot: from `start` (where the cut or the move to it begins) on.
#[derive(Clone, Copy, Debug)]
struct Seg {
    start: i32,
    bx: Bx,
}

/// The fighters' tight framing at one frame: their bodies kept to the reach around the stage (a fighter launched
/// past it pulls the frame to its edge, a sliver of the stage's surroundings, not the blast zone), plus the margin.
fn tight(t: &Tracks, f: i32, r: &Rules) -> Option<Bx> {
    tight_raw(t, f, r).map(|n| framed(n, r))
}

/// The same without the margin (what must be in view).
fn tight_raw(t: &Tracks, f: i32, r: &Rules) -> Option<Bx> {
    let mut n = t.need(f, r.body_half_width, r.body_half_height)?;
    if let Some(g) = t.ground {
        let c = [g[0] - r.reach, g[1] + r.reach, g[2] - r.reach, g[3] + 1.5 * r.reach];
        n = [n[0].clamp(c[0], c[1]), n[1].clamp(c[0], c[1]), n[2].clamp(c[2], c[3]), n[3].clamp(c[2], c[3])];
        // a box squeezed to nothing on one axis (everyone past the reach) keeps a body's size
        if n[1] - n[0] < 2.0 * r.body_half_width {
            n[0] = n[0].min(n[1] - 2.0 * r.body_half_width);
        }
        if n[3] - n[2] < 2.0 * r.body_half_height {
            n[2] = n[2].min(n[3] - 2.0 * r.body_half_height);
        }
    }
    Some(n)
}

/// The union of the tight framings over [a, b].
fn tight_over(t: &Tracks, a: i32, b: i32, r: &Rules) -> Option<Bx> {
    (a..=b).filter_map(|f| tight(t, f, r)).reduce(bx_union)
}

/// Split [a, b] into held framings: a segment grows while its union stays within `split_ratio` x the mean tight
/// framing over it (by the view's half-height), holds at least `min_hold`, and never ends where the move to the next
/// one could run into a hit freeze (`still`: frames that must not move).
fn split(t: &Tracks, a: i32, b: i32, r: &Rules, still: &dyn Fn(i32) -> bool) -> Vec<Seg> {
    let mut segs = Vec::new();
    let mut s = a;
    while s <= b {
        let (mut u, mut sum, mut cnt) = (None::<Bx>, 0.0f32, 0u32);
        let mut brk = None;
        for f in s..=b {
            let Some(fb) = tight(t, f, r) else { continue };
            let u2 = u.map_or(fb, |u| bx_union(u, fb));
            let h = bx_h(fb, r.plan_aspect);
            let mean = (sum + h) / (cnt + 1) as f32;
            // long enough to hold min_hold after the move into it and the springs (and the rest as long)
            let hold = r.min_hold + r.min_move + r.zoom_smooth.max(r.pan_smooth).ceil() as i32;
            if f - s >= hold && b - f >= hold && bx_h(u2, r.plan_aspect) > r.split_ratio * mean && !still(f) {
                brk = Some(f);
                break;
            }
            u = Some(u2);
            sum += h;
            cnt += 1;
        }
        if let Some(u) = u {
            segs.push(Seg { start: s, bx: u });
        }
        match brk {
            Some(f) => s = f,
            None => break,
        }
    }
    segs
}

/// One shot planned over its whole window: its keys and the frames it covers.
///
/// The exchange (arrival through the last hit's freeze) and the release (after it) are split into held framings,
/// each the union of the fighters' tight framings over it; framings join with an eased move within the limits, or a
/// cut where a move would lose a fighter; small changes are merged (hysteresis, no jump cuts) and every framing
/// holds `min_hold` after it has arrived.
pub fn plan_shot(t: &Tracks, s: &Shot, r: &Rules, last_frame: i32) -> Option<(Vec<Key>, i32, i32)> {
    let (first, last_end) = match (s.hits.first(), s.hits.last()) {
        (Some(f), Some(l)) => (f.frame, l.frame + l.hitlag),
        _ => {
            let d = s.death?;
            (d - 30, d)
        }
    };
    let settle = r.zoom_smooth.max(r.pan_smooth).max(0.0).ceil() as i32;
    let start = t.first.max(-123);
    let arrive = (first - r.arrive_early).max(start + 1);
    let enter = (arrive - r.enter_frames).max(start);
    let fin = s.kind == ShotKind::FinalKo;
    let mut end = (last_end + r.release_after).max(arrive + settle + r.min_hold);
    if let Some(d) = s.death.filter(|_| s.kind == ShotKind::Ko) {
        end = end.max(d + r.ko_hold);
    }
    if fin {
        end = end.max(last_frame);
    }
    let mut end = end.min(last_frame);
    // no move may run into a hit freeze: a framing never starts within a move's length before one, nor inside it
    let pre = 2 * r.min_move + settle;
    let still = |f: i32| s.hits.iter().any(|h| f + pre > h.frame && f < h.frame + h.hitlag);
    let mut segs = split(t, arrive, last_end, r, &still);
    let follow_at = segs.len();
    if end > last_end {
        let mut fol = split(t, last_end, end, r, &|_| false);
        // lead room on the launch side of the knockback's first framing
        if let (Some(f0), Some(v)) = (fol.first_mut(), s.hits.last().map(|h| h.victim)) {
            let f1 = (last_end + r.follow_frames).min(end);
            if let (Some(x0), Some(x1)) = (t.pos(v, last_end), (last_end..=f1).rev().find_map(|f| t.pos(v, f))) {
                let lead = r.lead_room * (f0.bx[1] - f0.bx[0]);
                if x1[0] > x0[0] + 1.0 {
                    f0.bx[1] += lead;
                } else if x1[0] < x0[0] - 1.0 {
                    f0.bx[0] -= lead;
                }
            }
        }
        segs.extend(fol);
    }
    if segs.is_empty() {
        return None;
    }
    // the follow's boundary is the kill's cut point (kept unless merged away)
    let kill_cut = (follow_at < segs.len()).then(|| segs[follow_at].start);
    // joins: merge what is too small to change (hysteresis), what would be a jump cut, and what would not hold
    // min_hold after arriving; repeat until stable
    let join = |segs: &[Seg], k: usize, end: i32| -> (bool, i32) {
        // the join into segs[k] (k >= 1): (cut, move frames)
        let (p, n) = (segs[k - 1], segs[k]);
        let tm = move_frames(p.bx, n.bx, r);
        let lost = (n.start..=(n.start + tm).min(end)).any(|f| tight_raw(t, f, r).is_some_and(|nd| !bx_contains(p.bx, nd)));
        (lost, if lost { 0 } else { tm })
    };
    // when a framing has arrived (its move done and the springs settled)
    let arrived = |segs: &[Seg], j: usize, end: i32| segs[j].start + if j > 0 { join(segs, j, end).1 } else { 0 } + settle;
    loop {
        let mut merged = false;
        for k in 1..segs.len() {
            let (p, n) = (segs[k - 1], segs[k]);
            let (cut, _) = join(&segs, k, end);
            let small = !differs(p.bx, n.bx, r) || (cut && !differs_by(p.bx, n.bx, r.cut_min, r.plan_aspect));
            // a move needs the framing before it held min_hold (a cut is a new shot and may come sooner); the last
            // framing holds min_hold too
            let held_prev = !cut && n.start - arrived(&segs, k - 1, end) < r.min_hold;
            let mut held_last = k + 1 == segs.len() && end - arrived(&segs, k, end) < r.min_hold;
            if held_last && !small && !held_prev && end < last_frame {
                // the last framing (the knockback) gets its hold: the release waits (no widening of the exchange)
                end = (arrived(&segs, k, end) + r.min_hold).min(last_frame);
                held_last = end - arrived(&segs, k, end) < r.min_hold;
            }
            if small || held_prev || held_last {
                segs[k - 1].bx = bx_union(p.bx, n.bx);
                segs.remove(k);
                merged = true;
                break;
            }
        }
        if !merged {
            break;
        }
    }
    // the gentle punch-in on a kill hit: on the framing holding the kill, arriving two spring settle times before the
    // hit (still through its freeze), only when a cut to the knockback follows; as deep as the limits allow
    let kill = matches!(s.kind, ShotKind::Ko | ShotKind::FinalKo).then(|| s.hits.last().copied()).flatten();
    let ki = kill.and_then(|k| segs.iter().rposition(|g| g.start <= k.frame));
    let cut_after = |i: usize| i + 1 < segs.len() && Some(segs[i + 1].start) == kill_cut && join(&segs, i + 1, end).0;
    let punch = match (kill, ki) {
        (Some(k), Some(i)) if r.punch_kills && cut_after(i) => {
            let a_box = segs[i].bx;
            let at = k.frame - 2 * settle;
            let prev_end = s.hits.iter().rev().nth(1).map_or(i32::MIN, |h| h.frame + h.hitlag);
            let from = prev_end.max(segs[i].start + if i > 0 { join(&segs, i, end).1 + settle } else { settle + r.arrive_early });
            let avail = at - from;
            (avail >= 12).then_some(()).and_then(|_| {
                let deepest = if r.max_zoom_rate > 1.0 { (-r.max_zoom_rate.ln() * (avail - 2) as f32 / (std::f32::consts::FRAC_PI_2 * 60.0)).exp() } else { 0.0 };
                let z = r.punch_zoom.clamp(0.3, 1.0).max(deepest);
                let c = bx_c(a_box);
                let scaled = [c[0] + (a_box[0] - c[0]) * z, c[0] + (a_box[1] - c[0]) * z, c[1] + (a_box[2] - c[1]) * z, c[1] + (a_box[3] - c[1]) * z];
                let p0 = at - r.punch_frames.max(rate_frames(a_box, scaled, r)).min(avail);
                // into the margin, never past the bodies themselves
                let p = bx_union(scaled, (p0..=k.frame + k.hitlag).filter_map(|f| tight_raw(t, f, r)).reduce(bx_union)?);
                (rate_frames(a_box, p, r) <= at - p0 && bx_h(p, r.plan_aspect) < bx_h(a_box, r.plan_aspect) * 0.97).then_some((i, p0, at, p, k))
            })
        }
        _ => None,
    };
    // the keys
    let boxk = |frame: i32, ease: Ease, b: Bx, note: &str| Key { frame, ease: Some(ease), frame_box: Some(b), note: Some(note.into()), ..Default::default() };
    let game = |frame: i32, ease: Ease, note: &str| Key { frame, ease: Some(ease), note: Some(note.into()), ..Default::default() };
    let mut k = vec![game(enter, Ease::InOut, &format!("{}: in from Melee's camera", s.why)), boxk(arrive, Ease::InOut, segs[0].bx, "arrived: the exchange's framing")];
    for i in 0..segs.len() {
        if i > 0 {
            let (cut, tm) = join(&segs, i, end);
            let at = segs[i].start;
            let what = if Some(at) == kill_cut { "the knockback" } else { "the fighters" };
            if cut {
                k.push(boxk(at, Ease::Hold, segs[i].bx, &format!("cut to {what} (a move would lose a fighter)")));
            } else {
                k.push(boxk(at, Ease::Linear, segs[i - 1].bx, "held"));
                k.push(boxk(at + tm, Ease::InOut, segs[i].bx, &format!("reframe on {what}")));
            }
        }
        if let Some((_, p0, at, p, h)) = punch.filter(|p| p.0 == i) {
            k.push(boxk(p0, Ease::Linear, segs[i].bx, "held"));
            k.push(boxk(at, Ease::InOut, p, "gentle punch-in on the kill hit"));
            let mut key = boxk(h.frame, Ease::Linear, p, "the kill hit");
            let amp = (h.damage * r.shake_per_damage).min(r.shake_max);
            if r.shake && amp > 0.05 {
                key.shake = Some(Shake { amp, freq: 9.0, frames: h.hitlag as u32 + 6, seed: (h.frame as u32).wrapping_mul(31).wrapping_add(h.victim as u32) });
            }
            k.push(key);
            k.push(boxk(h.frame + h.hitlag, Ease::Linear, p, "held through the freeze"));
        }
    }
    let last = segs[segs.len() - 1].bx;
    k.push(boxk(end, Ease::Linear, last, "held"));
    let exit_end = end + r.exit_frames;
    if !fin {
        k.push(game(exit_end, Ease::InOut, "back to Melee's camera"));
    }
    // in frame order (a key on the same frame as another keeps its place: the freeze's hold before the cut)
    k.sort_by_key(|k| k.frame);
    let b = if fin { last_frame } else { exit_end };
    Some((k, enter, b))
}

/// The auto-director: the replay's shots, kept when they do not overlap a better one, as a camera script.
pub fn auto_script(file: &melee_data::slp::Slp, moments: Option<(&[Swing], Option<i32>)>, r: &Rules) -> Script {
    let shots = find_shots(file, moments, r);
    let tracks = Tracks::new(file, 8.0);
    let mut taken: Vec<(i32, i32, Vec<Key>, String)> = Vec::new();
    for s in &shots {
        let Some((keys, a, b)) = plan_shot(&tracks, s, r, file.last_frame) else { continue };
        if keys.is_empty() || taken.iter().any(|t| a < t.1 + r.min_gap && t.0 < b + r.min_gap) {
            continue;
        }
        taken.push((a, b, keys, s.why.clone()));
    }
    taken.sort_by_key(|t| t.0);
    let mut keys = Vec::new();
    for t in &taken {
        log(&format!("shot {}..{}: {}", t.0, t.1, t.3));
        keys.extend(t.2.iter().cloned());
    }
    Script {
        keys,
        safety: Safety::default(),
        motion: r.motion(),
        center_y: 8.0,
        note: Some(format!("auto-director: {} shots from {}", taken.len(), if moments.is_some() { "the moments file" } else { "the replay's own damage / stock / hitlag data" })),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The command line (clip and play share it)

/// `--camera game|auto`, `--camera-script FILE`, `--camera-moments FILE`, `--director-rules FILE`,
/// `--camera-script-out FILE`, `--camera-log CSV`. None = Melee's camera, nothing installed.
pub fn from_args(args: &[String], file: &melee_data::slp::Slp, what: &str) -> Result<bool, String> {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let script_path = get("--camera-script");
    let mode = get("--camera").unwrap_or_else(|| if script_path.is_some() { "script".into() } else { "game".into() });
    let csv = get("--camera-log");
    let script = match (mode.as_str(), &script_path) {
        ("script", Some(p)) | ("game", Some(p)) => {
            let t = std::fs::read_to_string(p).map_err(|e| format!("--camera-script {p}: {e}"))?;
            Script::parse(&t).map_err(|e| format!("--camera-script {p}: {e}"))?
        }
        ("auto", _) => {
            let rules = match get("--director-rules") {
                Some(p) => Rules::parse(&std::fs::read_to_string(&p).map_err(|e| format!("--director-rules {p}: {e}"))?).map_err(|e| format!("--director-rules {p}: {e}"))?,
                None => Rules::default(),
            };
            let ms = match get("--camera-moments") {
                Some(p) => Some(parse_moments(&std::fs::read_to_string(&p).map_err(|e| format!("--camera-moments {p}: {e}"))?).map_err(|e| format!("--camera-moments {p}: {e}"))?),
                None => None,
            };
            let s = auto_script(file, ms.as_ref().map(|(v, b)| (v.as_slice(), *b)), &rules);
            if let Some(o) = get("--camera-script-out") {
                std::fs::write(&o, s.to_json()).map_err(|e| format!("--camera-script-out {o}: {e}"))?;
                log(&format!("auto script written to {o}"));
            }
            s
        }
        ("game", None) => {
            if csv.is_none() {
                return Ok(false);
            }
            // Melee's camera with the framing log only (the director never overrides a frame)
            Script { center_y: 8.0, ..Default::default() }
        }
        (m, _) => return Err(format!("--camera {m}: want game, auto or script (with --camera-script FILE)")),
    };
    log(&format!("{what}: camera {mode}"));
    install(Director::new(script, file), csv.as_deref());
    Ok(true)
}

/// `melee director --replay FILE.slp [--moments FILE.json] [--rules FILE.json] [--out SCRIPT.json] | --print-rules`:
/// the auto-director's script for review (no engine, no disc).
pub fn director_cmd(args: &[String]) -> std::process::ExitCode {
    use std::process::ExitCode;
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let has = |k: &str| args.iter().any(|a| a == k);
    if has("--print-rules") {
        print!("{}", Rules::default().to_json());
        return ExitCode::SUCCESS;
    }
    if let Some(p) = get("--metrics") {
        return match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| parse_camera_log(&t)) {
            Ok(rows) => {
                println!("director: {p}: {}", metrics(&rows));
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("director: --metrics {p}: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if has("--selftest") {
        return match selftest() {
            Ok(()) => {
                println!("director: selftest passes");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("director: selftest FAILED: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let Some(path) = get("--replay") else {
        eprintln!("usage: melee director --replay FILE.slp [--moments SWINGS.json] [--rules RULES.json] [--out SCRIPT.json] | --print-rules | --metrics CAMERA_LOG.csv | --selftest");
        return ExitCode::from(2);
    };
    let run = || -> Result<String, String> {
        let data = melee_data::slp::read_replay(&path).map_err(|e| format!("{path}: {e}"))?;
        let file = melee_data::slp::parse(&data, true).map_err(|e| format!("{path}: {e}"))?;
        let rules = match get("--rules") {
            Some(p) => Rules::parse(&std::fs::read_to_string(&p).map_err(|e| format!("{p}: {e}"))?)?,
            None => Rules::default(),
        };
        let ms = match get("--moments") {
            Some(p) => Some(parse_moments(&std::fs::read_to_string(&p).map_err(|e| format!("{p}: {e}"))?)?),
            None => None,
        };
        Ok(auto_script(&file, ms.as_ref().map(|(v, b)| (v.as_slice(), *b)), &rules).to_json())
    };
    match run() {
        Ok(j) => {
            match get("--out") {
                Some(o) => {
                    if let Err(e) = std::fs::write(&o, &j) {
                        eprintln!("director: {o}: {e}");
                        return ExitCode::FAILURE;
                    }
                    println!("director: script written to {o}");
                }
                None => print!("{j}"),
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("director: FAILED: {e}");
            ExitCode::FAILURE
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Checks (no engine): `melee director --selftest`, and the unit tests

pub fn selftest() -> Result<(), String> {
    let ck = |ok: bool, m: &str| if ok { Ok(()) } else { Err(m.to_string()) };
    // eases: ends and symmetry
    for e in [Ease::Linear, Ease::InOut, Ease::In, Ease::Out, Ease::Cubic] {
        ck(e.at(0.0).abs() < 1e-6 && (e.at(1.0) - 1.0).abs() < 1e-6, "ease ends")?;
    }
    ck((Ease::InOut.at(0.5) - 0.5).abs() < 1e-6 && (Ease::Cubic.at(0.5) - 0.5).abs() < 1e-6, "ease middles")?;
    ck(Ease::Hold.at(0.99) == 0.0 && Ease::Hold.at(1.0) == 1.0, "hold")?;
    // orbit round trip
    let o = Orbit::from_eye([10.0, 30.0, 150.0], [5.0, 12.0, 0.0], 30.0, 0.0);
    let e = o.eye();
    ck((e[0] - 10.0).abs() < 1e-3 && (e[1] - 30.0).abs() < 1e-3 && (e[2] - 150.0).abs() < 1e-3, "orbit round trip")?;
    // the script round trip
    let text = r#"{ "version": 1, "keys": [
        { "frame": 100 },
        { "frame": 160, "target": "midpoint", "zoom": 0.8, "ease": "ease-in-out", "smooth": 10 },
        { "frame": 164, "target": "p2", "offset": [0, 4, 0], "distance": 70, "min_distance": 60, "fov": 26, "ease": "cubic",
          "shake": { "amp": 1.5, "freq": 9, "frames": 14, "seed": 3 } },
        { "frame": 180, "eye": [0, 40, 220], "target": [0, 10, 0], "ease": "hold" },
        { "frame": 240, "ease": "ease-in-out" } ] }"#;
    let s = Script::parse(text)?;
    ck(s.keys.len() == 5 && s.keys[0].is_game() && s.keys[4].is_game() && s.keys[2].target == Some(Target::Port(1)), "parse")?;
    let back = Script::parse(&s.to_json())?;
    ck(back == s, "to_json round trip")?;
    // rules round trip
    let r = Rules::parse(&Rules::default().to_json())?;
    ck(r == Rules::default(), "rules round trip")?;
    ck(Rules::parse(r#"{"punch_zoom": 0.5}"#)?.punch_zoom == 0.5, "rules override")?;
    // moments: both shapes
    let (m, _) = parse_moments(r#"[{"from_frame": 10, "to_frame": 90, "by_port": 1, "kind": "combo", "delta": 0.31}]"#)?;
    ck(m.len() == 1 && m[0].delta > 0.3, "moments array")?;
    let (m, b) = parse_moments(r#"{"port_base": 0, "swings": [{"from_frame": 10, "to_frame": 90, "by_port": 0, "kind": "kill", "delta": -0.4}]}"#)?;
    ck(m.len() == 1 && b == Some(0), "moments object")?;
    // the framing test
    ck(in_view([0.0, 0.0, 100.0], [0.0; 3], 30.0, 16.0 / 9.0, [10.0, 5.0, 0.0]), "in view")?;
    ck(!in_view([0.0, 0.0, 100.0], [0.0; 3], 30.0, 16.0 / 9.0, [0.0, 60.0, 0.0]), "out of view")?;
    // the shake is deterministic and fades out
    let d = Director { script: s, tracks: Tracks { first: 0, raw: Default::default(), smooth: HashMap::new(), ground: None }, stats: Vec::new(), csv: None, aspect: 16.0 / 9.0, filt: None, last: None, cut_entry: None, exit: None, entry_from: None, ratchet: None, cap_hold: None, slide: None };
    ck(d.shake(170) == d.shake(170) && d.shake(164 + 14) == (0.0, 0.0) && d.shake(165) != (0.0, 0.0), "shake")?;
    synth_checks()
}

/// A synthetic two-fighter replay: p1 near x = -45, p2 near x = 15, three hits on p2 (frames 600, 640, 690, 10%
/// each); then p2 is launched right (`kill`: at 4 units a frame until the stock is lost at frame 740; otherwise
/// 1.2 a frame for 50 frames, drifting back).
pub fn synth_file(kill: bool) -> melee_data::slp::Slp {
    use melee_data::slp::{Post, Slp};
    let row = |frame: i32, port: u8, x: f32, y: f32, percent: f32, stocks: u8, action: u16| Post { frame, port, follower: false, char_id: 0, action, x, y, facing: 1.0, percent, shield: 60.0, last_attack: 0, combo: 0, last_hit_by: if port == 1 { 0 } else { 6 }, stocks, state_frame: None, flags: None, misc_as: None, airborne: None, jumps: None, hitlag: Some(6.0) };
    let mut post = Vec::new();
    for f in 0..1500 {
        let sway = (f as f32 / 40.0).sin() * 4.0;
        post.push(row(f, 0, -45.0 + sway, 0.0, 0.0, 4, 14));
        let pct = [600, 640, 690].iter().filter(|&&h| f >= h).count() as f32 * 10.0;
        let t = (f - 697).max(0) as f32;
        let (x, y, stocks, action) = if kill {
            if f >= 740 { (160.0, 60.0, 3, 0) } else { (15.0 + 4.0 * t, 1.5 * t, 4, 14) }
        } else {
            let out = t.min(50.0) * 1.2;
            let back = ((t - 50.0).max(0.0) * 0.3).min(out);
            (15.0 + sway * 0.5 + out - back, (out - back) * 0.4, 4, 14)
        };
        post.push(row(f, 1, x, y, if stocks < 4 { 0.0 } else { pct }, stocks, action));
    }
    Slp { first_frame: 0, last_frame: 1499, post, ..Default::default() }
}

/// The synthetic replay's shot (the three hits on p2), planned and drawn from a fixed wide Melee camera.
pub fn synth_run(kill: bool, r: &Rules) -> Result<(Script, Vec<FrameStat>, Vec<Hit>), String> {
    let file = synth_file(kill);
    let hits = hits_on(&file, 1, 0, 1499);
    if hits.len() != 3 {
        return Err(format!("synthetic hits: {hits:?}"));
    }
    let shot = Shot { kind: if kill { ShotKind::FinalKo } else { ShotKind::Swing }, hits: hits.clone(), death: kill.then_some(740), why: "synthetic".into() };
    let tracks = Tracks::new(&file, 8.0);
    let (keys, _, _) = plan_shot(&tracks, &shot, r, file.last_frame).ok_or("no plan")?;
    let script = Script { keys, safety: Safety::default(), motion: r.motion(), center_y: 8.0, note: None };
    let mut d = Director::new(script.clone(), &file);
    for f in 0..1500 {
        let mut pose = melee_world::tu::camera::PresentPose { eye: [0.0, 30.0, 300.0], interest: [0.0, 20.0, 0.0], fov: 30.0, roll: 0.0 };
        d.eval(f, &mut pose);
    }
    Ok((script, d.stats, hits))
}

/// The broadcast rules on synthetic tracks: every fighter in frame (2), hysteresis and dwell (3), the rate limits
/// (4), arriving early and nothing moving during a hit freeze (5), the kill's punch-in and cut (6).
pub fn synth_checks() -> Result<(), String> {
    let r = Rules::default();
    let ln = |z: f32| z.ln() / 60.0;
    for kill in [false, true] {
        let (script, rows, hits) = synth_run(kill, &r)?;
        let m = metrics(&rows);
        let what = if kill { "kill" } else { "swing" };
        // (2) every living fighter in the drawn view on every directed frame
        if m.directed < 200 || m.out_framed > 0.0 {
            return Err(format!("{what}: framing: {m}"));
        }
        // never farther out than Melee's own camera unless the guard needed it
        // (past the cap only while the guard holds it or the zoom limit is bringing it back in)
        if let Some(w) = rows.windows(2).find(|w| w[1].directed && !w[1].guarded && w[1].dist > w[1].game_dist * r.max_distance_ratio * 1.001 && w[1].dist >= w[0].dist) {
            return Err(format!("{what}: frame {} at x{:.2} Melee's distance", w[1].frame, w[1].dist / w[1].game_dist));
        }
        // (4) never faster than the limits (cuts and the guard's hard-rule widening aside), with 2% slack
        let calm = metrics(&rows.iter().map(|f| FrameStat { directed: f.directed && !f.guarded, ..*f }).collect::<Vec<_>>());
        if calm.zoom_max > r.max_zoom_rate * 1.02 || calm.pan_max > r.max_pan_rate * 1.02 {
            let fast: Vec<String> = rows
                .windows(2)
                .filter(|w| w[0].directed && w[1].directed && !w[1].guarded && !w[0].guarded && ((w[1].dist / w[0].dist).ln().abs() * 60.0).exp() > r.max_zoom_rate * 1.02 && (w[1].dist / w[0].dist).ln().abs() < 1.25f32.ln())
                .take(12)
                .map(|w| format!("{}{}", w[1].frame, if w[1].guarded { "g" } else { "" }))
                .collect();
            return Err(format!("{what}: rate: {m}; fast at {fast:?}; keys {:?}", script.keys.iter().map(|k| (k.frame, k.ease.map(Ease::name))).collect::<Vec<_>>()));
        }
        // (3) no zoom reversal within min_hold of the last zoom move the other way
        let mut last: Option<(i32, f32)> = None;
        for w in rows.windows(2) {
            if !(w[0].directed && w[1].directed) || w[0].guarded || w[1].guarded {
                continue;
            }
            let dl = (w[1].dist / w[0].dist).ln();
            if dl.abs() > 1.25f32.ln() || dl.abs() < ln(1.02) {
                continue;
            }
            if let Some((f, s)) = last {
                if s != dl.signum() && w[1].frame - f < r.min_hold {
                    return Err(format!("{what}: zoom reversal at frame {} only {} frames after the last move the other way", w[1].frame, w[1].frame - f));
                }
            }
            last = Some((w[1].frame, dl.signum()));
        }
        // (5) still from 0.3 s before the first hit through the last freeze (the kill's punch-in excepted)
        let first = hits[0].frame;
        let punch_at = script.keys.iter().position(|k| k.note.as_deref().is_some_and(|n| n.contains("punch-in")));
        let still_to = match punch_at {
            Some(i) if i > 0 => script.keys[i - 1].frame,
            _ => hits[2].frame + hits[2].hitlag,
        };
        for w in rows.windows(2).filter(|w| w[0].frame >= first - 18 && w[1].frame < still_to) {
            let dl = (w[1].dist / w[0].dist).ln().abs();
            if dl > ln(1.02) && dl < 1.25f32.ln() {
                return Err(format!("{what}: zoom moving at frame {} (x{:.3}/s), before or during the exchange", w[1].frame, (dl * 60.0).exp()));
            }
        }
        for h in &hits {
            for w in rows.windows(2).filter(|w| w[0].frame >= h.frame && w[1].frame < h.frame + h.hitlag) {
                if (w[1].dist / w[0].dist).ln().abs() > 1e-4 {
                    return Err(format!("{what}: zoom changes during the freeze of the hit at {}", h.frame));
                }
            }
        }
        // (6) the punch-in and the cut on a kill only, no shake by default
        let punch = script.keys.iter().any(|k| k.note.as_deref().is_some_and(|n| n.contains("punch-in")));
        let cut = script.keys.iter().any(|k| k.ease == Some(Ease::Hold));
        if punch != kill || script.keys.iter().any(|k| k.shake.is_some()) || (kill && !cut) {
            return Err(format!("{what}: punch {punch} cut {cut}; keys {:?}", script.keys.iter().map(|k| (k.frame, k.note.clone().unwrap_or_default(), k.frame_box.map(|b| bx_h(b, r.plan_aspect)))).collect::<Vec<_>>()));
        }
    }
    // (3) hysteresis: a knockback framing within 15% of the exchange's is no change at all (one framing)
    let file = synth_file(false);
    let tracks = Tracks::new(&file, 8.0);
    let hits = hits_on(&file, 1, 0, 1499);
    let shot = Shot { kind: ShotKind::Swing, hits, death: None, why: String::new() };
    let wide = Rules { hysteresis: 10.0, ..Rules::default() };
    let (keys, _, _) = plan_shot(&tracks, &shot, &wide, file.last_frame).ok_or("no plan")?;
    let boxes: Vec<[f32; 4]> = keys.iter().filter_map(|k| k.frame_box).collect();
    if boxes.is_empty() || boxes.iter().any(|b| *b != boxes[0]) {
        return Err(format!("hysteresis: {} framings", boxes.len()));
    }
    let (keys, _, _) = plan_shot(&tracks, &shot, &Rules { hysteresis: 0.0, ..Rules::default() }, file.last_frame).ok_or("no plan")?;
    if !keys.iter().filter_map(|k| k.frame_box).any(|b| b != boxes[0]) {
        return Err("hysteresis 0: the knockback should get its own framing".into());
    }
    // the metrics on a known track: a steady x1.5/s push-in for 60 frames and a reversal
    let row = |frame: i32, dist: f32| FrameStat { frame, directed: true, alive: 2, in_view: 2, framed: 2, framed_in: 2, eye: [0.0, 0.0, dist], target: [0.0; 3], fov: 30.0, eye_z: dist, dist, game_dist: dist, guarded: false };
    let mut v: Vec<FrameStat> = (0..60).map(|f| row(f, 200.0 * 1.5f32.powf(-f as f32 / 60.0))).collect();
    v.extend((60..120).map(|f| row(f, 200.0 / 1.5 * 1.5f32.powf((f - 59) as f32 / 60.0))));
    let m = metrics(&v);
    if (m.zoom_p50 - 1.5).abs() > 0.01 || m.reversals != 1 || m.fast_share < 0.9 || m.cuts != 0 {
        return Err(format!("metrics: {m}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn selftest() {
        super::selftest().unwrap();
    }

    #[test]
    fn spring_settles() {
        use melee_data::slp::{Post, Slp};
        let row = |frame: i32, x: f32| Post { frame, port: 0, follower: false, char_id: 0, action: 14, x, y: 0.0, facing: 1.0, percent: 0.0, shield: 60.0, last_attack: 0, combo: 0, last_hit_by: 6, stocks: 4, state_frame: None, flags: None, misc_as: None, airborne: None, jumps: None, hitlag: None };
        let file = Slp { first_frame: 0, last_frame: 99, post: (0..100).map(|f| row(f, if f < 10 { 0.0 } else { 50.0 })).collect(), ..Default::default() };
        let mut t = super::Tracks::new(&file, 8.0);
        t.prepare(0, 10.0);
        let at = |f| t.at(0, 10.0, f).unwrap()[0];
        // no overshoot (critically damped), monotone, settled after a few spring times
        assert!(at(10) < 50.0 && at(12) > at(11));
        assert!((0..100).all(|f| t.at(0, 10.0, f).unwrap()[0] <= 50.0 + 1e-3));
        assert!((at(60) - 50.0).abs() < 0.5);
        assert_eq!(t.at(0, 0.0, 10).unwrap()[0], 50.0);
    }
}
