//! The broadcast viewer's sign-in kept alive with no one touching it: the account's long-lived Firebase refresh token
//! is exchanged for a one-hour ID token at Firebase's secure-token endpoint (`POST
//! https://securetoken.googleapis.com/v1/token?key=<web API key>`, form body `grant_type=refresh_token&
//! refresh_token=...`; the answer has `id_token`, `expires_in` (seconds, a string), and a `refresh_token` that may be
//! a new one). The Launcher gets the same through the Firebase SDK (`getIdToken()`, auth.service.ts).
//!
//! Secrets: neither token, nor an answer's body, is ever put in a log line, a notice or an error. Only
//! `https://securetoken.googleapis.com` is contacted (an override is allowed only to `http://127.x`, for tests). A
//! rotated refresh token is written back atomically (temp file + rename, mode 0600). Notes: net.md, "Slippi broadcast
//! viewer".
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::slippi_mm::Json;

/// Firebase's secure-token endpoint (the only host the refresh talks to).
pub const TOKEN_ENDPOINT: &str = "https://securetoken.googleapis.com/v1/token";
const TOKEN_HOST: &str = "securetoken.googleapis.com";
/// Refresh this long before the ID token expires.
pub const REFRESH_MARGIN: Duration = Duration::from_secs(5 * 60);
/// Keep retrying a failing refresh this long, then give up (the service exits non-zero and systemd restarts it).
pub const GIVE_UP_AFTER: Duration = Duration::from_secs(24 * 3600);

/// `endpoint` is Firebase's own (https, its one host), or a test server on a literal 127.x address over plain http.
pub fn endpoint_ok(endpoint: &str) -> Result<(), String> {
    if let Some(rest) = endpoint.strip_prefix("https://") {
        let host = rest.split(['/', '?']).next().unwrap_or("");
        return if host == TOKEN_HOST { Ok(()) } else { Err(format!("the token endpoint must be https://{TOKEN_HOST}, not {host:?}")) };
    }
    if let Some(rest) = endpoint.strip_prefix("http://") {
        let host = rest.split(['/', ':', '?']).next().unwrap_or("");
        if host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback()) {
            return Ok(());
        }
        return Err(format!("plain http:// is only for a local test endpoint (127.x), not {host:?}"));
    }
    Err("the token endpoint must be an https:// URL".into())
}

/// On Unix, a warning when a secret file can be read by its group or by others.
pub fn permission_warning(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let m = std::fs::metadata(path).ok()?.permissions().mode();
        if m & 0o077 != 0 {
            return Some(format!("{} is readable by group or others (mode {:o}): chmod 600 it", path.display(), m & 0o777));
        }
    }
    let _ = path;
    None
}

/// One line of ASCII from a secret file; the error names the file, never the contents.
pub fn read_secret(path: &Path) -> Result<String, String> {
    let mut s = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(64 << 10).read_to_string(&mut s))
        .map_err(|e| format!("{}: {}", path.display(), e.kind()))?;
    let t = s.trim();
    if t.is_empty() || t.contains(['\r', '\n']) || !t.is_ascii() {
        return Err(format!("{}: not one line of ASCII", path.display()));
    }
    Ok(t.to_string())
}

/// Write `data` to `path` atomically: a temp file beside it (mode 0600 on Unix), flushed, renamed over.
pub fn write_secret_atomic(path: &Path, data: &str) -> Result<(), String> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "token".into());
    let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
    let r = (|| {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(data.as_bytes())?;
        f.write_all(b"\n")?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = r {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("writing {}: {}", path.display(), e.kind()));
    }
    Ok(())
}

fn form_escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A body made of chunks (`Transfer-Encoding: chunked`) put back together.
fn unchunk(mut b: &[u8]) -> Option<Vec<u8>> {
    let mut o = Vec::new();
    loop {
        let e = b.windows(2).position(|w| w == b"\r\n")?;
        let n = usize::from_str_radix(std::str::from_utf8(&b[..e]).ok()?.split(';').next()?.trim(), 16).ok()?;
        b = &b[e + 2..];
        if n == 0 {
            return Some(o);
        }
        o.extend_from_slice(b.get(..n)?);
        b = b.get(n + 2..)?;
    }
}

/// What one exchange gave.
#[derive(Debug)]
pub struct Exchange {
    pub id_token: String,
    pub expires_in: Duration,
    pub refresh_token: Option<String>,
}

/// Why an exchange failed (no secrets: a status code or an I/O kind).
#[derive(Debug, PartialEq, Eq)]
pub enum RefreshError {
    Http(u16),
    Network(String),
    BadAnswer,
}

impl std::fmt::Display for RefreshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RefreshError::Http(c) => write!(f, "token refresh failed (HTTP {c})"),
            RefreshError::Network(k) => write!(f, "token refresh failed ({k})"),
            RefreshError::BadAnswer => write!(f, "token refresh failed (unreadable answer)"),
        }
    }
}

/// One exchange: the refresh token for an ID token. `endpoint` must pass [`endpoint_ok`].
pub fn exchange(endpoint: &str, api_key: &str, refresh_token: &str, timeout: Duration) -> Result<Exchange, RefreshError> {
    endpoint_ok(endpoint).map_err(|_| RefreshError::Network("endpoint refused".into()))?;
    let tls = endpoint.starts_with("https://");
    let rest = endpoint.split_once("://").map(|x| x.1).unwrap_or("");
    let (hostport, path) = rest.split_once('/').map(|(a, b)| (a, format!("/{b}"))).unwrap_or((rest, "/".into()));
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| RefreshError::Network("bad port".into()))?),
        None => (hostport, if tls { 443 } else { 80 }),
    };
    let sep = if path.contains('?') { '&' } else { '?' };
    let body = format!("grant_type=refresh_token&refresh_token={}", form_escape(refresh_token));
    let req = format!(
        "POST {path}{sep}key={} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        form_escape(api_key),
        body.len()
    );
    let net = |e: std::io::Error| RefreshError::Network(format!("{:?}", e.kind()));
    let mut s: Box<dyn crate::https::Stream> = if tls {
        // https::connect resolves to public addresses only and checks the certificate for the host
        crate::https::connect(host, port, timeout).map_err(|_| RefreshError::Network("could not reach the token endpoint".into()))?
    } else {
        let a = std::net::SocketAddr::new(host.parse::<std::net::IpAddr>().map_err(|_| RefreshError::Network("bad host".into()))?, port);
        let t = std::net::TcpStream::connect_timeout(&a, timeout).map_err(net)?;
        t.set_read_timeout(Some(timeout)).ok();
        t.set_write_timeout(Some(timeout)).ok();
        Box::new(t)
    };
    s.write_all(req.as_bytes()).map_err(net)?;
    let mut resp = Vec::new();
    let mut b = [0u8; 4096];
    loop {
        match s.read(&mut b) {
            Ok(0) => break,
            Ok(n) => {
                resp.extend_from_slice(&b[..n]);
                if resp.len() > 256 << 10 {
                    return Err(RefreshError::BadAnswer);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // a TLS peer that closes without close_notify: what has arrived is the answer
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && !resp.is_empty() => break,
            Err(e) => return Err(net(e)),
        }
    }
    let he = resp.windows(4).position(|w| w == b"\r\n\r\n").ok_or(RefreshError::BadAnswer)?;
    let head = String::from_utf8_lossy(&resp[..he]).to_ascii_lowercase();
    let code: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or(RefreshError::BadAnswer)?;
    if code != 200 {
        return Err(RefreshError::Http(code));
    }
    let raw = &resp[he + 4..];
    let body = if head.contains("transfer-encoding: chunked") { unchunk(raw).ok_or(RefreshError::BadAnswer)? } else { raw.to_vec() };
    let j = Json::parse(std::str::from_utf8(&body).map_err(|_| RefreshError::BadAnswer)?).ok_or(RefreshError::BadAnswer)?;
    let id_token = j.get("id_token").and_then(Json::str).filter(|t| !t.is_empty() && t.is_ascii()).ok_or(RefreshError::BadAnswer)?.to_string();
    let secs = match j.get("expires_in") {
        Some(Json::Str(s)) => s.parse::<u64>().ok(),
        Some(Json::Num(n)) if n.is_finite() && *n >= 0.0 => Some(*n as u64),
        _ => None,
    }
    .unwrap_or(3600);
    let refresh_token = j.get("refresh_token").and_then(Json::str).filter(|t| !t.is_empty() && t.is_ascii() && !t.contains(['\r', '\n'])).map(str::to_string);
    Ok(Exchange { id_token, expires_in: Duration::from_secs(secs), refresh_token })
}

/// The refresh settings.
#[derive(Clone, Debug)]
pub struct RefreshConfig {
    pub refresh_file: PathBuf,
    /// The Firebase web API key of the Slippi project (a public client key).
    pub api_key: String,
    pub endpoint: String,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    pub give_up_after: Duration,
    /// A token refreshed less than this long ago is not refreshed again on a drop (no hammering on a flapping link).
    pub stale_grace: Duration,
}

impl RefreshConfig {
    pub fn new(refresh_file: impl Into<PathBuf>, api_key: impl Into<String>) -> RefreshConfig {
        RefreshConfig {
            refresh_file: refresh_file.into(),
            api_key: api_key.into(),
            endpoint: TOKEN_ENDPOINT.into(),
            backoff_min: Duration::from_secs(5),
            backoff_max: Duration::from_secs(600),
            give_up_after: GIVE_UP_AFTER,
            stale_grace: Duration::from_secs(30),
        }
    }
}

/// Where the viewer's ID token comes from: a file someone else keeps fresh, or the refresh token.
pub struct Tokens {
    token_file: PathBuf,
    refresh: Option<RefreshConfig>,
    id: Option<String>,
    expires: Option<Instant>,
    refreshed: Option<Instant>,
    failing_since: Option<Instant>,
    next_try: Option<Instant>,
    backoff: Duration,
}

/// What [`Tokens::tick`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Tick {
    Nothing,
    Refreshed { valid_for: Duration, rotated: bool },
    Failed(String),
    /// Failing for longer than `give_up_after`.
    GiveUp(String),
}

impl Tokens {
    pub fn new(token_file: impl Into<PathBuf>, refresh: Option<RefreshConfig>) -> Tokens {
        let backoff = refresh.as_ref().map_or(Duration::from_secs(5), |r| r.backoff_min);
        Tokens { token_file: token_file.into(), refresh, id: None, expires: None, refreshed: None, failing_since: None, next_try: None, backoff }
    }

    pub fn refreshing(&self) -> bool {
        self.refresh.is_some()
    }

    /// A refresh is owed: no ID token yet, or it expires within [`REFRESH_MARGIN`] (and no retry wait is running).
    pub fn due(&self) -> bool {
        self.refresh.is_some()
            && self.next_try.is_none_or(|t| Instant::now() >= t)
            && (self.id.is_none() || self.expires.is_none_or(|e| Instant::now() + REFRESH_MARGIN >= e))
    }

    /// The server dropped the link without a close frame (the Launcher's 1006, "auth token expired") or refused the
    /// upgrade: refresh before the next connect, unless the token is brand new.
    pub fn mark_stale(&mut self) {
        let grace = self.refresh.as_ref().map_or(Duration::ZERO, |r| r.stale_grace);
        if self.refresh.is_some() && self.refreshed.is_none_or(|t| t.elapsed() >= grace) {
            self.expires = Some(Instant::now());
        }
    }

    /// Refresh when due. Never says a token.
    pub fn tick(&mut self) -> Tick {
        if !self.due() {
            return Tick::Nothing;
        }
        let r = self.refresh.clone().unwrap();
        let rt = match read_secret(&r.refresh_file) {
            Ok(t) => t,
            Err(e) => return self.failed(&r, format!("token refresh failed ({e})")),
        };
        match exchange(&r.endpoint, &r.api_key, &rt, Duration::from_secs(15)) {
            Ok(x) => {
                let mut rotated = false;
                if let Some(n) = x.refresh_token.as_deref().filter(|n| *n != rt) {
                    if let Err(e) = write_secret_atomic(&r.refresh_file, n) {
                        // the old one may stop working: the next refresh will say so
                        return self.failed(&r, format!("token refresh: the new refresh token could not be saved ({e})"));
                    }
                    rotated = true;
                }
                self.id = Some(x.id_token);
                self.expires = Some(Instant::now() + x.expires_in);
                self.refreshed = Some(Instant::now());
                self.failing_since = None;
                self.next_try = None;
                self.backoff = r.backoff_min;
                Tick::Refreshed { valid_for: x.expires_in, rotated }
            }
            Err(e) => self.failed(&r, e.to_string()),
        }
    }

    fn failed(&mut self, r: &RefreshConfig, why: String) -> Tick {
        let since = *self.failing_since.get_or_insert_with(Instant::now);
        self.next_try = Some(Instant::now() + self.backoff);
        self.backoff = (self.backoff * 2).min(r.backoff_max);
        if since.elapsed() >= r.give_up_after {
            return Tick::GiveUp(format!("{why}; failing for {} s, giving up", since.elapsed().as_secs()));
        }
        Tick::Failed(why)
    }

    /// The ID token to connect with: the refreshed one, or the token file read now.
    pub fn token(&self) -> Result<String, String> {
        match &self.refresh {
            Some(_) => self.id.clone().ok_or_else(|| "no ID token yet (the refresh has not succeeded)".into()),
            None => read_secret(&self.token_file).map_err(|e| format!("token file {e}")),
        }
    }

    /// Seconds until the next retry of a failing refresh (for the log).
    pub fn retry_in(&self) -> Duration {
        self.next_try.map_or(Duration::ZERO, |t| t.saturating_duration_since(Instant::now()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints() {
        assert!(endpoint_ok(TOKEN_ENDPOINT).is_ok());
        assert!(endpoint_ok("http://127.0.0.1:9/v1/token").is_ok());
        assert!(endpoint_ok("https://evil.example/v1/token").is_err());
        assert!(endpoint_ok("https://securetoken.googleapis.com.evil.example/v1/token").is_err());
        assert!(endpoint_ok("http://securetoken.googleapis.com/v1/token").is_err());
        assert!(endpoint_ok("http://10.0.0.1/v1/token").is_err());
        assert!(endpoint_ok("ftp://x").is_err());
    }

    #[test]
    fn chunked_and_escaped() {
        assert_eq!(unchunk(b"3\r\nabc\r\n2;x\r\nde\r\n0\r\n\r\n").unwrap(), b"abcde");
        assert_eq!(form_escape("a+b/c=_-"), "a%2Bb%2Fc%3D_-");
    }
}
