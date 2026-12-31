//! `slpconform`'s rules: what the ladder relies on in a `.slp` from any Slippi-compatible client (Slippi Dolphin, our
//! build, Melee Unlocked). Pure data checks on the file's bytes; the engine playback rule (`playback.slpcheck`) and the
//! broadcast rules are run by `melee slpconform` (rust/melee/src/slpconform.rs), which has the engine and the
//! spectator protocol.
//!
//! Every rule names the Slippi replay-spec version its fields come from and its source:
//! - SPEC: project-slippi/slippi-wiki `SPEC.md` (the .slp spec: UBJSON layout, Event Payloads, Game Start, Frame Start,
//!   Frame Bookend, Game End, Message Splitter, metadata);
//! - slippi-js: project-slippi/slippi-js `src/utils/slpReader.ts` (event walk, metadata read), `src/utils/slpParser.ts`
//!   (frames, rollback: a frame seen again is replaced, `latestFinalizedFrame`), `src/types.ts` (GameEndMethod).
//!
//! Version numbers are the version a field was added in (new fields are appended to an event, so a file carries a
//! field when its own Event Payloads size covers it). Ladder-only floors (3.0.0) say so.

use crate::slp::{be16, be32};
use std::collections::BTreeMap;

/// One rule's verdict on one file.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Pass,
    Fail,
    /// The file's version does not carry what the rule checks.
    NotApplicable,
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub rule: &'static str,
    pub verdict: Verdict,
    pub detail: String,
}

/// The rule list: id, the Slippi spec version, the source, and what is checked.
pub const RULES: &[(&str, &str, &str, &str)] = &[
    ("layout.raw", "0.1.0", "SPEC.md: UBJSON format, raw element", "file opens with {U\\x03raw[$U#l + u32 length; length != 0 (0 = still being written); raw fits in the file"),
    ("layout.metadata", "0.1.0", "SPEC.md: metadata element; slippi-js slpReader.ts getMetadata", "U\\x08metadata{...} follows raw and parses as UBJSON; startAt string, lastFrame int, players object, playedOn string; file ends with the closing }"),
    ("events.payloads", "0.1.0", "SPEC.md: Event Payloads (0x35)", "first event is 0x35, its size byte is 1+3n, it lists 0x36 0x37 0x38 0x39"),
    ("events.sizes", "per field", "SPEC.md: Event Payloads + each event's table; slippi-js slpReader.ts", "every event's command is in the table, the walk ends exactly at the raw end, and Game Start / Game End / Frame Start / Frame Bookend sizes cover every field the file's version has (3.14.0 Game Start >= 0x2F8, 3.13.0 Game End >= 6, 3.10.0 Frame Start >= 0xC, 3.7.0 Frame Bookend >= 8)"),
    ("events.order", "0.1.0 / 3.3.0", "SPEC.md: Game Start, Game End, Message Splitter (0x10)", "Game Start exactly once right after Event Payloads; Game End exactly once, the last event; Message Splitter blocks carry the Gecko List (0x3D)"),
    ("gs.version", "0.1.0 (ladder floor 3.0.0)", "SPEC.md: Game Start 0x1 version", "version >= 3.0.0 (Frame Bookend era; replay tier 1)"),
    ("gs.players", "0.1.0", "SPEC.md: Game Info Block player type (0 human, 1 CPU, 2 demo, 3 empty)", "every slot type 0..=3; at least 2 players; an online game (Game Start major scene 8, 3.7.0) has humans only; metadata players name present slots only (Slippi Dolphin leaves the object empty in some files)"),
    ("gs.connect_codes", "3.9.0", "SPEC.md: Game Start 0x221 + 0xA*i connect code, 0x1A4 major scene; metadata players.N.names.code", "online game (major scene 8; playedOn network alone is also a console over the network): each human has a code NAME#NUM (Shift JIS, fullwidth #), equal to its metadata names.code"),
    ("gs.match_id", "3.14.0", "SPEC.md: Game Start 0x2BE session id, 0x2F1 game number, 0x2F5 tiebreaker", "session id is printable ASCII, NUL padded; with an id the game number is >= 1 (a game outside a session is not defined by the spec: its numbers are reported, not checked)"),
    ("frames.continuity", "3.0.0 / 3.7.0", "SPEC.md: frames start at -123, Frame Bookend latest finalized frame; slippi-js slpParser.ts rollback", "first frame -123; a new frame is the previous highest + 1 (no gaps); a frame seen again is a rollback and must be after the highest latest finalized frame so far; every frame occurrence has pre (0x37) and post (0x38) for each present player and a bookend; latest finalized never passes its frame (it may step back: Slippi Dolphin 3.x files do; counted); metadata lastFrame = the last frame"),
    ("game_end", "0.1.0 / 2.0.0 / 3.13.0", "SPEC.md: Game End; slippi-js types.ts GameEndMethod", "method is 1 TIME!, 2 GAME!, 7 No Contest (3 Resolved before 2.0.0); LRAS initiator -1..3; placements (3.13.0) -1 for absent slots and 0..n-1, each once, for present ones"),
    ("playback.slpcheck", "n/a (our engine)", "docs/rust-port/notes/slpcheck.md", "melee slpcheck plays the file and every compared fighter-frame matches its Post-Frame data (status match)"),
    ("stream.cursor", "n/a (broadcast protocol)", "slippi-js src/console/dolphinConnection.ts", "every game message's cursor equals the previous message's next_cursor"),
    ("stream.reassembly", "n/a (broadcast protocol)", "slippi-js dolphinConnection.ts game_event payloads; SPEC.md raw element", "the base64 game_event payloads of one game, concatenated, are byte-identical to the file's raw element"),
];

pub fn rule_info(id: &str) -> (&'static str, &'static str) {
    RULES.iter().find(|r| r.0 == id).map_or(("?", "?"), |r| (r.1, r.2))
}

fn out(rule: &'static str, ok: bool, detail: impl Into<String>) -> Outcome {
    Outcome { rule, verdict: if ok { Verdict::Pass } else { Verdict::Fail }, detail: detail.into() }
}
fn na(rule: &'static str, detail: impl Into<String>) -> Outcome {
    Outcome { rule, verdict: Verdict::NotApplicable, detail: detail.into() }
}

// ---------------------------------------------------------------------------------------------- UBJSON (metadata)

#[derive(Clone, Debug, PartialEq)]
pub enum Ub {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<Ub>),
    Obj(Vec<(String, Ub)>),
}

impl Ub {
    pub fn get(&self, k: &str) -> Option<&Ub> {
        match self {
            Ub::Obj(v) => v.iter().find(|(n, _)| n == k).map(|(_, x)| x),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Ub::Str(s) => Some(s),
            _ => None,
        }
    }
}

struct UbReader<'a> {
    d: &'a [u8],
    p: usize,
}

impl UbReader<'_> {
    fn byte(&mut self) -> Result<u8, String> {
        let b = *self.d.get(self.p).ok_or("UBJSON: unexpected end")?;
        self.p += 1;
        Ok(b)
    }
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let s = self.d.get(self.p..self.p.checked_add(n).ok_or("UBJSON: length overflow")?).ok_or("UBJSON: unexpected end")?;
        self.p += n;
        Ok(s)
    }
    fn int_of(&mut self, t: u8) -> Result<i64, String> {
        Ok(match t {
            b'i' => self.byte()? as i8 as i64,
            b'U' => self.byte()? as i64,
            b'I' => i16::from_be_bytes(self.take(2)?.try_into().unwrap()) as i64,
            b'l' => i32::from_be_bytes(self.take(4)?.try_into().unwrap()) as i64,
            b'L' => i64::from_be_bytes(self.take(8)?.try_into().unwrap()),
            _ => return Err(format!("UBJSON: {:?} is not an integer type", t as char)),
        })
    }
    fn len(&mut self) -> Result<usize, String> {
        let t = self.byte()?;
        let n = self.int_of(t)?;
        usize::try_from(n).map_err(|_| "UBJSON: negative length".to_string())
    }
    fn string(&mut self) -> Result<String, String> {
        let n = self.len()?;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn value(&mut self, depth: u32) -> Result<Ub, String> {
        let t = self.byte()?;
        self.typed(t, depth)
    }
    fn typed(&mut self, t: u8, depth: u32) -> Result<Ub, String> {
        if depth > 32 {
            return Err("UBJSON: nested too deep".into());
        }
        Ok(match t {
            b'Z' => Ub::Null,
            b'T' => Ub::Bool(true),
            b'F' => Ub::Bool(false),
            b'i' | b'U' | b'I' | b'l' | b'L' => Ub::Int(self.int_of(t)?),
            b'd' => Ub::Float(f32::from_be_bytes(self.take(4)?.try_into().unwrap()) as f64),
            b'D' => Ub::Float(f64::from_be_bytes(self.take(8)?.try_into().unwrap())),
            b'C' => Ub::Str((self.byte()? as char).to_string()),
            b'S' | b'H' => Ub::Str(self.string()?),
            b'[' | b'{' => {
                let obj = t == b'{';
                // optimized container: [$type][#count] or [#count]
                let (mut ty, mut count) = (None, None);
                if self.d.get(self.p) == Some(&b'$') {
                    self.p += 1;
                    ty = Some(self.byte()?);
                }
                if self.d.get(self.p) == Some(&b'#') {
                    self.p += 1;
                    let n = self.len()?;
                    // Optimized, zero-byte values can otherwise expand a tiny metadata field without bound.
                    if n > self.d.len() {
                        return Err("UBJSON: container count exceeds input size".into());
                    }
                    count = Some(n);
                }
                let (mut arr, mut o) = (Vec::new(), Vec::new());
                let mut i = 0;
                loop {
                    if let Some(c) = count {
                        if i == c {
                            break;
                        }
                    } else if self.d.get(self.p) == Some(&if obj { b'}' } else { b']' }) {
                        self.p += 1;
                        break;
                    }
                    let k = if obj { Some(self.string()?) } else { None };
                    let v = match ty {
                        Some(t) => self.typed(t, depth + 1)?,
                        None => self.value(depth + 1)?,
                    };
                    match k {
                        Some(k) => o.push((k, v)),
                        None => arr.push(v),
                    }
                    i += 1;
                }
                if obj {
                    Ub::Obj(o)
                } else {
                    Ub::Arr(arr)
                }
            }
            _ => return Err(format!("UBJSON: unknown type {:#04x} at {}", t, self.p - 1)),
        })
    }
}

// ---------------------------------------------------------------------------------------------- the file

/// One event: its command byte and its bytes (command included).
#[derive(Clone, Debug)]
pub struct Ev<'a> {
    pub cmd: u8,
    pub at: usize,
    pub b: &'a [u8],
}

/// The parts of a `.slp` the rules read.
pub struct File<'a> {
    pub raw: &'a [u8],
    pub declared: u32,
    pub tail: &'a [u8],
    pub sizes: BTreeMap<u8, u16>,
    pub events: Vec<Ev<'a>>,
    /// Where the event walk stopped short (an unlisted command or a cut event), if it did.
    pub walk_error: Option<String>,
    pub version: [u8; 4],
}

const HEAD: &[u8] = b"{U\x03raw[$U#l";

/// The `raw` bytes of a `.slp` (for the broadcast reassembly rule).
pub fn raw_of(d: &[u8]) -> Option<&[u8]> {
    if !d.starts_with(HEAD) {
        return None;
    }
    let n = be32(d, HEAD.len())? as usize;
    let s = HEAD.len() + 4;
    if n == 0 {
        return None;
    }
    d.get(s..s + n)
}

/// A finished .slp's top-level metadata, without walking its event stream.
pub fn metadata_of(d: &[u8]) -> Option<Ub> {
    let end = HEAD.len() + 4 + raw_of(d)?.len();
    let tail = d.get(end..)?.strip_prefix(b"U\x08metadata")?;
    if tail.len() > 512 * 1024 {
        return None;
    }
    let mut r = UbReader { d: tail, p: 0 };
    let value = r.value(0).ok()?;
    (tail.get(r.p..) == Some(b"}")).then_some(value)
}

pub fn split(d: &[u8]) -> Result<File<'_>, String> {
    if !d.starts_with(HEAD) {
        return Err("does not open with {U\\x03raw[$U#l".into());
    }
    let declared = be32(d, HEAD.len()).ok_or("cut in the raw header")?;
    let s = HEAD.len() + 4;
    let end = if declared == 0 { d.len() } else { s + declared as usize };
    if end > d.len() {
        return Err(format!("raw declares {declared} bytes, the file has {} after the header", d.len() - s));
    }
    let raw = &d[s..end];
    let tail = &d[end..];
    let mut f = File { raw, declared, tail, sizes: BTreeMap::new(), events: Vec::new(), walk_error: None, version: [0; 4] };
    if raw.first() != Some(&0x35) || raw.len() < 2 {
        f.walk_error = Some("the first event is not Event Payloads (0x35)".into());
        return Ok(f);
    }
    let ps = raw[1] as usize;
    if 1 + ps > raw.len() {
        f.walk_error = Some("Event Payloads is cut".into());
        return Ok(f);
    }
    for i in 0..ps.saturating_sub(1) / 3 {
        let o = 2 + 3 * i;
        f.sizes.insert(raw[o], be16(raw, o + 1).unwrap_or(0));
    }
    f.events.push(Ev { cmd: 0x35, at: 0, b: &raw[..1 + ps] });
    let mut p = 1 + ps;
    while p < raw.len() {
        let c = raw[p];
        let Some(&sz) = f.sizes.get(&c) else {
            f.walk_error = Some(format!("event {c:#04x} at raw offset {p} is not in Event Payloads"));
            break;
        };
        let e = p + 1 + sz as usize;
        if e > raw.len() {
            f.walk_error = Some(format!("event {c:#04x} at raw offset {p} runs past the raw end"));
            break;
        }
        if c == 0x36 && raw.len() >= p + 5 {
            f.version.copy_from_slice(&raw[p + 1..p + 5]);
        }
        f.events.push(Ev { cmd: c, at: p, b: &raw[p..e] });
        p = e;
    }
    Ok(f)
}

fn ver(v: [u8; 4]) -> u32 {
    v[0] as u32 * 10000 + v[1] as u32 * 100 + v[2] as u32
}
const fn v(a: u32, b: u32, c: u32) -> u32 {
    a * 10000 + b * 100 + c
}

/// The smallest payload size (command byte excluded) the file's version promises, per event (SPEC.md tables).
fn min_size(cmd: u8, version: u32) -> Option<usize> {
    Some(match cmd {
        0x36 => match version {
            x if x >= v(3, 14, 0) => 0x2F8,
            x if x >= v(3, 12, 0) => 0x2BD,
            x if x >= v(3, 11, 0) => 0x2BC,
            x if x >= v(3, 9, 0) => 0x248,
            x if x >= v(3, 7, 0) => 0x1A4,
            x if x >= v(2, 0, 0) => 0x1A2,
            x if x >= v(1, 5, 0) => 0x1A1,
            x if x >= v(1, 3, 0) => 0x1A0,
            x if x >= v(1, 0, 0) => 0x160,
            _ => 0x140,
        },
        0x39 => match version {
            x if x >= v(3, 13, 0) => 6,
            x if x >= v(2, 0, 0) => 2,
            _ => 1,
        },
        0x3A => match version {
            x if x >= v(3, 10, 0) => 0xC,
            x if x >= v(2, 2, 0) => 8,
            _ => return None,
        },
        0x3C => match version {
            x if x >= v(3, 7, 0) => 8,
            x if x >= v(3, 0, 0) => 4,
            _ => return None,
        },
        _ => return None,
    })
}

/// The Game Info Block's player type of slot `i` (Game Start 0x66 + 0x24*i).
fn ptype(gs: &[u8], i: usize) -> u8 {
    gs.get(0x66 + 0x24 * i).copied().unwrap_or(3)
}

/// A Shift JIS connect code as text: ASCII kept, fullwidth # (0x81 0x94) as '#', NUL ends it.
pub fn sjis_code(b: &[u8]) -> String {
    let mut s = String::new();
    let mut i = 0;
    while i < b.len() && b[i] != 0 {
        if b[i] == 0x81 && b.get(i + 1) == Some(&0x94) {
            s.push('#');
            i += 2;
        } else {
            s.push(if b[i].is_ascii() { b[i] as char } else { '?' });
            i += 1;
        }
    }
    s
}

pub fn code_ok(c: &str) -> bool {
    let Some((a, b)) = c.split_once('#') else { return false };
    (1..=7).contains(&a.len()) && a.bytes().all(|x| x.is_ascii_uppercase() || x.is_ascii_digit()) && (1..=7).contains(&b.len()) && b.bytes().all(|x| x.is_ascii_digit())
}

/// Every pure rule on one file's bytes (all but `playback.slpcheck` and the `stream.*` rules).
pub fn check(d: &[u8]) -> Vec<Outcome> {
    let mut o = Vec::new();
    let f = match split(d) {
        Ok(f) => f,
        Err(e) => {
            o.push(out("layout.raw", false, e));
            return o;
        }
    };
    o.push(if f.declared == 0 { out("layout.raw", false, "raw length is 0: the file was never finished") } else { out("layout.raw", true, format!("{} bytes of events", f.raw.len())) });

    // metadata
    let meta = metadata(&f, &mut o);

    // Event Payloads
    let need = [0x36u8, 0x37, 0x38, 0x39];
    let missing: Vec<String> = need.iter().filter(|c| !f.sizes.contains_key(c)).map(|c| format!("{c:#04x}")).collect();
    let ps_ok = f.raw.first() == Some(&0x35) && f.raw.len() > 1 && (f.raw[1] as usize) % 3 == 1;
    o.push(out("events.payloads", ps_ok && missing.is_empty(), if !ps_ok { "no well-formed Event Payloads (0x35) first".to_string() } else if missing.is_empty() { format!("{} event kinds listed", f.sizes.len()) } else { format!("not listed: {}", missing.join(" ")) }));

    let vn = ver(f.version);
    // sizes
    {
        let mut bad = Vec::new();
        if let Some(e) = &f.walk_error {
            bad.push(e.clone());
        }
        for (&c, &s) in &f.sizes {
            if let Some(m) = min_size(c, vn) {
                if (s as usize) < m {
                    bad.push(format!("{c:#04x} is {s:#x} bytes, version {} needs >= {m:#x}", vs(f.version)));
                }
            }
        }
        o.push(out("events.sizes", bad.is_empty(), if bad.is_empty() { format!("{} events walked to the raw end", f.events.len()) } else { bad.join("; ") }));
    }
    // order
    {
        let mut bad = Vec::new();
        let starts: Vec<usize> = f.events.iter().enumerate().filter(|(_, e)| e.cmd == 0x36).map(|(i, _)| i).collect();
        if starts != [1] {
            bad.push(format!("Game Start at event index {starts:?} (want exactly [1])"));
        }
        let ends: Vec<usize> = f.events.iter().enumerate().filter(|(_, e)| e.cmd == 0x39).map(|(i, _)| i).collect();
        if ends.len() != 1 || ends[0] + 1 != f.events.len() {
            bad.push(format!("Game End at event index {ends:?} of {} (want exactly one, last)", f.events.len()));
        }
        for e in f.events.iter().filter(|e| e.cmd == 0x10) {
            if e.b.len() < 0x205 || e.b[0x203] != 0x3D {
                bad.push(format!("Message Splitter at {} does not carry the Gecko List", e.at));
                break;
            }
        }
        o.push(out("events.order", bad.is_empty(), if bad.is_empty() { "0x35, 0x36 first; 0x39 last".to_string() } else { bad.join("; ") }));
    }
    let gs = f.events.iter().find(|e| e.cmd == 0x36).map(|e| e.b);
    o.push(out("gs.version", vn >= v(3, 0, 0), format!("version {}", vs(f.version))));
    let Some(gs) = gs else {
        for r in ["gs.players", "gs.connect_codes", "gs.match_id", "frames.continuity", "game_end"] {
            o.push(out(r, false, "no Game Start"));
        }
        return o;
    };
    let played_on = meta.as_ref().and_then(|m| m.get("playedOn")).and_then(Ub::as_str).unwrap_or("").to_string();
    // online play: Game Start major scene 8 (3.7.0). playedOn "network" alone is not it: a console streaming over
    // the network writes it too, with no connect codes.
    let network = gs.get(0x1A4) == Some(&8);
    let present: Vec<usize> = (0..4).filter(|&i| ptype(gs, i) != 3).collect();
    // players
    {
        let mut bad = Vec::new();
        for i in 0..4 {
            if ptype(gs, i) > 3 {
                bad.push(format!("p{} type {}", i + 1, ptype(gs, i)));
            }
        }
        if present.len() < 2 {
            bad.push(format!("{} player(s)", present.len()));
        }
        if network {
            for &i in &present {
                if ptype(gs, i) != 0 {
                    bad.push(format!("online game: p{} is type {} (not human)", i + 1, ptype(gs, i)));
                }
            }
        }
        if let Some(Ub::Obj(pl)) = meta.as_ref().and_then(|m| m.get("players")) {
            let mut keys: Vec<usize> = pl.iter().filter_map(|(k, _)| k.parse().ok()).collect();
            keys.sort();
            if keys.iter().any(|k| !present.contains(k)) {
                bad.push(format!("metadata players {keys:?} name a slot not in the game {present:?}"));
            }
        }
        let types: Vec<String> = present.iter().map(|&i| format!("p{}:{}", i + 1, ["human", "cpu", "demo", "empty"][ptype(gs, i).min(3) as usize])).collect();
        o.push(out("gs.players", bad.is_empty(), if bad.is_empty() { format!("{} ({})", types.join(" "), if network { "online" } else { played_on.as_str() }) } else { bad.join("; ") }));
    }
    // connect codes
    if vn < v(3, 9, 0) {
        o.push(na("gs.connect_codes", format!("version {} < 3.9.0", vs(f.version))));
    } else if !network {
        o.push(na("gs.connect_codes", format!("not an online game (major scene {}, playedOn {played_on:?})", gs.get(0x1A4).copied().unwrap_or(0))));
    } else {
        let mut bad = Vec::new();
        let mut codes = Vec::new();
        for &i in &present {
            let c = sjis_code(gs.get(0x221 + 10 * i..0x221 + 10 * (i + 1)).unwrap_or(&[]));
            let mc = meta.as_ref().and_then(|m| m.get("players")).and_then(|p| p.get(&i.to_string())).and_then(|p| p.get("names")).and_then(|n| n.get("code")).and_then(Ub::as_str).unwrap_or("").to_string();
            if !code_ok(&c) {
                bad.push(format!("p{}: Game Start code {c:?} is not NAME#NUM", i + 1));
            }
            if mc != c {
                bad.push(format!("p{}: metadata code {mc:?} != Game Start {c:?}", i + 1));
            }
            codes.push(c);
        }
        o.push(out("gs.connect_codes", bad.is_empty(), if bad.is_empty() { format!("{} codes", codes.len()) } else { bad.join("; ") }));
    }
    // match id
    if vn < v(3, 14, 0) || gs.len() < 0x2F9 {
        o.push(na("gs.match_id", format!("version {} < 3.14.0", vs(f.version))));
    } else {
        let id = &gs[0x2BE..0x2BE + 51];
        let n = id.iter().position(|&b| b == 0).unwrap_or(51);
        let pad_ok = id[n..].iter().all(|&b| b == 0);
        let text_ok = id[..n].iter().all(|&b| (0x20..0x7F).contains(&b));
        let (g, t) = (be32(gs, 0x2F1).unwrap_or(0), be32(gs, 0x2F5).unwrap_or(0));
        let ok = pad_ok && text_ok && (n == 0 || g >= 1);
        o.push(out("gs.match_id", ok, if n == 0 { format!("no session id (game {g}, tiebreak {t})") } else { format!("session id of {n} chars{}, game {g}, tiebreak {t}", if text_ok { "" } else { " (not printable ASCII)" }) }));
    }
    o.push(frames(&f, &present, vn, meta.as_ref()));
    o.push(game_end(&f, &present, vn));
    o
}

fn vs(v: [u8; 4]) -> String {
    format!("{}.{}.{}", v[0], v[1], v[2])
}

fn metadata(f: &File, o: &mut Vec<Outcome>) -> Option<Ub> {
    const KEY: &[u8] = b"U\x08metadata";
    if !f.tail.starts_with(KEY) {
        o.push(out("layout.metadata", false, "no metadata element after raw"));
        return None;
    }
    let mut r = UbReader { d: f.tail, p: KEY.len() };
    let m = match r.value(0) {
        Ok(m) => m,
        Err(e) => {
            o.push(out("layout.metadata", false, e));
            return None;
        }
    };
    let mut bad = Vec::new();
    if !matches!(m, Ub::Obj(_)) {
        bad.push("metadata is not an object".to_string());
    }
    if !matches!(m.get("startAt"), Some(Ub::Str(_))) {
        bad.push("startAt missing".into());
    }
    if !matches!(m.get("lastFrame"), Some(Ub::Int(_))) {
        bad.push("lastFrame missing".into());
    }
    if !matches!(m.get("players"), Some(Ub::Obj(_))) {
        bad.push("players missing".into());
    }
    if !matches!(m.get("playedOn"), Some(Ub::Str(_))) {
        bad.push("playedOn missing".into());
    }
    if &f.tail[r.p..] != b"}" {
        bad.push(format!("{} bytes after metadata (want the closing }})", f.tail.len() - r.p));
    }
    o.push(out("layout.metadata", bad.is_empty(), if bad.is_empty() { format!("playedOn {:?}", m.get("playedOn").and_then(Ub::as_str).unwrap_or("")) } else { bad.join("; ") }));
    Some(m)
}

fn frames(f: &File, present: &[usize], vn: u32, meta: Option<&Ub>) -> Outcome {
    const R: &str = "frames.continuity";
    if vn < v(3, 0, 0) {
        return na(R, "no Frame Bookend before 3.0.0");
    }
    let mut bad: Vec<String> = Vec::new();
    let mut first: Option<i32> = None;
    let mut top = i32::MIN;
    let mut finalized = i32::MIN;
    let (mut occurrences, mut rollbacks, mut steps_back) = (0u32, 0u32, 0u32);
    // pre/post seen for the open frame: bit per port
    let (mut pre, mut post) = (0u8, 0u8);
    let mut open: Option<i32> = None;
    let want: u8 = present.iter().fold(0, |m, &i| m | 1 << i);
    let note = |bad: &mut Vec<String>, m: String| {
        if bad.len() < 5 {
            bad.push(m);
        }
    };
    for e in &f.events {
        match e.cmd {
            0x3A | 0x37 | 0x38 => {
                let fr = be32(e.b, 1).unwrap_or(0) as i32;
                if open.is_none() {
                    open = Some(fr);
                    occurrences += 1;
                    if first.is_none() {
                        first = Some(fr);
                    }
                    if top != i32::MIN && fr <= top {
                        rollbacks += 1;
                        if vn >= v(3, 7, 0) && fr <= finalized {
                            note(&mut bad, format!("frame {fr} played again at or before the latest finalized frame {finalized}"));
                        }
                    } else if top != i32::MIN && fr != top + 1 {
                        note(&mut bad, format!("gap: frame {} follows {top}", fr));
                    }
                    top = top.max(fr);
                } else if open != Some(fr) {
                    note(&mut bad, format!("frame {fr} event inside frame {}", open.unwrap()));
                }
                let port = e.b.get(5).copied().unwrap_or(9);
                let follower = e.b.get(6).copied().unwrap_or(0) != 0;
                if !follower && port < 4 {
                    if e.cmd == 0x37 {
                        pre |= 1 << port;
                    } else if e.cmd == 0x38 {
                        post |= 1 << port;
                    }
                }
            }
            0x3C => {
                let fr = be32(e.b, 1).unwrap_or(0) as i32;
                if open != Some(fr) {
                    note(&mut bad, format!("bookend of frame {fr} closes {:?}", open));
                }
                if pre & want != want || post & want != want {
                    note(&mut bad, format!("frame {fr}: pre ports {pre:04b} post ports {post:04b}, want {want:04b}"));
                }
                if vn >= v(3, 7, 0) {
                    let lf = be32(e.b, 5).unwrap_or(0) as i32;
                    if lf > fr {
                        note(&mut bad, format!("frame {fr}: latest finalized {lf} is ahead of it"));
                    }
                    if lf < finalized {
                        steps_back += 1;
                    }
                    finalized = finalized.max(lf);
                }
                open = None;
                pre = 0;
                post = 0;
            }
            _ => {}
        }
    }
    if open.is_some() {
        note(&mut bad, format!("frame {} has no bookend", open.unwrap()));
    }
    if first != Some(-123) {
        note(&mut bad, format!("first frame {first:?} (want -123)"));
    }
    if let Some(Ub::Int(lf)) = meta.and_then(|m| m.get("lastFrame")) {
        if *lf as i32 != top {
            note(&mut bad, format!("metadata lastFrame {lf} != last frame {top}"));
        }
    }
    let d = format!("frames -123..{top}, {occurrences} frame occurrences, {rollbacks} rolled back, latest finalized stepped back {steps_back} times");
    if bad.is_empty() {
        out(R, true, d)
    } else {
        out(R, false, format!("{d}: {}", bad.join("; ")))
    }
}

fn game_end(f: &File, present: &[usize], vn: u32) -> Outcome {
    const R: &str = "game_end";
    let Some(e) = f.events.iter().rev().find(|e| e.cmd == 0x39) else { return out(R, false, "no Game End") };
    let method = e.b.get(1).copied().unwrap_or(0xFF);
    let mut bad = Vec::new();
    let known: &[u8] = if vn >= v(2, 0, 0) { &[1, 2, 7] } else { &[3] };
    if !known.contains(&method) {
        bad.push(format!("method {method} ({})", if method == 0 { "unresolved" } else { "unknown" }));
    }
    let mut d = format!("method {method} ({})", match method {
        1 => "TIME!",
        2 => "GAME!",
        3 => "resolved",
        7 => "no contest",
        _ => "?",
    });
    if vn >= v(2, 0, 0) {
        let l = e.b.get(2).copied().unwrap_or(0) as i8;
        if !(-1..=3).contains(&l) {
            bad.push(format!("LRAS initiator {l}"));
        }
        d += &format!(", LRAS {l}");
    }
    if vn >= v(3, 13, 0) && e.b.len() >= 7 {
        let pl: Vec<i8> = e.b[3..7].iter().map(|&b| b as i8).collect();
        let mut got: Vec<i8> = present.iter().map(|&i| pl[i]).collect();
        got.sort();
        let want: Vec<i8> = (0..present.len() as i8).collect();
        let absent_ok = (0..4).filter(|i| !present.contains(i)).all(|i| pl[i] == -1);
        if got != want || !absent_ok {
            bad.push(format!("placements {pl:?} for present slots {present:?}"));
        }
        d += &format!(", placements {pl:?}");
    }
    if bad.is_empty() {
        out(R, true, d)
    } else {
        out(R, false, format!("{d}: {}", bad.join("; ")))
    }
}

// ---------------------------------------------------------------------------------------------- two players' files

/// Each port's leader/follower Pre and Post of every frame, the last occurrence kept (a rolled-back frame is
/// replaced, as slippi-js's parser replaces it), up to the last frame.
pub fn final_frames(d: &[u8]) -> Result<(BTreeMap<(i32, u8, u8, u8), Vec<u8>>, Vec<u8>), String> {
    let f = split(d)?;
    if let Some(e) = &f.walk_error {
        return Err(e.clone());
    }
    let mut m = BTreeMap::new();
    let mut gs = Vec::new();
    for e in &f.events {
        match e.cmd {
            0x36 => gs = e.b.to_vec(),
            0x37 | 0x38 => {
                let fr = be32(e.b, 1).unwrap_or(0) as i32;
                m.insert((fr, e.b[5], e.b[6], e.cmd), e.b.to_vec());
            }
            _ => {}
        }
    }
    Ok((m, gs))
}

/// `pair.agree`: the two players' files of one game: the same match (Game Info Block and seed, Game Start
/// 0x5..0x141) and, frame by frame, byte-equal Pre-Frame and Post-Frame events for every port; the files may end up
/// to 7 frames apart (a stopped game: one side finalized frames the other never did).
pub fn agree(a: &[u8], b: &[u8]) -> Outcome {
    const R: &str = "pair.agree";
    let (fa, ga) = match final_frames(a) {
        Ok(x) => x,
        Err(e) => return out(R, false, format!("A: {e}")),
    };
    let (fb, gb) = match final_frames(b) {
        Ok(x) => x,
        Err(e) => return out(R, false, format!("B: {e}")),
    };
    let info_eq = ga.get(5..0x141).is_some() && ga.get(5..0x141) == gb.get(5..0x141);
    let ka: std::collections::BTreeSet<_> = fa.keys().collect();
    let kb: std::collections::BTreeSet<_> = fb.keys().collect();
    let common: Vec<_> = ka.intersection(&kb).collect();
    let frames = |m: &BTreeMap<(i32, u8, u8, u8), Vec<u8>>| (m.keys().next().map_or(0, |k| k.0), m.keys().next_back().map_or(0, |k| k.0));
    let (ra, rb) = (frames(&fa), frames(&fb));
    // a game stopped (not ended together, e.g. at a frame limit or a disconnect) leaves one file up to Slippi's
    // rollback window (7 frames) longer: allowed only past the shorter file's last frame
    let tail = ra.1.min(rb.1);
    let only = ka.symmetric_difference(&kb).filter(|k| k.0 <= tail).count();
    let ragged = (ra.1 - rb.1).abs();
    let mut diff = common.iter().filter(|k| fa[**k] != fb[**k]).map(|k| k.0);
    let first = diff.next();
    let ndiff = first.map_or(0, |_| 1 + diff.count());
    let d = format!("A frames {}..{}, B {}..{}, {} common events, {ndiff} differ{}, {only} in one file only before frame {tail}, ends {ragged} frame(s) apart, Game Start info {}", ra.0, ra.1, rb.0, rb.1, common.len(), first.map_or(String::new(), |f| format!(" (first at frame {f})")), if info_eq { "equal" } else { "DIFFERS" });
    out(R, info_eq && ndiff == 0 && only == 0 && ragged <= 7 && ra.0 == rb.0, d)
}

/// `pair.checksums`: two `frame,checksum` CSVs (`slippi-netplay --out`) have the same rows (one may run up to 7 rows
/// longer: frames the other side never finalized).
pub fn checksums(a: &str, b: &str) -> Outcome {
    const R: &str = "pair.checksums";
    let rows = |t: &str| t.lines().skip(1).filter(|l| !l.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let (ra, rb) = (rows(a), rows(b));
    let n = ra.len().min(rb.len());
    let first = ra.iter().zip(&rb).position(|(x, y)| x != y);
    // one side may have finalized up to 7 more frames (Slippi's rollback window) when the game was stopped
    let ok = first.is_none() && n > 0 && ra.len().abs_diff(rb.len()) <= 7;
    out(R, ok, match first {
        Some(i) => format!("{n} common rows, first difference {} vs {}", ra[i], rb[i]),
        None => format!("{} vs {} rows, equal over {n}", ra.len(), rb.len()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A conforming 3.18.0 network replay of `n` frames (-123..), two humans, our exporter's sizes; `tweak` edits
    /// the raw events before the file is made.
    fn make(n: i32, tweak: impl FnOnce(&mut Vec<Vec<u8>>)) -> Vec<u8> {
        let sizes = [(0x36u8, 0x2F8u16), (0x37, 0x42), (0x38, 0x54), (0x39, 6), (0x3A, 0xC), (0x3C, 8), (0x10, 0x204)];
        let mut evs: Vec<Vec<u8>> = Vec::new();
        let mut p = vec![0x35, 1 + 3 * sizes.len() as u8];
        for (c, s) in sizes {
            p.push(c);
            p.extend_from_slice(&s.to_be_bytes());
        }
        evs.push(p);
        let mut gs = vec![0u8; 1 + 0x2F8];
        gs[0] = 0x36;
        gs[1..5].copy_from_slice(&[3, 18, 0, 0]);
        gs[0x1A4] = 8; // online
        for i in 0..4 {
            gs[0x66 + 0x24 * i] = if i < 2 { 0 } else { 3 };
        }
        let codes = [b"TST\x81\x94123".as_slice(), b"FAK\x81\x94456".as_slice()];
        for (i, c) in codes.iter().enumerate() {
            gs[0x221 + 10 * i..0x221 + 10 * i + c.len()].copy_from_slice(c);
        }
        evs.push(gs);
        let mut sp = vec![0u8; 1 + 0x204];
        sp[0] = 0x10;
        sp[0x203] = 0x3D;
        sp[0x204] = 1;
        evs.push(sp);
        for f in -123..-123 + n {
            let mut fs = vec![0u8; 13];
            fs[0] = 0x3A;
            fs[1..5].copy_from_slice(&f.to_be_bytes());
            evs.push(fs);
            for port in 0..2u8 {
                for (c, s) in [(0x37u8, 0x42usize), (0x38, 0x54)] {
                    let mut e = vec![0u8; 1 + s];
                    e[0] = c;
                    e[1..5].copy_from_slice(&f.to_be_bytes());
                    e[5] = port;
                    e[10] = (f & 0xFF) as u8;
                    evs.push(e);
                }
            }
            let mut be = vec![0u8; 9];
            be[0] = 0x3C;
            be[1..5].copy_from_slice(&f.to_be_bytes());
            be[5..9].copy_from_slice(&f.to_be_bytes());
            evs.push(be);
        }
        evs.push(vec![0x39, 2, 0xFF, 0, 1, 0xFF, 0xFF]);
        tweak(&mut evs);
        let raw: Vec<u8> = evs.concat();
        let mut o = b"{U\x03raw[$U#l".to_vec();
        o.extend_from_slice(&(raw.len() as u32).to_be_bytes());
        o.extend_from_slice(&raw);
        o.extend_from_slice(b"U\x08metadata{U\x07startAtSU\x141970-01-01T00:00:00ZU\x09lastFramel");
        o.extend_from_slice(&(-123 + n - 1).to_be_bytes());
        o.extend_from_slice(b"U\x07players{U\x010{U\x05names{U\x07netplaySU\x01AU\x04codeSU\x07TST#123}}U\x011{U\x05names{U\x07netplaySU\x01BU\x04codeSU\x07FAK#456}}}U\x08playedOnSU\x07network}}");
        o
    }

    fn verdicts(d: &[u8]) -> Vec<(&'static str, Verdict)> {
        check(d).into_iter().map(|o| (o.rule, o.verdict)).collect()
    }
    fn failing(d: &[u8]) -> Vec<&'static str> {
        check(d).into_iter().filter(|o| o.verdict == Verdict::Fail).map(|o| o.rule).collect()
    }

    #[test]
    fn a_conforming_file_passes_every_rule() {
        let d = make(200, |_| {});
        let v = verdicts(&d);
        assert!(v.iter().all(|(_, x)| *x == Verdict::Pass), "{:?}", check(&d));
        assert_eq!(v.len(), 11);
    }

    #[test]
    fn unfinished_and_cut_files_fail_the_layout() {
        let mut d = make(10, |_| {});
        d[11..15].copy_from_slice(&0u32.to_be_bytes());
        assert!(failing(&d).contains(&"layout.raw"));
        let d = make(10, |_| {});
        assert_eq!(failing(&d[..d.len() / 2]), vec!["layout.raw"]);
    }

    #[test]
    fn a_gap_and_a_finalized_rollback_fail_continuity() {
        // drop frame -100's events (Frame Start .. Bookend: 6 events per frame, after 3 header events)
        let d = make(60, |e| {
            let at = 3 + 23 * 6;
            e.drain(at..at + 6);
        });
        assert_eq!(failing(&d), vec!["frames.continuity"]);
        // a rollback: frames -120..-118 played again after -117 (latest finalized -118 at that point: refused)
        let d = make(60, |e| {
            let again: Vec<Vec<u8>> = e[3 + 3 * 6..3 + 6 * 6].to_vec();
            e.splice(3 + 7 * 6..3 + 7 * 6, again);
        });
        let r = check(&d).into_iter().find(|o| o.rule == "frames.continuity").unwrap();
        assert_eq!(r.verdict, Verdict::Fail, "{}", r.detail);
        assert!(r.detail.contains("latest finalized"), "{}", r.detail);
    }

    #[test]
    fn a_rollback_after_the_finalized_frame_passes() {
        // frames re-sent with their bookend's latest finalized frame kept behind them
        let d = make(60, |e| {
            for k in 0..60 {
                e[3 + k * 6 + 5][5..9].copy_from_slice(&(-123i32).to_be_bytes());
            }
            let again: Vec<Vec<u8>> = e[3 + 3 * 6..3 + 6 * 6].to_vec();
            e.splice(3 + 7 * 6..3 + 7 * 6, again);
        });
        let r = check(&d).into_iter().find(|o| o.rule == "frames.continuity").unwrap();
        assert_eq!(r.verdict, Verdict::Pass, "{}", r.detail);
        assert!(r.detail.contains("3 rolled back"), "{}", r.detail);
    }

    #[test]
    fn game_end_codes_and_sizes_are_checked() {
        let d = make(10, |e| {
            let n = e.len();
            e[n - 1][1] = 0;
        });
        assert_eq!(failing(&d), vec!["game_end"]);
        let d = make(10, |e| {
            let n = e.len();
            e[n - 1][3] = 1; // both players first
        });
        assert_eq!(failing(&d), vec!["game_end"]);
        let d = make(10, |e| e.retain(|x| x[0] != 0x39));
        assert!(failing(&d).contains(&"events.order"));
        // a short Game Start for 3.18.0
        let d = make(10, |e| {
            e[0][3] = 0x00;
            e[0][4] = 0x10;
            e[1].truncate(0x11);
        });
        assert!(failing(&d).contains(&"events.sizes"));
    }

    #[test]
    fn codes_and_players_are_checked_on_online_games() {
        let d = make(10, |e| e[1][0x221 + 3] = b'-');
        assert_eq!(failing(&d), vec!["gs.connect_codes"]);
        let d = make(10, |e| e[1][0x66 + 0x24] = 1);
        assert_eq!(failing(&d), vec!["gs.players"]);
        assert!(code_ok("ABCD#123") && !code_ok("abc#1") && !code_ok("ABC123") && !code_ok("ABCDEFGH#1"));
    }

    #[test]
    fn match_ids_need_a_game_number() {
        let d = make(10, |e| e[1][0x2BE..0x2BE + 5].copy_from_slice(b"mode."));
        assert_eq!(failing(&d), vec!["gs.match_id"]);
        let d = make(10, |e| {
            e[1][0x2BE..0x2BE + 5].copy_from_slice(b"mode.");
            e[1][0x2F1 + 3] = 1;
        });
        assert!(failing(&d).is_empty());
    }

    #[test]
    fn the_two_players_files_agree_unless_a_frame_differs() {
        let a = make(30, |_| {});
        assert_eq!(agree(&a, &a).verdict, Verdict::Pass);
        assert_eq!(agree(&a, &make(27, |_| {})).verdict, Verdict::Pass, "3 frames apart");
        assert_eq!(agree(&a, &make(20, |_| {})).verdict, Verdict::Fail, "10 frames apart");
        let b = make(30, |e| e[3 + 10 * 6 + 2][20] ^= 1);
        let r = agree(&a, &b);
        assert_eq!(r.verdict, Verdict::Fail);
        assert!(r.detail.contains("first at frame -113"), "{}", r.detail);
        assert_eq!(checksums("frame,checksum\n1,AB\n2,CD\n", "frame,checksum\n1,AB\n2,CD\n").verdict, Verdict::Pass);
        assert_eq!(checksums("frame,checksum\n1,AB\n2,CD\n", "frame,checksum\n1,AB\n2,CE\n").verdict, Verdict::Fail);
    }

    #[test]
    fn ubjson_reads_optimized_containers() {
        let d = b"{#U\x02U\x01ai\xffU\x01b[$U#U\x03\x01\x02\x03";
        let v = UbReader { d, p: 0 }.value(0).unwrap();
        assert_eq!(v.get("a"), Some(&Ub::Int(-1)));
        assert_eq!(v.get("b"), Some(&Ub::Arr(vec![Ub::Int(1), Ub::Int(2), Ub::Int(3)])));
    }

    /// `SLPCONFORM_LIST=paths.txt cargo test -p melee_data --lib slp_conform::tests::list -- --ignored --nocapture`:
    /// the pure rules over local replays (numbers only: one verdict line per rule failure, totals per rule). For
    /// runs without a game slot; `melee slpconform` adds the playback and broadcast rules.
    #[test]
    #[ignore]
    fn list() {
        let Ok(l) = std::env::var("SLPCONFORM_LIST") else { return };
        let mut tally: BTreeMap<&'static str, [u32; 3]> = BTreeMap::new();
        let mut files = 0;
        for p in std::fs::read_to_string(l).unwrap().lines().filter(|x| !x.trim().is_empty()) {
            let Ok(d) = crate::slp::read_replay(p.trim()) else { continue };
            files += 1;
            let name = std::path::Path::new(p.trim()).file_name().unwrap().to_string_lossy().to_string();
            for o in check(&d) {
                let k = match o.verdict {
                    Verdict::Pass => 0,
                    Verdict::Fail => 1,
                    Verdict::NotApplicable => 2,
                };
                tally.entry(o.rule).or_default()[k] += 1;
                if o.verdict == Verdict::Fail {
                    println!("FAIL {name} {} {}", o.rule, o.detail);
                }
            }
        }
        println!("{files} files");
        for (r, [p, f, n]) in tally {
            println!("{r:<19} pass {p} fail {f} n/a {n}");
        }
    }

    #[test]
    fn every_rule_has_a_spec_line() {
        for id in ["layout.raw", "layout.metadata", "events.payloads", "events.sizes", "events.order", "gs.version", "gs.players", "gs.connect_codes", "gs.match_id", "frames.continuity", "game_end", "playback.slpcheck", "stream.cursor", "stream.reassembly"] {
            assert_ne!(rule_info(id).0, "?", "{id}");
        }
    }
}
