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

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use melee_platform::overlay::EvalBarView;
use ring::digest::{digest, SHA256};
use ring::rand::{SecureRandom, SystemRandom};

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

    /// Encode one raw frame with explicit extra features and return `(p_raw, p_sym)`.
    #[inline]
    pub fn eval_frame_with_extra(&self, f: &FrameRaw, extra: &[f32; MAX_NEXTRA]) -> (f32, f32) {
        let mut num = [0.0f32; MAX_NIN];
        let mut cat = [0usize; 5];
        encode_features(f, self.nextra, extra, &mut num, &mut cat);
        let p_raw = self.predict_raw(&num, &cat);
        let mut m_num = [0.0f32; MAX_NIN];
        let mut m_cat = [0usize; 5];
        mirror_features(&num, &cat, self.nextra, &mut m_num, &mut m_cat);
        let p_sym = 0.5 * (p_raw + (1.0 - self.predict_raw(&m_num, &m_cat)));
        (p_raw, p_sym)
    }

    /// Encode one raw frame using the model's neutral extra features and return `(p_raw, p_sym)`.
    #[inline]
    pub fn eval_frame(&self, f: &FrameRaw) -> (f32, f32) {
        self.eval_frame_with_extra(f, &self.neutral_extra)
    }
}

pub const GLICKO_R0: f64 = 1500.0;
pub const GLICKO_RD0: f64 = 350.0;
pub const GLICKO_RD_MIN: f64 = 35.0;
pub const GLICKO_C_DAY: f64 = 6.0;
pub const GLICKO_Q: f64 = std::f64::consts::LN_10 / 400.0;
pub const GLICKO_Q2: f64 = GLICKO_Q * GLICKO_Q;
pub const GLICKO_G_SCALE: f64 = 3.0 * GLICKO_Q2 / (std::f64::consts::PI * std::f64::consts::PI);

/// Per-player causal Glicko-1 rating state stored in `evalbar_ratings.json`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerRating {
    pub r: f64,
    pub rd: f64,
    pub n: u32,
    pub last_day: i64,
}

impl Default for PlayerRating {
    fn default() -> Self {
        Self { r: GLICKO_R0, rd: GLICKO_RD0, n: 0, last_day: 0 }
    }
}

/// Proleptic Gregorian UTC ordinal day matching Python `datetime.date.toordinal()` (`1970-01-01` = `719163`).
pub fn utc_day_ordinal_now() -> i64 {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    719_163 + (secs / 86_400) as i64
}

#[inline]
fn glicko_g(rd: f64) -> f64 {
    1.0 / (1.0 + GLICKO_G_SCALE * rd * rd).sqrt()
}

/// Decay rating deviation toward `GLICKO_RD0` across inactive days, matching `coach/skill_elo_full.py`.
pub fn glicko_decay_rd(pr: PlayerRating, day: i64) -> PlayerRating {
    if pr.last_day > 0 && day > pr.last_day {
        let dt = (day - pr.last_day) as f64;
        let rd = GLICKO_RD0.min(pr.rd.hypot(GLICKO_C_DAY * dt.sqrt()));
        PlayerRating { rd, ..pr }
    } else {
        pr
    }
}

/// Apply one two-player Glicko-1 update (`y_a = 1.0` if `a` won, `0.0` if `b` won).
pub fn glicko_update(a: PlayerRating, b: PlayerRating, y_a: f64, day: i64) -> (PlayerRating, PlayerRating) {
    let a = glicko_decay_rd(a, day);
    let b = glicko_decay_rd(b, day);

    let gb = glicko_g(b.rd);
    let ea = 1.0 / (1.0 + 10.0f64.powf(-gb * (a.r - b.r) / 400.0));
    let inv_va = 1.0 / (a.rd * a.rd) + GLICKO_Q2 * gb * gb * ea * (1.0 - ea);
    let new_ra = a.r + (GLICKO_Q / inv_va) * gb * (y_a - ea);
    let new_rda = GLICKO_RD_MIN.max((1.0 / inv_va).sqrt());

    let ga = glicko_g(a.rd);
    let eb = 1.0 / (1.0 + 10.0f64.powf(-ga * (b.r - a.r) / 400.0));
    let inv_vb = 1.0 / (b.rd * b.rd) + GLICKO_Q2 * ga * ga * eb * (1.0 - eb);
    let new_rb = b.r + (GLICKO_Q / inv_vb) * ga * ((1.0 - y_a) - eb);
    let new_rdb = GLICKO_RD_MIN.max((1.0 / inv_vb).sqrt());

    (
        PlayerRating { r: new_ra, rd: new_rda, n: a.n.saturating_add(1), last_day: day },
        PlayerRating { r: new_rb, rd: new_rdb, n: b.n.saturating_add(1), last_day: day },
    )
}

/// Encode pre-game Glicko-1 features `[r1, r2, rd1, rd2, n1, n2]` matching `coach/prep.encode_extra`.
pub fn encode_glicko_extra(p1: PlayerRating, p2: PlayerRating) -> [f32; MAX_NEXTRA] {
    [
        ((p1.r - GLICKO_R0) / 400.0) as f32,
        ((p2.r - GLICKO_R0) / 400.0) as f32,
        (p1.rd / GLICKO_RD0) as f32,
        (p2.rd / GLICKO_RD0) as f32,
        ((p1.n as f64).ln_1p() / 5.0) as f32,
        ((p2.n as f64).ln_1p() / 5.0) as f32,
    ]
}

/// Normalize a Slippi connect code (trim, fullwidth `#` -> ASCII `#`, uppercase ASCII).
pub fn normalize_connect_code(raw: &str) -> String {
    raw.trim().replace('\u{FF03}', "#").to_ascii_uppercase()
}

/// Salted 16-hex SHA-256 hash matching `seed_evalbar_ratings.py::hash_local`.
pub fn hash_connect_code(salt: &str, raw_code: &str) -> Option<String> {
    let norm = normalize_connect_code(raw_code);
    if norm.is_empty() {
        return None;
    }
    let msg = format!("{salt}:{norm}");
    let d = digest(&SHA256, msg.as_bytes());
    let mut hex = String::with_capacity(16);
    for &b in &d.as_ref()[..8] {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    Some(hex)
}

fn write_atomic_bytes(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    {
        let mut f = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        f.write_all(data).map_err(|e| format!("{}: {e}", tmp.display()))?;
        let _ = f.sync_all();
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("rename {} -> {}: {e}", tmp.display(), path.display()))?;
    Ok(())
}

/// Load or create the local salt (`evalbar_salt.txt` beside `evalbar_ratings.json`).
pub fn load_or_create_salt(ratings_path: &Path) -> Result<String, String> {
    let salt_path = ratings_path.with_file_name("evalbar_salt.txt");
    if let Ok(existing) = std::fs::read_to_string(&salt_path) {
        let s = existing.trim().to_string();
        if !s.is_empty() {
            return Ok(s);
        }
    }
    let rng = SystemRandom::new();
    let mut raw = [0u8; 32];
    rng.fill(&mut raw).map_err(|_| "system rng failed".to_string())?;
    let mut salt = String::with_capacity(64);
    for &b in &raw {
        use std::fmt::Write as _;
        let _ = write!(salt, "{b:02x}");
    }
    let mut line = salt.clone();
    line.push('\n');
    write_atomic_bytes(&salt_path, line.as_bytes())?;
    Ok(salt)
}

// Self-contained JSON parser shared by `RatingsStore` and the local golden test vector.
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
    fn opt_num(&self) -> Option<f64> {
        match self {
            JVal::Num(x) if x.is_finite() => Some(*x),
            _ => None,
        }
    }
    fn arr(&self) -> &[JVal] {
        match self {
            JVal::Arr(v) => v,
            _ => panic!("expected array"),
        }
    }
    fn opt_obj(&self) -> Option<&[(String, JVal)]> {
        match self {
            JVal::Obj(m) => Some(m),
            _ => None,
        }
    }
    fn get(&self, key: &str) -> &JVal {
        match self {
            JVal::Obj(m) => &m.iter().find(|(k, _)| k == key).unwrap_or_else(|| panic!("missing key {key}")).1,
            _ => panic!("expected object"),
        }
    }
}

fn try_parse_json(src: &str) -> Result<JVal, String> {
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
        fn str(&mut self) -> Result<String, String> {
            if self.b.get(self.i) != Some(&b'"') {
                return Err("expected '\"'".into());
            }
            self.i += 1;
            let mut s = String::new();
            while self.i < self.b.len() && self.b[self.i] != b'"' {
                if self.b[self.i] == b'\\' {
                    self.i += 1;
                    let esc = *self.b.get(self.i).ok_or("unterminated escape")?;
                    match esc {
                        b'"' | b'\\' | b'/' => s.push(esc as char),
                        b'n' => s.push('\n'),
                        b'r' => s.push('\r'),
                        b't' => s.push('\t'),
                        _ => s.push(esc as char),
                    }
                    self.i += 1;
                } else {
                    s.push(self.b[self.i] as char);
                    self.i += 1;
                }
            }
            if self.b.get(self.i) != Some(&b'"') {
                return Err("unterminated string".into());
            }
            self.i += 1;
            Ok(s)
        }
        fn val(&mut self) -> Result<JVal, String> {
            self.ws();
            let &c = self.b.get(self.i).ok_or("unexpected EOF")?;
            match c {
                b'{' => {
                    self.i += 1;
                    let mut m = Vec::new();
                    loop {
                        self.ws();
                        if self.b.get(self.i) == Some(&b'}') {
                            self.i += 1;
                            return Ok(JVal::Obj(m));
                        }
                        let k = self.str()?;
                        self.ws();
                        if self.b.get(self.i) != Some(&b':') {
                            return Err("expected ':'".into());
                        }
                        self.i += 1;
                        let v = self.val()?;
                        m.push((k, v));
                        self.ws();
                        if self.b.get(self.i) == Some(&b',') {
                            self.i += 1;
                        }
                    }
                }
                b'[' => {
                    self.i += 1;
                    let mut a = Vec::new();
                    loop {
                        self.ws();
                        if self.b.get(self.i) == Some(&b']') {
                            self.i += 1;
                            return Ok(JVal::Arr(a));
                        }
                        a.push(self.val()?);
                        self.ws();
                        if self.b.get(self.i) == Some(&b',') {
                            self.i += 1;
                        }
                    }
                }
                b'"' => {
                    let _ = self.str()?;
                    Ok(JVal::Other)
                }
                b'-' | b'0'..=b'9' => {
                    let start = self.i;
                    while self.i < self.b.len()
                        && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                    {
                        self.i += 1;
                    }
                    let s = std::str::from_utf8(&self.b[start..self.i]).map_err(|_| "bad utf8")?;
                    let n = s.parse::<f64>().map_err(|_| format!("bad number {s}"))?;
                    Ok(JVal::Num(n))
                }
                _ => {
                    let start = self.i;
                    while self.i < self.b.len() && self.b[self.i].is_ascii_alphabetic() {
                        self.i += 1;
                    }
                    if self.i == start {
                        return Err("unexpected token".into());
                    }
                    Ok(JVal::Other)
                }
            }
        }
    }
    P { b: src.as_bytes(), i: 0 }.val()
}

/// Persistent local-salted Glicko-1 ratings store (`%APPDATA%\gdmelee\evalbar_ratings.json`).
pub struct RatingsStore {
    pub path: PathBuf,
    pub salt: String,
    pub players: BTreeMap<String, PlayerRating>,
}

impl RatingsStore {
    pub fn load_or_init(path: &Path) -> Result<Self, String> {
        let salt = load_or_create_salt(path)?;
        let mut players = BTreeMap::new();
        if path.is_file() {
            let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let root = try_parse_json(&text)?;
            let map_entries = root
                .opt_obj()
                .and_then(|m| m.iter().find(|(k, _)| k == "players").and_then(|(_, v)| v.opt_obj()))
                .or_else(|| root.opt_obj())
                .ok_or("ratings JSON root must be an object")?;
            for (h, val) in map_entries {
                if let Some(fields) = val.opt_obj() {
                    let find_num = |name: &str| fields.iter().find(|(k, _)| k == name).and_then(|(_, v)| v.opt_num());
                    if let (Some(r), Some(rd), Some(n), Some(last_day)) =
                        (find_num("r"), find_num("rd"), find_num("n"), find_num("last_day"))
                    {
                        players.insert(
                            h.clone(),
                            PlayerRating {
                                r,
                                rd: rd.clamp(GLICKO_RD_MIN, GLICKO_RD0),
                                n: n.max(0.0).round() as u32,
                                last_day: last_day.round() as i64,
                            },
                        );
                    }
                }
            }
        }
        Ok(Self { path: path.to_path_buf(), salt, players })
    }

    pub fn lookup_decayed(&self, hash: Option<&str>, day: i64) -> PlayerRating {
        match hash.and_then(|h| self.players.get(h)) {
            Some(&pr) => glicko_decay_rd(pr, day),
            None => PlayerRating::default(),
        }
    }

    pub fn save_atomic(&self) -> Result<(), String> {
        use std::fmt::Write as _;
        let mut s = String::with_capacity(32 + self.players.len() * 64);
        s.push_str("{\"version\":1,\"players\":{");
        for (idx, (h, pr)) in self.players.iter().enumerate() {
            if idx > 0 {
                s.push(',');
            }
            let _ = write!(
                s,
                "\"{h}\":{{\"r\":{:.6},\"rd\":{:.6},\"n\":{},\"last_day\":{}}}",
                pr.r, pr.rd, pr.n, pr.last_day
            );
        }
        s.push_str("}}");
        write_atomic_bytes(&self.path, s.as_bytes())
    }
}

/// Default ratings path (`%APPDATA%\gdmelee\evalbar_ratings.json` on Windows, `~/.config/gdmelee/evalbar_ratings.json` on Unix).
pub fn default_ratings_path() -> PathBuf {
    if let Ok(p) = std::env::var("MELEE_EVALBAR_RATINGS_FILE") {
        let t = p.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    if let Some(p) = crate::cfg::text("evalbar_ratings_file") {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    if let Ok(app) = std::env::var("APPDATA") {
        if !app.is_empty() {
            return PathBuf::from(app).join("gdmelee").join("evalbar_ratings.json");
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("gdmelee").join("evalbar_ratings.json");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home).join(".config").join("gdmelee").join("evalbar_ratings.json");
            }
        }
    }
    PathBuf::from("evalbar_ratings.json")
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

/// True if the live environment currently indicates a Ranked match (`MODE_RANKED == 0`).
pub fn is_ranked_now() -> bool {
    if std::env::var("MELEE_MM_MODE").is_ok_and(|v| v.trim().eq_ignore_ascii_case("ranked")) {
        return true;
    }
    if std::env::var("MELEE_RANKED").is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on" | "yes")) {
        return true;
    }
    if std::env::var("MELEE_SLIPPI_SET").is_ok_and(|v| v.trim_start().starts_with("0;")) {
        return true;
    }
    false
}

/// True if this launch is a Ranked match (eval bar is strictly forbidden in ranked).
pub fn is_ranked(args: &[String]) -> bool {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if (a == "--mm-mode" || a == "--slippi-mm-mode")
            && it.next().is_some_and(|v| v.eq_ignore_ascii_case("ranked"))
        {
            return true;
        }
        if a.eq_ignore_ascii_case("--mm-mode=ranked")
            || a.eq_ignore_ascii_case("--slippi-mm-mode=ranked")
            || a.eq_ignore_ascii_case("--ranked")
        {
            return true;
        }
    }
    is_ranked_now()
}

/// Strictly read-only snapshot of live 1v1 engine state (returns `None` for teams or != 2 fighters).
pub(crate) fn capture_live_frame() -> Option<(FrameRaw, u8, u8, u8)> {
    // SAFETY: read-only access to the engine's VS scene controller and active fighter entities.
    unsafe {
        let ctrl = &*core::ptr::addr_of!(melee_runtime::tu::gmvs_state::controller);
        if ctrl.start.is_teams != 0 {
            return None;
        }
        let stage = ctrl.start.stkind as i32;
        let frame = (ctrl.state.frame_count as i32 - 123).max(0);
        let match_result = ctrl.state.match_result;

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
        Some((FrameRaw { frame, stage, p1: active[0].1, p2: active[1].1 }, active[0].0, active[1].0, match_result))
    }
}

/// Determine `Some(1.0)` if P1 clearly won, `Some(0.0)` if P2 clearly won, or `None` for quits/no-contest/ties.
pub fn determine_clear_winner(
    last_frame: i32,
    last_stocks: (i32, i32),
    last_percent: (f32, f32),
    last_match_result: u8,
    saw_lras_or_quit: bool,
) -> Option<f64> {
    if saw_lras_or_quit || last_match_result == 7 || last_match_result == 8 || last_frame < 120 {
        return None;
    }
    let (s1, s2) = last_stocks;
    let (p1, p2) = last_percent;
    match last_match_result {
        // 2 = GAME! (KO), 3 = Sudden Death / tiebreak KO
        2 | 3 => {
            if s1 == 0 && s2 > 0 {
                Some(0.0)
            } else if s2 == 0 && s1 > 0 {
                Some(1.0)
            } else {
                None
            }
        }
        // 1 = TIME!
        1 => {
            if s1 != s2 {
                Some(if s1 > s2 { 1.0 } else { 0.0 })
            } else if (p1 - p2).abs() > 1e-3 {
                Some(if p1 < p2 { 1.0 } else { 0.0 })
            } else {
                None
            }
        }
        _ => None,
    }
}

struct ActiveMatch {
    ports: (u8, u8),
    p1_hash: Option<String>,
    p2_hash: Option<String>,
    p1_pre: PlayerRating,
    p2_pre: PlayerRating,
    extra: [f32; MAX_NEXTRA],
    day: i64,
    last_frame: i32,
    last_stocks: (i32, i32),
    last_percent: (f32, f32),
    last_match_result: u8,
    saw_lras_or_quit: bool,
    end_committed: bool,
}

/// Harness-owned live eval bar controller (never in a static or rollback snapshot).
pub struct EvalBar {
    enabled: bool,
    ranked: bool,
    show_ratings: bool,
    allow_rating_write: bool,
    override_codes: Option<[Option<String>; 4]>,
    model: Option<EvalModel>,
    load_tried: bool,
    ratings: Option<RatingsStore>,
    ratings_tried: bool,
    active: Option<ActiveMatch>,
    view: Option<EvalBarView>,
    log_events: bool,
    prev_stocks: Option<(i32, i32)>,
    prev_prob: Option<f32>,
    frames: u64,
    total_ns: u64,
    max_ns: u64,
    samples_us: Vec<u32>,
    /// The live coach (livecoach.rs): rides along with the eval bar's call sites, toggled on its own.
    pub coach: crate::livecoach::LiveCoach,
    /// Post-match key moments overlay (results_moments.rs): rides along with the eval bar, toggled on its own.
    pub results_moments: crate::results_moments::ResultsMoments,
    /// World-space threat zone & reach overlay (threatzones.rs): rides along with the eval bar, toggled on its own.
    pub threatzones: crate::threatzones::ThreatZones,
}

impl EvalBar {
    pub fn from_args(args: &[String]) -> Self {
        let ranked = is_ranked(args);
        let want = args.iter().any(|a| a == "--evalbar") || crate::cfg::flag("evalbar", false);
        let show_ratings = args.iter().any(|a| a == "--evalbar-show-ratings")
            || std::env::var("MELEE_EVALBAR_SHOW_RATINGS")
                .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on" | "yes"))
            || crate::cfg::flag("evalbar_show_ratings", false);
        let mut eb = Self::new(want, ranked);
        eb.coach = crate::livecoach::LiveCoach::from_args(args, ranked);
        eb.results_moments = crate::results_moments::ResultsMoments::from_args(args, ranked);
        eb.threatzones = crate::threatzones::ThreatZones::from_args(args, ranked);
        if eb.results_moments.is_enabled() {
            eb.ensure_loaded();
        }
        eb.show_ratings = show_ratings && !ranked;
        eb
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
            show_ratings: false,
            allow_rating_write: true,
            override_codes: None,
            model: None,
            load_tried: false,
            ratings: None,
            ratings_tried: false,
            active: None,
            view: None,
            log_events,
            prev_stocks: None,
            prev_prob: None,
            frames: 0,
            total_ns: 0,
            max_ns: 0,
            samples_us: Vec::new(),
            coach: crate::livecoach::LiveCoach::new(false, ranked),
            results_moments: crate::results_moments::ResultsMoments::new(false, ranked),
            threatzones: crate::threatzones::ThreatZones::new(false, ranked),
        };
        if eb.enabled {
            eb.ensure_loaded();
        }
        eb
    }

    /// True if `EvalBar` or its companions need replay connect codes.
    pub fn wants_codes(&self) -> bool {
        !self.ranked && (self.enabled || self.results_moments.is_enabled() || self.threatzones.wants_codes())
    }

    /// Provide per-port connect codes explicitly (e.g. from `.slp` replay metadata) and control file updates.
    pub fn set_match_codes(&mut self, codes: [Option<String>; 4], allow_write: bool) {
        self.coach.set_codes(codes.clone());
        self.results_moments.set_codes(codes.clone());
        self.threatzones.set_codes(codes.clone());
        self.override_codes = Some(codes);
        self.allow_rating_write = allow_write;
        self.active = None;
    }

    /// Live toggle from the in-game settings overlay (refused in ranked).
    pub fn set_enabled(&mut self, on: bool) {
        if self.ranked || is_ranked_now() {
            self.enabled = false;
            self.view = None;
            self.active = None;
            return;
        }
        self.enabled = on;
        if on {
            self.ensure_loaded();
        } else {
            self.view = None;
            self.active = None;
            self.prev_stocks = None;
            self.prev_prob = None;
        }
    }

    /// Live toggle for showing player ratings + RD beneath the eval bar (off by default).
    pub fn set_show_ratings(&mut self, on: bool) {
        if self.ranked || is_ranked_now() {
            self.show_ratings = false;
            return;
        }
        self.show_ratings = on;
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

    fn ensure_ratings(&mut self) -> Option<&RatingsStore> {
        if !self.ratings_tried {
            self.ratings_tried = true;
            let path = default_ratings_path();
            match RatingsStore::load_or_init(&path) {
                Ok(store) => {
                    eprintln!(
                        "evalbar: loaded ratings store {} ({} players)",
                        store.path.display(),
                        store.players.len()
                    );
                    self.ratings = Some(store);
                }
                Err(e) => {
                    eprintln!("evalbar: ratings store unavailable ({e}); using 1500 +-350");
                }
            }
        }
        self.ratings.as_ref()
    }

    fn port_code(&self, port: u8) -> Option<String> {
        let p = port as usize;
        if p >= 4 {
            return None;
        }
        if let Some(ref ov) = self.override_codes {
            return ov[p].clone().filter(|s| !s.trim().is_empty());
        }
        let raw = std::env::var("MELEE_SLIPPI_CONNECT_CODES").ok()?;
        raw.split('\t').nth(p).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    fn begin_match(&mut self, p1_port: u8, p2_port: u8, fr: &FrameRaw, match_result: u8) {
        let nextra = self.model.as_ref().map_or(0, |m| m.nextra);
        let neutral = self.model.as_ref().map_or([0.0; MAX_NEXTRA], |m| m.neutral_extra);
        let day = utc_day_ordinal_now();

        let (p1_hash, p2_hash, p1_pre, p2_pre, extra) = if nextra == MAX_NEXTRA {
            let c1 = self.port_code(p1_port);
            let c2 = self.port_code(p2_port);
            if let Some(store) = self.ensure_ratings() {
                let h1 = c1.as_deref().and_then(|c| hash_connect_code(&store.salt, c));
                let h2 = c2.as_deref().and_then(|c| hash_connect_code(&store.salt, c));
                let r1 = store.lookup_decayed(h1.as_deref(), day);
                let r2 = store.lookup_decayed(h2.as_deref(), day);
                let ex = encode_glicko_extra(r1, r2);
                (h1, h2, r1, r2, ex)
            } else {
                let d = PlayerRating::default();
                (None, None, d, d, encode_glicko_extra(d, d))
            }
        } else {
            let d = PlayerRating::default();
            (None, None, d, d, neutral)
        };

        if self.log_events && nextra == MAX_NEXTRA {
            eprintln!(
                "evalbar: match ratings P1({:.0} +-{:.0}, n={}) vs P2({:.0} +-{:.0}, n={})",
                p1_pre.r, p1_pre.rd, p1_pre.n, p2_pre.r, p2_pre.rd, p2_pre.n
            );
        }

        self.active = Some(ActiveMatch {
            ports: (p1_port, p2_port),
            p1_hash,
            p2_hash,
            p1_pre,
            p2_pre,
            extra,
            day,
            last_frame: fr.frame,
            last_stocks: (fr.p1.stocks, fr.p2.stocks),
            last_percent: (fr.p1.percent, fr.p2.percent),
            last_match_result: match_result,
            saw_lras_or_quit: match_result == 7,
            end_committed: false,
        });
    }

    fn finalize_active_match(&mut self) {
        let Some(mut act) = self.active.take() else {
            return;
        };
        if act.end_committed || !self.allow_rating_write || self.ranked || is_ranked_now() {
            return;
        }
        let nextra = self.model.as_ref().map_or(0, |m| m.nextra);
        if nextra != MAX_NEXTRA {
            return;
        }
        let (Some(h1), Some(h2)) = (act.p1_hash.as_deref(), act.p2_hash.as_deref()) else {
            return;
        };
        if h1 == h2 {
            return;
        }
        let Some(y1) = determine_clear_winner(
            act.last_frame,
            act.last_stocks,
            act.last_percent,
            act.last_match_result,
            act.saw_lras_or_quit,
        ) else {
            return;
        };

        let path = default_ratings_path();
        let mut store = match RatingsStore::load_or_init(&path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("evalbar: ratings update skipped ({e})");
                return;
            }
        };
        let cur1 = store.players.get(h1).copied().unwrap_or_default();
        let cur2 = store.players.get(h2).copied().unwrap_or_default();
        let (new1, new2) = glicko_update(cur1, cur2, y1, act.day);
        store.players.insert(h1.to_string(), new1);
        store.players.insert(h2.to_string(), new2);
        match store.save_atomic() {
            Ok(()) => {
                act.end_committed = true;
                if self.log_events {
                    eprintln!(
                        "evalbar: updated ratings P1({:.0} +-{:.0}, n={}) P2({:.0} +-{:.0}, n={})",
                        new1.r, new1.rd, new1.n, new2.r, new2.rd, new2.n
                    );
                }
                self.ratings = Some(store);
                self.ratings_tried = true;
            }
            Err(e) => {
                eprintln!("evalbar: failed saving ratings ({e})");
            }
        }
    }

    /// Observe the current frame after an engine tick (strictly read-only on sim state; no-op when off/ranked/menus).
    pub fn observe(&mut self, in_match: bool) {
        self.coach.observe(in_match);
        self.threatzones.observe(in_match);
        let rm_on = self.results_moments.is_enabled();
        let want_eval = (self.enabled || rm_on) && !self.ranked && !is_ranked_now();
        if !want_eval || !in_match {
            self.view = None;
            if !in_match {
                self.results_moments.finish_match();
                if self.enabled {
                    self.finalize_active_match();
                } else {
                    self.active = None;
                }
                self.prev_stocks = None;
                self.prev_prob = None;
            }
            return;
        }
        self.ensure_loaded();
        let Some(nextra) = self.model.as_ref().map(|m| m.nextra) else {
            self.view = None;
            return;
        };
        let Some((fr, p1_port, p2_port, match_result)) = capture_live_frame() else {
            self.view = None;
            return;
        };

        let need_new = self
            .active
            .as_ref()
            .is_none_or(|a| a.ports != (p1_port, p2_port));
        if need_new {
            if self.enabled {
                self.finalize_active_match();
            } else {
                self.active = None;
            }
            self.begin_match(p1_port, p2_port, &fr, match_result);
        }

        let (extra, p1_pre, p2_pre) = {
            let act = self.active.as_mut().unwrap();
            act.last_frame = fr.frame;
            act.last_stocks = (fr.p1.stocks, fr.p2.stocks);
            act.last_percent = (fr.p1.percent, fr.p2.percent);
            if match_result != 0 {
                act.last_match_result = match_result;
            }
            if match_result == 7 {
                act.saw_lras_or_quit = true;
            }
            (act.extra, act.p1_pre, act.p2_pre)
        };

        let model = self.model.as_ref().unwrap();
        let t0 = Instant::now();
        let (_, p1_prob) = model.eval_frame_with_extra(&fr, &extra);
        let elapsed_ns = t0.elapsed().as_nanos().min(u64::MAX as u128) as u64;

        self.results_moments.observe_frame(&fr, p1_port, p2_port, p1_prob);

        if !self.enabled {
            self.view = None;
            return;
        }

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
            show_ratings: self.show_ratings && nextra == MAX_NEXTRA,
            p1_rating: (p1_pre.r.round() as i32, p1_pre.rd.round() as i32),
            p2_rating: (p2_pre.r.round() as i32, p2_pre.rd.round() as i32),
        });
    }

    /// The live coach's current line (None: off, ranked, or nothing to say).
    pub fn coach_view(&self) -> Option<melee_platform::overlay::CoachLineView> {
        self.coach.view()
    }

    pub fn view(&self) -> Option<EvalBarView> {
        if self.enabled && !self.ranked && !is_ranked_now() { self.view } else { None }
    }
}

impl Drop for EvalBar {
    fn drop(&mut self) {
        self.finalize_active_match();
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
        assert!(is_ranked(&["play".into(), "--slippi-mm-mode".into(), "ranked".into()]));
        assert!(is_ranked(&["play".into(), "--slippi-mm-mode=ranked".into()]));
        assert!(!is_ranked(&["play".into(), "--mm-mode".into(), "unranked".into()]));
    }

    #[test]
    fn glicko_20_games_matches_python() {
        let cases: [(&str, &str, f64, i64, f64, f64, f64, f64); 20] = [
            ("P001#1", "P002#2", 1.0, 739676, 1662.21200261, 290.23050609, 1337.78799739, 290.23050609),
            ("P003#3", "P004#4", 0.0, 739676, 1337.78799739, 290.23050609, 1662.21200261, 290.23050609),
            ("P001#1", "P003#3", 1.0, 739677, 1720.18203352, 260.32084234, 1279.81796648, 260.32084234),
            ("P002#2", "P004#4", 1.0, 739677, 1566.71680601, 260.32084234, 1433.28319399, 260.32084234),
            ("P005#5", "P001#1", 0.0, 739680, 1399.49925988, 287.78746013, 1784.88994980, 236.70924135),
            ("P005#5", "P002#2", 1.0, 739680, 1583.02098435, 247.11993084, 1414.49533003, 231.10107311),
            ("P001#1", "P004#4", 1.0, 739685, 1822.27280301, 220.25710620, 1390.05193642, 238.24933618),
            ("P003#3", "P002#2", 0.0, 739685, 1197.20853053, 225.98338159, 1482.45122468, 207.78094952),
            ("P001#1", "P002#2", 1.0, 739695, 1855.54272111, 205.78270370, 1452.12366804, 195.84548044),
            ("P004#4", "P005#5", 0.0, 739707, 1328.43025718, 215.08762974, 1648.47782349, 221.08657420),
            ("P001#1", "P003#3", 0.0, 739707, 1672.03600128, 202.86949029, 1426.04816494, 222.60756936),
            ("P002#2", "P005#5", 1.0, 739721, 1564.54200300, 182.71827917, 1507.72607988, 199.95976555),
            ("P001#1", "P005#5", 1.0, 739721, 1723.93899009, 185.50448823, 1457.61019831, 182.52909376),
            ("P003#3", "P004#4", 1.0, 739737, 1499.06092414, 199.72288891, 1259.46941639, 194.87703129),
            ("P001#1", "P002#2", 1.0, 739737, 1769.66028570, 171.80506294, 1519.99067083, 169.74106859),
            ("P001#1", "P004#4", 1.0, 739768, 1780.55833066, 170.67536645, 1246.31168554, 191.54390179),
            ("P002#2", "P003#3", 0.0, 739768, 1455.19604071, 159.59454802, 1585.48003420, 180.37850290),
            ("P005#5", "P003#3", 1.0, 739782, 1554.16834699, 172.04791531, 1495.37748023, 167.13810104),
            ("P001#1", "P002#2", 0.0, 739798, 1663.11215547, 165.28930120, 1557.85653482, 155.94331274),
            ("P004#4", "P001#1", 0.0, 739798, 1227.52265767, 185.84297904, 1677.52499371, 160.04025700),
        ];
        let mut map: BTreeMap<&str, PlayerRating> = BTreeMap::new();
        let mut max_err = 0.0f64;
        for (a, b, y, day, exp_ra, exp_rda, exp_rb, exp_rdb) in cases {
            let pa = map.get(a).copied().unwrap_or_default();
            let pb = map.get(b).copied().unwrap_or_default();
            let (na, nb) = glicko_update(pa, pb, y, day);
            for d in [
                (na.r - exp_ra).abs(),
                (na.rd - exp_rda).abs(),
                (nb.r - exp_rb).abs(),
                (nb.rd - exp_rdb).abs(),
            ] {
                if d > max_err {
                    max_err = d;
                }
            }
            map.insert(a, na);
            map.insert(b, nb);
        }
        assert!(max_err < 1e-3, "Glicko-1 20-game max error {max_err} >= 1e-3");
        assert!(max_err < 1e-6, "Glicko-1 20-game max error {max_err} >= 1e-6");
        let p1 = map["P001#1"];
        assert_eq!(p1.n, 11);
        assert_eq!(p1.last_day, 739798);
    }

    #[test]
    fn rated_feature_encoding_and_mirror_order() {
        let p1 = PlayerRating { r: 1700.0, rd: 70.0, n: 100, last_day: 739798 };
        let p2 = PlayerRating { r: 1300.0, rd: 175.0, n: 10, last_day: 739790 };
        let extra = encode_glicko_extra(p1, p2);
        assert!((extra[0] - 0.5).abs() < 1e-6);
        assert!((extra[1] + 0.5).abs() < 1e-6);
        assert!((extra[2] - 0.2).abs() < 1e-6);
        assert!((extra[3] - 0.5).abs() < 1e-6);
        assert!((extra[4] - (101.0f64.ln() / 5.0) as f32).abs() < 1e-6);
        assert!((extra[5] - (11.0f64.ln() / 5.0) as f32).abs() < 1e-6);

        let f = FrameRaw::default();
        let mut num = [0.0f32; MAX_NIN];
        let mut cat = [0usize; 5];
        encode_features(&f, MAX_NEXTRA, &extra, &mut num, &mut cat);
        assert_eq!(&num[NNUM..NNUM + MAX_NEXTRA], &extra);

        let mut m_num = [0.0f32; MAX_NIN];
        let mut m_cat = [0usize; 5];
        mirror_features(&num, &cat, MAX_NEXTRA, &mut m_num, &mut m_cat);
        assert_eq!(m_num[NNUM], extra[1]);
        assert_eq!(m_num[NNUM + 1], extra[0]);
        assert_eq!(m_num[NNUM + 2], extra[3]);
        assert_eq!(m_num[NNUM + 3], extra[2]);
        assert_eq!(m_num[NNUM + 4], extra[5]);
        assert_eq!(m_num[NNUM + 5], extra[4]);
    }

    #[test]
    fn ratings_file_roundtrip_and_atomic_save() {
        let dir = std::env::temp_dir().join(format!("evalbar_rt_{}_{}", std::process::id(), utc_day_ordinal_now()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("evalbar_ratings.json");

        let mut store = RatingsStore::load_or_init(&path).expect("init store");
        assert!(store.players.is_empty());
        assert_eq!(store.salt.len(), 64);

        let h1 = hash_connect_code(&store.salt, " ab\u{FF03}123 ").expect("hash1");
        let h1_norm = hash_connect_code(&store.salt, "AB#123").expect("hash1_norm");
        assert_eq!(h1, h1_norm);
        assert_eq!(h1.len(), 16);
        assert!(hash_connect_code(&store.salt, "   ").is_none());

        let h2 = hash_connect_code(&store.salt, "CD#456").expect("hash2");
        let (u1, u2) = glicko_update(PlayerRating::default(), PlayerRating::default(), 1.0, 739800);
        store.players.insert(h1.clone(), u1);
        store.players.insert(h2.clone(), u2);
        store.save_atomic().expect("save atomic");

        let json_txt = std::fs::read_to_string(&path).expect("read json");
        let salt_txt = std::fs::read_to_string(dir.join("evalbar_salt.txt")).expect("read salt");
        assert!(!json_txt.contains("AB#123") && !json_txt.contains("CD#456"));
        assert!(!salt_txt.contains("AB#123") && !salt_txt.contains("CD#456"));

        let reloaded = RatingsStore::load_or_init(&path).expect("reload store");
        assert_eq!(reloaded.salt, store.salt);
        assert_eq!(reloaded.players.len(), 2);
        assert!((reloaded.players[&h1].r - u1.r).abs() < 1e-4);
        assert!((reloaded.players[&h1].rd - u1.rd).abs() < 1e-4);
        assert_eq!(reloaded.players[&h1].n, u1.n);
        assert_eq!(reloaded.players[&h1].last_day, u1.last_day);
        assert!((reloaded.players[&h2].r - u2.r).abs() < 1e-4);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn match_end_skips_quits_nocontest_and_ranked() {
        // Clear KO wins
        assert_eq!(determine_clear_winner(1000, (0, 2), (120.0, 30.0), 2, false), Some(0.0));
        assert_eq!(determine_clear_winner(1000, (1, 0), (45.0, 140.0), 2, false), Some(1.0));
        // TIME! by stocks then percent
        assert_eq!(determine_clear_winner(28800, (3, 2), (80.0, 10.0), 1, false), Some(1.0));
        assert_eq!(determine_clear_winner(28800, (2, 2), (40.0, 95.0), 1, false), Some(1.0));
        assert_eq!(determine_clear_winner(28800, (2, 2), (50.0, 50.0), 1, false), None);
        // Skips LRAS / no-contest / retry / too short / unfinished
        assert_eq!(determine_clear_winner(1000, (0, 2), (0.0, 0.0), 7, false), None);
        assert_eq!(determine_clear_winner(1000, (0, 2), (0.0, 0.0), 2, true), None);
        assert_eq!(determine_clear_winner(1000, (0, 2), (0.0, 0.0), 8, false), None);
        assert_eq!(determine_clear_winner(90, (0, 2), (0.0, 0.0), 2, false), None);
        assert_eq!(determine_clear_winner(1000, (2, 2), (30.0, 40.0), 0, false), None);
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
        let root = try_parse_json(&text).expect("parse golden JSON");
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
