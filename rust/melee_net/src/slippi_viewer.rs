//! A headless Slippi broadcast viewer: the part of the Slippi Launcher's Spectate page that receives broadcasts from
//! Slippi's broadcast WebSocket and writes each game as a growing `.slp`, without the Launcher, a window, a GPU or an
//! ISO. The ladder server runs it (`melee slippi-viewer`) in place of a signed-in Launcher with Spectate Remote
//! Control. Written from the behaviour of the Launcher's `src/broadcast/spectate_manager.ts` and slippi-js's
//! `SlpFileWriter` / `SlpFile` / `SlpStream` (notes: docs/rust-port/notes/net.md, "Slippi broadcast viewer").
//!
//! The protocol, as the Launcher speaks it (one WebSocket, subprotocol `spectate-protocol`, request headers
//! `api-version: 2` and `authorization: Bearer <Firebase ID token>`):
//! - client `{"type":"list-broadcasts"}` -> server `{"type":"list-broadcasts-resp","broadcasts":[{"id","name",
//!   "broadcaster":{"name","uid"}}]}`: the broadcasts sent to this viewer;
//! - client `{"type":"watch-broadcast","broadcastId":ID[,"startCursor":C]}` -> server `{"type":"events",
//!   "broadcastId":ID,"cursor":C,"events":[{"type":"start_game"|"game_event"|"end_game","payload":"<base64>",..}]}`;
//!   `cursor` is the server's position after these events: a reconnect sends it back as `startCursor`;
//! - client `{"type":"close-broadcast","broadcastId":ID}` stops one.
//!
//! [`SlpWriter`] turns the `game_event` payloads into files exactly as slippi-js's `SlpFileWriter` does (a file per
//! Message Sizes event, whole events only, the raw length and the metadata written when the game ends); [`Viewer`] is
//! the protocol state without a socket; [`run`] is the connection loop (reconnect with backoff, resume by cursor).
//!
//! The token is read from a file on every (re)connect and never logged.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::slippi_mm::{quote, Json, Target, Ws, READ_TIMED_OUT};
use crate::slippi_token::{permission_warning, RefreshConfig, Tick, Tokens};
use crate::yougame_relay::unb64;

// ---------------------------------------------------------------------------------------------------------------
// Time (UTC; std has no time zone)

/// Days since 1970-01-01 -> (year, month, day) (the proleptic Gregorian calendar).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn parts(t: SystemTime) -> (i64, u32, u32, u32, u32, u32, u32) {
    let ms = t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let (secs, milli) = (ms.div_euclid(1000), ms.rem_euclid(1000) as u32);
    let (y, mo, d) = civil(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400) as u32;
    (y, mo, d, s / 3600, s / 60 % 60, s % 60, milli)
}

/// JavaScript's `Date.prototype.toISOString`: `2026-12-05T01:02:03.456Z` (the metadata `startAt`).
pub fn iso_ms(t: SystemTime) -> String {
    let (y, mo, d, h, mi, s, ms) = parts(t);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{ms:03}Z")
}

/// slippi-js's default file name, `Game_yyyyMMddTHHmmss.slp`. The Launcher uses local time; this is UTC (the same on
/// a server whose zone is UTC, the usual VPS setting).
pub fn game_file_name(t: SystemTime) -> String {
    let (y, mo, d, h, mi, s, _) = parts(t);
    format!("Game_{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}.slp")
}

// ---------------------------------------------------------------------------------------------------------------
// Names in Game Start (Shift-JIS, then fullwidth -> halfwidth, as slippi-js's parseMessage + toHalfwidth)

/// The ASCII punctuation Slippi Dolphin writes as fullwidth Shift-JIS (its convertNarrowSpecialShiftJIS), which
/// slippi-js reads back (cp932, then toHalfwidth) as the ASCII character.
const SJIS_PUNCT: &[(u16, char)] = &[
    (0x8149, '!'), (0x8168, '"'), (0x8194, '#'), (0x8190, '$'), (0x8193, '%'), (0x8195, '&'), (0x8166, '\''),
    (0x8169, '('), (0x816a, ')'), (0x8196, '*'), (0x817b, '+'), (0x8143, ','), (0x817c, '-'), (0x8144, '.'),
    (0x815e, '/'), (0x8146, ':'), (0x8147, ';'), (0x8183, '<'), (0x8181, '='), (0x8184, '>'), (0x8148, '?'),
    (0x8197, '@'), (0x816d, '['), (0x815f, '\\'), (0x816e, ']'), (0x814f, '^'), (0x8151, '_'), (0x814d, '`'),
    (0x816f, '{'), (0x8162, '|'), (0x8170, '}'), (0x8160, '~'), (0x8140, ' '),
];

/// A name field: cut at the first NUL, decoded from Shift-JIS, fullwidth letters, digits and punctuation made ASCII.
/// Covered: ASCII, halfwidth katakana, fullwidth ASCII forms, hiragana, katakana, `ー` and `・`; any other double-byte
/// character becomes U+FFFD (slippi-js has the whole cp932 table: a name with kanji differs there).
pub fn sjis_name(b: &[u8]) -> String {
    let b = &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())];
    let mut s = String::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c < 0x80 {
            s.push(c as char);
            i += 1;
            continue;
        }
        if (0xA1..=0xDF).contains(&c) {
            s.push(char::from_u32(0xFF61 + u32::from(c - 0xA1)).unwrap());
            i += 1;
            continue;
        }
        let lead = (0x81..=0x9F).contains(&c) || (0xE0..=0xFC).contains(&c);
        if !lead || i + 1 >= b.len() {
            s.push('\u{FFFD}');
            i += 1;
            continue;
        }
        let w = u16::from_be_bytes([c, b[i + 1]]);
        i += 2;
        let ch = if let Some(p) = SJIS_PUNCT.iter().find(|p| p.0 == w) {
            Some(p.1)
        } else {
            match w {
                0x824F..=0x8258 => char::from_u32(u32::from(b'0') + u32::from(w - 0x824F)),
                0x8260..=0x8279 => char::from_u32(u32::from(b'A') + u32::from(w - 0x8260)),
                0x8281..=0x829A => char::from_u32(u32::from(b'a') + u32::from(w - 0x8281)),
                0x829F..=0x82F1 => char::from_u32(0x3041 + u32::from(w - 0x829F)),
                0x8340..=0x837E => char::from_u32(0x30A1 + u32::from(w - 0x8340)),
                0x8380..=0x8396 => char::from_u32(0x30A1 + u32::from(w - 0x8341)),
                0x815B => Some('\u{30FC}'),
                0x8145 => Some('\u{30FB}'),
                _ => None,
            }
        };
        s.push(ch.unwrap_or('\u{FFFD}'));
    }
    s
}

// ---------------------------------------------------------------------------------------------------------------
// The .slp writer (slippi-js SlpFileWriter + SlpFile + SlpStream, AUTO mode)

const MESSAGE_SIZES: u8 = 0x35;
const GAME_START: u8 = 0x36;
const POST_FRAME: u8 = 0x38;
const GAME_END: u8 = 0x39;
/// `{U\x03raw[$U#l` and the raw length (0 while the game goes on).
const HEADER: &[u8] = b"{U\x03raw[$U#l\0\0\0\0";

#[derive(Default, Clone)]
struct PlayerMeta {
    chars: BTreeMap<u8, u32>,
    netplay: String,
    code: String,
}

struct OpenSlp {
    path: PathBuf,
    file: File,
    raw_len: u32,
    start: SystemTime,
    last_frame: i32,
    players: BTreeMap<u8, PlayerMeta>,
}

/// What a [`SlpWriter`] did with a write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileEvent {
    New(PathBuf),
    Complete(PathBuf),
}

/// One broadcast's file writer: the `game_event` payloads in, `Game_*.slp` files in `folder` out.
pub struct SlpWriter {
    folder: PathBuf,
    prev: Vec<u8>,
    sizes: Option<Box<[u16; 256]>>,
    cur: Option<OpenSlp>,
    pending: Vec<u8>,
}

/// UBJSON string with slippi-js's length byte: the JavaScript string length (UTF-16 units, low 8 bits), then the
/// UTF-8 bytes (the same for ASCII).
fn ub_str(o: &mut Vec<u8>, s: &str) {
    o.push(b'S');
    o.push(b'U');
    o.push(s.encode_utf16().count() as u8);
    o.extend_from_slice(s.as_bytes());
}

fn ub_key(o: &mut Vec<u8>, k: &str) {
    o.push(b'U');
    o.push(k.len() as u8);
    o.extend_from_slice(k.as_bytes());
}

impl OpenSlp {
    /// slippi-js SlpFile `_final`: the metadata element and the closing brace.
    fn footer(&self) -> Vec<u8> {
        let mut o = Vec::new();
        ub_key(&mut o, "metadata");
        o.push(b'{');
        ub_key(&mut o, "startAt");
        ub_str(&mut o, &iso_ms(self.start));
        ub_key(&mut o, "lastFrame");
        o.push(b'l');
        o.extend_from_slice(&self.last_frame.to_be_bytes());
        ub_key(&mut o, "consoleNick");
        // the Launcher's writer never sets a nickname: slippi-js's default
        ub_str(&mut o, "unknown");
        ub_key(&mut o, "players");
        o.push(b'{');
        for (i, p) in &self.players {
            ub_key(&mut o, &i.to_string());
            o.push(b'{');
            ub_key(&mut o, "characters");
            o.push(b'{');
            for (c, n) in &p.chars {
                ub_key(&mut o, &c.to_string());
                o.push(b'l');
                o.extend_from_slice(&n.to_be_bytes());
            }
            o.push(b'}');
            ub_key(&mut o, "names");
            o.push(b'{');
            ub_key(&mut o, "netplay");
            ub_str(&mut o, &p.netplay);
            ub_key(&mut o, "code");
            ub_str(&mut o, &p.code);
            o.extend_from_slice(b"}}");
        }
        o.push(b'}');
        ub_key(&mut o, "playedOn");
        ub_str(&mut o, "network");
        o.extend_from_slice(b"}}");
        o
    }

    /// Game Start / Post-Frame Update into the metadata (slippi-js SlpFile `_onCommand`).
    fn on_command(&mut self, raw: &[u8]) {
        match raw[0] {
            GAME_START => {
                for i in 0..4u8 {
                    let at = |o: usize| raw.get(o).copied();
                    if at(0x66 + 0x24 * i as usize) == Some(3) {
                        continue;
                    }
                    let field = |start: usize, len: usize| raw.get(start.min(raw.len())..(start + len).min(raw.len())).unwrap_or(&[]);
                    let netplay = sjis_name(field(0x1A5 + 0x1F * i as usize, 0x1F));
                    let code = sjis_name(field(0x221 + 0xA * i as usize, 0xA));
                    self.players.insert(i, PlayerMeta { chars: BTreeMap::new(), netplay, code });
                }
            }
            POST_FRAME if raw.len() >= 8 => {
                if raw[6] != 0 {
                    return; // a follower (Nana)
                }
                self.last_frame = i32::from_be_bytes(raw[1..5].try_into().unwrap());
                if let Some(p) = self.players.get_mut(&raw[5]) {
                    *p.chars.entry(raw[7]).or_insert(0) += 1;
                }
            }
            _ => {}
        }
    }
}

impl SlpWriter {
    pub fn new(folder: impl Into<PathBuf>) -> SlpWriter {
        SlpWriter { folder: folder.into(), prev: Vec::new(), sizes: None, cur: None, pending: Vec::new() }
    }

    /// The file being written, if a game is open.
    pub fn current(&self) -> Option<&Path> {
        self.cur.as_ref().map(|c| c.path.as_path())
    }

    fn flush_pending(&mut self) -> std::io::Result<()> {
        let p = std::mem::take(&mut self.pending);
        if let Some(c) = &mut self.cur {
            if !p.is_empty() {
                c.file.write_all(&p)?;
            }
        }
        Ok(())
    }

    /// Forget a partial event and the size table: a game's start or end on the broadcast (`start_game` /
    /// `end_game`), so bytes left by a broadcaster that dropped mid-event cannot eat the next game's first events.
    pub fn reset_stream(&mut self) {
        self.prev.clear();
        self.sizes = None;
    }

    fn put(&mut self, raw: &[u8]) {
        if let Some(c) = &mut self.cur {
            self.pending.extend_from_slice(raw);
            c.raw_len = c.raw_len.wrapping_add(raw.len() as u32);
        }
    }

    fn new_game(&mut self, now: SystemTime, ev: &mut Vec<FileEvent>) -> std::io::Result<()> {
        self.flush_pending()?;
        // slippi-js replaces an open file without ending it (a Message Sizes before the last game's Game End):
        // that file is left as it is, raw length 0 and no metadata
        std::fs::create_dir_all(&self.folder)?;
        // one-second names: two games in one catch-up batch (or a quick rematch) share a second. slippi-js would
        // overwrite the first; here the second gets `-2`, `-3`, ... (as slp_export names a clash)
        let name = game_file_name(now);
        let (mut path, mut k) = (self.folder.join(&name), 1);
        let mut file = loop {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(f) => break f,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && k < 1000 => {
                    k += 1;
                    path = self.folder.join(format!("{}-{k}.slp", name.trim_end_matches(".slp")));
                }
                Err(e) => return Err(e),
            }
        };
        file.write_all(HEADER)?;
        self.cur = Some(OpenSlp { path: path.clone(), file, raw_len: 0, start: now, last_frame: -124, players: BTreeMap::new() });
        ev.push(FileEvent::New(path));
        Ok(())
    }

    /// End the open game: the metadata, then the raw length at offset 11 (slippi-js `endCurrentFile`).
    pub fn end_current_file(&mut self) -> std::io::Result<Option<PathBuf>> {
        self.flush_pending()?;
        let Some(mut c) = self.cur.take() else { return Ok(None) };
        c.file.write_all(&c.footer())?;
        c.file.seek(SeekFrom::Start(11))?;
        c.file.write_all(&c.raw_len.to_be_bytes())?;
        c.file.flush()?;
        Ok(Some(c.path))
    }

    /// Feed recording bytes (one `game_event` payload). Whole events go to the open file; a partial one waits for
    /// the next write; bytes before the first Message Sizes, and commands of unknown or zero size, are skipped one
    /// byte at a time, as SlpStream does.
    pub fn write(&mut self, data: &[u8], now: SystemTime) -> std::io::Result<Vec<FileEvent>> {
        let mut ev = Vec::new();
        let mut d = std::mem::take(&mut self.prev);
        d.extend_from_slice(data);
        let mut i = 0;
        while i < d.len() {
            if d[i..].starts_with(b"HELO\0") {
                i += 5;
                continue;
            }
            let cmd = d[i];
            if cmd == MESSAGE_SIZES {
                // the size table's own length is its first byte (wait for the whole table)
                let Some(&n) = d.get(i + 1) else {
                    self.prev = d[i..].to_vec();
                    break;
                };
                let n = n as usize;
                if d.len() - i < n + 1 {
                    self.prev = d[i..].to_vec();
                    break;
                }
                let raw = d[i..i + 1 + n].to_vec();
                let mut t = Box::new([0u16; 256]);
                let mut k = 1;
                while k + 3 <= n {
                    t[raw[k + 1] as usize] = u16::from_be_bytes([raw[k + 2], raw[k + 3]]);
                    k += 3;
                }
                self.sizes = Some(t);
                self.new_game(now, &mut ev)?;
                self.put(&raw);
                i += 1 + n;
                continue;
            }
            let size = self.sizes.as_ref().map_or(0, |t| t[cmd as usize] as usize);
            if d.len() - i < size + 1 {
                self.prev = d[i..].to_vec();
                break;
            }
            if size > 0 {
                let raw = d[i..i + 1 + size].to_vec();
                self.put(&raw);
                if cmd == GAME_END {
                    if let Some(p) = self.end_current_file()? {
                        ev.push(FileEvent::Complete(p));
                    }
                } else if let Some(c) = &mut self.cur {
                    c.on_command(&raw);
                }
            }
            i += 1 + size;
        }
        self.flush_pending()?;
        Ok(ev)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The protocol state

/// One broadcast as `list-broadcasts-resp` names it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Broadcast {
    pub id: String,
    pub name: String,
    pub broadcaster_name: String,
    pub broadcaster_uid: String,
}

/// What happened, for the log and `--notify`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// A broadcast is watched from now on (its files go to `dir`).
    Start { b: Broadcast, dir: PathBuf },
    /// A game's file was created (it grows as the game goes on).
    NewFile { b: Broadcast, path: PathBuf },
    /// A game's file is complete (raw length and metadata written).
    GameEnd { b: Broadcast, path: PathBuf },
    /// A broadcast is no longer watched.
    Stop { b: Broadcast, reason: String },
    /// Something worth a log line (no secrets).
    Log(String),
}

impl Notice {
    /// The `--notify` body: the Launcher remote control's event names where one exists (`new-file-event`,
    /// `game-end-event`), with the broadcaster added.
    pub fn json(&self) -> Option<String> {
        let who = |b: &Broadcast| {
            format!(
                "\"broadcastId\":{},\"name\":{},\"broadcaster\":{{\"name\":{},\"uid\":{}}}",
                quote(&b.id),
                quote(&b.name),
                quote(&b.broadcaster_name),
                quote(&b.broadcaster_uid)
            )
        };
        let p = |x: &Path| quote(&x.to_string_lossy());
        Some(match self {
            Notice::Start { b, dir } => format!("{{\"op\":\"broadcast-start-event\",{},\"dir\":{}}}", who(b), p(dir)),
            Notice::NewFile { b, path } => format!("{{\"op\":\"new-file-event\",{},\"filePath\":{}}}", who(b), p(path)),
            Notice::GameEnd { b, path } => format!("{{\"op\":\"game-end-event\",{},\"filePath\":{}}}", who(b), p(path)),
            Notice::Stop { b, reason } => format!("{{\"op\":\"broadcast-stop-event\",{},\"reason\":{}}}", who(b), quote(reason)),
            Notice::Log(_) => return None,
        })
    }

    /// The log line (one per broadcast start / stop and per game file).
    pub fn line(&self) -> String {
        match self {
            Notice::Start { b, dir } => format!("start {} \"{}\" from {} ({}) -> {}", b.id, b.name, b.broadcaster_name, b.broadcaster_uid, dir.display()),
            Notice::NewFile { b, path } => format!("game {} -> {}", b.id, path.display()),
            Notice::GameEnd { b, path } => format!("game end {} -> {}", b.id, path.display()),
            Notice::Stop { b, reason } => format!("stop {} ({reason})", b.id),
            Notice::Log(s) => s.clone(),
        }
    }
}

struct Open {
    b: Broadcast,
    /// The server's cursor as JSON text (a string, as Slippi sends it; kept verbatim). None: from the start.
    cursor: Option<String>,
    started: bool,
    writer: SlpWriter,
    missed: u32,
}

/// Lists a broadcast may be missing from before it is closed (a broadcaster reconnecting keeps its id).
pub const MISSES_BEFORE_STOP: u32 = 2;

/// The viewer's state without a socket: messages in, messages to send and notices out.
pub struct Viewer {
    out_dir: PathBuf,
    open: BTreeMap<String, Open>,
    max_message: usize,
    max_broadcasts: usize,
}

/// Broadcasts watched at once by default (each holds a file open while its game goes on).
pub const MAX_BROADCASTS: usize = 512;
/// The largest server message read by default (a catch-up `events` answer can carry a whole game).
pub const MAX_MESSAGE: usize = 64 << 20;

/// A broadcast id as a folder name.
fn dir_name(id: &str) -> String {
    let s: String = id.chars().take(64).map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if s.is_empty() { "_".into() } else { s }
}

pub fn list_message() -> String {
    "{\"type\":\"list-broadcasts\"}".into()
}

fn watch_message(id: &str, cursor: Option<&str>) -> String {
    match cursor {
        Some(c) => format!("{{\"type\":\"watch-broadcast\",\"broadcastId\":{},\"startCursor\":{c}}}", quote(id)),
        None => format!("{{\"type\":\"watch-broadcast\",\"broadcastId\":{}}}", quote(id)),
    }
}

fn json_text(j: &Json) -> Option<String> {
    match j {
        Json::Str(s) => Some(quote(s)),
        Json::Num(n) if n.fract() == 0.0 && n.abs() < 9.0e15 => Some(format!("{}", *n as i64)),
        // JSON has no inf / NaN to send back
        Json::Num(n) if n.is_finite() => Some(format!("{n}")),
        _ => None,
    }
}

impl Viewer {
    pub fn new(out_dir: impl Into<PathBuf>) -> Viewer {
        Viewer { out_dir: out_dir.into(), open: BTreeMap::new(), max_message: MAX_MESSAGE, max_broadcasts: MAX_BROADCASTS }
    }

    /// At most `n` broadcasts watched at once; more listed ones wait for a free slot (a later list).
    pub fn set_max_broadcasts(&mut self, n: usize) {
        self.max_broadcasts = n.max(1);
    }

    /// The largest server message parsed (the socket's cap should match).
    pub fn set_max_message(&mut self, n: usize) {
        self.max_message = n;
    }

    /// Broadcasts being watched.
    pub fn watching(&self) -> usize {
        self.open.len()
    }

    /// After a (re)connect: watch every open broadcast again from its cursor.
    pub fn on_connected(&self) -> Vec<String> {
        self.open.iter().map(|(id, o)| watch_message(id, o.cursor.as_deref())).collect()
    }

    fn end_file(o: &mut Open, out: &mut Vec<Notice>) {
        match o.writer.end_current_file() {
            Ok(Some(path)) => out.push(Notice::GameEnd { b: o.b.clone(), path }),
            Ok(None) => {}
            Err(e) => out.push(Notice::Log(format!("{}: ending the file: {e}", o.b.id))),
        }
    }

    /// One server message. Returns messages to send and notices.
    pub fn on_text(&mut self, t: &str, now: SystemTime) -> (Vec<String>, Vec<Notice>) {
        let (mut send, mut out) = (Vec::new(), Vec::new());
        let Some(j) = Json::parse_capped(t, self.max_message) else {
            out.push(Notice::Log(format!("unreadable server message ({} bytes)", t.len())));
            return (send, out);
        };
        let s = |j: Option<&Json>| j.and_then(Json::str).unwrap_or("").to_string();
        match j.get("type").and_then(Json::str) {
            Some("list-broadcasts-resp") => {
                let mut seen = BTreeSet::new();
                for x in j.get("broadcasts").map(Json::arr).unwrap_or(&[]) {
                    let id = s(x.get("id"));
                    if id.is_empty() {
                        continue;
                    }
                    let bc = x.get("broadcaster");
                    let b = Broadcast {
                        id: id.clone(),
                        name: s(x.get("name")),
                        broadcaster_name: s(bc.and_then(|b| b.get("name"))),
                        broadcaster_uid: s(bc.and_then(|b| b.get("uid"))),
                    };
                    seen.insert(id.clone());
                    if let Some(o) = self.open.get_mut(&id) {
                        o.missed = 0;
                        continue;
                    }
                    if self.open.len() >= self.max_broadcasts {
                        continue;
                    }
                    let dir = self.out_dir.join(dir_name(&id));
                    send.push(watch_message(&id, None));
                    out.push(Notice::Start { b: b.clone(), dir: dir.clone() });
                    self.open.insert(id, Open { b, cursor: None, started: false, writer: SlpWriter::new(dir), missed: 0 });
                }
                let gone: Vec<String> = self
                    .open
                    .iter_mut()
                    .filter(|(id, _)| !seen.contains(*id))
                    .filter_map(|(id, o)| {
                        o.missed += 1;
                        (o.missed >= MISSES_BEFORE_STOP).then(|| id.clone())
                    })
                    .collect();
                for id in gone {
                    if let Some(mut o) = self.open.remove(&id) {
                        send.push(format!("{{\"type\":\"close-broadcast\",\"broadcastId\":{}}}", quote(&id)));
                        Self::end_file(&mut o, &mut out);
                        out.push(Notice::Stop { b: o.b, reason: "no longer listed".into() });
                    }
                }
            }
            Some("events") => {
                let id = s(j.get("broadcastId"));
                let Some(o) = self.open.get_mut(&id) else { return (send, out) };
                // a message without a usable cursor keeps the last one (else a reconnect would replay the game)
                if let Some(c) = j.get("cursor").and_then(json_text) {
                    o.cursor = Some(c);
                }
                for e in j.get("events").map(Json::arr).unwrap_or(&[]) {
                    match e.get("type").and_then(Json::str) {
                        Some("start_game") => {
                            o.writer.reset_stream();
                            o.started = true;
                        }
                        Some("end_game") => {
                            Self::end_file(o, &mut out);
                            o.writer.reset_stream();
                            o.started = false;
                        }
                        Some("game_event") if o.started => {
                            let Some(d) = e.get("payload").and_then(Json::str).and_then(|p| unb64(p, 1 << 24)) else { continue };
                            match o.writer.write(&d, now) {
                                Ok(evs) => {
                                    for fe in evs {
                                        out.push(match fe {
                                            FileEvent::New(path) => Notice::NewFile { b: o.b.clone(), path },
                                            FileEvent::Complete(path) => Notice::GameEnd { b: o.b.clone(), path },
                                        });
                                    }
                                }
                                Err(err) => out.push(Notice::Log(format!("{id}: writing: {err}"))),
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some(other) => out.push(Notice::Log(format!("server message type {other:?} not handled"))),
            None => {}
        }
        (send, out)
    }

    /// Shut down: end every open file (nothing is sent).
    pub fn close_all(&mut self, reason: &str) -> Vec<Notice> {
        let mut out = Vec::new();
        for (_, mut o) in std::mem::take(&mut self.open) {
            Self::end_file(&mut o, &mut out);
            out.push(Notice::Stop { b: o.b, reason: reason.into() });
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The connection loop

/// [`run`]'s settings.
#[derive(Clone, Debug)]
pub struct Config {
    /// Slippi's broadcast WebSocket (the Launcher's build-time `SLIPPI_WS_SERVER`): `wss://...`, or
    /// `ws://127.0.0.1:PORT` for a local test server.
    pub server: String,
    /// A file holding the viewer account's Firebase ID token; read on every connect (an outside refresher may
    /// rewrite it).
    pub token_file: PathBuf,
    pub out_dir: PathBuf,
    /// How often the list is asked for (the Launcher's auto refresh: 30 s).
    pub poll: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    /// The largest server message kept.
    pub max_message: usize,
    /// No message from the server for this long (the list is answered every `poll`): the link is dead, redial.
    pub dead_after: Duration,
    /// Broadcasts watched at once.
    pub max_broadcasts: usize,
    /// Keep the sign-in alive from the account's refresh token (`--refresh-token-file`); `token_file` is then unused.
    pub refresh: Option<RefreshConfig>,
}

/// The Launcher's Spectate page auto refresh (use_auto_refresh.ts `AUTO_REFRESH_INTERVAL_MS`).
pub const LAUNCHER_POLL: Duration = Duration::from_secs(30);

impl Config {
    pub fn new(server: impl Into<String>, token_file: impl Into<PathBuf>, out_dir: impl Into<PathBuf>) -> Config {
        Config {
            server: server.into(),
            token_file: token_file.into(),
            out_dir: out_dir.into(),
            poll: LAUNCHER_POLL,
            // the Launcher's broadcaster retries from 2 s, doubling (broadcast_manager.ts)
            backoff_min: Duration::from_secs(2),
            backoff_max: Duration::from_secs(300),
            max_message: MAX_MESSAGE,
            dead_after: LAUNCHER_POLL * 2 + Duration::from_secs(15),
            max_broadcasts: MAX_BROADCASTS,
            refresh: None,
        }
    }
}

/// The token (trimmed). The error names the file, never the contents.
pub fn read_token(path: &Path) -> Result<String, String> {
    let mut s = String::new();
    File::open(path)
        .and_then(|f| f.take(64 << 10).read_to_string(&mut s))
        .map_err(|e| format!("token file {}: {e}", path.display()))?;
    let t = s.trim();
    if t.is_empty() || t.contains(['\r', '\n']) || !t.is_ascii() {
        return Err(format!("token file {}: not one line of ASCII", path.display()));
    }
    Ok(t.to_string())
}

/// The headers the Launcher's `websocket` client sends on top of the handshake (spectate_manager.ts `connect`).
fn request_headers(token: &str) -> String {
    format!("Sec-WebSocket-Protocol: spectate-protocol\r\napi-version: 2\r\nauthorization: Bearer {token}\r\n")
}

/// Which servers the viewer may reach: `wss://` anywhere (TLS: the bearer token is never sent in the clear), plain
/// `ws://` only to a literal 127.x address (a local test server).
pub fn server_target(url: &str) -> Result<Target, String> {
    if url.starts_with("wss://") {
        return Ok(Target::Real);
    }
    let Some(rest) = url.strip_prefix("ws://") else { return Err("the server must be a wss:// URL".into()) };
    let host = rest.split(['/', ':']).next().unwrap_or("");
    match host.parse::<std::net::Ipv4Addr>() {
        Ok(ip) if ip.is_loopback() => Ok(Target::Loopback),
        _ => Err(format!("plain ws:// would send the token unencrypted: only ws://127.0.0.1 (a local test server) or wss://, not {host:?}")),
    }
}

/// Sleep up to `d`, in short steps, returning early when `stop` is set.
fn nap(d: Duration, stop: &AtomicBool) {
    let t = Instant::now();
    while t.elapsed() < d && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(20).min(d));
    }
}

/// Watch until `stop` is set: connect, list, watch every broadcast sent to this viewer, write its games, poll the
/// list every `poll`; on any disconnect reconnect with backoff and pick every broadcast up at its cursor. Each
/// notice goes to `notice` (the log line and `--notify` are the caller's). With `cfg.refresh` the ID token is kept
/// fresh from the refresh token ([`Tokens`]); `Err` when that has failed for `give_up_after` (24 h), so the service
/// exits non-zero and its supervisor restarts it and says so.
pub fn run(cfg: &Config, stop: &AtomicBool, notice: &mut dyn FnMut(&Notice)) -> Result<(), String> {
    let mut v = Viewer::new(&cfg.out_dir);
    v.set_max_message(cfg.max_message);
    v.set_max_broadcasts(cfg.max_broadcasts);
    let target = match server_target(&cfg.server) {
        Ok(t) => t,
        Err(e) => {
            notice(&Notice::Log(e.clone()));
            return Err(e);
        }
    };
    let mut tokens = Tokens::new(&cfg.token_file, cfg.refresh.clone());
    let secret_file = cfg.refresh.as_ref().map_or(cfg.token_file.as_path(), |r| r.refresh_file.as_path());
    if let Some(w) = permission_warning(secret_file) {
        notice(&Notice::Log(format!("warning: {w}")));
    }
    // a refresh when one is due; Err only to give up
    let tick = |tokens: &mut Tokens, notice: &mut dyn FnMut(&Notice)| -> Result<(), String> {
        match tokens.tick() {
            Tick::Nothing => {}
            Tick::Refreshed { valid_for, rotated } => notice(&Notice::Log(format!(
                "token refreshed (valid {} min{})",
                valid_for.as_secs() / 60,
                if rotated { "; the new refresh token is saved" } else { "" }
            ))),
            Tick::Failed(why) => notice(&Notice::Log(format!("{why}; retrying in {} s", tokens.retry_in().as_secs()))),
            Tick::GiveUp(why) => {
                notice(&Notice::Log(why.clone()));
                return Err(why);
            }
        }
        Ok(())
    };
    let mut backoff = cfg.backoff_min;
    let emit = |ns: Vec<Notice>, notice: &mut dyn FnMut(&Notice)| ns.iter().for_each(|n| notice(n));
    while !stop.load(Ordering::Relaxed) {
        if let Err(e) = tick(&mut tokens, notice) {
            emit(v.close_all("token refresh gave up"), notice);
            return Err(e);
        }
        let token = match tokens.token() {
            Ok(t) => t,
            Err(e) => {
                // a refresh that has not succeeded yet waits for its own retry, not the link backoff
                if tokens.refreshing() {
                    nap(tokens.retry_in().max(Duration::from_millis(50)), stop);
                    continue;
                }
                notice(&Notice::Log(e));
                nap(backoff, stop);
                backoff = (backoff * 2).min(cfg.backoff_max);
                continue;
            }
        };
        let ws = Ws::connect_with(&cfg.server, Duration::from_secs(10), target, &request_headers(&token));
        drop(token);
        let mut ws = match ws {
            Ok(w) => w,
            Err(e) => {
                // refused for the token: refresh before the next try
                if e.starts_with("upgrade refused") && (e.contains(" 401") || e.contains(" 403")) {
                    tokens.mark_stale();
                }
                notice(&Notice::Log(format!("connect failed: {e}; retrying in {} s", backoff.as_secs_f32())));
                nap(backoff, stop);
                backoff = (backoff * 2).min(cfg.backoff_max);
                continue;
            }
        };
        ws.set_max_message(cfg.max_message);
        ws.set_timeouts(Some(Duration::from_millis(250)), Some(Duration::from_secs(10)));
        let since = Instant::now();
        notice(&Notice::Log(format!("connected; resuming {} broadcast(s)", v.watching())));
        let mut first: Vec<String> = v.on_connected();
        first.push(list_message());
        let mut last_list = Instant::now();
        let mut last_rx = Instant::now();
        let mut why = String::new();
        for m in first {
            if let Err(e) = ws.send_text(&m) {
                why = e;
                break;
            }
        }
        while why.is_empty() {
            if stop.load(Ordering::Relaxed) {
                ws.close();
                break;
            }
            // about 5 minutes before the ID token expires, a new one (used at the next connect)
            if let Err(e) = tick(&mut tokens, notice) {
                ws.close();
                emit(v.close_all("token refresh gave up"), notice);
                return Err(e);
            }
            if last_list.elapsed() >= cfg.poll {
                last_list = Instant::now();
                if let Err(e) = ws.send_text(&list_message()) {
                    why = e;
                    break;
                }
            }
            if last_rx.elapsed() >= cfg.dead_after {
                why = format!("no message from the server for {} s", last_rx.elapsed().as_secs());
                break;
            }
            // bounded: pings or a slow drip cannot keep the stop flag and the list poll from their turn
            match ws.recv_text_within(Duration::from_millis(250)) {
                Ok(t) => {
                    last_rx = Instant::now();
                    let (send, ns) = v.on_text(&t, SystemTime::now());
                    emit(ns, notice);
                    for m in send {
                        if let Err(e) = ws.send_text(&m) {
                            why = e;
                            break;
                        }
                    }
                }
                Err(e) if e == READ_TIMED_OUT => {}
                Err(e) => why = e,
            }
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // dropped without a close frame: the Launcher's 1006, which it takes for an expired token
        if !why.starts_with("server closed the connection") || why.contains("(code 1006)") {
            tokens.mark_stale();
        }
        // a link that held a while starts the backoff over (the Launcher reconnects at once after an abnormal close)
        if since.elapsed() >= Duration::from_secs(60) {
            backoff = cfg.backoff_min;
        }
        notice(&Notice::Log(format!("disconnected: {why}; reconnecting in {} s", backoff.as_secs_f32())));
        nap(backoff, stop);
        backoff = (backoff * 2).min(cfg.backoff_max);
    }
    emit(v.close_all("viewer stopped"), notice);
    Ok(())
}

/// POST `body` (JSON) to an `http://host:port/path` URL. Plain HTTP only: the ladder server is on the same machine.
pub fn http_post(url: &str, body: &str, timeout: Duration) -> Result<u16, String> {
    use std::net::{TcpStream, ToSocketAddrs};
    let rest = url.strip_prefix("http://").ok_or("--notify takes an http:// URL")?;
    let (hostport, path) = rest.split_once('/').map(|(a, b)| (a, format!("/{b}"))).unwrap_or((rest, "/".into()));
    let addr = if hostport.contains(':') { hostport.to_string() } else { format!("{hostport}:80") };
    let a = addr.to_socket_addrs().map_err(|e| format!("{hostport}: {e}"))?.next().ok_or("no address")?;
    let mut s = TcpStream::connect_timeout(&a, timeout).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(timeout)).ok();
    s.set_write_timeout(Some(timeout)).ok();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {hostport}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut head = Vec::new();
    let mut b = [0u8; 64];
    while !head.contains(&b'\n') && head.len() < 256 {
        match s.read(&mut b) {
            Ok(0) => break,
            Ok(n) => head.extend_from_slice(&b[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    let line = String::from_utf8_lossy(&head);
    line.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| "no HTTP status".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_and_file_name() {
        let t = UNIX_EPOCH + Duration::from_millis(1_764_896_523_456); // 2025-12-05T01:02:03.456Z
        assert_eq!(iso_ms(t), "2025-12-05T01:02:03.456Z");
        assert_eq!(game_file_name(t), "Game_20251205T010203.slp");
        assert_eq!(iso_ms(UNIX_EPOCH + Duration::from_secs(951_782_400)), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn names_from_shift_jis() {
        assert_eq!(sjis_name(b"Fox\0\0junk"), "Fox");
        // ABCD#123 as Slippi Dolphin writes a connect code: the '#' fullwidth
        assert_eq!(sjis_name(&[b'A', b'B', b'C', b'D', 0x81, 0x94, b'1', b'2', b'3', 0]), "ABCD#123");
        // fullwidth letters and a hiragana
        assert_eq!(sjis_name(&[0x82, 0x60, 0x82, 0x81, 0x82, 0xA0]), "Aa\u{3042}");
        assert_eq!(sjis_name(&[0x88, 0x9F]), "\u{FFFD}");
    }

    #[test]
    fn ubjson_length_is_the_js_length() {
        let mut o = Vec::new();
        ub_str(&mut o, "\u{3042}");
        assert_eq!(o, [b'S', b'U', 1, 0xE3, 0x81, 0x82]);
    }

    #[test]
    fn a_broadcast_missing_from_two_lists_is_closed() {
        let d = std::env::temp_dir().join(format!("slpviewer-unit-{}", std::process::id()));
        let mut v = Viewer::new(&d);
        let one = r#"{"type":"list-broadcasts-resp","broadcasts":[{"id":"b/1","name":"Netplay","broadcaster":{"name":"N","uid":"u"}}]}"#;
        let (send, ns) = v.on_text(one, SystemTime::now());
        assert_eq!(send, vec![r#"{"type":"watch-broadcast","broadcastId":"b/1"}"#.to_string()]);
        assert!(matches!(&ns[0], Notice::Start { dir, .. } if dir.ends_with("b_1")));
        // listed again: nothing new
        assert!(v.on_text(one, SystemTime::now()).0.is_empty());
        let none = r#"{"type":"list-broadcasts-resp","broadcasts":[]}"#;
        assert!(v.on_text(none, SystemTime::now()).0.is_empty(), "one miss is not enough");
        let (send, ns) = v.on_text(none, SystemTime::now());
        assert_eq!(send, vec![r#"{"type":"close-broadcast","broadcastId":"b/1"}"#.to_string()]);
        assert!(matches!(&ns[0], Notice::Stop { .. }));
        assert_eq!(v.watching(), 0);
        // events for a broadcast no longer watched are ignored; the cursor is resent verbatim
        let mut v = Viewer::new(&d);
        v.on_text(one, SystemTime::now());
        v.on_text(r#"{"type":"events","broadcastId":"b/1","cursor":"1700-4","events":[]}"#, SystemTime::now());
        assert_eq!(v.on_connected(), vec![r#"{"type":"watch-broadcast","broadcastId":"b/1","startCursor":"1700-4"}"#.to_string()]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn writer_splits_on_message_sizes_and_buffers_partial_events() {
        let d = std::env::temp_dir().join(format!("slpviewer-w-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut w = SlpWriter::new(&d);
        let t = UNIX_EPOCH + Duration::from_secs(1_764_896_523);
        // sizes: 0x39 -> 2, 0x3C -> 4 (no Game Start: no players)
        let sizes = [0x35, 7, 0x39, 0, 2, 0x3C, 0, 4];
        let ev = w.write(&[&b"\x00\x01junk"[..], &sizes, &[0x3C, 1, 2]].concat(), t).unwrap();
        assert!(matches!(&ev[..], [FileEvent::New(_)]));
        // the rest of the bookend, an unknown byte (skipped), then the game end
        let ev = w.write(&[3, 4, 0x77, 0x39, 9, 9], t).unwrap();
        let [FileEvent::Complete(p)] = &ev[..] else { panic!("{ev:?}") };
        let f = std::fs::read(p).unwrap();
        let raw = [&sizes[..], &[0x3C, 1, 2, 3, 4], &[0x39, 9, 9]].concat();
        assert_eq!(&f[..11], &HEADER[..11]);
        assert_eq!(&f[11..15], &(raw.len() as u32).to_be_bytes());
        assert_eq!(&f[15..15 + raw.len()], &raw[..]);
        let mut foot = b"U\x08metadata{U\x07startAtSU\x182025-12-05T01:02:03.000ZU\x09lastFramel".to_vec();
        foot.extend_from_slice(&(-124i32).to_be_bytes());
        foot.extend_from_slice(b"U\x0bconsoleNickSU\x07unknownU\x07players{}U\x08playedOnSU\x07network}}");
        assert_eq!(&f[15 + raw.len()..], &foot[..]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
