//! Set-flow screens: the set log and the view models (task 3 of the set-flow screens plan). Pure logic: what the
//! board, the strip, the stamps, the cards and the connection panel show, from the site's `Proc` with the pending
//! move overlaid (`Shown`). Nothing here decides anything: decisions read the site's `Proc` only.

#![allow(dead_code)]

pub use super::setflow::Flow;
use super::setflow::screens;
pub use super::setflow_opt::{Optimism, Shown};
pub use super::setflow_strings::{s, S};
use super::slippi_css::{Ladder, Online, Text, LP_OVER, LP_REJOIN};
use super::slippi_proc::{
    Proc, PF_GUIDED, PF_OFF, PF_PENDING, PH_PROCEDURE, PH_REJOIN, PS_BAN, PS_CHAR, PS_PICK, PS_STRIKE, TL_BANNED, TL_NONE, TL_OUT,
    TL_STRUCK,
};

/// 1.5 s: the least time the counted score shows before the board (Task 12).
pub const INTRO_FRAMES: u16 = 90;

/// Who: `[me, opponent, organiser]` in [`SetLog::order`].
pub const BY_ME: u8 = 0;
pub const BY_OPP: u8 = 1;
pub const BY_ORG: u8 = 2;

/// What the board's strike log shows, kept across a set by the layer: the order the strikes and bans came in, and
/// each game's stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SetLog {
    pub set: i64,
    /// `(stage id, BY_ME | BY_OPP | BY_ORG, PS_STRIKE | PS_BAN)`, in the order seen.
    pub order: [(u16, u8, u8); 12],
    pub n: u8,
    /// The order is the one played (false: entered mid-step, or a revision was missed: pool order).
    pub order_known: bool,
    /// Each game's stage, once the site chose it.
    pub games: [Option<u16>; 5],
    pub last_rev: u32,
}

fn log_kind(look: u8) -> Option<u8> {
    match look {
        TL_STRUCK => Some(PS_STRIKE),
        TL_BANNED => Some(PS_BAN),
        _ => None,
    }
}

/// Once per site state: the tiles struck or banned since the last one join the log in the order seen. A tile already
/// struck when a set is first seen (or several new at once) is added in `ONLINE_STAGES` order, and the order is then
/// not known. A logged tile the site no longer shows (an undo, the next game's fresh board) leaves the log.
pub fn log_observe(l: &mut SetLog, p: &Proc) {
    let first = l.set != p.set;
    if first {
        *l = SetLog { set: p.set, ..SetLog::default() };
    }
    let mut k = 0;
    for i in 0..l.n as usize {
        let e = l.order[i];
        if p.stages.iter().any(|t| t.id == e.0 && log_kind(t.look) == Some(e.2)) {
            l.order[k] = e;
            k += 1;
        }
    }
    l.n = k as u8;
    if l.n == 0 {
        l.order_known = true;
    }
    let mut new = 0;
    // `Proc.stages` is in `ONLINE_STAGES` order (`ladder_proc::to_cell`)
    for t in p.stages.iter() {
        let Some(kind) = log_kind(t.look) else { continue };
        if l.order[..l.n as usize].iter().any(|e| e.0 == t.id) || l.n as usize >= l.order.len() {
            continue;
        }
        let who = if t.by_org { BY_ORG } else if t.by_me { BY_ME } else { BY_OPP };
        l.order[l.n as usize] = (t.id, who, kind);
        l.n += 1;
        new += 1;
    }
    if new > 0 && (first || new > 1) {
        l.order_known = false;
    }
    if let (Some(c), 1..=5) = (p.chosen, p.game_no) {
        l.games[p.game_no as usize - 1] = Some(c);
    }
    l.last_rev = p.rev;
}

/// The score strip over every set screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Strip {
    pub head_event: Text<32>,
    /// 0: not known (a ladder set).
    pub best_of: u8,
    pub game_no: u8,
    pub me: Text<32>,
    pub opp: Text<32>,
    pub score: [u8; 2],
}

/// The score is the site's procedure score in a guided set, the ladder's tally otherwise; a set without a procedure
/// numbers its game from the tally.
pub fn strip(lad: &Ladder, sh: &Shown, me: &str) -> Strip {
    let p = &sh.0;
    // as `card`'s Guided flow: the procedure's score also on the stale PF_PENDING state between games
    let guided = p.front == PF_GUIDED || p.front == PF_PENDING;
    let score = if guided { p.score } else { lad.wins };
    let game_no = if guided { p.game_no } else { lad.wins[0].saturating_add(lad.wins[1]).saturating_add(1) };
    Strip {
        head_event: lad.event,
        best_of: p.best_of,
        game_no,
        me: me.into(),
        opp: opp_name(lad, &Online::default()),
        score,
    }
}

/// One stage tile as drawn: the `StageTile` fields, plus the view's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TileView {
    pub id: u16,
    pub look: u8,
    pub by_me: bool,
    pub by_org: bool,
    /// My move on it is sent and not yet answered.
    pub pending: bool,
    /// My cursor is on it.
    pub hover_me: bool,
    /// Frames left of a rollback's shake.
    pub shake: u16,
}

/// A tile of the shown state by stage id (no hover, no shake).
pub(super) fn view_tile(sh: &Shown, id: u16) -> TileView {
    let t = sh.0.stages.iter().find(|t| t.id == id).copied().unwrap_or_default();
    TileView { id: t.id, look: t.look, by_me: t.by_me, by_org: t.by_org, pending: sh.1.tile == Some(id), hover_me: false, shake: 0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoardView {
    pub mine: bool,
    pub turn: S,
    pub left: u8,
    pub secs: i16,
    /// The laid-out tiles (out-of-pool stages are not), in pool order; `n` of them.
    pub tiles: [TileView; 6],
    pub n: usize,
    pub log: [(u16, u8, u8); 12],
    pub log_n: u8,
    /// The stage under my cursor (0: none).
    pub hovered: u16,
    pub game_no: u8,
    /// Turns the site played on a run-out clock, `[me, opponent]`.
    pub missed: [u8; 2],
    /// A timed step's clock reached 0:00: shown as time up, never a frozen timer.
    pub time_up: bool,
    /// The stage the "LOCK IN?" question is up for (`slippi_proc::BOARD_CONFIRM`): the faint preview slash and the
    /// plate on its tile. `board` leaves it None; the layer sets it from the cell.
    pub asking: Option<u16>,
}

/// The turn banner's words for a step (placeholders: the opponent's ban has no own line yet, it waits on them).
fn turn_of(step: u8, mine: bool) -> S {
    match (step, mine) {
        (PS_STRIKE, true) => S::YourStrike,
        (PS_STRIKE, false) => S::IsStriking,
        (PS_PICK, true) => S::YourPick,
        (PS_PICK, false) => S::PickingNow,
        (PS_BAN, true) => S::Ban,
        _ => S::WaitingFor,
    }
}

/// The stage board. `hover` is my cursor, an index into the laid-out tiles.
pub fn board(sh: &Shown, o: &Optimism, log: &SetLog, hover: usize) -> BoardView {
    let p = &sh.0;
    let mut tiles = [TileView::default(); 6];
    let mut n = 0;
    for t in p.stages.iter().filter(|t| t.look != TL_OUT && t.look != TL_NONE) {
        let mut v = view_tile(sh, t.id);
        v.hover_me = n == hover;
        v.shake = if o.shake > 0 && o.shake_id == t.id { o.shake } else { 0 };
        tiles[n] = v;
        n += 1;
    }
    let timed = matches!(p.step, PS_CHAR | PS_STRIKE | PS_BAN | PS_PICK);
    BoardView {
        mine: p.mine,
        turn: turn_of(p.step, p.mine),
        left: p.left,
        secs: p.secs,
        tiles,
        n,
        log: log.order,
        log_n: log.n,
        hovered: if hover < n { tiles[hover].id } else { 0 },
        game_no: p.game_no,
        missed: p.missed,
        time_up: timed && p.secs == 0,
        asking: None,
    }
}

/// A fighter's stamp on the select.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stamp {
    #[default]
    None,
    Choosing,
    /// `pending`: my lock-in / declaration is sent and not yet answered.
    Locked { pending: bool },
}

/// My stamp in a guided set: my declaration as shown (an optimistic one is pending); a timed-out step keeps the
/// fighter played.
pub(super) fn stamp_mine(sh: &Shown) -> Stamp {
    if sh.0.my_char.is_some() || sh.0.my_timed_out {
        Stamp::Locked { pending: sh.1.mine }
    } else {
        Stamp::Choosing
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CssView {
    /// `[me, opponent]`
    pub stamps: [Stamp; 2],
    /// The "LOCK IN?" question is up.
    pub asking: bool,
}

pub fn css(flow: Flow, on: &Online, sh: &Shown, asking: bool) -> CssView {
    let p = &sh.0;
    let stamps = match flow {
        Flow::Guided => {
            // the opponent's follows the site only: their declaration open, or the character step moved on past
            // both declarations (my site-confirmed one, so their blind one is in too)
            let site_mine = if sh.1.mine { None } else { p.my_char };
            let char_step = p.phase == PH_PROCEDURE && p.step == PS_CHAR;
            let theirs = p.opp_char.is_some() || ((site_mine.is_some() || p.my_timed_out) && !char_step);
            [stamp_mine(sh), if theirs { Stamp::Locked { pending: false } } else { Stamp::Choosing }]
        }
        Flow::Ladder => {
            // `lock` is the screen's lock-in for the session to send; `local_ready` once it went out
            let me = if on.local_ready || on.lock.is_some() {
                Stamp::Locked { pending: !on.accepted && !on.local_ready }
            } else {
                Stamp::Choosing
            };
            let theirs = if on.remote_ready || on.theirs_in { Stamp::Locked { pending: false } } else { Stamp::Choosing };
            [me, theirs]
        }
        Flow::Off | Flow::Fallback | Flow::Pending => [Stamp::None; 2],
    };
    CssView { stamps, asking }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    /// The site is counting the last game.
    Counting,
    /// The counted score, before the board.
    Score,
    /// The opponent is still choosing.
    Waiting,
    /// The set is under review.
    Review,
    /// The lock-in is done: the match starts.
    Launch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Card {
    #[default]
    None,
    Intro { kind: CardKind, game_no: u8, score: [u8; 2], games: [Option<u16>; 5] },
    /// `won`: the site's count (None: not counted yet).
    Over { won: Option<bool>, score: [u8; 2], games: [Option<u16>; 5] },
}

/// The game being played in a set without the procedure's game number (pure, tested): the select's own count, but never
/// behind the site's score (`lad.wins`, its counted games). A new Direct session for the same set (the re-dial after a
/// drop between games) starts its own count at 0: set 13 (Dec 12) showed "GAME 1" in game 2 and covered the select.
pub fn set_game_no(on: &Online, lad: &Ladder) -> u8 {
    let site = u32::from(lad.wins[0]) + u32::from(lad.wins[1]) + 1;
    u8::try_from(on.game.saturating_add(1).max(site)).unwrap_or(u8::MAX)
}

/// The covering card. The set-over card names a winner only on the site's count (`Ladder.verdict`). A guided set's
/// card shows the site's procedure score and game (a stale state's score is the last counted one, never a projected
/// new one); a ladder set's the site's score and [`set_game_no`].
pub fn card(flow: Flow, lad: &Ladder, on: &Online, sh: &Shown, log: &SetLog, kind: Option<CardKind>) -> Card {
    if flow == Flow::Off {
        return Card::None;
    }
    if lad.phase == LP_OVER {
        // the site's winner only, never the score's (a counted forfeit can be 0-0)
        let won = if lad.verdict { lad.won } else { None };
        return Card::Over { won, score: lad.wins, games: log.games };
    }
    let Some(kind) = kind else { return Card::None };
    let (game_no, score) = if flow == Flow::Guided {
        (sh.0.game_no, sh.0.score)
    } else {
        (set_game_no(on, lad), lad.wins)
    };
    Card::Intro { kind, game_no, score, games: log.games }
}

/// The connection panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConnView {
    pub me_dropped: bool,
    pub secs: i16,
    /// The wait's whole length: here the seconds now; the layer replaces it with the first `secs` it saw for this wait.
    pub total: i16,
    /// "leaving forfeits the set": holding Z asks "Forfeit set?" in every set (`ladder_ranked`).
    pub forfeit_line: bool,
    /// Frames Z is held.
    pub hold: u16,
    /// The set waits for the site's word (`Ladder.site_word`: a forfeit, a claim, a game that may have decided it): the
    /// status says so instead of RECONNECTING; with the ladder's `secs` under 0 nothing is dialled (no clock).
    pub site_wait: bool,
}

/// The connection panel while a set waits for a dropped player: the procedure's wait (`PH_REJOIN`), else the
/// ladder's between-games wait (`LP_REJOIN`, who dropped not known). `secs` is the site's rejoin clock, -1 when the site
/// gives none (the layer then shows the game's re-dial, `Ladder.secs`).
pub fn conn(flow: Flow, on: &Online, lad: &Ladder, sh: &Shown) -> Option<ConnView> {
    if flow == Flow::Off {
        return None;
    }
    let p = &sh.0;
    let (me_dropped, secs) = if p.front != PF_OFF && p.phase == PH_REJOIN {
        // no rejoin clock from the site (-1, `ladder_proc::to_cell`): "no site timer", so the panel shows the game's
        // own re-dial (`conn::clock`), never 0:00 (Task 13's review, spec call 4)
        (p.rejoin_me, p.rejoin_secs.max(-1))
    } else if lad.phase == LP_REJOIN {
        // under 0: nothing is dialled (the site's word alone), so no clock, never 0:00
        (false, if lad.secs < 0 { -1 } else { lad.secs.min(i16::MAX as i32) as i16 })
    } else {
        return None;
    };
    let site_wait = lad.phase == LP_REJOIN && lad.site_word;
    Some(ConnView { me_dropped, secs, total: secs, forfeit_line: true, hold: on.z_hold, site_wait })
}

/// The set flow's one Z prompt (Task 14, audit #8): what the layer says Z does on the select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prompt {
    /// No set flow: the text panel's own prompts (Slippi's).
    None,
    /// HOLD Z TO LEAVE: in every set state (connecting, connected, the drop, the error). Mid-set a Z press is stripped
    /// (`slippi_css::mid_set_keys`), so "Press Z to cancel" was a wrong label.
    HoldZ,
    /// The hold completed: "Forfeit set?" with A forfeit, B back (`Ladder.confirm`).
    Forfeit,
}

impl Prompt {
    /// The table's words for the prompt (the question's answer line is `S::AForfeitBBack`).
    pub fn key(self) -> Option<S> {
        match self {
            Prompt::None => None,
            Prompt::HoldZ => Some(S::HoldZToLeave),
            Prompt::Forfeit => Some(S::ForfeitSet),
        }
    }
}

/// The prompt for a flow (pure): none outside the set flows, else HOLD Z TO LEAVE, or the question once the hold
/// completed.
pub fn prompt(flow: Flow, lad: &Ladder) -> Prompt {
    if flow == Flow::Off {
        Prompt::None
    } else if lad.confirm {
        Prompt::Forfeit
    } else {
        Prompt::HoldZ
    }
}

/// A set flow's connection error (Task 14, audit #13), drawn by the layer in the connection panel's look: the
/// session's words wrapped as Slippi's panel wraps them (`slippi_css::wrap_error`, at most four lines).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ErrView {
    pub lines: [Text<48>; 4],
    pub n: u8,
    /// Frames Z is held (the hold ring: hold Z still leaves the set).
    pub hold: u16,
}

/// The error while a set flow is on and the session is in `CONN_ERROR`; None otherwise (outside a set the error is
/// Slippi's text panel).
pub fn set_error(flow: Flow, on: &Online) -> Option<ErrView> {
    if flow == Flow::Off || on.conn != super::slippi_css::CONN_ERROR {
        return None;
    }
    let mut v = ErrView { hold: on.z_hold, ..Default::default() };
    for (k, l) in super::slippi_css::wrap_error(&on.error).into_iter().take(4).enumerate() {
        v.lines[k] = l.as_str().into();
        v.n = k as u8 + 1;
    }
    Some(v)
}

/// The scene under the set flow's layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetScreen { Css, Board, Card, Fight }

/// One drawn layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Top { None, Board, Css, Intro, Over, Conn, Plate }

/// The layers to draw, back to front (padded with `Top::None`). Off and the fight draw none (menus only). The set-over
/// card stands alone. The intro card covers any scene; the connection panel sits on the base layer (`conn` comes from
/// [`conn`], which also covers the drop in `PH_REJOIN`).
pub fn top(flow: Flow, screen: SetScreen, _sh: &Shown, card: &Card, conn: &Option<ConnView>) -> [Top; 3] {
    if flow == Flow::Off || screen == SetScreen::Fight {
        return [Top::None; 3];
    }
    let scr = screens(flow);
    let base = match card {
        Card::Over { .. } => return [Top::Over, Top::None, Top::None],
        Card::Intro { .. } => Top::Intro,
        Card::None if screen == SetScreen::Board && scr.board => Top::Board,
        Card::None if scr.plate => Top::Plate,
        Card::None if scr.stamps => Top::Css,
        Card::None => Top::None,
    };
    [base, if conn.is_some() { Top::Conn } else { Top::None }, Top::None]
}

/// The opponent's name for every set-flow piece: the site's display name, else the connect code, else OPPONENT.
pub fn opp_name(lad: &Ladder, on: &Online) -> Text<32> {
    if !lad.name.is_empty() {
        lad.name
    } else if !lad.code.is_empty() {
        lad.code.as_str().into()
    } else if !on.opp_code.is_empty() {
        on.opp_code
    } else {
        s(S::Opponent).into()
    }
}

/// At most `max_chars` characters and 32 bytes: a longer name is cut at a character boundary and ends with `ell`
/// (counted in both). A limit shorter than `ell` cuts with no ellipsis.
pub fn fit_name(name: &str, max_chars: usize, ell: &str) -> Text<32> {
    const CAP: usize = 32;
    // the byte offset after the first `n` characters
    let end = |n: usize| name.char_indices().nth(n).map_or(name.len(), |(i, _)| i);
    if name.chars().count() <= max_chars && name.len() <= CAP {
        return name.into();
    }
    let ell_chars = ell.chars().count();
    let (mut keep, ell) = if max_chars < ell_chars || ell.len() > CAP { (max_chars, "") } else { (max_chars - ell_chars, ell) };
    while keep > 0 && end(keep) + ell.len() > CAP {
        keep -= 1;
    }
    let mut out = String::with_capacity(CAP);
    out.push_str(&name[..end(keep)]);
    out.push_str(ell);
    out.as_str().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::setflow_opt::{opt_note, project, strike_proc};
    use super::super::slippi_css::{Online, ONLINE_STAGES, LP_OVER, LP_REJOIN};
    use super::super::slippi_proc::*;

    fn online() -> Online { Online::default() }
    fn shown(p: Proc) -> Shown { project(&p, &Optimism::default()) }
    fn strike_proc_left(left: u8, secs: i16) -> Proc { Proc { left, secs, set: 812, ..strike_proc() } }
    fn struck(p: &mut Proc, id: u16, by_me: bool) {
        let t = p.stages.iter_mut().find(|t| t.id == id).unwrap();
        t.look = TL_STRUCK; t.by_me = by_me;
    }

    #[test] fn set_log_orders_as_seen() {
        let mut l = SetLog::default();
        let p = Proc { set: 812, ..strike_proc() };
        log_observe(&mut l, &p);
        assert_eq!(l.n, 0); assert!(l.order_known);
        let mut q = Proc { rev: 11, ..p }; struck(&mut q, 32, true);
        log_observe(&mut l, &q);
        let mut r = Proc { rev: 12, ..q }; struck(&mut r, 3, false);
        log_observe(&mut l, &r);
        assert_eq!(l.n, 2);
        assert_eq!(&l.order[..2], &[(32, 0, PS_STRIKE), (3, 1, PS_STRIKE)]);
        assert!(l.order_known); assert_eq!(l.last_rev, 12);
    }
    #[test] fn set_log_mid_entry_uses_pool_order() {
        let mut l = SetLog::default();
        let mut p = Proc { set: 812, rev: 14, ..strike_proc() }; struck(&mut p, 28, true); struck(&mut p, 2, false);
        log_observe(&mut l, &p);
        assert_eq!(l.n, 2);
        assert_eq!(&l.order[..2], &[(2, 1, PS_STRIKE), (28, 0, PS_STRIKE)], "ONLINE_STAGES order");
        assert!(!l.order_known);
    }
    #[test] fn set_log_resets_on_new_set() {
        let mut l = SetLog::default();
        let mut p = Proc { set: 812, chosen: Some(31), ..strike_proc() }; struck(&mut p, 32, true);
        log_observe(&mut l, &p);
        assert_eq!((l.n, l.games[0]), (1, Some(31)));
        log_observe(&mut l, &Proc { set: 813, ..strike_proc() });
        assert_eq!((l.set, l.n), (813, 0)); assert_eq!(l.games, [None; 5]);
    }
    #[test] fn set_log_records_game_stage() {
        let mut l = SetLog::default();
        log_observe(&mut l, &Proc { set: 812, phase: PH_READY, step: PS_NONE, chosen: Some(8), game_no: 2, ..strike_proc() });
        assert_eq!(l.games[1], Some(8)); assert_eq!(l.games[0], None);
    }
    /// An undo, or the next game's fresh board: a logged tile the site no longer shows leaves the log.
    #[test] fn set_log_drops_what_the_site_dropped() {
        let mut l = SetLog::default();
        let p = Proc { set: 812, ..strike_proc() }; log_observe(&mut l, &p);
        let mut q = Proc { rev: 11, ..p }; struck(&mut q, 32, true); log_observe(&mut l, &q);
        log_observe(&mut l, &Proc { rev: 13, game_no: 2, ..p });
        assert_eq!(l.n, 0); assert!(l.order_known);
    }
    #[test] fn board_turn_and_timer() {
        let b = board(&shown(strike_proc_left(1, 24)), &Optimism::default(), &SetLog::default(), 0);
        assert!(b.mine); assert_eq!((b.turn, b.left, b.secs), (S::YourStrike, 1, 24));
        let t = board(&shown(Proc { mine: false, ..strike_proc_left(2, 17) }), &Optimism::default(), &SetLog::default(), 0);
        assert_eq!(t.turn, S::IsStriking);
        let g2 = board(&shown(Proc { game_no: 2, step: PS_PICK, ..strike_proc_left(1, 28) }), &Optimism::default(), &SetLog::default(), 0);
        assert_eq!(g2.turn, S::YourPick);
        assert_eq!(g2.game_no, 2);
        assert!(!b.time_up);
    }
    #[test] fn board_missed_and_time_up() {
        let b = board(&shown(Proc { missed: [1, 0], secs: 0, ..strike_proc_left(1, 0) }), &Optimism::default(), &SetLog::default(), 0);
        assert_eq!(b.missed, [1, 0]); assert!(b.time_up, "0:00 is shown as time up, never a frozen timer");
        let paused = board(&shown(strike_proc_left(1, -1)), &Optimism::default(), &SetLog::default(), 0);
        assert!(!paused.time_up, "no clock is not time up");
    }
    #[test] fn one_name_and_fit() {
        let lad = Ladder { on: true, name: "Kestrel".into(), code: "KEST#123".into(), ..Default::default() };
        assert_eq!(opp_name(&lad, &online()).as_str(), "Kestrel");
        assert_eq!(opp_name(&Ladder { name: "".into(), ..lad }, &online()).as_str(), "KEST#123");
        assert_eq!(opp_name(&Ladder::default(), &online()).as_str(), s(S::Opponent));
        assert_eq!(fit_name("Averyveryverylongtagname", 12, "…").as_str(), "Averyveryve…");
        assert_eq!(fit_name("Averyveryverylongtagname", 12, "...").as_str(), "Averyvery...");
        assert_eq!(fit_name("Zest", 12, "…").as_str(), "Zest");
        assert_eq!(fit_name("Averyvery", 2, "...").as_str(), "Av", "a limit under the ellipsis: no ellipsis, never longer");
        // multi-byte: 12 three-byte characters are 36 bytes, over Text<32>: cut with the ellipsis visible
        let cjk = "漢字漢字漢字漢字漢字漢字";
        let f = fit_name(cjk, 12, "…");
        assert!(f.as_str().ends_with('…') && f.as_str().len() <= 32 && f.as_str().chars().count() <= 12, "{f}");
        assert_eq!(f.as_str(), "漢字漢字漢字漢字漢…");
    }
    #[test] fn board_lays_out_n_tiles() {
        let b = board(&shown(strike_proc()), &Optimism::default(), &SetLog::default(), 0);
        assert_eq!(b.n, 6);
        let ids: Vec<u16> = b.tiles[..b.n].iter().map(|t| t.id).collect();
        assert_eq!(ids, ONLINE_STAGES.to_vec());
        let mut p = strike_proc(); p.stages[1].look = TL_OUT;
        let b = board(&shown(p), &Optimism::default(), &SetLog::default(), 1);
        assert_eq!(b.n, 5);
        assert!(b.tiles[..b.n].iter().all(|t| t.id != 3), "TL_OUT tiles are not laid out");
        assert_eq!(b.hovered, 8, "hover counts laid-out tiles");
        assert!(b.tiles[1].hover_me && !b.tiles[0].hover_me);
    }
    /// The pending look and a rollback's shake reach the tiles.
    #[test] fn board_pending_and_shake() {
        let p = strike_proc(); let mut o = Optimism::default();
        opt_note(&mut o, ProcReq::Stage { id: 31 }, &p);
        let b = board(&project(&p, &o), &o, &SetLog::default(), 0);
        let t = b.tiles.iter().find(|t| t.id == 31).unwrap();
        assert!(t.pending && t.by_me && t.look == TL_STRUCK);
        let rolled = Optimism { shake: 9, shake_id: 32, ..Optimism::default() };
        let b = board(&shown(p), &rolled, &SetLog::default(), 0);
        assert_eq!(b.tiles.iter().find(|t| t.id == 32).unwrap().shake, 9);
        assert_eq!(b.tiles.iter().find(|t| t.id == 31).unwrap().shake, 0);
    }
    #[test] fn stamps() {
        // guided
        let decl = Proc { step: PS_CHAR, ..strike_proc() };
        let c = css(Flow::Guided, &online(), &shown(Proc { my_char: Some(20), mine: false, ..decl }), false);
        assert_eq!(c.stamps, [Stamp::Locked { pending: false }, Stamp::Choosing]);
        let mut o = Optimism::default(); opt_note(&mut o, ProcReq::Declare { ck: 20, color: 1 }, &decl);
        let c = css(Flow::Guided, &online(), &project(&decl, &o), true);
        assert_eq!(c.stamps, [Stamp::Locked { pending: true }, Stamp::Choosing]); assert!(c.asking);
        assert_eq!(css(Flow::Guided, &online(), &shown(decl), false).stamps[0], Stamp::Choosing);
        let theirs = Proc { my_char: Some(20), opp_char: Some(2), ..decl };
        assert_eq!(css(Flow::Guided, &online(), &shown(theirs), false).stamps[1], Stamp::Locked { pending: false });
        // the opponent's blind pick (hidden): the character step moved on without waiting on them
        let past = Proc { step: PS_STRIKE, my_char: Some(20), opp_char: None, ..decl };
        assert_eq!(css(Flow::Guided, &online(), &shown(past), false).stamps[1], Stamp::Locked { pending: false });
        // my optimistic declaration is not the site's: the opponent stays Choosing while the step is still on
        let opt_past = Proc { step: PS_STRIKE, ..decl };
        assert_eq!(css(Flow::Guided, &online(), &shown(opt_past), false).stamps[1], Stamp::Choosing);
        // ladder
        let lad = Online { lock: Some((20, 1)), ..online() };
        assert_eq!(css(Flow::Ladder, &lad, &shown(Proc::default()), false).stamps, [Stamp::Locked { pending: true }, Stamp::Choosing]);
        let sent = Online { lock: Some((20, 1)), local_ready: true, ..online() };
        assert_eq!(css(Flow::Ladder, &sent, &shown(Proc::default()), false).stamps[0], Stamp::Locked { pending: false });
        assert_eq!(css(Flow::Ladder, &Online { remote_ready: true, ..online() }, &shown(Proc::default()), false).stamps, [Stamp::Choosing, Stamp::Locked { pending: false }]);
        assert_eq!(css(Flow::Ladder, &Online { theirs_in: true, ..online() }, &shown(Proc::default()), false).stamps[1], Stamp::Locked { pending: false });
        assert_eq!(css(Flow::Off, &sent, &shown(Proc::default()), false).stamps, [Stamp::None, Stamp::None]);
    }
    #[test] fn over_card_waits_for_verdict() {
        let over = Ladder { on: true, phase: LP_OVER, wins: [2, 1], verdict: false, ..Default::default() };
        assert!(matches!(card(Flow::Guided, &over, &online(), &shown(Proc::default()), &SetLog::default(), None), Card::Over { won: None, .. }));
        let counted = Ladder { verdict: true, won: Some(true), ..over };
        assert!(matches!(card(Flow::Guided, &counted, &online(), &shown(Proc::default()), &SetLog::default(), None), Card::Over { won: Some(true), .. }));
        let lost = Ladder { wins: [0, 2], won: Some(false), ..counted };
        assert!(matches!(card(Flow::Ladder, &lost, &online(), &shown(Proc::default()), &SetLog::default(), None), Card::Over { won: Some(false), score: [0, 2], .. }));
        // a counted forfeit: the site's winner, whatever the score says
        let forfeit = Ladder { wins: [0, 0], won: Some(true), ..counted };
        assert!(matches!(card(Flow::Guided, &forfeit, &online(), &shown(Proc::default()), &SetLog::default(), None), Card::Over { won: Some(true), score: [0, 0], .. }));
        assert!(matches!(card(Flow::Guided, &Ladder { verdict: false, ..forfeit }, &online(), &shown(Proc::default()), &SetLog::default(), None), Card::Over { won: None, .. }), "no count: no winner");
    }
    #[test] fn intro_score_is_sites() {
        let lad = Ladder { on: true, mid_set: true, wins: [2, 0], ..Default::default() };
        let p = Proc { front: PF_GUIDED, game_no: 2, score: [1, 0], ..Default::default() };
        let mut log = SetLog::default(); log.games[0] = Some(31);
        assert_eq!(card(Flow::Guided, &lad, &online(), &shown(p), &log, Some(CardKind::Score)),
            Card::Intro { kind: CardKind::Score, game_no: 2, score: [1, 0], games: [Some(31), None, None, None, None] });
        assert_eq!(card(Flow::Guided, &lad, &online(), &shown(p), &log, None), Card::None);
        // the stale PF_PENDING state between games: its score is the last counted one, never the tally's new one
        let stale = Proc { front: PF_PENDING, ..p };
        assert!(matches!(card(Flow::Guided, &lad, &online(), &shown(stale), &log, Some(CardKind::Counting)),
            Card::Intro { kind: CardKind::Counting, score: [1, 0], .. }));
        // a ladder set: the game number from the link's game count, never behind the site's score; the score the site's
        let lad = Ladder { wins: [1, 0], ..lad };
        let on = Online { game: 1, ..online() };
        assert!(matches!(card(Flow::Ladder, &lad, &on, &shown(Proc::default()), &log, Some(CardKind::Score)),
            Card::Intro { kind: CardKind::Score, game_no: 2, score: [1, 0], .. }));
        // set 13: a re-dial's new session counts 0: still game 2
        assert!(matches!(card(Flow::Ladder, &lad, &online(), &shown(Proc::default()), &log, Some(CardKind::Score)),
            Card::Intro { game_no: 2, score: [1, 0], .. }));
        assert_eq!(set_game_no(&Online { game: 2, ..online() }, &lad), 3, "a game ended here, not counted yet: the select's count leads");
    }
    #[test] fn conn_panel() {
        let lad = Ladder { on: true, mid_set: true, ..Default::default() };
        let on = Online { z_hold: 30, ..online() };
        let rj = Proc { front: PF_GUIDED, phase: PH_REJOIN, rejoin_me: false, rejoin_secs: 12, ..Default::default() };
        assert_eq!(conn(Flow::Guided, &on, &lad, &shown(rj)),
            Some(ConnView { me_dropped: false, secs: 12, total: 12, forfeit_line: true, hold: 30, site_wait: false }));
        assert!(conn(Flow::Guided, &on, &lad, &shown(Proc { rejoin_me: true, ..rj })).unwrap().me_dropped);
        let lrj = Ladder { phase: LP_REJOIN, secs: 45, ..lad };
        let c = conn(Flow::Ladder, &on, &lrj, &shown(Proc::default())).unwrap();
        assert_eq!((c.secs, c.forfeit_line, c.me_dropped), (45, true, false));
        assert_eq!(conn(Flow::Guided, &on, &lad, &shown(Proc { front: PF_GUIDED, ..Default::default() })), None, "no drop");
        assert_eq!(conn(Flow::Off, &on, &lrj, &shown(rj)), None);
        assert!(!c.site_wait);
    }
    /// rust-port 407d01698: a forfeit, a claim or a last game waits for the site's word (`Ladder.site_word`); with
    /// `secs` under 0 nothing is dialled, so the panel has no clock (never 0:00) and says it waits for the site.
    #[test] fn conn_waits_for_the_site() {
        let on = online();
        let lad = Ladder { on: true, mid_set: false, phase: LP_REJOIN, secs: -1, site_word: true, ..Default::default() };
        let c = conn(Flow::Ladder, &on, &lad, &shown(Proc::default())).unwrap();
        assert_eq!((c.secs, c.total, c.site_wait), (-1, -1, true));
        // a G07 wait still dialling: the clock stays, and the status still says it waits for the site
        let dial = Ladder { secs: 30, ..lad };
        let c = conn(Flow::Ladder, &on, &dial, &shown(Proc::default())).unwrap();
        assert_eq!((c.secs, c.site_wait), (30, true));
        // a plain drop: no site wait
        let drop = Ladder { site_word: false, secs: 30, ..lad };
        assert!(!conn(Flow::Ladder, &on, &drop, &shown(Proc::default())).unwrap().site_wait);
    }
    /// Task 13's review (spec call 4): a guided drop the site gives no rejoin clock for reports "no site timer" (-1),
    /// never 0, so the panel shows the game's own re-dial (`conn::clock`) and not 0:00.
    #[test] fn conn_without_a_site_timer() {
        let lad = Ladder { on: true, mid_set: true, phase: LP_REJOIN, secs: 20, ..Default::default() };
        let rj = Proc { front: PF_GUIDED, phase: PH_REJOIN, rejoin_secs: -1, ..Default::default() };
        let c = conn(Flow::Guided, &online(), &lad, &shown(rj)).unwrap();
        assert_eq!((c.secs, c.total), (-1, -1));
        assert_eq!(conn(Flow::Guided, &online(), &lad, &shown(Proc { rejoin_secs: -7, ..rj })).unwrap().secs, -1);
        assert_eq!(conn(Flow::Guided, &online(), &lad, &shown(Proc { rejoin_secs: 0, ..rj })).unwrap().secs, 0, "the site's clock ran out");
    }
    #[test] fn strip_score_source() {
        let lad = Ladder { on: true, mid_set: true, wins: [2, 0], event: "Winners R2".into(), name: "Kestrel".into(), ..Default::default() };
        let g = Proc { front: PF_GUIDED, game_no: 2, best_of: 3, score: [1, 0], ..Default::default() };
        let st = strip(&lad, &shown(g), "Zest");
        assert_eq!((st.head_event.as_str(), st.best_of, st.game_no, st.me.as_str(), st.opp.as_str(), st.score), ("Winners R2", 3, 2, "Zest", "Kestrel", [1, 0]));
        assert_eq!(strip(&lad, &shown(Proc::default()), "Zest").score, [2, 0]);
        // the stale PF_PENDING state between games: the procedure's score, as the card shows
        assert_eq!(strip(&lad, &shown(Proc { front: PF_PENDING, ..g }), "Zest").score, [1, 0]);
    }
    fn top_conn(flow: Flow) -> Option<ConnView> {
        let on = Online { z_hold: 0, ..online() };
        let rj = Proc { front: PF_GUIDED, phase: PH_REJOIN, rejoin_secs: 12, ..Default::default() };
        conn(flow, &on, &Ladder::default(), &shown(rj))
    }
    fn intro() -> Card { Card::Intro { kind: CardKind::Score, game_no: 2, score: [1, 0], games: [None; 5] } }
    #[test] fn conn_over_board() {
        let sh = shown(Proc::default());
        let c = top_conn(Flow::Guided);
        assert!(c.is_some());
        assert_eq!(top(Flow::Guided, SetScreen::Board, &sh, &Card::None, &c), [Top::Board, Top::Conn, Top::None]);
        assert_eq!(top(Flow::Guided, SetScreen::Board, &sh, &Card::None, &None), [Top::Board, Top::None, Top::None]);
    }
    #[test] fn card_covers() {
        let sh = shown(Proc::default());
        for scr in [SetScreen::Css, SetScreen::Board, SetScreen::Card] {
            assert_eq!(top(Flow::Guided, scr, &sh, &intro(), &None), [Top::Intro, Top::None, Top::None], "{scr:?}");
        }
        let c = top_conn(Flow::Guided);
        assert_eq!(top(Flow::Guided, SetScreen::Card, &sh, &intro(), &c), [Top::Intro, Top::Conn, Top::None]);
    }
    #[test] fn over_alone() {
        let sh = shown(Proc::default());
        let over = Card::Over { won: Some(true), score: [2, 0], games: [None; 5] };
        let c = top_conn(Flow::Guided);
        assert_eq!(top(Flow::Guided, SetScreen::Card, &sh, &over, &c), [Top::Over, Top::None, Top::None]);
        assert_eq!(top(Flow::Ladder, SetScreen::Css, &sh, &over, &None), [Top::Over, Top::None, Top::None]);
    }
    #[test] fn fallback_plate() {
        let sh = shown(Proc::default());
        assert_eq!(top(Flow::Fallback, SetScreen::Css, &sh, &Card::None, &None), [Top::Plate, Top::None, Top::None]);
        assert_eq!(top(Flow::Guided, SetScreen::Css, &sh, &Card::None, &None), [Top::Css, Top::None, Top::None]);
        // no board in a flow without one: the CSS layer, not the board
        assert_eq!(top(Flow::Ladder, SetScreen::Board, &sh, &Card::None, &None), [Top::Css, Top::None, Top::None]);
    }
    #[test] fn off_draws_nothing() {
        let sh = shown(Proc::default());
        let c = top_conn(Flow::Guided);
        for scr in [SetScreen::Css, SetScreen::Board, SetScreen::Card, SetScreen::Fight] {
            assert_eq!(top(Flow::Off, scr, &sh, &intro(), &c), [Top::None; 3], "{scr:?}");
        }
        assert_eq!(top(Flow::Guided, SetScreen::Fight, &sh, &intro(), &c), [Top::None; 3], "menus only");
    }
}
