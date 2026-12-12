//! A ladder game pushed live to the site (site `ladder/live_push.rs`; docs/ladder.md there, "Our game client pushes its
//! own game"): stock Slippi players reach the site's live relay through the ladder viewer, which watches their Slippi
//! broadcasts; this client does not broadcast, so during a ladder game it streams the game's `.slp` event bytes to
//! `wss://<site>/ladder/api/sets/{set}/games/{n}/live` itself, as the live relay's ingest messages (live_out.rs B: the
//! same JSON, cursors per game from 0), with the ladder sign-in's bearer token.
//!
//! Which games: a ladder set's (never a bracket set's), a Slippi online two-player game against the set's opponent,
//! not Slippi ranked or unranked, never a replay; and only on one side of the set: the player whose connect code
//! sorts first ([`pushes`]), so two of our clients never both push (the site's first-source rule is the backstop, and
//! a stock Slippi opponent's broadcast reaches it through the viewer).
//!
//! Zero lag: the game thread only copies each finalised frame's bytes into a bounded channel with `try_send`
//! ([`QUEUE`] items); a full channel ends this game's push (the rest of the game is not sent; viewers get its end),
//! never a wait. The network, the JSON and the base64 run on the `ladder-live` thread.
//!
//! Resume: the thread keeps the whole game's messages (up to [`MAX_LOG_BYTES`]); every connection starts with
//! `connect_request`, the site answers `connect_reply` with the next cursor it needs, and the thread sends from there.
//! A failed connect or a lost link retries with backoff (500 ms doubling to 8 s); a refusal that will not change (a
//! 4xx other than 408 / 429) ends this game's push. The shared fixture `tests/fixtures/ladder_live_push.jsonl` (also
//! in the site's repo) is the contract both sides are tested against.
//!
//! Logs one line per state change; never the token.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Frames queued between the game thread and the sender at most (about half a minute of a game).
pub const QUEUE: usize = 2048;
/// The messages kept for one game at most (JSON text; a game's events are a few MB).
pub const MAX_LOG_BYTES: usize = 96 << 20;
/// A game with no new frame for this long is closed for viewers (the game left without its end).
const IDLE_END: Duration = Duration::from_secs(60);
const BACKOFF_MIN: Duration = Duration::from_millis(500);
const BACKOFF_MAX: Duration = Duration::from_secs(8);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const KEEPALIVE: Duration = Duration::from_secs(2);

fn log(m: &str) {
    eprintln!("ladder live: {m}");
}

pub enum In {
    Start { set: i64, game: i64, raw: Vec<u8> },
    Data(Vec<u8>),
    End(Vec<u8>),
}

static TX: OnceLock<SyncSender<In>> = OnceLock::new();
/// The running game is being pushed (the game thread's taps send).
static THIS_GAME: AtomicBool = AtomicBool::new(false);
/// The channel was full: the running game's push ended (the sender closes it for viewers).
static OVERFLOW: AtomicBool = AtomicBool::new(false);

/// Normalised connect code: trimmed, upper case.
fn norm(c: &str) -> String {
    c.trim().to_ascii_uppercase()
}

/// Whether this side pushes (pure, tested): the player whose normalised connect code sorts first (byte order).
pub fn pushes(own: &str, opp: &str) -> bool {
    norm(own) < norm(opp)
}

/// Whether a game starting now is pushed (pure, tested): `set` the ladder set connected for (0: none), `bracket` its
/// being a bracket set, `opp` the set's opponent's code, `codes` the game's human players' codes, `match_id` Slippi's.
pub fn decide(set: i64, bracket: bool, opp: &str, codes: &[String], match_id: &str) -> Result<(), &'static str> {
    if set == 0 {
        return Err("not in a ladder set");
    }
    if bracket {
        return Err("a bracket set (not pushed)");
    }
    if match_id.starts_with("mode.ranked") || match_id.starts_with("mode.unranked") {
        return Err("a Slippi ranked or unranked game");
    }
    if codes.len() != 2 {
        return Err("not a two-player online game");
    }
    let Some(own) = codes.iter().position(|c| norm(c) == norm(opp)).map(|i| &codes[1 - i]) else {
        return Err("not the set's opponent");
    };
    if !pushes(own, opp) {
        return Err("the opponent's side pushes");
    }
    Ok(())
}

// -------------------------------------------------------------------------------------------- game-thread taps

fn tx() -> &'static SyncSender<In> {
    TX.get_or_init(|| {
        let (tx, rx) = sync_channel(QUEUE);
        let cfg = Cfg::site();
        if let Err(e) = std::thread::Builder::new().name("ladder-live".into()).spawn(move || run(rx, cfg)) {
            log(&format!("no sender thread: {e}"));
        }
        tx
    })
}

fn offer(m: In) {
    match tx().try_send(m) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {
            THIS_GAME.store(false, Ordering::Relaxed);
            OVERFLOW.store(true, Ordering::Relaxed);
        }
        Err(TrySendError::Disconnected(_)) => THIS_GAME.store(false, Ordering::Relaxed),
    }
}

/// The exporter began an online match (slp_export): Event Payloads, Game Start and the Gecko List; `codes` the human
/// players' connect codes, `match_id` Slippi's match id.
pub fn game_start(raw: &[u8], codes: &[String], match_id: &str) {
    THIS_GAME.store(false, Ordering::Relaxed);
    let Some((set, bracket, opp)) = crate::ladder_client::live_target() else { return };
    match decide(set, bracket, &opp, codes, match_id) {
        Ok(()) => {
            let game = crate::ladder_client::peek_game_no(set);
            log(&format!("set {set} game {game}: pushed live"));
            THIS_GAME.store(true, Ordering::Relaxed);
            offer(In::Start { set, game, raw: raw.to_vec() });
        }
        Err(why) => log(&format!("set {set}: this game is not pushed: {why}")),
    }
}

/// One finalised frame's events.
pub fn frame_events(raw: &[u8]) {
    if THIS_GAME.load(Ordering::Relaxed) {
        offer(In::Data(raw.to_vec()));
    }
}

/// Game End.
pub fn game_end(raw: &[u8]) {
    if THIS_GAME.swap(false, Ordering::Relaxed) {
        offer(In::End(raw.to_vec()));
    }
}

// -------------------------------------------------------------------------------------------- the messages

/// One game's messages, as the site's relay takes them (live_out.rs's format, cursors from 0).
pub struct GameLog {
    pub set: i64,
    pub game: i64,
    pub msgs: Vec<String>,
    bytes: usize,
    sizes: [u16; 256],
    pub ended: bool,
    /// Past [`MAX_LOG_BYTES`]: closed early.
    pub cut: bool,
}

impl GameLog {
    pub fn new(set: i64, game: i64) -> GameLog {
        GameLog { set, game, msgs: Vec::new(), bytes: 0, sizes: [0; 256], ended: false, cut: false }
    }

    fn push(&mut self, ty: &str, payload: Option<&[u8]>) {
        let c = self.msgs.len();
        let m = match payload {
            Some(p) => format!("{{\"type\":\"{ty}\",\"cursor\":{c},\"next_cursor\":{},\"payload\":\"{}\"}}", c + 1, crate::live_out::b64(p)),
            None => format!("{{\"type\":\"{ty}\",\"cursor\":{c},\"next_cursor\":{}}}", c + 1),
        };
        self.bytes += m.len();
        self.msgs.push(m);
    }

    fn events(&mut self, raw: &[u8]) {
        if self.ended {
            return;
        }
        for c in crate::live_out::chunks(raw, &self.sizes) {
            if self.bytes + c.len() * 2 > MAX_LOG_BYTES {
                self.cut = true;
                self.send_end_game();
                return;
            }
            self.push("game_event", Some(&c));
        }
    }

    /// The game's start (Event Payloads first: its sizes split the rest).
    pub fn start(&mut self, raw: &[u8]) {
        if let Some(s) = crate::live_out::sizes_of(raw) {
            self.sizes = s;
        }
        self.push("start_game", None);
        self.events(raw);
    }

    pub fn data(&mut self, raw: &[u8]) {
        self.events(raw);
    }

    /// The Game End's bytes, then `end_game`.
    pub fn finish(&mut self, raw: &[u8]) {
        self.events(raw);
        self.send_end_game();
    }

    /// `end_game` (once).
    pub fn send_end_game(&mut self) {
        if !self.ended {
            self.push("end_game", None);
            self.ended = true;
        }
    }
}

// -------------------------------------------------------------------------------------------- the sender

/// Where and how the sender connects.
pub struct Cfg {
    /// The push URL of a set's game.
    pub url: Box<dyn Fn(i64, i64) -> String + Send>,
    pub target: melee_net::slippi_mm::Target,
    /// The ladder sign-in's bearer token now (None: signed out).
    pub bearer: Box<dyn Fn() -> Option<String> + Send>,
    pub backoff_min: Duration,
    pub idle_end: Duration,
}

impl Cfg {
    /// The site's (ladder_api::base): wss to melee.rs, or ws to the tests' loopback mock.
    fn site() -> Cfg {
        let b = crate::ladder_api::base();
        let target = if b.secure { melee_net::slippi_mm::Target::Real } else { melee_net::slippi_mm::Target::Loopback };
        Cfg {
            url: Box::new(move |set, game| format!("{}://{}:{}/ladder/api/sets/{set}/games/{game}/live", if b.secure { "wss" } else { "ws" }, b.host, b.port)),
            target,
            bearer: Box::new(crate::ladder_client::bearer_now),
            backoff_min: BACKOFF_MIN,
            idle_end: IDLE_END,
        }
    }
}

/// The HTTP status of a refused upgrade (`Ws::connect_with`'s "upgrade refused: HTTP/1.1 409 Conflict").
pub fn refused_status(e: &str) -> Option<u16> {
    let rest = e.strip_prefix("upgrade refused: ")?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// A refusal that will not change for this game (a 4xx other than 408 / 429).
pub fn refusal_final(status: u16) -> bool {
    (400..500).contains(&status) && status != 408 && status != 429
}

struct Link {
    ws: melee_net::slippi_mm::Ws,
    next: usize,
    last_send: Instant,
}

/// The sender thread: the game thread's frames in, the site's push connection out. Returns when the channel closes.
pub fn run(rx: Receiver<In>, cfg: Cfg) {
    let mut game: Option<GameLog> = None;
    let mut link: Option<Link> = None;
    let mut backoff = cfg.backoff_min;
    let mut retry_at = Instant::now();
    let mut gave_up = false;
    let mut last_input = Instant::now();
    loop {
        let busy = link.as_ref().zip(game.as_ref()).is_some_and(|(l, g)| l.next < g.msgs.len());
        let first = match rx.recv_timeout(if busy { Duration::ZERO } else { Duration::from_millis(20) }) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                if let (Some(g), Some(l)) = (game.as_mut(), link.as_mut()) {
                    g.send_end_game();
                    flush(l, g);
                    l.ws.close();
                }
                return;
            }
        };
        for m in first.into_iter().chain(std::iter::from_fn(|| rx.try_recv().ok())) {
            last_input = Instant::now();
            match m {
                In::Start { set, game: n, raw } => {
                    if let (Some(g), Some(l)) = (game.as_mut(), link.as_mut()) {
                        // the last game left without its end: closed for viewers, best effort
                        g.send_end_game();
                        flush(l, g);
                    }
                    if let Some(mut l) = link.take() {
                        l.ws.close();
                    }
                    let mut g = GameLog::new(set, n);
                    g.start(&raw);
                    game = Some(g);
                    gave_up = false;
                    backoff = cfg.backoff_min;
                    retry_at = Instant::now();
                }
                In::Data(raw) => {
                    if let Some(g) = game.as_mut() {
                        g.data(&raw);
                    }
                }
                In::End(raw) => {
                    if let Some(g) = game.as_mut() {
                        g.finish(&raw);
                    }
                }
            }
        }
        let Some(g) = game.as_mut() else { continue };
        if OVERFLOW.swap(false, Ordering::Relaxed) && !g.ended {
            log(&format!("set {} game {}: the frame queue was full: the rest of the game is not sent", g.set, g.game));
            g.send_end_game();
        }
        if g.cut {
            g.cut = false;
            log(&format!("set {} game {}: over {} MB: the rest of the game is not sent", g.set, g.game, MAX_LOG_BYTES >> 20));
        }
        if !g.ended && last_input.elapsed() > cfg.idle_end {
            log(&format!("set {} game {}: no frame for {} s: closed for viewers", g.set, g.game, cfg.idle_end.as_secs()));
            g.send_end_game();
        }
        if gave_up {
            if g.ended {
                game = None;
            }
            continue;
        }
        if link.is_none() && Instant::now() >= retry_at {
            match connect(&cfg, g) {
                Ok(l) => {
                    backoff = cfg.backoff_min;
                    link = Some(l);
                }
                Err(Some(status)) if refusal_final(status) => {
                    log(&format!("set {} game {}: the site refused the push (HTTP {status}): not sent", g.set, g.game));
                    gave_up = true;
                    continue;
                }
                Err(_) => {
                    retry_at = Instant::now() + backoff;
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                    continue;
                }
            }
        }
        let Some(l) = link.as_mut() else { continue };
        if let Err(e) = send_some(l, g, 64) {
            log(&format!("set {} game {}: link lost at cursor {}: {e}; reconnecting", g.set, g.game, l.next));
            link = None;
            retry_at = Instant::now() + backoff;
            backoff = (backoff * 2).min(BACKOFF_MAX);
            continue;
        }
        if g.ended && l.next >= g.msgs.len() {
            // written is not received: the site's cursor says what it has (a link that dropped after the last writes
            // lost them); anything short is sent again, a failure reconnects
            match confirm(l) {
                Ok(c) if c >= g.msgs.len() => {}
                Ok(c) => {
                    log(&format!("set {} game {}: the site has {c} of {} messages: sending the rest again", g.set, g.game, g.msgs.len()));
                    l.next = c;
                    continue;
                }
                Err(e) => {
                    log(&format!("set {} game {}: link lost at the end: {e}; reconnecting", g.set, g.game));
                    link = None;
                    retry_at = Instant::now() + backoff;
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                    continue;
                }
            }
            l.ws.close();
            log(&format!("set {} game {}: all {} messages sent", g.set, g.game, g.msgs.len()));
            link = None;
            game = None;
        }
    }
}

/// One connection: the upgrade with the bearer token, `connect_request`, the site's `connect_reply`. `Err(Some(status))`
/// for a refused upgrade, `Err(None)` for anything else (logged).
fn connect(cfg: &Cfg, g: &GameLog) -> Result<Link, Option<u16>> {
    let Some(bearer) = (cfg.bearer)() else {
        log(&format!("set {} game {}: signed out: not sent", g.set, g.game));
        return Err(Some(401));
    };
    if bearer.contains(['\r', '\n']) {
        return Err(Some(401));
    }
    let url = (cfg.url)(g.set, g.game);
    let hdr = format!("Authorization: Bearer {bearer}\r\n");
    let mut ws = match melee_net::slippi_mm::Ws::connect_with(&url, CONNECT_TIMEOUT, cfg.target, &hdr) {
        Ok(w) => w,
        Err(e) => {
            let status = refused_status(&e);
            if status.is_none() {
                log(&format!("set {} game {}: connect failed: {e}", g.set, g.game));
            }
            return Err(status);
        }
    };
    let req = "{\"type\":\"connect_request\",\"cursor\":0,\"version\":1}";
    let reply = ws.send_text(req).and_then(|_| ws.recv_text_within(CONNECT_TIMEOUT));
    let cursor = match reply.as_deref().ok().and_then(melee_net::slippi_mm::Json::parse) {
        Some(j) if j.get("type").and_then(|v| v.str()) == Some("connect_reply") => j.get("cursor").and_then(|v| v.num()).unwrap_or(0.0).max(0.0) as usize,
        _ => {
            log(&format!("set {} game {}: no connect_reply ({:?})", g.set, g.game, reply.err()));
            return Err(None);
        }
    };
    ws.set_timeouts(None, Some(CONNECT_TIMEOUT));
    let next = cursor.min(g.msgs.len());
    log(&format!("set {} game {}: connected, resuming at cursor {next}", g.set, g.game));
    Ok(Link { ws, next, last_send: Instant::now() })
}

/// Up to `max` messages from the link's cursor, or a keepalive when there is nothing to send.
fn send_some(l: &mut Link, g: &GameLog, max: usize) -> Result<(), String> {
    let end = g.msgs.len().min(l.next.saturating_add(max));
    if l.next >= end {
        if l.last_send.elapsed() >= KEEPALIVE {
            l.ws.send_text("{\"type\":\"keepalive\"}")?;
            l.last_send = Instant::now();
        }
        return Ok(());
    }
    while l.next < end {
        l.ws.send_text(&g.msgs[l.next])?;
        l.next += 1;
    }
    l.last_send = Instant::now();
    Ok(())
}

/// The site's cursor now: a `connect_request` on the open link, its `connect_reply`.
fn confirm(l: &mut Link) -> Result<usize, String> {
    l.ws.send_text("{\"type\":\"connect_request\",\"cursor\":0,\"version\":1}")?;
    let r = l.ws.recv_text_within(CONNECT_TIMEOUT)?;
    match melee_net::slippi_mm::Json::parse(&r) {
        Some(j) if j.get("type").and_then(|v| v.str()) == Some("connect_reply") => Ok(j.get("cursor").and_then(|v| v.num()).unwrap_or(0.0).max(0.0) as usize),
        _ => Err("no connect_reply".into()),
    }
}

/// Everything left, best effort (a new game is starting or the thread is ending).
fn flush(l: &mut Link, g: &GameLog) {
    let _ = send_some(l, g, usize::MAX);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    const FIXTURE: &str = include_str!("../tests/fixtures/ladder_live_push.jsonl");

    fn unb64(s: &str) -> Vec<u8> {
        let v = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            _ => 63,
        } as u32;
        let mut out = Vec::new();
        for q in s.as_bytes().chunks(4) {
            let n = q.iter().enumerate().filter(|(_, &c)| c != b'=').fold(0u32, |a, (i, &c)| a | v(c) << (18 - 6 * i));
            let k = q.iter().filter(|&&c| c != b'=').count();
            out.extend_from_slice(&n.to_be_bytes()[1..k]);
        }
        out
    }

    /// The fixture: the input (kind, raw bytes) and the client's messages (connect_request first).
    fn fixture() -> (Vec<(String, Vec<u8>)>, Vec<String>) {
        let mut lines = FIXTURE.lines();
        let head = melee_net::slippi_mm::Json::parse(lines.next().unwrap()).unwrap();
        assert_eq!(head.get("fixture").and_then(|v| v.str()), Some("ladder-live-push"));
        let input = head.get("input").unwrap().arr().iter().map(|i| (i.get("kind").unwrap().str().unwrap().to_string(), unb64(i.get("raw").unwrap().str().unwrap()))).collect();
        (input, lines.map(str::to_string).collect())
    }

    fn log_of(input: &[(String, Vec<u8>)]) -> GameLog {
        let mut g = GameLog::new(5, 1);
        for (k, raw) in input {
            match k.as_str() {
                "start" => g.start(raw),
                "frame" => g.data(raw),
                "end" => g.finish(raw),
                _ => panic!("{k}"),
            }
        }
        g
    }

    /// The shared contract: the messages built from the fixture's input are the fixture's, byte for byte.
    #[test]
    fn messages_match_the_shared_fixture() {
        let (input, msgs) = fixture();
        assert_eq!(msgs[0], "{\"type\":\"connect_request\",\"cursor\":0,\"version\":1}");
        let g = log_of(&input);
        assert!(g.ended);
        assert_eq!(g.msgs, msgs[1..].to_vec());
    }

    #[test]
    fn who_pushes_is_one_side_only() {
        let opp = "BBB#2";
        assert!(pushes("AAA#1", opp) && !pushes(opp, "AAA#1"));
        assert!(pushes("aaa#1", "AAA#2"), "normalised");
        let codes = |a: &str, b: &str| vec![a.to_string(), b.to_string()];
        assert_eq!(decide(4, false, "BBB#2", &codes("AAA#1", "BBB#2"), "mode.direct-1"), Ok(()));
        // the other side of the same set does not
        assert!(decide(4, false, "AAA#1", &codes("AAA#1", "BBB#2"), "mode.direct-1").is_err());
        assert!(decide(0, false, "BBB#2", &codes("AAA#1", "BBB#2"), "").is_err(), "no set");
        assert!(decide(4, true, "BBB#2", &codes("AAA#1", "BBB#2"), "").is_err(), "a bracket set");
        assert!(decide(4, false, "BBB#2", &codes("AAA#1", "BBB#2"), "mode.ranked-x").is_err(), "ranked");
        assert!(decide(4, false, "BBB#2", &codes("AAA#1", "BBB#2"), "mode.unranked-x").is_err(), "unranked");
        assert!(decide(4, false, "BBB#2", &codes("AAA#1", "CCC#3"), "").is_err(), "another opponent");
        assert!(decide(4, false, "BBB#2", &[], "").is_err(), "offline or a replay: no codes");
    }

    #[test]
    fn refusals() {
        assert_eq!(refused_status("upgrade refused: HTTP/1.1 409 Conflict"), Some(409));
        assert_eq!(refused_status("connection refused"), None);
        assert!(refusal_final(409) && refusal_final(401) && refusal_final(404));
        assert!(!refusal_final(429) && !refusal_final(503) && !refusal_final(408));
    }

    #[test]
    fn a_long_game_is_cut_at_the_log_cap() {
        let mut g = GameLog::new(1, 1);
        let (input, _) = fixture();
        g.start(&input[0].1);
        let frame = &input[1].1;
        while !g.ended {
            g.data(frame);
        }
        assert!(g.cut && g.msgs.last().unwrap().contains("end_game"));
        assert!(g.bytes <= MAX_LOG_BYTES + 200);
    }

    // ---------------------------------------------------------------------------------- a loopback mock of the site

    impl Mock {
        /// What the site stored for game `n` (any set).
        fn game(&self, n: i64) -> Vec<String> {
            self.games.iter().find(|(k, _)| k.ends_with(&format!("/games/{n}/live"))).map(|(_, v)| v.clone()).unwrap_or_default()
        }
    }

    #[derive(Default)]
    struct Mock {
        /// every connection's request head
        heads: Vec<String>,
        /// what the site stored per game path, by cursor (the relay's dedup: below `next` ignored)
        games: std::collections::HashMap<String, Vec<String>>,
        /// connections answered with this status instead of the upgrade
        refuse: Option<u16>,
        /// drop the connection after this many stored messages (once)
        drop_after: Option<usize>,
    }

    fn read_frame(s: &mut TcpStream, buf: &mut Vec<u8>) -> Option<(u8, Vec<u8>)> {
        loop {
            if buf.len() >= 2 {
                let op = buf[0] & 0x0F;
                let mut n = (buf[1] & 0x7F) as usize;
                let mut at = 2;
                if n == 126 {
                    if buf.len() < 4 {
                        n = usize::MAX;
                    } else {
                        n = u16::from_be_bytes([buf[2], buf[3]]) as usize;
                        at = 4;
                    }
                } else if n == 127 {
                    if buf.len() < 10 {
                        n = usize::MAX;
                    } else {
                        n = u64::from_be_bytes(buf[2..10].try_into().unwrap()) as usize;
                        at = 10;
                    }
                }
                if n != usize::MAX && buf.len() >= at + 4 + n {
                    let m = [buf[at], buf[at + 1], buf[at + 2], buf[at + 3]];
                    let d: Vec<u8> = buf[at + 4..at + 4 + n].iter().enumerate().map(|(i, b)| b ^ m[i % 4]).collect();
                    buf.drain(..at + 4 + n);
                    return Some((op, d));
                }
            }
            let mut t = [0u8; 65536];
            match s.read(&mut t) {
                Ok(0) | Err(_) => return None,
                Ok(k) => buf.extend_from_slice(&t[..k]),
            }
        }
    }

    fn text_frame(t: &str) -> Vec<u8> {
        let mut f = vec![0x81];
        let n = t.len();
        if n < 126 {
            f.push(n as u8);
        } else {
            f.push(126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        }
        f.extend_from_slice(t.as_bytes());
        f
    }

    fn cursor_of(t: &str) -> Option<usize> {
        melee_net::slippi_mm::Json::parse(t)?.get("cursor")?.num().map(|c| c as usize)
    }

    fn mock() -> (u16, Arc<Mutex<Mock>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let m = Arc::new(Mutex::new(Mock::default()));
        let m2 = m.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                let m = m2.clone();
                std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    let mut t = [0u8; 4096];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut t) {
                            Ok(0) | Err(_) => return,
                            Ok(k) => buf.extend_from_slice(&t[..k]),
                        }
                    }
                    let p = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
                    let head = String::from_utf8_lossy(&buf[..p]).to_string();
                    buf.drain(..p + 4);
                    let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                    let refuse = {
                        let mut g = m.lock().unwrap();
                        g.heads.push(head);
                        g.refuse
                    };
                    if let Some(st) = refuse {
                        let _ = s.write_all(format!("HTTP/1.1 {st} Refused\r\nContent-Length: 0\r\n\r\n").as_bytes());
                        return;
                    }
                    s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: x\r\n\r\n").unwrap();
                    while let Some((op, d)) = read_frame(&mut s, &mut buf) {
                        if op == 8 {
                            return;
                        }
                        let t = String::from_utf8(d).unwrap();
                        let mut g = m.lock().unwrap();
                        let drop_after = g.drop_after;
                        let stored = g.games.entry(path.clone()).or_default();
                        if t.contains("\"connect_request\"") {
                            let r = format!("{{\"type\":\"connect_reply\",\"cursor\":{}}}", stored.len());
                            let _ = s.write_all(&text_frame(&r));
                            continue;
                        }
                        let Some(c) = cursor_of(&t) else { continue }; // keepalive
                        if c == stored.len() {
                            stored.push(t);
                        } else {
                            assert!(c < stored.len(), "the client skipped ahead: {c} > {}", stored.len());
                        }
                        if drop_after.is_some_and(|n| stored.len() >= n) {
                            g.drop_after = None;
                            let _ = s.shutdown(std::net::Shutdown::Both);
                            return;
                        }
                    }
                });
            }
        });
        (port, m)
    }

    fn cfg(port: u16, bearer: Option<&'static str>) -> Cfg {
        Cfg {
            url: Box::new(move |set, game| format!("ws://127.0.0.1:{port}/ladder/api/sets/{set}/games/{game}/live")),
            target: melee_net::slippi_mm::Target::Loopback,
            bearer: Box::new(move || bearer.map(str::to_string)),
            backoff_min: Duration::from_millis(20),
            idle_end: Duration::from_secs(60),
        }
    }

    fn feed(tx: &SyncSender<In>, input: &[(String, Vec<u8>)], set: i64, game: i64) {
        for (k, raw) in input {
            let m = match k.as_str() {
                "start" => In::Start { set, game, raw: raw.clone() },
                "frame" => In::Data(raw.clone()),
                _ => In::End(raw.clone()),
            };
            tx.send(m).unwrap();
        }
    }

    fn wait(m: &Arc<Mutex<Mock>>, f: impl Fn(&Mock) -> bool) -> bool {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(10) {
            if f(&m.lock().unwrap()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// A whole game reaches the mock site as the fixture's messages, on the set's game URL, with the bearer token.
    #[test]
    fn a_game_reaches_the_site_as_the_fixture() {
        let (port, m) = mock();
        let (input, msgs) = fixture();
        let (tx, rx) = sync_channel(QUEUE);
        let h = std::thread::spawn(move || run(rx, cfg(port, Some("tok-1"))));
        feed(&tx, &input, 12, 3);
        assert!(wait(&m, |g| g.game(3).len() == msgs.len() - 1));
        let g = m.lock().unwrap();
        assert_eq!(g.game(3), msgs[1..].to_vec());
        assert!(g.heads[0].starts_with("GET /ladder/api/sets/12/games/3/live HTTP/1.1"));
        assert!(g.heads[0].contains("\r\nAuthorization: Bearer tok-1"));
        drop(g);
        drop(tx);
        h.join().unwrap();
    }

    /// The link drops mid-game: the sender reconnects and resumes from the cursor the site reports, nothing lost or
    /// stored twice.
    #[test]
    fn a_dropped_link_resumes_from_the_sites_cursor() {
        let (port, m) = mock();
        m.lock().unwrap().drop_after = Some(4);
        let (input, msgs) = fixture();
        let (tx, rx) = sync_channel(QUEUE);
        let h = std::thread::spawn(move || run(rx, cfg(port, Some("tok"))));
        feed(&tx, &input, 1, 1);
        assert!(wait(&m, |g| g.game(1).len() == msgs.len() - 1));
        let g = m.lock().unwrap();
        assert_eq!(g.game(1), msgs[1..].to_vec());
        assert!(g.heads.len() >= 2, "a second connection");
        drop(g);
        drop(tx);
        h.join().unwrap();
    }

    /// A refusal that will not change ends the game's push (no retry storm); the next game connects again.
    #[test]
    fn a_final_refusal_ends_the_games_push() {
        let (port, m) = mock();
        m.lock().unwrap().refuse = Some(409);
        let (input, msgs) = fixture();
        let (tx, rx) = sync_channel(QUEUE);
        let h = std::thread::spawn(move || run(rx, cfg(port, Some("tok"))));
        feed(&tx, &input, 1, 1);
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(m.lock().unwrap().heads.len(), 1, "no retries after a 409");
        m.lock().unwrap().refuse = None;
        feed(&tx, &input, 1, 2);
        assert!(wait(&m, |g| g.game(2).len() == msgs.len() - 1));
        assert!(m.lock().unwrap().game(1).is_empty());
        drop(tx);
        h.join().unwrap();
    }

    /// A busy site (503) is retried with backoff until it takes the game.
    #[test]
    fn a_busy_site_is_retried() {
        let (port, m) = mock();
        m.lock().unwrap().refuse = Some(503);
        let (input, msgs) = fixture();
        let (tx, rx) = sync_channel(QUEUE);
        let h = std::thread::spawn(move || run(rx, cfg(port, Some("tok"))));
        feed(&tx, &input, 1, 1);
        assert!(wait(&m, |g| g.heads.len() >= 3));
        m.lock().unwrap().refuse = None;
        assert!(wait(&m, |g| g.game(1).len() == msgs.len() - 1));
        drop(tx);
        h.join().unwrap();
    }

    /// Signed out: nothing is sent.
    #[test]
    fn signed_out_sends_nothing() {
        let (port, m) = mock();
        let (input, _) = fixture();
        let (tx, rx) = sync_channel(QUEUE);
        let h = std::thread::spawn(move || run(rx, cfg(port, None)));
        feed(&tx, &input, 1, 1);
        std::thread::sleep(Duration::from_millis(300));
        assert!(m.lock().unwrap().heads.is_empty());
        drop(tx);
        h.join().unwrap();
    }

    /// The game thread's side never waits: a full queue ends this game's push and the next offer returns at once.
    #[test]
    fn a_full_queue_never_blocks() {
        let (tx, _rx) = sync_channel::<In>(2);
        let t = Instant::now();
        let mut full = 0;
        for _ in 0..1000 {
            if let Err(TrySendError::Full(_)) = tx.try_send(In::Data(vec![0x3A; 64])) {
                full += 1;
            }
        }
        assert_eq!(full, 998);
        assert!(t.elapsed() < Duration::from_millis(50));
    }

    /// A game left without its end is closed for viewers when the next one starts.
    #[test]
    fn a_game_without_its_end_is_closed_by_the_next() {
        let (port, m) = mock();
        let (input, msgs) = fixture();
        let (tx, rx) = sync_channel(QUEUE);
        let h = std::thread::spawn(move || run(rx, cfg(port, Some("tok"))));
        let n = input.len();
        feed(&tx, &input[..n - 1], 1, 1); // no Game End
        assert!(wait(&m, |g| g.game(1).len() == msgs.len() - 3));
        feed(&tx, &input, 1, 2);
        assert!(wait(&m, |g| g.game(2).len() == msgs.len() - 1));
        drop(tx);
        h.join().unwrap();
        let g = m.lock().unwrap();
        // game 1's stream ends with end_game right after its last frame
        let g1 = g.game(1);
        assert_eq!(g1.len(), msgs.len() - 2);
        assert!(g1[msgs.len() - 3].contains("\"end_game\""), "{}", g1[msgs.len() - 3]);
    }
}
