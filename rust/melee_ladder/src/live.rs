//! A ladder game's live push, its engine-free half (moved from the game's `ladder_live.rs`; site `ladder/live_push.rs`):
//! which side of a set pushes ([`pushes`], [`decide`]), one game's ingest messages as the site's live relay takes them
//! ([`GameLog`]: `start_game`, `game_event` with base64 `.slp` event bytes in whole-event chunks, `end_game`, cursors
//! from 0, capped at [`MAX_LOG_BYTES`]), the push URL, the `connect_request` / `keepalive` messages and the
//! `connect_reply` reader, and what a refused upgrade means ([`refused_status`], [`refusal_final`]).
//!
//! Not here: the game thread's frame taps, the bounded queue and the sender thread with its WebSocket (`melee`'s
//! `ladder_live.rs`, on `melee_net::slippi_mm::Ws`, which is not engine-free). The shared fixture
//! `tests/fixtures/ladder_live_push.jsonl` (also in the site's repo) is the contract both sides are tested against.
use crate::json::Json;

/// The messages kept for one game at most (JSON text; a game's events are a few MB).
pub const MAX_LOG_BYTES: usize = 96 << 20;
/// The largest `game_event` payload (bytes before base64; an event larger than that is one chunk). The game's
/// `live_out.rs` value.
pub const MAX_PAYLOAD: usize = 768;

/// The client's first message on every connection (and the end's check of what the site has).
pub const CONNECT_REQUEST: &str = "{\"type\":\"connect_request\",\"cursor\":0,\"version\":1}";
/// Sent when there is nothing to send for a while.
pub const KEEPALIVE_MSG: &str = "{\"type\":\"keepalive\"}";

/// The push URL of a set's game: `wss://<host>:<port>/ladder/api/sets/{set}/games/{game}/live` (`ws://` on the
/// loopback mock's plain base).
pub fn push_url(b: &crate::api::Base, set: i64, game: i64) -> String {
    format!("{}://{}:{}/ladder/api/sets/{set}/games/{game}/live", if b.secure { "wss" } else { "ws" }, b.host, b.port)
}

/// The site's cursor in a `connect_reply` (`None`: not JSON, or not a `connect_reply`).
pub fn connect_reply_cursor(text: &str) -> Option<usize> {
    match Json::parse(text) {
        Some(j) if j.get("type").and_then(|v| v.str()) == Some("connect_reply") => Some(j.get("cursor").and_then(|v| v.num()).unwrap_or(0.0).max(0.0) as usize),
        _ => None,
    }
}

/// Normalised connect code: trimmed, upper case.
fn norm(c: &str) -> String {
    c.trim().to_ascii_uppercase()
}

/// Whether this side pushes (pure, tested): the player whose normalised connect code sorts first (byte order).
pub fn pushes(own: &str, opp: &str) -> bool {
    norm(own) < norm(opp)
}

/// Whether a game starting now is pushed (pure, tested): `set` the ladder set connected for (0: none), `bracket` its
/// being a bracket set, `opp` the set's opponent's code, `codes` the game's human players' codes, `match_id` Slippi's.
pub fn decide(set: i64, bracket: bool, opp: &str, codes: &[String], match_id: &str) -> Result<(), &'static str> {
    if set == 0 {
        return Err("not in a ladder set");
    }
    if bracket {
        return Err("a bracket set (not pushed)");
    }
    if match_id.starts_with("mode.ranked") || match_id.starts_with("mode.unranked") {
        return Err("a Slippi ranked or unranked game");
    }
    if codes.len() != 2 {
        return Err("not a two-player online game");
    }
    let Some(own) = codes.iter().position(|c| norm(c) == norm(opp)).map(|i| &codes[1 - i]) else {
        return Err("not the set's opponent");
    };
    if !pushes(own, opp) {
        return Err("the opponent's side pushes");
    }
    Ok(())
}

// -------------------------------------------------------------------------------------------- the messages

/// One game's messages, as the site's relay takes them (live_out.rs's format, cursors from 0).
pub struct GameLog {
    pub set: i64,
    pub game: i64,
    pub msgs: Vec<String>,
    bytes: usize,
    sizes: [u16; 256],
    pub ended: bool,
    /// Past [`MAX_LOG_BYTES`]: closed early.
    pub cut: bool,
}

impl GameLog {
    pub fn new(set: i64, game: i64) -> GameLog {
        GameLog { set, game, msgs: Vec::new(), bytes: 0, sizes: [0; 256], ended: false, cut: false }
    }

    fn push(&mut self, ty: &str, payload: Option<&[u8]>) {
        let c = self.msgs.len();
        let m = match payload {
            Some(p) => format!("{{\"type\":\"{ty}\",\"cursor\":{c},\"next_cursor\":{},\"payload\":\"{}\"}}", c + 1, crate::json::b64(p)),
            None => format!("{{\"type\":\"{ty}\",\"cursor\":{c},\"next_cursor\":{}}}", c + 1),
        };
        self.bytes += m.len();
        self.msgs.push(m);
    }

    fn events(&mut self, raw: &[u8]) {
        if self.ended {
            return;
        }
        for c in chunks(raw, &self.sizes) {
            if self.bytes + c.len() * 2 > MAX_LOG_BYTES {
                self.cut = true;
                self.send_end_game();
                return;
            }
            self.push("game_event", Some(&c));
        }
    }

    /// The game's start (Event Payloads first: its sizes split the rest).
    pub fn start(&mut self, raw: &[u8]) {
        if let Some(s) = sizes_of(raw) {
            self.sizes = s;
        }
        self.push("start_game", None);
        self.events(raw);
    }

    pub fn data(&mut self, raw: &[u8]) {
        self.events(raw);
    }

    /// The Game End's bytes, then `end_game`.
    pub fn finish(&mut self, raw: &[u8]) {
        self.events(raw);
        self.send_end_game();
    }

    /// `end_game` (once).
    pub fn send_end_game(&mut self) {
        if !self.ended {
            self.push("end_game", None);
            self.ended = true;
        }
    }
}

// -------------------------------------------------------------------------------------------- .slp event chunks (copies of live_out.rs's)

/// Event sizes from an Event Payloads event (command byte -> payload size).
pub fn sizes_of(raw: &[u8]) -> Option<[u16; 256]> {
    if raw.first() != Some(&0x35) || raw.len() < 2 {
        return None;
    }
    let n = raw[1] as usize;
    let mut s = [0u16; 256];
    s[0x35] = n as u16;
    let mut o = 2;
    while o + 3 <= 1 + n && o + 3 <= raw.len() {
        s[raw[o] as usize] = u16::from_be_bytes([raw[o + 1], raw[o + 2]]);
        o += 3;
    }
    Some(s)
}

/// Split event bytes into chunks of whole events, each at most MAX_PAYLOAD (an event larger than that is one chunk).
pub fn chunks(raw: &[u8], sizes: &[u16; 256]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let (mut a, mut o) = (0, 0);
    while o < raw.len() {
        let sz = sizes[raw[o] as usize] as usize;
        if sz == 0 {
            // unknown command: keep the rest whole (never cut inside an event)
            o = raw.len();
            break;
        }
        let end = (o + 1 + sz).min(raw.len());
        if end - a > MAX_PAYLOAD && o > a {
            out.push(raw[a..o].to_vec());
            a = o;
        }
        o = end;
    }
    if o > a {
        out.push(raw[a..o].to_vec());
    }
    out
}

/// The HTTP status of a refused upgrade (`Ws::connect_with`'s "upgrade refused: HTTP/1.1 409 Conflict").
pub fn refused_status(e: &str) -> Option<u16> {
    let rest = e.strip_prefix("upgrade refused: ")?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// A refusal that will not change for this game (a 4xx other than 408 / 429).
pub fn refusal_final(status: u16) -> bool {
    (400..500).contains(&status) && status != 408 && status != 429
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../tests/fixtures/ladder_live_push.jsonl");

    fn unb64(s: &str) -> Vec<u8> {
        let v = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            _ => 63,
        } as u32;
        let mut out = Vec::new();
        for q in s.as_bytes().chunks(4) {
            let n = q.iter().enumerate().filter(|(_, &c)| c != b'=').fold(0u32, |a, (i, &c)| a | v(c) << (18 - 6 * i));
            let k = q.iter().filter(|&&c| c != b'=').count();
            out.extend_from_slice(&n.to_be_bytes()[1..k]);
        }
        out
    }

    /// The fixture: the input (kind, raw bytes) and the client's messages (connect_request first).
    fn fixture() -> (Vec<(String, Vec<u8>)>, Vec<String>) {
        let mut lines = FIXTURE.lines();
        let head = Json::parse(lines.next().unwrap()).unwrap();
        assert_eq!(head.get("fixture").and_then(|v| v.str()), Some("ladder-live-push"));
        let input = head.get("input").unwrap().arr().iter().map(|i| (i.get("kind").unwrap().str().unwrap().to_string(), unb64(i.get("raw").unwrap().str().unwrap()))).collect();
        (input, lines.map(str::to_string).collect())
    }

    fn log_of(input: &[(String, Vec<u8>)]) -> GameLog {
        let mut g = GameLog::new(5, 1);
        for (k, raw) in input {
            match k.as_str() {
                "start" => g.start(raw),
                "frame" => g.data(raw),
                "end" => g.finish(raw),
                _ => panic!("{k}"),
            }
        }
        g
    }

    /// The shared contract: the messages built from the fixture's input are the fixture's, byte for byte.
    #[test]
    fn messages_match_the_shared_fixture() {
        let (input, msgs) = fixture();
        assert_eq!(msgs[0], "{\"type\":\"connect_request\",\"cursor\":0,\"version\":1}");
        let g = log_of(&input);
        assert!(g.ended);
        assert_eq!(g.msgs, msgs[1..].to_vec());
    }

    #[test]
    fn who_pushes_is_one_side_only() {
        let opp = "BBB#2";
        assert!(pushes("AAA#1", opp) && !pushes(opp, "AAA#1"));
        assert!(pushes("aaa#1", "AAA#2"), "normalised");
        let codes = |a: &str, b: &str| vec![a.to_string(), b.to_string()];
        assert_eq!(decide(4, false, "BBB#2", &codes("AAA#1", "BBB#2"), "mode.direct-1"), Ok(()));
        // the other side of the same set does not
        assert!(decide(4, false, "AAA#1", &codes("AAA#1", "BBB#2"), "mode.direct-1").is_err());
        assert!(decide(0, false, "BBB#2", &codes("AAA#1", "BBB#2"), "").is_err(), "no set");
        assert!(decide(4, true, "BBB#2", &codes("AAA#1", "BBB#2"), "").is_err(), "a bracket set");
        assert!(decide(4, false, "BBB#2", &codes("AAA#1", "BBB#2"), "mode.ranked-x").is_err(), "ranked");
        assert!(decide(4, false, "BBB#2", &codes("AAA#1", "BBB#2"), "mode.unranked-x").is_err(), "unranked");
        assert!(decide(4, false, "BBB#2", &codes("AAA#1", "CCC#3"), "").is_err(), "another opponent");
        assert!(decide(4, false, "BBB#2", &[], "").is_err(), "offline or a replay: no codes");
    }

    #[test]
    fn refusals() {
        assert_eq!(refused_status("upgrade refused: HTTP/1.1 409 Conflict"), Some(409));
        assert_eq!(refused_status("connection refused"), None);
        assert!(refusal_final(409) && refusal_final(401) && refusal_final(404));
        assert!(!refusal_final(429) && !refusal_final(503) && !refusal_final(408));
    }

    #[test]
    fn a_long_game_is_cut_at_the_log_cap() {
        let mut g = GameLog::new(1, 1);
        let (input, _) = fixture();
        g.start(&input[0].1);
        let frame = &input[1].1;
        while !g.ended {
            g.data(frame);
        }
        assert!(g.cut && g.msgs.last().unwrap().contains("end_game"));
        assert!(g.bytes <= MAX_LOG_BYTES + 200);
    }

    #[test]
    fn urls_and_replies() {
        let b = crate::api::Base::real();
        assert_eq!(push_url(&b, 7, 2), "wss://melee.rs:443/ladder/api/sets/7/games/2/live");
        assert_eq!(push_url(&crate::api::Base::loopback(9), 7, 2), "ws://127.0.0.1:9/ladder/api/sets/7/games/2/live");
        assert_eq!(connect_reply_cursor(r#"{"type":"connect_reply","cursor":12}"#), Some(12));
        assert_eq!(connect_reply_cursor(r#"{"type":"connect_reply","cursor":-3}"#), Some(0));
        assert_eq!(connect_reply_cursor(r#"{"type":"connect_reply"}"#), Some(0));
        assert_eq!(connect_reply_cursor(r#"{"type":"error","cursor":12}"#), None);
        assert_eq!(connect_reply_cursor("nope"), None);
    }
}
