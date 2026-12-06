//! The headless broadcast viewer against a fake Slippi broadcast WebSocket server on loopback: it speaks the
//! spectate protocol (list-broadcasts / watch-broadcast / events with cursors), replays a synthetic recording to two
//! broadcasts at once, sends fragmented and oversized (> 1 MiB) messages and a ping, and drops the connection
//! mid-game. The viewer must reconnect, resume both broadcasts at their cursors, and write .slp files whose event
//! stream is byte-identical to the source, with slippi-js's header and metadata.
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use melee_net::slippi_mm::Json;
use melee_net::slippi_viewer::{run, Config, Notice};
use melee_net::yougame_relay::b64;

const TOKEN: &str = "test-token-not-real";
const FRAMES: i32 = 3000;

fn ev(cmd: u8, size: usize) -> Vec<u8> {
    let mut v = vec![0u8; size + 1];
    v[0] = cmd;
    v
}

fn put_frame(v: &mut [u8], f: i32) {
    v[1..5].copy_from_slice(&f.to_be_bytes());
}

/// The synthetic recording, as Dolphin groups it: Message Sizes + Game Start, one group per frame, Game End.
fn recording() -> Vec<Vec<u8>> {
    let sizes: &[(u8, u16)] = &[(0x36, 0x2F8), (0x37, 0x40), (0x38, 0x50), (0x39, 2), (0x3A, 0x0C), (0x3C, 8)];
    let mut ms = vec![0x35, (1 + 3 * sizes.len()) as u8];
    for (c, n) in sizes {
        ms.push(*c);
        ms.extend_from_slice(&n.to_be_bytes());
    }
    let mut gs = ev(0x36, 0x2F8);
    for (i, ty) in [0u8, 0, 3, 3].iter().enumerate() {
        gs[0x66 + 0x24 * i] = *ty;
    }
    gs[0x1A5..0x1A8].copy_from_slice(b"Fox");
    gs[0x221..0x226].copy_from_slice(&[b'A', b'B', 0x81, 0x94, b'1']);
    // fullwidth MAX, as a Japanese keyboard name is stored
    gs[0x1A5 + 0x1F..0x1A5 + 0x1F + 6].copy_from_slice(&[0x82, 0x6C, 0x82, 0x60, 0x82, 0x77]);
    gs[0x221 + 0xA..0x221 + 0xA + 5].copy_from_slice(&[b'C', b'D', 0x81, 0x94, b'2']);
    let mut groups = vec![[ms, gs].concat()];
    for k in 0..FRAMES {
        let f = -123 + k;
        let mut g = Vec::new();
        let mut fs = ev(0x3A, 0x0C);
        put_frame(&mut fs, f);
        g.extend(fs);
        for (p, ch) in [(0u8, 1u8), (1, 19)] {
            let mut pre = ev(0x37, 0x40);
            put_frame(&mut pre, f);
            pre[5] = p;
            pre[20] = (k % 251) as u8;
            let mut post = ev(0x38, 0x50);
            put_frame(&mut post, f);
            post[5] = p;
            post[7] = ch;
            post[30] = (k % 7) as u8;
            g.extend(pre);
            g.extend(post);
        }
        let mut be = ev(0x3C, 8);
        put_frame(&mut be, f);
        g.extend(be);
        groups.push(g);
    }
    groups.push(vec![0x39, 2, 0]);
    groups
}

/// The server's stream entries for one broadcast: (cursor, event JSON).
fn entries(groups: &[Vec<u8>]) -> Vec<(String, String)> {
    let mut e = vec![r#"{"type":"start_game","cursor":0,"next_cursor":1}"#.to_string()];
    for (i, g) in groups.iter().enumerate() {
        // one group split in two payloads: an event cut across messages must be put back together
        if i == 7 {
            let (a, b) = g.split_at(50);
            for part in [a, b] {
                e.push(format!(r#"{{"type":"game_event","payload":"{}"}}"#, b64(part)));
            }
            continue;
        }
        e.push(format!(r#"{{"type":"game_event","cursor":{},"next_cursor":{},"payload":"{}"}}"#, i + 1, i + 2, b64(g)));
    }
    e.push(r#"{"type":"end_game","cursor":9999,"next_cursor":10000}"#.to_string());
    e.into_iter().enumerate().map(|(i, j)| (format!("1700000000000-{}", i + 1), j)).collect()
}

/// A server frame (unmasked); `fin` false for a fragment.
fn frame(op: u8, fin: bool, d: &[u8]) -> Vec<u8> {
    let mut f = vec![if fin { 0x80 } else { 0 } | op];
    match d.len() {
        n if n < 126 => f.push(n as u8),
        n if n < 65536 => {
            f.push(126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            f.push(127);
            f.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    f.extend_from_slice(d);
    f
}

/// One client frame (masked) from `buf`: (opcode, payload).
fn client_frame(buf: &mut Vec<u8>) -> Option<(u8, Vec<u8>)> {
    if buf.len() < 2 {
        return None;
    }
    let (mut n, mut p) = ((buf[1] & 0x7F) as usize, 2);
    if n == 126 {
        if buf.len() < 4 {
            return None;
        }
        n = u16::from_be_bytes([buf[2], buf[3]]) as usize;
        p = 4;
    } else if n == 127 {
        if buf.len() < 10 {
            return None;
        }
        n = u64::from_be_bytes(buf[2..10].try_into().unwrap()) as usize;
        p = 10;
    }
    assert!(buf[1] & 0x80 != 0, "client frames are masked");
    if buf.len() < p + 4 + n {
        return None;
    }
    let m = [buf[p], buf[p + 1], buf[p + 2], buf[p + 3]];
    let d: Vec<u8> = buf[p + 4..p + 4 + n].iter().enumerate().map(|(i, b)| b ^ m[i % 4]).collect();
    let op = buf[0] & 0x0F;
    buf.drain(..p + 4 + n);
    Some((op, d))
}

#[derive(Default)]
struct Seen {
    connections: u32,
    open_now: u32,
    max_open: u32,
    headers: Vec<String>,
    /// (connection, broadcast, startCursor)
    watches: Vec<(u32, String, Option<String>)>,
    lists: u32,
}

const IDS: [&str; 2] = ["bcA", "bcB"];

fn serve(mut s: TcpStream, conn: u32, ents: Arc<Vec<(String, String)>>, seen: Arc<Mutex<Seen>>) {
    // the handshake
    let mut buf = Vec::new();
    let mut t = [0u8; 65536];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut t).unwrap();
        assert!(n > 0);
        buf.extend_from_slice(&t[..n]);
    }
    let p = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(buf[..p].to_vec()).unwrap();
    buf.drain(..p + 4);
    seen.lock().unwrap().headers.push(head);
    s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: test\r\nSec-WebSocket-Protocol: spectate-protocol\r\n\r\n").unwrap();
    s.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
    // where each broadcast's subscription is (index of the next entry), and how many messages went out
    let mut pos: [Option<usize>; 2] = [None, None];
    let mut sent = 0u32;
    let half = ents.len() / 2;
    let t0 = Instant::now();
    loop {
        if t0.elapsed() > Duration::from_secs(60) {
            return;
        }
        match s.read(&mut t) {
            Ok(0) => return,
            Ok(n) => buf.extend_from_slice(&t[..n]),
            Err(_) => {}
        }
        while let Some((op, d)) = client_frame(&mut buf) {
            if op == 8 {
                return;
            }
            if op != 1 {
                continue; // the pong
            }
            let j = Json::parse(std::str::from_utf8(&d).unwrap()).unwrap();
            match j.get("type").and_then(Json::str) {
                Some("list-broadcasts") => {
                    seen.lock().unwrap().lists += 1;
                    let l = r#"{"type":"list-broadcasts-resp","broadcasts":[{"id":"bcA","name":"Netplay","broadcaster":{"name":"Tester A","uid":"uidA"}},{"id":"bcB","name":"Netplay","broadcaster":{"name":"Tester B","uid":"uidB"}}]}"#;
                    s.write_all(&frame(1, true, l.as_bytes())).unwrap();
                }
                Some("watch-broadcast") => {
                    let id = j.get("broadcastId").and_then(Json::str).unwrap().to_string();
                    let c = j.get("startCursor").and_then(Json::str).map(str::to_string);
                    let k = IDS.iter().position(|x| *x == id).expect("a listed broadcast");
                    pos[k] = Some(match &c {
                        None => 0,
                        Some(c) => ents.iter().position(|e| &e.0 == c).expect("a cursor the server sent") + 1,
                    });
                    seen.lock().unwrap().watches.push((conn, id, c));
                }
                other => panic!("unexpected client message {other:?}"),
            }
        }
        // stream: a batch per broadcast per turn
        for k in 0..2 {
            let Some(at) = pos[k] else { continue };
            if at >= ents.len() {
                continue;
            }
            // the second connection catches bcB up in one message of several MB
            let n = if conn == 2 && k == 1 { ents.len() - at } else { 5 + k };
            let end = (at + n).min(ents.len());
            let evs: Vec<&str> = ents[at..end].iter().map(|e| e.1.as_str()).collect();
            let msg = format!(r#"{{"type":"events","broadcastId":"{}","cursor":"{}","events":[{}]}}"#, IDS[k], ents[end - 1].0, evs.join(","));
            sent += 1;
            if sent % 3 == 0 {
                // fragmented, with a ping between the pieces
                let b = msg.as_bytes();
                let (x, rest) = b.split_at(b.len() / 3);
                let (y, z) = rest.split_at(rest.len() / 2);
                s.write_all(&[frame(1, false, x), frame(9, true, b"hi"), frame(0, false, y), frame(0, true, z)].concat()).unwrap();
            } else {
                s.write_all(&frame(1, true, msg.as_bytes())).unwrap();
            }
            pos[k] = Some(end);
        }
        // the first connection drops in the middle of the game, with no close frame
        if conn == 1 && pos[0].unwrap_or(0) >= half {
            std::thread::sleep(Duration::from_millis(50));
            let _ = s.shutdown(Shutdown::Both);
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn watches_two_broadcasts_through_a_drop_and_writes_identical_files() {
    let groups = recording();
    let raw: Vec<u8> = groups.concat();
    let ents = Arc::new(entries(&groups));
    let seen = Arc::new(Mutex::new(Seen::default()));
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    {
        let (ents, seen) = (ents.clone(), seen.clone());
        std::thread::spawn(move || {
            for (i, s) in l.incoming().enumerate() {
                let s = s.unwrap();
                let (ents, seen) = (ents.clone(), seen.clone());
                std::thread::spawn(move || {
                    {
                        let mut g = seen.lock().unwrap();
                        g.connections += 1;
                        g.open_now += 1;
                        g.max_open = g.max_open.max(g.open_now);
                    }
                    serve(s, i as u32 + 1, ents, seen.clone());
                    seen.lock().unwrap().open_now -= 1;
                });
            }
        });
    }
    let dir = std::env::temp_dir().join(format!("slpviewer-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let token_file = dir.join("token");
    std::fs::write(&token_file, format!("{TOKEN}\n")).unwrap();
    let out = dir.join("out");
    let mut cfg = Config::new(format!("ws://127.0.0.1:{port}"), &token_file, &out);
    cfg.backoff_min = Duration::from_millis(100);
    let stop = Arc::new(AtomicBool::new(false));
    let notices = Arc::new(Mutex::new(Vec::<Notice>::new()));
    let viewer = {
        let (stop, notices) = (stop.clone(), notices.clone());
        std::thread::spawn(move || { let _ = run(&cfg, &stop, &mut |n| notices.lock().unwrap().push(n.clone())); })
    };
    let t0 = Instant::now();
    loop {
        let ends = notices.lock().unwrap().iter().filter(|n| matches!(n, Notice::GameEnd { .. })).count();
        if ends >= 2 {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "games not finished: {:#?}", notices.lock().unwrap().iter().map(Notice::line).collect::<Vec<_>>());
        std::thread::sleep(Duration::from_millis(20));
    }
    stop.store(true, Ordering::Relaxed);
    viewer.join().unwrap();

    let ns = notices.lock().unwrap().clone();
    let lines: Vec<String> = ns.iter().map(Notice::line).collect();
    assert!(lines.iter().all(|l| !l.contains(TOKEN)), "the token is never logged");
    assert!(ns.iter().all(|n| n.json().is_none_or(|j| !j.contains(TOKEN))));
    assert_eq!(ns.iter().filter(|n| matches!(n, Notice::Start { .. })).count(), 2, "{lines:#?}");

    let g = seen.lock().unwrap();
    assert!(g.connections >= 2, "a reconnect happened");
    assert_eq!(g.max_open, 1, "one WebSocket at a time");
    for h in &g.headers {
        assert!(h.contains("\r\nSec-WebSocket-Protocol: spectate-protocol"), "{h}");
        assert!(h.contains("\r\napi-version: 2"), "{h}");
        assert!(h.contains(&format!("\r\nauthorization: Bearer {TOKEN}")), "{h}");
    }
    // the first connection watches from the start; the second resumes both at a cursor the server sent
    for id in IDS {
        let w: Vec<_> = g.watches.iter().filter(|w| w.1 == id).collect();
        assert_eq!(w[0].0, 1);
        assert_eq!(w[0].2, None);
        let r = w.iter().find(|w| w.0 == 2).expect("watched again after the reconnect");
        assert!(r.2.is_some(), "resumed with startCursor: {w:?}");
    }
    assert!(g.watches.iter().filter(|w| w.0 == 2).count() == 2, "no duplicate watches: {:?}", g.watches);

    // each broadcast's file: slippi-js's header, the source events byte for byte, the metadata
    for id in IDS {
        let files: Vec<_> = std::fs::read_dir(out.join(id)).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(files.len(), 1, "{files:?}");
        let name = files[0].file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with("Game_") && name.ends_with(".slp") && name.len() == 24, "{name}");
        let f = std::fs::read(&files[0]).unwrap();
        assert_eq!(&f[..11], b"{U\x03raw[$U#l");
        assert_eq!(&f[11..15], &(raw.len() as u32).to_be_bytes());
        assert!(f[15..15 + raw.len()] == raw[..], "{id}: the event stream differs from the source");
        let foot = &f[15 + raw.len()..];
        let pre = b"U\x08metadata{U\x07startAtSU\x18";
        assert_eq!(&foot[..pre.len()], pre);
        let start = std::str::from_utf8(&foot[pre.len()..pre.len() + 24]).unwrap();
        assert!(start.ends_with('Z') && start.as_bytes()[10] == b'T', "{start}");
        let mut want = b"U\x09lastFramel".to_vec();
        want.extend_from_slice(&(-123 + FRAMES - 1).to_be_bytes());
        want.extend_from_slice(b"U\x0bconsoleNickSU\x07unknownU\x07players{");
        for (p, ch, net, code) in [("0", "1", "Fox", "AB#1"), ("1", "19", "MAX", "CD#2")] {
            want.extend_from_slice(&[b'U', 1]);
            want.extend_from_slice(p.as_bytes());
            want.extend_from_slice(b"{U\x0acharacters{U");
            want.push(ch.len() as u8);
            want.extend_from_slice(ch.as_bytes());
            want.push(b'l');
            want.extend_from_slice(&(FRAMES as u32).to_be_bytes());
            want.extend_from_slice(b"}U\x05names{U\x07netplaySU");
            want.push(net.len() as u8);
            want.extend_from_slice(net.as_bytes());
            want.extend_from_slice(b"U\x04codeSU");
            want.push(code.len() as u8);
            want.extend_from_slice(code.as_bytes());
            want.extend_from_slice(b"}}");
        }
        want.extend_from_slice(b"}U\x08playedOnSU\x07network}}");
        assert!(foot[pre.len() + 24..] == want[..], "{id}: metadata differs");
    }
    drop(g);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------------------------
// Regressions from the Dec 5 review (agy, slpviewer-hydrogen.md). Each failed before its fix.

use melee_net::slippi_mm::{next_frame_capped, Frame, Ws};
use melee_net::slippi_viewer::{http_post, server_target, SlpWriter, Viewer};
use std::time::{SystemTime, UNIX_EPOCH};

fn tmp(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("slpviewer-reg-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const LIST_ONE: &str = r#"{"type":"list-broadcasts-resp","broadcasts":[{"id":"b1","name":"Netplay","broadcaster":{"name":"N","uid":"u"}}]}"#;

fn events_msg(id: &str, cursor: Option<&str>, evs: &[String]) -> String {
    let c = cursor.map(|c| format!(r#","cursor":"{c}""#)).unwrap_or_default();
    format!(r#"{{"type":"events","broadcastId":"{id}"{c},"events":[{}]}}"#, evs.join(","))
}

fn ge(d: &[u8]) -> String {
    format!(r#"{{"type":"game_event","payload":"{}"}}"#, b64(d))
}

/// Finding 1: a catch-up message over the 16 MiB general JSON cap (but under the viewer's 64 MiB) is read and its
/// cursor kept.
#[test]
fn reg_a_catch_up_over_16_mib_is_read() {
    let d = tmp("big");
    let mut v = Viewer::new(&d);
    v.on_text(LIST_ONE, SystemTime::now());
    let pad = vec![0u8; 13 << 20]; // 17+ MiB of base64
    let m = events_msg("b1", Some("c-big"), &[ge(&pad)]);
    assert!(m.len() > 16 << 20);
    v.on_text(&m, SystemTime::now());
    assert_eq!(v.on_connected(), vec![r#"{"type":"watch-broadcast","broadcastId":"b1","startCursor":"c-big"}"#.to_string()]);
    let _ = std::fs::remove_dir_all(&d);
}

/// Finding 2: two games in one batch (one `now`, one second) get two files; the first is not truncated.
#[test]
fn reg_same_second_games_do_not_overwrite() {
    let d = tmp("same");
    let mut w = SlpWriter::new(&d);
    let t = UNIX_EPOCH + std::time::Duration::from_secs(1_764_896_523);
    let game = [vec![0x35, 4, 0x39, 0, 1], vec![0x39, 7]].concat();
    let ev1 = w.write(&game, t).unwrap();
    let ev2 = w.write(&game, t).unwrap();
    assert_eq!(ev1.len(), 2);
    assert_eq!(ev2.len(), 2);
    let mut names: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
    names.sort();
    assert_eq!(names, vec!["Game_20251205T010203-2.slp".to_string(), "Game_20251205T010203.slp".to_string()]);
    for n in names {
        let f = std::fs::read(d.join(n)).unwrap();
        assert_eq!(&f[11..15], &(game.len() as u32).to_be_bytes());
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Finding 3: plain ws:// is loopback only (the bearer token never goes out unencrypted); wss:// is the real server.
#[test]
fn reg_plain_ws_is_loopback_only() {
    use melee_net::slippi_mm::Target;
    assert_eq!(server_target("ws://127.0.0.1:9000/x"), Ok(Target::Loopback));
    assert_eq!(server_target("wss://example.invalid/ws"), Ok(Target::Real));
    assert!(server_target("ws://example.invalid/ws").is_err());
    assert!(server_target("ws://10.0.0.5:9000").is_err());
    assert!(server_target("http://example.invalid").is_err());
}

/// A loopback WebSocket server: the handshake, then `f` owns the socket. Returns the port and a connection count.
fn ws_server(f: impl Fn(TcpStream) + Send + Sync + 'static) -> (u16, Arc<Mutex<u32>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let n = Arc::new(Mutex::new(0u32));
    let (n2, f) = (n.clone(), Arc::new(f));
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            *n2.lock().unwrap() += 1;
            let f = f.clone();
            std::thread::spawn(move || {
                let mut b = Vec::new();
                let mut t = [0u8; 4096];
                while !b.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut t) {
                        Ok(0) | Err(_) => return,
                        Ok(k) => b.extend_from_slice(&t[..k]),
                    }
                }
                s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: x\r\n\r\n").unwrap();
                f(s);
            });
        }
    });
    (port, n)
}

fn token_cfg(tag: &str, port: u16) -> (Config, std::path::PathBuf) {
    let d = tmp(tag);
    std::fs::write(d.join("token"), TOKEN).unwrap();
    let mut cfg = Config::new(format!("ws://127.0.0.1:{port}"), d.join("token"), d.join("out"));
    cfg.backoff_min = Duration::from_millis(50);
    (cfg, d)
}

/// Run the viewer until `until` holds (or `secs`), then stop it; the stop must take effect within 3 s.
fn run_until(cfg: Config, secs: u64, until: impl Fn() -> bool) {
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let _ = run(&cfg, &stop, &mut |_| {});
            let _ = tx.send(());
        });
    }
    let t0 = Instant::now();
    while !until() && t0.elapsed() < Duration::from_secs(secs) {
        std::thread::sleep(Duration::from_millis(20));
    }
    stop.store(true, Ordering::Relaxed);
    rx.recv_timeout(Duration::from_secs(3)).expect("the viewer stops within 3 s of being told to");
}

/// Finding 4a: a server that only sends pings (every 50 ms) neither keeps the viewer from stopping nor holds a
/// dead link forever: with no message for `dead_after`, the viewer reconnects.
#[test]
fn reg_pings_do_not_starve_stop_or_hide_a_dead_link() {
    let (port, conns) = ws_server(|mut s| {
        let mut sink = [0u8; 4096];
        s.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
        for _ in 0..400 {
            let _ = s.read(&mut sink);
            if s.write_all(&frame(9, true, b"p")).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    let (mut cfg, d) = token_cfg("ping", port);
    cfg.dead_after = Duration::from_millis(600);
    let c = conns.clone();
    run_until(cfg, 8, move || *c.lock().unwrap() >= 2);
    assert!(*conns.lock().unwrap() >= 2, "a silent link (pings only) is dropped and redialled");
    let _ = std::fs::remove_dir_all(&d);
}

/// Finding 4b: a control frame over 125 bytes (or fragmented) is a protocol error: the link is dropped, not echoed.
#[test]
fn reg_oversized_ping_drops_the_link() {
    let (port, conns) = ws_server(|mut s| {
        let _ = s.write_all(&frame(9, true, &vec![b'x'; 4096]));
        std::thread::sleep(Duration::from_secs(5));
    });
    let (cfg, d) = token_cfg("bigping", port);
    let c = conns.clone();
    run_until(cfg, 4, move || *c.lock().unwrap() >= 2);
    assert!(*conns.lock().unwrap() >= 2, "the link with the oversized ping was dropped");
    let _ = std::fs::remove_dir_all(&d);
}

/// Finding 5: a partial event left when a game ends does not eat the next game.
#[test]
fn reg_a_partial_event_does_not_leak_into_the_next_game() {
    let d = tmp("leak");
    let mut v = Viewer::new(&d);
    v.on_text(LIST_ONE, SystemTime::now());
    let sizes = vec![0x35, 7, 0x38, 0, 0x50, 0x39, 0, 1];
    let mut post = vec![0u8; 0x51];
    post[0] = 0x38;
    let start = r#"{"type":"start_game"}"#.to_string();
    let end = r#"{"type":"end_game"}"#.to_string();
    // game 1: the broadcaster drops after 20 bytes of a post-frame event
    v.on_text(&events_msg("b1", Some("1"), &[start.clone(), ge(&sizes), ge(&post[..20]), end.clone()]), SystemTime::now());
    // game 2, whole
    let g2 = [sizes.clone(), post.clone(), vec![0x39, 3]].concat();
    let (_, ns) = v.on_text(&events_msg("b1", Some("2"), &[start, ge(&g2), end]), SystemTime::now());
    let p = ns.iter().find_map(|n| if let Notice::GameEnd { path, .. } = n { Some(path.clone()) } else { None }).expect("game 2 ended");
    let f = std::fs::read(p).unwrap();
    assert!(f[15..15 + g2.len()] == g2[..], "game 2's events are intact");
    let _ = std::fs::remove_dir_all(&d);
}

/// Finding 6: an events message without a cursor (or with a number JSON cannot write back) keeps the last cursor.
#[test]
fn reg_a_missing_cursor_keeps_the_last_one() {
    let d = tmp("cursor");
    let mut v = Viewer::new(&d);
    v.on_text(LIST_ONE, SystemTime::now());
    v.on_text(&events_msg("b1", Some("c1"), &[]), SystemTime::now());
    v.on_text(&events_msg("b1", None, &[]), SystemTime::now());
    v.on_text(r#"{"type":"events","broadcastId":"b1","cursor":1e999,"events":[]}"#, SystemTime::now());
    assert_eq!(v.on_connected(), vec![r#"{"type":"watch-broadcast","broadcastId":"b1","startCursor":"c1"}"#.to_string()]);
    let _ = std::fs::remove_dir_all(&d);
}

/// Finding 7: the broadcasts watched at once are capped.
#[test]
fn reg_open_broadcasts_are_capped() {
    let d = tmp("cap");
    let mut v = Viewer::new(&d);
    v.set_max_broadcasts(3);
    let items: Vec<String> = (0..50).map(|i| format!(r#"{{"id":"b{i}","name":"n","broadcaster":{{"name":"x","uid":"u"}}}}"#)).collect();
    let (send, _) = v.on_text(&format!(r#"{{"type":"list-broadcasts-resp","broadcasts":[{}]}}"#, items.join(",")), SystemTime::now());
    assert_eq!(send.len(), 3);
    assert_eq!(v.watching(), 3);
    let _ = std::fs::remove_dir_all(&d);
}

/// Finding 8a: a whole text frame in the middle of a fragmented one ends the fragment; a later continuation is not
/// glued onto it.
#[test]
fn reg_stale_fragments_are_dropped() {
    let (port, _) = ws_server(|mut s| {
        let _ = s.write_all(&[frame(1, false, b"AAA"), frame(1, true, b"{\"a\":1}"), frame(0, true, b"BBB"), frame(1, true, b"{\"b\":2}")].concat());
        std::thread::sleep(Duration::from_secs(2));
    });
    let mut ws = Ws::connect(&format!("ws://127.0.0.1:{port}/"), Duration::from_secs(3)).unwrap();
    assert_eq!(ws.recv_text().unwrap(), "{\"a\":1}");
    assert_eq!(ws.recv_text().unwrap(), "{\"b\":2}");
}

/// Finding 8b: a frame length near u64::MAX with a cap that admits it does not overflow.
#[test]
fn reg_frame_length_does_not_overflow() {
    let mut h = vec![0x81, 127];
    h.extend_from_slice(&(u64::MAX - 3).to_be_bytes());
    assert_eq!(next_frame_capped(&h, u64::MAX), Frame::Partial);
}

/// Finding 10: an HTTP status line split over two reads is still read.
#[test]
fn reg_notify_status_split_over_reads() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut b = [0u8; 4096];
        let _ = s.read(&mut b);
        s.write_all(b"HTT").unwrap();
        s.flush().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        s.write_all(b"P/1.1 204 No Content\r\n\r\n").unwrap();
    });
    assert_eq!(http_post(&format!("http://127.0.0.1:{port}/ladder/internal/slp"), "{}", Duration::from_secs(3)), Ok(204));
}
