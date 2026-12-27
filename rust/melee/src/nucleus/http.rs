//! One blocking HTTPS GET for the Nucleus browser (port of pc/platform/gw_nucleus_http.inc). Called only from the
//! nucleus worker threads, never the game thread, never during a netplay session (the engine refuses then).
//!
//! Windows: WinHTTP (the system proxy and certificate store apply). Neither WinHTTP nor curl follows a redirect: each
//! one (at most 5) comes back to `follow`, which checks it against the allow-list before it is requested (audit L9). Elsewhere: the system `curl` program (the game links no TLS library); when it is
//! missing the call fails with a message and the browser says it is offline.
//!
//! Only ssbmnucleus.net and its subdomains are contacted, over https. `MELEE_NUCLEUS_API` may name a loopback fixture
//! server (127.0.0.1 / localhost, plain http allowed) for tests. Every request carries the User-Agent the API's owner
//! asked for, naming this client: `GDMelee/<version> (GD's Melee Rust port; +https://github.com/GurekamDhillon/melee)`.
//! Timeouts (resolve 10 s, connect 10 s, send 20 s, receive 30 s) are the C client's: offline, a request fails in
//! seconds and the worker backs off; the game thread never waits on any of it.
//!
//! Every answer is read under its use case's `melee_core::inlimits::HttpCaps` (hardening): a declared Content-Length
//! over the body cap is refused before the body, a body without one (or chunked) is stopped at the cap, and the whole
//! request has a deadline, checked after every read, so a server that drips a byte every few seconds cannot hold a
//! worker past it. Linux / macOS: curl's own `--max-filesize` / `--max-time` plus this process reading curl's output
//! through a pipe under the same caps (curl is stopped at the cap or the deadline); Windows: WinHTTP's per-call
//! timeouts plus the same checks in the read loop.

use melee_core::inlimits::HttpCaps;
use std::sync::OnceLock;

#[derive(Default)]
pub struct Resp {
    /// 0: no answer (network, refused address); else the HTTP status.
    pub status: u32,
    pub body: Vec<u8>,
    pub retry_after: u32,
    pub err: String,
}

impl Resp {
    fn fail(e: impl Into<String>) -> Resp {
        Resp { status: 0, body: Vec::new(), retry_after: 0, err: e.into() }
    }
}

pub fn user_agent() -> &'static str {
    static UA: OnceLock<String> = OnceLock::new();
    UA.get_or_init(|| {
        let v = std::env::var("MELEE_VERSION").ok().filter(|v| !v.is_empty() && v.len() < 24).unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
        format!("GDMelee/{v} (GD's Melee Rust port; +https://github.com/GurekamDhillon/melee)")
    })
}

static OVERRIDE_HOST: OnceLock<String> = OnceLock::new();

/// `MELEE_NUCLEUS_API`: a loopback base the allow-list then accepts (anything else is ignored).
pub fn set_override(base: &str) {
    if let Some((host, _)) = split(base) {
        if host == "127.0.0.1" || host == "localhost" {
            let _ = OVERRIDE_HOST.set(host);
        }
    }
}

/// "https://host[:port]/path" -> (host, secure). The authority runs to the first '/', '?' or '#' (as curl and WinHTTP
/// read it); one with userinfo ('@'), a backslash, a space or a control character is refused outright, so the host
/// checked is the host contacted (review rv40 #1: "https://ssbmnucleus.net:443@169.254.169.254/" named another host
/// to curl), and a port must be digits.
pub fn split(url: &str) -> Option<(String, bool)> {
    let (rest, secure) = if let Some(r) = url.strip_prefix("https://") { (r, true) } else { (url.strip_prefix("http://")?, false) };
    let auth = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    if auth.bytes().any(|b| b == b'@' || b == b'\\' || b <= b' ' || b == 0x7f) {
        return None;
    }
    let (host, port) = auth.split_once(':').unwrap_or((auth, "0"));
    let port_ok = !port.is_empty() && port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit());
    (!host.is_empty() && host.len() < 96 && port_ok).then(|| (host.to_string(), secure))
}

pub fn host_ok(host: &str, secure: bool) -> bool {
    let s = "ssbmnucleus.net";
    if secure && (host == s || (host.len() > s.len() && host.ends_with(s) && host.as_bytes()[host.len() - s.len() - 1] == b'.')) {
        return true;
    }
    OVERRIDE_HOST.get().is_some_and(|o| o == host)
}

/// GET `url` under `caps` (`melee_core::inlimits::HTTP_NUCLEUS_*`). `progress(got, expected or 0)` after every
/// read; true abandons it.
pub fn get(url: &str, caps: &HttpCaps, progress: &mut dyn FnMut(usize, usize) -> bool) -> Resp {
    match split(url) {
        Some((h, s)) if host_ok(&h, s) => follow(url, caps, progress, &host_ok),
        _ => Resp::fail("address not allowed"),
    }
}

const MAX_REDIRECTS: usize = 5;

/// A redirect's Location against the URL it answered: absolute, or a path on the same scheme and host.
fn resolve(base: &str, loc: &str) -> Option<String> {
    let loc = loc.trim();
    if loc.starts_with("https://") || loc.starts_with("http://") {
        return Some(loc.to_string());
    }
    if !loc.starts_with('/') || loc.starts_with("//") {
        return None;
    }
    let scheme = if base.starts_with("https://") { 8 } else { 7 };
    let end = base[scheme..].find(['/', '?', '#']).map_or(base.len(), |i| scheme + i);
    Some(format!("{}{loc}", &base[..end]))
}

/// GET with redirects followed here, never by WinHTTP or curl, each one through `ok` before it is requested
/// (security audit L9), all under one deadline.
fn follow(url: &str, caps: &HttpCaps, progress: &mut dyn FnMut(usize, usize) -> bool, ok: &dyn Fn(&str, bool) -> bool) -> Resp {
    let start = std::time::Instant::now();
    let mut url = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        // no hop starts once the budget is spent (review rv40 #4): WinHTTP's watchdog would fire at once and curl would
        // be started with a zero time limit
        if start.elapsed() >= caps.deadline {
            return Resp::fail("the answer took too long");
        }
        match imp::get_once(&url, caps, start, progress, ok) {
            Ok(r) => return r,
            Err(loc) => match resolve(&url, &loc) {
                Some(next) if split(&next).is_some_and(|(h, s)| ok(&h, s)) => url = next,
                _ => return Resp::fail("redirected to an address that is not allowed"),
            },
        }
    }
    Resp::fail("too many redirects")
}

/// Slippi's public system files (slippi_menus.rs): only `raw.githubusercontent.com` over https, only under
/// `project-slippi/Ishiiruka/`. In-process on Windows (WinHTTP), so it works in the YouGame sandbox (no child
/// processes there). The caller checks the sha256.
pub fn get_slippi_sys(url: &str, caps: &HttpCaps) -> Result<Vec<u8>, String> {
    const ALLOWED: &str = "https://raw.githubusercontent.com/project-slippi/Ishiiruka/";
    if !url.starts_with(ALLOWED) || url.contains(['\'', '"', ' ', '\n', '?', '#']) {
        return Err("address not allowed".into());
    }
    let ok = |h: &str, s: bool| s && h == "raw.githubusercontent.com";
    let r = follow(url, caps, &mut |_, _| false, &ok);
    match r.status {
        200 => Ok(r.body),
        0 => Err(format!("download failed ({})", r.err)),
        c => Err(format!("download failed (HTTP {c})")),
    }
}

#[cfg(windows)]
mod imp {
    use super::Resp;
    use std::ffi::c_void;
    type H = *mut c_void;
    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(ua: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> H;
        fn WinHttpConnect(s: H, host: *const u16, port: u16, r: u32) -> H;
        fn WinHttpOpenRequest(c: H, verb: *const u16, path: *const u16, ver: *const u16, referrer: *const u16, accept: *const *const u16, flags: u32) -> H;
        fn WinHttpSendRequest(r: H, hdr: *const u16, hlen: u32, opt: *const c_void, olen: u32, total: u32, ctx: usize) -> i32;
        fn WinHttpReceiveResponse(r: H, res: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(r: H, level: u32, name: *const u16, buf: *mut c_void, len: *mut u32, index: *mut u32) -> i32;
        fn WinHttpQueryOption(h: H, opt: u32, buf: *mut c_void, len: *mut u32) -> i32;
        fn WinHttpSetOption(h: H, opt: u32, buf: *const c_void, len: u32) -> i32;
        fn WinHttpSetTimeouts(h: H, resolve: i32, connect: i32, send: i32, recv: i32) -> i32;
        fn WinHttpReadData(r: H, buf: *mut c_void, n: u32, read: *mut u32) -> i32;
        fn WinHttpCloseHandle(h: H) -> i32;
    }
    extern "system" {
        fn GetLastError() -> u32;
    }
    const QUERY_STATUS_CODE: u32 = 19;
    const QUERY_CONTENT_LENGTH: u32 = 5;
    const QUERY_RETRY_AFTER: u32 = 36;
    const QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const QUERY_LOCATION: u32 = 33;
    const QUERY_CONTENT_ENCODING: u32 = 29;
    const OPTION_URL: u32 = 34;
    const OPTION_DISABLE_FEATURE: u32 = 63;
    const DISABLE_REDIRECTS: u32 = 0x2;
    const OPTION_DECOMPRESSION: u32 = 118;
    const FLAG_SECURE: u32 = 0x0080_0000;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct Handles([H; 3], std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Drop for Handles {
        fn drop(&mut self) {
            for (i, h) in self.0.iter().enumerate().rev() {
                // the request handle was already closed by the watchdog when the flag is set
                if !h.is_null() && !(i == 2 && self.1.load(std::sync::atomic::Ordering::SeqCst)) {
                    unsafe { WinHttpCloseHandle(*h) };
                }
            }
        }
    }

    /// Closes the request handle when the total deadline passes, which makes any blocked WinHTTP call (send, wait
    /// for the headers, a read) return at once. WinHTTP's own timeouts are per operation, so a server that drips
    /// bytes would otherwise hold us far past the deadline. Dropping it stops the watcher (and joins it).
    struct Watchdog(std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>, Option<std::thread::JoinHandle<()>>);
    impl Watchdog {
        fn start(req: H, deadline: std::time::Duration, fired: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Watchdog {
            let st = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
            let (st2, rq) = (st.clone(), req as usize);
            let th = std::thread::spawn(move || {
                let (m, cv) = &*st2;
                let end = std::time::Instant::now() + deadline;
                let mut done = m.lock().unwrap();
                while !*done {
                    let now = std::time::Instant::now();
                    if now >= end {
                        fired.store(true, std::sync::atomic::Ordering::SeqCst);
                        unsafe { WinHttpCloseHandle(rq as H) };
                        return;
                    }
                    done = cv.wait_timeout(done, end - now).unwrap().0;
                }
            });
            Watchdog(st, Some(th))
        }
    }
    impl Drop for Watchdog {
        fn drop(&mut self) {
            *self.0 .0.lock().unwrap() = true;
            self.0 .1.notify_all();
            if let Some(t) = self.1.take() {
                let _ = t.join();
            }
        }
    }

    fn num(req: H, q: u32) -> Option<u32> {
        let mut v = 0u32;
        let mut sz = 4u32;
        (unsafe { WinHttpQueryHeaders(req, q | QUERY_FLAG_NUMBER, std::ptr::null(), &mut v as *mut u32 as *mut c_void, &mut sz, std::ptr::null_mut()) } != 0).then_some(v)
    }

    /// A header read as text, parsed as a whole number of seconds (Retry-After is not a plain number to WinHTTP).
    fn text_num(req: H, q: u32) -> Option<u32> {
        let mut buf = [0u16; 64];
        let mut sz = (buf.len() * 2) as u32;
        if unsafe { WinHttpQueryHeaders(req, q, std::ptr::null(), buf.as_mut_ptr() as *mut c_void, &mut sz, std::ptr::null_mut()) } == 0 {
            return None;
        }
        String::from_utf16_lossy(&buf[..(sz as usize / 2).min(buf.len())]).trim_matches(|c: char| !c.is_ascii_digit()).parse().ok()
    }

    /// A header as text (the Location of a redirect).
    fn text(req: H, q: u32) -> Option<String> {
        let mut buf = vec![0u16; 2048];
        let mut sz = (buf.len() * 2) as u32;
        if unsafe { WinHttpQueryHeaders(req, q, std::ptr::null(), buf.as_mut_ptr() as *mut c_void, &mut sz, std::ptr::null_mut()) } == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..(sz as usize / 2).min(buf.len())]).trim_end_matches('\0').to_string())
    }

    /// One request; Err(Location) for a redirect, which is not followed here (super::follow does).
    pub fn get_once(url: &str, caps: &super::HttpCaps, start: std::time::Instant, progress: &mut dyn FnMut(usize, usize) -> bool, ok: &dyn Fn(&str, bool) -> bool) -> Result<Resp, String> {
        let max = caps.max_body;
        let secure = url.starts_with("https://");
        let rest = &url[if secure { 8 } else { 7 }..];
        let hend = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (hostport, path) = (&rest[..hend], if hend < rest.len() { &rest[hend..] } else { "/" });
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) => match p.parse::<u16>() {
                Ok(p) => (h, p),
                Err(_) => return Ok(Resp::fail("bad address")),
            },
            None => (hostport, if secure { 443 } else { 80 }),
        };
        let fired = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let late = || start.elapsed() > caps.deadline || fired.load(std::sync::atomic::Ordering::SeqCst);
        let mut hs = Handles([std::ptr::null_mut(); 3], fired.clone());
        unsafe {
            let ua = w(super::user_agent());
            hs.0[0] = WinHttpOpen(ua.as_ptr(), 4 /* automatic proxy */, std::ptr::null(), std::ptr::null(), 0);
            if hs.0[0].is_null() {
                hs.0[0] = WinHttpOpen(ua.as_ptr(), 0 /* default proxy */, std::ptr::null(), std::ptr::null(), 0);
            }
            if hs.0[0].is_null() {
                return Ok(Resp::fail(format!("cannot start WinHTTP ({})", GetLastError())));
            }
            // no single wait past the deadline either
            let left = caps.deadline.saturating_sub(start.elapsed());
            let ms = |c: i32| c.min(left.as_millis().min(i32::MAX as u128) as i32).max(1);
            WinHttpSetTimeouts(hs.0[0], ms(10000), ms(10000), ms(20000), ms(30000));
            let dec: u32 = 3; // WINHTTP_DECOMPRESSION_FLAG_ALL
            WinHttpSetOption(hs.0[0], OPTION_DECOMPRESSION, &dec as *const u32 as *const c_void, 4);
            hs.0[1] = WinHttpConnect(hs.0[0], w(host).as_ptr(), port, 0);
            if !hs.0[1].is_null() {
                hs.0[2] = WinHttpOpenRequest(hs.0[1], w("GET").as_ptr(), w(path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), if secure { FLAG_SECURE } else { 0 });
            }
            let req = hs.0[2];
            if req.is_null() {
                return Ok(Resp::fail(format!("cannot open the request ({})", GetLastError())));
            }
            // redirects come back to get(), which checks each address before it is requested
            if WinHttpSetOption(req, OPTION_DISABLE_FEATURE, &DISABLE_REDIRECTS as *const u32 as *const c_void, 4) == 0 {
                return Ok(Resp::fail(format!("cannot turn off redirects ({})", GetLastError())));
            }
            // the handle setup may have used the rest of the budget: never send with a watchdog already due (review
            // rv43 #2)
            let left = caps.deadline.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Ok(Resp::fail("the answer took too long"));
            }
            let _dog = Watchdog::start(req, left, fired.clone());
            if WinHttpSendRequest(req, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(req, std::ptr::null_mut()) == 0 {
                if late() {
                    return Ok(Resp::fail("the answer took too long"));
                }
                return Ok(Resp::fail(format!("no answer ({})", GetLastError())));
            }
            // the final address after redirects must still be one we allow
            let mut fin = [0u16; 1200];
            let mut fl = (fin.len() * 2) as u32;
            if WinHttpQueryOption(req, OPTION_URL, fin.as_mut_ptr() as *mut c_void, &mut fl) != 0 {
                let f = String::from_utf16_lossy(&fin[..(fl as usize / 2).min(fin.len())]);
                let f = f.trim_end_matches('\0');
                if !super::split(f).is_some_and(|(h, s)| ok(&h, s)) {
                    return Ok(Resp::fail("redirected to an address that is not allowed"));
                }
            }
            let Some(status) = num(req, QUERY_STATUS_CODE) else { return Ok(Resp::fail("no status")) };
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                return match text(req, QUERY_LOCATION) {
                    Some(l) if !l.is_empty() => Err(l),
                    _ => Ok(Resp::fail("a redirect without an address")),
                };
            }
            let retry_after = text_num(req, QUERY_RETRY_AFTER).unwrap_or(0);
            let expect = num(req, QUERY_CONTENT_LENGTH).unwrap_or(0) as usize;
            // a declared length over the cap: refused before any of the body is read
            if expect > max {
                return Ok(Resp::fail(format!("answer is larger than allowed ({expect} bytes declared)")));
            }
            let mut body: Vec<u8> = Vec::new();
            let mut buf = vec![0u8; 65536];
            loop {
                if late() {
                    return Ok(Resp::fail("the answer took too long"));
                }
                let mut got = 0u32;
                // never more than one byte past the cap
                let room = (max + 1 - body.len().min(max)).min(buf.len()) as u32;
                if WinHttpReadData(req, buf.as_mut_ptr() as *mut c_void, room, &mut got) == 0 {
                    return Ok(Resp::fail(if late() { "the answer took too long".to_string() } else { format!("connection lost ({})", GetLastError()) }));
                }
                if got == 0 {
                    break;
                }
                body.extend_from_slice(&buf[..got as usize]);
                if body.len() > max {
                    return Ok(Resp::fail("answer is larger than allowed"));
                }
                if progress(body.len(), expect) {
                    return Ok(Resp::fail("stopped"));
                }
            }
            if late() {
                return Ok(Resp::fail("the answer took too long"));
            }
            // WinHTTP takes a connection that closes early for the end of the answer. The length of a packed answer is not
            // that of the body, which is unpacked by now
            if body.len() < expect && text(req, QUERY_CONTENT_ENCODING).is_none() {
                return Ok(Resp::fail(format!("the answer broke off ({} of {expect} bytes)", body.len())));
            }
            Ok(Resp { status, body, retry_after, err: String::new() })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{HttpCaps, Resp};
    use std::io::Read;
    use std::time::Instant;

    /// The system curl. Its body comes through a pipe, read here under `caps`: curl refuses a declared length over the
    /// cap (`--max-filesize`, before the body) and stops at the deadline (`--max-time`); this side stops curl at one
    /// byte past the cap whatever curl does (a body without a length) and at the deadline (checked after every read).
    /// Redirects are not followed by curl: a 3xx comes back as Err(Location) for super::follow to check first.
    pub fn get_once(url: &str, caps: &HttpCaps, start: Instant, progress: &mut dyn FnMut(usize, usize) -> bool, ok: &dyn Fn(&str, bool) -> bool) -> Result<Resp, String> {
        if url.contains(['\'', '\n']) {
            return Ok(Resp::fail("address not allowed"));
        }
        let max = caps.max_body;
        let dir = std::env::temp_dir();
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let hdr = dir.join(format!("gd-nucleus-{}-{}.hdr", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let secs = format!("{:.3}", caps.deadline.saturating_sub(start.elapsed()).as_secs_f64().max(0.001));
        let child = std::process::Command::new("curl")
            .args(["-sS", "-N", "--max-time", &secs, "--connect-timeout", "10", "--max-filesize", &max.to_string(), "--proto", "=https,http", "-A", super::user_agent(), "-D"])
            .arg(&hdr)
            .args(["-o", "-", "-w", "%{stderr}\ngd-nucleus %{http_code} %{url_effective}\n", url])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn();
        let Ok(mut child) = child else { return Ok(Resp::fail("curl is not available")) };
        let mut out = child.stdout.take().expect("piped");
        let mut body: Vec<u8> = Vec::new();
        let mut buf = vec![0u8; 64 << 10];
        let mut stop: Option<String> = None;
        loop {
            if start.elapsed() > caps.deadline {
                stop = Some("the answer took too long".into());
                break;
            }
            let room = (max + 1 - body.len().min(max)).min(buf.len());
            match out.read(&mut buf[..room]) {
                Ok(0) => break,
                Ok(n) => body.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    stop = Some(format!("reading curl: {e}"));
                    break;
                }
            }
            if body.len() > max {
                stop = Some("answer is larger than allowed".into());
                break;
            }
            if progress(body.len(), 0) {
                stop = Some("stopped".into());
                break;
            }
            if start.elapsed() > caps.deadline {
                stop = Some("the answer took too long".into());
                break;
            }
        }
        if stop.is_some() {
            let _ = child.kill();
        }
        drop(out);
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            // curl's own messages and the -w line: small, but capped all the same
            let _ = (&mut e).take(64 << 10).read_to_string(&mut err);
        }
        let status = child.wait();
        let head = melee_core::inlimits::read_capped(&hdr, 4 * caps.max_head).ok();
        let _ = std::fs::remove_file(&hdr);
        if let Some(why) = stop {
            return Ok(Resp::fail(why));
        }
        let w = err.lines().rev().find_map(|l| l.strip_prefix("gd-nucleus ")).unwrap_or("").to_string();
        let mut it = w.split_whitespace();
        let code: u32 = it.next().and_then(|c| c.parse().ok()).unwrap_or(0);
        let fin = it.next().unwrap_or("");
        let curl_exit = status.ok().and_then(|s| s.code());
        if code > 0 && !fin.is_empty() && !super::split(fin).is_some_and(|(h, s)| ok(&h, s)) {
            return Ok(Resp::fail("redirected to an address that is not allowed"));
        }
        match curl_exit {
            Some(0) => {}
            // CURLE_FILESIZE_EXCEEDED: the declared length was over the cap
            Some(63) => return Ok(Resp::fail("answer is larger than allowed (declared)")),
            // CURLE_OPERATION_TIMEDOUT
            Some(28) => return Ok(Resp::fail("the answer took too long")),
            _ if code == 0 => return Ok(Resp::fail("no answer (is curl installed?)")),
            Some(c) => return Ok(Resp::fail(format!("download failed (curl {c}): {}", err.lines().find(|l| !l.is_empty() && !l.starts_with("gd-nucleus")).unwrap_or("").chars().take(120).collect::<String>()))),
            None => return Ok(Resp::fail("curl was stopped")),
        }
        // a header block past the cap: refused
        let Some(head) = head else { return Ok(Resp::fail("the answer's headers are too large")) };
        let ra = String::from_utf8_lossy(&head).lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("retry-after:").and_then(|v| v.trim().parse().ok())).unwrap_or(0);
        if matches!(code, 301 | 302 | 303 | 307 | 308) {
            let loc = String::from_utf8_lossy(&head).lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim().eq_ignore_ascii_case("location").then(|| v.trim().to_string())
            });
            return match loc {
                Some(l) if !l.is_empty() => Err(l),
                _ => Ok(Resp::fail("a redirect without an address")),
            };
        }
        Ok(Resp { status: code, body, retry_after: ra, err: String::new() })
    }
}

#[cfg(test)]
mod tests {
    use crate::http_mock::{serve, Bad};
    use melee_core::inlimits::{HttpCaps, HTTP_NUCLEUS_API, HTTP_NUCLEUS_FILE, HTTP_NUCLEUS_PIC, HTTP_SLIPPI_SYS};
    use std::time::{Duration, Instant};

    fn have_curl() -> bool {
        cfg!(windows) || std::process::Command::new("curl").arg("--version").output().is_ok_and(|o| o.status.success())
    }
    fn fetch(a: std::net::SocketAddr, caps: &HttpCaps) -> super::Resp {
        // the loopback mock only (the allow-list check here accepts 127.0.0.1 alone)
        super::follow(&format!("http://{a}/x"), caps, &mut |_, _| false, &|h, _| h == "127.0.0.1")
    }

    /// The three HTTP caps on the Nucleus / Slippi-system-file fetch (API, picture, mod file and Slippi caps), each
    /// against a loopback server that misbehaves (http_mock.rs).
    #[test]
    fn nucleus_http_caps() {
        if !have_curl() {
            eprintln!("skipped: no curl");
            return;
        }
        for caps in [HTTP_NUCLEUS_API, HTTP_NUCLEUS_PIC, HTTP_SLIPPI_SYS] {
            // a declared length over the cap: refused on the header (the held-open body is never waited for)
            let (a, _t) = serve(Bad::Declared(caps.max_body as u64 + 1));
            let t = Instant::now();
            let r = fetch(a, &caps);
            assert_eq!(r.status, 0);
            assert!(r.err.contains("larger than allowed"), "{}", r.err);
            assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
            // no length (close-delimited, then chunked), running over: stopped at the cap
            for chunked in [false, true] {
                let (a, t) = serve(Bad::Endless { chunked });
                let r = fetch(a, &caps);
                assert!(r.err.contains("larger than allowed"), "{}", r.err);
                assert!(r.body.is_empty());
                assert!(t.join().unwrap() < 4 * caps.max_body as u64 + (16 << 20), "the server was stopped");
            }
        }
        // a mod file's cap: declared over it
        let caps = HTTP_NUCLEUS_FILE.body(1 << 20);
        let (a, _t) = serve(Bad::Declared(caps.max_body as u64 + 1));
        assert!(fetch(a, &caps).err.contains("larger than allowed"));
        // a slow drip (a byte every 100 ms): the total deadline stops it, not the per-read timeouts
        for caps in [HTTP_NUCLEUS_API, HTTP_NUCLEUS_FILE, HTTP_SLIPPI_SYS] {
            let caps = caps.deadline(Duration::from_millis(1500));
            let (a, _t) = serve(Bad::Drip(Duration::from_millis(100)));
            let t = Instant::now();
            let r = fetch(a, &caps);
            assert!(r.err.contains("too long"), "{}", r.err);
            assert!(t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
        }
        // a well-behaved answer still arrives
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        let th = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut s, _) = l.accept().unwrap();
            let mut b = [0u8; 4096];
            let _ = s.read(&mut b);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nRetry-After: 7\r\nConnection: close\r\n\r\nhello");
        });
        let r = fetch(a, &HTTP_NUCLEUS_API);
        th.join().unwrap();
        assert_eq!((r.status, r.body.as_slice(), r.retry_after, r.err.as_str()), (200, &b"hello"[..], 7, ""));
    }

    #[test]
    fn half_an_answer_is_none() {
        let (a, th) = answers(vec!["HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\nhalf"]);
        let r = fetch(a, &HTTP_NUCLEUS_FILE);
        th.join().unwrap();
        assert!(r.status == 0 && !r.err.is_empty(), "{} {}", r.status, r.err);
    }

    /// A loopback server answering each connection with the next of `answers`; returns its address and how many
    /// requests it served once it is done.
    fn answers(answers: Vec<&'static str>) -> (std::net::SocketAddr, std::thread::JoinHandle<usize>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(false).unwrap();
        let a = l.local_addr().unwrap();
        let th = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let mut n = 0;
            for ans in answers {
                l.set_nonblocking(true).unwrap();
                let t = Instant::now();
                let mut s = loop {
                    match l.accept() {
                        Ok((s, _)) => break s,
                        Err(_) if t.elapsed() < Duration::from_secs(3) => std::thread::sleep(Duration::from_millis(5)),
                        Err(_) => return n,
                    }
                };
                s.set_nonblocking(false).unwrap();
                let mut b = [0u8; 4096];
                let _ = s.read(&mut b);
                let _ = s.write_all(ans.as_bytes());
                n += 1;
            }
            n
        });
        (a, th)
    }

    /// Redirects are followed by hand, each checked before it is requested (security audit L9): one off the allow-list
    /// is refused without a request to it; one to an allowed path is followed.
    #[test]
    fn redirects_are_checked_before_they_are_followed() {
        if !have_curl() {
            eprintln!("skipped: no curl");
            return;
        }
        let (a, th) = answers(vec!["HTTP/1.1 302 Found\r\nLocation: http://not-allowed.invalid/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"]);
        let r = fetch(a, &HTTP_NUCLEUS_API);
        assert!(r.err.contains("not allowed"), "{}", r.err);
        assert_eq!(th.join().unwrap(), 1);
        let (a, th) = answers(vec![
            "HTTP/1.1 301 Moved\r\nLocation: /y\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
        ]);
        let r = fetch(a, &HTTP_NUCLEUS_API);
        assert_eq!((r.status, r.body.as_slice(), r.err.as_str()), (200, &b"ok"[..], ""));
        assert_eq!(th.join().unwrap(), 2);
        assert_eq!(super::resolve("https://h.example:8/a/b?c", "/z").as_deref(), Some("https://h.example:8/z"));
        assert_eq!(super::resolve("https://h.example/a", "//evil/x"), None);
        assert_eq!(super::resolve("https://h.example/a", "rel"), None);
    }

    /// A spent budget starts no hop (review rv40 #4): the server is never contacted.
    #[test]
    fn no_hop_past_the_deadline() {
        let (a, th) = answers(vec!["HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"]);
        let r = fetch(a, &HTTP_NUCLEUS_API.deadline(Duration::ZERO));
        assert!(r.err.contains("too long"), "{}", r.err);
        assert_eq!(th.join().unwrap(), 0, "no request once the deadline has passed");
    }

    /// Userinfo in the authority is refused (review rv40 #1): curl reads "allowed.host:443@other" as user
    /// "allowed.host", password "443", host "other". A redirect to such an address is refused without a request to it.
    #[test]
    fn userinfo_is_refused() {
        use super::split;
        for bad in [
            "https://ssbmnucleus.net:443@169.254.169.254/latest",
            "https://ssbmnucleus.net@evil.example/",
            "https://raw.githubusercontent.com:x@[::1]/",
            "https://a@ssbmnucleus.net/",
            "https://ssbmnucleus.net\\@evil.example/",
            "https://ssbmnucleus.net :443/",
            "https://ssbmnucleus.net:/",
            "https://ssbmnucleus.net:44x/",
            "https:///x",
        ] {
            assert_eq!(split(bad), None, "{bad}");
        }
        assert_eq!(split("https://ssbmnucleus.net/x?a@b#c@d"), Some(("ssbmnucleus.net".into(), true)));
        assert_eq!(split("https://api.ssbmnucleus.net:443/x"), Some(("api.ssbmnucleus.net".into(), true)));
        assert_eq!(split("http://127.0.0.1:8080"), Some(("127.0.0.1".into(), false)));
        let r = super::get("https://ssbmnucleus.net:443@127.0.0.1/", &HTTP_NUCLEUS_API, &mut |_, _| false);
        assert!(r.err.contains("not allowed"), "{}", r.err);
        if !have_curl() {
            return;
        }
        let (a, th) = answers(vec!["HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1@127.0.0.1/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"]);
        let r = fetch(a, &HTTP_NUCLEUS_API);
        assert!(r.err.contains("not allowed"), "{}", r.err);
        assert_eq!(th.join().unwrap(), 1);
    }
}
