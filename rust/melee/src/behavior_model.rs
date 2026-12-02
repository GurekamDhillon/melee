//! Native `GMBEHV01` behavior model inference (Part 4 M3: `maia_skill`, `phil`, `ilip`).
//!
//! Zero per-query heap allocations (stack-only activations), zero statics / `thread_local!`
//! (passes `rbstatics_lint.py`), and zero C-function name collisions (passes `lint_logic.py`).

use melee_engine::sim::SimFighter;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const MAGIC: &[u8; 8] = b"GMBEHV01";
pub const VERSION: u32 = 1;
pub const N_ACT: usize = 38;
pub const N_CAT: usize = 16;
pub const N_NUM: usize = 44;
pub const N_SKILL: usize = 5;
pub const HIDDEN: usize = 512;
pub const HEAD_DIM: usize = 256;
pub const CAT_EMBED_TOTAL: usize = 108;
pub const MAX_IN_DIM: usize = CAT_EMBED_TOTAL + N_NUM + N_SKILL; // 157
pub const N_CHAR: usize = 39;
pub const N_ACT_RAW: usize = 1024;
pub const MAX_HIST_FRAMES: i32 = 300;
const LN_EPS: f64 = 1e-5;

#[derive(Clone, Copy, Debug, Default)]
pub struct FighterInput {
    pub char_id: i32,
    pub action: i32,
    pub x: f32,
    pub y: f32,
    pub facing: f32,
    pub airborne: i32,
    pub stocks: i32,
    pub percent: f32,
    pub shield: f32,
    pub hitstun: f32,
    pub hitlag: f32,
    pub svx: f32,
    pub svy: f32,
    pub atkx: f32,
    pub atky: f32,
    pub grx: f32,
    pub sframe: f32,
    pub jumps: i32,
}

impl From<SimFighter> for FighterInput {
    #[inline]
    fn from(f: SimFighter) -> Self {
        Self {
            char_id: f.char_id,
            action: f.action,
            x: f.x,
            y: f.y,
            facing: f.facing,
            airborne: if f.airborne { 1 } else { 0 },
            stocks: f.stocks,
            percent: f.percent,
            shield: f.shield,
            hitstun: f.hitstun,
            hitlag: f.hitlag,
            svx: f.svx,
            svy: f.svy,
            atkx: f.atkx,
            atky: f.atky,
            grx: f.grx,
            sframe: f.sframe,
            jumps: f.jumps_left,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DecisionHistory {
    pub prev1_dt_frames: i32,
    pub prev2_dt_frames: i32,
    pub prev1_act: u8,
    pub prev1_sit: u8,
    pub prev1_pos: u8,
    pub prev2_act: u8,
    pub prev2_sit: u8,
}

impl Default for DecisionHistory {
    fn default() -> Self {
        Self {
            prev1_dt_frames: 0,
            prev2_dt_frames: 0,
            prev1_act: 38,
            prev1_sit: 12,
            prev1_pos: 9,
            prev2_act: 38,
            prev2_sit: 12,
        }
    }
}

/// Causal decision-history tracker per port (zero heap allocation, `Copy`).
#[derive(Clone, Copy, Debug)]
pub struct DecisionHistoryTracker {
    entries: [(i32, u8, u8, u8); 2], // (frame, act_v2, sit, pos)
    count: u8,
    last_sit: i8,
    last_act: u8,
    last_sample_frame: i32,
}

impl Default for DecisionHistoryTracker {
    fn default() -> Self {
        Self {
            entries: [(0, 38, 12, 9); 2],
            count: 0,
            last_sit: -1,
            last_act: 38,
            last_sample_frame: i32::MIN / 2,
        }
    }
}

impl DecisionHistoryTracker {
    /// Observe a live or simulated frame and record an emitted decision boundary when eligible.
    pub fn observe_step(
        &mut self,
        frame: i32,
        raw_stage: i32,
        me: FighterInput,
        opp: FighterInput,
        act_v2_lut: &[u8; N_CHAR * N_ACT_RAW],
    ) {
        let (sit_raw, dec_cap, act_v2, pos_b) = classify_sit_dec_pos(raw_stage, me, opp, act_v2_lut);
        if !dec_cap || sit_raw < 0 {
            self.last_sit = -1;
            return;
        }
        let sit = sit_raw as u8;
        let dt = frame - self.last_sample_frame;
        let sit_changed = self.last_sit != sit_raw;
        let act_changed = act_v2 != self.last_act && dt >= 30;
        if sit_changed || dt >= 60 || act_changed {
            self.push_decision(frame, act_v2, sit, pos_b);
            self.last_sit = sit_raw;
            self.last_act = act_v2;
            self.last_sample_frame = frame;
        }
    }

    pub fn push_decision(&mut self, frame: i32, act_v2: u8, sit: u8, pos: u8) {
        if self.count == 0 {
            self.entries[0] = (frame, act_v2, sit, pos);
            self.count = 1;
        } else {
            self.entries[1] = self.entries[0];
            self.entries[0] = (frame, act_v2, sit, pos);
            self.count = 2;
        }
    }

    pub fn history_at(&self, frame: i32) -> DecisionHistory {
        let mut h = DecisionHistory::default();
        if self.count >= 1 {
            let (f1, a1, s1, p1) = self.entries[0];
            let dt1 = frame - f1;
            if dt1 > 0 && dt1 <= MAX_HIST_FRAMES {
                h.prev1_dt_frames = dt1;
                h.prev1_act = a1;
                h.prev1_sit = s1;
                h.prev1_pos = p1;
                if self.count >= 2 {
                    let (f2, a2, s2, _) = self.entries[1];
                    let dt2 = frame - f2;
                    if dt2 > 0 && dt2 <= MAX_HIST_FRAMES {
                        h.prev2_dt_frames = dt2;
                        h.prev2_act = a2;
                        h.prev2_sit = s2;
                    }
                }
            }
        }
        h
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BehaviorQuery {
    pub frame: i32,
    pub raw_stage: i32,
    pub r_self: f32,
    pub r_opp: f32,
    pub me: FighterInput,
    pub opp: FighterInput,
    pub hist: DecisionHistory,
}

#[derive(Clone)]
struct LinearLn {
    in_dim: usize,
    out_dim: usize,
    w: Vec<f32>,
    b: Vec<f32>,
    ln_w: Vec<f32>,
    ln_b: Vec<f32>,
}

#[derive(Clone)]
struct SubModel {
    use_skill: bool,
    in_dim: usize,
    embs: Vec<Vec<f32>>,
    stem: LinearLn,
    b1_1: LinearLn,
    b1_2: LinearLn,
    b2_1: LinearLn,
    b2_2: LinearLn,
    head_0: LinearLn,
    head_out_w: Vec<f32>,
    head_out_b: Vec<f32>,
}

pub struct BehaviorModel {
    cat_vocabs: [usize; N_CAT],
    cat_dims: [usize; N_CAT],
    pub act_v2_lut: Box<[u8; N_CHAR * N_ACT_RAW]>,
    pub lag_dur_lut: Box<[f32; N_CHAR * N_ACT_RAW]>,
    maia_skill: Option<SubModel>,
    phil: Option<SubModel>,
    ilip: Option<SubModel>,
}

/// Default local behavior model path (`MELEE_BEHAVIOR_MODEL`, `settings.cfg behavior_model`, or `%APPDATA%\gdmelee\behavior.bin`).
pub fn default_behavior_model_path() -> PathBuf {
    if let Ok(p) = std::env::var("MELEE_BEHAVIOR_MODEL") {
        let t = p.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    if let Some(p) = crate::cfg::text("behavior_model") {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    if let Ok(app) = std::env::var("APPDATA") {
        if !app.is_empty() {
            return PathBuf::from(app).join("gdmelee").join("behavior.bin");
        }
    }
    #[cfg(not(windows))]
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".config").join("gdmelee").join("behavior.bin");
        }
    }
    PathBuf::from("behavior.bin")
}

#[inline]
pub fn stage_edge_x_of(raw_stage: i32) -> f32 {
    match raw_stage {
        2 => 63.35,  // Fountain of Dreams
        3 => 87.75,  // Pokemon Stadium
        8 => 56.0,   // Yoshi's Story
        28 => 77.27, // Dream Land
        31 => 68.4,  // Battlefield
        32 => 85.56, // Final Destination
        _ => 75.0,
    }
}

#[inline]
pub fn stage_bucket_idx(raw_stage: i32) -> usize {
    match raw_stage {
        2 => 0,
        3 => 1,
        8 => 2,
        28 => 3,
        31 => 4,
        32 => 5,
        _ => 6,
    }
}

#[inline]
fn f16_bits_to_f32(h: u16) -> f32 {
    let s = ((h >> 15) & 1) as u32;
    let e = ((h >> 10) & 0x1F) as u32;
    let f = (h & 0x03FF) as u32;
    let bits = if e == 0 {
        if f == 0 {
            s << 31
        } else {
            let mut frac = f;
            let mut exp = 127 - 14;
            while (frac & 0x0400) == 0 {
                frac <<= 1;
                exp -= 1;
            }
            frac &= 0x03FF;
            (s << 31) | (exp << 23) | (frac << 13)
        }
    } else if e == 31 {
        if f == 0 {
            (s << 31) | (0xFF << 23)
        } else {
            (s << 31) | (0xFF << 23) | (f << 13) | 0x0040_0000
        }
    } else {
        (s << 31) | ((e + (127 - 15)) << 23) | (f << 13)
    };
    f32::from_bits(bits)
}

/// Round an `f32` to IEEE-754 binary16 (round-to-nearest-even) and widen back to `f32`, matching NumPy `np.float16`.
#[inline]
pub fn f32_round_f16(x: f32) -> f32 {
    let b = x.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let exp = ((b >> 23) & 0xFF) as i32;
    let mant = b & 0x007F_FFFF;

    let h = if exp == 255 {
        if mant != 0 {
            sign | 0x7E00 | ((mant >> 13) as u16)
        } else {
            sign | 0x7C00
        }
    } else {
        let new_exp = exp - 127 + 15;
        if new_exp >= 31 {
            sign | 0x7C00
        } else if new_exp <= 0 {
            if new_exp < -10 {
                sign
            } else {
                let full_mant = mant | 0x0080_0000;
                let shift = (14 - new_exp) as u32;
                let half_bit = 1u32 << (shift - 1);
                let sticky_mask = half_bit - 1;
                let lsb = (full_mant >> shift) & 1;
                let round_up = (full_mant & half_bit) != 0 && ((full_mant & sticky_mask) != 0 || lsb != 0);
                let res = (full_mant >> shift) + u32::from(round_up);
                sign | (res as u16)
            }
        } else {
            let round_bit = 1u32 << 12;
            let sticky_mask = round_bit - 1;
            let lsb = (mant >> 13) & 1;
            let round_up = (mant & round_bit) != 0 && ((mant & sticky_mask) != 0 || lsb != 0);
            let mut m = (mant >> 13) + u32::from(round_up);
            let mut e = new_exp as u32;
            if m == 0x0400 {
                m = 0;
                e += 1;
            }
            if e >= 31 {
                sign | 0x7C00
            } else {
                sign | ((e as u16) << 10) | (m as u16)
            }
        }
    };
    f16_bits_to_f32(h)
}

#[inline]
fn clean_clamp(x: f32, lo: f32, hi: f32) -> f32 {
    if x.is_nan() {
        0.0f32.clamp(lo, hi)
    } else if x == f32::INFINITY {
        hi
    } else if x == f32::NEG_INFINITY {
        lo
    } else {
        x.clamp(lo, hi)
    }
}

#[inline]
fn sign_zero(x: f32) -> f32 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

#[inline]
fn is_hitstun_act(a: i32) -> bool {
    matches!(a, 75..=91 | 223..=232 | 239..=242)
}

#[inline]
fn is_ledge_hang_act(a: i32) -> bool {
    matches!(a, 252 | 253)
}

#[inline]
fn is_knockdown_act(a: i32) -> bool {
    matches!(a, 183..=185 | 191..=193)
}

#[inline]
fn is_shield_act(a: i32) -> bool {
    matches!(a, 178 | 179 | 181 | 182)
}

#[inline]
fn is_dec_v1_act(a: i32) -> bool {
    // Mirrors scenarios.py::ACT_LUT + IS_DEC_GROUP ([0, 1, 2, 3, 4, 19, 20])
    matches!(
        a,
        14..=34 | 39..=43 | 178..=185 | 191..=193 | 244 | 245 | 250 | 252 | 253
    )
}

#[inline]
fn pct_bucket_u8(pct: f32) -> u8 {
    if pct < 40.0 {
        0
    } else if pct < 80.0 {
        1
    } else if pct < 120.0 {
        2
    } else {
        3
    }
}

#[inline]
fn pos_bucket_u8(x: f32, y: f32, edge_x: f32, on_ledge: bool, offstage: bool) -> u8 {
    let ax = x.abs();
    if on_ledge {
        return 5;
    }
    if offstage {
        if y < -25.0 {
            return 7;
        }
        if ax > edge_x && ax <= edge_x + 25.0 && y >= -25.0 && y <= 15.0 {
            return 5;
        }
        if y > 15.0 {
            return 6;
        }
        return 8;
    }
    if y > 40.0 {
        return 4;
    }
    if y > 15.0 {
        return 3;
    }
    if ax <= 0.45 * edge_x {
        return 0;
    }
    if ax <= 0.80 * edge_x {
        return 1;
    }
    2
}

/// Classify `(situation_raw, dec_capable, act_v2, pos_bucket)` matching `scenarios.py` & `behavior.py`.
pub fn classify_sit_dec_pos(
    raw_stage: i32,
    me: FighterInput,
    opp: FighterInput,
    act_v2_lut: &[u8; N_CHAR * N_ACT_RAW],
) -> (i8, bool, u8, u8) {
    let edge_x = stage_edge_x_of(raw_stage);
    let ch_s = me.char_id.clamp(0, (N_CHAR - 1) as i32) as usize;
    let a_s = me.action.clamp(0, (N_ACT_RAW - 1) as i32);
    let a_o = opp.action.clamp(0, (N_ACT_RAW - 1) as i32);
    let act_v2 = act_v2_lut[ch_s * N_ACT_RAW + a_s as usize];

    let live = a_s > 13 && a_o > 13 && me.stocks > 0 && opp.stocks > 0;
    let ax_s = me.x.abs();
    let ax_o = opp.x.abs();
    let self_off = ax_s > edge_x || me.y < -5.0;
    let opp_off = ax_o > edge_x || opp.y < -5.0;
    let self_ledge = is_ledge_hang_act(a_s);
    let opp_ledge = is_ledge_hang_act(a_o);
    let self_tech = is_knockdown_act(a_s) || (a_s == 38 && ax_s <= edge_x && me.y < 25.0);
    let opp_tech = is_knockdown_act(a_o) || (a_o == 38 && ax_o <= edge_x && opp.y < 25.0);
    let self_hs = is_hitstun_act(a_s);
    let opp_hs = is_hitstun_act(a_o);
    let dist = (me.x - opp.x).hypot(me.y - opp.y);
    let self_sh = is_shield_act(a_s) && (dist < 35.0 || (a_s == 181 && dist < 50.0));
    let opp_sh = is_shield_act(a_o) && (dist < 35.0 || (a_o == 181 && dist < 50.0));
    let dx = (me.x - opp.x).abs();
    let self_jug = me.airborne > 0 && me.y > 18.0 && me.y > opp.y + 12.0 && dx < 45.0 && !opp_hs;
    let opp_jug = opp.airborne > 0 && opp.y > 18.0 && opp.y > me.y + 12.0 && dx < 45.0 && !self_hs;
    let neutral_ok = !self_hs && !opp_hs;

    let sit: i8 = if !live {
        -1
    } else if self_ledge {
        0
    } else if opp_ledge && !self_off {
        1
    } else if self_off {
        2
    } else if opp_off && !self_off {
        3
    } else if self_tech {
        4
    } else if opp_tech {
        5
    } else if self_sh {
        6
    } else if opp_sh {
        7
    } else if self_jug {
        8
    } else if opp_jug {
        9
    } else if neutral_ok && ax_s <= 0.65 * edge_x {
        10
    } else if neutral_ok {
        11
    } else {
        -1
    };

    let dec_cap = live && (is_dec_v1_act(a_s) || (a_s == 38 && ax_s <= edge_x && me.y < 25.0));
    let pos_b = pos_bucket_u8(me.x, me.y, edge_x, self_ledge, self_off);
    (sit, dec_cap, act_v2, pos_b)
}

/// Encode `(cat[16], num[44], skill[5])` into stack arrays with zero heap allocation.
pub fn encode_behavior_features(
    q: &BehaviorQuery,
    act_v2_lut: &[u8; N_CHAR * N_ACT_RAW],
    lag_dur_lut: &[f32; N_CHAR * N_ACT_RAW],
    cat_out: &mut [u8; N_CAT],
    num_out: &mut [f32; N_NUM],
    skill_out: &mut [f32; N_SKILL],
) {
    let me = q.me;
    let opp = q.opp;
    let ch_s = me.char_id.clamp(0, (N_CHAR - 1) as i32) as usize;
    let ch_o = opp.char_id.clamp(0, (N_CHAR - 1) as i32) as usize;
    let a_s = me.action.clamp(0, (N_ACT_RAW - 1) as i32) as usize;
    let a_o = opp.action.clamp(0, (N_ACT_RAW - 1) as i32) as usize;

    let (sit_raw, _, act_now, pos_b) = classify_sit_dec_pos(q.raw_stage, me, opp, act_v2_lut);
    let sit_i = sit_raw.clamp(0, 11) as u8;
    let pos_i = pos_b.min(8);

    let dist_raw = (me.x - opp.x).hypot(me.y - opp.y);
    let rel_d: u8 = if dist_raw < 20.0 { 0 } else if dist_raw < 45.0 { 1 } else { 2 };
    let sdiff = (me.stocks - opp.stocks).clamp(-3, 3);

    cat_out[0] = ch_s as u8;
    cat_out[1] = ch_o as u8;
    cat_out[2] = stage_bucket_idx(q.raw_stage).min(6) as u8;
    cat_out[3] = sit_i;
    cat_out[4] = pct_bucket_u8(me.percent);
    cat_out[5] = pct_bucket_u8(opp.percent);
    cat_out[6] = (sdiff + 3).clamp(0, 6) as u8;
    cat_out[7] = me.stocks.clamp(0, 4) as u8;
    cat_out[8] = pos_i;
    cat_out[9] = rel_d;
    cat_out[10] = act_now;
    cat_out[11] = q.hist.prev1_act.min(38);
    cat_out[12] = q.hist.prev1_sit.min(12);
    cat_out[13] = q.hist.prev1_pos.min(9);
    cat_out[14] = q.hist.prev2_act.min(38);
    cat_out[15] = q.hist.prev2_sit.min(12);

    // 44 continuous features matching `_build_v3_num_features`, rounded through IEEE-754 binary16.
    let xs = clean_clamp(me.x, -500.0, 500.0);
    let ys = clean_clamp(me.y, -500.0, 500.0);
    let xo = clean_clamp(opp.x, -500.0, 500.0);
    let yo = clean_clamp(opp.y, -500.0, 500.0);
    let fs = sign_zero(clean_clamp(me.facing, -1.0, 1.0));
    let fo = sign_zero(clean_clamp(opp.facing, -1.0, 1.0));
    let ex = clean_clamp(stage_edge_x_of(q.raw_stage), 20.0, 300.0).max(20.0);

    let vxs = (if me.airborne == 0 {
        clean_clamp(me.grx, -30.0, 30.0)
    } else {
        clean_clamp(me.svx, -30.0, 30.0)
    }) + clean_clamp(me.atkx, -30.0, 30.0);
    let vys = clean_clamp(me.svy, -30.0, 30.0) + clean_clamp(me.atky, -30.0, 30.0);
    let vxo = (if opp.airborne == 0 {
        clean_clamp(opp.grx, -30.0, 30.0)
    } else {
        clean_clamp(opp.svx, -30.0, 30.0)
    }) + clean_clamp(opp.atkx, -30.0, 30.0);
    let vyo = clean_clamp(opp.svy, -30.0, 30.0) + clean_clamp(opp.atky, -30.0, 30.0);

    let dx = xo - xs;
    let dy = yo - ys;
    let dist = dx.hypot(dy);
    let fwd_dx = dx * fs;

    let g_s = if me.airborne == 0 { 1.0f32 } else { 0.0f32 };
    let g_o = if opp.airborne == 0 { 1.0f32 } else { 0.0f32 };
    let not_fd = if q.raw_stage != 32 { 1.0f32 } else { 0.0f32 };
    let plat_s = g_s * (if ys > 5.0 { 1.0f32 } else { 0.0f32 }) * not_fd;
    let plat_o = g_o * (if yo > 5.0 { 1.0f32 } else { 0.0f32 }) * not_fd;
    let plath_s = if plat_s > 0.0 { ys.clamp(0.0, 120.0) } else { 0.0 };
    let plath_o = if plat_o > 0.0 { yo.clamp(0.0, 120.0) } else { 0.0 };

    let sfs = clean_clamp(me.sframe, 0.0, 180.0);
    let sfo = clean_clamp(opp.sframe, 0.0, 180.0);
    let hss = clean_clamp(me.hitstun, 0.0, 300.0).clamp(0.0, 180.0);
    let hso = clean_clamp(opp.hitstun, 0.0, 300.0).clamp(0.0, 180.0);
    let hls = clean_clamp(me.hitlag, 0.0, 100.0).clamp(0.0, 60.0);
    let hlo = clean_clamp(opp.hitlag, 0.0, 100.0).clamp(0.0, 60.0);

    let dur_s = lag_dur_lut[ch_s * N_ACT_RAW + a_s];
    let dur_o = lag_dur_lut[ch_o * N_ACT_RAW + a_o];
    let lag_s = (hss + hls).max((dur_s - sfs).max(0.0)).clamp(0.0, 180.0);
    let lag_o = (hso + hlo).max((dur_o - sfo).max(0.0)).clamp(0.0, 180.0);

    let p1_dt = if q.hist.prev1_dt_frames > 0 && q.hist.prev1_act < 38 {
        q.hist.prev1_dt_frames as f32 / MAX_HIST_FRAMES as f32
    } else {
        0.0
    };
    let p2_dt = if q.hist.prev2_dt_frames > 0 && q.hist.prev2_act < 38 {
        q.hist.prev2_dt_frames as f32 / MAX_HIST_FRAMES as f32
    } else {
        0.0
    };

    let raw_num = [
        ((q.frame as f32) / 28800.0).clamp(0.0, 4.0),
        p1_dt.clamp(0.0, 1.0),
        p2_dt.clamp(0.0, 1.0),
        (dx / 100.0).clamp(-3.5, 3.5),
        (dy / 100.0).clamp(-3.5, 3.5),
        (fwd_dx / 100.0).clamp(-3.5, 3.5),
        (dist / 100.0).clamp(0.0, 4.0),
        (xs / ex).clamp(-3.0, 3.0),
        (ys / 100.0).clamp(-2.5, 2.5),
        ((ex - xs.abs()) / 100.0).clamp(-2.0, 2.0),
        ((ex - xs * fs) / 100.0).clamp(-2.0, 3.0),
        (xo / ex).clamp(-3.0, 3.0),
        (yo / 100.0).clamp(-2.5, 2.5),
        ((ex - xo.abs()) / 100.0).clamp(-2.0, 2.0),
        (vxs / 3.0).clamp(-4.0, 4.0),
        (vys / 3.0).clamp(-4.0, 4.0),
        (vxo / 3.0).clamp(-4.0, 4.0),
        (vyo / 3.0).clamp(-4.0, 4.0),
        ((vxs - vxo) / 3.0).clamp(-4.0, 4.0),
        ((vys - vyo) / 3.0).clamp(-4.0, 4.0),
        (((vxs - vxo) * sign_zero(dx)) / 3.0).clamp(-4.0, 4.0),
        fs,
        fo,
        sign_zero((xs - xo) * fo),
        g_s,
        plat_s,
        (plath_s / 60.0).clamp(0.0, 2.0),
        g_o,
        plat_o,
        (plath_o / 60.0).clamp(0.0, 2.0),
        sfs / 60.0,
        lag_s / 60.0,
        hss / 60.0,
        hls / 30.0,
        sfo / 60.0,
        lag_o / 60.0,
        hso / 60.0,
        hlo / 30.0,
        (clean_clamp(me.shield, 0.0, 72.0) / 60.0).clamp(0.0, 1.2),
        (clean_clamp(opp.shield, 0.0, 72.0) / 60.0).clamp(0.0, 1.2),
        (clean_clamp(me.jumps as f32, 0.0, 6.0) / 6.0).clamp(0.0, 1.0),
        (clean_clamp(opp.jumps as f32, 0.0, 6.0) / 6.0).clamp(0.0, 1.0),
        (clean_clamp(me.percent, 0.0, 400.0) / 100.0).clamp(0.0, 4.0),
        (clean_clamp(opp.percent, 0.0, 400.0) / 100.0).clamp(0.0, 4.0),
    ];

    for (dst, &src) in num_out.iter_mut().zip(raw_num.iter()) {
        *dst = f32_round_f16(src);
    }

    let rs = if q.r_self.is_finite() { q.r_self } else { 0.0 };
    let ro = if q.r_opp.is_finite() { q.r_opp } else { 0.0 };
    let has_s = if rs > 0.0 { 1.0f32 } else { 0.0f32 };
    let has_o = if ro > 0.0 { 1.0f32 } else { 0.0f32 };
    let both = has_s * has_o;
    skill_out[0] = ((rs - 1500.0) / 400.0) * has_s;
    skill_out[1] = has_s;
    skill_out[2] = ((ro - 1500.0) / 400.0) * has_o;
    skill_out[3] = has_o;
    skill_out[4] = ((rs - ro) / 400.0) * both;
}

/// Pure `f64` Abramowitz & Stegun 7.1.26 `erf(x)` (max error < 1.5e-7).
#[inline]
fn erff_as7126(x: f64) -> f64 {
    let s = if x < 0.0 { -1.0 } else if x > 0.0 { 1.0 } else { 0.0 };
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t;
    let y = 1.0 - poly * (-ax * ax).exp();
    s * y
}

#[inline]
fn gelu_erf_inplace(x: &mut [f32]) {
    const INV_SQRT_2: f64 = core::f64::consts::FRAC_1_SQRT_2;
    for v in x.iter_mut() {
        let xd = *v as f64;
        let cdf = 0.5 * (1.0 + erff_as7126(xd * INV_SQRT_2));
        *v = (xd * cdf) as f32;
    }
}

#[inline]
fn layernorm_f64_inplace(x: &mut [f32], w: &[f32], b: &[f32]) {
    let n = x.len() as f64;
    let mut sum = 0.0f64;
    for &v in x.iter() {
        sum += v as f64;
    }
    let mean = sum / n;
    let mut var_sum = 0.0f64;
    for &v in x.iter() {
        let d = v as f64 - mean;
        var_sum += d * d;
    }
    let inv_std = 1.0 / (var_sum / n + LN_EPS).sqrt();
    for ((v, &wi), &bi) in x.iter_mut().zip(w.iter()).zip(b.iter()) {
        let norm = (*v as f64 - mean) * inv_std;
        *v = (norm * (wi as f64) + (bi as f64)) as f32;
    }
}

#[inline]
fn linear_f32(inp: &[f32], w: &[f32], b: &[f32], out: &mut [f32]) {
    let n_in = inp.len();
    for (o, (row, &bias)) in out.iter_mut().zip(w.chunks_exact(n_in).zip(b.iter())) {
        let mut s0 = 0.0f32;
        let mut s1 = 0.0f32;
        let mut s2 = 0.0f32;
        let mut s3 = 0.0f32;
        let chunks = n_in / 4;
        for c in 0..chunks {
            let k = c * 4;
            s0 += row[k] * inp[k];
            s1 += row[k + 1] * inp[k + 1];
            s2 += row[k + 2] * inp[k + 2];
            s3 += row[k + 3] * inp[k + 3];
        }
        let mut acc = bias + (s0 + s1) + (s2 + s3);
        for k in (chunks * 4)..n_in {
            acc += row[k] * inp[k];
        }
        *o = acc;
    }
}

#[inline]
fn linear_ln_gelu(inp: &[f32], layer: &LinearLn, out: &mut [f32]) {
    linear_f32(inp, &layer.w, &layer.b, out);
    layernorm_f64_inplace(out, &layer.ln_w, &layer.ln_b);
    gelu_erf_inplace(out);
}

#[inline]
fn softmax_38(logits: &[f32; N_ACT], probs: &mut [f32; N_ACT]) {
    let mut m = f64::NEG_INFINITY;
    for &l in logits.iter() {
        let ld = l as f64;
        if ld > m {
            m = ld;
        }
    }
    let mut sum = 0.0f64;
    let mut exps = [0.0f64; N_ACT];
    for i in 0..N_ACT {
        let e = ((logits[i] as f64) - m).exp();
        exps[i] = e;
        sum += e;
    }
    let inv = if sum > 0.0 { 1.0 / sum } else { 1.0 / (N_ACT as f64) };
    for i in 0..N_ACT {
        probs[i] = (exps[i] * inv) as f32;
    }
}

impl SubModel {
    fn forward_encoded(
        &self,
        cat: &[u8; N_CAT],
        num: &[f32; N_NUM],
        skill: &[f32; N_SKILL],
        cat_vocabs: &[usize; N_CAT],
        cat_dims: &[usize; N_CAT],
        logits_out: &mut [f32; N_ACT],
        probs_out: &mut [f32; N_ACT],
    ) {
        let mut x_buf = [0.0f32; MAX_IN_DIM];
        let mut pos = 0usize;
        for i in 0..N_CAT {
            let v = (cat[i] as usize).min(cat_vocabs[i] - 1);
            let d = cat_dims[i];
            let src = &self.embs[i][v * d..(v + 1) * d];
            x_buf[pos..pos + d].copy_from_slice(src);
            pos += d;
        }
        x_buf[pos..pos + N_NUM].copy_from_slice(num);
        pos += N_NUM;
        if self.use_skill {
            x_buf[pos..pos + N_SKILL].copy_from_slice(skill);
            pos += N_SKILL;
        }
        let x = &x_buf[..self.in_dim];
        debug_assert_eq!(pos, self.in_dim);

        let mut h = [0.0f32; HIDDEN];
        let mut r = [0.0f32; HIDDEN];
        let mut tmp = [0.0f32; HIDDEN];

        // Stem
        linear_ln_gelu(x, &self.stem, &mut h);

        // ResBlock 1: r = gelu(ln1(fc1(h))); h = gelu(h + ln2(fc2(r)))
        linear_ln_gelu(&h, &self.b1_1, &mut r);
        linear_f32(&r, &self.b1_2.w, &self.b1_2.b, &mut tmp);
        layernorm_f64_inplace(&mut tmp, &self.b1_2.ln_w, &self.b1_2.ln_b);
        for (hv, &tv) in h.iter_mut().zip(tmp.iter()) {
            *hv += tv;
        }
        gelu_erf_inplace(&mut h);

        // ResBlock 2
        linear_ln_gelu(&h, &self.b2_1, &mut r);
        linear_f32(&r, &self.b2_2.w, &self.b2_2.b, &mut tmp);
        layernorm_f64_inplace(&mut tmp, &self.b2_2.ln_w, &self.b2_2.ln_b);
        for (hv, &tv) in h.iter_mut().zip(tmp.iter()) {
            *hv += tv;
        }
        gelu_erf_inplace(&mut h);

        // Head
        let mut hd = [0.0f32; HEAD_DIM];
        linear_ln_gelu(&h, &self.head_0, &mut hd);
        linear_f32(&hd, &self.head_out_w, &self.head_out_b, logits_out);
        softmax_38(logits_out, probs_out);
    }
}

impl BehaviorModel {
    pub fn load_from_file(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if bytes.len() < 0xAC || &bytes[0..8] != MAGIC {
            return Err(format!("{}: not a GMBEHV01 file", path.display()));
        }
        let mut pos = 8usize;
        let read_u32 = |pos: &mut usize| -> Result<u32, String> {
            let s = bytes.get(*pos..*pos + 4).ok_or("unexpected EOF reading u32")?;
            *pos += 4;
            Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        };
        let ver = read_u32(&mut pos)?;
        let n_act = read_u32(&mut pos)? as usize;
        let n_cat = read_u32(&mut pos)? as usize;
        let n_num = read_u32(&mut pos)? as usize;
        let hidden = read_u32(&mut pos)? as usize;
        let head_dim = read_u32(&mut pos)? as usize;
        let models_mask = read_u32(&mut pos)?;
        let weight_dtype = read_u32(&mut pos)?;
        if ver != VERSION || n_act != N_ACT || n_cat != N_CAT || n_num != N_NUM || hidden != HIDDEN || head_dim != HEAD_DIM {
            return Err(format!("unexpected GMBEHV01 geometry v{ver} ({n_act},{n_cat},{n_num},{hidden},{head_dim})"));
        }
        if weight_dtype > 1 {
            return Err(format!("unsupported weight_dtype {weight_dtype}"));
        }

        let mut cat_vocabs = [0usize; N_CAT];
        for v in &mut cat_vocabs {
            *v = read_u32(&mut pos)? as usize;
        }
        let mut cat_dims = [0usize; N_CAT];
        for d in &mut cat_dims {
            *d = read_u32(&mut pos)? as usize;
        }
        let cat_total: usize = cat_dims.iter().sum();
        if cat_total != CAT_EMBED_TOTAL {
            return Err(format!("unexpected cat_embed_total {cat_total} != {CAT_EMBED_TOTAL}"));
        }
        let meta_len = read_u32(&mut pos)? as usize;
        if pos.checked_add(meta_len).is_none_or(|e| e > bytes.len()) {
            return Err("unexpected EOF in GMBEHV01 metadata".into());
        }
        pos += meta_len;

        let act_lut_bytes = N_CHAR * N_ACT_RAW;
        if pos.checked_add(act_lut_bytes).is_none_or(|e| e > bytes.len()) {
            return Err("unexpected EOF in ACT_V2_LUT".into());
        }
        let mut act_v2_lut = Box::new([0u8; N_CHAR * N_ACT_RAW]);
        act_v2_lut.copy_from_slice(&bytes[pos..pos + act_lut_bytes]);
        pos += act_lut_bytes;

        let lag_lut_bytes = N_CHAR * N_ACT_RAW * 4;
        if pos.checked_add(lag_lut_bytes).is_none_or(|e| e > bytes.len()) {
            return Err("unexpected EOF in LAG_DUR_LUT".into());
        }
        let mut lag_dur_lut = Box::new([0.0f32; N_CHAR * N_ACT_RAW]);
        for (dst, ch) in lag_dur_lut.iter_mut().zip(bytes[pos..pos + lag_lut_bytes].chunks_exact(4)) {
            *dst = f32::from_le_bytes([ch[0], ch[1], ch[2], ch[3]]);
        }
        pos += lag_lut_bytes;

        let read_weights = |pos: &mut usize, n: usize| -> Result<Vec<f32>, String> {
            let elem_bytes = if weight_dtype == 0 { 4 } else { 2 };
            let byte_len = n.checked_mul(elem_bytes).ok_or("size overflow")?;
            let slice = bytes.get(*pos..*pos + byte_len).ok_or("unexpected EOF reading weights")?;
            *pos += byte_len;
            let mut out = Vec::with_capacity(n);
            if weight_dtype == 0 {
                for ch in slice.chunks_exact(4) {
                    out.push(f32::from_le_bytes([ch[0], ch[1], ch[2], ch[3]]));
                }
            } else {
                for ch in slice.chunks_exact(2) {
                    out.push(f16_bits_to_f32(u16::from_le_bytes([ch[0], ch[1]])));
                }
            }
            Ok(out)
        };

        let mut read_lin_ln = |pos: &mut usize, in_d: usize, out_d: usize| -> Result<LinearLn, String> {
            let w = read_weights(pos, out_d * in_d)?;
            let b = read_weights(pos, out_d)?;
            let ln_w = read_weights(pos, out_d)?;
            let ln_b = read_weights(pos, out_d)?;
            Ok(LinearLn { in_dim: in_d, out_dim: out_d, w, b, ln_w, ln_b })
        };

        let mut maia_skill = None;
        let mut phil = None;
        let mut ilip = None;

        for bit in 0..3u32 {
            if (models_mask & (1 << bit)) == 0 {
                continue;
            }
            let use_skill = read_u32(&mut pos)? != 0;
            let in_dim = read_u32(&mut pos)? as usize;
            let expected_in = CAT_EMBED_TOTAL + N_NUM + if use_skill { N_SKILL } else { 0 };
            if in_dim != expected_in {
                return Err(format!("submodel bit {bit}: in_dim {in_dim} != expected {expected_in}"));
            }
            let mut embs = Vec::with_capacity(N_CAT);
            for i in 0..N_CAT {
                embs.push(read_weights(&mut pos, cat_vocabs[i] * cat_dims[i])?);
            }
            let stem = read_lin_ln(&mut pos, in_dim, HIDDEN)?;
            let b1_1 = read_lin_ln(&mut pos, HIDDEN, HIDDEN)?;
            let b1_2 = read_lin_ln(&mut pos, HIDDEN, HIDDEN)?;
            let b2_1 = read_lin_ln(&mut pos, HIDDEN, HIDDEN)?;
            let b2_2 = read_lin_ln(&mut pos, HIDDEN, HIDDEN)?;
            let head_0 = read_lin_ln(&mut pos, HIDDEN, HEAD_DIM)?;
            let head_out_w = read_weights(&mut pos, N_ACT * HEAD_DIM)?;
            let head_out_b = read_weights(&mut pos, N_ACT)?;
            let sm = SubModel { use_skill, in_dim, embs, stem, b1_1, b1_2, b2_1, b2_2, head_0, head_out_w, head_out_b };
            match bit {
                0 => maia_skill = Some(sm),
                1 => phil = Some(sm),
                _ => ilip = Some(sm),
            }
        }
        if pos != bytes.len() {
            return Err(format!("trailing {} bytes in {}", bytes.len() - pos, path.display()));
        }
        Ok(Self { cat_vocabs, cat_dims, act_v2_lut, lag_dur_lut, maia_skill, phil, ilip })
    }

    #[inline]
    pub fn act_v2_of(&self, char_id: i32, raw_action: i32) -> u8 {
        let ch = char_id.clamp(0, (N_CHAR - 1) as i32) as usize;
        let act = raw_action.clamp(0, (N_ACT_RAW - 1) as i32) as usize;
        self.act_v2_lut[ch * N_ACT_RAW + act]
    }

    #[inline]
    pub fn eval_maia(&self, q: &BehaviorQuery) -> Option<([f32; N_ACT], [f32; N_ACT])> {
        self.eval_submodel(self.maia_skill.as_ref()?, q)
    }

    #[inline]
    pub fn eval_phil(&self, q: &BehaviorQuery) -> Option<([f32; N_ACT], [f32; N_ACT])> {
        self.eval_submodel(self.phil.as_ref()?, q)
    }

    #[inline]
    pub fn eval_ilip(&self, q: &BehaviorQuery) -> Option<([f32; N_ACT], [f32; N_ACT])> {
        self.eval_submodel(self.ilip.as_ref()?, q)
    }

    #[inline]
    fn eval_submodel(&self, sm: &SubModel, q: &BehaviorQuery) -> Option<([f32; N_ACT], [f32; N_ACT])> {
        let mut cat = [0u8; N_CAT];
        let mut num = [0.0f32; N_NUM];
        let mut skill = [0.0f32; N_SKILL];
        encode_behavior_features(q, &self.act_v2_lut, &self.lag_dur_lut, &mut cat, &mut num, &mut skill);
        let mut logits = [0.0f32; N_ACT];
        let mut probs = [0.0f32; N_ACT];
        sm.forward_encoded(&cat, &num, &skill, &self.cat_vocabs, &self.cat_dims, &mut logits, &mut probs);
        Some((logits, probs))
    }

    #[inline]
    pub fn eval_maia_encoded(&self, cat: &[u8; N_CAT], num: &[f32; N_NUM], skill: &[f32; N_SKILL]) -> Option<([f32; N_ACT], [f32; N_ACT])> {
        let sm = self.maia_skill.as_ref()?;
        let mut logits = [0.0f32; N_ACT];
        let mut probs = [0.0f32; N_ACT];
        sm.forward_encoded(cat, num, skill, &self.cat_vocabs, &self.cat_dims, &mut logits, &mut probs);
        Some((logits, probs))
    }

    #[inline]
    pub fn eval_phil_encoded(&self, cat: &[u8; N_CAT], num: &[f32; N_NUM], skill: &[f32; N_SKILL]) -> Option<([f32; N_ACT], [f32; N_ACT])> {
        let sm = self.phil.as_ref()?;
        let mut logits = [0.0f32; N_ACT];
        let mut probs = [0.0f32; N_ACT];
        sm.forward_encoded(cat, num, skill, &self.cat_vocabs, &self.cat_dims, &mut logits, &mut probs);
        Some((logits, probs))
    }

    #[inline]
    pub fn eval_ilip_encoded(&self, cat: &[u8; N_CAT], num: &[f32; N_NUM], skill: &[f32; N_SKILL]) -> Option<([f32; N_ACT], [f32; N_ACT])> {
        let sm = self.ilip.as_ref()?;
        let mut logits = [0.0f32; N_ACT];
        let mut probs = [0.0f32; N_ACT];
        sm.forward_encoded(cat, num, skill, &self.cat_vocabs, &self.cat_dims, &mut logits, &mut probs);
        Some((logits, probs))
    }

    pub fn has_maia(&self) -> bool {
        self.maia_skill.is_some()
    }
}

/// `melee behavior-check --model PATH --golden PATH`: verify exact golden parity and benchmark latency.
pub fn cli_check(args: &[String]) -> std::process::ExitCode {
    use crate::json_lite::{parse_json, J};
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let model_path = get("--model").map(PathBuf::from).unwrap_or_else(default_behavior_model_path);
    let golden_path = match get("--golden") {
        Some(p) => PathBuf::from(p),
        None => {
            eprintln!("usage: melee behavior-check [--model behavior.bin] --golden behavior_golden.json");
            return std::process::ExitCode::from(2);
        }
    };

    let t_load = Instant::now();
    let model = match BehaviorModel::load_from_file(&model_path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("behavior-check: failed to load {}: {e}", model_path.display());
            return std::process::ExitCode::FAILURE;
        }
    };
    let load_ms = t_load.elapsed().as_secs_f64() * 1e3;

    let txt = match std::fs::read_to_string(&golden_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("behavior-check: failed to read {}: {e}", golden_path.display());
            return std::process::ExitCode::FAILURE;
        }
    };
    let root = match parse_json(&txt) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("behavior-check: JSON parse error: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let frames = root.arr("frames");
    if frames.is_empty() {
        eprintln!("behavior-check: no frames in golden JSON");
        return std::process::ExitCode::FAILURE;
    }

    let parse_fighter = |obj: &J| -> FighterInput {
        FighterInput {
            char_id: obj.num("char").unwrap_or(0.0) as i32,
            action: obj.num("action").unwrap_or(0.0) as i32,
            x: obj.num("x").unwrap_or(0.0) as f32,
            y: obj.num("y").unwrap_or(0.0) as f32,
            facing: obj.num("facing").unwrap_or(1.0) as f32,
            airborne: obj.num("airborne").unwrap_or(0.0) as i32,
            stocks: obj.num("stocks").unwrap_or(0.0) as i32,
            percent: obj.num("percent").unwrap_or(0.0) as f32,
            shield: obj.num("shield").unwrap_or(0.0) as f32,
            hitstun: obj.num("hitstun").unwrap_or(0.0) as f32,
            hitlag: obj.num("hitlag").unwrap_or(0.0) as f32,
            svx: obj.num("svx").unwrap_or(0.0) as f32,
            svy: obj.num("svy").unwrap_or(0.0) as f32,
            atkx: obj.num("atkx").unwrap_or(0.0) as f32,
            atky: obj.num("atky").unwrap_or(0.0) as f32,
            grx: obj.num("grx").unwrap_or(0.0) as f32,
            sframe: obj.num("sframe").unwrap_or(0.0) as f32,
            jumps: obj.num("jumps").unwrap_or(0.0) as i32,
        }
    };

    let mut cat_mismatches = 0usize;
    let mut max_num_diff = 0.0f32;
    let mut max_skill_diff = 0.0f32;

    let keys = ["maia_skill", "maia_skill_1800", "phil", "ilip"];
    let mut max_prob_diff = [0.0f32; 4];
    let mut max_logit_diff = [0.0f32; 4];
    let mut top1_matches = [0usize; 4];
    let mut queries = Vec::with_capacity(frames.len());

    for fr in frames {
        let hist_obj = fr.get("history").expect("history");
        let q = BehaviorQuery {
            frame: fr.num("frame").unwrap_or(0.0) as i32,
            raw_stage: fr.num("raw_stage").unwrap_or(31.0) as i32,
            r_self: fr.num("r_self").unwrap_or(0.0) as f32,
            r_opp: fr.num("r_opp").unwrap_or(0.0) as f32,
            me: parse_fighter(fr.get("self").expect("self")),
            opp: parse_fighter(fr.get("opp").expect("opp")),
            hist: DecisionHistory {
                prev1_dt_frames: hist_obj.num("prev1_dt_frames").unwrap_or(0.0) as i32,
                prev2_dt_frames: hist_obj.num("prev2_dt_frames").unwrap_or(0.0) as i32,
                prev1_act: hist_obj.num("prev1_act").unwrap_or(38.0) as u8,
                prev1_sit: hist_obj.num("prev1_sit").unwrap_or(12.0) as u8,
                prev1_pos: hist_obj.num("prev1_pos").unwrap_or(9.0) as u8,
                prev2_act: hist_obj.num("prev2_act").unwrap_or(38.0) as u8,
                prev2_sit: hist_obj.num("prev2_sit").unwrap_or(12.0) as u8,
            },
        };
        queries.push(q);

        let mut cat = [0u8; N_CAT];
        let mut num = [0.0f32; N_NUM];
        let mut skill = [0.0f32; N_SKILL];
        encode_behavior_features(&q, &model.act_v2_lut, &model.lag_dur_lut, &mut cat, &mut num, &mut skill);

        let enc = fr.get("encoded").expect("encoded");
        let exp_cat = enc.arr("cat");
        let exp_num = enc.arr("num");
        let exp_sk = enc.arr("skill");
        for i in 0..N_CAT {
            if cat[i] != exp_cat[i].as_f64().unwrap_or(0.0) as u8 {
                cat_mismatches += 1;
            }
        }
        for i in 0..N_NUM {
            let d = (num[i] - exp_num[i].as_f64().unwrap_or(0.0) as f32).abs();
            if d > max_num_diff {
                max_num_diff = d;
            }
        }
        for i in 0..N_SKILL {
            let d = (skill[i] - exp_sk[i].as_f64().unwrap_or(0.0) as f32).abs();
            if d > max_skill_diff {
                max_skill_diff = d;
            }
        }

        let mut q1800 = q;
        q1800.r_self = 1800.0;
        q1800.r_opp = 1800.0;

        let outs = [
            model.eval_maia(&q).expect("maia_skill missing"),
            model.eval_maia(&q1800).expect("maia_skill missing"),
            model.eval_phil(&q).expect("phil missing"),
            model.eval_ilip(&q).expect("ilip missing"),
        ];

        let exp = fr.get("expected").expect("expected");
        for (mi, &k) in keys.iter().enumerate() {
            let eo = exp.get(k).expect(k);
            let e_logits = eo.arr("logits");
            let e_probs = eo.arr("probs");
            let e_top1 = eo.num("top1_id").unwrap_or(0.0) as usize;
            let (lg, pr) = outs[mi];

            let mut best_i = 0usize;
            let mut best_p = pr[0];
            for j in 0..N_ACT {
                if pr[j] > best_p {
                    best_p = pr[j];
                    best_i = j;
                }
                let ld = (lg[j] - e_logits[j].as_f64().unwrap_or(0.0) as f32).abs();
                let pd = (pr[j] - e_probs[j].as_f64().unwrap_or(0.0) as f32).abs();
                if ld > max_logit_diff[mi] {
                    max_logit_diff[mi] = ld;
                }
                if pd > max_prob_diff[mi] {
                    max_prob_diff[mi] = pd;
                }
            }
            if best_i == e_top1 {
                top1_matches[mi] += 1;
            }
        }
    }

    let n = frames.len();
    println!(
        "behavior-check: loaded {} in {:.1} ms | {} frames | encoder cat_mismatches={} max_num_diff={:.3e} max_skill_diff={:.3e}",
        model_path.display(),
        load_ms,
        n,
        cat_mismatches,
        max_num_diff,
        max_skill_diff
    );
    let mut failed = cat_mismatches != 0 || max_num_diff > 1e-6 || max_skill_diff > 1e-6;
    for (mi, &k) in keys.iter().enumerate() {
        let ok = max_prob_diff[mi] < 1e-4 && top1_matches[mi] == n;
        if !ok {
            failed = true;
        }
        println!(
            "  {k:<16} top1={}/{} ({:.1}%) max_prob_diff={:.3e} max_logit_diff={:.3e} [{}]",
            top1_matches[mi],
            n,
            100.0 * (top1_matches[mi] as f64) / (n as f64),
            max_prob_diff[mi],
            max_logit_diff[mi],
            if ok { "OK" } else { "FAIL" }
        );
    }

    // Latency benchmark (single-call zero-alloc inference, 1000 iterations after warmup)
    let mut sink = 0.0f32;
    for q in queries.iter().take(50) {
        if let Some((_, pr)) = model.eval_maia(q) {
            sink += pr[0];
        }
    }
    let iters = 1000usize;
    let mut times_maia = Vec::with_capacity(iters);
    for i in 0..iters {
        let q = &queries[i % n];
        let t0 = Instant::now();
        let (_, pr) = model.eval_maia(q).unwrap();
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        times_maia.push(dt);
        sink += pr[0];
    }
    let mut times_3 = Vec::with_capacity(iters);
    for i in 0..iters {
        let q = &queries[i % n];
        let t0 = Instant::now();
        let (_, p1) = model.eval_maia(q).unwrap();
        let (_, p2) = model.eval_phil(q).unwrap();
        let (_, p3) = model.eval_ilip(q).unwrap();
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        times_3.push(dt);
        sink += p1[0] + p2[0] + p3[0];
    }
    times_maia.sort_by(|a, b| a.total_cmp(b));
    times_3.sort_by(|a, b| a.total_cmp(b));
    let mean_m = times_maia.iter().sum::<f64>() / iters as f64;
    let mean_3 = times_3.iter().sum::<f64>() / iters as f64;
    std::hint::black_box(sink);
    println!(
        "  latency (1000 calls): maia_skill mean={:.1} us p50={:.1} us p99={:.1} us | all3 mean={:.1} us p50={:.1} us p99={:.1} us",
        mean_m,
        times_maia[iters / 2],
        times_maia[(iters * 99) / 100],
        mean_3,
        times_3[iters / 2],
        times_3[(iters * 99) / 100]
    );

    if failed {
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}
