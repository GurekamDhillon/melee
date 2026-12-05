//! The `melee://` link standard, version 1 (docs/rust-port/notes/melee-links.md).
//!
//! ```text
//! melee://v1/<verb>[/<path>][?<params>]
//! melee://v1/replay?sha256=<64 hex>[&start=<frame>][&end=<frame>|&t=1m23s]      View
//! melee://v1/replay?session=<id>&game=<n>[&tb=<n>][&start..]                     View
//! melee://v1/replay?url=https%3A%2F%2F...[&sha256=<64 hex>][&start..]            Download
//! melee://v1/ladder/set/mrs:<id>                                                 Network
//! melee://v1/recap/<share_id>                                                    View
//! melee://v1/spectate?code=ABCD-123                                              Network
//! ```
//!
//! A link is parsed into a [`Link`]: a typed enum whose every field is validated and capped. Anything that does not
//! validate is [`Reject`]ed ("unsupported link", no action). Nothing here touches the file system, the network, a shell
//! or a command line: the caller acts on the typed value only. The CLI's named per-verb flags ([`from_flags`]) build
//! the same enum through the same validators, so a link is only a wrapper over them.
//!
//! The rules, in the order they are checked:
//! * the whole link is at most [`MAX_LINK`] bytes, printable ASCII URI characters only (anything else must be
//!   percent-encoded), and no fragment (`#`): a connect code writes its `#` as `-`;
//! * the scheme is `melee://` (case-insensitive, as URI schemes are), the version exactly `v1`, the verb lowercase;
//!   an unknown version or verb, and any vendor extension (`x-<vendor>/...`) this build does not know, is unsupported;
//! * path segments and parameter values are percent-decoded once (`%` + two hex digits of either case), must be valid
//!   UTF-8 with no control characters (`%00` included), and at most [`MAX_VALUE`] bytes decoded; `.` / `..` / empty
//!   path segments are rejected (one trailing `/` is allowed: some browsers add it);
//! * parameter names are lowercase; unknown parameters are ignored; a known parameter given twice is rejected;
//! * each field has its own shape (a connect code, a hash, a frame, an https URL...), checked by its type.
use std::fmt;

pub mod ipc;
pub mod register;

/// The scheme, without `://`.
pub const SCHEME: &str = "melee";
/// The one version this build reads.
pub const VERSION: &str = "v1";
/// The longest link accepted, in bytes.
pub const MAX_LINK: usize = 2048;
/// The longest parameter value or path segment accepted, in bytes after percent-decoding.
pub const MAX_VALUE: usize = 256;
/// Frames per second of a `t=` time.
pub const FPS: u32 = 60;
/// The largest frame a link may name (24 hours at 60 fps).
pub const MAX_FRAME: u32 = 24 * 60 * 60 * FPS;
/// The host whose replay downloads need no confirmation (and its subdomains), on the default port.
pub const TRUSTED_HOST: &str = "melee.rs";

/// What acting on a link may do, and so whether it needs the player's confirmation first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Safety {
    /// Shows something already on this machine (or a page of the game): acts at once.
    View,
    /// Talks to other players or a service: an in-game confirmation names who and what first.
    Network,
    /// Fetches a file: an in-game confirmation first, unless the host is [`TRUSTED_HOST`].
    Download,
}

/// A link, validated. Every string field holds only the characters its shape allows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    /// `replay?sha256=` / `replay?session=&game=&tb=`: a replay in the player's replay folders.
    Replay { sel: ReplaySel, range: Range },
    /// `replay?url=https://...[&sha256=]`: fetch a replay, check its hash, save it in the replay folder, play it.
    ReplayDownload { url: HttpsUrl, sha256: Option<Sha256>, range: Range },
    /// `ladder/set/<mrs:id>`: the ladder's match screen for a set.
    LadderSet(SetRef),
    /// `recap/<share_id>`: a shared recap.
    Recap(ShareId),
    /// `spectate?code=ABCD-123`: watch a player by connect code.
    Spectate(ConnectCode),
}

/// Which replay a View link names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplaySel {
    Sha256(Sha256),
    Game(GameRef),
}

/// A replay's content hash: SHA-256 of the `.slp` bytes (an `.slpz` is hashed as the `.slp` it holds).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Sha256(pub [u8; 32]);

/// A Slippi connect code, `TAG#123`, written `TAG-123` in a link. Never a uid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectCode {
    tag: String,
    num: String,
}

/// A tournament set: provider and the provider's id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetRef {
    pub provider: Provider,
    id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    StartGg,
    Parry,
    Challonge,
    /// melee.rs (the ladder)
    Mrs,
}

/// A recap's share id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareId(String);

/// A Slippi game: the match id (`session`), the game number and the tiebreaker number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameRef {
    session: String,
    pub game: u32,
    pub tb: u32,
}

/// Frames of the match (Slippi frame numbers: 0 is the first frame after the countdown's GO), both optional.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Range {
    pub start: Option<u32>,
    pub end: Option<u32>,
}

/// An `https://host[:port]/path` URL: no user info, no query, no fragment, a DNS name (no IP literal, no single-label
/// name such as `localhost`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpsUrl {
    host: String,
    port: Option<u16>,
    path: String,
}

/// Why a link is unsupported. Every variant means: no action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reject {
    TooLong,
    /// A byte outside the URI characters (raw space, control, non-ASCII, `"`, `<`, `\` ...).
    BadChar,
    /// Not `melee://`.
    Scheme,
    /// Not `v1`.
    Version,
    /// An unknown verb (or verb path).
    Verb,
    /// A vendor extension (`x-<vendor>/`) this build does not know.
    Vendor,
    /// A `#` fragment.
    Fragment,
    /// Bad percent-encoding, an empty / `.` / `..` path segment, or a value over [`MAX_VALUE`].
    Syntax(&'static str),
    /// A value that does not have its field's shape.
    Value(&'static str),
    /// A required parameter is missing.
    Missing(&'static str),
    /// Parameters that cannot go together (or one given twice).
    Conflict(&'static str),
    /// A CLI flag the verb does not have.
    Flag(String),
}

impl fmt::Display for Reject {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("unsupported link: ")?;
        match self {
            Reject::TooLong => write!(f, "longer than {MAX_LINK} bytes"),
            Reject::BadChar => f.write_str("a character outside the URI set"),
            Reject::Scheme => f.write_str("not a melee:// link"),
            Reject::Version => write!(f, "unknown version (this build reads {VERSION})"),
            Reject::Verb => f.write_str("unknown verb"),
            Reject::Vendor => f.write_str("unknown vendor extension"),
            Reject::Fragment => f.write_str("a '#' fragment (connect codes write '#' as '-')"),
            Reject::Syntax(w) => write!(f, "bad syntax: {w}"),
            Reject::Value(w) => write!(f, "bad value: {w}"),
            Reject::Missing(w) => write!(f, "missing {w}"),
            Reject::Conflict(w) => write!(f, "conflicting parameters: {w}"),
            Reject::Flag(x) => write!(f, "unknown flag {x}"),
        }
    }
}

impl std::error::Error for Reject {}

// ---------------------------------------------------------------------------------------------------------------
// field types

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

impl Sha256 {
    /// 64 hex digits, either case.
    pub fn parse(s: &str) -> Result<Sha256, Reject> {
        let b = s.as_bytes();
        if b.len() != 64 {
            return Err(Reject::Value("sha256: 64 hex digits"));
        }
        let mut out = [0u8; 32];
        for (i, o) in out.iter_mut().enumerate() {
            let (Some(h), Some(l)) = (hex_val(b[2 * i]), hex_val(b[2 * i + 1])) else {
                return Err(Reject::Value("sha256: 64 hex digits"));
            };
            *o = h << 4 | l;
        }
        Ok(Sha256(out))
    }
    /// Lowercase hex.
    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl fmt::Debug for Sha256 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Sha256({})", self.hex())
    }
}

impl fmt::Display for Sha256 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.hex())
    }
}

impl ConnectCode {
    /// `TAG-123`: a tag of 1-4 letters or digits starting with a letter (lowercase is taken as uppercase), `-`, then
    /// 1-4 digits. `#` is not accepted (a link writes it as `-`).
    pub fn parse(s: &str) -> Result<ConnectCode, Reject> {
        const E: Reject = Reject::Value("code: TAG-123 (1-4 letters or digits, '-', 1-4 digits)");
        let (tag, num) = s.split_once('-').ok_or(E)?;
        let tag_ok = (1..=4).contains(&tag.len()) && tag.as_bytes()[0].is_ascii_alphabetic() && tag.bytes().all(|c| c.is_ascii_alphanumeric());
        let num_ok = (1..=4).contains(&num.len()) && num.bytes().all(|c| c.is_ascii_digit());
        if !tag_ok || !num_ok {
            return Err(E);
        }
        Ok(ConnectCode { tag: tag.to_ascii_uppercase(), num: num.to_string() })
    }
    /// As players write it: `TAG#123`.
    pub fn display(&self) -> String {
        format!("{}#{}", self.tag, self.num)
    }
    /// As a link writes it: `TAG-123`.
    pub fn link_form(&self) -> String {
        format!("{}-{}", self.tag, self.num)
    }
}

/// An id of 1-64 characters from `[A-Za-z0-9_-]`.
fn plain_id(s: &str, what: &'static str) -> Result<String, Reject> {
    if (1..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') {
        Ok(s.to_string())
    } else {
        Err(Reject::Value(what))
    }
}

impl Provider {
    pub fn prefix(self) -> &'static str {
        match self {
            Provider::StartGg => "startgg",
            Provider::Parry => "parry",
            Provider::Challonge => "challonge",
            Provider::Mrs => "mrs",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Provider::StartGg => "start.gg",
            Provider::Parry => "parry.gg",
            Provider::Challonge => "Challonge",
            Provider::Mrs => "melee.rs",
        }
    }
}

impl SetRef {
    /// `<provider>:<id>`: provider `startgg`, `parry`, `challonge` or `mrs` (lowercase), id 1-64 of `[A-Za-z0-9_-]`.
    pub fn parse(s: &str) -> Result<SetRef, Reject> {
        let (p, id) = s.split_once(':').ok_or(Reject::Value("set: <provider>:<id>"))?;
        let provider = match p {
            "startgg" => Provider::StartGg,
            "parry" => Provider::Parry,
            "challonge" => Provider::Challonge,
            "mrs" => Provider::Mrs,
            _ => return Err(Reject::Value("set: provider startgg|parry|challonge|mrs")),
        };
        Ok(SetRef { provider, id: plain_id(id, "set: id of [A-Za-z0-9_-], 1-64")? })
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn link_form(&self) -> String {
        format!("{}:{}", self.provider.prefix(), self.id)
    }
}

impl ShareId {
    pub fn parse(s: &str) -> Result<ShareId, Reject> {
        plain_id(s, "share id: [A-Za-z0-9_-], 1-64").map(ShareId)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl GameRef {
    /// `session`: Slippi's match id, 1-128 of `[A-Za-z0-9._:-]` with no `..`; `game` 1-9999; `tb` 0-9999 (absent = 0).
    pub fn new(session: &str, game: &str, tb: Option<&str>) -> Result<GameRef, Reject> {
        let ok = (1..=128).contains(&session.len()) && session.bytes().all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(&c)) && !session.contains("..");
        if !ok {
            return Err(Reject::Value("session: Slippi match id of [A-Za-z0-9._:-], 1-128"));
        }
        let game = small_num(game, 1, 9999).ok_or(Reject::Value("game: 1-9999"))?;
        let tb = match tb {
            Some(t) => small_num(t, 0, 9999).ok_or(Reject::Value("tb: 0-9999"))?,
            None => 0,
        };
        Ok(GameRef { session: session.to_string(), game, tb })
    }
    pub fn session(&self) -> &str {
        &self.session
    }
}

/// Decimal digits only (no sign, no space), at most 9 of them, within lo..=hi.
fn small_num(s: &str, lo: u32, hi: u32) -> Option<u32> {
    if s.is_empty() || s.len() > 9 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok().filter(|v| (lo..=hi).contains(v))
}

/// A frame number: decimal digits, 0..=[`MAX_FRAME`].
pub fn parse_frame(s: &str) -> Result<u32, Reject> {
    small_num(s, 0, MAX_FRAME).ok_or(Reject::Value("frame: 0..=5184000, decimal digits"))
}

/// A `t=` time as frames at [`FPS`]: `83` (seconds), or `1h2m3s` with any of the parts, in that order (`1m23s`, `90s`,
/// `2h`). Each part is at most 6 digits; the total is at most [`MAX_FRAME`].
pub fn parse_time(s: &str) -> Result<u32, Reject> {
    const E: Reject = Reject::Value("t: seconds or [Nh][Nm][Ns], at most 24 hours");
    if s.is_empty() {
        return Err(E);
    }
    let secs: u64 = if s.bytes().all(|c| c.is_ascii_digit()) {
        if s.len() > 6 {
            return Err(E);
        }
        s.parse().map_err(|_| E)?
    } else {
        let mut total = 0u64;
        let mut rest = s;
        let mut last_rank = 0; // h=1, m=2, s=3: each unit at most once, in order
        while !rest.is_empty() {
            let n = rest.bytes().take_while(u8::is_ascii_digit).count();
            if n == 0 || n > 6 || n == rest.len() {
                return Err(E);
            }
            let v: u64 = rest[..n].parse().map_err(|_| E)?;
            let (rank, mul) = match rest.as_bytes()[n] {
                b'h' => (1, 3600),
                b'm' => (2, 60),
                b's' => (3, 1),
                _ => return Err(E),
            };
            if rank <= last_rank {
                return Err(E);
            }
            last_rank = rank;
            total += v * mul;
            rest = &rest[n + 1..];
        }
        total
    };
    let frames = secs.checked_mul(FPS as u64).filter(|&f| f <= MAX_FRAME as u64).ok_or(E)?;
    Ok(frames as u32)
}

impl HttpsUrl {
    /// `https://host[:port]/path`. The host is a DNS name of letters, digits, `-` and `.` (taken lowercase), with at
    /// least one dot, not all-numeric (no IPv4 literal), no `[` (no IPv6 literal); the port 1-65535; the path empty or
    /// `/...` of URI path characters, with no `.` / `..` segment. No user info (`@`), query (`?`) or fragment (`#`):
    /// links carry no secrets, and a signed URL is one.
    pub fn parse(s: &str) -> Result<HttpsUrl, Reject> {
        let rest = s.strip_prefix("https://").ok_or(Reject::Value("url: https:// only"))?;
        if rest.bytes().any(|c| matches!(c, b'@' | b'?' | b'#' | b'\\' | b'[' | b']')) {
            return Err(Reject::Value("url: no user info, query, fragment or IP literal"));
        }
        let (auth, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        let (host, port) = match auth.split_once(':') {
            Some((h, p)) => (h, Some(small_num(p, 1, 65535).ok_or(Reject::Value("url: port 1-65535"))? as u16)),
            None => (auth, None),
        };
        let host = host.to_ascii_lowercase();
        let labels: Vec<&str> = host.split('.').collect();
        let label_ok = |l: &&str| (1..=63).contains(&l.len()) && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-');
        if host.len() > 253 || labels.len() < 2 || !labels.iter().all(label_ok) || labels.iter().all(|l| l.bytes().all(|c| c.is_ascii_digit())) {
            return Err(Reject::Value("url: host must be a DNS name with a dot"));
        }
        if !path.bytes().all(|c| c.is_ascii_alphanumeric() || b"-._~/%!$&'()*+,;=:".contains(&c)) {
            return Err(Reject::Value("url: path characters"));
        }
        // a %-sequence in the path stays encoded (sent as is); it must still be well formed
        let pb = path.as_bytes();
        for (i, &c) in pb.iter().enumerate() {
            if c == b'%' && !(pb.len() > i + 2 && hex_val(pb[i + 1]).is_some() && hex_val(pb[i + 2]).is_some()) {
                return Err(Reject::Value("url: bad %-escape in the path"));
            }
        }
        if path.split('/').any(|seg| seg == "." || seg == ".." || seg.eq_ignore_ascii_case("%2e") || seg.eq_ignore_ascii_case("%2e%2e") || seg.eq_ignore_ascii_case(".%2e") || seg.eq_ignore_ascii_case("%2e.")) {
            return Err(Reject::Value("url: no . or .. path segments"));
        }
        Ok(HttpsUrl { host, port, path: path.to_string() })
    }
    pub fn host(&self) -> &str {
        &self.host
    }
    /// The port to connect to (443 unless given).
    pub fn port(&self) -> u16 {
        self.port.unwrap_or(443)
    }
    /// The request path (`/` when the URL had none).
    pub fn path(&self) -> &str {
        if self.path.is_empty() {
            "/"
        } else {
            &self.path
        }
    }
    /// [`TRUSTED_HOST`] or a subdomain of it, on the default port.
    pub fn trusted(&self) -> bool {
        (self.host == TRUSTED_HOST || self.host.ends_with(&format!(".{TRUSTED_HOST}"))) && self.port.is_none_or(|p| p == 443)
    }
    pub fn as_string(&self) -> String {
        match self.port {
            Some(p) => format!("https://{}:{p}{}", self.host, self.path),
            None => format!("https://{}{}", self.host, self.path),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// percent-decoding

/// Decode `%XX` once (no `+` -> space: `+` stays `+`). The result must be valid UTF-8 (overlong forms, surrogates and
/// truncated sequences are not), contain no control character (C0, DEL, C1: `%00` included), and be at most
/// [`MAX_VALUE`] bytes.
pub fn pct_decode(s: &str) -> Result<String, Reject> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let (Some(h), Some(l)) = (b.get(i + 1).copied().and_then(hex_val), b.get(i + 2).copied().and_then(hex_val)) else {
                return Err(Reject::Syntax("a '%' not followed by two hex digits"));
            };
            out.push(h << 4 | l);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
        if out.len() > MAX_VALUE {
            return Err(Reject::Syntax("a value over 256 bytes"));
        }
    }
    let s = String::from_utf8(out).map_err(|_| Reject::Syntax("a value that is not UTF-8"))?;
    if s.chars().any(char::is_control) {
        return Err(Reject::Syntax("a control character in a value"));
    }
    Ok(s)
}

/// Percent-encode everything but the unreserved characters (`A-Za-z0-9-._~`) and `:` (set refs read better with it).
pub fn pct_encode(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || b"-._~:".contains(&c) {
            o.push(c as char);
        } else {
            o.push_str(&format!("%{c:02X}"));
        }
    }
    o
}

// ---------------------------------------------------------------------------------------------------------------
// the link

/// The characters a link may hold raw (RFC 3986 unreserved + reserved + `%`). `#` is listed so it is reported as a
/// fragment, not a bad character.
fn uri_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&c)
}

/// The decoded query: (name, value) pairs of the known names, each at most once.
struct Params<'a> {
    known: &'a [&'static str],
    got: Vec<(&'static str, String)>,
}

impl<'a> Params<'a> {
    fn get(&self, k: &str) -> Option<&str> {
        self.got.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str())
    }
    fn set(&mut self, k: &str, v: String) -> Result<(), Reject> {
        let Some(&name) = self.known.iter().find(|&&n| n == k) else {
            return Ok(()); // unknown parameter: ignored
        };
        if self.get(name).is_some() {
            return Err(Reject::Conflict("a parameter given twice"));
        }
        self.got.push((name, v));
        Ok(())
    }
}

const REPLAY_PARAMS: &[&str] = &["sha256", "url", "session", "game", "tb", "start", "end", "t"];
const SPECTATE_PARAMS: &[&str] = &["code"];

/// Parse and validate a link. `Err` = unsupported: take no action.
pub fn parse(link: &str) -> Result<Link, Reject> {
    if link.len() > MAX_LINK {
        return Err(Reject::TooLong);
    }
    if !link.bytes().all(uri_char) {
        return Err(Reject::BadChar);
    }
    if link.contains('#') {
        return Err(Reject::Fragment);
    }
    let sep = link.find("://").ok_or(Reject::Scheme)?;
    if !link[..sep].eq_ignore_ascii_case(SCHEME) {
        return Err(Reject::Scheme);
    }
    let rest = &link[sep + 3..];
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };
    let mut segs: Vec<&str> = path.split('/').collect();
    if segs.first() != Some(&VERSION) {
        return Err(Reject::Version);
    }
    segs.remove(0);
    // one trailing slash is allowed (`melee://v1/replay/?sha256=...`: browsers add it)
    if segs.len() > 1 && segs.last() == Some(&"") {
        segs.pop();
    }
    let verb = segs.first().copied().unwrap_or("");
    if verb.starts_with("x-") {
        return Err(Reject::Vendor);
    }
    let known: &[&'static str] = match verb {
        "replay" => REPLAY_PARAMS,
        "spectate" => SPECTATE_PARAMS,
        "ladder" | "recap" => &[],
        _ => return Err(Reject::Verb),
    };
    let mut decoded = Vec::with_capacity(segs.len());
    for s in &segs[1..] {
        let d = pct_decode(s)?;
        if d.is_empty() || d == "." || d == ".." {
            return Err(Reject::Syntax("an empty, '.' or '..' path segment"));
        }
        decoded.push(d);
    }
    let mut params = Params { known, got: Vec::new() };
    if let Some(q) = query {
        for piece in q.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = piece.split_once('=').unwrap_or((piece, ""));
            // names are lowercase ASCII: any other name is unknown (and ignored)
            if !k.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-') {
                continue;
            }
            if !params.known.contains(&k) {
                continue;
            }
            params.set(k, pct_decode(v)?)?;
        }
    }
    let path: Vec<&str> = decoded.iter().map(String::as_str).collect();
    build(verb, &path, &params)
}

/// The verbs over validated parts (shared by [`parse`] and [`from_flags`]).
fn build(verb: &str, path: &[&str], p: &Params) -> Result<Link, Reject> {
    match verb {
        "replay" => {
            if !path.is_empty() {
                return Err(Reject::Verb);
            }
            let range = range_of(p)?;
            let sha = p.get("sha256").map(Sha256::parse).transpose()?;
            let has_game = ["session", "game", "tb"].iter().any(|k| p.get(k).is_some());
            match (p.get("url"), sha, has_game) {
                (Some(_), _, true) => Err(Reject::Conflict("url with session/game/tb")),
                (Some(u), sha, false) => Ok(Link::ReplayDownload { url: HttpsUrl::parse(u)?, sha256: sha, range }),
                (None, Some(_), true) => Err(Reject::Conflict("sha256 with session/game/tb")),
                (None, Some(h), false) => Ok(Link::Replay { sel: ReplaySel::Sha256(h), range }),
                (None, None, true) => {
                    let s = p.get("session").ok_or(Reject::Missing("session"))?;
                    let g = p.get("game").ok_or(Reject::Missing("game"))?;
                    Ok(Link::Replay { sel: ReplaySel::Game(GameRef::new(s, g, p.get("tb"))?), range })
                }
                (None, None, false) => Err(Reject::Missing("sha256, url or session")),
            }
        }
        "ladder" => match path {
            ["set", r] => {
                let r = SetRef::parse(r)?;
                if r.provider != Provider::Mrs {
                    return Err(Reject::Value("ladder/set: an mrs: set"));
                }
                Ok(Link::LadderSet(r))
            }
            _ => Err(Reject::Verb),
        },
        "recap" => match path {
            [id] => Ok(Link::Recap(ShareId::parse(id)?)),
            _ => Err(Reject::Missing("recap/<share_id>")),
        },
        "spectate" => {
            if !path.is_empty() {
                return Err(Reject::Verb);
            }
            Ok(Link::Spectate(ConnectCode::parse(p.get("code").ok_or(Reject::Missing("code"))?)?))
        }
        _ => Err(Reject::Verb),
    }
}

fn range_of(p: &Params) -> Result<Range, Reject> {
    let start = match (p.get("start"), p.get("t")) {
        (Some(_), Some(_)) => return Err(Reject::Conflict("start with t")),
        (Some(s), None) => Some(parse_frame(s)?),
        (None, Some(t)) => Some(parse_time(t)?),
        (None, None) => None,
    };
    let end = p.get("end").map(parse_frame).transpose()?;
    if let (Some(s), Some(e)) = (start, end) {
        if e <= s {
            return Err(Reject::Value("end must be after start"));
        }
    }
    Ok(Range { start, end })
}

impl Link {
    pub fn safety(&self) -> Safety {
        match self {
            Link::Replay { .. } | Link::Recap(_) => Safety::View,
            Link::ReplayDownload { .. } => Safety::Download,
            Link::LadderSet(_) | Link::Spectate(_) => Safety::Network,
        }
    }

    /// Whether acting needs the in-game confirmation: Network always, Download unless the host is trusted.
    pub fn needs_confirmation(&self) -> bool {
        match self {
            Link::ReplayDownload { url, .. } => !url.trusted(),
            l => l.safety() == Safety::Network,
        }
    }

    pub fn verb(&self) -> &'static str {
        match self {
            Link::Replay { .. } | Link::ReplayDownload { .. } => "replay",
            Link::LadderSet(_) => "ladder/set",
            Link::Recap(_) => "recap",
            Link::Spectate(_) => "spectate",
        }
    }

    /// The confirmation's question: who and what.
    pub fn describe(&self) -> String {
        let range = |r: &Range| match (r.start, r.end) {
            (Some(s), Some(e)) => format!(", frames {s}-{e}"),
            (Some(s), None) => format!(", from frame {s}"),
            (None, Some(e)) => format!(", up to frame {e}"),
            (None, None) => String::new(),
        };
        match self {
            Link::Replay { sel: ReplaySel::Sha256(h), range: r } => format!("Watch replay {}{}", &h.hex()[..12], range(r)),
            Link::Replay { sel: ReplaySel::Game(g), range: r } => format!("Watch Slippi game {} game {} (tiebreak {}){}", g.session, g.game, g.tb, range(r)),
            Link::ReplayDownload { url, sha256, range: r } => format!(
                "Download a replay from {}{}{}",
                url.host(),
                sha256.map_or(String::new(), |h| format!(" (sha256 {})", &h.hex()[..12])),
                range(r)
            ),
            Link::LadderSet(s) => format!("Open the {} ladder match screen for set {}", s.provider.name(), s.id),
            Link::Recap(s) => format!("Open recap {}", s.0),
            Link::Spectate(c) => format!("Spectate {} online", c.display()),
        }
    }

    /// The canonical link (what a second copy forwards; it parses back to `self`).
    pub fn to_uri(&self) -> String {
        let range = |r: &Range| {
            let mut s = String::new();
            if let Some(v) = r.start {
                s.push_str(&format!("&start={v}"));
            }
            if let Some(v) = r.end {
                s.push_str(&format!("&end={v}"));
            }
            s
        };
        let base = format!("{SCHEME}://{VERSION}/");
        match self {
            Link::Replay { sel: ReplaySel::Sha256(h), range: r } => format!("{base}replay?sha256={}{}", h.hex(), range(r)),
            Link::Replay { sel: ReplaySel::Game(g), range: r } => format!("{base}replay?session={}&game={}&tb={}{}", pct_encode(&g.session), g.game, g.tb, range(r)),
            Link::ReplayDownload { url, sha256, range: r } => format!(
                "{base}replay?url={}{}{}",
                pct_encode(&url.as_string()),
                sha256.map_or(String::new(), |h| format!("&sha256={}", h.hex())),
                range(r)
            ),
            Link::LadderSet(s) => format!("{base}ladder/set/{}", pct_encode(&s.link_form())),
            Link::Recap(s) => format!("{base}recap/{}", s.0),
            Link::Spectate(c) => format!("{base}spectate?code={}", c.link_form()),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the CLI's named flags

/// `melee <verb> --flag value ...` into the same [`Link`] (and through the same validators) as a link:
/// * `replay --sha256 H [--start N] [--end N] [--t 1m23s]`
/// * `replay --session ID --game N [--tb N] [...]`
/// * `replay --url https://... [--sha256 H] [...]`
/// * `ladder --set mrs:ID`
/// * `recap --share ID`
/// * `spectate --code TAG-123`
///
/// `args[0]` is the verb. Values are taken as given (no percent-decoding: a command line is not a link), but the same
/// size cap and control-character rule apply. An unknown flag is an error here (a link ignores unknown parameters;
/// a typo on a command line should not be silent).
pub fn from_flags(args: &[String]) -> Result<Link, Reject> {
    let verb = args.first().map(String::as_str).unwrap_or("");
    let (known, path_flag): (&[&'static str], Option<&str>) = match verb {
        "replay" => (REPLAY_PARAMS, None),
        "spectate" => (SPECTATE_PARAMS, None),
        "ladder" => (&[], Some("set")),
        "recap" => (&[], Some("share")),
        _ => return Err(Reject::Verb),
    };
    let mut params = Params { known, got: Vec::new() };
    let mut path: Vec<String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let flag = args[i].strip_prefix("--").ok_or_else(|| Reject::Flag(args[i].clone()))?;
        let v = args.get(i + 1).ok_or(Reject::Missing("a flag's value"))?;
        if v.len() > MAX_VALUE {
            return Err(Reject::Syntax("a value over 256 bytes"));
        }
        if v.chars().any(char::is_control) {
            return Err(Reject::Syntax("a control character in a value"));
        }
        if Some(flag) == path_flag {
            if !path.is_empty() {
                return Err(Reject::Conflict("a flag given twice"));
            }
            if verb == "ladder" {
                path.push("set".into());
            }
            path.push(v.clone());
        } else if known.contains(&flag) {
            params.set(flag, v.clone())?;
        } else {
            return Err(Reject::Flag(args[i].clone()));
        }
        i += 2;
    }
    let p: Vec<&str> = path.iter().map(String::as_str).collect();
    build(verb, &p, &params)
}

// ---------------------------------------------------------------------------------------------------------------
// rate limit

/// At most one link per [`RateLimit::PERIOD`]: a page cannot flood the game with links.
#[derive(Default)]
pub struct RateLimit {
    last: Option<std::time::Instant>,
}

impl RateLimit {
    pub const PERIOD: std::time::Duration = std::time::Duration::from_secs(1);
    /// Whether a link arriving at `now` is accepted (it then starts the next period).
    pub fn allow(&mut self, now: std::time::Instant) -> bool {
        if self.last.is_some_and(|t| now.saturating_duration_since(t) < Self::PERIOD) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

#[cfg(test)]
mod tests;
