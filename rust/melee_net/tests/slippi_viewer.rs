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
        std::thread::spawn(move || run(&cfg, &stop, &mut |n| notices.lock().unwrap().push(n.clone())))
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
