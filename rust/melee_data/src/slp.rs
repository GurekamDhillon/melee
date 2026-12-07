//! Slippi `.slp` reader written from the public spec (project-slippi/slippi-wiki, SPEC.md): the UBJSON `raw`
//! element, the Event Payloads table, Game Start (0x36, with the Game Info Block), Post-Frame Update (0x38) and the
//! Gecko List (0x3D, carried by Message Splitter 0x10). Everything is big-endian. A field is read only when the file's
//! own payload size covers it, which is how the spec handles the version differences (new fields are appended).
//!
//! No game logic here: this is the data half of `melee slpcheck` and of the Game Start -> scene conversion.

/// Offsets inside the Game Start event (command byte at 0), spec "Game Start".
mod gs {
    pub const VERSION: usize = 0x1;
    pub const INFO: usize = 0x5;
    pub const INFO_LEN: usize = 312;
    pub const SEED: usize = 0x13D;
    pub const DASHBACK: usize = 0x141; // + 8*i
    pub const SHIELD_DROP: usize = 0x145; // + 8*i
    pub const PAL: usize = 0x1A1;
    pub const FROZEN_PS: usize = 0x1A2;
    pub const MINOR_SCENE: usize = 0x1A3;
    pub const MAJOR_SCENE: usize = 0x1A4;
    /// 3.14.0+: the match id (51 bytes, NUL-padded), the game number and the tiebreaker number (u32 BE each)
    pub const MATCH_ID: usize = 0x2BE;
    pub const MATCH_ID_LEN: usize = 51;
    pub const GAME_NUMBER: usize = 0x2F1;
    pub const TIEBREAKER: usize = 0x2F5;
}

/// What one player slot of the Game Info Block says (spec "Game Info Block", index = port - 1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerInfo {
    /// External character id (CharacterKind order, 0 = Captain Falcon .. 25 = Ganondorf).
    pub ckind: u8,
    /// 0 human, 1 CPU, 2 demo, 3 empty.
    pub ptype: u8,
    pub stocks: u8,
    pub costume: u8,
    /// `PlayerInitData.spawn_pos` (+5): the spawn point the CSS (or a Neutral Spawn code's CSS half) assigned.
    pub spawn_pos: u8,
    pub team_shade: u8,
    pub handicap: u8,
    pub team: u8,
    pub bitfield: u8,
    pub cpu_level: u8,
    pub damage_start: u16,
    pub damage_spawn: u16,
    pub offense: f32,
    pub defense: f32,
    pub scale: f32,
}

/// The Game Info Block (312 bytes, indexed from its start) as typed accessors.
#[derive(Clone, Debug)]
pub struct GameInfo(pub Vec<u8>);

impl GameInfo {
    fn u8(&self, o: usize) -> u8 {
        self.0.get(o).copied().unwrap_or(0)
    }
    fn u16(&self, o: usize) -> u16 {
        be16(&self.0, o).unwrap_or(0)
    }
    fn u32(&self, o: usize) -> u32 {
        be32(&self.0, o).unwrap_or(0)
    }
    fn f32(&self, o: usize) -> f32 {
        f32::from_bits(self.u32(o))
    }
    /// Game Bitfield 1 bits 1-2: 0 none, 2 counting down, 3 counting up.
    pub fn timer_behavior(&self) -> u8 {
        self.u8(0) & 0x03
    }
    /// Game Bitfield 1 bits 6-8: 0 time, 1 stock, 2 coin, 3 bonus.
    pub fn game_mode(&self) -> u8 {
        self.u8(0) >> 5
    }
    pub fn bitfield2(&self) -> u8 {
        self.u8(1)
    }
    pub fn bitfield3(&self) -> u8 {
        self.u8(2)
    }
    pub fn bomb_rain(&self) -> u8 {
        self.u8(0x6)
    }
    pub fn is_teams(&self) -> bool {
        self.u8(0x8) != 0
    }
    /// -1 off, 0 very low .. 4 very high, 5-8 higher.
    pub fn item_spawn(&self) -> i8 {
        self.u8(0xB) as i8
    }
    pub fn sd_score(&self) -> i8 {
        self.u8(0xC) as i8
    }
    /// External stage id.
    pub fn stage(&self) -> u16 {
        self.u16(0xE)
    }
    /// Timer in seconds.
    pub fn timer_secs(&self) -> u32 {
        self.u32(0x10)
    }
    /// Item Spawn Bitfields 1-5 (0x23..0x27).
    pub fn item_bits(&self) -> [u8; 5] {
        [self.u8(0x23), self.u8(0x24), self.u8(0x25), self.u8(0x26), self.u8(0x27)]
    }
    /// StartMeleeRules.x20 (block 0x20..0x27, big-endian): the item-spawn mask, one bit per ItemKind (gm_1601.c builds it
    /// from GamePrefs.item_mask through lbl_803B7844); bytes 0x23..0x27 are Slippi's "Item Spawn Bitfields".
    pub fn item_mask(&self) -> u64 {
        (0..8).fold(0u64, |m, i| (m << 8) | self.u8(0x20 + i) as u64)
    }
    pub fn damage_ratio(&self) -> f32 {
        self.f32(0x30)
    }
    pub fn player(&self, i: usize) -> PlayerInfo {
        let b = 0x60 + 0x24 * i;
        PlayerInfo {
            ckind: self.u8(b),
            ptype: self.u8(b + 1),
            stocks: self.u8(b + 2),
            costume: self.u8(b + 3),
            spawn_pos: self.u8(b + 5),
            team_shade: self.u8(b + 7),
            handicap: self.u8(b + 8),
            team: self.u8(b + 9),
            bitfield: self.u8(b + 0xC),
            cpu_level: self.u8(b + 0xF),
            damage_start: self.u16(b + 0x10),
            damage_spawn: self.u16(b + 0x12),
            offense: self.f32(b + 0x18),
            defense: self.f32(b + 0x1C),
            scale: self.f32(b + 0x20),
        }
    }
}

/// One Post-Frame Update (0x38). `Option` fields are absent in files whose payload is too short for them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Post {
    pub frame: i32,
    pub port: u8,
    pub follower: bool,
    /// Internal character id.
    pub char_id: u8,
    pub action: u16,
    pub x: f32,
    pub y: f32,
    pub facing: f32,
    pub percent: f32,
    pub shield: f32,
    pub last_attack: u8,
    pub combo: u8,
    pub last_hit_by: u8,
    pub stocks: u8,
    /// 0.2.0
    pub state_frame: Option<f32>,
    /// 2.0.0: State Bit Flags 1-5
    pub flags: Option<[u8; 5]>,
    /// 2.0.0: Misc AS (hitstun remaining while in hitstun)
    pub misc_as: Option<f32>,
    /// 2.0.0: 0 grounded, 1 airborne
    pub airborne: Option<u8>,
    /// 2.0.0
    pub jumps: Option<u8>,
    /// 3.8.0
    pub hitlag: Option<f32>,
}

/// A parsed `.slp`.
#[derive(Clone, Debug, Default)]
pub struct Slp {
    pub version: [u8; 4],
    pub info: Option<GameInfo>,
    pub seed: u32,
    pub dashback: [u32; 4],
    pub shield_drop: [u32; 4],
    pub pal: bool,
    pub frozen_ps: bool,
    pub minor_scene: u8,
    pub major_scene: u8,
    /// The reassembled Gecko List (empty before 3.3.0).
    pub gecko: Vec<u8>,
    /// Payload size per command byte from the Event Payloads event (0 = not listed).
    pub sizes: Vec<u16>,
    pub first_frame: i32,
    pub last_frame: i32,
    pub post: Vec<Post>,
    /// `true` when the raw element ran off the end of the file (a recording cut short).
    pub truncated: bool,
    /// 3.14.0+: (match id, game number, tiebreaker number) when the match id is set (online games; the melee://
    /// replay link's `session=&game=&tb=`).
    pub match_id: Option<(String, u32, u32)>,
}

impl Slp {
    /// `major*10000 + minor*100 + build`.
    pub fn version_num(&self) -> i32 {
        self.version[0] as i32 * 10000 + self.version[1] as i32 * 100 + self.version[2] as i32
    }
    pub fn version_str(&self) -> String {
        format!("{}.{}.{}", self.version[0], self.version[1], self.version[2])
    }
    /// Post-frame rows of one port's leader fighter, indexed by `frame - first_frame` (None where the frame is missing).
    pub fn post_by_port(&self, port: usize) -> Vec<Option<Post>> {
        let n = (self.last_frame - self.first_frame + 1).max(0) as usize;
        let mut v = vec![None; n];
        for p in &self.post {
            if p.port as usize == port && !p.follower {
                let k = p.frame - self.first_frame;
                if k >= 0 && (k as usize) < n {
                    v[k as usize] = Some(*p);
                }
            }
        }
        v
    }
}

pub fn be16(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes(d.get(o..o + 2)?.try_into().ok()?))
}
pub fn be32(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(o..o + 4)?.try_into().ok()?))
}
fn bef(d: &[u8], o: usize) -> Option<f32> {
    be32(d, o).map(f32::from_bits)
}

/// The key `raw` and its optimised array header: `U 03 r a w [ $ U # l <u32>`.
const RAW_KEY: &[u8] = b"\x55\x03raw[$U#l";

/// Parse the `raw` element. `want_post` keeps every Post-Frame Update (they dominate the memory).
pub fn parse(d: &[u8], want_post: bool) -> Result<Slp, String> {
    let at = d.windows(RAW_KEY.len()).position(|w| w == RAW_KEY).ok_or("no raw element (not a .slp)")?;
    let len_at = at + RAW_KEY.len();
    let declared = be32(d, len_at).ok_or("truncated header")? as usize;
    let start = len_at + 4;
    // while a game is being written the length is 0: read to the end
    let end = if declared == 0 { d.len() } else { (start + declared).min(d.len()) };
    let mut s = Slp { sizes: vec![0; 256], first_frame: i32::MAX, last_frame: i32::MIN, ..Default::default() };
    s.truncated = declared != 0 && start + declared > d.len();
    let raw = &d[start..end];
    // Event Payloads (0x35) comes first: cmd, size byte (counts itself), then 3-byte (cmd, u16 size) entries
    if raw.first() != Some(&0x35) || raw.len() < 2 {
        return Err("the first event is not Event Payloads (0x35)".into());
    }
    let psize = raw[1] as usize;
    for i in 0..psize.saturating_sub(1) / 3 {
        let o = 2 + 3 * i;
        let cmd = *raw.get(o).ok_or("short Event Payloads")? as usize;
        s.sizes[cmd] = be16(raw, o + 1).ok_or("short Event Payloads")?;
    }
    let mut pos = 1 + psize;
    while pos < raw.len() {
        let cmd = raw[pos];
        let sz = s.sizes[cmd as usize] as usize;
        if sz == 0 {
            // an event the table does not list: the spec gives no way to skip it
            s.truncated = true;
            break;
        }
        if pos + 1 + sz > raw.len() {
            s.truncated = true;
            break;
        }
        let ev = &raw[pos..pos + 1 + sz];
        match cmd {
            0x36 => {
                if ev.len() >= gs::VERSION + 4 {
                    s.version.copy_from_slice(&ev[gs::VERSION..gs::VERSION + 4]);
                }
                if ev.len() >= gs::INFO + gs::INFO_LEN {
                    s.info = Some(GameInfo(ev[gs::INFO..gs::INFO + gs::INFO_LEN].to_vec()));
                }
                s.seed = be32(ev, gs::SEED).unwrap_or(0);
                for i in 0..4 {
                    s.dashback[i] = be32(ev, gs::DASHBACK + 8 * i).unwrap_or(0);
                    s.shield_drop[i] = be32(ev, gs::SHIELD_DROP + 8 * i).unwrap_or(0);
                }
                s.pal = ev.get(gs::PAL).copied().unwrap_or(0) != 0;
                s.frozen_ps = ev.get(gs::FROZEN_PS).copied().unwrap_or(0) != 0;
                s.minor_scene = ev.get(gs::MINOR_SCENE).copied().unwrap_or(0);
                s.major_scene = ev.get(gs::MAJOR_SCENE).copied().unwrap_or(0);
                if let (Some(id), Some(g), Some(t)) = (ev.get(gs::MATCH_ID..gs::MATCH_ID + gs::MATCH_ID_LEN), be32(ev, gs::GAME_NUMBER), be32(ev, gs::TIEBREAKER)) {
                    let n = id.iter().position(|&b| b == 0).unwrap_or(id.len());
                    if let Ok(m) = std::str::from_utf8(&id[..n]) {
                        if !m.is_empty() {
                            s.match_id = Some((m.to_string(), g, t));
                        }
                    }
                }
            }
            0x10 => {
                // Message Splitter: 0x1 fixed 512-byte block, 0x201 actual size, 0x203 internal command, 0x204 last message
                if ev.len() >= 0x205 && ev[0x203] == 0x3D {
                    let n = (be16(ev, 0x201).unwrap_or(0) as usize).min(512);
                    s.gecko.extend_from_slice(&ev[1..1 + n]);
                }
            }
            0x37 | 0x38 => {
                if let Some(f) = be32(ev, 1) {
                    let f = f as i32;
                    s.first_frame = s.first_frame.min(f);
                    s.last_frame = s.last_frame.max(f);
                    if cmd == 0x38 && want_post {
                        s.post.push(parse_post(ev));
                    }
                }
            }
            _ => {}
        }
        pos += 1 + sz;
    }
    if s.first_frame == i32::MAX {
        s.first_frame = 0;
        s.last_frame = -1;
    }
    s.frozen_ps |= ps_freeze_pokemon_code(&s.gecko);
    Ok(s)
}

fn parse_post(e: &[u8]) -> Post {
    let u8_ = |o: usize| e.get(o).copied();
    Post {
        frame: be32(e, 0x1).unwrap_or(0) as i32,
        port: u8_(0x5).unwrap_or(0),
        follower: u8_(0x6).unwrap_or(0) != 0,
        char_id: u8_(0x7).unwrap_or(0),
        action: be16(e, 0x8).unwrap_or(0),
        x: bef(e, 0xA).unwrap_or(0.0),
        y: bef(e, 0xE).unwrap_or(0.0),
        facing: bef(e, 0x12).unwrap_or(0.0),
        percent: bef(e, 0x16).unwrap_or(0.0),
        shield: bef(e, 0x1A).unwrap_or(0.0),
        last_attack: u8_(0x1E).unwrap_or(0),
        combo: u8_(0x1F).unwrap_or(0),
        last_hit_by: u8_(0x20).unwrap_or(0),
        stocks: u8_(0x21).unwrap_or(0),
        state_frame: bef(e, 0x22),
        flags: if e.len() > 0x2A { Some([e[0x26], e[0x27], e[0x28], e[0x29], e[0x2A]]) } else { None },
        misc_as: bef(e, 0x2B),
        airborne: u8_(0x2F),
        jumps: u8_(0x32),
        hitlag: bef(e, 0x49),
    }
}

/// One Gecko code as the list stores it (8-byte lines).
#[derive(Clone, Debug)]
pub struct GeckoCode {
    /// Code type byte (`C2` insert asm, `04` write word, ...).
    pub kind: u8,
    /// Target address (`0x80000000 | low 25 bits` of the first word).
    pub addr: u32,
    /// Lines of payload after the header line.
    pub lines: u32,
    /// FNV-1a over the whole code, to group identical codes across files.
    pub hash: u64,
}

/// Split a Gecko List into codes. Only the line layouts of the types Slippi ships are known; an unknown type is
/// taken as a single line.
pub fn gecko_codes(g: &[u8]) -> Vec<GeckoCode> {
    let mut out = Vec::new();
    let mut o = 0;
    while o + 8 <= g.len() {
        let w0 = be32(g, o).unwrap();
        let w1 = be32(g, o + 4).unwrap();
        let kind = (w0 >> 24) as u8;
        if kind == 0xF0 || (w0 == 0 && w1 == 0) {
            break;
        }
        let extra = match kind & 0xFE {
            0xC0 | 0xC2 | 0xF2 | 0xF4 => w1 as usize,
            0x06 => (w1 as usize).div_ceil(8),
            0x08 => 1,
            _ => 0,
        };
        let total = 8 * (1 + extra);
        if o + total > g.len() {
            break;
        }
        let mut h = 0xcbf29ce484222325u64;
        for b in &g[o..o + total] {
            h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
        }
        out.push(GeckoCode { kind, addr: 0x8000_0000 | (w0 & 0x01FF_FFFF), lines: extra as u32, hash: h });
        o += total;
    }
    out
}

/// True when the replay's Gecko list carries Slippi's online codeset (its `Online/Core/BrawlOffscreenDamage` insert at
/// 0x8006A880). Offline games played on a netplay build (vs CPU, local multi) record that codeset too, and its
/// always-on codes (offscreen damage, Whispy, the FD RNG save) apply there; the Game Start scene alone says "console".
pub fn ps_camera_independent_monitor_code(g: &[u8]) -> bool {
    gecko_codes(g).iter().any(|c| c.kind == 0xC2 && c.addr == 0x801D_24FC)
}

/// True when the list carries Slippi's "Preload Stadium Transformations" (its `Load Transformation.asm` insert).
pub fn ps_preload_transformations_code(g: &[u8]) -> bool {
    gecko_codes(g).iter().any(|c| c.kind == 0xC2 && c.addr == 0x801D_45EC)
}

/// Whether the replay played with Slippi's Preload Stadium Transformations: its Gecko list has the code (C2 0x801D45EC),
/// or it has no Gecko list (before Slippi 2.0 a replay did not record one) and is Slippi 1.7.0 to 1.7.x, which recorded
/// with the code on (slippi-ssbm-asm 2019-02, `PSPreloadToggle`; Gang-Steals 1.7.1: 404 Stadium files).
pub fn ps_preload_transformations(f: &Slp) -> bool {
    if f.gecko.is_empty() {
        let v = f.version[0] as u32 * 10000 + f.version[1] as u32 * 100 + f.version[2] as u32;
        return (10700..20000).contains(&v);
    }
    ps_preload_transformations_code(&f.gecko)
}

/// True when the list's last 04 write to 0x801D45FC is Slippi's FreezePokemon (`External/Frozen PS/Core/
/// FreezePokemon.asm`): `b 0x801D4FD8` (0x480009DC) right after case 0's countdown decrement in grStadium_801D4548, so
/// the stadium never transforms. The console ran it whatever the Game Start frozen byte says: Slippi 3.17 console
/// files carry the write exactly when the byte is 1 (124 / 124 Stadium files, 0 of 482 without), but the owner's
/// Slippi 3.20.0 major-scene-14 files carry it with the byte 0 (122 Stadium files), and their stadium never
/// transforms (the engine's did at ~4,050 frames: e320).
pub fn ps_freeze_pokemon_code(g: &[u8]) -> bool {
    gecko_walk(g).iter().rev().find(|(k, a, _, _)| *k & 0xFE == 0x04 && *a == 0x801D_45FC).is_some_and(|(_, _, v, _)| *v == 0x4800_09DC)
}

/// True when the list freezes Pokemon Stadium at grStadium_801D4548's entry (IngameCheckIfFrozen, C2 0x801D457C).
pub fn ps_freeze_at_entry_code(g: &[u8]) -> bool {
    gecko_codes(g).iter().any(|c| c.kind == 0xC2 && c.addr == 0x801D_457C)
}

/// The `melee_core::codes::SLIPPI_STAGE` word a replay's own Gecko list arms (C2 inserts of Reset Castle Wind
/// 0x801CD37C, Reset Kongo Log Bridge 0x801D69B0, and the Stadium file hooks StadiumFileLoad 0x800165AC +
/// GrPsxIsValid 0x801D4760 + CustomZeroBuffer 0x801C65C8, all three needed). Bit values as in melee_core::codes.
pub fn slippi_stage_word(g: &[u8]) -> u32 {
    let c = gecko_codes(g);
    let has = |a: u32| c.iter().any(|x| x.kind == 0xC2 && x.addr == a);
    let mut w = 0;
    if has(0x801C_D37C) {
        w |= 1;
    }
    if has(0x801D_69B0) {
        w |= 2;
    }
    if has(0x8001_65AC) && has(0x801D_4760) && has(0x801C_65C8) {
        w |= 4;
    }
    // the older online set (Ishiiruka 3.4.x): FreezeStadium, and FD's backdrop think as a plain nop
    if ps_freeze_stadium_code(g) {
        w |= 8;
    }
    if fd_backdrop_nop_code(g) {
        w |= 16;
    }
    w
}

/// Each code of a Gecko list in list order: (type byte, target address, the word after the header word, the body
/// words after the header line).
fn gecko_walk(g: &[u8]) -> Vec<(u8, u32, u32, Vec<u32>)> {
    let mut out = Vec::new();
    let mut o = 0;
    while o + 8 <= g.len() {
        let (Some(w0), Some(w1)) = (be32(g, o), be32(g, o + 4)) else { break };
        let kind = (w0 >> 24) as u8;
        if kind == 0xF0 || (w0 == 0 && w1 == 0) {
            break;
        }
        let extra = match kind & 0xFE {
            0xC0 | 0xC2 | 0xF2 | 0xF4 => w1 as usize,
            0x06 => (w1 as usize).div_ceil(8),
            0x08 => 1,
            _ => 0,
        };
        if o + 8 * (1 + extra) > g.len() {
            break;
        }
        let body = g[o + 8..o + 8 * (1 + extra)].chunks_exact(4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])).collect();
        out.push((kind, 0x8000_0000 | (w0 & 0x01FF_FFFF), w1, body));
        o += 8 * (1 + extra);
    }
    out
}

/// True when the list has the 3.4.x online FreezeStadium insert (Online/Core/PreventFileAlarms/FreezeStadium.asm, C2
/// 0x801D4578, 3 lines): `fmr f31, f1; lis r12, 0x801D; ori r12, r12, 0x4FD8; mtctr r12; bctr`. The last word is the
/// return branch the recording console's code handler wrote (it depends on where the list put the block), so it is not
/// compared. Seen in the Ishiiruka 3.4.6 ini and every FreezeStadium file of the private Lunar picks (slippi-codes.md 7.8).
pub fn ps_freeze_stadium_code(g: &[u8]) -> bool {
    const BODY: [u32; 5] = [0xFFE0_0890, 0x3D80_801D, 0x618C_4FD8, 0x7D89_03A6, 0x4E80_0420];
    gecko_walk(g).iter().any(|(k, a, n, b)| *k & 0xFE == 0xC2 && *a == 0x801D_4578 && *n == 3 && b.len() == 6 && b[..5] == BODY)
}

/// True when the list's last 04 write to 0x8021AAE4 (the `bl grLast_8021B2E8` in grLast_8021AAB0) writes a nop
/// (0x60000000): "Disable FD Background Transitions" of the 3.4.x online set. A later write restoring the call wins.
pub fn fd_backdrop_nop_code(g: &[u8]) -> bool {
    gecko_walk(g).iter().rev().find(|(k, a, _, _)| *k & 0xFE == 0x04 && *a == 0x8021_AAE4).is_some_and(|(_, _, v, _)| *v == 0x6000_0000)
}

/// True when the list carries the online codeset (its offscreen-damage insert at 0x8006A880).
pub fn online_codeset(g: &[u8]) -> bool {
    gecko_codes(g).iter().any(|c| c.kind == 0xC2 && c.addr == 0x8006_A880)
}

/// Our own exporter's `gameplayCodes` metadata (melee/src/slp_export.rs): the opt-in codes word the match ran with, as
/// `melee_core::codes::encode` wrote it (hex word, `:limit` with LGL). None on any other file (Slippi's never has it).
pub fn gd_gameplay_codes(d: &[u8]) -> Option<String> {
    let key = b"U\x0dgameplayCodesSU";
    let at = d.windows(key.len()).position(|w| w == key)? + key.len();
    let n = *d.get(at)? as usize;
    std::str::from_utf8(d.get(at + 1..at + 1 + n)?).ok().map(str::to_string)
}

/// True when the replay was recorded on Akaneia (an m-ex disc): its Gecko list carries Akaneia's own `codes.gct`
/// inserts, of which the one at 0x803D7060 is the marker (byte-identical in every file of Hero's Akaneia corpus, absent
/// from the vanilla Slippi sets). On such a replay the external character ids past 25 are the disc's m-ex fighters
/// (MxDt.dat), not the vanilla hidden characters or Sopo.
pub fn akaneia_codeset(g: &[u8]) -> bool {
    gecko_codes(g).iter().any(|c| c.kind == 0xC2 && c.addr == 0x803D_7060)
}

/// A `04 804D4A08 NNNNNNNN` write in a replay's Gecko list: the code sets `DbLevel` (db.c) to N for the whole run. At
/// `DbLKind_DebugRom` (3) and above `ft_80089118` stops staling moves (Hero's 2026-10-23 set has DbLevel 4: every hit
/// lands its whole-number damage). The last such write wins. None: the list does not touch DbLevel.
pub fn db_level_code(g: &[u8]) -> Option<i32> {
    let mut out = None;
    let mut o = 0;
    while o + 8 <= g.len() {
        let (w0, w1) = (be32(g, o)?, be32(g, o + 4)?);
        let kind = (w0 >> 24) as u8;
        if kind == 0xF0 || (w0 == 0 && w1 == 0) {
            break;
        }
        if kind & 0xFE == 0x04 && 0x8000_0000 | (w0 & 0x01FF_FFFF) == 0x804D_4A08 {
            out = Some(w1 as i32);
        }
        let extra = match kind & 0xFE {
            0xC0 | 0xC2 | 0xF2 | 0xF4 => w1 as usize,
            0x06 => (w1 as usize).div_ceil(8),
            0x08 => 1,
            _ => 0,
        };
        o += 8 * (1 + extra);
    }
    out
}

/// The gameplay-visible part of a widescreen code found in a replay's Gecko list (see [`widescreen_code`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Widescreen {
    /// Camera_80030BBC's on-screen x bounds (`px < left` or `px >= right` is off screen), from its two `li r0,N` writes.
    pub left: u16,
    pub right: u16,
    /// CObjLoad's perspective aspect becomes `(aspect * num) / den` (f32 multiply, then f32 divide).
    pub num: f32,
    pub den: f32,
}

/// Find the widescreen camera code in a replay's Gecko list, worked out from the code bytes themselves:
/// - `04 80030C7C 380000LL` and `04 80030C88 3800RRRR`: Camera_80030BBC's scissor loads (`lhz r0,0x20(r1)` and
///   `lhz r0,0x22(r1)`, the left/right scissor) become constants, so the fighters' on-screen test uses LL..RR;
/// - `C2 8036A4A8` (CObjLoad, in place of the perspective `lfs f1,0x34(r31)`): loads the aspect, then
///   `fmuls f1,f1,f2; fdivs f1,f1,f3` with f2/f3 the two floats the code keeps after its `blrl` (bl-over-data).
/// All three must be present; anything else in the list (name tags, dev text, menus, the magnifier's own constants)
/// does not change logic. Returns None when the list has no such code.
/// True when the list's dashback insert (C2 800C9A44, ftCo_Turn_IASA+0x4C) is UCF 0.8's `UCF DB.asm` form: it reads
/// the animation frame as a float (`lfs fX, 0x894(r31)`, compared with 2.0) and takes the stick's magnitude (`fabs`),
/// where UCF 0.73 compared the command-script frame's upper half (`lhz 0x3E8`) and multiplied the stick by
/// facing_after. Read from the instruction fields of the replay's own code (no code bytes here).
pub fn ucf08_dashback_code(g: &[u8]) -> bool {
    let mut o = 0;
    while o + 8 <= g.len() {
        let (Some(w0), Some(w1)) = (be32(g, o), be32(g, o + 4)) else { break };
        let kind = (w0 >> 24) as u8;
        if kind == 0xF0 || (w0 == 0 && w1 == 0) {
            break;
        }
        let extra = match kind & 0xFE {
            0xC0 | 0xC2 | 0xF2 | 0xF4 => w1 as usize,
            0x06 => (w1 as usize).div_ceil(8),
            0x08 => 1,
            _ => 0,
        };
        if kind & 0xFE == 0xC2 && 0x8000_0000 | (w0 & 0x01FF_FFFF) == 0x800C_9A44 {
            let body = &g[(o + 8).min(g.len())..(o + 8 + 8 * extra).min(g.len())];
            let words: Vec<u32> = body.chunks_exact(4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])).collect();
            // lfs: opcode 48, rA = 31, d = 0x894; fabs: opcode 63, xo 264
            let lfs_anim = words.iter().any(|&w| w >> 26 == 48 && (w >> 16) & 31 == 31 && w & 0xFFFF == 0x894);
            let fabs = words.iter().any(|&w| w >> 26 == 63 && (w >> 1) & 0x3FF == 264);
            return lfs_anim && fabs;
        }
        o += 8 * (1 + extra);
    }
    false
}

/// True when the Gecko list has a code (any type) whose target address is `addr`.
pub fn gecko_has(g: &[u8], addr: u32) -> bool {
    let mut o = 0;
    while o + 8 <= g.len() {
        let (Some(w0), Some(w1)) = (be32(g, o), be32(g, o + 4)) else { break };
        let kind = (w0 >> 24) as u8;
        if kind == 0xF0 || (w0 == 0 && w1 == 0) {
            break;
        }
        let extra = match kind & 0xFE {
            0xC0 | 0xC2 | 0xF2 | 0xF4 => w1 as usize,
            0x06 => (w1 as usize).div_ceil(8),
            0x08 => 1,
            _ => 0,
        };
        if 0x8000_0000 | (w0 & 0x01FF_FFFF) == addr {
            return true;
        }
        o += 8 * (1 + extra);
    }
    false
}

pub fn widescreen_code(g: &[u8]) -> Option<Widescreen> {
    let (mut left, mut right, mut ratio) = (None, None, None);
    let mut o = 0;
    while o + 8 <= g.len() {
        let w0 = be32(g, o)?;
        let w1 = be32(g, o + 4)?;
        let kind = (w0 >> 24) as u8;
        if kind == 0xF0 || (w0 == 0 && w1 == 0) {
            break;
        }
        let extra = match kind & 0xFE {
            0xC0 | 0xC2 | 0xF2 | 0xF4 => w1 as usize,
            0x06 => (w1 as usize).div_ceil(8),
            0x08 => 1,
            _ => 0,
        };
        let total = 8 * (1 + extra);
        if o + total > g.len() {
            break;
        }
        let addr = 0x8000_0000 | (w0 & 0x01FF_FFFF);
        match (kind & 0xFE, addr) {
            (0x04, 0x8003_0C7C) if w1 & 0xFFFF_0000 == 0x3800_0000 => left = Some(w1 as u16),
            (0x04, 0x8003_0C88) if w1 & 0xFFFF_0000 == 0x3800_0000 => right = Some(w1 as u16),
            (0xC2, 0x8036_A4A8) => {
                let words: Vec<u32> = (0..extra * 2).filter_map(|k| be32(g, o + 8 + 4 * k)).collect();
                let has = |w: u32| words.contains(&w);
                // lfs f1,0x34(r31) - fmuls f1,f1,f2 - fdivs f1,f1,f3
                if has(0xC03F_0034) && has(0xEC21_00B2) && has(0xEC21_1824) {
                    if let Some(i) = words.iter().position(|&w| w == 0x4E80_0021) {
                        if i + 2 < words.len() {
                            ratio = Some((f32::from_bits(words[i + 1]), f32::from_bits(words[i + 2])));
                        }
                    }
                }
            }
            _ => {}
        }
        o += total;
    }
    let ((num, den), left, right) = (ratio?, left?, right?);
    Some(Widescreen { left, right, num, den })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_be_bytes()).chain([0xF0, 0, 0, 0, 0, 0, 0, 0]).collect()
    }

    #[test]
    fn old_online_stage_codes() {
        let freeze = [0xC21D_4578, 3, 0xFFE0_0890, 0x3D80_801D, 0x618C_4FD8, 0x7D89_03A6, 0x4E80_0420, 0x4BB7_2B50];
        assert!(ps_freeze_stadium_code(&list(&freeze)));
        assert_eq!(slippi_stage_word(&list(&freeze)), 8);
        // another C2 at the same address
        let other = [0xC21D_4578, 3, 0xFFE0_0890, 0x3860_0001, 0x618C_4FD8, 0x7D89_03A6, 0x4E80_0420, 0];
        assert!(!ps_freeze_stadium_code(&list(&other)));
        assert!(!ps_freeze_stadium_code(&list(&[0xC21D_4578, 1, 0xFFE0_0890, 0])));
        // the FD nop; a non-nop 04; a nop then a write restoring the call; a restore then a nop
        assert!(fd_backdrop_nop_code(&list(&[0x0421_AAE4, 0x6000_0000])));
        assert_eq!(slippi_stage_word(&list(&[0x0421_AAE4, 0x6000_0000])), 16);
        assert!(!fd_backdrop_nop_code(&list(&[0x0421_AAE4, 0x3860_0000])));
        assert!(!fd_backdrop_nop_code(&list(&[0x0421_AAE4, 0x6000_0000, 0x0421_AAE4, 0x4800_0839])));
        assert!(fd_backdrop_nop_code(&list(&[0x0421_AAE4, 0x4800_0839, 0x0421_AAE4, 0x6000_0000])));
        assert_eq!(slippi_stage_word(&list(&[0x0421_AAE4, 0x3860_0000])), 0);
    }

    #[test]
    fn freeze_pokemon_code() {
        // FreezePokemon: 04 801D45FC 480009DC (b 0x801D4FD8, the epilogue)
        assert!(ps_freeze_pokemon_code(&list(&[0x041D_45FC, 0x4800_09DC])));
        // absent; another value at the address; a later write restoring the original wins
        assert!(!ps_freeze_pokemon_code(&list(&[0x041D_4610, 0x4800_004C])));
        assert!(!ps_freeze_pokemon_code(&list(&[0x041D_45FC, 0x6000_0000])));
        assert!(!ps_freeze_pokemon_code(&list(&[0x041D_45FC, 0x4800_09DC, 0x041D_45FC, 0x4080_0010])));
    }

    #[test]
    fn minimal_file() {
        // Event Payloads: 0x36 -> 0x40 bytes, 0x38 -> 0x5c bytes
        let mut raw = vec![0x35, 7, 0x36, 0x00, 0x40, 0x38, 0x00, 0x5c];
        let mut gs = vec![0u8; 0x41];
        gs[0] = 0x36;
        gs[1] = 3;
        gs[2] = 17;
        let mut post = vec![0u8; 0x5d];
        post[0] = 0x38;
        post[1..5].copy_from_slice(&(-123i32).to_be_bytes());
        post[0xA..0xE].copy_from_slice(&1.5f32.to_be_bytes());
        raw.extend(gs);
        raw.extend(post);
        let mut d = b"{U\x03raw[$U#l".to_vec();
        d.extend((raw.len() as u32).to_be_bytes());
        d.extend(raw);
        let s = parse(&d, true).unwrap();
        assert_eq!(s.version_str(), "3.17.0");
        assert_eq!(s.post.len(), 1);
        assert_eq!(s.post[0].frame, -123);
        assert_eq!(s.post[0].x, 1.5);
        assert_eq!(s.first_frame, -123);
        assert!(!s.truncated);
    }

    #[test]
    fn short_post_has_no_new_fields() {
        let mut raw = vec![0x35, 4, 0x38, 0x00, 0x21];
        let mut post = vec![0u8; 0x22];
        post[0] = 0x38;
        raw.extend(post);
        let mut d = b"{U\x03raw[$U#l".to_vec();
        d.extend((raw.len() as u32).to_be_bytes());
        d.extend(raw);
        let s = parse(&d, true).unwrap();
        assert!(s.post[0].state_frame.is_none() && s.post[0].hitlag.is_none() && s.post[0].airborne.is_none());
    }
}

/// Whether `d` is a compressed `.slpz` (slpz crate, format version 0), judged by its 24-byte header and not the
/// extension: a `.slp` starts with the UBJSON `{U`, an `.slpz` with version 0 and six ascending section offsets
/// (event sizes, game start, metadata, compressed events) inside the file.
pub fn is_slpz(d: &[u8]) -> bool {
    if d.len() < 24 || d.starts_with(b"{U") {
        return false;
    }
    let w = |i: usize| u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]) as usize;
    w(0) == 0 && 24 <= w(4) && w(4) <= w(8) && w(8) <= w(12) && w(12) <= w(16) && w(16) <= d.len()
}

/// The largest event stream an `.slpz` may declare (the replay cap, `links::MAX_REPLAY_BYTES`): zstd's output buffer is
/// sized by this header field, so it is checked before anything is allocated.
pub const SLPZ_MAX_EVENTS: usize = 64 << 20;

/// Replay file bytes as `.slp` bytes: an `.slpz` is decompressed, anything else is returned unchanged. Every reader
/// of a replay file goes through this (or `read_replay`), so `.slpz` works wherever `.slp` does.
///
/// The slpz crate's own `decompress` indexes the event table and the decompressed stream with values from the file
/// (a 1-byte event table, a table size of 0, or a stream shorter than its event count abort the game), and reserves 32
/// times the file size. So the file is checked here first ([`slpz_header_ok`]) and the stream is rebuilt by
/// [`slpz_unorder`], which checks every count and offset; the output is byte-identical to the crate's for a valid file.
pub fn to_slp(d: Vec<u8>) -> Result<Vec<u8>, String> {
    if !is_slpz(&d) {
        return Ok(d);
    }
    let (sizes_at, start_at, meta_at, events_at, events_len) = slpz_header_ok(&d)?;
    let events = zstd::bulk::Decompressor::new()
        .and_then(|mut z| z.decompress(&d[events_at..], events_len))
        .map_err(|e| format!("slpz: decompression failed ({e})"))?;
    let sizes = slpz_event_sizes(&d[sizes_at..start_at]).ok_or("slpz: bad event table")?;
    // the .slp: raw header, its length (filled in below), event table, Game Start, the events, then the metadata
    let mut slp = Vec::with_capacity(15 + (meta_at - sizes_at) + events.len() + (events_at - meta_at));
    slp.extend_from_slice(b"{U\x03raw[$U#l");
    slp.extend_from_slice(&[0u8; 4]);
    slp.extend_from_slice(&d[sizes_at..meta_at]);
    slpz_unorder(&events, &sizes, &mut slp)?;
    let raw_len = u32::try_from(slp.len() - 15).map_err(|_| "slpz: too large")?;
    slp[11..15].copy_from_slice(&raw_len.to_be_bytes());
    slp.extend_from_slice(&d[meta_at..events_at]);
    Ok(slp)
}

/// The section offsets of an `.slpz` that [`is_slpz`] accepted, checked for the decoder: (event table, Game Start,
/// metadata, compressed events, declared event-stream size). The event table must hold its own size byte and whole
/// (command, u16 size) triples, and the declared stream must be within [`SLPZ_MAX_EVENTS`].
pub fn slpz_header_ok(d: &[u8]) -> Result<(usize, usize, usize, usize, usize), String> {
    if !is_slpz(d) {
        return Err("slpz: bad header".into());
    }
    let w = |i: usize| u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]) as usize;
    let (a, b, m, e, n) = (w(4), w(8), w(12), w(16), w(20));
    if b - a < 2 {
        return Err("slpz: event table too short".into());
    }
    let info = d[a + 1] as usize;
    // the size byte counts itself; the triples run to table offset `info` inclusive
    if info < 1 || (info - 1) % 3 != 0 || info >= b - a {
        return Err("slpz: bad event table size".into());
    }
    if n > SLPZ_MAX_EVENTS {
        return Err(format!("slpz: declares {} MB of events (the cap is {} MB)", n >> 20, SLPZ_MAX_EVENTS >> 20));
    }
    Ok((a, b, m, e, n))
}

/// Payload size per command byte from an `.slpz` event table (`0x35`, size, then triples); None when it is malformed.
fn slpz_event_sizes(t: &[u8]) -> Option<[u16; 256]> {
    let info = *t.get(1)? as usize;
    if info < 1 || (info - 1) % 3 != 0 {
        return None;
    }
    let mut sizes = [0u16; 256];
    for c in t.get(2..1 + info)?.chunks_exact(3) {
        sizes[c[0] as usize] = u16::from_be_bytes([c[1], c[2]]);
    }
    Some(sizes)
}

/// Appends the `.slp` event stream rebuilt from an `.slpz`'s decompressed events: a u32 event count, the command
/// bytes in order, then each command's payloads stored column by column. Every count, size and offset is checked:
/// a stream that does not add up is an error, never an out-of-bounds index.
fn slpz_unorder(b: &[u8], sizes: &[u16; 256], out: &mut Vec<u8>) -> Result<(), String> {
    let bad = || "slpz: bad event stream".to_string();
    let total = u32::from_be_bytes(b.get(0..4).ok_or_else(bad)?.try_into().unwrap()) as usize;
    let order = b.get(4..4usize.checked_add(total).ok_or_else(bad)?).ok_or_else(bad)?;
    let cols = &b[4 + total..];
    let mut counts = [0u64; 256];
    for &c in order {
        counts[c as usize] += 1;
    }
    // where each command's columns start; their sum must be exactly the column data
    let mut starts = [0u64; 256];
    let mut sum = 0u64;
    for i in 0..256 {
        starts[i] = sum;
        sum += sizes[i] as u64 * counts[i];
    }
    if sum != cols.len() as u64 {
        return Err(bad());
    }
    let at = out.len();
    out.try_reserve(total + cols.len()).map_err(|_| bad())?;
    out.resize(at + total + cols.len(), 0);
    let data = &mut out[at..];
    let mut done = [0u64; 256];
    let mut o = 0usize;
    for &c in order {
        let e = c as usize;
        let (size, stride, base) = (sizes[e] as usize, counts[e] as usize, (starts[e] + done[e]) as usize);
        data[o] = c;
        for j in 0..size {
            // base + j*stride < starts[e] + size*count <= cols.len(), as checked above
            data[o + 1 + j] = cols[base + j * stride];
        }
        done[e] += 1;
        o += 1 + size;
    }
    Ok(())
}

/// Reads a replay file (`.slp` or `.slpz`, by content) as `.slp` bytes. An online replay this engine wrote before the
/// first-frame fix (2026-12-04) is read as the fixed exporter writes it ([`repair_own_online`]).
pub fn read_replay(path: impl AsRef<std::path::Path>) -> std::io::Result<Vec<u8>> {
    let path = path.as_ref();
    let d = to_slp(std::fs::read(path)?).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{}: {e}", path.display())))?;
    Ok(match repair_own_online(&d) {
        Some(r) => {
            eprintln!("slp: {}: an online replay of this engine from before 2026-12-04: its Game Start seed and first frame are restored", path.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string()));
            r
        }
        None => d,
    })
}

/// murmur3's fmix32 (Slippi 3.20.0 SyncRNG, ssbm-asm e03af7f) and its inverse.
pub fn fmix32(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^ (h >> 16)
}
fn fmix32_inv(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7ED1_B41D); // 0xC2B2AE35^-1 mod 2^32
    h ^= (h >> 13) ^ (h >> 26);
    h = h.wrapping_mul(0xA5CB_9243); // 0x85EBCA6B^-1 mod 2^32
    h ^ (h >> 16)
}

/// An online `.slp` this engine's live exporter wrote before 2026-12-04, as the fixed exporter writes it; None for any
/// other file. Those files (Game Start major scene 8, our own `gameplayCodes` metadata) had two recording faults:
/// - the scene's first tick (Slippi frame -123, which the rollback session never runs) was not recorded, so every frame
///   was numbered one lower than Slippi Dolphin numbers it and playback ran one tick behind (Entry diverged at -119);
/// - Game Start was written before InitOnlinePlay's writes (gmvs `fn_8016E730`): the seed was the RNG state of the moment
///   instead of the match's rng_offset, and the match block lacked the online rules (friendly fire, +0x9, the item mask,
///   per player slot 0, spawn point = player index, CPU level 1). Fountain of Dreams' platforms then moved apart.
/// Both are recoverable: SyncRNG's seed at global frame g is fmix32(rotl(g, 16) + rng_offset), so the first recorded Frame
/// Start seed (global frame 1) gives rng_offset exactly, and the missing first tick ran on neutral pads from the state
/// the old first frame's pre-frames show. Its post-frames are copied from the next frame's (the fighters are frozen in
/// Entry; only the misc action-state timer and a state flag byte can differ there).
pub fn repair_own_online(d: &[u8]) -> Option<Vec<u8>> {
    let key = b"raw[$U#l";
    let at = d.windows(key.len()).position(|w| w == key)? + key.len();
    let n = u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize;
    let raw = d.get(at + 4..at + 4 + n)?;
    let tail = &d[at + 4 + n..];
    if gd_gameplay_codes(tail).is_none() || raw.first() != Some(&0x35) {
        return None;
    }
    let ps = *raw.get(1)? as usize;
    let mut sz = [0usize; 256];
    for k in 0..(ps - 1) / 3 {
        let q = 2 + 3 * k;
        sz[*raw.get(q)? as usize] = u16::from_be_bytes([*raw.get(q + 1)?, *raw.get(q + 2)?]) as usize;
    }
    let mut evs: Vec<&[u8]> = Vec::new();
    let mut p = 1 + ps;
    while p < raw.len() {
        let s = sz[raw[p] as usize];
        if s == 0 {
            return None;
        }
        evs.push(raw.get(p..p + 1 + s)?);
        p += 1 + s;
    }
    let frame = |e: &[u8]| i32::from_be_bytes(e[1..5].try_into().unwrap());
    let gs = evs.iter().position(|e| e[0] == 0x36)?;
    if evs[gs].get(gs::MAJOR_SCENE) != Some(&8) {
        return None;
    }
    let first = evs.iter().position(|e| e[0] == 0x3A)?;
    if frame(evs[first]) != -123 || evs[first].len() < 9 {
        return None;
    }
    let x = fmix32_inv(u32::from_be_bytes(evs[first][5..9].try_into().unwrap()));
    if x >> 16 != 1 {
        return None; // global frame 0 at -123: a fixed file (or not SyncRNG's form)
    }
    let off = x & 0xFFFF;
    let s0 = fmix32(off);
    let mut out: Vec<Vec<u8>> = Vec::with_capacity(evs.len() + 8);
    for (i, e) in evs.iter().enumerate() {
        let mut v = e.to_vec();
        if i == gs {
            v[gs::SEED..gs::SEED + 4].copy_from_slice(&off.to_be_bytes());
            let b = gs::INFO;
            v[b + 1] |= 0x01; // friendly fire
            v[b + 9] = 1;
            v[b + 0x20..b + 0x28].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xF8, 0, 0, 0, 0x0F]);
            for k in 0..2 {
                let o = b + 0x60 + 0x24 * k;
                v[o + 4] = 0; // slot
                v[o + 5] = k as u8; // spawn point
                v[o + 0xF] = 1; // CPU level
            }
        }
        if i == first {
            // the restored first tick: Frame Start, pre-frames on neutral pads, post-frames, Bookend
            let framed = |f: &[u8]| matches!(f[0], 0x37 | 0x38 | 0x3A | 0x3B | 0x3C) && f.len() >= 9;
            for f in evs[first..].iter().take_while(|f| f[0] != 0x3A || frame(f) == -123).filter(|f| framed(f) && frame(f) == -123) {
                let mut w = f.to_vec();
                match w[0] {
                    0x3A => {
                        w[5..9].copy_from_slice(&s0.to_be_bytes());
                        if w.len() >= 13 {
                            w[9..13].copy_from_slice(&0u32.to_be_bytes());
                        }
                    }
                    0x37 => {
                        w[7..11].copy_from_slice(&s0.to_be_bytes());
                        for (lo, hi) in [(0x19, 0x3C), (0x40, 0x43)] {
                            if let Some(r) = w.get_mut(lo..hi.min(f.len())) {
                                r.fill(0);
                            }
                        }
                    }
                    _ => {}
                }
                out.push(w);
            }
        }
        if matches!(v[0], 0x37 | 0x38 | 0x3A | 0x3B | 0x3C) && v.len() >= 5 {
            let f = frame(&v) + 1;
            v[1..5].copy_from_slice(&f.to_be_bytes());
            if v[0] == 0x3C && v.len() >= 9 {
                let l = i32::from_be_bytes(v[5..9].try_into().unwrap()) + 1;
                v[5..9].copy_from_slice(&l.to_be_bytes());
            }
            if v[0] == 0x3A && v.len() >= 13 {
                let c = u32::from_be_bytes(v[9..13].try_into().unwrap()) + 1;
                v[9..13].copy_from_slice(&c.to_be_bytes());
            }
        }
        out.push(v);
    }
    let mut r = raw[..1 + ps].to_vec();
    for e in &out {
        r.extend_from_slice(e);
    }
    let mut o = d[..at].to_vec();
    o.extend_from_slice(&(r.len() as u32).to_be_bytes());
    o.extend_from_slice(&r);
    let mut t = tail.to_vec();
    let lk = b"U\x09lastFramel";
    if let Some(i) = t.windows(lk.len()).position(|w| w == lk) {
        let j = i + lk.len();
        if let Some(b) = t.get_mut(j..j + 4) {
            let v = i32::from_be_bytes((&*b).try_into().unwrap()) + 1;
            b.copy_from_slice(&v.to_be_bytes());
        }
    }
    o.extend_from_slice(&t);
    Some(o)
}

/// `.slp` bytes as `.slpz` (compression level 3, the crate's default). Tests and the pack example; the engine only writes `.slp`.
pub fn compress_slp(slp: &[u8]) -> Result<Vec<u8>, String> {
    let mut c = slpz::Compressor::new(3).ok_or("slpz: no compressor")?;
    slpz::compress(&mut c, slp).map_err(|e| format!("slpz: {e:?}"))
}

#[cfg(test)]
mod slpz_tests {
    #[test]
    fn fmix32_inverse() {
        for x in [0u32, 1, 0x0001_6A86, 0xDEAD_BEEF, u32::MAX] {
            assert_eq!(super::fmix32_inv(super::fmix32(x)), x);
        }
    }

    use super::*;

    /// A minimal valid .slp: header, event payloads (0x35: 3 events), Game Start, one Pre-frame, Game End, metadata.
    fn tiny() -> Vec<u8> {
        let mut raw = vec![0x35, 10];
        for (c, n) in [(0x36u8, 4u16), (0x38, 3), (0x39, 1)] {
            raw.push(c);
            raw.extend_from_slice(&n.to_be_bytes());
        }
        raw.extend_from_slice(&[0x36, 1, 2, 3, 4, 0x38, 9, 8, 7, 0x39, 2]);
        let mut d = b"{U\x03raw[$U#l".to_vec();
        d.extend_from_slice(&(raw.len() as u32).to_be_bytes());
        d.extend_from_slice(&raw);
        d.extend_from_slice(b"U\x08metadata{U\x07startAtSU\x141970-01-01T00:00:00Z}}");
        d
    }

    #[test]
    fn slpz_round_trip() {
        let slp = tiny();
        assert!(!is_slpz(&slp));
        let z = compress_slp(&slp).expect("compress");
        assert!(is_slpz(&z));
        assert_eq!(to_slp(z).expect("decompress"), slp);
        assert_eq!(to_slp(slp.clone()).unwrap(), slp);
    }

    /// The same bytes the slpz crate's own decoder gives, for a valid file (ours replaces it for the checks).
    #[test]
    fn slpz_matches_crate_decoder() {
        let z = compress_slp(&tiny()).unwrap();
        let mut dc = slpz::Decompressor::new().unwrap();
        assert_eq!(to_slp(z.clone()).unwrap(), slpz::decompress(&mut dc, &z).unwrap());
    }

    /// An .slpz header with the given section offsets and declared event size, then `body` from byte 24.
    fn crafted(offs: [u32; 5], body: &[u8]) -> Vec<u8> {
        let mut d = 0u32.to_be_bytes().to_vec();
        for o in offs {
            d.extend_from_slice(&o.to_be_bytes());
        }
        d.extend_from_slice(body);
        d
    }

    /// Crafted .slpz files the crate's decoder aborts on (security audit M1) are errors here, not panics.
    #[test]
    fn crafted_slpz_is_an_error() {
        // a 1-byte event table (is_slpz accepts w(4)+1 == w(8))
        let d = crafted([24, 25, 25, 25, 0], &[0x35]);
        assert!(is_slpz(&d) && to_slp(d).is_err());
        // a table size of 0 (the crate computes (0 - 1) / 3)
        let d = crafted([24, 26, 26, 26, 0], &[0x35, 0]);
        assert!(to_slp(d).is_err());
        // a table size that runs past the table
        let d = crafted([24, 27, 27, 27, 0], &[0x35, 4, 0x36]);
        assert!(to_slp(d).is_err());
        // a declared event stream of 4 GiB
        let d = crafted([24, 26, 26, 26, u32::MAX], &[0x35, 1]);
        assert!(to_slp(d).unwrap_err().contains("cap"));
        // a stream that is not zstd
        let d = crafted([24, 26, 26, 26, 16], &[0x35, 1, 1, 2, 3, 4]);
        assert!(to_slp(d).is_err());
        // valid zstd whose stream is shorter than its count, or whose event count runs past it
        let table = [0x35u8, 4, 0x36, 0, 4];
        for stream in [vec![0u8, 1], vec![0, 0, 0, 9, 0x36], vec![0, 0, 0, 1, 0x36, 1, 2], vec![0xff, 0xff, 0xff, 0xff]] {
            let z = zstd::bulk::compress(&stream, 3).unwrap();
            let mut body = table.to_vec();
            body.extend_from_slice(&z);
            let e = (24 + table.len()) as u32;
            let d = crafted([24, e, e, e, stream.len() as u32], &body);
            assert!(to_slp(d).is_err(), "{stream:?}");
        }
    }

    #[test]
    fn slpz_garbage_is_not_slpz() {
        assert!(!is_slpz(&[0u8; 10]));
        assert!(!is_slpz(&[0u8; 40])); // version 0 but offsets below the header
        assert!(to_slp(b"not a replay".to_vec()).is_ok());
    }
}
