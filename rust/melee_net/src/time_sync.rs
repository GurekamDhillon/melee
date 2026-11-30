//! Time sync against a Slippi-wire peer: local pacing only. Nothing here changes what goes on the wire or what a
//! frame computes; it decides when this side holds a frame (it is ahead of the peer), runs one extra frame in a tick
//! (it is behind), and how fast its tick clock runs (the speed nudge).
//!
//! Three rules ([`Rule`]):
//! * **Slippi** (the default against a Slippi-wire peer since port/timesync, Nov 30): Slippi Dolphin mainline's rule as
//!   it is in `CEXISlippi::shouldSkipOnlineFrame` / `shouldAdvanceOnlineFrame` (Source/Core/Core/HW/EXI/
//!   EXI_DeviceSlippi.cpp, project-slippi/dolphin 0653df8; offset from `SlippiNetplayClient::CalcTimeOffsetUs`):
//!   - every 30 online frames the offset is read;
//!   - holds only in the opening (frames up to 120): over 10 ms ahead, `(offset - 10 ms) / frame + 1` frames, at most
//!     5. After frame 120 there are no time-sync holds at all (Slippi's own 2-frames-plus-10-ms / 1-frame branch sits
//!     behind the `frame <= 120` gate, so it never runs: "removed the halting time sync logic after frame 120 in favor
//!     of emulation speed", 8/8/23);
//!   - the behind side runs extra frames: more than a frame plus 10 ms behind, after frame 120, up to 3, one on each
//!     online frame that is a multiple of 5;
//!   - the speed nudge, set at every check that is not held: within -250 us .. 8000 us nothing (100 %); behind, up to
//!     +1 % at 3 frames behind (linear); ahead, up to -0.5 % at 3 frames ahead. Dolphin scales its frame throttle by
//!     `MAIN_EMULATION_SPEED`; here [`TimeSync::speed`] scales the tick clock (one sim tick per due slot, as ever: no
//!     interpolation, no change to a tick's work).
//!   Not ported: the bot-runahead exemption (`opponentRunahead`, registered bot accounts only) and the "possible poor
//!   match performance" banner counters (display only).
//! * **Hero** (P2P Direct, and a Slippi-wire match with `MELEE_TIMESYNC=hero` / `MELEE_TIMESYNC_NEW=1`): Hero's
//!   Source Port rule. As Slippi's for the catch-up, no speed nudge, and after the opening one held frame for a gap
//!   the peer's capped catch-up cannot cover (more than 3 + 1 frames plus the slack). It also turns on the start hold.
//! * **Old** (`MELEE_TIMESYNC=old` / `MELEE_TIMESYNC_OLD=1`, the Slippi-wire default before port/timesync): hold up
//!   to 5 frames on any offset over 10 ms all match; no catch-up, no nudge, no start hold. Kept for A/B runs.
//!
//! The Slippi-wire default was the old rule from Nov 22 to Nov 30 because the staging build of 86dbd5424 (Hero's rule)
//! had an instant HARD desync against a real Slippi player (Dream Land, online frame 125); sections 16-17 of
//! docs/rust-port/notes/slippi-online.md cleared the catch-up path (5,300 forced extra frames vs Slippi Dolphin, 0
//! desyncs). The Slippi rule keeps the old rule's start (no start hold, the old silence limits): only the mid-match
//! pacing changed.

/// One console frame at 59.94 Hz.
pub const FRAME_US: i32 = 16683;
/// An offset this small is left alone.
pub const SLACK_US: i32 = 10_000;
/// Online frames counted as the match start (strict holds, no catch-up).
pub const OPENING: i32 = 120;
/// The most frames the behind side runs extra per check.
pub const MAX_ADVANCE: i32 = 3;
/// Online frames between offset checks.
pub const CHECK_EVERY: i32 = 30;
/// An extra frame runs only on online frames that are multiples of this.
pub const ADVANCE_EVERY: i32 = 5;
/// Before the peer's first pad: how long the start hold waits for a peer still loading.
pub const FIRST_PAD_S: u64 = 30;
/// After it: silence that ends the match.
pub const SILENCE_S: u64 = 7;

/// Frames to hold at an offset check on online frame `frame` (`offset_us` > 0: this side is ahead).
pub fn hold_frames(offset_us: i32, frame: i32) -> i32 {
    if frame <= OPENING {
        if offset_us <= SLACK_US {
            return 0;
        }
        return ((offset_us - SLACK_US) / FRAME_US + 1).min(5);
    }
    (offset_us > SLACK_US + (MAX_ADVANCE + 1) * FRAME_US) as i32
}

/// Extra frames to run after an offset check on online frame `frame` (`offset_us` < 0: this side is behind).
pub fn advance_frames(offset_us: i32, frame: i32) -> i32 {
    if offset_us >= -(FRAME_US + SLACK_US) || frame <= OPENING {
        return 0;
    }
    ((-(offset_us as i64) - SLACK_US as i64) / FRAME_US as i64 + 1).min(MAX_ADVANCE as i64) as i32
}

/// The previous rule (before port/timesync): hold on any offset over the slack, up to 5 frames, all match.
pub fn hold_frames_old(offset_us: i32) -> i32 {
    if offset_us > SLACK_US {
        ((offset_us - SLACK_US) / FRAME_US + 1).min(5)
    } else {
        0
    }
}

/// Slippi's speed nudge: no change while the offset is inside (-250 us, 8000 us).
pub const NUDGE_DEAD_LO_US: i32 = -250;
pub const NUDGE_DEAD_HI_US: i32 = 8000;
/// The most it speeds up (behind) and slows down (ahead), reached at this many frames of offset.
pub const NUDGE_MAX_UP: f32 = 0.01;
pub const NUDGE_MAX_DOWN: f32 = 0.005;
pub const NUDGE_FULL_FRAMES: f32 = 3.0;

/// Which time-sync rule a match runs (module doc).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rule {
    #[default]
    Hero,
    Old,
    Slippi,
}

impl Rule {
    pub fn name(self) -> &'static str {
        match self {
            Rule::Hero => "hero",
            Rule::Old => "old",
            Rule::Slippi => "slippi",
        }
    }
}

/// Whether the A/B switch asks for the previous behaviour.
pub fn old_rule() -> bool {
    std::env::var_os("MELEE_TIMESYNC_OLD").is_some_and(|v| v == "1") || std::env::var("MELEE_TIMESYNC").is_ok_and(|v| v.trim() == "old")
}

/// The rule for a Slippi-wire match (`slippi-netplay`, `play --slippi-*`): Slippi's, unless `MELEE_TIMESYNC=old|hero`
/// (or the older switches `MELEE_TIMESYNC_OLD=1` / `MELEE_TIMESYNC_NEW=1`) asks for another.
pub fn slippi_rule() -> Rule {
    if old_rule() {
        return Rule::Old;
    }
    match std::env::var("MELEE_TIMESYNC").ok().as_deref().map(str::trim) {
        Some("hero") => return Rule::Hero,
        Some("slippi") => return Rule::Slippi,
        _ => {}
    }
    if std::env::var_os("MELEE_TIMESYNC_NEW").is_some_and(|v| v == "1") {
        return Rule::Hero;
    }
    Rule::Slippi
}

/// Slippi's frames to hold at a check on online frame `frame` (the opening only).
pub fn slippi_hold_frames(offset_us: i32, frame: i32) -> i32 {
    if frame > OPENING || offset_us <= SLACK_US {
        return 0;
    }
    ((offset_us - SLACK_US) / FRAME_US + 1).min(5)
}

/// Slippi's speed nudge for an offset: the tick clock's rate (1.0: unchanged).
pub fn slippi_speed(offset_us: i32) -> f32 {
    if offset_us > NUDGE_DEAD_LO_US && offset_us < NUDGE_DEAD_HI_US {
        return 1.0;
    }
    let full = NUDGE_FULL_FRAMES * FRAME_US as f32;
    if offset_us < 0 {
        1.0 + (-(offset_us as f32) / full).min(1.0) * NUDGE_MAX_UP
    } else {
        1.0 - (offset_us as f32 / full).min(1.0) * NUDGE_MAX_DOWN
    }
}

/// `MELEE_TIMESYNC_FORCE_CATCHUP=N[:K]` -> (N, K); unset or malformed: (0, 0).
fn force_catchup_env() -> (i32, i32) {
    let Some(v) = std::env::var("MELEE_TIMESYNC_FORCE_CATCHUP").ok() else { return (0, 0) };
    let mut it = v.split(':');
    let n = it.next().and_then(|x| x.trim().parse::<i32>().ok()).filter(|&n| n > 0).unwrap_or(0);
    let k = it.next().and_then(|x| x.trim().parse::<i32>().ok()).filter(|&k| k > 0).unwrap_or(MAX_ADVANCE);
    if n > 0 { (n, k) } else { (0, 0) }
}

/// What a tick should do.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Step {
    /// frames to hold (`RbSession::request_wait`)
    pub hold: i32,
    /// run one extra frame this tick
    pub advance: bool,
}

/// The per-match time-sync state.
#[derive(Clone, Debug, Default)]
pub struct TimeSync {
    pub rule: Rule,
    /// rule == Old
    pub old: bool,
    checked: i32,
    /// Slippi rule: a check frame that was held runs its advance / speed check once the hold is over
    deferred: bool,
    /// Slippi rule: the tick clock's rate (1.0: unchanged), and this match's range of it and changes
    pub speed: f32,
    pub speed_min: f32,
    pub speed_max: f32,
    pub nudges: i32,
    advanced_on: i32,
    advance_left: i32,
    /// totals this match: frames held, frames run extra, checks that found an offset over the slack
    pub held: i32,
    pub advanced: i32,
    pub offsets_seen: i32,
    /// test hook `MELEE_TIMESYNC_FORCE_CATCHUP=N[:K]` (new rule only, read once per match in `new`): on every Nth
    /// offset check after the opening, start a catch-up of K frames (default MAX_ADVANCE) whatever the offset, so
    /// the extra-frame path runs against a peer on the same clock. 0: off.
    pub force_every: i32,
    pub force_frames: i32,
    checks_after_opening: i32,
}

impl TimeSync {
    /// Hero's rule, or the old one (P2P Direct's choice).
    pub fn new(old: bool) -> Self {
        Self::with_rule(if old { Rule::Old } else { Rule::Hero })
    }

    pub fn with_rule(rule: Rule) -> Self {
        let old = rule == Rule::Old;
        let (force_every, force_frames) = if old { (0, 0) } else { force_catchup_env() };
        TimeSync {
            rule,
            old,
            checked: i32::MIN,
            advanced_on: i32::MIN,
            force_every,
            force_frames,
            speed: 1.0,
            speed_min: 1.0,
            speed_max: 1.0,
            ..Default::default()
        }
    }

    /// The start hold (online frame 2 waits for the peer's first pad) and the short silence limits: Hero's rule only.
    pub fn hero_start(&self) -> bool {
        self.rule == Rule::Hero
    }

    /// The tick clock's rate in parts per million off 1.0 (0: unchanged).
    pub fn speed_ppm(&self) -> i32 {
        ((self.speed as f64 - 1.0) * 1e6).round() as i32
    }

    /// The tick period at the current speed, from a base period.
    pub fn period(&self, base: std::time::Duration) -> std::time::Duration {
        if self.speed == 1.0 {
            base
        } else {
            std::time::Duration::from_nanos((base.as_nanos() as f64 / self.speed as f64).round() as u64)
        }
    }

    /// Slippi's advance side (`shouldAdvanceOnlineFrame` on a check frame): the speed nudge, then a catch-up.
    fn slippi_advance_check(&mut self, off: i32, frame: i32) {
        let sp = slippi_speed(off);
        if sp != self.speed {
            self.nudges += 1;
        }
        self.speed = sp;
        self.speed_min = self.speed_min.min(sp);
        self.speed_max = self.speed_max.max(sp);
        if self.advance_left == 0 {
            self.advance_left = advance_frames(off, frame);
        }
    }

    fn force_check(&mut self, frame: i32, hold: i32) {
        if self.force_every > 0 && frame > OPENING {
            self.checks_after_opening += 1;
            if hold == 0 && self.advance_left == 0 && self.checks_after_opening % self.force_every == 0 {
                self.advance_left = self.force_frames;
            }
        }
    }

    /// Call once per tick with the online frame about to run and the measured offset (read lazily: `offset` is
    /// called on check frames only).
    pub fn step(&mut self, frame: i32, offset: impl FnOnce() -> i32) -> Step {
        let mut st = Step::default();
        if frame <= 0 {
            return st;
        }
        if self.rule == Rule::Slippi {
            if frame % CHECK_EVERY == 0 && frame != self.checked {
                self.checked = frame;
                self.deferred = false;
                let off = offset();
                if off.abs() > SLACK_US {
                    self.offsets_seen += 1;
                }
                st.hold = slippi_hold_frames(off, frame);
                self.held += st.hold;
                if st.hold == 0 {
                    self.slippi_advance_check(off, frame);
                } else {
                    // Dolphin reads the advance side on the tick that finally runs this frame: here, the first tick
                    // after the hold (the opening only, so no catch-up; it sets the speed)
                    self.deferred = true;
                }
                self.force_check(frame, st.hold);
            } else if self.deferred && frame != self.checked {
                self.deferred = false;
                let off = offset();
                self.slippi_advance_check(off, self.checked);
            }
        } else if frame % CHECK_EVERY == 0 && frame != self.checked {
            self.checked = frame;
            let off = offset();
            if off.abs() > SLACK_US {
                self.offsets_seen += 1;
            }
            st.hold = if self.old { hold_frames_old(off) } else { hold_frames(off, frame) };
            if !self.old && st.hold == 0 && self.advance_left == 0 {
                self.advance_left = advance_frames(off, frame);
            }
            self.force_check(frame, st.hold);
            self.held += st.hold;
        }
        if st.hold == 0 && self.advance_left > 0 && frame % ADVANCE_EVERY == 0 && frame != self.advanced_on {
            self.advanced_on = frame;
            self.advance_left -= 1;
            self.advanced += 1;
            st.advance = true;
        }
        st
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_only_as_a_last_resort_after_the_opening() {
        assert_eq!(hold_frames(9_000, 60), 0);
        assert_eq!(hold_frames(11_000, 60), 1);
        assert_eq!(hold_frames(200_000, 90), 5);
        assert_eq!(hold_frames(11_000, 150), 0);
        assert_eq!(hold_frames(SLACK_US + 4 * FRAME_US, 150), 0);
        assert_eq!(hold_frames(SLACK_US + 4 * FRAME_US + 1, 150), 1);
        assert_eq!(hold_frames(1_000_000, 150), 1);
    }

    #[test]
    fn the_behind_side_catches_up_after_the_opening() {
        assert_eq!(advance_frames(-30_000, 90), 0);
        assert_eq!(advance_frames(-(FRAME_US + SLACK_US), 150), 0);
        assert_eq!(advance_frames(-(FRAME_US + SLACK_US) - 1, 150), 2);
        assert_eq!(advance_frames(-1_000_000, 150), 3);
        assert_eq!(advance_frames(i32::MIN, 150), 3);
    }

    #[test]
    fn extra_frames_run_on_every_fifth_frame_once() {
        let mut t = TimeSync::new(false);
        assert_eq!(t.step(150, || -60_000), Step { hold: 0, advance: true });
        assert!(!t.step(150, || 0).advance, "the same frame does not advance twice");
        assert!(!t.step(152, || 0).advance);
        assert!(t.step(155, || 0).advance);
        assert!(t.step(160, || 0).advance);
        assert!(!t.step(165, || 0).advance);
        assert_eq!(t.advanced, 3);
    }

    #[test]
    fn slippi_wire_defaults_to_the_slippi_rule() {
        if ["MELEE_TIMESYNC", "MELEE_TIMESYNC_NEW", "MELEE_TIMESYNC_OLD"].iter().all(|k| std::env::var_os(k).is_none()) {
            assert_eq!(slippi_rule(), Rule::Slippi);
        }
    }

    #[test]
    fn slippi_holds_only_in_the_opening() {
        assert_eq!(slippi_hold_frames(10_000, 30), 0);
        assert_eq!(slippi_hold_frames(10_001, 30), 1);
        assert_eq!(slippi_hold_frames(SLACK_US + FRAME_US, 60), 2);
        assert_eq!(slippi_hold_frames(1_000_000, 120), 5);
        assert_eq!(slippi_hold_frames(1_000_000, 150), 0, "no time-sync hold after frame 120");
        let mut t = TimeSync::with_rule(Rule::Slippi);
        let held: i32 = (1..=3000).map(|f| t.step(f, || 500_000).hold).sum();
        assert_eq!(held, 20, "4 opening checks x 5 frames, then none");
    }

    #[test]
    fn slippi_speed_nudge() {
        assert_eq!(slippi_speed(0), 1.0);
        assert_eq!(slippi_speed(-249), 1.0);
        assert_eq!(slippi_speed(7_999), 1.0);
        assert!(slippi_speed(-250) > 1.0);
        assert!(slippi_speed(8_000) < 1.0);
        assert!((slippi_speed(-3 * FRAME_US) - 1.01).abs() < 1e-6);
        assert!((slippi_speed(-1_000_000) - 1.01).abs() < 1e-6);
        assert!((slippi_speed(3 * FRAME_US) - 0.995).abs() < 1e-6);
        assert!((slippi_speed(i32::MAX) - 0.995).abs() < 1e-6);
        assert!((slippi_speed(-FRAME_US) - (1.0 + 0.01 / 3.0)).abs() < 1e-6);
        let mut t = TimeSync::with_rule(Rule::Slippi);
        t.step(150, || -2 * FRAME_US);
        assert!(t.speed > 1.0 && t.speed_ppm() > 6000 && t.speed_ppm() < 7000);
        let base = std::time::Duration::from_micros(FRAME_US as u64);
        assert!(t.period(base) < base);
        t.step(180, || 0);
        assert_eq!((t.speed, t.speed_ppm(), t.period(base)), (1.0, 0, base));
        assert_eq!(t.nudges, 2);
    }

    #[test]
    fn slippi_catches_up_like_hero_after_the_opening() {
        let mut t = TimeSync::with_rule(Rule::Slippi);
        assert_eq!(t.step(90, || -60_000), Step::default(), "no catch-up in the opening");
        assert_eq!(t.step(150, || -60_000), Step { hold: 0, advance: true });
        assert!(t.step(155, || 0).advance);
        assert!(t.step(160, || 0).advance);
        assert!(!t.step(165, || 0).advance);
        assert_eq!(t.advanced, 3);
    }

    #[test]
    fn slippi_reads_the_speed_after_an_opening_hold() {
        let mut t = TimeSync::with_rule(Rule::Slippi);
        assert_eq!(t.step(60, || 40_000).hold, 2);
        assert_eq!(t.speed, 1.0, "the held check does not set the speed");
        let mut asked = false;
        t.step(60, || {
            asked = true;
            0
        });
        assert!(!asked, "the same frame again (held) is not a new check");
        t.step(61, || 20_000);
        assert!(t.speed < 1.0, "the first tick after the hold reads the advance side");
    }

    #[test]
    fn a_forced_catch_up_runs_on_every_nth_check_after_the_opening() {
        let mut t = TimeSync::new(false);
        t.force_every = 2;
        t.force_frames = 3;
        let mut adv = vec![];
        for f in 1..=300 {
            if t.step(f, || 0).advance {
                adv.push(f);
            }
        }
        // checks at 150 (1st), 180 (2nd: forced), 210, 240 (forced), 270, 300 (forced): 3 frames each on multiples of 5
        assert_eq!(adv, vec![180, 185, 190, 240, 245, 250, 300]);
    }

    #[test]
    fn the_old_rule_holds_all_match_and_never_advances() {
        let mut t = TimeSync::new(true);
        assert_eq!(t.step(300, || 30_000).hold, 2);
        assert_eq!(t.step(330, || -90_000), Step::default());
    }
}
