//! The melee.rs ladder API over HTTP/1.0 (moved from the game's `ladder_api.rs`): the signed-in calls ([`call`],
//! [`call_raw`]), the replay upload ([`upload`]), and the one-GET reader of the melee:// screens ([`get`], [`lines`]),
//! built on the pieces the replay download uses (`crate::https::connect`, an HTTP/1.0 GET, `crate::json::Json`).
//!
//! * `recap/<share_id>`  -> `GET https://melee.rs/ladder/api/recaps/<share_id>`
//! * `ladder/set/mrs:<id>` -> `GET https://melee.rs/ladder/api/sets/<id>` (the endpoint name is this client's guess:
//!   docs/rust-port/notes/melee-links.md says so; the ids are `[A-Za-z0-9_-]` only, so they go into the path as-is).
//!   Those two paths are made from the melee:// link types in the game (`melee`'s `ladder_api::recap_path` /
//!   `set_path`), not here.
//!
//! The answer is untrusted: read under the shared `crate::inlimits::HTTP_LADDER` caps (a declared length over
//! [`MAX_BODY`] refused before the body, a body without one stopped at it, headers within `HTTP_MAX_HEAD`, the whole
//! request within 30 s however slowly the server sends), status 200 only (no redirects), nesting within the shared
//! `crate::inlimits::JSON_MAX_DEPTH` (the parser checks it), and what is shown is capped in lines and characters with control characters removed.
//! Needs a `real-net` build (TLS); without it nothing is resolved or contacted. `MELEE_LADDER_API_LOOPBACK=<port>`
//! sends the request as plain HTTP to 127.0.0.1:<port> instead (the tests' mock server; never another host).
use crate::json::Json;
use std::io::{Read, Write};
use std::time::Duration;

pub const HOST: &str = "melee.rs";
/// The largest answer read (the shared cap's).
pub const MAX_BODY: usize = crate::inlimits::HTTP_LADDER.max_body;
/// Lines a screen shows at most, and characters per line.
pub const MAX_LINES: usize = 14;
pub const MAX_COLS: usize = 70;
/// Connect timeout and per-read timeout (the whole request is under the cap's deadline too).
const TIMEOUT: Duration = Duration::from_secs(15);

/// The configured ladder base: `https://melee.rs` (port 443), or `http://127.0.0.1:<port>` under
/// `MELEE_LADDER_API_LOOPBACK=<port>` (the tests' mock; never another host). Everything the game fetches or connects
/// to for the ladder is on this one host and port (ladder_relay.rs checks the relay URL against it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Base {
    /// https / wss (else the loopback mock's plain http / ws)
    pub secure: bool,
    pub host: String,
    pub port: u16,
}

impl Base {
    /// melee.rs itself.
    pub fn real() -> Base {
        Base { secure: true, host: HOST.into(), port: 443 }
    }
    /// HTTP Host header. Keep the port for custom HTTPS origins.
    fn authority(&self) -> std::borrow::Cow<'_, str> {
        if self.secure && self.port != 443 {
            return format!("{}:{}", self.host, self.port).into();
        }
        self.host.as_str().into()
    }

    /// A loopback mock at 127.0.0.1:`port` (tests).
    pub fn loopback(port: u16) -> Base {
        Base { secure: false, host: "127.0.0.1".into(), port }
    }
}

/// The site host built in (set at build time for an owner / release build, as `ladder_auth`'s issuer and client id:
/// `MELEE_LADDER_API_HOST` in the build's environment); the run's environment wins over it.
const BUILT_API_HOST: Option<&str> = option_env!("MELEE_LADDER_API_HOST");

/// A host name as the base takes it (letters, digits, `.` and `-`).
fn host_ok(h: &str) -> bool {
    !h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

static SERVER: std::sync::OnceLock<Base> = std::sync::OnceLock::new();

/// Parse a hostname or HTTPS origin for the player's ladder server.
pub fn server_address(address: &str) -> Result<Base, String> {
    let address = address.trim();
    let address = address.strip_prefix("https://").unwrap_or(address).trim_end_matches('/');
    let (host, port) = match address.split_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().ok().filter(|p| *p != 0).ok_or("invalid server port")?),
        None => (address, 443),
    };
    if host.len() > 253 || !host_ok(host) || !host.contains('.') || host.parse::<std::net::Ipv4Addr>().is_ok()
        || !host.split('.').all(|label| !label.is_empty() && label.len() <= 63
            && !label.starts_with('-') && !label.ends_with('-'))
    {
        return Err("enter a DNS hostname or an HTTPS origin".into());
    }
    Ok(Base { secure: true, host: host.to_ascii_lowercase(), port })
}

pub fn select_server(server: Base) {
    let _ = SERVER.set(server);
}

pub fn selected_server() -> Option<&'static Base> {
    SERVER.get()
}

/// The ladder base of this process (see [`Base`]): `MELEE_LADDER_API_LOOPBACK=<port>` (tests), else
/// `MELEE_LADDER_API_HOST=<host>` (a staging site, https only), else the built-in host, else melee.rs.
pub fn base() -> Base {
    if let Some(server) = selected_server() {
        return server.clone();
    }
    if let Some(port) = std::env::var("MELEE_LADDER_API_LOOPBACK").ok().and_then(|p| p.parse::<u16>().ok()) {
        return Base::loopback(port);
    }
    let host = std::env::var("MELEE_LADDER_API_HOST").ok().map(|h| h.trim().to_string()).filter(|h| host_ok(h)).or_else(|| BUILT_API_HOST.map(str::trim).filter(|h| host_ok(h)).map(str::to_string));
    match host {
        Some(host) => Base { secure: true, host: host.to_ascii_lowercase(), port: 443 },
        None => Base::real(),
    }
}

/// The User-Agent of every ladder API and token request the game makes (the melee:// GET says `melee-links/1`).
pub const USER_AGENT: &str = "melee-ladder/1";

/// [`USER_AGENT`] with a caller's tag: `melee-ladder/1 (<suffix>)`, e.g. `melee-ladder/1 (mu-plugin)`. The suffix keeps
/// printable ASCII only, without parentheses, at most 64 characters; an empty one gives plain [`USER_AGENT`].
pub fn user_agent(suffix: &str) -> String {
    let s: String = suffix.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').filter(|c| *c != '(' && *c != ')').take(64).collect();
    let s = s.trim();
    if s.is_empty() {
        USER_AGENT.to_string()
    } else {
        format!("{USER_AGENT} ({s})")
    }
}

/// One ladder API call as the signed-in game (ladder_client.rs): `method` `path` with `Authorization: Bearer`, an
/// optional JSON body. Returns the status and the parsed body (`None` when empty, e.g. 204). Redirects are not
/// followed; the token never appears in an error.
pub fn call(base: &Base, method: &str, path: &str, bearer: &str, body: Option<&str>) -> Result<(u16, Option<Json>), String> {
    let body = body.unwrap_or("");
    let ctype = if body.is_empty() { "" } else { "application/json" };
    call_raw(base, method, path, bearer, ctype, &[], body.as_bytes())
}

/// [`call`] with any body (`ctype` empty: none sent) and extra request headers (lines with a line break are dropped).
pub fn call_raw(base: &Base, method: &str, path: &str, bearer: &str, ctype: &str, headers: &[(&str, String)], body: &[u8]) -> Result<(u16, Option<Json>), String> {
    request(USER_AGENT, false, base, method, path, bearer, ctype, headers, body)
}

/// An agent as sent: printable ASCII and spaces, at most 100 bytes, else plain [`USER_AGENT`].
pub(crate) fn wire_agent(agent: &str) -> &str {
    if !agent.is_empty() && agent.len() <= 100 && agent.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
        agent
    } else {
        USER_AGENT
    }
}

/// [`call_raw`] with its own User-Agent (`agent`: [`USER_AGENT`] or a [`user_agent`]; anything but printable ASCII
/// makes it plain [`USER_AGENT`]). Otherwise the same as [`call_raw`].
#[allow(clippy::too_many_arguments)]
pub fn call_raw_as(agent: &str, base: &Base, method: &str, path: &str, bearer: &str, ctype: &str, headers: &[(&str, String)], body: &[u8]) -> Result<(u16, Option<Json>), String> {
    request(wire_agent(agent), false, base, method, path, bearer, ctype, headers, body)
}

/// [`call_raw_as`], except that a 4xx whose body is not JSON (a proxy's HTML 401, 403, 404) is the answer
/// `(status, None)`, not an error, so a 401 still counts as one (the [`crate::client::Client`]'s calls). The game's
/// [`call`] / [`call_raw`] keep treating it as an error.
#[allow(clippy::too_many_arguments)]
pub fn call_status_as(agent: &str, base: &Base, method: &str, path: &str, bearer: &str, ctype: &str, headers: &[(&str, String)], body: &[u8]) -> Result<(u16, Option<Json>), String> {
    request(wire_agent(agent), true, base, method, path, bearer, ctype, headers, body)
}

#[allow(clippy::too_many_arguments)]
fn request(agent: &str, keep_4xx: bool, base: &Base, method: &str, path: &str, bearer: &str, ctype: &str, headers: &[(&str, String)], body: &[u8]) -> Result<(u16, Option<Json>), String> {
    let start = std::time::Instant::now();
    let caps = crate::inlimits::HTTP_LADDER;
    let mut s: Box<dyn crate::https::Stream> = if base.secure {
        crate::https::connect(&base.host, base.port, TIMEOUT)?
    } else {
        let ip: std::net::Ipv4Addr = base.host.parse().map_err(|_| "the plain-http ladder base must be 127.0.0.1".to_string())?;
        if !ip.is_loopback() {
            return Err("the plain-http ladder base must be 127.0.0.1".into());
        }
        let t = std::net::TcpStream::connect_timeout(&(ip, base.port).into(), TIMEOUT).map_err(|e| format!("loopback ladder API: {}", e.kind()))?;
        t.set_read_timeout(Some(TIMEOUT)).map_err(|e| e.to_string())?;
        Box::new(t)
    };
    let ctype = if ctype.is_empty() { String::new() } else { format!("Content-Type: {ctype}\r\n") };
    let extra: String = headers.iter().filter(|(k, v)| !k.contains(['\r', '\n']) && !v.contains(['\r', '\n'])).map(|(k, v)| format!("{k}: {v}\r\n")).collect();
    let head = format!(
        "{method} {path} HTTP/1.0\r\nHost: {}\r\nUser-Agent: {agent}\r\nAccept: application/json\r\nAuthorization: Bearer {bearer}\r\n{ctype}{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
        base.authority(),
        body.len()
    );
    s.write_all(head.as_bytes()).and_then(|()| s.write_all(body)).map_err(|e| format!("{}: {}", base.host, e.kind()))?;
    let a = crate::inlimits::read_http_answer(&mut s, &caps, start, &mut |_, _| false).map_err(|e| format!("{}: {e}", base.host))?;
    let j = if a.body.iter().all(|b| b.is_ascii_whitespace()) {
        None
    } else if keep_4xx && (400..500).contains(&a.status) {
        // a 4xx that is not JSON (a proxy's HTML 401, 403, 404): its status is the answer, its body is not read
        parse(&a.body).ok()
    } else {
        Some(parse(&a.body)?)
    };
    Ok((a.status, j))
}

/// A ladder base's stream: https, or the plain loopback mock (tests).
fn open(base: &Base) -> Result<Box<dyn crate::https::Stream>, String> {
    if base.secure {
        return crate::https::connect(&base.host, base.port, TIMEOUT);
    }
    let ip: std::net::Ipv4Addr = base.host.parse().map_err(|_| "the plain-http ladder base must be 127.0.0.1".to_string())?;
    if !ip.is_loopback() {
        return Err("the plain-http ladder base must be 127.0.0.1".into());
    }
    let t = std::net::TcpStream::connect_timeout(&(ip, base.port).into(), TIMEOUT).map_err(|e| format!("loopback ladder API: {}", e.kind()))?;
    t.set_read_timeout(Some(TIMEOUT)).map_err(|e| e.to_string())?;
    Ok(Box::new(t))
}

/// [`call`] for a fire-and-retry post (the game's skin report, skins everywhere Task 8): the status, the Retry-After
/// seconds when the answer has them, and the body's error `code`; Err = no answer. The token never appears in an error.
pub fn call_answer(base: &Base, method: &str, path: &str, bearer: &str, body: Option<&str>) -> Result<(u16, Option<u32>, Option<String>), String> {
    let body = body.unwrap_or("");
    let start = std::time::Instant::now();
    let caps = crate::inlimits::HTTP_LADDER;
    let mut s = open(base)?;
    let ctype = if body.is_empty() { "" } else { "Content-Type: application/json\r\n" };
    let head = format!(
        "{method} {path} HTTP/1.0\r\nHost: {}\r\nUser-Agent: melee-ladder/1\r\nAccept: application/json\r\nAuthorization: Bearer {bearer}\r\n{ctype}Content-Length: {}\r\nConnection: close\r\n\r\n",
        base.authority(),
        body.len()
    );
    s.write_all(head.as_bytes()).and_then(|()| s.write_all(body.as_bytes())).map_err(|e| format!("{}: {}", base.host, e.kind()))?;
    let a = crate::inlimits::read_http_answer(&mut s, &caps, start, &mut |_, _| false).map_err(|e| format!("{}: {e}", base.host))?;
    let retry = a.header("Retry-After").and_then(|v| v.trim().parse::<u32>().ok());
    let code = parse(&a.body).ok().and_then(|j| j.get("code").and_then(Json::str).map(|c| clean(c, 40)));
    Ok((a.status, retry, code))
}

/// A public GET (no token): the status and the body as text (the game's skin approved list, skins everywhere Task 9).
pub fn get_text(base: &Base, path: &str) -> Result<(u16, String), String> {
    let start = std::time::Instant::now();
    let caps = crate::inlimits::HTTP_LADDER;
    let mut s = open(base)?;
    let head = format!("GET {path} HTTP/1.0\r\nHost: {}\r\nUser-Agent: melee-ladder/1\r\nAccept: application/json\r\nConnection: close\r\n\r\n", base.authority());
    s.write_all(head.as_bytes()).map_err(|e| format!("{}: {}", base.host, e.kind()))?;
    let a = crate::inlimits::read_http_answer(&mut s, &caps, start, &mut |_, _| false).map_err(|e| format!("{}: {e}", base.host))?;
    Ok((a.status, String::from_utf8_lossy(&a.body).into_owned()))
}

/// How long a replay upload may take (Dec 8: the route from some homes to the VPS runs at ~100 KB/s per connection, the
/// laptop got 28 KB/s; a 2 MB .slp under the ladder answer's 30 s total always failed). A connect timeout, a stall
/// timeout (no body byte taken by the socket for that long), and a ceiling that grows with the size, never a fixed
/// total: `base` + size at `floor_bps`. The answer, after the body, waits until the ceiling (at least a stall): the
/// socket's send buffer may still be draining to a slow route when the last write returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadPolicy {
    pub connect: Duration,
    pub stall: Duration,
    pub base: Duration,
    pub floor_bps: u64,
}

/// The ladder's replay upload policy: 10 s connect, 30 s stall, 30 s + size at 16 KB/s.
pub const UPLOAD: UploadPolicy = UploadPolicy { connect: Duration::from_secs(10), stall: Duration::from_secs(30), base: Duration::from_secs(30), floor_bps: 16 << 10 };

impl UploadPolicy {
    /// The longest an upload of `bytes` may take, connect to answer.
    pub fn ceiling(&self, bytes: usize) -> Duration {
        self.base + Duration::from_secs_f64(bytes as f64 / self.floor_bps.max(1) as f64)
    }
}

/// An upload's answer: the status, the raw body (a 4xx's refusal is logged as it came, JSON or not), what was sent and
/// how long it took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uploaded {
    pub status: u16,
    pub body: Vec<u8>,
    pub bytes: usize,
    pub elapsed: Duration,
}

/// An upload's error when `stop` said so (a fight started: no network then).
pub const UPLOAD_STOPPED: &str = "stopped";

/// POST `body` to `path` under `p` (the ladder's replay upload; [`UploadPolicy`]). The body goes in 16 KB writes,
/// each bounded by the stall timeout, the whole by the size's ceiling; `stop` is asked between writes (true: the
/// upload ends with [`UPLOAD_STOPPED`]). Runs on the caller's thread: never the game's.
pub fn upload(base: &Base, path: &str, bearer: &str, ctype: &str, headers: &[(&str, String)], body: &[u8], p: &UploadPolicy, stop: &dyn Fn() -> bool) -> Result<Uploaded, String> {
    upload_as(USER_AGENT, base, path, bearer, ctype, headers, body, p, stop)
}

/// [`upload`] with its own User-Agent (as [`call_raw_as`]).
#[allow(clippy::too_many_arguments)]
pub fn upload_as(agent: &str, base: &Base, path: &str, bearer: &str, ctype: &str, headers: &[(&str, String)], body: &[u8], p: &UploadPolicy, stop: &dyn Fn() -> bool) -> Result<Uploaded, String> {
    let agent = wire_agent(agent);
    let start = std::time::Instant::now();
    let ceiling = p.ceiling(body.len()).max(p.stall);
    let mut s: Box<dyn crate::https::Stream> = if base.secure {
        crate::https::connect_with(&base.host, base.port, p.connect, p.stall, ceiling)?
    } else {
        let ip: std::net::Ipv4Addr = base.host.parse().map_err(|_| "the plain-http ladder base must be 127.0.0.1".to_string())?;
        if !ip.is_loopback() {
            return Err("the plain-http ladder base must be 127.0.0.1".into());
        }
        let t = std::net::TcpStream::connect_timeout(&(ip, base.port).into(), p.connect).map_err(|e| format!("loopback ladder API: {}", e.kind()))?;
        t.set_write_timeout(Some(p.stall)).map_err(|e| e.to_string())?;
        t.set_read_timeout(Some(ceiling)).map_err(|e| e.to_string())?;
        Box::new(t)
    };
    let ctype = if ctype.is_empty() { String::new() } else { format!("Content-Type: {ctype}\r\n") };
    let auth = if bearer.is_empty() { String::new() } else { format!("Authorization: Bearer {bearer}\r\n") };
    let extra: String = headers.iter().filter(|(k, v)| !k.contains(['\r', '\n']) && !v.contains(['\r', '\n'])).map(|(k, v)| format!("{k}: {v}\r\n")).collect();
    let head = format!(
        "POST {path} HTTP/1.0\r\nHost: {}\r\nUser-Agent: {agent}\r\nAccept: application/json\r\n{auth}{ctype}{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
        base.authority(),
        body.len()
    );
    let stalled = |e: std::io::Error, sent: usize| {
        if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) {
            format!("{}: the upload stalled ({} s with no progress, {sent} of {} bytes sent)", base.host, p.stall.as_secs_f32(), body.len())
        } else {
            format!("{}: {} ({sent} of {} bytes sent)", base.host, e.kind(), body.len())
        }
    };
    s.write_all(head.as_bytes()).map_err(|e| stalled(e, 0))?;
    let mut sent = 0;
    for c in body.chunks(16 << 10) {
        if stop() {
            return Err(format!("{UPLOAD_STOPPED} ({sent} of {} bytes sent)", body.len()));
        }
        s.write_all(c).map_err(|e| stalled(e, sent))?;
        sent += c.len();
        if start.elapsed() > ceiling {
            return Err(format!("{}: the upload is over its {} s for {} bytes ({sent} sent)", base.host, ceiling.as_secs(), body.len()));
        }
    }
    s.flush().map_err(|e| stalled(e, sent))?;
    let caps = crate::inlimits::HTTP_LADDER.deadline(ceiling.max(start.elapsed() + p.stall));
    let a = crate::inlimits::read_http_answer(&mut s, &caps, start, &mut |_, _| false).map_err(|e| format!("{}: the upload's answer: {e}", base.host))?;
    Ok(Uploaded { status: a.status, body: a.body, bytes: body.len(), elapsed: start.elapsed() })
}

/// GET `path` from melee.rs (or the loopback mock) and parse the JSON.
pub fn get(path: &str) -> Result<Json, String> {
    get_at(&base(), path)
}

/// GET `path` from `base` and parse the JSON. A non-secure base is reached on 127.0.0.1 only.
pub fn get_at(base: &Base, path: &str) -> Result<Json, String> {
    let start = std::time::Instant::now();
    let caps = crate::inlimits::HTTP_LADDER;
    if !base.secure {
        let ip: std::net::Ipv4Addr = base.host.parse().map_err(|_| "the plain-http ladder base must be 127.0.0.1".to_string())?;
        if !ip.is_loopback() {
            return Err("the plain-http ladder base must be 127.0.0.1".into());
        }
        let s = std::net::TcpStream::connect_timeout(&(ip, base.port).into(), TIMEOUT).map_err(|e| format!("loopback ladder API: {e}"))?;
        s.set_read_timeout(Some(crate::inlimits::http_read_timeout(&caps, start, TIMEOUT))).map_err(|e| e.to_string())?;
        return get_over_caps(s, HOST, path, &caps, start);
    }
    let s = crate::https::connect(&base.host, base.port, TIMEOUT)?;
    get_over_caps(s, &base.authority(), path, &caps, start)
}

/// [`get`] over a connected stream.
pub fn get_over(s: impl Read + Write, host: &str, path: &str) -> Result<Json, String> {
    get_over_caps(s, host, path, &crate::inlimits::HTTP_LADDER, std::time::Instant::now())
}

/// [`get_over`] under `caps`, the deadline counted from `start`.
pub fn get_over_caps(mut s: impl Read + Write, host: &str, path: &str, caps: &crate::inlimits::HttpCaps, start: std::time::Instant) -> Result<Json, String> {
    let req = format!("GET {path} HTTP/1.0\r\nHost: {host}\r\nUser-Agent: melee-links/1\r\nAccept: application/json\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).map_err(|e| format!("{host}: {e}"))?;
    let a = crate::inlimits::read_http_answer(&mut s, caps, start, &mut |_, _| false).map_err(|e| match e {
        crate::inlimits::HttpErr::TooLarge { .. } => format!("{host}: the answer is larger than {} KB ({e})", caps.max_body >> 10),
        e => format!("{host}: {e}"),
    })?;
    match a.status {
        200 => {}
        404 => return Err("Not found on melee.rs.".into()),
        c => return Err(format!("{host}: HTTP {c} (redirects are not followed)")),
    }
    parse(&a.body)
}

/// Parse an answer body: UTF-8, then `slippi_mm::Json`, which refuses what is over the shared caps
/// (`crate::inlimits::JSON_MAX_BYTES` / `JSON_MAX_DEPTH`, hardening) before it can recurse too deep.
pub fn parse(body: &[u8]) -> Result<Json, String> {
    let t = std::str::from_utf8(body).map_err(|_| "the answer is not UTF-8")?;
    Json::parse(t).ok_or_else(|| "the answer is not JSON (or over the size / nesting caps)".into())
}

/// Printable text: control characters dropped, at most `n` characters (an ellipsis when cut).
pub fn clean(s: &str, n: usize) -> String {
    let v: Vec<char> = s.chars().filter(|c| !c.is_control()).collect();
    if v.len() <= n {
        v.into_iter().collect()
    } else {
        v[..n.saturating_sub(3)].iter().collect::<String>() + "..."
    }
}

fn scalar(j: &Json) -> Option<String> {
    match j {
        Json::Null => Some("-".into()),
        Json::Bool(b) => Some(if *b { "yes" } else { "no" }.into()),
        Json::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => Some(format!("{n:.0}")),
        Json::Num(n) => Some(format!("{n:.2}")),
        Json::Str(s) => Some(s.clone()),
        _ => None,
    }
}

fn label(k: &str) -> String {
    let k = k.replace('_', " ");
    let mut c = k.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// The scalar fields of an object as `k v, k v` (an item of a list).
fn inline(j: &Json) -> String {
    match j {
        Json::Obj(v) => v.iter().filter_map(|(k, x)| scalar(x).map(|s| format!("{} {s}", label(k)))).collect::<Vec<_>>().join(", "),
        Json::Arr(a) => a.iter().filter_map(scalar).collect::<Vec<_>>().join(", "),
        x => scalar(x).unwrap_or_default(),
    }
}

/// A JSON document as at most [`MAX_LINES`] lines (the API's schema is not fixed here, so this shows what is there):
/// a title from `title` / `name` (else `fallback`), then the other fields in order: `Key: value` for scalars, a list
/// as `Key:` and one line per item, an object as `Key: ` and its scalar fields.
pub fn lines(j: &Json, fallback: &str) -> (String, Vec<String>) {
    let title = ["title", "name"].iter().find_map(|k| j.get(k).and_then(Json::str)).map_or_else(|| fallback.to_string(), str::to_string);
    let mut out = Vec::new();
    let mut push = |s: String| {
        if out.len() < MAX_LINES {
            out.push(clean(&s, MAX_COLS));
        }
    };
    match j {
        Json::Obj(v) => {
            for (k, x) in v {
                if k == "title" || k == "name" {
                    continue;
                }
                match x {
                    Json::Arr(items) if items.iter().any(|i| matches!(i, Json::Obj(_) | Json::Arr(_))) => {
                        push(format!("{}:", label(k)));
                        for i in items.iter().take(MAX_LINES) {
                            push(format!("  {}", inline(i)));
                        }
                    }
                    Json::Arr(_) | Json::Obj(_) => push(format!("{}: {}", label(k), inline(x))),
                    x => push(format!("{}: {}", label(k), scalar(x).unwrap_or_default())),
                }
            }
        }
        Json::Arr(items) => items.iter().for_each(|i| push(inline(i))),
        x => push(scalar(x).unwrap_or_default()),
    }
    if out.is_empty() {
        out.push("(nothing to show)".into());
    }
    (clean(&title, MAX_COLS), out)
}

/// The account's "Save my replays" (the site's `accounts.save_replays`; the same setting as the account page's row
/// and Moonwalk's "Analyse only, don't upload" box): `GET` answers `{"save_replays": bool}`, `POST` takes
/// [`save_replays_body`] and answers 204.
pub fn save_replays_path() -> &'static str {
    "/ladder/api/me/save-replays"
}

/// The `POST` body of [`save_replays_path`].
pub fn save_replays_body(on: bool) -> String {
    format!("{{\"save_replays\":{on}}}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn self_hosted_address_requires_a_dns_https_origin() {
        let server = super::server_address("https://Bracket.Example:8443/").unwrap();
        assert_eq!(server.authority(), "bracket.example:8443");
        assert_eq!((server.host.as_str(), server.port, server.secure), ("bracket.example", 8443, true));
        for invalid in ["http://bracket.example", "https://bracket.example/path", "https://user@bracket.example",
            "127.0.0.1", "..", "bracket.example:0", "bracket.example?x=1"] {
            assert!(super::server_address(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn save_replays_request() {
        assert_eq!(super::save_replays_path(), "/ladder/api/me/save-replays");
        assert_eq!(super::save_replays_body(true), r#"{"save_replays":true}"#);
        assert_eq!(super::save_replays_body(false), r#"{"save_replays":false}"#);
    }

    use super::*;
    use std::io::{BufRead, BufReader};

    /// One HTTP response on a loopback port; returns the address and the request the server saw.
    fn serve_once(resp: Vec<u8>) -> (std::net::SocketAddr, std::thread::JoinHandle<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut s = BufReader::new(s);
            let mut req = String::new();
            while !req.ends_with("\r\n\r\n") {
                assert_ne!(s.read_line(&mut req).unwrap(), 0, "incomplete request headers");
            }
            // The client can send the headers and body separately. Closing with
            // unread request bytes can reset the connection before it sees the response.
            let body_len = req.lines()
                .find_map(|line| line.strip_prefix("Content-Length: "))
                .map_or(0, |size| size.parse().unwrap());
            let mut body = vec![0; body_len];
            s.read_exact(&mut body).unwrap();
            let _ = s.get_mut().write_all(&resp);
            req.push_str(&String::from_utf8_lossy(&body));
            req
        });
        (a, t)
    }

    fn ok(body: &str) -> Vec<u8> {
        format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    #[test]
    fn recap_fetch_and_lines() {
        let body = r#"{"title":"Weekly #12 recap","winner":"ABCD#123","score":[3,1],"games":[{"stage":"Battlefield","winner":"ABCD#123","stocks":2},{"stage":"FD","winner":"WXYZ#9","stocks":1}],"rated":true,"delta":12.5}"#;
        let (a, t) = serve_once(ok(body));
        let j = get_over(std::net::TcpStream::connect(a).unwrap(), HOST, "/ladder/api/recaps/Ab_9-x").unwrap();
        let req = t.join().unwrap();
        assert!(req.starts_with("GET /ladder/api/recaps/Ab_9-x HTTP/1.0\r\nHost: melee.rs\r\n"), "{req}");
        let (title, l) = lines(&j, "Recap");
        assert_eq!(title, "Weekly #12 recap");
        assert_eq!(l, ["Winner: ABCD#123", "Score: 3, 1", "Games:", "  Stage Battlefield, Winner ABCD#123, Stocks 2", "  Stage FD, Winner WXYZ#9, Stocks 1", "Rated: yes", "Delta: 12.50"]);
    }

    #[test]
    fn refusals() {
        let (a, _t) = serve_once(b"HTTP/1.0 404 Not Found\r\n\r\n".to_vec());
        assert_eq!(get_over(std::net::TcpStream::connect(a).unwrap(), HOST, "/x").unwrap_err(), "Not found on melee.rs.");
        let (a, _t) = serve_once(b"HTTP/1.0 302 Found\r\nLocation: https://evil.example/\r\n\r\n".to_vec());
        assert!(get_over(std::net::TcpStream::connect(a).unwrap(), HOST, "/x").unwrap_err().contains("302"));
        let (a, _t) = serve_once(ok("<html>"));
        assert!(get_over(std::net::TcpStream::connect(a).unwrap(), HOST, "/x").unwrap_err().contains("not JSON"));
        let mut big = b"HTTP/1.0 200 OK\r\n\r\n\"".to_vec();
        big.extend(std::iter::repeat_n(b'a', MAX_BODY + 100));
        let (a, _t) = serve_once(big);
        assert!(get_over(std::net::TcpStream::connect(a).unwrap(), HOST, "/x").unwrap_err().contains("larger"));
        // deep nesting is refused by the parser's shared cap (no stack overflow); brackets inside strings do not count
        let lim = crate::inlimits::JSON_MAX_DEPTH as usize;
        assert!(parse("[".repeat(100_000).as_bytes()).unwrap_err().contains("not JSON"));
        assert!(parse(format!("{}{}", "[".repeat(lim + 1), "]".repeat(lim + 1)).as_bytes()).is_err());
        assert!(parse(format!("{{\"a\":\"{}\"}}", "[".repeat(100)).as_bytes()).is_ok());
    }

    /// The three HTTP caps on the ladder API fetch (both endpoints' paths), each against a loopback server that
    /// misbehaves (http_mock.rs).
    #[test]
    fn ladder_http_caps() {
        use crate::http_mock::{serve, Bad};
        use crate::inlimits::HTTP_LADDER as CAPS;
        use std::time::Instant;
        let conn = |a| {
            let s = std::net::TcpStream::connect(a).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            s
        };
        for path in ["/ladder/api/recaps/Ab_9-x", "/ladder/api/sets/x1_y"] {
            // a declared length over the cap: refused on the header, the held-open body is never waited for
            let (a, _t) = serve(Bad::Declared(CAPS.max_body as u64 + 1));
            let t = Instant::now();
            let e = get_over(conn(a), HOST, path).unwrap_err();
            assert!(e.contains("larger than") && e.contains("declared"), "{e}");
            assert!(t.elapsed() < Duration::from_secs(2));
            // no length (close-delimited, then chunked), running over: stopped at the cap
            for chunked in [false, true] {
                let (a, t) = serve(Bad::Endless { chunked });
                let e = get_over(conn(a), HOST, path).unwrap_err();
                assert!(e.contains("larger than"), "{e}");
                assert!(t.join().unwrap() < (16 << 20), "the server was stopped");
            }
            // a slow drip (a byte every 100 ms, every read well within the per-read timeout): the deadline stops it
            let (a, _t) = serve(Bad::Drip(Duration::from_millis(100)));
            let caps = CAPS.deadline(Duration::from_millis(800));
            let t = Instant::now();
            let e = get_over_caps(conn(a), HOST, path, &caps, t).unwrap_err();
            assert!(e.contains("too long"), "{e}");
            assert!(t.elapsed() < Duration::from_secs(3));
        }
    }

    /// The User-Agent: the game's own is plain `melee-ladder/1`; a caller's tag is sanitised into `(...)`.
    #[test]
    fn user_agents() {
        assert_eq!(user_agent(""), "melee-ladder/1");
        assert_eq!(user_agent("mu-plugin"), "melee-ladder/1 (mu-plugin)");
        assert_eq!(user_agent(" mu (x)\r\nEvil: 1 "), "melee-ladder/1 (mu xEvil: 1)");
        assert_eq!(user_agent(&"a".repeat(100)).len(), "melee-ladder/1 ()".len() + 64);
        let (a, t) = serve_once(b"HTTP/1.0 204 No Content\r\n\r\n".to_vec());
        call_raw(&Base::loopback(a.port()), "GET", "/x", "tok", "", &[], b"").unwrap();
        assert!(t.join().unwrap().contains("\r\nUser-Agent: melee-ladder/1\r\nAccept: application/json\r\n"));
        let (a, t) = serve_once(b"HTTP/1.0 204 No Content\r\n\r\n".to_vec());
        call_raw_as(&user_agent("mu-plugin"), &Base::loopback(a.port()), "GET", "/x", "tok", "", &[], b"").unwrap();
        assert!(t.join().unwrap().contains("\r\nUser-Agent: melee-ladder/1 (mu-plugin)\r\nAccept: application/json\r\n"));
        // a line break in an agent never reaches the wire
        let (a, t) = serve_once(b"HTTP/1.0 204 No Content\r\n\r\n".to_vec());
        call_raw_as("x\r\nEvil: 1", &Base::loopback(a.port()), "GET", "/x", "tok", "", &[], b"").unwrap();
        let req = t.join().unwrap();
        assert!(req.contains("\r\nUser-Agent: melee-ladder/1\r\n") && !req.contains("Evil"));
    }

    /// `call_status_as` (the Client's): a 4xx whose body is not JSON (a proxy's HTML page) is still the site's status,
    /// with no body; a 2xx that is not JSON stays an error, and a JSON 4xx keeps its body. The game's `call` keeps
    /// such a 4xx an error, as before.
    #[test]
    fn a_non_json_4xx_keeps_its_status() {
        let base = |a: std::net::SocketAddr| Base::loopback(a.port());
        let st = |a, path| call_status_as(USER_AGENT, &base(a), "GET", path, "tok", "", &[], b"");
        let html401 = b"HTTP/1.0 401 Unauthorized\r\nContent-Type: text/html\r\nContent-Length: 15\r\n\r\n<html>no</html>".to_vec();
        let (a, _t) = serve_once(html401.clone());
        assert_eq!(st(a, "/x"), Ok((401, None)));
        let (a, _t) = serve_once(b"HTTP/1.0 403 Forbidden\r\nContent-Length: 9\r\n\r\nforbidden".to_vec());
        assert_eq!(st(a, "/x"), Ok((403, None)));
        let (a, _t) = serve_once(b"HTTP/1.0 404 Not Found\r\nContent-Length: 9\r\n\r\nnot found".to_vec());
        assert_eq!(st(a, "/x"), Ok((404, None)));
        let (a, _t) = serve_once(ok("<html>"));
        assert!(st(a, "/x").unwrap_err().contains("not JSON"));
        let (a, _t) = serve_once(b"HTTP/1.0 409 Conflict\r\nContent-Length: 14\r\n\r\n{\"code\":\"dsr\"}".to_vec());
        let (s, j) = st(a, "/x").unwrap();
        assert_eq!((s, j.as_ref().and_then(|j| j.get("code")).and_then(Json::str)), (409, Some("dsr")));
        // the game's call: unchanged, an error
        let (a, _t) = serve_once(html401);
        assert!(call(&base(a), "GET", "/x", "tok", None).unwrap_err().contains("not JSON"));
    }

    /// The game's request heads, whole: the User-Agent's place and every other byte (call_raw, upload).
    #[test]
    fn the_games_request_heads() {
        let (a, t) = serve_once(b"HTTP/1.0 204 No Content\r\n\r\n".to_vec());
        call(&Base::loopback(a.port()), "POST", "/ladder/api/queue", "tok", Some("{}")).unwrap();
        let head = "POST /ladder/api/queue HTTP/1.0\r\nHost: 127.0.0.1\r\nUser-Agent: melee-ladder/1\r\nAccept: application/json\r\nAuthorization: Bearer tok\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n";
        assert_eq!(t.join().unwrap(), format!("{head}{{}}"));
        let (a, t) = serve_once(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_vec());
        let h = [("X-Ladder-Set", "7".to_string())];
        upload(&Base::loopback(a.port()), "/ladder/api/games", "tok", "application/octet-stream", &h, b"", &UPLOAD, &|| false).unwrap();
        assert_eq!(t.join().unwrap(), "POST /ladder/api/games HTTP/1.0\r\nHost: 127.0.0.1\r\nUser-Agent: melee-ladder/1\r\nAccept: application/json\r\nAuthorization: Bearer tok\r\nContent-Type: application/octet-stream\r\nX-Ladder-Set: 7\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let (a, t) = serve_once(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_vec());
        upload_as(&user_agent("mu-plugin"), &Base::loopback(a.port()), "/g", "tok", "", &[], b"", &UPLOAD, &|| false).unwrap();
        assert!(t.join().unwrap().contains("\r\nUser-Agent: melee-ladder/1 (mu-plugin)\r\n"));
        assert_eq!(wire_agent("a\u{0}b"), USER_AGENT);
        assert_eq!(wire_agent("été"), USER_AGENT);
        assert_eq!(wire_agent(&"a".repeat(101)), USER_AGENT);
    }

    /// Dec 8: the route from some homes to the VPS runs at ~100 KB/s per connection (the laptop got 28 KB/s), so a
    /// 2 MB .slp under the old 30 s total always failed. The upload's policy: a 10 s connect, a 30 s stall, and a total
    /// that grows with the size (30 s + size at 16 KB/s), never a fixed cap.
    #[test]
    fn upload_policy_fits_slow_homes() {
        assert_eq!(UPLOAD.connect, Duration::from_secs(10));
        assert_eq!(UPLOAD.stall, Duration::from_secs(30));
        // 2 MB at 28 KB/s is ~73 s: inside the ceiling
        assert!(UPLOAD.ceiling(2_000_000) > Duration::from_secs(2_000_000 / (28 << 10) + 5));
        assert_eq!(UPLOAD.ceiling(0), Duration::from_secs(30));
        assert_eq!(UPLOAD.ceiling(16 << 10), Duration::from_secs(31));
        // no fixed cap: a bigger replay gets longer
        assert!(UPLOAD.ceiling(20_000_000) > UPLOAD.ceiling(2_000_000) * 5);
    }

    /// A loopback server that reads the request's head, then the body `chunk` bytes per `gap` (none at all with
    /// `chunk` 0, held `hold`), then answers 200 `{"ok":true}`; it returns the body bytes it read.
    fn slow_reader(chunk: usize, gap: Duration, hold: Duration) -> (u16, std::thread::JoinHandle<usize>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).ok();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                if s.read(&mut b).unwrap_or(0) == 0 {
                    return 0;
                }
                head.push(b[0]);
            }
            let h = String::from_utf8_lossy(&head).to_ascii_lowercase();
            let len: usize = h.lines().find_map(|l| l.strip_prefix("content-length: ")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
            if chunk == 0 {
                std::thread::sleep(hold);
                return 0;
            }
            let mut got = 0;
            let mut buf = vec![0u8; chunk];
            while got < len {
                let n = s.read(&mut buf[..chunk.min(len - got)]).unwrap_or(0);
                if n == 0 {
                    return got;
                }
                got += n;
                std::thread::sleep(gap);
            }
            let body = br#"{"ok":true}"#;
            let _ = s.write_all(format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes());
            let _ = s.write_all(body);
            got
        });
        (port, t)
    }

    /// An upload that keeps moving is never cut by a total that ignores its size: well past several stall windows, it
    /// goes through (the old ladder answer's 30 s total cut the Dec 8 uploads).
    #[test]
    fn a_slow_upload_that_keeps_moving_goes_through() {
        // (a socket's progress comes in lumps, a window update at a time: the stall here is a second, the route ~4 MB/s)
        let p = UploadPolicy { connect: Duration::from_secs(2), stall: Duration::from_secs(1), base: Duration::from_secs(1), floor_bps: 1 << 20 };
        let (port, t) = slow_reader(64 << 10, Duration::from_millis(10), Duration::ZERO);
        let body = vec![7u8; 16 << 20];
        let t0 = std::time::Instant::now();
        let r = upload(&Base::loopback(port), "/ladder/api/games", "tok", "application/octet-stream", &[], &body, &p, &|| false).unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, br#"{"ok":true}"#);
        assert_eq!(r.bytes, body.len());
        assert_eq!(t.join().unwrap(), body.len());
        assert!(t0.elapsed() > p.stall * 2, "the upload took {:?}: not slow enough to test the stall", t0.elapsed());
    }

    /// An upload that stops moving gives up after the stall, not after the size's whole ceiling.
    #[test]
    fn a_stalled_upload_gives_up_on_the_stall() {
        let p = UploadPolicy { connect: Duration::from_secs(2), stall: Duration::from_millis(300), base: Duration::from_secs(60), floor_bps: 1 };
        let (port, _t) = slow_reader(0, Duration::ZERO, Duration::from_secs(10));
        // more than any loopback socket buffer takes
        let body = vec![7u8; 64 << 20];
        let t0 = std::time::Instant::now();
        let e = upload(&Base::loopback(port), "/ladder/api/games", "tok", "application/octet-stream", &[], &body, &p, &|| false).unwrap_err();
        assert!(e.contains("stalled"), "{e}");
        assert!(t0.elapsed() < Duration::from_secs(8), "gave up after {:?}", t0.elapsed());
    }

    #[test]
    fn lines_are_capped_and_cleaned() {
        let mut o = String::from("{\"name\":\"a\\u0007b\"");
        for i in 0..40 {
            o.push_str(&format!(",\"k{i}\":\"{}\"", "x".repeat(200)));
        }
        o.push('}');
        let (t, l) = lines(&parse(o.as_bytes()).unwrap(), "Set");
        assert_eq!(t, "ab");
        assert_eq!(l.len(), MAX_LINES);
        assert!(l.iter().all(|x| x.chars().count() <= MAX_COLS && x.ends_with("...")));
        assert_eq!(lines(&Json::Obj(vec![]), "Set"), ("Set".to_string(), vec!["(nothing to show)".to_string()]));
    }
}
