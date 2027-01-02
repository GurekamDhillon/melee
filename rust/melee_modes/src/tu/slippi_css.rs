//! The Slippi online character select (`--slippi-menus on`), plan step 7. Logic follows Hero's `mu_slippi_css.c` and
//! the online major of `mu_slippi_menu.c` (Melee Unlocked, GPLv3, used with permission), native forms of Slippi's
//! Online/Menus CSS and Online Scene Gecko codes (GPL-2.0-or-later).
//!
//! GM_HANYU_CSS (unused in retail) becomes the online major, as on Slippi: its one state is the event-style one-door
//! character select (`gm_801B06B0(css, 0xE, ...)`, Hero's `css_prep`). The opponent comes first here (the code or the
//! queue was picked on the online menu, and the host's session searches as this screen opens); the screen shows the
//! search and the opponent (Hero's `text_think`), Start locks the fighter in once connected (`tx_lock_in`), and when
//! both are locked in the vanilla Start path leaves the screen (`mu_slippi_css_inputs` returning 1). The match then
//! runs in the host's match window (`play --slippi-peer`). B on the screen cancels the search and goes back to the
//! online menu.
//!
//! Direct follows Hero's winner / loser rule: the loser of the last game (the first game: the player in slot 0) goes
//! to the stage select on Start, picks, comes back and locks in with that stage; the winner locks in without one (the
//! loser's stage stands). Connected, holding Z disconnects (`DISCONNECT_HOLD_DELAY`) and the select stays up, idle
//! (Hero: the cleanup command, then `MU_SLP_MM_IDLE`); Start there searches again. Locked in, the fighter can't be
//! unselected and the colour can't change (Hero `mu_slippi_css_block_unselect` / `_block_costume_change`).
//!
//! The loser's stage select picks only from Hero's online stage set (`ONLINE_STAGES`); Random draws from it too.
//!
//! The quick chat (`mu_slippi_chat.c`, SlippiCSS.dat) is `slippi_chat`. Not ported (noted for later): Teams' colour
//! button.

#![allow(non_snake_case, non_upper_case_globals, static_mut_refs, clippy::missing_safety_doc)]

use super::slippi_online as so;
use super::support::*;
use core::sync::atomic::{AtomicBool, Ordering};
use melee_types::*;

/// Hero's MSRB connection states (`MU_SLP_MM_*`, Slippi's `ConnectionState`).
pub const CONN_IDLE: u8 = 0;
pub const CONN_INITIALIZING: u8 = 1;
pub const CONN_MATCHMAKING: u8 = 2;
pub const CONN_OPPONENT_CONNECTING: u8 = 3;
pub const CONN_SUCCESS: u8 = 4;
pub const CONN_ERROR: u8 = 5;

/// Hero's `MU_SLP_WINNER_*`: the last game's result, which decides Direct's stage pick.
pub const WINNER_NULL: u8 = 0;
pub const WINNER_WON: u8 = 1;
pub const WINNER_LOST: u8 = 2;
/// Hero's `DISCONNECT_HOLD_DELAY`: frames of Z held, connected, before the link is dropped.
pub const DISCONNECT_HOLD_DELAY: u16 = 48;

/// What the host's session and this screen share (Hero's match-state read, `mu_slippi_load_match_state`).
#[derive(Clone, Debug, Default)]
pub struct Online {
    pub mode: i32,
    pub conn: u8,
    /// Direct: the code searched for.
    pub search_code: Text<32>,
    /// The opponent's code once matchmaking answered.
    pub opp_code: Text<32>,
    pub error: Text<256>,
    pub local_ready: bool,
    pub remote_ready: bool,
    /// The screen's lock-in: the fighter (external id) and colour, for the session to send (Slippi's B5).
    pub lock: Option<(u8, u8)>,
    /// The screen was left with B: the session drops its search or link.
    pub cancel: bool,
    /// This side's player index in the link (0: the one who sent the request; set when connected).
    pub local_index: u8,
    /// The last game against this opponent (`WINNER_*`; Hero `st->is_winner`).
    pub winner: u8,
    /// The stage the loser picked on the stage select (Hero `st->chose_stage` + `picked_stage`).
    pub chose_stage: Option<u16>,
    /// The stage that goes with the lock-in (None: unset, the opponent's stands).
    pub lock_stage: Option<u16>,
    /// The form of a stage that `chose_stage` stands for, if any (`mnstagesel_forms.rs`).
    pub chose_form: Option<[u8; 8]>,
    /// The screen is leaving for the stage select (the loser's pick).
    pub to_sss: bool,
    /// Frames Z has been held while connected.
    pub z_hold: u16,
    /// Hold-Z disconnect: the session drops the link, the screen stays up, idle.
    pub disconnect: bool,
    /// Games played against this opponent before this one (0: the first).
    pub game: u32,
    /// Unselect / colour-change attempts refused while locked in (tests).
    pub refused: u32,
    /// Idle after a hold-Z disconnect: Start (a fighter chosen) searches again (Hero's `MU_SLP_MM_IDLE` case).
    pub search_again: bool,
    /// Slippi / Hero: the Start that searched also locked the fighter in; once connected the lock-in goes out with no
    /// second press.
    pub start_locks: bool,
    /// A fighter is chosen on the select (the vanilla flag; Hero `*char_chosen`), for the panel's first line.
    pub chosen: bool,
    /// The opponent was found gone as the select came back for the set's next game (the kept link already closed):
    /// the panel plays the disconnect sound once, as a drop seen on the select does (`text_think`).
    pub left_sound: bool,
    /// Both lock-ins went through and the session is handing the link to the match (`slippi_css_host` LOCKED): the
    /// match goes on whatever Z does from here (a late hold-Z or drain must not freeze the select on "Starting the
    /// match" with LOCKED left set, Nov 29 review).
    pub accepted: bool,
    /// The Direct peer's hello (`Client::peer_hello`, 0xDE): its feature bits, once it came (`None`: not yet, or a
    /// stock peer). Written by the session thread; the bracket procedure's front (melee/src/ladder_ranked.rs) reads it.
    pub peer_feats: Option<u32>,
    /// The opponent's lock-in came (their selections), and its stage when it carried one (B8, the fallback's check).
    pub theirs_in: bool,
    pub theirs_stage: Option<u16>,
    /// The opponent's fighter (external id) from their lock-in, for the set-flow cards' portraits.
    pub theirs_char: Option<u8>,
    /// The lock-in is held back (the fallback's non-chooser waits for the chooser's stage, B8): the session sends it
    /// once this is false.
    pub hold_lock: bool,
    /// A set's next game: this player's fighter and colour of the game before (`slippi_css_host::start_rematch`), the
    /// door's default when the select opens (`css_prep`). Only the default: nothing locks in by itself.
    pub set_pick: Option<(u8, u8)>,
    /// Unranked/idle return: the skin costume index before `at_lock` mapped it to `wire_color`.
    pub skin_pick: Option<(u8, u8)>,
}

/// Text kept inline, with no heap buffer: the select's shared state ([`Online`], [`USER`]) is written by host threads
/// (the session, the window) and must never own heap memory a rollback load could rewind (see [`HostCell`]). Longer
/// text is cut at a character boundary.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Text<const N: usize> {
    len: u16,
    b: [u8; N],
}
impl<const N: usize> Text<N> {
    pub const fn new() -> Self {
        Text { len: 0, b: [0; N] }
    }
    pub fn set(&mut self, s: &str) {
        let mut n = s.len().min(N);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        self.b[..n].copy_from_slice(&s.as_bytes()[..n]);
        self.len = n as u16;
    }
    pub fn as_str(&self) -> &str {
        // only ever set from a &str, cut at a char boundary
        core::str::from_utf8(&self.b[..self.len as usize]).unwrap_or("")
    }
    pub fn clear(&mut self) {
        self.len = 0;
    }
}
impl<const N: usize> Default for Text<N> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const N: usize> core::ops::Deref for Text<N> {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl<const N: usize> From<&str> for Text<N> {
    fn from(s: &str) -> Self {
        let mut t = Self::new();
        t.set(s);
        t
    }
}
impl<const N: usize> From<String> for Text<N> {
    fn from(s: String) -> Self {
        Self::from(s.as_str())
    }
}
impl<const N: usize> core::fmt::Debug for Text<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self.as_str(), f)
    }
}
impl<const N: usize> core::fmt::Display for Text<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A host-shared value kept off the rollback image. The `HostCell` static itself is immutable (a reference to its
/// slot and an init fn, never written, so nothing of it is in a snapshot). The slot is an `AtomicPtr` in
/// `melee_hoststate`, a host crate that snapmask leaves out of every snapshot. It points to a `Mutex<T>` allocated
/// straight from the system allocator (`std::alloc::System`, never the game arena, whatever thread or scope makes
/// it). Why: this crate's statics are game state, and a rollback load rewinds every byte of them
/// (`melee_engine::snapmask`). A `static X: Mutex<T>` a host thread writes during a match (a late session thread)
/// would be rewound under it: a heap header in `T` back to a freed buffer (a double free), the lock word back to
/// "held" (a hang), and the load's plain copy would race the host's atomics (round 3 reviews). `T` holds no heap
/// memory of its own (its text is [`Text`]). The block is made once per process and never freed.
/// (`melee_engine::arena::SysStatic` is the host crates' form; this crate cannot depend on the engine.)
pub struct HostCell<T: 'static> {
    slot: &'static core::sync::atomic::AtomicPtr<()>,
    init: fn() -> T,
}
impl<T: 'static> HostCell<T> {
    pub const fn new(slot: &'static core::sync::atomic::AtomicPtr<()>, init: fn() -> T) -> Self {
        HostCell { slot, init }
    }
    pub(super) fn cell(&self) -> &'static std::sync::Mutex<T> {
        use std::alloc::{GlobalAlloc, Layout, System};
        let p = self.slot.load(Ordering::Acquire) as *mut std::sync::Mutex<T>;
        if !p.is_null() {
            return unsafe { &*p };
        }
        let layout = Layout::new::<std::sync::Mutex<T>>();
        let b = unsafe { System.alloc(layout) } as *mut std::sync::Mutex<T>;
        assert!(!b.is_null(), "host cell: out of memory");
        unsafe { b.write(std::sync::Mutex::new((self.init)())) };
        match self.slot.compare_exchange(core::ptr::null_mut(), b as *mut (), Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => unsafe { &*b },
            Err(other) => {
                unsafe {
                    core::ptr::drop_in_place(b);
                    System.dealloc(b as *mut u8, layout);
                }
                unsafe { &*(other as *const std::sync::Mutex<T>) }
            }
        }
    }
    /// The slot this cell's pointer lives in (tests).
    pub fn slot(&self) -> *const core::sync::atomic::AtomicPtr<()> {
        self.slot
    }
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mut g = self.cell().lock().unwrap_or_else(|e| e.into_inner());
        f(&mut g)
    }
}

/// On every entry path (the host's `main_inner`, and `play::play`, which the core v1 host enters directly), before
/// the first match: the select's shared cells are made now. A later first use is safe too (the slot is off the image
/// and the block on the system heap); this keeps the allocation out of a match's first ticks.
pub fn init_host_cells() {
    ONLINE.cell();
    USER.cell();
    LADDER.cell();
    super::slippi_proc::PROC.cell();
    super::slippi_online::CODE_DONE.cell();
    CSS_CONFIRM.cell();
    super::slippi_chat::SHARED.cell();
}

/// The ladder's part of the online select (melee/src/ladder_ranked.rs writes it every menu tick from the ladder
/// thread's view; the select reads it for its panel and leaves the player's requests in `req`). Off the image, no
/// heap ([`HostCell`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ladder {
    /// The panel is the ladder's: the Ranked row's select, and a ladder set's games over Slippi Direct.
    pub on: bool,
    /// `LP_*`.
    pub phase: u8,
    /// Searching: seconds since the join; waiting: seconds left before the pairing is dropped.
    pub secs: i32,
    /// The opponent (the site's display name and connect code).
    pub name: Text<32>,
    pub code: Text<16>,
    /// The set's score, `[me, opponent]`.
    pub wins: [u8; 2],
    /// A bracket set's event name (the header).
    pub event: Text<32>,
    /// The opponent never came back in time and the pairing was dropped: searching again, with a note.
    pub expired: bool,
    /// The player's request for the host (`LREQ_*`), taken by the host.
    pub req: u8,
    /// A pairing was found: the panel plays the found sound once (in its own frame).
    pub sound: bool,
    /// A ladder set is on (its games, the wait between them): B does not leave the select (Melee's error sound), and
    /// holding Z asks "Forfeit set?" instead of dropping the link (ladder-flow-proposal, owner Dec 6).
    pub mid_set: bool,
    /// The "Forfeit set?" question is up: A forfeits ([`LREQ_FORFEIT`]), B goes back.
    pub confirm: bool,
    /// A ladder set (not a bracket set): every game on a random legal stage, no stage select (owner Dec 6).
    pub random_stage: bool,
    /// [`LP_REJOIN`]: why the set waits (`Opponent left`, `Connection lost`, `Waiting for the site`, ...); with `secs`
    /// under 0 nothing is dialled (no "Reconnecting to" line). [`LP_OVER`]: the result line
    /// (`Won 2-0`).
    pub line1: Text<32>,
    /// [`LP_OVER`]: the site's word (`Counted`, `Pending`, `Under review`).
    pub line2: Text<32>,
    /// [`LP_OVER`]: a problem of the set (`Set forfeited`, `Result saved, sending later`).
    pub line3: Text<32>,
    /// [`LP_OVER`]: the site counted the set (`line2` is its `Counted`, and `wins` its score); false while the word is
    /// pending or not a count, and outside the set-over screen. The set-over card names a winner only then.
    pub verdict: bool,
    /// [`LP_OVER`] with `verdict`: the site's winner (`Verdict.won`; a forfeit's need not follow the score).
    pub won: Option<bool>,
    /// [`LP_OVER`]: the site's word, typed (what `line2` says; the set-over card reads this, never the text).
    pub word: OverWord,
    /// [`LP_OVER`]: the set's problem, typed (what `line3` says).
    pub note: OverNote,
    /// [`LP_REJOIN`]: the set waits for the site's word (a forfeit, a claim, a game that may have decided the set):
    /// `line1` is `Waiting for the site`, typed (the set flow's connection panel reads this, never the text).
    pub site_word: bool,
}

/// The site's word on a finished set (`ladder_client::verdict_word`'s states, typed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverWord {
    /// Not answered yet, or the site still holds the set: the only word that is not final.
    #[default]
    Pending,
    Counted,
    /// `disputed`: under review.
    Review,
    /// `void`.
    NotCounted,
}

/// The set-over screen's note (`ladder_client` faults G04, U01, U02), typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverNote {
    #[default]
    None,
    /// G04.
    Forfeited,
    /// U01.
    SavedLater,
    /// U02.
    Refused,
}
/// No ladder panel state (idle: Start queues).
pub const LP_IDLE: u8 = 0;
/// In the queue.
pub const LP_SEARCHING: u8 = 1;
/// Paired; the opponent is finishing another game (the site's ready check, up to its deadline).
pub const LP_WAITING: u8 = 2;
/// Paired and both ready: the found moment, then the connect.
pub const LP_FOUND: u8 = 3;
/// The set's games over Slippi Direct (the session's own states drive the panel).
pub const LP_SET: u8 = 4;
/// Start on the idle ladder select: queue again.
pub const LREQ_JOIN: u8 = 1;
/// Z while searching or waiting: leave the queue.
pub const LREQ_LEAVE: u8 = 2;
/// The set's games are over or it waits for a dropped player: the between-games wait ("Reconnecting to").
pub const LP_REJOIN: u8 = 5;
/// The set is over: the result and the site's word (A or a few seconds: back to the online menu).
pub const LP_OVER: u8 = 6;
/// "Forfeit set?" answered A: the player leaves the set.
pub const LREQ_FORFEIT: u8 = 3;
/// A (or Start) on the set-over panel: back to the online menu at once.
pub const LREQ_DONE: u8 = 4;
/// B on the ladder's select before a set: the queue is left with the select (owner Dec 6: B leaves like Slippi).
pub const LREQ_BACK: u8 = 5;
/// Frames Z is held mid-set before "Forfeit set?" shows (2 s, the proposal's hold).
pub const FORFEIT_HOLD: u16 = 120;

pub static LADDER: HostCell<Ladder> = HostCell::new(&melee_hoststate::SELECT_LADDER, Ladder::default);
pub fn ladder() -> Ladder {
    LADDER.with(|l| *l)
}

pub static ONLINE: HostCell<Online> = HostCell::new(&melee_hoststate::SELECT_ONLINE, || Online {
    mode: -1,
    conn: CONN_IDLE,
    search_code: Text::new(),
    opp_code: Text::new(),
    error: Text::new(),
    local_ready: false,
    remote_ready: false,
    lock: None,
    cancel: false,
    local_index: 0,
    winner: WINNER_NULL,
    chose_stage: None,
    lock_stage: None,
    chose_form: None,
    to_sss: false,
    z_hold: 0,
    disconnect: false,
    game: 0,
    refused: 0,
    search_again: false,
    start_locks: false,
    chosen: false,
    left_sound: false,
    accepted: false,
    peer_feats: None,
    theirs_in: false,
    theirs_stage: None,
    theirs_char: None,
    hold_lock: false,
    set_pick: None,
    skin_pick: None,
});

pub fn with<R>(f: impl FnOnce(&mut Online) -> R) -> R {
    ONLINE.with(f)
}

/// The select's session number: every new search, rematch or opening of the select takes the next one. A host
/// thread working for an older number is cancelled (`cancelled`) and leaves the state alone (`go_idle_if`), so a
/// cancel followed at once by a new search (B and back in, or Z then Start) can never be lost to the new search's
/// fresh state (Nov 29 reviews).
// (In `melee_hoststate`: host threads read it at any time, so it is never in a rollback snapshot.)
use melee_hoststate::SELECT_SESSION as SESSION;
pub fn session() -> u64 {
    SESSION.load(Ordering::SeqCst)
}
fn next_session() {
    SESSION.fetch_add(1, Ordering::SeqCst);
}
/// The host's session `sess` is to stop: the select cancelled it (B, Z), or a newer session began.
pub fn cancelled(sess: u64) -> bool {
    with(|o| o.cancel) || session() != sess
}
/// Rollback games alive in this process (`RollbackLive` guards: one per `play_net::ModesGame`, made before its
/// first snapshot and dropped after its last load). While one is, no host thread writes the select's state.
// (In `melee_hoststate`, off the image: a load never rewinds it.)
use melee_hoststate::ROLLBACK_LIVE;
/// A rollback game is alive: held for its whole life by the game that takes snapshots (`play_net::ModesGame`).
pub struct RollbackLive(());
pub fn rollback_live() -> RollbackLive {
    ROLLBACK_LIVE.fetch_add(1, Ordering::SeqCst);
    RollbackLive(())
}
impl Drop for RollbackLive {
    fn drop(&mut self) {
        ROLLBACK_LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}
pub fn rollback_is_live() -> bool {
    ROLLBACK_LIVE.load(Ordering::SeqCst) > 0
}

/// Why a host write was refused (`with_session`).
fn refused(sess: u64, live: bool) -> bool {
    if live {
        eprintln!("online css: session {sess}: a write refused, a match is running (rollback live)");
    }
    live || session() != sess
}

/// The one way a host thread changes the select's state: for the host's session `sess` only, and never while a
/// rollback game is live (a late thread of a cancelled search must not change the select under a running match, nor
/// the state of a newer session; round 3 review). The check and the write are under the same lock as `begin` /
/// `wait_start`'s new number, so a session cannot begin between them. None: refused, nothing changed.
pub fn with_session<R>(sess: u64, f: impl FnOnce(&mut Online) -> R) -> Option<R> {
    with(|o| if refused(sess, rollback_is_live()) { None } else { Some(f(o)) })
}

/// The session's lock-in accepted (both sides locked in): set `accepted` for `sess` unless the select was cancelled
/// (B), is disconnecting (hold Z), moved on, or a match is running. The test and the write are one step under the
/// select's lock, as css_decide's cancel is (`exit_of` in the same lock), so a cancel and an accept can never both
/// win. False: not accepted, nothing changed.
pub fn accept(sess: u64) -> bool {
    with(|o| {
        if refused(sess, rollback_is_live()) || o.cancel || o.disconnect {
            return false;
        }
        o.accepted = true;
        true
    })
}

/// `go_idle_with` for the host's session `sess` only (a stale thread's late end changes nothing; nor does any end
/// while a match runs).
pub fn go_idle_if(sess: u64, f: impl FnOnce(&mut Online)) {
    let mut f = Some(f);
    let done = with(|o| {
        if refused(sess, rollback_is_live()) {
            return false;
        }
        let keep = (o.mode, o.search_code.clone(), o.chosen);
        *o = Online { mode: keep.0, conn: CONN_IDLE, search_code: keep.1, chosen: keep.2, ..Default::default() };
        (f.take().unwrap())(o);
        true
    });
    if done {
        eprintln!("online css: idle (disconnected); Start searches again");
    }
}

/// A new session for `mode` (the host calls it when it starts searching).
pub fn begin(mode: i32, search_code: &str) {
    with(|o| {
        next_session();
        *o = Online { mode, conn: CONN_INITIALIZING, search_code: search_code.into(), ..Default::default() };
    });
}

/// The link is closed after a hold-Z disconnect: the select stays up, idle (Hero `MU_SLP_MM_IDLE`), the fighter kept.
pub fn go_idle() {
    go_idle_with(|_| {});
}

/// `go_idle`, with `f` applied to the idle state under the same lock (the panel never sees the one without the other).
pub fn go_idle_with(f: impl FnOnce(&mut Online)) {
    with(|o| {
        let keep = (o.mode, o.search_code.clone(), o.chosen);
        *o = Online { mode: keep.0, conn: CONN_IDLE, search_code: keep.1, chosen: keep.2, ..Default::default() };
        f(o);
    });
    eprintln!("online css: idle (disconnected); Start searches again");
}

/// The select opens idle (Hero `MU_SLP_MM_IDLE`): no search until Start with a fighter chosen.
pub fn wait_start(mode: i32, search_code: &str) {
    with(|o| {
        next_session();
        *o = Online { mode, conn: CONN_IDLE, search_code: search_code.into(), ..Default::default() };
    });
    eprintln!("online css: idle; Start with a fighter chosen searches");
}

/// Idle and Start was pressed: the host starts the search again (once).
pub fn take_search_again() -> bool {
    with(|o| {
        let r = o.search_again && o.conn == CONN_IDLE;
        if r {
            o.search_again = false;
        }
        r
    })
}

/// The screen left with both locked in: the host starts the match (once).
static GO: AtomicBool = AtomicBool::new(false);
pub fn take_go() -> bool {
    GO.swap(false, Ordering::Relaxed)
}

/// The online major is on screen.
static ON_CSS: AtomicBool = AtomicBool::new(false);
pub fn active() -> bool {
    ON_CSS.load(Ordering::Relaxed) && so::enabled()
}

static mut CSS_DATA: CSSData = unsafe { core::mem::zeroed() };
static mut SSS_DATA: SSSData = unsafe { core::mem::zeroed() };
static mut STATES: [GameModeState; 3] = unsafe {
    [
        state(0, lbDvdPreload_3, Some(css_prep), Some(css_decide), GS_CSS, &raw mut CSS_DATA as *mut core::ffi::c_void, &raw mut CSS_DATA as *mut core::ffi::c_void),
        // Direct's stage pick (Hero: the CSS's scene request 1, MU_SLP_CB_SSS_LOCK_IN): back to the select after it
        state(1, lbDvdPreload_3, Some(sss_prep), Some(sss_decide), GS_SSS, &raw mut SSS_DATA as *mut core::ffi::c_void, &raw mut SSS_DATA as *mut core::ffi::c_void),
        end(),
    ]
};

/// Hero's online stage set (`g_allowed_stages`, external ids): Fountain of Dreams, Pokemon Stadium, Yoshi's Story,
/// Dream Land, Battlefield, Final Destination. The online stage select picks only these; the match's setup refuses others.
pub const ONLINE_STAGES: [u16; 6] = [0x02, 0x03, 0x08, 0x1C, 0x1F, 0x20];
pub fn stage_allowed(stage: u16) -> bool {
    let ladder = LADDER_STAGES.load(core::sync::atomic::Ordering::Relaxed);
    // the bit as `Ppc::pshl` defines it (0 past the width): no undefined shift for any stage id
    ONLINE_STAGES.contains(&stage) && (ladder == 0 || ladder & melee_core::ppc::Ppc::pshl(1u64, i64::from(stage)) != 0)
}

/// While a ladder set is on (melee/src/ladder_client.rs): the site's legal stages as a bit per external stage id, the
/// stage pick limited to them as well as to `ONLINE_STAGES`. 0: no limit. Host-set, menu-only (never read by a match).
static LADDER_STAGES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Limit the online stage pick to `stages` (their overlap with `ONLINE_STAGES`); an empty overlap sets no limit.
pub fn set_ladder_stages(stages: &[u16]) {
    let m = stages.iter().filter(|&&s| ONLINE_STAGES.contains(&s)).fold(0u64, |m, &s| m | melee_core::ppc::Ppc::pshl(1u64, i64::from(s)));
    LADDER_STAGES.store(m, core::sync::atomic::Ordering::Relaxed);
}

/// A ladder set's stage under the site's stage rule (melee/src/ladder_pick.rs; the site's `random_then_loser_picks`):
/// what Direct's chooser locks in with instead of a random legal stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetStage {
    /// No rule (the site has it off, or no ladder set): a random legal stage, as before.
    Off,
    /// The rule is on and the next game's stage is not known yet (the loser picks, or the site has not counted the
    /// last game): nothing locks in.
    Waiting,
    /// The site's stage for the next game.
    Chosen(u16),
}

/// [`SetStage`] as host-set, menu-only state (never read by a match): 0 off, 1 waiting, `0x10000 | stage` chosen.
static SET_STAGE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The host's [`SetStage`] for the set being played (ladder_pick.rs, every menu tick; `ladder_client::end_set`).
pub fn set_ladder_set_stage(s: SetStage) {
    let v = match s {
        SetStage::Off => 0,
        SetStage::Waiting => 1,
        SetStage::Chosen(st) => 0x10000 | u32::from(st),
    };
    SET_STAGE.store(v, core::sync::atomic::Ordering::Relaxed);
}

pub fn ladder_set_stage() -> SetStage {
    match SET_STAGE.load(core::sync::atomic::Ordering::Relaxed) {
        0 => SetStage::Off,
        1 => SetStage::Waiting,
        v => SetStage::Chosen((v & 0xFFFF) as u16),
    }
}

/// The online stage select is on screen (the loser's pick).
static ON_SSS: AtomicBool = AtomicBool::new(false);
pub fn on_sss() -> bool {
    ON_SSS.load(Ordering::Relaxed) && so::enabled()
}

/// A pick outside the online stage set, refused on the stage select.
pub fn refused_stage(stage: u16) {
    eprintln!("online css: stage {stage} is not in the online stage set: refused");
}

/// The stage select for the loser's pick: the select's players and rules go with it (`gmVsMelee_EnterSss`).
unsafe extern "C" fn sss_prep(state: *mut GameModeState) {
    let sss = super::gm_1A3F::gm_GetGameModeStateEnterData(state) as *mut SSSData;
    (*sss).vs = CSS_DATA.vs;
    super::gm_1601::gm_80167FC4(sss);
    ON_SSS.store(true, Ordering::Relaxed);
    if super::slippi_proc::enter_sss() {
        eprintln!("online css: stage select (the set's procedure: strikes, bans and picks)");
    } else {
        eprintln!("online css: stage select (the loser's pick)");
    }
}

/// The pick (Hero's SSS lock-in callback): the stage is kept and the select comes back, which locks in with it.
unsafe extern "C" fn sss_decide(state: *mut GameModeState) {
    let sss = super::gm_1A3F::gm_GetGameModeStateExitData(state) as *mut SSSData;
    ON_SSS.store(false, Ordering::Relaxed);
    let strikes = super::slippi_proc::leave_sss();
    // the procedure's stage select never picks: the site settles the stage (the chooser locks in with it)
    let picked = if (*sss).start_game != 0 && !strikes { Some((*sss).vs.start.rules.stkind as u16) } else { None };
    // never outside the online set (the select refuses those; anything else is dropped and picked again)
    let picked = picked.filter(|&s| stage_allowed(s));
    with(|o| {
        o.to_sss = false;
        o.chose_stage = picked;
    });
    match picked {
        Some(st) => eprintln!("online css: the loser picked stage {st}"),
        None => eprintln!("online css: stage select left without a pick"),
    }
    super::gm_1A3F::gm_SetNextGameModeStateId(0);
}

/// GM_HANYU_CSS becomes the online major (Hero `mu_slippi_scene_install`, Slippi main.asm). Called with the menus' install.
pub unsafe fn install_major() {
    if !so::enabled() {
        return;
    }
    for m in super::gmscdata::modes.iter_mut() {
        if m.kind as u32 == GM_HANYU_CSS as u32 {
            m.states = &raw mut STATES as *mut GameModeState;
            m.on_load = None;
            m.on_unload = None;
            m.on_init = None;
            break;
        }
    }
}

/// The online menu's pick goes on to this major (the menu's exit, `pending_mode`).
pub unsafe fn enter_from_menu() {
    let data = super::mnmain::ext::gm_GetCurrentSceneExitData() as *mut MenuExitData;
    (*data).pending_mode = GM_HANYU_CSS as s8;
    super::mnmain::ext::gm_801A4B60();
}

unsafe fn ev() -> *mut EventData {
    &raw mut (*super::gmevent::ext::gmMainLib_804D3EE0).vs.unk_530
}

/// CSSScenePrep (Hero `css_prep`): the event-style one-door select.
unsafe extern "C" fn css_prep(state: *mut GameModeState) {
    let ev = ev();
    let css = super::gm_1A3F::gm_GetGameModeStateEnterData(state) as *mut CSSData;
    // a set's next game: the door starts on this player's fighter of the game before (Dec 7: game 2 opened on the
    // default fighter; the event data the select restores from is not the set's record)
    // once per select: the way back from the stage select (Direct's loser, a strike) keeps what the player chose
    // before it (review: a second css_prep put the last game's fighter back, and the return locked it in)
    let (ck, mut color) = door_default(with(|o| (o.game, o.set_pick.take())), ((*ev).x2, (*ev).x3));
    if let Some((lck, lcol)) = with(|o| o.skin_pick.take()) {
        if lck as i8 == ck {
            color = lcol;
        }
    }
    // a set's later game opens on its last fighter: the first A asks rather than lifting the puck (Task 10)
    let lad = ladder();
    let preset = (ck, color) != ((*ev).x2, (*ev).x3) && lad.on && lad.mid_set;
    CSS_CONFIRM.with(|c| *c = CssConfirm::opened(preset));
    a_ignored_reset();
    if (ck, color) != ((*ev).x2, (*ev).x3) {
        eprintln!("online css: the door starts on fighter {ck} colour {color} (this player's of the set's last game)");
        (*ev).x2 = ck;
        (*ev).x3 = color;
    }
    super::gm_1B03::gm_801B06B0(&mut *css, 0xE, (*ev).x2, 0, (*ev).x3 as i8, (*ev).nametag, 0, (*ev).x6);
    melee_runtime::tu::lbdvd::lbDvd_SetupVsPreloadCache();
    ON_CSS.store(true, Ordering::Relaxed);
    TEXT = core::ptr::null_mut();
    SHOWN = [const { String::new() }; LINES];
    // Slippi's SceneLoadCSS zeroes the CSS data table on every load (Hero: `memset(&dt, 0, ...)`), the previous
    // lock-in and connection states with it: the sound edges start fresh. Kept from the last select (locked in,
    // connected), a set's next game played the "back" sound on entry (Nov 29: every rematch).
    PREV_LOCK = false;
    PREV_CONN = CONN_IDLE;
    FRAME = 0;
    eprintln!("online css: entered ({})", so::mode_name(with(|o| o.mode)));
}

/// The door's fighter and colour as the select opens (pure, tested): `(game, set_pick)` from the select's state, `ev`
/// the event data's (what the select restores otherwise). A set's later game (`game` > 0) with a known pick starts
/// on it; the first game, or no pick, keeps `ev`.
pub fn set_skin_pick(pick: Option<(u8, u8)>) {
    with(|o| o.skin_pick = pick);
}

pub fn door_default((game, set_pick): (u32, Option<(u8, u8)>), ev: (i8, u8)) -> (i8, u8) {
    match set_pick {
        Some((ck, color)) if game > 0 && (ck as usize) < CKind_Playable_Count as usize => (ck as i8, color),
        _ => ev,
    }
}

/// CSSSceneDecide (Hero `css_decide`): B goes back to the online menu; a start with both locked in, to the match.
unsafe extern "C" fn css_decide(state: *mut GameModeState) {
    let css = super::gm_1A3F::gm_GetGameModeStateExitData(state) as *mut CSSData;
    ON_CSS.store(false, Ordering::Relaxed);
    TEXT = core::ptr::null_mut();
    let pending = (*css).pending_scene_change;
    // the choice and its cancel in one step under the select's lock: the session's `accept` cannot land between them
    let (conn, accepted, exit) = with(|o| {
        let exit = exit_of(pending, o.to_sss, o.disconnect, o.accepted);
        if exit == Exit::Cancel {
            o.cancel = true;
        }
        (o.conn, o.accepted, exit)
    });
    eprintln!("online css: exit request {pending} connection {conn}");
    if accepted && (*css).pending_scene_change == 2 {
        // round 3: a held B after both lock-ins cancelled the select, but the session (accepted) never reads the
        // cancel again: LOCKED stayed set and no search could ever start. The match goes on, as on Slippi.
        eprintln!("online css: back held after both locked in: the match goes on");
    }
    if exit == Exit::Sss {
        // the fighter is kept for the way back (the event-style select restores it), and the stage select is next
        let ev = ev();
        super::gmevent::ext::gm_801B0730(css, &raw mut (*ev).x2, core::ptr::null_mut(), &raw mut (*ev).x3, &raw mut (*ev).nametag, core::ptr::null_mut());
        super::gm_1A3F::gm_SetNextGameModeStateId(1);
        eprintln!("online css: the loser goes to the stage select");
        return;
    }
    if exit == Exit::Cancel {
        eprintln!("online css: cancelled, back to the online menu");
        super::menu_rows::back_from_yougame();
        if with(|o| o.mode) == so::MODE_RANKED {
            // B on the ladder's select: the queue goes with it (owner Dec 6: B leaves like Slippi's)
            LADDER.with(|l| l.req = LREQ_BACK);
        }
        super::gm_1A3F::gm_ChangeGameModeAfterCurrentScene(GM_MENU as i32);
        return;
    }
    let ev = ev();
    super::gmevent::ext::gm_801B0730(css, &raw mut (*ev).x2, core::ptr::null_mut(), &raw mut (*ev).x3, &raw mut (*ev).nametag, core::ptr::null_mut());
    (*ev).x8 = -1;
    (*ev).x9 = -1;
    (*ev).xA = -1;
    GO.store(true, Ordering::Relaxed);
    // the host's match window takes over from here; the menu is what shows meanwhile
    super::gm_1A3F::gm_ChangeGameModeAfterCurrentScene(GM_MENU as i32);
}

/// Where the select goes when it is left (`css_decide`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// Direct's loser: the stage select, then back here.
    Sss,
    /// Back to the online menu; the session is cancelled.
    Cancel,
    /// The match.
    Go,
}

/// `css_decide`'s choice from the exit request (`pending_scene_change`, 2: back held) and the select's state. Once the
/// session accepted both lock-ins the match goes on whatever the request: the session no longer reads a cancel.
pub fn exit_of(pending: u8, to_sss: bool, disconnect: bool, accepted: bool) -> Exit {
    if accepted {
        return Exit::Go;
    }
    if to_sss && !disconnect && pending != 2 {
        return Exit::Sss;
    }
    if pending == 2 {
        return Exit::Cancel;
    }
    Exit::Go
}

/// HandleInputsOnCSS (Hero `mu_slippi_css_inputs`) at the CSS's Start test: returns the trigger the vanilla path sees.
/// Start locks the fighter in once connected; Start reaches the vanilla path (which leaves the screen) only when both
/// players are locked in, or when Direct's loser leaves for the stage select. `held`: the port's held buttons (hold
/// Z); `ready`: the vanilla "a fighter is chosen" flag; `ck`/`color`: the door's fighter.
pub unsafe fn inputs(trigger: u32, held: u32, ready: bool, ck: i8, color: u8) -> u32 {
    const START: u32 = HSD_PAD_START as u32;
    const Z: u32 = HSD_PAD_Z as u32;
    let (conn, local, remote, mode) = with(|o| {
        o.chosen = ready && ck >= 0;
        (o.conn, o.local_ready, o.remote_ready, o.mode)
    });
    text_think();
    let lad = ladder();
    if trigger & START != 0 && !local {
        eprintln!("online css: Start (connection {conn}, fighter chosen {ready}, fighter {ck})");
    }
    // the set flows' confirm (Task 10): only where it runs is anything asked or masked
    let runs = confirm_runs(mode, &lad, &super::slippi_proc::proc());
    let closed = CSS_CONFIRM.with(|c| {
        let was = c.confirm.ask.is_some();
        css_gate(c, runs, conn == CONN_SUCCESS, trigger, ready);
        was && c.confirm.ask.is_none()
    });
    if closed {
        // never silent (Dec 9 live set 9): a question that goes with no A / B says why
        eprintln!("online css: the lock-in question closed by itself ({}, connection {conn}, {})", if runs { "the link is not up" } else { "the select left the set flow" }, path_state(mode == so::MODE_DIRECT, &lad, &super::slippi_proc::proc()));
    }
    if mode == so::MODE_RANKED {
        // the ladder's select (melee/src/ladder_ranked.rs): its states come from the ladder, never from a Slippi
        // session; Start (a fighter chosen) queues again, Z leaves the queue. Nothing here locks in or searches.
        ranked_inputs(trigger, conn, ready && ck >= 0);
        a_ignored(trigger, || format!("the select is the ladder's queue (Ranked, connection {conn}): Start queues, nothing locks in"));
        return trigger & !START;
    }
    // a ladder set's games: hold Z asks "Forfeit set?" (A forfeits, B goes back); Z never drops the link by itself
    let (trigger, held) = if lad.on && lad.mid_set {
        let (confirm, z, req, sfx, cleared) = with(|o| mid_set_keys(o, lad.confirm, trigger, held));
        if cleared {
            // Dec 8: locked in for game 2, the link dropped; Z was kept from the error panel and the select stayed
            // locked in on it ("unselect refused"), with no way out
            eprintln!("online css: ladder set: Z, error cleared (the lock-in goes with the link; the set dials again)");
        }
        if confirm != lad.confirm || req.is_some() {
            LADDER.with(|l| {
                l.confirm = confirm;
                if let Some(r) = req {
                    l.req = r;
                }
            });
            eprintln!("online css: ladder set: {}", if req.is_some() { "forfeit confirmed" } else if confirm { "hold Z: Forfeit set?" } else { "forfeit declined" });
        }
        let _ = z;
        if let Some(id) = sfx {
            super::mnmain::ext::lbAudioAx_80024030(id);
        }
        if confirm || req.is_some() {
            // the question is up (or just answered): nothing locks in or leaves this frame, and no "LOCK IN?" with it
            CSS_CONFIRM.with(|c| c.confirm = Default::default());
            a_ignored(trigger, || "Forfeit set? is up: A answers it".into());
            return trigger & !START;
        }
        (trigger & !Z, held & !Z)
    } else {
        (trigger, held)
    };
    if conn == CONN_IDLE {
        // Hero's MU_SLP_MM_IDLE case: Start with a fighter chosen searches again (the host restarts the session)
        if trigger & START != 0 && ready && ck >= 0 {
            with(|o| {
                if !o.search_again {
                    o.search_again = true;
                    o.start_locks = true;
                    o.winner = WINNER_NULL;
                    o.chose_stage = None;
                    o.error.clear(); // the "opponent left" note goes with the new search
                    eprintln!("online css: idle: Start, searching again");
                }
            });
        }
        a_ignored(trigger, || "the select is idle (no link): Start searches".into());
        return trigger & !START;
    }
    if trigger & Z != 0 && matches!(conn, CONN_INITIALIZING | CONN_MATCHMAKING | CONN_OPPONENT_CONNECTING | CONN_ERROR) {
        // HandleInputsOnCSS (Hero `mu_slippi_css_inputs`): a Z press while searching, connecting or on an error runs
        // the cleanup and the select stays up, idle ("Press Z to cancel" / "Press Z to clear error"); B still leaves
        // for the online menu. An error's session is over: idle at once. A live one drops its search or link and goes
        // idle itself (the host's `disconnect` path, as hold Z's).
        if conn == CONN_ERROR {
            eprintln!("online css: Z: error cleared");
            go_idle();
        } else {
            let first = with(|o| {
                let first = !o.disconnect;
                o.cancel = true;
                o.disconnect = true;
                first
            });
            if first {
                eprintln!("online css: Z: cancelling (connection {conn})");
            }
        }
        return trigger & !START;
    }
    if conn != CONN_SUCCESS {
        a_ignored(trigger, || format!("not connected yet (connection {conn})"));
        return trigger & !START;
    }
    match connected_gate(with(|o| (o.accepted, o.disconnect)), local && remote && ready) {
        Gate::Go => return trigger | START,
        Gate::Hold => {
            a_ignored(trigger, || "both lock-ins accepted, or a disconnect draining: nothing locks in".into());
            return trigger & !START;
        }
        Gate::On => {}
    }
    // connected: hold Z to disconnect (the session drops the link; the screen stays up, idle)
    let gone = with(|o| {
        if held & Z != 0 {
            o.z_hold += 1;
            if o.z_hold > DISCONNECT_HOLD_DELAY {
                o.z_hold = 0;
                o.disconnect = true;
                o.cancel = true;
                return true;
            }
        } else {
            o.z_hold = 0;
        }
        false
    });
    if gone {
        // Hero: the cleanup command (0xBA, the Z reason); the select stays up and goes idle once the link is closed
        eprintln!("online css: hold Z: disconnecting");
        return trigger & !START;
    }
    if local && remote && ready {
        return trigger | START;
    }
    let direct = mode == so::MODE_DIRECT;
    // a session's first game: the player in slot 0 picks the stage, as the loser of a game picks the next one
    let (winner, mut chose) = with(|o| {
        if direct && o.winner == WINNER_NULL {
            o.winner = if o.local_index == 0 { WINNER_LOST } else { WINNER_WON };
            o.chose_stage = None;
            eprintln!("online css: no game yet, local index {} {} the stage", o.local_index, if o.local_index == 0 { "picks" } else { "waits for" });
        }
        (o.winner, o.chose_stage)
    });
    // the search's Start locked the fighter in (Slippi: one press, then the match loads by itself)
    let auto = with(|o| core::mem::take(&mut o.start_locks));
    // a bracket set's procedure (scratch/bracket-strikes-plan.md G4-G7): never on a ladder set or outside a set
    let pr = super::slippi_proc::proc();
    // (a ladder set is the ladder flow whatever the procedure's front says, as `flow_of` and `confirm_runs` have it:
    // Dec 9 live test, game 2's loser had its "LOCK IN?" up from the ladder path, then the fallback branch below
    // returned every frame without a word, and A never reached the question again)
    if select_path(direct, &lad, &pr) == SelectPath::Procedure {
        use super::slippi_proc as sp;
        let chooser = winner == WINNER_LOST;
        match pr.front {
            // the peer's hello is not known yet (the link just came up): nothing locks in for that moment
            sp::PF_PENDING => {
                a_ignored(trigger, || format!("a bracket set's procedure is pending (the peer's hello, or the site's state): {}", path_state(direct, &lad, &pr)));
                return trigger & !START;
            }
            sp::PF_GUIDED => {
                // the character step's declaration goes out on the confirm's Send only (A, A); START declares nothing
                let locked = local || with(|o| o.lock.is_some());
                let opt_pending = super::setflow_opt::OPT.with(|o| o.mv.is_some());
                let mut c = CSS_CONFIRM.with(|c| *c);
                let asked = c.confirm.ask;
                let held = sp::board_held(pr.game_no);
                let act = guided_set_frame(&mut c, &pr, trigger, ready, ck, color, chooser, locked, opt_pending, held);
                CSS_CONFIRM.with(|x| *x = c);
                if c.confirm.ask.is_some() && c.confirm.ask != asked {
                    eprintln!("online css: procedure: lock in fighter {ck}? (A confirm, B back)");
                }
                match act {
                    sp::CssAct::None => {}
                    sp::CssAct::Sfx(id) => super::mnmain::ext::lbAudioAx_80024030(id),
                    sp::CssAct::Req(r, id) => {
                        apply_req(r, &pr);
                        super::mnmain::ext::lbAudioAx_80024030(id);
                        eprintln!("online css: procedure: {r:?}");
                    }
                    sp::CssAct::ToSss => {
                        with(|o| {
                            o.to_sss = true;
                            o.chose_stage = None;
                        });
                        eprintln!("online css: procedure: a stage step: to the stage select");
                        return trigger | START;
                    }
                    sp::CssAct::Lock { ck, color, stage } => {
                        sp::note_lock(pr.rev);
                        with(|o| {
                            o.lock = Some((ck, color));
                            o.lock_stage = stage;
                        });
                        super::mnmain::ext::lbAudioAx_80024030(1);
                        eprintln!("online css: procedure: ready: locked in by itself, fighter {ck} colour {color} stage {}", stage.map_or("unset".to_string(), |s| s.to_string()));
                    }
                }
                return trigger & !START;
            }
            _ => {
                // the fallback: the set page settles the game first; then the chooser's stage is the site's
                if pr.b8.is_some() {
                    if trigger & (HSD_PAD_A as u32) != 0 && pr.req == sp::ProcReq::None {
                        sp::PROC.with(|p| p.req = sp::ProcReq::Keep);
                        super::mnmain::ext::lbAudioAx_80024030(1);
                        eprintln!("online css: procedure: B8: A, the chooser's stage is played (Keep)");
                    }
                    return trigger & !START;
                }
                if !sp::fallback_may_lock(&pr) {
                    if trigger & START != 0 {
                        super::mnmain::ext::lbAudioAx_80024030(3);
                    }
                    a_ignored(trigger, || format!("the set page decides this game first (fallback): {}", path_state(direct, &lad, &pr)));
                    return trigger & !START;
                }
                if let Some(st) = sp::fallback_stage(chooser, pr.chosen) {
                    if chose != Some(st) {
                        eprintln!("online css: procedure: the set page's stage {st} goes with the lock-in");
                        with(|o| (o.chose_stage, o.chose_form) = (Some(st), None));
                        chose = Some(st);
                    }
                }
            }
        }
    }
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.subsec_nanos());
    let random_stage = lad.on && lad.random_stage;
    let ladder_flow = select_path(direct, &lad, &pr) == SelectPath::Ladder;
    let tail = if ladder_flow {
        // a ladder set (Task 10): the fighter chosen asks "LOCK IN?"; A sends, B goes back; START locks nothing
        let mut c = CSS_CONFIRM.with(|c| *c);
        let asked = c.confirm.ask;
        let pending = pr.front == super::slippi_proc::PF_PENDING;
        // the site's stage rule: the loser's pick is on (melee/src/ladder_pick.rs writes it as a guided pick step):
        // both players go to the stage select, the strike board's pick (the picker picks, the other watches)
        let locked = local || with(|o| o.lock.is_some());
        if super::slippi_proc::ladder_pick_to_sss(&pr, ready, ck, locked, super::slippi_proc::BOARD_HOLD.load(Ordering::Relaxed) != 0) {
            with(|o| {
                o.to_sss = true;
                o.chose_stage = None;
            });
            CSS_CONFIRM.with(|c| c.confirm = Default::default());
            eprintln!("online css: ladder set: the stage pick ({}): to the stage select", if pr.mine { "mine" } else { "the opponent's" });
            return trigger | START;
        }
        let (act, tail) = with(|o| ladder_flow_frame(&mut c, o, trigger, ready, ck, color, local, winner, chose, random_stage, seed, pending));
        CSS_CONFIRM.with(|x| *x = c);
        if trigger & (HSD_PAD_A as u32) != 0 && !local && ready && ck >= 0 && with(|o| o.lock.is_none() && ladder_waits(pending, o)) {
            // never silent (Dec 9): an A that cannot ask says what it waits for
            let why = if pending {
                "the procedure is pending (the peer's hello, or the site counting the last game)"
            } else if ladder_set_stage() == SetStage::Waiting {
                "the set's stage is not chosen yet (the stage rule)"
            } else {
                "the lock-in is held (the last game may have decided the set)"
            };
            eprintln!("online css: ladder set: A waits: {why}");
        }
        if c.confirm.ask.is_some() && c.confirm.ask != asked {
            eprintln!("online css: ladder set: lock in fighter {ck}? (A confirm, B back)");
        }
        match (act, tail) {
            (super::setflow_confirm::ConfirmAct::Cancel, _) => eprintln!("online css: ladder set: lock-in question closed"),
            (super::setflow_confirm::ConfirmAct::Send(_), Tail::None) => eprintln!("online css: ladder set: A confirmed but nothing locked in (fighter {ck}, chosen {ready}, locked {local})"),
            (_, Tail::ToSss) => eprintln!("online css: ladder set: the loser goes to the stage select (no random stage)"),
            (super::setflow_confirm::ConfirmAct::None, Tail::None) => {
                let (lock, held) = with(|o| (o.lock, o.hold_lock));
                if !(lock.is_none() && !local && ready && ck >= 0 && ladder_waits(pending, &Online { hold_lock: held, ..Default::default() })) {
                    a_ignored(trigger, || format!("ladder set: nothing to ask (fighter {ck}, chosen {ready}, my lock-in {lock:?}, sent {local}, last game {winner}, stage {chose:?}, door start {:?})", c.door));
                }
            }
            _ => {}
        }
        tail
    } else {
        let mut advance = advance_of(false, trigger, auto, local, false);
        if auto {
            eprintln!("online css: connected; the search's Start locks in (no second press)");
        }
        if !advance && direct && winner == WINNER_LOST && chose.is_some() {
            advance = true; // back from the stage select: the pick locks in
        }
        if !advance && !local {
            a_ignored(trigger, || format!("no set flow on this select: Start locks in ({})", path_state(direct, &lad, &pr)));
        }
        with(|o| lock_tail(o, advance, local, ready, ck, color, direct, winner, chose, random_stage, seed))
    };
    match tail {
        // the vanilla path leaves the screen; css_decide goes on to the stage select
        Tail::ToSss => return trigger | START,
        Tail::Locked(_) => super::mnmain::ext::lbAudioAx_80024030(1),
        Tail::None => {}
    }
    trigger & !START
}

/// The last reason an A press was ignored on the online select ([`a_ignored`]). Menu-thread only.
thread_local! {
    static A_IGNORED: core::cell::RefCell<String> = const { core::cell::RefCell::new(String::new()) };
}

/// The select's Start test did not run this frame (`mnCharSel_804D6CF2 != 0`: the vanilla "ready" banner is hidden
/// or counting down, so `inputs` is not called): an A then says so, once (never silent, Dec 9).
pub fn a_ignored_not_reached(trigger: u32, cf2: u8, banner: u8) {
    if active() {
        a_ignored(trigger, || format!("the select's ready test did not run (wait {cf2}, ready banner {banner}): no fighter placed for the vanilla select, or a hand holding its puck"));
    }
}

/// An A press that the select ignores says why, once per reason in a row (Dec 9 set 9: game 2's loser pressed A for
/// 2500 ticks after one "LOCK IN?" with no line at all). A new select session starts over ([`a_ignored_reset`]).
fn a_ignored(trigger: u32, why: impl FnOnce() -> String) {
    if trigger & HSD_PAD_A as u32 == 0 {
        return;
    }
    let why = why();
    A_IGNORED.with(|l| {
        let mut last = l.borrow_mut();
        if *last != why {
            eprintln!("online css: A ignored: {why}");
            *last = why;
        }
    });
}

/// A new select: the next ignored A says its reason again.
pub fn a_ignored_reset() {
    A_IGNORED.with(|l| l.borrow_mut().clear());
}

/// The select path's inputs for an ignored A's line.
fn path_state(direct: bool, lad: &Ladder, pr: &super::slippi_proc::Proc) -> String {
    format!("direct {direct}, ladder on {}, mid-set {}, random stage {}, event {:?}, front {}", lad.on, lad.mid_set, lad.random_stage, lad.event.as_str(), pr.front)
}

/// One frame of the mid-set Z hold and the "Forfeit set?" question (pure, tested): `(confirm, z_hold, request, sound)`.
/// Z held [`FORFEIT_HOLD`] frames asks (sound 1); on the question A forfeits ([`LREQ_FORFEIT`]) and B goes back
/// (sound 0).
pub fn forfeit_step(confirm: bool, z_hold: u16, trigger: u32, held: u32) -> (bool, u16, Option<u8>, Option<i32>) {
    const A: u32 = HSD_PAD_A as u32;
    const B: u32 = HSD_PAD_B as u32;
    const Z: u32 = HSD_PAD_Z as u32;
    if confirm {
        if trigger & A != 0 {
            return (false, 0, Some(LREQ_FORFEIT), None);
        }
        if trigger & B != 0 {
            return (false, 0, None, Some(0));
        }
        return (true, 0, None, None);
    }
    if held & Z == 0 {
        return (false, 0, None, None);
    }
    let n = z_hold.saturating_add(1);
    if n >= FORFEIT_HOLD {
        return (true, 0, None, Some(1));
    }
    (false, n, None, None)
}

/// One frame of a ladder / bracket set's Z on its select (tested): [`forfeit_step`] (hold Z: "Forfeit set?"), and a Z
/// press on the error panel clears it there and then, the lock-in with it (the link it was made on is gone): the
/// select is idle, the host's between-games wait dials again. Returns `forfeit_step`'s answer and whether the error
/// was cleared.
pub fn mid_set_keys(o: &mut Online, confirm: bool, trigger: u32, held: u32) -> (bool, u16, Option<u8>, Option<i32>, bool) {
    const Z: u32 = HSD_PAD_Z as u32;
    let cleared = !confirm && o.conn == CONN_ERROR && trigger & Z != 0;
    if cleared {
        // a new session: a host thread still on the old one (C01 cancels a live search) stays cancelled (review)
        next_session();
        let keep = (o.mode, o.search_code.clone(), o.chosen, o.z_hold);
        *o = Online { mode: keep.0, conn: CONN_IDLE, search_code: keep.1, chosen: keep.2, z_hold: keep.3, ..Default::default() };
    }
    let r = forfeit_step(confirm, o.z_hold, trigger, held);
    o.z_hold = r.1;
    (r.0, r.1, r.2, r.3, cleared)
}

/// A random stage of the set's legal ones (the online set narrowed to the site's list): Random's own pool.
pub fn random_legal_stage(seed: u32) -> u16 {
    let legal: std::vec::Vec<u16> = ONLINE_STAGES.iter().copied().filter(|&s| stage_allowed(s)).collect();
    if legal.is_empty() {
        return ONLINE_STAGES[melee_core::ppc::Ppc::prem(seed as usize, ONLINE_STAGES.len())];
    }
    legal[melee_core::ppc::Ppc::prem(seed as usize, legal.len())]
}

/// B held mid-set does not leave the select (mncharsel's held-B exit asks; the proposal: B does nothing, Melee's error
/// sound).
pub fn block_back() -> bool {
    active() && ladder().on && ladder().mid_set
}

/// The held-B exit refused mid-set (`timer`: the cursor's B-hold count, restarted so the sound repeats only while held).
pub fn refused_back(timer: &mut u16) {
    *timer = 0;
    unsafe { super::mnmain::ext::lbAudioAx_80024030(3) };
    eprintln!("online css: ladder set: B does not leave the set (hold Z to leave)");
}

/// The ladder select's Start and Z (pure but for the shared state; tested).
pub fn ranked_inputs(trigger: u32, conn: u8, chosen: bool) {
    const START: u32 = HSD_PAD_START as u32;
    const Z: u32 = HSD_PAD_Z as u32;
    const A: u32 = HSD_PAD_A as u32;
    if ladder().phase == LP_OVER {
        // the set-over panel: A or Start back to the online menu at once
        if trigger & (A | START) != 0 {
            LADDER.with(|l| l.req = LREQ_DONE);
            eprintln!("online css: ladder: set over, A");
        }
        return;
    }
    if conn == CONN_ERROR && trigger & Z != 0 {
        // Slippi's error panel: Z clears it, the idle select (Start queues again)
        with(|o| {
            o.conn = CONN_IDLE;
            o.error.clear();
        });
        eprintln!("online css: ladder: Z, error cleared");
        return;
    }
    if conn == CONN_IDLE && trigger & START != 0 && chosen {
        LADDER.with(|l| l.req = LREQ_JOIN);
        eprintln!("online css: ladder: Start, queueing");
    } else if trigger & Z != 0 && matches!(conn, CONN_MATCHMAKING | CONN_OPPONENT_CONNECTING) {
        LADDER.with(|l| {
            l.req = LREQ_LEAVE;
            l.phase = LP_IDLE;
        });
        with(|o| o.conn = CONN_IDLE);
        eprintln!("online css: ladder: Z, leaving the queue");
    }
}

/// What the connected select does with this frame's Start (pure, tested).
#[derive(Debug, PartialEq)]
pub enum Gate {
    /// The match goes on: START reaches the vanilla path, which leaves the screen.
    Go,
    /// Nothing locks in or leaves.
    Hold,
    /// The usual connected handling (hold Z, lock-in, the stage pick).
    On,
}

/// `(accepted, disconnect)` and whether both are locked in with a fighter chosen:
/// * the session accepted both lock-ins: the match goes on (a Z after it does nothing; the session is already
///   handing the link over and never reads the cancel again);
/// * a disconnect is draining (hold Z, or a Z cancel the link outran into "connected"): the session closes the link
///   and goes idle within ~40 ms, and nothing locks in or leaves meanwhile (Nov 29 review: Start there fell through to
///   the lock-in / stage select / GO, and the select left for the menu with no match coming).
pub fn connected_gate((accepted, disconnect): (bool, bool), both_ready: bool) -> Gate {
    if accepted {
        return if both_ready { Gate::Go } else { Gate::Hold };
    }
    if disconnect {
        return Gate::Hold;
    }
    Gate::On
}

// ---- the set flows' lock-in confirm (set-flow screens plan, Task 10) --------------------------------------------

/// A set's later game: the select opened with the set's last fighter already on the door (`css_prep`, `set_pick`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DoorStart {
    /// The door started on `set_pick`'s fighter.
    pub preset: bool,
    /// The player has acted on it since (A, B, or the puck lifted): the confirm asks by itself from then on.
    pub acted: bool,
}

/// The character select's "LOCK IN?" in the set flows: the fighter asked (`Confirm<u8>`: the fighter only, so an X/Y
/// colour change while asking does not cancel, and the `Send` takes the door's colour at that frame), and the door
/// start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CssConfirm {
    pub confirm: super::setflow_confirm::Confirm<u8>,
    pub door: DoorStart,
}

impl CssConfirm {
    /// The select opens: nothing asked; `preset` when the door starts on the set's last fighter.
    pub fn opened(preset: bool) -> CssConfirm {
        CssConfirm { door: DoorStart { preset, acted: false }, ..Default::default() }
    }
}

/// Off the image ([`HostCell`]): `inputs` writes it, `mnCharSel_CursorThink` and the set-flow layer read it.
pub static CSS_CONFIRM: HostCell<CssConfirm> = HostCell::new(&melee_hoststate::SELECT_CSS_CONFIRM, CssConfirm::default);

/// A is the confirm's, not the cursor's (pure): while the question is up, and at a door start nobody has acted on.
pub fn css_masked(c: &CssConfirm) -> bool {
    c.confirm.ask.is_some() || (c.door.preset && !c.door.acted)
}

/// `mnCharSel_CursorThink` strips A from the local port's trigger before its puck and icon handling while this holds.
/// (`inputs` runs later in the frame, in `fn_80262F44`, after the cursor already acted on A: masking there is too
/// late.)
pub fn css_a_masked() -> bool {
    active() && CSS_CONFIRM.with(|c| css_masked(c))
}

/// The cursor's trigger (pure): A taken out when masked; B and the rest reach the vanilla select.
pub fn cursor_trigger(trigger: u32, masked: bool) -> u32 {
    if masked {
        trigger & !(HSD_PAD_A as u32)
    } else {
        trigger
    }
}

/// One frame of the set flows' confirm (pure): `confirm_step` with `auto_ask`, except at an untouched door start, where
/// A asks. `offer` the door's fighter when my lock-in / declaration could go out now.
pub fn css_confirm_step(c: &mut CssConfirm, offer: Option<u8>, trigger: u32, ready: bool) -> super::setflow_confirm::ConfirmAct<u8> {
    use super::setflow_confirm::{confirm_step, ConfirmAct};
    let (a, b) = (trigger & HSD_PAD_A as u32 != 0, trigger & HSD_PAD_B as u32 != 0);
    let door_start = c.door.preset && !c.door.acted;
    let act = confirm_step(&mut c.confirm, offer, !door_start, a, b);
    if door_start && (a || b || !ready) || matches!(act, ConfirmAct::Send(_)) {
        c.door.acted = true;
    }
    act
}

/// Whether `inputs` steps the confirm on this select (pure): a Direct set's guided procedure, or the ladder flow (a
/// ladder set whatever its procedure's front, or a bracket set without a procedure). A bracket set's fallback and its
/// procedure not started yet (`PF_PENDING`) never do: no question, and no A masked there.
pub fn confirm_runs(mode: i32, lad: &Ladder, p: &super::slippi_proc::Proc) -> bool {
    use super::slippi_proc::PF_GUIDED;
    match select_path(mode == so::MODE_DIRECT, lad, p) {
        SelectPath::Ladder => true,
        SelectPath::Procedure => p.front == PF_GUIDED,
        SelectPath::Plain => false,
    }
}

/// Which part of `inputs` owns a connected select's lock-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectPath {
    /// Not in a set: START locks in (plain Direct, Unranked).
    Plain,
    /// A bracket set's procedure (guided, fallback, pending): `slippi_proc`.
    Procedure,
    /// The ladder flow ("LOCK IN?": A sends): a ladder set (random stage) whatever the procedure's front, or a set
    /// with no procedure.
    Ladder,
}

/// The select's path (pure, tested): the same answer `setflow::flow_of` gives the screens, so the question the layer
/// draws is always the one `inputs` steps.
pub fn select_path(direct: bool, lad: &Ladder, p: &super::slippi_proc::Proc) -> SelectPath {
    use super::setflow::{flow_of, Flow};
    if !direct || !lad.on || !lad.mid_set {
        return SelectPath::Plain;
    }
    match flow_of(&Online { mode: so::MODE_DIRECT, ..Default::default() }, lad, p, Flow::Off) {
        Flow::Ladder => SelectPath::Ladder,
        _ => SelectPath::Procedure,
    }
}

/// The confirm off its path (pure), every select frame before `inputs` goes on: where it never runs (`!runs`) the cell
/// is cleared, door start included, so A is the cursor's (fix round 1: a game-2 door on the fallback kept A masked for
/// good, and a puck put back in the hand could never be placed again); where it runs but the link is not up, it steps
/// with no offer (a question closes; A / B still count as acting on a door start).
pub fn css_gate(c: &mut CssConfirm, runs: bool, connected: bool, trigger: u32, ready: bool) {
    if !runs {
        *c = CssConfirm::default();
    } else if !connected {
        css_confirm_step(c, None, trigger, ready);
    }
}

/// What the lock-in tail of `inputs` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tail {
    None,
    /// Direct's loser leaves for the stage select (the vanilla START path).
    ToSss,
    /// The lock-in went out, with this stage.
    Locked(Option<u16>),
}

/// Whether this frame locks in (pure). `set`: a set flow with the confirm (Ladder): only the confirm's `Send` does;
/// otherwise (plain Direct, the fallback) START, or the search's START (`auto`) once connected.
pub fn advance_of(set: bool, trigger: u32, auto: bool, local: bool, sent: bool) -> bool {
    if set {
        return sent;
    }
    trigger & HSD_PAD_START as u32 != 0 || (auto && !local)
}

/// The lock-in (pure but for its log; Hero `tx_lock_in`): on `advance`, with a fighter on the door and my lock-in not
/// out, Direct's loser picks the stage (a ladder set: a random legal one, no stage select) or goes to the stage
/// select; then the lock-in goes out with the stage.
pub fn lock_tail(o: &mut Online, advance: bool, local: bool, ready: bool, ck: i8, color: u8, direct: bool, winner: u8, mut chose: Option<u16>, random_stage: bool, seed: u32) -> Tail {
    if !(advance && !local && ready && ck >= 0) {
        return Tail::None;
    }
    // the site's stage rule: its stage over any hand pick (a stock stage select reached on the way to a pick that ended
    // meanwhile; review), and nothing before it is known
    if direct && winner == WINNER_LOST && random_stage && chose.is_some() {
        match ladder_set_stage() {
            SetStage::Off => {}
            SetStage::Chosen(st) => {
                if chose != Some(st) {
                    eprintln!("online css: ladder: the stage picked here ({chose:?}) is not the site's: the site's stage {st}");
                }
                (o.chose_stage, o.chose_form) = (Some(st), None);
                chose = Some(st);
            }
            SetStage::Waiting => {
                eprintln!("online css: ladder: the set's stage is not chosen yet: nothing locks in");
                return Tail::None;
            }
        }
    }
    if direct && winner == WINNER_LOST && chose.is_none() && random_stage {
        // the ladder: every game on a random legal stage, no stage select (owner Dec 6); only this side (the one
        // Direct lets pick) sends a stage, so both play the same one. With the site's stage rule on, the site's stage
        // (game 1's draw, the loser's pick) instead, and nothing before it is known (the host holds the lock-in then)
        let st = match ladder_set_stage() {
            SetStage::Off => random_legal_stage(seed),
            SetStage::Chosen(st) => st,
            SetStage::Waiting => {
                eprintln!("online css: ladder: the set's stage is not chosen yet: nothing locks in");
                return Tail::None;
            }
        };
        (o.chose_stage, o.chose_form) = (Some(st), None);
        chose = Some(st);
        if ladder_set_stage() == SetStage::Off {
            eprintln!("online css: ladder: random legal stage {st}");
        } else {
            eprintln!("online css: ladder: the site's stage {st} (stage rule)");
        }
    }
    if direct && winner == WINNER_LOST && chose.is_none() {
        o.to_sss = true;
        return Tail::ToSss;
    }
    let stage = if direct && winner == WINNER_LOST { chose } else { None };
    o.lock = Some((ck as u8, color));
    o.lock_stage = stage;
    eprintln!("online css: locked in fighter {ck} colour {color} stage {}", stage.map_or("unset".to_string(), |s| s.to_string()));
    Tail::Locked(stage)
}

/// Whether a ladder set's lock-in waits (pure): the procedure is pending (the peer's hello not in yet, or the game just
/// played not counted by the site: `ladder_ranked::proc_tick`), or the lock-in is held (`hold_lock`: the last game
/// may have decided the set). Nothing is asked or locked in meanwhile; A stays masked (agy rv54).
pub fn ladder_waits(pending: bool, o: &Online) -> bool {
    pending || o.hold_lock
}

/// One ladder-set frame (Flow::Ladder, connected; pure but for its log): the confirm, then the lock-in on its `Send`.
/// The way back from the stage select locks in with its pick, no question. `pending`: the procedure's front is
/// PF_PENDING (`ladder_waits`).
pub fn ladder_flow_frame(c: &mut CssConfirm, o: &mut Online, trigger: u32, ready: bool, ck: i8, color: u8, local: bool, winner: u8, chose: Option<u16>, random_stage: bool, seed: u32, pending: bool) -> (super::setflow_confirm::ConfirmAct<u8>, Tail) {
    use super::setflow_confirm::ConfirmAct;
    if ladder_waits(pending, o) {
        // nothing counts while it waits (agy rv55): an open question closes with no button seen, and the door start,
        // the A window and its extra press stay as they were, so the first A after the wait is the one that asks
        let act = css_confirm_step(c, None, 0, ready);
        return (act, Tail::None);
    }
    let back = winner == WINNER_LOST && chose.is_some() && o.lock.is_none();
    let offer = (o.lock.is_none() && !local && ready && ck >= 0 && !back).then_some(ck as u8);
    let act = css_confirm_step(c, offer, trigger, ready);
    let sent = matches!(act, ConfirmAct::Send(_)) || back;
    (act, lock_tail(o, advance_of(true, trigger, false, local, sent), local, ready, ck, color, true, winner, chose, random_stage, seed))
}

/// The guided character step's offer (pure): my declaration could go out now (my turn, none pending or noted, none
/// declared, not locked in) and a fighter is on the door.
pub fn guided_offer(p: &super::slippi_proc::Proc, ready: bool, ck: i8, locked: bool, opt_pending: bool) -> Option<u8> {
    use super::slippi_proc::{PH_PROCEDURE, PS_CHAR};
    let open = p.phase == PH_PROCEDURE && p.step == PS_CHAR && p.mine && !p.pending && p.my_char.is_none() && !opt_pending && !locked;
    (open && ready && ck >= 0).then_some(ck as u8)
}

/// One guided frame (pure): the confirm, then `guided_css` with its `Send`.
pub fn guided_set_frame(c: &mut CssConfirm, p: &super::slippi_proc::Proc, trigger: u32, ready: bool, ck: i8, color: u8, chooser: bool, locked: bool, opt_pending: bool, held: bool) -> super::slippi_proc::CssAct {
    use super::setflow_confirm::ConfirmAct;
    let act = css_confirm_step(c, guided_offer(p, ready, ck, locked, opt_pending), trigger, ready);
    let confirmed = match act {
        ConfirmAct::Send(f) => Some((f, color)),
        _ => None,
    };
    super::slippi_proc::guided_css(p, trigger, ready, ck, color, chooser, locked, confirmed, held)
}

/// A guided request goes out (only on a `Send`): the host takes `req`; the move shows pending (`opt_note`).
pub fn apply_req(r: super::slippi_proc::ProcReq, pr: &super::slippi_proc::Proc) {
    super::slippi_proc::PROC.with(|p| {
        p.req = r;
        p.pending = true;
    });
    super::setflow_opt::OPT.with(|o| super::setflow_opt::opt_note(o, r, pr));
}

/// No unselect or costume change once locked in (Hero `mu_slippi_css_block_unselect`).
pub fn block_unselect() -> bool {
    active() && (with(|o| o.lock.is_some()) || ladder().confirm || ladder().phase == LP_OVER || super::slippi_proc::declared())
}

/// An unselect (A on the coin, B) or colour change refused while locked in.
pub fn refused_unselect() {
    let n = with(|o| {
        o.refused += 1;
        o.refused
    });
    eprintln!("online css: locked in: unselect refused ({n})");
}

// ---- the panel (Hero `text_think`, LoadCSSText, FN_UserTextUpdate): header, status, error, prompt, opponent, user --
const LINES: usize = 16;
const L_HEADER: usize = 0;
const L_STATUS: usize = 1; // two status lines, or the first two of the four error lines
const L_ERR: usize = 1; // L_ERR..L_ERR + 4: the error, wrapped (Hero ST_ERR1..ST_ERR4)
const L_PROMPT: usize = 5;
const L_PLAYING: usize = 6;
const L_OPP: usize = 7;
const L_USER: usize = 8; // "User", the name, "Connect Code", the code (Hero FN_InitUserDisplay)
const L_SPIN: usize = 12; // L_SPIN..L_SPIN + 3: the status lines' spinners, SPIN_WAIT / SPIN_DONE / empty (Hero ST_SPIN1..3)
/// The score's place: after the header ("Ladder" at 70).
const LADDER_SCORE_X: f32 = 150.0;
const L_SCORE: usize = 15; // a ladder set's score (Slippi's ranked sets show it by the header)
const SPIN_WAIT: &str = "wait";
const SPIN_DONE: &str = "done";
/// Hero's SPINNER_TRANSITION_FRAMES: the wait glyph alternates every 15 frames.
const SPIN_FRAMES: u32 = 15;
static mut FRAME: u32 = 0;
/// Hero's sound edges (mu_slippi_css_inputs): the last lock-in and connection state seen.
static mut PREV_LOCK: bool = false;
static mut PREV_CONN: u8 = CONN_IDLE;
static mut TEXT: *mut HSD_Text = core::ptr::null_mut();
static mut SHOWN: [String; LINES] = [const { String::new() }; LINES];
/// The set flow the panel last drew for (`setflow::flow_of`'s `prev`). Menu-thread only.
static mut FLOW: super::setflow::Flow = super::setflow::Flow::Off;

/// The signed-in player (Hero `mu_slippi_user_name` / `mu_slippi_user_code`): the name and connect code of the login
/// the session searches with. Shown on the select, never written to the log.
/// (Off the image, no heap: [`HostCell`].)
static USER: HostCell<(Text<64>, Text<32>)> = HostCell::new(&melee_hoststate::SELECT_USER, || (Text::new(), Text::new()));
pub fn set_user(name: &str, code: &str) {
    USER.with(|u| *u = (name.into(), code.into()));
}
pub fn user() -> (String, String) {
    USER.with(|u| (u.0.to_string(), u.1.to_string()))
}

/// Printable ASCII only, at most `n` characters (the SIS font has no glyphs for the rest, and a line has a fixed room).
fn printable(s: &str, n: usize) -> String {
    s.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(n).collect()
}

/// A connect code for the SIS font: its '#' has no ASCII glyph, so the fullwidth form (as Hero's code_sjis18).
fn code_text(s: &str, n: usize) -> String {
    printable(s, n).replace('#', "\u{FF03}")
}

/// A session error as the player reads it: an OS socket error's raw text (Windows' long sentences, its
/// "(os error N)") becomes a short line; the raw error stays in the log (`online css: session: ...`).
pub fn human_error(e: &str) -> std::string::String {
    let os = e.rsplit_once("(os error ").and_then(|(_, n)| n.trim_end_matches(')').parse::<i32>().ok());
    match os {
        // WSAEADDRINUSE / EADDRINUSE: the netplay port is bound by something else
        Some(10048) | Some(98) => "The network port is busy. Close other Slippi or Melee windows and try again".into(),
        // WSAEACCES / EACCES on the bind: a firewall or another program's exclusive use
        Some(10013) | Some(13) => "The network port is blocked. Check the firewall and try again".into(),
        Some(_) => {
            let head = e.split_once(": ").map_or("", |(h, _)| h);
            if head == "bind" {
                "The network port could not be opened. Try again".into()
            } else {
                "The connection failed. Try again".into()
            }
        }
        None => e.into(),
    }
}

/// The SIS font's bytes for a line: `HSD_SisLib_803A67EC` (the game's encoder, kept as the decomp has it) knows only
/// space, letters, digits and `" ' , - . :`; any other byte it takes for a Shift-JIS lead byte and swallows the next
/// one with it (Nov 28: "(protocol/network address/port)" showed as "rotocoletwork addressort"). The rest of ASCII's
/// punctuation goes in as its Shift-JIS fullwidth pair, which the font has (`lbl_8040C8C0`); other bytes (UTF-8
/// fullwidth forms, the encoder's own path) pass through.
pub fn sis_text(s: &str) -> std::vec::Vec<u8> {
    let mut out = std::vec::Vec::with_capacity(s.len() * 2);
    // the middle dot of "Game 1 \u{B7} Stage strikes": Shift-JIS's (0x81 0x45), which the font has
    let s = s.replace('\u{B7}', "\u{1}");
    for &b in s.as_bytes() {
        if b == 1 {
            out.extend_from_slice(&[0x81, 0x45]);
            continue;
        }
        match sjis_punct(b) {
            Some(lo) => out.extend_from_slice(&[0x81, lo]),
            None => out.push(b),
        }
    }
    out
}

/// The Shift-JIS trail byte (lead 0x81) of an ASCII punctuation mark the game's encoder does not map itself.
fn sjis_punct(b: u8) -> Option<u8> {
    Some(match b {
        b'!' => 0x49,
        b'#' => 0x94,
        b'$' => 0x90,
        b'%' => 0x93,
        b'&' => 0x95,
        b'(' => 0x69,
        b')' => 0x6A,
        b'*' => 0x96,
        b'+' => 0x7B,
        b'/' => 0x5E,
        b';' => 0x47,
        b'<' => 0x83,
        b'=' => 0x81,
        b'>' => 0x84,
        b'?' => 0x48,
        b'@' => 0x97,
        b'[' => 0x6D,
        b']' => 0x6E,
        _ => return None,
    })
}

/// Hero's error wrap: at 30 letters on the last space, four lines at most, from the first 241 bytes. The session's
/// own prefixes ("matchmaking: server error: ") are dropped, as Hero shows the service's words alone.
pub fn wrap_error(e: &str) -> std::vec::Vec<String> {
    let mut e = e.trim();
    for p in ["matchmaking: ", "server error: "] {
        e = e.strip_prefix(p).unwrap_or(e);
    }
    let e = if e.is_empty() { "The connection failed".to_string() } else { printable(&human_error(e), 241) };
    let mut out = std::vec::Vec::new();
    let mut rest = e.as_str().trim_start();
    while !rest.is_empty() && out.len() < 4 {
        if rest.len() <= 30 {
            out.push(rest.to_string());
            break;
        }
        let cut = rest[..=30].rfind(' ').filter(|&i| i > 0).unwrap_or(30);
        out.push(rest[..cut].trim_end().to_string());
        rest = rest[cut..].trim_start();
    }
    out
}

/// m:ss of a count of seconds (the ladder panel's timers).
fn mmss(s: i32) -> String {
    let s = s.max(0);
    format!("{}:{:02}", s / 60, s % 60)
}

/// The panel's lines for a state (pure, tested). `lad`: the ladder's part (melee/src/ladder_ranked.rs).
pub fn panel_lines(o: &Online, user: &(String, String), lad: &Ladder) -> [String; LINES] {
    panel_lines_proc(o, user, lad, &super::slippi_proc::Proc::default())
}

/// [`panel_lines`] with a bracket set's procedure. The procedure's own lines (the retired `slippi_proc::css_lines`)
/// only ever showed in a set flow, which no longer draws text lines ([`panel_lines_flow`]): the set-flow layer draws
/// them (`melee::setflow`, the fallback's plate among them), so these are the set's ladder lines alone.
pub fn panel_lines_proc(o: &Online, user: &(String, String), lad: &Ladder, _pr: &super::slippi_proc::Proc) -> [String; LINES] {
    panel_lines_set(o, user, lad)
}

/// A name in the SIS font: printable ASCII, its '#' as the fullwidth form (as a connect code).
fn sis_name(s: &str) -> String {
    code_text(s, 18)
}

/// The panel's lines for a flow (pure, tested; what `text_think` draws). Off (plain Direct, Unranked, the ladder's
/// queue select) keeps every line of [`panel_lines_proc`]. A set flow draws its own screens (`screens(flow).text_panel`
/// is false), so its status lines, spinners, prompt, score and error are blank here (Task 14, audit #1, #8, #10, #13):
/// the layer draws the strip, the plate, the one Z prompt and the error in the connection panel's look. What stays is
/// the header (the ladder's or the event's), the opponent in Slippi's "Playing:" place, named as every set-flow piece
/// names them (`setflow_view::opp_name`, audit #11), and the user box (Task 15's).
pub fn panel_lines_flow(o: &Online, user: &(String, String), lad: &Ladder, pr: &super::slippi_proc::Proc, flow: super::setflow::Flow) -> [String; LINES] {
    let mut l = panel_lines_proc(o, user, lad, pr);
    if super::setflow::screens(flow).text_panel {
        return l;
    }
    for i in (L_STATUS..L_STATUS + 4).chain([L_PROMPT, L_SCORE]).chain(L_SPIN..L_SPIN + 3) {
        l[i].clear();
    }
    if o.conn == CONN_ERROR || l[L_HEADER] == "Error" {
        l[L_HEADER] = if lad.event.is_empty() { "Ladder".into() } else { printable(&lad.event, 24) };
    }
    if !l[L_OPP].is_empty() {
        l[L_OPP] = sis_name(super::setflow_view::opp_name(lad, o).as_str());
    }
    l
}

fn panel_lines_set(o: &Online, user: &(String, String), lad: &Ladder) -> [String; LINES] {
    let mut l = panel_lines_base(o, user, lad);
    if !lad.on {
        return l;
    }
    let ranked = o.mode == so::MODE_RANKED;
    // the opponent as the ladder names them: display name and connect code (Slippi's "Playing:" place)
    let who = match (lad.name.is_empty(), lad.code.is_empty()) {
        (false, false) => format!("{} {}", printable(&lad.name, 16), code_text(&lad.code, 10)),
        (true, false) => code_text(&lad.code, 10),
        _ => printable(&lad.name, 16),
    };
    if o.conn != CONN_ERROR {
        // the select's header stays the ladder's (or the event's) through the whole set: the Direct link under it is
        // never named (owner Dec 6: one select for the set)
        l[L_HEADER] = if lad.event.is_empty() { "Ladder".into() } else { printable(&lad.event, 24) };
    }
    // the user box as Hero's Direct select has it (`user_display_init(2)`): the name, and on the set's Direct select
    // the connect code too, in its place under it (owner Dec 9: "no place to see my connect code while playing
    // direct"); the ladder's queue (Ranked) shows the name only, as `panel_lines_base` has it
    if lad.phase == LP_OVER {
        // the set is over: the result, the site's word, a problem of the set; the opponent where Slippi names them
        for i in 0..4 {
            l[L_STATUS + i].clear();
        }
        for s in l[L_SPIN..L_SPIN + 3].iter_mut() {
            s.clear();
        }
        l[L_STATUS] = printable(&lad.line1, 30);
        l[L_STATUS + 1] = printable(&lad.line2, 30);
        l[L_STATUS + 2] = printable(&lad.line3, 30);
        l[L_PROMPT].clear();
        l[L_PLAYING].clear();
        l[L_OPP] = who;
        l[L_SCORE].clear();
        return l;
    }
    if !ranked {
        // the set's Direct link, named as the ladder's: "Connecting to" the opponent, never "Searching for" a code
        let name = if lad.name.is_empty() { code_text(&lad.code, 10) } else { printable(&lad.name, 16) };
        for i in 1..4 {
            if l[L_STATUS + i - 1].starts_with("Searching for ") {
                l[L_STATUS + i - 1] = format!("Connecting to {name}");
            }
        }
        if lad.random_stage {
            // never drawn: a mid-set ladder set with a random stage is always `Flow::Ladder` (`setflow::flow_of`), whose
            // text lines `panel_lines_flow` blanks (lock-in there is A to confirm). Kept only for `ladder_set_panels`'
            // assert on the flow-agnostic `panel_lines`.
            for i in 0..3 {
                if l[L_STATUS + i] == "Press START to select stage" {
                    l[L_STATUS + i] = "Press START to lock in".into();
                }
            }
        }
        if lad.phase == LP_REJOIN && o.conn != CONN_ERROR && o.conn != CONN_SUCCESS {
            // between games, a player dropped: the reason, and the re-dial with the time left
            l[L_STATUS] = printable(&lad.line1, 30);
            l[L_SPIN].clear();
            // (no time: nothing is dialled, the set waits for the site's word alone)
            if lad.secs >= 0 {
                l[L_STATUS + 1] = format!("Reconnecting to {name} {}", mmss(lad.secs));
                l[L_SPIN + 1] = SPIN_WAIT.into();
            } else {
                l[L_STATUS + 1].clear();
                l[L_SPIN + 1].clear();
            }
            l[L_STATUS + 2].clear();
            l[L_SPIN + 2].clear();
            l[L_PLAYING].clear();
            l[L_OPP].clear();
        }
        if lad.mid_set && o.conn != CONN_ERROR {
            l[L_PROMPT] = "Hold Z to leave set".into();
        }
        if lad.confirm {
            for i in 0..3 {
                l[L_STATUS + i].clear();
                l[L_SPIN + i].clear();
            }
            l[L_STATUS] = "Forfeit set?".into();
            l[L_PROMPT] = "A Forfeit  B Back".into();
        }
    }
    if ranked {
        match lad.phase {
            LP_FOUND | LP_WAITING => {
                l[L_PLAYING] = "Found:".into();
                l[L_OPP] = who;
            }
            _ if lad.expired => {
                l[L_PLAYING] = "Opponent left".into();
                l[L_OPP].clear();
            }
            _ => {}
        }
    } else if !l[L_OPP].is_empty() && !who.is_empty() {
        l[L_OPP] = who;
    }
    // never on the error panel (Dec 8 audit: "Error 0-1"), as the set-over screen clears it
    if (lad.phase == LP_SET || lad.wins != [0, 0]) && o.conn != CONN_ERROR {
        l[L_SCORE] = format!("{}-{}", lad.wins[0], lad.wins[1]);
    }
    l
}

fn panel_lines_base(o: &Online, user: &(String, String), lad: &Ladder) -> [String; LINES] {
    let mut l: [String; LINES] = Default::default();
    let ranked = lad.on && o.mode == so::MODE_RANKED;
    let opp = if ranked && !lad.name.is_empty() {
        printable(&lad.name, 16)
    } else if !o.opp_code.is_empty() {
        code_text(&o.opp_code, 18)
    } else if o.mode == so::MODE_DIRECT && !o.search_code.is_empty() {
        code_text(&o.search_code, 18)
    } else {
        "opponent".into()
    };
    l[L_HEADER] = if o.conn == CONN_ERROR { "Error".into() } else { format!("{} Mode", so::mode_name(o.mode)) /* LoadCSSText's header */ };
    if o.conn == CONN_ERROR {
        for (i, w) in wrap_error(&o.error).into_iter().enumerate() {
            l[L_ERR + i] = w;
        }
        l[L_PROMPT] = "Press Z to clear error".into();
    } else {
        // Hero's text_think steps: the fighter, then the search or lock-in, then the wait on the opponent, each
        // with its spinner (wait while it is pending, done once it is)
        let direct = o.mode == so::MODE_DIRECT;
        let searching = matches!(o.conn, CONN_INITIALIZING | CONN_MATCHMAKING) || (o.conn == CONN_IDLE && o.search_again);
        let link = if ranked && lad.phase == LP_SEARCHING {
            format!("Searching for opponent {}", mmss(lad.secs))
        } else if ranked && lad.phase == LP_WAITING {
            format!("Waiting on {opp} {}", mmss(lad.secs))
        } else if searching {
            format!("Searching for {opp}")
        } else if o.conn == CONN_OPPONENT_CONNECTING {
            format!("Connecting to {opp}")
        } else {
            String::new()
        };
        if !o.chosen {
            l[L_STATUS] = "Select your character".into();
            l[L_SPIN] = SPIN_WAIT.into();
            if !link.is_empty() {
                l[L_STATUS + 1] = link;
                l[L_SPIN + 1] = SPIN_WAIT.into();
            }
        } else {
            l[L_STATUS] = "Character selected".into();
            l[L_SPIN] = SPIN_DONE.into();
            if !o.local_ready {
                l[L_STATUS + 1] = if !link.is_empty() {
                    link
                } else if o.conn == CONN_SUCCESS && direct && o.winner == WINNER_LOST && o.chose_stage.is_none() {
                    "Press START to select stage".into()
                } else if o.conn == CONN_SUCCESS {
                    "Press START to lock in".into()
                } else {
                    "Press START to search".into()
                };
                l[L_SPIN + 1] = SPIN_WAIT.into();
            } else {
                l[L_STATUS + 1] = "Locked in".into();
                l[L_SPIN + 1] = SPIN_DONE.into();
                l[L_STATUS + 2] = match o.conn {
                    CONN_SUCCESS if o.remote_ready => "Starting the match".into(),
                    CONN_SUCCESS => format!("Waiting on {opp}"),
                    _ => link,
                };
                l[L_SPIN + 2] = if o.conn == CONN_SUCCESS && o.remote_ready { SPIN_DONE } else { SPIN_WAIT }.into();
            }
        }
        l[L_PROMPT] = match o.conn {
            CONN_SUCCESS => "Hold Z to disconnect".into(),
            CONN_INITIALIZING | CONN_MATCHMAKING | CONN_OPPONENT_CONNECTING => "Press Z to cancel".into(),
            _ => String::new(),
        };
    }
    // idle after the opponent left (the host keeps a note): the select says so until the next Start
    let left = o.conn == CONN_IDLE && !o.search_again && !o.error.is_empty();
    l[L_PLAYING] = match o.conn {
        CONN_SUCCESS => "Playing:".into(),
        CONN_OPPONENT_CONNECTING => "Found:".into(),
        _ if left => "Opponent left".into(),
        _ => String::new(),
    };
    if !l[L_PLAYING].is_empty() && !left {
        l[L_OPP] = opp;
    }
    let (name, code) = user;
    if !name.is_empty() || !code.is_empty() {
        l[L_USER] = "User".into();
        l[L_USER + 1] = printable(name, 31);
        // LoadCSSText's user display: the connect code in Direct only (the code is what the opponent types there)
        if !code.is_empty() && o.mode == so::MODE_DIRECT {
            l[L_USER + 2] = "Connect Code".into();
            l[L_USER + 3] = code_text(code, 10);
        }
    }
    l
}

/// The panel's sound for a frame's edges (pure, tested): `Some(0)` "back", `Some(3)` "error" (HandleInputsOnCSS).
pub fn sound_edge(prev_lock: bool, lock: bool, prev_conn: u8, conn: u8, left: bool) -> Option<i32> {
    if prev_lock && !lock {
        Some(0)
    } else if prev_conn != CONN_ERROR && conn == CONN_ERROR {
        Some(3)
    } else if (prev_conn == CONN_SUCCESS && conn != CONN_SUCCESS) || left {
        Some(0)
    } else {
        None
    }
}

unsafe fn text_think() {
    use melee_runtime::tu::hsd_3A64 as sis;
    let u = user();
    let lad = LADDER.with(|l| {
        let c = *l;
        l.sound = false;
        c
    });
    if lad.sound {
        // a pairing found: Melee's menu confirm, as the lock-in's (Slippi's found moment)
        super::mnmain::ext::lbAudioAx_80024030(1);
        eprintln!("online css: ladder: found, sound 1");
    }
    let pr = super::slippi_proc::proc();
    // the set flow (as the layer keeps it: the set-over and its rejoin keep the set's flow on the ranked select)
    let (mut lines, lock, conn, left) = with(|o| {
        FLOW = super::setflow::flow_of(o, &lad, &pr, FLOW);
        (panel_lines_flow(o, &u, &lad, &pr, FLOW), o.lock.is_some(), o.conn, core::mem::take(&mut o.left_sound))
    });
    // Hero's sounds: lock-in lost -> "back" (0); any -> error -> "error" (3); connected -> any -> "back"; and the
    // opponent found gone on a set's way back (the connected -> idle drop this select did not see itself)
    let sfx = sound_edge(PREV_LOCK, lock, PREV_CONN, conn, left);
    if let Some(id) = sfx {
        super::mnmain::ext::lbAudioAx_80024030(id);
        eprintln!("online css: panel: sound {id} (connection {PREV_CONN} -> {conn}, lock-in {PREV_LOCK} -> {lock})");
    }
    if PREV_CONN != conn {
        eprintln!("online css: panel: connection {PREV_CONN} -> {conn}");
    }
    (PREV_LOCK, PREV_CONN) = (lock, conn);
    // the wait spinner's phase is part of the line, so the text is rebuilt when it turns
    let phase = (FRAME / SPIN_FRAMES) & 1;
    FRAME = (FRAME + 1) % (2 * SPIN_FRAMES);
    for l in lines[L_SPIN..L_SPIN + 3].iter_mut() {
        if l == SPIN_WAIT {
            *l = format!("{SPIN_WAIT}{phase}");
        }
    }
    if lines == SHOWN && !TEXT.is_null() {
        return;
    }
    if !TEXT.is_null() {
        melee_runtime::tu::sislib::HSD_SisLib_803A5CC4(TEXT);
        TEXT = core::ptr::null_mut();
    }
    let t = sis::HSD_SisLib_803A6754(0, 0);
    if t.is_null() {
        return;
    }
    (*t).default_kerning = 1;
    (*t).default_alignment = 0;
    (*t).pos_x = 0.0;
    (*t).pos_y = 0.0;
    (*t).pos_z = 0.0;
    // Hero's text_struct(0, 0.1) and create_subtext places / scales (LoadCSSText, FN_InitUserDisplay)
    (*t).font_size.x = 0.1;
    (*t).font_size.y = 0.1;
    let error = lines[L_HEADER] == "Error";
    let white = GXColor { r: 255, g: 255, b: 255, a: 255 };
    let gray = GXColor { r: 170, g: 170, b: 170, a: 255 };
    let red = GXColor { r: 255, g: 80, b: 80, a: 255 };
    // the status lines at Hero's line places, or the error at ST_ERR1..4
    let status_or_err = |i: usize| -> (f32, f32, f32, GXColor) {
        if error {
            (70.0, [52.0, 70.0, 88.0, 106.0][i], 0.4, red)
        } else {
            (90.0, [52.0, 75.0, 98.0, 121.0][i], 0.4, white)
        }
    };
    let place: [(f32, f32, f32, GXColor); LINES] = [
        (70.0, 23.0, 0.5, white),
        status_or_err(0),
        status_or_err(1),
        status_or_err(2),
        status_or_err(3),
        (70.0, 132.5, 0.4, gray),
        (-130.0, -256.0, 0.5, gray),
        (-50.0, -256.0, 0.5, white),
        (-112.0, 20.0, 0.4, gray),
        (-112.0, 40.0, 0.5, white),
        (-112.0, 65.0, 0.4, gray),
        (-112.0, 85.0, 0.5, white),
        (70.0, 52.0, 0.45, white),
        (70.0, 75.0, 0.45, white),
        (70.0, 98.0, 0.45, white),
        // the set's score, after the header
        (LADDER_SCORE_X, 23.0, 0.5, white),
    ];
    // Hero's spinner glyphs (Shift-JIS) and colours
    let wait = GXColor { r: 0x3C, g: 0xBC, b: 0xFF, a: 0xFF };
    let done = GXColor { r: 0x33, g: 0xFF, b: 0x2F, a: 0xFF };
    for (i, (l, &(x, y, scale, c))) in lines.iter().zip(place.iter()).enumerate() {
        let s = if l.is_empty() { " " } else { l.as_str() };
        let (n, c) = if (L_SPIN..L_SPIN + 3).contains(&i) && !l.is_empty() {
            let (glyph, col): (&[u8], GXColor) = match l.as_str() {
                "wait0" => (&[0x81, 0x7B], wait),
                "wait1" => (&[0x81, 0x7E], wait),
                _ => (&[0x81, 0x7C], done),
            };
            (sis::HSD_SisLib_803A6B98_bytes(t, x, y, Some(glyph)), col)
        } else {
            (sis::HSD_SisLib_803A6B98_bytes(t, x, y, Some(&sis_text(s))), c)
        };
        sis::HSD_SisLib_803A7548(t, n, scale, scale);
        sis::HSD_SisLib_803A74F0(t, n, &c);
    }
    TEXT = t;
    SHOWN = lines;
}

#[cfg(test)]
mod door_tests {
    use super::*;

    /// Dec 7 (bracket strikes test): game 2's select opened on the default fighter, not the one this player played.
    #[test]
    fn a_sets_later_game_starts_on_the_last_fighter() {
        let ev = (-1i8, 0u8);
        assert_eq!(door_default((1, Some((2, 3))), ev), (2, 3), "game 2: last game's fighter and colour");
        assert_eq!(door_default((4, Some((20, 1))), ev), (20, 1));
        assert_eq!(door_default((0, Some((2, 3))), ev), ev, "a session's first game keeps the select's own");
        assert_eq!(door_default((1, None), (9, 2)), (9, 2), "no pick: the event data's");
        assert_eq!(door_default((1, Some((200, 0))), ev), ev, "never an id the door has no icon for");
        // the pick is applied once per select: taken, the way back from the stage select keeps the event data's
        let mut o = Online { game: 1, set_pick: Some((2, 3)), ..Default::default() };
        assert_eq!(door_default((o.game, o.set_pick.take()), ev), (2, 3));
        assert_eq!(door_default((o.game, o.set_pick.take()), (7, 1)), (7, 1), "the second prep keeps the player's choice");
    }

    /// (c) Dec 8: game 2's default (`set_pick`) only moves the door: nothing is locked in by it, and the select's
    /// lock-in, stage and Start state are what they were.
    #[test]
    fn the_set_pick_only_moves_the_door() {
        let mut o = Online { game: 1, set_pick: Some((2, 1)), conn: CONN_SUCCESS, ..Default::default() };
        let before = (o.lock, o.lock_stage, o.local_ready, o.start_locks, o.chose_stage);
        assert_eq!(door_default((o.game, o.set_pick.take()), (-1, 0)), (2, 1));
        assert_eq!((o.lock, o.lock_stage, o.local_ready, o.start_locks, o.chose_stage), before);
        assert_eq!(o.lock, None);
    }

    /// Dec 8 (set 4): locked in for game 2, the opponent's link dropped. Z must clear the error panel (it was kept
    /// from it mid-set, and the lock-in refused every unselect); then hold Z still asks "Forfeit set?" and A leaves.
    #[test]
    pub(super) fn a_dropped_lock_in_clears_with_z_then_hold_z_leaves() {
        const Z: u32 = HSD_PAD_Z as u32;
        const A: u32 = HSD_PAD_A as u32;
        let mut o = Online { mode: so::MODE_DIRECT, conn: CONN_ERROR, lock: Some((20, 2)), error: "the opponent disconnected".into(), chosen: true, ..Default::default() };
        // Z pressed: the error goes, the lock-in with it; the select is idle, the fighter still chosen
        let sess = session();
        let r = mid_set_keys(&mut o, false, Z, Z);
        assert!(r.4, "Z clears the error");
        assert_ne!(session(), sess, "the old session stays cancelled");
        assert_eq!((o.conn, o.lock, o.error.as_str(), o.chosen, o.mode), (CONN_IDLE, None, "", true, so::MODE_DIRECT));
        assert_eq!((r.0, r.2), (false, None));
        // Z held on: "Forfeit set?" after FORFEIT_HOLD frames, then A forfeits
        let mut confirm = false;
        let mut frames = 1;
        while !confirm {
            let r = mid_set_keys(&mut o, confirm, 0, Z);
            assert!(!r.4);
            confirm = r.0;
            frames += 1;
            assert!(frames <= FORFEIT_HOLD + 1, "hold Z asks within {FORFEIT_HOLD} frames");
        }
        let r = mid_set_keys(&mut o, confirm, A, A);
        assert_eq!(r.2, Some(LREQ_FORFEIT), "A on the question leaves the set");
        // a Z on the error panel while the question is up does not clear behind it; Z elsewhere changes nothing
        let mut o2 = Online { conn: CONN_ERROR, lock: Some((1, 0)), ..Default::default() };
        assert!(!mid_set_keys(&mut o2, true, Z, Z).4);
        let mut o3 = Online { conn: CONN_SUCCESS, lock: Some((1, 0)), ..Default::default() };
        assert!(!mid_set_keys(&mut o3, false, Z, Z).4);
        assert_eq!(o3.lock, Some((1, 0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests that use the shared state (ONLINE, the session number, the rollback guard) take turns.
    static STATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Round 3: every host-thread write goes through `with_session`, which refuses an older session's write and any
    /// write while a rollback game is live; `go_idle_if` likewise.
    #[test]
    fn host_writes_are_for_their_session_and_never_during_a_match() {
        let _g = STATE.lock().unwrap_or_else(|e| e.into_inner());
        begin(so::MODE_DIRECT, "");
        let s = session();
        assert_eq!(with_session(s, |o| {
            o.conn = CONN_MATCHMAKING;
            7
        }), Some(7));
        // a newer session (B and back in, or Z then Start): the old one's late writes change nothing
        wait_start(so::MODE_DIRECT, "");
        assert_eq!(with_session(s, |o| o.conn = CONN_ERROR), None);
        go_idle_if(s, |o| o.error = "late".into());
        assert_eq!(with(|o| (o.conn, o.error.is_empty())), (CONN_IDLE, true));
        // a match running (a rollback game alive): the current session's writes wait for the select
        let s2 = session();
        {
            let _live = rollback_live();
            assert!(rollback_is_live());
            assert_eq!(with_session(s2, |o| o.conn = CONN_ERROR), None);
            go_idle_if(s2, |o| o.error = "mid-match".into());
            assert_eq!(with(|o| (o.conn, o.error.is_empty())), (CONN_IDLE, true));
        }
        assert!(!rollback_is_live());
        assert!(with_session(s2, |o| o.conn = CONN_ERROR).is_some());
        assert_eq!(with(|o| o.conn), CONN_ERROR);
    }

    /// Round 3 review (HIGH): a B between lock_in's cancel check and its accept set the cancel, and the session went
    /// on to accept, LOCKED and a 120 s keep. `accept` tests the cancel and the hold-Z under the same lock as it
    /// writes, as css_decide's cancel is set under the lock it decides in.
    #[test]
    fn a_cancel_and_an_accept_never_both_win() {
        let _g = STATE.lock().unwrap_or_else(|e| e.into_inner());
        begin(so::MODE_DIRECT, "");
        let s = session();
        with(|o| o.cancel = true);
        assert!(!accept(s), "cancelled: not accepted");
        assert!(!with(|o| o.accepted));
        begin(so::MODE_DIRECT, "");
        let s = session();
        with(|o| o.disconnect = true);
        assert!(!accept(s), "hold-Z: not accepted");
        begin(so::MODE_DIRECT, "");
        let old = session();
        begin(so::MODE_DIRECT, "");
        assert!(!accept(old), "an older session: not accepted");
        let s = session();
        assert!(accept(s));
        assert!(with(|o| o.accepted && !o.cancel));
        // accepted first: a held B now goes on to the match and sets no cancel
        assert_eq!(exit_of(2, false, false, with(|o| o.accepted)), Exit::Go);
    }

    /// Round 3: a held B after both lock-ins (accepted) cancelled the select while the session, past the lock-in,
    /// never read the cancel: LOCKED stayed set. Once accepted the match goes on; before it, the old choices.
    #[test]
    fn back_held_after_both_locked_in_goes_on_to_the_match() {
        assert_eq!(exit_of(2, false, false, true), Exit::Go);
        assert_eq!(exit_of(2, true, false, true), Exit::Go);
        assert_eq!(exit_of(0, true, false, true), Exit::Go);
        assert_eq!(exit_of(2, false, false, false), Exit::Cancel);
        assert_eq!(exit_of(2, true, false, false), Exit::Cancel);
        assert_eq!(exit_of(0, true, false, false), Exit::Sss);
        assert_eq!(exit_of(0, true, true, false), Exit::Go);
        assert_eq!(exit_of(1, false, false, false), Exit::Go);
    }

    /// The shared state holds its text inline (no heap buffer a rollback load could rewind): longer text is cut at a
    /// character boundary, and the cell is one block off the image whatever the number of uses.
    #[test]
    fn shared_text_is_inline_and_cut_on_a_boundary() {
        let _g = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let mut t: Text<4> = "ABCDE".into();
        assert_eq!(t.as_str(), "ABCD");
        t.set("A\u{FF03}B"); // 'A' + a 3-byte character: 4 bytes fit
        assert_eq!(t.as_str(), "A\u{FF03}");
        t.set("AB\u{FF03}"); // the 3-byte character does not fit after 2 bytes
        assert_eq!(t.as_str(), "AB");
        t.clear();
        assert!(t.is_empty());
        assert!(!core::mem::needs_drop::<Online>(), "Online owns no heap memory");
        assert!(!core::mem::needs_drop::<(Text<64>, Text<32>)>());
        // the cells' pointers live in the host crate (never in a snapshot), not in this crate's statics
        assert_eq!(ONLINE.slot(), &melee_hoststate::SELECT_ONLINE as *const _);
        assert_eq!(USER.slot(), &melee_hoststate::SELECT_USER as *const _);
        assert_eq!(super::super::slippi_online::CODE_DONE.slot(), &melee_hoststate::DIRECT_CODE as *const _);
        init_host_cells();
        let p = ONLINE.cell() as *const _;
        with(|o| o.opp_code = "CCCC#003".into());
        assert_eq!(ONLINE.cell() as *const _, p);
        assert_eq!(with(|o| o.opp_code), "CCCC#003".into());
    }

    #[test]
    fn accepted_lock_in_beats_a_late_z() {
        // locked in, Z completes after the session accepted both lock-ins: the match goes on
        assert_eq!(connected_gate((true, true), true), Gate::Go);
        assert_eq!(connected_gate((true, false), true), Gate::Go);
        // a disconnect draining before any acceptance: no lock-in, no exit
        assert_eq!(connected_gate((false, true), true), Gate::Hold);
        assert_eq!(connected_gate((false, true), false), Gate::Hold);
        assert_eq!(connected_gate((false, false), true), Gate::On);
    }

    #[test]
    fn sound_edges() {
        // a set's next game: the select opens fresh (prev idle, not locked) and the kept link comes up: no sound
        assert_eq!(sound_edge(false, false, CONN_IDLE, CONN_OPPONENT_CONNECTING, false), None);
        assert_eq!(sound_edge(false, false, CONN_OPPONENT_CONNECTING, CONN_SUCCESS, false), None);
        assert_eq!(sound_edge(false, false, CONN_IDLE, CONN_SUCCESS, false), None);
        // the Nov 29 chirp: the last select's edges (locked in, connected) seen against the new one's first frame
        assert_eq!(sound_edge(true, false, CONN_SUCCESS, CONN_OPPONENT_CONNECTING, false), Some(0));
        // a real drop on the select, an error, a lock-in lost, and the opponent found gone on the way back
        assert_eq!(sound_edge(false, true, CONN_SUCCESS, CONN_IDLE, false), Some(0));
        assert_eq!(sound_edge(false, false, CONN_MATCHMAKING, CONN_ERROR, false), Some(3));
        assert_eq!(sound_edge(true, false, CONN_SUCCESS, CONN_SUCCESS, false), Some(0));
        assert_eq!(sound_edge(false, false, CONN_OPPONENT_CONNECTING, CONN_IDLE, true), Some(0));
        assert_eq!(sound_edge(false, false, CONN_OPPONENT_CONNECTING, CONN_IDLE, false), None);
    }

    #[test]
    fn panel() {
        // it sets LADDER_STAGES, as random_stage_is_legal does: unserialised, one saw the other's limit (Dec 7 gate)
        let _g = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let none = (String::new(), String::new());
        let mut o = Online { mode: so::MODE_DIRECT, conn: CONN_MATCHMAKING, search_code: "BBBB#002".into(), ..Default::default() };
        let l = panel_lines(&o, &none, &Ladder::default());
        assert_eq!((l[L_STATUS].as_str(), l[L_SPIN].as_str()), ("Select your character", SPIN_WAIT));
        assert_eq!((l[L_STATUS + 1].as_str(), l[L_SPIN + 1].as_str()), ("Searching for BBBB\u{FF03}002", SPIN_WAIT));
        o.chosen = true;
        let l = panel_lines(&o, &none, &Ladder::default());
        assert_eq!((l[L_STATUS].as_str(), l[L_SPIN].as_str()), ("Character selected", SPIN_DONE));
        assert_eq!(l[L_STATUS + 1], "Searching for BBBB\u{FF03}002");
        o.conn = CONN_OPPONENT_CONNECTING;
        assert_eq!(panel_lines(&o, &none, &Ladder::default())[L_STATUS + 1], "Connecting to BBBB\u{FF03}002");
        o.conn = CONN_MATCHMAKING;
        assert_eq!(panel_lines(&o, &none, &Ladder::default())[L_PROMPT], "Press Z to cancel");
        o.conn = CONN_SUCCESS;
        let l = panel_lines(&o, &none, &Ladder::default());
        assert_eq!((l[L_PLAYING].as_str(), l[L_OPP].as_str()), ("Playing:", "BBBB\u{FF03}002"));
        assert_eq!(l[L_STATUS + 1], "Press START to lock in");
        o.local_ready = true;
        let l = panel_lines(&o, &none, &Ladder::default());
        assert_eq!((l[L_STATUS + 1].as_str(), l[L_SPIN + 1].as_str()), ("Locked in", SPIN_DONE));
        assert_eq!((l[L_STATUS + 2].as_str(), l[L_SPIN + 2].as_str()), ("Waiting on BBBB\u{FF03}002", SPIN_WAIT));
        o.remote_ready = true;
        assert_eq!(panel_lines(&o, &none, &Ladder::default())[L_STATUS + 2], "Starting the match");
        let u = Online { mode: so::MODE_UNRANKED, conn: CONN_MATCHMAKING, ..Default::default() };
        let l = panel_lines(&u, &("Name".into(), "TEST#123".into()), &Ladder::default());
        assert_eq!((l[L_HEADER].as_str(), l[L_STATUS + 1].as_str()), ("Unranked Mode", "Searching for opponent"));
        assert_eq!((l[L_USER].as_str(), l[L_USER + 1].as_str(), l[L_USER + 3].as_str()), ("User", "Name", ""));
        let d = Online { mode: so::MODE_DIRECT, ..u.clone() };
        let l = panel_lines(&d, &("Name".into(), "TEST#123".into()), &Ladder::default());
        assert_eq!((l[L_USER].as_str(), l[L_USER + 1].as_str(), l[L_USER + 3].as_str()), ("User", "Name", "TEST\u{FF03}123"));
        let idl = Online { mode: so::MODE_DIRECT, conn: CONN_IDLE, chosen: true, ..Default::default() };
        assert_eq!(panel_lines(&idl, &none, &Ladder::default())[L_STATUS + 1], "Press START to search");
        // the opponent left: idle, the note shown, no search; after Start it reads "Searching"
        let mut gone = Online { mode: so::MODE_UNRANKED, conn: CONN_IDLE, chosen: true, error: "Your opponent disconnected".into(), ..Default::default() };
        let l = panel_lines(&gone, &none, &Ladder::default());
        assert_eq!((l[L_PLAYING].as_str(), l[L_OPP].as_str(), l[L_STATUS + 1].as_str()), ("Opponent left", "", "Press START to search"));
        gone.search_again = true;
        gone.error.clear();
        let l = panel_lines(&gone, &none, &Ladder::default());
        assert_eq!((l[L_PLAYING].as_str(), l[L_STATUS + 1].as_str()), ("", "Searching for opponent"));
        assert!(stage_allowed(0x1F) && stage_allowed(0x02) && !stage_allowed(0x15) && !stage_allowed(0));
        // a ladder set's legal stages narrow the pick; ids outside the online set never widen it
        set_ladder_stages(&[0x1F, 0x20, 0x15]);
        assert!(stage_allowed(0x1F) && stage_allowed(0x20) && !stage_allowed(0x02) && !stage_allowed(0x15));
        set_ladder_stages(&[]);
        assert!(stage_allowed(0x02));
    }

    /// The ladder's panel (melee/src/ladder_ranked.rs): Slippi's wording and places, the ladder's opponent, timers and
    /// score; Start queues and Z leaves on the ladder select, and nothing there starts a Slippi search.
    #[test]
    fn ladder_panel() {
        let _g = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let none = (String::new(), String::new());
        let mut lad = Ladder { on: true, phase: LP_SEARCHING, secs: 42, ..Default::default() };
        let mut o = Online { mode: so::MODE_RANKED, conn: CONN_MATCHMAKING, chosen: true, ..Default::default() };
        let l = panel_lines(&o, &none, &lad);
        assert_eq!(l[L_HEADER], "Ladder");
        assert_eq!((l[L_STATUS + 1].as_str(), l[L_SPIN + 1].as_str()), ("Searching for opponent 0:42", SPIN_WAIT));
        assert_eq!(l[L_PROMPT], "Press Z to cancel");
        assert_eq!((l[L_PLAYING].as_str(), l[L_SCORE].as_str()), ("", ""));
        lad.phase = LP_WAITING;
        lad.secs = 161;
        lad.name = "Zest".into();
        lad.code = "ZEST#2".into();
        o.conn = CONN_OPPONENT_CONNECTING;
        let l = panel_lines(&o, &none, &lad);
        assert_eq!(l[L_STATUS + 1], "Waiting on Zest 2:41");
        assert_eq!((l[L_PLAYING].as_str(), l[L_OPP].as_str()), ("Found:", "Zest ZEST\u{FF03}2"));
        lad.phase = LP_FOUND;
        let l = panel_lines(&o, &none, &lad);
        assert_eq!(l[L_STATUS + 1], "Connecting to Zest");
        // the set's games over Direct: the header stays the ladder's, the opponent is named, the score shows
        lad.phase = LP_SET;
        lad.wins = [1, 0];
        let d = Online { mode: so::MODE_DIRECT, conn: CONN_SUCCESS, opp_code: "ZEST#2".into(), chosen: true, ..Default::default() };
        let l = panel_lines(&d, &none, &lad);
        assert_eq!((l[L_HEADER].as_str(), l[L_PLAYING].as_str(), l[L_OPP].as_str(), l[L_SCORE].as_str()), ("Ladder", "Playing:", "Zest ZEST\u{FF03}2", "1-0"));
        lad.event = "Weekly 12".into();
        assert_eq!(panel_lines(&d, &none, &lad)[L_HEADER], "Weekly 12");
        // the pairing dropped at its deadline: searching again, with the note
        let again = Ladder { on: true, phase: LP_SEARCHING, expired: true, ..Default::default() };
        o.conn = CONN_MATCHMAKING;
        assert_eq!(panel_lines(&o, &none, &again)[L_PLAYING], "Opponent left");
        // off: the panel is Slippi's as before
        assert_eq!(panel_lines(&d, &none, &Ladder::default())[L_HEADER], "Direct Mode");
        // Start queues on the idle select (a fighter chosen), Z leaves while searching; neither searches Slippi
        LADDER.with(|l| *l = Ladder { on: true, ..Default::default() });
        with(|o| *o = Online { mode: so::MODE_RANKED, conn: CONN_IDLE, ..Default::default() });
        ranked_inputs(HSD_PAD_START as u32, CONN_IDLE, false);
        assert_eq!(ladder().req, 0, "no fighter: nothing");
        ranked_inputs(HSD_PAD_START as u32, CONN_IDLE, true);
        assert_eq!(ladder().req, LREQ_JOIN);
        with(|o| o.conn = CONN_MATCHMAKING);
        ranked_inputs(HSD_PAD_Z as u32, CONN_MATCHMAKING, true);
        assert_eq!((ladder().req, with(|o| o.conn)), (LREQ_LEAVE, CONN_IDLE));
        assert!(!with(|o| o.search_again), "never a Slippi search");
        // Slippi's error panel on the ladder's select: Z clears it to the idle select
        with(|o| {
            o.conn = CONN_ERROR;
            o.error = "Cooldown 12:00".into();
        });
        ranked_inputs(HSD_PAD_Z as u32, CONN_ERROR, true);
        assert_eq!(with(|o| (o.conn, o.error.is_empty())), (CONN_IDLE, true));
        // the set-over panel: A goes back to the online menu
        LADDER.with(|l| *l = Ladder { on: true, phase: LP_OVER, ..Default::default() });
        ranked_inputs(HSD_PAD_A as u32, CONN_IDLE, true);
        assert_eq!(ladder().req, LREQ_DONE);
        LADDER.with(|l| *l = Ladder::default());
    }

    /// The connect code reaches the panel text wherever the select is Direct (Hero `user_display_init(2)`): plain
    /// Direct, a ladder set's games, the set connected; never on the ladder's queue (Ranked) or Unranked.
    #[test]
    fn connect_code_on_direct_panels() {
        let me = ("Maple".to_string(), "MAPL#1".to_string());
        let code = |o: &Online, lad: &Ladder| {
            let l = panel_lines(o, &me, lad);
            (l[L_USER + 2].clone(), l[L_USER + 3].clone())
        };
        // (the code as the SIS font draws it: its '#' in the fullwidth form)
        let shown = ("Connect Code".to_string(), code_text("MAPL#1", 10));
        let none = (String::new(), String::new());
        let plain = Ladder::default();
        let set = Ladder { on: true, phase: LP_SET, name: "Zest".into(), code: "ZEST#2".into(), mid_set: true, random_stage: true, ..Default::default() };
        for conn in [CONN_IDLE, CONN_MATCHMAKING, CONN_SUCCESS] {
            let d = Online { mode: so::MODE_DIRECT, conn, ..Default::default() };
            assert_eq!(code(&d, &plain), shown, "plain Direct, connection {conn}");
            assert_eq!(code(&d, &set), shown, "a ladder set's Direct select, connection {conn}");
        }
        let r = Online { mode: so::MODE_RANKED, conn: CONN_IDLE, ..Default::default() };
        assert_eq!(code(&r, &Ladder { on: true, ..Default::default() }), none, "the ladder's queue");
        let u = Online { mode: so::MODE_UNRANKED, conn: CONN_IDLE, ..Default::default() };
        assert_eq!(code(&u, &plain), none, "Unranked");
    }

    /// One select for the set (owner Dec 6): the Direct link under the ladder's select is never named; the set's
    /// stage is random (no stage select); between games a drop shows the wait; the set-over panel; Forfeit set?.
    #[test]
    fn ladder_set_panels() {
        let none = (String::new(), String::new());
        let me = ("Maple".to_string(), "MAPL#1".to_string());
        let mut lad = Ladder { on: true, phase: LP_SET, name: "Zest".into(), code: "ZEST#2".into(), mid_set: true, random_stage: true, ..Default::default() };
        // the connect: "Connecting to" the name, not "Searching for" the code; my connect code in the user box, as on
        // Hero's Direct select (owner Dec 9)
        let d = Online { mode: so::MODE_DIRECT, conn: CONN_MATCHMAKING, search_code: "ZEST#2".into(), chosen: true, ..Default::default() };
        let l = panel_lines(&d, &me, &lad);
        assert_eq!((l[L_HEADER].as_str(), l[L_STATUS + 1].as_str()), ("Ladder", "Connecting to Zest"));
        assert_eq!((l[L_USER + 1].as_str(), l[L_USER + 2].as_str(), l[L_USER + 3].as_str()), ("Maple", "Connect Code", code_text("MAPL#1", 10).as_str()));
        assert_eq!(l[L_PROMPT], "Hold Z to leave set");
        // the stage pick is random: the loser locks in like the winner
        let c = Online { mode: so::MODE_DIRECT, conn: CONN_SUCCESS, chosen: true, winner: WINNER_LOST, ..Default::default() };
        assert_eq!(panel_lines(&c, &none, &lad)[L_STATUS + 1], "Press START to lock in");
        // a bracket set keeps the loser's stage select
        let b = Ladder { random_stage: false, ..lad };
        assert_eq!(panel_lines(&c, &none, &b)[L_STATUS + 1], "Press START to select stage");
        // between games: the reason and the re-dial with its time
        lad.phase = LP_REJOIN;
        lad.line1 = "Opponent left".into();
        lad.secs = 102;
        let l = panel_lines(&d, &none, &lad);
        assert_eq!((l[L_STATUS].as_str(), l[L_STATUS + 1].as_str(), l[L_PROMPT].as_str()), ("Opponent left", "Reconnecting to Zest 1:42", "Hold Z to leave set"));
        // Forfeit set?
        lad.confirm = true;
        let l = panel_lines(&c, &none, &lad);
        assert_eq!((l[L_STATUS].as_str(), l[L_STATUS + 1].as_str(), l[L_PROMPT].as_str()), ("Forfeit set?", "", "A Forfeit  B Back"));
        // the set is over
        let over = Ladder { on: true, phase: LP_OVER, name: "Zest".into(), code: "ZEST#2".into(), line1: "Won 2-0".into(), line2: "Counted".into(), wins: [2, 0], ..Default::default() };
        let r = Online { mode: so::MODE_RANKED, conn: CONN_IDLE, chosen: true, ..Default::default() };
        let l = panel_lines(&r, &none, &over);
        assert_eq!((l[L_HEADER].as_str(), l[L_STATUS].as_str(), l[L_STATUS + 1].as_str(), l[L_STATUS + 2].as_str()), ("Ladder", "Won 2-0", "Counted", ""));
        assert_eq!((l[L_OPP].as_str(), l[L_PROMPT].as_str(), l[L_SCORE].as_str()), ("Zest ZEST\u{FF03}2", "", ""));
        // a bracket set's set-over screen keeps its event as the header (Dec 8 audit: it said "Ladder")
        assert_eq!(panel_lines(&r, &none, &Ladder { event: "Weekly 12".into(), ..over })[L_HEADER], "Weekly 12");
        // Dec 8 audit: no score on the error panel ("Error 0-1")
        let e = Online { mode: so::MODE_DIRECT, conn: CONN_ERROR, error: "the opponent disconnected".into(), ..Default::default() };
        let set = Ladder { on: true, phase: LP_SET, mid_set: true, wins: [0, 1], name: "Zest".into(), ..Default::default() };
        let l = panel_lines(&e, &none, &set);
        assert_eq!((l[L_HEADER].as_str(), l[L_SCORE].as_str()), ("Error", ""));
        assert_eq!(panel_lines(&Online { conn: CONN_SUCCESS, ..e }, &none, &set)[L_SCORE], "0-1", "the score while linked");
    }

    /// Task 14: every set state the select can be in, for each set flow: connecting, connected (chosen, locked, both),
    /// the drop between games, the error, Forfeit set?, the set over. `(online, ladder, proc)`.
    fn set_states() -> std::vec::Vec<(Online, Ladder, super::super::slippi_proc::Proc, super::super::setflow::Flow)> {
        use super::super::setflow::Flow;
        use super::super::slippi_proc as sp;
        let base = Ladder { on: true, phase: LP_SET, mid_set: true, name: "Zest".into(), code: "ZEST#2".into(), wins: [1, 0], line1: "Opponent left".into(), secs: 42, ..Default::default() };
        let mut out = std::vec::Vec::new();
        for (flow, lad, front) in [
            (Flow::Ladder, Ladder { random_stage: true, ..base }, sp::PF_OFF),
            (Flow::Ladder, base, sp::PF_OFF),
            (Flow::Guided, base, sp::PF_GUIDED),
            (Flow::Fallback, base, sp::PF_FALLBACK),
            (Flow::Pending, base, sp::PF_PENDING),
        ] {
            let pr = sp::Proc { front, phase: sp::PH_PROCEDURE, step: sp::PS_CHAR, mine: true, secs: 30, name: "Zest".into(), link: "melee.rs/ladder/sets/9".into(), opp_char: Some(20), b8: if front == sp::PF_FALLBACK { Some(31) } else { None }, chosen: Some(8), ..Default::default() };
            for conn in [CONN_IDLE, CONN_INITIALIZING, CONN_MATCHMAKING, CONN_OPPONENT_CONNECTING, CONN_SUCCESS, CONN_ERROR] {
                for (chosen, local, remote, winner) in [(false, false, false, WINNER_NULL), (true, false, false, WINNER_LOST), (true, true, false, WINNER_WON), (true, true, true, WINNER_LOST)] {
                    let o = Online { mode: so::MODE_DIRECT, conn, chosen, local_ready: local, remote_ready: remote, winner, search_code: "ZEST#2".into(), opp_code: "ZEST#2".into(), error: "Your opponent disconnected".into(), ..Default::default() };
                    for l in [lad, Ladder { phase: LP_REJOIN, ..lad }, Ladder { confirm: true, ..lad }] {
                        out.push((o.clone(), l, pr, flow));
                    }
                    // the set over and its rejoin run on the ranked select
                    let r = Online { mode: so::MODE_RANKED, ..o.clone() };
                    out.push((r.clone(), Ladder { phase: LP_OVER, mid_set: false, line1: "Won 2-0".into(), line2: "Counted".into(), ..lad }, pr, flow));
                    out.push((r, Ladder { phase: LP_REJOIN, ..lad }, pr, flow));
                }
            }
        }
        out
    }

    /// Task 14 (audit #1, #10): where a set flow draws its own screens (`text_panel == false`), the select's text panel
    /// shows no status, spinner, prompt, error or score line: the layer draws them. Plain Direct and the queue select
    /// keep every line (the `panel`, `ladder_panel` and `ladder_set_panels` tests).
    #[test]
    fn text_panel_only_when_off() {
        use super::super::setflow::{flow_of, screens, Flow};
        let none = (String::new(), String::new());
        for (o, lad, pr, flow) in set_states() {
            assert_eq!(flow_of(&o, &lad, &pr, flow), flow, "{flow:?} {lad:?}: the state is the flow's");
            assert!(!screens(flow).text_panel);
            let l = panel_lines_flow(&o, &none, &lad, &pr, flow);
            for i in (L_STATUS..L_STATUS + 4).chain([L_PROMPT, L_SCORE]).chain(L_SPIN..L_SPIN + 3) {
                assert!(l[i].is_empty(), "{flow:?} conn {} phase {} confirm {}: line {i} {:?}", o.conn, lad.phase, lad.confirm, l[i]);
            }
            assert_ne!(l[L_HEADER], "Error", "{flow:?}: the error is the layer's");
        }
        // Off: the panel as before, status, prompt and score included
        let d = Online { mode: so::MODE_DIRECT, conn: CONN_MATCHMAKING, search_code: "BBBB#002".into(), chosen: true, ..Default::default() };
        let p = super::super::slippi_proc::Proc::default();
        assert_eq!(panel_lines_flow(&d, &none, &Ladder::default(), &p, Flow::Off), panel_lines(&d, &none, &Ladder::default()));
        assert_eq!(panel_lines_flow(&d, &none, &Ladder::default(), &p, Flow::Off)[L_PROMPT], "Press Z to cancel");
        let q = Online { mode: so::MODE_RANKED, conn: CONN_MATCHMAKING, chosen: true, ..Default::default() };
        let lad = Ladder { on: true, phase: LP_SEARCHING, secs: 42, ..Default::default() };
        assert_eq!(panel_lines_flow(&q, &none, &lad, &p, Flow::Off), panel_lines(&q, &none, &lad), "the queue select");
    }

    /// Task 10's review: lock-in is A to confirm in the set flows; no line a set flow shows says START.
    #[test]
    fn set_flow_lines_have_no_start() {
        let me = ("Maple".to_string(), "MAPL#1".to_string());
        for (o, lad, pr, flow) in set_states() {
            for (i, l) in panel_lines_flow(&o, &me, &lad, &pr, flow).iter().enumerate() {
                assert!(!l.to_uppercase().contains("START"), "{flow:?} conn {} phase {}: line {i} {l:?}", o.conn, lad.phase);
            }
        }
    }

    /// Task 14 (audit #8): one Z prompt in every set state, the table's HOLD Z TO LEAVE (mid-set a Z press is stripped,
    /// `mid_set_keys`, so "Press Z to cancel" was a wrong label); Forfeit set? while its question is up. Outside a set,
    /// today's prompts.
    #[test]
    fn one_z_prompt_in_a_set() {
        use super::super::setflow::Flow;
        use super::super::setflow_strings::{s, S};
        use super::super::setflow_view::{prompt, Prompt};
        let none = (String::new(), String::new());
        for (o, lad, pr, flow) in set_states() {
            let want = if lad.confirm { Prompt::Forfeit } else { Prompt::HoldZ };
            assert_eq!(prompt(flow, &lad), want, "{flow:?} conn {} phase {}", o.conn, lad.phase);
            assert!(!panel_lines_flow(&o, &none, &lad, &pr, flow)[L_PROMPT].contains("Press Z"), "{flow:?} conn {}", o.conn);
        }
        assert_eq!(Prompt::HoldZ.key(), Some(S::HoldZToLeave));
        assert_eq!(s(Prompt::HoldZ.key().unwrap()), "HOLD Z TO LEAVE");
        assert_eq!(Prompt::Forfeit.key(), Some(S::ForfeitSet));
        assert_eq!(prompt(Flow::Off, &Ladder { on: true, mid_set: true, ..Default::default() }), Prompt::None);
        // outside a set: today's prompts on the text panel
        let p = super::super::slippi_proc::Proc::default();
        for (conn, want) in [(CONN_MATCHMAKING, "Press Z to cancel"), (CONN_OPPONENT_CONNECTING, "Press Z to cancel"), (CONN_SUCCESS, "Hold Z to disconnect"), (CONN_ERROR, "Press Z to clear error")] {
            let o = Online { mode: so::MODE_DIRECT, conn, ..Default::default() };
            assert_eq!(panel_lines_flow(&o, &none, &Ladder::default(), &p, Flow::Off)[L_PROMPT], want);
        }
    }

    /// Task 14 (audit #11): the one opponent line left in a set flow (Slippi's "Playing:" place) names them as every
    /// other set-flow piece does, by `opp_name`; no other line names them.
    #[test]
    fn opp_named_once() {
        use super::super::setflow_view::opp_name;
        let none = (String::new(), String::new());
        for (o, lad, pr, flow) in set_states() {
            let l = panel_lines_flow(&o, &none, &lad, &pr, flow);
            let name = sis_name(opp_name(&lad, &o).as_str());
            if !l[L_OPP].is_empty() {
                assert_eq!(l[L_OPP], name, "{flow:?} conn {} phase {}", o.conn, lad.phase);
            }
            for (i, x) in l.iter().enumerate() {
                if i != L_OPP {
                    assert!(!x.contains("Zest") && !x.contains("ZEST"), "{flow:?} conn {} phase {}: line {i} {x:?}", o.conn, lad.phase);
                }
            }
        }
        // the code when the site gives no name (not "name code" as Slippi's place showed)
        let lad = Ladder { on: true, phase: LP_SET, mid_set: true, code: "ZEST#2".into(), random_stage: true, ..Default::default() };
        let o = Online { mode: so::MODE_DIRECT, conn: CONN_SUCCESS, chosen: true, opp_code: "ZEST#2".into(), ..Default::default() };
        let l = panel_lines_flow(&o, &none, &lad, &super::super::slippi_proc::Proc::default(), super::super::setflow::Flow::Ladder);
        assert_eq!((l[L_PLAYING].as_str(), l[L_OPP].as_str()), ("Playing:", "ZEST\u{FF03}2"));
    }

    #[test]
    fn forfeit_question() {
        let (a, b, z) = (HSD_PAD_A as u32, HSD_PAD_B as u32, HSD_PAD_Z as u32);
        // Z held: nothing until the hold is full, then the question (sound 1)
        assert_eq!(forfeit_step(false, 0, z, z), (false, 1, None, None));
        assert_eq!(forfeit_step(false, FORFEIT_HOLD - 1, 0, z), (true, 0, None, Some(1)));
        // let go: the count restarts
        assert_eq!(forfeit_step(false, 50, 0, 0), (false, 0, None, None));
        // the question: A forfeits, B goes back (sound 0), anything else waits
        assert_eq!(forfeit_step(true, 0, a, a), (false, 0, Some(LREQ_FORFEIT), None));
        assert_eq!(forfeit_step(true, 0, b, b), (false, 0, None, Some(0)));
        assert_eq!(forfeit_step(true, 0, z, z), (true, 0, None, None));
    }

    /// The site's stage rule (melee/src/ladder_pick.rs): Direct's chooser locks in with the site's stage, never a random
    /// one and never a stage picked by hand on a stock stage select (review: a pick that ended on the way to the stage
    /// select); nothing while it is not known; the rule off keeps the random legal stage.
    #[test]
    fn the_sites_stage_rule_in_the_lock_in() {
        let _g = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let lock = |chose: Option<u16>, winner: u8| {
            let mut o = Online::default();
            let t = lock_tail(&mut o, true, false, true, 2, 0, true, winner, chose, true, 7);
            (t, o.lock_stage)
        };
        set_ladder_set_stage(SetStage::Chosen(8));
        assert_eq!(ladder_set_stage(), SetStage::Chosen(8));
        assert_eq!(lock(None, WINNER_LOST), (Tail::Locked(Some(8)), Some(8)));
        assert_eq!(lock(Some(31), WINNER_LOST), (Tail::Locked(Some(8)), Some(8)), "the site's stage over a hand pick");
        assert_eq!(lock(None, WINNER_WON), (Tail::Locked(None), None), "the winner sends no stage");
        set_ladder_set_stage(SetStage::Waiting);
        assert_eq!(lock(None, WINNER_LOST), (Tail::None, None));
        assert_eq!(lock(Some(31), WINNER_LOST), (Tail::None, None));
        // a stage select opened under the rule is never the stock one: with no pick cell it leaves at once
        super::super::slippi_proc::PROC.with(|p| *p = Default::default());
        assert!(super::super::slippi_proc::enter_sss());
        assert!(super::super::slippi_proc::sss_leave(&super::super::slippi_proc::proc(), 0));
        let _ = super::super::slippi_proc::leave_sss();
        set_ladder_set_stage(SetStage::Off);
        let (t, st) = lock(None, WINNER_LOST);
        assert!(matches!(t, Tail::Locked(Some(_))) && st.is_some_and(|s| ONLINE_STAGES.contains(&s)), "off: a random legal stage");
        assert!(!super::super::slippi_proc::enter_sss(), "off: the stock stage select as before");
        let _ = super::super::slippi_proc::leave_sss();
    }

    #[test]
    fn random_stage_is_legal() {
        let _g = STATE.lock().unwrap_or_else(|e| e.into_inner());
        set_ladder_stages(&[0x1F, 0x20, 0x15]);
        for seed in 0..50 {
            assert!([0x1F, 0x20].contains(&random_legal_stage(seed)));
        }
        set_ladder_stages(&[]);
        for seed in 0..50 {
            assert!(ONLINE_STAGES.contains(&random_legal_stage(seed)));
        }
    }

    #[test]
    fn os_errors_read_short_and_punctuation_keeps_its_glyphs() {
        let raw = "bind: Only one usage of each socket address (protocol/network address/port) is normally permitted. (os error 10048)";
        assert_eq!(human_error(raw), "The network port is busy. Close other Slippi or Melee windows and try again");
        assert!(wrap_error(raw).iter().all(|l| l.len() <= 30));
        assert_eq!(human_error("Your opponent disconnected"), "Your opponent disconnected");
        assert_eq!(human_error("bind: x (os error 10049)"), "The network port could not be opened. Try again");
        // every byte the encoder would misread as a lead byte goes in as a pair the SIS font has
        let atlas = &melee_runtime::tu::hsd_3A76::lbl_8040C8C0;
        let has = |lo: u8| atlas.chunks(2).any(|p| p == [0x81, lo]);
        for b in 0x21u8..0x7F {
            if b.is_ascii_alphanumeric() || b"\"',-.:".contains(&b) {
                assert_eq!(sis_text(&(b as char).to_string()), [b], "{}", b as char);
            } else if let Some(lo) = sjis_punct(b) {
                assert!(has(lo), "{} -> 81 {lo:02X} not in the font", b as char);
            }
        }
        assert_eq!(sis_text("a(b/c)"), [b'a', 0x81, 0x69, b'b', 0x81, 0x5E, b'c', 0x81, 0x6A]);
    }

    #[test]
    fn server_error_wraps_safely() {
        let e = Online {
            mode: so::MODE_UNRANKED,
            conn: CONN_ERROR,
            error: "matchmaking: server error: A new version has been released. Return to menu to update".into(),
            ..Default::default()
        };
        let l = panel_lines(&e, &(String::new(), String::new()), &Ladder::default());
        assert_eq!(l[L_HEADER], "Error");
        assert_eq!(&l[L_ERR..L_ERR + 3], ["A new version has been", "released. Return to menu to", "update"]);
        let long = "x".repeat(500) + " \u{1F600} " + &"word ".repeat(80);
        let w = wrap_error(&long);
        assert!(w.len() <= 4 && w.iter().all(|s| s.len() <= 30 && s.is_ascii()));
        assert_eq!(wrap_error(""), ["The connection failed"]);
    }
}

/// Task 10 (set-flow screens): the set flows' A-to-confirm lock-in, driven through `inputs`' pure parts.
#[cfg(test)]
mod confirm_tests {
    use super::super::setflow_confirm::ConfirmAct;
    use super::super::setflow_opt::{project, OPT};
    use super::super::setflow_view::{css, Flow, Stamp};
    use super::super::slippi_proc::{self as sp, CssAct, Proc, ProcReq, PF_GUIDED, PH_PROCEDURE, PS_CHAR};
    use super::*;

    const A: u32 = HSD_PAD_A as u32;
    const B: u32 = HSD_PAD_B as u32;
    const START: u32 = HSD_PAD_START as u32;

    fn connected() -> Online {
        Online { mode: so::MODE_DIRECT, conn: CONN_SUCCESS, winner: WINNER_WON, ..Default::default() }
    }

    /// One ladder-set frame as `inputs` runs it (this side Direct's winner: no stage goes with the lock-in).
    fn lad(c: &mut CssConfirm, o: &mut Online, trigger: u32, ready: bool, ck: i8, color: u8) -> (ConfirmAct<u8>, Tail) {
        let (winner, chose) = (o.winner, o.chose_stage);
        ladder_flow_frame(c, o, trigger, ready, ck, color, false, winner, chose, true, 7, false)
    }

    fn guided_proc() -> Proc {
        Proc { front: PF_GUIDED, phase: PH_PROCEDURE, game_no: 1, best_of: 3, step: PS_CHAR, mine: true, rev: 4, ..Default::default() }
    }

    /// One guided frame as `inputs` runs it; a request is applied as `inputs` does (PROC and OPT).
    fn guided(c: &mut CssConfirm, p: &Proc, trigger: u32, ready: bool, ck: i8, color: u8) -> CssAct {
        let pending = OPT.with(|o| o.mv.is_some());
        let act = guided_set_frame(c, p, trigger, ready, ck, color, true, false, pending, false);
        if let CssAct::Req(r, _) = act {
            apply_req(r, p);
        }
        act
    }

    fn reset_cells() {
        sp::PROC.with(|x| *x = Proc::default());
        OPT.with(|o| *o = Default::default());
    }

    #[test]
    fn css_pick_asks_and_sends_nothing() {
        let mut c = CssConfirm::default();
        let mut o = connected();
        assert_eq!(lad(&mut c, &mut o, 0, true, 20, 1).0, ConfirmAct::Ask(20));
        assert_eq!(c.confirm.ask, Some(20));
        assert_eq!(o.lock, None, "the pick sends nothing");
        let _g = sp::tests::BOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_cells();
        let mut c = CssConfirm::default();
        let p = guided_proc();
        assert_eq!(guided(&mut c, &p, 0, true, 20, 1), CssAct::None);
        assert_eq!(c.confirm.ask, Some(20));
        assert_eq!(sp::PROC.with(|x| x.req), ProcReq::None);
        assert_eq!(OPT.with(|x| x.mv), None);
    }

    #[test]
    fn css_a_confirms_at_once() {
        let mut c = CssConfirm::default();
        let mut o = connected();
        lad(&mut c, &mut o, 0, true, 20, 1);
        let (act, tail) = lad(&mut c, &mut o, A, true, 20, 1);
        assert_eq!(act, ConfirmAct::Send(20));
        assert_eq!(tail, Tail::Locked(None));
        assert_eq!(o.lock, Some((20, 1)), "the lock-in goes out that same frame");
        let _g = sp::tests::BOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_cells();
        let mut c = CssConfirm::default();
        let p = guided_proc();
        guided(&mut c, &p, 0, true, 20, 1);
        assert_eq!(guided(&mut c, &p, A, true, 20, 1), CssAct::Req(ProcReq::Declare { ck: 20, color: 1 }, 1));
        assert_eq!(sp::PROC.with(|x| (x.req, x.pending)), (ProcReq::Declare { ck: 20, color: 1 }, true));
        let opt = OPT.with(|x| *x);
        assert_eq!(opt.mv, Some(ProcReq::Declare { ck: 20, color: 1 }), "opt_note made");
        assert_eq!(css(Flow::Guided, &connected(), &project(&p, &opt), false).stamps[0], Stamp::Locked { pending: true });
    }

    #[test]
    fn css_a_then_b_returns_to_choosing() {
        let mut c = CssConfirm::default();
        let mut o = connected();
        lad(&mut c, &mut o, 0, true, 20, 1);
        assert!(css_masked(&c));
        // B reaches the vanilla select (the token goes back to the hand): never masked
        assert_eq!(cursor_trigger(B, css_masked(&c)), B);
        assert_eq!(lad(&mut c, &mut o, B, true, 20, 1).0, ConfirmAct::Cancel);
        assert_eq!((c.confirm.ask, o.lock), (None, None));
        assert!(!css_masked(&c));
        // the token in the hand: nothing is offered, nothing asked
        assert_eq!(lad(&mut c, &mut o, 0, false, -1, 0).0, ConfirmAct::None);
        let _g = sp::tests::BOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_cells();
        let mut c = CssConfirm::default();
        let p = guided_proc();
        guided(&mut c, &p, 0, true, 20, 1);
        assert_eq!(guided(&mut c, &p, B, true, 20, 1), CssAct::None);
        assert_eq!(c.confirm.ask, None);
        assert_eq!(sp::PROC.with(|x| x.req), ProcReq::None, "no request");
    }

    #[test]
    fn css_confirm_a_never_reaches_the_cursor() {
        let mut c = CssConfirm::default();
        let mut o = connected();
        lad(&mut c, &mut o, 0, true, 20, 1);
        // the cursor runs before `inputs` (fn_80262F44): it reads the question left by the frame before
        let t = cursor_trigger(A, css_masked(&c));
        assert_eq!(t & A, 0, "the puck is not lifted");
        // so the door is still chosen as `inputs` sees the A, and the A sends
        assert_eq!(lad(&mut c, &mut o, A, true, 20, 1).0, ConfirmAct::Send(20));
        assert_eq!(o.lock, Some((20, 1)));
        // nothing asked: A reaches the cursor (picking a fighter)
        let c2 = CssConfirm::default();
        assert_eq!(cursor_trigger(A, css_masked(&c2)), A);
    }

    #[test]
    fn css_door_start_needs_an_action() {
        // game 2: the door opens on the set's last fighter (ready at entry)
        let mut c = CssConfirm::opened(true);
        let mut o = connected();
        assert_eq!(lad(&mut c, &mut o, 0, true, 20, 1).0, ConfirmAct::None, "no question at entry");
        assert_eq!(lad(&mut c, &mut o, 0, true, 20, 1).0, ConfirmAct::None);
        assert!(css_masked(&c), "an A at the untouched door is masked: the puck stays down");
        assert_eq!(cursor_trigger(A, css_masked(&c)) & A, 0);
        assert_eq!(lad(&mut c, &mut o, A, true, 20, 1).0, ConfirmAct::Ask(20), "A asks");
        assert_eq!(o.lock, None);
        assert_eq!(lad(&mut c, &mut o, A, true, 20, 1).0, ConfirmAct::Send(20), "A sends that fighter");
        assert_eq!(o.lock, Some((20, 1)));
        // the puck lifted instead (B: the token to the hand): choosing as normal, and placing it asks
        let mut c = CssConfirm::opened(true);
        let mut o = connected();
        lad(&mut c, &mut o, 0, true, 20, 1);
        assert_eq!(lad(&mut c, &mut o, B, false, -1, 0).0, ConfirmAct::None);
        assert!(!css_masked(&c), "acted on: A is the cursor's again");
        assert_eq!(lad(&mut c, &mut o, 0, false, -1, 0).0, ConfirmAct::None);
        assert_eq!(lad(&mut c, &mut o, 0, true, 9, 2).0, ConfirmAct::Ask(9), "placing it asks");
        assert_eq!(o.lock, None);
    }

    #[test]
    fn css_colour_change_keeps_the_ask() {
        let mut c = CssConfirm::default();
        let mut o = connected();
        assert_eq!(lad(&mut c, &mut o, 0, true, 20, 1).0, ConfirmAct::Ask(20));
        // Y: the colour goes to 2; the question stays up
        assert_eq!(lad(&mut c, &mut o, HSD_PAD_Y as u32, true, 20, 2).0, ConfirmAct::None);
        assert_eq!(c.confirm.ask, Some(20));
        assert_eq!(lad(&mut c, &mut o, A, true, 20, 2).0, ConfirmAct::Send(20));
        assert_eq!(o.lock, Some((20, 2)), "the colour at the Send");
    }

    #[test]
    fn css_double_tap_locks_once() {
        // A (the pick), nothing, A two frames later: the fighter lands on frame 3
        let frames = [(A, false, -1i8), (0, false, -1), (A, true, 20), (0, true, 20), (A, true, 20), (0, true, 20)];
        let mut c = CssConfirm::default();
        let mut o = connected();
        let mut locks = 0;
        for &(t, ready, ck) in &frames {
            if lad(&mut c, &mut o, t, ready, ck, 1).1 != Tail::None {
                locks += 1;
            }
        }
        assert_eq!(locks, 1);
        assert_eq!(o.lock, Some((20, 1)));
        let _g = sp::tests::BOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_cells();
        let mut c = CssConfirm::default();
        let mut p = guided_proc();
        let mut decl = 0;
        for &(t, ready, ck) in &frames {
            if let CssAct::Req(ProcReq::Declare { .. }, _) = guided(&mut c, &p, t, ready, ck, 1) {
                decl += 1;
            }
            p.pending = sp::PROC.with(|x| x.pending); // the host's view of the request on the next frame
        }
        assert_eq!(decl, 1, "exactly one Declare");
    }

    #[test]
    fn start_does_nothing_in_set_flows() {
        let mut c = CssConfirm::default();
        let mut o = connected();
        lad(&mut c, &mut o, 0, true, 20, 1);
        let before = c;
        assert_eq!(lad(&mut c, &mut o, START, true, 20, 1), (ConfirmAct::None, Tail::None));
        assert_eq!((o.lock, c), (None, before), "no lock, no ask change");
        let _g = sp::tests::BOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_cells();
        let mut c = CssConfirm::default();
        let p = guided_proc();
        guided(&mut c, &p, 0, true, 20, 1);
        let before = c;
        assert_eq!(guided(&mut c, &p, START, true, 20, 1), CssAct::None);
        assert_eq!(c, before);
        assert_eq!(sp::PROC.with(|x| x.req), ProcReq::None, "no request");
        // plain Direct (Flow::Off): START locks in as today
        let mut o = connected();
        assert!(advance_of(false, START, false, false, false));
        let adv = advance_of(false, START, false, false, false);
        assert_eq!(lock_tail(&mut o, adv, false, true, 20, 1, true, WINNER_WON, None, false, 7), Tail::Locked(None));
        assert_eq!(o.lock, Some((20, 1)));
        assert!(!advance_of(true, START, true, false, false), "a set flow: neither START nor the search's START lock in");
    }

    fn set_lad() -> Ladder {
        Ladder { on: true, mid_set: true, phase: LP_SET, ..Default::default() }
    }

    /// Fix round 1: a game-2 door on the fallback (the set page picks) never runs the confirm: nothing stays masked,
    /// and after B (the puck to the hand) A places the fighter.
    #[test]
    fn fallback_door_start_never_masks() {
        let p = Proc { front: sp::PF_FALLBACK, ..Default::default() };
        let lad = set_lad();
        assert!(!confirm_runs(so::MODE_DIRECT, &lad, &p));
        let mut c = CssConfirm::opened(true);
        css_gate(&mut c, false, true, 0, true);
        assert!(!css_masked(&c), "no mask at the door");
        css_gate(&mut c, false, true, B, false);
        assert!(!css_masked(&c));
        assert_eq!(cursor_trigger(A, css_masked(&c)), A, "A reaches the cursor: the fighter is placed");
        // a ladder set on the fallback front is the ladder flow (random stage): the confirm runs there
        assert!(confirm_runs(so::MODE_DIRECT, &Ladder { random_stage: true, ..lad }, &p));
    }

    /// Fix round 1: a procedure not started yet (PF_PENDING) runs no confirm either: no mask.
    #[test]
    fn pending_front_never_masks() {
        let p = Proc { front: sp::PF_PENDING, ..Default::default() };
        assert!(!confirm_runs(so::MODE_DIRECT, &set_lad(), &p));
        let mut c = CssConfirm::opened(true);
        css_gate(&mut c, confirm_runs(so::MODE_DIRECT, &set_lad(), &p), true, 0, true);
        assert!(!css_masked(&c));
        assert_eq!(cursor_trigger(A, css_masked(&c)), A);
        // the flows that run it keep the door start
        assert!(confirm_runs(so::MODE_DIRECT, &set_lad(), &guided_proc()));
        assert!(confirm_runs(so::MODE_DIRECT, &set_lad(), &Proc::default()), "a bracket set without a procedure: the ladder flow");
        let mut c = CssConfirm::opened(true);
        css_gate(&mut c, true, true, 0, true);
        assert!(css_masked(&c), "connected, the guided / ladder frame steps it");
        assert!(!confirm_runs(so::MODE_DIRECT, &Ladder { mid_set: false, ..set_lad() }, &guided_proc()), "outside a set");
    }

    /// One connected select frame of a ladder set as `inputs` runs it from `css_gate` on: the confirm's gate, then the
    /// path `select_path` picks (the procedure's branches return as `inputs`' do: PF_PENDING, and the fallback until
    /// the set page settled), then the ladder flow's frame. Returns the tail; `asks` counts the questions put.
    fn set_frame(c: &mut CssConfirm, o: &mut Online, lad: &Ladder, p: &Proc, trigger: u32, ready: bool, ck: i8, asks: &mut u32) -> Tail {
        css_gate(c, confirm_runs(o.mode, lad, p), o.conn == CONN_SUCCESS, trigger, ready);
        if o.conn != CONN_SUCCESS || o.local_ready {
            return Tail::None;
        }
        if o.winner == WINNER_NULL {
            o.winner = if o.local_index == 0 { WINNER_LOST } else { WINNER_WON };
        }
        match select_path(true, lad, p) {
            SelectPath::Procedure if p.front == sp::PF_PENDING || !sp::fallback_may_lock(p) => return Tail::None,
            SelectPath::Procedure => panic!("the guided path is not driven here"),
            SelectPath::Plain => panic!("a set's select"),
            SelectPath::Ladder => {}
        }
        let asked = c.confirm.ask;
        let (winner, chose) = (o.winner, o.chose_stage);
        let (_, tail) = ladder_flow_frame(c, o, trigger, ready, ck, 0, false, winner, chose, lad.random_stage, 7, p.front == sp::PF_PENDING);
        if c.confirm.ask.is_some() && c.confirm.ask != asked {
            *asks += 1;
        }
        tail
    }

    /// Dec 9 live test (set 8, game 2): the rematch select on the kept link, the loser's door on its game-1 fighter.
    /// Its "LOCK IN?" came up once and ~90 A presses did nothing for 96 s: the site's procedure front for the ladder
    /// set was not PF_OFF, and `inputs` took the bracket procedure's branch (silent returns) while the layer and the
    /// confirm ran the ladder flow. Game 1 -> game 2, both players, every front the site can show: each locks in
    /// (the loser with a random legal stage), and the question is put once.
    #[test]
    fn ladder_rematch_game_two_locks_in_both_sides() {
        let lad = Ladder { random_stage: true, ..set_lad() };
        // (PF_PENDING lasts while the peer's hello is not in or the site counts the last game: it resolves to the
        // fallback at frame 100 here, and nothing is asked or locked in before; agy rv54)
        let at = |front: u8, f: u32| if front == sp::PF_PENDING && f >= 100 { sp::PF_FALLBACK } else { front };
        for front in [sp::PF_OFF, sp::PF_PENDING, sp::PF_FALLBACK, sp::PF_GUIDED] {
            // game 1: a fresh select (no door start), slot 0 picks (the loser's role), slot 1 waits
            for (idx, stage) in [(0u8, true), (1u8, false)] {
                let mut o = Online { mode: so::MODE_DIRECT, conn: CONN_SUCCESS, local_index: idx, ..Default::default() };
                let mut c = CssConfirm::opened(false);
                let mut asks = 0;
                let mut locked = None;
                for f in 0..240 {
                    let p = Proc { front: at(front, f), ..Default::default() };
                    let t = set_frame(&mut c, &mut o, &lad, &p, if f % 10 == 5 { A } else { 0 }, true, 20, &mut asks);
                    if let Tail::Locked(s) = t {
                        assert!(at(front, f) != sp::PF_PENDING, "game 1 front {front}: locked in while pending");
                        locked = Some(s);
                        break;
                    }
                }
                let s = locked.unwrap_or_else(|| panic!("game 1 front {front} slot {idx}: no lock-in"));
                assert_eq!(s.is_some(), stage, "game 1 front {front} slot {idx}");
            }
            // game 2: start_rematch's cells (begin, winner, game, set_pick), css_prep's door start
            for (winner, stage) in [(WINNER_LOST, true), (WINNER_WON, false)] {
                let mut o = Online { mode: so::MODE_DIRECT, conn: CONN_OPPONENT_CONNECTING, winner, game: 1, set_pick: Some((20, 0)), ..Default::default() };
                let mut c = CssConfirm::opened(true);
                let mut asks = 0;
                let mut locked = None;
                for f in 0..600 {
                    let p = Proc { front: at(front, f), game_no: 2, ..Default::default() };
                    if f == 20 {
                        o.conn = CONN_SUCCESS; // the kept link taken over
                    }
                    if f == 25 && winner == WINNER_LOST {
                        // the winner locked in first (the owner's side): its lock-in arrives before the loser answers
                        o.remote_ready = true;
                        o.theirs_char = Some(20);
                    }
                    // A before the link is up (f = 10: the door start's A, no question), then every 60 frames
                    let a = f == 10 || f % 60 == 30;
                    let t = set_frame(&mut c, &mut o, &lad, &p, if a { A } else { 0 }, true, 20, &mut asks);
                    if let Tail::Locked(_) = t {
                        assert!(at(front, f) != sp::PF_PENDING, "game 2 front {front}: locked in while pending");
                    }
                    if let Tail::Locked(s) = t {
                        locked = Some(s);
                        break;
                    }
                }
                let s = locked.unwrap_or_else(|| panic!("game 2 front {front} winner {winner}: A never locked in (asked {asks} times)"));
                assert_eq!(s.is_some(), stage, "the loser locks in with a random legal stage; the winner with none");
                assert_eq!(o.lock, Some((20, 0)));
                assert_eq!(asks, 1, "one question, answered by the next A");
            }
        }
        // an untouched game-2 door under the wait (agy rv55): A masked, the door start kept until the wait ends
        for hold in [false, true] {
            let mut o = Online { mode: so::MODE_DIRECT, conn: CONN_SUCCESS, winner: WINNER_WON, game: 1, hold_lock: hold, ..Default::default() };
            let mut c = CssConfirm::opened(true);
            let mut asks = 0;
            for f in 0..100 {
                let p = Proc { front: if hold { sp::PF_OFF } else { sp::PF_PENDING }, game_no: 2, ..Default::default() };
                assert!(css_masked(&c), "waiting, frame {f}: A is not the cursor's");
                let t = set_frame(&mut c, &mut o, &lad, &p, if f % 3 == 0 { A } else { 0 }, true, 20, &mut asks);
                assert_eq!(t, Tail::None);
            }
            assert_eq!((asks, o.lock), (0, None), "hold {hold}: nothing asked or locked while waiting");
            o.hold_lock = false;
            let p = Proc { front: sp::PF_OFF, game_no: 2, ..Default::default() };
            let mut locked = false;
            for f in 0..40 {
                locked |= matches!(set_frame(&mut c, &mut o, &lad, &p, if f % 10 == 5 { A } else { 0 }, true, 20, &mut asks), Tail::Locked(_));
            }
            assert!(locked && asks == 1, "hold {hold}: the wait over, one question then the lock-in");
        }
        // the lock-in held (the last game may have decided the set): nothing is asked, A locks nothing; let go, it asks
        let p = Proc { front: sp::PF_OFF, game_no: 3, ..Default::default() };
        let mut o = Online { mode: so::MODE_DIRECT, conn: CONN_SUCCESS, winner: WINNER_WON, hold_lock: true, ..Default::default() };
        let mut c = CssConfirm::opened(false);
        let mut asks = 0;
        for f in 0..120 {
            let t = set_frame(&mut c, &mut o, &lad, &p, if f % 10 == 5 { A } else { 0 }, true, 20, &mut asks);
            assert_eq!(t, Tail::None, "held: nothing locks in");
        }
        assert_eq!((asks, o.lock), (0, None));
        o.hold_lock = false;
        let mut locked = false;
        for f in 0..60 {
            locked |= matches!(set_frame(&mut c, &mut o, &lad, &p, if f % 10 == 5 { A } else { 0 }, true, 20, &mut asks), Tail::Locked(_));
        }
        assert!(locked && asks == 1, "let go: one question, then the lock-in");
        // a bracket set (no random stage) keeps its procedure's own branches
        assert_eq!(select_path(true, &set_lad(), &Proc { front: sp::PF_FALLBACK, ..Default::default() }), SelectPath::Procedure);
        assert_eq!(select_path(true, &set_lad(), &Proc { front: sp::PF_PENDING, ..Default::default() }), SelectPath::Procedure);
        assert_eq!(select_path(true, &set_lad(), &Proc::default()), SelectPath::Ladder);
        assert_eq!(select_path(false, &lad, &Proc::default()), SelectPath::Plain);
    }

    #[test]
    fn hold_z_still_leaves() {
        super::door_tests::a_dropped_lock_in_clears_with_z_then_hold_z_leaves();
    }

    /// The cell lives in the host's slot, as `OPT` does.
    #[test]
    fn css_confirm_cell_is_the_host_slot() {
        assert_eq!(CSS_CONFIRM.slot(), &melee_hoststate::SELECT_CSS_CONFIRM as *const _);
    }
}
