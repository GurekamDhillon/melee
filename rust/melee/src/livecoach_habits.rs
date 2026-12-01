//! Live coach stage 2: opponent habit tracking (owner's private build only; see `livecoach.rs` for the contract).
//!
//! Read-only on game state: the classifiers see the same per-frame `Pl` snapshot the opening detector sees. Counts
//! live in memory per opponent for the session, keyed by the local-salted hash of the opponent's connect code (the
//! eval bar ratings salt), else by `port/char` when no code is known. Optional save (`livecoach_habits_save`, off by
//! default) writes hashes and counts only to `%APPDATA%\gdmelee\livecoach_habits.json`. No per-frame heap: the book
//! grows only when a new opponent appears at match start.

use crate::livecoach::Pl;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sit {
    Tech = 0,
    Getup = 1,
    Ledge = 2,
    Oos = 3,
    Approach = 4,
}
pub const NSIT: usize = 5;
pub const NOPT: usize = 6;
const SIT_ALL: [Sit; NSIT] = [Sit::Tech, Sit::Getup, Sit::Ledge, Sit::Oos, Sit::Approach];

impl Sit {
    pub fn name(self) -> &'static str {
        ["Tech", "Getup", "Ledge", "OoS", "Approach"][self as usize]
    }
    pub fn key(self) -> &'static str {
        ["tech", "getup", "ledge", "oos", "approach"][self as usize]
    }
    pub fn opt(self, o: usize) -> &'static str {
        let t: &[&str] = match self {
            Sit::Tech => &["in place", "toward", "away", "missed"],
            Sit::Getup => &["stand", "attack", "roll toward", "roll away"],
            Sit::Ledge => &["getup", "roll", "jump", "attack", "drop", "ledgedash"],
            Sit::Oos => &["grab", "jump/aerial", "special", "roll", "spotdodge", "drop shield"],
            Sit::Approach => &["dash attack", "aerial", "grab", "special"],
        };
        t.get(o).copied().unwrap_or("?")
    }
}

/// Counts per situation and option.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Habits {
    pub c: [[u16; NOPT]; NSIT],
}

pub const MIN_SAMPLES: u32 = 5;

impl Habits {
    pub fn add(&mut self, s: Sit, o: usize) {
        if o < NOPT {
            self.c[s as usize][o] = self.c[s as usize][o].saturating_add(1);
        }
    }
    pub fn total(&self, s: Sit) -> u32 {
        self.c[s as usize].iter().map(|&v| v as u32).sum()
    }
    /// The read: (option, count, total) when total >= 5 and the top option is >= 50%.
    pub fn read(&self, s: Sit) -> Option<(usize, u32, u32)> {
        let n = self.total(s);
        if n < MIN_SAMPLES {
            return None;
        }
        let row = &self.c[s as usize];
        let (o, &k) = row.iter().enumerate().max_by_key(|&(i, &v)| (v, core::cmp::Reverse(i)))?;
        (2 * k as u32 >= n).then_some((o, k as u32, n))
    }
}

// Action states (vanilla Melee ids).
fn is_dead(a: i32) -> bool {
    (0..=10).contains(&a)
}
fn is_tumble_or_hitstun(a: i32) -> bool {
    (75..=91).contains(&a) || a == 38
}
const DOWN_BOUND: [i32; 2] = [183, 191];
const DOWN_WAIT: [i32; 2] = [184, 192];
fn is_down(a: i32) -> bool {
    (183..=198).contains(&a)
}
/// Whether entering `DownBound` (`183`/`191`) from `prev` was techable (airborne tumble/fall).
///
/// Verified against Melee's `ftCo_DamageFly_Coll` / `ftCo_Damage_Coll` and `coach/highlights.py`:
/// - Techable: airborne `DamageFall (38)`, `DamageFly* (87..=91)`, and `ShieldBreakFall (247)`
///   (hitstun does NOT disable teching in these states).
/// - Forced: grounded knockdowns (`!prev.airborne`), non-tumble `Damage* (75..=86)`,
///   `Capture`/`Thrown`, and forced re-bounds (e.g. `335`).
fn was_techable_before_downbound(prev: Pl) -> bool {
    prev.airborne && (prev.action == 38 || (87..=91).contains(&prev.action) || prev.action == 247)
}
fn is_tech(a: i32) -> bool {
    (199..=204).contains(&a)
}
fn is_cliff_hold(a: i32) -> bool {
    a == 252 || a == 253
}
fn is_cliff_action(a: i32) -> bool {
    (252..=263).contains(&a)
}
fn is_shield(a: i32) -> bool {
    (178..=182).contains(&a)
}
const GUARD_SET_OFF: i32 = 181;
const GUARD_OFF: i32 = 180;
const ESCAPE_AIR: i32 = 236;
fn is_jump(a: i32) -> bool {
    (24..=28).contains(&a)
}
fn is_aerial(a: i32) -> bool {
    (65..=69).contains(&a)
}
fn is_grab(a: i32) -> bool {
    a == 212 || a == 214
}
fn is_special(a: i32) -> bool {
    a >= 341
}

/// +1 when moving in `dir` takes the opponent toward the local player.
fn toward(dir: f32, opp_x: f32, me_x: f32) -> bool {
    dir * (me_x - opp_x) > 0.0
}

/// One frame's classifier output: a finished sample and/or the moment a situation becomes relevant.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HabitStep {
    pub sample: Option<(Sit, usize)>,
    pub trigger: Option<Sit>,
}

/// Per-match classifier state for the opponent (pure; unit-tested on synthetic sequences).
#[derive(Default)]
pub struct Tracker {
    prev: Option<Pl>,
    /// Missed tech seen; the next getup choice is pending.
    down_open: bool,
    /// Frames left in the "dropped from ledge, is it a ledgedash?" window (0 = none).
    drop_win: u8,
    /// Shield was hit; frames since shield stun ended while still holding shield (None = not armed).
    oos: Option<u8>,
    /// Frames both players have been out of any conversion (neutral) while the opponent is not in disadvantage.
    neutral_frames: u16,
    approach_open: bool,
}

const DROP_WINDOW: u8 = 20;
const OOS_HOLD: u8 = 20;
const NEUTRAL_MIN: u16 = 45;

impl Tracker {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `opp` = the opponent this frame, `me_x` = local player's x, `conv` = some conversion is active.
    pub fn step(&mut self, opp: Pl, me_x: f32, conv: bool) -> HabitStep {
        let a = opp.action;
        let mut out = HabitStep::default();
        let Some(prev) = self.prev.replace(opp) else { return out };
        let p = prev.action;
        if is_dead(a) {
            self.down_open = false;
            self.drop_win = 0;
            self.oos = None;
            self.neutral_frames = 0;
            self.approach_open = false;
            return out;
        }
        let changed = a != p;

        // Tech situation becomes relevant when the opponent starts tumbling.
        if changed && a == 38 && p != 38 {
            out.trigger = Some(Sit::Tech);
        }
        // Tech / missed tech.
        if changed && !is_tech(p) && !is_down(p) {
            match a {
                199 => out.sample = Some((Sit::Tech, 0)),
                200 | 201 => {
                    let dir = if a == 200 { opp.facing } else { -opp.facing };
                    out.sample = Some((Sit::Tech, if toward(dir, opp.x, me_x) { 1 } else { 2 }));
                }
                _ if DOWN_BOUND.contains(&a) => {
                    if was_techable_before_downbound(prev) {
                        out.sample = Some((Sit::Tech, 3));
                    }
                    self.down_open = true;
                    out.trigger = Some(Sit::Getup);
                }
                _ => {}
            }
        }
        // Getup after a missed tech.
        if self.down_open && changed && (DOWN_BOUND.contains(&p) || DOWN_WAIT.contains(&p)) {
            let o = match a {
                186 | 194 => Some(0),
                187 | 195 => Some(1),
                188 | 196 | 189 | 197 => {
                    let dir = if a == 188 || a == 196 { opp.facing } else { -opp.facing };
                    Some(if toward(dir, opp.x, me_x) { 2 } else { 3 })
                }
                _ if DOWN_WAIT.contains(&a) => None,
                _ => {
                    self.down_open = false; // hit while down (jab reset etc.)
                    None
                }
            };
            if let Some(o) = o {
                out.sample = Some((Sit::Getup, o));
                self.down_open = false;
            }
        }
        if !is_down(a) {
            self.down_open = false;
        }

        // Ledge.
        if self.drop_win > 0 {
            if a == ESCAPE_AIR {
                out.sample = Some((Sit::Ledge, 5));
                self.drop_win = 0;
            } else {
                self.drop_win -= 1;
                if self.drop_win == 0 || a == 252 || is_tumble_or_hitstun(a) {
                    out.sample = Some((Sit::Ledge, 4));
                    self.drop_win = 0;
                }
            }
        }
        if changed && a == 252 && !is_cliff_action(p) {
            out.trigger = Some(Sit::Ledge);
        }
        if changed && is_cliff_hold(p) && !is_cliff_hold(a) {
            match a {
                254 | 255 => out.sample = Some((Sit::Ledge, 0)),
                256 | 257 => out.sample = Some((Sit::Ledge, 3)),
                258 | 259 => out.sample = Some((Sit::Ledge, 1)),
                260..=263 => out.sample = Some((Sit::Ledge, 2)),
                _ if is_tumble_or_hitstun(a) || is_cliff_action(a) => {}
                _ => self.drop_win = DROP_WINDOW,
            }
        }

        // Out of shield.
        if changed && a == GUARD_SET_OFF && p != GUARD_SET_OFF {
            self.oos = Some(0);
            out.trigger = Some(Sit::Oos);
        }
        if let Some(held) = self.oos {
            if a == GUARD_SET_OFF {
                self.oos = Some(0);
            } else if is_shield(a) && a != GUARD_OFF {
                if held >= OOS_HOLD {
                    self.oos = None;
                } else {
                    self.oos = Some(held + 1);
                }
            } else {
                let o = if a == GUARD_OFF {
                    Some(5)
                } else if is_grab(a) {
                    Some(0)
                } else if is_jump(a) || is_aerial(a) {
                    Some(1)
                } else if is_special(a) {
                    Some(2)
                } else if a == 233 || a == 234 {
                    Some(3)
                } else if a == 235 {
                    Some(4)
                } else {
                    None
                };
                if let Some(o) = o {
                    out.sample = Some((Sit::Oos, o));
                }
                self.oos = None;
            }
        }

        // First approach in neutral (coarse).
        if conv || is_tumble_or_hitstun(a) || is_down(a) || is_cliff_action(a) {
            self.neutral_frames = 0;
            self.approach_open = false;
        } else {
            self.neutral_frames = self.neutral_frames.saturating_add(1);
            if self.neutral_frames == NEUTRAL_MIN {
                self.approach_open = true;
            }
        }
        if self.approach_open && changed && out.sample.is_none() {
            let o = if a == 50 {
                Some(0)
            } else if is_aerial(a) {
                Some(1)
            } else if is_grab(a) {
                Some(2)
            } else if is_special(a) {
                Some(3)
            } else {
                None
            };
            if let Some(o) = o {
                out.sample = Some((Sit::Approach, o));
                self.approach_open = false;
            }
        }
        out
    }
}

/// Session book: one `Habits` per opponent key (hash, or `port/char` fallback for unknown codes).
#[derive(Default)]
pub struct Book {
    pub entries: Vec<(String, Habits)>,
    pub dirty: bool,
}

impl Book {
    /// Index of `key`, adding it (match start only: the one allocation point).
    pub fn slot(&mut self, key: &str) -> usize {
        if let Some(i) = self.entries.iter().position(|e| e.0 == key) {
            return i;
        }
        self.entries.push((key.to_string(), Habits::default()));
        self.entries.len() - 1
    }

    /// JSON: hashed keys only (code-less fallback keys are never saved).
    pub fn to_json(&self) -> String {
        use core::fmt::Write;
        let mut s = String::from("{\"v\":1,\"opponents\":{");
        let mut first = true;
        for (k, h) in &self.entries {
            if !is_hash_key(k) || SIT_ALL.iter().all(|&t| h.total(t) == 0) {
                continue;
            }
            if !first {
                s.push(',');
            }
            first = false;
            let _ = write!(s, "\n\"{k}\":{{");
            for (i, t) in SIT_ALL.iter().enumerate() {
                let row = &h.c[*t as usize];
                let _ = write!(s, "{}\"{}\":[{},{},{},{},{},{}]", if i > 0 { "," } else { "" }, t.key(), row[0], row[1], row[2], row[3], row[4], row[5]);
            }
            s.push('}');
        }
        s.push_str("\n}}\n");
        s
    }

    /// Tolerant reader for the format `to_json` writes.
    pub fn from_json(text: &str) -> Self {
        let mut b = Book::default();
        let mut rest = text;
        while let Some(q) = rest.find('"') {
            rest = &rest[q + 1..];
            let Some(e) = rest.find('"') else { break };
            let key = &rest[..e];
            rest = &rest[e + 1..];
            if !is_hash_key(key) {
                continue;
            }
            let end = rest.find('}').unwrap_or(rest.len());
            let body = &rest[..end];
            let mut h = Habits::default();
            for t in SIT_ALL {
                let pat = format!("\"{}\":[", t.key());
                if let Some(p) = body.find(&pat) {
                    let nums = &body[p + pat.len()..];
                    let nums = &nums[..nums.find(']').unwrap_or(nums.len())];
                    for (i, v) in nums.split(',').take(NOPT).enumerate() {
                        h.c[t as usize][i] = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            let i = b.slot(key);
            b.entries[i].1 = h;
            rest = &rest[end..];
        }
        b
    }
}

fn is_hash_key(k: &str) -> bool {
    k.len() >= 16 && k.bytes().all(|c| c.is_ascii_hexdigit())
}

pub fn default_habits_path() -> PathBuf {
    crate::livecoach::default_data_path().with_file_name("livecoach_habits.json")
}

pub fn load_book(path: &Path) -> Book {
    std::fs::read_to_string(path).map(|t| Book::from_json(&t)).unwrap_or_default()
}

pub fn save_book(path: &Path, b: &Book) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, b.to_json()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pl(action: i32, x: f32, facing: f32) -> Pl {
        let airborne = action == 38 || (87..=91).contains(&action) || action == 247;
        Pl { action, x, facing, airborne, ..Default::default() }
    }

    fn pl_air(action: i32, airborne: bool) -> Pl {
        Pl { action, x: 0.0, facing: 1.0, airborne, ..Default::default() }
    }

    /// Feed actions (opponent at x=0 facing right, local player at x=me_x); collect samples and triggers.
    fn run(acts: &[i32], facing: f32, me_x: f32) -> (Vec<(Sit, usize)>, Vec<Sit>) {
        let mut t = Tracker::default();
        let (mut s, mut tr) = (vec![], vec![]);
        for &a in acts {
            let o = t.step(pl(a, 0.0, facing), me_x, false);
            s.extend(o.sample);
            tr.extend(o.trigger);
        }
        (s, tr)
    }

    fn run_pl(frames: &[Pl], me_x: f32) -> (Vec<(Sit, usize)>, Vec<Sit>) {
        let mut t = Tracker::default();
        let (mut s, mut tr) = (vec![], vec![]);
        for &f in frames {
            let o = t.step(f, me_x, false);
            s.extend(o.sample);
            tr.extend(o.trigger);
        }
        (s, tr)
    }

    #[test]
    fn tech_options_relative_to_local_player() {
        assert_eq!(run(&[14, 38, 38, 199], 1.0, 10.0).0, vec![(Sit::Tech, 0)]);
        assert_eq!(run(&[14, 38, 200], 1.0, 10.0).0, vec![(Sit::Tech, 1)]); // forward, facing me
        assert_eq!(run(&[14, 38, 200], 1.0, -10.0).0, vec![(Sit::Tech, 2)]);
        assert_eq!(run(&[14, 38, 201], 1.0, 10.0).0, vec![(Sit::Tech, 2)]); // back roll away
        assert_eq!(run(&[14, 38, 38], 1.0, 0.0).1, vec![Sit::Tech]);
    }

    #[test]
    fn missed_tech_then_getup() {
        let (s, tr) = run(&[38, 183, 184, 184, 189], 1.0, 10.0);
        assert_eq!(s, vec![(Sit::Tech, 3), (Sit::Getup, 3)]);
        assert!(tr.contains(&Sit::Getup));
        let (s, _) = run(&[38, 191, 192, 195], 1.0, 10.0);
        assert_eq!(s, vec![(Sit::Tech, 3), (Sit::Getup, 1)]);
        // hit while down: no getup sample
        let (s, _) = run(&[38, 183, 185, 186], 1.0, 10.0);
        assert_eq!(s, vec![(Sit::Tech, 3)]);
    }

    #[test]
    fn missed_tech_excludes_forced_knockdowns() {
        // Techable: airborne DamageFall (38), DamageFly* (87..=91), ShieldBreakFall (247) -> DownBound (183/191)
        for &prev_act in &[38, 87, 88, 89, 90, 91, 247] {
            for &down_act in &[183, 191] {
                let (s, tr) = run_pl(&[pl_air(prev_act, true), pl_air(down_act, false)], 10.0);
                assert_eq!(s, vec![(Sit::Tech, 3)], "prev={prev_act} -> {down_act}");
                assert_eq!(tr, vec![Sit::Getup]);
            }
        }
        // Forced: grounded 38/88, non-tumble Damage (75..=86), Capture/Thrown (224/242), forced rebound (335)
        for &(prev_act, air) in &[
            (38, false),
            (88, false),
            (75, true),
            (80, true),
            (86, false),
            (224, false),
            (242, false),
            (335, true),
            (335, false),
        ] {
            let (s, tr) = run_pl(
                &[pl_air(prev_act, air), pl_air(183, false), pl_air(184, false), pl_air(186, false)],
                10.0,
            );
            assert_eq!(s, vec![(Sit::Getup, 0)], "forced prev={prev_act} air={air} must not emit Sit::Tech");
            assert_eq!(tr, vec![Sit::Getup]);
        }
    }

    #[test]
    fn ledge_options() {
        let (s, tr) = run(&[29, 252, 253, 253, 261], 1.0, 0.0);
        assert_eq!(s, vec![(Sit::Ledge, 2)]);
        assert_eq!(tr, vec![Sit::Ledge]);
        assert_eq!(run(&[252, 253, 255], 1.0, 0.0).0, vec![(Sit::Ledge, 0)]);
        assert_eq!(run(&[252, 253, 258], 1.0, 0.0).0, vec![(Sit::Ledge, 1)]);
        assert_eq!(run(&[252, 253, 257], 1.0, 0.0).0, vec![(Sit::Ledge, 3)]);
        // drop then fall for the whole window
        let mut acts = vec![252, 253, 29];
        acts.extend([29; 25]);
        assert_eq!(run(&acts, 1.0, 0.0).0, vec![(Sit::Ledge, 4)]);
        // drop, jump, airdodge: ledgedash
        assert_eq!(run(&[252, 253, 29, 27, 27, 236, 43], 1.0, 0.0).0, vec![(Sit::Ledge, 5)]);
    }

    #[test]
    fn out_of_shield_options() {
        let (s, tr) = run(&[179, 181, 181, 179, 212], 1.0, 0.0);
        assert_eq!(s, vec![(Sit::Oos, 0)]);
        assert_eq!(tr, vec![Sit::Oos]);
        assert_eq!(run(&[179, 181, 24], 1.0, 0.0).0, vec![(Sit::Oos, 1)]);
        assert_eq!(run(&[179, 181, 355], 1.0, 0.0).0, vec![(Sit::Oos, 2)]);
        assert_eq!(run(&[179, 181, 233], 1.0, 0.0).0, vec![(Sit::Oos, 3)]);
        assert_eq!(run(&[179, 181, 235], 1.0, 0.0).0, vec![(Sit::Oos, 4)]);
        assert_eq!(run(&[179, 181, 180, 14], 1.0, 0.0).0, vec![(Sit::Oos, 5)]);
        // held shield long after stun: no sample
        let mut acts = vec![179, 181];
        acts.extend([179; 30]);
        acts.push(212);
        assert!(run(&acts, 1.0, 0.0).0.is_empty());
    }

    #[test]
    fn first_approach_in_neutral_once() {
        let mut acts = vec![14; 50];
        acts.extend([20, 66, 14, 212]);
        assert_eq!(run(&acts, 1.0, 0.0).0, vec![(Sit::Approach, 1)]);
        // too early in neutral: nothing
        assert!(run(&[14, 14, 50], 1.0, 0.0).0.is_empty());
    }

    #[test]
    fn read_threshold_and_json_roundtrip() {
        let mut h = Habits::default();
        for o in [2, 2, 2, 0] {
            h.add(Sit::Tech, o);
        }
        assert_eq!(h.read(Sit::Tech), None); // 4 samples
        h.add(Sit::Tech, 1);
        assert_eq!(h.read(Sit::Tech), Some((2, 3, 5)));
        h.add(Sit::Tech, 0);
        h.add(Sit::Tech, 0);
        h.add(Sit::Tech, 0);
        assert_eq!(h.read(Sit::Tech), None); // 3/8 below half
        h.c[Sit::Tech as usize] = [1, 1, 4, 0, 0, 0];
        assert_eq!(h.read(Sit::Tech), Some((2, 4, 6)));
        let mut b = Book::default();
        let k = "ab".repeat(32);
        let i = b.slot(&k);
        b.entries[i].1 = h;
        let j = b.slot("p2/Fox");
        b.entries[j].1 = h;
        let txt = b.to_json();
        assert!(!txt.contains("Fox"));
        let r = Book::from_json(&txt);
        assert_eq!(r.entries.len(), 1);
        assert_eq!(r.entries[0], (k, h));
    }
}
