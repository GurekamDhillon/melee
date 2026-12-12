//! TEST ONLY: `MELEE_SETFLOW_DEMO=01..08` (and 09..18), the approved mockups' states (menu/out_setflow/01..08, made by
//! menu/pipeline/setflow/setflow.py) written to the select's host cells (`PROC`, `LADDER`, `ONLINE`) every tick, so the
//! set-flow layer's drawing can be iterated on them without a site or a peer. Compiled out with `real-net` (the same
//! as `MELEE_NP_TEST_FEATURES`): a release build never reads the variable.
//!
//! Some states are reached over the first ticks (`frame`): the strike order the log keeps comes from the order the
//! tiles were seen, a game's stage from the game it was chosen in, and the set-over card needs a set before it.
//! The names are the mockups' invented placeholder tags.

use melee_modes::tu::slippi_css::{Ladder, Online, OverNote, OverWord, LP_OVER, LP_SET};
use melee_modes::tu::slippi_online::MODE_DIRECT;
use melee_modes::tu::setflow_view::CardKind;
use melee_modes::tu::slippi_proc::*;

/// `ONLINE_STAGES` order: Fountain of Dreams, Pokemon Stadium, Yoshi's Story, Dream Land, Battlefield, Final Destination.
pub const FOD: u16 = 0x02;
pub const PS: u16 = 0x03;
pub const YS: u16 = 0x08;
pub const DL: u16 = 0x1C;
pub const BF: u16 = 0x1F;
pub const FD: u16 = 0x20;

/// The demo asked for (1..=18), or None. Always None in a real-net build.
pub fn from_env() -> Option<u8> {
    #[cfg(feature = "real-net")]
    let v: Option<u8> = None;
    #[cfg(not(feature = "real-net"))]
    let v = std::env::var("MELEE_SETFLOW_DEMO").ok().and_then(|s| parse(&s));
    v
}

/// `01`..`08` (or `1`..`8`), `10` (the board's question, Task 9), `11` (the select's question, Task 10) and the
/// cards of Task 11: `12` (the intro card counting game 1), `13` (the set under review), `14` (waiting for the
/// opponent's fighter), `15` (a set over whose final word is not a count: not counted, the set forfeited) and `16`
/// (Task 13: demo 08's connection panel when I am the one who dropped: RECONNECTING). Task 14 (no mockups): `09` the
/// fallback's status plate (the set page runs game 2's procedure: continue on melee.rs), `17` a set's connection error
/// (the link dropped in game 2), `18` the fallback's B8 question (the chooser locked in on another stage). A ladder set's
/// stage rule (ladder_pick.rs, no mockups): `19` my pick for game 3 (1-1) with my last win (Final Destination) struck
/// out and the clock, `20` the opponent picking (the wait), `21` my pick of my last win refused (the site's `dsr`).
pub fn parse(s: &str) -> Option<u8> {
    s.trim().parse::<u8>().ok().filter(|n| (1..=21).contains(n))
}

/// The scene the demo draws as: the character select for its CSS states (04, 05, 09, 11, 17, 18), else the stage
/// select.
pub fn scene(n: u8) -> u8 {
    if matches!(n, 4 | 5 | 9 | 11 | 17 | 18) {
        melee_types::GS_CSS as u8
    } else {
        melee_types::GS_SSS as u8
    }
}

/// What the layer itself keeps for a demo (the hovered tile, the intro's frames, the connection wait's length).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Local {
    pub hover: usize,
    /// The board's question is up for this stage (demo 10).
    pub ask: Option<u16>,
    /// The select's "LOCK IN?" is up on my door (demo 11).
    pub css_ask: bool,
    pub intro: bool,
    /// The intro card the demo shows (the sequence's, Task 12).
    pub card: Option<melee_modes::tu::setflow_view::CardKind>,
    pub conn_total: i16,
}

/// The demo's state at its `frame`: what goes into `LADDER` and `PROC`, the fields of `ONLINE` it sets, and the
/// layer's own part.
pub fn state(n: u8, frame: u32) -> (Ladder, Proc, impl Fn(&mut Online), Local) {
    let mut lad = Ladder { on: true, phase: LP_SET, mid_set: true, ..Ladder::default() };
    // MORROW (and KESTREL in mod.rs) are fixture/test data, not strings of the table.
    lad.name.set("MORROW");
    lad.code.set("MORR#7");
    lad.event.set("WINNERS R2");
    let mut p = Proc { front: PF_GUIDED, phase: PH_PROCEDURE, game_no: 1, best_of: 3, secs: -1, set: 812, rev: 1 + frame.min(8), rejoin_secs: -1, my_color: NO_COLOR, ..Proc::default() };
    p.name.set("MORROW");
    p.link.set("melee.rs/ladder/sets/812");
    for (t, id) in p.stages.iter_mut().zip(melee_modes::tu::slippi_css::ONLINE_STAGES) {
        *t = StageTile { id, look: TL_OPEN, by_me: false, by_org: false };
    }
    let tile = |p: &mut Proc, id: u16, look: u8, by_me: bool| {
        if let Some(t) = p.stages.iter_mut().find(|t| t.id == id) {
            *t = StageTile { id, look, by_me, by_org: false };
        }
    };
    // the fighters declared (external ids): this player Fox, the opponent Marth
    let (fox, marth) = (2u8, 9u8);
    let mut l = Local::default();
    let idx = |id: u16| melee_modes::tu::slippi_css::ONLINE_STAGES.iter().position(|&s| s == id).unwrap_or(0);
    // game 1 was played on `g1` (the log learns each game's stage from the game it was chosen in)
    let after_g1 = |p: &mut Proc, g1: u16| {
        if frame == 0 {
            p.phase = PH_PLAYING;
            p.chosen = Some(g1);
            p.stages.iter_mut().for_each(|t| t.look = if t.id == g1 { TL_CHOSEN } else { TL_OUT });
            return false;
        }
        p.game_no = 2;
        p.chosen = None;
        true
    };
    match n {
        // stage strike, game 1, your strike, 1 left: FD (you), PS and FoD (MORROW) struck in that order; hover Dream Land
        // (10: the same, with the "LOCK IN?" question up on Dream Land after the first A)
        1 | 10 => {
            p.step = PS_STRIKE;
            p.mine = true;
            p.left = 1;
            p.secs = 24;
            p.coin_mine = Some(true);
            p.my_char = Some(fox);
            p.opp_char = Some(marth);
            for (k, (id, me)) in [(FD, true), (PS, false), (FOD, false)].into_iter().enumerate() {
                if frame as usize >= k {
                    tile(&mut p, id, TL_STRUCK, me);
                }
            }
            l.hover = idx(DL);
            if n == 10 {
                l.ask = Some(DL);
            }
        }
        // the opponent is striking, 2 left: FD struck by you; MORROW hovers Pokemon Stadium (not mirrored: G9 not built)
        2 => {
            p.step = PS_STRIKE;
            p.mine = false;
            p.left = 2;
            p.secs = 17;
            p.coin_mine = Some(true);
            p.my_char = Some(fox);
            p.opp_char = Some(marth);
            tile(&mut p, FD, TL_STRUCK, true);
        }
        // game 2: you lost game 1 on Dream Land, MORROW banned Yoshi's Story, you pick; hover Battlefield
        3 => {
            if after_g1(&mut p, DL) {
                p.score = [0, 1];
                p.step = PS_PICK;
                p.mine = true;
                p.left = 1;
                p.secs = 28;
                p.my_char = Some(fox);
                p.opp_char = Some(marth);
                tile(&mut p, YS, TL_BANNED, false);
                tile(&mut p, DL, TL_WON, false);
            }
            l.hover = idx(BF);
        }
        // character select, game 2 (1-0): you declared, the opponent is choosing (4); the opponent declared, you are
        // choosing (5); 11: as 5, with the "LOCK IN?" question up on your door
        4 | 5 | 11 => {
            if after_g1(&mut p, BF) {
                p.score = [1, 0];
                p.step = PS_CHAR;
                if n == 4 {
                    p.mine = false;
                    p.my_char = Some(fox);
                    p.my_color = 0;
                } else {
                    p.mine = true;
                    p.opp_char = Some(marth);
                }
            }
            l.css_ask = n == 11;
        }
        // the set intro card before game 2 (1-0 on Battlefield; next: the loser picks)
        6 => {
            if after_g1(&mut p, BF) {
                p.score = [1, 0];
                p.step = PS_BAN;
                p.mine = false;
                p.secs = 30;
                p.my_char = Some(fox);
                p.opp_char = Some(marth);
            }
            l.intro = true;
            l.card = Some(CardKind::Score);
        }
        // the intro card counting game 1 (Battlefield): the stale ready state, the site has not counted it
        12 => {
            if after_g1(&mut p, BF) {
                p.game_no = 1;
                p.phase = PH_READY;
                p.score = [0, 0];
                p.my_char = Some(fox);
                p.opp_char = Some(marth);
            }
            l.card = Some(CardKind::Counting);
        }
        // the set under review after game 1 (1-0 on Battlefield)
        13 => {
            if after_g1(&mut p, BF) {
                p.score = [1, 0];
                p.phase = PH_REVIEW;
                p.my_char = Some(fox);
                p.opp_char = Some(marth);
            }
            l.card = Some(CardKind::Review);
        }
        // game 1: you declared Fox, MORROW is still choosing
        14 => {
            p.step = PS_CHAR;
            p.mine = false;
            p.my_char = Some(fox);
            p.my_color = 0;
            l.card = Some(CardKind::Waiting);
        }
        // set over, 2-1: Dream Land (MORROW), Battlefield (you), Yoshi's Story (you); the site counted it
        // (15: the same set, its final word "not counted", with the forfeit note)
        7 | 15 => {
            let games = [DL, BF, YS];
            let g = (frame as usize).min(2);
            p.game_no = g as u8 + 1;
            p.phase = PH_PLAYING;
            p.chosen = Some(games[g]);
            p.score = [[0, 0], [0, 1], [1, 1]][g];
            p.my_char = Some(fox);
            p.opp_char = Some(marth);
            if frame >= 3 {
                p.phase = PH_DONE;
                p.score = [2, 1];
                p.chosen = None;
                lad.phase = LP_OVER;
                lad.wins = [2, 1];
                lad.verdict = n == 7;
                lad.won = if n == 7 { Some(true) } else { None };
                lad.word = if n == 7 { OverWord::Counted } else { OverWord::NotCounted };
                lad.note = if n == 7 { OverNote::None } else { OverNote::Forfeited };
                lad.mid_set = false;
            }
        }
        // the fallback (a stock Slippi peer), game 2 (1-0): the set page runs the game's procedure (09); the chooser
        // locked in on Battlefield, the set's stage is Yoshi's Story (18: B8)
        9 | 18 => {
            if after_g1(&mut p, BF) {
                p.front = PF_FALLBACK;
                p.score = [1, 0];
                p.step = PS_OTHER;
                if n == 18 {
                    p.phase = PH_READY;
                    p.chosen = Some(YS);
                    p.b8 = Some(BF);
                }
            }
        }
        // the link dropped in game 2's select (1-0): the session's error, in the set's connection-panel look
        17 => {
            if after_g1(&mut p, BF) {
                p.score = [1, 0];
                p.step = PS_CHAR;
                p.mine = true;
                p.opp_char = Some(marth);
            }
        }
        // a ladder set's stage rule: game 3 at 1-1, the loser picks (19, 21: me with my game 1 win, Final Destination,
        // struck out; 20: MORROW, with their win, Pokemon Stadium, struck out); the cell is ladder_pick's own
        19..=21 => {
            use crate::ladder_stage::{Picker, StageRule, RULE};
            lad.event.clear();
            lad.random_stage = true;
            let me = n != 20;
            let r = StageRule { rule: RULE.into(), rev: 7, game: 3, chosen: None, picker: Some(if me { Picker::Me } else { Picker::Opponent }), deadline: Some(if me { 24 } else { 17 }), excluded: vec![if me { FD } else { PS }] };
            let mut c = crate::ladder_pick::cell(&r, 812, "MORROW", 3, [1, 1], &[FOD, PS, YS, DL, BF, FD], 0);
            c.link = p.link;
            if n == 21 {
                c.note = N_PICK_DSR;
                c.note_mine = true;
                c.note_frames = NOTE_FRAMES;
            }
            p = c;
            l.hover = idx(if n == 21 { FD } else { BF });
        }
        // connection problem in game 2 (1-0): MORROW dropped, 0:12 of 0:30 left (16: I dropped)
        _ => {
            if after_g1(&mut p, BF) {
                p.score = [1, 0];
                p.phase = PH_REJOIN;
                p.rejoin_me = n == 16;
                p.rejoin_secs = 12;
                p.my_char = Some(fox);
                p.opp_char = Some(marth);
            }
            l.conn_total = 30;
        }
    }
    lad.wins = if lad.phase == LP_OVER { lad.wins } else { p.score };
    let game = p.game_no.saturating_sub(1) as u32;
    // the connection panels (08, 16): Z held 42 of FORFEIT_HOLD's 120 frames, the mockup's 35% ring
    let z_hold = if matches!(n, 8 | 16) { Some(42u16) } else { None };
    let error = n == 17;
    let on = move |o: &mut Online| {
        o.mode = MODE_DIRECT;
        o.opp_code.set("MORR#7");
        o.game = game;
        if let Some(z) = z_hold {
            o.z_hold = z;
        }
        if error {
            o.conn = melee_modes::tu::slippi_css::CONN_ERROR;
            o.error.set(crate::slippi_css_host::opp_left_words());
        }
    };
    (lad, p, on, l)
}

/// Write demo `n`'s state at `frame` to the host cells; returns the layer's part.
pub fn write(n: u8, frame: u32) -> Local {
    let (lad, p, on, l) = state(n, frame);
    melee_modes::tu::slippi_css::LADDER.with(|x| *x = lad);
    melee_modes::tu::slippi_proc::PROC.with(|x| *x = p);
    melee_modes::tu::slippi_css::ONLINE.with(on);
    l
}
