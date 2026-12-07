//! Slippi `.slp` reading (port of pc/platform/gw_replay.c `rp_parse` + the scene derivation of
//! `rp_load`) and the matching writer for the port's own recordings (`MELEE_SLP_RECORD`, the
//! `rec_*` functions). A `.gdlp` is the same event stream in a GD container, see [`crate::gdlp`].
//!
//! What a replay carries and what is done with it is documented at the top of gw_replay.c; this
//! module only turns bytes into the structures playback consumes, with the C's quirks:
//!
//! * the `raw[$U#l` block is found by scanning, a zero length means "still being written";
//! * the first pass sizes the frame range from Pre-Frame events (a first frame of exactly 0 resets
//!   the range on the next event, because the C tests `first == 0 && last == 0`), the second pass
//!   fills inputs;
//! * events with a payload shorter than the version the field needs read as 0 (older Slippi).

pub const GAME_INFO: usize = 0x138;
pub const SLOTS: usize = 8;
pub const FIRST_FRAME: i32 = -123;

/// The size of the standard Slippi 3.19.1 Game Start payload plus the port's two suffixes
/// (`GDT1` match rules, `GDC1` fighter controls).
pub const STANDARD_START: usize = 0x2F8;
pub const RULES_START: usize = STANDARD_START + 8;
pub const CONTROLS_START: usize = RULES_START + 20;
pub const SZ_START: usize = CONTROLS_START;
pub const SZ_PRE: usize = 0x42;
pub const SZ_POST: usize = 0x54;
pub const SZ_END: usize = 6;
pub const SZ_FSTART: usize = 0xC;

fn be32(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}
fn bef(p: &[u8]) -> f32 {
    f32::from_bits(be32(p))
}

// ---- match rules (gw_matchrules.h, gw_replay_matchrules.h) ----------------------------------

pub const TURBO_ON: u32 = 1;
pub const TURBO_NO_STEER: u32 = 0x400;
pub const TURBO_NO_MOVE_LOOP: u32 = 0x800;
pub const TURBO_FRAMES_MASK: u32 = 0xFF00_0000;
pub const TURBO_SUPPORTED: u32 = 0x1FF | TURBO_NO_STEER | TURBO_NO_MOVE_LOOP | TURBO_FRAMES_MASK;
pub const TURBO_DEFAULT_FRAMES: u32 = 30;
pub const TURBO_MAX_FRAMES: u32 = 120;

pub fn turbo_frames(w: u32) -> u32 {
    let f = (w & TURBO_FRAMES_MASK) >> 24;
    if f == 0 {
        TURBO_DEFAULT_FRAMES
    } else {
        f
    }
}

/// `gw_turbo_valid`: 0 (off) is valid; otherwise only supported bits, ON set, window <= 120.
pub fn turbo_valid(w: u32) -> bool {
    if w == 0 {
        return true;
    }
    if w & !TURBO_SUPPORTED != 0 {
        return false;
    }
    if w & TURBO_ON == 0 {
        return false;
    }
    turbo_frames(w) <= TURBO_MAX_FRAMES
}

/// `gw_rp_rules_write`: `event` is the command byte plus payload.
pub fn rules_write(event: &mut [u8], rules: u32) {
    let p = 1 + STANDARD_START;
    event[p..p + 4].copy_from_slice(b"GDT1");
    event[p + 4..p + 8].copy_from_slice(&rules.to_be_bytes());
}

/// `gw_rp_rules_read` (`event` = command byte + payload, `size` = payload bytes): the word the C
/// leaves in `*rules` and whether playback is allowed (false = refuse).
pub fn rules_read(event: &[u8], size: usize) -> (u32, bool) {
    if size < STANDARD_START + 4 {
        return (0, true);
    }
    let p = &event[1 + STANDARD_START..];
    if p[0] != b'G' || p[1] != b'D' || p[2] != b'T' {
        return (0, true);
    }
    if p[3] != b'1' || size < RULES_START {
        return (0, false);
    }
    let r = be32(&p[4..]);
    (r, turbo_valid(r))
}

pub fn controls_word_valid(w: u32) -> bool {
    w & !0xff3d == 0
}

pub fn controls_write(event: &mut [u8], words: &[u32; 4]) {
    let p = 1 + RULES_START;
    event[p..p + 4].copy_from_slice(b"GDC1");
    for (i, w) in words.iter().enumerate() {
        event[p + 4 + i * 4..p + 8 + i * 4].copy_from_slice(&w.to_be_bytes());
    }
}

/// `gw_rp_controls_read`. `None` = refuse.
pub fn controls_read(event: &[u8], size: usize) -> Option<[u32; 4]> {
    if size <= RULES_START {
        return Some([0; 4]);
    }
    let p = &event[1 + RULES_START..];
    if p[0] != b'G' {
        return Some([0; 4]);
    }
    if size < RULES_START + 4 {
        return None;
    }
    if p[1] != b'D' || p[2] != b'C' {
        return Some([0; 4]);
    }
    if p[3] != b'1' || size < CONTROLS_START {
        return None;
    }
    let mut w = [0u32; 4];
    for (i, o) in w.iter_mut().enumerate() {
        *o = be32(&p[4 + i * 4..]);
        if !controls_word_valid(*o) {
            return None;
        }
    }
    Some(w)
}

// ---- the reader ---------------------------------------------------------------------------------

/// `GwRbInput` as the replay fills it (the fields playback reads).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Input {
    pub lx: f32,
    pub ly: f32,
    pub cx: f32,
    pub cy: f32,
    pub trigger: f32,
    pub buttons: u32,
    pub seed: u32,
    pub raw: [i8; 4],
    pub present: bool,
    pub physical_buttons: u16,
    pub physical_l: f32,
    pub physical_r: f32,
    pub physical_complete: bool,
    /// The record carries the raw C-stick bytes (0x41/0x42); older files only have the processed floats.
    pub raw_c: bool,
}

/// The console's post-frame state (parity checking, `MELEE_SLP_PARITY=1`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Post {
    pub x: f32,
    pub y: f32,
    pub facing: f32,
    pub percent: f32,
    pub action: u16,
    pub stocks: u8,
    pub has: bool,
}

#[derive(Clone, Debug)]
pub struct Replay {
    pub version: [u8; 4],
    pub game_info: [u8; GAME_INFO],
    pub seed: u32,
    pub turbo: u32,
    pub controls: [u32; 4],
    pub game_start_seen: bool,
    pub truncated: bool,
    pub first: i32,
    pub last: i32,
    /// `(last - first + 1) * SLOTS`, slot = port * 2 + follower.
    pub inputs: Vec<Input>,
    /// Frame Start (0x3A) seed per frame, Slippi 2.2+.
    pub fs_seed: Vec<u32>,
    pub fs_has: Vec<bool>,
    pub ucf_dashback: [u32; 4],
    pub ucf_shield: [u32; 4],
    /// The file's Gecko list carries a UCF 0.7x set although it is a Slippi 3.x file: no 1.0 cardinals (C2 8006B460),
    /// UCF SDI, shield SDI, extended shield drop or DBOOC fix (some 3.17 tournament lists of 66/86 codes). Its UCF ports
    /// then run as 0.73, not 0.84. Set by slpcheck from the Gecko list.
    pub ucf_073_list: bool,
    /// The 0.7x list's dashback insert is UCF 0.8's (`slp::ucf08_dashback_code`): the 0.73 dashback port runs that
    /// code's rule (animation frame 2.0, |stick x|, the controller port's raw stick). Set by slpcheck.
    pub ucf08_dashback: bool,
    /// Only the 1.0 cardinals are off (UCF 0.84 otherwise); `SLPCHECK_UCF07=card`.
    pub no_ucf_cardinals: bool,
    pub frozen_ps: bool,
    /// Game Start major scene 8: Slippi online, which forces the seed every frame.
    pub online: bool,
    /// Online, and the Frame Start seeds are the console's forced seed itself rather than the "game seed + n * 0x10000"
    /// form: slippi-ssbm-asm's FN_SyncRNG (Online/Core/InitOnlinePlay.asm, "improve rng seed generation", in 3.20 lists)
    /// hashes that value (murmur3 finalizer, then the rolling players' bits in the top byte) before it writes the seed,
    /// and the Frame Start event records the written value. Set from the file's own seeds after the parse.
    pub fs_forced: bool,
    pub post: Option<Vec<Post>>,
    pub parity_expected: i64,
    /// "mode=vs;at=match;stage=ext:N;pP=ck:K/cC/hu|cpu..." (`rp_load`)
    pub scene: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    NoRawBlock,
    BadSizeTable,
    /// A malformed size table length (the C returns -1 without a log line).
    BadSizeTableLen,
    /// An unsupported Turbo match rule word.
    UnsupportedRules(u32),
    BadControls,
    BadRange,
}

impl ParseError {
    /// The line gw_replay.c logs for it.
    pub fn message(&self) -> String {
        match self {
            ParseError::NoRawBlock => "replay: no raw event block".into(),
            ParseError::BadSizeTable => "replay: raw block does not start with the event-size table".into(),
            ParseError::UnsupportedRules(w) => format!("replay: unsupported Turbo match rule 0x{w:08x}; refusing playback"),
            ParseError::BadControls => "replay: unsupported or malformed fighter controls; refusing playback".into(),
            ParseError::BadRange | ParseError::BadSizeTableLen => String::new(),
        }
    }
}

impl Replay {
    /// The zeroed `rp` of a process that has not loaded anything.
    pub fn empty() -> Replay {
        Replay {
            version: [0; 4],
            game_info: [0; GAME_INFO],
            seed: 0,
            turbo: 0,
            controls: [0; 4],
            game_start_seen: false,
            truncated: false,
            first: 0,
            last: 0,
            inputs: Vec::new(),
            fs_seed: Vec::new(),
            fs_has: Vec::new(),
            ucf_dashback: [0; 4],
            ucf_shield: [0; 4],
            ucf_073_list: false,
            ucf08_dashback: false,
            no_ucf_cardinals: false,
            frozen_ps: false,
            online: false,
            fs_forced: false,
            post: None,
            parity_expected: 0,
            scene: String::new(),
        }
    }

    pub fn input(&self, frame: i32, port: usize, follower: bool) -> Option<&Input> {
        if frame < self.first || frame > self.last || port >= 4 {
            return None;
        }
        self.inputs.get((frame - self.first) as usize * SLOTS + port * 2 + follower as usize)
    }
}

/// `rp_parse` + `rp_load`'s scene string. `want_post` = `MELEE_SLP_PARITY=1`.
pub fn parse(d: &[u8], want_post: bool) -> Result<Replay, ParseError> {
    let mut rp = Replay::empty();
    parse_into(&mut rp, d, want_post).map(|_| rp)
}

/// [`parse`] into an existing `rp`. On failure `rp` keeps what the C's globals would hold after the
/// failed parse (Game Start fields, frame range, truncation); a live match armed afterwards reads
/// them (`frozen_ps`, `turbo`, `game_info`...).
pub fn parse_into(rp: &mut Replay, d: &[u8], want_post: bool) -> Result<(), ParseError> {
    let n = d.len();
    let mut sizes = [0u16; 256];
    let mut i = 0;
    while i + 12 < n {
        if &d[i..i + 8] == b"raw[$U#l" {
            break;
        }
        i += 1;
    }
    if i + 12 >= n {
        return Err(ParseError::NoRawBlock);
    }
    let pos = i + 12;
    let mut end = pos + be32(&d[i + 8..]) as usize;
    if end > n {
        rp.truncated = true;
        end = n;
    } else if end == pos {
        end = n;
        rp.truncated = true;
    }
    if d[pos] != 0x35 {
        return Err(ParseError::BadSizeTable);
    }
    if pos + 2 > end || d[pos + 1] < 1 || pos + 1 + d[pos + 1] as usize > end || (d[pos + 1] - 1) % 3 != 0 {
        return Err(ParseError::BadSizeTableLen);
    }
    let tl = d[pos + 1] as usize;
    let mut k = 0;
    while k + 3 <= tl - 1 {
        sizes[d[pos + 2 + k] as usize] = ((d[pos + 3 + k] as u16) << 8) | d[pos + 4 + k] as u16;
        k += 3;
    }
    let mut have_in = false;
    // the Gecko list (Message Splitter 0x10 blocks of internal command 0x3D), for the codes the Game Start does not flag
    let mut gecko = Vec::new();
    for pass in 0..2 {
        let mut c = pos + 1 + tl;
        while c < end {
            let cmd = d[c];
            let sz = sizes[cmd as usize] as usize;
            if sz == 0 && cmd != 0x35 {
                break;
            }
            if c + 1 + sz > end {
                rp.truncated = true;
                break;
            }
            let b = &d[c..];
            match cmd {
                0x36 if pass == 0 => {
                    if sz < 0x140 {
                        rp.truncated = true;
                        c += 1 + sz;
                        continue;
                    }
                    let (word, ok) = rules_read(b, sz);
                    rp.turbo = word;
                    if !ok {
                        return Err(ParseError::UnsupportedRules(word));
                    }
                    match controls_read(b, sz) {
                        Some(w) => rp.controls = w,
                        None => return Err(ParseError::BadControls),
                    }
                    rp.game_start_seen = true;
                    rp.version.copy_from_slice(&b[1..5]);
                    rp.game_info.copy_from_slice(&b[5..5 + GAME_INFO]);
                    rp.seed = be32(&b[0x13D..]);
                    rp.online = sz >= 0x1A4 && b[0x1A4] == 8;
                    rp.frozen_ps = sz >= 0x1A2 && b[0x1A2] != 0;
                    if sz >= 0x160 {
                        for p in 0..4 {
                            rp.ucf_dashback[p] = be32(&b[0x141 + 8 * p..]);
                            rp.ucf_shield[p] = be32(&b[0x145 + 8 * p..]);
                        }
                    }
                }
                0x38 if pass == 1 && rp.post.is_some() && sz >= 0x21 => {
                    let frame = be32(&b[1..]) as i32;
                    let port = b[5] as usize;
                    let fol = (b[6] != 0) as usize;
                    if frame >= rp.first && frame <= rp.last && port < 4 {
                        let idx = (frame - rp.first) as usize * SLOTS + port * 2 + fol;
                        let q = &mut rp.post.as_mut().unwrap()[idx];
                        q.action = ((b[8] as u16) << 8) | b[9] as u16;
                        q.x = bef(&b[0x0A..]);
                        q.y = bef(&b[0x0E..]);
                        q.facing = bef(&b[0x12..]);
                        q.percent = bef(&b[0x16..]);
                        q.stocks = b[0x21];
                        if !q.has {
                            q.has = true;
                            rp.parity_expected += 1;
                        }
                    }
                }
                0x3A if pass == 1 => {
                    if sz < 8 {
                        rp.truncated = true;
                        c += 1 + sz;
                        continue;
                    }
                    let frame = be32(&b[1..]) as i32;
                    if frame >= rp.first && frame <= rp.last {
                        let k = (frame - rp.first) as usize;
                        rp.fs_seed[k] = be32(&b[5..]);
                        rp.fs_has[k] = true;
                    }
                }
                0x37 => {
                    if sz < 0x30 {
                        rp.truncated = true;
                        c += 1 + sz;
                        continue;
                    }
                    let frame = be32(&b[1..]) as i32;
                    let port = b[5] as usize;
                    let fol = (b[6] != 0) as usize;
                    if pass == 0 {
                        if rp.first == 0 && rp.last == 0 && !have_in {
                            rp.first = frame;
                            rp.last = frame;
                        }
                        if frame < rp.first {
                            rp.first = frame;
                        }
                        if frame > rp.last {
                            rp.last = frame;
                        }
                    } else if port < 4 && frame >= rp.first && frame <= rp.last {
                        // (the C has no range test: a first frame of 0 followed by a later one
                        // shrinks the range under it and the C writes out of bounds)
                        let idx = (frame - rp.first) as usize * SLOTS + port * 2 + fol;
                        let r = &mut rp.inputs[idx];
                        r.seed = be32(&b[0x7..]);
                        r.lx = bef(&b[0x19..]);
                        r.ly = bef(&b[0x1D..]);
                        r.cx = bef(&b[0x21..]);
                        r.cy = bef(&b[0x25..]);
                        r.trigger = bef(&b[0x29..]);
                        r.buttons = be32(&b[0x2D..]);
                        r.raw[0] = if sz >= 0x3B { b[0x3B] as i8 } else { 0 };
                        r.raw[1] = if sz >= 0x40 { b[0x40] as i8 } else { 0 };
                        r.raw[2] = if sz >= 0x41 { b[0x41] as i8 } else { 0 };
                        r.raw[3] = if sz >= 0x42 { b[0x42] as i8 } else { 0 };
                        r.raw_c = sz >= 0x42;
                        if sz >= 0x42 {
                            r.physical_buttons = ((b[0x31] as u16) << 8) | b[0x32] as u16;
                            r.physical_l = bef(&b[0x33..]);
                            r.physical_r = bef(&b[0x37..]);
                            r.physical_complete = true;
                        }
                        r.present = true;
                    }
                }
                0x10 if pass == 0 && sz >= 0x204 && b[0x203] == 0x3D => {
                    // as slp.rs: 0x1 the 512-byte block, 0x201 its used size, 0x203 the internal command
                    let n = (((b[0x201] as usize) << 8) | b[0x202] as usize).min(512);
                    gecko.extend_from_slice(&b[1..1 + n]);
                }
                _ => {}
            }
            c += 1 + sz;
        }
        if pass == 0 {
            // Slippi's FreezePokemon (04 801D45FC) ran on the console even when the Game Start byte is 0 (3.20.0)
            rp.frozen_ps |= crate::slp::ps_freeze_pokemon_code(&gecko);
            if rp.first > rp.last || rp.first < -123 || (rp.last as i64 - rp.first as i64) > 3_600_000 {
                return Err(ParseError::BadRange);
            }
            let frames = (rp.last - rp.first + 1) as usize;
            // every recorded frame holds a pre-frame (0x37) per fighter: a range far wider than the file's events can
            // hold is a crafted file, refused before the per-frame arrays are sized by it (security audit L1: a 1 KB
            // file asked for about 1.5 GB). 4x slack over one pre-frame per frame.
            if frames as u64 * (1 + sizes[0x37] as u64) > (end - pos) as u64 * 4 {
                return Err(ParseError::BadRange);
            }
            rp.inputs = vec![Input::default(); frames * SLOTS];
            rp.fs_seed = vec![0; frames];
            rp.fs_has = vec![false; frames];
            if want_post {
                rp.post = Some(vec![Post::default(); frames * SLOTS]);
            }
            have_in = true;
        }
    }
    // rp_load: the scene the launcher takes
    let gi = &rp.game_info;
    let mut s = format!("mode=vs;at=match;stage=ext:{}", ((gi[0x0E] as u32) << 8) | gi[0x0F] as u32);
    for p in 0..4 {
        let pl = &gi[0x60 + 0x24 * p..];
        if pl[1] == 3 {
            continue;
        }
        s += &format!(";p{}=ck:{}/c{}/{}", p + 1, pl[0], pl[3], if pl[1] == 1 { "cpu" } else { "hu" });
    }
    {
        const KEY: &[u8] = b"\x09stageSkinSU";
        let mut i = 0;
        while i + KEY.len() + 1 + 1 < n {
            if &d[i..i + KEY.len()] == KEY {
                let vl = d[i + KEY.len()] as usize;
                if i + KEY.len() + 1 + vl > n {
                    break;
                }
                let mut tok = String::new();
                let mut k = 0;
                while k < 23 && k < vl && d[i + KEY.len() + 1 + k] != b'|' {
                    tok.push(d[i + KEY.len() + 1 + k] as char);
                    k += 1;
                }
                s += &format!(";skin={tok}");
                break;
            }
            i += 1;
        }
    }
    rp.scene = s;
    rp.fs_forced = rp.online && fs_forced(rp);
    Ok(())
}

/// Whether most Frame Start seeds lack the old online form (the game seed's low half, frame number in the high half).
fn fs_forced(rp: &Replay) -> bool {
    let (mut n, mut old) = (0u32, 0u32);
    for (k, &has) in rp.fs_has.iter().enumerate() {
        if has {
            n += 1;
            old += (rp.fs_seed[k] & 0xFFFF == rp.seed & 0xFFFF) as u32;
        }
    }
    n > 0 && old * 2 < n
}

/// FNV-1a 64 helpers for summary lines.
fn fnv(mut h: u64, b: &[u8]) -> u64 {
    for &c in b {
        h ^= c as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// The oracle's one-line summary of a parsed file (see oracle/replay_oracle.c).
pub fn summary_line(name: &str, r: &Result<Replay, ParseError>) -> String {
    let Ok(rp) = r else { return format!("{name}	active=0") };
    const BASIS: u64 = 0xcbf29ce484222325;
    let u = |h: u64, v: u32| fnv(h, &v.to_le_bytes());
    let f = |h: u64, v: f32| fnv(h, &v.to_bits().to_le_bytes());
    let (mut hi, mut hp) = (BASIS, BASIS);
    let mut present = 0;
    for (i, r) in rp.inputs.iter().enumerate() {
        hi = f(hi, r.lx);
        hi = f(hi, r.ly);
        hi = f(hi, r.cx);
        hi = f(hi, r.cy);
        hi = f(hi, r.trigger);
        hi = u(hi, r.buttons);
        hi = u(hi, r.seed);
        hi = fnv(hi, &[r.raw[0] as u8, r.raw[1] as u8, r.raw[2] as u8, r.raw[3] as u8]);
        hi = u(hi, r.present as u32);
        hi = u(hi, r.physical_buttons as u32);
        hi = f(hi, r.physical_l);
        hi = f(hi, r.physical_r);
        hi = u(hi, r.physical_complete as u32);
        present += r.present as i32;
        if let Some(post) = &rp.post {
            let q = &post[i];
            hp = f(hp, q.x);
            hp = f(hp, q.y);
            hp = f(hp, q.facing);
            hp = f(hp, q.percent);
            hp = u(hp, q.action as u32);
            hp = u(hp, q.stocks as u32);
            hp = u(hp, q.has as u32);
        }
    }
    let mut hf = BASIS;
    for i in 0..rp.fs_seed.len() {
        hf = u(hf, rp.fs_seed[i]);
        hf = u(hf, rp.fs_has[i] as u32);
    }
    let hg = fnv(BASIS, &rp.game_info);
    let v = rp.version;
    format!(
        "{name}	active=1 ver={}.{}.{}.{} first={} last={} seed={:08x} turbo={:08x} ctl={:08x},{:08x},{:08x},{:08x} online={} frozen={} trunc={} gss={} \
         ucfd={},{},{},{} ucfs={},{},{},{} scene=\"{}\" present={} expected={} gi={:016x} in={:016x} fs={:016x} post={:016x}",
        v[0], v[1], v[2], v[3], rp.first, rp.last, rp.seed, rp.turbo,
        rp.controls[0], rp.controls[1], rp.controls[2], rp.controls[3],
        rp.online as i32, rp.frozen_ps as i32, rp.truncated as i32, rp.game_start_seen as i32,
        rp.ucf_dashback[0], rp.ucf_dashback[1], rp.ucf_dashback[2], rp.ucf_dashback[3],
        rp.ucf_shield[0], rp.ucf_shield[1], rp.ucf_shield[2], rp.ucf_shield[3],
        rp.scene, present, rp.parity_expected, hg, hi, hf, hp
    )
}

#[cfg(test)]
mod crafted_tests {
    use super::*;

    /// A raw .slp block: the event-size table for `table`, then `events` (command byte included).
    fn slp(table: &[(u8, u16)], events: &[Vec<u8>]) -> Vec<u8> {
        let mut raw = vec![0x35, 1 + 3 * table.len() as u8];
        for &(c, n) in table {
            raw.push(c);
            raw.extend_from_slice(&n.to_be_bytes());
        }
        for e in events {
            raw.extend_from_slice(e);
        }
        let mut d = b"{U\x03raw[$U#l".to_vec();
        d.extend_from_slice(&(raw.len() as u32).to_be_bytes());
        d.extend_from_slice(&raw);
        d
    }

    fn pre(frame: i32) -> Vec<u8> {
        let mut e = vec![0u8; 1 + 0x40];
        e[0] = 0x37;
        e[1..5].copy_from_slice(&frame.to_be_bytes());
        e
    }

    /// Two pre-frames 3.6M frames apart in a tiny file are refused, not sized into ~1.5 GB (security audit L1).
    #[test]
    fn sparse_frame_range_is_refused() {
        let d = slp(&[(0x37, 0x40)], &[pre(-123), pre(3_599_000)]);
        assert!(d.len() < 1024);
        assert_eq!(parse(&d, false).err(), Some(ParseError::BadRange));
    }

    /// A post-frame (0x38) shorter than its fields is skipped, not read past (security audit L11).
    #[test]
    fn short_post_frame_is_not_read() {
        let d = slp(&[(0x37, 0x40), (0x38, 2)], &[pre(-123), vec![0x38, 0, 0]]);
        let _ = parse(&d, true);
    }
}
