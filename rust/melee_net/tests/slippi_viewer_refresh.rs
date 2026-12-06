//! Token refresh for the headless broadcast viewer, against a fake Firebase secure-token endpoint and a fake
//! broadcast WebSocket server, both on loopback: refresh before expiry, refresh after a drop without a close frame
//! (the Launcher's 1006), the rotated refresh token written back atomically, no token in any log line, the give-up
//! after a long failure, and endpoints off Google's host or loopback refused.
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use melee_net::slippi_token::{endpoint_ok, exchange, RefreshConfig, RefreshError};
use melee_net::slippi_viewer::{run, Config, Notice};

const API_KEY: &str = "test-api-key-not-real";
const FIRST_RT: &str = "rt-initial-not-real";

#[derive(Default)]
struct Endpoint {
    /// Requests seen: (path with query, form body).
    reqs: Vec<(String, String)>,
    expires_in: String,
    fail: Option<u16>,
    rotate: bool,
}

fn read_request(s: &mut TcpStream) -> Option<(String, String, String)> {
    let mut b = Vec::new();
    let mut t = [0u8; 4096];
    loop {
        if let Some(p) = b.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&b[..p]).to_string();
            let n: usize = head
                .lines()
                .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
                .unwrap_or(0);
            while b.len() < p + 4 + n {
                let k = s.read(&mut t).ok()?;
                if k == 0 {
                    return None;
                }
                b.extend_from_slice(&t[..k]);
            }
            let line = head.lines().next().unwrap_or("").to_string();
            return Some((line, head, String::from_utf8_lossy(&b[p + 4..p + 4 + n]).to_string()));
        }
        let k = s.read(&mut t).ok()?;
        if k == 0 {
            return None;
        }
        b.extend_from_slice(&t[..k]);
    }
}

fn token_endpoint(ep: Arc<Mutex<Endpoint>>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let Some((line, _, body)) = read_request(&mut s) else { continue };
            let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
            let mut g = ep.lock().unwrap();
            g.reqs.push((path, body.clone()));
            let n = g.reqs.len();
            let resp = if let Some(code) = g.fail {
                // a body with token-like text: it must never reach a log line
                let b = "{\"error\":{\"message\":\"rtok-leak idtok-leak\"}}";
                format!("HTTP/1.1 {code} Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}", b.len())
            } else {
                let given = body.split('&').find_map(|kv| kv.strip_prefix("refresh_token=")).unwrap_or("").to_string();
                let rt = if g.rotate { format!("rtok-{n}") } else { given };
                let b = format!(
                    "{{\"access_token\":\"idtok-{n}\",\"expires_in\":\"{}\",\"token_type\":\"Bearer\",\"refresh_token\":\"{rt}\",\"id_token\":\"idtok-{n}\",\"user_id\":\"u\",\"project_id\":\"p\"}}",
                    g.expires_in
                );
                // chunked, as Google's front end often answers
                format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{b}\r\n0\r\n\r\n", b.len())
            };
            drop(g);
            let _ = s.write_all(resp.as_bytes());
        }
    });
    format!("http://127.0.0.1:{port}/v1/token")
}

fn frame(op: u8, d: &[u8]) -> Vec<u8> {
    let mut f = vec![0x80 | op, d.len() as u8];
    f.extend_from_slice(d);
    f
}

/// A broadcast server: records each connection's bearer token; `drop_first` closes the first connection right
/// after the handshake with no close frame. Answers every list with an empty list.
fn ws_server(drop_first: bool) -> (u16, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let bearers = Arc::new(Mutex::new(Vec::new()));
    let b2 = bearers.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let b2 = b2.clone();
            std::thread::spawn(move || {
                let Some((_, head, _)) = read_request(&mut s) else { return };
                let bearer = head.lines().find_map(|l| l.strip_prefix("authorization: Bearer ")).unwrap_or("").to_string();
                let n = {
                    let mut g = b2.lock().unwrap();
                    g.push(bearer);
                    g.len()
                };
                s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: x\r\n\r\n").unwrap();
                if drop_first && n == 1 {
                    std::thread::sleep(Duration::from_millis(100));
                    return; // dropped: no close frame
                }
                s.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
                let mut t = [0u8; 4096];
                let t0 = Instant::now();
                while t0.elapsed() < Duration::from_secs(30) {
                    match s.read(&mut t) {
                        Ok(0) => return,
                        // every client message here is a list request (or the close)
                        Ok(_) => {
                            if s.write_all(&frame(1, br#"{"type":"list-broadcasts-resp","broadcasts":[]}"#)).is_err() {
                                return;
                            }
                        }
                        Err(_) => {}
                    }
                }
            });
        }
    });
    (port, bearers)
}

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("slpviewer-refresh-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cfg(d: &std::path::Path, ws_port: u16, endpoint: &str) -> Config {
    std::fs::write(d.join("refresh"), format!("{FIRST_RT}\n")).unwrap();
    let mut c = Config::new(format!("ws://127.0.0.1:{ws_port}"), d.join("unused"), d.join("out"));
    c.backoff_min = Duration::from_millis(50);
    let mut r = RefreshConfig::new(d.join("refresh"), API_KEY);
    r.endpoint = endpoint.to_string();
    r.backoff_min = Duration::from_millis(100);
    r.stale_grace = Duration::ZERO;
    c.refresh = Some(r);
    c
}

/// Run until `until` or `secs`; returns run's result and every log line.
fn run_until(c: Config, secs: u64, until: impl Fn() -> bool) -> (Option<Result<(), String>>, Vec<String>) {
    let stop = Arc::new(AtomicBool::new(false));
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let (stop, lines) = (stop.clone(), lines.clone());
        std::thread::spawn(move || {
            let r = run(&c, &stop, &mut |n: &Notice| {
                lines.lock().unwrap().push(n.line());
                if let Some(j) = n.json() {
                    lines.lock().unwrap().push(j);
                }
            });
            let _ = tx.send(r);
        });
    }
    let t0 = Instant::now();
    let mut done = None;
    while done.is_none() && !until() && t0.elapsed() < Duration::from_secs(secs) {
        done = rx.recv_timeout(Duration::from_millis(20)).ok();
    }
    if done.is_none() {
        stop.store(true, Ordering::Relaxed);
        done = rx.recv_timeout(Duration::from_secs(5)).ok();
    }
    let l = lines.lock().unwrap().clone();
    (done, l)
}

fn no_secrets(lines: &[String]) {
    for l in lines {
        for s in ["idtok", "rtok", FIRST_RT, API_KEY, "leak"] {
            assert!(!l.contains(s), "a secret ({s}) in a log line: {l}");
        }
    }
}

#[test]
fn refreshes_before_expiry_and_rotates_atomically() {
    let ep = Arc::new(Mutex::new(Endpoint { expires_in: "301".into(), rotate: true, ..Default::default() }));
    let url = token_endpoint(ep.clone());
    let (port, bearers) = ws_server(false);
    let d = dir("expiry");
    let e2 = ep.clone();
    // an ID token valid 301 s is due 1 s later (5 min margin): a second exchange with no reconnect
    let (r, lines) = run_until(cfg(&d, port, &url), 10, move || e2.lock().unwrap().reqs.len() >= 2);
    assert_eq!(r, Some(Ok(())));
    let g = ep.lock().unwrap();
    assert!(g.reqs.len() >= 2, "{lines:#?}");
    assert!(g.reqs[0].0.ends_with(&format!("?key={API_KEY}")), "{}", g.reqs[0].0);
    assert_eq!(g.reqs[0].1, format!("grant_type=refresh_token&refresh_token={FIRST_RT}"));
    // the rotated token was saved and used for the next exchange
    assert_eq!(g.reqs[1].1, "grant_type=refresh_token&refresh_token=rtok-1");
    let n = g.reqs.len();
    drop(g);
    assert_eq!(std::fs::read_to_string(d.join("refresh")).unwrap(), format!("rtok-{n}\n"));
    let left: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).filter(|n| n.contains(".tmp")).collect();
    assert!(left.is_empty(), "temp files left: {left:?}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(d.join("refresh")).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(bearers.lock().unwrap()[0], "idtok-1");
    assert_eq!(bearers.lock().unwrap().len(), 1, "a refresh before expiry does not drop the link");
    assert!(lines.iter().any(|l| l.starts_with("token refreshed (valid 5 min; the new refresh token is saved)")), "{lines:#?}");
    no_secrets(&lines);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn refreshes_after_a_drop_without_a_close_frame() {
    let ep = Arc::new(Mutex::new(Endpoint { expires_in: "3600".into(), ..Default::default() }));
    let url = token_endpoint(ep.clone());
    let (port, bearers) = ws_server(true);
    let d = dir("drop");
    let b2 = bearers.clone();
    let (r, lines) = run_until(cfg(&d, port, &url), 10, move || b2.lock().unwrap().len() >= 2);
    assert_eq!(r, Some(Ok(())));
    let b = bearers.lock().unwrap().clone();
    assert_eq!(b[..2], ["idtok-1".to_string(), "idtok-2".to_string()], "the second connect carries a fresh token: {lines:#?}");
    // no rotation: the file keeps the original
    assert_eq!(std::fs::read_to_string(d.join("refresh")).unwrap(), format!("{FIRST_RT}\n"));
    no_secrets(&lines);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_failing_refresh_logs_the_status_only_and_gives_up() {
    let ep = Arc::new(Mutex::new(Endpoint { expires_in: "3600".into(), fail: Some(400), ..Default::default() }));
    let url = token_endpoint(ep.clone());
    let (port, bearers) = ws_server(false);
    let d = dir("fail");
    let mut c = cfg(&d, port, &url);
    c.refresh.as_mut().unwrap().give_up_after = Duration::from_millis(800);
    let (r, lines) = run_until(c, 10, || false);
    let r = r.expect("run returned by itself");
    assert!(r.is_err(), "gives up after give_up_after");
    assert!(ep.lock().unwrap().reqs.len() >= 2, "retried with backoff");
    assert!(lines.iter().any(|l| l.starts_with("token refresh failed (HTTP 400)")), "{lines:#?}");
    assert!(bearers.lock().unwrap().is_empty(), "never connected without a token");
    no_secrets(&lines);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn endpoints_off_google_or_loopback_are_refused() {
    assert!(endpoint_ok("https://securetoken.googleapis.com/v1/token").is_ok());
    for bad in ["http://example.com/v1/token", "http://securetoken.googleapis.com/v1/token", "https://example.com/v1/token", "http://192.168.1.2:80/v1/token"] {
        assert!(endpoint_ok(bad).is_err(), "{bad}");
        // refused before any connection
        assert_eq!(exchange(bad, API_KEY, FIRST_RT, Duration::from_secs(1)).unwrap_err(), RefreshError::Network("endpoint refused".into()));
    }
}
