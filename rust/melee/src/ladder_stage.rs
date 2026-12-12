//! A ladder set's stage rule as the game reads it (the site's docs/ladder.md "The ladder's stage rule",
//! `random_then_loser_picks`, site branch ladder-loser-pick 877ce72): game 1 on a random legal stage the site draws;
//! every later game the previous game's loser picks, never the stage of their own most recent win in the set (Dave's
//! stupid rule); the site picks at random when the pick's clock runs out.
//!
//! Engine-free on purpose (only the JSON reader): the parsing, the pick's request body, the refusals and the pure
//! decisions over them, so this file can move to the `melee_ladder` crate with the rest of the ladder client. The game's
//! side (the pick screen's cell, the lock-in's stage) is `ladder_pick.rs`.
//!
//! The site is the only authority: this never decides a stage. It reads the queue status' flat fields (`stage_rule`,
//! `stage_rev`, `stage_game`, `chosen_stage`, `picker`, `pick_deadline`, `excluded_stages`), absent when the rule is off
//! (then nothing here is used and the set plays as before), and sends the player's pick.
use melee_net::slippi_mm::Json;

/// The rule the site names (`stage_rule`). Another name is still read (its `chosen_stage` is the set's stage), but logged.
pub const RULE: &str = "random_then_loser_picks";

/// Who picks now (`picker`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
    Me,
    Opponent,
}

/// The stage rule of a matched ladder set, from the polling player's side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageRule {
    /// `stage_rule` (cut to 32 bytes).
    pub rule: String,
    /// `stage_rev`: the set's procedure revision; a pick is sent on it.
    pub rev: u32,
    /// `stage_game`: the game the stage is for (1-based).
    pub game: u8,
    /// `chosen_stage`: the stage this game is played on; None while the loser picks.
    pub chosen: Option<u16>,
    /// `picker`: None for game 1 and once the stage is chosen.
    pub picker: Option<Picker>,
    /// `pick_deadline` (unix seconds): when the site picks at random; None without a pick.
    pub deadline: Option<i64>,
    /// `excluded_stages`: what the picker may not pick (their last win in the set); empty without a pick.
    pub excluded: Vec<u16>,
}

fn stage_id(j: &Json) -> Option<u16> {
    j.num().filter(|n| (0.0..=255.0).contains(n) && n.fract() == 0.0).map(|n| n as u16)
}

/// The flat stage fields of a `matched` queue status (pure, tested). None when `stage_rule` is absent (or null): the
/// rule is off for this set and it plays as before.
pub fn parse(j: &Json) -> Option<StageRule> {
    let rule = j.get("stage_rule").and_then(Json::str)?;
    let num = |k: &str| j.get(k).and_then(Json::num);
    let picker = match j.get("picker").and_then(Json::str) {
        Some("me") => Some(Picker::Me),
        Some("opponent") => Some(Picker::Opponent),
        _ => None,
    };
    let excluded = match j.get("excluded_stages") {
        Some(Json::Arr(a)) => a.iter().take(32).filter_map(stage_id).collect(),
        _ => Vec::new(),
    };
    Some(StageRule {
        rule: rule.chars().take(32).collect(),
        rev: num("stage_rev").filter(|n| *n >= 0.0 && *n <= f64::from(u32::MAX)).map_or(0, |n| n as u32),
        game: num("stage_game").filter(|n| (1.0..=255.0).contains(n)).map_or(1, |n| n as u8),
        chosen: j.get("chosen_stage").and_then(stage_id),
        picker,
        deadline: num("pick_deadline").map(|d| d as i64),
        excluded,
    })
}

impl StageRule {
    /// The pick is open: someone picks and the stage is not chosen yet.
    pub fn picking(&self) -> bool {
        self.chosen.is_none() && self.picker.is_some()
    }
    /// It is this player's pick.
    pub fn my_pick(&self) -> bool {
        self.chosen.is_none() && self.picker == Some(Picker::Me)
    }
    /// Seconds left on the pick's clock at `now` (None: no clock).
    pub fn secs_left(&self, now: i64) -> Option<i64> {
        self.deadline.filter(|_| self.picking()).map(|d| (d - now).clamp(0, 5999))
    }
}

/// This state is about the game to be played next (pure, tested): not the last game's, which the site has not counted
/// yet. `site_counted` the games the site has counted (the set's score, `[me, opponent]` summed); `uncounted` a game
/// ended here that the site has not answered about (`ladder_client::projected`). Until then its `chosen_stage` is the
/// game just played, never the next one's.
pub fn fresh(r: &StageRule, site_counted: i64, uncounted: bool) -> bool {
    !uncounted && i64::from(r.game) > site_counted
}

/// The body of the pick (`POST /ladder/api/sets/{id}/procedure/moves`).
pub fn pick_body(rev: u32, game: u8, stage: u16) -> String {
    format!("{{\"rev\":{rev},\"game_no\":{game},\"kind\":\"pick\",\"value\":{stage}}}")
}

/// Why the site refused a pick (its 409 `code`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `dsr`: the picker's own last win (Dave's stupid rule).
    Dsr,
    /// `not_your_turn`: the winner's pick, or no pick on.
    NotYourTurn,
    /// `not_in_pool`: not one of the ladder's legal stages.
    NotInPool,
    /// `stale`: the pick was made on an older revision (another move, the site's random pick, a new game).
    Stale,
    /// Anything else (`done`, `wrong_kind`, `stage_clause`, a code this build does not know).
    Other,
}

/// A 409's `code` (pure, tested).
pub fn refusal(code: Option<&str>) -> Refusal {
    match code {
        Some("dsr") | Some("stage_clause") => Refusal::Dsr,
        Some("not_your_turn") => Refusal::NotYourTurn,
        Some("not_in_pool") => Refusal::NotInPool,
        Some("stale") => Refusal::Stale,
        _ => Refusal::Other,
    }
}

/// How a pick went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// 200: the site took it (the answer's state).
    Accepted,
    /// 409 with the site's code.
    Refused(Refusal),
    /// No answer, or one this build does not read (offline, 5xx, 404).
    Failed,
}

/// The ladder thread's answer to a pick, for the game thread (`seq` moves on with each).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickAnswer {
    pub set: i64,
    pub game: u8,
    pub stage: u16,
    pub outcome: Outcome,
    pub seq: u32,
}

/// What a move's answer (`ProcedureState`, a 200's body or a 409's `state`) says about the stage, folded into the rule
/// held (pure, tested): a newer revision of the same game replaces the rev, the chosen stage and the pick's state; an
/// older one or another game changes nothing (the queue's next poll brings it).
pub fn fold_answer(r: &mut StageRule, state: &Json) -> bool {
    let num = |k: &str| state.get(k).and_then(Json::num);
    let (Some(rev), Some(game)) = (num("rev"), num("game_no")) else { return false };
    if !(0.0..=f64::from(u32::MAX)).contains(&rev) || game as u8 != r.game || (rev as u32) < r.rev {
        return false;
    }
    r.rev = rev as u32;
    r.chosen = state.get("chosen_stage").and_then(stage_id);
    if r.chosen.is_some() {
        r.picker = None;
        r.deadline = None;
        r.excluded.clear();
    } else if let Some(Json::Arr(a)) = state.get("excluded_stages") {
        r.excluded = a.iter().take(32).filter_map(stage_id).collect();
    }
    true
}

/// One stage's look on the pick screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The picker may take it.
    Open,
    /// The picker's last win (Dave's stupid rule): struck out.
    Excluded,
    /// Not a legal stage of the ladder.
    Out,
    /// The stage chosen for the game.
    Chosen,
}

/// Each of `stages` (the online stages, in their order) as the pick screen shows it (pure, tested): `legal` the
/// ladder's legal stages (the ruleset); an excluded stage is struck out only while a pick is on.
pub fn looks(r: &StageRule, legal: &[u16], stages: &[u16]) -> Vec<(u16, Look)> {
    stages
        .iter()
        .map(|&id| {
            let look = if r.chosen == Some(id) {
                Look::Chosen
            } else if !legal.is_empty() && !legal.contains(&id) {
                Look::Out
            } else if r.picking() && r.excluded.contains(&id) {
                Look::Excluded
            } else {
                Look::Open
            };
            (id, look)
        })
        .collect()
}

/// A short line for the log (no names, no codes of players).
pub fn describe(r: &StageRule, now: i64) -> String {
    let who = match r.picker {
        Some(Picker::Me) => "me",
        Some(Picker::Opponent) => "the opponent",
        None => "nobody",
    };
    format!(
        "rule {} rev {} game {}: chosen {}, picker {who}, {} left, excluded {:?}",
        r.rule,
        r.rev,
        r.game,
        r.chosen.map_or("none".to_string(), |s| s.to_string()),
        r.secs_left(now).map_or("no clock".to_string(), |s| format!("{s} s")),
        r.excluded
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(s: &str) -> Json {
        Json::parse(s).expect("json")
    }

    /// The site's `matched` with the rule, as 877ce72's queue.rs flattens `LadderStage` into it: the loser picks game 3
    /// with their game 1 win (FD) excluded (the flow demo's `/demo/pick`).
    const PICKING: &str = r#"{"state":"matched","set_id":7,"opponent":"Zest","opponent_code":"ZEST#2","best_of":5,"wins":[1,1],
        "ruleset":{"best_of":5,"stocks":4,"timer_secs":480,"legal_stages":[2,3,8,28,31,32]},"event":null,"rejoin":null,
        "opponent_main":null,"stage_rule":"random_then_loser_picks","stage_rev":6,"stage_game":3,"chosen_stage":null,
        "picker":"me","pick_deadline":1765120030,"excluded_stages":[32]}"#;

    #[test]
    fn parses_the_pick() {
        let r = parse(&j(PICKING)).expect("the rule is on");
        assert_eq!(r, StageRule { rule: RULE.into(), rev: 6, game: 3, chosen: None, picker: Some(Picker::Me), deadline: Some(1765120030), excluded: vec![32] });
        assert!(r.picking() && r.my_pick());
        assert_eq!(r.secs_left(1765120000), Some(30));
        assert_eq!(r.secs_left(1765120100), Some(0), "never negative");
    }

    #[test]
    fn parses_game_one_and_the_opponents_pick() {
        let g1 = parse(&j(r#"{"stage_rule":"random_then_loser_picks","stage_rev":2,"stage_game":1,"chosen_stage":31,"picker":null,"pick_deadline":null,"excluded_stages":[]}"#)).unwrap();
        assert_eq!((g1.chosen, g1.picker, g1.deadline, g1.excluded.len()), (Some(31), None, None, 0));
        assert!(!g1.picking() && g1.secs_left(0).is_none());
        let opp = parse(&j(r#"{"stage_rule":"random_then_loser_picks","stage_rev":9,"stage_game":2,"chosen_stage":null,"picker":"opponent","pick_deadline":50,"excluded_stages":[8]}"#)).unwrap();
        assert!(opp.picking() && !opp.my_pick());
        assert_eq!(opp.secs_left(40), Some(10));
    }

    /// The rule off (no `procedure_secret` on the site, a bracket set, an older site): none of the fields, nothing read.
    #[test]
    fn absent_is_off() {
        assert_eq!(parse(&j(r#"{"state":"matched","set_id":7,"wins":[0,0],"ruleset":{"legal_stages":[31]}}"#)), None);
        assert_eq!(parse(&j(r#"{"state":"matched","stage_rule":null,"chosen_stage":31}"#)), None, "a null rule is off");
        // junk in the fields: the rule is on, the junk is dropped
        let r = parse(&j(r#"{"stage_rule":"x","stage_rev":-4,"stage_game":0,"chosen_stage":999,"picker":"both","excluded_stages":[3,"8",-1,2.5,28]}"#)).unwrap();
        assert_eq!((r.rule.as_str(), r.rev, r.game, r.chosen, r.picker, r.excluded), ("x", 0, 1, None, None, vec![3, 28]));
    }

    #[test]
    fn body_and_refusals() {
        assert_eq!(pick_body(6, 3, 8), r#"{"rev":6,"game_no":3,"kind":"pick","value":8}"#);
        assert_eq!(refusal(Some("dsr")), Refusal::Dsr);
        assert_eq!(refusal(Some("stage_clause")), Refusal::Dsr, "the bracket's name for the same refusal");
        assert_eq!(refusal(Some("not_your_turn")), Refusal::NotYourTurn);
        assert_eq!(refusal(Some("not_in_pool")), Refusal::NotInPool);
        assert_eq!(refusal(Some("stale")), Refusal::Stale);
        assert_eq!(refusal(Some("done")), Refusal::Other);
        assert_eq!(refusal(None), Refusal::Other);
    }

    /// Dave's rule on the pick screen: the picker's last win struck out while the pick is on, the illegal stages out,
    /// the chosen one marked; with no pick nothing is struck.
    #[test]
    fn looks_strike_the_last_win() {
        let r = parse(&j(PICKING)).unwrap();
        let online = [2, 3, 8, 28, 31, 32];
        let l = looks(&r, &[3, 8, 28, 31, 32], &online);
        assert_eq!(l, vec![(2, Look::Out), (3, Look::Open), (8, Look::Open), (28, Look::Open), (31, Look::Open), (32, Look::Excluded)]);
        let chosen = StageRule { chosen: Some(8), picker: None, ..r.clone() };
        let l = looks(&chosen, &[], &online);
        assert_eq!(l.iter().filter(|x| x.1 == Look::Excluded).count(), 0, "chosen: nothing struck");
        assert_eq!(l[2], (8, Look::Chosen));
        assert!(l.iter().all(|x| x.1 != Look::Out), "no ruleset: nothing out");
    }

    /// The last game's state is never the next game's: the game the site has not counted, and the window where the
    /// upload's count came before the queue's next status.
    #[test]
    fn freshness() {
        let mut r = parse(&j(PICKING)).unwrap();
        r.game = 2;
        assert!(fresh(&r, 1, false), "game 2 after one counted game");
        assert!(!fresh(&r, 1, true), "a game ended here, not answered: the state is the last game's");
        assert!(!fresh(&r, 2, false), "the site counted game 2 but the status still says game 2");
        assert!(fresh(&StageRule { game: 1, ..r.clone() }, 0, false));
    }

    /// The site's own answers (its flow_demo at 877ce72 with DEMO_STAGE_RULE=1, captured by
    /// ~/melee_out/loserpick/flowdemo_contract.sh): the picker's and the opponent's status, the four refusals, the pick
    /// taken, both statuses after it, and a pick left to run out.
    #[test]
    fn the_sites_answers_at_877ce72() {
        let fx = include_str!("../tests/fixtures/ladder_stage_rule_877ce72.jsonl");
        let get = |name: &str| {
            let line = fx.lines().find(|l| l.split('\t').next() == Some(name)).unwrap_or_else(|| panic!("{name} in the fixture"));
            j(line.split_once('\t').unwrap().1)
        };
        let status = |name: &str| match crate::ladder_client::parse_queue(&get(name)) {
            Some(crate::ladder_client::Queue::Matched(m)) => m,
            q => panic!("{name}: not matched: {q:?}"),
        };
        let me = status("pick-me");
        assert!(me.procedure.is_none(), "a ladder set carries no `procedure`");
        let r = me.stage.clone().expect("the rule's fields");
        assert_eq!((r.rule.as_str(), r.game, r.chosen, r.picker, r.excluded.clone()), (RULE, 3, None, Some(Picker::Me), vec![32]));
        assert!(r.deadline.is_some() && r.my_pick());
        let opp = status("pick-opp").stage.expect("the opponent's side");
        assert_eq!((opp.picker, opp.rev, opp.excluded.clone()), (Some(Picker::Opponent), r.rev, vec![32]), "the picker's exclusion, from either side");
        // the refusals: each code, and its state folds in without changing the pick
        for (name, want) in [("409-dsr", Refusal::Dsr), ("409-stale", Refusal::Stale), ("409-turn", Refusal::NotYourTurn), ("409-pool", Refusal::NotInPool)] {
            let a = get(name);
            assert_eq!(refusal(a.get("code").and_then(Json::str)), want, "{name}");
            let mut held = r.clone();
            assert!(fold_answer(&mut held, a.get("state").expect("the 409's state")), "{name}");
            assert!(held.my_pick() && held.excluded == vec![32], "{name}: still my pick");
        }
        // the pick taken: the answer's state chooses the stage; both statuses then say so
        let mut held = r.clone();
        assert!(fold_answer(&mut held, &get("200-pick")));
        assert_eq!((held.chosen, held.picker, held.rev), (Some(8), None, r.rev + 1));
        for name in ["after-me", "after-opp"] {
            let a = status(name).stage.unwrap();
            assert_eq!((a.chosen, a.picker, a.deadline, a.excluded.len(), a.rev), (Some(8), None, None, 0, held.rev), "{name}");
        }
        // the clock ran out: the site picked at random, never the excluded stage
        let before = status("timeout-before").stage.unwrap();
        let after = status("timeout-after").stage.unwrap();
        assert!(before.my_pick() && before.excluded == vec![32]);
        assert!(after.chosen.is_some_and(|s| s != 32) && after.picker.is_none() && after.game == before.game);
        // the procedure state answers for a ladder set too
        let p = crate::ladder_proc::parse(&get("proc-me")).expect("a procedure state");
        assert_eq!(p.stages.iter().find(|s| s.id == 32).map(|s| s.cell), Some(crate::ladder_proc::Cell::WonHere));
    }

    #[test]
    fn answers_fold_in() {
        let mut r = parse(&j(PICKING)).unwrap();
        // a 409 dsr's state: same revision, still picking
        assert!(fold_answer(&mut r, &j(r#"{"set_id":7,"rev":6,"game_no":3,"chosen_stage":null,"excluded_stages":[32]}"#)));
        assert!(r.my_pick());
        // older, or another game: nothing
        assert!(!fold_answer(&mut r, &j(r#"{"rev":5,"game_no":3,"chosen_stage":8}"#)));
        assert!(!fold_answer(&mut r, &j(r#"{"rev":9,"game_no":4,"chosen_stage":8}"#)));
        assert!(!fold_answer(&mut r, &j(r#"{"code":"dsr"}"#)));
        assert_eq!(r.chosen, None);
        // the 200: chosen
        assert!(fold_answer(&mut r, &j(r#"{"rev":7,"game_no":3,"chosen_stage":8,"excluded_stages":[]}"#)));
        assert_eq!((r.rev, r.chosen, r.picker, r.deadline), (7, Some(8), None, None));
        assert!(!r.picking());
    }
}
