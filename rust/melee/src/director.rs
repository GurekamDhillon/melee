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
//! sine noise. One output frame per game tick; nothing here changes the speed.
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
        self.target.is_none() && self.eye.is_none() && self.distance.is_none() && self.zoom.is_none() && self.min_distance.is_none() && self.yaw.is_none() && self.pitch.is_none() && self.fov.is_none() && self.fov_scale.is_none() && self.roll.is_none()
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
    /// No living fighter in view: back the camera out until one is.
    pub keep_in_frame: bool,
    /// The view's footprint on the stage plane (z = 0) stays inside the stage's camera bounds grown by this much
    /// (world units; negative = off): past it the backdrop ends and the void shows.
    pub view_margin: f32,
}

impl Default for Safety {
    fn default() -> Self {
        Safety { min_distance: 35.0, min_eye_z: 45.0, min_pitch: -15.0, max_pitch: 45.0, min_fov: 8.0, max_fov: 75.0, keep_in_frame: true, view_margin: 40.0 }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Script {
    pub keys: Vec<Key>,
    pub safety: Safety,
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
            };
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
            "  \"center_y\": {},\n  \"safety\": {{ \"min_distance\": {}, \"min_eye_z\": {}, \"min_pitch\": {}, \"max_pitch\": {}, \"min_fov\": {}, \"max_fov\": {}, \"view_margin\": {}, \"keep_in_frame\": {} }},\n  \"keys\": [\n",
            fnum(self.center_y),
            fnum(sf.min_distance),
            fnum(sf.min_eye_z),
            fnum(sf.min_pitch),
            fnum(sf.max_pitch),
            fnum(sf.min_fov),
            fnum(sf.max_fov),
            fnum(sf.view_margin),
            sf.keep_in_frame
        );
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
}

impl Tracks {
    pub fn new(file: &melee_data::slp::Slp, center_y: f32) -> Tracks {
        let mut raw: [Vec<Option<[f32; 3]>>; 4] = Default::default();
        for (port, r) in raw.iter_mut().enumerate() {
            *r = file.post_by_port(port).iter().map(|p| p.filter(|p| !gone(p.action)).map(|p| [p.x, p.y + center_y, 0.0])).collect();
        }
        Tracks { first: file.first_frame, raw, smooth: HashMap::new() }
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
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStat {
    pub frame: i32,
    pub directed: bool,
    pub alive: u8,
    pub in_view: u8,
    pub eye_z: f32,
    pub dist: f32,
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
        Director { script, tracks, stats: Vec::new(), csv: None, aspect: 16.0 / 9.0 }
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

    /// The pose for `frame` given Melee's (`pose` in, the director's out). False = draw Melee's camera unchanged.
    pub fn eval(&mut self, frame: i32, pose: &mut melee_world::tu::camera::PresentPose) -> bool {
        let game = Orbit::from_eye(pose.eye, pose.interest, pose.fov, pose.roll);
        let keys = &self.script.keys;
        let i = keys.iter().rposition(|k| k.frame <= frame);
        let o = match i {
            None => None,
            Some(i) => {
                let a = &keys[i];
                match keys.get(i + 1) {
                    None => (!a.is_game()).then(|| self.key_pose(a, frame, &game)),
                    Some(b) => {
                        let t = (frame - a.frame) as f32 / (b.frame - a.frame).max(1) as f32;
                        let w = b.ease.unwrap_or(Ease::InOut).at(t);
                        // wholly on Melee's camera: nothing overridden (the frame draws exactly as without a script)
                        if (a.is_game() && b.is_game()) || (a.is_game() && w <= 0.0) || (b.is_game() && w >= 1.0) {
                            None
                        } else {
                            let pa = self.key_pose(a, frame, &game);
                            let pb = self.key_pose(b, frame, &game);
                            Some(pa.lerp(&pb, w))
                        }
                    }
                }
            }
        };
        let (sx, sy) = self.shake(frame);
        let directed = o.is_some() || sx != 0.0 || sy != 0.0;
        let alive = self.tracks.alive(frame);
        let mut guarded = false;
        let (eye, target, fov, roll) = if directed {
            let sf = self.script.safety;
            let mut o = o.unwrap_or(game);
            o.pitch = o.pitch.clamp(sf.min_pitch, sf.max_pitch);
            o.fov = o.fov.clamp(sf.min_fov, sf.max_fov);
            o.dist = o.dist.max(sf.min_distance);
            let place = |o: &Orbit| {
                let mut e = o.eye();
                if e[2] < sf.min_eye_z {
                    // never into the stage: the eye stays in front of the stage plane
                    e[2] = sf.min_eye_z;
                }
                e
            };
            // the stage envelope: the footprint fits inside the camera bounds + view_margin (closer, then slid in)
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
            let mut eye = place(&o);
            if sf.keep_in_frame && !alive.is_empty() {
                for _ in 0..8 {
                    if alive.iter().any(|&p| in_view(eye, o.target, o.fov, self.aspect, p)) {
                        break;
                    }
                    guarded = true;
                    o.dist *= 1.2;
                    eye = place(&o);
                }
            }
            // shake: the eye and the interest move together along the camera's right and up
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
            let eye = [eye[0] + off[0], eye[1] + off[1], eye[2] + off[2]];
            let target = [o.target[0] + off[0], o.target[1] + off[1], o.target[2] + off[2]];
            (eye, target, o.fov, o.roll)
        } else {
            (pose.eye, pose.interest, pose.fov, pose.roll)
        };
        let in_n = alive.iter().filter(|&&p| in_view(eye, target, fov, self.aspect, p)).count();
        let d = [eye[0] - target[0], eye[1] - target[1], eye[2] - target[2]];
        self.stats.push(FrameStat { frame, directed, alive: alive.len() as u8, in_view: in_n as u8, eye_z: eye[2], dist: (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt(), guarded });
        if let Some(w) = self.csv.as_mut() {
            use std::io::Write;
            let _ = writeln!(
                w,
                "{frame},{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{},{},{}",
                directed as u8, pose.eye[0], pose.eye[1], pose.eye[2], pose.interest[0], pose.interest[1], pose.interest[2], pose.fov, eye[0], eye[1], eye[2], target[0], target[1], target[2], fov, alive.len(), in_n, guarded as u8
            );
            // whole rows on disk even when the playback window is closed mid-replay
            if frame % 60 == 0 {
                let _ = w.flush();
            }
        }
        if !directed {
            return false;
        }
        pose.eye = eye;
        pose.interest = target;
        pose.fov = fov;
        pose.roll = roll;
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
        )
    }
}

/// System heap only: filled before the boot and in the render callback under a `SysScope` (rbstatics_allow.tsv).
static DIRECTOR: Mutex<Option<Director>> = Mutex::new(None);

static BOUNDS_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn hook(pose: &mut melee_world::tu::camera::PresentPose) -> bool {
    if !BOUNDS_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let b = stage_bounds();
        log(&format!("stage camera bounds left {:.1} right {:.1} top {:.1} bottom {:.1}", b[0], b[1], b[2], b[3]));
    }
    // the frame being drawn: the replay player's (slp_play::replay_frame advanced it before this tick)
    let Some(frame) = (unsafe { (*std::ptr::addr_of!(crate::REPLAY)).as_ref() }).map(|p| p.frame) else { return false };
    // the director's bookkeeping (stats, the log) lives on the system heap, never in the game arena a rollback restores
    let _sys = melee_engine::arena::SysScope::enter();
    let Ok(mut g) = DIRECTOR.lock() else { return false };
    match g.as_mut() {
        Some(d) => d.eval(frame, pose),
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
                let _ = writeln!(w, "frame,directed,game_eye_x,game_eye_y,game_eye_z,game_int_x,game_int_y,game_int_z,game_fov,eye_x,eye_y,eye_z,int_x,int_y,int_z,fov,alive,in_view,guarded");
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
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    /// The swings to direct (the biggest first) and the smallest |delta| a site swing needs.
    pub max_swings: usize,
    pub min_swing: f32,
    /// Without a moments file: a conversion's clip score (clip.rs) needed to count as a swing.
    pub min_score: f64,
    /// Lead-up: a slow push-in on the fighters' middle over this many frames before the hit, to `push_zoom`.
    pub lead_frames: i32,
    pub push_zoom: f32,
    /// Punch-in: this many frames to get from the push-in to `punch_zoom` (x Melee's distance), held through the hit
    /// freeze plus `punch_hold_after`, with a shake of `shake_per_damage` x damage (capped at `shake_max`).
    pub punch_frames: i32,
    pub punch_zoom: f32,
    pub punch_min_distance: f32,
    pub punch_hold_after: i32,
    pub shake_per_damage: f32,
    pub shake_max: f32,
    /// Back to Melee's camera after a swing.
    pub release_frames: i32,
    /// KO: pull back wide (`ko_zoom`) over `pull_frames`, hold until the stock is gone plus `ko_hold`, then back to
    /// Melee's camera over `ko_release`. The game's last KO pulls to `final_zoom` and stays.
    pub pull_frames: i32,
    pub ko_zoom: f32,
    pub final_zoom: f32,
    pub ko_hold: i32,
    pub ko_release: i32,
    /// The longest look-back from a stock loss to the hit that caused it.
    pub kill_lookback: i32,
    /// Frames of Melee's camera kept between two directed shots (a shot that would come closer is dropped).
    pub min_gap: i32,
    /// Spring time (frames) of the tracked middle.
    pub smooth: f32,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            max_swings: 3,
            min_swing: 0.12,
            min_score: 100.0,
            lead_frames: 90,
            push_zoom: 0.85,
            punch_frames: 4,
            punch_zoom: 0.6,
            punch_min_distance: 70.0,
            punch_hold_after: 6,
            shake_per_damage: 0.08,
            shake_max: 1.6,
            release_frames: 30,
            pull_frames: 24,
            ko_zoom: 1.25,
            final_zoom: 1.4,
            ko_hold: 40,
            ko_release: 45,
            kill_lookback: 300,
            min_gap: 30,
            smooth: 10.0,
        }
    }
}

macro_rules! rules_fields {
    ($m:ident) => {
        $m!(max_swings usize, min_swing f32, min_score f64, lead_frames i32, push_zoom f32, punch_frames i32, punch_zoom f32,
            punch_min_distance f32, punch_hold_after i32, shake_per_damage f32, shake_max f32, release_frames i32,
            pull_frames i32, ko_zoom f32, final_zoom f32, ko_hold i32, ko_release i32, kill_lookback i32, min_gap i32, smooth f32)
    };
}

impl Rules {
    pub fn parse(text: &str) -> Result<Rules, String> {
        let j = Json::parse(text)?;
        let mut r = Rules::default();
        macro_rules! rd {
            ($($n:ident $t:ty),*) => { $( if let Some(Json::Num(v)) = j.get(stringify!($n)) { r.$n = *v as $t; } )* };
        }
        rules_fields!(rd);
        Ok(r)
    }
    pub fn to_json(&self) -> String {
        let mut p = Vec::new();
        macro_rules! wr {
            ($($n:ident $t:ty),*) => { $( p.push(format!("  \"{}\": {}", stringify!($n), self.$n)); )* };
        }
        rules_fields!(wr);
        format!("{{\n{}\n}}\n", p.join(",\n"))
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
    pub hit: Option<Hit>,
    /// The stock loss (KOs).
    pub death: Option<i32>,
    pub why: String,
}

/// Melee's hit freeze for `damage` when the file does not record it (before 3.8.0): floor(damage / 3 + 3), at most 20.
fn est_hitlag(damage: f32) -> i32 {
    ((damage / 3.0 + 3.0).floor() as i32).clamp(1, 20)
}

/// The biggest single hit on `victim` within [a, b].
fn biggest_hit(file: &melee_data::slp::Slp, victim: usize, a: i32, b: i32) -> Option<Hit> {
    let rows = file.post_by_port(victim);
    let mut best: Option<Hit> = None;
    let mut prev: Option<melee_data::slp::Post> = None;
    for p in rows.iter().flatten() {
        let Some(q) = prev.replace(*p) else { continue };
        if p.frame < a || p.frame > b || p.stocks < q.stocks {
            continue;
        }
        let d = p.percent - q.percent;
        if d > 0.5 && best.is_none_or(|h| d >= h.damage) {
            let hitlag = p.hitlag.filter(|&h| h > 0.0).map_or(est_hitlag(d), |h| h.round() as i32 + 1);
            let attacker = (p.last_hit_by < 4).then_some(p.last_hit_by as usize);
            best = Some(Hit { frame: p.frame, hitlag, victim, attacker, damage: d });
        }
    }
    best
}

/// The last hit on `victim` within [a, b] (the one that killed).
fn last_hit(file: &melee_data::slp::Slp, victim: usize, a: i32, b: i32) -> Option<Hit> {
    let rows = file.post_by_port(victim);
    let mut last: Option<Hit> = None;
    let mut prev: Option<melee_data::slp::Post> = None;
    for p in rows.iter().flatten() {
        let Some(q) = prev.replace(*p) else { continue };
        if p.frame < a || p.frame > b || p.stocks < q.stocks {
            continue;
        }
        let d = p.percent - q.percent;
        if d > 0.5 {
            let hitlag = p.hitlag.filter(|&h| h > 0.0).map_or(est_hitlag(d), |h| h.round() as i32 + 1);
            last = Some(Hit { frame: p.frame, hitlag, victim, attacker: (p.last_hit_by < 4).then_some(p.last_hit_by as usize), damage: d });
        }
    }
    last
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
        let hit = last_hit(file, port, death - r.kill_lookback, death);
        let fin = Some((port, death)) == last_loss && file.post_by_port(port).iter().flatten().last().is_some_and(|p| p.stocks == 0);
        shots.push(Shot { kind: if fin { ShotKind::FinalKo } else { ShotKind::Ko }, hit, death: Some(death), why: format!("{} p{} at frame {death}", if fin { "final KO of" } else { "stock loss of" }, port + 1) });
    }
    let mut swings: Vec<Shot> = Vec::new();
    match moments {
        Some((ms, base)) => {
            // by_port's numbering: the moments file says, or whichever of 0- / 1-based names players in this replay
            let fits = |b: i32| ms.iter().all(|m| m.by_port < 0 || present.contains(&((m.by_port - b) as usize)));
            let base = base.unwrap_or(if fits(1) { 1 } else { 0 });
            let mut ms: Vec<&Swing> = ms.iter().filter(|m| m.delta.abs() >= r.min_swing).collect();
            ms.sort_by(|a, b| b.delta.abs().partial_cmp(&a.delta.abs()).unwrap_or(std::cmp::Ordering::Equal));
            for m in ms {
                let by = (m.by_port - base) as usize;
                let victims: Vec<usize> = present.iter().copied().filter(|&p| m.by_port < 0 || p != by).collect();
                let hit = victims.iter().filter_map(|&v| biggest_hit(file, v, m.from, m.to)).max_by(|a, b| a.damage.partial_cmp(&b.damage).unwrap_or(std::cmp::Ordering::Equal));
                if let Some(h) = hit {
                    swings.push(Shot { kind: ShotKind::Swing, hit: Some(h), death: None, why: format!("swing {:+.2} {} by p{} ({}..{}), biggest hit {:.0}% on p{}", m.delta, m.kind, by + 1, m.from, m.to, h.damage, h.victim + 1) });
                }
            }
        }
        None => {
            // the replay's own numbers: clip.rs's conversions (damage, hits, kill), the best non-kill ones
            let mut cs: Vec<crate::clip::Moment> = crate::clip::conversions(file).into_iter().map(crate::clip::moment).filter(|m| !m.kill && m.score >= r.min_score).collect();
            cs.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
            for m in cs {
                if let Some(h) = biggest_hit(file, m.victim, m.start, m.end) {
                    swings.push(Shot { kind: ShotKind::Swing, hit: Some(h), death: None, why: format!("{} on p{} ({:.0}%, {} hits, score {:.0}), biggest hit {:.0}%", m.kind, m.victim + 1, m.damage, m.hits, m.score, h.damage) });
                }
            }
        }
    }
    // a swing that ends in a stock loss is that KO's shot already
    swings.retain(|s| !shots.iter().any(|k| k.hit.is_some() && k.hit.map(|h| h.frame) == s.hit.map(|h| h.frame)));
    swings.truncate(r.max_swings);
    // priority: the final KO, then the swings (best first), then the other stock losses
    let mut out: Vec<Shot> = shots.iter().filter(|s| s.kind == ShotKind::FinalKo).cloned().collect();
    out.extend(swings);
    out.extend(shots.into_iter().filter(|s| s.kind == ShotKind::Ko));
    out
}

/// A shot's keys and the frames it covers (from its first key to its last).
fn shot_keys(s: &Shot, r: &Rules, last_frame: i32) -> (Vec<Key>, i32, i32) {
    let mid = |zoom: f32, ease: Ease, frame: i32, note: &str| Key { frame, ease: Some(ease), target: Some(Target::Midpoint), smooth: r.smooth, zoom: Some(zoom), note: Some(note.into()), ..Default::default() };
    let game = |frame: i32, ease: Ease, note: &str| Key { frame, ease: Some(ease), note: Some(note.into()), ..Default::default() };
    let mut k = Vec::new();
    let mut tail = 0;
    if let Some(h) = s.hit {
        let lead = (h.frame - r.lead_frames).max(-123);
        let push_at = h.frame - r.punch_frames;
        k.push(game(lead, Ease::InOut, &format!("{}: lead-up starts", s.why)));
        k.push(mid(r.push_zoom, Ease::InOut, push_at, "slow push-in on the fighters"));
        let mut punch = mid(r.punch_zoom, Ease::Cubic, h.frame, &format!("punch-in for the {}-frame hit freeze", h.hitlag));
        punch.min_distance = Some(r.punch_min_distance);
        let amp = (h.damage * r.shake_per_damage).min(r.shake_max);
        if amp > 0.05 {
            punch.shake = Some(Shake { amp, freq: 9.0, frames: (h.hitlag + r.punch_hold_after) as u32, seed: (h.frame as u32).wrapping_mul(31).wrapping_add(h.victim as u32) });
        }
        k.push(punch);
        let held = h.frame + h.hitlag + r.punch_hold_after;
        k.push(Key { min_distance: Some(r.punch_min_distance), ..mid(r.punch_zoom, Ease::Linear, held, "held through the freeze") });
        tail = held;
    }
    match (s.kind, s.death) {
        (ShotKind::Swing, _) | (_, None) => {
            k.push(game(tail + r.release_frames, Ease::InOut, "back to Melee's camera"));
        }
        (kind, Some(d)) => {
            let fin = kind == ShotKind::FinalKo;
            let zoom = if fin { r.final_zoom } else { r.ko_zoom };
            let start = if s.hit.is_some() { tail } else { (d - r.lead_frames).max(-123) };
            if s.hit.is_none() {
                k.push(game(start, Ease::InOut, &format!("{}: no hit found (a self-destruct)", s.why)));
            }
            let wide = |frame: i32, ease: Ease, note: &str| Key { frame, ease: Some(ease), zoom: Some(zoom), target: Some(Target::Midpoint), smooth: r.smooth * 2.0, note: Some(note.into()), ..Default::default() };
            k.push(wide((start + r.pull_frames).max(start + 1), Ease::InOut, if fin { "pull back wide for the final KO" } else { "pull back wide for the KO" }));
            if !fin {
                let hold = (d + r.ko_hold).max(start + r.pull_frames + 1);
                k.push(wide(hold, Ease::Linear, "held wide through the KO"));
                k.push(game(hold + r.ko_release, Ease::InOut, "back to Melee's camera"));
            }
        }
    }
    let a = k.first().map_or(0, |k| k.frame);
    let b = if s.kind == ShotKind::FinalKo { last_frame } else { k.last().map_or(0, |k| k.frame) };
    (k, a, b)
}

/// The auto-director: the replay's shots, kept when they do not overlap a better one, as a camera script.
pub fn auto_script(file: &melee_data::slp::Slp, moments: Option<(&[Swing], Option<i32>)>, r: &Rules) -> Script {
    let shots = find_shots(file, moments, r);
    let mut taken: Vec<(i32, i32, Vec<Key>, String)> = Vec::new();
    for s in &shots {
        let (keys, a, b) = shot_keys(s, r, file.last_frame);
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
    Script { keys, safety: Safety::default(), center_y: 8.0, note: Some(format!("auto-director: {} shots from {}", taken.len(), if moments.is_some() { "the moments file" } else { "the replay's own damage / stock / hitlag data" })) }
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
        eprintln!("usage: melee director --replay FILE.slp [--moments SWINGS.json] [--rules RULES.json] [--out SCRIPT.json] | --print-rules | --selftest");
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
    let d = Director { script: s, tracks: Tracks { first: 0, raw: Default::default(), smooth: HashMap::new() }, stats: Vec::new(), csv: None, aspect: 16.0 / 9.0 };
    ck(d.shake(170) == d.shake(170) && d.shake(164 + 14) == (0.0, 0.0) && d.shake(165) != (0.0, 0.0), "shake")?;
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
