//! Slippi's Ranked row is our ladder (docs/rust-port/notes/ladder-client.md, part 2b; owner's design, Dec 6). The
//! game-thread side: the online menu's ladder row, the ladder's panel on Slippi's online select, the found moment and
//! the connect over Slippi Direct, the set's score between games, and the queue going on while the player plays
//! another online mode or practises. The ladder thread (ladder_client.rs) owns every network call; this reads its last
//! view (`ladder_client::last_view`, never waiting) once per tick, outside online fights.
//!
//! - **The row.** Signed out: the browser sign-in, then the queue and the select (`Cmd::SignInJoin`). Signed in: the
//!   online select opens on the ladder's panel and the player is queued; a ready bracket set (the site's `matched` with
//!   an `event`) is played from the same place. Slippi's ranked matchmaking is never started (`slippi_online::take_pick`
//!   refuses it whatever asks).
//! - **The panel** is Slippi's own (`slippi_css::panel_lines`): "Searching for opponent" with the time in the queue,
//!   "Waiting on" the opponent with the ready check's time left, "Found:" and the opponent's name and code where
//!   Slippi shows "Playing:", then the set's games over Slippi Direct with the score by the header. Start queues
//!   again on the idle select, Z leaves the queue, B goes back to the menu and the queue goes on.
//! - **A pairing never interrupts a game.** On another mode's select, linked to an opponent, the ladder thread's polls
//!   say busy, so the site's ready check waits (up to 3 minutes) and the ticker shows the match waiting; once that
//!   select is free (the game over, back on it idle or searching) the ladder takes over. In an offline fight the
//!   ticker counts down and the player leaves at the end of the current stock or after [`NOTICE_FRAMES`].
//! - **The set** is played as a Direct set; its score and its end are the SITE's (its upload and queue answers,
//!   `ladder_client::site_says`), never counted here: when the site says the set is over, the online menu on the
//!   ladder row, and the matched strip is gone.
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

#[derive(Default)]
struct St {
    /// The row was picked signed out: the select opens once the sign-in is done.
    sign_in_open: bool,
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
}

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
        if fight == Fight::Online || self.e.is_none() {
            return None;
        }
        let v = lc::last_view();
        let now = crate::ladder_auth::now_unix();
        use std::sync::atomic::Ordering::Relaxed;
        so::LADDER_ON.store(so::enabled() && !matches!(v.acct, Acct::NotSetUp), Relaxed);
        so::LADDER_SIGNED_IN.store(matches!(v.acct, Acct::SignedIn { .. }), Relaxed);
        let kind = kind_of(&v.queue);
        let on_menu = self.cur.0 as u32 == melee_types::GM_MENU;
        let on_css = sc::active();
        let (mode, conn) = sc::with(|o| (o.mode, o.conn));
        let mut st = ST.with(|s| std::mem::take(&mut *s.borrow_mut()));
        let mut open = false;

        // the ladder row's pick
        match so::take_ranked() {
            so::RANKED_SIGN_IN => {
                // the menu's flag can be a tick behind the account: decide from the view
                match row_pick(&v.acct) {
                    RowPick::SignIn => {
                        log("the ladder row, signed out: the browser sign-in, then the queue");
                        lc::send(Cmd::SignInJoin);
                    }
                    RowPick::Open => log("the ladder row: signed in already, no browser; the select"),
                    RowPick::Wait => log("the ladder row: a sign-in is on, no second one"),
                }
                st.sign_in_open = true;
            }
            so::RANKED_OPEN => {
                if matches!(kind, Kind::Idle | Kind::Cooldown) {
                    lc::send(Cmd::Join);
                    st.hold = HOLD_FRAMES;
                    st.hold_from = kind;
                } else if kind == Kind::Matched && !lc::connect_pending() && lc::set_id() == 0 {
                    // a set already paired (or a bracket set): offer its connect again
                    lc::send(Cmd::Connect);
                }
            }
            _ => {}
        }
        if st.sign_in_open {
            match &v.acct {
                Acct::SignedIn { .. } if on_menu => {
                    st.sign_in_open = false;
                    open = true;
                }
                Acct::SignedOut if v.error.is_some() => st.sign_in_open = false,
                _ => {}
            }
        }
        // the select's own requests: Start queues, Z leaves
        let req = sc::LADDER.with(|l| std::mem::take(&mut l.req));
        match req {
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

        // in another online game: the polls say so
        let busy = busy_on(on_css, mode, conn, lc::set_id() != 0);
        if busy != st.busy {
            st.busy = busy;
            lc::send(Cmd::Busy(busy));
            log(if busy { "another online game is on: a pairing waits for it" } else { "free for a pairing" });
        }

        // the SITE says the set is over (its upload answer or its queue) while the select waits for a next game: the
        // select's link is closed and the player is back on the online menu (the client never leaves on its own count)
        if on_css && mode == so::MODE_DIRECT && lc::set_id() != 0 && lc::set_decided() {
            log("the site says the set is over: leaving the set's select");
            sc::with(|o| o.cancel = true);
            ST.with(|s| *s.borrow_mut() = st);
            self.ladder_set_over();
            return None;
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
            if !(on_css && sc::active()) {
                self.e.as_mut().unwrap().goto_mode(melee_types::GM_HANYU_CSS as u8);
            }
        }
        // the found moment, then the connect: Slippi Direct with the opponent's code, the set's stages
        if let Some((set, n)) = st.found.as_mut() {
            *n += 1;
            if *n >= FOUND_FRAMES && sc::active() {
                match lc::take_connect() {
                    Some(c) => {
                        log(&format!("set {}: connecting over Slippi Direct with {}", c.set_id, c.code));
                        sc::set_ladder_stages(&c.stages);
                        so::set_direct_code(&c.code);
                        so::repick(so::MODE_DIRECT);
                        st.autosearch = true;
                    }
                    None => log(&format!("set {set}: the connect was taken already")),
                }
                #[cfg(not(feature = "real-net"))]
                lc::test_score();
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

        // the panel
        let in_set = lc::set_id() != 0 && mode == so::MODE_DIRECT;
        let ranked = mode == so::MODE_RANKED;
        let mut lad = sc::ladder();
        lad.on = so::enabled() && (ranked || in_set);
        lad.expired = st.expired > 0;
        if let Some((name, code, event)) = opponent(&v.queue) {
            lad.name = name.as_str().into();
            lad.code = code.as_str().into();
            lad.event = event.as_deref().unwrap_or("").into();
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
        }
        let t = lc::tally().unwrap_or([0, 0]);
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

    /// The ladder set is over (its results shown): the online menu on the ladder row (`slippi_after_back`).
    pub(super) fn ladder_set_over(&mut self) -> bool {
        let t = lc::tally();
        log(&format!("set {} over here ({:?}): back to the online menu", lc::set_id(), t));
        lc::end_set();
        sc::LADDER.with(|l| *l = sc::Ladder::default());
        so::request_online_menu();
        let Some(e) = self.e.as_mut() else { return false };
        e.goto_mode(melee_types::GM_MENU as u8);
        true
    }
}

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
        let m = Queue::Matched(Matched { set_id: 3, opponent: "Zest".into(), opponent_code: "ZEST#2".into(), best_of: 3, wins: [0, 0], ruleset: None, event: None });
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
}
