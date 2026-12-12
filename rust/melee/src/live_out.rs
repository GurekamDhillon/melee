//! Live spectator output of a match's `.slp` events (`--spectate-port N`, `--relay-url URL`): display only, results
//! still come from the upload and its re-simulation.
//!
//! Where the bytes come from: the netplay host starts a headless spectator child (`play --spectate` against its own
//! spectate stream, `spectate.rs`), which plays back the host's *confirmed* frames linearly with the Slippi exporter
//! (`slp_export`) installed. The exporter hands this module every byte it appends to the replay's `raw` element, as
//! each frame finalises: the stream is the final `.slp`'s event stream, byte for byte, and never holds a predicted
//! frame. Nothing here runs on a game thread: the exporter only sends into a channel; the Slippi server (ENet) and the
//! relay (WebSocket) each run on their own thread.
//!
//! A. The Slippi "Dolphin connection" protocol (what Slippi Dolphin serves on 51441), written from the public
//!    consumer side (slippi-js `DolphinConnection`): ENet, 3 channels; the client sends
//!    `{"type":"connect_request","cursor":C}` on channel 0; we answer `connect_reply` (`nick`, `version`, `cursor`) and
//!    then send, reliably on channel 0, one JSON message per cursor step: `start_game`, `game_event` (`payload`: base64
//!    event bytes, whole events only), `end_game`, each with `cursor` and `next_cursor` (= cursor + 1). `keepalive`
//!    while idle; `{"dolphin_closed":true}` when the output closes.
//! B. The relay (docs/design/live-relay.md in the bracket server's repo): the same messages as text frames on a
//!    WebSocket the host opens outbound, the upgrade signed with the player's Ed25519 key (the bracket API's canonical
//!    request signature), resumed from the server's cursor after a reconnect.
//!
//! Back-pressure never reaches the game: a consumer that falls more than `MELEE_LIVE_MAX_BEHIND` messages (default
//! 3600, about a minute) behind is moved to the newest message and the gap is logged.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Raw event bytes per `game_event` at most (whole events; one ENet datagram, the protocol has no fragments here).
const MAX_PAYLOAD: usize = 768;

enum In {
    Start(Vec<u8>),
    Data(Vec<u8>),
    End(Vec<u8>),
}

static TX: OnceLock<Mutex<Sender<In>>> = OnceLock::new();

fn log(m: &str) {
    eprintln!("live: {m}");
}

/// The message log every consumer reads, and whether the output is closing. A message's cursor is `base` + its index:
/// a long-lived output (the Slippi online feed, one per menus process, many games) drops the games before the previous
/// one at each game's start, so its memory stays about two games.
#[derive(Default)]
struct Log {
    msgs: Vec<Arc<str>>,
    base: usize,
    closed: bool,
    /// the cursor of the running game's `start_game` (None between games), and of the game before it
    cur_start: Option<usize>,
    prev_start: usize,
}

impl Log {
    /// One past the newest message's cursor.
    fn end_cursor(&self) -> usize {
        self.base + self.msgs.len()
    }
    fn at(&self, cursor: usize) -> &Arc<str> {
        &self.msgs[cursor - self.base]
    }
    /// Where a consumer resumes: its cursor if the log still holds it (or one past the end), else the running game's
    /// start (between games: the end).
    fn resume(&self, want: usize) -> usize {
        if want >= self.base && want <= self.end_cursor() {
            want
        } else {
            self.cur_start.unwrap_or(self.end_cursor())
        }
    }
    /// A game starts at `cursor`: the messages before the previous game's start go.
    fn game_starts(&mut self, cursor: usize) {
        let keep = self.prev_start.max(self.base);
        if keep > self.base {
            self.msgs.drain(..keep - self.base);
            self.base = keep;
        }
        self.prev_start = cursor;
        self.cur_start = Some(cursor);
    }
}

type Shared = Arc<Mutex<Log>>;

fn max_behind() -> usize {
    std::env::var("MELEE_LIVE_MAX_BEHIND").ok().and_then(|v| v.parse().ok()).unwrap_or(3600).max(1)
}

// -------------------------------------------------------------------------------------------- exporter taps

fn send(m: In) {
    if let Some(tx) = TX.get() {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(m);
        }
    }
}

/// The exporter began a match: Event Payloads + Game Start.
pub fn game_start(raw: &[u8]) {
    send(In::Start(raw.to_vec()));
}
/// One finalised frame's events.
pub fn frame_events(raw: &[u8]) {
    send(In::Data(raw.to_vec()));
}
/// Game End.
pub fn game_end(raw: &[u8]) {
    send(In::End(raw.to_vec()));
}

// -------------------------------------------------------------------------------------------- messages

pub fn b64(d: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(T[(n >> 18) as usize & 63] as char);
        o.push(T[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    o
}

/// Event sizes from an Event Payloads event (command byte -> payload size).
pub(crate) fn sizes_of(raw: &[u8]) -> Option<[u16; 256]> {
    if raw.first() != Some(&0x35) || raw.len() < 2 {
        return None;
    }
    let n = raw[1] as usize;
    let mut s = [0u16; 256];
    s[0x35] = n as u16;
    let mut o = 2;
    while o + 3 <= 1 + n && o + 3 <= raw.len() {
        s[raw[o] as usize] = u16::from_be_bytes([raw[o + 1], raw[o + 2]]);
        o += 3;
    }
    Some(s)
}

/// Split event bytes into chunks of whole events, each at most MAX_PAYLOAD (an event larger than that is one chunk).
pub(crate) fn chunks(raw: &[u8], sizes: &[u16; 256]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let (mut a, mut o) = (0, 0);
    while o < raw.len() {
        let sz = sizes[raw[o] as usize] as usize;
        if sz == 0 {
            // unknown command: keep the rest whole (never cut inside an event)
            o = raw.len();
            break;
        }
        let end = (o + 1 + sz).min(raw.len());
        if end - a > MAX_PAYLOAD && o > a {
            out.push(raw[a..o].to_vec());
            a = o;
        }
        o = end;
    }
    if o > a {
        out.push(raw[a..o].to_vec());
    }
    out
}

struct Hub {
    log: Shared,
    sizes: [u16; 256],
}

impl Hub {
    fn push(&mut self, ty: &str, payload: Option<&[u8]>) {
        let mut l = self.log.lock().unwrap();
        let c = l.end_cursor();
        match ty {
            "start_game" => l.game_starts(c),
            "end_game" => l.cur_start = None,
            _ => {}
        }
        let m = match payload {
            Some(p) => format!("{{\"type\":\"{ty}\",\"cursor\":{c},\"next_cursor\":{},\"payload\":\"{}\"}}", c + 1, b64(p)),
            None => format!("{{\"type\":\"{ty}\",\"cursor\":{c},\"next_cursor\":{}}}", c + 1),
        };
        l.msgs.push(m.into());
    }
    fn events(&mut self, raw: &[u8]) {
        for c in chunks(raw, &self.sizes) {
            self.push("game_event", Some(&c));
        }
    }
    fn take(&mut self, m: In) {
        match m {
            In::Start(raw) => {
                if let Some(s) = sizes_of(&raw) {
                    self.sizes = s;
                }
                self.push("start_game", None);
                self.events(&raw);
            }
            In::Data(raw) => self.events(&raw),
            In::End(raw) => {
                self.events(&raw);
                self.push("end_game", None);
            }
        }
    }
}

// -------------------------------------------------------------------------------------------- start / finish

pub struct Opts {
    pub slippi_port: Option<u16>,
    pub bind: String,
    pub relay_url: Option<String>,
    pub relay_key: Option<String>,
    pub nick: String,
    /// The Slippi port's bind: 0 = once, an error returned (`play --spectate-port`); N = retried on the hub's thread for
    /// up to N seconds while another process lets it go (the online feed: a relaunch), a failure only logged.
    pub bind_retry_secs: u64,
}

/// SysStatic: `start` can run inside a rollback session, so the handle list must not live where a load rewinds it.
static THREADS: melee_engine::arena::SysStatic<Vec<std::thread::JoinHandle<()>>> = melee_engine::arena::SysStatic::new(Vec::new);
static SHARED: OnceLock<Shared> = OnceLock::new();

/// Start the output threads (before the exporter runs). Errors (a port in use, an unreadable key) are returned.
pub fn start(o: Opts) -> Result<(), String> {
    let (tx, rx): (Sender<In>, Receiver<In>) = channel();
    let shared: Shared = Arc::new(Mutex::new(Log::default()));
    let key = match &o.relay_key {
        Some(p) => Some(read_key(p)?),
        None if o.relay_url.is_some() => return Err("--relay-url needs --relay-key FILE (the bracket client's key)".into()),
        None => None,
    };
    let bind: Option<(std::net::Ipv4Addr, u16)> = match o.slippi_port {
        Some(p) => Some((o.bind.parse().map_err(|_| format!("--spectate-bind {}: an IPv4 address", o.bind))?, p)),
        None => None,
    };
    let mut hs: Vec<std::thread::JoinHandle<()>> = Vec::new();
    {
        let sh = shared.clone();
        let nick = o.nick.clone();
        let retry = o.bind_retry_secs;
        // the ENet host lives on its thread (its transport is not Send): the bind result comes back here
        let (ok_tx, ok_rx) = channel::<Result<(), String>>();
        hs.push(
            std::thread::Builder::new()
                .name("live-hub".into())
                .spawn(move || {
                    let deadline = Instant::now() + Duration::from_secs(retry);
                    let enet = match bind {
                        Some((ip, p)) => loop {
                            match melee_net::transport::UdpTransport::open(u32::from(ip), p) {
                                Ok(tp) => {
                                    let h = melee_net::enet::Host::new(Box::new(tp), 32, 3);
                                    log(&format!("Slippi spectate server on udp {ip}:{}", h.local_port()));
                                    break Some(h);
                                }
                                Err(e) if retry == 0 => {
                                    let _ = ok_tx.send(Err(format!("slippi spectate port {p}: {e}")));
                                    return;
                                }
                                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(250)),
                                Err(e) => {
                                    log(&format!("Slippi spectate server: udp {ip}:{p} stayed busy for {retry} s ({e}); no feed this run (is Slippi Dolphin or another copy running?)"));
                                    break None;
                                }
                            }
                        },
                        None => None,
                    };
                    if retry == 0 {
                        let _ = ok_tx.send(Ok(()));
                    }
                    hub_thread(rx, sh, enet, nick)
                })
                .map_err(|e| e.to_string())?,
        );
        if retry == 0 {
            ok_rx.recv().map_err(|e| e.to_string())??;
        }
    }
    if let (Some(url), Some(k)) = (o.relay_url.clone(), key) {
        let sh = shared.clone();
        hs.push(std::thread::Builder::new().name("live-relay".into()).spawn(move || relay_thread(url, k, sh)).map_err(|e| e.to_string())?);
    }
    THREADS.with(|th| th.append(&mut hs));
    let _ = SHARED.set(shared);
    let _ = TX.set(Mutex::new(tx));
    Ok(())
}

/// The match is over: close the output and give consumers up to `secs` to take the rest.
pub fn finish(secs: u64) {
    let Some(l) = SHARED.get() else { return };
    // let the hub take what the exporter sent last
    std::thread::sleep(Duration::from_millis(50));
    l.lock().unwrap().closed = true;
    let deadline = Instant::now() + Duration::from_secs(secs);
    let hs: Vec<_> = THREADS.with(std::mem::take);
    for h in hs {
        while !h.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    log(&format!("closed ({} messages)", l.lock().unwrap().end_cursor()));
}

// -------------------------------------------------------------------------------------------- A: Slippi (ENet)

struct SPeer {
    /// None until the connect_request
    next: Option<usize>,
    last_send: Instant,
    gap_logged: bool,
}

fn hub_thread(rx: Receiver<In>, log_: Shared, mut enet: Option<melee_net::enet::Host>, nick: String) {
    let mut hub = Hub { log: log_.clone(), sizes: [0; 256] };
    let mut peers: std::collections::HashMap<usize, SPeer> = Default::default();
    let behind = max_behind();
    let mut closing_since: Option<Instant> = None;
    loop {
        while let Ok(m) = rx.try_recv() {
            hub.take(m);
        }
        let (n, closed) = {
            let l = log_.lock().unwrap();
            (l.end_cursor(), l.closed)
        };
        let Some(h) = enet.as_mut() else {
            if closed {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
            continue;
        };
        while let Some(ev) = h.service() {
            match ev {
                melee_net::enet::Event::Connect { peer, .. } => {
                    log(&format!("slippi: client {} connected", h.peers[peer].addr));
                    peers.insert(peer, SPeer { next: None, last_send: Instant::now(), gap_logged: false });
                }
                melee_net::enet::Event::Disconnect { peer, .. } => {
                    if peers.remove(&peer).is_some() {
                        log("slippi: client left");
                    }
                }
                melee_net::enet::Event::Receive { peer, data, .. } => {
                    let t = String::from_utf8_lossy(&data);
                    let Some(j) = melee_net::slippi_mm::Json::parse(&t) else { continue };
                    if j.get("type").and_then(|v| v.str()) == Some("connect_request") {
                        let want = j.get("cursor").and_then(|v| v.num()).unwrap_or(0.0).max(0.0) as usize;
                        // a cursor this stream never reached (another session's) or no longer holds: from the start of
                        // the running game (a one-match output keeps everything: cursor 0 is its start)
                        let c = log_.lock().unwrap().resume(want);
                        let r = format!("{{\"type\":\"connect_reply\",\"nick\":{},\"version\":\"3.18.0\",\"cursor\":{c}}}", melee_net::slippi_mm::quote(&nick));
                        h.send(peer, 0, r.as_bytes(), true);
                        log(&format!("slippi: handshake, cursor {want} -> {c}"));
                        peers.insert(peer, SPeer { next: Some(c), last_send: Instant::now(), gap_logged: false });
                    }
                }
            }
        }
        let mut all_done = true;
        {
            let l = log_.lock().unwrap();
            for (&p, sp) in peers.iter_mut() {
                let Some(next) = sp.next.as_mut() else { continue };
                if *next < l.base {
                    let to = l.resume(*next);
                    log(&format!("slippi: client behind the kept games: skipped to cursor {to} (gap {}..{})", *next, to));
                    *next = to;
                }
                if n - *next > behind {
                    log(&format!("slippi: client too slow, {} messages behind: skipped to the newest (gap {}..{})", n - *next, *next, n - 1));
                    *next = n - 1;
                    sp.gap_logged = true;
                }
                while *next < n && h.backlog(p) < 512 {
                    if !h.send(p, 0, l.at(*next).as_bytes(), true) {
                        break;
                    }
                    *next += 1;
                    sp.last_send = Instant::now();
                }
                if *next < n || h.backlog(p) > 0 {
                    all_done = false;
                }
                if sp.last_send.elapsed() > Duration::from_secs(1) && !closed {
                    h.send(p, 0, b"{\"type\":\"keepalive\"}", true);
                    sp.last_send = Instant::now();
                }
            }
        }
        if closed {
            let since = *closing_since.get_or_insert_with(Instant::now);
            if all_done || since.elapsed() > Duration::from_secs(10) {
                for &p in peers.keys() {
                    h.send(p, 0, b"{\"dolphin_closed\":true}", true);
                }
                let t = Instant::now();
                while t.elapsed() < Duration::from_millis(300) {
                    while h.service().is_some() {}
                    std::thread::sleep(Duration::from_millis(5));
                }
                for &p in peers.keys() {
                    h.disconnect(p, 0);
                }
                h.flush();
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

// -------------------------------------------------------------------------------------------- B: relay (WebSocket)

/// The Ed25519 seed: a file holding 64 hex digits, or the bracket client's TOML (`secret_key_hex = "..."`).
fn read_key(path: &str) -> Result<ring::signature::Ed25519KeyPair, String> {
    let t = std::fs::read_to_string(path).map_err(|e| format!("--relay-key {path}: {e}"))?;
    let hex = t.lines().find_map(|l| l.trim().strip_prefix("secret_key_hex").map(|r| r.trim_start_matches([' ', '=']).trim().trim_matches('"').to_string())).unwrap_or_else(|| t.trim().to_string());
    let b = unhex(&hex).filter(|b| b.len() == 32).ok_or_else(|| format!("--relay-key {path}: not a 32-byte hex secret key"))?;
    ring::signature::Ed25519KeyPair::from_seed_unchecked(&b).map_err(|_| format!("--relay-key {path}: bad key"))
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// The bracket API's signature headers for `GET target` with an empty body (docs/api.md section 2).
pub fn sign_headers(k: &ring::signature::Ed25519KeyPair, target: &str) -> String {
    use ring::rand::SecureRandom;
    use ring::signature::KeyPair;
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut nonce = [0u8; 16];
    let _ = ring::rand::SystemRandom::new().fill(&mut nonce);
    let nonce = hex(&nonce);
    let canon = format!("GET\n{target}\n{time}\n{nonce}\n{EMPTY_SHA256}");
    let sig = k.sign(canon.as_bytes());
    format!("x-ab-key: {}\r\nx-ab-time: {time}\r\nx-ab-nonce: {nonce}\r\nx-ab-sig: {}\r\n", hex(k.public_key().as_ref()), hex(sig.as_ref()))
}

fn relay_thread(url: String, key: ring::signature::Ed25519KeyPair, log_: Shared) {
    let target = melee_net::slippi_mm::Ws::request_target(&url);
    let behind = max_behind();
    let mut backoff = Duration::from_millis(500);
    let mut next = 0usize;
    let mut first_close: Option<Instant> = None;
    loop {
        if log_.lock().unwrap().closed {
            // closing: a few tries more to deliver the rest, then give up
            if first_close.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(8) {
                log(&format!("relay: closed with {} of {} messages delivered", next, log_.lock().unwrap().end_cursor()));
                return;
            }
        }
        let hdr = sign_headers(&key, &target);
        let mut ws = match melee_net::slippi_mm::Ws::connect_with(&url, Duration::from_secs(5), melee_net::slippi_mm::Target::Real, &hdr) {
            Ok(w) => w,
            Err(e) => {
                log(&format!("relay: connect failed: {e}; retry in {} ms", backoff.as_millis()));
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_secs(8));
                continue;
            }
        };
        let req = format!("{{\"type\":\"connect_request\",\"cursor\":{next},\"version\":1}}");
        let reply = ws.send_text(&req).and_then(|_| ws.recv_text());
        let resume = match reply.as_deref().ok().and_then(melee_net::slippi_mm::Json::parse) {
            Some(j) if j.get("type").and_then(|v| v.str()) == Some("connect_reply") => j.get("cursor").and_then(|v| v.num()).unwrap_or(0.0).max(0.0) as usize,
            _ => {
                log(&format!("relay: no connect_reply ({:?}); retry in {} ms", reply.err(), backoff.as_millis()));
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_secs(8));
                continue;
            }
        };
        next = {
            let l = log_.lock().unwrap();
            l.resume(resume.min(l.end_cursor()))
        };
        backoff = Duration::from_millis(500);
        log(&format!("relay: connected to {url}, resuming at cursor {next} (server asked {resume})"));
        ws.set_timeouts(None, Some(Duration::from_secs(5)));
        let mut last = Instant::now();
        let err = loop {
            let (batch, closed, n) = {
                let l = log_.lock().unwrap();
                let n = l.end_cursor();
                if next < l.base {
                    next = l.resume(next);
                }
                if n - next > behind {
                    log(&format!("relay: {} messages behind (slow link): skipped to the newest (gap {}..{})", n - next, next, n - 1));
                    next = n - 1;
                }
                (l.msgs[next - l.base..n.min(next + 64) - l.base].to_vec(), l.closed, n)
            };
            if batch.is_empty() {
                if closed {
                    ws.close();
                    log(&format!("relay: all {n} messages sent"));
                    return;
                }
                if last.elapsed() > Duration::from_secs(2) {
                    if let Err(e) = ws.send_text("{\"type\":\"keepalive\"}") {
                        break e;
                    }
                    last = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            let mut e = None;
            for m in &batch {
                if let Err(x) = ws.send_text(m) {
                    e = Some(x);
                    break;
                }
                next += 1;
            }
            if let Some(e) = e {
                break e;
            }
            last = Instant::now();
        };
        log(&format!("relay: connection lost at cursor {next}: {err}; reconnecting"));
        std::thread::sleep(backoff);
    }
}

// -------------------------------------------------------------------------------------------- C: the Slippi online feed

/// The netplay (Slippi wire) UDP port when nothing names one (`YOUGAME_SLIPPI_UDP_PORT`, `MELEE_SLIPPI_NP_PORT`).
/// Slippi Dolphin binds its netplay port at 41000 + rand % 10000 and tells matchmaking which (any port works: the
/// server is told it, and sees the hole punch from it); 51441 is its spectator feed's, which the Slippi Launcher's
/// Broadcast reads at 127.0.0.1:51441. So our netplay default sits in Dolphin's range, clear of the feed.
pub const NETPLAY_PORT_DEFAULT: u16 = 41441;
/// The feed's port (slippi-js `Ports.DEFAULT`, what the Launcher's Broadcast dials).
pub const FEED_PORT_DEFAULT: u16 = 51441;
/// Asks for the feed (any run, agents' included): a port number; `off` / `0` turns it off.
pub const FEED_ENV: &str = "MELEE_SLIPPI_SPECTATE_PORT";
/// The feed's bind address (default 127.0.0.1: loopback, no firewall prompt, nobody off this machine).
pub const FEED_BIND_ENV: &str = "MELEE_SLIPPI_SPECTATE_BIND";

/// Whether a Slippi online run serves the Slippi spectator feed (live_out's server, as `play --spectate-port`), and
/// where: `env` reads the process environment (a closure for the tests), `setting(port)` the `slippi_spectator` /
/// `slippi_spectator_port` settings. Rules, in order:
/// 1. `MELEE_SLIPPI_SPECTATE_PORT=N` serves on N; `off`, `0`, `no` never: an explicit ask wins, agent runs included.
/// 2. An agent or scripted run (`browser.rs`'s test: a pad script, a hidden window, a local matchmaking mock; or
///    `MELEE_LAUNCHER_TEST`) serves nothing.
/// 3. The YouGame sandbox (no loopback) serves nothing.
/// 4. The `slippi_spectator` setting off serves nothing; else its port (default 51441).
pub fn feed_decision(env: &dyn Fn(&str) -> Option<String>, sandboxed: bool, setting: &dyn Fn() -> Option<u16>) -> Result<(std::net::Ipv4Addr, u16), &'static str> {
    let bind = || env(FEED_BIND_ENV).and_then(|b| b.parse().ok()).unwrap_or(std::net::Ipv4Addr::LOCALHOST);
    if let Some(v) = env(FEED_ENV) {
        return match v.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "no" | "false" => Err("off (MELEE_SLIPPI_SPECTATE_PORT)"),
            t => t.parse::<u16>().map(|p| (bind(), p)).map_err(|_| "off (MELEE_SLIPPI_SPECTATE_PORT is not a port)"),
        };
    }
    let agent = env("MELEE_PAD_SCRIPT").is_some() || env("MELEE_WINDOW_HIDDEN").is_some_and(|v| v == "1") || env("MELEE_SLIPPI_MM_URL").is_some() || env("MELEE_LAUNCHER_TEST").is_some();
    if agent {
        return Err("off in an agent or scripted run (MELEE_SLIPPI_SPECTATE_PORT=N asks for it)");
    }
    if sandboxed {
        return Err("off under YouGame (its sandbox has no loopback)");
    }
    setting().map(|p| (bind(), p)).ok_or("off in settings (slippi_spectator=0)")
}

/// `feed_decision` for this process.
pub fn online_feed() -> Result<(std::net::Ipv4Addr, u16), &'static str> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let setting = || {
        if !crate::cfg::flag("slippi_spectator", true) {
            return None;
        }
        u16::try_from(crate::cfg::open().get_int("slippi_spectator_port", FEED_PORT_DEFAULT as i32)).ok().filter(|&p| p != 0)
    };
    feed_decision(&env, melee_platform::yougame::sandboxed(), &setting)
}

/// The netplay port, moved off the feed's: the feed must sit where the Launcher looks (51441), and any netplay port
/// works with matchmaking (it is told the port). Both are UDP (ENet over UDP for the feed), so a shared number is a
/// real clash: Linux refuses 127.0.0.1:P next to 0.0.0.0:P, and Windows let the two share it only by accident (the
/// Nov 28 10048, notes/slippi-online.md 19.3). 51441 itself is never a netplay port, feed on or off: it is the
/// Slippi feed's well-known number, which Slippi Dolphin's own feed (or our next run's) may hold at any time (Dec 7:
/// a launcher's `YOUGAME_SLIPPI_UDP_PORT=51441` found it busy and the search went on without a socket).
pub fn netplay_port_clear(netplay: u16, feed: Option<u16>) -> u16 {
    if netplay != FEED_PORT_DEFAULT && Some(netplay) != feed {
        return netplay;
    }
    let to = if Some(NETPLAY_PORT_DEFAULT) != feed { NETPLAY_PORT_DEFAULT } else { NETPLAY_PORT_DEFAULT + 1 };
    let why = if Some(netplay) == feed { "the Slippi spectator feed's (on in this run)" } else { "the Slippi spectator feed's well-known port" };
    log(&format!("the netplay port {netplay} is {why}: netplay moves to {to} (the feed stays put; the Launcher's Broadcast reads 127.0.0.1:{FEED_PORT_DEFAULT})"));
    to
}

/// `play`'s `--slippi-port` in `args` moved off the feed's (`netplay_port_clear`), for the online select's searches
/// (`slippi_css_host::start`) and the launcher's Direct (`launcher_compat`).
pub fn args_clear_of_feed(mut args: Vec<String>) -> Vec<String> {
    let feed = online_feed().ok().map(|f| f.1);
    if let Some(i) = args.iter().position(|a| a == "--slippi-port") {
        if let Some(p) = args.get(i + 1).and_then(|v| v.parse::<u16>().ok()) {
            let to = netplay_port_clear(p, feed);
            if to != p {
                args[i + 1] = to.to_string();
            }
        }
    }
    args
}

/// The online feed's server in this process: (bind, port) once started. On the system heap (`start` may run while a
/// rollback run is up: a load must never rewind it into "not serving" and start a second server).
static ONLINE: melee_engine::arena::SysStatic<Option<(std::net::Ipv4Addr, u16)>> = melee_engine::arena::SysStatic::new(|| None);

/// The port the online feed serves on in this process, if it does.
pub fn online_port() -> Option<u16> {
    ONLINE.with(|o| o.map(|x| x.1))
}

/// Serve the Slippi online feed in this process (once; later calls only report it): live_out's ENet server, the same
/// messages `play --spectate-port` serves, fed by the Slippi exporter (`slp_export`) from the confirmed frames.
/// `netplay`: this process's netplay port, if known (a feed on it is refused). Never fails the run: a busy port is
/// retried for 5 s on the hub's thread (a relaunch's previous process letting it go), then only logged.
/// True when the feed is (now) served here.
pub fn serve_online(netplay: Option<u16>) -> bool {
    if online_port().is_some() {
        return true;
    }
    let (ip, port) = match online_feed() {
        Ok(f) => f,
        Err(why) => {
            log(&format!("Slippi online feed {why}"));
            return false;
        }
    };
    if netplay == Some(port) {
        log(&format!("Slippi online feed: port {port} is this run's netplay port; no feed (MELEE_SLIPPI_SPECTATE_PORT or slippi_spectator_port moves it)"));
        return false;
    }
    if crate::slippi_spectate::running() && crate::slippi_spectate::port() == port {
        log(&format!("Slippi online feed: port {port} is already served by the recording's spectator server"));
        return false;
    }
    let _s = melee_engine::arena::SysScope::enter();
    let o = Opts { slippi_port: Some(port), bind: ip.to_string(), relay_url: None, relay_key: None, nick: "Slippi Online".into(), bind_retry_secs: 5 };
    match start(o) {
        Ok(()) => {
            ONLINE.with(|x| *x = Some((ip, port)));
            log(&format!("Slippi online feed on udp {ip}:{port} (the Launcher's Broadcast reads 127.0.0.1:{FEED_PORT_DEFAULT})"));
            true
        }
        Err(e) => {
            log(&format!("Slippi online feed: {e}"));
            false
        }
    }
}

/// An online match starts with the feed served here: the exporter must run (it is what feeds the server). A match
/// recorded (`--slp`) or armed for desync capture has one; else one that writes nothing (as the live child's).
pub fn ensure_exporter(iso: &str) {
    if online_port().is_none() || crate::slp_export::active() {
        return;
    }
    crate::slp_export::install("", "network", ["P1".into(), "P2".into(), "P3".into(), "P4".into()]);
    crate::slp_export::set_disc(iso);
    crate::slp_export::live_rollback();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn chunks_keep_whole_events() {
        let mut s = [0u16; 256];
        s[0x3A] = 400;
        s[0x3C] = 8;
        let mut raw = Vec::new();
        for _ in 0..3 {
            raw.push(0x3A);
            raw.extend(std::iter::repeat(0).take(400));
            raw.push(0x3C);
            raw.extend([0; 8]);
        }
        let c = chunks(&raw, &s);
        assert!(c.len() > 1 && c.iter().all(|x| x.len() <= MAX_PAYLOAD));
        assert_eq!(c.concat(), raw);
    }

    #[test]
    fn signature_matches_the_api_doc_example() {
        // docs/api.md's worked example key (RFC 8032 test key 1): the signature verifies over the canonical string
        use ring::signature::{KeyPair, UnparsedPublicKey, ED25519};
        let k = ring::signature::Ed25519KeyPair::from_seed_unchecked(&unhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap()).unwrap();
        assert_eq!(hex(k.public_key().as_ref()), "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
        let h = sign_headers(&k, "/v1/live?x=1");
        let get = |n: &str| h.lines().find_map(|l| l.strip_prefix(n)).unwrap().trim().to_string();
        let canon = format!("GET\n/v1/live?x=1\n{}\n{}\n{EMPTY_SHA256}", get("x-ab-time:"), get("x-ab-nonce:"));
        let pk = UnparsedPublicKey::new(&ED25519, k.public_key().as_ref());
        assert!(pk.verify(canon.as_bytes(), &unhex(&get("x-ab-sig:")).unwrap()).is_ok());
    }

    fn env_of(kv: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: Vec<(String, String)> = kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k: &str| m.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone())
    }

    /// The feed is on by default in a player's run, off in every agent/scripted run unless asked for, and an explicit
    /// ask wins (agent runs included).
    #[test]
    fn online_feed_is_off_in_agent_runs_unless_asked() {
        let on = || Some(FEED_PORT_DEFAULT);
        let lo = std::net::Ipv4Addr::LOCALHOST;
        assert_eq!(feed_decision(&env_of(&[]), false, &on), Ok((lo, 51441)));
        for agent in [("MELEE_PAD_SCRIPT", "p.txt"), ("MELEE_WINDOW_HIDDEN", "1"), ("MELEE_SLIPPI_MM_URL", "ws://127.0.0.1:1/v1/queue"), ("MELEE_LAUNCHER_TEST", "1")] {
            assert!(feed_decision(&env_of(&[agent]), false, &on).is_err(), "{agent:?}");
            assert_eq!(feed_decision(&env_of(&[agent, (FEED_ENV, "52001")]), false, &on), Ok((lo, 52001)), "{agent:?}");
        }
        // a visible window is not an agent's
        assert!(feed_decision(&env_of(&[("MELEE_WINDOW_HIDDEN", "0")]), false, &on).is_ok());
        for off in ["off", "0", "no", "x"] {
            assert!(feed_decision(&env_of(&[(FEED_ENV, off)]), false, &on).is_err(), "{off}");
        }
        assert!(feed_decision(&env_of(&[]), true, &on).is_err(), "YouGame sandbox");
        assert!(feed_decision(&env_of(&[]), false, &|| None).is_err(), "settings off");
        assert_eq!(feed_decision(&env_of(&[(FEED_ENV, "52002"), (FEED_BIND_ENV, "127.0.0.2")]), false, &on), Ok(("127.0.0.2".parse().unwrap(), 52002)));
    }

    /// The netplay port never shares the feed's number (both UDP): it moves, the feed stays where the Launcher looks.
    #[test]
    fn netplay_port_moves_off_the_feed() {
        assert_ne!(NETPLAY_PORT_DEFAULT, FEED_PORT_DEFAULT);
        assert_eq!(netplay_port_clear(51441, Some(51441)), NETPLAY_PORT_DEFAULT);
        assert_eq!(netplay_port_clear(41441, Some(41441)), 41442);
        // 51441 is never a netplay port, feed on or off (Dec 7: a launcher named it, Slippi's feed held it)
        assert_eq!(netplay_port_clear(51441, None), NETPLAY_PORT_DEFAULT);
        assert_eq!(netplay_port_clear(51441, Some(52002)), NETPLAY_PORT_DEFAULT);
        assert_eq!(netplay_port_clear(51441, Some(NETPLAY_PORT_DEFAULT)), NETPLAY_PORT_DEFAULT + 1);
        assert_eq!(netplay_port_clear(43270, Some(51441)), 43270);
        assert_eq!(netplay_port_clear(43270, None), 43270);
    }

    /// A long-lived output keeps the running and the previous game; cursors stay absolute, and a consumer whose cursor
    /// was dropped resumes at the running game's start.
    #[test]
    fn log_keeps_two_games_with_absolute_cursors() {
        let log: Shared = Arc::new(Mutex::new(Log::default()));
        let mut hub = Hub { log: log.clone(), sizes: [0; 256] };
        let mut start = vec![0x35, 7, 0x36, 0, 1, 0x3C, 0, 1];
        start.extend([0x36, 0xAA]);
        for _ in 0..3 {
            hub.take(In::Start(start.clone()));
            hub.take(In::Data(vec![0x3C, 0xBB]));
            hub.take(In::End(vec![0x3C, 0xCC]));
        }
        let l = log.lock().unwrap();
        // each game: start_game, its events, a frame, the end's events, end_game = 5 messages
        assert_eq!(l.end_cursor(), 15);
        assert_eq!(l.base, 5, "game 1 dropped when game 3 started");
        assert!(l.at(5).contains("\"cursor\":5,") && l.at(5).contains("start_game"));
        assert_eq!(l.resume(0), 15, "between games, a dropped cursor resumes at the end");
        assert_eq!(l.resume(7), 7);
        assert_eq!(l.resume(99), 15);
        drop(l);
        hub.take(In::Start(start.clone()));
        let l = log.lock().unwrap();
        assert_eq!(l.base, 10);
        assert_eq!(l.resume(3), 15, "in a game, a dropped cursor resumes at its start");
    }
}
