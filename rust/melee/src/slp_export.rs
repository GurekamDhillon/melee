//! Slippi `.slp` export of the matches `melee play` runs (`--slp FILE|auto`).
//!
//! Written from the public spec (project-slippi/slippi-wiki SPEC.md), Slippi 3.18.0 layout: Event Payloads, Game Start
//! (0x36, the Game Info Block encoded GameCube-style from the native `StartMeleeData`), per frame Frame Start (0x3A),
//! one Pre-Frame (0x37) and one Post-Frame (0x38) per fighter, Frame Bookend (0x3C), then Game End (0x39) and the
//! UBJSON `metadata` element. Which fields are faithful is listed in docs/rust-port/notes/net.md ("Slippi export").
//!
//! The events come from the fighter code's own replay hooks (`Replay_RecordInput` at the pre-frame point,
//! `Replay_TraceFighter` at the 3.x post-frame point) and the VS mode's `Replay_RecordMatch`; `begin_tick` /
//! `end_tick` around each engine tick group them into frames (the first tick with fighter input is frame -123). The
//! hooks see every simulated frame, so a run that rolls back cannot append them as they come:
//! - the Slippi-wire match ([`live_rollback`]) records live as Slippi Dolphin does: `begin_frame` / `end_frame` around
//!   each simulated frame (resimulations included) keep it pending under its session frame, a resimulation replacing
//!   it, and [`confirm`] moves the frames whose every input is final into the file, in order. Game End comes from the
//!   confirmed frames only;
//! - other netplay exports from its `.mrpl` playback (`play_net`).

use melee_engine::skins_host::{OwnSourceCK, ShownSourceCK};
use std::ffi::c_void;

const V: [u8; 4] = [3, 18, 0, 0];
const SZ_START: usize = 0x2F8;
const SZ_PRE: usize = 0x42;
const SZ_POST: usize = 0x54;
const SZ_FSTART: usize = 0xC;
const SZ_BOOK: usize = 8;
const SZ_END: usize = 6;
/// Message Splitter (0x10): a fixed 512-byte block, its used size (u16), the internal command (0x3D: Gecko List) and
/// the last-message flag
const SZ_SPLIT: usize = 0x204;

struct Pre {
    port: u8,
    fol: bool,
    ev: Vec<u8>,
}

/// A simulated frame of a rollback run, kept until its inputs are confirmed: its Frame Start seed, pre- and
/// post-frame events, and what the post-frames say per fighter (port, stocks, percent, internal char id).
struct Pending {
    seed: u32,
    pre: Vec<Pre>,
    post: Vec<Vec<u8>>,
    seen: Vec<(u8, u8, f32, u8)>,
    /// the match block's LRAS initiator after the frame (-1 unless the exit type is 7)
    lras: i8,
}

struct Match {
    raw: Vec<u8>,
    frame: i32,
    frames: u32,
    started: bool,
    seed_at_tick: u32,
    pads: [melee_types::PADStatus; 4],
    pre: Vec<Pre>,
    post: Vec<Vec<u8>>,
    /// per port: (internal char id -> frames) and the last stocks / percent seen
    chars: [Vec<(u8, u32)>; 4],
    last: [Option<(u8, f32)>; 4],
    present: [bool; 4],
    timer_secs: u32,
    timed: bool,
    start_at: String,
    /// rollback run: the session frame the match started on, the frames simulated but not yet confirmed, and the
    /// post-frame facts of the frame being simulated
    start_frame: i32,
    pending: std::collections::BTreeMap<i32, Pending>,
    seen: Vec<(u8, u8, f32, u8)>,
    /// the Game End's LRAS initiator as of the newest confirmed frame (a rollback run); None: read it at the end
    lras: Option<i8>,
    /// a rollback run: the session has run its first frame. Before it, the scene's first tick runs outside the session
    /// (play_net's hand-over after ARM_FRAMES, `EngineGame::slippi_pre_tick`) and is recorded as it runs: Slippi
    /// Dolphin's frame -123
    session_started: bool,
    /// the metadata `skins` key: (port 1-4, identity) of each port whose shown costume is a shareable sourced skin
    skins: Vec<(u8, melee_engine::skins_host::SkinSource)>,
    workshop: [Option<String>; 4],
    mixes: Vec<(u8, [u32; 5])>,
    /// The form of a stage that stood in for the stage of the Game Start (`stage_forms`).
    form: Option<[u8; 8]>,
}

pub struct Exporter {
    /// `auto` (`MELEE_SLP_DIR`, default Replays, /Game_<time>.slp) or a path (a second match gets `-2` before the extension, and so on)
    spec: String,
    played_on: String,
    names: [String; 4],
    m: Option<Match>,
    count: u32,
    pub written: Vec<String>,
    /// The Gecko List (0x3D) body: the codes the disc itself boots with (`codes.gct`, which m-ex loads at boot and the
    /// engine's m-ex port runs), F0 terminator included. Empty: the disc carries no code list and the engine runs no
    /// Gecko codes, so no list is written (a 3.x file without one, as before Slippi 2.0).
    gecko: Vec<u8>,
    /// a rollback run recorded live (`live_rollback`), the session frame being simulated, and whether the match is
    /// over (`stop`: no frame after it is taken)
    rb: bool,
    cur: i32,
    stopped: bool,
    /// armed only for desync diagnostics (`arm_for_desync`): the match is written only if a hard desync was seen
    desync_only: bool,
    desynced: bool,
    /// the online players' identities written into the open match's file (Game Start and metadata)
    ids: Option<OnlineIds>,
}

/// The online players' Slippi identities by port (display name, connect code, uid) and the match id and game number, as
/// matchmaking or the select gave them: `MELEE_SLIPPI_IDS` (port order, tab-separated, each `name\x1Fcode\x1Fuid`),
/// `MELEE_SLIPPI_MATCH_ID`, the game of `MELEE_SLIPPI_SET`. They go into the player's own .slp where Slippi Dolphin
/// writes them (SendGameInfo: display names, connect codes, uids, match id, game number; metadata `names`); never logged.
struct OnlineIds {
    name: [String; 4],
    code: [String; 4],
    uid: [String; 4],
    match_id: String,
    game: u32,
}

fn online_ids() -> Option<OnlineIds> {
    // the select's handoff (completed with the login's and the opponent's codes), else matchmaking's own list
    let v = ["MELEE_SLIPPI_IDS", "MELEE_SLIPPI_MM_IDS"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))?;
    let mut ids = OnlineIds { name: Default::default(), code: Default::default(), uid: Default::default(), match_id: std::env::var("MELEE_SLIPPI_MATCH_ID").unwrap_or_default(), game: 0 };
    for (p, e) in v.split('\t').take(4).enumerate() {
        let mut f = e.split('\u{1F}');
        ids.name[p] = f.next().unwrap_or("").to_string();
        ids.code[p] = f.next().unwrap_or("").to_string();
        ids.uid[p] = f.next().unwrap_or("").to_string();
    }
    // the set's game (MELEE_SLIPPI_SET `mode;opp;game`); a game outside a set is the first
    ids.game = game_number(std::env::var("MELEE_SLIPPI_SET").ok().as_deref());
    Some(ids)
}

/// The Game Start game number (1-based, as Slippi's: it counts up inside one match id) of a `MELEE_SLIPPI_SET` value
/// `mode;opp;index`, where `index` is the set's game INDEX (0: the first, `slippi_css_host::rematch_env` adds one per
/// game). Reading the index as the number (with a floor of 1) wrote game 1 twice: indices 0 and 1 both became 1, so
/// the site matched a set's second game to its first by game key. No set value: a lone game, number 1.
fn game_number(set: Option<&str>) -> u32 {
    set.and_then(|s| s.split(';').nth(2)?.parse::<u32>().ok()).map_or(1, |i| i.saturating_add(1))
}

/// Slippi Dolphin's ConvertStringForGame (the display name into the match state, 15 characters, 31 bytes): Shift-JIS,
/// ASCII punctuation as its fullwidth form; letters, digits and the space stay one byte. Zero padded, as the field is.
fn game_text(s: &str, out: &mut [u8]) {
    let mut b: Vec<u8> = Vec::new();
    for c in s.chars().take(15) {
        match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | ' ' => b.push(c as u8),
            c if c.is_ascii() => {
                if let Some(w) = sjis_punct(c) {
                    b.extend_from_slice(&w.to_be_bytes());
                }
            }
            c => b.extend_from_slice(&sjis_char(c)),
        }
    }
    let n = b.len().min(out.len() - 1);
    out[..n].copy_from_slice(&b[..n]);
}

/// Slippi Dolphin's ConvertConnectCodeForGame: the '#' as Shift-JIS fullwidth (81 94), 10 bytes.
fn code_text(s: &str, out: &mut [u8]) {
    let mut b: Vec<u8> = Vec::new();
    for c in s.bytes() {
        if c == b'#' {
            b.extend_from_slice(&[0x81, 0x94]);
        } else {
            b.push(c);
        }
    }
    let n = b.len().min(out.len() - 1);
    out[..n].copy_from_slice(&b[..n]);
}

/// The fullwidth Shift-JIS form Dolphin's convertNarrowSpecialShiftJIS gives ASCII punctuation.
fn sjis_punct(c: char) -> Option<u16> {
    const T: &[(char, u16)] = &[
        ('!', 0x8149), ('"', 0x8168), ('#', 0x8194), ('$', 0x8190), ('%', 0x8193), ('&', 0x8195), ('\'', 0x8166), ('(', 0x8169),
        (')', 0x816a), ('*', 0x8196), ('+', 0x817b), (',', 0x8143), ('-', 0x817c), ('.', 0x8144), ('/', 0x815e), (':', 0x8146),
        (';', 0x8147), ('<', 0x8183), ('=', 0x8181), ('>', 0x8184), ('?', 0x8148), ('@', 0x8197), ('[', 0x816d), ('\\', 0x815f),
        (']', 0x816e), ('^', 0x814f), ('_', 0x8151), ('`', 0x814d), ('{', 0x816f), ('|', 0x8162), ('}', 0x8170), ('~', 0x8160),
    ];
    T.iter().find(|t| t.0 == c).map(|t| t.1)
}

/// One non-ASCII character in Shift-JIS (code page 932, as Dolphin's UTF8ToSHIFTJIS); nothing when it has no form there.
#[cfg(windows)]
fn sjis_char(c: char) -> Vec<u8> {
    extern "system" {
        fn WideCharToMultiByte(cp: u32, flags: u32, w: *const u16, wn: i32, out: *mut u8, on: i32, def: *const u8, used: *mut i32) -> i32;
    }
    let mut w = [0u16; 2];
    let ws = c.encode_utf16(&mut w);
    let mut o = [0u8; 8];
    let mut used = 0i32;
    // SAFETY: valid buffers of the given lengths
    let n = unsafe { WideCharToMultiByte(932, 0, ws.as_ptr(), ws.len() as i32, o.as_mut_ptr(), o.len() as i32, core::ptr::null(), &mut used) };
    if n <= 0 || used != 0 {
        return Vec::new();
    }
    o[..n as usize].to_vec()
}
#[cfg(not(windows))]
fn sjis_char(_c: char) -> Vec<u8> {
    Vec::new()
}

/// The exporter, made once on the system heap: a rollback load rewinds the statics and the game arena (the snapshot), so
/// the static only holds this never-changing pointer and every entry point allocates under `SysScope`, where the
/// events of the frames already played survive the rewind.
static mut EXP: *mut Exporter = core::ptr::null_mut();

#[allow(static_mut_refs)]
fn exp() -> Option<&'static mut Exporter> {
    unsafe { EXP.as_mut() }
}

/// Slippi online mode: the seed SyncRNG gave the frame that just ran (Slippi's Frame Start event records the seed after
/// SyncRNG, ahead of every draw of the frame: a 3.20.0 console replay's first frame holds fmix32(rotl(0, 16) +
/// rng_offset)). The tick-start seed is the previous frame's last draw, not that. None offline.
fn online_frame_seed() -> Option<u32> {
    let st = melee_core::slippi_online::state()?;
    let g = unsafe { melee_modes::tu::gmscene::gm_80479D58.unk_8 } as u32;
    Some(st.seed(g.wrapping_sub(1)))
}

fn seed_now() -> u32 {
    let st = melee_runtime::tu::random::global::state();
    unsafe { *melee_runtime::tu::random::HSD_RandCurrentSeed(st) }
}

fn put32(v: &mut [u8], o: usize, x: u32) {
    v[o..o + 4].copy_from_slice(&x.to_be_bytes());
}
fn putf(v: &mut [u8], o: usize, x: f32) {
    put32(v, o, x.to_bits());
}

/// The Game Info Block (312 bytes, GameCube layout) from the native `StartMeleeData`.
pub fn game_info(sm: &melee_types::StartMeleeData) -> Vec<u8> {
    let r = &sm.rules;
    let mut g = vec![0u8; 0x138];
    g[0..6].copy_from_slice(&r.bf_0); // Game Bitfields 1-4 and the two bytes after them, already in GC order
    g[6] = r.x6;
    g[7] = r.x7;
    g[8] = r.is_teams;
    g[9] = r.x9;
    g[0xA] = r.xA;
    g[0xB] = r.item_freq as u8;
    g[0xC] = r.sd_penalty as u8;
    g[0xD] = r.xD;
    g[0xE..0x10].copy_from_slice(&r.stkind.to_be_bytes());
    put32(&mut g, 0x10, r.time_limit);
    g[0x14] = r.x14;
    put32(&mut g, 0x18, r.x18);
    g[0x20..0x28].copy_from_slice(&r.x20.to_be_bytes()); // Item Spawn Bitfields 1-5 are bytes 0x23..0x27
    put32(&mut g, 0x28, r.it_kind as u32);
    putf(&mut g, 0x2C, r.x2C);
    putf(&mut g, 0x30, r.x30);
    putf(&mut g, 0x34, r.game_speed);
    for (i, p) in sm.players.iter().enumerate() {
        let b = 0x60 + 0x24 * i;
        // the console writes the external character id; the engine's own kind for an m-ex fighter (0x22 + its slot) is
        // not one, so it goes out as the disc's external id (MxDt.dat), as Akaneia's console records it
        let ck = if p.ckind > 25 && melee_engine::mex_host::on() { melee_engine::mex_host::PortCKindToExt(p.ckind as i32) as u8 } else { p.ckind as u8 };
        // a skin costume goes out as the retail colour it stands in for: the event bytes never carry a skin index (skins
        // everywhere Task 7; the skin itself is in the metadata `skins` key)
        let color = melee_engine::skins_host::RetailColorCK(p.ckind as i32, p.color as i32).clamp(0, 255) as u8;
        let head = [ck, p.slot_type, p.stocks as u8, color, p.slot, p.spawn_pos as u8, p.spawn_dir as u8, p.sub_color, p.handicap as u8, p.team, p.nametag, p.xB];
        g[b..b + 12].copy_from_slice(&head);
        g[b + 0xC..b + 0xE].copy_from_slice(&p.bf_c);
        g[b + 0xE] = p.cpu_kind;
        g[b + 0xF] = p.cpu_level;
        g[b + 0x10..b + 0x12].copy_from_slice(&p.damage.to_be_bytes());
        g[b + 0x12..b + 0x14].copy_from_slice(&p.damage1.to_be_bytes());
        g[b + 0x14..b + 0x16].copy_from_slice(&p.hp.to_be_bytes());
        putf(&mut g, b + 0x18, p.attack_ratio);
        putf(&mut g, b + 0x1C, p.defense_ratio);
        putf(&mut g, b + 0x20, p.model_scale);
    }
    g
}

/// ISO 8601 UTC from the system clock.
pub(crate) fn iso_now() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let (days, s) = (t.div_euclid(86400), t.rem_euclid(86400));
    // civil from days (H. Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

fn ub_key(o: &mut Vec<u8>, k: &str) {
    o.push(b'U');
    o.push(k.len() as u8);
    o.extend_from_slice(k.as_bytes());
}
fn ub_str(o: &mut Vec<u8>, s: &str) {
    o.extend_from_slice(b"SU");
    o.push(s.len().min(255) as u8);
    o.extend_from_slice(&s.as_bytes()[..s.len().min(255)]);
}
/// The `stageForm` metadata entry: the form of a stage that the match was on.
pub fn form_of(slp: &[u8]) -> Option<[u8; 8]> {
    let key = b"U\tstageFormSU\x10";
    let at = slp.windows(key.len()).rposition(|w| w == key)? + key.len();
    crate::stage_forms::named(std::str::from_utf8(slp.get(at..at + 16)?).ok()?)
}

/// The `simView` metadata entry of a .slp this port wrote (None: a console / Dolphin replay, or an older export).
pub fn sim_view_of(slp: &[u8]) -> Option<u32> {
    let key = b"UsimView";
    let at = slp.windows(key.len()).rposition(|w| w == key)? + key.len();
    let s = slp.get(at..)?;
    if s.get(..2)? != b"SU" {
        return None;
    }
    let n = *s.get(2)? as usize;
    melee_engine::view::parse_sim_view(std::str::from_utf8(s.get(3..3 + n)?).ok()?)
}

/// Before a .slp's match boots (slpcheck, golden --slp): its recorded sim view, or none (the C recordings' fixed
/// view, as before) for a replay that names none.
pub fn apply_sim_view(slp: &[u8]) {
    let v = sim_view_of(slp);
    melee_engine::view::set_sim_view(v.unwrap_or(melee_engine::view::SIM_UNSET));
    if let Some(v) = v {
        eprintln!("slp: sim view {} (from the metadata)", melee_engine::view::encode_sim_view(v));
    }
}

fn ub_i32(o: &mut Vec<u8>, v: i32) {
    o.push(b'l');
    o.extend_from_slice(&v.to_be_bytes());
}
fn ub_i64(o: &mut Vec<u8>, v: i64) {
    o.push(b'L');
    o.extend_from_slice(&v.to_be_bytes());
}

/// What `of` says of a costume of a character, for the ones the ports show at Game Start (the player's own pick, a peer's
/// skin shown here, an override): (port 1-4, that).
fn shown<T>(sm: &melee_types::StartMeleeData, of: impl Fn(i32, i32) -> Option<T>) -> Vec<(u8, T)> {
    sm.players
        .iter()
        .enumerate()
        .take(4)
        .filter(|(_, p)| p.slot_type != 3)
        .filter_map(|(i, p)| of(p.ckind as i32, p.color as i32).map(|s| (i as u8 + 1, s)))
        .collect()
}

/// The metadata `skins` key: an array of `{"port": 1-4, "nucleus_mod", "nucleus_file", "sha256": "<hex>",
/// ["partner_file", "partner_sha256": "<hex>"]}` (the partner pair only when there is one: amendment A1). Nothing when
/// `skins` is empty.
pub(crate) fn write_skins_key(o: &mut Vec<u8>, skins: &[(u8, melee_engine::skins_host::SkinSource)]) {
    if skins.is_empty() {
        return;
    }
    ub_key(o, "skins");
    o.push(b'[');
    for (port, s) in skins {
        o.push(b'{');
        ub_key(o, "port");
        ub_i32(o, *port as i32);
        ub_key(o, "nucleus_mod");
        ub_i64(o, s.nucleus_mod);
        ub_key(o, "nucleus_file");
        ub_i64(o, s.nucleus_file);
        ub_key(o, "sha256");
        ub_str(o, &s.hex());
        if let Some(p) = s.partner {
            ub_key(o, "partner_file");
            ub_i64(o, p.nucleus_file);
            ub_key(o, "partner_sha256");
            ub_str(o, &melee_engine::skins_host::hex32(&p.sha256));
        }
        o.push(b'}');
    }
    o.push(b']');
}

/// The metadata `mixes` key, for the ports that show a mix of our outfits: arrays of six i32, the port (1-4) and the Nucleus
/// post of the outfit in each slot of the wardrobe (0: the fighter's own).
fn write_mixes_key(o: &mut Vec<u8>, mixes: &[(u8, [u32; 5])]) {
    if mixes.is_empty() {
        return;
    }
    ub_key(o, "mixes");
    o.push(b'[');
    for (port, posts) in mixes {
        o.push(b'[');
        ub_i32(o, *port as i32);
        posts.iter().for_each(|p| ub_i32(o, *p as i32));
        o.push(b']');
    }
    o.push(b']');
}

/// A .slp's metadata `mixes` key as [`write_mixes_key`] writes it, up to the first thing that isn't.
pub fn mixes_of(slp: &[u8]) -> Vec<(u8, [u32; 5])> {
    let key = b"U\x05mixes[";
    let Some(at) = slp.windows(key.len()).rposition(|w| w == key) else { return Vec::new() };
    let mix = |b: &[u8]| {
        let (b, end) = b.strip_prefix(b"[")?.split_at(30);
        let mut n = [0; 6];
        for (n, b) in n.iter_mut().zip(b.chunks(5)) {
            *n = u32::from_be_bytes(b.strip_prefix(b"l")?.try_into().ok()?);
        }
        let [port, posts @ ..] = n;
        (end == b"]" && (1..=4).contains(&port)).then_some((port as u8, posts))
    };
    slp[at + key.len()..].chunks_exact(32).map_while(mix).collect()
}

/// FX1 in ordinary UBJSON strings; their content is capped independently for every port.
fn write_workshop(o: &mut Vec<u8>, ports: &[Option<String>; 4]) {
    if ports.iter().all(Option::is_none) {
        return;
    }
    ub_key(o, "workshopFx");
    o.push(b'[');
    for port in ports {
        if let Some(fx) = port {
            o.push(b'S');
            ub_i32(o, fx.len() as i32);
            o.extend_from_slice(fx.as_bytes());
        } else {
            o.push(b'Z');
        }
    }
    o.push(b']');
}

fn workshop_of(slp: &[u8]) -> [Option<String>; 4] {
    use melee_data::slp_conform::{metadata_of, Ub};
    let mut ports = [const { None }; 4];
    if let Some(Ub::Obj(keys)) = metadata_of(slp) {
        if let Some((_, Ub::Arr(entries))) = keys.into_iter().find(|(key, _)| key == "workshopFx") {
            if entries.len() == ports.len() {
                for (port, entry) in ports.iter_mut().zip(entries) {
                    if let Ub::Str(fx) = entry {
                        if fx.len() <= melee_net::slippi::MAX_WORKSHOP_BYTES {
                            *port = Some(fx);
                        }
                    }
                }
            }
        }
    }
    ports
}

pub fn apply_workshop(slp: &[u8]) {
    let ports = workshop_of(slp);
    melee_engine::own_fx::begin_match(ports.each_ref().map(|p| p.as_deref()), None);
}

/// Disc-free integration check for the FX1 wire, the Slippi metadata, and per-port fallback.
pub fn check_workshop() -> Result<(), String> {
    use melee_engine::own_fx::{clear_match, recorded_effects};
    use melee_gx::own_fx::cards::encode_seed;
    use melee_net::slippi::{SkinsMsg, MAX_WORKSHOP_BYTES};

    let kind = melee_types::Ft_Kind_Fox;
    let first = format!("1:{kind}:-,234cd43437b2b64544f2a204,-,-,-,-,-");
    let payload = |seed: &str| format!("{first}:{seed},,,,");
    let blue = payload(&encode_seed("fx 1\ndisk 0.4\nfill back 1 1")?);
    // A synthetic comment puts this valid seed above the ENet MTU.
    let green = payload(&encode_seed(&format!("fx 1\ndisk 0.8\nfill back 1 1\n# {}", "a".repeat(6000)))?);
    crate::skin_exchange::check_workshop_link(&blue, &green)?;
    let invalid = payload(&format!("FX1:{}", "61".repeat(8193)));
    let fallback = format!("{}:,,,,", first.replace("d434", "d404"));
    let msg = SkinsMsg { version: 2, port: 1, character: 2, colour: 0, skin: None, mix: [7, 0, 0, 0, 0], fx: Some(green.clone()), props: None };
    let wire = msg.encode();
    if SkinsMsg::decode(&wire) != Some(msg.clone())
        || SkinsMsg::decode(&wire[..wire.len() - 1]).is_none_or(|m| m.fx.is_some() || m.mix != msg.mix) {
        return Err("FX1 must round-trip without changing the legacy skin data".into());
    }

    let file = |ports| {
        let mut slp = b"{U\x03raw[$U#l\0\0\0\x01\x35U\x08metadata{".to_vec();
        write_workshop(&mut slp, &ports);
        slp.extend_from_slice(b"}}");
        slp
    };
    let normal = file([Some(blue.clone()), Some(green.clone()), Some(invalid), Some("x".repeat(MAX_WORKSHOP_BYTES + 1))]);
    apply_workshop(&normal);
    let restored = std::array::from_fn(|i| recorded_effects(i as u8, 2));
    // A legacy replay opens after the custom one without carrying its ports over.
    apply_workshop(&file([None, None, None, None]));
    let clean = (0..4).all(|i| recorded_effects(i, 2).is_none());
    clear_match();
    if restored != [Some(blue), Some(green), Some(fallback), None] || !clean {
        return Err("FX1 replay ports, invalid-program fallback or cleanup did not round-trip".into());
    }
    println!("PASS FX1 wire, replay metadata, per-port isolation and fallback");
    Ok(())
}

/// A .slp's metadata `skins` key (this port's own), parsed strictly: (port 1-4, identity). Empty for a file without it
/// or with a malformed one.
pub fn skins_of(slp: &[u8]) -> Vec<(u8, melee_engine::skins_host::SkinSource)> {
    use melee_engine::skins_host::{PartnerSource, SkinSource};
    let key = b"U\x05skins[";
    let Some(at) = slp.windows(key.len()).rposition(|w| w == key) else { return Vec::new() };
    let mut i = at + key.len();
    let mut out = Vec::new();
    let b = slp;
    // a value: 'U' u8, 'i' i8, 'I' i16, 'l' i32, 'L' i64, "SU" + len string
    let num = |i: &mut usize| -> Option<i64> {
        let t = *b.get(*i)?;
        let (n, v) = match t {
            b'U' => (1, *b.get(*i + 1)? as i64),
            b'i' => (1, *b.get(*i + 1)? as i8 as i64),
            b'I' => (2, i16::from_be_bytes(b.get(*i + 1..*i + 3)?.try_into().ok()?) as i64),
            b'l' => (4, i32::from_be_bytes(b.get(*i + 1..*i + 5)?.try_into().ok()?) as i64),
            b'L' => (8, i64::from_be_bytes(b.get(*i + 1..*i + 9)?.try_into().ok()?)),
            _ => return None,
        };
        *i += 1 + n;
        Some(v)
    };
    let text = |i: &mut usize| -> Option<String> {
        if b.get(*i..*i + 2)? != b"SU" {
            return None;
        }
        let n = *b.get(*i + 2)? as usize;
        let s = std::str::from_utf8(b.get(*i + 3..*i + 3 + n)?).ok()?.to_string();
        *i += 3 + n;
        Some(s)
    };
    let key_at = |i: &mut usize| -> Option<String> {
        if *b.get(*i)? != b'U' {
            return None;
        }
        let n = *b.get(*i + 1)? as usize;
        let s = std::str::from_utf8(b.get(*i + 2..*i + 2 + n)?).ok()?.to_string();
        *i += 2 + n;
        Some(s)
    };
    loop {
        match b.get(i) {
            Some(b']') => return out,
            Some(b'{') => i += 1,
            _ => return Vec::new(),
        }
        let (mut port, mut m, mut f, mut sha, mut pf, mut psha) = (None, None, None, None, None, None);
        loop {
            if b.get(i) == Some(&b'}') {
                i += 1;
                break;
            }
            let Some(k) = key_at(&mut i) else { return Vec::new() };
            let ok = match k.as_str() {
                "port" => num(&mut i).map(|v| port = Some(v)).is_some(),
                "nucleus_mod" => num(&mut i).map(|v| m = Some(v)).is_some(),
                "nucleus_file" => num(&mut i).map(|v| f = Some(v)).is_some(),
                "partner_file" => num(&mut i).map(|v| pf = Some(v)).is_some(),
                "sha256" => text(&mut i).map(|v| sha = SkinSource::parse_hex(&v)).is_some(),
                "partner_sha256" => text(&mut i).map(|v| psha = SkinSource::parse_hex(&v)).is_some(),
                // a later key this build does not know: a number or a string, skipped
                _ => num(&mut i).is_some() || text(&mut i).is_some(),
            };
            if !ok {
                return Vec::new();
            }
        }
        let partner = match (pf, psha) {
            (Some(file), Some(sha256)) => Some(PartnerSource { nucleus_file: file, sha256 }),
            (None, None) => None,
            _ => continue,
        };
        // ids from 1: a local skin (0) is never written, so never read
        if let (Some(p @ 1..=4), Some(m @ 1..), Some(f @ 1..), Some(sha)) = (port, m, f, sha) {
            out.push((p as u8, SkinSource { nucleus_mod: m, nucleus_file: f, sha256: sha, partner }));
        }
    }
}

impl Exporter {
    fn path_for(&mut self) -> String {
        self.count += 1;
        if self.spec == "auto" {
            let t = iso_now().replace([':', '-'], "");
            let t = t.trim_end_matches('Z');
            let dir = std::env::var("MELEE_SLP_DIR").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "Replays".into());
            let base = format!("{dir}/Game_{t}");
            let mut p = format!("{base}.slp");
            let mut k = 2;
            while std::path::Path::new(&p).exists() {
                p = format!("{base}-{k}.slp");
                k += 1;
            }
            p
        } else if self.count == 1 {
            self.spec.clone()
        } else {
            let p = std::path::Path::new(&self.spec);
            let stem = p.file_stem().map_or("game".into(), |s| s.to_string_lossy().to_string());
            let ext = p.extension().map_or("slp".into(), |s| s.to_string_lossy().to_string());
            p.with_file_name(format!("{stem}-{}.{ext}", self.count)).to_string_lossy().to_string()
        }
    }

    fn start(&mut self, sm: &melee_types::StartMeleeData, seed: u32) {
        let mut raw = vec![0x35, 1 + 3 * 7];
        for (c, s) in [(0x36u8, SZ_START), (0x37, SZ_PRE), (0x38, SZ_POST), (0x39, SZ_END), (0x3A, SZ_FSTART), (0x3C, SZ_BOOK), (0x10, SZ_SPLIT)] {
            raw.push(c);
            raw.extend_from_slice(&(s as u16).to_be_bytes());
        }
        let mut ev = vec![0u8; 1 + SZ_START];
        ev[0] = 0x36;
        ev[1..5].copy_from_slice(&V);
        let gi = game_info(sm);
        ev[5..5 + 0x138].copy_from_slice(&gi);
        put32(&mut ev, 0x13D, seed);
        // controller fixes (dashback / shield drop words per port, 1 = UCF) and Frozen PS (0x1A2): what this engine
        // plays with, i.e. the UCF mode (`--codes ucf`, else the `ucf` setting) and the frozen-stage codes
        let ucf = (melee_fighter::platform::Ucf_OfflineMode() == 84) as u32;
        for p in 0..4 {
            put32(&mut ev, 0x141 + 8 * p, ucf);
            put32(&mut ev, 0x145 + 8 * p, ucf);
        }
        ev[0x1A2] = melee_core::codes::on(melee_core::codes::FROZEN_PS | melee_core::codes::FROZEN_STAGES) as u8;
        ev[0x1A3] = 2; // minor scene
        // major scene: VS mode, or 8 (online) in Slippi online mode, so playback overwrites each frame's seed from its
        // Frame Start event as SyncRNG did
        ev[0x1A4] = if melee_core::slippi_online::state().is_some() { 8 } else { 2 };
        ev[0x2BD] = 1; // English
        // the online players' Slippi identities, where SendGameInfo writes them from the match state (online only)
        let ids = if melee_core::slippi_online::state().is_some() { online_ids() } else { None };
        if let Some(ids) = ids.as_ref() {
            for p in 0..4 {
                if gi[0x61 + 0x24 * p] != 0 {
                    continue; // SendGameInfo: only players whose status is human
                }
                game_text(&ids.name[p], &mut ev[0x1A5 + 31 * p..0x1A5 + 31 * (p + 1)]);
                code_text(&ids.code[p], &mut ev[0x221 + 10 * p..0x221 + 10 * (p + 1)]);
                let u = ids.uid[p].as_bytes();
                let n = u.len().min(28);
                ev[0x249 + 29 * p..0x249 + 29 * p + n].copy_from_slice(&u[..n]);
            }
            let m = ids.match_id.as_bytes();
            let n = m.len().min(50);
            ev[0x2BE..0x2BE + n].copy_from_slice(&m[..n]);
            put32(&mut ev, 0x2F1, ids.game);
        }
        raw.extend_from_slice(&ev);
        // the Slippi spectator feed (slippi_spectate.rs): the game's start, then each group as the file gets it
        crate::slippi_spectate::start_game();
        crate::slippi_spectate::write(&raw);
        // the Gecko List right after Game Start, in 512-byte Message Splitter blocks, as Slippi Dolphin writes it
        let chunks: Vec<&[u8]> = self.gecko.chunks(512).collect();
        for (k, c) in chunks.iter().enumerate() {
            let mut b = vec![0u8; 1 + SZ_SPLIT];
            b[0] = 0x10;
            b[1..1 + c.len()].copy_from_slice(c);
            b[0x201..0x203].copy_from_slice(&(c.len() as u16).to_be_bytes());
            b[0x203] = 0x3D;
            b[0x204] = (k + 1 == chunks.len()) as u8;
            crate::slippi_spectate::write(&b);
            raw.extend_from_slice(&b);
        }
        // live relay output (live_out.rs): every byte `raw` gets goes out as it is appended (Gecko List included)
        crate::live_out::game_start(&raw);
        // a ladder game pushed live to the site (ladder_live.rs; it decides whether this game is): the human players'
        // connect codes and Slippi's match id say which game this is
        match ids.as_ref() {
            Some(ids) => {
                let codes: Vec<String> = (0..4).filter(|&p| gi[0x61 + 0x24 * p] == 0 && !ids.code[p].is_empty()).map(|p| ids.code[p].clone()).collect();
                crate::ladder_live::game_start(&raw, &codes, &ids.match_id);
            }
            None => crate::ladder_live::game_start(&raw, &[], ""),
        }
        let mut present = [false; 4];
        for (i, p) in present.iter_mut().enumerate() {
            *p = gi[0x61 + 0x24 * i] != 3;
        }
        let timed = gi[0] & 3 == 2;
        let mix = |ck, color| OwnSourceCK(ck, color).map(|s| crate::stage_looks::posts(&s)).filter(|p| *p != [0; 5]);
        let workshop = std::array::from_fn(|i| {
            present[i].then(|| melee_engine::own_fx::recorded_effects(i as u8, sm.players[i].ckind as u8)).flatten()
        });
        self.ids = ids;
        self.m = Some(Match { raw, frame: -124, present, timer_secs: sm.rules.time_limit, timed, start_at: iso_now(), started: false, seed_at_tick: 0, pads: [melee_types::PADStatus::zeroed(); 4], pre: Vec::new(), post: Vec::new(), chars: Default::default(), last: [None; 4], frames: 0, start_frame: self.cur, pending: Default::default(), seen: Vec::new(), lras: None, session_started: false, skins: shown(sm, ShownSourceCK), mixes: shown(sm, mix), form: melee_engine::swaps::form(), workshop });
        // a ladder set's game: the local port's skin report (skin_report.rs, amendment A7 §1), queued for the ladder
        // thread; nothing here touches the network
        let set = crate::ladder_client::current_set();
        if set != 0 {
            let shown = self.m.as_ref().map(|m| m.skins.clone()).unwrap_or_default();
            let players: [crate::skin_report::StartPlayer; 4] = std::array::from_fn(|i| {
                let b = 0x60 + 0x24 * i;
                crate::skin_report::StartPlayer {
                    present: gi[b + 1] != 3,
                    character: gi[b],
                    colour: gi[b + 3],
                    skin: shown.iter().find(|(p, s)| *p as usize == i + 1 && !s.is_ours()).map(|(_, s)| crate::skin_report::ReportSkin {
                        nucleus_mod: s.nucleus_mod,
                        nucleus_file: s.nucleus_file,
                        sha256: s.sha256,
                        partner: s.partner.map(|p| (p.nucleus_file, p.sha256)),
                    }),
                }
            });
            let ids = if melee_core::slippi_online::state().is_some() { online_ids() } else { None };
            let stage = u16::from_be_bytes([gi[0xE], gi[0xF]]);
            let r = crate::skin_report::at_game_start(
                set,
                crate::ladder_client::peek_game_no(set),
                melee_core::slippi_online::local_port(),
                &players,
                ids.as_ref().map(|i| i.match_id.as_str()),
                ids.as_ref().map(|i| i.game),
                seed,
                stage,
            );
            if let Some(r) = r {
                crate::ladder_client::report_skin(r);
            }
        }
    }

    /// The file's bytes for the match `m` (Game End appended to `m.raw`; `spectate`: also tells the spectator feed).
    fn encode(&self, m: &mut Match, quit: bool, spectate: bool) -> Vec<u8> {
        // Game End: GAME! when one fighter (or none) has stocks left, TIME! when a timed match ran its clock, else no contest
        let alive: Vec<usize> = (0..4).filter(|&p| m.present[p] && m.last[p].map_or(false, |l| l.0 > 0)).collect();
        let method = if alive.len() <= 1 {
            2
        } else if !quit && m.timed && m.frames as u64 >= (m.timer_secs as u64) * 60 + 123 {
            1
        } else {
            7
        };
        let mut order: Vec<usize> = (0..4).filter(|&p| m.present[p]).collect();
        order.sort_by(|&a, &b| {
            let (sa, pa) = m.last[a].unwrap_or((0, 0.0));
            let (sb, pb) = m.last[b].unwrap_or((0, 0.0));
            sb.cmp(&sa).then(pa.partial_cmp(&pb).unwrap_or(std::cmp::Ordering::Equal))
        });
        let mut place = [-1i8; 4];
        for (k, &p) in order.iter().enumerate() {
            place[p] = k as i8;
        }
        // Slippi's Game End carries who quit (an L+R+A+Start quit-out, or Slippi's own end on a Hard desync): the match
        // block's pauser when the exit type is 7, else -1
        // (the quit-out's own frame is the file's last, or one past it: the match block as the game ended says who quit when
        // no recorded frame has it yet)
        let lras = if method == 7 { Some(m.lras.unwrap_or(-1)).filter(|&l| l >= 0).unwrap_or_else(melee_fighter::slippi_online::lras_initiator) } else { -1 };
        let end = [0x39, method, lras as u8, place[0] as u8, place[1] as u8, place[2] as u8, place[3] as u8];
        m.raw.extend_from_slice(&end);
        // the ladder live push gets the end whether or not the spectator feeds do (a no-op for a game it does not push)
        crate::ladder_live::game_end(&end);
        if spectate {
            crate::live_out::game_end(&end);
            crate::slippi_spectate::write(&end);
            crate::slippi_spectate::end_game(false);
        }
        let mut o = b"{U\x03raw[$U#l".to_vec();
        o.extend_from_slice(&(m.raw.len() as u32).to_be_bytes());
        o.extend_from_slice(&m.raw);
        ub_key(&mut o, "metadata");
        o.push(b'{');
        ub_key(&mut o, "startAt");
        ub_str(&mut o, &m.start_at);
        ub_key(&mut o, "lastFrame");
        ub_i32(&mut o, m.frame);
        ub_key(&mut o, "players");
        o.push(b'{');
        for p in 0..4 {
            if !m.present[p] {
                continue;
            }
            ub_key(&mut o, &p.to_string());
            o.push(b'{');
            ub_key(&mut o, "characters");
            o.push(b'{');
            for (c, n) in &m.chars[p] {
                ub_key(&mut o, &c.to_string());
                ub_i32(&mut o, *n as i32);
            }
            o.push(b'}');
            ub_key(&mut o, "names");
            o.push(b'{');
            ub_key(&mut o, "netplay");
            // an online match: the display name and connect code, as Slippi Dolphin's metadata names them
            match self.ids.as_ref() {
                Some(ids) => {
                    ub_str(&mut o, &ids.name[p]);
                    ub_key(&mut o, "code");
                    ub_str(&mut o, &ids.code[p]);
                }
                None => ub_str(&mut o, &self.names[p]),
            }
            o.push(b'}');
            o.push(b'}');
        }
        o.push(b'}');
        // the opt-in gameplay codes (melee_core::codes): word (hex, `:limit` with LGL) and names; our own key
        let (cw, cl) = (melee_core::codes::word(), melee_core::codes::lgl_limit());
        ub_key(&mut o, "gameplayCodes");
        ub_str(&mut o, &melee_core::codes::encode(cw, cl));
        ub_key(&mut o, "gameplayCodesNames");
        ub_str(&mut o, &melee_core::codes::describe(cw, cl));
        // the session's sim view (melee_engine view.rs; our own key): slpcheck / golden --slp replay with it
        if let Some(v) = melee_engine::view::sim_view() {
            ub_key(&mut o, "simView");
            ub_str(&mut o, &melee_engine::view::encode_sim_view(v));
        }
        // the skins shown (skins everywhere Task 7; our own keys, Slippi readers skip them): omitted when none
        write_skins_key(&mut o, &m.skins);
        write_workshop(&mut o, &m.workshop);
        write_mixes_key(&mut o, &m.mixes);
        if let Some(id) = m.form {
            ub_key(&mut o, "stageForm");
            ub_str(&mut o, &crate::stage_forms::name(id));
        }
        ub_key(&mut o, "playedOn");
        ub_str(&mut o, &self.played_on);
        o.push(b'}');
        o.push(b'}');
        o
    }

    fn end_match(&mut self, quit: bool) {
        let Some(mut m) = self.m.take() else { return };
        if !m.started {
            crate::slippi_spectate::end_game(false);
            return;
        }
        // an exporter armed only for desync diagnostics keeps the match when a hard desync was seen, else drops it
        if self.desync_only && !self.desynced {
            if crate::live_out::online_port().is_some() {
                // the Slippi online feed (live_out.rs) had the game's start and frames: it gets its Game End too
                let o = self.encode(&mut m, quit, true);
                keep_for_ladder(&o, self.rb);
            } else {
                if crate::ladder_client::in_set() || (self.rb && crate::cfg::flag("save_my_replays", true)) {
                    // a ladder set's game or an opted-in online game: kept for upload, written or not
                    let o = self.encode(&mut m, quit, false);
                    keep_for_ladder(&o, self.rb);
                }
                crate::slippi_spectate::end_game(false);
            }
            return;
        }
        let o = self.encode(&mut m, quit, true);
        keep_for_ladder(&o, self.rb);
        if self.spec.is_empty() {
            // the live relay output's exporter (live_out.rs) with no --slp: nothing to write
            return;
        }
        let path = self.path_for();
        if let Some(d) = std::path::Path::new(&path).parent().filter(|d| !d.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(d);
        }
        match std::fs::write(&path, &o) {
            Ok(()) => {
                eprintln!("gw: slp: {} frames ({}..{}) written to {path}", m.frames, -123, m.frame);
                self.written.push(path);
            }
            Err(e) => eprintln!("gw: slp: {path}: {e}"),
        }
    }
}

/// `--slp FILE|auto`: install the hooks (before the engine boots). `played_on` goes to the metadata (`playedOn`).
pub fn install(spec: &str, played_on: &str, names: [String; 4]) {
    use melee_fighter::platform::hook as h;
    unsafe {
        let _s = melee_engine::arena::SysScope::enter();
        EXP = Box::into_raw(Box::new(Exporter { spec: spec.to_string(), played_on: played_on.to_string(), names, m: None, count: 0, written: Vec::new(), gecko: Vec::new(), rb: false, cur: 0, stopped: false, desync_only: false, desynced: false, ids: None }));
        melee_modes::tu::gmvs::ext::hook::Replay_RecordMatch = Some(record_match);
        h::Replay_RecordInput = Some(record_input);
        h::Replay_Tracing = Some(|| exp().map_or(0, |x| x.m.is_some() as i32));
        h::Replay_TraceAtProcMap = Some(|| 0);
        h::Replay_TraceFighter = Some(trace_fighter);
    }
}

/// The disc the match boots: its own Gecko code list (`codes.gct` at the disc root, `00D0C0DE 00D0C0DE` header, the
/// codes, an `F0000000 00000000` terminator; an m-ex disc such as Akaneia loads it at boot) becomes the replay's Gecko
/// List, header dropped, exactly as the disc carries it. Nothing is added or filtered: a disc without the file (vanilla)
/// leaves the list empty.
pub fn set_disc(iso: &str) {
    let _s = melee_engine::arena::SysScope::enter();
    let Some(x) = exp() else { return };
    x.gecko.clear();
    let Ok(mut g) = melee_engine::gcm::Gcm::open(iso) else { return };
    let Ok(b) = g.read_vanilla("codes.gct") else { return };
    if b.len() < 16 || b[0..8] != [0x00, 0xD0, 0xC0, 0xDE, 0x00, 0xD0, 0xC0, 0xDE] {
        return;
    }
    let body = &b[8..];
    // the codes up to and including the terminator line (the file may be padded after it)
    let n = melee_data::slp::gecko_codes(body).iter().map(|c| 8 * (1 + c.lines as usize)).sum::<usize>();
    let end = (n + 8).min(body.len());
    x.gecko = body[..end].to_vec();
    eprintln!("gw: slp: Gecko List from the disc's codes.gct: {} codes, {} bytes", melee_data::slp::gecko_codes(&x.gecko).len(), x.gecko.len());
}

/// The last finished online match's bytes while a ladder set is on (ladder_client::game_over takes them).
/// A SysStatic: off the rollback image (a load never rewinds its buffer).
static LADDER_LAST: melee_engine::arena::SysStatic<Option<Vec<u8>>> = melee_engine::arena::SysStatic::new(|| None);
static CORPUS_LAST: melee_engine::arena::SysStatic<Option<Vec<u8>>> = melee_engine::arena::SysStatic::new(|| None);

fn keep_for_ladder(o: &[u8], online: bool) {
    if crate::ladder_client::in_set() {
        LADDER_LAST.with(|l| *l = Some(o.to_vec()));
    } else if online && crate::cfg::flag("save_my_replays", true) {
        CORPUS_LAST.with(|l| *l = Some(o.to_vec()));
    }
}

/// The match [`keep_for_ladder`] kept, once.
pub fn take_ladder_match() -> Option<Vec<u8>> {
    LADDER_LAST.with(Option::take)
}

/// The non-ladder online match [`keep_for_ladder`] kept for corpus upload, once.
pub fn take_corpus_match() -> Option<Vec<u8>> {
    CORPUS_LAST.with(Option::take)
}

pub fn active() -> bool {
    exp().is_some()
}

fn record_match(sm: *mut c_void, seed: u32) {
    let _s = melee_engine::arena::SysScope::enter();
    let Some(x) = exp() else { return };
    // a resimulation of the frame the match started on starts it again: the open match is replaced, not written
    if x.rb && x.m.as_ref().is_some_and(|m| x.cur <= m.start_frame) {
        x.m = None;
    }
    x.end_match(true);
    // FN_ShouldRecord (Recording/ShouldRecord.asm): Slippi records VS, online, Target Test and Home-Run games, never the
    // title screen's attract demo (four CPUs, the VS scene of GM_OPENING_MV)
    if unsafe { melee_modes::tu::gm_1A3F::gm_GetCurrentGameMode() } == melee_types::GM_OPENING_MV as u8 {
        return;
    }
    let sm = unsafe { &*(sm as *const melee_types::StartMeleeData) };
    x.start(sm, seed);
}

#[allow(clippy::too_many_arguments)]
fn record_input(port: i32, fol: i32, lx: f32, ly: f32, cx: f32, cy: f32, t: f32, b: u32, action: i32, x: f32, y: f32, facing: f32, pct: f32) {
    let _s = melee_engine::arena::SysScope::enter();
    let Some(m) = exp().and_then(|e| e.m.as_mut()) else { return };
    if !(0..4).contains(&port) {
        return;
    }
    if !exp().is_some_and(|x| x.rb) && m.pre.iter().any(|p| p.port == port as u8 && p.fol == (fol != 0)) {
        // this fighter's second pre-frame in one engine tick (the scene loop ran two logic frames): close the first
        flush_frame(m);
        m.seed_at_tick = seed_now();
    }
    let pad = m.pads[port as usize];
    let mut ev = vec![0u8; 1 + SZ_PRE];
    ev[0] = 0x37;
    ev[5] = port as u8;
    ev[6] = (fol != 0) as u8;
    put32(&mut ev, 0x7, seed_now());
    ev[0xB..0xD].copy_from_slice(&(action as u16).to_be_bytes());
    putf(&mut ev, 0xD, x);
    putf(&mut ev, 0x11, y);
    putf(&mut ev, 0x15, facing);
    putf(&mut ev, 0x19, lx);
    putf(&mut ev, 0x1D, ly);
    putf(&mut ev, 0x21, cx);
    putf(&mut ev, 0x25, cy);
    putf(&mut ev, 0x29, t);
    put32(&mut ev, 0x2D, b);
    // the controller this frame: GC pad button bits are the spec's Physical Buttons
    ev[0x31..0x33].copy_from_slice(&(pad.button & 0x1F7F).to_be_bytes());
    putf(&mut ev, 0x33, (pad.triggerLeft as f32 / 140.0).min(1.0));
    putf(&mut ev, 0x37, (pad.triggerRight as f32 / 140.0).min(1.0));
    ev[0x3B] = pad.stickX as u8;
    putf(&mut ev, 0x3C, pct);
    ev[0x40] = pad.stickY as u8;
    ev[0x41] = pad.substickX as u8;
    ev[0x42] = pad.substickY as u8;
    m.pre.push(Pre { port: port as u8, fol: fol != 0, ev });
}

#[allow(clippy::too_many_arguments)]
fn trace_fighter(port: i32, fol: i32, ck: i32, action: i32, x: f32, y: f32, facing: f32, pct: f32, stocks: i32, ax: f32, ay: f32, kx: f32, ky: f32, gx: f32) {
    let _s = melee_engine::arena::SysScope::enter();
    let Some(m) = exp().and_then(|e| e.m.as_mut()) else { return };
    if !(0..4).contains(&port) || m.pre.is_empty() {
        return;
    }
    let mut ev = vec![0u8; 1 + SZ_POST];
    ev[0] = 0x38;
    ev[5] = port as u8;
    ev[6] = (fol != 0) as u8;
    ev[7] = ck as u8;
    ev[8..10].copy_from_slice(&(action as u16).to_be_bytes());
    putf(&mut ev, 0xA, x);
    putf(&mut ev, 0xE, y);
    putf(&mut ev, 0x12, facing);
    putf(&mut ev, 0x16, pct);
    ev[0x20] = 6; // last hit by: none (overwritten below)
    ev[0x21] = stocks as u8;
    putf(&mut ev, 0x35, ax);
    putf(&mut ev, 0x39, ay);
    putf(&mut ev, 0x3D, kx);
    putf(&mut ev, 0x41, ky);
    putf(&mut ev, 0x45, gx);
    let g = if fol != 0 { melee_fighter::player::get_entity_at_index(port, 1) } else { melee_fighter::player::get_entity(port) };
    unsafe {
        if !g.is_null() && !(*g).user_data.is_null() {
            let fp = &*((*g).user_data as *const melee_types::Fighter);
            putf(&mut ev, 0x1A, fp.shield_health);
            ev[0x1E] = fp.x208C as u8;
            ev[0x1F] = fp.x2090 as u8;
            let src = fp.dmg.x18c4_source_ply;
            ev[0x20] = if (0..4).contains(&src) { src as u8 } else { 6 };
            putf(&mut ev, 0x22, fp.cur_anim_frame);
            putf(&mut ev, 0x2B, *(&fp.mv as *const _ as *const f32));
            ev[0x2F] = (fp.ground_or_air != melee_types::GA_Ground) as u8;
            ev[0x30..0x32].copy_from_slice(&(fp.coll_data.floor.index as u16).to_be_bytes());
            ev[0x32] = (fp.co_attrs.max_jumps - fp.x1968_jumpsUsed as i32).max(0) as u8;
            ev[0x34] = fp.x198C.clamp(0, 2) as u8;
            putf(&mut ev, 0x49, fp.dmg.x195c_hitlag_frames);
            put32(&mut ev, 0x4D, fp.anim_id as u32);
        }
    }
    if fol == 0 {
        m.seen.push((port as u8, stocks as u8, pct, ck as u8));
    }
    m.post.push(ev);
}

/// A post-frame's facts into the match totals (the leader only): stocks and percent at the end, frames per character.
fn note_seen(m: &mut Match, seen: &[(u8, u8, f32, u8)]) {
    for &(port, stocks, pct, ck) in seen {
        m.last[port as usize] = Some((stocks, pct));
        let ch = &mut m.chars[port as usize];
        match ch.iter_mut().find(|c| c.0 == ck) {
            Some(c) => c.1 += 1,
            None => ch.push((ck, 1)),
        }
    }
}

/// The Slippi-wire match records live from its rollback session (see the module doc). Call after `install`, and at each
/// online match's start in a run that also plays offline matches ([`live_end`] after it).
pub fn live_rollback() {
    if let Some(x) = exp() {
        x.rb = true;
        x.stopped = false;
        eprintln!("gw: slp: live from the rollback session's confirmed frames");
    }
}

/// The online match of a menus run is over: its file was written at `stop`; offline matches record per tick again.
pub fn live_end() {
    let _s = melee_engine::arena::SysScope::enter();
    if let Some(x) = exp().filter(|x| x.rb) {
        x.end_match(true);
        x.rb = false;
        x.stopped = false;
    }
}

/// Before a rollback run's simulated frame (`frame`: its session frame, resimulations included): its controllers and
/// the seed it starts from.
pub fn begin_frame(frame: i32, pads: &[melee_types::PADStatus; 4]) {
    let _s = melee_engine::arena::SysScope::enter();
    let Some(x) = exp().filter(|x| x.rb && !x.stopped) else { return };
    x.cur = frame;
    if let Some(m) = x.m.as_mut() {
        m.session_started = true;
        m.pads = *pads;
        m.seed_at_tick = seed_now();
        m.pre.clear();
        m.post.clear();
        m.seen.clear();
    }
}

/// After a rollback run's simulated frame: it waits under its session frame until confirmed (a resimulation of it
/// replaces it).
pub fn end_frame() {
    let _s = melee_engine::arena::SysScope::enter();
    let Some(x) = exp().filter(|x| x.rb && !x.stopped) else { return };
    let cur = x.cur;
    let Some(m) = x.m.as_mut() else { return };
    if m.pre.is_empty() {
        return;
    }
    let p = Pending { seed: online_frame_seed().unwrap_or(m.seed_at_tick), pre: std::mem::take(&mut m.pre), post: std::mem::take(&mut m.post), seen: std::mem::take(&mut m.seen), lras: melee_fighter::slippi_online::lras_initiator() };
    m.pending.insert(cur, p);
}

/// A rollback run's frames through `upto` (the session's confirmed frame: every input final) go into the file, in
/// order; frames after it stay pending.
pub fn confirm(upto: i32) {
    let _s = melee_engine::arena::SysScope::enter();
    let Some(m) = exp().filter(|x| x.rb && !x.stopped).and_then(|x| x.m.as_mut()) else { return };
    while let Some(e) = m.pending.first_entry() {
        if *e.key() > upto {
            break;
        }
        let p = e.remove();
        note_seen(m, &p.seen);
        m.seed_at_tick = p.seed;
        m.lras = Some(p.lras);
        m.pre = p.pre;
        m.post = p.post;
        flush_frame(m);
    }
}

/// A rollback run whose match has started but whose session has not run a frame yet: the scene's first tick runs now,
/// outside the session, and is recorded per tick (it is never rolled back).
fn pre_session(x: &Exporter) -> bool {
    !x.stopped && x.m.as_ref().is_some_and(|m| !m.session_started)
}

/// Before an engine tick: the controllers and the RNG seed the tick starts from (the Frame Start seed).
pub fn begin_tick(pads: &[melee_types::PADStatus; 4]) {
    let _s = melee_engine::arena::SysScope::enter();
    if exp().is_some_and(|x| x.rb && !pre_session(x)) {
        return; // a live (rollback) match: begin_frame / end_frame
    }
    if let Some(m) = exp().and_then(|e| e.m.as_mut()) {
        m.pads = *pads;
        m.seed_at_tick = seed_now();
        m.pre.clear();
        m.post.clear();
    }
}

/// After an engine tick: a tick that ran the fighters is one Slippi frame; leaving the match scene ends the file.
pub fn end_tick(in_match: bool) {
    let _s = melee_engine::arena::SysScope::enter();
    if exp().is_some_and(|x| x.rb && !pre_session(x)) {
        return;
    }
    let Some(x) = exp() else { return };
    let Some(m) = x.m.as_mut() else { return };
    let seen = std::mem::take(&mut m.seen);
    note_seen(m, &seen);
    if m.pre.is_empty() {
        if m.started && !in_match {
            x.end_match(false);
        }
        return;
    }
    if let Some(s) = online_frame_seed() {
        m.seed_at_tick = s;
    }
    flush_frame(m);
}

/// The buffered events as one Slippi frame (Frame Start, pre-frames, post-frames, Bookend).
fn flush_frame(m: &mut Match) {
    if m.pre.is_empty() {
        return;
    }
    m.started = true;
    let at = m.raw.len();
    m.frame += 1;
    m.frames += 1;
    let f = m.frame as u32;
    let mut fs = vec![0u8; 1 + SZ_FSTART];
    fs[0] = 0x3A;
    put32(&mut fs, 1, f);
    put32(&mut fs, 5, m.seed_at_tick);
    put32(&mut fs, 9, m.frames - 1);
    m.raw.extend_from_slice(&fs);
    // the spec's order: every pre-frame (port order, leader before follower), then every post-frame
    let mut pre = std::mem::take(&mut m.pre);
    pre.sort_by_key(|p| (p.port, p.fol));
    for mut p in pre {
        put32(&mut p.ev, 1, f);
        m.raw.extend_from_slice(&p.ev);
    }
    let mut post = std::mem::take(&mut m.post);
    post.sort_by_key(|e| (e[5], e[6]));
    for mut e in post {
        put32(&mut e, 1, f);
        m.raw.extend_from_slice(&e);
    }
    let mut bk = [0u8; 1 + SZ_BOOK];
    bk[0] = 0x3C;
    put32(&mut bk, 1, f);
    put32(&mut bk, 5, f);
    m.raw.extend_from_slice(&bk);
    crate::live_out::frame_events(&m.raw[at..]);
    crate::ladder_live::frame_events(&m.raw[at..]);
    crate::slippi_spectate::write(&m.raw[at..]);
}

/// A rollback run's match is over (the frame cap, the scene's end, the link's end): the frames confirmed so far are the
/// file, written at once; the session goes on a moment for the peer (and confirms everything once it has left), none of
/// that is taken.
pub fn stop() {
    let _s = melee_engine::arena::SysScope::enter();
    if let Some(x) = exp().filter(|x| x.rb && !x.stopped) {
        x.stopped = true;
        if let Some(m) = x.m.as_mut() {
            m.pending.clear();
        }
        // written now, Game End included, as Slippi Dolphin closes the file when the game ends: the process may be
        // closed during the linger that follows
        x.end_match(true);
    }
}

/// The run ends: a match still open is written as a no contest.
pub fn finish() -> Vec<String> {
    let _s = melee_engine::arena::SysScope::enter();
    match exp() {
        Some(x) => {
            x.end_match(true);
            x.written.clone()
        }
        None => Vec::new(),
    }
}

/// A Slippi-wire match with no `--slp`: record it live anyway (the frames stay in memory) so a desync can be captured
/// (`desynccap`: `snapshot_bytes`). Nothing is written by the exporter itself unless `save_on_desync` is used. On by
/// default; `MELEE_DESYNC_CAPTURE=0` turns it off. Does nothing when an exporter is installed already.
pub fn arm_for_desync(iso: Option<&str>) {
    if active() || !crate::desynccap::enabled() {
        return;
    }
    install("auto", "network", ["P1".into(), "P2".into(), "P3".into(), "P4".into()]);
    if let Some(i) = iso {
        set_disc(i);
    }
    live_rollback();
    if let Some(x) = exp() {
        x.desync_only = true;
    }
}

/// True while a rollback run records live (`live_rollback`): the loops that drive `begin_frame` / `end_frame` /
/// `confirm` check it.
pub fn rb_active() -> bool {
    exp().is_some_and(|x| x.rb && !x.stopped)
}

/// The match so far (the frames confirmed up to now, Game End appended) as .slp bytes, built in memory: no file, no
/// effect on the recording, which goes on. None when nothing was recorded yet.
pub fn snapshot_bytes() -> Option<Vec<u8>> {
    let _s = melee_engine::arena::SysScope::enter();
    let x = exp()?;
    let mut m = x.m.take()?;
    if !m.started {
        x.m = Some(m);
        return None;
    }
    let keep = m.raw.len();
    let o = x.encode(&mut m, true, false);
    m.raw.truncate(keep);
    x.m = Some(m);
    Some(o)
}

/// The frames the live recording holds so far (confirmed), for the report: (frames written, last Slippi frame number).
pub fn recorded_frames() -> Option<(u32, i32)> {
    exp()?.m.as_ref().map(|m| (m.frames, m.frame))
}

#[cfg(test)]
mod game_number_tests {
    use super::game_number;
    use super::{mixes_of, skins_of, ub_key, ub_str, write_mixes_key, write_skins_key};

    // ---- the metadata `skins` key (skins everywhere Task 7) ----

    fn src(n: u8, partner: bool) -> melee_engine::skins_host::SkinSource {
        melee_engine::skins_host::SkinSource {
            nucleus_mod: 12816,
            nucleus_file: 7000 + n as i64,
            sha256: [n; 32],
            partner: partner.then_some(melee_engine::skins_host::PartnerSource { nucleus_file: 8000 + n as i64, sha256: [n ^ 0x55; 32] }),
        }
    }
    /// A tiny well-formed .slp: Event Payloads + Game Start + Game End, then a metadata block with `extra` inside.
    fn file_with(extra: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut raw = vec![0x35, 7, 0x36, 0x01, 0xA0, 0x39, 0x00, 0x06];
        let mut gs = vec![0x36, 3, 14, 0, 0];
        gs.resize(1 + 0x1A0, 0);
        raw.extend_from_slice(&gs);
        raw.extend_from_slice(&[0x39, 2, 0xFF, 0, 1, 2, 3]);
        let mut o = b"{U\x03raw[$U#l".to_vec();
        o.extend_from_slice(&(raw.len() as u32).to_be_bytes());
        o.extend_from_slice(&raw);
        ub_key(&mut o, "metadata");
        o.push(b'{');
        ub_key(&mut o, "startAt");
        ub_str(&mut o, "2026-12-12T00:00:00Z");
        o.extend_from_slice(extra);
        ub_key(&mut o, "playedOn");
        ub_str(&mut o, "gd-melee");
        o.push(b'}');
        o.push(b'}');
        (o, raw)
    }

    #[test]
    fn skins_key_written_for_sourced_ports() {
        let skins = vec![(1u8, src(1, false)), (4u8, src(2, true))];
        let mut k = Vec::new();
        write_skins_key(&mut k, &skins);
        let (f, _) = file_with(&k);
        assert_eq!(skins_of(&f), skins);
        // partner pair only with a partner
        let s = String::from_utf8_lossy(&k);
        assert_eq!(s.matches("partner_file").count(), 1);
        // a local skin in a file is not this build's: not read
        let mut k = Vec::new();
        write_skins_key(&mut k, &[(1, melee_engine::skins_host::SkinSource::local([7; 32], None)), skins[1]]);
        assert_eq!(skins_of(&file_with(&k).0), skins[1..]);
    }

    #[test]
    fn no_key_when_none() {
        let mut k = Vec::new();
        write_skins_key(&mut k, &[]);
        assert!(k.is_empty());
        let (f, _) = file_with(&k);
        assert!(skins_of(&f).is_empty() && !f.windows(5).any(|w| w == b"skins"));
    }

    #[test]
    fn metadata_parses_with_stock_reader() {
        let mut k = Vec::new();
        write_skins_key(&mut k, &[(2, src(3, true))]);
        let (with, raw_a) = file_with(&k);
        let (without, raw_b) = file_with(&[]);
        // the event bytes are the same with and without skins; only the metadata differs
        assert_eq!(raw_a, raw_b);
        for f in [&with, &without] {
            let p = melee_data::slp::parse(f, false).expect("the stock reader takes the file");
            assert!(p.info.is_some());
        }
        // a malformed key (a port out of range, a short hash) yields nothing rather than a guess
        let bad = String::from_utf8_lossy(&k).replace(&melee_engine::skins_host::hex32(&[3; 32]), "abc").into_bytes();
        let (f, _) = file_with(&bad);
        assert!(skins_of(&f).is_empty());
    }

    /// The replay's own skins can't keep it from playing: no mods folder set, and a file with nothing but the key.
    #[test]
    fn a_replays_skins_never_stop_it() {
        let _one = crate::skin_exchange::tests::REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        let t = crate::nucleus::installed::tests::Tmp::new("replay-skins");
        let mut k = Vec::new();
        write_skins_key(&mut k, &[(1, src(1, false))]);
        let ask = |bytes: &[u8], args: &[&str]| {
            let file = t.0.join("a.slp");
            std::fs::write(&file, bytes).unwrap();
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            crate::skin_map::apply_args_or_metadata(&args, &file.to_string_lossy(), true, true)
        };
        assert!(!matches!(ask(&file_with(&k).0, &[]), Some(Err(_))));
        assert_eq!(ask(&k, &[]), None);
        assert!(matches!(ask(&k, &["--skins", "map.json"]), Some(Err(_))), "a map that was asked for");
    }

    /// A replay writes nothing for the skins it names: one the player removed, whose file is still in the cache, stays
    /// removed, and one that is off stays off.
    #[test]
    fn a_replay_puts_no_skin_back() {
        let _one = crate::skin_exchange::tests::REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        let t = crate::nucleus::installed::tests::Tmp::new("replay-back");
        let dat = crate::skin_store::tests::costume_of("Fox", "Gr", 10);
        let s = melee_engine::skins_host::SkinSource { nucleus_mod: 7, nucleus_file: 8, sha256: melee_data::sysfiles::sha256(&dat), partner: None };
        let cached = t.0.join(".skins/cache").join(&s.hex()[..2]).join(format!("{}.dat", s.hex()));
        std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
        std::fs::write(&cached, &dat).unwrap();
        let on = "# mine\nother  # a note\n\n";
        t.put("enabled.txt", on);
        let mut k = Vec::new();
        write_skins_key(&mut k, &[(1, s)]);
        let file = t.0.join("a.slp");
        std::fs::write(&file, file_with(&k).0).unwrap();
        let args = ["--mods".to_string(), t.0.to_string_lossy().into_owned()];
        let id = crate::skin_store::mod_id(&s);
        for off in [false, true] {
            if off {
                t.put(&format!("{id}/mod.json"), r#"{"kind":"skin"}"#);
            }
            assert_eq!(crate::skin_map::apply_args_or_metadata(&args, &file.to_string_lossy(), true, true), Some(Ok(vec![])));
            assert_eq!(melee_engine::skins_host::PortOverride(0), None, "the port keeps its own colours");
            assert_eq!(std::fs::read_to_string(t.0.join("enabled.txt")).unwrap(), on);
            assert_eq!(t.0.join(&id).exists(), off);
        }
    }

    #[test]
    fn mixes_go_in_and_come_out_beside_the_skins() {
        let mixes = [(1, [17739, 0, 0, 17735, 0]), (4, [0, 17740, 0, 0, 0])];
        let (mut both, mut none) = (Vec::new(), Vec::new());
        write_skins_key(&mut both, &[(2, src(3, true))]);
        write_mixes_key(&mut both, &mixes);
        write_mixes_key(&mut none, &[]);
        let (f, _) = file_with(&both);
        assert_eq!((mixes_of(&f), skins_of(&f)), (mixes.to_vec(), vec![(2, src(3, true))]));
        assert!(melee_data::slp::parse(&f, false).is_ok_and(|p| p.info.is_some()), "the stock reader takes the file");
        assert!(none.is_empty() && mixes_of(&file_with(&none).0).is_empty());
        // damaged: a port that there isn't, and a file that ends in the middle
        let mut k = Vec::new();
        write_mixes_key(&mut k, &[mixes[0], (5, [17739; 5]), mixes[1]]);
        assert_eq!(mixes_of(&file_with(&k).0), mixes[..1]);
        assert!(mixes_of(&k[..30]).is_empty());
    }

    /// The Dec 6 ladder test: a Direct set's second game (index 1) carried game number 1 again.
    #[test]
    fn a_sets_game_numbers_count_up_from_one() {
        assert_eq!(game_number(Some("5;PEAC#463;0")), 1);
        assert_eq!(game_number(Some("5;PEAC#463;1")), 2);
        assert_eq!(game_number(Some("5;PEAC#463;2")), 3);
        assert_eq!(game_number(None), 1);
        assert_eq!(game_number(Some("")), 1);
        assert_eq!(game_number(Some("5;PEAC#463;x")), 1);
    }
}
