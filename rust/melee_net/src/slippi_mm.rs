//! The client half of Slippi's matchmaking protocol (`Externals/SlippiRustExtensions/matchmaking`: `protocol.rs`,
//! `client.rs`; `SlippiMatchmaking.cpp`'s `match` handler), enough to be paired through a matchmaking server with
//! a Slippi Dolphin. Plain WebSocket (RFC 6455 client: masked frames, text only, ping answered) over TCP.
//!
//! **Loopback by default.** [`join`] refuses any address that is not 127.0.0.1 (the local mock server,
//! `tools/rust-port/slippi/mock_mm.py`). Only [`join_to`] with [`Target::Real`], which the `melee slippi-netplay
//! --mm-real` flag alone selects, reaches another host: `ws://` or `wss://` (TLS: the `real-net` feature), with the
//! account's play key in the user record. No STUN: the only candidate is the host address.
//!
//! Flow: `join{user, search{mode, connectCode}, appVersion, port, ipAddressLan, candidates, natType}` ->
//! `joined{ticketId, token}`, `status`... -> `match{matchId, isHost, players[{port, isLocalPlayer, ipAddress,
//! ipAddressLan, ...}], stages, items}` or `error{error}`.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// A tiny JSON value (what the server sends: objects, arrays, strings, numbers, bools, null).
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, k: &str) -> Option<&Json> {
        match self {
            Json::Obj(v) => v.iter().find(|(a, _)| a == k).map(|(_, b)| b),
            _ => None,
        }
    }
    pub fn str(&self) -> Option<&str> {
        if let Json::Str(s) = self { Some(s) } else { None }
    }
    pub fn num(&self) -> Option<f64> {
        if let Json::Num(n) = self { Some(*n) } else { None }
    }
    pub fn bool(&self) -> Option<bool> {
        if let Json::Bool(b) = self { Some(*b) } else { None }
    }
    pub fn arr(&self) -> &[Json] {
        if let Json::Arr(a) = self { a } else { &[] }
    }

    /// None on a syntax error, input over [`melee_core::inlimits::JSON_MAX_BYTES`], or nesting deeper than
    /// [`melee_core::inlimits::JSON_MAX_DEPTH`] (a server's `[[[[...` would otherwise overflow the stack).
    pub fn parse(s: &str) -> Option<Json> {
        melee_core::inlimits::json_size_ok(s.len()).ok()?;
        Self::parse_capped(s, usize::MAX)
    }

    /// [`Json::parse`] with its own size cap `max` instead of [`melee_core::inlimits::JSON_MAX_BYTES`] (a reader that
    /// already capped the input, as the broadcast viewer's catch-up messages; the depth cap stays).
    pub fn parse_capped(s: &str, max: usize) -> Option<Json> {
        if s.len() > max {
            return None;
        }
        let b = s.as_bytes();
        let mut i = 0;
        let v = parse_value(b, &mut i, 0)?;
        skip_ws(b, &mut i);
        (i == b.len()).then_some(v)
    }
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn parse_str(b: &[u8], i: &mut usize) -> Option<String> {
    if b.get(*i) != Some(&b'"') {
        return None;
    }
    *i += 1;
    let mut out: Vec<u8> = Vec::new();
    while *i < b.len() {
        let c = b[*i];
        *i += 1;
        match c {
            b'"' => return String::from_utf8(out).ok(),
            b'\\' => {
                let e = *b.get(*i)?;
                *i += 1;
                match e {
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    b'r' => out.push(b'\r'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'u' => {
                        let h = std::str::from_utf8(b.get(*i..*i + 4)?).ok()?;
                        *i += 4;
                        let c = char::from_u32(u32::from_str_radix(h, 16).ok()?).unwrap_or('?');
                        let mut t = [0u8; 4];
                        out.extend_from_slice(c.encode_utf8(&mut t).as_bytes());
                    }
                    o => out.push(o),
                }
            }
            o => out.push(o),
        }
    }
    None
}

fn parse_value(b: &[u8], i: &mut usize, depth: u32) -> Option<Json> {
    if depth >= melee_core::inlimits::JSON_MAX_DEPTH {
        return None;
    }
    skip_ws(b, i);
    match *b.get(*i)? {
        b'{' => {
            *i += 1;
            let mut v = Vec::new();
            loop {
                skip_ws(b, i);
                if b.get(*i) == Some(&b'}') {
                    *i += 1;
                    return Some(Json::Obj(v));
                }
                let k = parse_str(b, i)?;
                skip_ws(b, i);
                if b.get(*i) != Some(&b':') {
                    return None;
                }
                *i += 1;
                v.push((k, parse_value(b, i, depth + 1)?));
                skip_ws(b, i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b'}') => {}
                    _ => return None,
                }
            }
        }
        b'[' => {
            *i += 1;
            let mut v = Vec::new();
            loop {
                skip_ws(b, i);
                if b.get(*i) == Some(&b']') {
                    *i += 1;
                    return Some(Json::Arr(v));
                }
                v.push(parse_value(b, i, depth + 1)?);
                skip_ws(b, i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b']') => {}
                    _ => return None,
                }
            }
        }
        b'"' => parse_str(b, i).map(Json::Str),
        b't' if b[*i..].starts_with(b"true") => {
            *i += 4;
            Some(Json::Bool(true))
        }
        b'f' if b[*i..].starts_with(b"false") => {
            *i += 5;
            Some(Json::Bool(false))
        }
        b'n' if b[*i..].starts_with(b"null") => {
            *i += 4;
            Some(Json::Null)
        }
        _ => {
            let s = *i;
            while *i < b.len() && (b[*i].is_ascii_digit() || b"+-.eE".contains(&b[*i])) {
                *i += 1;
            }
            std::str::from_utf8(&b[s..*i]).ok()?.parse().ok().map(Json::Num)
        }
    }
}

/// JSON string literal.
pub fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o += "\\\"",
            '\\' => o += "\\\\",
            c if (c as u32) < 0x20 => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o + "\""
}

/// The Slippi netplay version this port speaks, sent as the join's `appVersion` (Hero's `SLIPPI_SEMVER`,
/// port/runtime/hle/slippi_net.cpp). Slippi's servers refuse a join whose version they do not accept, so this is a
/// release number, never a beta tag.
pub const SLIPPI_SEMVER: &str = "3.7.0";

/// Hero's `release_version_valid` (slippi_version.h): 2 to 4 dotted numbers of at most 8 digits. An absent,
/// truncated or malformed version is not evidence of compatibility.
pub fn release_version_valid(v: &str) -> bool {
    let (mut parts, mut digits) = (0u32, 0u32);
    for c in v.chars() {
        if c.is_ascii_digit() {
            digits += 1;
            if digits > 8 {
                return false;
            }
        } else if c == '.' && digits > 0 && parts < 3 {
            parts += 1;
            digits = 0;
        } else {
            return false;
        }
    }
    digits > 0 && (2..=3).contains(&parts)
}

/// Hero's `version_newer`: dotted `a` newer than `b` ("3.6.10" > "3.6.4"); a tag after the numbers is ignored, a
/// missing part counts as 0, an empty `a` is never newer.
pub fn version_newer(a: &str, b: &str) -> bool {
    fn parts(s: &str) -> [u64; 4] {
        let mut out = [0u64; 4];
        let mut rest = s;
        for slot in out.iter_mut() {
            let n = rest.bytes().take_while(u8::is_ascii_digit).count();
            *slot = rest[..n].parse().unwrap_or(0);
            rest = &rest[n..];
            match rest.strip_prefix('.') {
                Some(r) => rest = r,
                None => break,
            }
        }
        out
    }
    parts(a) > parts(b)
}

/// The version gate (Hero's `Matchmaking::FindMatch`): the account (user.json `latestVersion`) or the service names
/// a newer Slippi than this build speaks, so it stays out of matchmaking. The message is Hero's, with this game's name.
pub fn version_gate(latest: &str) -> Result<(), String> {
    if release_version_valid(latest) && version_newer(latest, SLIPPI_SEMVER) {
        Err(format!("Slippi {latest} is out. Update Melee"))
    } else {
        Ok(())
    }
}

/// What we tell the server about ourselves.
#[derive(Clone, Debug)]
pub struct JoinRequest {
    pub uid: String,
    /// the account's play key (empty for the mock); never logged
    pub play_key: String,
    /// our LAN address as the server is told it (`ipAddressLan`, the host candidate); empty: 127.0.0.1
    pub lan_ip: String,
    pub display_name: String,
    pub connect_code: String,
    /// 2 = direct (0 ranked, 1 unranked, 3 teams, 4 party)
    pub mode: u8,
    /// the opponent's code for direct mode
    pub search_code: String,
    pub app_version: String,
    /// our netplay (ENet) UDP port; the netplay client binds it after the match is found
    pub port: u16,
    /// Hero's `build_join`: the netplay port's public address as STUN saw it (the `srflx` candidate; it also
    /// becomes the join's `port`). None: the server falls back to the address it observes.
    pub reflexive: Option<std::net::SocketAddrV4>,
    /// "cone", "symmetric" or "unknown" (Hero's `classify_nat` of two STUN answers); empty: not sent
    pub nat_type: String,
}

#[derive(Clone, Debug)]
pub struct MatchPlayer {
    pub port: u8,
    pub is_local: bool,
    pub uid: String,
    pub display_name: String,
    pub connect_code: String,
    pub ip_address: String,
    pub ip_address_lan: String,
    /// The player's 16 quick-chat messages (`chatMessages`, Slippi Dolphin's `UserInfo::chatMessages`); empty when the
    /// server sent none. The online select's chat bubbles show a player's own wording (`slippi_chat`).
    pub chat_messages: Vec<String>,
}

/// The server's `match` message.
#[derive(Clone, Debug)]
pub struct MatchResult {
    pub match_id: String,
    /// is_decider for the netplay client
    pub is_host: bool,
    pub players: Vec<MatchPlayer>,
    pub stages: Vec<u16>,
    pub items: u32,
}

impl MatchResult {
    /// `m_local_player_idx` (port - 1 of the isLocalPlayer entry).
    pub fn local_index(&self) -> Option<u8> {
        self.players.iter().find(|p| p.is_local).map(|p| p.port.saturating_sub(1))
    }
    /// The remote addresses as Hero's `remote_address` (slippi_address.h) picks them: (index, first, fallback).
    /// Same external IP and a distinct LAN address: the LAN address first, the public one as the fallback.
    pub fn remote_addresses(&self) -> Vec<(u8, String, Option<String>)> {
        let Some(me) = self.players.iter().find(|p| p.is_local) else { return Vec::new() };
        let my_ext = me.ip_address.split(':').next().unwrap_or("").to_string();
        self.players
            .iter()
            .filter(|p| !p.is_local)
            .map(|p| {
                let ext = p.ip_address.split(':').next().unwrap_or("");
                let lan = &p.ip_address_lan;
                if ext == my_ext && !lan.is_empty() && *lan != p.ip_address {
                    (p.port.saturating_sub(1), lan.clone(), Some(p.ip_address.clone()))
                } else {
                    (p.port.saturating_sub(1), p.ip_address.clone(), None)
                }
            })
            .collect()
    }

    pub fn from_json(j: &Json) -> Option<MatchResult> {
        // `match` (the WebSocket service) or `get-ticket-resp` (the ENet service of Slippi Dolphin 3.x)
        if !matches!(j.get("type")?.str()?, "match" | "get-ticket-resp") {
            return None;
        }
        let s = |o: &Json, k: &str| o.get(k).and_then(|v| v.str()).unwrap_or("").to_string();
        Some(MatchResult {
            match_id: s(j, "matchId"),
            is_host: j.get("isHost").and_then(|v| v.bool()).unwrap_or(false),
            players: j
                .get("players")?
                .arr()
                .iter()
                .map(|p| MatchPlayer {
                    port: p.get("port").and_then(|v| v.num()).unwrap_or(0.0) as u8,
                    is_local: p.get("isLocalPlayer").and_then(|v| v.bool()).unwrap_or(false),
                    uid: s(p, "uid"),
                    display_name: s(p, "displayName"),
                    connect_code: s(p, "connectCode"),
                    ip_address: s(p, "ipAddress"),
                    ip_address_lan: s(p, "ipAddressLan"),
                    chat_messages: p.get("chatMessages").map(|a| a.arr().iter().filter_map(|m| m.str()).map(str::to_string).collect()).unwrap_or_default(),
                })
                .collect(),
            stages: j.get("stages").map(|a| a.arr().iter().filter_map(|v| v.num()).map(|n| n as u16).collect()).unwrap_or_default(),
            items: j.get("items").and_then(|v| v.num()).unwrap_or(0.0) as u32,
        })
    }
}

/// The LAN address the join advertises: an IPv4 literal only (Slippi's service and every client speak IPv4; an IPv6
/// or a name in `lan_ip` would hand the opponent an address its client cannot use), else 127.0.0.1 as when unknown.
pub fn advertised_lan_ip(lan_ip: &str) -> String {
    match lan_ip.parse::<Ipv4Addr>() {
        Ok(ip) if !ip.is_unspecified() => ip.to_string(),
        _ => {
            if !lan_ip.is_empty() {
                eprintln!("slippi: mm: the LAN address is not IPv4; the join advertises 127.0.0.1 instead");
            }
            "127.0.0.1".into()
        }
    }
}

/// `join` as `protocol.rs` serializes it (the search code goes as its Shift-JIS bytes; ASCII codes are those bytes).
pub fn join_message(r: &JoinRequest) -> String {
    // Hero's `join_json` (slippi_mm_service.cpp, the 3.7.0 service): `port` is the public (STUN) port when known,
    // candidates are `{ip, port, type}` (srflx first, then the LAN host), natType from two STUN answers
    let lan_ip = &advertised_lan_ip(&r.lan_ip);
    let lan = format!("{lan_ip}:{}", r.port);
    let mut cands = Vec::new();
    if let Some(x) = r.reflexive {
        cands.push(format!("{{\"ip\":{},\"port\":{},\"type\":\"srflx\"}}", quote(&x.ip().to_string()), x.port()));
    }
    cands.push(format!("{{\"ip\":{},\"port\":{},\"type\":\"host\"}}", quote(lan_ip), r.port));
    let mut s = format!(
        "{{\"type\":\"join\",\"user\":{{\"uid\":{},\"playKey\":{},\"connectCode\":{},\"displayName\":{}}},\"search\":{{\"mode\":{},\"connectCode\":[{}]}},\"appVersion\":{},\"port\":{},\"ipAddressLan\":{},\"candidates\":[{}]",
        quote(&r.uid),
        quote(&r.play_key),
        quote(&r.connect_code),
        quote(&r.display_name),
        r.mode,
        r.search_code.bytes().map(|b| b.to_string()).collect::<Vec<_>>().join(","),
        quote(&r.app_version),
        r.reflexive.map(|x| x.port()).unwrap_or(r.port),
        quote(&lan),
        cands.join(","),
    );
    if !r.nat_type.is_empty() {
        s += &format!(",\"natType\":{}", quote(&r.nat_type));
    }
    s.push('}');
    s
}

/// Which servers a connection may reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// `ws://127.0.0.1:PORT/...` only (the default: the local mock).
    Loopback,
    /// Any host over `wss://`, plain `ws://` to loopback only (Slippi's real matchmaking; `--mm-real` only).
    Real,
    /// `ws://` to a literal private IPv4 address (loopback, 10/8, 172.16/12, 192.168/16, link-local): a mock server on
    /// another machine of the same LAN, or across a WSL/VM virtual switch (`--mm-lan`, the cross-OS tests).
    Lan,
}

/// A host [`Target::Real`] may reach over plain `ws://`: a literal loopback address or `localhost`.
fn plain_ok(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    h.eq_ignore_ascii_case("localhost") || h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The resolved address a [`Target::Real`] connection dials: the first, or with `v4_only` the first IPv4 (a name
/// that resolves IPv6 first, as `mm.slippi.gg` may on a dual-stack network, still goes over IPv4).
fn pick_addr(mut addrs: impl Iterator<Item = std::net::SocketAddr>, v4_only: bool) -> Option<std::net::SocketAddr> {
    if v4_only {
        addrs.find(|a| a.is_ipv4())
    } else {
        addrs.next()
    }
}

/// The address a [`Target::Lan`] connection may reach.
fn lan_ok(ip: Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_private() || ip.is_link_local()
}

enum Stream {
    Plain(TcpStream),
    #[cfg(feature = "real-net")]
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(b),
            #[cfg(feature = "real-net")]
            Stream::Tls(s) => s.read(b),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(b),
            #[cfg(feature = "real-net")]
            Stream::Tls(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            #[cfg(feature = "real-net")]
            Stream::Tls(s) => s.flush(),
        }
    }
}

/// A WebSocket client connection (text frames).
pub struct Ws {
    s: Stream,
    buf: Vec<u8>,
    mask: u32,
    /// Bytes of an oversized frame still to be thrown away as they arrive ([`melee_core::inlimits::WS_MAX_FRAME`]).
    skip: u64,
    /// The largest frame / text message kept ([`Ws::set_max_message`]; default the inlimits caps).
    max_msg: usize,
    /// A fragmented text message being put together (RFC 6455 5.4: a text frame without FIN, then continuations).
    frag: Option<Vec<u8>>,
}

impl Ws {
    /// `ws://127.0.0.1:PORT/PATH` only.
    pub fn connect(url: &str, timeout: Duration) -> Result<Ws, String> {
        Self::connect_to(url, timeout, Target::Loopback)
    }

    /// With [`Target::Real`]: `ws://` or `wss://` to any host (a name is resolved; `wss://` defaults to port 443).
    pub fn connect_to(url: &str, timeout: Duration, target: Target) -> Result<Ws, String> {
        Self::connect_with(url, timeout, target, "")
    }

    /// [`Ws::connect_to`] over IPv4 only, as stock Slippi reaches its matchmaking service (and as [`join_enet`]
    /// does): the service sees the address the join comes from, and an IPv6 one is no use to an IPv4 opponent.
    pub fn connect_v4(url: &str, timeout: Duration, target: Target) -> Result<Ws, String> {
        Self::connect_inner(url, timeout, target, "", true)
    }

    /// The request target (path and query) of a `ws://` / `wss://` URL, exactly as [`Ws::connect_with`] sends it.
    pub fn request_target(url: &str) -> String {
        let rest = url.strip_prefix("wss://").or_else(|| url.strip_prefix("ws://")).unwrap_or(url);
        rest.split_once('/').map(|(_, b)| format!("/{b}")).unwrap_or_else(|| "/".into())
    }

    /// [`Ws::connect_to`] with extra request header lines (`extra`: each line ending in `\r\n`).
    pub fn connect_with(url: &str, timeout: Duration, target: Target, extra: &str) -> Result<Ws, String> {
        Self::connect_inner(url, timeout, target, extra, false)
    }

    fn connect_inner(url: &str, timeout: Duration, target: Target, extra: &str, v4_only: bool) -> Result<Ws, String> {
        let (tls, rest) = match (url.strip_prefix("ws://"), url.strip_prefix("wss://")) {
            (Some(r), _) => (false, r),
            (_, Some(r)) => (true, r),
            _ => return Err("only ws:// or wss:// URLs".into()),
        };
        let (hostport, path) = rest.split_once('/').map(|(a, b)| (a, format!("/{b}"))).unwrap_or((rest, "/".into()));
        let (host, port) = match hostport.split_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "bad port")?),
            None if tls => (hostport, 443),
            None => (hostport, 80),
        };
        let addr = match target {
            Target::Loopback => {
                if tls {
                    return Err("wss:// is a real server: it needs --mm-real".into());
                }
                let ip: Ipv4Addr = host.parse().map_err(|_| "the matchmaking host must be a literal IPv4 address".to_string())?;
                if !ip.is_loopback() {
                    return Err(format!("{ip} is not loopback: only a local mock matchmaking server is allowed (a real server needs --mm-real)"));
                }
                SocketAddrV4::new(ip, port).into()
            }
            Target::Real => {
                // the join carries the uid, playKey and connect code, YouGame's rooms URL a ticket: plain ws:// only to
                // this machine (security audit L8)
                if !tls && !plain_ok(host) {
                    return Err("a real server must be wss:// (plain ws:// only to 127.0.0.1)".into());
                }
                pick_addr((host, port).to_socket_addrs().map_err(|e| format!("resolve the server host: {e}"))?, v4_only).ok_or(if v4_only { "no IPv4 address" } else { "no address" })?
            }
            Target::Lan => {
                if tls {
                    return Err("wss:// is a real server: it needs --mm-real".into());
                }
                let ip: Ipv4Addr = host.parse().map_err(|_| "the matchmaking host must be a literal IPv4 address".to_string())?;
                if !lan_ok(ip) {
                    return Err(format!("{ip} is not a private address: --mm-lan reaches a mock server on the LAN only"));
                }
                SocketAddrV4::new(ip, port).into()
            }
        };
        let s = TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
        s.set_nodelay(true).ok();
        s.set_read_timeout(Some(timeout)).ok();
        s.set_write_timeout(Some(timeout)).ok();
        let deadline = std::time::Instant::now() + timeout;
        let s = if tls { Self::tls(host, s)? } else { Stream::Plain(s) };
        let key = "R0QtbWVsZWUtc2xpcHBpMw=="; // any 16 bytes, base64
        let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n{extra}\r\n");
        let mut ws = Ws { s, buf: Vec::new(), mask: 0x5EED_1234, skip: 0, max_msg: melee_core::inlimits::WS_MAX_MESSAGE, frag: None };
        ws.s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        loop {
            if let Some(p) = ws.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&ws.buf[..p]).to_string();
                ws.buf.drain(..p + 4);
                if !head.starts_with("HTTP/1.1 101") {
                    return Err(format!("upgrade refused: {}", head.lines().next().unwrap_or("")));
                }
                return Ok(ws);
            }
            if ws.buf.len() > melee_core::inlimits::WS_MAX_HANDSHAKE {
                return Err(format!("upgrade answer over {} bytes", melee_core::inlimits::WS_MAX_HANDSHAKE));
            }
            // a server dripping the answer a byte at a time stops at the connect timeout, not one per read
            if std::time::Instant::now() > deadline {
                return Err("upgrade answer timed out".into());
            }
            ws.fill()?;
        }
    }

    #[cfg(feature = "real-net")]
    fn tls(host: &str, s: TcpStream) -> Result<Stream, String> {
        use std::sync::Arc;
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
        let c = rustls::ClientConnection::new(Arc::new(cfg), name).map_err(|e| e.to_string())?;
        Ok(Stream::Tls(Box::new(rustls::StreamOwned::new(c, s))))
    }
    #[cfg(not(feature = "real-net"))]
    fn tls(_host: &str, _s: TcpStream) -> Result<Stream, String> {
        Err("wss:// needs a build with the melee_net `real-net` feature".into())
    }

    /// Socket read / write timeouts after the handshake (None = block).
    pub fn set_timeouts(&self, read: Option<Duration>, write: Option<Duration>) {
        let tcp = match &self.s {
            Stream::Plain(s) => s,
            #[cfg(feature = "real-net")]
            Stream::Tls(s) => &s.sock,
        };
        tcp.set_read_timeout(read).ok();
        tcp.set_write_timeout(write).ok();
    }

    /// How long one read may block (`recv_text` then returns a "timed out" error; buffered data is kept).
    pub fn set_read_timeout(&mut self, d: Duration) {
        let t = Some(d.max(Duration::from_millis(1)));
        match &self.s {
            Stream::Plain(s) => s.set_read_timeout(t).ok(),
            #[cfg(feature = "real-net")]
            Stream::Tls(s) => s.sock.set_read_timeout(t).ok(),
        };
    }

    /// Raise (or lower) the frame / message cap for this connection: a Slippi broadcast catch-up answer can carry a
    /// whole game's events in one message (several MB), which the default 1 MiB cap would drop.
    pub fn set_max_message(&mut self, n: usize) {
        self.max_msg = n;
    }

    /// Close the connection (a close frame; errors ignored).
    pub fn close(&mut self) {
        let _ = self.send_frame(8, &[0x03, 0xE8]);
    }

    fn fill(&mut self) -> Result<(), String> {
        let mut t = [0u8; 4096];
        match self.s.read(&mut t) {
            Ok(0) => Err("connection closed".into()),
            Ok(n) => {
                self.buf.extend_from_slice(&t[..n]);
                Ok(())
            }
            // a read timeout by its kind, not its words: Windows says "timed out (os error 10060)", Unix
            // "Resource temporarily unavailable (os error 11)" (EAGAIN); callers match READ_TIMED_OUT
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Err(READ_TIMED_OUT.into()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn send_frame(&mut self, op: u8, data: &[u8]) -> Result<(), String> {
        let mut f = vec![0x80 | op];
        let n = data.len();
        if n < 126 {
            f.push(0x80 | n as u8);
        } else if n < 65536 {
            f.push(0x80 | 126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        } else {
            f.push(0x80 | 127);
            f.extend_from_slice(&(n as u64).to_be_bytes());
        }
        self.mask = self.mask.wrapping_mul(1664525).wrapping_add(1013904223);
        let m = self.mask.to_be_bytes();
        f.extend_from_slice(&m);
        f.extend(data.iter().enumerate().map(|(i, b)| b ^ m[i % 4]));
        self.s.write_all(&f).map_err(|e| e.to_string())
    }

    pub fn send_text(&mut self, t: &str) -> Result<(), String> {
        self.send_frame(1, t.as_bytes())
    }

    /// The next text message (pings answered, other frames skipped); `Err` on close or timeout. A frame longer than
    /// [`melee_core::inlimits::WS_MAX_FRAME`] (or a text message over [`melee_core::inlimits::WS_MAX_MESSAGE`]) is
    /// dropped unread, with a log line: its bytes are discarded as they arrive, never buffered.
    pub fn recv_text(&mut self) -> Result<String, String> {
        self.recv_text_until(None)
    }

    /// [`Ws::recv_text`] that gives up with [`READ_TIMED_OUT`] after `d` even while bytes or control frames keep
    /// arriving (a caller's loop gets its turn; buffered data and a message being put together are kept).
    pub fn recv_text_within(&mut self, d: Duration) -> Result<String, String> {
        self.recv_text_until(Some(std::time::Instant::now() + d))
    }

    fn recv_text_until(&mut self, deadline: Option<std::time::Instant>) -> Result<String, String> {
        loop {
            if deadline.is_some_and(|t| std::time::Instant::now() > t) {
                return Err(READ_TIMED_OUT.into());
            }
            if self.skip > 0 {
                let k = (self.buf.len() as u64).min(self.skip) as usize;
                self.buf.drain(..k);
                self.skip -= k as u64;
                if self.skip > 0 {
                    self.fill()?;
                    continue;
                }
            }
            match next_frame_capped(&self.buf, self.max_msg as u64) {
                Frame::Partial => {}
                Frame::Oversize { header, len } => {
                    eprintln!("ws: dropped a {len}-byte frame (opcode {:#x}): over the {}-byte cap", self.buf[0] & 0x0F, self.max_msg);
                    self.buf.drain(..header);
                    self.skip = len;
                    // a dropped piece spoils the message it belongs to
                    self.frag = None;
                    continue;
                }
                Frame::Whole { op, header, len, mask, fin } => {
                    let mut data: Vec<u8> = self.buf[header..header + len].to_vec();
                    if let Some(m) = mask {
                        data.iter_mut().enumerate().for_each(|(i, b)| *b ^= m[i % 4]);
                    }
                    self.buf.drain(..header + len);
                    // RFC 6455 5.5: control frames are whole and at most 125 bytes (a 64 MiB ping is not echoed)
                    if op & 0x08 != 0 && (!fin || len > 125) {
                        return Err(format!("protocol error: a {len}-byte control frame (opcode {op:#x})"));
                    }
                    // a new data frame while a fragmented message is open: that message is broken, drop it
                    if (op == 1 || op == 2) && self.frag.take().is_some() {
                        eprintln!("ws: dropped an unfinished fragmented message");
                    }
                    // fragments: a text frame without FIN starts a message, continuations (op 0) add to it
                    let (op, data) = match (op, fin) {
                        (1, false) => {
                            self.frag = Some(data);
                            continue;
                        }
                        (0, _) => {
                            let Some(mut m) = self.frag.take() else { continue };
                            if m.len().saturating_add(data.len()) > self.max_msg {
                                eprintln!("ws: dropped a fragmented text message: over the {}-byte cap", self.max_msg);
                                continue;
                            }
                            m.extend_from_slice(&data);
                            if !fin {
                                self.frag = Some(m);
                                continue;
                            }
                            (1, m)
                        }
                        x => (x.0, data),
                    };
                    match op {
                        1 if data.len() > self.max_msg => {
                            eprintln!("ws: dropped a {}-byte text message: over the {}-byte cap", data.len(), self.max_msg);
                        }
                        1 => return String::from_utf8(data).map_err(|e| e.to_string()),
                        8 => {
                            let code = if data.len() >= 2 { u16::from_be_bytes([data[0], data[1]]) } else { 1005 };
                            return Err(format!("server closed the connection (code {code})"));
                        }
                        9 => self.send_frame(10, &data)?,
                        _ => {}
                    }
                    continue;
                }
            }
            self.fill()?;
        }
    }
}

/// One WebSocket frame at the start of a receive buffer ([`next_frame`]).
#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    /// Not all of the header or payload has arrived.
    Partial,
    /// A frame whose payload is longer than [`melee_core::inlimits::WS_MAX_FRAME`]: `header` bytes, then `len` to skip.
    Oversize { header: usize, len: u64 },
    /// A whole frame: opcode, header bytes (with the mask key), payload bytes, the mask key if masked, the FIN bit.
    Whole { op: u8, header: usize, len: usize, mask: Option<[u8; 4]>, fin: bool },
}

/// Read the frame at the start of `buf` (RFC 6455 5.2). The payload length is checked against
/// [`melee_core::inlimits::WS_MAX_FRAME`] as soon as the header is in, before anything is buffered for it.
pub fn next_frame(buf: &[u8]) -> Frame {
    next_frame_capped(buf, melee_core::inlimits::WS_MAX_FRAME)
}

/// [`next_frame`] with the payload cap `cap` instead of [`melee_core::inlimits::WS_MAX_FRAME`].
pub fn next_frame_capped(buf: &[u8], cap: u64) -> Frame {
    if buf.len() < 2 {
        return Frame::Partial;
    }
    let (b0, b1) = (buf[0], buf[1]);
    let (len, mut p) = match b1 & 0x7F {
        126 if buf.len() >= 4 => (u16::from_be_bytes([buf[2], buf[3]]) as u64, 4usize),
        127 if buf.len() >= 10 => (u64::from_be_bytes(buf[2..10].try_into().unwrap()), 10),
        126 | 127 => return Frame::Partial,
        n => (n as u64, 2),
    };
    let masked = b1 & 0x80 != 0;
    if masked {
        p += 4;
    }
    if len > cap {
        return if buf.len() >= p { Frame::Oversize { header: p, len } } else { Frame::Partial };
    }
    let len = len as usize;
    let Some(end) = p.checked_add(len) else { return Frame::Partial };
    if buf.len() < end {
        return Frame::Partial;
    }
    let mask = masked.then(|| buf[p - 4..p].try_into().unwrap());
    Frame::Whole { op: b0 & 0x0F, header: p, len, mask, fin: b0 & 0x80 != 0 }
}

/// Join the queue and wait for `match` (or `error`), up to `timeout`.
pub fn join(url: &str, req: &JoinRequest, timeout: Duration, on_msg: impl FnMut(&str)) -> Result<MatchResult, String> {
    join_to(url, req, timeout, Target::Loopback, on_msg, |_| false)
}

/// [`Ws::recv_text`]'s error for a read that timed out (any platform), with data kept for the next read.
pub const READ_TIMED_OUT: &str = "read timed out";

/// How often a matchmaking wait asks `leave("")` between server messages.
pub const LEAVE_POLL: Duration = Duration::from_millis(100);

/// [`join`] to `target`. `leave(msg)` is asked after every server message, and with `""` between them (at most
/// [`LEAVE_POLL`] apart); true closes the connection at once
/// (the real-server check leaves the queue as soon as it has been accepted) and returns `Err("left")`.
pub fn join_to(url: &str, req: &JoinRequest, timeout: Duration, target: Target, mut on_msg: impl FnMut(&str), mut leave: impl FnMut(&str) -> bool) -> Result<MatchResult, String> {
    let t0 = Instant::now();
    // a search cancelled before it reached the service never joins (no ticket to leave behind)
    if leave("") {
        return Err("left".into());
    }
    // IPv4 only, as stock Slippi and `join_enet` (Dec 7: the first resolved address could be IPv6)
    let mut ws = Ws::connect_v4(url, Duration::from_secs(5), target)?;
    if leave("") {
        ws.close();
        return Err("left".into());
    }
    ws.send_text(&join_message(req))?;
    // short reads, so a leave asked between server messages (a cancelled search: `leave("")`) closes the
    // connection, and with it the queue entry, within LEAVE_POLL instead of at the next message
    ws.set_read_timeout(LEAVE_POLL);
    loop {
        if t0.elapsed() > timeout {
            return Err("matchmaking timed out".into());
        }
        let t = match ws.recv_text() {
            Ok(t) => t,
            Err(e) if e == READ_TIMED_OUT => {
                if leave("") {
                    ws.close();
                    return Err("left".into());
                }
                continue;
            }
            Err(e) => return Err(e),
        };
        on_msg(&t);
        if leave(&t) {
            ws.close();
            return Err("left".into());
        }
        let Some(j) = Json::parse(&t) else { continue };
        match j.get("type").and_then(|v| v.str()) {
            Some("match") => return MatchResult::from_json(&j).ok_or_else(|| "malformed match".to_string()),
            Some("error") => {
                let err = j.get("error").and_then(|v| v.str()).unwrap_or("?").to_string();
                // Hero (slippi_mm_service): the service names the latest release; past this build's, the gate's words
                if let Some(latest) = j.get("latestVersion").and_then(|v| v.str()).filter(|v| !v.is_empty()) {
                    eprintln!("slippi: mm: the service names Slippi {latest} as the latest (this build speaks {SLIPPI_SEMVER})");
                    if let Err(gate) = version_gate(latest) {
                        return Err(format!("server error: {gate}"));
                    }
                }
                return Err(format!("server error: {err}"));
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The ENet matchmaking service of production Slippi Dolphin (Ishiiruka 3.x, `SlippiMatchmaking.cpp` v3.6.4, read as a
// protocol reference only): `mm.slippi.gg:43113` (`mm2.slippi.gg` is the dev host, for builds whose version says
// "dev"). The client binds its netplay port (41000 + rand % 10000), ENet-connects to the server with 3 channels and
// connect data 0, and sends JSON text as reliable packets on channel 0:
//   `{"type":"create-ticket","user":{uid,playKey,connectCode,displayName},"search":{"mode":M,"connectCode":[bytes]},
//     "appVersion":V,"ipAddressLan":"ip:port"}`
// -> `create-ticket-resp{error?}` within 5 s, then (any time later) `get-ticket-resp{error?, latestVersion?, matchId,
// isHost, players[{uid, displayName, connectCode, port, isLocalPlayer, ipAddress, ipAddressLan, chatMessages, rank}],
// stages, items}`. The server's view of the source port is the hole punch: the netplay client binds the same port
// once the mm connection is closed.

/// The production ENet matchmaking host (`MM_HOST_PROD`).
pub const ENET_MM_HOST: &str = "mm.slippi.gg";
pub const ENET_MM_PORT: u16 = 43113;

/// `create-ticket` as SlippiMatchmaking 3.x builds it (no `port`/`candidates`/`natType`: the server observes those).
pub fn create_ticket_message(r: &JoinRequest) -> String {
    let code_bytes: Vec<String> = r.search_code.bytes().map(|b| b.to_string()).collect();
    let lan = format!("{}:{}", advertised_lan_ip(&r.lan_ip), r.port);
    format!(
        "{{\"type\":\"create-ticket\",\"user\":{{\"uid\":{},\"playKey\":{},\"connectCode\":{},\"displayName\":{}}},\"search\":{{\"mode\":{},\"connectCode\":[{}]}},\"appVersion\":{},\"ipAddressLan\":{}}}",
        quote(&r.uid),
        quote(&r.play_key),
        quote(&r.connect_code),
        quote(&r.display_name),
        r.mode,
        code_bytes.join(","),
        quote(&r.app_version),
        quote(&lan)
    )
}

/// The local address the OS would use to reach `to` (`getLocalAddress`: a connected UDP socket, nothing sent).
pub fn local_ip_towards(to: std::net::SocketAddr) -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect(to).ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// Join through an ENet matchmaking server (`server` = "host:port"). With [`Target::Loopback`] only a literal
/// 127.0.0.1 server is allowed; [`Target::Real`] (`--mm-real`) resolves any name. The UDP socket is bound to
/// `bind_ip:req.port` and closed (dropped) before this returns, so the netplay client can bind that port.
/// `req.lan_ip` empty: the address the OS routes to the server from. `leave(msg)` as in [`join_to`], asked after
/// the ticket is accepted.
pub fn join_enet(server: &str, bind_ip: u32, req: &JoinRequest, timeout: Duration, target: Target, mut on_msg: impl FnMut(&str), mut leave: impl FnMut(&str) -> bool) -> Result<MatchResult, String> {
    use crate::enet::{Event, Host};
    use crate::transport::{Addr, UdpTransport};
    let (host, port) = server.rsplit_once(':').map(|(h, p)| (h, p.parse::<u16>().unwrap_or(ENET_MM_PORT))).unwrap_or((server, ENET_MM_PORT));
    let sa: std::net::SocketAddr = match target {
        Target::Loopback => {
            let ip: Ipv4Addr = host.parse().map_err(|_| "the matchmaking host must be a literal IPv4 address".to_string())?;
            if !ip.is_loopback() {
                return Err(format!("{ip} is not loopback: a real server needs --mm-real"));
            }
            SocketAddrV4::new(ip, port).into()
        }
        Target::Real => (host, port).to_socket_addrs().map_err(|e| format!("resolve the server host: {e}"))?.find(|a| a.is_ipv4()).ok_or("no IPv4 address")?,
        Target::Lan => {
            let ip: Ipv4Addr = host.parse().map_err(|_| "the matchmaking host must be a literal IPv4 address".to_string())?;
            if !lan_ok(ip) {
                return Err(format!("{ip} is not a private address: --mm-lan reaches a mock server on the LAN only"));
            }
            SocketAddrV4::new(ip, port).into()
        }
    };
    let mut req = req.clone();
    if req.lan_ip.is_empty() {
        req.lan_ip = if target == Target::Loopback { "127.0.0.1".into() } else { local_ip_towards(sa).map(|i| i.to_string()).unwrap_or_default() };
    }
    if leave("") {
        return Err("left".into());
    }
    let udp = UdpTransport::open(bind_ip, req.port).map_err(|e| format!("bind {}: {e}", req.port))?;
    let mut h = Host::new(Box::new(udp), 1, 3);
    let peer = h.connect(Addr::from_socket(sa), 3, 0).ok_or("no peer slot")?;
    let t0 = Instant::now();
    let (mut connected, mut sent, mut ticket_ok) = (false, false, false);
    let finish = |h: &mut Host| {
        h.disconnect(peer, 0);
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(500) {
            h.flush();
            if let Some(Event::Disconnect { .. }) = h.service() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    loop {
        if t0.elapsed() > timeout {
            finish(&mut h);
            return Err("matchmaking timed out".into());
        }
        if !connected && t0.elapsed() > Duration::from_secs(10) {
            return Err("could not connect to the mm server".into());
        }
        if connected && !sent {
            // never a ticket after a cancel
            if leave("") {
                finish(&mut h);
                return Err("left".into());
            }
            sent = h.send(peer, 0, create_ticket_message(&req).as_bytes(), true);
        }
        h.flush();
        let Some(ev) = h.service() else {
            // between messages: a leave asked now (a cancelled search, `leave("")`) disconnects from the service,
            // which drops the ticket
            if leave("") {
                finish(&mut h);
                return Err("left".into());
            }
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        match ev {
            Event::Connect { .. } => connected = true,
            Event::Disconnect { .. } => return Err("lost connection to the mm server".into()),
            Event::Receive { data, .. } => {
                let t = String::from_utf8_lossy(&data).to_string();
                on_msg(&t);
                let Some(j) = Json::parse(&t) else { continue };
                let err = j.get("error").and_then(|v| v.str()).unwrap_or("").to_string();
                match j.get("type").and_then(|v| v.str()) {
                    Some("create-ticket-resp") => {
                        if !err.is_empty() {
                            finish(&mut h);
                            return Err(format!("server error: {err}"));
                        }
                        ticket_ok = true;
                        if leave(&t) {
                            finish(&mut h);
                            return Err("left".into());
                        }
                    }
                    Some("get-ticket-resp") if ticket_ok => {
                        finish(&mut h);
                        if !err.is_empty() {
                            return Err(format!("server error: {err}"));
                        }
                        return MatchResult::from_json(&j).ok_or_else(|| "malformed get-ticket-resp".to_string());
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_gate_follows_hero() {
        assert!(release_version_valid("3.7.0") && !release_version_valid("3.6") && !release_version_valid("4.0.0-mainline-beta.20"));
        assert!(!release_version_valid("") && !release_version_valid("3") && !release_version_valid("1.2.3.4.5"));
        assert!(version_newer("3.6.10", "3.6.4") && !version_newer("3.6.4", "3.6.10") && !version_newer("", "3.7.0"));
        assert!(!version_newer("3.7", "3.7.0") && version_newer("3.7.1", "3.7.0") && version_newer("4.0.0", "3.7.0"));
        assert!(version_gate("3.7.0").is_ok() && version_gate("3.5.2").is_ok() && version_gate("garbage").is_ok());
        assert_eq!(version_gate("3.8.0").unwrap_err(), "Slippi 3.8.0 is out. Update Melee");
    }

    /// Dec 7: the WebSocket join dialled the first resolved address, which may be IPv6; stock Slippi (and `join_enet`)
    /// go over IPv4, and the join never advertises an IPv6 LAN address.
    #[test]
    fn the_matchmaking_join_is_ipv4_only() {
        let v6: std::net::SocketAddr = "[2001:db8::1]:443".parse().unwrap();
        let v4: std::net::SocketAddr = "203.0.113.7:443".parse().unwrap();
        assert_eq!(pick_addr([v6, v4].into_iter(), true), Some(v4));
        assert_eq!(pick_addr([v6].into_iter(), true), None);
        assert_eq!(pick_addr([v6, v4].into_iter(), false), Some(v6), "other connections keep the first address");
        assert_eq!(advertised_lan_ip("10.0.0.5"), "10.0.0.5");
        for bad in ["", "fe80::1", "2001:db8::1", "0.0.0.0", "host.lan"] {
            assert_eq!(advertised_lan_ip(bad), "127.0.0.1", "{bad}");
        }
        let r = JoinRequest { uid: "u".into(), display_name: "D".into(), connect_code: "AB#1".into(), mode: 1, search_code: String::new(), app_version: "3.7.0".into(), port: 41441, play_key: String::new(), lan_ip: "fe80::1".into(), reflexive: None, nat_type: String::new() };
        for j in [join_message(&r), create_ticket_message(&r)] {
            assert!(!j.contains("fe80"), "{j}");
            assert!(j.contains("\"127.0.0.1:41441\""), "{j}");
        }
    }

    #[test]
    fn parses_a_match() {
        let t = r#"{"type": "match", "matchId": "m1", "isHost": false, "stages": [2, 32],
            "players": [{"uid": "a", "port": 1, "isLocalPlayer": false, "ipAddress": "127.0.0.1:5000", "ipAddressLan": "127.0.0.1:5000", "displayName": "Aé", "chatMessages": ["ggs", "one more"]},
                        {"uid": "b", "port": 2, "isLocalPlayer": true, "ipAddress": "127.0.0.1:6000", "ipAddressLan": "127.0.0.1:6000"}]}"#;
        let m = MatchResult::from_json(&Json::parse(t).unwrap()).unwrap();
        assert_eq!(m.local_index(), Some(1));
        assert_eq!(m.stages, vec![2, 32]);
        assert_eq!(m.remote_addresses(), vec![(0, "127.0.0.1:5000".to_string(), None)]);
        assert_eq!(m.players[0].display_name, "Aé");
        // the quick-chat words come through as sent (the select checks for 16); none sent: empty
        assert_eq!(m.players[0].chat_messages, vec!["ggs".to_string(), "one more".to_string()]);
        assert!(m.players[1].chat_messages.is_empty());
        let j = join_message(&JoinRequest { uid: "u".into(), display_name: "D".into(), connect_code: "AB#1".into(), mode: 2, search_code: "CD#2".into(), app_version: "4.0.0".into(), port: 7, play_key: String::new(), lan_ip: String::new(), reflexive: None, nat_type: String::new() });
        let p = Json::parse(&j).unwrap();
        assert_eq!(p.get("search").unwrap().get("connectCode").unwrap().arr().len(), 4);
        assert_eq!(p.get("port").unwrap().num(), Some(7.0));
        // Hero's 3.7.0 join: srflx candidate first and its port as `port`, `{ip, port, type}` fields, natType
        let j = join_message(&JoinRequest { uid: "u".into(), display_name: "D".into(), connect_code: "AB#1".into(), mode: 1, search_code: String::new(), app_version: "3.7.0".into(), port: 51441, play_key: String::new(), lan_ip: "10.0.0.5".into(), reflexive: Some("1.2.3.4:40000".parse().unwrap()), nat_type: "cone".into() });
        let p = Json::parse(&j).unwrap();
        assert_eq!(p.get("port").unwrap().num(), Some(40000.0));
        let c = p.get("candidates").unwrap().arr();
        assert_eq!((c[0].get("type").unwrap().str(), c[0].get("ip").unwrap().str(), c[0].get("port").unwrap().num()), (Some("srflx"), Some("1.2.3.4"), Some(40000.0)));
        assert_eq!((c[1].get("type").unwrap().str(), c[1].get("ip").unwrap().str(), c[1].get("port").unwrap().num()), (Some("host"), Some("10.0.0.5"), Some(51441.0)));
        assert_eq!(p.get("natType").unwrap().str(), Some("cone"));
        assert_eq!(p.get("ipAddressLan").unwrap().str(), Some("10.0.0.5:51441"));
    }

    #[test]
    fn create_ticket_shape() {
        let r = JoinRequest { uid: "u".into(), display_name: "D".into(), connect_code: "AB#1".into(), mode: 2, search_code: "CD#2".into(), app_version: "3.6.4".into(), port: 41234, play_key: "k".into(), lan_ip: "10.0.0.5".into(), reflexive: None, nat_type: String::new() };
        let p = Json::parse(&create_ticket_message(&r)).unwrap();
        assert_eq!(p.get("type").unwrap().str(), Some("create-ticket"));
        assert_eq!(p.get("ipAddressLan").unwrap().str(), Some("10.0.0.5:41234"));
        assert_eq!(p.get("search").unwrap().get("mode").unwrap().num(), Some(2.0));
        assert!(join_enet("10.0.0.1:43113", 0x7F000001, &r, Duration::from_millis(10), Target::Loopback, |_| {}, |_| false).is_err());
        let g = r#"{"type":"get-ticket-resp","matchId":"x","isHost":true,"players":[{"port":1,"isLocalPlayer":true,"ipAddress":"1.2.3.4:5"},{"port":2,"isLocalPlayer":false,"ipAddress":"1.2.3.4:6","ipAddressLan":"10.0.0.2:6"}]}"#;
        let m = MatchResult::from_json(&Json::parse(g).unwrap()).unwrap();
        assert_eq!(m.remote_addresses(), vec![(1, "10.0.0.2:6".to_string(), Some("1.2.3.4:6".to_string()))]);
    }

    #[test]
    fn json_depth_and_size_caps() {
        let deep = |n: usize| format!("{}1{}", "[".repeat(n), "]".repeat(n));
        assert!(Json::parse(&deep(melee_core::inlimits::JSON_MAX_DEPTH as usize - 1)).is_some());
        assert!(Json::parse(&deep(melee_core::inlimits::JSON_MAX_DEPTH as usize)).is_none());
        // used to recurse once per bracket: a stack overflow (process abort) on a server's answer
        assert!(Json::parse(&"[".repeat(1 << 20)).is_none());
        assert!(Json::parse(&"{\"a\":".repeat(100_000)).is_none());
        let big = format!("\"{}\"", "x".repeat(melee_core::inlimits::JSON_MAX_BYTES));
        assert!(Json::parse(&big).is_none());
    }

    #[test]
    fn frame_header_caps() {
        let cap = melee_core::inlimits::WS_MAX_FRAME;
        assert_eq!(next_frame(&[0x81]), Frame::Partial);
        assert_eq!(next_frame(&[0x81, 2, b'h', b'i']), Frame::Whole { op: 1, header: 2, len: 2, mask: None, fin: true });
        // 64-bit length 2^63: no allocation, no overflow; the header is reported so the payload can be skipped
        let mut h = vec![0x81, 127];
        h.extend_from_slice(&(1u64 << 63).to_be_bytes());
        assert_eq!(next_frame(&h), Frame::Oversize { header: 10, len: 1 << 63 });
        let mut h = vec![0x82, 0x80 | 127];
        h.extend_from_slice(&(cap + 1).to_be_bytes());
        assert_eq!(next_frame(&h), Frame::Partial); // the mask key is not in yet
        h.extend_from_slice(&[1, 2, 3, 4]);
        assert_eq!(next_frame(&h), Frame::Oversize { header: 14, len: cap + 1 });
        let mut h = vec![0x81, 126];
        h.extend_from_slice(&65535u16.to_be_bytes());
        assert_eq!(next_frame(&h), Frame::Partial);
    }

    /// A loopback server sends an oversized text frame (2 MiB), then a normal one: the client drops the first with a
    /// log line, without buffering it, and returns the second.
    #[test]
    fn oversize_frame_dropped_on_the_wire() {
        use std::io::{BufRead, BufReader};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut line = String::new();
            while r.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                line.clear();
            }
            c.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n").unwrap();
            let n = (melee_core::inlimits::WS_MAX_FRAME + (1 << 20)) as usize;
            let mut f = vec![0x81, 127];
            f.extend_from_slice(&(n as u64).to_be_bytes());
            c.write_all(&f).unwrap();
            let chunk = vec![b'z'; 1 << 16];
            let mut left = n;
            while left > 0 {
                let k = left.min(chunk.len());
                c.write_all(&chunk[..k]).unwrap();
                left -= k;
            }
            c.write_all(&[0x81, 2, b'o', b'k']).unwrap();
            std::thread::sleep(Duration::from_millis(200));
        });
        let mut ws = Ws::connect(&format!("ws://127.0.0.1:{port}/"), Duration::from_secs(5)).unwrap();
        assert_eq!(ws.recv_text().unwrap(), "ok");
        assert!(ws.buf.capacity() < (melee_core::inlimits::WS_MAX_FRAME as usize), "buffered {} bytes", ws.buf.capacity());
        srv.join().unwrap();
    }

    #[test]
    fn refuses_non_loopback() {
        assert!(Ws::connect("ws://10.0.0.1:1/v1/queue", Duration::from_millis(10)).is_err());
        assert!(Ws::connect("ws://matchmaking.example:1/v1/queue", Duration::from_millis(10)).is_err());
        assert!(Ws::connect("wss://matchmaking.example/v1/queue", Duration::from_millis(10)).is_err());
        // a real server only over TLS: plain ws:// is refused before anything is resolved (security audit L8)
        for u in ["ws://matchmaking.slippi.gg/v1/queue", "ws://10.0.0.1:1/", "ws://8.8.8.8:80/", "ws://rooms.example:443/x"] {
            let e = Ws::connect_to(u, Duration::from_millis(10), Target::Real).err().unwrap();
            assert!(e.contains("must be wss://"), "{u}: {e}");
        }
        assert!(plain_ok("127.0.0.1") && plain_ok("localhost") && plain_ok("[::1]") && !plain_ok("10.0.0.1") && !plain_ok("example.com"));
    }
}
