//! `spectate?code=` through our own ladder relay (docs/rust-port/notes/melee-links.md, "spectate?code="): the
//! connect code is looked up on the ladder site (`GET /ladder/api/spectate/<TAG-123>`), and when the player is in a
//! set anyone may watch live, the relay's viewer WebSocket (`/v1/live/<event>/<set>`, the bracket server's live relay)
//! is read into a growing `.slp` and played with `--replay` live mode, the same path as the other live viewer
//! (`melee slp-spectate`, slippi_spectate.rs: `melee_net::slippi_spectate::Watcher` turns the relay's `start_game` /
//! `game_event` / `end_game` messages, the ones `--relay-url` sends, back into the `.slp` event stream). A 404, an
//! error, or a URL this file refuses: the caller falls back to the Slippi Launcher's Spectate folder (links.rs).
//!
//! Host rule. The relay URL in the answer is untrusted. It must be on the configured ladder base (ladder_api::Base:
//! `https://melee.rs`, or the tests' loopback mock): the same host and port, scheme `wss` / `https` (plain `ws` /
//! `http` only for the loopback base), no user info, and exactly `/v1/live/<event>/<set>` with decimal ids. Only the two
//! ids are kept: the URL the game connects to is rebuilt from the base ([`watch_url`]), so no host ever comes from the
//! answer. The lookup follows no redirect (ladder_api: status 200 only) and neither does the WebSocket upgrade (101
//! only). Only the two ids cross into the relaunched player's command line (`--ladder-relay <event>/<set>`).
//!
//! Lifetimes: the lookup job waits for the first frames at most [`crate::links::SPECTATE_WAIT`] and stops when its
//! screen is closed; the player's writer thread ([`follow_in_background`]) stops at the game's end, after
//! [`IDLE`] without a message, or after [`MAX_GAME`].
use crate::ladder_api::{self, Base};
use melee_net::slippi_mm::{Ws, READ_TIMED_OUT};
use melee_net::slippi_spectate::{Seen, Watcher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn log(m: &str) {
    eprintln!("links: relay: {m}");
}

/// Connect timeout of the relay WebSocket.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// A relay that sends nothing (not even the next game) for this long is given up.
pub const IDLE: Duration = Duration::from_secs(30);
/// The longest one game is followed.
pub const MAX_GAME: Duration = Duration::from_secs(3600);
/// The most event bytes one game may hold (a long game is a few MB).
const MAX_RAW: usize = 64 << 20;
/// Digits of an event or set id at most.
const MAX_ID_DIGITS: usize = 15;
/// The relaunched player's flag: `--ladder-relay <event>/<set>`.
pub const FLAG: &str = "--ladder-relay";

/// `GET` path of the lookup: `/ladder/api/spectate/TAG-123` (the code's link form: letters, digits, one `-`).
pub fn spectate_path(c: &melee_links::ConnectCode) -> String {
    format!("/ladder/api/spectate/{}", c.link_form())
}

/// A set on the relay: the two ids of its viewer URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveSet {
    /// Negative for the site's demo replays (`live_stats::DEMO_EVENT`, -1).
    pub event: i64,
    pub set: u64,
}

impl LiveSet {
    /// `<event>/<set>` (the [`FLAG`] value).
    pub fn arg(&self) -> String {
        format!("{}/{}", self.event, self.set)
    }
    /// Parse a [`LiveSet::arg`].
    pub fn parse_arg(s: &str) -> Option<LiveSet> {
        let (e, s) = s.split_once('/')?;
        Some(LiveSet { event: event_id(e)?, set: id(s)? })
    }
}

/// An event id: [`id`] with an optional leading `-` (the demo event is -1).
fn event_id(s: &str) -> Option<i64> {
    let (neg, d) = match s.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, s),
    };
    let n = i64::try_from(id(d)?).ok()?;
    Some(if neg { -n } else { n })
}

fn id(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > MAX_ID_DIGITS || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// The host rule (module doc): `url` from the answer, checked against `base`; the set's ids when it passes.
pub fn check_url(base: &Base, url: &str) -> Result<LiveSet, String> {
    let rest = if base.secure {
        url.strip_prefix("wss://").or_else(|| url.strip_prefix("https://"))
    } else {
        url.strip_prefix("ws://").or_else(|| url.strip_prefix("http://"))
    };
    let rest = rest.ok_or_else(|| format!("the relay URL is not {}", if base.secure { "wss:// or https://" } else { "ws:// or http:// (the loopback base)" }))?;
    let (auth, path) = rest.split_once('/').ok_or("the relay URL has no path")?;
    if auth.contains('@') {
        return Err("the relay URL carries user info".into());
    }
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) => (h, id(p).and_then(|p| u16::try_from(p).ok()).ok_or("the relay URL's port is not a number")?),
        None => (auth, if base.secure { 443 } else { 80 }),
    };
    if !host.eq_ignore_ascii_case(&base.host) || port != base.port {
        return Err(format!("the relay URL is not on the ladder's host ({})", base.host));
    }
    match path.split('/').collect::<Vec<_>>().as_slice() {
        ["v1", "live", e, s] => match (event_id(e), id(s)) {
            (Some(event), Some(set)) => Ok(LiveSet { event, set }),
            _ => Err("the relay URL's set ids are not numbers".into()),
        },
        _ => Err("the relay URL is not a /v1/live/<event>/<set> viewer URL".into()),
    }
}

/// The viewer URL of `live`, built from `base` alone. The whole game is asked for: without its start it cannot be played
/// (the site otherwise sends the last ten seconds, for its web page).
pub fn watch_url(base: &Base, live: LiveSet) -> String {
    let path = format!("/v1/live/{}/{}?from=start", live.event, live.set);
    match (base.secure, base.port) {
        (true, 443) => format!("wss://{}{path}", base.host),
        (true, p) => format!("wss://{}:{p}{path}", base.host),
        (false, p) => format!("ws://{}:{p}{path}", base.host),
    }
}

/// Open the relay's viewer WebSocket for `live` on `base` (`wss` needs a `real-net` build; the loopback base is
/// reached on 127.0.0.1 only). The upgrade must answer 101: a redirect is an error.
pub fn connect(base: &Base, live: LiveSet) -> Result<Ws, String> {
    let target = if base.secure { melee_net::slippi_mm::Target::Real } else { melee_net::slippi_mm::Target::Loopback };
    let ws = Ws::connect_with(&watch_url(base, live), CONNECT_TIMEOUT, target, "").map_err(|e| format!("relay: {e}"))?;
    ws.set_timeouts(Some(Duration::from_millis(250)), Some(Duration::from_secs(5)));
    Ok(ws)
}

/// How far [`follow`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Until {
    /// A game has started and its first frames are in the file (the lookup job: then the player is relaunched).
    FirstFrames,
    /// The game's end (the player's writer).
    End,
}

/// Read relay messages (`next`: the next text message, `Err(READ_TIMED_OUT)` when none came in time) into `out`, as
/// `melee slp-spectate` writes a feed: the game in progress with raw length 0, whole events only, replaced atomically
/// (a `.part` then a rename) at most every 100 ms; the finished file at `end_game`. Nothing is written while the
/// stream holds fewer than `min_raw` event bytes (a file already there stays until this stream has caught up with it).
/// Returns the event bytes in the file.
pub fn follow(mut next: impl FnMut() -> Result<String, String>, out: &Path, until: Until, min_raw: usize, stop: &AtomicBool, within: Duration, idle: Duration) -> Result<usize, String> {
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let t0 = Instant::now();
    let mut w = Watcher::default();
    let mut last_msg = Instant::now();
    let mut last_write = Instant::now() - Duration::from_secs(1);
    let mut dirty = false;
    let mut groups = 0u32;
    let write = |w: &Watcher, done: bool| -> Result<(), String> {
        let tmp = out.with_extension("slp.part");
        std::fs::write(&tmp, w.slp(done)).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, out).map_err(|e| format!("{}: {e}", out.display()))
    };
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        if t0.elapsed() > within {
            return Err(format!("no live game within {} s", within.as_secs()));
        }
        if last_msg.elapsed() > idle {
            return Err(format!("the relay sent nothing for {} s", idle.as_secs()));
        }
        let m = match next() {
            Ok(m) => m,
            Err(e) if e == READ_TIMED_OUT => continue,
            Err(e) => return Err(format!("relay: {e}")),
        };
        last_msg = Instant::now();
        match w.message(m.as_bytes()) {
            Seen::GameStart => {
                groups = 0;
                log("a game starts");
            }
            Seen::Events(_) if w.in_game => {
                groups += 1;
                dirty = true;
                if w.raw.len() > MAX_RAW {
                    return Err(format!("the game is over {} MB", MAX_RAW >> 20));
                }
            }
            // the end (a game too short to catch in progress is played finished)
            Seen::GameEnd { .. } if (until == Until::End && w.raw.len() >= min_raw.max(1)) || (until == Until::FirstFrames && groups >= 2) => {
                write(&w, true)?;
                log(&format!("the game ended: {} bytes of events", w.raw.len()));
                return Ok(w.raw.len());
            }
            _ => {}
        }
        // the Event Payloads and Game Start group, then at least one frame's
        let first = until == Until::FirstFrames && groups >= 2;
        if dirty && w.in_game && w.raw.len() >= min_raw && (first || last_write.elapsed() >= Duration::from_millis(100)) {
            write(&w, false)?;
            last_write = Instant::now();
            dirty = false;
            if first {
                return Ok(w.raw.len());
            }
        }
    }
}

/// What the lookup job found.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Live on the relay: the first frames are in `path`; relaunch into it with `--ladder-relay <live>`.
    Live { path: PathBuf, live: LiveSet },
    /// Not on the relay (404), an error, or a refused URL: fall back to the Spectate folder.
    Fallback(String),
}

/// The lookup job (a background thread of the link): ask the ladder for `code`'s live set, check the relay URL,
/// connect, and read until the game's first frames are in `<dir>/relay-<event>-<set>.slp`.
pub fn job(code: &melee_links::ConnectCode, base: &Base, dir: &Path, stop: &AtomicBool, within: Duration) -> Outcome {
    let j = match ladder_api::get_at(base, &spectate_path(code)) {
        Ok(j) => j,
        Err(e) => return Outcome::Fallback(format!("lookup: {e}")),
    };
    let Some(url) = j.get("watch_url").and_then(|v| v.str()) else {
        return Outcome::Fallback("lookup: the answer has no watch_url".into());
    };
    let live = match check_url(base, url) {
        Ok(l) => l,
        Err(e) => return Outcome::Fallback(format!("relay URL refused: {e}")),
    };
    log(&format!("live set {} on {}", live.arg(), base.host));
    let path = dir.join(format!("relay-{}-{}.slp", live.event, live.set));
    let mut ws = match connect(base, live) {
        Ok(ws) => ws,
        Err(e) => return Outcome::Fallback(e),
    };
    let r = follow(|| ws.recv_text(), &path, Until::FirstFrames, 0, stop, within, within);
    ws.close();
    match r {
        Ok(n) => {
            log(&format!("first frames in ({n} bytes of events); playing"));
            Outcome::Live { path, live }
        }
        Err(e) => Outcome::Fallback(e),
    }
}

/// The relaunch arguments of an [`Outcome::Live`].
pub fn replay_extra(path: &Path, live: LiveSet) -> Vec<String> {
    vec!["--replay".into(), path.display().to_string(), FLAG.into(), live.arg()]
}

/// The event bytes in a `.slp` written by [`follow`] (0 when unreadable).
fn raw_len(path: &Path) -> usize {
    let n = std::fs::metadata(path).map_or(0, |m| m.len() as usize);
    // `{U\x03raw[$U#l` + 4 length bytes before the events, `}` after (in progress)
    n.saturating_sub(16)
}

/// In the relaunched player (`play --replay FILE.slp --ladder-relay E/S`): keep `path` growing from the relay while it
/// plays (slp_play live mode reads it again as it grows). A few reconnects on a dropped link; ends with the game.
pub fn follow_in_background(arg: &str, path: &str) {
    let Some(live) = LiveSet::parse_arg(arg) else {
        log(&format!("{FLAG}: not <event>/<set>"));
        return;
    };
    let path = PathBuf::from(path);
    let spawned = std::thread::Builder::new().name("ladder-relay".into()).spawn(move || {
        let base = ladder_api::base();
        let stop = AtomicBool::new(false);
        let t0 = Instant::now();
        for attempt in 0..4u32 {
            if t0.elapsed() > MAX_GAME {
                break;
            }
            match connect(&base, live).and_then(|mut ws| follow(|| ws.recv_text(), &path, Until::End, raw_len(&path), &stop, MAX_GAME, IDLE)) {
                Ok(_) => return,
                Err(e) => log(&format!("following set {}: {e} (attempt {})", live.arg(), attempt + 1)),
            }
            std::thread::sleep(Duration::from_secs(1 << attempt));
        }
        log("gave up following the relay; the replay plays to where the file ends");
    });
    if let Err(e) = spawned {
        log(&format!("cannot start the relay reader: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_net::yougame_relay::b64;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    fn code() -> melee_links::ConnectCode {
        melee_links::ConnectCode::parse("MAPL-1").unwrap()
    }

    #[test]
    fn host_rule() {
        let real = Base::real();
        let ok = |b: &Base, u: &str| check_url(b, u);
        assert_eq!(ok(&real, "wss://melee.rs/v1/live/7/0"), Ok(LiveSet { event: 7, set: 0 }));
        assert_eq!(ok(&real, "https://MELEE.RS:443/v1/live/7/3"), Ok(LiveSet { event: 7, set: 3 }));
        for bad in [
            "ws://melee.rs/v1/live/7/0",               // not TLS
            "http://melee.rs/v1/live/7/0",             // not TLS
            "wss://relay.example.com/v1/live/7/0",     // another host
            "wss://melee.rs.example.com/v1/live/7/0",  // a suffix is another host
            "wss://example.com/melee.rs/v1/live/7/0",  // the base's name in the path
            "wss://melee.rs@example.com/v1/live/7/0",  // user info
            "wss://user@melee.rs/v1/live/7/0",         // user info
            "wss://melee.rs:8443/v1/live/7/0",         // another port
            "wss://melee.rs:+443/v1/live/7/0",         // not a plain port
            "wss://melee.rs./v1/live/7/0",             // the trailing-dot name is not the base's
            "wss://127.0.0.1/v1/live/7/0",             // an address
            "wss://[::1]/v1/live/7/0",
            "wss://melee.rs/v1/live/7/0?x=1",          // a query
            "wss://melee.rs/v1/live/7/0#f",            // a fragment
            "wss://melee.rs/v1/live/7",                // not a viewer URL
            "wss://melee.rs/v1/live/7/0/x",
            "wss://melee.rs/v1/sets/7/0/games/1/live", // the ingest, not the viewer
            "wss://melee.rs/v1/live/--7/0",
            "wss://melee.rs/v1/live/1234567890123456/0",
            "wss://melee.rs",
            "ftp://melee.rs/v1/live/7/0",
            "//melee.rs/v1/live/7/0",
            "",
        ] {
            assert!(ok(&real, bad).is_err(), "{bad} passed");
        }
        // the loopback base: plain ws / http, its own port only
        let lb = Base::loopback(4100);
        assert_eq!(ok(&lb, "ws://127.0.0.1:4100/v1/live/1/2"), Ok(LiveSet { event: 1, set: 2 }));
        for bad in ["ws://127.0.0.1:4101/v1/live/1/2", "wss://127.0.0.1:4100/v1/live/1/2", "ws://localhost:4100/v1/live/1/2", "ws://relay.example.com:4100/v1/live/1/2"] {
            assert!(ok(&lb, bad).is_err(), "{bad} passed");
        }
        // what is connected to is rebuilt from the base
        assert_eq!(watch_url(&real, LiveSet { event: 7, set: 0 }), "wss://melee.rs/v1/live/7/0?from=start");
        assert_eq!(watch_url(&lb, LiveSet { event: 1, set: 2 }), "ws://127.0.0.1:4100/v1/live/1/2?from=start");
        assert_eq!(LiveSet::parse_arg("7/0"), Some(LiveSet { event: 7, set: 0 }));
        assert_eq!(LiveSet::parse_arg("7/x"), None);
        assert_eq!(spectate_path(&code()), "/ladder/api/spectate/MAPL-1");
    }

    /// A server frame (unmasked) carrying `t`.
    fn frame(t: &str) -> Vec<u8> {
        let n = t.len();
        let mut f = vec![0x81];
        if n < 126 {
            f.push(n as u8);
        } else {
            f.push(126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        }
        f.extend_from_slice(t.as_bytes());
        f
    }

    fn ev(cmd: u8, n: usize) -> Vec<u8> {
        let mut v = vec![0u8; n];
        v[0] = cmd;
        v
    }

    /// The relay messages of one short game, as the site's viewer socket sends them.
    fn game() -> (Vec<String>, Vec<u8>) {
        let head = [ev(0x35, 7), ev(0x36, 40)].concat();
        let fr = [ev(0x3A, 13), ev(0x37, 30), ev(0x38, 30), ev(0x3C, 9)].concat();
        let groups = [head, fr.clone(), fr.clone(), fr, ev(0x39, 7)];
        let mut m = vec![r#"{"type":"start_game","cursor":0,"next_cursor":1,"game_no":1}"#.to_string()];
        for (i, g) in groups.iter().enumerate() {
            m.push(format!(r#"{{"type":"game_event","cursor":{},"next_cursor":{},"payload":"{}","game_no":1}}"#, i + 1, i + 2, b64(g)));
        }
        m.push(format!(r#"{{"type":"end_game","cursor":{},"next_cursor":{},"game_no":1}}"#, groups.len() + 1, groups.len() + 2));
        (m, groups.concat())
    }

    /// One loopback server playing both halves of the ladder base: the lookup (`GET /ladder/api/spectate/...`,
    /// answered with `answer(port)`) and the relay's viewer socket (`upgrade`, then `msgs`, `gap` apart). Records each
    /// request line and counts the connections of each kind; serves `conns` connections, then stops.
    struct Mock {
        port: u16,
        lookups: Arc<AtomicUsize>,
        relays: Arc<AtomicUsize>,
        paths: Arc<std::sync::Mutex<Vec<String>>>,
    }

    fn mock(answer: impl FnOnce(u16) -> Vec<u8>, upgrade: &'static [u8], msgs: Vec<String>, gap: Duration, conns: usize) -> Mock {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let answer = answer(port);
        let (lookups, relays, paths) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(std::sync::Mutex::new(Vec::new())));
        let (lk, rl, ps) = (lookups.clone(), relays.clone(), paths.clone());
        std::thread::spawn(move || {
            for _ in 0..conns {
                let Ok((mut s, _)) = l.accept() else { return };
                s.set_read_timeout(Some(Duration::from_secs(5))).ok();
                let mut req = Vec::new();
                let mut b = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b) {
                        Ok(n) if n > 0 => req.extend_from_slice(&b[..n]),
                        _ => break,
                    }
                }
                let req = String::from_utf8_lossy(&req).into_owned();
                ps.lock().unwrap().push(req.lines().next().unwrap_or("").to_string());
                if req.to_ascii_lowercase().contains("upgrade: websocket") {
                    rl.fetch_add(1, Ordering::SeqCst);
                    let _ = s.write_all(upgrade);
                    for m in &msgs {
                        std::thread::sleep(gap);
                        if s.write_all(&frame(m)).is_err() {
                            break;
                        }
                    }
                    // held open, as a live relay is between games (longer when it sends nothing)
                    std::thread::sleep(Duration::from_millis(if msgs.is_empty() { 2000 } else { 200 }));
                } else {
                    lk.fetch_add(1, Ordering::SeqCst);
                    let _ = s.write_all(&answer);
                }
            }
        });
        Mock { port, lookups, relays, paths }
    }

    fn ok(body: &str) -> Vec<u8> {
        format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    fn found(port: u16) -> Vec<u8> {
        ok(&format!(r#"{{"event_id":7,"set_id":0,"watch_url":"ws://127.0.0.1:{port}/v1/live/7/0"}}"#))
    }

    const UPGRADE: &[u8] = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n";

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("melee-ladder-relay-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn found_connects_to_the_relay_and_gets_frames() {
        let (msgs, raw) = game();
        let m = mock(found, UPGRADE, msgs, Duration::from_millis(5), 3);
        let base = Base::loopback(m.port);
        let dir = tmp("found");
        let stop = AtomicBool::new(false);
        let out = job(&code(), &base, &dir, &stop, Duration::from_secs(10));
        let path = dir.join("relay-7-0.slp");
        assert_eq!(out, Outcome::Live { path: path.clone(), live: LiveSet { event: 7, set: 0 } });
        assert_eq!(replay_extra(&path, LiveSet { event: 7, set: 0 })[2..], ["--ladder-relay".to_string(), "7/0".to_string()]);
        assert_eq!((m.lookups.load(Ordering::SeqCst), m.relays.load(Ordering::SeqCst)), (1, 1));
        let paths = m.paths.lock().unwrap().clone();
        assert!(paths[0].starts_with("GET /ladder/api/spectate/MAPL-1 "), "{paths:?}");
        assert!(paths[1].starts_with("GET /v1/live/7/0?from=start "), "{paths:?}");
        // the first frames are in the file, still in progress (raw length 0), whole groups only
        let f = std::fs::read(&path).unwrap();
        assert!(crate::slp_play::in_progress(&f));
        let n = raw_len(&path);
        assert!(n >= 47 + 82 && raw[..n] == f[15..15 + n], "{n}");
        // the player's writer (a second connection) follows it to the game's end
        let mut ws = connect(&base, LiveSet { event: 7, set: 0 }).unwrap();
        let got = follow(|| ws.recv_text(), &path, Until::End, raw_len(&path), &stop, Duration::from_secs(10), Duration::from_secs(5)).unwrap();
        assert_eq!(got, raw.len());
        let f = std::fs::read(&path).unwrap();
        assert!(!crate::slp_play::in_progress(&f));
        assert_eq!(&f[15..15 + raw.len()], &raw[..]);
        assert_eq!(m.relays.load(Ordering::SeqCst), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn not_found_falls_back_without_a_relay_connection() {
        let m = mock(|_| b"HTTP/1.0 404 Not Found\r\nContent-Type: application/json\r\n\r\n{\"error\":\"no such route\"}".to_vec(), UPGRADE, game().0, Duration::ZERO, 2);
        let dir = tmp("404");
        let out = job(&code(), &Base::loopback(m.port), &dir, &AtomicBool::new(false), Duration::from_secs(5));
        assert!(matches!(&out, Outcome::Fallback(e) if e.contains("Not found")), "{out:?}");
        assert_eq!((m.lookups.load(Ordering::SeqCst), m.relays.load(Ordering::SeqCst)), (1, 0));
        assert!(!dir.exists());
        // an error (not JSON, a redirect) falls back too
        for bad in [ok("<html>"), b"HTTP/1.0 302 Found\r\nLocation: ws://127.0.0.1:1/v1/live/7/0\r\n\r\n".to_vec()] {
            let m = mock(move |_| bad, UPGRADE, Vec::new(), Duration::ZERO, 1);
            let out = job(&code(), &Base::loopback(m.port), &dir, &AtomicBool::new(false), Duration::from_secs(5));
            assert!(matches!(out, Outcome::Fallback(_)), "{out:?}");
            assert_eq!(m.relays.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn a_foreign_host_in_the_answer_is_refused() {
        let dir = tmp("foreign");
        for url in [
            "ws://relay.example.com/v1/live/7/0".to_string(),
            "wss://relay.example.com/v1/live/7/0".to_string(),
            "ws://127.0.0.2:PORT/v1/live/7/0".to_string(),
            "ws://127.0.0.1:1/v1/live/7/0".to_string(),
            "ws://user@127.0.0.1:PORT/v1/live/7/0".to_string(),
        ] {
            let m = mock(move |port| ok(&format!(r#"{{"event_id":7,"set_id":0,"watch_url":"{}"}}"#, url.replace("PORT", &port.to_string()))), UPGRADE, game().0, Duration::ZERO, 2);
            let out = job(&code(), &Base::loopback(m.port), &dir, &AtomicBool::new(false), Duration::from_secs(5));
            assert!(matches!(&out, Outcome::Fallback(e) if e.starts_with("relay URL refused")), "{out:?}");
            assert_eq!(m.relays.load(Ordering::SeqCst), 0, "nothing was connected to");
        }
        assert!(!dir.exists());
    }

    #[test]
    fn the_upgrade_is_not_redirected() {
        let m = mock(found, b"HTTP/1.1 302 Found\r\nLocation: ws://relay.example.com/v1/live/7/0\r\n\r\n", Vec::new(), Duration::ZERO, 2);
        let out = job(&code(), &Base::loopback(m.port), &tmp("redirect"), &AtomicBool::new(false), Duration::from_secs(5));
        assert!(matches!(&out, Outcome::Fallback(e) if e.contains("302")), "{out:?}");
        assert_eq!(m.relays.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_closed_screen_stops_the_wait() {
        // a live set between games: the relay sends nothing; the stop flag ends the job at once
        let m = mock(found, UPGRADE, Vec::new(), Duration::ZERO, 2);
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            st.store(true, Ordering::Relaxed);
        });
        let t0 = Instant::now();
        let out = job(&code(), &Base::loopback(m.port), &tmp("stop"), &stop, Duration::from_secs(30));
        t.join().unwrap();
        assert_eq!(out, Outcome::Fallback("stopped".into()));
        assert!(t0.elapsed() < Duration::from_secs(5));
    }
}
