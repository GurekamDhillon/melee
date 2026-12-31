//! The game's own sign-in to the ladder site (docs/rust-port/notes/ladder-client.md, part 1): OAuth 2.0 authorization
//! code + PKCE (S256) with a loopback redirect (RFC 8252 7.3), against the site's Zitadel as a native app (no secret).
//!
//! * [`begin`]: a PKCE verifier, a random `state`, a listener on 127.0.0.1 ([`CALLBACK_PORT`] first, else any port),
//!   and the authorize URL for the system browser.
//! * [`Pending::wait`]: the one redirect (`GET /callback?code=..&state=..`), checked against `state`, answered with a
//!   bare page; anything else on the port gets a 404 and the wait goes on, until [`SIGN_IN_WITHIN`].
//! * [`exchange`] / [`refresh`]: `POST <issuer>/oauth/v2/token` (form body). The answer's tokens go into an
//!   [`Account`], saved in the user's config dir ([`account_path`]).
//! * [`Account::bearer`]: the JWT the ladder API takes (`Authorization: Bearer`): the access token when the app issues
//!   JWT access tokens, else the ID token. The site checks either against the native app's client id.
//!
//! Secrets: no token, code, verifier or answer body is ever put in a log line, an error string or on screen. The
//! issuer is `https://` (a `real-net` build) or, for tests only, `http://127.x.x.x:port`. The callback listener binds
//! 127.0.0.1 only. The account file is written atomically (temp file + rename), mode 0600 on Unix.
use crate::json::Json;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The loopback port registered as the native app's redirect (`http://127.0.0.1:47311/callback`).
pub const CALLBACK_PORT: u16 = 47311;
/// How long the browser has to come back.
pub const SIGN_IN_WITHIN: Duration = Duration::from_secs(180);
/// Connect / per-read timeout of a token request.
const TIMEOUT: Duration = Duration::from_secs(15);
/// A token is refreshed this many seconds before it expires.
pub const REFRESH_MARGIN: i64 = 120;
/// The largest callback request read.
const MAX_CALLBACK: usize = 8 << 10;

fn log(m: &str) {
    eprintln!("ladder auth: {m}");
}

pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

// ---------------------------------------------------------------------------------------------------------------
// Configuration

/// The identity provider's origin: `https://host[:port]`, or a test server on `http://127.x.x.x:port`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issuer {
    pub secure: bool,
    pub host: String,
    pub port: u16,
}

impl Issuer {
    pub fn parse(s: &str) -> Result<Issuer, String> {
        let s = s.trim().trim_end_matches('/');
        let (secure, rest) = if let Some(r) = s.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = s.strip_prefix("http://") {
            (false, r)
        } else {
            return Err("the issuer must be an https:// origin".into());
        };
        if rest.is_empty() || rest.contains(['/', '?', '#', '@', ' ']) {
            return Err("the issuer must be an origin with no path".into());
        }
        let (host, port) = match rest.rsplit_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "the issuer's port is not a number".to_string())?),
            None => (rest, if secure { 443 } else { 80 }),
        };
        if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') {
            return Err("the issuer's host is not a host name".into());
        }
        if !secure && !host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback()) {
            return Err("plain http:// is only for a local test issuer (127.x)".into());
        }
        Ok(Issuer { secure, host: host.to_ascii_lowercase(), port })
    }

    pub fn origin(&self) -> String {
        let default = if self.secure { 443 } else { 80 };
        let scheme = if self.secure { "https" } else { "http" };
        if self.port == default {
            format!("{scheme}://{}", self.host)
        } else {
            format!("{scheme}://{}:{}", self.host, self.port)
        }
    }
}

/// The native app: issuer, client id, and the Zitadel project whose audience scope is asked for (optional).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Oidc {
    pub issuer: Issuer,
    pub client_id: String,
    pub project_id: Option<String>,
}

/// Default OIDC configuration for `https://melee.rs` (overrideable via environment or `settings.cfg`).
pub const DEFAULT_ISSUER: &str = "https://auth.gsd.sh";
pub const DEFAULT_CLIENT_ID: &str = "402799602538983427";
pub const DEFAULT_PROJECT_ID: &str = "399827040758411267";

/// Built-in values (set at build time for a release: `MELEE_LADDER_ISSUER`, `MELEE_LADDER_CLIENT_ID`,
/// `MELEE_LADDER_PROJECT_ID`, in the environment cargo builds this crate in); the environment and the caller's settings
/// (the game: settings.cfg's `ladder_issuer`, `ladder_client_id`, `ladder_project_id`) win over them.
const BUILT_ISSUER: Option<&str> = match option_env!("MELEE_LADDER_ISSUER") {
    Some(v) => Some(v),
    None => Some(DEFAULT_ISSUER),
};
const BUILT_CLIENT_ID: Option<&str> = match option_env!("MELEE_LADDER_CLIENT_ID") {
    Some(v) => Some(v),
    None => Some(DEFAULT_CLIENT_ID),
};
const BUILT_PROJECT_ID: Option<&str> = match option_env!("MELEE_LADDER_PROJECT_ID") {
    Some(v) => Some(v),
    None => Some(DEFAULT_PROJECT_ID),
};

/// A configured value: the environment's `env`, else the caller's setting `key` (`settings(key)`: the raw stored
/// value, None when the key is not there; asked only when the environment has no value), else the built-in one.
/// Blank values count as none.
fn setting(env: &str, key: &str, built: Option<&str>, settings: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let ok = |v: String| Some(v.trim().to_string()).filter(|v| !v.is_empty());
    if let Some(v) = std::env::var(env).ok().and_then(ok) {
        return Some(v);
    }
    if let Some(v) = settings(key) {
        if let Some(v) = ok(v) {
            return Some(v);
        }
    }
    built.map(str::to_string).and_then(ok)
}

impl Oidc {
    /// The configured native app, or why there is none (the sign-in row then shows `Offline`): the environment
    /// (`MELEE_LADDER_ISSUER`, `MELEE_LADDER_CLIENT_ID`, `MELEE_LADDER_PROJECT_ID`), else `settings` (asked for
    /// `ladder_issuer`, `ladder_client_id`, `ladder_project_id`; `|_| None` for none), else the built-in values.
    pub fn configured_with(settings: &dyn Fn(&str) -> Option<String>) -> Result<Oidc, String> {
        let issuer = setting("MELEE_LADDER_ISSUER", "ladder_issuer", BUILT_ISSUER, settings).ok_or("no ladder issuer configured")?;
        let client_id = setting("MELEE_LADDER_CLIENT_ID", "ladder_client_id", BUILT_CLIENT_ID, settings).ok_or("no ladder client id configured")?;
        if !client_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'@' || b == b'.') {
            return Err("the ladder client id has odd characters".into());
        }
        let project_id = setting("MELEE_LADDER_PROJECT_ID", "ladder_project_id", BUILT_PROJECT_ID, settings).filter(|p| p.bytes().all(|b| b.is_ascii_alphanumeric()));
        Ok(Oidc { issuer: Issuer::parse(&issuer)?, client_id, project_id })
    }

    /// Public discovery document served by the chosen site. The issuer must use HTTPS.
    pub fn discover(base: &crate::api::Base) -> Result<Self, String> {
        let json = crate::api::get_at(base, "/ladder/api/client.json")?;
        Self::from_discovery(&json)
    }

    fn from_discovery(json: &Json) -> Result<Self, String> {
        let field = |key| json.get(key).and_then(Json::str).filter(|v| !v.is_empty());
        let issuer = Issuer::parse(field("issuer").ok_or("missing ladder issuer")?)?;
        if !issuer.secure || issuer.port == 0 {
            return Err("the discovered issuer must use HTTPS".into());
        }
        let client_id = field("client_id").filter(|v| v.bytes().all(|b|
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'@' | b'.')))
            .ok_or("invalid ladder client id")?.to_string();
        let project_id = field("project_id").filter(|v| v.bytes().all(|b| b.is_ascii_alphanumeric()))
            .ok_or("invalid ladder project id")?.to_string();
        Ok(Self { issuer, client_id, project_id: Some(project_id) })
    }

    pub fn scope(&self) -> String {
        let mut s = String::from("openid profile offline_access");
        if let Some(p) = &self.project_id {
            s.push_str(&format!(" urn:zitadel:iam:org:project:id:{p}:aud"));
        }
        s
    }

    pub fn authorize_url(&self, redirect: &str, state: &str, challenge: &str) -> String {
        format!(
            "{}/oauth/v2/authorize?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
            self.issuer.origin(),
            form_encode(&self.client_id),
            form_encode(redirect),
            form_encode(&self.scope()),
            form_encode(state),
            form_encode(challenge)
        )
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Encoding

/// `application/x-www-form-urlencoded` / query component: unreserved characters kept, the rest `%XX`.
pub fn form_encode(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// One query component decoded (`+` is a space); `None` for a bad escape or non-UTF-8.
pub fn form_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => o.push(b' '),
            b'%' => {
                let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                o.push(u8::from_str_radix(h, 16).ok()?);
                i += 2;
            }
            c => o.push(c),
        }
        i += 1;
    }
    String::from_utf8(o).ok()
}

/// base64url without padding (RFC 7636's encoding of the verifier and the challenge).
pub fn b64url(d: &[u8]) -> String {
    crate::json::b64(d).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

fn random_b64(n: usize) -> Result<String, String> {
    use ring::rand::SecureRandom;
    let mut b = vec![0u8; n];
    ring::rand::SystemRandom::new().fill(&mut b).map_err(|_| "no system randomness".to_string())?;
    Ok(b64url(&b))
}

/// The S256 challenge of `verifier`.
pub fn challenge(verifier: &str) -> String {
    b64url(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref())
}

// ---------------------------------------------------------------------------------------------------------------
// The loopback callback

/// A sign-in waiting for the browser.
pub struct Pending {
    listener: TcpListener,
    pub url: String,
    pub redirect: String,
    state: String,
    verifier: String,
}

/// Start a sign-in: the listener (127.0.0.1, [`CALLBACK_PORT`] first, else any free port) and the authorize URL.
pub fn begin(oidc: &Oidc) -> Result<Pending, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, CALLBACK_PORT))
        .or_else(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|e| format!("no loopback port for the sign-in ({})", e.kind()))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    if port != CALLBACK_PORT {
        log(&format!("port {CALLBACK_PORT} is taken; the redirect uses {port}"));
    }
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let verifier = random_b64(32)?;
    let state = random_b64(16)?;
    let url = oidc.authorize_url(&redirect, &state, &challenge(&verifier));
    Ok(Pending { listener, url, redirect, state, verifier })
}

/// What a callback request asked.
#[derive(Debug, PartialEq, Eq)]
pub enum Callback {
    /// `/callback` with the right state: the code.
    Code(String),
    /// `/callback` with `error=` (the player said no, or the provider refused).
    Denied(String),
    /// `/callback` with another state, or without a code: refused, the wait goes on.
    BadState,
    /// Any other path (a favicon): 404, the wait goes on.
    Other,
}

/// Read a callback's request line: `GET /callback?... HTTP/1.x`.
pub fn parse_callback(request_line: &str, state: &str) -> Callback {
    let mut it = request_line.split(' ');
    let (Some("GET"), Some(target)) = (it.next(), it.next()) else { return Callback::Other };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/callback" {
        return Callback::Other;
    }
    let mut code = None;
    let mut got_state = None;
    let mut error = None;
    for kv in query.split('&') {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        let v = form_decode(v);
        match k {
            "code" => code = v,
            "state" => got_state = v,
            "error" => error = v,
            _ => {}
        }
    }
    // a state compared in full; the error is only believed with the right state too (else anyone could cancel)
    if got_state.as_deref() != Some(state) {
        return Callback::BadState;
    }
    if let Some(e) = error {
        return Callback::Denied(e.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect());
    }
    match code {
        Some(c) if !c.is_empty() && c.len() <= 2048 => Callback::Code(c),
        _ => Callback::BadState,
    }
}

/// The page the browser shows after the redirect: a title and one label (no sentences).
fn page(ok: bool) -> Vec<u8> {
    let label = if ok { "Signed in" } else { "Sign-in failed" };
    // the game does not take the focus back by itself: the page says where to go (owner approval pending)
    let back = "<p>Return to the game</p>";
    let body = format!("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>melee.rs</title></head><body style=\"font-family:sans-serif;background:#111;color:#eee;display:flex;flex-direction:column;align-items:center;justify-content:center;height:90vh\"><h1>{label}</h1>{back}</body></html>");
    format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
}

impl Pending {
    /// Wait for the browser's redirect, at most `within`; stop early when `cancelled()`. Returns the code.
    pub fn wait(&self, within: Duration, cancelled: &dyn Fn() -> bool) -> Result<String, String> {
        let end = Instant::now() + within;
        self.listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        loop {
            if cancelled() {
                return Err("sign-in cancelled".into());
            }
            if Instant::now() >= end {
                return Err("the browser did not come back in time".into());
            }
            let s = match self.listener.accept() {
                Ok((s, peer)) if peer.ip().is_loopback() => s,
                Ok(_) => continue,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                Err(e) => return Err(format!("sign-in listener: {}", e.kind())),
            };
            match self.answer(s) {
                Some(Ok(code)) => return Ok(code),
                Some(Err(e)) => return Err(e),
                None => continue,
            }
        }
    }

    /// One connection: `Some` ends the wait (a code, or a refusal), `None` keeps waiting.
    fn answer(&self, mut s: TcpStream) -> Option<Result<String, String>> {
        let _ = s.set_nonblocking(false);
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let mut req = Vec::new();
        let mut b = [0u8; 1024];
        while !req.windows(4).any(|w| w == b"\r\n\r\n") && req.len() < MAX_CALLBACK {
            match s.read(&mut b) {
                Ok(0) | Err(_) => break,
                Ok(n) => req.extend_from_slice(&b[..n]),
            }
        }
        let text = String::from_utf8_lossy(&req);
        let line = text.lines().next().unwrap_or("");
        match parse_callback(line, &self.state) {
            Callback::Code(c) => {
                let _ = s.write_all(&page(true));
                Some(Ok(c))
            }
            Callback::Denied(e) => {
                let _ = s.write_all(&page(false));
                Some(Err(format!("sign-in refused ({e})")))
            }
            Callback::BadState => {
                let _ = s.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                log("a callback with a wrong state was refused");
                None
            }
            Callback::Other => {
                let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                None
            }
        }
    }

    /// Trade the code for tokens.
    pub fn finish(&self, oidc: &Oidc, code: &str) -> Result<Account, String> {
        self.finish_as(crate::api::USER_AGENT, oidc, code)
    }

    /// [`Self::finish`] with its own User-Agent (`crate::api::user_agent`).
    pub fn finish_as(&self, agent: &str, oidc: &Oidc, code: &str) -> Result<Account, String> {
        let body = format!(
            "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
            form_encode(code),
            form_encode(&self.redirect),
            form_encode(&oidc.client_id),
            form_encode(&self.verifier)
        );
        token_request(agent, oidc, &body, None)
    }
}

/// Open `url` in the system browser (a spawned process; the game never waits on it).
pub fn open_browser(url: &str) -> Result<(), String> {
    if std::env::var_os("MELEE_LADDER_NO_BROWSER").is_some() {
        // tests: the authorize URL is fetched by the test's own fake browser instead
        return Ok(());
    }
    #[cfg(windows)]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    r.map(|_| ()).map_err(|e| format!("could not open the browser ({})", e.kind()))
}

// ---------------------------------------------------------------------------------------------------------------
// Tokens

/// The signed-in account as stored (`ladder-account.json`). Never `Debug`-printed with its tokens.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    pub refresh_token: String,
    pub access_token: String,
    pub id_token: String,
    /// Unix seconds.
    pub expires_at: i64,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Account {{ expires_at: {}, <tokens redacted> }}", self.expires_at)
    }
}

fn is_jwt(t: &str) -> bool {
    t.split('.').count() == 3 && t.len() > 20
}

impl Account {
    /// The token the ladder API takes: a JWT access token, else the ID token.
    pub fn bearer(&self) -> Option<&str> {
        [self.access_token.as_str(), self.id_token.as_str()].into_iter().find(|t| is_jwt(t))
    }

    pub fn needs_refresh(&self, now: i64) -> bool {
        self.bearer().is_none() || now + REFRESH_MARGIN >= self.expires_at
    }

    pub fn to_json(&self) -> String {
        use crate::json::quote;
        format!(
            "{{\"refresh_token\":{},\"access_token\":{},\"id_token\":{},\"expires_at\":{}}}\n",
            quote(&self.refresh_token),
            quote(&self.access_token),
            quote(&self.id_token),
            self.expires_at
        )
    }

    pub fn from_json(j: &Json) -> Option<Account> {
        let s = |k: &str| j.get(k).and_then(Json::str).unwrap_or("").to_string();
        let a = Account { refresh_token: s("refresh_token"), access_token: s("access_token"), id_token: s("id_token"), expires_at: j.get("expires_at").and_then(Json::num).unwrap_or(0.0) as i64 };
        (!a.refresh_token.is_empty() || a.bearer().is_some()).then_some(a)
    }

    /// A token endpoint answer, keeping `prev`'s refresh token when the answer has none (a refresh that does not rotate).
    pub fn from_answer(j: &Json, prev: Option<&Account>, now: i64) -> Result<Account, String> {
        let s = |k: &str| j.get(k).and_then(Json::str).unwrap_or("").to_string();
        let expires_in = j.get("expires_in").and_then(Json::num).unwrap_or(3600.0).clamp(60.0, 86_400.0) as i64;
        let mut a = Account { refresh_token: s("refresh_token"), access_token: s("access_token"), id_token: s("id_token"), expires_at: now + expires_in };
        if a.refresh_token.is_empty() {
            a.refresh_token = prev.map(|p| p.refresh_token.clone()).unwrap_or_default();
        }
        if a.id_token.is_empty() {
            a.id_token = prev.map(|p| p.id_token.clone()).unwrap_or_default();
        }
        if a.bearer().is_none() {
            return Err("the token answer has no usable token".into());
        }
        Ok(a)
    }
}

/// Why a token request failed.
#[derive(Debug, PartialEq, Eq)]
pub enum TokenErr {
    /// The grant is gone (`invalid_grant`: revoked, expired, the user removed): sign in again.
    Revoked,
    /// Anything else (network, the provider down): try again later.
    Failed(String),
}

impl std::fmt::Display for TokenErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TokenErr::Revoked => f.write_str("the sign-in was revoked"),
            TokenErr::Failed(e) => f.write_str(e),
        }
    }
}

/// Refresh `acc` with its refresh token.
pub fn refresh(oidc: &Oidc, acc: &Account) -> Result<Account, TokenErr> {
    refresh_as(crate::api::USER_AGENT, oidc, acc)
}

/// [`refresh`] with its own User-Agent (`crate::api::user_agent`).
pub fn refresh_as(agent: &str, oidc: &Oidc, acc: &Account) -> Result<Account, TokenErr> {
    if acc.refresh_token.is_empty() {
        return Err(TokenErr::Revoked);
    }
    let body = format!("grant_type=refresh_token&refresh_token={}&client_id={}&scope={}", form_encode(&acc.refresh_token), form_encode(&oidc.client_id), form_encode(&oidc.scope()));
    token_request_err(agent, oidc, &body, Some(acc))
}

fn token_request(agent: &str, oidc: &Oidc, body: &str, prev: Option<&Account>) -> Result<Account, String> {
    token_request_err(agent, oidc, body, prev).map_err(|e| e.to_string())
}

fn token_request_err(agent: &str, oidc: &Oidc, body: &str, prev: Option<&Account>) -> Result<Account, TokenErr> {
    let agent = crate::api::wire_agent(agent);
    let start = Instant::now();
    let caps = crate::inlimits::HTTP_LADDER;
    let iss = &oidc.issuer;
    let fail = |e: String| TokenErr::Failed(e);
    let mut s: Box<dyn crate::https::Stream> = if iss.secure {
        crate::https::connect(&iss.host, iss.port, TIMEOUT).map_err(fail)?
    } else {
        let ip: Ipv4Addr = iss.host.parse().map_err(|_| fail("bad test issuer".into()))?;
        let t = TcpStream::connect_timeout(&(ip, iss.port).into(), TIMEOUT).map_err(|e| fail(format!("issuer: {}", e.kind())))?;
        t.set_read_timeout(Some(TIMEOUT)).map_err(|e| fail(e.to_string()))?;
        Box::new(t)
    };
    let req = format!(
        "POST /oauth/v2/token HTTP/1.0\r\nHost: {}\r\nUser-Agent: {agent}\r\nAccept: application/json\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        iss.host,
        body.len()
    );
    s.write_all(req.as_bytes()).map_err(|e| fail(format!("issuer: {}", e.kind())))?;
    let a = crate::inlimits::read_http_answer(&mut s, &caps, start, &mut |_, _| false).map_err(|e| fail(format!("issuer: {e}")))?;
    let j = std::str::from_utf8(&a.body).ok().and_then(Json::parse);
    match a.status {
        200 => {}
        400 | 401 if j.as_ref().and_then(|j| j.get("error")).and_then(Json::str) == Some("invalid_grant") => return Err(TokenErr::Revoked),
        c => return Err(fail(format!("issuer: HTTP {c}"))),
    }
    let j = j.ok_or_else(|| fail("the token answer is not JSON".into()))?;
    Account::from_answer(&j, prev, now_unix()).map_err(fail)
}

// ---------------------------------------------------------------------------------------------------------------
// Storage

/// `ladder-account.json` in the user's config dir: `%APPDATA%\melee-rs` (Windows), `$XDG_CONFIG_HOME/melee-rs` or
/// `~/.config/melee-rs` (Linux), `~/Library/Application Support/melee-rs` (macOS). `MELEE_LADDER_ACCOUNT` names the
/// file instead (tests).
pub fn account_path() -> Option<PathBuf> {
    account_path_for(crate::api::selected_server())
}

fn account_path_for(server: Option<&crate::api::Base>) -> Option<PathBuf> {
    let path = std::env::var_os("MELEE_LADDER_ACCOUNT").filter(|v| !v.is_empty()).map(PathBuf::from)
        .or_else(|| crate::home::dir().map(|d| d.join("ladder-account.json")))?;
    account_for(path, server)
}

fn account_for(path: PathBuf, server: Option<&crate::api::Base>) -> Option<PathBuf> {
    match server {
        Some(server) => Some(path.parent()?.join("ladder-servers")
            .join(format!("{}-{}", server.host, server.port)).join(path.file_name()?)),
        None => Some(path),
    }
}

/// A server change starts a fresh sign-in while keeping its pending replay uploads.
pub fn clear_server_sign_in(server: Option<&crate::api::Base>) -> Result<(), String> {
    let Some(path) = account_path_for(server) else { return Ok(()) };
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("could not clear the saved ladder sign-in: {}", e.kind())),
    }
}

pub fn load() -> Option<Account> {
    load_at(&account_path()?)
}

/// The account stored in the file `p` (any place: a plugin's own folder).
pub fn load_at(p: &std::path::Path) -> Option<Account> {
    let t = crate::inlimits::read_json_file(p).ok()?;
    Account::from_json(&Json::parse(&t)?)
}

/// Write the account atomically (temp file + rename), 0600 on Unix.
pub fn save(acc: &Account) -> Result<(), String> {
    let p = account_path().ok_or("no config dir")?;
    save_at(&p, acc)
}

/// [`save`] to the file `p`.
pub fn save_at(p: &std::path::Path, acc: &Account) -> Result<(), String> {
    write_private(p, acc.to_json().as_bytes()).map_err(|e| format!("account file: {e}"))
}

/// Written atomically (a temp file renamed over), mode 0600 on Unix; the directory is made if missing.
fn write_private(p: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("config dir: {}", e.kind()))?;
    }
    let tmp = p.with_extension("tmp");
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp).map_err(|e| e.kind().to_string())?;
        f.write_all(bytes).map_err(|e| e.kind().to_string())?;
        let _ = f.sync_all();
    }
    std::fs::rename(&tmp, p).map_err(|e| e.kind().to_string())
}

/// Sign out: the file goes (the install key too: `forget_key`, after the site revoked it).
pub fn forget() {
    if let Some(p) = account_path() {
        let _ = std::fs::remove_file(p);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The install's signing key (site: ladder/upload.rs). Made at the first sign-in, its public half registered with the
// account; every game upload is signed with it. The private half lives next to the account file and is never logged.

/// An Ed25519 key for this install, and the id the site gave it (once registered).
pub struct InstallKey {
    seed: [u8; 32],
    pub id: Option<i64>,
}

impl std::fmt::Debug for InstallKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "InstallKey {{ id: {:?}, .. }}", self.id)
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

impl InstallKey {
    pub fn generate() -> Result<InstallKey, String> {
        use ring::rand::SecureRandom;
        let mut seed = [0u8; 32];
        ring::rand::SystemRandom::new().fill(&mut seed).map_err(|_| "no system randomness".to_string())?;
        Ok(InstallKey { seed, id: None })
    }

    fn pair(&self) -> ring::signature::Ed25519KeyPair {
        ring::signature::Ed25519KeyPair::from_seed_unchecked(&self.seed).expect("a 32-byte seed")
    }

    pub fn public_hex(&self) -> String {
        use ring::signature::KeyPair;
        hex(self.pair().public_key().as_ref())
    }

    pub fn sign_hex(&self, msg: &[u8]) -> String {
        hex(self.pair().sign(msg).as_ref())
    }

    fn to_json(&self) -> String {
        let id = self.id.map_or("null".to_string(), |i| i.to_string());
        format!("{{\"seed\":\"{}\",\"id\":{id}}}", hex(&self.seed))
    }
}

/// `ladder-key.json` beside the account file.
pub fn key_path() -> Option<PathBuf> {
    Some(key_path_beside(&account_path()?))
}

/// The key file beside the account file `account`: `ladder-key.json` in its folder.
pub fn key_path_beside(account: &std::path::Path) -> PathBuf {
    account.with_file_name("ladder-key.json")
}

pub fn load_key() -> Option<InstallKey> {
    load_key_at(&key_path()?)
}

/// The install key stored in the file `p`.
pub fn load_key_at(p: &std::path::Path) -> Option<InstallKey> {
    let t = crate::inlimits::read_json_file(p).ok()?;
    let j = Json::parse(&t)?;
    let seed: [u8; 32] = unhex(j.get("seed")?.str()?)?.try_into().ok()?;
    let id = j.get("id").and_then(Json::num).map(|n| n as i64);
    Some(InstallKey { seed, id })
}

pub fn save_key(k: &InstallKey) -> Result<(), String> {
    let p = key_path().ok_or("no config dir")?;
    save_key_at(&p, k)
}

/// [`save_key`] to the file `p`.
pub fn save_key_at(p: &std::path::Path, k: &InstallKey) -> Result<(), String> {
    write_private(p, k.to_json().as_bytes()).map_err(|e| format!("key file: {e}"))
}

pub fn forget_key() {
    if let Some(p) = key_path() {
        let _ = std::fs::remove_file(p);
    }
}

/// What an upload's signature covers (the site's `ladder::upload::message`, field for field).
#[allow(clippy::too_many_arguments)]
pub fn upload_message(sha256_hex: &str, set_id: i64, game_no: i64, time: i64, nonce: &str, opp_uid: &str, opp_code: &str, end: &str) -> String {
    format!("melee-rs ladder upload v1
{sha256_hex}
{set_id}
{game_no}
{time}
{nonce}
{opp_uid}
{opp_code}
{end}")
}

/// A fresh upload nonce: 24 letters and digits.
pub fn nonce() -> Result<String, String> {
    Ok(random_b64(18)?.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { 'x' }).collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn ladder_accounts_are_scoped_by_server_origin() {
        use std::path::PathBuf;
        let default = PathBuf::from("config").join("ladder-account.json");
        let a = crate::api::server_address("bracket.example").unwrap();
        let b = crate::api::server_address("bracket.example:8443").unwrap();
        let a_path = super::account_for(default.clone(), Some(&a)).unwrap();
        let b_path = super::account_for(default.clone(), Some(&b)).unwrap();
        assert_ne!(a_path, b_path);
        assert_ne!(a_path, default);
        assert_ne!(crate::upload::spool::dir_beside(&a_path), crate::upload::spool::dir_beside(&b_path));
        assert_eq!(super::account_for(default.clone(), None), Some(default));
    }

    #[test]
    fn discovers_public_native_settings_without_credentials() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
            let mut req = Vec::new();
            while !req.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                req.push(byte[0]);
            }
            let req = String::from_utf8(req).unwrap();
            assert!(req.starts_with("GET /ladder/api/client.json "));
            assert!(!req.to_ascii_lowercase().contains("authorization:"));
            let body = r#"{"issuer":"https://auth.example","client_id":"native","project_id":"p1"}"#;
            write!(stream, "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        });
        let oidc = super::Oidc::discover(&crate::api::Base::loopback(port)).unwrap();
        server.join().unwrap();
        assert_eq!(oidc.issuer.origin(), "https://auth.example");
        assert_eq!(oidc.client_id, "native");
        assert!(super::Oidc::from_discovery(&super::Json::parse(
            r#"{"issuer":"http://127.0.0.1","client_id":"native","project_id":"p1"}"#).unwrap()).is_err());
    }

    use super::*;

    #[test]
    fn install_key_signs_what_its_public_half_verifies() {
        let k = InstallKey::generate().unwrap();
        let m = upload_message("ab", 7, 2, 1000, "n0nce", "uid", "BBBB#002", "left");
        assert_eq!(m, "melee-rs ladder upload v1
ab
7
2
1000
n0nce
uid
BBBB#002
left");
        let sig = unhex(&k.sign_hex(m.as_bytes())).unwrap();
        let pk = unhex(&k.public_hex()).unwrap();
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, pk).verify(m.as_bytes(), &sig).unwrap();
        assert!(!format!("{k:?}").contains(&hex(&k.seed)));
        let n = nonce().unwrap();
        assert!(n.len() == 24 && n.bytes().all(|b| b.is_ascii_alphanumeric()), "{n}");
    }

    /// The token request's User-Agent: the game's own, or a caller's (`refresh_as`).
    #[test]
    fn token_requests_name_their_agent() {
        use std::io::{Read, Write};
        for (agent, want) in [(None, "melee-ladder/1"), (Some("melee-ladder/1 (mu-plugin)"), "melee-ladder/1 (mu-plugin)")] {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            let t = std::thread::spawn(move || {
                let (mut s, _) = l.accept().unwrap();
                let mut req = Vec::new();
                let mut b = [0u8; 4096];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = s.read(&mut b).unwrap();
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&b[..n]);
                }
                let body = r#"{"access_token":"aaaa.bbbbbbbbbbbbbbbb.cccc","expires_in":3600}"#;
                let _ = s.write_all(format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
                String::from_utf8_lossy(&req).to_string()
            });
            let oidc = Oidc { issuer: Issuer::parse(&format!("http://127.0.0.1:{port}")).unwrap(), client_id: "c".into(), project_id: None };
            let acc = Account { refresh_token: "r".into(), access_token: String::new(), id_token: String::new(), expires_at: 0 };
            let n = match agent {
                None => refresh(&oidc, &acc),
                Some(a) => refresh_as(a, &oidc, &acc),
            };
            assert_eq!(n.unwrap().refresh_token, "r", "kept");
            assert!(t.join().unwrap().contains(&format!("\r\nUser-Agent: {want}\r\nAccept: application/json\r\n")));
        }
    }

    #[test]
    fn issuer_rules() {
        assert_eq!(Issuer::parse("https://auth.example.org/").unwrap().origin(), "https://auth.example.org");
        assert_eq!(Issuer::parse("https://auth.example.org:8443").unwrap().port, 8443);
        assert_eq!(Issuer::parse("http://127.0.0.1:9000").unwrap().origin(), "http://127.0.0.1:9000");
        for bad in ["http://auth.example.org", "http://10.0.0.1:80", "ftp://x", "https://a/b", "https://u@h", "https://", "https://h:x"] {
            assert!(Issuer::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn pkce_and_encoding() {
        // RFC 7636 appendix B
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(form_encode("a b/c?d=e&f"), "a%20b%2Fc%3Fd%3De%26f");
        assert_eq!(form_decode("a%20b+c%2F").as_deref(), Some("a b c/"));
        assert_eq!(form_decode("%zz"), None);
        let v = random_b64(32).unwrap();
        assert_eq!(v.len(), 43);
        assert!(v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    }

    #[test]
    fn callback_lines() {
        assert_eq!(parse_callback("GET /callback?code=abc%2B1&state=S1 HTTP/1.1", "S1"), Callback::Code("abc+1".into()));
        assert_eq!(parse_callback("GET /callback?code=abc&state=S2 HTTP/1.1", "S1"), Callback::BadState);
        assert_eq!(parse_callback("GET /callback?code=abc HTTP/1.1", "S1"), Callback::BadState);
        assert_eq!(parse_callback("GET /callback?error=access_denied&state=S1 HTTP/1.1", "S1"), Callback::Denied("access_denied".into()));
        assert_eq!(parse_callback("GET /callback?error=access_denied&state=X HTTP/1.1", "S1"), Callback::BadState);
        assert_eq!(parse_callback("GET /favicon.ico HTTP/1.1", "S1"), Callback::Other);
        assert_eq!(parse_callback("POST /callback?code=a&state=S1 HTTP/1.1", "S1"), Callback::Other);
    }

    #[test]
    fn answers_and_bearer() {
        let jwt = "eyJhbGciOiJFZERTQSJ9.eyJzdWIiOiJ1MSJ9.c2lnbmF0dXJlc2lnbmF0dXJl";
        let j = Json::parse(&format!("{{\"access_token\":\"opaque\",\"id_token\":\"{jwt}\",\"refresh_token\":\"r1\",\"expires_in\":3600}}")).unwrap();
        let a = Account::from_answer(&j, None, 1000).unwrap();
        assert_eq!(a.bearer(), Some(jwt), "an opaque access token: the ID token is sent");
        assert_eq!(a.expires_at, 4600);
        assert!(!a.needs_refresh(1000) && a.needs_refresh(4600 - REFRESH_MARGIN));
        // a refresh without a new refresh token keeps the old one
        let j2 = Json::parse(&format!("{{\"access_token\":\"{jwt}\",\"expires_in\":60}}")).unwrap();
        let b = Account::from_answer(&j2, Some(&a), 2000).unwrap();
        assert_eq!((b.refresh_token.as_str(), b.bearer()), ("r1", Some(jwt)));
        assert!(Account::from_answer(&Json::parse("{\"access_token\":\"x\"}").unwrap(), None, 0).is_err());
        // the file form round-trips, and Debug shows no token
        let back = Account::from_json(&Json::parse(&a.to_json()).unwrap()).unwrap();
        assert_eq!(back, a);
        assert!(!format!("{a:?}").contains("r1"));
    }

    /// The whole flow against a fake provider on loopback: authorize URL, the browser's redirect (a fake browser),
    /// the code exchange with the verifier, the refresh.
    #[test]
    fn loopback_flow_against_a_fake_provider() {
        let jwt = "eyJhbGciOiJFZERTQSJ9.eyJzdWIiOiJ1MSJ9.c2lnbmF0dXJlc2lnbmF0dXJl";
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let jwt_s = jwt.to_string();
        let server = std::thread::spawn(move || {
            let mut bodies = Vec::new();
            for _ in 0..2 {
                let (mut s, _) = l.accept().unwrap();
                let mut req = Vec::new();
                let mut b = [0u8; 4096];
                loop {
                    let n = s.read(&mut b).unwrap();
                    req.extend_from_slice(&b[..n]);
                    let t = String::from_utf8_lossy(&req).to_string();
                    if let Some((h, body)) = t.split_once("\r\n\r\n") {
                        let len: usize = h.lines().find_map(|l| l.strip_prefix("Content-Length: ")).and_then(|v| v.parse().ok()).unwrap_or(0);
                        if body.len() >= len || n == 0 {
                            bodies.push(body.to_string());
                            break;
                        }
                    }
                }
                let ans = format!("{{\"access_token\":\"{jwt_s}\",\"refresh_token\":\"r{}\",\"expires_in\":3600}}", bodies.len());
                let _ = s.write_all(format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{ans}", ans.len()).as_bytes());
            }
            bodies
        });
        let oidc = Oidc { issuer: Issuer::parse(&format!("http://127.0.0.1:{port}")).unwrap(), client_id: "native-test".into(), project_id: Some("123".into()) };
        let p = begin(&oidc).unwrap();
        assert!(p.url.starts_with(&format!("http://127.0.0.1:{port}/oauth/v2/authorize?response_type=code&client_id=native-test&redirect_uri=http%3A%2F%2F127.0.0.1%3A")));
        assert!(p.url.contains("code_challenge_method=S256") && p.url.contains("offline_access%20urn%3Azitadel%3Aiam%3Aorg%3Aproject%3Aid%3A123%3Aaud"));
        let state = p.url.split("&state=").nth(1).unwrap().split('&').next().unwrap().to_string();
        let redirect = p.redirect.clone();
        let browser = std::thread::spawn(move || {
            let hostport = redirect.trim_start_matches("http://").trim_end_matches("/callback").to_string();
            // a favicon first, then a forged state, then the real redirect
            for path in ["/favicon.ico".to_string(), "/callback?code=evil&state=nope".to_string(), format!("/callback?code=c0de&state={state}")] {
                let mut s = TcpStream::connect(&hostport).unwrap();
                s.write_all(format!("GET {path} HTTP/1.1\r\nHost: {hostport}\r\n\r\n").as_bytes()).unwrap();
                let mut out = String::new();
                let _ = s.read_to_string(&mut out);
            }
        });
        let code = p.wait(Duration::from_secs(10), &|| false).unwrap();
        browser.join().unwrap();
        assert_eq!(code, "c0de");
        let acc = p.finish(&oidc, &code).unwrap();
        assert_eq!((acc.refresh_token.as_str(), acc.bearer()), ("r1", Some(jwt)));
        let acc2 = refresh(&oidc, &acc).unwrap();
        assert_eq!(acc2.refresh_token, "r2");
        let bodies = server.join().unwrap();
        assert!(bodies[0].starts_with("grant_type=authorization_code&code=c0de&redirect_uri=http%3A%2F%2F127.0.0.1%3A"), "{}", bodies[0]);
        assert!(bodies[0].contains(&format!("&code_verifier={}", p.verifier)));
        assert!(bodies[1].starts_with("grant_type=refresh_token&refresh_token=r1&client_id=native-test"));
    }
}
