//! Size and depth caps for text and messages that come from disk or the network (hardening): JSON documents
//! (settings, mod manifests, catalogs, server answers), WebSocket messages and HTTP answers. One place for the
//! numbers, so every reader refuses the same things.

/// Largest JSON document any reader accepts (bytes). The biggest real ones (a Nucleus catalog page, a boss IR file)
/// are a few hundred KB.
pub const JSON_MAX_BYTES: usize = 16 << 20;
/// Deepest JSON nesting (objects and arrays) any reader accepts. Real documents nest under 10; the recursive readers
/// would otherwise overflow the stack on `[[[[...` from a file or a server.
pub const JSON_MAX_DEPTH: u32 = 64;

/// Largest WebSocket frame payload a client reads (bytes); a longer frame is skipped unread, with a log line.
pub const WS_MAX_FRAME: u64 = 1 << 20;
/// Largest WebSocket message (bytes, all its fragments); a longer one is dropped with a log line.
pub const WS_MAX_MESSAGE: usize = 1 << 20;
/// Longest HTTP upgrade answer (status line and headers) a WebSocket client waits for.
pub const WS_MAX_HANDSHAKE: usize = 16 << 10;

/// `Err` when `len` bytes are more than [`JSON_MAX_BYTES`].
pub fn json_size_ok(len: usize) -> Result<(), String> {
    if len > JSON_MAX_BYTES {
        Err(format!("JSON input of {len} bytes is over the {JSON_MAX_BYTES}-byte cap"))
    } else {
        Ok(())
    }
}

/// Read a file of at most `max` bytes: an error (nothing read) when it is longer, so an oversized file never fills
/// memory first.
pub fn read_capped(path: &std::path::Path, max: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(path)?;
    let too_big = || std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{} is over the {max}-byte cap", path.display()));
    if f.metadata().is_ok_and(|m| m.len() > max as u64) {
        return Err(too_big());
    }
    let mut v = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut v)?;
    if v.len() > max {
        return Err(too_big());
    }
    Ok(v)
}

/// A JSON text file (UTF-8), at most [`JSON_MAX_BYTES`].
pub fn read_json_file(path: impl AsRef<std::path::Path>) -> std::io::Result<String> {
    let v = read_capped(path.as_ref(), JSON_MAX_BYTES)?;
    String::from_utf8(v).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

// ---- HTTP answers ------------------------------------------------------------------------------------------------
//
// Every HTTP fetch in the exe (the Nucleus API / pictures / mod files, Slippi's system files, the melee:// replay
// download, the melee.rs ladder API) reads its answer under one use case's [`HttpCaps`]: a body cap, a header-block
// cap and a total deadline from the moment the request starts. A declared Content-Length over the cap is refused
// before any of the body is read; a body without one (close-delimited or chunked) is stopped at the cap; a server that
// drips bytes is stopped by the deadline (checked after every read, so a per-read timeout alone cannot be kept alive
// forever). Nothing is ever buffered past the cap.

use std::time::{Duration, Instant};

/// One use case's caps on an HTTP answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpCaps {
    /// Largest body (bytes, after chunked decoding).
    pub max_body: usize,
    /// Largest status line plus headers (bytes, the blank line included); chunked trailers count too.
    pub max_head: usize,
    /// The whole request, connect to last byte.
    pub deadline: Duration,
}

impl HttpCaps {
    pub const fn new(max_body: usize, deadline_secs: u64) -> HttpCaps {
        HttpCaps { max_body, max_head: HTTP_MAX_HEAD, deadline: Duration::from_secs(deadline_secs) }
    }
    /// The same caps with another body cap.
    pub const fn body(self, max_body: usize) -> HttpCaps {
        HttpCaps { max_body, ..self }
    }
    /// The same caps with another deadline (tests).
    pub const fn deadline(self, deadline: Duration) -> HttpCaps {
        HttpCaps { deadline, ..self }
    }
}

/// Largest status line plus headers any HTTP reader accepts (bytes). Real answers are under 2 KB.
pub const HTTP_MAX_HEAD: usize = 32 << 10;
/// Nucleus API pages (catalog, one mod's record): the biggest real page is a few hundred KB.
pub const HTTP_NUCLEUS_API: HttpCaps = HttpCaps::new(4 << 20, 60);
/// Nucleus pictures (thumbnails; the art view uses a smaller body cap).
pub const HTTP_NUCLEUS_PIC: HttpCaps = HttpCaps::new(6 << 20, 60);
/// Nucleus mod downloads (a whole-mod archive; single files use a smaller body cap): 15 minutes is ~180 KB/s for the
/// largest.
pub const HTTP_NUCLEUS_FILE: HttpCaps = HttpCaps::new(160 << 20, 900);
/// Slippi's public system files (slippi_menus.rs / melee_data::sysfiles, the YouGame build's in-process download).
pub const HTTP_SLIPPI_SYS: HttpCaps = HttpCaps::new(4_000_000, 120);
/// A melee:// replay link's `.slp` / `.slpz` (melee/src/links.rs).
pub const HTTP_REPLAY_LINK: HttpCaps = HttpCaps::new(32 << 20, 180);
/// One melee.rs ladder API JSON answer (melee/src/ladder_api.rs).
pub const HTTP_LADDER: HttpCaps = HttpCaps::new(256 << 10, 30);

/// Why an HTTP answer was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpErr {
    /// A read or write failed (connection reset, a per-read timeout before the deadline).
    Io(String),
    /// Not an HTTP/1.x answer, or a malformed header / chunk.
    Bad(String),
    /// The status line and headers (or the chunked trailers) are over `max_head`.
    HeadTooLarge(usize),
    /// The body is over `max_body`: `declared` when the Content-Length said so (nothing of the body was read).
    TooLarge { declared: Option<u64>, cap: usize },
    /// The deadline passed.
    Deadline(Duration),
    /// The connection closed before the declared length (or the last chunk).
    Cut,
}

impl std::fmt::Display for HttpErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpErr::Io(e) => write!(f, "{e}"),
            HttpErr::Bad(e) => write!(f, "a malformed HTTP answer ({e})"),
            HttpErr::HeadTooLarge(n) => write!(f, "the answer's headers are over {n} bytes"),
            HttpErr::TooLarge { declared: Some(d), cap } => write!(f, "the answer is larger than allowed ({d} bytes declared, cap {cap})"),
            HttpErr::TooLarge { declared: None, cap } => write!(f, "the answer is larger than allowed (over {cap} bytes)"),
            HttpErr::Deadline(d) => write!(f, "the answer took too long (over {} s)", d.as_secs_f32()),
            HttpErr::Cut => write!(f, "the download was cut short"),
        }
    }
}

/// A read HTTP answer. `body` is empty unless the status is 2xx (the callers only use a success's body).
#[derive(Clone, Debug, Default)]
pub struct HttpAnswer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpAnswer {
    /// The first header named `name` (any case), trimmed.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Reads with the deadline checked before and after every read.
struct Rd<'a> {
    r: &'a mut dyn std::io::Read,
    buf: Vec<u8>,
    pos: usize,
    start: Instant,
    deadline: Duration,
}

impl Rd<'_> {
    fn late(&self) -> Result<(), HttpErr> {
        if self.start.elapsed() > self.deadline {
            Err(HttpErr::Deadline(self.deadline))
        } else {
            Ok(())
        }
    }
    /// More bytes into `buf` (at most `want`); 0 at the end of the stream.
    fn fill(&mut self, want: usize) -> Result<usize, HttpErr> {
        self.late()?;
        if self.pos > 0 && self.pos == self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        }
        let mut chunk = [0u8; 16 << 10];
        let want = want.clamp(1, chunk.len());
        loop {
            match self.r.read(&mut chunk[..want]) {
                Ok(n) => {
                    self.late()?;
                    self.buf.extend_from_slice(&chunk[..n]);
                    return Ok(n);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => self.late()?,
                Err(e) => {
                    self.late()?;
                    return Err(HttpErr::Io(e.to_string()));
                }
            }
        }
    }
    fn avail(&self) -> &[u8] {
        &self.buf[self.pos..]
    }
    /// One CRLF- (or LF-) ended line of at most `max` bytes, without its ending.
    fn line(&mut self, max: usize) -> Result<Vec<u8>, HttpErr> {
        loop {
            if let Some(i) = self.avail().iter().position(|&b| b == b'\n') {
                let mut l = self.avail()[..i].to_vec();
                self.pos += i + 1;
                if l.last() == Some(&b'\r') {
                    l.pop();
                }
                return Ok(l);
            }
            if self.avail().len() > max {
                return Err(HttpErr::HeadTooLarge(max));
            }
            if self.fill(max + 2 - self.avail().len())? == 0 {
                return Err(HttpErr::Cut);
            }
        }
    }
    /// Move up to `n` bytes into `out`, reading as needed; `Cut` at the end of the stream.
    fn take(&mut self, mut n: usize, out: &mut Vec<u8>) -> Result<(), HttpErr> {
        while n > 0 {
            if self.avail().is_empty() && self.fill(n)? == 0 {
                return Err(HttpErr::Cut);
            }
            let k = self.avail().len().min(n);
            out.extend_from_slice(&self.buf[self.pos..self.pos + k]);
            self.pos += k;
            n -= k;
        }
        Ok(())
    }
}

/// Read one HTTP/1.x answer from `r` under `caps`, the deadline counted from `start` (when the request began). The
/// stream should have a per-read timeout no longer than the deadline (the deadline is checked when a read returns).
/// `progress(got, declared or 0)` after every body read; true abandons the answer (`Io("stopped")`).
pub fn read_http_answer(r: &mut dyn std::io::Read, caps: &HttpCaps, start: Instant, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<HttpAnswer, HttpErr> {
    let mut rd = Rd { r, buf: Vec::new(), pos: 0, start, deadline: caps.deadline };
    // status line and headers, all within max_head
    let mut head_used = 0usize;
    let mut next_line = |rd: &mut Rd| -> Result<String, HttpErr> {
        let l = rd.line(caps.max_head.saturating_sub(head_used))?;
        head_used += l.len() + 2;
        if head_used > caps.max_head {
            return Err(HttpErr::HeadTooLarge(caps.max_head));
        }
        String::from_utf8(l).map_err(|_| HttpErr::Bad("a header that is not text".into()))
    };
    let status_line = next_line(&mut rd)?;
    let mut parts = status_line.splitn(3, ' ');
    if !parts.next().is_some_and(|v| v.starts_with("HTTP/1.")) {
        return Err(HttpErr::Bad("no HTTP status line".into()));
    }
    let status: u16 = parts.next().and_then(|c| (c.len() == 3).then(|| c.parse().ok()).flatten()).ok_or_else(|| HttpErr::Bad("no status code".into()))?;
    let mut headers = Vec::new();
    loop {
        let l = next_line(&mut rd)?;
        if l.is_empty() {
            break;
        }
        let (k, v) = l.split_once(':').ok_or_else(|| HttpErr::Bad("a header line without ':'".into()))?;
        if headers.len() >= 256 {
            return Err(HttpErr::HeadTooLarge(caps.max_head));
        }
        headers.push((k.trim().to_string(), v.trim().to_string()));
    }
    let mut ans = HttpAnswer { status, headers, body: Vec::new() };
    // a 2xx answer's body, and a 4xx's (the caller's refusal code, OAuth's `invalid_grant`), under the same caps;
    // never a redirect's or a 5xx's
    if !((200..300).contains(&status) || (400..500).contains(&status)) || status == 204 {
        return Ok(ans);
    }
    let chunked = ans.header("transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked"));
    let mut declared = None;
    for (k, v) in &ans.headers {
        if k.eq_ignore_ascii_case("content-length") {
            let n: u64 = v.parse().map_err(|_| HttpErr::Bad("a Content-Length that is not a number".into()))?;
            if declared.is_some_and(|d| d != n) {
                return Err(HttpErr::Bad("two different Content-Lengths".into()));
            }
            declared = Some(n);
        }
    }
    let cap = caps.max_body;
    let mut body = Vec::new();
    if chunked {
        loop {
            let l = String::from_utf8(rd.line(1024).map_err(chunk_err)?).map_err(|_| HttpErr::Bad("a bad chunk size".into()))?;
            let hex = l.split(';').next().unwrap_or("").trim();
            let n = usize::from_str_radix(hex, 16).map_err(|_| HttpErr::Bad("a bad chunk size".into()))?;
            if n == 0 {
                break;
            }
            if n > cap - body.len().min(cap) {
                return Err(HttpErr::TooLarge { declared: None, cap });
            }
            rd.take(n, &mut body)?;
            if !rd.line(2).map_err(chunk_err)?.is_empty() {
                return Err(HttpErr::Bad("a chunk longer than its size".into()));
            }
            if progress(body.len(), 0) {
                return Err(HttpErr::Io("stopped".into()));
            }
        }
        // trailers, within what is left of the header cap
        while !next_line(&mut rd)?.is_empty() {}
    } else if let Some(n) = declared {
        if n > cap as u64 {
            return Err(HttpErr::TooLarge { declared: Some(n), cap });
        }
        let n = n as usize;
        while body.len() < n {
            rd.take((n - body.len()).min(64 << 10), &mut body)?;
            if progress(body.len(), n) {
                return Err(HttpErr::Io("stopped".into()));
            }
        }
    } else {
        // close-delimited: read to the end, never past cap + 1
        body.extend_from_slice(rd.avail());
        rd.pos = rd.buf.len();
        loop {
            if body.len() > cap {
                return Err(HttpErr::TooLarge { declared: None, cap });
            }
            if rd.fill(cap + 1 - body.len())? == 0 {
                break;
            }
            body.extend_from_slice(rd.avail());
            rd.pos = rd.buf.len();
            if progress(body.len(), 0) {
                return Err(HttpErr::Io("stopped".into()));
            }
        }
    }
    ans.body = body;
    Ok(ans)
}

fn chunk_err(e: HttpErr) -> HttpErr {
    match e {
        HttpErr::HeadTooLarge(_) => HttpErr::Bad("a bad chunk framing".into()),
        e => e,
    }
}

/// A per-read timeout for a stream read under `caps`: `per_read`, but never past what is left of the deadline (at
/// least 1 ms, a zero timeout means none).
pub fn http_read_timeout(caps: &HttpCaps, start: Instant, per_read: Duration) -> Duration {
    per_read.min(caps.deadline.saturating_sub(start.elapsed())).max(Duration::from_millis(1))
}

#[cfg(test)]
mod tests {
    #[test]
    fn capped_read_refuses_long_files() {
        let dir = std::env::temp_dir().join(format!("inlimits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.json");
        std::fs::write(&p, vec![b' '; 100]).unwrap();
        assert!(super::read_capped(&p, 100).is_ok());
        assert!(super::read_capped(&p, 99).is_err());
        assert!(super::json_size_ok(super::JSON_MAX_BYTES + 1).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    use super::*;

    fn ans(raw: &[u8], caps: &HttpCaps) -> Result<HttpAnswer, HttpErr> {
        read_http_answer(&mut std::io::Cursor::new(raw.to_vec()), caps, Instant::now(), &mut |_, _| false)
    }

    /// A reader that hands out one byte per `gap`, forever.
    struct Drip(Duration);
    impl std::io::Read for Drip {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(self.0);
            b[0] = b'x';
            Ok(1)
        }
    }

    #[test]
    fn http_reader_caps() {
        let caps = HttpCaps::new(100, 5);
        // a plain answer, a chunked one, a close-delimited one
        let a = ans(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-A:  b \r\n\r\nhello", &caps).unwrap();
        assert_eq!((a.status, a.body.as_slice(), a.header("x-a")), (200, &b"hello"[..], Some("b")));
        let a = ans(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=y\r\nde\r\n0\r\nT: 1\r\n\r\n", &caps).unwrap();
        assert_eq!(a.body, b"abcde");
        assert_eq!(ans(b"HTTP/1.0 200 OK\r\n\r\nabc", &caps).unwrap().body, b"abc");
        // a redirect or a 5xx: status and headers, no body read
        let a = ans(b"HTTP/1.0 302 Found\r\nLocation: x\r\nContent-Length: 999999999\r\n\r\n", &caps).unwrap();
        assert_eq!((a.status, a.body.len()), (302, 0));
        let a = ans(b"HTTP/1.0 503 Busy\r\nContent-Length: 999999999\r\n\r\n", &caps).unwrap();
        assert_eq!((a.status, a.body.len()), (503, 0));
        // a 4xx: its body (a refusal's code), under the caps
        let a = ans(b"HTTP/1.0 409 Conflict\r\nContent-Length: 19\r\n\r\n{\"code\":\"in_set\"}  ", &caps).unwrap();
        assert_eq!((a.status, a.body.as_slice()), (409, &b"{\"code\":\"in_set\"}  "[..]));
        assert!(matches!(ans(b"HTTP/1.0 400 Bad\r\nContent-Length: 999999999\r\n\r\n", &caps), Err(HttpErr::TooLarge { .. })));

        // declared over the cap: refused before the body (none of it is there)
        assert_eq!(ans(b"HTTP/1.1 200 OK\r\nContent-Length: 18446744073709551615\r\n\r\n", &caps).unwrap_err(), HttpErr::TooLarge { declared: Some(u64::MAX), cap: 100 });
        // no length, over the cap; chunked over the cap (one chunk, many chunks)
        let mut raw = b"HTTP/1.0 200 OK\r\n\r\n".to_vec();
        raw.extend(std::iter::repeat_n(b'a', 101));
        assert_eq!(ans(&raw, &caps).unwrap_err(), HttpErr::TooLarge { declared: None, cap: 100 });
        assert!(matches!(ans(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\n", &caps), Err(HttpErr::TooLarge { .. })));
        assert!(matches!(ans(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nfffffffffffffffffffffffff\r\n", &caps), Err(HttpErr::Bad(_))));
        let mut raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        for _ in 0..60 {
            raw.extend_from_slice(b"2\r\nab\r\n");
        }
        assert!(matches!(ans(&raw, &caps), Err(HttpErr::TooLarge { .. })));
        // header block over its cap (one long line; many lines); a cut body; two lengths
        let mut raw = b"HTTP/1.1 200 OK\r\nX: ".to_vec();
        raw.extend(std::iter::repeat_n(b'a', HTTP_MAX_HEAD));
        assert!(matches!(ans(&raw, &caps), Err(HttpErr::HeadTooLarge(_))));
        let mut raw = b"HTTP/1.1 200 OK\r\n".to_vec();
        for _ in 0..5000 {
            raw.extend_from_slice(b"X: 0123456789\r\n");
        }
        assert!(matches!(ans(&raw, &caps), Err(HttpErr::HeadTooLarge(_))));
        assert_eq!(ans(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nabc", &caps).unwrap_err(), HttpErr::Cut);
        assert!(matches!(ans(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\ncontent-length: 4\r\n\r\nabc", &caps), Err(HttpErr::Bad(_))));
        assert!(matches!(ans(b"SSH-2.0\r\n\r\n", &caps), Err(HttpErr::Bad(_))));
        // a drip: stopped by the total deadline, though every read returns well within any per-read timeout
        let caps = HttpCaps::new(1 << 20, 1).deadline(Duration::from_millis(300));
        let t = Instant::now();
        let mut d = std::io::Read::chain(&b"HTTP/1.0 200 OK\r\n\r\n"[..], Drip(Duration::from_millis(20)));
        assert_eq!(read_http_answer(&mut d, &caps, t, &mut |_, _| false).unwrap_err(), HttpErr::Deadline(caps.deadline));
        assert!(t.elapsed() < Duration::from_secs(2));
        // a drip inside the headers
        let mut d = std::io::Read::chain(&b"HTTP/1.0 200 OK\r\nX: "[..], Drip(Duration::from_millis(20)));
        assert!(matches!(read_http_answer(&mut d, &caps, Instant::now(), &mut |_, _| false), Err(HttpErr::Deadline(_))));
    }
}
