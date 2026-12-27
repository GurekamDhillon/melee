//! Read-only spectators of a `melee play --netplay` match (docs/rust-port/notes/spectate-replay.md).
//!
//! The match host streams its replay as it is confirmed: the `.mrpl` header (the play options that set the boot up, the
//! seed, the agreed scene) and then one record per engine tick (the four pads the engine read, the neutral hash after a
//! match frame). Only confirmed frames are in the stream (`NetDriver::tick_match` records a frame once every input of it
//! is final), so a spectator never sees a prediction and never rolls back. The spectator boots the same build with the
//! same options and plays the records back like `--replay`, `delay` ticks behind the newest one it has (the delay
//! buffer), comparing every hash with the host's. Nothing goes from a spectator to the players: the host's spectate
//! socket is its own (not the players' room), it only reads hello / ack packets, and a spectator's stall or loss never
//! holds the match.
//!
//! Joining mid-match: the stream always starts at the boot (the deterministic snapshot every peer starts from), and the
//! spectator replays the history unpaced until it is `delay` ticks behind (catch-up), then plays in real time. A native
//! state snapshot cannot cross processes (it holds this process's addresses), so the boot is the snapshot.
//!
//! Wire: UDP datagrams `GDSP` + kind byte + body.
//!   spectator -> host  `H` u8 version, u64 build, u64 mods digest, mods description (UTF-8)   hello (resent until answered)
//!   host -> spectator  `A` u64 cookie                                                         answered (not yet sent data)
//!                      `R` reason (UTF-8)                                                     refused (build / mods / full)
//!                      `D` u32 offset, bytes                                                  stream bytes at offset
//!                      `E` u32 total                                                          the stream is complete
//!   spectator -> host  `K` u32 bytes held, u64 cookie                                         cumulative ack (also keepalive)
//!                      `B`                                                                    bye
//! Reliability is go-back-N on the byte stream: the host sends up to WINDOW chunks past the spectator's ack and goes back
//! to the ack when it stops moving. Through melee_relay the same datagrams travel inside `GDMS` (see melee_relay).
//!
//! Return routability (protocol 2, security audit L5): a hello only earns `A` and a cookie; no stream byte goes to an
//! address until a `K` from it echoes the cookie, so a spoofed hello cannot aim the stream at a third party (the answer
//! to one is a 13-byte `A`). The cookie is stateless, SYN-cookie style (review rv40 #3): a keyed hash of the address and
//! a 3 s epoch under a per-server secret, so a hello stores nothing and a flood of forged hellos cannot fill a table and
//! lock real spectators out; a cookie is good for 3-6 s. The spectator takes datagrams only from the host (or the
//! relay) it dialled, takes stream bytes only after the `A`, and holds at most [`MAX_STREAM`] bytes.
use crate::play_net::{Recorder, Replay, REC_BYTES};
use melee_net::app::rdv::NP_SERVER_DEFAULT_PORT;
use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

const MAGIC: &[u8; 4] = b"GDSP";
const VERSION: u8 = 2;
/// The most stream bytes a spectator holds (the replay cap).
const MAX_STREAM: usize = 64 << 20;
/// A cookie's epoch: one echoed in the epoch it was made or the next is good (3-6 s to confirm).
const CONFIRM: Duration = Duration::from_secs(3);
const CHUNK: usize = 1100;
const WINDOW: usize = 48;
const MAX_SPECTATORS: usize = 16;
/// A hello is padded to this size so the host's answers to an unconfirmed address are never larger than what it sent.
const HELLO_MIN: usize = 160;

fn log(m: &str) {
    eprintln!("play: spectate: {m}");
}

/// A name's IPv4 address where it has one: the watchers' port has no other.
fn resolve(s: &str, port: u16) -> Result<SocketAddr, String> {
    melee_net::addr_resolve(s, port, false).map(|a| a.to_socket())
}

/// The stream's first bytes: the replay header with the record count set to u32::MAX (open-ended).
pub fn stream_header(r: &Replay) -> Vec<u8> {
    let h = Replay { flags: r.flags, args: r.args.clone(), meta: r.meta.clone(), ticks: Vec::new() };
    let mut b = h.to_bytes();
    let n = b.len();
    b[n - 4..].copy_from_slice(&u32::MAX.to_le_bytes());
    b
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Key {
    Direct(SocketAddr),
    Relayed(u32),
}

struct Peer {
    acked: usize,
    next: usize,
    last_ack: Instant,
    last_seen: Instant,
    done: bool,
    cookie: u64,
}

/// A per-server cookie key (random; a constant one only if the system has no randomness).
fn cookie_key() -> ring::hmac::Key {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 32];
    let _ = ring::rand::SystemRandom::new().fill(&mut b);
    ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &b)
}

/// The match host's spectate service.
pub struct SpecServer {
    sock: UdpSocket,
    relay: Option<SocketAddr>,
    relay_code: Option<String>,
    relay_ka: Instant,
    build: u64,
    mods: u64,
    /// Only spectators that echoed their cookie; a hello stores nothing (review rv40 #3).
    peers: HashMap<Key, Peer>,
    secret: ring::hmac::Key,
    born: Instant,
    stream: Vec<u8>,
    streamed_ticks: usize,
    ended: bool,
    pub joined: u32,
    pub refused: u32,
}

impl SpecServer {
    /// `--np-spectate PORT` (direct, bound on `bind`) and / or `--np-spectate-relay HOST:PORT [--np-spectate-code C]`.
    pub fn open(bind: &str, port: u16, relay: Option<&str>, code: Option<&str>, build: u64, mods: u64) -> Result<SpecServer, String> {
        let sock = UdpSocket::bind((bind, port)).map_err(|e| format!("spectate bind {bind}:{port}: {e}"))?;
        sock.set_nonblocking(true).map_err(|e| e.to_string())?;
        let relay = relay.map(|r| resolve(r, NP_SERVER_DEFAULT_PORT)).transpose()?;
        let s = SpecServer {
            sock,
            relay,
            relay_code: code.map(str::to_string),
            relay_ka: Instant::now() - Duration::from_secs(60),
            build,
            mods,
            peers: HashMap::new(),
            secret: cookie_key(),
            born: Instant::now(),
            stream: Vec::new(),
            streamed_ticks: 0,
            ended: false,
            joined: 0,
            refused: 0,
        };
        log(&format!("host: spectators on udp {}{}", s.sock.local_addr().map_or("?".into(), |a| a.to_string()), relay.map_or(String::new(), |r| format!(", relay {r}"))));
        Ok(s)
    }

    /// The UDP port spectators dial.
    pub fn local_port(&self) -> u16 {
        self.sock.local_addr().map_or(0, |a| a.port())
    }

    fn send(&self, to: Key, body: &[u8]) {
        let mut b = Vec::with_capacity(body.len() + 12);
        match to {
            Key::Direct(a) => {
                b.extend_from_slice(MAGIC);
                b.extend_from_slice(body);
                let _ = self.sock.send_to(&b, a);
            }
            Key::Relayed(id) => {
                let Some(r) = self.relay else { return };
                b.extend_from_slice(b"GDMS");
                b.extend_from_slice(&id.to_le_bytes());
                b.extend_from_slice(MAGIC);
                b.extend_from_slice(body);
                let _ = self.sock.send_to(&b, r);
            }
        }
    }

    fn relay_text(&self, t: &str) {
        if let Some(r) = self.relay {
            let mut b = b"GDMR".to_vec();
            b.extend_from_slice(t.as_bytes());
            let _ = self.sock.send_to(&b, r);
        }
    }

    /// The stateless cookie for `from` in `epoch` (CONFIRM periods since the server opened).
    fn cookie(&self, from: Key, epoch: u64) -> u64 {
        let mut m = epoch.to_le_bytes().to_vec();
        match from {
            Key::Direct(a) => {
                m.push(b'D');
                match a.ip().to_canonical() {
                    std::net::IpAddr::V4(ip) => m.extend_from_slice(&ip.octets()),
                    std::net::IpAddr::V6(ip) => m.extend_from_slice(&ip.octets()),
                }
                m.extend_from_slice(&a.port().to_le_bytes());
            }
            Key::Relayed(id) => {
                m.push(b'R');
                m.extend_from_slice(&id.to_le_bytes());
            }
        }
        let t = ring::hmac::sign(&self.secret, &m);
        u64::from_le_bytes(t.as_ref()[..8].try_into().unwrap())
    }

    fn epoch(&self) -> u64 {
        (self.born.elapsed().as_millis() / CONFIRM.as_millis()) as u64
    }

    fn on_packet(&mut self, from: Key, d: &[u8]) {
        if d.len() < 5 || &d[..4] != MAGIC {
            return;
        }
        let now = Instant::now();
        match d[4] {
            b'H' if d.len() >= 22 => {
                let ver = d[5];
                let build = u64::from_le_bytes(d[6..14].try_into().unwrap());
                let mods = u64::from_le_bytes(d[14..22].try_into().unwrap());
                let desc: String = String::from_utf8_lossy(&d[22..]).trim_end_matches('\0').chars().take(64).collect();
                let why = if ver != VERSION {
                    Some(format!("spectate protocol {ver}, the host speaks {VERSION}"))
                } else if build != self.build {
                    Some(format!("different build: spectator {build:015x}, host {:015x} (the sim must be bit-identical)", self.build))
                } else if mods != self.mods {
                    Some(format!("different mods: spectator {mods:016x} ({desc}), host {:016x}", self.mods))
                } else if !self.peers.contains_key(&from) && self.peers.len() >= MAX_SPECTATORS {
                    Some("spectator limit reached".into())
                } else {
                    None
                };
                if let Some(w) = why {
                    if !self.peers.contains_key(&from) {
                        self.refused += 1;
                        log(&format!("host: refused {from:?}: {w}"));
                    }
                    // never a reply larger than the hello (the source address is not confirmed yet)
                    let mut room = d.len().saturating_sub(5).min(w.len());
                    while !w.is_char_boundary(room) {
                        room -= 1;
                    }
                    let mut b = vec![b'R'];
                    b.extend_from_slice(&w.as_bytes()[..room]);
                    self.send(from, &b);
                    return;
                }
                // nothing is stored for a hello (a forged source address never confirms): the cookie is derived, and
                // a joined spectator's resent hello gets the cookie it already holds
                let c = self.peers.get(&from).map_or_else(|| self.cookie(from, self.epoch()), |p| p.cookie);
                let mut b = vec![b'A'];
                b.extend_from_slice(&c.to_le_bytes());
                self.send(from, &b);
            }
            b'K' if d.len() >= 17 => {
                let have = u32::from_le_bytes(d[5..9].try_into().unwrap()) as usize;
                let echo = u64::from_le_bytes(d[9..17].try_into().unwrap());
                if !self.peers.contains_key(&from) {
                    // a first echo: the cookie of this epoch or the one before, else nothing
                    let e = self.epoch();
                    if echo != self.cookie(from, e) && (e == 0 || echo != self.cookie(from, e - 1)) {
                        return;
                    }
                    // the slot limit again at confirmation: several hellos may have been answered at once
                    if self.peers.len() >= MAX_SPECTATORS {
                        self.refused += 1;
                        self.send(from, b"Rspectator limit reached");
                        return;
                    }
                    self.peers.insert(from, Peer { acked: 0, next: 0, last_ack: now, last_seen: now, done: false, cookie: echo });
                    self.joined += 1;
                    log(&format!("host: spectator {from:?} joined ({} stream bytes so far, {} ticks)", self.stream.len(), self.streamed_ticks));
                }
                if let Some(p) = self.peers.get_mut(&from).filter(|p| p.cookie == echo) {
                    p.last_seen = now;
                    if have > p.acked {
                        p.acked = have.min(self.stream.len());
                        p.last_ack = now;
                        p.next = p.next.max(p.acked);
                    }
                    if self.ended && p.acked >= self.stream.len() {
                        p.done = true;
                    }
                }
            }
            // a bye carries the cookie too: a forged one cannot drop a spectator
            b'B' if d.len() >= 13 && self.peers.get(&from).is_some_and(|p| p.cookie == u64::from_le_bytes(d[5..13].try_into().unwrap())) => {
                if self.peers.remove(&from).is_some() {
                    log(&format!("host: spectator {from:?} left"));
                }
            }
            _ => {}
        }
    }

    fn poll(&mut self) {
        let mut buf = [0u8; 2048];
        loop {
            match self.sock.recv_from(&mut buf) {
                Ok((n, a)) => {
                    let d = buf[..n].to_vec();
                    if Some(a) == self.relay {
                        if d.starts_with(b"GDMS") && d.len() >= 8 {
                            let id = u32::from_le_bytes(d[4..8].try_into().unwrap());
                            self.on_packet(Key::Relayed(id), &d[8..]);
                        } else if d.starts_with(b"GDMR") {
                            let t = String::from_utf8_lossy(&d[4..]).into_owned();
                            if let Some(c) = t.strip_prefix("SPECOK ") {
                                if self.relay_code.as_deref() != Some(c.trim()) || self.relay_ka.elapsed() > Duration::from_secs(4) {
                                    // the line tools grep for
                                    log(&format!("host: SPECTATE CODE {}", c.trim()));
                                }
                                self.relay_code = Some(c.trim().to_string());
                            } else if t.starts_with("ERR") {
                                log(&format!("host: relay: {t}"));
                            }
                        }
                    } else {
                        self.on_packet(Key::Direct(a), &d);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break, // ICMP reset from a gone spectator
            }
        }
    }

    /// Once per tick: the replay's new confirmed records into the stream, packets in, stream chunks out.
    pub fn update(&mut self, rec: &Recorder, ended: bool) {
        if self.stream.is_empty() {
            self.stream = stream_header(rec.head());
        }
        let new = rec.since(self.streamed_ticks).unwrap_or_else(|| {
            // cannot happen while update runs every tick (the recorder keeps a chunk); loud rather than a silent gap
            log(&format!("host: ERROR spectate stream: ticks from {} were already written out; the stream skips them", self.streamed_ticks));
            &[]
        });
        for (pads, h) in new {
            crate::play_net::encode_tick(pads, *h, &mut self.stream);
        }
        self.streamed_ticks = rec.len();
        if ended && !self.ended {
            self.ended = true;
            log(&format!("host: stream complete, {} ticks, {} bytes", self.streamed_ticks, self.stream.len()));
        }
        if self.relay.is_some() && self.relay_ka.elapsed() > Duration::from_secs(5) {
            self.relay_ka = Instant::now();
            self.relay_text(&format!("SPECHOST {}", self.relay_code.as_deref().unwrap_or("-")));
            self.relay_text("KA");
        }
        self.poll();
        let now = Instant::now();
        let len = self.stream.len();
        let keys: Vec<Key> = self.peers.keys().copied().collect();
        for k in keys {
            let mut out = Vec::new();
            {
                let p = self.peers.get_mut(&k).unwrap();
                // go back to the ack when it stalls (a lost chunk)
                if p.next > p.acked && now.duration_since(p.last_ack) > Duration::from_millis(250) {
                    p.next = p.acked;
                    p.last_ack = now;
                }
                while p.next < len && p.next < p.acked + WINDOW * CHUNK {
                    let end = (p.next + CHUNK).min(len);
                    let mut b = vec![b'D'];
                    b.extend_from_slice(&(p.next as u32).to_le_bytes());
                    b.extend_from_slice(&self.stream[p.next..end]);
                    out.push(b);
                    p.next = end;
                }
            }
            for b in &out {
                self.send(k, b);
            }
            if self.ended {
                let mut b = vec![b'E'];
                b.extend_from_slice(&(len as u32).to_le_bytes());
                self.send(k, &b);
            }
        }
        // a spectator silent for 15 s is gone
        self.peers.retain(|k, p| {
            let alive = now.duration_since(p.last_seen) < Duration::from_secs(15);
            if !alive {
                log(&format!("host: spectator {k:?} timed out"));
            }
            alive
        });
    }

    /// The match is over: keep serving until every spectator holds the whole stream (at most `secs`).
    pub fn drain(&mut self, rec: &Recorder, secs: u64) {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(secs) {
            self.update(rec, true);
            if self.peers.values().all(|p| p.done) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        log(&format!(
            "host: {} spectators joined, {} refused, {} still connected at the end ({} with the whole stream)",
            self.joined,
            self.refused,
            self.peers.len(),
            self.peers.values().filter(|p| p.done).count()
        ));
    }
}

// ------------------------------------------------------------------------------------------------ spectator

enum Via {
    Direct(SocketAddr),
    Relay { relay: SocketAddr },
}

/// A spectator's connection: the stream so far and its parse.
pub struct SpecClient {
    sock: UdpSocket,
    via: Via,
    buf: Vec<u8>,
    rec_at: usize,
    pub total: Option<usize>,
    last_ack: Instant,
    last_rx: Instant,
    pub delay: usize,
    /// ticks to run per render tick at most while catching up
    pub catch_up: usize,
    pub lost: bool,
    /// The host's cookie from its `A`, echoed in every ack.
    cookie: u64,
}

impl SpecClient {
    fn send(&self, body: &[u8]) {
        let mut b = Vec::new();
        match self.via {
            Via::Direct(a) => {
                b.extend_from_slice(MAGIC);
                b.extend_from_slice(body);
                let _ = self.sock.send_to(&b, a);
            }
            Via::Relay { relay } => {
                b.extend_from_slice(b"GDMS");
                b.extend_from_slice(MAGIC);
                b.extend_from_slice(body);
                let _ = self.sock.send_to(&b, relay);
            }
        }
    }

    /// `target`: `HOST:PORT` (direct) or `relay:HOST:PORT/CODE`. Blocks until the host accepts and the stream header
    /// is in (at most `timeout`); returns the replay header (no ticks yet).
    pub fn connect(target: &str, build: u64, mods: (u64, String), timeout: Duration) -> Result<(SpecClient, Replay), String> {
        let (via, code) = match target.strip_prefix("relay:") {
            Some(r) => {
                let (addr, code) = r.rsplit_once('/').ok_or("--spectate relay:HOST:PORT/CODE")?;
                (Via::Relay { relay: resolve(addr, NP_SERVER_DEFAULT_PORT)? }, Some(code.to_ascii_uppercase()))
            }
            None => (Via::Direct(resolve(target, 51501)?), None),
        };
        let v6 = match &via {
            Via::Direct(a) => a.is_ipv6(),
            Via::Relay { relay } => relay.is_ipv6(),
        };
        let bind = if v6 { "[::]:0" } else { "0.0.0.0:0" };
        let sock = UdpSocket::bind(bind).map_err(|e| format!("spectate bind: {e}"))?;
        sock.set_read_timeout(Some(Duration::from_millis(50))).map_err(|e| e.to_string())?;
        let mut c = SpecClient { sock, via, buf: Vec::new(), rec_at: 0, total: None, last_ack: Instant::now(), last_rx: Instant::now(), delay: 6, catch_up: 16, lost: false, cookie: 0 };
        let t0 = Instant::now();
        let mut relay_ok = code.is_none();
        let mut accepted = false;
        let mut last_hello = Instant::now() - Duration::from_secs(1);
        let mut rbuf = [0u8; 2048];
        loop {
            if t0.elapsed() > timeout {
                return Err(format!("spectate {target}: no answer in {} s{}", timeout.as_secs(), if relay_ok { "" } else { " (relay)" }));
            }
            if last_hello.elapsed() > Duration::from_millis(250) {
                last_hello = Instant::now();
                if !relay_ok {
                    if let (Via::Relay { relay }, Some(code)) = (&c.via, &code) {
                        let _ = c.sock.send_to(format!("GDMRSPEC {code}").as_bytes(), relay);
                    }
                } else if !accepted {
                    let mut b = vec![b'H', VERSION];
                    b.extend_from_slice(&build.to_le_bytes());
                    b.extend_from_slice(&mods.0.to_le_bytes());
                    b.extend_from_slice(mods.1.as_bytes());
                    if b.len() < HELLO_MIN {
                        b.resize(HELLO_MIN, 0);
                    }
                    c.send(&b);
                } else {
                    c.ack();
                }
            }
            let Ok((n, from)) = c.sock.recv_from(&mut rbuf) else { continue };
            if !c.from_peer(from) {
                continue;
            }
            let d = &rbuf[..n];
            if d.starts_with(b"GDMR") {
                let t = String::from_utf8_lossy(&d[4..]).into_owned();
                if t.starts_with("SPECID") {
                    relay_ok = true;
                    last_hello = Instant::now() - Duration::from_secs(1);
                } else if t.starts_with("ERR") {
                    return Err(format!("spectate relay: {t}"));
                }
                continue;
            }
            let d = if d.starts_with(b"GDMS") { &d[4..] } else { d };
            if d.len() < 5 || &d[..4] != MAGIC {
                continue;
            }
            match d[4] {
                b'R' => return Err(format!("spectate: the host refused: {}", String::from_utf8_lossy(&d[5..]))),
                // the first `A` sets the cookie; a later one (a resend, or a forged one) never replaces it, so a
                // spoofed `A` cannot make the host ignore our acks and bye (review rv40 #2)
                b'A' if d.len() >= 13 && !accepted => {
                    log("connected, waiting for the stream header");
                    c.cookie = u64::from_le_bytes(d[5..13].try_into().unwrap());
                    // confirm at once: the host sends nothing before this ack
                    c.ack();
                    accepted = true;
                }
                b'A' => {}
                // stream bytes count only after the `A`: the host sends none before our ack echoes its cookie, so a
                // `D` / `E` before it is forged (it would end the hellos with no cookie and corrupt the stream)
                _ if accepted => c.on_data(d),
                _ => {}
            }
            if let Some(r) = c.header()? {
                log(&format!("joined: {} (stream at {} bytes)", r.meta.iter().map(|m| format!("{}={}", m.0, m.1)).collect::<Vec<_>>().join(" "), c.buf.len()));
                c.sock.set_nonblocking(true).map_err(|e| e.to_string())?;
                return Ok((c, r));
            }
        }
    }

    /// Whether a datagram from `a` is from the host (or relay) this spectator dialled.
    fn from_peer(&self, a: SocketAddr) -> bool {
        let want = match self.via {
            Via::Direct(t) => t,
            Via::Relay { relay } => relay,
        };
        a == want || (a.port() == want.port() && a.ip().to_canonical() == want.ip().to_canonical())
    }

    fn header_len(&self) -> Option<usize> {
        let hl = u32::from_le_bytes(self.buf.get(8..12)?.try_into().ok()?) as usize;
        (self.buf.len() >= 16 + hl).then_some(16 + hl)
    }

    fn header(&self) -> Result<Option<Replay>, String> {
        let Some(n) = self.header_len() else { return Ok(None) };
        let mut h = self.buf[..n].to_vec();
        h[n - 4..].copy_from_slice(&0u32.to_le_bytes());
        Replay::parse(&h).map(Some)
    }

    fn on_data(&mut self, d: &[u8]) {
        self.last_rx = Instant::now();
        match d[4] {
            b'D' if d.len() >= 9 => {
                let off = u32::from_le_bytes(d[5..9].try_into().unwrap()) as usize;
                // in order only (go-back-N); an old chunk is a duplicate
                if off == self.buf.len() {
                    if self.buf.len() + (d.len() - 9) > MAX_STREAM {
                        if !self.lost {
                            self.lost = true;
                            log(&format!("ERROR: the stream passed {} MB; not taken", MAX_STREAM >> 20));
                        }
                        return;
                    }
                    self.buf.extend_from_slice(&d[9..]);
                }
                if off <= self.buf.len() && self.last_ack.elapsed() > Duration::from_millis(5) {
                    self.ack();
                }
            }
            b'E' if d.len() >= 9 => {
                self.total = Some(u32::from_le_bytes(d[5..9].try_into().unwrap()) as usize);
                self.ack();
            }
            _ => {}
        }
    }

    fn ack(&mut self) {
        self.last_ack = Instant::now();
        let mut b = vec![b'K'];
        b.extend_from_slice(&(self.buf.len() as u32).to_le_bytes());
        b.extend_from_slice(&self.cookie.to_le_bytes());
        self.send(&b);
    }

    /// Packets in; the new complete records appended to `ticks`.
    pub fn poll(&mut self, ticks: &mut Vec<([melee_types::PADStatus; 4], u32)>) {
        let mut rbuf = [0u8; 2048];
        loop {
            match self.sock.recv_from(&mut rbuf) {
                Ok((n, from)) => {
                    if !self.from_peer(from) {
                        continue;
                    }
                    let d = rbuf[..n].to_vec();
                    let d = if d.starts_with(b"GDMS") { &d[4..] } else { &d[..] };
                    if d.len() >= 5 && &d[..4] == MAGIC {
                        self.on_data(d);
                    }
                }
                Err(_) => break,
            }
        }
        if self.last_ack.elapsed() > Duration::from_millis(100) {
            self.ack();
        }
        if !self.ended() && self.last_rx.elapsed() > Duration::from_secs(20) && !self.lost {
            self.lost = true;
            log("ERROR: no data from the host for 20 s");
        }
        let Some(h) = self.header_len() else { return };
        if self.rec_at < h {
            self.rec_at = h;
        }
        while self.rec_at + REC_BYTES <= self.buf.len() {
            ticks.push(crate::play_net::decode_tick(&self.buf[self.rec_at..self.rec_at + REC_BYTES]));
            self.rec_at += REC_BYTES;
        }
    }

    /// The host sent the whole stream and it is all here.
    pub fn ended(&self) -> bool {
        self.total.is_some_and(|t| self.buf.len() >= t)
    }

    pub fn bye(&self) {
        let mut b = vec![b'B'];
        b.extend_from_slice(&self.cookie.to_le_bytes());
        self.send(&b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recv(s: &UdpSocket) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let mut b = [0u8; 2048];
        while let Ok((n, _)) = s.recv_from(&mut b) {
            out.push(b[..n].to_vec());
        }
        out
    }

    fn hello(build: u64, mods: u64, pad: bool) -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        b.extend_from_slice(&[b'H', VERSION]);
        b.extend_from_slice(&build.to_le_bytes());
        b.extend_from_slice(&mods.to_le_bytes());
        b.extend_from_slice(b"test");
        if pad {
            b.resize(4 + HELLO_MIN, 0);
        }
        b
    }

    /// Security audit L5: nothing but the cookie reply goes to an address before it echoes the cookie, a refusal is
    /// never larger than the hello, and a wrong cookie joins nothing.
    #[test]
    fn stream_waits_for_the_cookie() {
        let mut srv = SpecServer::open("127.0.0.1", 0, None, None, 7, 9).unwrap();
        let to: SocketAddr = format!("127.0.0.1:{}", srv.local_port()).parse().unwrap();
        let sp = UdpSocket::bind("127.0.0.1:0").unwrap();
        sp.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        let rec = Recorder::new(String::new(), Replay { args: vec!["--x".into()], ..Default::default() });
        // a refusal (wrong build) to a short hello: cut to the hello's size
        let h = hello(8, 9, false);
        sp.send_to(&h, to).unwrap();
        srv.update(&rec, false);
        let got = recv(&sp);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0][4], b'R');
        assert!(got[0].len() <= h.len(), "{} > {}", got[0].len(), h.len());
        // a good hello: only the cookie comes back
        sp.send_to(&hello(7, 9, true), to).unwrap();
        srv.update(&rec, false);
        let got = recv(&sp);
        assert_eq!(got.len(), 1, "only the cookie before a confirmation");
        assert_eq!(got[0][4], b'A');
        let cookie = u64::from_le_bytes(got[0][5..13].try_into().unwrap());
        assert_eq!(srv.joined, 0);
        // a wrong cookie: still nothing
        let k = |c: u64| {
            let mut b = MAGIC.to_vec();
            b.push(b'K');
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(&c.to_le_bytes());
            b
        };
        sp.send_to(&k(cookie ^ 1), to).unwrap();
        srv.update(&rec, false);
        assert!(recv(&sp).is_empty());
        assert_eq!(srv.joined, 0);
        // the right one: joined, and the stream flows
        sp.send_to(&k(cookie), to).unwrap();
        srv.update(&rec, false);
        assert_eq!(srv.joined, 1);
        let got = recv(&sp);
        assert!(got.iter().any(|p| p[4] == b'D'), "stream after the cookie");
        // a bye without the cookie is ignored; with it, the spectator leaves
        let bye = |c: Option<u64>| {
            let mut b = MAGIC.to_vec();
            b.push(b'B');
            if let Some(c) = c {
                b.extend_from_slice(&c.to_le_bytes());
            }
            b
        };
        sp.send_to(&bye(None), to).unwrap();
        sp.send_to(&bye(Some(cookie ^ 1)), to).unwrap();
        srv.update(&rec, false);
        assert_eq!(srv.peers.len(), 1);
        sp.send_to(&bye(Some(cookie)), to).unwrap();
        srv.update(&rec, false);
        assert!(srv.peers.is_empty());
    }

    /// Review rv40 #3: hellos store nothing (stateless cookies), so a flood of forged ones cannot lock a real spectator
    /// out; one address's cookie does not confirm another; a cookie from two epochs back is stale.
    #[test]
    fn hello_flood_stores_nothing() {
        let mut srv = SpecServer::open("127.0.0.1", 0, None, None, 7, 9).unwrap();
        let to: SocketAddr = format!("127.0.0.1:{}", srv.local_port()).parse().unwrap();
        let rec = Recorder::new(String::new(), Replay { args: vec!["--x".into()], ..Default::default() });
        // forged hellos from 1000 addresses (relayed ids stand in for spoofed sources)
        for id in 0..1000 {
            srv.on_packet(Key::Relayed(id), &hello(7, 9, true));
        }
        assert!(srv.peers.is_empty(), "no state for an unconfirmed hello");
        // a real spectator still gets its cookie and joins
        let sp = UdpSocket::bind("127.0.0.1:0").unwrap();
        sp.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        sp.send_to(&hello(7, 9, true), to).unwrap();
        srv.update(&rec, false);
        let got = recv(&sp);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0][4], b'A');
        let cookie = u64::from_le_bytes(got[0][5..13].try_into().unwrap());
        let k = |c: u64| {
            let mut b = MAGIC.to_vec();
            b.push(b'K');
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(&c.to_le_bytes());
            b
        };
        // its cookie from another address joins nothing
        srv.on_packet(Key::Relayed(5), &k(cookie));
        assert!(srv.peers.is_empty());
        sp.send_to(&k(cookie), to).unwrap();
        srv.update(&rec, false);
        assert_eq!(srv.joined, 1);
        assert_eq!(srv.peers.len(), 1);
        // a resent hello from the joined spectator gets the same cookie
        sp.send_to(&hello(7, 9, true), to).unwrap();
        srv.update(&rec, false);
        let a = recv(&sp).into_iter().find(|p| p[4] == b'A').unwrap();
        assert_eq!(u64::from_le_bytes(a[5..13].try_into().unwrap()), cookie);
        // epochs: the current and the previous one confirm, an older one does not
        srv.born -= CONFIRM * 5 + CONFIRM / 2; // mid-epoch, so the epoch does not turn during the checks
        let e = srv.epoch();
        assert!(e >= 5);
        for (back, ok) in [(0, true), (1, true), (2, false)] {
            let from = Key::Relayed(100 + back as u32);
            srv.on_packet(from, &k(srv.cookie(from, e - back)));
            assert_eq!(srv.peers.contains_key(&from), ok, "{back} epochs back");
        }
    }

    /// Review rv40 #2: a spectator takes no stream bytes before the host's `A`, and a second `A` does not replace the
    /// cookie it echoes. The fake host here plays the forger too (the spectator checks only the source address).
    #[test]
    fn spectator_ignores_forged_data_and_cookies() {
        let host = UdpSocket::bind("127.0.0.1:0").unwrap();
        host.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let target = host.local_addr().unwrap().to_string();
        let th = std::thread::spawn(move || SpecClient::connect(&target, 7, (9, "t".into()), Duration::from_secs(5)).map(|(c, _)| c.cookie));
        let mut b = [0u8; 2048];
        // other tests run in parallel on loopback and may hit a reused port: skip anything that is not our hello
        let sp = loop {
            let (n, sp) = host.recv_from(&mut b).unwrap();
            if n > 4 && b[..4] == MAGIC[..4] && b[4] == b'H' {
                break sp;
            }
        };
        let pkt = |kind: u8, body: &[u8]| {
            let mut p = MAGIC.to_vec();
            p.push(kind);
            p.extend_from_slice(body);
            p
        };
        // a forged stream header before the `A`: not taken (it would have finished the connect with cookie 0)
        let rec = Replay { args: vec!["--x".into()], ..Default::default() };
        let header = stream_header(&rec);
        let mut d = 0u32.to_le_bytes().to_vec();
        d.extend_from_slice(&header);
        host.send_to(&pkt(b'D', &d), sp).unwrap();
        host.send_to(&pkt(b'E', &0u32.to_le_bytes()), sp).unwrap();
        // the real `A`, then a forged one
        host.send_to(&pkt(b'A', &0x1111u64.to_le_bytes()), sp).unwrap();
        let k = loop {
            let (n, _) = host.recv_from(&mut b).unwrap();
            if b[4] == b'K' {
                break b[..n].to_vec();
            }
        };
        assert_eq!(u32::from_le_bytes(k[5..9].try_into().unwrap()), 0, "the forged header was not taken");
        assert_eq!(u64::from_le_bytes(k[9..17].try_into().unwrap()), 0x1111);
        host.send_to(&pkt(b'A', &0x2222u64.to_le_bytes()), sp).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        host.send_to(&pkt(b'D', &d), sp).unwrap();
        assert_eq!(th.join().unwrap(), Ok(0x1111), "the first cookie stays");
    }
}
