//! Set-flow screens: which screens a set's flow shows (task 1 of the set-flow screens plan). Pure logic.
//! Every player-facing word comes from [`super::setflow_strings`].

#![allow(dead_code)]

use super::slippi_css::*;
use super::slippi_online as so;
use super::slippi_proc::*;
use super::setflow_view::{CardKind, SetScreen, INTRO_FRAMES};
pub use super::setflow_strings::{s, S};

/// Which flow the online select is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flow {
    /// Plain Direct, the queue select, or no set: the existing text panel.
    #[default]
    Off,
    /// A bracket set with the guided procedure: the stage board.
    Guided,
    /// A ladder set (random stage) or a bracket set without a procedure.
    Ladder,
    /// A bracket set on the fallback (the set page picks).
    Fallback,
    /// A bracket set whose procedure has not started.
    Pending,
}

/// The screens each flow draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Screens {
    pub board: bool,
    pub strip: bool,
    pub stamps: bool,
    pub cards: bool,
    pub panel: bool,
    pub plate: bool,
    pub text_panel: bool,
}

pub fn flow_of(o: &Online, lad: &Ladder, p: &Proc, prev: Flow) -> Flow {
    if !lad.on {
        return Flow::Off;
    }
    // the set-over and the post-match rejoin run on the ranked select, so this comes before the MODE_RANKED check
    if (lad.phase == LP_OVER || lad.phase == LP_REJOIN) && prev != Flow::Off {
        return prev;
    }
    if o.mode == so::MODE_RANKED || !lad.mid_set {
        return Flow::Off;
    }
    if lad.random_stage {
        return Flow::Ladder;
    }
    match p.front {
        PF_GUIDED => Flow::Guided,
        PF_FALLBACK => Flow::Fallback,
        PF_PENDING => Flow::Pending,
        // a bracket set without a procedure: the game owns the lock-in
        _ => Flow::Ladder,
    }
}

pub fn screens(f: Flow) -> Screens {
    let d = Screens::default();
    match f {
        Flow::Off => Screens { text_panel: true, ..d },
        Flow::Guided => Screens { board: true, strip: true, stamps: true, cards: true, panel: true, ..d },
        Flow::Ladder => Screens { strip: true, stamps: true, cards: true, panel: true, ..d },
        Flow::Fallback => Screens { strip: true, plate: true, panel: true, ..d },
        Flow::Pending => Screens { strip: true, panel: true, ..d },
    }
}

/// What this client knows that the site's `Proc` does not yet say (Task 12), read by the layer each tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Local {
    /// My character declaration went out.
    pub declared: bool,
    /// My lock-in went out.
    pub locked: bool,
    /// This client ended a game whose count the site has not given (g2lock's `ready_stale` view: `PF_PENDING` after
    /// a game).
    pub game_over_here: bool,
    /// Frames the counted score has shown. The caller resets it to 0 at each new game.
    pub score_frames: u16,
    /// The select->match transition has begun (`transition_begin("select->match")`).
    pub to_match: bool,
    /// The opponent's lock-in is in (the session's `remote_ready`). A ladder set's launch card waits for it: until
    /// then my lock-in shows `(Card, Waiting)` with the opponent's name (Dec 9 live set 9: the winner, locked in, sat
    /// on a black GAME 2 launch card that never said it was the opponent it waited for).
    pub opp_locked: bool,
}

/// The whole set sequence (pure, Task 12): which screen, and which card on a `Card`, from the site's cell and
/// [`Local`]. It has no scene input: where the sequence says the match is starting it returns `(Card, Launch)`, and
/// the caller switches to `Fight` once the VS scene is presented. `opp_done`: the opponent has finished the step
/// that blocks me (their declaration is in). Feed the result through [`one_way`].
///
/// - Any game: `PH_REVIEW` (the site's review; a state the host does not know also parses as review,
///   `ladder_proc::parse`) -> `(Card, Review)`. A game this client ended and the site has not counted -> `(Card,
///   Counting)`, whatever the stale `game_no` and phase say. `to_match` or `PH_PLAYING` -> `(Card, Launch)`.
/// - Game 2+: until the counted score has shown `INTRO_FRAMES` -> `(Card, Score)`.
/// - Guided: the stage steps -> `Board`; `PH_READY` -> `(Card, Launch)` (the lock-in happens under it); the
///   character step before my declaration/lock-in -> `Css`, after it `(Card, Waiting)` (game 2+: `(Card, Launch)`
///   once the opponent is done too); anything else -> `(Card, Waiting)`.
/// - Ladder (and the flows without a board: Fallback, Pending): the same order with no board. `PH_READY`, or
///   `locked` with the opponent's lock-in in -> `(Card, Launch)`; `locked` alone -> `(Card, Waiting)`; else `Css`.
/// - Off: no sequence, `Css`.
pub fn screen_for(flow: Flow, phase: u8, game_no: u8, step: u8, opp_done: bool, l: Local) -> (SetScreen, Option<CardKind>) {
    let card = |k| (SetScreen::Card, Some(k));
    if flow == Flow::Off {
        return (SetScreen::Css, None);
    }
    if phase == PH_REVIEW {
        return card(CardKind::Review);
    }
    // before the PH_PLAYING check: the site still says playing (or the stale ready) until it counts the game
    if l.game_over_here {
        return card(CardKind::Counting);
    }
    if l.to_match || phase == PH_PLAYING {
        return card(CardKind::Launch);
    }
    if game_no >= 2 && l.score_frames < INTRO_FRAMES {
        return card(CardKind::Score);
    }
    if flow != Flow::Guided {
        return match (l.locked, l.opp_locked) {
            _ if phase == PH_READY => card(CardKind::Launch),
            (true, true) => card(CardKind::Launch),
            (true, false) => card(CardKind::Waiting),
            _ => (SetScreen::Css, None),
        };
    }
    if phase == PH_READY {
        return card(CardKind::Launch);
    }
    if phase != PH_PROCEDURE {
        return card(CardKind::Waiting);
    }
    match step {
        PS_STRIKE | PS_BAN | PS_PICK => (SetScreen::Board, None),
        PS_CHAR if !l.declared && !l.locked => (SetScreen::Css, None),
        // game 1's strikes follow the characters, so its wait never says launch
        PS_CHAR if game_no >= 2 && opp_done => card(CardKind::Launch),
        _ => card(CardKind::Waiting),
    }
}

/// The furthest the sequence has reached in a game (Task 12): see [`one_way`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OneWay {
    pub game_no: u8,
    pub reached: u8,
}

/// A pair's place in a game's sequence; `None` for the review card (rank-neutral). Game 1: Css 0, Waiting 1, Board 2,
/// Launch 3, Fight 4. Game 2+: Counting 0, Score 1, Board 2, Css 3, Waiting/Launch 4, Fight 5. Game 1 has no
/// Counting or Score of its own (they rank 0 there).
pub fn rank(game_no: u8, s: (SetScreen, Option<CardKind>)) -> Option<u8> {
    let g1 = game_no <= 1;
    Some(match s {
        (SetScreen::Card, Some(CardKind::Review)) => return None,
        (SetScreen::Css, _) => if g1 { 0 } else { 3 },
        (SetScreen::Board, _) => 2,
        (SetScreen::Fight, _) => if g1 { 4 } else { 5 },
        (SetScreen::Card, Some(CardKind::Counting)) => 0,
        (SetScreen::Card, Some(CardKind::Score)) => if g1 { 0 } else { 1 },
        (SetScreen::Card, Some(CardKind::Launch)) => if g1 { 3 } else { 4 },
        (SetScreen::Card, Some(CardKind::Waiting) | None) => if g1 { 1 } else { 4 },
    })
}

/// The game [`one_way`] is told about: the game being played next. While this client has ended a game the site has
/// not counted (`game_over_here`), the cell's `game_no` is still the finished game's, so this is `game_no + 1`;
/// otherwise the cell's `game_no`. [`screen_for`] keeps taking the cell's `game_no`.
pub fn seq_game(game_no: u8, l: Local) -> u8 {
    if l.game_over_here { game_no.saturating_add(1) } else { game_no }
}

/// Never go back (Task 12): a pair ranked below what this game has reached becomes `(Card, Waiting)`, and `reached`
/// stays. Review passes through and leaves `reached`. `game_no` is [`seq_game`]'s. Only a higher `game_no` resets; a
/// lower one (a stale cell: `game_over_here` cleared before the site's `game_no` moved) never resets and is always
/// covered, whatever its rank in the current game: its screens belong to a finished game.
pub fn one_way(g: &mut OneWay, game_no: u8, s: (SetScreen, Option<CardKind>)) -> (SetScreen, Option<CardKind>) {
    if game_no > g.game_no {
        *g = OneWay { game_no, reached: 0 };
    }
    match rank(g.game_no, s) {
        None => s,
        Some(r) if r < g.reached || game_no < g.game_no => (SetScreen::Card, Some(CardKind::Waiting)),
        Some(r) => {
            g.reached = r;
            s
        }
    }
}

/// A wait outside the procedure's own steps (pure): `screen_for`'s `(Card, Waiting)` for a phase other than
/// `PH_PROCEDURE` (a drop's `PH_REJOIN`, `PH_DONE`) or a step that is nobody's at the select (`PS_NONE`, `PS_SITE`,
/// `PS_OTHER`). It is rank-neutral, like Review: a drop between games must not raise `reached` past the board, or
/// the next game's board would be covered as Waiting for good.
pub fn neutral_wait(phase: u8, step: u8, s: (SetScreen, Option<CardKind>)) -> bool {
    s == (SetScreen::Card, Some(CardKind::Waiting)) && (phase != PH_PROCEDURE || matches!(step, PS_NONE | PS_SITE | PS_OTHER))
}

/// [`one_way`] with the cell's phase and step: a [`neutral_wait`] passes through and leaves `reached` (a higher game
/// still resets it); everything else goes through `one_way`.
pub fn one_way_at(g: &mut OneWay, game_no: u8, phase: u8, step: u8, s: (SetScreen, Option<CardKind>)) -> (SetScreen, Option<CardKind>) {
    if neutral_wait(phase, step, s) {
        if game_no > g.game_no {
            *g = OneWay { game_no, reached: 0 };
        }
        return s;
    }
    one_way(g, game_no, s)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn online() -> Online { Online::default() }

    #[test] fn every_string_is_set() { for k in S::ALL { assert!(!s(k).is_empty(), "{k:?}"); } }
    #[test] fn flow_mapping() {
        let set = Ladder { on: true, mid_set: true, ..Default::default() };
        let direct = Online { mode: so::MODE_DIRECT, conn: CONN_SUCCESS, ..online() };
        let g = Proc { front: PF_GUIDED, ..Default::default() };
        assert_eq!(flow_of(&direct, &set, &g, Flow::Off), Flow::Guided);
        assert_eq!(flow_of(&direct, &Ladder { random_stage: true, ..set }, &Proc::default(), Flow::Off), Flow::Ladder);
        assert_eq!(flow_of(&direct, &set, &Proc { front: PF_FALLBACK, ..g }, Flow::Off), Flow::Fallback);
        assert_eq!(flow_of(&direct, &set, &Proc { front: PF_PENDING, ..g }, Flow::Off), Flow::Pending);
        assert_eq!(flow_of(&direct, &Ladder::default(), &Proc::default(), Flow::Off), Flow::Off, "plain Direct unchanged");
        let queue = Online { mode: so::MODE_RANKED, ..direct.clone() };
        assert_eq!(flow_of(&queue, &Ladder { on: true, ..Default::default() }, &Proc::default(), Flow::Off), Flow::Off, "queue select unchanged");
        // LP_OVER / LP_REJOIN keep the set's flow (mid_set may be false by then)
        let over = Ladder { on: true, phase: LP_OVER, ..Default::default() };
        assert_eq!(flow_of(&direct, &over, &Proc::default(), Flow::Guided), Flow::Guided);
        // the set-over and post-match rejoin run on the ranked select (ladder_ranked.rs:800/835 `sc::begin(MODE_RANKED)`)
        assert_eq!(flow_of(&queue, &over, &Proc::default(), Flow::Guided), Flow::Guided, "latched before the MODE_RANKED check");
        assert_eq!(flow_of(&queue, &Ladder { phase: LP_REJOIN, ..over }, &Proc::default(), Flow::Ladder), Flow::Ladder);
    }
    #[test] fn screens_per_flow() {
        let g = screens(Flow::Guided);
        assert!(g.board && g.strip && g.stamps && g.cards && g.panel && !g.plate && !g.text_panel);
        let l = screens(Flow::Ladder);
        assert!(!l.board && l.strip && l.stamps && l.cards && l.panel && !l.text_panel);
        let f = screens(Flow::Fallback);
        assert!(!f.board && f.strip && f.plate && f.panel && !f.stamps && !f.text_panel);
        let p = screens(Flow::Pending);
        assert!(!p.board && p.strip && p.panel && !p.text_panel);
        assert_eq!(screens(Flow::Off), Screens { text_panel: true, ..Screens::default() });
    }

    // Task 12: the one-way set sequence

    #[test] fn game1_sequence() {
        let l = Local::default();
        assert_eq!(screen_for(Flow::Guided, PH_PROCEDURE, 1, PS_CHAR, false, l), (SetScreen::Css, None));
        assert_eq!(screen_for(Flow::Guided, PH_PROCEDURE, 1, PS_CHAR, false, Local { declared: true, ..l }), (SetScreen::Card, Some(CardKind::Waiting)));
        assert_eq!(screen_for(Flow::Guided, PH_PROCEDURE, 1, PS_STRIKE, true, Local { declared: true, ..l }), (SetScreen::Board, None));
        assert_eq!(screen_for(Flow::Guided, PH_READY, 1, PS_NONE, true, Local { declared: true, ..l }), (SetScreen::Card, Some(CardKind::Launch)), "the lock-in happens under the card, no CSS");
    }
    #[test] fn game2_sequence() {
        let l = Local { game_over_here: true, ..Local::default() };
        assert_eq!(screen_for(Flow::Guided, PH_READY, 1, PS_NONE, true, l).1, Some(CardKind::Counting), "the stale ready of game 1 is counting, not a lock-in");
        let counted = Local { score_frames: 10, ..Local::default() };
        assert_eq!(screen_for(Flow::Guided, PH_PROCEDURE, 2, PS_BAN, false, counted), (SetScreen::Card, Some(CardKind::Score)));
        let shown = Local { score_frames: INTRO_FRAMES, ..Local::default() };
        assert_eq!(screen_for(Flow::Guided, PH_PROCEDURE, 2, PS_BAN, false, shown), (SetScreen::Board, None));
        assert_eq!(screen_for(Flow::Guided, PH_PROCEDURE, 2, PS_CHAR, false, shown), (SetScreen::Css, None));
        assert_eq!(screen_for(Flow::Guided, PH_READY, 2, PS_NONE, true, Local { declared: true, ..shown }), (SetScreen::Card, Some(CardKind::Launch)));
    }
    #[test] fn review_has_its_own_card() {
        assert_eq!(screen_for(Flow::Guided, PH_REVIEW, 2, PS_NONE, false, Local::default()), (SetScreen::Card, Some(CardKind::Review)));
    }
    #[test] fn ladder_sequence_has_no_board() {
        let card = |k| (SetScreen::Card, Some(k));
        let l = Local::default();
        // game 1: the CSS until locked, then the launch card
        assert_eq!(screen_for(Flow::Ladder, PH_PROCEDURE, 1, PS_NONE, false, l), (SetScreen::Css, None));
        assert_eq!(screen_for(Flow::Ladder, PH_PROCEDURE, 1, PS_NONE, false, Local { locked: true, opp_locked: true, ..l }), card(CardKind::Launch));
        // live set 9: locked in alone, the card says whom it waits for (never a bare launch card)
        assert_eq!(screen_for(Flow::Ladder, PH_PROCEDURE, 1, PS_NONE, false, Local { locked: true, ..l }), card(CardKind::Waiting));
        assert_eq!(screen_for(Flow::Ladder, PH_PROCEDURE, 1, PS_NONE, false, Local { to_match: true, ..l }), card(CardKind::Launch));
        assert_eq!(screen_for(Flow::Ladder, PH_PLAYING, 1, PS_NONE, false, l), card(CardKind::Launch));
        // game 2: Counting -> Score -> Css -> Launch
        assert_eq!(screen_for(Flow::Ladder, PH_PLAYING, 1, PS_NONE, false, Local { game_over_here: true, ..l }), card(CardKind::Counting));
        assert_eq!(screen_for(Flow::Ladder, PH_PROCEDURE, 2, PS_NONE, false, Local { score_frames: 0, ..l }), card(CardKind::Score));
        let shown = Local { score_frames: INTRO_FRAMES, ..l };
        assert_eq!(screen_for(Flow::Ladder, PH_PROCEDURE, 2, PS_NONE, false, shown), (SetScreen::Css, None));
        assert_eq!(screen_for(Flow::Ladder, PH_PROCEDURE, 2, PS_NONE, false, Local { locked: true, opp_locked: true, ..shown }), card(CardKind::Launch));
        assert_eq!(screen_for(Flow::Ladder, PH_PROCEDURE, 2, PS_NONE, false, Local { locked: true, ..shown }), card(CardKind::Waiting), "game 2's winner, locked in first: Waiting for the opponent");
        // never the board, whatever step or phase the cell holds
        for g in 1..=3u8 { for ph in [PH_PROCEDURE, PH_READY, PH_PLAYING, PH_REJOIN, PH_REVIEW, PH_DONE] {
            for st in [PS_NONE, PS_CHAR, PS_STRIKE, PS_BAN, PS_PICK, PS_SITE, PS_OTHER] { for opp in [false, true] {
                for b in 0..32u8 {
                    let x = Local { declared: b & 1 != 0, locked: b & 2 != 0, game_over_here: b & 4 != 0, to_match: b & 8 != 0, opp_locked: false,
                        score_frames: if b & 16 != 0 { INTRO_FRAMES } else { 0 } };
                    assert_ne!(screen_for(Flow::Ladder, ph, g, st, opp, x).0, SetScreen::Board, "g{g} ph{ph} st{st} {x:?}");
                }
            } }
        } }
    }
    #[test] fn never_returns_to_a_finished_screen() {
        let mut g = OneWay::default();
        assert_eq!(one_way(&mut g, 1, (SetScreen::Board, None)).0, SetScreen::Board);
        assert_eq!(one_way(&mut g, 1, (SetScreen::Css, None)), (SetScreen::Card, Some(CardKind::Waiting)), "back to the CSS after the board: covered");
        assert_eq!(one_way(&mut g, 1, (SetScreen::Card, Some(CardKind::Launch))).1, Some(CardKind::Launch));
        assert_eq!(one_way(&mut g, 2, (SetScreen::Card, Some(CardKind::Counting))).1, Some(CardKind::Counting), "a new game resets");
        // exhaustive: every ordered triple of (game 1..=3, screen, kind) inputs. The current game is the largest number
        // seen; no Css or Board (the screens a player acts on) comes out after a higher-ranked output of that game
        // other than the `(Card, Waiting)` cover, and every output is the input or the cover.
        let mut pairs = vec![(SetScreen::Css, None), (SetScreen::Board, None), (SetScreen::Fight, None)];
        for k in [CardKind::Counting, CardKind::Score, CardKind::Waiting, CardKind::Review, CardKind::Launch] { pairs.push((SetScreen::Card, Some(k))); }
        let all: Vec<(u8, (SetScreen, Option<CardKind>))> = (1..=3u8).flat_map(|n| pairs.iter().map(move |p| (n, *p))).collect();
        let cover = (SetScreen::Card, Some(CardKind::Waiting));
        for a in &all { for b in &all { for c in &all {
            let mut g = OneWay::default();
            let (mut cur, mut high) = (0u8, None::<u8>);
            for (n, inp) in [*a, *b, *c] {
                let out = one_way(&mut g, n, inp);
                if n > cur { cur = n; high = None; }
                assert!(out == inp || out == cover, "{a:?} {b:?} {c:?}: {inp:?} -> {out:?}");
                if out == cover { continue; }
                if let Some(r) = rank(cur, out) {
                    if matches!(out.0, SetScreen::Css | SetScreen::Board) {
                        assert!(high.is_none_or(|h| r >= h), "{a:?} {b:?} {c:?}: {out:?} in game {cur} after rank {high:?}");
                    }
                    high = Some(high.map_or(r, |h| h.max(r)));
                }
            }
        } } }
        // the reported cases: game 1 never shows the CSS again after the board; game 2+ never the board after the CSS
        let mut g = OneWay::default();
        one_way(&mut g, 1, (SetScreen::Board, None));
        assert_eq!(one_way(&mut g, 1, (SetScreen::Css, None)), cover);
        let mut g = OneWay::default();
        one_way(&mut g, 2, (SetScreen::Css, None));
        assert_eq!(one_way(&mut g, 2, (SetScreen::Board, None)), cover);
        // review passes through and does not move `reached`
        let mut g = OneWay::default();
        one_way(&mut g, 2, (SetScreen::Board, None));
        assert_eq!(one_way(&mut g, 2, (SetScreen::Card, Some(CardKind::Review))), (SetScreen::Card, Some(CardKind::Review)));
        assert_eq!(one_way(&mut g, 2, (SetScreen::Board, None)), (SetScreen::Board, None));
        // after a fight the caller passes the next game (seq_game): Counting(2) shows; a stale cell's game 1 never
        // reopens game 1's screens
        let mut g = OneWay::default();
        one_way(&mut g, 1, (SetScreen::Fight, None));
        assert_eq!(one_way(&mut g, 2, (SetScreen::Card, Some(CardKind::Counting))), (SetScreen::Card, Some(CardKind::Counting)));
        assert_eq!(one_way(&mut g, 1, (SetScreen::Css, None)), cover, "a lower game number does not reset");
        assert_eq!(one_way(&mut g, 1, (SetScreen::Board, None)), cover, "a finished game's board: covered");
        assert_eq!(g.game_no, 2);
        assert_eq!(one_way(&mut g, 2, (SetScreen::Card, Some(CardKind::Score))).1, Some(CardKind::Score));
    }
    /// Fix round 1: a drop between games (PH_REJOIN, then the site's own steps) does not raise `reached`: game 2's
    /// board still shows after it.
    #[test] fn a_drop_is_a_neutral_wait() {
        let wait = (SetScreen::Card, Some(CardKind::Waiting));
        assert!(neutral_wait(PH_REJOIN, PS_BAN, wait));
        assert!(neutral_wait(PH_DONE, PS_NONE, wait));
        for st in [PS_NONE, PS_SITE, PS_OTHER] { assert!(neutral_wait(PH_PROCEDURE, st, wait)); }
        assert!(!neutral_wait(PH_PROCEDURE, PS_CHAR, wait), "waiting for the opponent's declaration is the sequence's");
        assert!(!neutral_wait(PH_REJOIN, PS_NONE, (SetScreen::Css, None)));
        let shown = Local { score_frames: INTRO_FRAMES, ..Local::default() };
        let mut g = OneWay::default();
        let mut run = |ph, st, l| one_way_at(&mut g, 2, ph, st, screen_for(Flow::Guided, ph, 2, st, false, l));
        assert_eq!(run(PH_PROCEDURE, PS_BAN, Local::default()), (SetScreen::Card, Some(CardKind::Score)));
        assert_eq!(run(PH_REJOIN, PS_BAN, shown), wait, "the drop: a wait");
        assert_eq!(run(PH_PROCEDURE, PS_SITE, shown), wait);
        assert_eq!(run(PH_PROCEDURE, PS_BAN, shown), (SetScreen::Board, None), "the board after the drop");
        assert_eq!(g.reached, 2);
        // a higher game still resets through a neutral wait
        let mut g = OneWay { game_no: 1, reached: 4 };
        assert_eq!(one_way_at(&mut g, 2, PH_REJOIN, PS_NONE, wait), wait);
        assert_eq!(g, OneWay { game_no: 2, reached: 0 });
    }
    #[test] fn seq_game_is_the_next_game_while_uncounted() {
        let l = Local::default();
        assert_eq!(seq_game(1, l), 1);
        assert_eq!(seq_game(1, Local { game_over_here: true, ..l }), 2, "the stale cell's game is over here");
        assert_eq!(seq_game(3, Local { game_over_here: true, score_frames: 5, ..l }), 4);
        assert_eq!(seq_game(u8::MAX, Local { game_over_here: true, ..l }), u8::MAX);
    }
}
