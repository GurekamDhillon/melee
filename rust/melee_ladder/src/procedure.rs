//! A bracket set's procedure as the game reads it (scratch/bracket-strikes-plan.md G2; the site's
//! docs/set-procedure.md, JSON frozen Dec 7): the `ProcedureState` parser and the pure helpers the procedure client
//! (ladder_client.rs, its own long-poll thread) and the select (ladder_ranked.rs -> `slippi_css::PROC`) use.
//!
//! The site is the only authority: this client never decides a stage, a coin, a timeout or a random move. It shows the
//! state, sends the player's moves, and locks in what the site settled. Nothing here runs during an online fight.
use crate::json::Json;

/// The step kinds this build can show itself (`X-Procedure-Steps`); sent only when our features carry them.
pub const STEPS_HEADER: &str = "character,strike,ban,pick";
/// Long-poll wait (seconds; the site allows up to 25). Under the API's 15 s read timeout.
pub const LONG_POLL_S: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Procedure,
    Ready,
    Playing,
    RejoinWait,
    Review,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    Coin,
    Character,
    Strike,
    Ban,
    Pick,
    RandomStage,
    /// A kind this build does not know (the protocol's additive kinds): the set page takes it (hand-off).
    Unknown,
}

impl StepKind {
    pub fn parse(s: &str) -> StepKind {
        match s {
            "coin" => StepKind::Coin,
            "character" => StepKind::Character,
            "strike" => StepKind::Strike,
            "ban" => StepKind::Ban,
            "pick" => StepKind::Pick,
            "random_stage" => StepKind::RandomStage,
            _ => StepKind::Unknown,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            StepKind::Coin => "coin",
            StepKind::Character => "character",
            StepKind::Strike => "strike",
            StepKind::Ban => "ban",
            StepKind::Pick => "pick",
            StepKind::RandomStage => "random_stage",
            StepKind::Unknown => "unknown",
        }
    }
    /// A step played on the stage select.
    pub fn on_stages(self) -> bool {
        matches!(self, StepKind::Strike | StepKind::Ban | StepKind::Pick)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Me,
    Opponent,
    Both,
    Site,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub kind: StepKind,
    pub who: Who,
    pub left: u8,
    /// Unix seconds (wall time as of the answer).
    pub deadline: i64,
    pub timer_s: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Open,
    OutOfPool,
    Struck,
    Banned,
    WonHere,
    Chosen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Me,
    Opponent,
    Organiser,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stage {
    pub id: u16,
    pub cell: Cell,
    pub by: Option<By>,
}

/// A declaration: `None` not yet; the opponent's blind pick reads `Hidden` until both are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Char {
    None,
    Id(u8),
    Hidden,
    TimedOut,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcState {
    pub set_id: i64,
    pub rev: u32,
    pub game_no: u8,
    pub best_of: u8,
    /// `[me, opponent]`
    pub score: [u8; 2],
    pub phase: Phase,
    /// The site hands the current step to the clients (`front: "game"`).
    pub front_game: bool,
    pub step: Option<Step>,
    /// Game 1's coin: this player strikes first.
    pub first_mover_me: Option<bool>,
    /// `[me, opponent]`
    pub missed: [u8; 2],
    pub stages: Vec<Stage>,
    /// `[me, opponent]`
    pub chars: [Char; 2],
    pub chosen_stage: Option<u16>,
    /// The last move the site played for a timed-out turn: its kind and whether it was this player's.
    pub last_auto: Option<(StepKind, bool)>,
    pub by_organiser: bool,
    /// A game played on another stage the players may keep: `(game, me, opponent)`.
    pub keep: Option<(u8, bool, bool)>,
    /// Paused by an organiser (`Some(true)`) or for a rejoin (`Some(false)`).
    pub paused: Option<bool>,
    /// The wait for a player: until when, and whether it is this player.
    pub rejoin: Option<(i64, bool)>,
    pub web_url: String,
}

fn who(s: Option<&str>) -> Option<Who> {
    Some(match s? {
        "me" => Who::Me,
        "opponent" => Who::Opponent,
        "both" => Who::Both,
        "site" => Who::Site,
        _ => return None,
    })
}

fn by(s: Option<&str>) -> Option<By> {
    Some(match s? {
        "me" => By::Me,
        "opponent" => By::Opponent,
        "organiser" => By::Organiser,
        _ => return None,
    })
}

fn char_of(j: Option<&Json>) -> Char {
    match j {
        Some(Json::Num(n)) if (0.0..=25.0).contains(n) => Char::Id(*n as u8),
        Some(Json::Str(s)) if s == "hidden" => Char::Hidden,
        Some(Json::Str(s)) if s == "timed_out" => Char::TimedOut,
        _ => Char::None,
    }
}

/// `ProcedureState` (pure, tested). None when it is not one (no set id, rev or phase).
pub fn parse(j: &Json) -> Option<ProcState> {
    let num = |j: &Json, k: &str| j.get(k).and_then(Json::num);
    let small = |v: Option<f64>| v.filter(|n| (0.0..=255.0).contains(n)).map(|n| n as u8);
    let phase = match j.get("phase")?.str()? {
        "procedure" => Phase::Procedure,
        "ready" => Phase::Ready,
        "playing" => Phase::Playing,
        "rejoin_wait" => Phase::RejoinWait,
        "review" => Phase::Review,
        "done" => Phase::Done,
        _ => Phase::Review,
    };
    let step = j.get("step").filter(|s| **s != Json::Null).and_then(|s| {
        Some(Step {
            kind: StepKind::parse(s.get("kind")?.str()?),
            who: who(s.get("who").and_then(Json::str)).unwrap_or(Who::Site),
            left: small(num(s, "left")).unwrap_or(0),
            deadline: num(s, "deadline").map_or(0, |d| d as i64),
            timer_s: num(s, "timer_s").filter(|n| (0.0..=65535.0).contains(n)).map_or(0, |n| n as u16),
        })
    });
    let pair = |k: &str| -> [u8; 2] {
        match j.get(k) {
            Some(Json::Arr(a)) if a.len() == 2 => [small(a[0].num()).unwrap_or(0), small(a[1].num()).unwrap_or(0)],
            Some(o @ Json::Obj(_)) => [small(num(o, "me")).unwrap_or(0), small(num(o, "opponent")).unwrap_or(0)],
            _ => [0, 0],
        }
    };
    let stages = j
        .get("stages")
        .map(Json::arr)
        .unwrap_or(&[])
        .iter()
        .take(32)
        .filter_map(|s| {
            let id = num(s, "id").filter(|n| (0.0..=255.0).contains(n))? as u16;
            let cell = match s.get("state")?.str()? {
                "open" => Cell::Open,
                "out_of_pool" => Cell::OutOfPool,
                "struck" => Cell::Struck,
                "banned" => Cell::Banned,
                "won_here" => Cell::WonHere,
                "chosen" => Cell::Chosen,
                _ => Cell::OutOfPool,
            };
            Some(Stage { id, cell, by: by(s.get("by").and_then(Json::str)) })
        })
        .collect();
    let chars = j.get("characters");
    let keep = j.get("keep").filter(|k| **k != Json::Null).and_then(|k| {
        Some((small(num(k, "game"))?, k.get("me") == Some(&Json::Bool(true)), k.get("opponent") == Some(&Json::Bool(true))))
    });
    Some(ProcState {
        set_id: num(j, "set_id")? as i64,
        rev: num(j, "rev").filter(|n| *n >= 0.0)? as u32,
        game_no: small(num(j, "game_no")).unwrap_or(1),
        best_of: small(num(j, "best_of")).unwrap_or(3),
        score: pair("score"),
        phase,
        front_game: j.get("front").and_then(Json::str) == Some("game"),
        step,
        first_mover_me: j.get("first_mover").and_then(Json::str).map(|s| s == "me"),
        missed: pair("missed"),
        stages,
        chars: [char_of(chars.and_then(|c| c.get("me"))), char_of(chars.and_then(|c| c.get("opponent")))],
        chosen_stage: num(j, "chosen_stage").filter(|n| (0.0..=255.0).contains(n)).map(|n| n as u16),
        last_auto: j.get("last_auto").filter(|a| **a != Json::Null).and_then(|a| Some((StepKind::parse(a.get("kind")?.str()?), a.get("who").and_then(Json::str) == Some("me")))),
        by_organiser: j.get("by_organiser") == Some(&Json::Bool(true)),
        keep,
        paused: j.get("paused").filter(|p| **p != Json::Null).map(|p| p.get("by").and_then(Json::str) == Some("organiser")),
        rejoin: j.get("rejoin").filter(|r| **r != Json::Null).and_then(|r| Some((num(r, "until")? as i64, r.get("side").and_then(Json::str) == Some("me")))),
        web_url: j.get("web_url").and_then(Json::str).map(|s| crate::api::clean(s, 80)).unwrap_or_default(),
    })
}

impl ProcState {
    /// The current step is one this build can show (not a site draw, not a kind it does not know).
    pub fn step_drawable(&self) -> bool {
        self.step.is_none_or(|s| s.kind != StepKind::Unknown)
    }
    /// This player has a move to make now: `(kind, left)`.
    pub fn my_turn(&self) -> Option<(StepKind, u8)> {
        let s = self.step?;
        if self.phase != Phase::Procedure {
            return None;
        }
        match s.who {
            Who::Me => Some((s.kind, s.left)),
            // a blind declaration both make: mine until I have made it
            Who::Both if s.kind == StepKind::Character && self.chars[0] == Char::None => Some((s.kind, s.left)),
            _ => None,
        }
    }
    /// A stage step is on (whoever's turn): both players are on the stage select.
    pub fn stage_step(&self) -> bool {
        self.phase == Phase::Procedure && self.step.is_some_and(|s| s.kind.on_stages())
    }
    /// The stages a strike / ban / pick of this player may take now (`open` cells).
    pub fn open(&self, id: u16) -> bool {
        self.stages.iter().any(|s| s.id == id && s.cell == Cell::Open)
    }
    /// The declared fighter (game 1's blind one, a later game's) this player locks in with.
    pub fn my_char(&self) -> Option<u8> {
        match self.chars[0] {
            Char::Id(c) => Some(c),
            _ => None,
        }
    }
}

/// The body of a move (`POST .../procedure/moves`).
pub fn move_body(rev: u32, game_no: u8, kind: &str, value: i32) -> String {
    format!("{{\"rev\":{rev},\"game_no\":{game_no},\"kind\":{},\"value\":{value}}}", crate::json::quote(kind))
}

/// How the procedure thread waits before its next request (pure, tested): a long poll while steps are being played or
/// the set waits for a player; a short check at `ready` / `playing` (nothing changes until the game is played, and a
/// long poll then would still be open when the fight starts); a back-off after a failed one (1 s, 2 s, 5 s).
pub fn next_wait(phase: Option<Phase>, failures: u32) -> (std::time::Duration, u32) {
    use std::time::Duration;
    if failures > 0 {
        return (Duration::from_secs([1, 2, 5][(failures as usize - 1).min(2)]), 0);
    }
    match phase {
        None | Some(Phase::Procedure) | Some(Phase::RejoinWait) => (Duration::from_millis(50), LONG_POLL_S),
        Some(Phase::Ready) | Some(Phase::Playing) | Some(Phase::Review) => (Duration::from_secs(3), 0),
        Some(Phase::Done) => (Duration::from_secs(10), 0),
    }
}

/// A newer state replaces the one held (pure, tested): another set, or a revision not older; a refusal's (409) state
/// replaces it the same way.
pub fn newer(held: Option<&ProcState>, new: &ProcState) -> bool {
    held.is_none_or(|h| h.set_id != new.set_id || new.rev >= h.rev)
}

/// docs/set-procedure.md's sample, as the opponent sees a game 2 pick (the tests', here and in the game's).
pub const SAMPLE_STATE: &str = r#"{
  "set_id": 812, "rev": 9, "game_no": 2, "best_of": 3, "score": [1, 0],
  "phase": "procedure", "front": "web",
  "step": {"kind": "pick", "who": "me", "left": 1, "deadline": 1765120000, "timer_s": 20},
  "first_mover": null, "missed": {"me": 0, "opponent": 0},
  "stages": [
    {"id": 2, "state": "banned", "by": "opponent"}, {"id": 3, "state": "open"},
    {"id": 8, "state": "won_here", "by": "opponent"}, {"id": 28, "state": "open"},
    {"id": 31, "state": "open"}, {"id": 32, "state": "open"}],
  "characters": {"me": null, "opponent": null},
  "chosen_stage": null, "last_auto": null, "by_organiser": false, "clause_dropped": false,
  "offers": [], "keep": null, "paused": null, "rejoin": null,
  "procedure": {"preset": "melee-standard", "version": 1},
  "agreements": {"stage": true, "waive_clause": true},
  "web_url": "https://example.org/ladder/sets/812"
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = super::SAMPLE_STATE;

    fn p(s: &str) -> ProcState {
        parse(&Json::parse(s).expect("json")).expect("a state")
    }

    #[test]
    fn the_docs_sample() {
        let s = p(DOC);
        assert_eq!((s.set_id, s.rev, s.game_no, s.best_of, s.score), (812, 9, 2, 3, [1, 0]));
        assert_eq!(s.phase, Phase::Procedure);
        assert!(!s.front_game);
        assert_eq!(s.step, Some(Step { kind: StepKind::Pick, who: Who::Me, left: 1, deadline: 1765120000, timer_s: 20 }));
        assert_eq!(s.my_turn(), Some((StepKind::Pick, 1)));
        assert!(s.stage_step());
        assert_eq!(s.stages.len(), 6);
        assert_eq!(s.stages[0], Stage { id: 2, cell: Cell::Banned, by: Some(By::Opponent) });
        assert_eq!(s.stages[2].cell, Cell::WonHere);
        assert!(s.open(3) && !s.open(2) && !s.open(8) && !s.open(99));
        assert_eq!(s.chars, [Char::None, Char::None]);
        assert_eq!((s.first_mover_me, s.chosen_stage, s.last_auto, s.keep, s.paused, s.rejoin), (None, None, None, None, None, None));
        assert_eq!(s.web_url, "https://example.org/ladder/sets/812");
    }

    /// Game 1's blind pick: the opponent's reads "hidden" until both are in; mine is my turn until I declared.
    #[test]
    fn hidden_opponent_pick() {
        let s = p(r#"{"set_id":5,"rev":2,"game_no":1,"phase":"procedure","front":"game",
            "step":{"kind":"character","who":"me","left":1,"deadline":10,"timer_s":60},
            "first_mover":"opponent","characters":{"me":null,"opponent":"hidden"},"stages":[]}"#);
        assert!(s.front_game);
        assert_eq!(s.chars, [Char::None, Char::Hidden]);
        assert_eq!(s.my_turn(), Some((StepKind::Character, 1)));
        assert_eq!(s.first_mover_me, Some(false));
        let both = p(r#"{"set_id":5,"rev":1,"phase":"procedure","step":{"kind":"character","who":"both","left":1},"characters":{"me":20,"opponent":null}}"#);
        assert_eq!(both.my_turn(), None, "declared already: not mine");
        assert_eq!(both.my_char(), Some(20));
        let to = p(r#"{"set_id":5,"rev":1,"phase":"ready","characters":{"me":"timed_out","opponent":2}}"#);
        assert_eq!(to.chars, [Char::TimedOut, Char::Id(2)]);
        assert_eq!(to.my_char(), None);
    }

    #[test]
    fn rejoin_wait_and_ready() {
        let s = p(r#"{"set_id":5,"rev":7,"phase":"rejoin_wait","paused":{"by":"rejoin","since":4},"rejoin":{"until":1120,"side":"me"},
            "missed":{"me":2,"opponent":0},"last_auto":{"kind":"strike","who":"me"},"step":{"kind":"strike","who":"me","left":1}}"#);
        assert_eq!(s.phase, Phase::RejoinWait);
        assert_eq!((s.rejoin, s.paused, s.missed), (Some((1120, true)), Some(false), [2, 0]));
        assert_eq!(s.last_auto, Some((StepKind::Strike, true)));
        assert_eq!(s.my_turn(), None, "no move while the set waits");
        let r = p(r#"{"set_id":5,"rev":8,"phase":"ready","chosen_stage":31,"step":null,"keep":{"game":1,"me":false,"opponent":true}}"#);
        assert_eq!((r.phase, r.chosen_stage, r.step, r.keep), (Phase::Ready, Some(31), None, Some((1, false, true))));
    }

    /// A step kind this build does not know is the set page's (the protocol's additive kinds).
    #[test]
    fn unknown_step_is_a_handoff() {
        let s = p(r#"{"set_id":5,"rev":3,"phase":"procedure","front":"game","step":{"kind":"color_ban","who":"me","left":1}}"#);
        assert_eq!(s.step.map(|x| x.kind), Some(StepKind::Unknown));
        assert!(!s.step_drawable());
        assert!(!s.stage_step());
        assert!(parse(&Json::parse(r#"{"rev":1,"phase":"ready"}"#).unwrap()).is_none(), "no set id: not a state");
    }

    /// G3: the cell is a pure function of the state: a tile per online stage, in the same order every time.
    #[test]
    fn waits_and_order() {
        use std::time::Duration;
        assert_eq!(next_wait(Some(Phase::Procedure), 0).1, LONG_POLL_S);
        assert_eq!(next_wait(Some(Phase::RejoinWait), 0).1, LONG_POLL_S);
        assert_eq!(next_wait(Some(Phase::Ready), 0), (Duration::from_secs(3), 0), "no long poll into a fight");
        assert_eq!(next_wait(Some(Phase::Playing), 0).1, 0);
        assert_eq!(next_wait(None, 1).0, Duration::from_secs(1));
        assert_eq!(next_wait(None, 2).0, Duration::from_secs(2));
        assert_eq!(next_wait(None, 9).0, Duration::from_secs(5));
        let a = p(r#"{"set_id":5,"rev":3,"phase":"procedure"}"#);
        let b = p(r#"{"set_id":5,"rev":2,"phase":"procedure"}"#);
        let c = p(r#"{"set_id":6,"rev":1,"phase":"procedure"}"#);
        assert!(newer(None, &a) && newer(Some(&b), &a) && !newer(Some(&a), &b) && newer(Some(&a), &c) && newer(Some(&a), &a));
        assert_eq!(move_body(3, 1, "strike", 31), r#"{"rev":3,"game_no":1,"kind":"strike","value":31}"#);
    }
}
