//! Post-match key moments & one-line verdict shown on the results screen (render-only, off by default).
//!
//! Computes everything inside the engine from the match just played by reusing `evalbar`'s per-frame win%
//! and `livecoach::Detector`'s conversion openings. Kept in fixed-size harness arrays (no per-frame heap
//! allocation, never touches sim state/RNG/snapshots/goldens, never active in ranked).
//!
//! Enablement: `MELEE_RESULTS_MOMENTS=1`, `--results-moments`, `results_moments=1` in `settings.cfg`, or
//! Settings -> OVERLAYS -> "Results: key moments".

use core::fmt::Write as _;

use melee_gx::ui::{self as gu, Atlas, UiFrame};
use melee_modhost::ui::cmd::{
    self, Batch, Pen, ALIGN_LEFT, ALIGN_RIGHT, LAYER_OVERLAY, ROLE_LABEL, TEXT_BODY, TEXT_BOLD,
    TEXT_MONO,
};

const ROLE_BODY: i32 = 2;

use crate::evalbar::{is_ranked_now, FrameRaw};
use crate::livecoach::{is_dead, is_disadv, local_port_pref, Detector, Opening, Pl};

const RING_CAP: usize = 512;
const CAND_CAP: usize = 128;
const PENDING_CAP: usize = 16;
const SETTLE_LIMIT_FRAMES: i32 = 180;
const QUIT_MAX_PERCENT: f32 = 5.0;
const QUIT_WINDOW_FRAMES: i32 = 180;
const LABEL_CAP: usize = 64;
const VERDICT_CAP: usize = 96;

// Atlas colour tokens (menu/atlas/tokens.json)
const COL_SCRIM: u32 = 0x05070A_98;
const COL_GROUND: u32 = 0x0D1015_EB;
const COL_PLATE: u32 = 0x1A1F29_EC;
const COL_LINE: u32 = 0x323A4B_E0;
const COL_LINE2: u32 = 0x4A5570_D8;
const COL_IVORY: u32 = 0xF1EBDC_FF;
const COL_TEXT2: u32 = 0xC8C4B8_FF;
const COL_MUTED: u32 = 0x9AA2B4_FF;
const COL_JADE: u32 = 0x4FD6AA_FF;
const COL_JADE_BG: u32 = 0x1F6E57_58;
const COL_ROSE: u32 = 0xEF4F7D_FF;
const COL_ROSE_BG: u32 = 0x6E1F34_58;
const COL_EMBER: u32 = 0xFF7A3D_FF;

#[derive(Clone, Copy, Debug, Default)]
struct WinSample {
    frame: i32,
    p_me: f32,
    dead_lag: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MomentKind {
    Conv,
    Trade,
    Sd,
}

#[derive(Clone, Copy, Debug)]
struct OpenConv {
    attacker: usize,
    opening: Opening,
    start_frame: i32,
    end_frame: i32,
    start_pct: f32,
    end_pct: f32,
    moves: u16,
    p_before_me: f32,
    prev_disadv: bool,
    prev_pct: f32,
}

#[derive(Clone, Copy, Debug)]
struct PendingMoment {
    kind: MomentKind,
    attacker: usize,
    victim: usize,
    opening: Opening,
    start_frame: i32,
    end_frame: i32,
    start_pct: f32,
    end_pct: f32,
    moves: u16,
    did_kill: bool,
    p_before_me: f32,
    deadline_frame: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub kind: MomentKind,
    pub is_mine: bool,
    pub start_frame: i32,
    pub delta_me: f32,
    pub label: [u8; LABEL_CAP],
    pub label_len: u8,
}

impl Default for Moment {
    fn default() -> Self {
        Self {
            kind: MomentKind::Conv,
            is_mine: true,
            start_frame: 0,
            delta_me: 0.0,
            label: [0; LABEL_CAP],
            label_len: 0,
        }
    }
}

impl Moment {
    pub fn label_str(&self) -> &str {
        std::str::from_utf8(&self.label[..(self.label_len as usize).min(LABEL_CAP)]).unwrap_or("")
    }

    pub fn time_str<'a>(&self, buf: &'a mut [u8; 8]) -> &'a str {
        let sec = ((self.start_frame + 123).max(0)) / 60;
        let m = sec / 60;
        let s = sec % 60;
        let mut lb = FixedBuf::<8>::new();
        let _ = write!(lb, "{m}:{s:02}");
        *buf = lb.b;
        std::str::from_utf8(&buf[..lb.len]).unwrap_or("0:00")
    }
}

struct FixedBuf<const N: usize> {
    b: [u8; N],
    len: usize,
}

impl<const N: usize> FixedBuf<N> {
    fn new() -> Self {
        Self { b: [0; N], len: 0 }
    }
}

impl<const N: usize> core::fmt::Write for FixedBuf<N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for ch in s.chars() {
            let mut tmp = [0u8; 4];
            let enc = ch.encode_utf8(&mut tmp).as_bytes();
            if self.len + enc.len() <= N {
                self.b[self.len..self.len + enc.len()].copy_from_slice(enc);
                self.len += enc.len();
            } else {
                break;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MatchSummary {
    pub moments: [Option<Moment>; 3],
    pub n_moments: usize,
    pub verdict: [u8; VERDICT_CAP],
    pub verdict_len: u8,
}

impl MatchSummary {
    pub fn verdict_str(&self) -> &str {
        std::str::from_utf8(&self.verdict[..(self.verdict_len as usize).min(VERDICT_CAP)]).unwrap_or("")
    }
}

/// Harness-owned tracker + results-screen renderer.
pub struct ResultsMoments {
    enabled: bool,
    ranked: bool,
    codes: Option<[Option<String>; 4]>,
    player_code: Option<String>,
    salt: Option<Option<String>>,

    // Per-match active state (fixed-size; no per-frame heap).
    in_match: bool,
    ports: (u8, u8),
    local: usize,
    det: Detector,
    ring: [WinSample; RING_CAP],
    ring_head: usize,
    ring_len: usize,
    last_settled_p_me: f32,
    prev_pl: Option<[Pl; 2]>,
    respawn_exit: [i32; 2],
    prev_raw_act: [i32; 2],
    active_conv: [Option<OpenConv>; 2],
    pending: [Option<PendingMoment>; PENDING_CAP],
    cands: [Moment; CAND_CAP],
    n_cands: usize,
    frames_seen: u32,
    last_raw_frame: i32,
    my_nw: u32,
    opp_nw: u32,
    my_openings: u32,
    my_kills: u32,
    opp_kills: u32,
    my_dmg: f32,
    my_sds: u32,

    // Frozen post-match summary shown on the results screen.
    summary: Option<MatchSummary>,

    // Own renderer state when no UI mod host is active (`slp_play`, or `retail_flow` without UI mods).
    own: Option<(Batch, Atlas)>,
    shown: bool,
}

impl ResultsMoments {
    pub fn from_args(args: &[String], ranked: bool) -> Self {
        let want = args.iter().any(|a| a == "--results-moments")
            || std::env::var("MELEE_RESULTS_MOMENTS")
                .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on" | "yes"))
            || crate::cfg::flag("results_moments", false);
        let mut rm = Self::new(want, ranked);
        rm.player_code = args
            .iter()
            .position(|a| a == "--player")
            .and_then(|i| args.get(i + 1))
            .filter(|c| c.contains('#'))
            .cloned();
        rm
    }

    pub fn new(want_enabled: bool, ranked: bool) -> Self {
        let enabled = want_enabled && !ranked;
        if want_enabled && ranked {
            eprintln!("results_moments: disabled (never allowed in ranked)");
        }
        Self {
            enabled,
            ranked,
            codes: None,
            player_code: None,
            salt: None,
            in_match: false,
            ports: (0, 1),
            local: 0,
            det: Detector::default(),
            ring: [WinSample::default(); RING_CAP],
            ring_head: 0,
            ring_len: 0,
            last_settled_p_me: 0.5,
            prev_pl: None,
            respawn_exit: [0, 0],
            prev_raw_act: [0, 0],
            active_conv: [None, None],
            pending: [None; PENDING_CAP],
            cands: [Moment::default(); CAND_CAP],
            n_cands: 0,
            frames_seen: 0,
            last_raw_frame: 0,
            my_nw: 0,
            opp_nw: 0,
            my_openings: 0,
            my_kills: 0,
            opp_kills: 0,
            my_dmg: 0.0,
            my_sds: 0,
            summary: None,
            own: None,
            shown: false,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled && !self.ranked && !is_ranked_now()
    }

    pub fn set_enabled(&mut self, on: bool) {
        if self.ranked || is_ranked_now() {
            self.enabled = false;
            self.reset_live();
            self.summary = None;
            return;
        }
        self.enabled = on;
        if !on {
            self.reset_live();
            self.summary = None;
        }
    }

    pub fn set_codes(&mut self, codes: [Option<String>; 4]) {
        self.codes = Some(codes);
    }

    pub fn has_summary(&self) -> bool {
        self.is_enabled() && self.summary.is_some()
    }

    pub fn summary(&self) -> Option<&MatchSummary> {
        self.is_enabled().then_some(self.summary.as_ref()).flatten()
    }

    fn reset_live(&mut self) {
        self.in_match = false;
        self.det.reset();
        self.ring_head = 0;
        self.ring_len = 0;
        self.last_settled_p_me = 0.5;
        self.prev_pl = None;
        self.respawn_exit = [0, 0];
        self.prev_raw_act = [0, 0];
        self.active_conv = [None, None];
        self.pending = [None; PENDING_CAP];
        self.n_cands = 0;
        self.frames_seen = 0;
        self.last_raw_frame = 0;
        self.my_nw = 0;
        self.opp_nw = 0;
        self.my_openings = 0;
        self.my_kills = 0;
        self.opp_kills = 0;
        self.my_dmg = 0.0;
        self.my_sds = 0;
    }

    fn port_code(&self, port: u8) -> Option<String> {
        let p = port as usize;
        if p >= 4 {
            return None;
        }
        if let Some(c) = &self.codes {
            return c[p].clone().filter(|s| !s.trim().is_empty());
        }
        let raw = std::env::var("MELEE_SLIPPI_CONNECT_CODES").ok()?;
        raw.split('\t').nth(p).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    fn salt(&mut self) -> Option<String> {
        self.salt
            .get_or_insert_with(|| crate::evalbar::load_or_create_salt(&crate::evalbar::default_ratings_path()).ok())
            .clone()
    }

    fn resolve_local_seat(&mut self, p1_port: u8, p2_port: u8) -> usize {
        let codes = [self.port_code(p1_port), self.port_code(p2_port)];
        let own = self.player_code.clone().or_else(|| {
            let c = melee_modes::tu::slippi_css::user().1;
            (!c.trim().is_empty()).then_some(c)
        });
        if let Some(own) = own.as_deref() {
            if codes.iter().any(|c| c.is_some()) {
                if let Some(salt) = self.salt() {
                    let mine = crate::evalbar::hash_connect_code(&salt, own);
                    for i in 0..2 {
                        if mine.is_some()
                            && codes[i]
                                .as_deref()
                                .and_then(|c| crate::evalbar::hash_connect_code(&salt, c))
                                == mine
                        {
                            return i;
                        }
                    }
                }
            }
        }
        let want = local_port_pref();
        if p2_port as i32 == want { 1 } else { 0 }
    }

    fn push_sample(&mut self, frame: i32, p_me: f32, dead_lag: bool) {
        self.ring[self.ring_head] = WinSample { frame, p_me, dead_lag };
        self.ring_head = (self.ring_head + 1) % RING_CAP;
        if self.ring_len < RING_CAP {
            self.ring_len += 1;
        }
        if !dead_lag {
            self.last_settled_p_me = p_me;
        }
    }

    fn anchor_before(&self, target_frame: i32) -> f32 {
        let mut fallback = self.last_settled_p_me;
        for back in 0..self.ring_len {
            let idx = (self.ring_head + RING_CAP - 1 - back) % RING_CAP;
            let s = self.ring[idx];
            if !s.dead_lag {
                fallback = s.p_me;
                if s.frame <= target_frame {
                    return s.p_me;
                }
            }
        }
        fallback
    }

    fn push_candidate(&mut self, m: Moment) {
        if self.n_cands < CAND_CAP {
            self.cands[self.n_cands] = m;
            self.n_cands += 1;
            return;
        }
        // Replace the weakest candidate by |delta_me|.
        let mut min_i = 0;
        let mut min_v = self.cands[0].delta_me.abs();
        for i in 1..CAND_CAP {
            let v = self.cands[i].delta_me.abs();
            if v < min_v {
                min_v = v;
                min_i = i;
            }
        }
        if m.delta_me.abs() > min_v {
            self.cands[min_i] = m;
        }
    }

    fn queue_pending(&mut self, pm: PendingMoment) {
        if let Some(slot) = self.pending.iter_mut().find(|s| s.is_none()) {
            *slot = Some(pm);
            return;
        }
        // Flush earliest deadline if full.
        let mut best_i = 0;
        for i in 1..PENDING_CAP {
            if self.pending[i].unwrap().deadline_frame < self.pending[best_i].unwrap().deadline_frame {
                best_i = i;
            }
        }
        let old = self.pending[best_i].take().unwrap();
        let m = build_moment(&old, self.local, self.last_settled_p_me);
        self.push_candidate(m);
        self.pending[best_i] = Some(pm);
    }

    /// Observe one live match frame (`in_match` = true). Purely read-only on `fr`.
    pub fn observe_frame(&mut self, fr: &FrameRaw, p1_port: u8, p2_port: u8, p1_prob: f32) {
        if !self.is_enabled() {
            return;
        }
        if !self.in_match || self.ports != (p1_port, p2_port) || fr.frame + 30 < self.last_raw_frame {
            self.reset_live();
            self.in_match = true;
            self.ports = (p1_port, p2_port);
            self.local = self.resolve_local_seat(p1_port, p2_port);
            self.summary = None;
        }
        self.last_raw_frame = fr.frame;

        let p_me = if self.local == 0 { p1_prob } else { 1.0 - p1_prob };
        let dead_lag = (fr.p1.action <= 10 && fr.p1.stocks > 0) || (fr.p2.action <= 10 && fr.p2.stocks > 0);
        self.push_sample(fr.frame, p_me, dead_lag);
        self.frames_seen = self.frames_seen.saturating_add(1);

        let cur = [
            Pl {
                action: fr.p1.action,
                percent: fr.p1.percent,
                stocks: fr.p1.stocks,
                airborne: fr.p1.airborne != 0,
                x: fr.p1.x,
                facing: fr.p1.facing,
            },
            Pl {
                action: fr.p2.action,
                percent: fr.p2.percent,
                stocks: fr.p2.stocks,
                airborne: fr.p2.airborne != 0,
                x: fr.p2.x,
                facing: fr.p2.facing,
            },
        ];

        // Track respawn platform exit (`Rebirth` = 12, `RebirthWait` = 13) for SD vs quit filtering.
        for s in 0..2 {
            let a = cur[s].action;
            if a == 12 || a == 13 {
                self.respawn_exit[s] = fr.frame;
            } else if (self.prev_raw_act[s] == 12 || self.prev_raw_act[s] == 13) && a > 13 {
                self.respawn_exit[s] = fr.frame;
            }
            self.prev_raw_act[s] = a;
        }

        let prev_pl = self.prev_pl.replace(cur);
        let evs = self.det.step(cur);

        // Settle any pending kills whose victim finished respawning, reached deadline, or entered a new conv.
        let any_new_conv = evs[0].is_some() || evs[1].is_some();
        for idx in 0..PENDING_CAP {
            let Some(pm) = self.pending[idx] else { continue };
            let vic_pl = cur[pm.victim];
            let settled_respawn = !dead_lag && vic_pl.action > 13 && fr.frame > pm.end_frame + 12;
            let final_ko = vic_pl.stocks == 0;
            if final_ko || settled_respawn || fr.frame >= pm.deadline_frame || (any_new_conv && fr.frame > pm.end_frame) {
                let p_after = if dead_lag { self.last_settled_p_me } else { p_me };
                let m = build_moment(&pm, self.local, p_after);
                self.pending[idx] = None;
                self.push_candidate(m);
            }
        }

        // Handle simultaneous trades as one combined moment when both sides open on the same frame.
        if let (Some(e0), Some(e1)) = (evs[0], evs[1]) {
            if e0.kind == Opening::Trade && e1.kind == Opening::Trade {
                self.my_openings += 1;
                let p_b = self.anchor_before(fr.frame - 1);
                // Track whichever side represents the local offense; we record one combined trade below if closed.
                let local_ev = if self.local == 0 { e0 } else { e1 };
                let vic = 1 - local_ev.attacker;
                self.active_conv[local_ev.attacker] = Some(OpenConv {
                    attacker: local_ev.attacker,
                    opening: Opening::Trade,
                    start_frame: fr.frame,
                    end_frame: fr.frame,
                    start_pct: local_ev.start_pct,
                    end_pct: cur[vic].percent,
                    moves: 1,
                    p_before_me: p_b,
                    prev_disadv: is_disadv(cur[vic].action),
                    prev_pct: cur[vic].percent,
                });
            }
        }

        let both_live_prev = prev_pl.is_some_and(|p| p[0].stocks > 0 && p[1].stocks > 0);
        for a in 0..2 {
            let v = 1 - a;
            let pv = prev_pl.map(|p| p[v]);
            let cv = cur[v];
            // Only count single-stock drops while both players had >0 stocks (ignores match-end slot zeroing).
            let stock_lost = both_live_prev && pv.is_some_and(|p| p.stocks.saturating_sub(cv.stocks) == 1);

            // Did an active conversion end or get a kill?
            if let Some(mut oc) = self.active_conv[a] {
                if stock_lost {
                    if a == self.local {
                        self.my_kills += 1;
                        self.my_dmg += (oc.end_pct - oc.start_pct).max(0.0);
                    } else {
                        self.opp_kills += 1;
                    }
                    let pm = PendingMoment {
                        kind: if oc.opening == Opening::Trade { MomentKind::Trade } else { MomentKind::Conv },
                        attacker: oc.attacker,
                        victim: v,
                        opening: oc.opening,
                        start_frame: oc.start_frame,
                        end_frame: fr.frame,
                        start_pct: oc.start_pct,
                        end_pct: oc.end_pct,
                        moves: oc.moves.max(1),
                        did_kill: true,
                        p_before_me: oc.p_before_me,
                        deadline_frame: fr.frame + SETTLE_LIMIT_FRAMES,
                    };
                    if cv.stocks == 0 {
                        let p_after = if dead_lag { self.last_settled_p_me } else { p_me };
                        let m = build_moment(&pm, self.local, p_after);
                        self.push_candidate(m);
                    } else {
                        self.queue_pending(pm);
                    }
                    self.active_conv[a] = None;
                } else {
                    // Check if detector closed this conversion (and didn't immediately reopen).
                    let det_active = self.det.is_active(a);
                    if !det_active {
                        if a == self.local {
                            self.my_dmg += (oc.end_pct - oc.start_pct).max(0.0);
                        }
                        let pm = PendingMoment {
                            kind: if oc.opening == Opening::Trade { MomentKind::Trade } else { MomentKind::Conv },
                            attacker: oc.attacker,
                            victim: v,
                            opening: oc.opening,
                            start_frame: oc.start_frame,
                            end_frame: oc.end_frame,
                            start_pct: oc.start_pct,
                            end_pct: oc.end_pct,
                            moves: oc.moves.max(1),
                            did_kill: false,
                            p_before_me: oc.p_before_me,
                            deadline_frame: fr.frame,
                        };
                        let p_after = if dead_lag { self.last_settled_p_me } else { p_me };
                        let m = build_moment(&pm, self.local, p_after);
                        self.push_candidate(m);
                        self.active_conv[a] = None;
                    } else {
                        // Update move count & percent while ongoing.
                        let dp = cv.percent - oc.prev_pct;
                        let dis = is_disadv(cv.action);
                        if !is_dead(cv.action) && (dp > 0.2 || (dis && !oc.prev_disadv)) {
                            oc.moves = oc.moves.saturating_add(1);
                            oc.end_frame = fr.frame;
                        }
                        if !is_dead(cv.action) && cv.percent >= oc.end_pct {
                            oc.end_pct = cv.percent;
                        }
                        oc.prev_disadv = dis;
                        oc.prev_pct = cv.percent;
                        self.active_conv[a] = Some(oc);
                    }
                }
            } else if stock_lost {
                // Victim lost a stock with no active opponent conversion -> SD (or quit).
                let end_pct = pv.map_or(0.0, |p| p.percent);
                let is_quit = end_pct <= QUIT_MAX_PERCENT && (fr.frame - self.respawn_exit[v]) <= QUIT_WINDOW_FRAMES;
                if !is_quit {
                    if v == self.local {
                        self.my_sds += 1;
                        self.opp_kills += 1;
                    } else {
                        self.my_kills += 1;
                    }
                    let sf = (fr.frame - 90).max(0);
                    let p_b = self.anchor_before(sf);
                    let pm = PendingMoment {
                        kind: MomentKind::Sd,
                        attacker: a,
                        victim: v,
                        opening: Opening::NeutralWin,
                        start_frame: sf,
                        end_frame: fr.frame,
                        start_pct: end_pct,
                        end_pct,
                        moves: 0,
                        did_kill: true,
                        p_before_me: p_b,
                        deadline_frame: fr.frame + SETTLE_LIMIT_FRAMES,
                    };
                    if cv.stocks == 0 {
                        let p_after = if dead_lag { self.last_settled_p_me } else { p_me };
                        let m = build_moment(&pm, self.local, p_after);
                        self.push_candidate(m);
                    } else {
                        self.queue_pending(pm);
                    }
                }
            }

            // Start a new conversion if detector opened on this frame (and wasn't already handled by trade pair).
            if let Some(ev) = evs[a] {
                if ev.kind == Opening::Trade && evs[1 - a].is_some() {
                    if a == self.local {
                        self.my_nw += 1;
                    }
                    continue;
                }
                if ev.kind == Opening::NeutralWin {
                    if a == self.local {
                        self.my_nw += 1;
                    } else {
                        self.opp_nw += 1;
                    }
                }
                if a == self.local {
                    self.my_openings += 1;
                }
                let p_b = self.anchor_before(fr.frame - 1);
                self.active_conv[a] = Some(OpenConv {
                    attacker: a,
                    opening: ev.kind,
                    start_frame: fr.frame,
                    end_frame: fr.frame,
                    start_pct: ev.start_pct,
                    end_pct: cv.percent,
                    moves: 1,
                    p_before_me: p_b,
                    prev_disadv: is_disadv(cv.action),
                    prev_pct: cv.percent,
                });
            }
        }
    }

    /// Call once when leaving the match (e.g. entering results screen or replay end) to freeze top 3 moments.
    pub fn finish_match(&mut self) {
        if !self.in_match {
            return;
        }
        self.in_match = false;
        if !self.is_enabled() || self.frames_seen < 60 {
            self.reset_live();
            return;
        }

        let p_end = self.last_settled_p_me;
        for idx in 0..PENDING_CAP {
            if let Some(pm) = self.pending[idx].take() {
                let m = build_moment(&pm, self.local, p_end);
                self.push_candidate(m);
            }
        }
        for a in 0..2 {
            if let Some(oc) = self.active_conv[a].take() {
                if a == self.local {
                    self.my_dmg += (oc.end_pct - oc.start_pct).max(0.0);
                }
                let pm = PendingMoment {
                    kind: if oc.opening == Opening::Trade { MomentKind::Trade } else { MomentKind::Conv },
                    attacker: oc.attacker,
                    victim: 1 - a,
                    opening: oc.opening,
                    start_frame: oc.start_frame,
                    end_frame: oc.end_frame,
                    start_pct: oc.start_pct,
                    end_pct: oc.end_pct,
                    moves: oc.moves.max(1),
                    did_kill: false,
                    p_before_me: oc.p_before_me,
                    deadline_frame: oc.end_frame,
                };
                let m = build_moment(&pm, self.local, p_end);
                self.push_candidate(m);
            }
        }

        let n = self.n_cands;
        self.cands[..n].sort_by(|a, b| {
            b.delta_me
                .abs()
                .partial_cmp(&a.delta_me.abs())
                .unwrap_or(core::cmp::Ordering::Equal)
                .then_with(|| a.start_frame.cmp(&b.start_frame))
        });

        let mut moments = [None; 3];
        let take = n.min(3);
        for i in 0..take {
            moments[i] = Some(self.cands[i]);
        }

        let mut vb = FixedBuf::<VERDICT_CAP>::new();
        format_verdict(
            &mut vb,
            self.my_nw,
            self.opp_nw,
            self.my_openings,
            self.my_kills,
            self.opp_kills,
            self.my_dmg,
            self.my_sds,
        );
        self.summary = Some(MatchSummary {
            moments,
            n_moments: take,
            verdict: vb.b,
            verdict_len: vb.len as u8,
        });
    }

    /// Draw the results-screen key moments card into `b` (`640x480` band space, `LAYER_OVERLAY`).
    /// `compact = true` places the card in the open right columns of `gmResult` (never covering P1/P2 stats);
    /// `compact = false` places a wider bottom-center card for `slp_play`'s end-of-replay freeze.
    pub fn draw(&self, b: &mut Batch, a: &Atlas, compact: bool) {
        let Some(sum) = self.summary() else { return };
        let mut p = Pen::new(0xFFFE);
        p.layer = LAYER_OVERLAY;

        let n_rows = sum.n_moments.max(1);
        let (x, y, w, row_h, row_gap, hdr_h, pad_x, pad_bot, verdict_px, lbl_px, time_px, pill_w) = if compact {
            let cx = if self.ports.0 >= 2 && self.ports.1 >= 2 { 196.0 } else { 374.0 };
            (cx, 146.0f32, 250.0f32, 22.0f32, 3.0f32, 37.0f32, 8.0f32, 8.0f32, 10u32, 9u32, 9u32, 42.0f32)
        } else {
            let ww = 444.0f32;
            let rh = 22.0f32;
            let rg = 3.0f32;
            let hh = 38.0f32;
            let pb = 8.0f32;
            let total_h = hh + n_rows as f32 * rh + (n_rows.saturating_sub(1)) as f32 * rg + pb;
            ((640.0 - ww) * 0.5, 468.0 - total_h, ww, rh, rg, hh, 12.0f32, pb, 11u32, 11u32, 10u32, 56.0f32)
        };
        let h = hdr_h + n_rows as f32 * row_h + (n_rows.saturating_sub(1)) as f32 * row_gap + pad_bot;

        // Soft drop shadow + grounded card shell + crisp 1px border (Atlas tokens).
        b.shape(&p, gu::SHAPE_SHADOW, x, y + 2.0, w, h, 7.0, 0.0, 7.0, COL_SCRIM, 0);
        b.shape(&p, gu::SHAPE_BOX, x, y, w, h, 7.0, 1.0, 0.0, COL_GROUND, COL_LINE2);
        // Subtle top accent bar.
        b.rect(&p, a, x + pad_x, y + 1.0, 44.0, 2.0, COL_EMBER, 0.0);

        // Header: "KEY MOMENTS" tag + one-line verdict cleanly below.
        let r_tag = ROLE_LABEL | TEXT_BOLD | (9 << 16);
        b.text(&p, a, x + pad_x, y + 7.0, r_tag, COL_MUTED, ALIGN_LEFT, 0.0, "KEY MOMENTS");

        let r_verdict = ROLE_BODY | TEXT_BODY | ((verdict_px as i32) << 16);
        let verdict = sum.verdict_str();
        let max_vw = w - 2.0 * pad_x;
        let (vn, _) = melee_gx::ui_font::fit(&a.faces, cmd::style(r_verdict), verdict, max_vw);
        b.text(&p, a, x + pad_x, y + 19.0, r_verdict, COL_TEXT2, ALIGN_LEFT, 0.0, slice_chars(verdict, vn));

        b.rect(&p, a, x + pad_x, y + hdr_h - 3.0, w - 2.0 * pad_x, 1.0, COL_LINE, 0.0);

        if sum.n_moments == 0 {
            b.text(&p, a, x + pad_x, y + hdr_h + 4.0, ROLE_BODY | ((lbl_px as i32) << 16), COL_MUTED, ALIGN_LEFT, 0.0, "No major win% swings.");
            return;
        }

        let rx = x + pad_x;
        let rw = w - 2.0 * pad_x;
        let r_time = ROLE_BODY | TEXT_MONO | ((time_px as i32) << 16);
        let r_lbl = ROLE_BODY | ((lbl_px as i32) << 16);
        let r_delta = ROLE_BODY | TEXT_MONO | TEXT_BOLD | ((time_px as i32) << 16);

        for i in 0..sum.n_moments {
            let Some(m) = sum.moments[i] else { continue };
            let ry = y + hdr_h + i as f32 * (row_h + row_gap);
            let pct = (m.delta_me * 100.0).round() as i32;
            let gain = pct >= 0;
            let accent = if pct == 0 { COL_MUTED } else if gain { COL_JADE } else { COL_ROSE };
            let pill_bg = if pct == 0 { 0x262C3A_90 } else if gain { COL_JADE_BG } else { COL_ROSE_BG };

            // Sub-card surface + left sentiment accent stripe.
            b.shape(&p, gu::SHAPE_BOX, rx, ry, rw, row_h, 4.0, 0.0, 0.0, COL_PLATE, 0);
            b.shape(&p, gu::SHAPE_BOX, rx + 4.0, ry + 4.0, 3.0, row_h - 8.0, 1.5, 0.0, 0.0, accent, 0);

            // Monospace timestamp.
            let mut tbuf = [0u8; 8];
            let ts = m.time_str(&mut tbuf);
            b.text(&p, a, rx + 11.0, ry + 5.5, r_time, COL_MUTED, ALIGN_LEFT, 0.0, ts);

            // Right delta pill.
            let pill_h = 16.0f32;
            let px = rx + rw - pill_w - 4.0;
            let py = ry + (row_h - pill_h) * 0.5;
            b.shape(&p, gu::SHAPE_BOX, px, py, pill_w, pill_h, 3.0, 0.0, 0.0, pill_bg, 0);

            // Crisp analytic up/down triangle inside the pill's left side (flat bar for 0%).
            let tri_x = px + 5.0;
            let tri_y = py + 5.5;
            if pct == 0 {
                b.rect(&p, a, tri_x, tri_y + 2.0, 5.0, 1.5, accent, 0.0);
            } else if gain {
                b.rect(&p, a, tri_x + 2.0, tri_y, 1.0, 1.0, accent, 0.0);
                b.rect(&p, a, tri_x + 1.0, tri_y + 1.0, 3.0, 1.5, accent, 0.0);
                b.rect(&p, a, tri_x, tri_y + 2.5, 5.0, 2.0, accent, 0.0);
            } else {
                b.rect(&p, a, tri_x, tri_y, 5.0, 2.0, accent, 0.0);
                b.rect(&p, a, tri_x + 1.0, tri_y + 2.0, 3.0, 1.5, accent, 0.0);
                b.rect(&p, a, tri_x + 2.0, tri_y + 3.5, 1.0, 1.0, accent, 0.0);
            }

            let mut dbuf = FixedBuf::<12>::new();
            if pct > 0 {
                let _ = write!(dbuf, "+{pct}%");
            } else if pct < 0 {
                let _ = write!(dbuf, "-{}%", pct.abs());
            } else {
                let _ = write!(dbuf, "0%");
            }
            let ds = std::str::from_utf8(&dbuf.b[..dbuf.len]).unwrap_or("0%");
            b.text(&p, a, px + pill_w - 4.0, py + 3.0, r_delta, accent, ALIGN_RIGHT, 0.0, ds);

            // One-line label fitted cleanly between timestamp and delta pill (zero truncation audit warnings).
            let lx = rx + if compact { 40.0 } else { 47.0 };
            let max_lw = (px - 6.0) - lx;
            let lbl = m.label_str();
            let (ln, _) = melee_gx::ui_font::fit(&a.faces, cmd::style(r_lbl), lbl, max_lw);
            b.text(&p, a, lx, ry + 5.0, r_lbl, COL_IVORY, ALIGN_LEFT, 0.0, slice_chars(lbl, ln));
        }
    }

    /// Standalone UI frame for callers without `settings_overlay::Overlay` (`slp_play` / fallback).
    pub fn own_frame(&mut self, show: bool, compact: bool) -> Option<(&UiFrame, &mut Atlas)> {
        let active = show && self.has_summary();
        if !active && !self.shown {
            return None;
        }
        let mut own = self.own.take().unwrap_or_else(|| (Batch::with_capacity(512), Atlas::new()));
        own.0.begin();
        if active {
            self.draw(&mut own.0, &mut own.1, compact);
        }
        own.0.finish(false);
        self.shown = active;
        self.own = Some(own);
        let o = self.own.as_mut().unwrap();
        Some((&o.0.frame, &mut o.1))
    }
}

fn slice_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

fn build_moment(pm: &PendingMoment, local: usize, p_after_me: f32) -> Moment {
    let delta = p_after_me - pm.p_before_me;
    let is_mine = pm.attacker == local;
    let mut lb = FixedBuf::<LABEL_CAP>::new();
    let s_pct = pm.start_pct.floor().max(0.0) as i32;
    let e_pct = pm.end_pct.floor().max(0.0) as i32;
    let nm = pm.moves.max(1);
    let mv_word = if nm == 1 { "move" } else { "moves" };

    match pm.kind {
        MomentKind::Sd => {
            if pm.victim == local {
                let _ = write!(lb, "Self-destructed at {e_pct}%");
            } else {
                let _ = write!(lb, "Opponent SD at {e_pct}%");
            }
        }
        MomentKind::Trade => {
            if delta >= 0.0 {
                let _ = write!(lb, "Trade won → {nm} {mv_word} ({s_pct}→{e_pct}%)");
            } else {
                let _ = write!(lb, "Trade lost → took {s_pct}→{e_pct}%");
            }
        }
        MomentKind::Conv => {
            if is_mine {
                let op = if pm.opening == Opening::CounterHit { "Counter hit" } else { "Neutral win" };
                if pm.did_kill {
                    let _ = write!(lb, "{op} → {nm} {mv_word} → kill at {e_pct}%");
                } else {
                    let _ = write!(lb, "{op} → {nm} {mv_word} ({s_pct}→{e_pct}%)");
                }
            } else {
                let op = if pm.opening == Opening::CounterHit { "Got counter-hit" } else { "Neutral loss" };
                if pm.did_kill {
                    let _ = write!(lb, "{op} → {s_pct}→{e_pct}%, KO");
                } else {
                    let _ = write!(lb, "{op} → took {s_pct}→{e_pct}% ({nm}m)");
                }
            }
        }
    }

    Moment {
        kind: pm.kind,
        is_mine,
        start_frame: pm.start_frame,
        delta_me: delta,
        label: lb.b,
        label_len: lb.len as u8,
    }
}

#[allow(clippy::too_many_arguments)]
fn format_verdict(
    out: &mut FixedBuf<VERDICT_CAP>,
    my_nw: u32,
    opp_nw: u32,
    my_openings: u32,
    my_kills: u32,
    opp_kills: u32,
    my_dmg: f32,
    my_sds: u32,
) {
    let ko_w = if my_kills == 1 { "KO" } else { "KOs" };
    let tot_nw = my_nw + opp_nw;
    if my_openings < 3 || tot_nw == 0 {
        let _ = write!(out, "Match finished ({my_kills}-{opp_kills} KOs)");
        return;
    }
    let nw_pct = ((100.0 * my_nw as f32 / tot_nw as f32).round()) as u32;
    let dpo = my_dmg / my_openings.max(1) as f32;
    if nw_pct >= 55 && my_sds >= 2 {
        let _ = write!(out, "Won neutral {nw_pct}% but {my_sds} SDs cost the game");
    } else if nw_pct >= 55 && my_kills > 0 {
        let opk = my_openings as f32 / my_kills as f32;
        if opk >= 6.5 {
            let _ = write!(out, "Won neutral {nw_pct}% but needed {opk:.1} openings/kill");
        } else {
            let _ = write!(out, "Won neutral {nw_pct}% · {dpo:.0} dmg/op · {opk:.1} op/kill");
        }
    } else if nw_pct < 45 && dpo >= 18.0 {
        let _ = write!(out, "Neutral {nw_pct}% but punished hard ({dpo:.0} dmg/op)");
    } else if nw_pct < 45 {
        let _ = write!(out, "Neutral {nw_pct}% · {dpo:.0} dmg/opening ({my_kills} {ko_w})");
    } else if my_kills > 0 {
        let opk = my_openings as f32 / my_kills as f32;
        let _ = write!(out, "Neutral {nw_pct}% · {dpo:.0} dmg/op · {opk:.1} op/kill");
    } else {
        let _ = write!(out, "Neutral {nw_pct}% · {dpo:.0} dmg/opening (0 KOs)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evalbar::PlayerRaw;

    fn frame(f: i32, a0: i32, p0: f32, s0: i32, a1: i32, p1: f32, s1: i32) -> FrameRaw {
        FrameRaw {
            frame: f,
            stage: 31,
            p1: PlayerRaw { char_id: 22, action: a0, percent: p0, stocks: s0, airborne: 0, ..Default::default() },
            p2: PlayerRaw { char_id: 18, action: a1, percent: p1, stocks: s1, airborne: 0, ..Default::default() },
        }
    }

    #[test]
    fn ranked_guard_keeps_feature_disabled() {
        let mut rm = ResultsMoments::new(true, true);
        assert!(!rm.is_enabled());
        rm.set_enabled(true);
        assert!(!rm.is_enabled());
    }

    #[test]
    fn ring_buffer_wrap_and_anchor() {
        let mut rm = ResultsMoments::new(true, false);
        for f in 0..700 {
            rm.push_sample(f, (f as f32) / 1000.0, f % 20 == 0);
        }
        assert_eq!(rm.ring_len, RING_CAP);
        let a = rm.anchor_before(680);
        assert!((a - 0.679).abs() < 0.002);
    }

    #[test]
    fn conversion_kill_sd_and_top3_sort() {
        let mut rm = ResultsMoments::new(true, false);
        // Neutral frames 0..80
        for f in 0..80 {
            rm.observe_frame(&frame(f, 14, 0.0, 4, 14, 40.0, 4), 0, 1, 0.50);
        }
        // Local player (port 1) opens Marth at 40% -> 3 hits -> KO at 104%, +31% win%
        rm.observe_frame(&frame(80, 14, 0.0, 4, 88, 52.0, 4), 0, 1, 0.54);
        rm.observe_frame(&frame(95, 14, 0.0, 4, 88, 74.0, 4), 0, 1, 0.62);
        rm.observe_frame(&frame(110, 14, 0.0, 4, 88, 104.0, 4), 0, 1, 0.72);
        rm.observe_frame(&frame(125, 14, 0.0, 4, 4, 104.0, 3), 0, 1, 0.75);
        for f in 126..155 {
            rm.observe_frame(&frame(f, 14, 0.0, 4, 14, 0.0, 3), 0, 1, 0.81);
        }
        // Small neutral loss (-9%)
        rm.observe_frame(&frame(200, 88, 12.0, 4, 14, 0.0, 3), 0, 1, 0.79);
        for f in 201..260 {
            rm.observe_frame(&frame(f, 14, 12.0, 4, 14, 0.0, 3), 0, 1, 0.72);
        }
        // Local player SDs at 42% (-25%)
        rm.observe_frame(&frame(350, 14, 42.0, 4, 14, 0.0, 3), 0, 1, 0.72);
        rm.observe_frame(&frame(351, 5, 42.0, 3, 14, 0.0, 3), 0, 1, 0.68);
        for f in 352..380 {
            rm.observe_frame(&frame(f, 14, 0.0, 3, 14, 0.0, 3), 0, 1, 0.47);
        }

        rm.finish_match();
        let sum = rm.summary().expect("summary");
        assert_eq!(sum.n_moments, 3);
        let m0 = sum.moments[0].unwrap();
        let m1 = sum.moments[1].unwrap();
        let m2 = sum.moments[2].unwrap();
        assert!(m0.delta_me.abs() >= m1.delta_me.abs());
        assert!(m1.delta_me.abs() >= m2.delta_me.abs());
        assert!(m0.label_str().contains("kill at 104%"), "got: {}", m0.label_str());
        assert!(m1.label_str().contains("Self-destructed at 42%"), "got: {}", m1.label_str());
        assert!(!sum.verdict_str().is_empty());
    }

    #[test]
    fn quick_quit_at_zero_percent_excluded_from_sd() {
        let mut rm = ResultsMoments::new(true, false);
        for f in 0..90 {
            rm.observe_frame(&frame(f, 14, 0.0, 4, 14, 0.0, 4), 0, 1, 0.50);
        }
        // Quit stock 1 at 0% within 180f
        rm.observe_frame(&frame(90, 5, 0.0, 3, 14, 0.0, 4), 0, 1, 0.25);
        for f in 91..140 {
            rm.observe_frame(&frame(f, 14, 0.0, 3, 14, 0.0, 4), 0, 1, 0.25);
        }
        rm.finish_match();
        let sum = rm.summary().unwrap();
        assert_eq!(sum.n_moments, 0);
    }

    #[test]
    fn render_quads_and_no_audit_warnings() {
        let mut rm = ResultsMoments::new(true, false);
        for f in 0..80 {
            rm.observe_frame(&frame(f, 14, 0.0, 4, 14, 40.0, 4), 0, 1, 0.50);
        }
        rm.observe_frame(&frame(80, 14, 0.0, 4, 88, 95.0, 4), 0, 1, 0.65);
        rm.observe_frame(&frame(95, 14, 0.0, 4, 5, 95.0, 3), 0, 1, 0.78);
        for f in 96..130 {
            rm.observe_frame(&frame(f, 14, 0.0, 4, 14, 0.0, 3), 0, 1, 0.80);
        }
        rm.finish_match();

        let (frame, _atlas) = rm.own_frame(true, false).expect("own frame");
        assert!(!frame.quads.is_empty());
        assert!(rm.own.as_ref().unwrap().0.audit.as_ref().map_or(true, |au| au.out.is_empty()));
        let (frame_c, _atlas_c) = rm.own_frame(true, true).expect("compact frame");
        assert!(!frame_c.quads.is_empty());
    }

    #[test]
    fn teardown_zeroing_ignored_after_match_end() {
        let mut rm = ResultsMoments::new(true, false);
        for f in 0..80 {
            rm.observe_frame(&frame(f, 14, 0.0, 2, 14, 24.0, 2), 0, 1, 0.60);
        }
        // P2 loses stock 2 while P1 stays at 2 stocks
        rm.observe_frame(&frame(80, 14, 0.0, 2, 5, 24.0, 1), 0, 1, 0.78);
        for f in 81..290 {
            rm.observe_frame(&frame(f, 14, 0.0, 2, 14, 0.0, 1), 0, 1, 0.78);
        }
        // P2 loses final stock -> GAME!
        rm.observe_frame(&frame(290, 14, 0.0, 2, 5, 18.0, 0), 0, 1, 0.99);
        // Post-GAME! teardown zeros P1 from 2 -> 0: must not count as Self-destructed
        rm.observe_frame(&frame(291, 0, 0.0, 0, 0, 0.0, 0), 0, 1, 1.0);
        rm.finish_match();
        let sum = rm.summary().unwrap();
        assert_eq!(rm.my_sds, 0);
        assert_eq!(rm.opp_kills, 0);
        assert!(sum.moments.iter().flatten().all(|m| !m.label_str().contains("Self-destructed")));
    }
}
