//! HTTP(S) GET for the updater: https to a public host (melee_net::https, `real-net` builds), plain http only to
//! 127.0.0.1 (tests). Redirects followed (at most 5), https only to https, loopback only to loopback.
use melee_core::inlimits::{read_http_answer, HttpCaps};
use std::io::Write;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Url {
    pub fn parse(s: &str) -> Option<Url> {
        let (secure, rest) = if let Some(r) = s.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = s.strip_prefix("http://") {
            (false, r)
        } else {
            return None;
        };
        let (hp, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = match hp.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (hp, if secure { 443 } else { 80 }),
        };
        if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') {
            return None;
        }
        if path.bytes().any(|b| b <= b' ' || b == 0x7f) {
            return None;
        }
        // plain http only to this machine (tests)
        if !secure && host != "127.0.0.1" {
            return None;
        }
        Some(Url { secure, host: host.to_ascii_lowercase(), port, path: path.into() })
    }

    fn join(&self, loc: &str) -> Option<Url> {
        if loc.starts_with('/') {
            return Some(Url { path: loc.into(), ..self.clone() });
        }
        let u = Url::parse(loc)?;
        // never down to http, never from the internet to loopback or back
        (u.secure == self.secure).then_some(u)
    }
}

/// GET `url` under `caps`; `progress(got, total)` returning true abandons it. Returns the body of the final 200.
pub fn get(url: &str, caps: &HttpCaps, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<Vec<u8>, String> {
    let mut u = Url::parse(url).ok_or("bad update URL")?;
    let start = Instant::now();
    for _ in 0..6 {
        let mut s: Box<dyn melee_net::https::Stream> = if u.secure {
            melee_net::https::connect_with(&u.host, u.port, Duration::from_secs(10), Duration::from_secs(20), Duration::from_secs(30))?
        } else {
            let t = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], u.port).into(), Duration::from_secs(5)).map_err(|e| e.to_string())?;
            t.set_read_timeout(Some(Duration::from_secs(30))).ok();
            Box::new(t)
        };
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: melee-rs/{}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
            u.path,
            u.host,
            super::manifest::current()
        );
        s.write_all(req.as_bytes()).map_err(|e| format!("{}: {e}", u.host))?;
        let a = read_http_answer(&mut s, caps, start, progress).map_err(|e| format!("{}: {e}", u.host))?;
        match a.status {
            200 => return Ok(a.body),
            301 | 302 | 303 | 307 | 308 => {
                let loc = a.header("location").ok_or("redirect without a location")?;
                u = u.join(loc).ok_or("redirect refused (scheme or host)")?;
            }
            s => return Err(format!("{}: HTTP {s}", u.host)),
        }
    }
    Err("too many redirects".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls() {
        assert!(Url::parse("https://melee.rs/download/stable/latest.json").is_some());
        assert!(Url::parse("http://127.0.0.1:8080/x").is_some());
        assert!(Url::parse("http://melee.rs/x").is_none());
        assert!(Url::parse("ftp://melee.rs/x").is_none());
        let u = Url::parse("https://github.com/a").unwrap();
        assert!(u.join("http://evil/x").is_none());
        assert_eq!(u.join("https://objects.githubusercontent.com/b").unwrap().host, "objects.githubusercontent.com");
        assert_eq!(u.join("/c").unwrap().path, "/c");
        assert!(Url::parse("http://127.0.0.1:1/x").unwrap().join("https://melee.rs/").is_none());
    }
}
