//! A ladder set's stage rule on the game's side (the site's `random_then_loser_picks`; the protocol is
//! ladder_stage.rs). Once per menu tick, after `ladder_ranked::proc_tick`, on the game thread, never in a fight:
//!
//! - **The lock-in's stage.** Direct's chooser (the loser of the last game; game 1 the first port) locks in with the
//!   site's `chosen_stage` instead of a random legal one (`slippi_css::set_ladder_set_stage`). Until the next game's
//!   stage is known (the loser is picking, or the site has not counted the game just played, whose `chosen_stage` the
//!   status still carries) the lock-in is held on both sides (`Online.hold_lock`) and nothing locks in.
//! - **The pick screen.** While the loser picks, the select's procedure cell (`slippi_proc::PROC`) carries the pick as a
//!   guided pick step: both players go to the stage select, where the strike board (setflow/board.rs, Melee's stage
//!   art) shows the ladder's stages, the picker's last win struck out (Dave's stupid rule) and the pick's clock. The
//!   picker's confirmed tile goes to the site (`Cmd::StagePick`); a refusal (409 `dsr`, `not_your_turn`,
//!   `not_in_pool`, `stale`) or no answer shows its reason on the board, the tile shakes, and the player picks again.
//!   The other player watches the same board ("picking now") until the stage is chosen. When the site picks at random
//!   (time's up) the picker's board says so.
//!
//! With the rule off (no `stage_rule` in the status) this writes nothing: the set plays as before.
use crate::ladder_client::{self as lc, Cmd, Queue};
use crate::ladder_stage::{self as ls, Look, Outcome, Refusal, StageRule};
use melee_modes::tu::slippi_css::{self as sc, SetStage, ONLINE_STAGES};
use melee_modes::tu::slippi_proc as sp;

/// A pick's answer is awaited this long before the board lets the player pick again (20 s: past the API's 15 s read
/// timeout, so a slow answer is never called lost while its request is still out).
pub const SENT_FRAMES: u32 = 1200;
/// A game ended here whose count the site never gives (its exclusion answered to the other side only, an upload kept
/// offline): the status is taken as the next game's after this long (30 s), so the replay can lock in (review).
pub const UNCOUNTED_FRAMES: u32 = 1800;

/// The rule's state on the game's side (`ladder_ranked::St`, the menu thread's).
#[derive(Default)]
pub struct PickSt {
    /// The select's procedure cell is this module's (the pick, or its chosen moment on the stage select).
    owns: bool,
    /// The pick sent and not yet answered: set, game, stage, frames since.
    sent: Option<(i64, u8, u16, u32)>,
    /// The last pick answer handled (`View.stage_pick.seq`).
    answer_seen: u32,
    /// The board's note (`slippi_proc::N_*`) and its frames left.
    note: (u8, u16),
    /// My pick the site took: set and game (a chosen stage without it, on my pick, was the site's random one).
    accepted: Option<(i64, u8)>,
    /// The last pick I sent (set, game, stage): a chosen stage equal to it is mine even when its answer was lost.
    tried: Option<(i64, u8, u16)>,
    /// A game ended here the site has not counted: the frames since.
    uncounted: Option<u32>,
    /// The rule last seen and the lock-in's stage last set (for the log and the time's-up note).
    last: Option<(i64, StageRule)>,
    stage: Option<SetStage>,
}

fn log(m: &str) {
    eprintln!("ladder: stage rule: {m}");
}

/// The lock-in's stage from the rule (pure, tested): the site's chosen stage once the status is about the next game
/// (`fresh`) and the stage is one the online select can play; otherwise wait.
pub fn set_stage(r: &StageRule, fresh: bool) -> SetStage {
    match r.chosen {
        Some(s) if fresh && ONLINE_STAGES.contains(&s) => SetStage::Chosen(s),
        _ => SetStage::Waiting,
    }
}

/// The note for a refused or unanswered pick (pure, tested).
pub fn note_of(o: Outcome) -> Option<u8> {
    match o {
        Outcome::Accepted => None,
        Outcome::Refused(Refusal::Dsr) => Some(sp::N_PICK_DSR),
        Outcome::Refused(Refusal::NotYourTurn) => Some(sp::N_PICK_TURN),
        Outcome::Refused(Refusal::NotInPool) => Some(sp::N_PICK_POOL),
        Outcome::Refused(Refusal::Stale) => Some(sp::N_PICK_STALE),
        Outcome::Refused(Refusal::Other) | Outcome::Failed => Some(sp::N_PICK_FAILED),
    }
}

/// The select's cell for the rule (pure, tested): a guided pick step while someone picks (`step` PS_PICK), the chosen
/// stage's moment otherwise (`step` PS_NONE). `legal` the ladder's legal stages, `wins` the site's score `[me, opp]`.
pub fn cell(r: &StageRule, set: i64, name: &str, best_of: u8, wins: [i64; 2], legal: &[u16], now: i64) -> sp::Proc {
    let mut p = sp::Proc { front: sp::PF_GUIDED, phase: sp::PH_PROCEDURE, name: name.into(), set, rev: r.rev, my_color: sp::NO_COLOR, rejoin_secs: -1, ladder_pick: true, ..Default::default() };
    p.game_no = r.game;
    p.best_of = best_of;
    p.score = [wins[0].clamp(0, 99) as u8, wins[1].clamp(0, 99) as u8];
    p.step = if r.picking() { sp::PS_PICK } else { sp::PS_NONE };
    p.mine = r.my_pick();
    p.left = u8::from(r.picking());
    p.secs = r.secs_left(now).map_or(-1, |s| s as i16);
    let mine = r.picker == Some(ls::Picker::Me);
    for (i, (id, look)) in ls::looks(r, legal, &ONLINE_STAGES).into_iter().enumerate() {
        p.stages[i] = sp::StageTile {
            id,
            look: match look {
                Look::Open => sp::TL_OPEN,
                Look::Excluded => sp::TL_WON,
                Look::Out => sp::TL_OUT,
                Look::Chosen => sp::TL_CHOSEN,
            },
            // the last win is the picker's own
            by_me: look == Look::Excluded && mine,
            by_org: false,
        };
    }
    p.chosen = r.chosen;
    p
}

/// One menu tick. `on_set` the set's Direct select (or its stage select) is up; `sss` its stage select is.
pub fn tick(ps: &mut PickSt, v: &lc::View, now: i64, on_set: bool, sss: bool) {
    let set = lc::set_id();
    let m = match &v.queue {
        Queue::Matched(m) if m.set_id == set && set != 0 => Some(m),
        _ => None,
    };
    let Some((m, r)) = m.and_then(|m| Some((m, m.stage.as_ref()?))) else {
        if ps.owns {
            sp::PROC.with(|p| *p = sp::Proc::default());
        }
        if ps.stage.is_some_and(|s| s != SetStage::Off) || sc::ladder_set_stage() != SetStage::Off {
            sc::set_ladder_set_stage(SetStage::Off);
        }
        let seen = v.stage_pick.map_or(0, |a| a.seq);
        *ps = PickSt { answer_seen: seen, ..PickSt::default() };
        return;
    };
    // the site's answer to my pick (first: a pick taken is never read as the site's random one below)
    if let Some(a) = v.stage_pick.filter(|a| a.seq != ps.answer_seen) {
        ps.answer_seen = a.seq;
        if a.set == set {
            ps.sent = None;
            match note_of(a.outcome) {
                None => ps.accepted = Some((set, a.game)),
                // refused, but the pick is over (the site's random pick won the race): time's up, no pick again
                Some(_) if !r.my_pick() && r.game == a.game && r.chosen.is_some_and(|c| c != a.stage) => {
                    log(&format!("set {set} game {}: pick {} came after the site's random pick {:?}", a.game, a.stage, r.chosen));
                    ps.note = (sp::N_AUTO_PICK, sp::NOTE_FRAMES);
                }
                Some(_) if !r.my_pick() => {}
                Some(n) => {
                    log(&format!("set {set} game {}: pick {} not taken ({:?}): pick again", a.game, a.stage, a.outcome));
                    ps.note = (n, sp::NOTE_FRAMES);
                    // the board's tile goes back with a shake (the optimistic pick rolls back now, not when overdue)
                    melee_modes::tu::setflow_opt::OPT.with(|o| {
                        *o = melee_modes::tu::setflow_opt::Optimism { shake: melee_modes::tu::setflow_opt::SHAKE_FRAMES, shake_id: a.stage, ..Default::default() };
                    });
                }
            }
        }
    }
    if ps.last.as_ref().is_none_or(|(s, l)| *s != set || l != r) {
        log(&format!("set {set}: {}", ls::describe(r, now)));
        // my pick's clock ran out: the site picked at random (its chosen stage without my pick taken)
        if let Some((_, prev)) = ps.last.as_ref().filter(|(s, _)| *s == set) {
            let mine = ps.accepted == Some((set, r.game)) || r.chosen.is_some_and(|c| ps.tried == Some((set, r.game, c)));
            if prev.game == r.game && prev.my_pick() && r.chosen.is_some() && !mine && ps.sent.is_none() {
                log(&format!("set {set} game {}: time's up: the site picked {:?} at random", r.game, r.chosen));
                ps.note = (sp::N_AUTO_PICK, sp::NOTE_FRAMES);
            }
        }
        ps.last = Some((set, r.clone()));
    }
    // the lock-in's stage: the next game's, never the last game's still in the status
    let counted = lc::tally().map_or(m.wins[0] + m.wins[1], |t| t[0] + t[1]);
    // a game ended here and not counted holds the lock-in, but never past the cap (the site may never count it: its
    // exclusion heard by the other side only; the lock-in then waits for good otherwise)
    let uncounted = lc::projected().is_some();
    ps.uncounted = uncounted.then(|| ps.uncounted.map_or(0, |n| n.saturating_add(1)));
    let answered = ps.uncounted.is_some_and(|n| n >= UNCOUNTED_FRAMES);
    if ps.uncounted == Some(UNCOUNTED_FRAMES) {
        log(&format!("set {set} game {}: the site has not counted the last game for {} s: its status is taken as the next game's", r.game, UNCOUNTED_FRAMES / 60));
    }
    let fresh = ls::fresh(r, counted, uncounted && !answered);
    let stage = set_stage(r, fresh);
    if ps.stage != Some(stage) {
        match stage {
            SetStage::Chosen(s) => log(&format!("set {set} game {}: the lock-in's stage is {s}", r.game)),
            _ if r.chosen.is_some_and(|s| !ONLINE_STAGES.contains(&s)) => log(&format!("set {set}: chosen stage {:?} is not an online stage: nothing locks in", r.chosen)),
            _ if !fresh => log(&format!("set {set}: the status is still about the last game (game {}, {counted} counted): no lock-in until the next game's stage", r.game)),
            _ => log(&format!("set {set} game {}: no lock-in until the stage is picked", r.game)),
        }
        ps.stage = Some(stage);
    }
    sc::set_ladder_set_stage(stage);
    if stage == SetStage::Waiting {
        // (proc_tick wrote this tick's hold first: the site's word on a set the last game may have decided)
        sc::with(|o| o.hold_lock = true);
    }
    if let Some(s) = ps.sent.as_mut() {
        s.3 += 1;
        if s.3 >= SENT_FRAMES {
            log(&format!("set {set} game {}: pick {}: no answer: pick again", s.1, s.2));
            ps.sent = None;
            ps.note = (sp::N_PICK_FAILED, sp::NOTE_FRAMES);
        }
    }
    ps.note.1 = ps.note.1.saturating_sub(1);
    // the board's request (taken once): my pick to the site
    if ps.owns {
        let req = sp::PROC.with(|p| std::mem::take(&mut p.req));
        if let sp::ProcReq::Stage { id } = req {
            let open = ls::looks(r, &legal(m), &ONLINE_STAGES).contains(&(id, Look::Open));
            if fresh && r.my_pick() && ps.sent.is_none() && open {
                log(&format!("set {set} game {}: picks {id}", r.game));
                ps.sent = Some((set, r.game, id, 0));
                ps.tried = Some((set, r.game, id));
                lc::send(Cmd::StagePick { set, rev: r.rev, game: r.game, stage: id });
            } else {
                log(&format!("set {set} game {}: pick {id} dropped (mine {}, sent {}, open {open}, fresh {fresh})", r.game, r.my_pick(), ps.sent.is_some()));
            }
        }
    }
    // the cell: the pick while it is on; the chosen stage's moment while the strike board is still up; else none
    // (the chosen moment also on the way to the stage select: a stage select opened without the cell would be the
    // stock one; review)
    let leaving = sc::with(|o| o.to_sss);
    // (and on the way, where neither the select nor the stage select is up)
    let show = (on_set || leaving && ps.owns) && fresh && (r.picking() || ps.owns && r.chosen.is_some() && (sss || leaving));
    if show {
        let mut c = cell(r, set, m.opponent.as_str(), m.best_of, m.wins, &legal(m), now);
        c.pending = ps.sent.is_some();
        c.note = if ps.note.1 > 0 { ps.note.0 } else { sp::N_NONE };
        c.note_mine = true;
        c.note_frames = ps.note.1;
        crate::retail_flow::ladder_ranked::publish_pick_cue(&c, sss);
        sp::PROC.with(|p| *p = c);
        ps.owns = true;
    } else if ps.owns {
        sp::PROC.with(|p| *p = sp::Proc::default());
        ps.owns = false;
    }
}

fn legal(m: &lc::Matched) -> Vec<u16> {
    m.ruleset.as_ref().map(|r| r.legal_stages.clone()).unwrap_or_default()
}

/// The cell is this module's (`ladder_ranked::proc_tick` leaves it alone then).
pub fn owns(ps: &PickSt) -> bool {
    ps.owns
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ladder_stage::Picker;

    fn rule(chosen: Option<u16>, picker: Option<Picker>) -> StageRule {
        StageRule { rule: ls::RULE.into(), rev: 4, game: 2, chosen, picker, deadline: Some(130), excluded: vec![32] }
    }

    #[test]
    fn the_lock_ins_stage() {
        assert_eq!(set_stage(&rule(Some(31), None), true), SetStage::Chosen(31));
        assert_eq!(set_stage(&rule(Some(31), None), false), SetStage::Waiting, "the last game's stage is never the next one's");
        assert_eq!(set_stage(&rule(None, Some(Picker::Me)), true), SetStage::Waiting);
        assert_eq!(set_stage(&rule(Some(12), None), true), SetStage::Waiting, "not an online stage");
    }

    #[test]
    fn refusal_notes() {
        assert_eq!(note_of(Outcome::Accepted), None);
        assert_eq!(note_of(Outcome::Refused(Refusal::Dsr)), Some(sp::N_PICK_DSR));
        assert_eq!(note_of(Outcome::Refused(Refusal::NotYourTurn)), Some(sp::N_PICK_TURN));
        assert_eq!(note_of(Outcome::Refused(Refusal::NotInPool)), Some(sp::N_PICK_POOL));
        assert_eq!(note_of(Outcome::Refused(Refusal::Stale)), Some(sp::N_PICK_STALE));
        assert_eq!(note_of(Outcome::Failed), Some(sp::N_PICK_FAILED));
    }

    /// Dave's rule on the board: my last win struck (won-here, mine), the ladder's other stages open, the rest out; the
    /// pick's clock; the strike board's pick step (`sss_input` takes an open tile only).
    #[test]
    fn the_pick_cell() {
        let c = cell(&rule(None, Some(Picker::Me)), 41, "Zest", 3, [0, 1], &[3, 8, 28, 31, 32], 100);
        assert_eq!((c.front, c.phase, c.step, c.mine, c.left, c.secs, c.game_no, c.score, c.set, c.rev), (sp::PF_GUIDED, sp::PH_PROCEDURE, sp::PS_PICK, true, 1, 30, 2, [0, 1], 41, 4));
        let looks: Vec<(u16, u8, bool)> = c.stages.iter().map(|t| (t.id, t.look, t.by_me)).collect();
        assert_eq!(looks, vec![(2, sp::TL_OUT, false), (3, sp::TL_OPEN, false), (8, sp::TL_OPEN, false), (28, sp::TL_OPEN, false), (31, sp::TL_OPEN, false), (32, sp::TL_WON, true)]);
        assert_eq!(sp::sss_input(&c, Some(32)).0, None, "the last win cannot be picked");
        assert_eq!(sp::sss_input(&c, Some(2)).0, None, "nor a stage out of the ladder");
        assert_eq!(sp::sss_input(&c, Some(8)).0, Some(sp::ProcReq::Stage { id: 8 }));
        // the opponent's pick: the same board, nothing mine to take
        let o = cell(&rule(None, Some(Picker::Opponent)), 41, "Zest", 3, [1, 0], &[], 100);
        assert!(!o.mine && o.step == sp::PS_PICK && o.stages[5].look == sp::TL_WON && !o.stages[5].by_me);
        assert_eq!(sp::sss_input(&o, Some(8)).0, None);
        // chosen: no step, the stage marked, the strike screen leaves once its moment is over
        let ch = cell(&rule(Some(8), None), 41, "Zest", 3, [1, 0], &[], 100);
        assert_eq!((ch.step, ch.chosen, ch.secs, ch.stages[2].look), (sp::PS_NONE, Some(8), -1, sp::TL_CHOSEN));
        assert!(!sp::sss_leave(&ch, 0) && sp::sss_leave(&ch, sp::FLASH_FRAMES));
        // the select goes to the stage select for the pick (a fighter on the door, nothing locked, no hold)
        assert!(sp::ladder_pick_to_sss(&c, true, 2, false, false));
        assert!(sp::ladder_pick_to_sss(&o, true, 2, false, false), "the other player watches the pick on the board");
        assert!(!sp::ladder_pick_to_sss(&c, true, 2, false, true), "the score card first");
        assert!(!sp::ladder_pick_to_sss(&c, false, -1, false, false));
        assert!(!sp::ladder_pick_to_sss(&ch, true, 2, false, false));
        assert!(!sp::ladder_pick_to_sss(&sp::Proc::default(), true, 2, false, false), "no rule: never");
    }
}
