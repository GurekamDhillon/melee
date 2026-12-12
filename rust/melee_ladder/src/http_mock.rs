//! Loopback HTTP servers that misbehave, for the HTTP cap tests of every fetch path (links.rs, ladder_api.rs,
//! nucleus/http.rs). 127.0.0.1 only; one connection each; nothing here contacts another host.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub enum Bad {
    /// A 200 with `Content-Length: n`, then a few body bytes and the connection held open (5 s at most).
    Declared(u64),
    /// A 200 with no length (close-delimited, or chunked), then body bytes until the client hangs up (30 s at most).
    Endless { chunked: bool },
    /// A 200 with no length, then one body byte per `gap` until the client hangs up (30 s at most).
    Drip(Duration),
}

/// Serve one connection with `bad`; the thread returns the body bytes it got written.
pub fn serve(bad: Bad) -> (SocketAddr, JoinHandle<u64>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    let t = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let mut req = Vec::new();
        let mut b = [0u8; 1024];
        while !req.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut b) {
                Ok(n) if n > 0 => req.extend_from_slice(&b[..n]),
                _ => return 0,
            }
        }
        let t0 = Instant::now();
        let mut sent = 0u64;
        match bad {
            Bad::Declared(n) => {
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\n\r\n").as_bytes());
                if s.write_all(&[b'x'; 64]).is_ok() {
                    sent = 64;
                }
                // held open: the client must refuse on the header, not wait for the body
                s.set_read_timeout(Some(Duration::from_secs(5))).ok();
                let _ = s.read(&mut b);
            }
            Bad::Endless { chunked } => {
                let head: &[u8] = if chunked { b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n" } else { b"HTTP/1.0 200 OK\r\n\r\n" };
                let _ = s.write_all(head);
                let block = vec![b'y'; 64 << 10];
                while t0.elapsed() < Duration::from_secs(30) {
                    let r = if chunked { s.write_all(format!("{:x}\r\n", block.len()).as_bytes()).and_then(|_| s.write_all(&block)).and_then(|_| s.write_all(b"\r\n")) } else { s.write_all(&block) };
                    if r.is_err() {
                        break;
                    }
                    sent += block.len() as u64;
                }
            }
            Bad::Drip(gap) => {
                let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\n");
                while t0.elapsed() < Duration::from_secs(30) && s.write_all(b"z").is_ok() {
                    sent += 1;
                    std::thread::sleep(gap);
                }
            }
        }
        sent
    });
    (a, t)
}
