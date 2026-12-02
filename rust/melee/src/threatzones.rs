//! Experimental world-space threat zone and own reach overlay (render-only, off by default).
//!
//! Draws behind Melee's HUD and in front of the stage/fighters via `melee_gx::world_overlay`:
//! - Opponent's threat zone: live active `fp.x914` hitboxes as crisp outlines (swept capsule when
//!   moving) in the opponent's port color, plus a soft low-opacity shaded region built from the
//!   opponent's real first-active-frame move hitboxes (extracted once per fighter from loaded
//!   subaction scripts + `FigaTree` forward kinematics, never guessed) scaled by current readiness.
//! - Local player's own reach: faint outline ribbon in the player's port color showing where
//!   fastest neutral/aerial/grab options connect if pressed now.
//!
//! Enablement & safety:
//! - Off by default. Enable with `MELEE_THREATZONES=1`, `threatzones=1` in `settings.cfg`,
//!   `--threatzones`, or Settings -> OVERLAYS -> "Coach: threat zones".
//! - **Hard-off in Ranked** (`--mm-mode ranked`, `MELEE_MM_MODE=ranked`, `MELEE_RANKED=1`).
//! - Strictly read-only on game state (reads `Host::aram` directly without calling `lbArq`),
//!   instance-owned (no heap statics / thread_locals), zero per-frame heap allocations in steady state.

use std::f32::consts::FRAC_PI_2;
use std::time::Instant;
use std::vec::Vec;

use melee_gx::fx::Camera;
use melee_gx::render::Renderer;
use melee_gx::world_overlay::{WorldOverlayFrame, WorldVert, MAX_VERTS};
use melee_runtime::dat::DatArchive;
use melee_runtime::jobj::{make_matrix_local, JOBJ_CLASSICAL_SCALE};
use melee_runtime::mtx::{self, Mtx, Quaternion, Vec3};
use melee_runtime::spline::get_helmite;
use melee_types::*;

const RAYS: usize = 64;
const MAX_BONES: usize = 256;
const BODY_CENTER_Y: f32 = 8.0;
const MAX_LOOKAHEAD_FRAMES: f32 = 24.0;
const CIRCLE_SEGS: usize = 28;
const CAPSULE_CAP_SEGS: usize = 12;
const INITIAL_VERT_CAP: usize = 8192;

/// Standard Melee port RGB colors matching `evalbar.rs` (P1 red, P2 blue, P3 yellow, P4 green).
/// Future (look-ahead) zones: teal, a hue none of the port colours (red, blue, yellow, green) or the purple stages use.
const FUTURE_RGB: [u8; 3] = [60, 245, 215];
const PORT_RGB: [[u8; 3]; 4] = [
    [235, 65, 65],
    [65, 145, 245],
    [240, 200, 50],
    [70, 210, 105],
];

const CANDIDATE_MOVES: &[(i32, bool, bool)] = &[
    // (msid, is_aerial, is_grab)
    (ftCo_MS_Attack11 as i32, false, false),
    (ftCo_MS_AttackDash as i32, false, false),
    (ftCo_MS_AttackS3S as i32, false, false),
    (ftCo_MS_AttackHi3 as i32, false, false),
    (ftCo_MS_AttackLw3 as i32, false, false),
    (ftCo_MS_AttackS4S as i32, false, false),
    (ftCo_MS_AttackHi4 as i32, false, false),
    (ftCo_MS_AttackLw4 as i32, false, false),
    (ftCo_MS_Catch as i32, false, true),
    (ftCo_MS_CatchDash as i32, false, true),
    (ftCo_MS_AttackAirN as i32, true, false),
    (ftCo_MS_AttackAirF as i32, true, false),
    (ftCo_MS_AttackAirB as i32, true, false),
    (ftCo_MS_AttackAirHi as i32, true, false),
    (ftCo_MS_AttackAirLw as i32, true, false),
];

/// Extracted hitbox sphere relative to the fighter origin (`cur_pos`), facing right (+X).
#[derive(Clone, Copy, Debug)]
struct ExtractedHitbox {
    dx_fwd: f32,
    dy: f32,
    radius: f32,
}

#[derive(Clone, Debug)]
struct MoveOption {
    msid: i32,
    is_aerial: bool,
    is_grab: bool,
    startup_frames: f32,
    hitboxes: Vec<ExtractedHitbox>,
}

struct FighterMoveTable {
    kind: i32,
    scale_y: f32,
    moves: Vec<MoveOption>,
}

#[derive(Clone, Copy)]
struct LiveFighterSnap {
    port: u8,
    kind: i32,
    action: i32,
    x: f32,
    y: f32,
    facing: f32,
    scale_y: f32,
    grounded: bool,
    hitstun: f32,
    hitlag: f32,
    jumpsquat: f32,
    allow_interrupt: bool,
    cur_anim_frame: f32,
    frame_speed: f32,
    anim_end_frame: f32,
    stocks: i32,
    vx: f32,
    vy: f32,
    active_caps: [ActiveCap; 4],
    active_len: usize,
    spot_msid: i32,
    spot_frame: f32,
    fp_ptr: *const Fighter,
}

#[derive(Clone, Copy, Default)]
struct ActiveCap {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    radius: f32,
    swept: bool,
    is_grab: bool,
}

#[derive(Clone, Copy)]
struct SmoothedZone {
    valid: bool,
    port: u8,
    last_cx: f32,
    last_cy: f32,
    fade: f32,
    outer: [f32; RAYS],
    inner: [f32; RAYS],
}

impl Default for SmoothedZone {
    fn default() -> Self {
        Self {
            valid: false,
            port: 0,
            last_cx: 0.0,
            last_cy: 0.0,
            fade: 0.0,
            outer: [0.0; RAYS],
            inner: [0.0; RAYS],
        }
    }
}

/// Harness-owned behind-HUD threat-zone and reach controller.
pub struct ThreatZones {
    enabled: bool,
    ranked: bool,
    lookahead_enabled: bool,
    /// the worker follows the whole session (retail_flow's follow mode): not stopped when a match ends
    pub keep_lookahead: bool,
    lookahead_unrated: bool,
    lookahead_params: crate::lookahead_worker::LookaheadParams,
    lookahead_draw_branches: usize,
    in_match: bool,
    log: bool,
    player_code: Option<String>,
    codes: Option<[Option<String>; 4]>,
    port_override: Option<u8>,
    ray_dir: [(f32, f32); RAYS],
    cache: Vec<FighterMoveTable>,
    zones: [SmoothedZone; 2],
    future_valid: bool,
    future_cx: f32,
    future_cy: f32,
    future_fade: f32,
    future_port: u8,
    future_far: [f32; RAYS],
    future_near: [f32; RAYS],
    future_prob: [f32; RAYS],
    #[cfg(feature = "private-lookahead")]
    lookahead: Option<crate::lookahead_worker::LookaheadClient>,
    build_verts: Vec<WorldVert>,
    upload_frame: WorldOverlayFrame,
    frames: u64,
    obs_ticks: u64,
    total_ns: u64,
    max_ns: u64,
    future_frames: u64,
    future_total_ns: u64,
    future_max_ns: u64,
    peak_verts: usize,
    spot_checked: u64,
    logged_ticks: u8,
}

impl ThreatZones {
    pub fn from_args(args: &[String], ranked: bool) -> Self {
        let env_on = std::env::var("MELEE_THREATZONES")
            .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on" | "yes"));
        let want = env_on
            || args.iter().any(|a| a == "--threatzones")
            || crate::cfg::flag("threatzones", false);
        let mut tz = Self::new(want, ranked);
        tz.player_code = args
            .iter()
            .position(|a| a == "--player")
            .and_then(|i| args.get(i + 1))
            .filter(|c| c.contains('#'))
            .cloned();
        let env_la = std::env::var("MELEE_LOOKAHEAD")
            .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on" | "yes"));
        let want_la = env_la
            || args.iter().any(|a| a == "--lookahead")
            || crate::cfg::flag("lookahead", false);
        if want_la {
            let (ok, why) = crate::lookahead_worker::lookahead_allowed(args, tz.lookahead_unrated);
            if ok {
                tz.lookahead_enabled = true;
            } else if let Some(msg) = why {
                eprintln!("lookahead: {msg}");
            }
        }
        tz
    }

    pub fn new(want_enabled: bool, ranked: bool) -> Self {
        let enabled = want_enabled && !ranked;
        if want_enabled && ranked {
            eprintln!("threatzones: disabled (never allowed in ranked)");
        }
        let log = std::env::var("MELEE_THREATZONES_LOG")
            .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on" | "yes"));
        let port_override = std::env::var("MELEE_THREATZONES_PORT")
            .or_else(|_| std::env::var("MELEE_LIVECOACH_PORT"))
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .filter(|&p| (1..=4).contains(&p))
            .map(|p| p - 1);
        let lookahead_params = crate::lookahead_worker::LookaheadParams::from_env();
        let lookahead_draw_branches = std::env::var("MELEE_LOOKAHEAD_DRAW_BRANCHES")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .map_or(1, |n| n.clamp(1, crate::lookahead_worker::MAX_FUTURE_BRANCHES));
        let mut ray_dir = [(1.0f32, 0.0f32); RAYS];
        for (i, d) in ray_dir.iter_mut().enumerate() {
            let theta = (i as f32) * (std::f32::consts::TAU / RAYS as f32);
            *d = (theta.cos(), theta.sin());
        }
        Self {
            enabled,
            ranked,
            lookahead_enabled: false,
            keep_lookahead: false,
            lookahead_unrated: lookahead_params.unrated_opt_in,
            lookahead_params,
            lookahead_draw_branches,
            in_match: false,
            log,
            player_code: None,
            codes: None,
            port_override,
            ray_dir,
            cache: Vec::new(),
            zones: [SmoothedZone::default(); 2],
            future_valid: false,
            future_cx: 0.0,
            future_cy: 0.0,
            future_fade: 0.0,
            future_port: 1,
            future_far: [0.0; RAYS],
            future_near: [0.0; RAYS],
            future_prob: [0.0; RAYS],
            #[cfg(feature = "private-lookahead")]
            lookahead: None,
            build_verts: Vec::with_capacity(INITIAL_VERT_CAP),
            upload_frame: WorldOverlayFrame {
                cam: None,
                verts: Vec::with_capacity(INITIAL_VERT_CAP),
            },
            frames: 0,
            obs_ticks: 0,
            total_ns: 0,
            max_ns: 0,
            future_frames: 0,
            future_total_ns: 0,
            future_max_ns: 0,
            peak_verts: 0,
            spot_checked: 0,
            logged_ticks: 0,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled && !self.ranked
    }

    pub fn is_lookahead_enabled(&self) -> bool {
        self.lookahead_active()
    }

    #[inline]
    pub fn lookahead_active(&self) -> bool {
        crate::lookahead_worker::lookahead_feature_enabled()
            && self.lookahead_enabled
            && !self.ranked
            && !crate::evalbar::is_ranked_now()
            && (!crate::lookahead_worker::is_unrated_now() || self.lookahead_unrated)
    }

    pub fn wants_codes(&self) -> bool {
        (self.is_enabled() || self.lookahead_active()) && self.player_code.is_some()
    }

    pub fn set_codes(&mut self, codes: [Option<String>; 4]) {
        self.codes = Some(codes);
    }

    #[inline]
    pub fn active(&self) -> bool {
        (self.enabled || self.lookahead_active()) && !self.ranked && !crate::evalbar::is_ranked_now()
    }

    /// Live toggle from Settings -> OVERLAYS (refused in ranked).
    pub fn set_enabled(&mut self, on: bool) {
        if self.ranked || crate::evalbar::is_ranked_now() {
            self.enabled = false;
            self.in_match = false;
            self.reset_state();
            return;
        }
        self.enabled = on;
        if !on && !self.lookahead_active() {
            self.in_match = false;
            self.reset_state();
        }
    }

    /// Live toggle for future look-ahead from Settings -> OVERLAYS (refused in ranked/feature-off).
    pub fn set_lookahead_enabled(&mut self, on: bool) {
        if !crate::lookahead_worker::lookahead_feature_enabled()
            || self.ranked
            || crate::evalbar::is_ranked_now()
            || (crate::lookahead_worker::is_unrated_now() && !self.lookahead_unrated)
        {
            self.lookahead_enabled = false;
            self.stop_lookahead_detached();
            return;
        }
        self.lookahead_enabled = on;
        if !on {
            self.stop_lookahead_detached();
        }
    }

    fn reset_future_state(&mut self) {
        self.future_valid = false;
        self.future_fade = 0.0;
        self.future_far = [0.0; RAYS];
        self.future_near = [0.0; RAYS];
        self.future_prob = [0.0; RAYS];
    }

    fn reset_state(&mut self) {
        self.build_verts.clear();
        self.upload_frame.cam = None;
        self.upload_frame.verts.clear();
        self.zones = [SmoothedZone::default(); 2];
        self.reset_future_state();
    }

    #[cfg(feature = "private-lookahead")]
    pub fn ensure_lookahead_started(
        &mut self,
        spec: &crate::lookahead_worker::MatchBootSpec,
    ) -> Option<std::sync::Arc<crate::lookahead_worker::SpscRing<128>>> {
        if !self.lookahead_active() {
            return None;
        }
        if let Some(ref c) = self.lookahead {
            return Some(c.ring_arc());
        }
        match crate::lookahead_worker::LookaheadClient::start(spec, self.lookahead_params) {
            Ok(c) => {
                let r = c.ring_arc();
                self.lookahead = Some(c);
                Some(r)
            }
            Err(e) => {
                eprintln!("lookahead: {e}");
                None
            }
        }
    }

    #[cfg(not(feature = "private-lookahead"))]
    pub fn ensure_lookahead_started(
        &mut self,
        _spec: &crate::lookahead_worker::MatchBootSpec,
    ) -> Option<std::sync::Arc<crate::lookahead_worker::SpscRing<128>>> {
        None
    }

    #[cfg(feature = "private-lookahead")]
    #[inline]
    pub fn push_lookahead_frame(&mut self, msg: crate::lookahead_worker::WorkerFrameMsg) {
        if let Some(ref mut c) = self.lookahead {
            c.push_frame(msg);
        }
    }

    #[cfg(not(feature = "private-lookahead"))]
    #[inline]
    pub fn push_lookahead_frame(&mut self, _msg: crate::lookahead_worker::WorkerFrameMsg) {}

    /// A match ended in the game: the worker ends on a reaper thread, the game thread never waits for it.
    pub fn stop_lookahead_detached(&mut self) {
        #[cfg(feature = "private-lookahead")]
        if let Some(mut c) = self.lookahead.take() {
            c.shutdown_detached();
        }
        self.reset_future_state();
    }

    pub fn stop_lookahead(&mut self) {
        #[cfg(feature = "private-lookahead")]
        if let Some(mut c) = self.lookahead.take() {
            c.shutdown();
        }
        self.reset_future_state();
    }

    #[cfg(feature = "private-lookahead")]
    pub fn lookahead_ring(&self) -> Option<std::sync::Arc<crate::lookahead_worker::SpscRing<128>>> {
        self.lookahead.as_ref().map(|c| c.ring_arc())
    }

    #[cfg(not(feature = "private-lookahead"))]
    pub fn lookahead_ring(&self) -> Option<std::sync::Arc<crate::lookahead_worker::SpscRing<128>>> {
        None
    }

    /// Resolve `(local_port, opp_port)` for a live 1v1 match using the same policy as `ThreatZones::observe`.
    pub fn resolve_ports_now(&self) -> Option<(u8, u8)> {
        let snaps = unsafe { capture_live_snaps() }?.1;
        let li = self.pick_local_idx(&snaps);
        Some((snaps[li].port, snaps[1 - li].port))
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
        raw.split('\t')
            .nth(p)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Choose `(local_idx, opp_idx)` inside `snaps`: explicit env port > `--player` code match > lower port.
    fn pick_local_idx(&self, snaps: &[LiveFighterSnap; 2]) -> usize {
        if let Some(p) = self.port_override {
            if snaps[1].port == p {
                return 1;
            }
            if snaps[0].port == p {
                return 0;
            }
        }
        if let Some(ref own) = self.player_code {
            for (i, s) in snaps.iter().enumerate() {
                if self.port_code(s.port).is_some_and(|c| c.eq_ignore_ascii_case(own)) {
                    return i;
                }
            }
        }
        0
    }

    /// Read current 1v1 fighter state after a tick (strictly read-only on game memory).
    pub fn observe(&mut self, in_match: bool) {
        if !self.active() || !in_match {
            self.in_match = false;
            self.build_verts.clear();
            if !in_match {
                self.zones = [SmoothedZone::default(); 2];
                // a follow-mode worker (retail_flow) mirrors the whole session, menus included: it stays up between matches
                if !self.keep_lookahead {
                    self.stop_lookahead_detached();
                }
            }
            return;
        }
        self.in_match = true;
        self.obs_ticks += 1;
        melee_modes::tu::drive_draw::want_camera();

        let t0 = Instant::now();
        self.build_verts.clear();

        let Some((match_frame, snaps)) = (unsafe { capture_live_snaps() }) else {
            self.zones = [SmoothedZone::default(); 2];
            self.future_fade = (self.future_fade - 0.12).max(0.0);
            return;
        };

        let local_idx = self.pick_local_idx(&snaps);
        let opp_idx = 1 - local_idx;
        let opp = &snaps[opp_idx];
        let me = &snaps[local_idx];

        // Ensure move tables are cached once per fighter kind/scale (only needed when static threat zones are enabled).
        let (opp_table_idx, me_table_idx) = if self.enabled {
            (self.ensure_move_table(opp), self.ensure_move_table(me))
        } else {
            (0, 0)
        };

        // Optional diagnostic spot-check comparing live active hitboxes vs extracted FK hitboxes.
        if self.enabled && self.log && (opp.active_len > 0 || me.active_len > 0) {
            self.maybe_spot_check(opp, opp_table_idx, match_frame);
            self.maybe_spot_check(me, me_table_idx, match_frame);
            if self.logged_ticks < 24 {
                if opp.active_len > 0 && self.obs_ticks > 250 && (self.logged_ticks & 1) == 0 {
                    eprintln!(
                        "threatzones: candidate tick(attack) eng_tick={} match_frame={} opp(ch={}, act={}, f={:.1}, active={})",
                        self.obs_ticks, match_frame, opp.kind, opp.action, opp.spot_frame, opp.active_len
                    );
                    self.logged_ticks |= 1;
                }
                let in_stun = (75..=91).contains(&opp.action) || (75..=91).contains(&me.action);
                if in_stun && self.obs_ticks > 200 && (self.logged_ticks & 2) == 0 {
                    eprintln!(
                        "threatzones: candidate tick(combo) eng_tick={} match_frame={} me(act={}, stun={:.1}) opp(act={}, stun={:.1})",
                        self.obs_ticks, match_frame, me.action, me.hitstun, opp.action, opp.hitstun
                    );
                    self.logged_ticks |= 2;
                }
                let neutral = is_neutral_action(opp.action)
                    && is_neutral_action(me.action)
                    && (opp.x - me.x).abs() > 14.0
                    && (opp.x - me.x).abs() < 36.0
                    && opp.active_len == 0
                    && self.obs_ticks > 220;
                if neutral && (self.logged_ticks & 4) == 0 {
                    eprintln!(
                        "threatzones: candidate tick(neutral) eng_tick={} match_frame={} dx={:.1}",
                        self.obs_ticks, match_frame, (opp.x - me.x).abs()
                    );
                    self.logged_ticks |= 4;
                }
            }
        }

        // Update smoothed polar envelopes.
        if self.enabled {
            update_fighter_zone(
                &mut self.zones[1],
                opp,
                &self.cache[opp_table_idx],
                &self.ray_dir,
            );
            update_fighter_zone(
                &mut self.zones[0],
                me,
                &self.cache[me_table_idx],
                &self.ray_dir,
            );
        }

        // Update future look-ahead polar envelopes (lock-free triple-buffer poll, zero allocation).
        if self.lookahead_active() {
            let ft0 = Instant::now();
            self.update_future_zone(match_frame, opp);
            let fns = ft0.elapsed().as_nanos().min(u64::MAX as u128) as u64;
            self.future_frames += 1;
            self.future_total_ns = self.future_total_ns.saturating_add(fns);
            if fns > self.future_max_ns {
                self.future_max_ns = fns;
            }
        } else {
            self.future_fade = (self.future_fade - 0.12).max(0.0);
            if self.future_fade == 0.0 {
                self.future_valid = false;
            }
        }

        // Layer order (back-to-front within our overlay, strictly behind Melee's HUD):
        // 1. Future far + near threat zones (fading with time, tinted by option likelihood).
        // 2. Current opponent soft threat region (outer soft fill + fast core + subtle rim).
        // 3. Player's own reach outline (faint ribbon + subtle halo, no heavy fill).
        // 4. Opponent live active `fp.x914` hitbox outlines on top for instant clarity.
        if self.future_fade > 0.02 {
            emit_future_zones(
                &mut self.build_verts,
                self.future_port,
                self.future_cx,
                self.future_cy,
                self.future_fade,
                &self.future_far,
                &self.future_near,
                &self.future_prob,
                &self.ray_dir,
            );
        }
        if self.enabled && self.zones[1].fade > 0.02 {
            emit_opponent_zone(&mut self.build_verts, &self.zones[1], &self.ray_dir);
        }
        if self.enabled && self.zones[0].fade > 0.02 {
            emit_player_reach(&mut self.build_verts, &self.zones[0], &self.ray_dir);
        }
        emit_active_hitboxes(&mut self.build_verts, opp);

        let ns = t0.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        self.frames += 1;
        self.total_ns = self.total_ns.saturating_add(ns);
        if ns > self.max_ns {
            self.max_ns = ns;
        }
        if self.build_verts.len() > self.peak_verts {
            self.peak_verts = self.build_verts.len();
        }
    }

    /// Submit latest world-space overlay triangles into the renderer before HUD draws.
    pub fn submit(&mut self, r: &mut Renderer) {
        if !self.active() || !self.in_match || self.build_verts.is_empty() {
            r.clear_world_overlay();
            return;
        }
        let Some(cam) = melee_modes::tu::drive_draw::camera() else {
            r.clear_world_overlay();
            return;
        };
        let n = self.build_verts.len().min(MAX_VERTS);
        self.upload_frame.cam = Some(Camera {
            view: cam.view,
            proj: cam.proj,
            vp: cam.vp,
        });
        self.upload_frame.verts.clear();
        self.upload_frame.verts.extend_from_slice(&self.build_verts[..n]);
        r.set_world_overlay(&mut self.upload_frame);
    }

    fn ensure_move_table(&mut self, snap: &LiveFighterSnap) -> usize {
        if let Some(i) = self
            .cache
            .iter()
            .position(|t| t.kind == snap.kind && (t.scale_y - snap.scale_y).abs() < 1e-3)
        {
            return i;
        }
        let table = unsafe { extract_fighter_moves(snap.fp_ptr, snap.kind, snap.scale_y) };
        if self.log {
            let total_hb: usize = table.moves.iter().map(|m| m.hitboxes.len()).sum();
            eprintln!(
                "threatzones: cached ch={} scale={:.2} moves={} hitboxes={}",
                table.kind,
                table.scale_y,
                table.moves.len(),
                total_hb
            );
            for m in &table.moves {
                if let Some(h0) = m.hitboxes.first() {
                    eprintln!(
                        "  msid={} air={} grab={} startup={:.1}f boxes={} first=({:.1}, {:.1}, r={:.1})",
                        m.msid, m.is_aerial, m.is_grab, m.startup_frames, m.hitboxes.len(),
                        h0.dx_fwd, h0.dy, h0.radius
                    );
                }
            }
        }
        self.cache.push(table);
        self.cache.len() - 1
    }

    fn maybe_spot_check(&mut self, snap: &LiveFighterSnap, table_idx: usize, match_frame: i32) {
        if self.spot_checked >= 20 {
            return;
        }
        let Some(mv) = self.cache[table_idx].moves.iter().find(|m| m.msid == snap.spot_msid) else {
            return;
        };
        if (snap.spot_frame - (mv.startup_frames - 1.0)).abs() > 0.6 || mv.hitboxes.is_empty() {
            return;
        }
        // Find minimum distance between any predicted first-active hitbox and any live capsule.
        let mut best_err = f32::MAX;
        let mut best_pair = ((0.0, 0.0, 0.0), (0.0, 0.0, 0.0));
        for ph in &mv.hitboxes {
            let px = snap.x + ph.dx_fwd * snap.facing;
            let py = snap.y + ph.dy;
            for lh in &snap.active_caps[..snap.active_len] {
                let dx = px - lh.x0;
                let dy = py - lh.y0;
                let d = (dx * dx + dy * dy).sqrt();
                if d < best_err {
                    best_err = d;
                    best_pair = ((px, py, ph.radius), (lh.x0, lh.y0, lh.radius));
                }
            }
        }
        if best_err < f32::MAX {
            self.spot_checked += 1;
            eprintln!(
                "threatzones: spot-check #{} frame={} ch={} msid={} anim_f={:.1} (startup {:.1}) pred=({:.1},{:.1},r={:.1}) live=({:.1},{:.1},r={:.1}) err={:.2}",
                self.spot_checked,
                match_frame,
                snap.kind,
                snap.spot_msid,
                snap.spot_frame,
                mv.startup_frames,
                best_pair.0 .0,
                best_pair.0 .1,
                best_pair.0 .2,
                best_pair.1 .0,
                best_pair.1 .1,
                best_pair.1 .2,
                best_err
            );
        }
    }
}

impl ThreatZones {
    fn update_future_zone(&mut self, match_frame: i32, opp: &LiveFighterSnap) {
        self.future_port = opp.port;
        if is_dead_or_captured(opp) {
            self.future_fade = (self.future_fade - 0.14).max(0.0);
            if self.future_fade == 0.0 {
                self.future_valid = false;
            }
            return;
        }

        #[cfg(feature = "private-lookahead")]
        let snap_opt = self.lookahead.as_mut().and_then(|c| c.poll_snapshot()).copied();
        #[cfg(not(feature = "private-lookahead"))]
        let snap_opt: Option<crate::lookahead_worker::FutureThreatSnapshot> = None;

        let Some(snap) = snap_opt else {
            self.future_fade = (self.future_fade - 0.12).max(0.0);
            if self.future_fade == 0.0 {
                self.future_valid = false;
            }
            return;
        };

        let age = match_frame - snap.origin_frame;
        if age < -2 || age >= snap.horizon as i32 || age > 24 || snap.branch_len == 0 {
            self.future_fade = (self.future_fade - 0.12).max(0.0);
            if self.future_fade == 0.0 {
                self.future_valid = false;
            }
            return;
        }

        let start_step = age.max(0) as usize;
        let cx = opp.x;
        let cy = opp.y + BODY_CENTER_Y * opp.scale_y;
        let mut target_far = [0.0f32; RAYS];
        let mut target_near = [0.0f32; RAYS];
        let mut target_prob = [0.0f32; RAYS];

        let min_body = 5.0 * opp.scale_y;
        for i in 0..RAYS {
            target_far[i] = min_body;
        }

        let n_branches = (snap.branch_len as usize)
            .min(self.lookahead_draw_branches)
            .min(crate::lookahead_worker::MAX_FUTURE_BRANCHES);
        for bi in 0..n_branches {
            let br = &snap.branches[bi];
            let s_end = (br.step_len as usize).min(snap.horizon as usize);
            if start_step >= s_end {
                continue;
            }
            let w = br.weight.clamp(0.0, 1.0);
            for s in start_step..s_end {
                let dt = (s - start_step + 1) as f32;
                let t_decay = (-dt / 12.0).exp();
                let is_near = dt <= 7.0;
                let st = &br.steps[s];
                let n_caps = (st.cap_len as usize).min(crate::lookahead_worker::MAX_CAPS_PER_STEP);
                for ci in 0..n_caps {
                    let c = &st.caps[ci];
                    let is_body = (c.flags & crate::lookahead_worker::FUTURE_CAP_BODY) != 0;
                    let r_eff = if is_body {
                        c.radius * (0.45 + 0.35 * w)
                    } else {
                        c.radius * (0.65 + 0.35 * w)
                    };
                    let prob_score = if is_body { w * t_decay * 0.45 } else { w * t_decay };
                    let swept = (c.flags & crate::lookahead_worker::FUTURE_CAP_SWEPT) != 0;

                    let mut project_pt = |px: f32, py: f32| {
                        for (i, &(dx, dy)) in self.ray_dir.iter().enumerate() {
                            let d = ray_circle_far_t(cx, cy, dx, dy, px, py, r_eff);
                            if d > min_body + 0.5 {
                                if d > target_far[i] {
                                    target_far[i] = d;
                                }
                                if is_near && d > target_near[i] {
                                    target_near[i] = d;
                                }
                                if prob_score > target_prob[i] {
                                    target_prob[i] = prob_score;
                                }
                            }
                        }
                    };

                    project_pt(c.x0, c.y0);
                    if swept {
                        project_pt((c.x0 + c.x1) * 0.5, (c.y0 + c.y1) * 0.5);
                        project_pt(c.x1, c.y1);
                    }
                }
            }
        }

        smooth_polar_ring(&mut target_far, 2);
        smooth_polar_ring(&mut target_near, 2);
        smooth_polar_ring(&mut target_prob, 2);

        let jumped = !self.future_valid
            || ((cx - self.future_cx).powi(2) + (cy - self.future_cy).powi(2)) > (30.0 * 30.0);
        update_smoothed_polar(
            &mut self.future_valid,
            &mut self.future_cx,
            &mut self.future_cy,
            &mut self.future_far,
            &target_far,
            cx,
            cy,
            0.24,
        );
        if jumped {
            self.future_near = target_near;
            self.future_prob = target_prob;
            self.future_fade = 1.0;
        } else {
            for i in 0..RAYS {
                self.future_near[i] += 0.28 * (target_near[i] - self.future_near[i]);
                self.future_prob[i] += 0.25 * (target_prob[i] - self.future_prob[i]);
            }
            self.future_fade += 0.25 * (1.0 - self.future_fade);
        }
    }
}

impl Drop for ThreatZones {
    fn drop(&mut self) {
        self.stop_lookahead();
        if self.frames > 0 {
            let avg_us = (self.total_ns as f64 / self.frames as f64) / 1e3;
            let max_us = self.max_ns as f64 / 1e3;
            eprintln!(
                "threatzones: {} frames, avg {avg_us:.1} us, max {max_us:.1} us, peak_verts {}",
                self.frames, self.peak_verts
            );
        }
        if self.future_frames > 0 {
            let avg_us = (self.future_total_ns as f64 / self.future_frames as f64) / 1e3;
            let max_us = self.future_max_ns as f64 / 1e3;
            eprintln!(
                "lookahead-draw: {} frames, avg {avg_us:.1} us, max {max_us:.1} us",
                self.future_frames
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Live Fighter State Read (Strictly Read-Only)
// ---------------------------------------------------------------------------

unsafe fn capture_live_snaps() -> Option<(i32, [LiveFighterSnap; 2])> {
    let ctrl = &*core::ptr::addr_of!(melee_runtime::tu::gmvs_state::controller);
    if ctrl.start.is_teams != 0 {
        return None;
    }
    let frame = (ctrl.state.frame_count as i32 - 123).max(0);
    let mut out: [Option<LiveFighterSnap>; 2] = [None, None];
    let mut count = 0usize;

    for port in 0..4i32 {
        let g = melee_fighter::player::get_entity(port);
        if g.is_null() || (*g).user_data.is_null() {
            continue;
        }
        if count >= 2 {
            return None; // 1v1 singles only
        }
        let fp = &*((*g).user_data as *const Fighter);
        let hitstun = *(&fp.mv as *const _ as *const f32);
        let hitstun = if hitstun.is_finite() { hitstun.clamp(0.0, 240.0) } else { 0.0 };
        let hitlag = if fp.dmg.x195c_hitlag_frames.is_finite() {
            fp.dmg.x195c_hitlag_frames.clamp(0.0, 60.0)
        } else {
            0.0
        };
        let scale_y = if fp.x34_scale.y.is_finite() && fp.x34_scale.y > 0.05 {
            fp.x34_scale.y
        } else {
            1.0
        };
        let anim_end_frame = if !fp.x590.is_null() {
            let f = (*fp.x590).frames;
            if f.is_finite() && f > 0.0 { f } else { 30.0 }
        } else {
            30.0
        };

        let mut active_caps = [ActiveCap::default(); 4];
        let mut active_len = 0usize;
        for h in &fp.x914 {
            if h.state == HitCapsule_Disabled {
                continue;
            }
            let r_scale = if h.x43_b1() != 0 { 1.0 } else { scale_y };
            let r = (h.scale * r_scale).clamp(0.1, 40.0);
            let swept = h.state == HitCapsule_Unk3;
            let (x0, y0) = (clean(h.x4C.x), clean(h.x4C.y));
            let (x1, y1) = if swept {
                (clean(h.x58.x), clean(h.x58.y))
            } else {
                (x0, y0)
            };
            active_caps[active_len] = ActiveCap {
                x0,
                y0,
                x1,
                y1,
                radius: r,
                swept,
                is_grab: h.element == HitElement_Catch as u32,
            };
            active_len += 1;
        }

        let snap = LiveFighterSnap {
            port: port as u8,
            kind: fp.kind as i32,
            action: fp.motion_id as i32,
            x: clean(fp.cur_pos.x),
            y: clean(fp.cur_pos.y),
            facing: if fp.facing_dir < 0.0 { -1.0 } else { 1.0 },
            scale_y,
            grounded: fp.ground_or_air == GA_Ground,
            hitstun,
            hitlag,
            jumpsquat: fp.co_attrs.jump_startup_time.clamp(1.0, 12.0),
            allow_interrupt: fp.allow_interrupt() != 0,
            cur_anim_frame: clean(fp.cur_anim_frame),
            frame_speed: clean(fp.frame_speed_mul).max(0.25),
            anim_end_frame,
            stocks: melee_fighter::stale::stocks(port),
            vx: clean(fp.self_vel.x + fp.gr_vel),
            vy: clean(fp.self_vel.y),
            active_caps,
            active_len,
            spot_msid: fp.motion_id as i32,
            spot_frame: clean(fp.cur_anim_frame),
            fp_ptr: fp as *const Fighter,
        };
        out[count] = Some(snap);
        count += 1;
    }

    Some((frame, [out[0]?, out[1]?]))
}

#[inline]
fn clean(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

// ---------------------------------------------------------------------------
// Move Readiness & Polar Envelope Computation
// ---------------------------------------------------------------------------

#[inline]
fn is_dead_or_captured(snap: &LiveFighterSnap) -> bool {
    snap.stocks <= 0 || snap.action <= 13 || (223..=246).contains(&snap.action)
}

#[inline]
fn is_neutral_action(action: i32) -> bool {
    matches!(action, 14..=29 | 39 | 42 | 248..=251)
}

/// Frames until fighter can start `(grounded_attack, aerial_attack, shield_or_standing_grab)`.
fn readiness_delays(snap: &LiveFighterSnap) -> (f32, f32, f32) {
    if (75..=91).contains(&snap.action) {
        let d = (snap.hitstun + snap.hitlag).clamp(0.0, 120.0);
        return (d, d, d);
    }
    if (178..=182).contains(&snap.action) {
        // Out of shield: shield-grab = hitlag, aerial OoS = jumpsquat + hitlag, ground drop = 11 + hitlag.
        let hl = snap.hitlag;
        return (11.0 + hl, snap.jumpsquat + hl, hl);
    }
    if is_neutral_action(snap.action) || snap.allow_interrupt {
        let hl = snap.hitlag;
        if snap.grounded {
            return (hl, snap.jumpsquat + hl, hl);
        } else {
            return (99.0, hl, 99.0);
        }
    }
    // Currently in endlag / attack / landing / ledge / getup / dodge: estimate remaining frames.
    let rem = ((snap.anim_end_frame - snap.cur_anim_frame).max(1.0) / snap.frame_speed).min(45.0)
        + snap.hitlag;
    if snap.grounded {
        (rem, rem + snap.jumpsquat, rem)
    } else {
        (99.0, rem, 99.0)
    }
}

/// Furthest positive distance `t` where ray `(ox, oy) + t*(dx, dy)` intersects circle `(cx, cy, r)`.
/// Returns `0.0` if no forward intersection exists.
#[inline]
pub(crate) fn ray_circle_far_t(ox: f32, oy: f32, dx: f32, dy: f32, cx: f32, cy: f32, r: f32) -> f32 {
    let fx = cx - ox;
    let fy = cy - oy;
    let proj = fx * dx + fy * dy;
    let dist_sq = fx * fx + fy * fy;
    let perp_sq = dist_sq - proj * proj;
    let r_sq = r * r;
    if perp_sq >= r_sq {
        return 0.0;
    }
    let thc = (r_sq - perp_sq).sqrt();
    (proj + thc).max(0.0)
}

/// Circular 3-tap smoothing `[0.25, 0.50, 0.25]` on a polar radius ring.
pub(crate) fn smooth_polar_ring(radii: &mut [f32; RAYS], passes: usize) {
    let mut tmp = [0.0f32; RAYS];
    for _ in 0..passes {
        for i in 0..RAYS {
            let prev = radii[(i + RAYS - 1) & (RAYS - 1)];
            let cur = radii[i];
            let next = radii[(i + 1) & (RAYS - 1)];
            tmp[i] = 0.25 * prev + 0.50 * cur + 0.25 * next;
        }
        *radii = tmp;
    }
}

/// Apply temporal exponential smoothing, snapping immediately if the origin jumps > 30 units.
pub(crate) fn update_smoothed_polar(
    prev_valid: &mut bool,
    last_cx: &mut f32,
    last_cy: &mut f32,
    state: &mut [f32; RAYS],
    target: &[f32; RAYS],
    cx: f32,
    cy: f32,
    alpha: f32,
) {
    let dx = cx - *last_cx;
    let dy = cy - *last_cy;
    let jumped = !*prev_valid || (dx * dx + dy * dy) > (30.0 * 30.0);
    if jumped {
        *state = *target;
        *prev_valid = true;
    } else {
        for i in 0..RAYS {
            state[i] += alpha * (target[i] - state[i]);
        }
    }
    *last_cx = cx;
    *last_cy = cy;
}

fn update_fighter_zone(
    zone: &mut SmoothedZone,
    snap: &LiveFighterSnap,
    table: &FighterMoveTable,
    ray_dir: &[(f32, f32); RAYS],
) {
    zone.port = snap.port;
    let dead = is_dead_or_captured(snap);
    let cy_off = BODY_CENTER_Y * snap.scale_y;
    let cx = snap.x;
    let cy = snap.y + cy_off;

    if dead {
        zone.fade = (zone.fade - 0.14).max(0.0);
        if zone.fade == 0.0 {
            zone.valid = false;
        }
        return;
    }

    let (d_ground, d_air, d_grab) = readiness_delays(snap);
    let min_delay = d_ground.min(d_air).min(d_grab);
    let target_fade = if min_delay > MAX_LOOKAHEAD_FRAMES {
        0.0
    } else {
        (1.0 - ((min_delay - 8.0).max(0.0) / (MAX_LOOKAHEAD_FRAMES - 8.0)) * 0.65).clamp(0.25, 1.0)
    };
    if !zone.valid {
        zone.fade = target_fade;
    } else {
        zone.fade += 0.22 * (target_fade - zone.fade);
    }

    let mut target_outer = [0.0f32; RAYS];
    let mut target_inner = [0.0f32; RAYS];

    // Seed with fighter torso radius so close proximity never creates a zero-radius pinch.
    let min_body = 5.5 * snap.scale_y;
    for i in 0..RAYS {
        target_outer[i] = min_body;
    }

    // Momentum carry clamped tightly so dash/drift hints don't overshoot wildly.
    let drift_x = (snap.vx * 2.2).clamp(-4.5, 4.5);
    let drift_y = (snap.vy * 1.4).clamp(-3.0, 3.0);

    for mv in &table.moves {
        let base_delay = if mv.is_aerial {
            d_air
        } else if mv.is_grab {
            d_grab
        } else {
            d_ground
        };
        let total = base_delay + mv.startup_frames;
        if total > MAX_LOOKAHEAD_FRAMES {
            continue;
        }
        // Speed weight: fast 3..6f attacks reach full range; slower 12..24f options taper smoothly.
        let weight: f32 = (1.0f32 - (total - 4.0).max(0.0) / (MAX_LOOKAHEAD_FRAMES - 4.0) * 0.65)
            .clamp(0.32, 1.0);
        let is_fast = total <= 9.5;
        let carry_t = (total * 0.14).clamp(0.0, 1.0);

        for hb in &mv.hitboxes {
            let hx = snap.x + hb.dx_fwd * snap.facing + drift_x * carry_t;
            let hy = snap.y + hb.dy + drift_y * carry_t;
            let r = hb.radius * (0.55 + 0.45 * weight);
            // Scale offset from torso center gently by readiness weight.
            let sx = cx + (hx - cx) * (0.55 + 0.45 * weight);
            let sy = cy + (hy - cy) * (0.55 + 0.45 * weight);
            for (i, &(dx, dy)) in ray_dir.iter().enumerate() {
                let d = ray_circle_far_t(cx, cy, dx, dy, sx, sy, r);
                if d > target_outer[i] {
                    target_outer[i] = d;
                }
                if is_fast && d > target_inner[i] {
                    target_inner[i] = d;
                }
            }
        }
    }

    smooth_polar_ring(&mut target_outer, 2);
    smooth_polar_ring(&mut target_inner, 2);
    update_smoothed_polar(
        &mut zone.valid,
        &mut zone.last_cx,
        &mut zone.last_cy,
        &mut zone.outer,
        &target_outer,
        cx,
        cy,
        0.28,
    );
    for i in 0..RAYS {
        zone.inner[i] += 0.30 * (target_inner[i] - zone.inner[i]);
    }
}

// ---------------------------------------------------------------------------
// World-Space Vertex Emission (Zero Heap Allocation)
// ---------------------------------------------------------------------------

#[inline]
fn vert(x: f32, y: f32, rgb: [u8; 3], a: u8) -> WorldVert {
    WorldVert {
        pos: [x, y, 0.0],
        rgba: [rgb[0], rgb[1], rgb[2], a],
    }
}

fn push_tri(out: &mut Vec<WorldVert>, a: WorldVert, b: WorldVert, c: WorldVert) {
    if out.len() + 3 <= MAX_VERTS {
        out.extend_from_slice(&[a, b, c]);
    }
}

fn push_quad(out: &mut Vec<WorldVert>, a: WorldVert, b: WorldVert, c: WorldVert, d: WorldVert) {
    if out.len() + 6 <= MAX_VERTS {
        out.extend_from_slice(&[a, b, c, a, c, d]);
    }
}

fn emit_polar_fan(
    out: &mut Vec<WorldVert>,
    cx: f32,
    cy: f32,
    radii: &[f32; RAYS],
    ray_dir: &[(f32, f32); RAYS],
    rgb: [u8; 3],
    a_center: u8,
    a_edge: u8,
) {
    let vc = vert(cx, cy, rgb, a_center);
    for i in 0..RAYS {
        let j = (i + 1) & (RAYS - 1);
        let r0 = radii[i];
        let r1 = radii[j];
        if r0 <= 0.1 && r1 <= 0.1 {
            continue;
        }
        let p0 = vert(cx + ray_dir[i].0 * r0, cy + ray_dir[i].1 * r0, rgb, a_edge);
        let p1 = vert(cx + ray_dir[j].0 * r1, cy + ray_dir[j].1 * r1, rgb, a_edge);
        push_tri(out, vc, p0, p1);
    }
}

fn emit_polar_ribbon(
    out: &mut Vec<WorldVert>,
    cx: f32,
    cy: f32,
    radii: &[f32; RAYS],
    ray_dir: &[(f32, f32); RAYS],
    inner_off: f32,
    outer_off: f32,
    rgb: [u8; 3],
    a_in: u8,
    a_out: u8,
) {
    for i in 0..RAYS {
        let j = (i + 1) & (RAYS - 1);
        let r0 = radii[i];
        let r1 = radii[j];
        if r0 <= 0.1 || r1 <= 0.1 {
            continue;
        }
        let r0_in = (r0 + inner_off).max(0.0);
        let r0_out = (r0 + outer_off).max(0.0);
        let r1_in = (r1 + inner_off).max(0.0);
        let r1_out = (r1 + outer_off).max(0.0);
        let v0_in = vert(cx + ray_dir[i].0 * r0_in, cy + ray_dir[i].1 * r0_in, rgb, a_in);
        let v1_in = vert(cx + ray_dir[j].0 * r1_in, cy + ray_dir[j].1 * r1_in, rgb, a_in);
        let v1_out = vert(cx + ray_dir[j].0 * r1_out, cy + ray_dir[j].1 * r1_out, rgb, a_out);
        let v0_out = vert(cx + ray_dir[i].0 * r0_out, cy + ray_dir[i].1 * r0_out, rgb, a_out);
        push_quad(out, v0_in, v1_in, v1_out, v0_out);
    }
}


fn emit_future_polar_band(
    out: &mut Vec<WorldVert>,
    cx: f32,
    cy: f32,
    radii: &[f32; RAYS],
    probs: &[f32; RAYS],
    ray_dir: &[(f32, f32); RAYS],
    base_rgb: [u8; 3],
    fade: f32,
    a_center: f32,
    a_edge_base: f32,
    a_edge_prob: f32,
    a_rim: f32,
    dashed: bool,
) {
    let vc = vert(cx, cy, base_rgb, (a_center * fade) as u8);
    for i in 0..RAYS {
        let j = (i + 1) & (RAYS - 1);
        let r0 = radii[i];
        let r1 = radii[j];
        if r0 <= 0.2 && r1 <= 0.2 {
            continue;
        }
        let p0 = probs[i].clamp(0.0, 1.0);
        let p1 = probs[j].clamp(0.0, 1.0);
        // likelihood shows as opacity only: a tint would muddy the one future hue
        let (c0, c1) = (base_rgb, base_rgb);
        let a0 = ((a_edge_base + a_edge_prob * p0) * fade).clamp(0.0, 255.0) as u8;
        let a1 = ((a_edge_base + a_edge_prob * p1) * fade).clamp(0.0, 255.0) as u8;
        let v0 = vert(cx + ray_dir[i].0 * r0, cy + ray_dir[i].1 * r0, c0, a0);
        let v1 = vert(cx + ray_dir[j].0 * r1, cy + ray_dir[j].1 * r1, c1, a1);
        push_tri(out, vc, v0, v1);

        // dashed rim (every other pair of rays): reads as "might happen", apart from the solid current-zone rim
        if a_rim > 1.0 && r0 > 6.5 && r1 > 6.5 && !(dashed && (i / 2) % 2 == 1) {
            let ar0 = ((a_rim * (0.45 + 0.55 * p0)) * fade).clamp(0.0, 255.0) as u8;
            let ar1 = ((a_rim * (0.45 + 0.55 * p1)) * fade).clamp(0.0, 255.0) as u8;
            let ri0 = (r0 - 0.3).max(0.0);
            let ro0 = r0 + 0.3;
            let ri1 = (r1 - 0.3).max(0.0);
            let ro1 = r1 + 0.3;
            push_quad(
                out,
                vert(cx + ray_dir[i].0 * ri0, cy + ray_dir[i].1 * ri0, c0, ar0),
                vert(cx + ray_dir[j].0 * ri1, cy + ray_dir[j].1 * ri1, c1, ar1),
                vert(cx + ray_dir[j].0 * ro1, cy + ray_dir[j].1 * ro1, c1, ar1),
                vert(cx + ray_dir[i].0 * ro0, cy + ray_dir[i].1 * ro0, c0, ar0),
            );
        }
    }
}

fn emit_future_zones(
    out: &mut Vec<WorldVert>,
    port: u8,
    cx: f32,
    cy: f32,
    fade: f32,
    far: &[f32; RAYS],
    near: &[f32; RAYS],
    probs: &[f32; RAYS],
    ray_dir: &[(f32, f32); RAYS],
) {
    // One hue for every port's future zones (teal), apart from the port-coloured current zones; the port is unused.
    let _ = port;
    let base_rgb = FUTURE_RGB;
    // Far horizon (8..18f): faint envelope, dashed rim.
    emit_future_polar_band(
        out, cx, cy, far, probs, ray_dir, base_rgb, fade, 6.0, 14.0, 18.0, 70.0, true,
    );
    // Near horizon (1..7f): the imminent threat, brighter fill and a solid bright rim.
    emit_future_polar_band(
        out, cx, cy, near, probs, ray_dir, base_rgb, fade, 26.0, 44.0, 52.0, 190.0, false,
    );
}

fn emit_opponent_zone(out: &mut Vec<WorldVert>, zone: &SmoothedZone, ray_dir: &[(f32, f32); RAYS]) {
    let rgb = PORT_RGB[(zone.port as usize).min(3)];
    let f = zone.fade;
    // Soft outer threat envelope: readable over bright stages while fighters stay clear inside.
    emit_polar_fan(
        out,
        zone.last_cx,
        zone.last_cy,
        &zone.outer,
        ray_dir,
        rgb,
        (16.0 * f) as u8,
        (46.0 * f) as u8,
    );
    // Subtle inner fast-option core (<= ~9.5f).
    emit_polar_fan(
        out,
        zone.last_cx,
        zone.last_cy,
        &zone.inner,
        ray_dir,
        rgb,
        (10.0 * f) as u8,
        (32.0 * f) as u8,
    );
    // Soft perimeter boundary line so spacing threshold reads clearly.
    emit_polar_ribbon(
        out,
        zone.last_cx,
        zone.last_cy,
        &zone.outer,
        ray_dir,
        -0.24,
        0.24,
        rgb,
        (104.0 * f) as u8,
        (104.0 * f) as u8,
    );
}

fn emit_player_reach(out: &mut Vec<WorldVert>, zone: &SmoothedZone, ray_dir: &[(f32, f32); RAYS]) {
    let rgb = PORT_RGB[(zone.port as usize).min(3)];
    let f = zone.fade;
    // Faint interior edge halo fading quickly inward (no solid fill).
    emit_polar_ribbon(
        out,
        zone.last_cx,
        zone.last_cy,
        &zone.outer,
        ray_dir,
        -1.6,
        0.0,
        rgb,
        0,
        (24.0 * f) as u8,
    );
    // Crisp faint reach outline in local player's port color.
    emit_polar_ribbon(
        out,
        zone.last_cx,
        zone.last_cy,
        &zone.outer,
        ray_dir,
        -0.21,
        0.21,
        rgb,
        (94.0 * f) as u8,
        (94.0 * f) as u8,
    );
}

fn emit_active_hitboxes(out: &mut Vec<WorldVert>, opp: &LiveFighterSnap) {
    if opp.active_len == 0 {
        return;
    }
    let rgb = PORT_RGB[(opp.port as usize).min(3)];
    let fill_rgb = if opp.active_caps[0].is_grab {
        [
            rgb[0].saturating_add(35),
            rgb[1].saturating_add(35),
            rgb[2].saturating_add(35),
        ]
    } else {
        rgb
    };
    for c in &opp.active_caps[..opp.active_len] {
        let dx = c.x1 - c.x0;
        let dy = c.y1 - c.y0;
        let seg_len = (dx * dx + dy * dy).sqrt();
        if c.swept && seg_len > 0.25 {
            emit_capsule_outline(out, c.x0, c.y0, c.x1, c.y1, c.radius, 0.56, fill_rgb);
        } else {
            emit_circle_outline(out, c.x0, c.y0, c.radius, 0.56, fill_rgb);
        }
    }
}

fn emit_circle_outline(
    out: &mut Vec<WorldVert>,
    cx: f32,
    cy: f32,
    r: f32,
    stroke_w: f32,
    rgb: [u8; 3],
) {
    let r_in = (r - stroke_w * 0.5).max(0.0);
    let r_out = r + stroke_w * 0.5;
    let center = vert(cx, cy, rgb, 22);
    for s in 0..CIRCLE_SEGS {
        let t0 = (s as f32) * (std::f32::consts::TAU / CIRCLE_SEGS as f32);
        let t1 = ((s + 1) as f32) * (std::f32::consts::TAU / CIRCLE_SEGS as f32);
        let (s0, c0) = (t0.sin(), t0.cos());
        let (s1, c1) = (t1.sin(), t1.cos());
        let p0 = vert(cx + c0 * r_in, cy + s0 * r_in, rgb, 34);
        let p1 = vert(cx + c1 * r_in, cy + s1 * r_in, rgb, 34);
        push_tri(out, center, p0, p1);
        push_quad(
            out,
            vert(cx + c0 * r_in, cy + s0 * r_in, rgb, 235),
            vert(cx + c1 * r_in, cy + s1 * r_in, rgb, 235),
            vert(cx + c1 * r_out, cy + s1 * r_out, rgb, 235),
            vert(cx + c0 * r_out, cy + s0 * r_out, rgb, 235),
        );
    }
}

fn emit_capsule_outline(
    out: &mut Vec<WorldVert>,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    r: f32,
    stroke_w: f32,
    rgb: [u8; 3],
) {
    let vx = x1 - x0;
    let vy = y1 - y0;
    let len = (vx * vx + vy * vy).sqrt().max(1e-4);
    let ux = vx / len;
    let uy = vy / len;
    let base_angle = uy.atan2(ux);
    let r_in = (r - stroke_w * 0.5).max(0.0);
    let r_out = r + stroke_w * 0.5;

    // Two semicircular caps (x1 forward arc, x0 backward arc) + two straight edges.
    let mut ring_in: [WorldVert; CAPSULE_CAP_SEGS * 2 + 2] = [WorldVert::default(); CAPSULE_CAP_SEGS * 2 + 2];
    let mut ring_out: [WorldVert; CAPSULE_CAP_SEGS * 2 + 2] = [WorldVert::default(); CAPSULE_CAP_SEGS * 2 + 2];
    let mut idx = 0usize;

    for s in 0..=CAPSULE_CAP_SEGS {
        let a = base_angle - FRAC_PI_2 + (s as f32 / CAPSULE_CAP_SEGS as f32) * std::f32::consts::PI;
        let (sa, ca) = (a.sin(), a.cos());
        ring_in[idx] = vert(x1 + ca * r_in, y1 + sa * r_in, rgb, 220);
        ring_out[idx] = vert(x1 + ca * r_out, y1 + sa * r_out, rgb, 220);
        idx += 1;
    }
    for s in 0..=CAPSULE_CAP_SEGS {
        let a = base_angle + FRAC_PI_2 + (s as f32 / CAPSULE_CAP_SEGS as f32) * std::f32::consts::PI;
        let (sa, ca) = (a.sin(), a.cos());
        ring_in[idx] = vert(x0 + ca * r_in, y0 + sa * r_in, rgb, 220);
        ring_out[idx] = vert(x0 + ca * r_out, y0 + sa * r_out, rgb, 220);
        idx += 1;
    }

    let c_mid = vert((x0 + x1) * 0.5, (y0 + y1) * 0.5, rgb, 18);
    for i in 0..idx {
        let j = (i + 1) % idx;
        let mut p0 = ring_in[i];
        let mut p1 = ring_in[j];
        p0.rgba[3] = 24;
        p1.rgba[3] = 24;
        push_tri(out, c_mid, p0, p1);
        push_quad(out, ring_in[i], ring_in[j], ring_out[j], ring_out[i]);
    }
}

// ---------------------------------------------------------------------------
// Real Move Extraction: Subaction Script + Read-Only FigaTree FK
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct RawScriptHitbox {
    bone: i32,
    use_common_bone: bool,
    ignore_fighter_scale: bool,
    scale: f32,
    b_offset: [f32; 3],
    is_grab: bool,
}

unsafe fn extract_fighter_moves(fp: *const Fighter, kind: i32, scale_y: f32) -> FighterMoveTable {
    let mut moves = Vec::with_capacity(CANDIDATE_MOVES.len());
    if fp.is_null() {
        return FighterMoveTable { kind, scale_y, moves };
    }
    let f = &*fp;

    for &(msid, is_aerial, is_grab_move) in CANDIDATE_MOVES {
        let ms_ptr = if msid >= f.x18 {
            if f.x20_actionStateList.is_null() {
                core::ptr::null()
            } else {
                f.x20_actionStateList.offset((msid - f.x18) as isize)
            }
        } else if !f.x1C_actionStateList.is_null() {
            f.x1C_actionStateList.offset(msid as isize)
        } else {
            core::ptr::null()
        };
        if ms_ptr.is_null() {
            continue;
        }
        let anim_id = (*ms_ptr).anim_id;
        if anim_id < 0 || (anim_id as u32) >= f.x58C || f.x24.is_null() {
            continue;
        }
        let wait = f.x24.offset(anim_id as isize);
        let script = melee_fighter::tu::ftdata::row_script(fp as *mut Fighter, wait);
        if script.is_null() {
            continue;
        }
        let Some((first_frame, raw_hbs)) = scan_first_active_hitboxes(script, is_grab_move) else {
            continue;
        };

        let dat_bytes = read_wait_dat_bytes_readonly(wait);
        let bone_mats = dat_bytes.and_then(|bytes| evaluate_figatree_mats(f, wait, bytes, first_frame));

        let mut hitboxes = Vec::with_capacity(raw_hbs.len());
        for rh in &raw_hbs {
            let part = if rh.use_common_bone {
                melee_fighter::ftdmgfall::ftparts_get_bone_index(f, rh.bone)
            } else {
                rh.bone
            };
            let world_r = rh.scale * if rh.ignore_fighter_scale { 1.0 } else { scale_y };
            let off_local = if rh.ignore_fighter_scale {
                Vec3 {
                    x: rh.b_offset[0] / scale_y,
                    y: rh.b_offset[1] / scale_y,
                    z: rh.b_offset[2] / scale_y,
                }
            } else {
                Vec3 {
                    x: rh.b_offset[0],
                    y: rh.b_offset[1],
                    z: rh.b_offset[2],
                }
            };

            let pos = if let Some(ref mats) = bone_mats {
                if part >= 0 && (part as usize) < mats.len() {
                    if let Some(m) = mats[part as usize] {
                        mtx::mult_vec(&m, &off_local)
                    } else {
                        Vec3 { x: 4.5 * scale_y, y: BODY_CENTER_Y * scale_y, z: 0.0 }
                    }
                } else {
                    Vec3 { x: 4.5 * scale_y, y: BODY_CENTER_Y * scale_y, z: 0.0 }
                }
            } else if !f.parts.is_null() && part >= 0 && part < MAX_FT_PARTS {
                // Fallback to current live root-normalized bone if FigaTree unavailable.
                let dx_approx = off_local.z.abs().max(4.5) * scale_y;
                Vec3 { x: dx_approx, y: BODY_CENTER_Y * scale_y + off_local.y, z: 0.0 }
            } else {
                Vec3 { x: 4.5 * scale_y, y: BODY_CENTER_Y * scale_y, z: 0.0 }
            };

            hitboxes.push(ExtractedHitbox {
                dx_fwd: pos.x,
                dy: pos.y,
                radius: world_r.clamp(0.5, 35.0),
            });
        }

        if !hitboxes.is_empty() {
            let is_grab = is_grab_move || raw_hbs.iter().any(|h| h.is_grab);
            moves.push(MoveOption {
                msid,
                is_aerial,
                is_grab,
                // Melee frames are 1-indexed for players; internal cur_anim_frame=0 is frame 1.
                startup_frames: first_frame.max(0.0) + 1.0,
                hitboxes,
            });
        }
    }

    FighterMoveTable { kind, scale_y, moves }
}

/// Strictly read-only: reads raw FigaTree archive bytes without touching `lbArq`.
unsafe fn read_wait_dat_bytes_readonly<'a>(wait: *const Fighter_WaitAnimData) -> Option<&'a [u8]> {
    if wait.is_null() {
        return None;
    }
    let addr = (*wait).x14;
    let size = (*wait).x8 as u32 as usize;
    if addr == 0 || size < 0x20 {
        return None;
    }
    if addr < 0x8000_0000 {
        let host = melee_engine::host::Host::try_get()?;
        let end = addr.checked_add(size)?;
        host.aram.get(addr..end)
    } else {
        let ptr = melee_fighter::tu::ftdata::ext::gc_ptr(addr as u32) as *const u8;
        if ptr.is_null() {
            None
        } else {
            Some(core::slice::from_raw_parts(ptr, size))
        }
    }
}

/// Pure static scan of a subaction script for all hitboxes active on the earliest active frame.
unsafe fn scan_first_active_hitboxes(
    start: *const CmdUnion,
    default_grab: bool,
) -> Option<(f32, Vec<RawScriptHitbox>)> {
    if start.is_null() {
        return None;
    }
    const K: f32 = 0.003906;
    let mut u = start;
    let mut cur_frame = 0.0f32;
    let mut first_frame: Option<f32> = None;
    let mut out = Vec::new();
    let mut loop_stack: [(*const CmdUnion, u32); 8] = [(core::ptr::null(), 0); 8];
    let mut loop_sp = 0usize;
    let mut sub_stack: [*const CmdUnion; 8] = [core::ptr::null(); 8];
    let mut sub_sp = 0usize;

    for _step in 0..512 {
        if u.is_null() {
            break;
        }
        let op = (*u).Command_09.id();
        if let Some(ff) = first_frame {
            if cur_frame > ff + 0.01 {
                break;
            }
        }
        match op {
            0 => break,
            1 => {
                // SyncTimer(value): advances timer forward by `value` frames.
                cur_frame += (*u).Command_00.value() as f32;
                u = u.add(1);
            }
            2 => {
                // AsyncTimer(value): Melee waits until frame_count >= value (`value - 1` 0-indexed).
                let target = ((*u).Command_02.value() as f32 - 1.0).max(0.0);
                if target > cur_frame {
                    cur_frame = target;
                }
                u = u.add(1);
            }
            3 => {
                let count = (*u).Command_03.value();
                let next_u = u.add(1);
                if loop_sp < loop_stack.len() && count > 0 {
                    loop_stack[loop_sp] = (next_u, count);
                    loop_sp += 1;
                }
                u = next_u;
            }
            4 => {
                if loop_sp > 0 {
                    let top = &mut loop_stack[loop_sp - 1];
                    top.1 = top.1.saturating_sub(1);
                    if top.1 > 0 && !top.0.is_null() {
                        u = top.0;
                        continue;
                    }
                    loop_sp -= 1;
                }
                u = u.add(1);
            }
            5 => {
                let target = u32::from_be((*u.add(1)).Command_05.ptr) as usize as *const CmdUnion;
                if sub_sp < sub_stack.len() && !target.is_null() {
                    sub_stack[sub_sp] = u.add(2);
                    sub_sp += 1;
                    u = target;
                } else {
                    u = u.add(2);
                }
            }
            6 => {
                if sub_sp > 0 {
                    sub_sp -= 1;
                    u = sub_stack[sub_sp];
                } else {
                    break;
                }
            }
            7 => {
                let target = u32::from_be((*u.add(1)).Command_07.ptr) as usize as *const CmdUnion;
                if target.is_null() {
                    break;
                }
                u = target;
            }
            8 | 9 => u = u.add(1),
            11 => {
                // CreateHitbox (5 words per ftAction_803C0870[1]).
                let w0 = (*u).create_hitbox_0;
                let w1 = (*u.add(1)).create_hitbox_1;
                let w2 = (*u.add(2)).create_hitbox_2;
                let w3 = (*u.add(3)).create_hitbox_3;
                let w4 = (*u.add(4)).create_hitbox_4;
                if w3.ignore_thrown_fighters() == 0 {
                    if first_frame.is_none() {
                        first_frame = Some(cur_frame);
                    }
                    if first_frame == Some(cur_frame) {
                        out.push(RawScriptHitbox {
                            bone: w0.bone() as i32,
                            use_common_bone: w0.use_common_bone_ids() != 0,
                            ignore_fighter_scale: w3.ignore_fighter_scale() != 0,
                            scale: K * w1.size() as f32,
                            b_offset: [
                                K * w1.z_offset() as f32,
                                K * w2.y_offset() as f32,
                                K * w2.x_offset() as f32,
                            ],
                            is_grab: default_grab || w4.element() == HitElement_Catch as u32,
                        });
                    }
                }
                u = u.add(5);
            }
            10..=58 => {
                let words = melee_fighter::tu::ftaction::ftAction_803C0870[(op - 10) as usize] as usize;
                if words == 0 {
                    break;
                }
                u = u.add(words);
            }
            _ => break,
        }
    }

    first_frame.filter(|_| !out.is_empty()).map(|ff| (ff, out))
}

#[derive(Clone, Copy, Default)]
struct JointSrt {
    present: bool,
    parent: i32,
    flags: u32,
    scale: Vec3,
    rot: Vec3,
    pos: Vec3,
    b0: bool,
    b1: bool,
    b2: bool,
    b5: bool,
}

#[inline]
fn be16(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off + 2)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

#[inline]
fn be32(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

#[inline]
fn to_vec3(v: melee_types::Vec) -> Vec3 {
    Vec3 { x: v.x, y: v.y, z: v.z }
}

unsafe fn evaluate_figatree_mats(
    f: &Fighter,
    wait: *const Fighter_WaitAnimData,
    dat_bytes: &[u8],
    target_frame: f32,
) -> Option<Vec<Option<Mtx>>> {
    if f.x108_costume_joint.is_null() || f.parts.is_null() {
        return None;
    }
    let archive = DatArchive::parse(dat_bytes).ok()?;
    let pub0 = archive.publics.first()?;
    let figa_off = pub0.offset as usize;
    let data = &archive.data;

    let tree_type = be32(data, figa_off)? as i32;
    let nodes_off = be32(data, figa_off + 0x0C)? as usize;
    let tracks_off = be32(data, figa_off + 0x10)? as usize;

    let x8_x10 = if !f.ft_data.is_null() && !(*f.ft_data).x8.is_null() {
        (*(*f.ft_data).x8).x10 as i32
    } else {
        1
    };
    let model_scale_inv = if !f.ft_data.is_null() && !(*f.ft_data).x0.is_null() {
        let ms = (*(*f.ft_data).x0).model_scaling;
        if ms.is_finite() && ms.abs() > 1e-4 { 1.0 / ms } else { 1.0 }
    } else {
        1.0
    };

    // Build bind-pose SRT table from `fp.x108_costume_joint` matching `ftanim::copy_joint_tree`.
    let mut joints = [JointSrt::default(); MAX_BONES];
    let mut stack: [*const HSD_Joint; 32] = [core::ptr::null(); 32];
    let mut p_stack: [i32; 32] = [-1; 32];
    let mut depth: i32 = 0;
    let mut i: i32 = 0;
    let mut cur: *const HSD_Joint = f.x108_costume_joint;
    let mut max_i: i32 = 0;

    while !cur.is_null() && i < MAX_FT_PARTS {
        while i < MAX_FT_PARTS && melee_fighter::ftdmgfall::ftparts_8007506c(f.kind as i32, i) != 0 {
            i += 1;
        }
        if i >= MAX_FT_PARTS {
            break;
        }
        let b = &*f.parts.offset(i as isize);
        let j = &*cur;
        let ui = i as usize;
        let parent = if depth > 0 { p_stack[(depth - 1) as usize] } else { -1 };
        let b0 = b.x8.x0.flags_b0() != 0;
        let b1 = b.x8.x0.flags_b1() != 0;
        let b2 = b.x8.x0.flags_b2() != 0;
        let b5 = b.x8.x0.flags_b5() != 0;

        let mut scale = if i == x8_x10 {
            Vec3 { x: model_scale_inv, y: model_scale_inv, z: model_scale_inv }
        } else {
            to_vec3(j.scale)
        };
        let mut rot = if b0 || b5 {
            Vec3 { x: 0.0, y: 0.0, z: 0.0 }
        } else {
            to_vec3(j.rotation)
        };
        let mut pos = if !b0 && b5 {
            Vec3 { x: 0.0, y: 0.0, z: 0.0 }
        } else {
            to_vec3(j.position)
        };
        if i == 0 {
            // Root joint (`TopN`) in right-facing local world space.
            scale = to_vec3(f.x34_scale);
            rot = Vec3 { x: 0.0, y: FRAC_PI_2, z: 0.0 };
            pos = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
        }
        let mut flags = j.flags;
        if tree_type & 1 != 0 {
            flags |= JOBJ_CLASSICAL_SCALE;
        } else {
            flags &= !JOBJ_CLASSICAL_SCALE;
        }

        joints[ui] = JointSrt {
            present: true,
            parent,
            flags,
            scale,
            rot,
            pos,
            b0,
            b1,
            b2,
            b5,
        };
        max_i = max_i.max(i);

        // Advance `ftAnim_GetNextJointInTree`.
        let next = if !j.child.is_null() && (depth as usize) < 30 {
            stack[depth as usize] = cur;
            p_stack[depth as usize] = i;
            depth += 1;
            j.child as *const HSD_Joint
        } else if !j.next.is_null() {
            j.next as *const HSD_Joint
        } else {
            let mut found = core::ptr::null();
            while depth > 0 {
                if !(*stack[(depth - 1) as usize]).next.is_null() {
                    depth -= 1;
                    found = (*stack[depth as usize]).next as *const HSD_Joint;
                    break;
                }
                depth -= 1;
            }
            found
        };
        i += 1;
        cur = next;
    }

    // Bind FigaTree tracks to bones exactly as `ftAnim_8006F4C8` does, sampling at `target_frame`.
    let mut bits_union = Fighter_x594_x0_1::zeroed();
    bits_union.bf_0 = ((*wait).x10_animCurrFlags as u32).to_be_bytes();
    let x594_flags = bits_union.x594_bits();

    let mut node_idx = 0usize;
    let mut track_idx = 0usize;
    let mut b_i = 0i32;

    while let Some(&n_u8) = data.get(nodes_off + node_idx) {
        let frames = n_u8 as i8;
        if frames == -1 {
            break;
        }
        while b_i <= max_i && !joints[b_i as usize].b1 {
            b_i += 1;
        }
        while b_i <= max_i && joints[b_i as usize].b2 {
            let r = melee_fighter::ftdmgfall::ftparts_8007506c(f.kind as i32, b_i);
            if r == 0 || (r & x594_flags) != 0 {
                break;
            }
            b_i += 1;
        }
        if b_i > max_i || b_i >= MAX_FT_PARTS {
            break;
        }
        let jb = &mut joints[b_i as usize];
        if !jb.b0 && !jb.b5 && frames > 0 {
            for t in 0..(frames as usize) {
                let toff = tracks_off + (track_idx + t) * 0x0C;
                let Some(length) = be16(data, toff) else { break };
                let Some(startframe) = be16(data, toff + 2) else { break };
                let Some(&obj_type) = data.get(toff + 4) else { break };
                let Some(&frac_value) = data.get(toff + 5) else { break };
                let Some(&frac_slope) = data.get(toff + 6) else { break };
                let Some(ad_off) = be32(data, toff + 8) else { break };
                let ad_off = ad_off as usize;
                let len = length as usize;
                let Some(ad_slice) = data.get(ad_off..ad_off.saturating_add(len)) else {
                    continue;
                };
                if let Some(val) = eval_fobj_track(
                    ad_slice,
                    startframe as i16,
                    frac_value,
                    frac_slope,
                    target_frame,
                ) {
                    match obj_type {
                        1 => jb.rot.x = val,
                        2 => jb.rot.y = val,
                        3 => jb.rot.z = val,
                        5 => jb.pos.x = val,
                        6 => jb.pos.y = val,
                        7 => jb.pos.z = val,
                        8 => jb.scale.x = val,
                        9 => jb.scale.y = val,
                        10 => jb.scale.z = val,
                        _ => {}
                    }
                }
            }
        }
        node_idx += 1;
        track_idx += frames as usize;
        b_i += 1;
    }

    // Forward kinematics pass: parent comes before child in pre-order bone indices.
    let count = (max_i + 1) as usize;
    let mut mats: Vec<Option<Mtx>> = vec![None; count];
    let mut scls: Vec<Option<Vec3>> = vec![None; count];
    for idx in 0..count {
        let j = &joints[idx];
        if !j.present {
            continue;
        }
        let parent_info = if j.parent >= 0 && (j.parent as usize) < idx {
            let pi = j.parent as usize;
            if let Some(ref pm) = mats[pi] {
                Some((&joints[pi].scale, pm, scls[pi]))
            } else {
                None
            }
        } else {
            None
        };
        let euler_flags = j.flags & !melee_runtime::jobj::JOBJ_USE_QUATERNION;
        let qr = Quaternion { x: j.rot.x, y: j.rot.y, z: j.rot.z, w: 0.0 };
        let (m2, s2) = make_matrix_local(euler_flags, &j.scale, &qr, &j.pos, parent_info);
        mats[idx] = Some(m2);
        scls[idx] = s2;
    }

    Some(mats)
}

/// Zero-allocation keyframe evaluator matching `melee_runtime::fobj::HsdFObj` (`req_anim` + `interpret_anim`).
fn eval_fobj_track(
    ad_slice: &[u8],
    startframe: i16,
    frac_value: u8,
    frac_slope: u8,
    target_frame: f32,
) -> Option<f32> {
    const OP_CON: u8 = 1;
    const OP_LIN: u8 = 2;
    const OP_SPL0: u8 = 3;
    const OP_SPL: u8 = 4;
    const OP_SLP: u8 = 5;
    const OP_KEY: u8 = 6;

    let mut ad = 0usize;
    let length = ad_slice.len();
    let mut time = startframe as f32 + target_frame;
    if time < 0.0 {
        return None;
    }

    let rd = |ad: &mut usize| -> u8 {
        let b = ad_slice.get(*ad).copied().unwrap_or(0);
        *ad += 1;
        b
    };
    let peek = |ad: usize, i: usize| -> u8 { ad_slice.get(ad + i).copied().unwrap_or(0) };

    let parse_float = |ad: &mut usize, frac: u8| -> f32 {
        if frac & 0xE0 == 0 {
            let d = (rd(ad) as u32)
                | ((rd(ad) as u32) << 8)
                | ((rd(ad) as u32) << 16)
                | ((rd(ad) as u32) << 24);
            return f32::from_bits(d);
        }
        let denom = (1i32 << (frac & 0x1F)) as f32;
        let numer = match frac & 0xE0 {
            0x60 => rd(ad) as i8 as f32,
            0x80 => rd(ad) as f32,
            0x20 => {
                let lo = peek(*ad, 0) as i32;
                let hi = peek(*ad, 1) as i8 as i32;
                *ad += 2;
                ((hi << 8) | lo) as f32
            }
            0x40 => {
                let lo = peek(*ad, 0) as i32;
                let hi = peek(*ad, 1) as i32;
                *ad += 2;
                ((hi << 8) | lo) as f32
            }
            _ => return 0.0,
        };
        numer / denom
    };

    let mut flags: u8 = 0;
    let mut op: u8 = 0;
    let mut op_intrp: u8 = 0;
    let mut nb_pack: u16 = 0;
    let mut fterm_u16: u16 = 0;
    let mut p0 = 0.0f32;
    let mut p1 = 0.0f32;
    let mut d0 = 0.0f32;
    let mut d1 = 0.0f32;
    let mut state: u32 = 1;
    let mut fterm_f = 0.0f32;
    let mut out = None;

    for _ in 0..4096 {
        match state {
            6 => {
                time += fterm_f;
                if flags & 0x40 != 0 {
                    op_intrp = op;
                    flags &= !0x40;
                    flags |= 0x80;
                    p0 = p1;
                }
                if let Some(v) = update_fobj_val(
                    op_intrp, &mut flags, &mut p0, p1, &mut d0, d1, fterm_u16, time,
                ) {
                    out = Some(v);
                }
                return out;
            }
            1 | 2 => {
                if ad >= length {
                    state = 6;
                    continue;
                }
                op_intrp = op;
                if nb_pack == 0 {
                    op = peek(ad, 0) & 0xF;
                    let mut d = rd(&mut ad);
                    let mut n = (((d >> 4) & 7) + 1) as u32;
                    let mut shift = 3u32;
                    while d & 0x80 != 0 {
                        d = rd(&mut ad);
                        n = n.wrapping_add(((d & 0x7F) as u32).wrapping_shl(shift));
                        shift += 7;
                    }
                    nb_pack = n as u16;
                }
                nb_pack = nb_pack.wrapping_sub(1);
                let next = if state == 1 { 3 } else { 4 };
                match op {
                    OP_CON | OP_LIN => {
                        p0 = p1;
                        p1 = parse_float(&mut ad, frac_value);
                        if op_intrp != OP_SLP {
                            d0 = d1;
                            d1 = 0.0;
                        }
                        state = next;
                    }
                    OP_SPL0 => {
                        p0 = p1;
                        d0 = d1;
                        p1 = parse_float(&mut ad, frac_value);
                        d1 = 0.0;
                        state = next;
                    }
                    OP_SPL => {
                        p0 = p1;
                        p1 = parse_float(&mut ad, frac_value);
                        d0 = d1;
                        d1 = parse_float(&mut ad, frac_slope);
                        state = next;
                    }
                    OP_SLP => {
                        d0 = d1;
                        d1 = parse_float(&mut ad, frac_slope);
                    }
                    OP_KEY => {
                        if flags & 0x40 != 0 {
                            op_intrp = op;
                            flags &= !0x40;
                            flags |= 0x80;
                            p0 = p1;
                        }
                        p1 = parse_float(&mut ad, frac_value);
                        flags |= 0x40;
                        state = next;
                    }
                    _ => return out,
                }
            }
            3 => {
                if flags & 0x80 != 0 {
                    if let Some(v) = update_fobj_val(
                        op_intrp, &mut flags, &mut p0, p1, &mut d0, d1, fterm_u16, time,
                    ) {
                        out = Some(v);
                    }
                }
                if ad >= length {
                    state = 6;
                } else {
                    let mut wait = 0u32;
                    let mut shift = 0u32;
                    loop {
                        let d = rd(&mut ad);
                        wait |= ((d & 0x7F) as u32).wrapping_shl(shift);
                        shift += 7;
                        if d & 0x80 == 0 {
                            break;
                        }
                    }
                    fterm_u16 = wait as u16;
                    flags |= 0x20;
                    state = 2;
                }
            }
            4 => {
                if fterm_u16 as f32 <= time {
                    state = 3;
                    fterm_f = fterm_u16 as f32;
                    time -= fterm_f;
                    continue;
                }
                if let Some(v) = update_fobj_val(
                    op_intrp, &mut flags, &mut p0, p1, &mut d0, d1, fterm_u16, time,
                ) {
                    out = Some(v);
                }
                return out;
            }
            _ => return out,
        }
    }
    out
}

#[inline]
fn update_fobj_val(
    op_intrp: u8,
    flags: &mut u8,
    p0: &mut f32,
    p1: f32,
    d0: &mut f32,
    d1: f32,
    fterm: u16,
    time: f32,
) -> Option<f32> {
    match op_intrp {
        6 => {
            if *flags & 0x80 != 0 {
                *flags &= 0x7F;
                Some(*p0)
            } else {
                None
            }
        }
        1 => Some(if time >= fterm as f32 { p1 } else { *p0 }),
        2 => {
            if *flags & 0x20 != 0 {
                *flags &= 0xDF;
                if fterm != 0 {
                    *d0 = (p1 - *p0) / fterm as f32;
                } else {
                    *d0 = 0.0;
                    *p0 = p1;
                }
            }
            Some((*d0) * time + (*p0))
        }
        3..=5 => Some(if fterm != 0 {
            get_helmite((1.0f64 / fterm as f64) as f32, time, *p0, p1, *d0, d1)
        } else {
            p1
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranked_hard_off() {
        let mut tz = ThreatZones::new(true, true);
        assert!(!tz.is_enabled());
        assert!(!tz.active());
        tz.set_enabled(true);
        assert!(!tz.is_enabled());

        let tz2 = ThreatZones::from_args(&["play".into(), "--threatzones".into(), "--lookahead".into()], true);
        assert!(!tz2.is_enabled());
        assert!(!tz2.is_lookahead_enabled());
        assert!(!tz2.active());
        tz.set_lookahead_enabled(true);
        assert!(!tz.is_lookahead_enabled());

        assert_eq!(crate::lookahead_worker::lookahead_allowed(&["play".into(), "--mm-mode".into(), "ranked".into()], true).0, false);
        assert_eq!(crate::lookahead_worker::lookahead_allowed(&["play".into(), "--mm-mode".into(), "unranked".into()], false).0, false);
    }

    #[test]
    fn ray_circle_and_smoothing() {
        // Circle of radius 5 centered at (10, 8), ray origin at (0, 8) pointing +X: far hit = 15.
        let t = ray_circle_far_t(0.0, 8.0, 1.0, 0.0, 10.0, 8.0, 5.0);
        assert!((t - 15.0).abs() < 1e-4, "expected 15.0, got {t}");

        // Ray pointing away (-X): no forward intersection -> 0.
        let t_back = ray_circle_far_t(0.0, 8.0, -1.0, 0.0, 10.0, 8.0, 5.0);
        assert_eq!(t_back, 0.0);

        // Circular 3-tap smoothing preserves constant and damps a single spike cleanly.
        let mut r = [10.0f32; RAYS];
        r[0] = 30.0;
        smooth_polar_ring(&mut r, 1);
        assert!((r[0] - 20.0).abs() < 1e-4);
        assert!((r[1] - 15.0).abs() < 1e-4);
        assert!((r[RAYS - 1] - 15.0).abs() < 1e-4);
    }

    #[test]
    fn temporal_smoothing_and_respawn_snap() {
        let mut valid = false;
        let (mut lcx, mut lcy) = (0.0, 0.0);
        let mut st = [0.0f32; RAYS];
        let t1 = [20.0f32; RAYS];
        update_smoothed_polar(&mut valid, &mut lcx, &mut lcy, &mut st, &t1, 0.0, 8.0, 0.28);
        assert!(valid);
        assert_eq!(st[0], 20.0);

        // Small step blends without snapping.
        let t2 = [30.0f32; RAYS];
        update_smoothed_polar(&mut valid, &mut lcx, &mut lcy, &mut st, &t2, 2.0, 8.0, 0.25);
        assert!((st[0] - 22.5).abs() < 1e-4);

        // Teleport > 30 units snaps immediately so respawn leaves no stale streak.
        let t3 = [12.0f32; RAYS];
        update_smoothed_polar(&mut valid, &mut lcx, &mut lcy, &mut st, &t3, 60.0, 8.0, 0.25);
        assert_eq!(st[0], 12.0);
    }

    #[test]
    fn subaction_script_parse_synthetic() {
        // Build a synthetic big-endian subaction stream matching CmdUnion layout:
        // [0] SyncTimer(3) -> op 1, value 3
        // [1..6] CreateHitbox (5 words): id=0, bone=7, use_common=1, dmg=8, size=1024 (r=4.0),
        //        z_off=0, y_off=512 (2.0), x_off=1536 (6.0), elem=8 (Catch)
        // [6] SyncTimer(2) -> advances past first_frame
        // [7] End (0)
        let mut script = [CmdUnion::zeroed(); 8];
        unsafe {
            script[0].Command_00.set_code(1);
            script[0].Command_00.set_value(3);

            script[1].create_hitbox_0.set_opcode(11);
            script[1].create_hitbox_0.set_bone(7);
            script[1].create_hitbox_0.set_use_common_bone_ids(1);
            script[1].create_hitbox_0.set_damage(8);
            script[2].create_hitbox_1.set_size(1024);
            script[2].create_hitbox_1.set_z_offset(0);
            script[3].create_hitbox_2.set_y_offset(512);
            script[3].create_hitbox_2.set_x_offset(1536);
            script[4].create_hitbox_3.set_ignore_thrown_fighters(0);
            script[5].create_hitbox_4.set_element(HitElement_Catch as u32);

            script[6].Command_00.set_code(1);
            script[6].Command_00.set_value(2);

            script[7].Command_09.set_id(0);
        }

        let (frame, hbs) = unsafe { scan_first_active_hitboxes(script.as_ptr(), false) }
            .expect("should extract hitbox");
        assert!((frame - 3.0).abs() < 1e-4);
        assert_eq!(hbs.len(), 1);
        assert_eq!(hbs[0].bone, 7);
        assert!(hbs[0].use_common_bone);
        assert!(hbs[0].is_grab);
        assert!((hbs[0].scale - 0.003906 * 1024.0).abs() < 1e-3);
        assert!((hbs[0].b_offset[1] - 0.003906 * 512.0).abs() < 1e-3);
        assert!((hbs[0].b_offset[2] - 0.003906 * 1536.0).abs() < 1e-3);
    }

    #[test]
    fn fobj_linear_track_evaluates_target_frame() {
        // Linear track 0 -> 10 over 10 frames (matches pose_capture::tests::linear_track_samples).
        let mut data: Vec<u8> = vec![0x12];
        data.extend_from_slice(&0.0f32.to_bits().to_le_bytes());
        data.push(10);
        data.extend_from_slice(&10.0f32.to_bits().to_le_bytes());
        data.push(10);
        let v0 = eval_fobj_track(&data, 0, 0, 0, 0.0);
        let v5 = eval_fobj_track(&data, 0, 0, 0, 5.0);
        assert_eq!(v0, Some(0.0));
        assert_eq!(v5, Some(5.0));
    }
}
