//! Experimental live win-probability eval bar HUD (render-only, off by default).
//!
//! Reads the two active fighters' live state once per frame (strictly read-only), builds the exact
//! state features expected by the MLP trained in `E:\Projects\coach`, runs plain-Rust f32 inference
//! (zero per-frame heap allocations, zero new dependencies), and feeds a thin vertical screen-edge
//! bar (`melee_platform::overlay::EvalBarView`) into `Presenter::evalbar`.
//!
//! Enablement & safety:
//! - Off by default. Enable with `MELEE_EVALBAR=1`, `evalbar=1` in `settings.cfg`, `--evalbar`,
//!   or the live toggle in Settings -> OVERLAYS (F1 / launcher Settings window).
//! - **Never active in Ranked** (`--mm-mode ranked`, `MELEE_MM_MODE=ranked`, `MELEE_RANKED=1`).
//! - Harness-owned (never in a static or the game arena), strictly read-only on game state,
//!   never touches RNG, rollback snapshots, GX draw lists, or golden hashes.
//! - Model weights are loaded from a local file (`MELEE_EVALBAR_MODEL`, settings.cfg `evalbar_model`,
//!   or `%APPDATA%\gdmelee\evalbar.bin`); never bundled in the repository.

use std::path::{Path, PathBuf};
use std::time::Instant;

use melee_platform::overlay::EvalBarView;

pub const MAGIC: &[u8; 8] = b"GMEVAL01";
pub const VERSION: u32 = 1;
pub const PB: usize = 17;
pub const NNUM: usize = 2 * PB + 1; // 35
pub const MAX_NEXTRA: usize = 6;
pub const MAX_NIN: usize = NNUM + MAX_NEXTRA; // 41
pub const ACT_VOCAB: usize = 1024;
pub const ACT_DIM: usize = 16;
pub const CH_VOCAB: usize = 39;
pub const CH_DIM: usize = 8;
pub const ST_VOCAB: usize = 8;
pub const ST_DIM: usize = 4;
pub const H1: usize = 512;
pub const H2: usize = 256;
pub const H3: usize = 128;
pub const MAX_IN_DIM: usize = MAX_NIN + 2 * ACT_DIM + 2 * CH_DIM + 3 + ST_DIM; // 96

/// Standard Melee port colours for the bar fill (P1 red, P2 blue, P3 yellow, P4 green).
const PORT_COLORS: [[u8; 4]; 4] = [
    [235, 65, 65, 235],
    [65, 145, 245, 235],
    [240, 200, 50, 235],
    [70, 210, 105, 235],
];

/// Raw Slippi-equivalent per-player state snapshot for one frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlayerRaw {
    pub char_id: i32,
    pub action: i32,
    pub x: f32,
    pub y: f32,
    pub facing: f32,
    pub percent: f32,
    pub shield: f32,
    pub hitstun: f32,
    pub hitlag: f32,
    pub stocks: i32,
    pub airborne: i32,
    pub jumps: i32,
    pub svx: f32,
    pub svy: f32,
    pub atkx: f32,
    pub atky: f32,
    pub grx: f32,
    pub sframe: f32,
    pub combo: i32,
}

/// Raw 1v1 match state snapshot for one frame (P1 = lower port, P2 = higher port).
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameRaw {
    pub frame: i32,
    pub stage: i32,
    pub p1: PlayerRaw,
    pub p2: PlayerRaw,
}

#[inline]
fn clean_f32(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

#[inline]
fn sign_f32(x: f32) -> f32 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

#[inline]
pub fn stage_bucket(ext_stage: i32) -> usize {
    match ext_stage {
        2 => 0,  // Fountain of Dreams
        3 => 1,  // Pokemon Stadium
        8 => 2,  // Yoshi's Story
        28 => 3, // Dream Land
        31 => 4, // Battlefield
        32 => 5, // Final Destination
        _ => 6,
    }
}

/// Encode raw 1v1 state into `(num, cat)` matching `coach/prep.py` + `export_evalbar.py`.
pub fn encode_features(
    f: &FrameRaw,
    nextra: usize,
    neutral_extra: &[f32; MAX_NEXTRA],
    num: &mut [f32; MAX_NIN],
    cat: &mut [usize; 5],
) {
    for (k, p) in [f.p1, f.p2].iter().enumerate() {
        let b = k * PB;
        num[b] = (p.x / 100.0).clamp(-3.0, 3.0);
        num[b + 1] = (p.y / 100.0).clamp(-3.0, 3.0);
        num[b + 2] = sign_f32(p.facing);
        num[b + 3] = (p.percent / 100.0).clamp(0.0, 9.99);
        num[b + 4] = (p.shield / 60.0).clamp(0.0, 1.2);
        num[b + 5] = if p.hitstun.is_finite() && p.hitstun > 0.5 && p.hitstun < 300.0 {
            p.hitstun / 50.0
        } else {
            0.0
        };
        num[b + 6] = if p.hitlag.is_finite() && p.hitlag > 0.0 && p.hitlag < 100.0 {
            p.hitlag / 10.0
        } else {
            0.0
        };
        num[b + 7] = (p.stocks.clamp(0, 4) as f32) / 4.0;
        num[b + 8] = if p.airborne > 0 { 1.0 } else { 0.0 };
        num[b + 9] = (p.jumps.clamp(0, 6) as f32) / 6.0;
        num[b + 10] = (clean_f32(p.svx) / 4.0).clamp(-3.0, 3.0);
        num[b + 11] = (clean_f32(p.svy) / 4.0).clamp(-3.0, 3.0);
        num[b + 12] = (clean_f32(p.atkx) / 4.0).clamp(-3.0, 3.0);
        num[b + 13] = (clean_f32(p.atky) / 4.0).clamp(-3.0, 3.0);
        num[b + 14] = (clean_f32(p.grx) / 4.0).clamp(-3.0, 3.0);
        num[b + 15] = clean_f32(p.sframe).clamp(0.0, 120.0) / 60.0;
        num[b + 16] = (p.combo.clamp(0, 10) as f32) / 10.0;
    }
    num[2 * PB] = (f.frame as f32) / 28800.0;
    for j in 0..nextra.min(MAX_NEXTRA) {
        num[NNUM + j] = neutral_extra[j];
    }
    cat[0] = f.p1.action.clamp(0, (ACT_VOCAB - 1) as i32) as usize;
    cat[1] = f.p2.action.clamp(0, (ACT_VOCAB - 1) as i32) as usize;
    cat[2] = f.p1.char_id.clamp(0, (CH_VOCAB - 1) as i32) as usize;
    cat[3] = f.p2.char_id.clamp(0, (CH_VOCAB - 1) as i32) as usize;
    cat[4] = stage_bucket(f.stage);
}

/// Swap P1 and P2 in `(num, cat)` matching `coach/models.py::mirror`.
pub fn mirror_features(
    num: &[f32; MAX_NIN],
    cat: &[usize; 5],
    nextra: usize,
    m_num: &mut [f32; MAX_NIN],
    m_cat: &mut [usize; 5],
) {
    m_num[..PB].copy_from_slice(&num[PB..2 * PB]);
    m_num[PB..2 * PB].copy_from_slice(&num[..PB]);
    m_num[2 * PB] = num[2 * PB];
    let mut j = 0;
    while j + 1 < nextra {
        m_num[NNUM + j] = num[NNUM + j + 1];
        m_num[NNUM + j + 1] = num[NNUM + j];
        j += 2;
    }
    if j < nextra {
        m_num[NNUM + j] = num[NNUM + j];
    }
    m_cat[0] = cat[1];
    m_cat[1] = cat[0];
    m_cat[2] = cat[3];
    m_cat[3] = cat[2];
    m_cat[4] = cat[4];
}

/// Plain-Rust MLP model loaded from a `GMEVAL01` binary.
pub struct EvalModel {
    pub nextra: usize,
    pub in_dim: usize,
    pub neutral_extra: [f32; MAX_NEXTRA],
    act: Vec<f32>, // [ACT_VOCAB * ACT_DIM]
    ch: Vec<f32>,  // [CH_VOCAB * CH_DIM]
    st: Vec<f32>,  // [ST_VOCAB * ST_DIM]
    w0: Vec<f32>,  // [H1 * in_dim]
    b0: Vec<f32>,  // [H1]
    w1: Vec<f32>,  // [H2 * H1]
    b1: Vec<f32>,  // [H2]
    w2: Vec<f32>,  // [H3 * H2]
    b2: Vec<f32>,  // [H3]
    w3: Vec<f32>,  // [H3]
    b3: f32,
}

impl EvalModel {
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_bytes(&bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let read_u32 = |pos: &mut usize| -> Result<u32, String> {
            let s = bytes.get(*pos..*pos + 4).ok_or("unexpected EOF in header")?;
            *pos += 4;
            Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        };
        let read_f32s = |pos: &mut usize, n: usize| -> Result<Vec<f32>, String> {
            let nb = n.checked_mul(4).ok_or("size overflow")?;
            let s = bytes.get(*pos..*pos + nb).ok_or("unexpected EOF in tensor payload")?;
            *pos += nb;
            let mut out = Vec::with_capacity(n);
            for c in s.chunks_exact(4) {
                out.push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
            }
            Ok(out)
        };

        if bytes.get(0..8) != Some(MAGIC.as_slice()) {
            return Err("bad magic (expected GMEVAL01)".into());
        }
        let mut pos = 8usize;
        let version = read_u32(&mut pos)?;
        let pb = read_u32(&mut pos)? as usize;
        let nnum = read_u32(&mut pos)? as usize;
        let nextra = read_u32(&mut pos)? as usize;
        let act_vocab = read_u32(&mut pos)? as usize;
        let act_dim = read_u32(&mut pos)? as usize;
        let ch_vocab = read_u32(&mut pos)? as usize;
        let ch_dim = read_u32(&mut pos)? as usize;
        let st_vocab = read_u32(&mut pos)? as usize;
        let st_dim = read_u32(&mut pos)? as usize;
        let h1 = read_u32(&mut pos)? as usize;
        let h2 = read_u32(&mut pos)? as usize;
        let h3 = read_u32(&mut pos)? as usize;
        let in_dim = read_u32(&mut pos)? as usize;

        if version != VERSION {
            return Err(format!("unsupported version {version}"));
        }
        if pb != PB || nnum != NNUM || nextra > MAX_NEXTRA {
            return Err(format!("unsupported feature shape pb={pb} nnum={nnum} nextra={nextra}"));
        }
        let expected_in = nnum + nextra + 2 * ACT_DIM + 2 * CH_DIM + 3 + ST_DIM;
        if act_vocab != ACT_VOCAB
            || act_dim != ACT_DIM
            || ch_vocab != CH_VOCAB
            || ch_dim != CH_DIM
            || st_vocab != ST_VOCAB
            || st_dim != ST_DIM
            || h1 != H1
            || h2 != H2
            || h3 != H3
            || in_dim != expected_in
        {
            return Err(format!("unexpected MLP dimensions in_dim={in_dim} (expected {expected_in})"));
        }

        let mut neutral_extra = [0.0f32; MAX_NEXTRA];
        if nextra > 0 {
            let v = read_f32s(&mut pos, nextra)?;
            neutral_extra[..nextra].copy_from_slice(&v);
        }

        let meta_len = read_u32(&mut pos)? as usize;
        if pos.checked_add(meta_len).is_none_or(|e| e > bytes.len()) {
            return Err("unexpected EOF in metadata JSON".into());
        }
        pos += meta_len;

        let act = read_f32s(&mut pos, ACT_VOCAB * ACT_DIM)?;
        let ch = read_f32s(&mut pos, CH_VOCAB * CH_DIM)?;
        let st = read_f32s(&mut pos, ST_VOCAB * ST_DIM)?;
        let w0 = read_f32s(&mut pos, H1 * in_dim)?;
        let b0 = read_f32s(&mut pos, H1)?;
        let w1 = read_f32s(&mut pos, H2 * H1)?;
        let b1 = read_f32s(&mut pos, H2)?;
        let w2 = read_f32s(&mut pos, H3 * H2)?;
        let b2 = read_f32s(&mut pos, H3)?;
        let w3 = read_f32s(&mut pos, H3)?;
        let b3_v = read_f32s(&mut pos, 1)?;
        if pos != bytes.len() {
            return Err(format!("trailing bytes in model file: {} unused", bytes.len() - pos));
        }

        Ok(Self { nextra, in_dim, neutral_extra, act, ch, st, w0, b0, w1, b1, w2, b2, w3, b3: b3_v[0] })
    }

    #[inline]
    fn forward_logit(&self, num: &[f32; MAX_NIN], cat: &[usize; 5]) -> f32 {
        let nin = NNUM + self.nextra;
        let mut x = [0.0f32; MAX_IN_DIM];
        let mut p = 0;
        x[p..p + nin].copy_from_slice(&num[..nin]);
        p += nin;
        let a1 = cat[0] * ACT_DIM;
        x[p..p + ACT_DIM].copy_from_slice(&self.act[a1..a1 + ACT_DIM]);
        p += ACT_DIM;
        let a2 = cat[1] * ACT_DIM;
        x[p..p + ACT_DIM].copy_from_slice(&self.act[a2..a2 + ACT_DIM]);
        p += ACT_DIM;
        let c1 = cat[2] * CH_DIM;
        x[p..p + CH_DIM].copy_from_slice(&self.ch[c1..c1 + CH_DIM]);
        p += CH_DIM;
        let c2 = cat[3] * CH_DIM;
        x[p..p + CH_DIM].copy_from_slice(&self.ch[c2..c2 + CH_DIM]);
        p += CH_DIM;
        // diffs(num): stock diff, percent diff / 100, time
        x[p] = (num[7] - num[PB + 7]) * 4.0;
        x[p + 1] = num[3] - num[PB + 3];
        x[p + 2] = num[2 * PB];
        p += 3;
        let s0 = cat[4] * ST_DIM;
        x[p..p + ST_DIM].copy_from_slice(&self.st[s0..s0 + ST_DIM]);

        let xs = &x[..self.in_dim];

        let mut h1 = [0.0f32; H1];
        for (i, out) in h1.iter_mut().enumerate() {
            let row = &self.w0[i * self.in_dim..(i + 1) * self.in_dim];
            let mut acc = self.b0[i];
            for (&w, &v) in row.iter().zip(xs.iter()) {
                acc += w * v;
            }
            *out = if acc > 0.0 { acc } else { 0.0 };
        }

        let mut h2 = [0.0f32; H2];
        for (i, out) in h2.iter_mut().enumerate() {
            let row = &self.w1[i * H1..(i + 1) * H1];
            let mut acc = self.b1[i];
            for (&w, &v) in row.iter().zip(h1.iter()) {
                acc += w * v;
            }
            *out = if acc > 0.0 { acc } else { 0.0 };
        }

        let mut h3 = [0.0f32; H3];
        for (i, out) in h3.iter_mut().enumerate() {
            let row = &self.w2[i * H2..(i + 1) * H2];
            let mut acc = self.b2[i];
            for (&w, &v) in row.iter().zip(h2.iter()) {
                acc += w * v;
            }
            *out = if acc > 0.0 { acc } else { 0.0 };
        }

        let mut logit = self.b3;
        for (&w, &v) in self.w3.iter().zip(h3.iter()) {
            logit += w * v;
        }
        logit
    }

    #[inline]
    fn sigmoid(z: f32) -> f32 {
        1.0 / (1.0 + (-z).exp())
    }

    /// Raw (un-symmetrised) P1 win probability.
    #[inline]
    pub fn predict_raw(&self, num: &[f32; MAX_NIN], cat: &[usize; 5]) -> f32 {
        Self::sigmoid(self.forward_logit(num, cat))
    }

    /// Encode one raw frame and return `(p_raw, p_sym)`.
    #[inline]
    pub fn eval_frame(&self, f: &FrameRaw) -> (f32, f32) {
        let mut num = [0.0f32; MAX_NIN];
        let mut cat = [0usize; 5];
        encode_features(f, self.nextra, &self.neutral_extra, &mut num, &mut cat);
        let p_raw = self.predict_raw(&num, &cat);
        let mut m_num = [0.0f32; MAX_NIN];
        let mut m_cat = [0usize; 5];
        mirror_features(&num, &cat, self.nextra, &mut m_num, &mut m_cat);
        let p_sym = 0.5 * (p_raw + (1.0 - self.predict_raw(&m_num, &m_cat)));
        (p_raw, p_sym)
    }
}

/// Default local model path (`%APPDATA%\gdmelee\evalbar.bin` on Windows, `~/.config/gdmelee/evalbar.bin` on Unix).
pub fn default_model_path() -> PathBuf {
    if let Ok(p) = std::env::var("MELEE_EVALBAR_MODEL") {
        let t = p.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    if let Some(p) = crate::cfg::text("evalbar_model") {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    if let Ok(app) = std::env::var("APPDATA") {
        if !app.is_empty() {
            return PathBuf::from(app).join("gdmelee").join("evalbar.bin");
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("gdmelee").join("evalbar.bin");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home).join(".config").join("gdmelee").join("evalbar.bin");
            }
        }
    }
    PathBuf::from("evalbar.bin")
}

/// True if this launch is a Ranked match (eval bar is strictly forbidden in ranked).
pub fn is_ranked(args: &[String]) -> bool {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--mm-mode" && it.next().is_some_and(|v| v.eq_ignore_ascii_case("ranked")) {
            return true;
        }
        if a.eq_ignore_ascii_case("--mm-mode=ranked") || a.eq_ignore_ascii_case("--ranked") {
            return true;
        }
    }
    if std::env::var("MELEE_MM_MODE").is_ok_and(|v| v.trim().eq_ignore_ascii_case("ranked")) {
        return true;
    }
    if std::env::var("MELEE_RANKED").is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on" | "yes")) {
        return true;
    }
    false
}

/// Strictly read-only snapshot of live 1v1 engine state (returns `None` for teams or != 2 fighters).
fn capture_live_frame() -> Option<(FrameRaw, u8, u8)> {
    // SAFETY: read-only access to the engine's VS scene controller and active fighter entities.
    unsafe {
        let ctrl = &*core::ptr::addr_of!(melee_runtime::tu::gmvs_state::controller);
        if ctrl.start.is_teams != 0 {
            return None;
        }
        let stage = ctrl.start.stkind as i32;
        let frame = (ctrl.state.frame_count as i32 - 123).max(0);

        let mut active: [(u8, PlayerRaw); 2] = [(0, PlayerRaw::default()); 2];
        let mut count = 0usize;
        for port in 0..4i32 {
            let g = melee_fighter::player::get_entity(port);
            if g.is_null() || (*g).user_data.is_null() {
                continue;
            }
            if count >= 2 {
                return None; // > 2 fighters: singles 1v1 only
            }
            let fp = &*((*g).user_data as *const melee_types::Fighter);
            let hitstun = *(&fp.mv as *const _ as *const f32);
            let jumps = (fp.co_attrs.max_jumps - fp.x1968_jumpsUsed as i32).max(0);
            let pr = PlayerRaw {
                char_id: fp.kind as i32,
                action: fp.motion_id as i32,
                x: fp.cur_pos.x,
                y: fp.cur_pos.y,
                facing: fp.facing_dir,
                percent: fp.dmg.x1830_percent,
                shield: fp.shield_health,
                hitstun,
                hitlag: fp.dmg.x195c_hitlag_frames,
                stocks: melee_fighter::stale::stocks(port),
                airborne: (fp.ground_or_air != melee_types::GA_Ground) as i32,
                jumps,
                svx: fp.self_vel.x,
                svy: fp.self_vel.y,
                atkx: fp.x8c_kb_vel.x,
                atky: fp.x8c_kb_vel.y,
                grx: fp.gr_vel,
                sframe: fp.cur_anim_frame,
                combo: fp.x2090 as i32,
            };
            active[count] = (port as u8, pr);
            count += 1;
        }
        if count != 2 {
            return None;
        }
        Some((FrameRaw { frame, stage, p1: active[0].1, p2: active[1].1 }, active[0].0, active[1].0))
    }
}

/// Harness-owned live eval bar controller (never in a static or rollback snapshot).
pub struct EvalBar {
    enabled: bool,
    ranked: bool,
    model: Option<EvalModel>,
    load_tried: bool,
    view: Option<EvalBarView>,
    log_events: bool,
    prev_stocks: Option<(i32, i32)>,
    prev_prob: Option<f32>,
    frames: u64,
    total_ns: u64,
    max_ns: u64,
    samples_us: Vec<u32>,
}

impl EvalBar {
    pub fn from_args(args: &[String]) -> Self {
        let ranked = is_ranked(args);
        let want = args.iter().any(|a| a == "--evalbar") || crate::cfg::flag("evalbar", false);
        Self::new(want, ranked)
    }

    pub fn new(want_enabled: bool, ranked: bool) -> Self {
        let enabled = want_enabled && !ranked;
        if want_enabled && ranked {
            eprintln!("evalbar: disabled (never allowed in ranked)");
        }
        let log_events = std::env::var("MELEE_EVALBAR_LOG").is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on" | "yes"));
        let mut eb = Self {
            enabled,
            ranked,
            model: None,
            load_tried: false,
            view: None,
            log_events,
            prev_stocks: None,
            prev_prob: None,
            frames: 0,
            total_ns: 0,
            max_ns: 0,
            samples_us: Vec::new(),
        };
        if eb.enabled {
            eb.ensure_loaded();
        }
        eb
    }

    /// Live toggle from the in-game settings overlay (refused in ranked).
    pub fn set_enabled(&mut self, on: bool) {
        if self.ranked {
            self.enabled = false;
            self.view = None;
            return;
        }
        self.enabled = on;
        if on {
            self.ensure_loaded();
        } else {
            self.view = None;
            self.prev_stocks = None;
            self.prev_prob = None;
        }
    }

    fn ensure_loaded(&mut self) {
        if self.load_tried {
            return;
        }
        self.load_tried = true;
        let path = default_model_path();
        match EvalModel::load(&path) {
            Ok(m) => {
                eprintln!("evalbar: loaded {} (in_dim={}, nextra={})", path.display(), m.in_dim, m.nextra);
                self.model = Some(m);
            }
            Err(e) => {
                eprintln!("evalbar: model unavailable ({e}); bar stays off");
            }
        }
    }

    /// Observe the current frame after an engine tick (strictly read-only; no-op when off/ranked/menus).
    pub fn observe(&mut self, in_match: bool) {
        if !self.enabled || self.ranked || !in_match {
            self.view = None;
            if !in_match {
                self.prev_stocks = None;
                self.prev_prob = None;
            }
            return;
        }
        self.ensure_loaded();
        let Some(model) = self.model.as_ref() else {
            self.view = None;
            return;
        };
        let Some((fr, p1_port, p2_port)) = capture_live_frame() else {
            self.view = None;
            return;
        };

        let t0 = Instant::now();
        let (_, p1_prob) = model.eval_frame(&fr);
        let elapsed_ns = t0.elapsed().as_nanos().min(u64::MAX as u128) as u64;

        self.frames += 1;
        self.total_ns = self.total_ns.saturating_add(elapsed_ns);
        if elapsed_ns > self.max_ns {
            self.max_ns = elapsed_ns;
        }
        if self.samples_us.len() < 32_768 {
            self.samples_us.push((elapsed_ns / 1000).min(u32::MAX as u64) as u32);
        }

        if self.log_events {
            let cur_s = (fr.p1.stocks, fr.p2.stocks);
            if let Some((ps1, ps2)) = self.prev_stocks {
                if cur_s.0 < ps1 || cur_s.1 < ps2 {
                    let who = if cur_s.0 < ps1 && cur_s.1 < ps2 {
                        "BOTH"
                    } else if cur_s.0 < ps1 {
                        "P1"
                    } else {
                        "P2"
                    };
                    let prev_p = self.prev_prob.unwrap_or(0.5);
                    eprintln!(
                        "evalbar: stock loss ({who}) frame={} P1(s={}, {:.0}%) vs P2(s={}, {:.0}%) -> p1={:.1}% (prev {:.1}%, {:.1} us)",
                        fr.frame,
                        cur_s.0,
                        fr.p1.percent,
                        cur_s.1,
                        fr.p2.percent,
                        p1_prob * 100.0,
                        prev_p * 100.0,
                        elapsed_ns as f64 / 1e3,
                    );
                }
            } else {
                eprintln!(
                    "evalbar: match start frame={} stage={} P1(port={}, ch={}, s={}) vs P2(port={}, ch={}, s={}) -> p1={:.1}%",
                    fr.frame,
                    fr.stage,
                    p1_port + 1,
                    fr.p1.char_id,
                    fr.p1.stocks,
                    p2_port + 1,
                    fr.p2.char_id,
                    fr.p2.stocks,
                    p1_prob * 100.0,
                );
            }
            self.prev_stocks = Some(cur_s);
            self.prev_prob = Some(p1_prob);
        }

        self.view = Some(EvalBarView {
            p1_prob,
            p1_color: PORT_COLORS[(p1_port as usize).min(3)],
            p2_color: PORT_COLORS[(p2_port as usize).min(3)],
            show_pct: true,
        });
    }

    pub fn view(&self) -> Option<EvalBarView> {
        if self.enabled && !self.ranked { self.view } else { None }
    }
}

impl Drop for EvalBar {
    fn drop(&mut self) {
        if self.frames > 0 {
            let mean_us = (self.total_ns as f64 / self.frames as f64) / 1e3;
            let max_us = self.max_ns as f64 / 1e3;
            let mut s = std::mem::take(&mut self.samples_us);
            s.sort_unstable();
            let p99_us = if s.is_empty() { 0 } else { s[(s.len() * 99 / 100).min(s.len() - 1)] };
            eprintln!("evalbar: {} frames evaluated, mean {:.1} us, p99 {} us, max {:.1} us", self.frames, mean_us, p99_us, max_us);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_synthetic_model_bytes(nextra: usize) -> Vec<u8> {
        let in_dim = NNUM + nextra + 2 * ACT_DIM + 2 * CH_DIM + 3 + ST_DIM;
        let mut buf = Vec::new();
        buf.extend_from_slice(MAGIC);
        for v in [
            VERSION,
            PB as u32,
            NNUM as u32,
            nextra as u32,
            ACT_VOCAB as u32,
            ACT_DIM as u32,
            CH_VOCAB as u32,
            CH_DIM as u32,
            ST_VOCAB as u32,
            ST_DIM as u32,
            H1 as u32,
            H2 as u32,
            H3 as u32,
            in_dim as u32,
        ] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        let neutral = [0.0f32, 0.0, 1.0, 1.0, 0.0, 0.0];
        for &v in &neutral[..nextra] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        let meta = b"{}";
        buf.extend_from_slice(&(meta.len() as u32).to_le_bytes());
        buf.extend_from_slice(meta);

        // Deterministic tiny weights so every layer activates cleanly without saturation
        let push_f = |b: &mut Vec<u8>, n: usize, f: &dyn Fn(usize) -> f32| {
            for i in 0..n {
                b.extend_from_slice(&f(i).to_le_bytes());
            }
        };
        push_f(&mut buf, ACT_VOCAB * ACT_DIM, &|i| ((i % 13) as f32 - 6.0) * 0.01);
        push_f(&mut buf, CH_VOCAB * CH_DIM, &|i| ((i % 7) as f32 - 3.0) * 0.02);
        push_f(&mut buf, ST_VOCAB * ST_DIM, &|i| ((i % 5) as f32 - 2.0) * 0.02);
        push_f(&mut buf, H1 * in_dim, &|i| ((i % 17) as f32 - 8.0) * 0.005);
        push_f(&mut buf, H1, &|i| (i % 3) as f32 * 0.01);
        push_f(&mut buf, H2 * H1, &|i| ((i % 11) as f32 - 5.0) * 0.004);
        push_f(&mut buf, H2, &|_| 0.01);
        push_f(&mut buf, H3 * H2, &|i| ((i % 9) as f32 - 4.0) * 0.004);
        push_f(&mut buf, H3, &|_| 0.01);
        push_f(&mut buf, H3, &|i| if i % 2 == 0 { 0.05 } else { -0.04 });
        push_f(&mut buf, 1, &|_| 0.02);
        buf
    }

    #[test]
    fn synthetic_binary_roundtrip_and_mirror_symmetry() {
        for nextra in [0usize, 6usize] {
            let bytes = build_synthetic_model_bytes(nextra);
            let m = EvalModel::from_bytes(&bytes).expect("parse synthetic GMEVAL01");
            assert_eq!(m.nextra, nextra);

            let f = FrameRaw {
                frame: 3600,
                stage: 31,
                p1: PlayerRaw {
                    char_id: 2,
                    action: 14,
                    x: -42.5,
                    y: 10.0,
                    facing: 1.0,
                    percent: 55.0,
                    shield: 60.0,
                    hitstun: 0.0,
                    hitlag: 0.0,
                    stocks: 4,
                    airborne: 0,
                    jumps: 2,
                    svx: 1.2,
                    svy: 0.0,
                    atkx: 0.0,
                    atky: 0.0,
                    grx: 1.5,
                    sframe: 12.0,
                    combo: 0,
                },
                p2: PlayerRaw {
                    char_id: 20,
                    action: 75,
                    x: 80.0,
                    y: 45.0,
                    facing: -1.0,
                    percent: 112.0,
                    shield: 48.0,
                    hitstun: 24.0,
                    hitlag: 4.0,
                    stocks: 3,
                    airborne: 1,
                    jumps: 1,
                    svx: -0.5,
                    svy: -1.1,
                    atkx: 2.8,
                    atky: 1.9,
                    grx: 0.0,
                    sframe: 5.0,
                    combo: 3,
                },
            };
            let swapped = FrameRaw { frame: f.frame, stage: f.stage, p1: f.p2, p2: f.p1 };
            let (_, p1) = m.eval_frame(&f);
            let (_, p2) = m.eval_frame(&swapped);
            assert!((p1 + p2 - 1.0).abs() < 1e-6, "mirror symmetry failed: p1={p1} p2={p2}");
        }
    }

    #[test]
    fn ranked_guard_disables_evalbar() {
        let mut eb = EvalBar::new(true, true);
        assert!(eb.view().is_none());
        eb.set_enabled(true);
        assert!(eb.view().is_none());
        assert!(is_ranked(&["play".into(), "--mm-mode".into(), "ranked".into()]));
        assert!(!is_ranked(&["play".into(), "--mm-mode".into(), "unranked".into()]));
    }

    // Minimal self-contained JSON value parser for the local golden test vector.
    #[derive(Debug)]
    enum JVal {
        Num(f64),
        Arr(Vec<JVal>),
        Obj(Vec<(String, JVal)>),
        Other,
    }
    impl JVal {
        fn num(&self) -> f64 {
            match self {
                JVal::Num(x) => *x,
                _ => panic!("expected number"),
            }
        }
        fn arr(&self) -> &[JVal] {
            match self {
                JVal::Arr(v) => v,
                _ => panic!("expected array"),
            }
        }
        fn get(&self, key: &str) -> &JVal {
            match self {
                JVal::Obj(m) => &m.iter().find(|(k, _)| k == key).unwrap_or_else(|| panic!("missing key {key}")).1,
                _ => panic!("expected object"),
            }
        }
    }
    fn parse_json(src: &str) -> JVal {
        struct P<'a> {
            b: &'a [u8],
            i: usize,
        }
        impl<'a> P<'a> {
            fn ws(&mut self) {
                while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
                    self.i += 1;
                }
            }
            fn str(&mut self) -> String {
                assert_eq!(self.b[self.i], b'"');
                self.i += 1;
                let mut s = String::new();
                while self.b[self.i] != b'"' {
                    if self.b[self.i] == b'\\' {
                        self.i += 1;
                    }
                    s.push(self.b[self.i] as char);
                    self.i += 1;
                }
                self.i += 1;
                s
            }
            fn val(&mut self) -> JVal {
                self.ws();
                match self.b[self.i] {
                    b'{' => {
                        self.i += 1;
                        let mut m = Vec::new();
                        loop {
                            self.ws();
                            if self.b[self.i] == b'}' {
                                self.i += 1;
                                return JVal::Obj(m);
                            }
                            let k = self.str();
                            self.ws();
                            assert_eq!(self.b[self.i], b':');
                            self.i += 1;
                            let v = self.val();
                            m.push((k, v));
                            self.ws();
                            if self.b[self.i] == b',' {
                                self.i += 1;
                            }
                        }
                    }
                    b'[' => {
                        self.i += 1;
                        let mut a = Vec::new();
                        loop {
                            self.ws();
                            if self.b[self.i] == b']' {
                                self.i += 1;
                                return JVal::Arr(a);
                            }
                            a.push(self.val());
                            self.ws();
                            if self.b[self.i] == b',' {
                                self.i += 1;
                            }
                        }
                    }
                    b'"' => {
                        let _ = self.str();
                        JVal::Other
                    }
                    b'-' | b'0'..=b'9' => {
                        let start = self.i;
                        while self.i < self.b.len()
                            && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                        {
                            self.i += 1;
                        }
                        let s = std::str::from_utf8(&self.b[start..self.i]).unwrap();
                        JVal::Num(s.parse::<f64>().unwrap())
                    }
                    _ => {
                        while self.i < self.b.len() && self.b[self.i].is_ascii_alphabetic() {
                            self.i += 1;
                        }
                        JVal::Other
                    }
                }
            }
        }
        P { b: src.as_bytes(), i: 0 }.val()
    }

    fn parse_player(o: &JVal) -> PlayerRaw {
        PlayerRaw {
            char_id: o.get("char").num() as i32,
            action: o.get("action").num() as i32,
            x: o.get("x").num() as f32,
            y: o.get("y").num() as f32,
            facing: o.get("facing").num() as f32,
            percent: o.get("percent").num() as f32,
            shield: o.get("shield").num() as f32,
            hitstun: o.get("hitstun").num() as f32,
            hitlag: o.get("hitlag").num() as f32,
            stocks: o.get("stocks").num() as i32,
            airborne: o.get("airborne").num() as i32,
            jumps: o.get("jumps").num() as i32,
            svx: o.get("svx").num() as f32,
            svy: o.get("svy").num() as f32,
            atkx: o.get("atkx").num() as f32,
            atky: o.get("atky").num() as f32,
            grx: o.get("grx").num() as f32,
            sframe: o.get("sframe").num() as f32,
            combo: o.get("combo").num() as i32,
        }
    }

    #[test]
    fn golden_200_frames_matches_pytorch() {
        let model_path = default_model_path();
        let golden_path = std::env::var("MELEE_EVALBAR_GOLDEN")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| model_path.with_file_name("evalbar_golden.json"));

        if !model_path.is_file() || !golden_path.is_file() {
            eprintln!(
                "evalbar golden test skipped (local weights/golden not installed at {} / {})",
                model_path.display(),
                golden_path.display()
            );
            return;
        }

        let model = EvalModel::load(&model_path).expect("load evalbar.bin");
        let text = std::fs::read_to_string(&golden_path).expect("read evalbar_golden.json");
        let root = parse_json(&text);
        let frames = root.get("frames").arr();
        assert_eq!(frames.len(), 200, "expected 200 golden frames");

        let mut max_feat_err = 0.0f32;
        let mut max_raw_err = 0.0f32;
        let mut max_sym_err = 0.0f32;
        let t0 = Instant::now();
        for fr in frames {
            let raw = FrameRaw {
                frame: fr.get("frame").num() as i32,
                stage: fr.get("stage").num() as i32,
                p1: parse_player(fr.get("p1")),
                p2: parse_player(fr.get("p2")),
            };
            let mut num = [0.0f32; MAX_NIN];
            let mut cat = [0usize; 5];
            encode_features(&raw, model.nextra, &model.neutral_extra, &mut num, &mut cat);

            let exp_num = fr.get("num").arr();
            let exp_cat = fr.get("cat").arr();
            for j in 0..(NNUM + model.nextra) {
                let d = (num[j] - exp_num[j].num() as f32).abs();
                if d > max_feat_err {
                    max_feat_err = d;
                }
            }
            for j in 0..5 {
                assert_eq!(cat[j], exp_cat[j].num() as usize, "cat[{j}] mismatch at frame {}", raw.frame);
            }

            let (p_raw, p_sym) = model.eval_frame(&raw);
            let er = (p_raw - fr.get("p_raw").num() as f32).abs();
            let es = (p_sym - fr.get("p_sym").num() as f32).abs();
            if er > max_raw_err {
                max_raw_err = er;
            }
            if es > max_sym_err {
                max_sym_err = es;
            }
        }
        let elapsed_us = t0.elapsed().as_secs_f64() * 1e6;
        let us_per_frame = elapsed_us / frames.len() as f64;
        eprintln!(
            "evalbar golden (200 frames): max_feat_err={max_feat_err:.2e} max_raw_err={max_raw_err:.2e} max_sym_err={max_sym_err:.2e} mean={us_per_frame:.1} us/frame"
        );
        assert!(max_feat_err < 1e-5, "feature encoding error too large: {max_feat_err}");
        assert!(max_raw_err < 1e-4, "raw prob error >= 1e-4: {max_raw_err}");
        assert!(max_sym_err < 1e-4, "sym prob error >= 1e-4: {max_sym_err}");
    }
}
