//! The ladder queue as the site reports it (moved from the game's `ladder_client.rs`): the account and queue states,
//! a pairing (`Matched`, `Waiting`) with its ruleset, and the parser of `GET /ladder/api/queue` (also `/me`'s `queue`
//! and `POST /ladder/api/presence`'s answer). Pure.
use crate::api as ladder_api;
use crate::json::Json;

/// A Slippi connect code's longest form (`TAG#1234`; the game's online code screen, `slippi_online::CODE_MAX`).
pub const CODE_MAX: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Acct {
    /// No issuer / client id configured in this build.
    NotSetUp,
    SignedOut,
    SigningIn,
    SignedIn { name: String, code: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ruleset {
    pub best_of: u8,
    pub stocks: u8,
    pub timer_secs: u32,
    pub legal_stages: Vec<u16>,
}

impl Ruleset {
    /// What Slippi Direct plays: 4 stocks, 8 minutes (the online ruleset). Anything else cannot be set up by us.
    pub fn direct_can_play(&self) -> bool {
        self.stocks == Self::direct_stocks() && self.timer_secs == 480 && !self.legal_stages.is_empty()
    }

    /// 4; TEST ONLY (loopback runs without real-net): `MELEE_SLIPPI_TEST_STOCKS`, which the Direct match then plays
    /// (slippi_np.rs), so a local site's 1-stock event is a ruleset the test can play end to end.
    fn direct_stocks() -> u8 {
        #[cfg(not(feature = "real-net"))]
        if let Some(n) = std::env::var("MELEE_SLIPPI_TEST_STOCKS").ok().and_then(|v| v.parse::<u8>().ok()).filter(|n| (1..=4).contains(n)) {
            return n;
        }
        4
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matched {
    pub set_id: i64,
    pub opponent: String,
    pub opponent_code: String,
    pub best_of: u8,
    /// `[me, opponent]`
    pub wins: [i64; 2],
    pub ruleset: Option<Ruleset>,
    /// A bracket set's event name (the site's `event.name`); `None` for a ladder set.
    pub event: Option<String>,
    /// A player dropped in the last game and the set waits for them to come back for the next one (the site's
    /// `rejoin`): until when, and whether it is this player who must.
    pub rejoin: Option<Rejoin>,
    /// A bracket set's procedure (the queue's `procedure`: preset and version); `None` for a ladder set, whose games
    /// stay on a random stage.
    pub procedure: Option<(String, u16)>,
    /// A ladder set's stage rule (the queue's flat `stage_rule` ... `excluded_stages`, [`crate::stage`]); `None` when the
    /// site has it off (then every game is on a random legal stage, as before).
    pub stage: Option<crate::stage::StageRule>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rejoin {
    pub until: i64,
    pub me: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Queue {
    Idle,
    Queued { joined_at: i64 },
    /// Paired, one client not seen yet (the site's ready check): `until` is the deadline, `seen` `[me, opponent]`.
    Waiting(Waiting),
    Matched(Matched),
    Cooldown { until: i64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub set_id: i64,
    pub opponent: String,
    pub opponent_code: String,
    pub until: i64,
    /// `[me, opponent]`: who the site has seen since the pairing.
    pub seen: [bool; 2],
}

/// A pairing to connect to: Slippi Direct with `code`, the stage pick limited to `stages`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connect {
    pub set_id: i64,
    pub code: String,
    pub stages: Vec<u16>,
}

/// `{"state": ...}` of `GET /ladder/api/queue` (and `me.queue`).
pub fn parse_queue(j: &Json) -> Option<Queue> {
    let i = |k: &str| j.get(k).and_then(Json::num).map(|n| n as i64);
    Some(match j.get("state")?.str()? {
        "idle" => Queue::Idle,
        "queued" => Queue::Queued { joined_at: i("joined_at").unwrap_or(0) },
        "cooldown" => Queue::Cooldown { until: i("until").unwrap_or(0) },
        "waiting" => {
            let seen = match j.get("seen") {
                Some(Json::Arr(a)) if a.len() == 2 => [a[0] == Json::Bool(true), a[1] == Json::Bool(true)],
                _ => [false, false],
            };
            Queue::Waiting(Waiting {
                set_id: i("set_id")?,
                opponent: j.get("opponent").and_then(Json::str).map(|s| ladder_api::clean(s, 24)).unwrap_or_default(),
                opponent_code: j.get("opponent_code").and_then(Json::str).filter(|c| code_ok(c))?.to_string(),
                until: i("until").unwrap_or(0),
                seen,
            })
        }
        "matched" => {
            let wins = match j.get("wins") {
                Some(Json::Arr(a)) if a.len() == 2 => [a[0].num().unwrap_or(0.0) as i64, a[1].num().unwrap_or(0.0) as i64],
                _ => [0, 0],
            };
            let ruleset = j.get("ruleset").map(|r| Ruleset {
                best_of: r.get("best_of").and_then(Json::num).unwrap_or(3.0) as u8,
                stocks: r.get("stocks").and_then(Json::num).unwrap_or(0.0) as u8,
                timer_secs: r.get("timer_secs").and_then(Json::num).unwrap_or(0.0) as u32,
                legal_stages: match r.get("legal_stages") {
                    Some(Json::Arr(a)) => a.iter().filter_map(Json::num).filter(|n| (0.0..=255.0).contains(n)).map(|n| n as u16).collect(),
                    _ => Vec::new(),
                },
            });
            let s = |k: &str| j.get(k).and_then(Json::str).map(|s| ladder_api::clean(s, 24)).unwrap_or_default();
            let event = j.get("event").and_then(|e| e.get("name")).and_then(Json::str).map(|n| ladder_api::clean(n, 24)).filter(|n| !n.is_empty());
            let rejoin = j.get("rejoin").and_then(|r| Some(Rejoin { until: r.get("until")?.num()? as i64, me: r.get("side").and_then(Json::str) == Some("me") }));
            let procedure = j.get("procedure").filter(|p| **p != Json::Null).and_then(|p| Some((ladder_api::clean(p.get("preset")?.str()?, 32), p.get("version").and_then(Json::num).unwrap_or(1.0) as u16)));
            Queue::Matched(Matched {
                set_id: i("set_id")?,
                opponent: s("opponent"),
                opponent_code: j.get("opponent_code").and_then(Json::str).filter(|c| code_ok(c))?.to_string(),
                best_of: j.get("best_of").and_then(Json::num).unwrap_or(3.0) as u8,
                wins,
                ruleset,
                event,
                rejoin,
                procedure,
                stage: crate::stage::parse(j),
            })
        }
        _ => return None,
    })
}

/// A Slippi connect code as the online code screen takes it: 2-4 letters / digits... `TAG#123`, at most 8 characters.
pub fn code_ok(c: &str) -> bool {
    let Some((tag, num)) = c.split_once('#') else { return false };
    c.len() <= CODE_MAX && (1..=4).contains(&tag.len()) && tag.bytes().all(|b| b.is_ascii_alphanumeric()) && !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_answers() {
        let j = Json::parse(r#"{"state":"matched","set_id":7,"opponent":"Zest","opponent_code":"ZEST#2","best_of":3,"wins":[1,0],"opponent_main":null,"ruleset":{"best_of":3,"stocks":4,"timer_secs":480,"legal_stages":[2,3,8,28,31,32]}}"#).unwrap();
        let Some(Queue::Matched(m)) = parse_queue(&j) else { panic!() };
        assert_eq!((m.set_id, m.opponent_code.as_str(), m.wins), (7, "ZEST#2", [1, 0]));
        assert!(m.ruleset.as_ref().unwrap().direct_can_play());
        assert_eq!(parse_queue(&Json::parse(r#"{"state":"queued","joined_at":100,"window":50}"#).unwrap()), Some(Queue::Queued { joined_at: 100 }));
        assert_eq!(parse_queue(&Json::parse(r#"{"state":"idle"}"#).unwrap()), Some(Queue::Idle));
        // an opponent code the code screen could not take is refused
        assert_eq!(parse_queue(&Json::parse(r#"{"state":"matched","set_id":1,"opponent_code":"TOOLONGTAG#1"}"#).unwrap()), None);
        let r = Ruleset { best_of: 3, stocks: 3, timer_secs: 480, legal_stages: vec![31] };
        assert!(!r.direct_can_play());
    }

    #[test]
    fn codes() {
        assert!(code_ok("ZEST#2") && code_ok("AB#1234") && !code_ok("ZEST2") && !code_ok("ABCDE#1") && !code_ok("AB#") && !code_ok("A B#1"));
        assert!(code_ok("ABCD#123") && !code_ok("ABCD#1234"), "at most CODE_MAX characters");
    }
}
