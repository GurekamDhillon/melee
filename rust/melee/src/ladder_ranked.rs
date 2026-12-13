//! Slippi's Ranked row is our ladder (docs/rust-port/notes/ladder-client.md, part 2b; owner's design, Dec 6). The
//! game-thread side: the online menu's ladder row, the ladder's panel on Slippi's online select, the found moment and
//! the connect over Slippi Direct, the set's score between games, and the queue going on while the player plays
//! another online mode or practises. The ladder thread (ladder_client.rs) owns every network call; this reads its last
//! view (`ladder_client::last_view`, never waiting) once per tick, outside online fights.
//!
//! - **The row** opens the gate on the online menu (ladder-flow-proposal, owner Dec 6): signed out, "Sign in on your
//!   browser" with 3:00 to go (B cancels, A01); then the account check; then the select with Melee's confirm sound. A
//!   fault goes back to the online menu with Melee's error sound and its reason in the row's description bar (the code
//!   in the log and the F1 Status). Slippi's ranked matchmaking is never started (`slippi_online::take_pick`).
//! - **The panel** is Slippi's own (`slippi_css::panel_lines`): "Searching for opponent" with the time in the queue,
//!   "Waiting on" the opponent with the ready check's time left, "Found:" and the opponent's name and code where
//!   Slippi shows "Playing:", then the set's games over Slippi Direct with the score by the header. Start queues
//!   on the idle select, Z leaves the queue, B leaves the search and the select.
//! - **A pairing never interrupts a game.** On another mode's select, linked to an opponent, the ladder thread's polls
//!   say busy, so the site's ready check waits (up to 3 minutes) and the ticker shows the match waiting; once that
//!   select is free (the game over, back on it idle or searching) the ladder takes over. In an offline fight the
//!   ticker counts down and the player leaves at the end of the current stock or after [`NOTICE_FRAMES`].
//! - **The set** is played as a Direct set; its score and its end are the SITE's (its upload and queue answers,
//!   `ladder_client::site_says`), never counted here: when the site says the set is over, the online menu on the
//!   ladder row, and the matched strip is gone. Every game of a ladder set is on a random legal stage. Hold Z asks
//!   "Forfeit set?". A game lost to a drop waits up to 2:00 for the next one (the set's select dials again), else the
//!   set is forfeited (G04). The set's end is the set-over screen: the result and the site's word.
//!
//! Nothing here runs during an online fight.

use super::RetailPlay;
use crate::ladder_client::{self as lc, Acct, Cmd, Fight, Queue};
use melee_modes::tu::slippi_css as sc;
use melee_modes::tu::slippi_online as so;
use std::cell::RefCell;

/// The found moment on the select before the connect (Slippi's found state shows a moment before the link).
pub const FOUND_FRAMES: u32 = 90;
/// An offline fight's notice before the player is taken to the ladder's select (10 s).
pub const NOTICE_FRAMES: u32 = 600;
/// The "Opponent left" note after a pairing was dropped at its deadline (5 s).
pub const EXPIRED_FRAMES: u32 = 300;
/// A local request (Start / Z on the select) keeps its state this long, or until the ladder thread's view changes.
pub const HOLD_FRAMES: u32 = 180;

/// The queue state's kind (for the edges).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Idle,
    Queued,
    Waiting,
    Matched,
    Cooldown,
}

pub fn kind_of(q: &Queue) -> Kind {
    match q {
        Queue::Idle => Kind::Idle,
        Queue::Queued { .. } => Kind::Queued,
        Queue::Waiting(_) => Kind::Waiting,
        Queue::Matched(_) => Kind::Matched,
        Queue::Cooldown { .. } => Kind::Cooldown,
    }
}

/// The gate's account check gives up after this long (10 s; N01).
pub const GATE_CHECK_FRAMES: u32 = 600;
/// "Signed in as" stays this long before the select (1 s).
pub const GATE_OK_FRAMES: u32 = 60;
/// The set's connect gives up after this long (60 s; C01).
pub const CONNECT_FRAMES: u32 = 3600;
/// The between-games wait for a player who dropped (2:00; the site's `rejoin.until` wins when it has one).
pub const REJOIN_SECS: i64 = 120;
/// The set-over screen leaves by itself this long after the site's final word (4 s). While the site says `Pending` it
/// asks again every [`OVER_ASK_FRAMES`], up to [`OVER_MAX_FRAMES`] (15 s): then, after a played-out game, the set's
/// select dials the opponent again (the site still holds the set: it decides, never this client's count).
pub const OVER_FRAMES: u32 = 240;
pub const OVER_MAX_FRAMES: u32 = 900;
pub const OVER_ASK_FRAMES: u32 = 120;
/// What the set's select says while the site's word on the set's end is awaited (a forfeit, a claim, a last game).
pub const WAITING_FOR_SITE: &str = "Waiting for the site";
/// The forfeit claim goes again this often while the site holds the set after the wait ran out (seconds).
pub const CLAIM_SECS: i64 = 15;
/// A forfeit the site has not answered goes again this often (10 s); with no word after [`LEAVE_MAX_FRAMES`] (60 s)
/// the select leaves for the online menu without a set-over screen.
pub const LEAVE_RESEND_FRAMES: u32 = 600;
pub const LEAVE_MAX_FRAMES: u32 = 3600;

/// The gate on the online menu: the view's gate answer count when it began, its frames, the account check's frames,
/// and the "Signed in as" frames.
#[derive(Default, Clone, Copy)]
struct GateSt {
    seq0: u32,
    check: u32,
    ok: u32,
}

/// The between-games wait: the deadline (unix seconds), why, the dial done.
#[derive(Clone, Copy)]
struct RejoinSt {
    set: i64,
    until: i64,
    why: lc::Fault,
    dialled: bool,
    retry: u32,
    /// The wait ran out with the site still holding the set: the forfeit claim's last send (unix seconds). The set
    /// waits for the site's word (and still dials: the opponent may yet come back).
    claim_at: Option<i64>,
}

/// "Forfeit set?" answered A: the forfeit sent, the site's word awaited (frames so far).
#[derive(Clone, Copy)]
struct LeavingSt {
    set: i64,
    frames: u32,
}

/// The set-over screen: the set, its frames, the frames since the site's word, the note (G04, G05, U01, U02).
#[derive(Clone, Copy)]
struct OverSt {
    set: i64,
    frames: u32,
    word_at: Option<u32>,
    note: Option<lc::Fault>,
    tally: [i64; 2],
    opp: [u8; 32],
}

#[derive(Default)]
struct St {
    gate: Option<GateSt>,
    rejoin: Option<RejoinSt>,
    leaving: Option<LeavingSt>,
    over: Option<OverSt>,
    /// The last fault shown (the select's error panel shows each once).
    fault_seen: u32,
    /// Frames the set's connect has been searching (C01).
    connecting: u32,
    /// The set's connect never linked (C01): it dials again while the site holds the set ([`redial_step`]).
    redial: Option<Redial>,
    /// A local request's state is kept (frames left) while the view still shows `hold_from`.
    hold: u32,
    hold_from: Kind,
    /// The found moment: the set and its frames so far.
    found: Option<(i64, u32)>,
    /// After the connect: the Direct select searches as soon as it is up.
    autosearch: bool,
    /// Frames left of the "Opponent left" note.
    expired: u32,
    prev: Kind,
    /// An offline fight's notice: frames so far and the stocks when it began.
    notice: Option<(u32, [i32; 4])>,
    busy: bool,
    /// The bracket procedure's host side (G2-G8).
    proc: ProcSt,
    /// The set whose Direct link was up on its select (a drop from it starts the between-games wait; 0: none). Its id,
    /// so a mark never carries into another set (review).
    set_linked: i64,
    /// The event of the set being played (kept for its set-over screen's header), and the set-over screen's.
    set_event: Option<(i64, String)>,
    over_event: String,
    /// A ladder set's stage rule on this side (ladder_pick.rs): the lock-in's stage, the pick screen.
    pick: crate::ladder_pick::PickSt,
    /// The set being played here and the most games its select has counted (`set_place`).
    set_place: Option<(i64, u32)>,
}

/// The bracket procedure's host side (scratch/bracket-strikes-plan.md G2-G8): what this side asked and has not seen
/// answered, the declared colour, the last state for its notes, B8's Keep.
#[derive(Default)]
struct ProcSt {
    /// A move sent on this revision (frames since): the select's request is pending until the revision moves on.
    sent: Option<(u32, u32)>,
    /// The colour this player declared with, for that game.
    color: Option<(u8, u8)>,
    /// The last state seen (notes) and the current note: kind, this player's, frames left.
    prev: Option<crate::ladder_proc::ProcState>,
    note: (u8, bool, u16),
    /// Frames the set's Direct link has been up with no hello from the peer (a stock peer after `HELLO_FRAMES`).
    linked: u32,
    /// Frames a procedure set waited for the site's first state.
    unread: u32,
    /// B8: the game whose chooser's stage this player keeps (its Keep goes once the site offers it), and the game the
    /// held lock-in was let go for.
    keep_game: Option<u8>,
    released: Option<u8>,
    /// The last front logged.
    front: u8,
    /// The `ready` this side locked in for ([`Lock`]). Once that game was played out (a winner), every state of the
    /// site for that game number is stale until the site's next game comes, whatever its revision (Dec 8: the site
    /// bumped game 1's `ready` to rev 11 before it counted game 1, and both sides locked that in as game 2); a lock-in
    /// that never reached a match (the link dropped), or a game with no winner (a desync or a drop, which Slippi
    /// replays), is not, so the same game locks in again. Kept while the set is followed and across a brief `!has`.
    locked: Option<Lock>,
    /// The lock-in is held for the site's word on a game that may have decided the set (logged on change), and for
    /// how long so far.
    site_wait: bool,
    site_wait_frames: u32,
    /// The game the READY cue was lit for ([`key_ready`]).
    cue_key: Option<CueKey>,
}

/// A lock-in on the bracket procedure's `ready`: the set, the revision and game number it was made on, and
/// `lc::games_ended()` then. `carried`: made in the window before a relaunch ([`LOCK_ENV`]), with whether the game
/// played on it had a winner (its game ended in that window, so `ended` is -1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lock {
    pub set: i64,
    pub rev: u32,
    pub game: u8,
    pub ended: i64,
    pub carried_won: Option<bool>,
}

/// A relaunched select (`MELEE_SLIPPI_INPROCESS=0`) carries the last lock-in, `set:rev:game:won`, so the `ready` just
/// played is not locked in again before the site moves on to the next game (browser.rs `slippi_set_back`).
pub const LOCK_ENV: &str = "MELEE_SLIPPI_PROC_LOCKED";
static LAST_LOCK: std::sync::Mutex<Option<(i64, u32, u8)>> = std::sync::Mutex::new(None);

/// [`LOCK_ENV`]'s value for the relaunch: the last lock-in made in this window and whether the last game here had a
/// winner (None: none).
/// The match process of a relaunched select (`MELEE_SLIPPI_INPROCESS=0`) never locks in itself: it passes on the lock
/// it was started with, with its own game's winner.
pub fn last_lock_env() -> Option<String> {
    let own = LAST_LOCK.lock().ok().and_then(|g| *g);
    own.or_else(|| carried_lock().map(|c| (c.set, c.rev, c.game))).map(|(s, r, g)| format!("{s}:{r}:{g}:{}", u8::from(lc::last_game_won())))
}

/// [`LOCK_ENV`] read (pure, tested): `set:rev:game:won`; anything else (an older build's `set:rev`) is none.
pub fn parse_lock_env(v: &str) -> Option<Lock> {
    let f: Vec<&str> = v.split(':').collect();
    if f.len() != 4 {
        return None;
    }
    Some(Lock { set: f[0].parse().ok()?, rev: f[1].parse().ok()?, game: f[2].parse().ok()?, ended: -1, carried_won: Some(f[3] == "1") })
}

fn carried_lock() -> Option<Lock> {
    static C: std::sync::OnceLock<Option<Lock>> = std::sync::OnceLock::new();
    *C.get_or_init(|| parse_lock_env(&std::env::var(LOCK_ENV).ok()?))
}

fn note_locked(ps: &mut ProcSt, set: i64, rev: u32, game: u8) {
    // the same lock-in seen again: kept, unless a game ended since or it was carried (a replayed game locked in again
    // on the same revision is a new lock-in: its own game's winner counts)
    if ps.locked.is_some_and(|l| l.set == set && l.rev == rev && l.carried_won.is_none() && l.ended == i64::from(lc::games_ended())) {
        return;
    }
    log(&format!("procedure: set {set} rev {rev}: locked in (game {game})"));
    ps.locked = Some(Lock { set, rev, game, ended: i64::from(lc::games_ended()), carried_won: None });
    if let Ok(mut g) = LAST_LOCK.lock() {
        *g = Some((set, rev, game));
    }
}

/// A procedure set's link is up this long with no hello from the peer: a stock Slippi peer (1 s).
pub const HELLO_FRAMES: u32 = 60;
/// A procedure set's first state is awaited this long before the select falls back to the set page (10 s).
pub const UNREAD_FRAMES: u32 = 600;
/// A move's answer is awaited this long before the select may send again (5 s).
pub const SENT_FRAMES: u32 = 300;

thread_local! {
    static ST: RefCell<St> = RefCell::new(St::default());
}

/// What the Ladder row does for an account state (pure, tested): the browser only when signed out; with an account
/// held the select opens at once (a pick while the sign-in is still on waits for it, it never starts another).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowPick {
    SignIn,
    Open,
    Wait,
}

pub fn row_pick(a: &Acct) -> RowPick {
    match a {
        Acct::SignedIn { .. } => RowPick::Open,
        Acct::SigningIn | Acct::NotSetUp => RowPick::Wait,
        Acct::SignedOut => RowPick::SignIn,
    }
}

/// The ladder select's phase and timer for a queue state (pure, tested): `(phase, secs, conn)`. A matched state on
/// the ladder's select is the found moment (the set itself is played on the Direct select).
pub fn panel_state(q: &Queue, now: i64) -> (u8, i32, u8) {
    match q {
        Queue::Queued { joined_at } => (sc::LP_SEARCHING, (now - joined_at).clamp(0, 99 * 60) as i32, sc::CONN_MATCHMAKING),
        Queue::Waiting(w) => (sc::LP_WAITING, (w.until - now).clamp(0, 99 * 60) as i32, sc::CONN_OPPONENT_CONNECTING),
        Queue::Matched(_) => (sc::LP_FOUND, 0, sc::CONN_OPPONENT_CONNECTING),
        Queue::Idle | Queue::Cooldown { .. } => (sc::LP_IDLE, 0, sc::CONN_IDLE),
    }
}

/// Another mode's select is linked to an opponent (pure, tested): the player is in another online game, which a
/// pairing must not interrupt.
pub fn busy_on(on_css: bool, mode: i32, conn: u8, in_ladder_set: bool) -> bool {
    on_css && mode != so::MODE_RANKED && !in_ladder_set && matches!(conn, sc::CONN_OPPONENT_CONNECTING | sc::CONN_SUCCESS)
}

/// An offline fight's notice is over (pure, tested): its time is up, or a stock was lost since it began.
pub fn notice_due(frames: u32, at_start: [i32; 4], now: [i32; 4]) -> bool {
    frames >= NOTICE_FRAMES || at_start.iter().zip(now.iter()).any(|(a, b)| *a > 0 && b < a)
}

/// Who shows a bracket set's procedure (scratch/bracket-strikes-plan.md G1; the site's docs/set-procedure.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcFront {
    /// A ladder set, or a set with no procedure: today's flow.
    Off,
    /// Both players on our build and the site hands the step to the game: declare on the select, strike on the stage
    /// select, lock in by itself.
    Guided,
    /// The set page runs the procedure (a stock Slippi peer, or a step the game cannot show): today's Direct flow, the
    /// site's stage applied by itself.
    Fallback,
}

/// The front for a set (pure, tested): `matched_has_procedure` the queue's `procedure` on a bracket set; `site_front`
/// the procedure state's `front` (`None`: not read yet); `peer_ours` the Direct peer's hello announced
/// `FEAT_STRIKES | FEAT_DECLARE` (`Client::peer_is_ours`). Guided only when both say so.
pub fn proc_front(matched_has_procedure: bool, site_front: Option<&str>, peer_ours: bool) -> ProcFront {
    match (matched_has_procedure, site_front) {
        (false, _) => ProcFront::Off,
        (true, Some("game")) if peer_ours => ProcFront::Guided,
        (true, _) => ProcFront::Fallback,
    }
}

/// The opponent's name and code of a waiting or matched state.
fn opponent(q: &Queue) -> Option<(String, String, Option<String>)> {
    match q {
        Queue::Waiting(w) => Some((w.opponent.clone(), w.opponent_code.clone(), None)),
        Queue::Matched(m) => Some((m.opponent.clone(), m.opponent_code.clone(), m.event.clone())),
        _ => None,
    }
}

fn stocks() -> [i32; 4] {
    let mut s = [0; 4];
    for (i, v) in s.iter_mut().enumerate() {
        *v = unsafe { melee_fighter::tu::player::Player_GetStocks(i as i32) };
    }
    s
}

fn log(m: &str) {
    eprintln!("ladder: {m}");
}

/// The online select is on screen (`slippi_css::active`; in tests, the e2e harness's screens).
fn css_up() -> bool {
    #[cfg(test)]
    if let Some((css, _)) = e2e::screens() {
        return css && so::enabled();
    }
    sc::active()
}

/// The online stage select is on screen (`slippi_css::on_sss`; in tests, the e2e harness's screens).
fn sss_up() -> bool {
    #[cfg(test)]
    if let Some((_, sss)) = e2e::screens() {
        return sss && so::enabled();
    }
    sc::on_sss()
}

impl RetailPlay {
    /// What is on for the ladder: an online fight (a session's match), an offline one (training, a CPU), or neither.
    pub(super) fn ladder_fight(&self) -> Fight {
        if !matches!(self.cur.1 as u32, melee_types::GS_VS | 3) {
            Fight::None
        } else if self.net.is_some() || self.sync.is_some() || self.feed.is_some() {
            // not `rollback_mode`: with the online menus it is on from the boot (slippi_link::inprocess), CPU and
            // training fights included; an online match (in-process too) always has its `net`
            Fight::Online
        } else {
            Fight::Offline
        }
    }

    /// Once per tick, after the frame. `fight`: what is on (nothing runs in an online fight). Returns the offline
    /// fight's notice for the ticker.
    pub(super) fn ladder_ranked_tick(&mut self, fight: Fight) -> Option<String> {
        let _s = melee_engine::arena::SysScope::enter();
        // (tests: ladder_ranked_e2e.rs runs it with no engine; nothing it reaches there switches a scene)
        #[cfg(test)]
        let no_engine = self.e.is_none() && e2e::screens().is_none();
        #[cfg(not(test))]
        let no_engine = self.e.is_none();
        if fight == Fight::Online || no_engine {
            return None;
        }
        let v = lc::last_view();
        let now = crate::ladder_auth::now_unix();
        use std::sync::atomic::Ordering::Relaxed;
        so::LADDER_ON.store(so::enabled() && !matches!(v.acct, Acct::NotSetUp), Relaxed);
        so::LADDER_SIGNED_IN.store(matches!(v.acct, Acct::SignedIn { .. }), Relaxed);
        let kind = kind_of(&v.queue);
        let on_menu = self.cur.0 as u32 == melee_types::GM_MENU;
        let on_css = css_up();
        let (mode, conn) = sc::with(|o| (o.mode, o.conn));
        let mut st = ST.with(|s| std::mem::take(&mut *s.borrow_mut()));
        let mut open = false;

        // the ladder row's pick: the gate (the browser sign-in when signed out, the account check), then the select;
        // the select never queues by itself (Start does, owner Dec 6)
        match so::take_ranked() {
            so::RANKED_GATE => {
                match row_pick(&v.acct) {
                    RowPick::SignIn => log("the ladder row, signed out: the browser sign-in, then the account check"),
                    _ => log("the ladder row: the account check"),
                }
                st.gate = Some(GateSt { seq0: v.gate_seq, ..GateSt::default() });
                lc::send(Cmd::Gate);
            }
            so::RANKED_OPEN => {
                if kind == Kind::Matched && !lc::connect_pending() && lc::set_id() == 0 {
                    // a set already paired (or a bracket set): offer its connect again
                    lc::send(Cmd::Connect);
                }
            }
            _ => {}
        }
        if let Some(g) = st.gate.as_mut() {
            gate_step(g, &v, now);
            if so::GATE.with(|x| x.phase) == so::GATE_OFF && so::GATE.with(|x| x.exit) == 0 {
                st.gate = None;
            }
        }
        // a sign-in revoked on the site (T01): the online menu says so at the next visit
        if st.gate.is_none() && v.fault_seq != st.fault_seen && v.error == Some(lc::T01) {
            so::GATE.with(|x| {
                x.exit = so::GEXIT_MENU;
                x.sfx = lc::T01.sfx;
                x.reason = lc::T01.reason.into();
            });
        }
        // the select's own requests: Start queues, Z leaves, B leaves the search, A on the set's end goes on
        let req = sc::LADDER.with(|l| std::mem::take(&mut l.req));
        match req {
            sc::LREQ_BACK if matches!(kind, Kind::Queued | Kind::Waiting) => {
                log("B on the ladder's select: out of the queue");
                lc::send(Cmd::Leave);
            }
            sc::LREQ_FORFEIT => {
                let set = lc::set_id();
                log(&format!("set {set}: G05 the player forfeits the set"));
                sc::with(|o| o.cancel = true);
                if let Queue::Matched(m) = &v.queue {
                    lc::hide_strip(m.set_id);
                }
                lc::send(Cmd::Forfeit(set));
                st.rejoin = None;
                st.redial = None;
                // the set-over screen comes on the site's word only (Dec 8: a local end the site never had)
                st.leaving = Some(LeavingSt { set, frames: 0 });
                ST.with(|s| *s.borrow_mut() = st);
                return None;
            }
            sc::LREQ_DONE => {
                if let Some(o) = st.over.take() {
                    log(&format!("set {}: the set-over screen left", o.set));
                }
                if let Some(l) = st.leaving.take() {
                    log(&format!("set {}: the wait for the site's word on the forfeit left", l.set));
                }
                ST.with(|s| *s.borrow_mut() = st);
                self.ladder_over_leave();
                return None;
            }
            sc::LREQ_JOIN => {
                lc::send(Cmd::Join);
                st.hold = HOLD_FRAMES;
                st.hold_from = kind;
            }
            sc::LREQ_LEAVE => {
                // the player leaves the ladder: its matched strip goes with it
                if let Queue::Matched(m) = &v.queue {
                    lc::hide_strip(m.set_id);
                }
                lc::send(Cmd::Leave);
                st.hold = HOLD_FRAMES;
                st.hold_from = kind;
                st.found = None;
            }
            _ => {}
        }
        if st.hold > 0 && kind != st.hold_from {
            st.hold = 0;
        }
        st.hold = st.hold.saturating_sub(1);
        if st.prev == Kind::Waiting && kind == Kind::Queued {
            log("the pairing was dropped at its deadline: searching again");
            st.expired = EXPIRED_FRAMES;
        }
        st.expired = st.expired.saturating_sub(1);
        st.prev = kind;

        // in another online game: the polls say so (a set the site ended, its set-over screen to come or up, is still
        // this ladder's: its link and its Direct select are not another game)
        let busy = busy_on(on_css, mode, conn, lc::set_id() != 0 || lc::over_latched().is_some() || st.over.is_some());
        if busy != st.busy {
            st.busy = busy;
            lc::send(Cmd::Busy(busy));
            log(if busy { "another online game is on: a pairing waits for it" } else { "free for a pairing" });
        }

        // "Forfeit set?" answered A: the site's word on the forfeit first (the set-over screen never shows a forfeit the
        // site does not have); the forfeit goes again while unanswered
        if let Some(lv) = st.leaving.as_mut() {
            lv.frames += 1;
            let set = lv.set;
            let said = lc::over_latched().is_some_and(|l| l.0 == set) || v.verdict.is_some_and(|x| x.set_id == set && x.over);
            if said {
                log(&format!("set {set}: {} the site took the forfeit: the set-over screen", lc::G05.code));
                st.leaving = None;
                ST.with(|s| *s.borrow_mut() = st);
                self.ladder_over(set, Some(lc::G05), false);
                return None;
            }
            if lv.frames >= LEAVE_MAX_FRAMES {
                log(&format!("set {set}: no word from the site on the forfeit: the online menu (no set-over screen)"));
                st.leaving = None;
                ST.with(|s| *s.borrow_mut() = st);
                self.ladder_over_leave();
                return None;
            }
            if lv.frames % LEAVE_RESEND_FRAMES == 0 {
                log(&format!("set {set}: no word from the site on the forfeit yet: sent again"));
                lc::send(Cmd::Forfeit(set));
            }
            sc::LADDER.with(|l| {
                l.on = true;
                l.phase = sc::LP_REJOIN;
                l.mid_set = false;
                l.confirm = false;
                l.line1 = WAITING_FOR_SITE.into();
                l.site_word = true;
                l.secs = -1;
            });
            ST.with(|s| *s.borrow_mut() = st);
            return None;
        }

        // the SITE says the set is over (its upload answer or its queue) while the select waits for a next game: the
        // select's link is closed and the set-over screen comes (the client never leaves on its own count). The site's
        // end is latched (`lc::over_latched`): the overlay's ui_tick, before the step, ends the set here as soon as
        // the queue leaves `matched`, so `set_id` / `set_decided` may already be cleared
        if let Some((set, _)) = lc::over_latched().filter(|_| st.over.is_none() && (on_css || sss_up()) && mode == so::MODE_DIRECT) {
            log("the site says the set is over: leaving the set's select");
            sc::with(|o| o.cancel = true);
            // the site ended it while the set waited for a player who dropped: nobody came back (G04), as before
            let note = st.rejoin.filter(|r| r.set == set && r.why != lc::G07).map(|_| lc::G04);
            st.rejoin = None;
            ST.with(|s| *s.borrow_mut() = st);
            self.ladder_over(set, note, false);
            return None;
        }

        // the set-over screen: the site's word, then the online menu (A, or by itself)
        if let Some(o) = st.over.as_mut() {
            o.frames += 1;
            let verdict = v.verdict.filter(|x| x.set_id == o.set);
            // a final word (Counted, Under review, Not counted) starts the count to leaving; Pending asks again
            let final_word = verdict.is_some_and(|x| x.word != "Pending");
            if final_word && o.word_at.is_none() {
                o.word_at = Some(o.frames);
            }
            if !final_word && o.frames % OVER_ASK_FRAMES == 0 && o.frames < OVER_MAX_FRAMES && o.set != 0 {
                lc::send(Cmd::Verdict(o.set));
            }
            let lines = over_lines(o.tally, verdict, o.note.or_else(lc::upload_note));
            // (never back to the set's select after it: the screen comes on the site's word only, Dec 8)
            let leave = o.word_at.is_some_and(|w| o.frames >= w + OVER_FRAMES) || o.frames >= OVER_MAX_FRAMES;
            let opp = o.opp;
            let over_event = st.over_event.clone();
            sc::LADDER.with(|l| {
                l.on = true;
                l.phase = sc::LP_OVER;
                l.mid_set = false;
                l.confirm = false;
                l.site_word = false;
                l.event = over_event.as_str().into();
                l.line1 = lines[0].as_str().into();
                l.line2 = lines[1].as_str().into();
                l.line3 = lines[2].as_str().into();
                // the same word and note, typed, for the set-over card (it never reads the lines' text)
                l.word = verdict.map_or(sc::OverWord::Pending, |x| x.kind);
                l.note = over_note(o.note.or_else(lc::upload_note));
                // the set-over card names a winner only on the site's count, with the site's score
                let counted = verdict.filter(|x| x.kind == sc::OverWord::Counted);
                l.verdict = counted.is_some();
                l.won = counted.and_then(|c| c.won);
                if let Some(c) = counted {
                    l.wins = [c.wins[0].clamp(0, 99) as u8, c.wins[1].clamp(0, 99) as u8];
                }
                l.name = std::str::from_utf8(&opp).unwrap_or("").trim_end_matches('\0').into();
            });
            if leave && on_css {
                log(&format!("set {}: the set-over screen leaves by itself", o.set));
                st.over = None;
                ST.with(|s| *s.borrow_mut() = st);
                self.ladder_over_leave();
                return None;
            }
            ST.with(|s| *s.borrow_mut() = st);
            return None;
        }

        // the set's link dropped on its select (Dec 8: the owner, locked in for game 2, sat on "the opponent
        // disconnected" and never dialled again): the between-games wait, as after a drop in a game (G01)
        // (its stage / strike select too; the link outlives the match between them, so a select that comes back to a
        // dead kept link, or a drop on the strike screen, counts)
        let on_set_select = (on_css || sss_up()) && mode == so::MODE_DIRECT && lc::set_id() != 0;
        let likely_over = lc::projected_over() || lc::set_decided();
        match select_drop(lc::set_id() != 0, on_set_select, conn, st.set_linked == lc::set_id() && st.set_linked != 0, st.rejoin.is_some() || st.over.is_some() || st.redial.is_some() || st.leaving.is_some(), lc::last_connect().is_some(), likely_over) {
            SelectDrop::Linked => st.set_linked = lc::set_id(),
            SelectDrop::Unlinked => st.set_linked = 0,
            SelectDrop::SetOver => {
                // the last game most likely decided the set and the other side closed the link: that is the set's
                // end, not a disconnect (Dec 8 audit: the loser sat on "the opponent disconnected"); the set-over
                // screen waits for the site's word (still pending: back to the set's select, G07)
                st.set_linked = 0;
                let set = lc::set_id();
                sc::with(|o| o.cancel = true);
                if lc::set_decided() {
                    log(&format!("set {set}: the link closed after the game that decided the set: the set-over screen"));
                    st.rejoin = None;
                    ST.with(|s| *s.borrow_mut() = st);
                    self.ladder_over(set, None, false);
                    return None;
                }
                // the set-over screen waits for the site's word (G07: waiting for it, dialling again meanwhile)
                log(&format!("set {set}: {} the link closed after a game that may have decided the set: waiting for the site's word", lc::G07.code));
                lc::send(Cmd::Verdict(set));
                st.rejoin = Some(RejoinSt { set, until: now + REJOIN_SECS, why: lc::G07, dialled: false, retry: 0, claim_at: None });
            }
            SelectDrop::Rejoin => {
                st.set_linked = 0;
                let set = lc::set_id();
                log(&format!("set {set}: {} the link dropped on the set's select: the set waits up to {REJOIN_SECS} s, dialling again", lc::G01.code));
                // the lock-in went with the link: the next game's select starts over
                sc::with(|o| o.lock = None);
                st.rejoin = Some(RejoinSt { set, until: now + REJOIN_SECS, why: lc::G01, dialled: false, retry: 0, claim_at: None });
            }
            SelectDrop::Keep => {}
        }

        // the between-games wait: the set's Direct select dials the opponent again until they are back or the time is up
        if let Some(r) = st.rejoin.as_mut() {
            let until = match &v.queue {
                Queue::Matched(m) if m.set_id == r.set => m.rejoin.map_or(r.until, |x| x.until),
                _ => r.until,
            };
            r.until = until;
            // the site ended the set meanwhile (the leaver's second drop, a forfeit): the set is no longer on here
            let gone = lc::set_id() != r.set || lc::set_decided();
            if on_css && !r.dialled {
                if let Some(c) = lc::last_connect() {
                    log(&format!("set {}: {} the set waits for the next game: dialling {} again", c.set_id, r.why.code, c.code));
                    sc::set_ladder_stages(&c.stages);
                    so::set_direct_code(&c.code);
                    so::repick(so::MODE_DIRECT);
                    st.autosearch = true;
                }
                r.dialled = true;
            }
            let timeout = now >= until || gone;
            // the site's word that the set is over (its queue or answers; latched) ends the wait with the set-over screen
            let said = lc::set_decided() || lc::over_latched().is_some_and(|l| l.0 == r.set);
            if on_css && mode == so::MODE_DIRECT && conn == sc::CONN_SUCCESS {
                log(&format!("set {}: back together: the next game", lc::set_id()));
                lc::send(Cmd::Back(r.set));
                st.rejoin = None;
            } else if timeout && said {
                // the site ended the set: the set-over screen (forfeited, G04, after a drop)
                let set = r.set;
                let note = (r.why != lc::G07).then_some(lc::G04);
                log(&format!("set {set}: {} the site says the set is over: the set-over screen", note.map_or(lc::G07.code, |n| n.code)));
                sc::with(|o| o.cancel = true);
                st.rejoin = None;
                ST.with(|s| *s.borrow_mut() = st);
                self.ladder_over(set, note, false);
                return None;
            } else if r.why == lc::G07 && timeout {
                // no one dropped: the set is not forfeited here; the site's word comes with the menu's strip
                let set = r.set;
                log(&format!("set {set}: G07 not back together in time: the online menu"));
                sc::with(|o| o.cancel = true);
                st.rejoin = None;
                ST.with(|s| *s.borrow_mut() = st);
                self.ladder_over_leave();
                return None;

            } else if timeout && lc::set_id() != r.set {
                // the set went here with no word from the site (a sign-out): no set-over screen
                let set = r.set;
                log(&format!("set {set}: the wait ended with the set gone here: the online menu"));
                sc::with(|o| o.cancel = true);
                st.rejoin = None;
                ST.with(|s| *s.borrow_mut() = st);
                self.ladder_over_leave();
                return None;
            } else {
                // the time is up and the site still holds the set (Dec 8: shown forfeited here, never on the site): the
                // forfeit claim, again every CLAIM_SECS, and the set waits for the site's word, still dialling
                if timeout && r.claim_at.is_none_or(|t| now >= t + CLAIM_SECS) {
                    log(&format!("set {}: {} nobody came back in time: the forfeit claim; waiting for the site's word", r.set, lc::G04.code));
                    lc::send(Cmd::Claim(r.set));
                    r.claim_at = Some(now);
                }
                if on_css && mode == so::MODE_DIRECT && conn == sc::CONN_IDLE && r.dialled {
                    // the error cleared with Z (or the select idle by itself): dial again at once (review: the wait sat
                    // idle and ran out into G04)
                    sc::with(|o| {
                        if !o.search_again {
                            o.search_again = true;
                            o.start_locks = false;
                        }
                    });
                } else if on_css && mode == so::MODE_DIRECT && conn == sc::CONN_ERROR {
                    // a failed dial: again in 5 s
                    r.retry += 1;
                    if r.retry >= 300 {
                        r.retry = 0;
                        sc::with(|o| {
                            o.conn = sc::CONN_IDLE;
                            o.error.clear();
                            o.search_again = true;
                            o.start_locks = false;
                        });
                    }
                }
            }
        }

        // the set's connect that never linked (C01): the select dials the same code again after 5, 10, 20, then every
        // 30 s, while the site holds the set (Dec 8 staging: the opponent was not searching yet at boot; C01 cancelled
        // the search and the select sat on "Could not connect" until a restart). Hold Z still asks "Forfeit set?"
        if let Some(r) = st.redial.as_mut() {
            let held = lc::set_id() == r.set
                && !lc::set_decided()
                && matches!(&v.queue, Queue::Matched(m) if m.set_id == r.set)
                && lc::last_connect().is_some();
            let confirm = sc::ladder().confirm;
            let asking = sc::with(|o| redial_asking(o, confirm));
            let leave = matches!(req, sc::LREQ_LEAVE | sc::LREQ_FORFEIT);
            let pending = sc::with(|o| o.search_again);
            match redial_step(r, RedialIn { held, on_set_select, conn, asking, leave, pending }) {
                RedialAct::Wait => {}
                RedialAct::Dial => {
                    log(&format!("set {}: {} dialling {} again (dial {}; a failed one waits {} s)", r.set, lc::C01.code, sc::with(|o| o.search_code.as_str().to_string()), r.attempt, r.wait / 60));
                    sc::with(redial_dial);
                }
                RedialAct::Drop => {
                    log(&format!("set {}: the re-dial after C01 ends ({})", r.set, if conn == sc::CONN_SUCCESS { "linked" } else if leave { "the set was left" } else if !held { "the site no longer holds the set" } else { "the select was left" }));
                    st.redial = None;
                }
            }
        }

        // a pairing to go to, never into a game
        let mut notice = None;
        let mut leave_fight = false;
        if lc::connect_pending() && st.found.is_none() {
            let go = match fight {
                Fight::Offline => {
                    let (n, s0) = st.notice.get_or_insert((0, stocks()));
                    *n += 1;
                    let (n, s0) = (*n, *s0);
                    if let Some((name, code, _)) = opponent(&v.queue) {
                        let left = (NOTICE_FRAMES.saturating_sub(n) / 60) as i64;
                        notice = Some(format!("Matched {name} {code} 0:{left:02}"));
                    }
                    // the fight is left for the main menu as the overlay's "Return to main menu" does (a scene
                    // switch from a fight straight into the select is not one the game makes); the online menu
                    // then opens the ladder's select with the found moment
                    leave_fight = notice_due(n, s0, stocks());
                    false
                }
                _ if on_css && mode == so::MODE_RANKED => true,
                _ if on_css => !busy && lc::set_id() == 0,
                _ => on_menu,
            };
            if go {
                st.notice = None;
                st.found = Some((lc::set_id().max(1), 0));
                sc::LADDER.with(|l| l.sound = true);
                log("a pairing: the found moment on the ladder's select");
                if !(on_css && mode == so::MODE_RANKED) {
                    open = true;
                }
            }
        } else if fight != Fight::Offline {
            st.notice = None;
        }
        if leave_fight {
            st.notice = None;
            log("a pairing during an offline fight: leaving it for the ladder's select");
            if let Some(a) = self.audio.as_mut() {
                a.pause(false);
                a.match_leave();
            }
            so::request_online_menu();
            self.e.as_mut().unwrap().goto_mode(melee_types::GM_MENU as u8);
        }
        if open {
            // the ladder's select (a new select session: another mode's idle search there is cancelled with it)
            sc::begin(so::MODE_RANKED, "");
            if !(on_css && css_up()) {
                self.e.as_mut().unwrap().goto_mode(melee_types::GM_HANYU_CSS as u8);
            }
        }
        // the found moment, then the connect: Slippi Direct with the opponent's code, the set's stages
        if let Some((set, n)) = st.found.as_mut() {
            *n += 1;
            if *n >= FOUND_FRAMES && css_up() {
                match lc::take_connect() {
                    Some(c) => {
                        log(&format!("set {}: connecting over Slippi Direct with {}", c.set_id, c.code));
                        // a set's first connect: its place starts over (an id the site hands out again is a new set)
                        st.set_place = None;
                        sc::set_ladder_stages(&c.stages);
                        so::set_direct_code(&c.code);
                        so::repick(so::MODE_DIRECT);
                        st.autosearch = true;
                    }
                    None => log(&format!("set {set}: the connect was taken already")),
                }
                #[cfg(not(feature = "real-net"))]
                lc::test_score();
                // TEST ONLY (screenshots): the between-games wait as after a drop (`MELEE_LADDER_TEST_REJOIN=1`)
                #[cfg(not(feature = "real-net"))]
                if std::env::var_os("MELEE_LADDER_TEST_REJOIN").is_some() {
                    st.rejoin = Some(RejoinSt { set: lc::set_id(), until: now + REJOIN_SECS, why: lc::G01, dialled: true, retry: 0, claim_at: None });
                }
                // TEST ONLY (screenshots): the set-over screen as after a played-out last game (`MELEE_LADDER_TEST_OVER=1`)
                #[cfg(not(feature = "real-net"))]
                if std::env::var_os("MELEE_LADDER_TEST_OVER").is_some() {
                    st.found = None;
                    let _ = so::take_pick();
                    let set = lc::set_id();
                    ST.with(|s| *s.borrow_mut() = st);
                    self.ladder_over(set, None, false);
                    return None;
                }
                st.found = None;
            }
        }
        // the Direct select of the set is up: it searches at once (no Start needed: the code is known)
        if st.autosearch && on_css && mode == so::MODE_DIRECT && conn == sc::CONN_IDLE {
            st.autosearch = false;
            sc::with(|o| {
                o.search_again = true;
                o.start_locks = false;
            });
        }

        // the set's connect: 60 s, then the select says it could not (C01)
        if on_css && mode == so::MODE_DIRECT && lc::set_id() != 0 && st.rejoin.is_none() && matches!(conn, sc::CONN_MATCHMAKING | sc::CONN_OPPONENT_CONNECTING) {
            st.connecting += 1;
            if st.connecting == CONNECT_FRAMES {
                log(&format!("set {}: C01 {}", lc::set_id(), lc::C01.reason));
                sc::with(|o| {
                    o.cancel = true;
                    o.conn = sc::CONN_ERROR;
                    o.error = lc::C01.reason.into();
                });
                st.fault_seen = v.fault_seq;
                // the site still holds the set: dial again after a wait, never sit on the panel (Dec 8 staging)
                if !lc::set_decided() && matches!(&v.queue, Queue::Matched(m) if m.set_id == lc::set_id()) && lc::last_connect().is_some() {
                    let r = redial_after_c01(st.redial, lc::set_id());
                    log(&format!("set {}: {} the set is still on: dialling again in {} s", r.set, lc::C01.code, r.wait / 60));
                    st.redial = Some(r);
                }
            }
        } else {
            st.connecting = 0;
        }
        // a refusal on the ladder's select (Start refused, the queue's fault): Slippi's error panel with the reason
        if v.fault_seq != st.fault_seen {
            st.fault_seen = v.fault_seq;
            if let Some(f) = v.error {
                if on_css && mode == so::MODE_RANKED && f.sfx >= 0 && conn != sc::CONN_ERROR {
                    log(&format!("{} on the ladder's select: {}", f.code, f.reason));
                    sc::with(|o| {
                        o.conn = sc::CONN_ERROR;
                        o.error = f.reason.into();
                    });
                }
            }
        }

        // a bracket set's procedure on the set's select and its stage select
        // (this tick's random stage, as the panel below sets it: agy rv55)
        let random_stage = lc::set_id() != 0 && mode == so::MODE_DIRECT && match opponent(&v.queue) {
            Some((_, _, event)) => event.as_deref().unwrap_or("").is_empty(),
            None => sc::ladder().event.is_empty(),
        };
        let on_set = (on_css || sss_up()) && mode == so::MODE_DIRECT && lc::set_id() != 0;
        proc_tick(&mut st.proc, &v, now, on_set, conn, random_stage, crate::ladder_pick::owns(&st.pick));
        // a ladder set's stage rule (none: nothing written): the lock-in's stage, the pick on the strike board
        crate::ladder_pick::tick(&mut st.pick, &v, now, on_set, sss_up());

        // the panel
        let in_set = lc::set_id() != 0 && mode == so::MODE_DIRECT;
        // the set's place survives a new Direct session for the same set (the re-dial after a drop between games starts
        // the select's count at 0: "rematch: game 2" after game 2, and the set flow's game number went back)
        // (never below the games the site counted, or counted with the last game played here: a link that dropped after a
        // played-out game never reached the next game's select, and a relaunched process keeps nothing; review)
        let game = sc::with(|o| o.game);
        let played = best_known(&[lc::tally(), lc::projected()]);
        let floor = u32::try_from((played[0] + played[1]).max(0)).unwrap_or(0);
        let (place, restore) = set_place(st.set_place, lc::set_id(), in_set, game, floor);
        st.set_place = place;
        if let Some(g) = restore {
            log(&format!("set {}: a new select session for the set: its game count {game} -> {g} (the games played)", lc::set_id()));
            // (one lock: never lower a count another thread raised meanwhile)
            sc::with(|o| o.game = o.game.max(g));
        }
        let ranked = mode == so::MODE_RANKED;
        let mut lad = sc::ladder();
        lad.on = so::enabled() && (ranked || in_set);
        lad.expired = st.expired > 0;
        lad.mid_set = in_set;
        // only the set-over screen (above) carries the site's count
        lad.verdict = false;
        lad.won = None;
        // only a wait for the site's word (below) says so
        lad.site_word = false;
        if !in_set {
            lad.confirm = false;
        }
        if let Some((name, code, event)) = opponent(&v.queue) {
            lad.name = name.as_str().into();
            lad.code = code.as_str().into();
            lad.event = event.as_deref().unwrap_or("").into();
            if lc::set_id() != 0 && event.as_deref().is_some_and(|e| !e.is_empty()) {
                st.set_event = Some((lc::set_id(), event.clone().unwrap_or_default()));
            }
        } else if !in_set {
            lad.name.clear();
            lad.code.clear();
            lad.event.clear();
        }
        if ranked && st.hold == 0 {
            let (phase, secs, c) = panel_state(&v.queue, now);
            lad.phase = if st.found.is_some() { sc::LP_FOUND } else { phase };
            lad.secs = secs;
            let c = if st.found.is_some() { sc::CONN_OPPONENT_CONNECTING } else { c };
            if on_css && conn != sc::CONN_ERROR {
                sc::with(|o| {
                    if o.mode == so::MODE_RANKED {
                        o.conn = c;
                    }
                });
            }
        } else if in_set {
            lad.phase = sc::LP_SET;
            if let Some(r) = &st.rejoin {
                lad.phase = sc::LP_REJOIN;
                lad.secs = (r.until - now).clamp(0, 99 * 60) as i32;
                // a claim, or a last game, waits for the site's word (Dec 8: say so, never a local end)
                lad.site_word = r.claim_at.is_some() || r.why == lc::G07;
                lad.line1 = if lad.site_word { WAITING_FOR_SITE.into() } else { r.why.reason.into() };
            }
        }
        // a ladder set's games are on a random legal stage; a bracket set keeps its stage select
        lad.random_stage = in_set && lad.event.is_empty();
        // the site's score: its queue answer for this set, or its upload answer when that one is newer (both the site's,
        // never a local count); set 13 (Dec 12) read "1-1" after a re-dial
        let matched_wins = match &v.queue {
            Queue::Matched(m) if m.set_id == lc::set_id() && m.set_id != 0 => Some(m.wins),
            _ => None,
        };
        let t = site_wins(matched_wins, lc::tally());
        lad.wins = if in_set || ranked { [t[0].clamp(0, 99) as u8, t[1].clamp(0, 99) as u8] } else { [0, 0] };
        sc::LADDER.with(|l| {
            let (req, sound) = (l.req, l.sound);
            *l = lad;
            l.req = req;
            l.sound = sound;
        });
        ST.with(|s| *s.borrow_mut() = st);
        notice
    }

    /// A ladder game's results are done and the set's link is gone (`slippi_after_back`): a drop with the set still
    /// on is the between-games wait (the set's select dials the opponent again, up to 2:00); else the set-over screen.
    pub(super) fn ladder_set_over(&mut self) -> bool {
        // (a set the site ended during the results was ended here by ui_tick already: its latched id)
        let set = Some(lc::set_id()).filter(|&s| s != 0).or_else(|| lc::over_latched().map(|l| l.0)).unwrap_or(0);
        let drop = lc::take_drop();
        if set != 0 && !lc::set_decided() && lc::last_connect().is_some() {
            if let Some(why) = lc::drop_fault(drop) {
                log(&format!("set {set}: {} {}: the set waits up to {REJOIN_SECS} s for the next game", why.code, why.reason));
                let now = crate::ladder_auth::now_unix();
                ST.with(|s| s.borrow_mut().rejoin = Some(RejoinSt { set, until: now + REJOIN_SECS, why, dialled: false, retry: 0, claim_at: None }));
                sc::begin(so::MODE_RANKED, "");
                let Some(e) = self.e.as_mut() else { return false };
                e.goto_mode(melee_types::GM_HANYU_CSS as u8);
                return true;
            }
        }
        // a played-out game with the site's word still to come: the set's select waits for it (G07), dialling the same
        // code meanwhile; the set-over screen comes on the word only (Dec 8)
        if set != 0 && set == lc::set_id() && !lc::set_decided() && lc::over_latched().is_none_or(|l| l.0 != set) && lc::last_connect().is_some() {
            log(&format!("set {set}: {} the set's link is gone after a game: waiting for the site's word", lc::G07.code));
            lc::send(Cmd::Verdict(set));
            let now = crate::ladder_auth::now_unix();
            ST.with(|s| s.borrow_mut().rejoin = Some(RejoinSt { set, until: now + REJOIN_SECS, why: lc::G07, dialled: false, retry: 0, claim_at: None }));
            sc::begin(so::MODE_RANKED, "");
            let Some(e) = self.e.as_mut() else { return false };
            e.goto_mode(melee_types::GM_HANYU_CSS as u8);
            return true;
        }
        self.ladder_over(set, None, true)
    }

    /// The set-over screen (S15) on the ladder's select: the result, the site's word (asked for now), a note; A or a
    /// few seconds go on to the online menu (`ladder_over_leave`).
    fn ladder_over(&mut self, set: i64, note: Option<lc::Fault>, scene: bool) -> bool {
        // the result as far as known: the site's score, with the last game when the site has not counted it yet; a
        // bracket set's procedure keeps its own score (Dec 8 audit: its queue and upload answers said 0-0)
        let pscore = lc::procedure().filter(|p| p.set_id == set).map(|p| [i64::from(p.score[0]), i64::from(p.score[1])]);
        // (the site's end as latched, when the set already ended here: one screen per set)
        let latched = lc::take_over(set);
        let tally = best_known(&[latched, lc::projected(), lc::tally(), pscore]);
        log(&format!("set {set} over here ({tally:?}, {}): the set-over screen", note.map_or("-", |n| n.code)));
        // the set's event stays the header (Dec 8 audit: the set-over screen said "Ladder" for a bracket set)
        let event = ST.with(|s| s.borrow().set_event.clone()).filter(|e| e.0 == set).map(|e| e.1).unwrap_or_default();
        ST.with(|s| s.borrow_mut().over_event = event);
        let mut opp = [0u8; 32];
        let name = sc::ladder().name;
        let n = name.as_str().as_bytes();
        opp[..n.len().min(32)].copy_from_slice(&n[..n.len().min(32)]);
        if note != Some(lc::G05) && set != 0 {
            lc::send(Cmd::Verdict(set));
        }
        ST.with(|s| {
            let mut s = s.borrow_mut();
            s.over = Some(OverSt { set, frames: 0, word_at: None, note, tally, opp });
            s.rejoin = None;
            s.redial = None;
            s.found = None;
            s.autosearch = false;
        });
        let on_css = css_up();
        sc::begin(so::MODE_RANKED, "");
        sc::with(|o| o.conn = sc::CONN_IDLE);
        if scene || !on_css {
            let Some(e) = self.e.as_mut() else { return false };
            e.goto_mode(melee_types::GM_HANYU_CSS as u8);
        }
        true
    }

    /// The set-over screen is left: the set ends here, the online menu on the ladder row.
    fn ladder_over_leave(&mut self) {
        lc::end_set();
        sc::LADDER.with(|l| *l = sc::Ladder::default());
        so::request_online_menu();
        if let Some(e) = self.e.as_mut() {
            e.goto_mode(melee_types::GM_MENU as u8);
        }
    }
}

/// The set's place across Direct sessions (pure, tested): `(set, games)` kept, the set id now, whether its Direct
/// select is up, that select's own count, and `floor` the games the set is known to have played (the site's count, or
/// with the last game ended here). The kept count follows the most games counted for the set; a select of the same set
/// that counts fewer than it or the floor (a new session: the re-dial after a drop) gets it back. Another set, or none,
/// starts over.
pub fn set_place(kept: Option<(i64, u32)>, set: i64, in_set: bool, game: u32, floor: u32) -> (Option<(i64, u32)>, Option<u32>) {
    if set == 0 {
        return (None, None);
    }
    let kept = kept.filter(|k| k.0 == set);
    if !in_set {
        return (kept, None);
    }
    let want = kept.map_or(0, |k| k.1).max(floor);
    if game < want {
        (Some((set, want)), Some(want))
    } else {
        (Some((set, game)), None)
    }
}

/// The set's score as the site gave it (pure, tested): its queue answer for this set (`Matched.wins`) or its upload
/// answer (`ladder_client::tally`, set by the upload's `set.wins` and the queue's), whichever has more games counted
/// (the upload's answer comes before the queue's next poll); the queue's on a tie.
pub fn site_wins(matched: Option<[i64; 2]>, tally: Option<[i64; 2]>) -> [i64; 2] {
    match (matched, tally) {
        (Some(m), Some(t)) if t[0] + t[1] > m[0] + m[1] => t,
        (Some(m), _) => m,
        (None, t) => t.unwrap_or([0, 0]),
    }
}

/// The bracket procedure's host step, once per menu tick (plan G2-G8): the front, `slippi_css::PROC` from the site's
/// state, the select's requests to the ladder thread, B8's hold, the notes. `on_set` the set's Direct select is up.
/// `ladder_pick` the cell is a ladder set's stage pick (ladder_pick.rs): left as it is.
fn proc_tick(ps: &mut ProcSt, v: &lc::View, now: i64, on_set: bool, conn: u8, random_stage: bool, ladder_pick: bool) {
    use crate::ladder_proc as lp;
    use melee_modes::tu::slippi_proc as sp;
    let matched = match &v.queue {
        Queue::Matched(m) if m.set_id == lc::set_id() && m.set_id != 0 => Some(m),
        _ => None,
    };
    let has = matched.is_some_and(|m| m.procedure.is_some());
    // the site excluded the last game (not counted): it is played again on the same number, so its states lock in
    // again. Only about a lock-in whose game was played (a relaunched select loads its carried one first; review)
    if ps.locked.is_none() {
        ps.locked = lc::procedure().and_then(|s| carried_lock().filter(|c| c.set == s.set_id));
    }
    let played = ps.locked.is_some_and(|l| l.carried_won.is_some() || i64::from(lc::games_ended()) > l.ended);
    if played {
        if let Some(set) = lc::take_game_excluded() {
            if let Some(l) = ps.locked.as_mut().filter(|l| l.set == set) {
                log(&format!("procedure: set {}: game {} excluded by the site: it is played again", l.set, l.game));
                l.carried_won = Some(false);
                GAMES_EXCLUDED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    // the last game most likely decided the set and the site has not answered about it: the link is kept (only the
    // site ends a set), but nothing locks in for another game until the site's word (review: a ladder set's players
    // could play a game past the end)
    // (at most OVER_MAX_FRAMES: a projection the site never answers, e.g. its exclusion heard only by the other side,
    // never holds the set; review)
    let over_now = lc::projected_over() && !lc::set_decided();
    ps.site_wait_frames = if over_now { ps.site_wait_frames.saturating_add(1) } else { 0 };
    let site_wait = over_now && ps.site_wait_frames < OVER_MAX_FRAMES;
    if site_wait != ps.site_wait {
        ps.site_wait = site_wait;
        log(&format!("set {}: {}", lc::set_id(), if site_wait { "the last game may have decided the set: no lock-in until the site's word" } else { "the site's word is in: lock-ins go again" }));
    }
    if !has || !on_set {
        READY_STALE.store(false, std::sync::atomic::Ordering::Relaxed);
        if sp::PROC.with(|p| p.front != sp::PF_OFF) && !ladder_pick {
            sp::PROC.with(|p| *p = sp::Proc::default());
        }
        publish_cue(&sp::Proc::default(), false);
        sc::with(|o| o.hold_lock = site_wait);
        if !has {
            // the lock-in record outlives a brief `!has` (a queue blip): only another set's state drops it
            let (locked, site_wait, site_wait_frames, cue_key) = (ps.locked, ps.site_wait, ps.site_wait_frames, ps.cue_key);
            *ps = ProcSt { locked, site_wait, site_wait_frames, cue_key, ..ProcSt::default() };
        }
        return;
    }
    let name = matched.map_or("", |m| m.opponent.as_str());
    let st = lc::procedure();
    let (peer, chooser, theirs_in, theirs_stage) = sc::with(|o| {
        (o.peer_feats, o.winner == sc::WINNER_LOST || (o.winner == sc::WINNER_NULL && o.local_index == 0), o.theirs_in, o.theirs_stage)
    });
    if conn == sc::CONN_SUCCESS && peer.is_none() {
        ps.linked = ps.linked.saturating_add(1);
    } else if conn != sc::CONN_SUCCESS {
        ps.linked = 0;
    }
    ps.unread = if st.is_none() { ps.unread.saturating_add(1) } else { 0 };
    let need = melee_net::slippi::FEAT_STRIKES | melee_net::slippi::FEAT_DECLARE;
    let peer_ours = peer.is_some_and(|f| f & need == need) && melee_net::slippi::our_features() & need == need;
    if let Some(s) = &st {
        if ps.locked.is_some_and(|l| l.set != s.set_id) {
            ps.locked = None;
        }
        if ps.locked.is_none() {
            ps.locked = carried_lock().filter(|c| c.set == s.set_id);
        }
        // the select locked in (taken the tick it happens, before the match can start)
        if let Some(r) = sp::take_lock_rev() {
            note_locked(ps, s.set_id, r, s.game_no);
        }
    }
    let stale = st.as_ref().is_some_and(|s| ps.locked.is_some_and(|l| l.set == s.set_id && ready_stale(&l, s.game_no, lc::games_ended(), lc::last_game_won())));
    READY_STALE.store(stale, std::sync::atomic::Ordering::Relaxed);
    let front = match &st {
        // the game just played: its `ready` is not the next game's
        // (every step of it: its ban, counterpick and declaration wait for the site's next game too)
        Some(_) if stale => sp::PF_PENDING,
        // the procedure has not answered for 30 s (N01): the strike screen leaves, the set page takes the set over
        Some(_) if lc::proc_silent() => sp::PF_FALLBACK,
        // the link is not up yet or just came up without the peer's hello, or the site's first state is on its way:
        // nothing locks in for that moment (a stock peer: no hello `HELLO_FRAMES` after the link is up)
        _ if peer.is_none() && (conn != sc::CONN_SUCCESS || ps.linked < HELLO_FRAMES) => sp::PF_PENDING,
        None if ps.unread < UNREAD_FRAMES => sp::PF_PENDING,
        None => sp::PF_FALLBACK,
        Some(s) => match proc_front(true, Some(if s.front_game { "game" } else { "web" }), peer_ours) {
            ProcFront::Guided => sp::PF_GUIDED,
            _ => sp::PF_FALLBACK,
        },
    };
    if front != ps.front {
        log(&format!("procedure: set {}: front {} (site {}, peer {})", lc::set_id(), ["off", "guided", "fallback", "pending"][front as usize], st.as_ref().map_or("-", |s| if s.front_game { "game" } else { "web" }), peer.map_or("not ours yet".to_string(), |f| format!("{f:#x}"))));
        ps.front = front;
    }
    let Some(st) = st else {
        let cell = sp::Proc { front, name: name.into(), ..Default::default() };
        publish_cue(&cell, false);
        sp::PROC.with(|p| *p = cell);
        return;
    };
    // notes: a timed-out turn the site played, an organiser's change (2 s)
    if let Some((n, me)) = lp::note_of(ps.prev.as_ref(), &st) {
        log(&format!("procedure: note {n} ({})", if me { "mine" } else { "the opponent's" }));
        ps.note = (n, me, sp::NOTE_FRAMES);
    }
    ps.note.2 = ps.note.2.saturating_sub(1);
    if ps.prev.as_ref().is_none_or(|p| p.rev != st.rev || p.phase != st.phase) {
        // the moment the set waits for this player or the other
        if st.phase == lp::Phase::RejoinWait {
            log(&format!("procedure: set {}: the set waits for {}", st.set_id, if st.rejoin.is_some_and(|r| r.1) { "this player" } else { "the opponent" }));
        }
    }
    // a move on its way: pending until the revision moves on (or its answer is overdue)
    if let Some((rev, n)) = ps.sent.as_mut() {
        *n += 1;
        if *rev != st.rev || *n >= SENT_FRAMES {
            ps.sent = None;
        }
    }
    let mut cell = lp::to_cell(&st, front, name, now);
    cell.note = ps.note.0;
    cell.note_mine = ps.note.1;
    cell.note_frames = ps.note.2;
    cell.pending = ps.sent.is_some();
    cell.my_color = ps.color.filter(|c| c.0 == st.game_no).map_or(sp::NO_COLOR, |c| c.1);
    // B8 (the fallback's non-chooser): hold the lock-in for the chooser's; a stage other than the set's asks first
    let game = st.game_no;
    // (never on a ladder set with random stages: its select is the ladder flow, which has no B8 step to let the hold
    // go, so the lock-in would stay held for good; agy rv54)
    let fallback_wait = !random_stage && front == sp::PF_FALLBACK && !chooser && st.chosen_stage.is_some() && ps.released != Some(game);
    let hold = site_wait || fallback_wait && !(theirs_in && !sp::b8_needed(theirs_stage, st.chosen_stage));
    if fallback_wait && theirs_in && sp::b8_needed(theirs_stage, st.chosen_stage) {
        cell.b8 = theirs_stage;
    }
    if sc::with(|o| std::mem::replace(&mut o.hold_lock, hold)) != hold {
        log(&format!("procedure: B8: the lock-in is {}", if hold { "held for the chooser's" } else { "let go" }));
    }
    // the select's request (taken once) -> the ladder thread
    let req = sp::PROC.with(|p| std::mem::take(&mut p.req));
    match req {
        sp::ProcReq::Declare { ck, color } if st.my_turn().is_some_and(|t| t.0 == lp::StepKind::Character) && ps.sent.is_none() => {
            log(&format!("procedure: set {} game {game}: declares fighter {ck}", st.set_id));
            ps.color = Some((game, color));
            cell.my_color = color;
            ps.sent = Some((st.rev, 0));
            lc::send(Cmd::ProcMove { set: st.set_id, rev: st.rev, game_no: game, kind: "character", value: i32::from(ck) });
        }
        sp::ProcReq::Stage { id } if ps.sent.is_none() => {
            let kind = match st.my_turn() {
                Some((lp::StepKind::Strike, _)) => Some("strike"),
                Some((lp::StepKind::Ban, _)) => Some("ban"),
                Some((lp::StepKind::Pick, _)) => Some("pick"),
                _ => None,
            };
            if let Some(kind) = kind {
                log(&format!("procedure: set {} game {game}: {kind} stage {id}", st.set_id));
                ps.sent = Some((st.rev, 0));
                lc::send(Cmd::ProcMove { set: st.set_id, rev: st.rev, game_no: game, kind, value: i32::from(id) });
            }
        }
        sp::ProcReq::Keep => {
            log(&format!("procedure: set {} game {game}: B8: the chooser's stage is played; Keep once the site offers it", st.set_id));
            ps.keep_game = Some(game);
            ps.released = Some(game);
            sc::with(|o| o.hold_lock = false);
            cell.b8 = None;
        }
        sp::ProcReq::None => {}
        r => log(&format!("procedure: {r:?} dropped (not this player's step, or one already on its way)")),
    }
    cell.pending = ps.sent.is_some();
    // the Keep goes once the site offers it for that game
    if let (Some(g), Some((kg, me, _))) = (ps.keep_game, st.keep) {
        if g == kg && !me {
            lc::send(Cmd::ProcKeep { set: st.set_id, game: g });
            ps.keep_game = None;
        }
    }
    if st.phase == lp::Phase::Ready && front != sp::PF_PENDING && sc::with(|o| o.lock.is_some()) {
        note_locked(ps, st.set_id, st.rev, st.game_no);
    }
    publish_cue_keyed(&cell, sp::sss_active(), &mut ps.cue_key, st.set_id, st.game_no);
    sp::PROC.with(|p| *p = sp::Proc { req: sp::ProcReq::None, ..cell });
    ps.prev = Some(st);
}

/// What the set's select does about its link this tick (pure, tested; [`select_drop`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectDrop {
    /// Linked to the opponent: remember it.
    Linked,
    /// No set, or no link to come back to: forget it.
    Unlinked,
    /// The link that was up dropped (the error panel): the between-games wait, dialling again.
    Rejoin,
    /// It dropped after a game that most likely decided the set (the other side's set end): the set-over screen.
    SetOver,
    Keep,
}

/// `in_set` a set is being played here; `on_set_select` the set's Direct select (or its stage select) is up; `linked`
/// its link was up on it since the set began (kept through its games); `waiting` a between-games wait or
/// the set-over screen is on already; `can_dial` the set's connect is known. A connect that never linked (C01) is
/// not a drop.
pub fn select_drop(in_set: bool, on_set_select: bool, conn: u8, linked: bool, waiting: bool, can_dial: bool, likely_over: bool) -> SelectDrop {
    if !in_set {
        return SelectDrop::Unlinked;
    }
    // between the set's selects (the match, the results): the link's state is the match's; kept for the way back
    if !on_set_select {
        return SelectDrop::Keep;
    }
    match conn {
        sc::CONN_SUCCESS => SelectDrop::Linked,
        // the error panel, or idle after it was cleared with Z (mid-set, Z never disconnects by itself: hold Z asks
        // "Forfeit set?")
        // (a wait already on runs its own dial and retries)
        sc::CONN_ERROR | sc::CONN_IDLE if waiting => SelectDrop::Keep,
        // a link closed at the set's end is not a disconnect (`likely_over`: the projection or the site's word)
        sc::CONN_ERROR | sc::CONN_IDLE if linked && likely_over => SelectDrop::SetOver,
        sc::CONN_ERROR | sc::CONN_IDLE if linked && can_dial => SelectDrop::Rejoin,
        sc::CONN_ERROR | sc::CONN_IDLE => SelectDrop::Unlinked,
        _ => SelectDrop::Keep,
    }
}

/// The bracket procedure's last host step found the site's state stale ([`ready_stale`]): this client ended a game
/// the site has not counted yet. The set-flow sequence's `game_over_here` (Task 12; `setflow::Local`).
static READY_STALE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Games the site excluded (played again on the same number), counted as the procedure takes each answer: the set
/// flow's sequence starts that game over (Task 12).
static GAMES_EXCLUDED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// [`READY_STALE`]: a game ended here that the site has not counted.
pub fn game_over_here() -> bool {
    READY_STALE.load(std::sync::atomic::Ordering::Relaxed)
}

/// [`GAMES_EXCLUDED`].
pub fn games_excluded() -> u32 {
    GAMES_EXCLUDED.load(std::sync::atomic::Ordering::Relaxed)
}

/// The set's connect that never linked (C01) dials again after these waits (seconds), the last one repeating, for as
/// long as the site holds the set (Dec 8 staging: the opponent was not searching yet at boot; the select sat on
/// "Could not connect" until a restart).
pub const REDIAL_SECS: [u32; 4] = [5, 10, 20, 30];

/// The re-dial after a C01: the set, the step of [`REDIAL_SECS`] it is on (0: the first), the frames left before the
/// dial, and the select's state last tick (an idle select just off the error panel is Z's clear).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Redial {
    pub set: i64,
    pub attempt: u32,
    pub wait: u32,
    pub last: u8,
}

/// What the re-dial does this tick ([`redial_step`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedialAct {
    Wait,
    /// Search again now ([`redial_dial`]).
    Dial,
    /// Over: linked, the set over or gone on the site, the select left, the set left with Z.
    Drop,
}

/// The re-dial's inputs: `held` the site still holds the set (`lc::set_id()` is it and not `set_decided`);
/// `on_set_select` the set's Direct select is up; `conn` its state; `asking` Z is held or "Forfeit set?" is up
/// ([`redial_asking`]); `leave` the player left the set or the queue this tick; `pending` a search is asked for and
/// not yet taken by the host (`search_again`).
#[derive(Clone, Copy, Debug)]
pub struct RedialIn {
    pub held: bool,
    pub on_set_select: bool,
    pub conn: u8,
    pub asking: bool,
    pub leave: bool,
    pub pending: bool,
}

fn redial_frames(attempt: u32) -> u32 {
    REDIAL_SECS[(attempt as usize).min(REDIAL_SECS.len() - 1)] * 60
}

/// A C01 for `set` (pure, tested): the wait of the step `prev` reached for the same set (each dial moves it on), else
/// the first.
pub fn redial_after_c01(prev: Option<Redial>, set: i64) -> Redial {
    let attempt = prev.filter(|p| p.set == set).map_or(0, |p| p.attempt);
    Redial { set, attempt, wait: redial_frames(attempt), last: sc::CONN_ERROR }
}

/// One tick of the re-dial (pure, tested). The error panel counts down, then dials; each dial moves the backoff on and
/// arms its wait, so a search that fails before its own 60 s (the matchmaker unreachable, the link's 30 s timeout)
/// waits again rather than dialling every tick (review). An idle select just off the error panel (Z cleared it) dials
/// at once, as the between-games wait does; an idle select otherwise counts the wait down. Nothing dials while Z is
/// held or "Forfeit set?" is up, nor while a search asked for is not yet taken.
pub fn redial_step(r: &mut Redial, i: RedialIn) -> RedialAct {
    if !i.held || !i.on_set_select || i.leave || i.conn == sc::CONN_SUCCESS {
        return RedialAct::Drop;
    }
    if i.asking {
        return RedialAct::Wait;
    }
    let last = std::mem::replace(&mut r.last, i.conn);
    let dial = match i.conn {
        sc::CONN_IDLE if i.pending => false,
        sc::CONN_IDLE if last == sc::CONN_ERROR => true,
        sc::CONN_ERROR | sc::CONN_IDLE => {
            r.wait = r.wait.saturating_sub(1);
            r.wait == 0
        }
        _ => false,
    };
    if !dial {
        return RedialAct::Wait;
    }
    r.attempt += 1;
    r.wait = redial_frames(r.attempt);
    // the dial leaves the panel itself: an idle select after it is not Z's clear (re-review: a search the host took
    // and never started dialled again at once)
    r.last = sc::CONN_IDLE;
    RedialAct::Dial
}

/// Z is held on the set's select, or "Forfeit set?" is up (`confirm`): the re-dial waits.
pub fn redial_asking(o: &sc::Online, confirm: bool) -> bool {
    confirm || o.z_hold > 0
}

/// The select searches the set's code again: idle with the search asked for (the host's `take_search_again`, a new
/// session). Never a lock-in: no Start lock-in, no lock carried from before the C01.
pub fn redial_dial(o: &mut sc::Online) {
    o.conn = sc::CONN_IDLE;
    o.error.clear();
    o.lock = None;
    o.lock_stage = None;
    o.local_ready = false;
    o.start_locks = false;
    o.search_again = true;
}

/// The site's procedure state for game `game_no` is stale after the lock-in `l` (pure, tested): the game locked in
/// for was played out since (a game ended here after the lock-in, with a winner) and the site's game number has not
/// moved past it. Keyed on the game number, never the revision: the site may bump the revision of the game just played
/// (Dec 8: game 1's `ready` at rev 11, its upload not counted yet). `ended` `lc::games_ended()`, `last_won`
/// `lc::last_game_won()` (a carried lock-in brings its own).
pub fn ready_stale(l: &Lock, game_no: u8, ended: u32, last_won: bool) -> bool {
    let played = i64::from(ended) > l.ended;
    let won = l.carried_won.unwrap_or(last_won);
    played && won && game_no <= l.game
}

/// The procedure's cues for test pad scripts (`untilp`, `seekopen`: melee_platform::script), from the cell (pure,
/// tested): `(cue bits, open stages)`. `sss` the strike screen is up.
pub fn proc_cue(p: &melee_modes::tu::slippi_proc::Proc, sss: bool) -> (u32, u64) {
    use melee_modes::tu::slippi_proc as sp;
    use melee_platform::script as ps;
    let mut c = 0;
    let stage_step = matches!(p.step, sp::PS_STRIKE | sp::PS_BAN | sp::PS_PICK);
    match p.front {
        sp::PF_GUIDED if p.phase == sp::PH_PROCEDURE => {
            if p.mine && !p.pending && p.step == sp::PS_CHAR {
                c |= ps::CUE_MY_CHAR;
            }
            if p.mine && !p.pending && stage_step && sss {
                c |= ps::CUE_MY_STAGE;
            }
            if !p.mine && p.step != sp::PS_NONE {
                c |= ps::CUE_THEIRS;
            }
        }
        sp::PF_FALLBACK if p.phase == sp::PH_PROCEDURE => c |= ps::CUE_FALLBACK,
        _ => {}
    }
    if p.front != sp::PF_OFF {
        c |= match p.phase {
            // not while the front is pending (Dec 8: lit before the peer was linked, and on the game just played)
            sp::PH_READY if p.front != sp::PF_PENDING => ps::CUE_READY,
            sp::PH_READY => 0,
            sp::PH_DONE => ps::CUE_DONE,
            sp::PH_REJOIN => ps::CUE_REJOIN,
            _ => 0,
        };
    }
    if p.b8.is_some() {
        c |= ps::CUE_B8;
    }
    let open = if c & ps::CUE_MY_STAGE != 0 {
        p.stages.iter().filter(|t| t.look == sp::TL_OPEN && t.id < 64).fold(0u64, |m, t| m | 1 << t.id)
    } else {
        0
    };
    (c, open)
}

/// The game a READY cue was lit for: the set, the game number, and `lc::games_ended()` then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CueKey {
    pub set: i64,
    pub game: u8,
    pub ended: u32,
}

/// The READY cue keyed to the game (pure, tested): `c` with READY cleared when a game was played out (a winner) since
/// READY was lit for this set's `game` (Dec 8: game 2's pad script saw game 1's READY at once); else, with READY in
/// `c`, the key moves to this game.
pub fn key_ready(c: u32, key: &mut Option<CueKey>, set: i64, game: u8, ended: u32, last_won: bool) -> u32 {
    use melee_platform::script::CUE_READY;
    if c & CUE_READY == 0 {
        return c;
    }
    match key {
        Some(k) if k.set == set && k.game == game && ended > k.ended && last_won => c & !CUE_READY,
        Some(k) if k.set == set && k.game == game && ended == k.ended => c,
        _ => {
            *key = Some(CueKey { set, game, ended });
            c
        }
    }
}

/// [`publish_cue`] with the READY cue keyed to the site's game ([`key_ready`]).
fn publish_cue_keyed(p: &melee_modes::tu::slippi_proc::Proc, sss: bool, key: &mut Option<CueKey>, set: i64, game: u8) {
    use std::sync::atomic::Ordering::Relaxed;
    let (c, open) = proc_cue(p, sss);
    let k = key_ready(c, key, set, game, lc::games_ended(), lc::last_game_won());
    if k != c {
        let prev = melee_platform::script::PROC_CUE.load(Relaxed);
        if prev & melee_platform::script::CUE_READY != 0 {
            log(&format!("procedure: set {set}: game {game}'s READY was played out: the cue waits for the site's next game"));
        }
    }
    melee_platform::script::PROC_CUE.store(k, Relaxed);
    melee_platform::script::OPEN_STAGES.store(open, Relaxed);
}

/// [`publish_cue`] for a ladder set's stage pick (ladder_pick.rs): the test scripts' `untilp` / `seekopen` cues.
pub(crate) fn publish_pick_cue(p: &melee_modes::tu::slippi_proc::Proc, sss: bool) {
    publish_cue(p, sss);
}

fn publish_cue(p: &melee_modes::tu::slippi_proc::Proc, sss: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    let (c, open) = proc_cue(p, sss);
    melee_platform::script::PROC_CUE.store(c, Relaxed);
    melee_platform::script::OPEN_STAGES.store(open, Relaxed);
}

/// The set-over screen's lines (pure, tested): the result, the site's word, a note.
/// The score with the most games in it of those known (pure, tested): the site's, a projection, a procedure's.
pub fn best_known(c: &[Option<[i64; 2]>]) -> [i64; 2] {
    c.iter().flatten().copied().max_by_key(|w| w[0] + w[1]).unwrap_or([0, 0])
}

/// The set-over screen's note, typed (pure, tested): the faults `over_lines` writes into its third line.
pub fn over_note(note: Option<lc::Fault>) -> sc::OverNote {
    match note {
        Some(f) if f == lc::G04 => sc::OverNote::Forfeited,
        Some(f) if f == lc::U01 => sc::OverNote::SavedLater,
        Some(f) if f == lc::U02 => sc::OverNote::Refused,
        _ => sc::OverNote::None,
    }
}

pub fn over_lines(tally: [i64; 2], verdict: Option<lc::Verdict>, note: Option<lc::Fault>) -> [String; 3] {
    // the site's score, unless it has fewer games than this side knows were played (a pending bracket set's answer
    // carries 0-0: Dec 8 audit, "Lost 0-0 / Pending" on both sides); a forfeit's is the site's as it is
    let (wins, won) = match verdict {
        // (only while the word is Pending: a final word goes with the site's own score; review)
        Some(v) if v.word == "Pending" && !v.forfeit && v.wins[0] + v.wins[1] < tally[0] + tally[1] => (tally, None),
        Some(v) => (v.wins, v.won),
        None => (tally, None),
    };
    let won = won.unwrap_or(wins[0] > wins[1]);
    let result = format!("{} {}-{}", if won { "Won" } else { "Lost" }, wins[0], wins[1]);
    let word = verdict.map_or("Pending", |v| v.word).to_string();
    [result, word, note.map(|n| n.reason.to_string()).unwrap_or_default()]
}

/// The gate's step (once per tick while it is up): its phase and timer from the view, B, the answer.
fn gate_step(g: &mut GateSt, v: &lc::View, now: i64) {
    let req = so::GATE.with(|x| std::mem::take(&mut x.req));
    let exit = |code: u8, f: Option<lc::Fault>, sfx: i8| {
        so::GATE.with(|x| {
            x.exit = code;
            x.sfx = sfx;
            x.reason = f.map_or("", |f| f.reason).into();
        });
    };
    if so::GATE.with(|x| x.phase) == so::GATE_OFF {
        return;
    }
    if req == so::GREQ_CANCEL {
        if v.acct == Acct::SigningIn {
            log("A01 the sign-in is cancelled (B on the gate)");
            lc::send(Cmd::CancelSignIn);
            exit(so::GEXIT_MENU, Some(lc::A01), lc::A01.sfx);
        } else {
            log("B on the account check: back to the online menu");
            exit(so::GEXIT_MENU, None, 0);
        }
        so::GATE.with(|x| x.phase = so::GATE_OFF);
        return;
    }
    if v.gate_seq != g.seq0 {
        match v.gate_out {
            lc::GateOut::Ok => {
                if g.ok == 0 {
                    let name = match &v.acct {
                        Acct::SignedIn { name, .. } => name.clone(),
                        _ => String::new(),
                    };
                    so::GATE.with(|x| {
                        x.phase = so::GATE_SIGNED_IN;
                        x.name = name.as_str().into();
                        x.sfx = 1;
                    });
                }
                g.ok += 1;
                if g.ok >= GATE_OK_FRAMES {
                    exit(so::GEXIT_SELECT, None, -1);
                    so::GATE.with(|x| x.phase = so::GATE_OFF);
                }
            }
            lc::GateOut::Set => {
                exit(so::GEXIT_SELECT, None, 1);
                so::GATE.with(|x| x.phase = so::GATE_OFF);
            }
            lc::GateOut::Fault(f) => {
                exit(so::GEXIT_MENU, Some(f), f.sfx.max(0));
                so::GATE.with(|x| x.phase = so::GATE_OFF);
            }
            lc::GateOut::None => {}
        }
        return;
    }
    if v.acct == Acct::SigningIn {
        so::GATE.with(|x| {
            x.phase = so::GATE_BROWSER;
            x.secs = (v.sign_in_until - now).clamp(0, 5999) as i32;
        });
    } else {
        so::GATE.with(|x| x.phase = so::GATE_CHECKING);
        g.check += 1;
        if g.check >= GATE_CHECK_FRAMES {
            log("N01 the account check did not answer in 10 s");
            exit(so::GEXIT_MENU, Some(lc::N01), lc::N01.sfx);
            so::GATE.with(|x| x.phase = so::GATE_OFF);
        }
    }
}

#[cfg(test)]
#[path = "ladder_ranked_e2e.rs"]
mod e2e;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ladder_client::{Matched, Waiting};

    #[test]
    fn the_row_never_opens_the_browser_with_an_account() {
        assert_eq!(row_pick(&Acct::SignedIn { name: String::new(), code: None }), RowPick::Open);
        assert_eq!(row_pick(&Acct::SignedIn { name: "Me".into(), code: Some("ME#1".into()) }), RowPick::Open);
        assert_eq!(row_pick(&Acct::SigningIn), RowPick::Wait);
        assert_eq!(row_pick(&Acct::SignedOut), RowPick::SignIn);
    }

    #[test]
    fn panel_states() {
        assert_eq!(panel_state(&Queue::Queued { joined_at: 100 }, 142), (sc::LP_SEARCHING, 42, sc::CONN_MATCHMAKING));
        let w = Queue::Waiting(Waiting { set_id: 3, opponent: "Zest".into(), opponent_code: "ZEST#2".into(), until: 1180, seen: [true, false] });
        assert_eq!(panel_state(&w, 1000), (sc::LP_WAITING, 180, sc::CONN_OPPONENT_CONNECTING));
        // past the deadline the timer shows 0:00 until the site drops the pairing
        assert_eq!(panel_state(&w, 1300).1, 0);
        let m = Queue::Matched(Matched { set_id: 3, opponent: "Zest".into(), opponent_code: "ZEST#2".into(), best_of: 3, wins: [0, 0], ruleset: None, event: None, rejoin: None, procedure: None, stage: None });
        assert_eq!(panel_state(&m, 0).0, sc::LP_FOUND);
        assert_eq!(panel_state(&Queue::Idle, 0), (sc::LP_IDLE, 0, sc::CONN_IDLE));
        assert_eq!(panel_state(&Queue::Cooldown { until: 5 }, 0).0, sc::LP_IDLE);
        assert_eq!(opponent(&w).map(|o| o.1), Some("ZEST#2".into()));
        assert_eq!(kind_of(&w), Kind::Waiting);
    }

    /// A pairing waits for another online game: linked on another mode's select (or in its fight, where nothing runs)
    /// is busy; idle or still searching there is not, and the ladder's own select and set never are.
    #[test]
    fn busy_only_while_linked_elsewhere() {
        assert!(busy_on(true, so::MODE_UNRANKED, sc::CONN_SUCCESS, false));
        assert!(busy_on(true, so::MODE_UNRANKED, sc::CONN_OPPONENT_CONNECTING, false));
        assert!(!busy_on(true, so::MODE_UNRANKED, sc::CONN_MATCHMAKING, false));
        assert!(!busy_on(true, so::MODE_UNRANKED, sc::CONN_IDLE, false));
        assert!(!busy_on(true, so::MODE_RANKED, sc::CONN_OPPONENT_CONNECTING, false));
        assert!(!busy_on(true, so::MODE_DIRECT, sc::CONN_SUCCESS, true));
        assert!(!busy_on(false, so::MODE_UNRANKED, sc::CONN_SUCCESS, false));
    }

    /// Practice: the player leaves at the end of the current stock or after the notice.
    #[test]
    fn practice_notice() {
        assert!(!notice_due(10, [4, 4, 0, 0], [4, 4, 0, 0]));
        assert!(notice_due(10, [4, 4, 0, 0], [4, 3, 0, 0]));
        assert!(notice_due(NOTICE_FRAMES, [0; 4], [0; 4]));
        // training has no stocks: only the time
        assert!(!notice_due(NOTICE_FRAMES - 1, [0; 4], [0; 4]));
    }

    /// The set ends when one side has the majority, counted here.
    #[test]
    fn set_majority() {
        assert!(!lc::decided([1, 0], 3) && !lc::decided([1, 1], 3));
        assert!(lc::decided([2, 1], 3) && lc::decided([0, 2], 3));
        assert!(!lc::decided([2, 2], 5) && lc::decided([3, 1], 5));
    }

    /// G1: guided only when the site hands the step to the game AND the Direct peer is ours with both features.
    /// The test scripts' cues follow the cell: my declaration, my stage step on the strike screen with its open stages.
    #[test]
    fn proc_cues() {
        use melee_modes::tu::slippi_proc as sp;
        use melee_platform::script as ps;
        let mut p = sp::Proc { front: sp::PF_GUIDED, phase: sp::PH_PROCEDURE, step: sp::PS_CHAR, mine: true, ..Default::default() };
        assert_eq!(proc_cue(&p, false), (ps::CUE_MY_CHAR, 0));
        p.pending = true;
        assert_eq!(proc_cue(&p, false), (0, 0), "a declaration on its way");
        p = sp::Proc { step: sp::PS_STRIKE, pending: false, ..p };
        p.stages[0] = sp::StageTile { id: 2, look: sp::TL_OPEN, ..Default::default() };
        p.stages[1] = sp::StageTile { id: 3, look: sp::TL_OUT, ..Default::default() };
        p.stages[2] = sp::StageTile { id: 8, look: sp::TL_OPEN, ..Default::default() };
        assert_eq!(proc_cue(&p, false), (0, 0), "not on the strike screen yet");
        assert_eq!(proc_cue(&p, true), (ps::CUE_MY_STAGE, 1 << 2 | 1 << 8));
        assert_eq!(proc_cue(&sp::Proc { mine: false, ..p }, true), (ps::CUE_THEIRS, 0));
        assert_eq!(proc_cue(&sp::Proc { phase: sp::PH_READY, ..p }, false).0, ps::CUE_READY);
        assert_eq!(proc_cue(&sp::Proc { front: sp::PF_FALLBACK, ..p }, false).0, ps::CUE_FALLBACK);
        assert_eq!(proc_cue(&sp::Proc { front: sp::PF_FALLBACK, phase: sp::PH_READY, b8: Some(31), ..p }, false).0, ps::CUE_READY | ps::CUE_B8);
        assert_eq!(proc_cue(&sp::Proc::default(), false), (0, 0));
        // Dec 8: the READY cue was lit while the front was still pending (before the peer was linked)
        assert_eq!(proc_cue(&sp::Proc { front: sp::PF_PENDING, phase: sp::PH_READY, ..p }, false).0, 0, "no READY while pending");
    }

    /// Dec 8 (fallback, stock peer): game 2's pad script saw game 1's READY at once ("untilp 0x4 done after 0
    /// frames"). The READY cue is keyed to the game: once a game was played out on a game number's READY, that number's
    /// READY is not lit again (whatever the site still says) until the site's next game; a game with no winner (Slippi
    /// replays it) or another set lights it again.
    #[test]
    fn ready_cue_keyed_per_game() {
        use melee_platform::script as ps;
        let mut k = None;
        let other = ps::CUE_FALLBACK;
        // game 1's READY: lit, and keyed
        assert_eq!(key_ready(ps::CUE_READY | other, &mut k, 5, 1, 0, false), ps::CUE_READY | other);
        assert_eq!(key_ready(ps::CUE_READY, &mut k, 5, 1, 0, false), ps::CUE_READY, "still game 1, nothing played yet");
        // game 1 played out (a winner); the site still says game 1 READY: not lit for game 2's script
        assert_eq!(key_ready(ps::CUE_READY | other, &mut k, 5, 1, 1, true), other);
        assert_eq!(key_ready(ps::CUE_READY, &mut k, 5, 1, 1, true), 0);
        // the site's game 2: lit again
        assert_eq!(key_ready(ps::CUE_READY, &mut k, 5, 2, 1, true), ps::CUE_READY);
        // game 2 lost to a desync (no winner): its number is played again, READY again
        assert_eq!(key_ready(ps::CUE_READY, &mut k, 5, 2, 2, false), ps::CUE_READY);
        // another set's game 1
        let mut k2 = Some(CueKey { set: 5, game: 1, ended: 0 });
        assert_eq!(key_ready(ps::CUE_READY, &mut k2, 6, 1, 3, true), ps::CUE_READY);
        // no READY: nothing changes
        assert_eq!(key_ready(other, &mut k2, 6, 1, 4, true), other);
    }

    /// The select of a game just played never locks in on that game's `ready` again, whatever its revision; the next
    /// game's state, a lock-in that never reached a match, or a game Slippi replays (no winner) do.
    #[test]
    fn ready_after_the_game() {
        let l = Lock { set: 4, rev: 10, game: 1, ended: 0, carried_won: None };
        assert!(ready_stale(&l, 1, 1, true), "game 1 played, the site not moved on yet");
        // (a) Dec 8, set 4: game 1's `ready` bumped to rev 11 before the site counted game 1: still game 1, stale
        assert!(ready_stale(&Lock { rev: 10, ..l }, 1, 1, true), "a new revision of the game just played is stale");
        // (b) game 2's state (its procedure, then its `ready`) is not
        assert!(!ready_stale(&l, 2, 1, true), "the next game's state");
        assert!(!ready_stale(&l, 3, 2, true));
        assert!(!ready_stale(&l, 1, 0, true), "no game since the lock-in: lock in again");
        assert!(!ready_stale(&l, 1, 1, false), "a desync or a drop (no winner): Slippi replays game 1, lock in again");
        // carried over a relaunch: played in the window before, with its winner known there
        let c = Lock { ended: -1, carried_won: Some(true), ..l };
        assert!(ready_stale(&c, 1, 0, false), "carried: game 1 played, the site still on it");
        assert!(!ready_stale(&c, 2, 0, false), "carried, the site moved on");
        assert!(!ready_stale(&Lock { carried_won: Some(false), ..c }, 1, 0, true), "carried, a replayed game");
        // review: the site excluded game 2 after this side saw it won (`take_game_excluded` marks the lock): the same
        // number is played again, never pending forever
        let g2 = Lock { set: 4, rev: 17, game: 2, ended: 1, carried_won: None };
        assert!(ready_stale(&g2, 2, 2, true));
        assert!(!ready_stale(&Lock { carried_won: Some(false), ..g2 }, 2, 2, true), "excluded: lock in on game 2 again");
        assert_eq!(parse_lock_env("4:10:1:1"), Some(c));
        assert_eq!(parse_lock_env("4:10:1:0").map(|l| l.carried_won), Some(Some(false)));
        assert_eq!(parse_lock_env("4:10"), None, "an older build's set:rev");
        assert_eq!(parse_lock_env("x:10:1:1"), None);
    }

    /// Dec 8 (set 4, owner side): locked in for game 2, the opponent's link dropped on the select; the select sat on
    /// the error panel and never dialled again. A drop of a link that was up starts the between-games wait.
    #[test]
    fn a_drop_on_the_sets_select_dials_again() {
        use sc::{CONN_ERROR as E, CONN_IDLE as I, CONN_OPPONENT_CONNECTING as C, CONN_SUCCESS as S};
        assert_eq!(select_drop(true, true, S, false, false, true, false), SelectDrop::Linked);
        assert_eq!(select_drop(true, true, E, true, false, true, false), SelectDrop::Rejoin, "the link was up and dropped");
        assert_eq!(select_drop(true, true, I, true, false, true, false), SelectDrop::Rejoin, "the error cleared with Z first");
        assert_eq!(select_drop(true, true, E, false, false, true, false), SelectDrop::Unlinked, "a connect that never linked (C01)");
        assert_eq!(select_drop(true, true, E, true, true, true, false), SelectDrop::Keep, "a wait already on");
        assert_eq!(select_drop(true, true, E, true, false, false, false), SelectDrop::Unlinked, "nothing to dial");
        assert_eq!(select_drop(true, true, C, true, false, true, false), SelectDrop::Keep, "connecting");
        // review: the match or the strike screen in between keeps the mark, so a select that comes back to a dead
        // kept link dials again
        assert_eq!(select_drop(true, false, E, true, false, true, false), SelectDrop::Keep, "the match in between");
        assert_eq!(select_drop(false, false, E, true, false, true, false), SelectDrop::Unlinked, "no set");
        // Dec 8 audit: after the last game the winner's side closed the link; the loser sat on "the opponent
        // disconnected". A link closed after a game that most likely decided the set is the set-over screen
        assert_eq!(select_drop(true, true, E, true, false, true, true), SelectDrop::SetOver);
        assert_eq!(select_drop(true, true, E, false, false, true, true), SelectDrop::Unlinked, "never linked");
        assert_eq!(select_drop(true, true, S, true, false, true, true), SelectDrop::Linked);
    }

    /// Dec 8 staging: a bracket set matched at boot, the opponent not searching yet; the set's connect gave up after
    /// 60 s ("C01 Could not connect", the search cancelled) and never dialled again: only a restart helped. While the
    /// site still holds the set, C01 dials again after 5 s, then 10, 20, and every 30 s.
    #[test]
    fn a_c01_at_boot_dials_again_with_backoff() {
        use sc::{CONN_ERROR as E, CONN_MATCHMAKING as M};
        let held = RedialIn { held: true, on_set_select: true, conn: E, asking: false, leave: false, pending: false };
        let mut r: Option<Redial> = None;
        for want in [5, 10, 20, 30, 30] {
            let mut x = redial_after_c01(r, 4);
            assert_eq!((x.set, x.wait), (4, want * 60), "C01 after dial {}", x.attempt);
            for n in 1..want * 60 {
                assert_eq!(redial_step(&mut x, held), RedialAct::Wait, "frame {n} of {want} s");
            }
            assert_eq!(redial_step(&mut x, held), RedialAct::Dial, "after {want} s");
            // the dial asked for (idle, not yet taken), then searching (its own 60 s and C01 again): nothing more
            assert_eq!(redial_step(&mut x, RedialIn { conn: sc::CONN_IDLE, pending: true, ..held }), RedialAct::Wait);
            assert_eq!(redial_step(&mut x, RedialIn { conn: M, ..held }), RedialAct::Wait);
            r = Some(x);
        }
        // another set's C01 starts over at 5 s
        assert_eq!(redial_after_c01(r, 5).wait, 5 * 60);
        // linked: the wait is over
        let mut x = redial_after_c01(None, 4);
        assert_eq!(redial_step(&mut x, RedialIn { conn: sc::CONN_SUCCESS, ..held }), RedialAct::Drop);
    }

    /// Review: a re-dial whose search fails before its own 60 s (the matchmaker unreachable, the link's 30 s timeout)
    /// is not followed by a dial every tick: each dial arms the next wait of the backoff.
    #[test]
    fn a_failed_redial_waits_again() {
        use sc::{CONN_ERROR as E, CONN_IDLE as I, CONN_MATCHMAKING as M};
        let held = RedialIn { held: true, on_set_select: true, conn: E, asking: false, leave: false, pending: false };
        let mut x = redial_after_c01(None, 4);
        let mut dials = vec![];
        for n in 0..(5 + 10 + 20 + 30 + 30) * 60 + 2 {
            if redial_step(&mut x, held) == RedialAct::Dial {
                dials.push(n + 1);
                // taken at once and failed at once: idle, then the error again
                assert_eq!(redial_step(&mut x, RedialIn { conn: I, pending: true, ..held }), RedialAct::Wait);
                assert_eq!(redial_step(&mut x, RedialIn { conn: M, ..held }), RedialAct::Wait);
            }
        }
        let gaps: Vec<u32> = dials.windows(2).map(|w| (w[1] - w[0]) / 60).collect();
        assert_eq!((dials[0], gaps), (300, vec![10, 20, 30, 30]), "5, 10, 20, 30, 30 s");
        // the host took the search in the same frame as the dial but started none (idle, nothing pending): the wait
        // counts down, no dial every tick
        let mut x = redial_after_c01(None, 4);
        x.wait = 1;
        assert_eq!(redial_step(&mut x, held), RedialAct::Dial);
        for _ in 0..10 * 60 - 1 {
            assert_eq!(redial_step(&mut x, RedialIn { conn: I, ..held }), RedialAct::Wait);
        }
        assert_eq!(redial_step(&mut x, RedialIn { conn: I, ..held }), RedialAct::Dial);
    }

    /// No dial once the site says the set is over or it is gone (`held` false), or off the set's select.
    #[test]
    fn no_redial_once_the_set_is_over_or_gone() {
        let held = RedialIn { held: true, on_set_select: true, conn: sc::CONN_ERROR, asking: false, leave: false, pending: false };
        let mut x = redial_after_c01(None, 4);
        x.wait = 1;
        assert_eq!(redial_step(&mut x, RedialIn { held: false, ..held }), RedialAct::Drop, "the site: over or gone");
        let mut x = redial_after_c01(None, 4);
        x.wait = 1;
        assert_eq!(redial_step(&mut x, RedialIn { on_set_select: false, ..held }), RedialAct::Drop, "the select was left");
    }

    /// Z: a press clears the C01 panel and dials at once (as in the between-games wait); held, it asks "Forfeit set?"
    /// and nothing dials while it is held or asked; A forfeits and the re-dial is gone.
    #[test]
    fn z_leave_cancels_the_redial() {
        use melee_types::{HSD_PAD_A, HSD_PAD_Z};
        let (z, a) = (HSD_PAD_Z as u32, HSD_PAD_A as u32);
        let mut o = sc::Online { mode: so::MODE_DIRECT, conn: sc::CONN_ERROR, error: lc::C01.reason.into(), chosen: true, ..Default::default() };
        let mut x = redial_after_c01(None, 4);
        let held = RedialIn { held: true, on_set_select: true, conn: sc::CONN_ERROR, asking: false, leave: false, pending: false };
        let tick = |o: &sc::Online, confirm: bool| RedialIn { conn: o.conn, asking: redial_asking(o, confirm), pending: o.search_again, ..held };
        assert_eq!(redial_step(&mut x, tick(&o, false)), RedialAct::Wait, "the panel's wait");
        // a Z press (down for a few frames, then up): cleared, idle; dialled once Z is up, not while it is down
        let r = sc::mid_set_keys(&mut o, false, z, z);
        assert!(r.4);
        for _ in 0..5 {
            assert_eq!(redial_step(&mut x, tick(&o, false)), RedialAct::Wait, "Z down");
            sc::mid_set_keys(&mut o, false, 0, z);
        }
        sc::mid_set_keys(&mut o, false, 0, 0);
        assert_eq!(redial_step(&mut x, tick(&o, false)), RedialAct::Dial, "Z cleared the panel: dial now");
        // Z held from the error panel: no dial while it is held, nor while "Forfeit set?" is up
        let mut o = sc::Online { mode: so::MODE_DIRECT, conn: sc::CONN_ERROR, error: lc::C01.reason.into(), chosen: true, ..Default::default() };
        let mut x = redial_after_c01(None, 4);
        let mut confirm = sc::mid_set_keys(&mut o, false, z, z).0;
        assert_eq!(redial_step(&mut x, tick(&o, confirm)), RedialAct::Wait, "Z held");
        while !confirm {
            confirm = sc::mid_set_keys(&mut o, confirm, 0, z).0;
            assert_eq!(redial_step(&mut x, tick(&o, confirm)), RedialAct::Wait, "Z held or the question up");
        }
        for _ in 0..600 {
            let c = sc::mid_set_keys(&mut o, true, 0, 0).0;
            assert_eq!(redial_step(&mut x, tick(&o, c)), RedialAct::Wait, "the question up");
        }
        let r = sc::mid_set_keys(&mut o, true, a, a);
        assert_eq!(r.2, Some(sc::LREQ_FORFEIT), "A forfeits the set");
        assert_eq!(redial_step(&mut x, RedialIn { leave: true, ..tick(&o, false) }), RedialAct::Drop, "the set left: no re-dial");
    }

    /// The re-dial searches again; it never locks in on its own (a fresh session, no Start lock-in, no lock carried).
    #[test]
    fn the_redial_never_locks_in() {
        let mut o = sc::Online { mode: so::MODE_DIRECT, conn: sc::CONN_ERROR, error: lc::C01.reason.into(), lock: Some((20, 1)), lock_stage: Some(3), start_locks: true, chosen: true, cancel: true, ..Default::default() };
        redial_dial(&mut o);
        assert_eq!((o.conn, o.error.as_str(), o.search_again), (sc::CONN_IDLE, "", true));
        assert_eq!((o.lock, o.lock_stage, o.start_locks, o.local_ready), (None, None, false, false), "nothing locks in");
        assert!(o.chosen, "the fighter stays chosen");
        // what `take_search_again` hands the host: an idle select asked to search
        assert!(o.search_again && o.conn == sc::CONN_IDLE, "the host starts the search");
    }

    /// Set 13 (Dec 12): the set's place across Direct sessions, and the site's score for the cards.
    #[test]
    fn the_sets_place_survives_a_redial() {
        // the select counts games 0, 1: kept
        let (k, r) = set_place(None, 13, true, 0, 0);
        assert_eq!((k, r), (Some((13, 0)), None));
        let (k, r) = set_place(k, 13, true, 1, 0);
        assert_eq!((k, r), (Some((13, 1)), None));
        // off the set's select (the re-dial's ranked select, the match): kept, nothing written
        let (k, r) = set_place(k, 13, false, 0, 1);
        assert_eq!((k, r), (Some((13, 1)), None));
        // the re-dial's new Direct session counts 0 again: it gets the set's 1 back
        let (k, r) = set_place(k, 13, true, 0, 1);
        assert_eq!((k, r), (Some((13, 1)), Some(1)));
        // the link dropped after a played-out game 2 (the select never counted it): the floor, the site's count with
        // the game ended here, gives 2; a relaunched process with nothing kept too
        assert_eq!(set_place(Some((13, 1)), 13, true, 0, 2), (Some((13, 2)), Some(2)));
        assert_eq!(set_place(None, 13, true, 0, 2), (Some((13, 2)), Some(2)));
        // another set, or none: over
        assert_eq!(set_place(k, 14, true, 0, 0), (Some((14, 0)), None));
        assert_eq!(set_place(k, 0, false, 0, 0), (None, None));
        // the score: the site's queue answer, or its upload answer when newer; never a mix
        assert_eq!(site_wins(Some([1, 0]), Some([1, 0])), [1, 0]);
        assert_eq!(site_wins(Some([0, 0]), Some([1, 0])), [1, 0], "the upload's count came first");
        assert_eq!(site_wins(Some([1, 0]), Some([0, 0])), [1, 0], "the queue's newer");
        assert_eq!(site_wins(None, Some([0, 1])), [0, 1]);
        assert_eq!(site_wins(None, None), [0, 0]);
    }

    #[test]
    fn proc_front_table() {
        use ProcFront::*;
        for (has, front, ours, want) in [
            (false, Some("game"), true, Off),
            (false, None, false, Off),
            (true, Some("game"), true, Guided),
            (true, Some("game"), false, Fallback),
            (true, Some("web"), true, Fallback),
            (true, Some("web"), false, Fallback),
            (true, None, true, Fallback),
            (true, Some("later-kind"), true, Fallback),
        ] {
            assert_eq!(proc_front(has, front, ours), want, "{has} {front:?} {ours}");
        }
    }

    #[test]
    fn set_over_lines() {
        let v = lc::Verdict { set_id: 3, word: "Counted", wins: [2, 1], won: Some(true), forfeit: false, kind: melee_modes::tu::slippi_css::OverWord::Counted, over: true };
        assert_eq!(over_lines([1, 1], Some(v), None), ["Won 2-1".to_string(), "Counted".into(), String::new()]);
        assert_eq!(over_lines([0, 1], None, Some(lc::G04)), ["Lost 0-1".to_string(), "Pending".into(), "Set forfeited".into()]);
        let f = lc::Verdict { set_id: 3, word: "Counted", wins: [0, 0], won: Some(false), forfeit: true, kind: melee_modes::tu::slippi_css::OverWord::Counted, over: true };
        assert_eq!(over_lines([0, 0], Some(f), Some(lc::G05))[0], "Lost 0-0");
        // Dec 8 audit: a bracket set's pending answer carried 0-0 after a 2-0; both sides said "Lost 0-0"
        let p = lc::Verdict { set_id: 4, word: "Pending", wins: [0, 0], won: None, forfeit: false, kind: melee_modes::tu::slippi_css::OverWord::Pending, over: false };
        assert_eq!(over_lines([2, 0], Some(p), None)[..2], ["Won 2-0".to_string(), "Pending".into()]);
        assert_eq!(over_lines([0, 2], Some(p), None)[0], "Lost 0-2");
        assert_eq!(best_known(&[None, Some([0, 0]), Some([2, 0])]), [2, 0], "the procedure's score");
        // the typed note the set-over card reads, from the same faults
        assert_eq!(over_note(Some(lc::G04)), sc::OverNote::Forfeited);
        assert_eq!(over_note(Some(lc::U01)), sc::OverNote::SavedLater);
        assert_eq!(over_note(Some(lc::U02)), sc::OverNote::Refused);
        assert_eq!(over_note(Some(lc::G05)), sc::OverNote::None);
        assert_eq!(over_note(None), sc::OverNote::None);
        assert_eq!(best_known(&[Some([1, 1]), Some([1, 0]), None]), [1, 1], "the projection with the last game");
        assert_eq!(best_known(&[None, None, None]), [0, 0]);
    }
}
