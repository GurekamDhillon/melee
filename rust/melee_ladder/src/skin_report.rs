//! The skin report (skins everywhere, plan Task 8; the contract is amendment A7 §1): at Game Start of a ladder set
//! game whose local port shows a shareable sourced skin, the ladder worker thread posts
//! `POST /ladder/api/skins/report` with the ladder bearer token. Answers: 204 done; any other 4xx (400 `bad_report`,
//! 403 `not_your_set`, ...) dropped with one log line; 429, 5xx and no answer retried with backoff, honouring
//! Retry-After, given up once the set is over. The game thread only queues (ladder_client::report_skin).
//!
//! Engine-free on purpose (the ladder code is moving to its own crate): plain data in, a JSON body and a retry verdict
//! out; the caller supplies the HTTP post and the "is the set still on" check.
use std::time::{Duration, Instant};

/// A skin's identity as the report carries it (amendment A1: the partner pair, both or neither).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReportSkin {
    pub nucleus_mod: i64,
    pub nucleus_file: i64,
    pub sha256: [u8; 32],
    /// (partner_file, partner_sha256)
    pub partner: Option<(i64, [u8; 32])>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkinReport {
    pub set_id: i64,
    pub game_no: i64,
    pub game_key: String,
    /// 1-based
    pub port: u8,
    /// the external character id
    pub character: u8,
    /// the retail costume on the Slippi wire (the skin's `like`)
    pub colour: u8,
    pub skin: ReportSkin,
}

fn hex(h: &[u8; 32]) -> String {
    h.iter().map(|b| format!("{b:02x}")).collect()
}

/// A JSON string literal (the game key carries a match id from the wire).
fn q(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// The A7 §1 body, keys in the contract's order.
pub fn body(r: &SkinReport) -> String {
    let (pf, ps) = match r.skin.partner {
        Some((f, h)) => (f.to_string(), q(&hex(&h))),
        None => ("null".into(), "null".into()),
    };
    format!(
        "{{\"v\":1,\"set_id\":{},\"game_no\":{},\"game_key\":{},\"port\":{},\"character\":{},\"colour\":{},\"skin\":{{\"nucleus_mod\":{},\"nucleus_file\":{},\"sha256\":{},\"partner_file\":{pf},\"partner_sha256\":{ps}}}}}",
        r.set_id,
        r.game_no,
        q(&r.game_key),
        r.port,
        r.character,
        r.colour,
        r.skin.nucleus_mod,
        r.skin.nucleus_file,
        q(&hex(&r.skin.sha256))
    )
}

/// The site's `ladder::ingest::game_key`: `m:{match_id}#{game_number}:{seed:08x}` when the game has a match id and a
/// game number, else `s:{seed:08x}:{stage}:{a}:{b}`. `players` are (port, external character) of the two players; per
/// the A7 contract text `a` is the lower port's character and `b` the higher's (see the A7 laptop note: the site code
/// orders them by set side; the desktop reconciles).
/// Whether two ports can form the port-ordered s-form (the site's shared vectors: 1-based, 1..4, distinct).
pub fn ports_valid(a: u8, b: u8) -> bool {
    (1..=4).contains(&a) && (1..=4).contains(&b) && a != b
}

pub fn game_key(match_id: Option<&str>, game_number: Option<u32>, seed: u32, stage: u16, players: [(u8, u8); 2]) -> String {
    match (match_id.filter(|m| !m.is_empty()), game_number) {
        (Some(m), Some(n)) => format!("m:{m}#{n}:{seed:08x}"),
        _ => {
            let (lo, hi) = if players[0].0 <= players[1].0 { (players[0], players[1]) } else { (players[1], players[0]) };
            format!("s:{seed:08x}:{stage}:{}:{}", lo.1, hi.1)
        }
    }
}

/// External character ids the partner rule names.
pub const CHAR_ZELDA: u8 = 18;
pub const CHAR_SHEIK: u8 = 19;

/// One Game Start player as the report needs it: present, external character, the retail colour on the wire, and the
/// shown skin when it is a shareable sourced one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartPlayer {
    pub present: bool,
    pub character: u8,
    pub colour: u8,
    pub skin: Option<ReportSkin>,
}

/// The report for this Game Start, if one is due: only in a ladder set (`set_id` != 0), only for the local port
/// (0-based, from the online state), only when that port shows a shareable sourced skin.
#[allow(clippy::too_many_arguments)]
pub fn at_game_start(set_id: i64, game_no: i64, local_port: i8, players: &[StartPlayer; 4], match_id: Option<&str>, game_number: Option<u32>, seed: u32, stage: u16) -> Option<SkinReport> {
    if set_id == 0 || !(0..4).contains(&local_port) {
        return None;
    }
    let me = players[local_port as usize];
    let skin = me.skin.filter(|_| me.present)?;
    let opp = (0..4).find(|&i| i != local_port as usize && players[i].present)?;
    if !ports_valid(local_port as u8 + 1, opp as u8 + 1) {
        return None;
    }
    let key = game_key(match_id, game_number, seed, stage, [(local_port as u8 + 1, me.character), (opp as u8 + 1, players[opp].character)]);
    // a skin with a partner is reported under its main fighter (the site's partner rule, skins/mod.rs check_partner:
    // only Ice Climbers 14 and Zelda 18 take one): a Zelda skin played as Sheik (19) is Zelda's
    let character = if skin.partner.is_some() && me.character == CHAR_SHEIK { CHAR_ZELDA } else { me.character };
    Some(SkinReport { set_id, game_no, game_key: key, port: local_port as u8 + 1, character, colour: me.colour, skin })
}

/// What to do after one post.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Done,
    /// dropped, with the reason for the one log line
    Drop(String),
    Retry(Duration),
}

/// One post's answer: Ok((status, Retry-After seconds, the error `code` if the body had one)), Err = no answer.
pub type Answer = Result<(u16, Option<u32>, Option<String>), String>;

/// The wait before try `tries + 1` (tries counts the posts made): 2, 4, 8 ... seconds, at most two minutes.
pub fn backoff(tries: u32) -> Duration {
    Duration::from_secs(2u64.saturating_pow(tries.clamp(1, 7)).min(120))
}

/// The A7 retry rule.
pub fn verdict(a: &Answer, tries: u32) -> Verdict {
    match a {
        Ok((204, _, _)) | Ok((200, _, _)) => Verdict::Done,
        Ok((429, ra, _)) => Verdict::Retry(ra.map_or_else(|| backoff(tries), |s| Duration::from_secs((s as u64).clamp(1, 3600)))),
        Ok((s, ra, _)) if (500..600).contains(s) => Verdict::Retry(ra.map_or_else(|| backoff(tries), |s| Duration::from_secs((s as u64).clamp(1, 3600)))),
        Ok((s, _, code)) => Verdict::Drop(format!("HTTP {s} {}", code.as_deref().unwrap_or("-"))),
        Err(_) => Verdict::Retry(backoff(tries)),
    }
}

struct Pending {
    r: SkinReport,
    tries: u32,
    next_at: Instant,
}

/// The reports waiting to go (the ladder worker owns it; the game thread pushes through ladder_client).
#[derive(Default)]
pub struct Queue {
    v: Vec<Pending>,
}

impl Queue {
    pub fn push(&mut self, r: SkinReport, now: Instant) {
        // one report per (set, game): a later one for the same game replaces it
        self.v.retain(|p| !(p.r.set_id == r.set_id && p.r.game_no == r.game_no));
        self.v.push(Pending { r, tries: 0, next_at: now });
    }
    /// No token to post with: drop the reports of finished sets, and put the rest off by `wait`.
    pub fn without_token(&mut self, now: Instant, set_live: &dyn Fn(i64) -> bool, wait: Duration) -> Vec<String> {
        let mut log = Vec::new();
        self.v.retain_mut(|p| {
            if !set_live(p.r.set_id) {
                log.push(format!("skin report set {} game {} port {}: given up, the set is over (no sign-in)", p.r.set_id, p.r.game_no, p.r.port));
                return false;
            }
            p.next_at = p.next_at.max(now + wait);
            true
        });
        log
    }
    /// Take another queue's reports (pushed while this one was out being posted).
    pub fn absorb(&mut self, other: &mut Queue) {
        for p in other.v.drain(..) {
            self.v.retain(|x| !(x.r.set_id == p.r.set_id && x.r.game_no == p.r.game_no));
            self.v.push(p);
        }
    }
    pub fn len(&self) -> usize {
        self.v.len()
    }
    pub fn is_empty(&self) -> bool {
        self.v.is_empty()
    }
    /// How long until the next report is due (None: nothing queued).
    pub fn next_due_in(&self, now: Instant) -> Option<Duration> {
        self.v.iter().map(|p| p.next_at.saturating_duration_since(now)).min()
    }
    /// Post every due report; drop the ones whose set is over (`set_live(set_id)` false). Returns the log lines.
    pub fn step(&mut self, now: Instant, set_live: &dyn Fn(i64) -> bool, post: &mut dyn FnMut(&str) -> Answer) -> Vec<String> {
        let mut log = Vec::new();
        let mut keep = Vec::new();
        for mut p in std::mem::take(&mut self.v) {
            let tag = format!("skin report set {} game {} port {}", p.r.set_id, p.r.game_no, p.r.port);
            if !set_live(p.r.set_id) {
                log.push(format!("{tag}: given up, the set is over (after {} tries)", p.tries));
                continue;
            }
            if p.next_at > now {
                keep.push(p);
                continue;
            }
            let a = post(&body(&p.r));
            p.tries += 1;
            match verdict(&a, p.tries) {
                Verdict::Done => log.push(format!("{tag}: reported")),
                Verdict::Drop(why) => log.push(format!("{tag}: dropped ({why})")),
                Verdict::Retry(after) => {
                    let why = match &a {
                        Ok((s, _, _)) => format!("HTTP {s}"),
                        Err(e) => e.clone(),
                    };
                    log.push(format!("{tag}: {why}, again in {} s", after.as_secs()));
                    p.next_at = now + after;
                    keep.push(p);
                }
            }
        }
        self.v = keep;
        log
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    fn rep(set: i64, game: i64) -> SkinReport {
        SkinReport {
            set_id: set,
            game_no: game,
            game_key: "m:mode.direct-2026-12-12T00:00:00.00-abc#2:1a2b3c4d".into(),
            port: 1,
            character: 12,
            colour: 0,
            skin: ReportSkin { nucleus_mod: 12816, nucleus_file: 7271, sha256: [0xab; 32], partner: None },
        }
    }

    #[test]
    fn body_shape_is_overview_example() {
        let b = body(&SkinReport { set_id: 4182, game_no: 2, game_key: "m:X#2:1a2b3c4d".into(), ..rep(0, 0) });
        let h = "ab".repeat(32);
        assert_eq!(
            b,
            format!(r#"{{"v":1,"set_id":4182,"game_no":2,"game_key":"m:X#2:1a2b3c4d","port":1,"character":12,"colour":0,"skin":{{"nucleus_mod":12816,"nucleus_file":7271,"sha256":"{h}","partner_file":null,"partner_sha256":null}}}}"#)
        );
        let mut p = rep(1, 1);
        p.skin.partner = Some((7272, [0xcd; 32]));
        let b = body(&p);
        assert!(b.ends_with(&format!(r#""partner_file":7272,"partner_sha256":"{}"}}}}"#, "cd".repeat(32))), "{b}");
        // a match id with a quote stays valid JSON
        let mut p = rep(1, 1);
        p.game_key = "m:a\"b#1:00000000".into();
        assert!(body(&p).contains(r#""game_key":"m:a\"b#1:00000000""#));
    }

    /// Vectors computed from the site's `game_key` (site-download ingest.rs:441; the site has no unit tests for it).
    #[test]
    fn game_key_matches_site_vectors() {
        // m-form: a match id and a game number
        assert_eq!(game_key(Some("mode.ranked-2026-12-12T03:04:05.06-0"), Some(2), 0x1a2b3c4d, 31, [(1, 2), (2, 20)]), "m:mode.ranked-2026-12-12T03:04:05.06-0#2:1a2b3c4d");
        // s-form: no match id (or no game number): seed, stage, the lower port's character, the higher port's
        assert_eq!(game_key(None, None, 0x00c0ffee, 8, [(1, 2), (4, 20)]), "s:00c0ffee:8:2:20");
        // s-form with the ports given the other way round: the same key
        assert_eq!(game_key(None, Some(3), 0x00c0ffee, 8, [(4, 20), (1, 2)]), "s:00c0ffee:8:2:20");
        assert_eq!(game_key(Some(""), Some(1), 7, 2, [(2, 9), (1, 0)]), "s:00000007:2:0:9");
    }

    #[test]
    fn retry_rule() {
        assert_eq!(verdict(&Ok((204, None, None)), 1), Verdict::Done);
        assert!(matches!(verdict(&Ok((400, None, Some("bad_report".into()))), 1), Verdict::Drop(w) if w.contains("bad_report")));
        assert!(matches!(verdict(&Ok((403, None, Some("not_your_set".into()))), 1), Verdict::Drop(_)));
        assert_eq!(verdict(&Ok((429, Some(30), None)), 1), Verdict::Retry(Duration::from_secs(30)));
        assert_eq!(verdict(&Ok((429, None, None)), 3), Verdict::Retry(Duration::from_secs(8)));
        assert_eq!(verdict(&Ok((503, None, None)), 1), Verdict::Retry(Duration::from_secs(2)));
        assert_eq!(verdict(&Err("offline".into()), 9), Verdict::Retry(Duration::from_secs(120)));
    }

    /// A loopback ladder API answering scripted (status, extra headers, body) in order; records each request.
    fn mock(script: Vec<(u16, &'static str, &'static str)>) -> (u16, Arc<Mutex<Vec<String>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let seen: Arc<Mutex<Vec<String>>> = Default::default();
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for (status, extra, body) in script {
                let Ok((mut c, _)) = l.accept() else { return };
                c.set_read_timeout(Some(Duration::from_secs(5))).ok();
                let mut req = Vec::new();
                let mut b = [0u8; 4096];
                loop {
                    let n = c.read(&mut b).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&b[..n]);
                    if let Some(h) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&req[..h]).to_string();
                        let len = head.lines().find_map(|l| l.strip_prefix("Content-Length: ").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                        if req.len() >= h + 4 + len {
                            break;
                        }
                    }
                }
                s2.lock().unwrap().push(String::from_utf8_lossy(&req).to_string());
                let _ = c.write_all(format!("HTTP/1.1 {status} X\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        (port, seen)
    }

    fn post_to(port: u16) -> impl FnMut(&str) -> Answer {
        move |b: &str| crate::api::call_answer(&crate::api::Base::loopback(port), "POST", "/ladder/api/skins/report", "tok", Some(b))
    }

    #[test]
    fn answers_through_a_loopback_mock() {
        // 429 with Retry-After, then 5xx, then 204: three posts, the waits honoured, then done
        let (port, seen) = mock(vec![(429, "Retry-After: 7\r\n", r#"{"code":"rate"}"#), (503, "", ""), (204, "", "")]);
        let mut q = Queue::default();
        let t0 = Instant::now();
        q.push(rep(9, 1), t0);
        let live = |_: i64| true;
        let mut post = post_to(port);
        let l = q.step(t0, &live, &mut post);
        assert!(l[0].contains("HTTP 429, again in 7 s"), "{l:?}");
        assert_eq!(q.next_due_in(t0), Some(Duration::from_secs(7)));
        // not due yet: nothing posted
        assert!(q.step(t0 + Duration::from_secs(3), &live, &mut post).is_empty());
        let l = q.step(t0 + Duration::from_secs(7), &live, &mut post);
        assert!(l[0].contains("HTTP 503, again in 4 s"), "{l:?}");
        let l = q.step(t0 + Duration::from_secs(11), &live, &mut post);
        assert!(l[0].ends_with("reported") && q.is_empty(), "{l:?}");
        let s = seen.lock().unwrap();
        assert_eq!(s.len(), 3);
        assert!(s[0].starts_with("POST /ladder/api/skins/report ") && s[0].contains("Authorization: Bearer tok") && s[0].contains(r#""set_id":9"#));
    }

    #[test]
    fn four_hundreds_drop_with_one_line() {
        let (port, seen) = mock(vec![(400, "", r#"{"code":"bad_report"}"#), (403, "", r#"{"code":"not_your_set"}"#)]);
        let mut q = Queue::default();
        let t0 = Instant::now();
        q.push(rep(1, 1), t0);
        q.push(rep(1, 2), t0);
        let l = q.step(t0, &|_| true, &mut post_to(port));
        assert_eq!(l.len(), 2);
        assert!(l[0].contains("dropped (HTTP 400 bad_report)") && l[1].contains("dropped (HTTP 403 not_your_set)"), "{l:?}");
        assert!(q.is_empty());
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn offline_retries_then_gives_up_at_set_end() {
        // nothing listens on this port: no answer
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut q = Queue::default();
        let t0 = Instant::now();
        q.push(rep(5, 1), t0);
        let live = Arc::new(Mutex::new(true));
        let lv = live.clone();
        let set_live = move |_: i64| *lv.lock().unwrap();
        let mut post = post_to(free);
        let l = q.step(t0, &set_live, &mut post);
        assert!(l[0].contains("again in 2 s"), "{l:?}");
        let l = q.step(t0 + Duration::from_secs(2), &set_live, &mut post);
        assert!(l[0].contains("again in 4 s"), "{l:?}");
        // the set ends: the report is given up without another post
        *live.lock().unwrap() = false;
        let l = q.step(t0 + Duration::from_secs(60), &set_live, &mut post);
        assert!(l[0].contains("given up, the set is over (after 2 tries)") && q.is_empty(), "{l:?}");
    }

    fn sp(c: u8, k: u8, skin: bool) -> StartPlayer {
        StartPlayer { present: true, character: c, colour: k, skin: skin.then_some(ReportSkin { nucleus_mod: 1, nucleus_file: 2, sha256: [3; 32], partner: None }) }
    }

    #[test]
    fn not_sent_outside_a_set() {
        let p = [sp(2, 0, true), sp(20, 1, false), StartPlayer::default(), StartPlayer::default()];
        assert_eq!(at_game_start(0, 1, 0, &p, Some("m"), Some(1), 1, 2), None);
        let r = at_game_start(7, 3, 0, &p, Some("m"), Some(3), 0xabc, 2).unwrap();
        assert_eq!((r.set_id, r.game_no, r.port, r.character, r.colour, r.game_key.as_str()), (7, 3, 1, 2, 0, "m:m#3:00000abc"));
        // no local port known (a replay, a tool)
        assert_eq!(at_game_start(7, 3, -1, &p, None, None, 1, 2), None);
    }

    #[test]
    fn not_sent_for_local_only_row() {
        // the local port's costume is not a shareable sourced skin (a local-only row, or retail): nothing goes
        let p = [sp(2, 0, false), sp(20, 1, true), StartPlayer::default(), StartPlayer::default()];
        assert_eq!(at_game_start(7, 1, 0, &p, None, None, 1, 2), None);
        // the opponent's skin is never reported by this client; port 2 local with its own skin is
        let r = at_game_start(7, 1, 1, &p, None, None, 0x10, 31).unwrap();
        assert_eq!((r.port, r.game_key.as_str()), (2, "s:00000010:31:2:20"));
    }

    #[test]
    fn no_token_backs_off_and_drops_ended_sets() {
        let mut q = Queue::default();
        let t = Instant::now();
        q.push(rep(1, 1), t);
        q.push(rep(2, 1), t);
        let l = q.without_token(t, &|set| set == 1, Duration::from_secs(60));
        assert_eq!((q.len(), l.len()), (1, 1));
        assert_eq!(q.next_due_in(t), Some(Duration::from_secs(60)));
    }

    #[test]
    fn a_zelda_skin_played_as_sheik_is_reported_as_zelda() {
        let mut me = sp(CHAR_SHEIK, 0, true);
        me.skin.as_mut().unwrap().partner = Some((9, [9; 32]));
        let p = [me, sp(2, 0, false), StartPlayer::default(), StartPlayer::default()];
        assert_eq!(at_game_start(7, 1, 0, &p, Some("m"), Some(1), 1, 2).unwrap().character, CHAR_ZELDA);
        // Sheik without a partner (not a Zelda skin): as played
        let p = [sp(CHAR_SHEIK, 0, true), sp(2, 0, false), StartPlayer::default(), StartPlayer::default()];
        assert_eq!(at_game_start(7, 1, 0, &p, Some("m"), Some(1), 1, 2).unwrap().character, CHAR_SHEIK);
    }

    /// The site's shared vectors (melee-autobracket skins-plan 021c6ad, docs/test-vectors/skin-game-keys.json, copied
    /// as tests/fixtures/skin-game-keys.json): from each side-ordered key and the two sides' ports, the client's
    /// port-ordered key must be `port_key`; a null `port_key` means no port-ordered key can be formed (the client
    /// sends none for such ports).
    #[test]
    fn site_shared_game_key_vectors() {
        let j = crate::json::Json::parse(include_str!("../tests/fixtures/skin-game-keys.json")).unwrap();
        let rows = j.arr();
        assert!(rows.len() >= 11);
        for r in rows {
            let name = r.get("name").and_then(|v| v.str()).unwrap();
            let side = r.get("side_key").and_then(|v| v.str()).unwrap();
            let ports: Vec<Option<u8>> = r.get("ports").unwrap().arr().iter().map(|p| p.num().map(|n| n as u8)).collect();
            let want = r.get("port_key").and_then(|v| v.str());
            let got = if let Some(m) = side.strip_prefix("m:") {
                // m:{match_id}#{n}:{seed}: the ports do not enter it
                let (id, rest) = m.rsplit_once('#').unwrap();
                let (n, seed) = rest.split_once(':').unwrap();
                let (pa, pb) = (ports[0].unwrap_or(1), ports[1].unwrap_or(2));
                Some(game_key(Some(id), n.parse().ok(), u32::from_str_radix(seed, 16).unwrap(), 0, [(pa, 0), (pb, 0)]))
            } else {
                let f: Vec<&str> = side.trim_start_matches("s:").split(':').collect();
                let (seed, stage, ca, cb) = (u32::from_str_radix(f[0], 16).unwrap(), f[1].parse().unwrap(), f[2].parse().unwrap(), f[3].parse().unwrap());
                match (ports[0], ports[1]) {
                    (Some(a), Some(b)) if ports_valid(a, b) => Some(game_key(None, None, seed, stage, [(a, ca), (b, cb)])),
                    _ => None,
                }
            };
            assert_eq!(got.as_deref(), want, "vector {name}");
        }
    }

    #[test]
    fn one_report_per_game() {
        let mut q = Queue::default();
        let t = Instant::now();
        q.push(rep(1, 1), t);
        q.push(rep(1, 1), t);
        q.push(rep(1, 2), t);
        assert_eq!(q.len(), 2);
    }
}
