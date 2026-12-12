//! Port of the fixed-frame txt pad script (`gw_script_pad.c` part 1, `MELEE_PAD_SCRIPT=<file>.txt`):
//! one segment per line, `<frames> <buttons_hex> [stickX stickY [trigL trigR [cstickX cstickY]]]`, `#` comments;
//! each PADRead consumes one frame, the last segment holds; broadcast to the channels
//! `MELEE_PAD_CHANNELS` names (default "0"). Lua scripts, MELEE_PAD_LIVE, gd.input claims and
//! the pad bot are not ported.
use crate::pad::*;

pub const GW_SCRIPT_MAX: usize = 8192;

/// Set by the host's scene flow each tick: a live match (VS / sudden death) is on.
/// Presents shown so far (main_loop counts them; the play heartbeat logs the count per second).
pub static PRESENTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static IN_MATCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Set by the host's scene flow each tick: the current scene kind (-1 before the first), for `until` lines.
pub static SCENE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
/// Set by the host's scene flow on the stage select: the stage kind under the cursor, for `seek` lines.
pub static HOVER: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
/// Set by the host on the menus each tick: a bracket set's procedure as cue bits (`CUE_*`), for `untilp` lines.
pub static PROC_CUE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Set by the host on the procedure's strike screen: bit `id` for each stage this player may strike, ban or pick now
/// (external ids), for `seekopen` lines.
pub static OPEN_STAGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Set by the host on the stage select while [`OPEN_STAGES`] has any: the stick that steers the cursor to the nearest
/// open stage (`0x1_XX_YY`: valid bit, x, y as bytes; 0 = none), for `seekopen` lines (their own stick is the fallback).
pub static SEEK_STICK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// A new script swapped in mid-run ([`crate::pad_read::PadSystem::swap_script`]): the reports its `until` / `untilp` /
/// `seekpress` / `seekopen` waits read go back to their before-the-first values, so it only sees what the host reports
/// after the swap. Otherwise the old match's scene (GS_VS) ended a next game's `until 2` on its first frame, and the
/// previous game's READY cue a `untilp 4`. PROC_CUE's 0 reads as "no cues" (as at boot), so a swapped script should not
/// start with `untilp !mask` or `seekpress` (they would end at once); the host publishes fresh cues within the tick. HOVER and SEEK_STICK are re-reported every tick (reset off the stage select);
/// IN_MATCH only gates `MELEE_PAD_NO_PAUSE`'s Start mask and is left as is.
pub fn forget_reports() {
    use std::sync::atomic::Ordering::Relaxed;
    SCENE.store(-1, Relaxed);
    PROC_CUE.store(0, Relaxed);
    OPEN_STAGES.store(0, Relaxed);
}
/// [`PROC_CUE`]: this player's declaration is due on the select.
pub const CUE_MY_CHAR: u32 = 1;
/// This player's strike / ban / pick is due and the strike screen is up.
pub const CUE_MY_STAGE: u32 = 2;
/// The game's procedure is settled (`ready`).
pub const CUE_READY: u32 = 4;
/// The set is over.
pub const CUE_DONE: u32 = 8;
/// B8: the chooser's stage is not the set's (A plays it anyway).
pub const CUE_B8: u32 = 16;
/// The set page runs the procedure (fallback) and it is not settled yet.
pub const CUE_FALLBACK: u32 = 32;
/// The set waits for a player (`rejoin_wait`).
pub const CUE_REJOIN: u32 = 64;
/// The opponent's step (guided).
pub const CUE_THEIRS: u32 = 128;
/// [`Segment::cue`] of an `untilp !<mask>` line: until none of the mask's cues is on.
pub const CUE_NOT: u32 = 1 << 31;
/// [`Segment::seek`] of a `seekopen` line: any stage in [`OPEN_STAGES`].
pub const SEEK_OPEN: i16 = -2;
/// [`Segment::seek`] of a `seekpress [on period max]` line: while this player's stage step is on ([`CUE_MY_STAGE`]),
/// steer to an open stage ([`SEEK_STICK`]) and press A on `on` frames of every `period` while one is hovered; done
/// once the step is no longer due (the move went out) or after `max` frames.
pub const SEEK_PRESS: i16 = -3;

fn no_pause() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("MELEE_PAD_NO_PAUSE").is_ok_and(|v| v == "1"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub frames: i32,
    pub buttons: u16,
    pub sx: i8,
    pub sy: i8,
    pub tl: u8,
    pub tr: u8,
    /// The C-stick (port extension: absent = centred, as the C script).
    pub cx: i8,
    pub cy: i8,
    /// Port extension, `until <scene> [buttons_hex [on period]]`: the segment lasts until the scene flow reports scene kind
    /// `until` (checked before each frame; -1 = an ordinary timed segment). While waiting it presses `buttons` for `on`
    /// frames of every `period` (default: held). Lets open-loop test scripts follow scene changes whose length varies.
    pub until: i16,
    /// Port extension, `seek <stage_kind> sx sy [on period max]`: on the stage select, tap the stick (sx, sy) for `on` frames of
    /// every `period` until the hovered stage kind is `seek`, at most `max` frames (default 300; kept in `frames`) (-1 = not a seek line). `buttons` stays 0.
    pub seek: i16,
    /// Port extension, `untilp <cue_mask> [buttons_hex [on period]]`: as `until`, but the segment lasts until a bracket
    /// procedure cue in the mask is on ([`PROC_CUE`]; 0 = not an untilp line). `seekopen sx sy [on period max]` is a
    /// `seek` whose target is any stage open to this player's step ([`SEEK_OPEN`]).
    pub cue: u32,
    pub on: i32,
    pub period: i32,
}

#[derive(Clone, Debug)]
pub struct PadScript {
    pub segments: Vec<Segment>,
    pub chan_mask: u32,
    cursor: usize,
    left: i32,
    /// Frames spent in the current `until` segment.
    waited: i32,
}

/// `sscanf("%d")`: optional sign + digits, stops at the first non-digit. None if no digits.
fn scan_int(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let mut i = 0;
    let neg = match b.first() {
        Some(b'-') => { i = 1; true }
        Some(b'+') => { i = 1; false }
        _ => false,
    };
    let start = i;
    let mut v: i64 = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        v = v.wrapping_mul(10).wrapping_add((b[i] - b'0') as i64);
        i += 1;
    }
    (i > start).then_some(if neg { -v } else { v })
}

/// `sscanf("%x")`: optional sign, optional 0x, hex digits.
fn scan_hex(s: &str) -> Option<u32> {
    let mut t = s;
    let neg = if let Some(r) = t.strip_prefix('-') { t = r; true } else { t = t.strip_prefix('+').unwrap_or(t); false };
    if let Some(r) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        if r.bytes().next().is_some_and(|c| c.is_ascii_hexdigit()) {
            t = r;
        }
    }
    let n = t.bytes().take_while(|c| c.is_ascii_hexdigit()).count();
    if n == 0 {
        return None;
    }
    let v = t[..n].bytes().fold(0u32, |a, c| a.wrapping_mul(16).wrapping_add((c as char).to_digit(16).unwrap()));
    Some(if neg { v.wrapping_neg() } else { v })
}

impl PadScript {
    /// `MELEE_PAD_CHANNELS` parse: digits 0-3; none valid -> channel 0.
    pub fn parse_channels(s: &str) -> u32 {
        let m = s.bytes().filter(|c| (b'0'..=b'3').contains(c)).fold(0u32, |m, c| m | 1 << (c - b'0'));
        if m == 0 { 1 } else { m }
    }

    /// Parse script text (`gw_pad_script_load`'s loop).
    pub fn parse(text: &str, chan_mask: u32) -> Self {
        let mut segments = Vec::new();
        for line in text.lines() {
            if segments.len() >= GW_SCRIPT_MAX {
                break;
            }
            let p = line.trim_start_matches([' ', '\t']);
            if p.is_empty() || p.starts_with('#') || p.starts_with('\r') {
                continue;
            }
            let mut toks = p.split_ascii_whitespace();
            if p.starts_with("untilp") {
                toks.next();
                // `untilp !<mask>`: until none of the mask's cues is on (e.g. press Start until the declaration went out)
                let Some(t) = toks.next() else { continue };
                let (neg, t) = t.strip_prefix('!').map_or((0, t), |r| (CUE_NOT, r));
                let Some(mask) = scan_int(t).filter(|m| *m > 0 && *m < CUE_NOT as i64).map(|m| m as u32 | neg) else { continue };
                let buttons = toks.next().and_then(scan_hex).unwrap_or(0) as u16;
                let on = toks.next().and_then(scan_int).unwrap_or(1).max(1) as i32;
                let period = toks.next().and_then(scan_int).unwrap_or(1).max(1) as i32;
                segments.push(Segment { frames: 1, buttons, sx: 0, sy: 0, tl: 0, tr: 0, cx: 0, cy: 0, until: -1, seek: -1, cue: mask, on, period });
                continue;
            }
            if p.starts_with("seekopen") {
                toks.next();
                let sx = toks.next().and_then(scan_int).unwrap_or(0) as i8;
                let sy = toks.next().and_then(scan_int).unwrap_or(0) as i8;
                let on = toks.next().and_then(scan_int).unwrap_or(2).max(1) as i32;
                let period = toks.next().and_then(scan_int).unwrap_or(20).max(1) as i32;
                let max = toks.next().and_then(scan_int).unwrap_or(300).max(1) as i32;
                segments.push(Segment { frames: max, buttons: 0, sx, sy, tl: 0, tr: 0, cx: 0, cy: 0, until: -1, seek: SEEK_OPEN, cue: 0, on, period });
                continue;
            }
            if p.starts_with("seekpress") {
                toks.next();
                let on = toks.next().and_then(scan_int).unwrap_or(2).max(1) as i32;
                let period = toks.next().and_then(scan_int).unwrap_or(20).max(1) as i32;
                let max = toks.next().and_then(scan_int).unwrap_or(1200).max(1) as i32;
                segments.push(Segment { frames: max, buttons: PAD_BUTTON_A, sx: 0, sy: 0, tl: 0, tr: 0, cx: 0, cy: 0, until: -1, seek: SEEK_PRESS, cue: 0, on, period });
                continue;
            }
            if p.starts_with("until") {
                toks.next();
                let Some(scene) = toks.next().and_then(scan_int) else { continue };
                let buttons = toks.next().and_then(scan_hex).unwrap_or(0) as u16;
                let on = toks.next().and_then(scan_int).unwrap_or(1).max(1) as i32;
                let period = toks.next().and_then(scan_int).unwrap_or(1).max(1) as i32;
                segments.push(Segment { frames: 1, buttons, sx: 0, sy: 0, tl: 0, tr: 0, cx: 0, cy: 0, until: scene as i16, seek: -1, cue: 0, on, period });
                continue;
            }
            if p.starts_with("seek") {
                toks.next();
                let Some(kind) = toks.next().and_then(scan_int) else { continue };
                let sx = toks.next().and_then(scan_int).unwrap_or(0) as i8;
                let sy = toks.next().and_then(scan_int).unwrap_or(0) as i8;
                let on = toks.next().and_then(scan_int).unwrap_or(2).max(1) as i32;
                let period = toks.next().and_then(scan_int).unwrap_or(20).max(1) as i32;
                let max = toks.next().and_then(scan_int).unwrap_or(300).max(1) as i32;
                segments.push(Segment { frames: max, buttons: 0, sx, sy, tl: 0, tr: 0, cx: 0, cy: 0, until: -1, seek: kind as i16, cue: 0, on, period });
                continue;
            }
            let Some(frames) = toks.next().and_then(scan_int) else { continue };
            let Some(buttons) = toks.next().and_then(scan_hex) else { continue };
            // sscanf stops at the first failed conversion: later fields keep 0.
            let mut rest = [0i64; 6];
            for slot in rest.iter_mut() {
                match toks.next().and_then(scan_int) {
                    Some(v) => *slot = v,
                    None => break,
                }
            }
            let frames = frames as i32;
            if frames <= 0 {
                continue;
            }
            segments.push(Segment {
                frames,
                buttons: buttons as u16,
                sx: rest[0] as i8,
                sy: rest[1] as i8,
                tl: rest[2] as u8,
                tr: rest[3] as u8,
                cx: rest[4] as i8,
                cy: rest[5] as i8,
                until: -1,
                seek: -1,
                cue: 0,
                on: 0,
                period: 0,
            });
        }
        Self { segments, chan_mask, cursor: 0, left: 0, waited: 0 }
    }

    /// From `MELEE_PAD_SCRIPT` (a `.txt`) and `MELEE_PAD_CHANNELS`. None if unset, `.lua`, or unreadable.
    pub fn from_env() -> Option<Self> {
        Self::from_env_named("MELEE_PAD_SCRIPT", "MELEE_PAD_CHANNELS", 1)
    }

    /// A second script for other ports (test runs that need two players doing different things, e.g. the Envoy
    /// co-op join and picker): `MELEE_PAD_SCRIPT2` on `MELEE_PAD_CHANNELS2` (default port 2). Applied after the first.
    pub fn from_env_second() -> Option<Self> {
        Self::from_env_named("MELEE_PAD_SCRIPT2", "MELEE_PAD_CHANNELS2", 2)
    }

    fn from_env_named(var: &str, chvar: &str, default_mask: u32) -> Option<Self> {
        let path = std::env::var(var).ok().filter(|p| !p.is_empty())?;
        if path.to_ascii_lowercase().ends_with(".lua") {
            crate::plog!("gw: pad script: .lua scripts are not supported by the Rust platform yet ({path})");
            return None;
        }
        let mask = std::env::var(chvar).ok().filter(|s| !s.is_empty()).map(|s| Self::parse_channels(&s)).unwrap_or(default_mask);
        match std::fs::read_to_string(&path) {
            Ok(t) => {
                let s = Self::parse(&t, mask);
                crate::plog!("gw: pad script: {} segments from {path}", s.segments.len());
                Some(s)
            }
            Err(_) => {
                crate::plog!("gw: pad script: cannot open {path}");
                None
            }
        }
    }

    /// The segment the next `apply` will deliver (None: no script), without consuming it.
    /// Where the script is (segment, frames left in it, frames waited in an `until` / `seek` one): a copy of the script
    /// set to it continues exactly from there ([`Self::set_pos`]), without cloning the segments.
    pub fn pos(&self) -> (usize, i32, i32) {
        (self.cursor, self.left, self.waited)
    }
    pub fn set_pos(&mut self, p: (usize, i32, i32)) {
        (self.cursor, self.left, self.waited) = p;
    }

    pub fn peek_next(&self) -> Option<Segment> {
        if self.segments.is_empty() {
            return None;
        }
        Some(self.segments[self.cursor.min(self.segments.len() - 1)])
    }

    /// `gw_pad_script_apply`: returns the mask of channels driven.
    pub fn apply(&mut self, st: &mut [PADStatus; PAD_CHANMAX]) -> u32 {
        if self.segments.is_empty() {
            return 0;
        }
        // `until` segments: skip the ones whose scene is current, so the frame comes from the next segment
        while self.cursor < self.segments.len() - 1 {
            let g = self.segments[self.cursor];
            let done = if g.until >= 0 {
                SCENE.load(std::sync::atomic::Ordering::Relaxed) == g.until as i32
            } else if g.cue != 0 {
                let on = PROC_CUE.load(std::sync::atomic::Ordering::Relaxed) & g.cue & !CUE_NOT != 0;
                on != (g.cue & CUE_NOT != 0)
            } else if g.seek == SEEK_PRESS {
                PROC_CUE.load(std::sync::atomic::Ordering::Relaxed) & CUE_MY_STAGE == 0 || self.waited >= g.frames
            } else if g.seek == SEEK_OPEN {
                let h = HOVER.load(std::sync::atomic::Ordering::Relaxed);
                let open = OPEN_STAGES.load(std::sync::atomic::Ordering::Relaxed);
                ((0..64).contains(&h) && open & (1u64 << h) != 0) || self.waited >= g.frames
            } else if g.seek >= 0 {
                // a seek gives up after its `max` frames (default 300; the next line takes over: e.g. the other direction)
                HOVER.load(std::sync::atomic::Ordering::Relaxed) == g.seek as i32 || self.waited >= g.frames
            } else {
                false
            };
            if !done {
                break;
            }
            if g.cue != 0 {
                crate::plog!("gw: pad script: untilp {:#x} done after {} frames (cue {:#x})", g.cue, self.waited, PROC_CUE.load(std::sync::atomic::Ordering::Relaxed));
            }
            if g.seek != -1 && self.waited > 0 {
                crate::plog!("gw: pad script: seek {} done after {} frames (hover {})", g.seek, self.waited, HOVER.load(std::sync::atomic::Ordering::Relaxed));
            }
            self.cursor += 1;
            self.left = 0;
            self.waited = 0;
        }
        if self.cursor >= self.segments.len() {
            self.cursor = self.segments.len() - 1;
        }
        if self.segments[self.cursor].until >= 0 || self.segments[self.cursor].seek != -1 || self.segments[self.cursor].cue != 0 {
            let g = self.segments[self.cursor];
            let pulse = self.waited % g.period < g.on;
            let b = if g.seek == SEEK_PRESS {
                let h = HOVER.load(std::sync::atomic::Ordering::Relaxed);
                let open = OPEN_STAGES.load(std::sync::atomic::Ordering::Relaxed);
                if pulse && (0..64).contains(&h) && open & (1u64 << h) != 0 { g.buttons } else { 0 }
            } else if pulse {
                g.buttons
            } else {
                0
            };
            let steer = SEEK_STICK.load(std::sync::atomic::Ordering::Relaxed);
            let (sx, sy) = if g.seek == SEEK_PRESS {
                if steer & 0x1_0000 != 0 { ((steer >> 8) as u8 as i8, steer as u8 as i8) } else { (0, 0) }
            } else if g.seek == SEEK_OPEN && steer & 0x1_0000 != 0 {
                ((steer >> 8) as u8 as i8, steer as u8 as i8)
            } else if pulse {
                (g.sx, g.sy)
            } else {
                (0, 0)
            };
            self.waited += 1;
            let mut driven = 0;
            for (ch, s) in st.iter_mut().enumerate() {
                if self.chan_mask & (1 << ch) == 0 {
                    continue;
                }
                s.button = b;
                s.stickX = sx;
                s.stickY = sy;
                s.substickX = 0;
                s.substickY = 0;
                s.triggerLeft = 0;
                s.triggerRight = 0;
                if IN_MATCH.load(std::sync::atomic::Ordering::Relaxed) && no_pause() {
                    s.button &= !PAD_BUTTON_START;
                }
                s.err = 0;
                driven |= 1 << ch;
            }
            return driven;
        }
        if self.left == 0 {
            self.left = self.segments[self.cursor].frames;
        }
        let g = self.segments[self.cursor];
        let mut driven = 0;
        for (ch, s) in st.iter_mut().enumerate() {
            if self.chan_mask & (1 << ch) == 0 {
                continue;
            }
            s.stickX = g.sx;
            s.stickY = g.sy;
            s.substickX = g.cx;
            s.substickY = g.cy;
            s.triggerLeft = g.tl;
            s.triggerRight = g.tr;
            s.button = g.buttons;
            // MELEE_PAD_NO_PAUSE=1: a script that mashes Start through the menus does not pause a live match
            if IN_MATCH.load(std::sync::atomic::Ordering::Relaxed) && no_pause() {
                s.button &= !PAD_BUTTON_START;
            }
            s.err = 0;
            driven |= 1 << ch;
        }
        self.left -= 1;
        if self.left == 0 {
            self.cursor += 1;
        }
        driven
    }
}
