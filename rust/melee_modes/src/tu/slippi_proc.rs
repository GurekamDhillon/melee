//! A bracket set's procedure on the online select and its stage select (scratch/bracket-strikes-plan.md G3-G8; the
//! site's docs/set-procedure.md). melee/src/ladder_ranked.rs writes [`PROC`] every menu tick from the ladder thread's
//! view; the select (`slippi_css::inputs`) and the stage select (`mnstagesel.rs`) read it, and leave the player's
//! requests in `req` for the host (a declaration, a stage, a Keep). Nothing here decides a stage, a coin or a timeout:
//! the site does. Nothing here runs in a fight. Off the image, no heap (`slippi_css::HostCell`).
//!
//! The words on screen are the plan's labels and its drafted lines (owner, Dec 7: "wording as drafted").

use super::slippi_css::{HostCell, Text, ONLINE_STAGES};
use melee_types::*;

/// [`Proc::front`]: no procedure (a ladder set, a set without one): today's flow.
pub const PF_OFF: u8 = 0;
/// Both on our build and the site hands the step to the game.
pub const PF_GUIDED: u8 = 1;
/// The set page runs the procedure (a stock Slippi peer, a step this build cannot draw).
pub const PF_FALLBACK: u8 = 2;
/// A procedure set, the Direct peer's hello not known yet (the link is coming up): nothing locks in meanwhile.
pub const PF_PENDING: u8 = 3;

/// [`Proc::phase`] (the site's `phase`).
pub const PH_PROCEDURE: u8 = 0;
pub const PH_READY: u8 = 1;
pub const PH_PLAYING: u8 = 2;
pub const PH_REJOIN: u8 = 3;
pub const PH_REVIEW: u8 = 4;
pub const PH_DONE: u8 = 5;

/// [`Proc::step`].
pub const PS_NONE: u8 = 0;
pub const PS_CHAR: u8 = 1;
pub const PS_STRIKE: u8 = 2;
pub const PS_BAN: u8 = 3;
pub const PS_PICK: u8 = 4;
/// The site's own draw (coin, random stage).
pub const PS_SITE: u8 = 5;
/// A step this build cannot draw: the set page's.
pub const PS_OTHER: u8 = 6;

/// [`StageTile::look`].
pub const TL_NONE: u8 = 0;
pub const TL_OPEN: u8 = 1;
pub const TL_OUT: u8 = 2;
pub const TL_STRUCK: u8 = 3;
pub const TL_BANNED: u8 = 4;
pub const TL_WON: u8 = 5;
pub const TL_CHOSEN: u8 = 6;

/// [`Proc::note`]: a line shown for a moment (`note_frames`).
pub const N_NONE: u8 = 0;
/// The site played a timed-out turn: strike / ban / pick (`note_mine`: this player's).
pub const N_AUTO_STRIKE: u8 = 1;
pub const N_AUTO_BAN: u8 = 2;
pub const N_AUTO_PICK: u8 = 3;
pub const N_ORG_CHANGE: u8 = 4;
pub const N_ORG_PAUSE: u8 = 5;

/// [`Proc::my_color`]: the declaration was not made here (the set page, an earlier select): the door's colour.
pub const NO_COLOR: u8 = 0xFF;

/// The revision the select last locked in on (`ready`), recorded the moment it locks in (0: none); the host takes it.
static LOCK_REV: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn note_lock(rev: u32) {
    LOCK_REV.store(rev, core::sync::atomic::Ordering::Relaxed);
}

/// The revision a lock-in was made on since the last call (the host's staleness record, ladder_ranked.rs).
pub fn take_lock_rev() -> Option<u32> {
    Some(LOCK_REV.swap(0, core::sync::atomic::Ordering::Relaxed)).filter(|&r| r != 0)
}

/// A note stays this long (2 s).
pub const NOTE_FRAMES: u16 = 120;
/// The last stage flashes this long before the stage select leaves (1 s).
pub const FLASH_FRAMES: u16 = 60;

/// One online stage's tile: its id (external, as Slippi records it) and look; `by_me` for a strike / ban / won here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StageTile {
    pub id: u16,
    pub look: u8,
    pub by_me: bool,
    /// An organiser set it.
    pub by_org: bool,
}

/// The player's request, taken by the host (ladder_ranked.rs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProcReq {
    #[default]
    None,
    /// Start on the select at this player's character step: declare the door's fighter (its colour stays here).
    Declare { ck: u8, color: u8 },
    /// A on an open tile at this player's strike / ban / pick.
    Stage { id: u16 },
    /// A on the B8 question: play the chooser's stage anyway (Keep for this game), then lock in.
    Keep,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Proc {
    pub front: u8,
    pub phase: u8,
    pub game_no: u8,
    pub best_of: u8,
    /// `[me, opponent]`
    pub score: [u8; 2],
    pub step: u8,
    /// The current step is this player's (a blind declaration both make: until this player made it).
    pub mine: bool,
    pub left: u8,
    /// Seconds left on the step's clock (-1: none, or paused).
    pub secs: i16,
    /// The online stages, in `ONLINE_STAGES` order.
    pub stages: [StageTile; 6],
    pub chosen: Option<u16>,
    /// This player's declared fighter (external id), and the colour it was declared with (kept here;
    /// [`NO_COLOR`]: not declared from this select, the door's colour is used).
    pub my_char: Option<u8>,
    pub my_color: u8,
    /// Game 1's character step timed out for this player (the fighter played is accepted as it is).
    pub my_timed_out: bool,
    /// The opponent's declared fighter, once it is open.
    pub opp_char: Option<u8>,
    /// Game 1's coin: this player strikes first.
    pub coin_mine: Option<bool>,
    pub note: u8,
    pub note_mine: bool,
    pub note_frames: u16,
    /// The wait for a player (`rejoin_wait`): seconds left, and whether it is this player.
    pub rejoin_secs: i16,
    pub rejoin_me: bool,
    pub paused_org: bool,
    /// The opponent's display name.
    pub name: Text<32>,
    /// The set page, without its scheme (`melee.rs/ladder/sets/812`).
    pub link: Text<48>,
    pub req: ProcReq,
    /// A request is on its way and the site has not answered it yet (the revision it was made on).
    pub pending: bool,
    /// B8 (fallback, this side not the chooser): the chooser locked in on `theirs`, not the set's stage; A plays it
    /// anyway (Keep), hold Z leaves the link.
    pub b8: Option<u16>,
    /// The site's revision this was made from.
    pub rev: u32,
    /// The site's set id (`ProcState.set_id`): the set log starts over when it changes.
    pub set: i64,
    /// Turns the site played for a player who let the clock run out, `[me, opponent]` (`ProcState.missed`).
    pub missed: [u8; 2],
}

pub static PROC: HostCell<Proc> = HostCell::new(&melee_hoststate::SELECT_PROC, Proc::default);

pub fn proc() -> Proc {
    PROC.with(|p| *p)
}

/// The guided procedure is on (both on our build, the site hands the step to the game).
pub fn guided() -> bool {
    PROC.with(|p| p.front == PF_GUIDED)
}

/// The stage select is the procedure's strike screen (guided, a stage step on).
pub fn sss_active() -> bool {
    super::slippi_css::on_sss() && STRIKES.load(core::sync::atomic::Ordering::Relaxed)
}

/// The game whose board exit the set sequence holds (Task 12; 0: none): the set-flow layer (`melee::setflow`) writes
/// it each tick it runs the sequence, game 2 and later until the sequence says `Board`. Keyed on the game, so a hold
/// left over from another game holds nothing; no layer, no hold (the exit as before).
pub static BOARD_HOLD: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

/// The set sequence holds game `game_no`'s board exit ([`BOARD_HOLD`]).
pub fn board_held(game_no: u8) -> bool {
    game_no != 0 && BOARD_HOLD.load(core::sync::atomic::Ordering::Relaxed) == game_no
}

/// The stage select opened as the procedure's strike screen (latched at its entry: a front that changes meanwhile
/// makes it leave, never pick).
static STRIKES: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Frames since the last stage step ended on the strike screen (the chosen stage's moment).
static FLASH: core::sync::atomic::AtomicU16 = core::sync::atomic::AtomicU16::new(0);

/// The online stage select opens (`slippi_css::sss_prep`): it is the strike screen when the guided procedure is on.
pub fn enter_sss() -> bool {
    let on = guided();
    STRIKES.store(on, core::sync::atomic::Ordering::Relaxed);
    board_clear();
    FLASH.store(0, core::sync::atomic::Ordering::Relaxed);
    on
}

/// The online stage select closes (`slippi_css::sss_decide`): whether it was the strike screen.
pub fn leave_sss() -> bool {
    board_clear();
    STRIKES.swap(false, core::sync::atomic::Ordering::Relaxed)
}

/// The online select's fighter is declared for this game (guided): no unselect, no colour change.
pub fn declared() -> bool {
    PROC.with(|p| p.front == PF_GUIDED && (p.my_char.is_some() || (p.pending && matches!(p.req, ProcReq::Declare { .. }))))
}

/// The strike board's confirmed move (`ConfirmAct::Send`, [`board_frame`]): the stage (None: nothing). Only a confirm
/// calls this, so an A on a stage never sends by itself; the press is the procedure's, never the stage select's own
/// pick.
pub fn sss_a(hover: Option<u16>) {
    sss_a_with(hover, &mut |sfx| unsafe { super::mnmain::ext::lbAudioAx_80024030(sfx) });
}

fn sss_a_with(hover: Option<u16>, sound: &mut dyn FnMut(i32)) {
    let p = proc();
    let (req, sfx) = sss_input(&p, hover);
    if let Some(r) = req {
        PROC.with(|x| {
            x.req = r;
            x.pending = true;
        });
        super::setflow_opt::OPT.with(|o| super::setflow_opt::opt_note(o, r, &p));
        eprintln!("online sss: procedure: {r:?}");
    } else {
        eprintln!("online sss: procedure: A on {hover:?} refused (step {} mine {} pending {})", p.step, p.mine, p.pending);
    }
    sound(sfx);
}

// ---- the strike board's input (set-flow screens plan, Task 9) -------------------------------------------------------

/// The strike board's "LOCK IN?" question (`confirm_step` with `auto_ask = false`): the stage asked, and the double
/// tap. Off the image ([`HostCell`]).
pub static BOARD_CONFIRM: HostCell<super::setflow_confirm::Confirm<u16>> =
    HostCell::new(&melee_hoststate::SELECT_BOARD, super::setflow_confirm::Confirm::default);
/// The tile my cursor is on: an index into the board's laid-out tiles (the in-pool stages, `ONLINE_STAGES` order).
pub static BOARD_HOVER: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

/// The board's cursor (pure): `hover` moved by this frame's d-pad left / right (`trigger`) or a stick flick
/// (`stick_x`, passed only on the frame the stick crosses [`FLICK`]); it wraps. On my step it skips the tiles that are
/// not open and stays put if none is; off my step nothing is skipped (I can look; A is refused there by `sss_input`).
pub fn board_nav(hover: usize, open: &[bool], my_step: bool, trigger: u32, stick_x: i8) -> usize {
    let n = open.len();
    if n == 0 {
        return 0;
    }
    let hover = hover.min(n - 1);
    let dir: isize = if trigger & HSD_PAD_DPADRIGHT as u32 != 0 || stick_x > FLICK {
        1
    } else if trigger & HSD_PAD_DPADLEFT as u32 != 0 || stick_x < -FLICK {
        -1
    } else {
        return hover;
    };
    let at = |k: usize| (hover as isize + dir * k as isize).rem_euclid(n as isize) as usize;
    if !my_step {
        return at(1);
    }
    (1..=n).map(at).find(|&i| open[i]).unwrap_or(hover)
}

/// A stick flick: past this on the x axis (the retail cursor's dead zone is 0x1E; a flick is a firm push).
pub const FLICK: i8 = 0x40;

/// The stick's side on the last board frame (-1, 0, 1): a flick moves once per push.
static BOARD_STICK: core::sync::atomic::AtomicI8 = core::sync::atomic::AtomicI8::new(0);

/// One strike-screen frame of the board's input (mnstagesel's `mnStageSel_Scene_OnFrame`, every frame while
/// `sss_active`, before the stage select reads its pads). Returns whether this frame's B is the question's (masked from
/// the stage select's own B).
pub fn board_frame(trigger: u32, stick_x: i8) -> bool {
    // unit tests drive this through mnstagesel's pad reader with no sound system up
    #[cfg(test)]
    return board_frame_with(trigger, stick_x, &mut |_| {});
    #[cfg(not(test))]
    board_frame_with(trigger, stick_x, &mut |sfx| unsafe { super::mnmain::ext::lbAudioAx_80024030(sfx) })
}

/// The board's laid-out tiles (as `setflow_view::board` lays them out: the in-pool stages in `ONLINE_STAGES` order):
/// their ids and whether each is open, on the site's `Proc` (decisions never read the projection).
pub fn board_tiles(p: &Proc) -> ([u16; 6], [bool; 6], usize) {
    let (mut ids, mut open, mut n) = ([0u16; 6], [false; 6], 0);
    for t in p.stages.iter().filter(|t| t.look != TL_OUT && t.look != TL_NONE) {
        ids[n] = t.id;
        open[n] = t.look == TL_OPEN;
        n += 1;
    }
    (ids, open, n)
}

fn board_frame_with(trigger: u32, stick_x: i8, sound: &mut dyn FnMut(i32)) -> bool {
    use super::setflow_confirm::{confirm_step, ConfirmAct};
    use core::sync::atomic::Ordering::Relaxed;
    let p = proc();
    let (ids, open, n) = board_tiles(&p);
    let my_step = p.front == PF_GUIDED && p.phase == PH_PROCEDURE && p.mine && matches!(p.step, PS_STRIKE | PS_BAN | PS_PICK);
    // a flick moves on the frame the stick crosses FLICK, once per push
    let side = if stick_x > FLICK { 1 } else if stick_x < -FLICK { -1 } else { 0 };
    let flick = if side != 0 && side != BOARD_STICK.swap(side, Relaxed) { stick_x } else { 0 };
    if side == 0 {
        BOARD_STICK.store(0, Relaxed);
    }
    let old = BOARD_HOVER.load(Relaxed) as usize;
    let mut hover = board_nav(old, &open[..n], my_step, trigger, flick);
    // my step begins with the cursor on a closed tile: onto the next open one (a struck tile is never hovered there)
    if my_step && hover < n && !open[hover] {
        hover = board_nav(hover, &open[..n], true, HSD_PAD_DPADRIGHT as u32, 0);
    }
    if hover != old {
        BOARD_HOVER.store(hover as u8, Relaxed);
        // Melee's move sound for a move the player made (not for the cursor stepping off a closed tile)
        if trigger & (HSD_PAD_DPADLEFT | HSD_PAD_DPADRIGHT) as u32 != 0 || flick != 0 {
            sound(2);
        }
    }
    let pending = p.pending || super::setflow_opt::OPT.with(|o| o.mv.is_some());
    let offer = (my_step && !pending && hover < n && open[hover]).then(|| ids[hover]);
    let (a, b) = (trigger & HSD_PAD_A as u32 != 0, trigger & HSD_PAD_B as u32 != 0);
    let (asked, act) = BOARD_CONFIRM.with(|c| (c.ask.is_some(), confirm_step(c, offer, false, a, b)));
    match act {
        ConfirmAct::Ask(id) => {
            sound(2);
            eprintln!("online sss: procedure: lock in {id}? (A confirm, B back)");
        }
        ConfirmAct::Send(id) => sss_a_with(Some(id), sound),
        ConfirmAct::Cancel => {
            // B's back sound; a move or the step ending closes it quietly (the move has its own sound)
            if b {
                sound(0);
            }
        }
        ConfirmAct::None => {
            // an A with nothing to offer: refused as the stage select refuses
            if a && offer.is_none() && !asked {
                sss_a_with(None, sound);
            }
        }
    }
    asked && b
}

/// The board's question and stick state start over (the strike screen opens or closes).
pub(crate) fn board_stick_reset() {
    BOARD_STICK.store(0, core::sync::atomic::Ordering::Relaxed);
}

fn board_clear() {
    BOARD_CONFIRM.with(|c| *c = Default::default());
    board_stick_reset();
}

/// Once per strike-screen frame: whether it leaves now (back to the select, no pick).
pub fn sss_tick() -> bool {
    use core::sync::atomic::Ordering::Relaxed;
    let p = proc();
    let stage_step = p.front == PF_GUIDED && p.phase == PH_PROCEDURE && matches!(p.step, PS_STRIKE | PS_BAN | PS_PICK);
    let f = if stage_step { 0 } else { FLASH.load(Relaxed).saturating_add(1) };
    FLASH.store(f, Relaxed);
    let leave = sss_leave(&p, f);
    if leave {
        eprintln!("online sss: procedure: the stage steps are over (phase {} step {} chosen {:?}): back to the select", p.phase, p.step, p.chosen);
    }
    leave
}

pub fn stage_name(id: u16) -> &'static str {
    match id {
        2 => "Fountain of Dreams",
        3 => "Pokemon Stadium",
        8 => "Yoshi's Story",
        28 => "Dream Land",
        31 => "Battlefield",
        32 => "Final Destination",
        _ => "?",
    }
}

/// A fighter's name by its external id (the CSS's `ck`, Slippi's character id).
pub fn fighter_name(ck: u8) -> &'static str {
    const N: [&str; 26] = [
        "Captain Falcon",
        "Donkey Kong",
        "Fox",
        "Mr. Game & Watch",
        "Kirby",
        "Bowser",
        "Link",
        "Luigi",
        "Mario",
        "Marth",
        "Mewtwo",
        "Ness",
        "Peach",
        "Pikachu",
        "Ice Climbers",
        "Jigglypuff",
        "Samus",
        "Yoshi",
        "Zelda",
        "Sheik",
        "Falco",
        "Young Link",
        "Dr. Mario",
        "Roy",
        "Pichu",
        "Ganondorf",
    ];
    N.get(ck as usize).copied().unwrap_or("?")
}

fn mmss(s: i16) -> String {
    let s = s.max(0);
    format!("{}:{:02}", s / 60, s % 60)
}

/// The tile of an online stage (pure, tested): its slot in `ONLINE_STAGES` order.
pub fn tile_of(p: &Proc, stage: u16) -> Option<StageTile> {
    let i = ONLINE_STAGES.iter().position(|&s| s == stage)?;
    Some(p.stages[i])
}

// ---- the select (G4, G7, G8) ---------------------------------------------------------------------------------------

/// What the guided select does with a frame (pure, tested).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CssAct {
    /// Nothing (the vanilla Start is held back all the same).
    None,
    /// A request for the host, with Melee's menu sound.
    Req(ProcReq, i32),
    /// A refused press: Melee's error sound.
    Sfx(i32),
    /// A stage step is on: both go to the stage select.
    ToSss,
    /// `ready`: lock in by itself with the declared fighter, and the site's stage when this side is Slippi's chooser.
    Lock { ck: u8, color: u8, stage: Option<u16> },
}

/// The guided select's step (pure, tested; plan G4/G5): `trigger` this frame's buttons, `ready`/`ck`/`color` the
/// door's fighter, `chooser` this side sends the match's stage (Direct's loser rule), `locked` the lock-in went out,
/// `confirmed` the CSS confirm's `Send` this frame (`slippi_css::CSS_CONFIRM`: the fighter and the door's colour). Only
/// a `Send` declares: START no longer does (set-flow screens Task 10).
/// `held`: the set sequence holds the board's exit (Task 12, [`board_held`]): a later game's select sits under the
/// Counting / Score card and goes to the stage select only once the sequence says `Board`. The door already holds
/// `set_pick`'s fighter (`css_prep`), which is what the vanilla exit asks; nothing is picked in sight.
pub fn guided_css(p: &Proc, trigger: u32, ready: bool, ck: i8, color: u8, chooser: bool, locked: bool, confirmed: Option<(u8, u8)>, held: bool) -> CssAct {
    const START: u32 = HSD_PAD_START as u32;
    let start = trigger & START != 0;
    let fighter = (ready && ck >= 0).then_some(ck as u8);
    if locked {
        return CssAct::None;
    }
    match p.phase {
        PH_READY => {
            // the declared fighter (game 1's blind one, a later game's), else (a timed-out declaration) the door's
            let ck = match (p.my_char, fighter) {
                (Some(d), _) => d,
                (None, Some(f)) => f,
                (None, None) => return CssAct::None,
            };
            let color = if p.my_char.is_some() && p.my_color != NO_COLOR { p.my_color } else { color };
            let stage = if chooser { p.chosen } else { None };
            if chooser && stage.is_none() {
                return CssAct::None;
            }
            CssAct::Lock { ck, color, stage }
        }
        PH_PROCEDURE => match p.step {
            // under the card: no exit and no refusal sound until the sequence says Board
            PS_STRIKE | PS_BAN | PS_PICK if held => CssAct::None,
            PS_STRIKE | PS_BAN | PS_PICK if fighter.is_some() => CssAct::ToSss,
            PS_CHAR if p.mine && !p.pending => match confirmed {
                Some((f, color)) => CssAct::Req(ProcReq::Declare { ck: f, color }, 1),
                None => CssAct::None,
            },
            _ if start => CssAct::Sfx(3),
            _ => CssAct::None,
        },
        _ if start => CssAct::Sfx(3),
        _ => CssAct::None,
    }
}

/// The fallback select (pure, tested; plan G7): `Some(stage)` the stage this side locks in with when it is Slippi's
/// chooser and the site has one (no stage select then); `None`: today's flow.
pub fn fallback_stage(chooser: bool, chosen: Option<u16>) -> Option<u16> {
    if chooser {
        chosen
    } else {
        None
    }
}

/// B8 (pure, tested): the chooser's lock-in came with `theirs`, not the set's stage.
pub fn b8_needed(theirs: Option<u16>, chosen: Option<u16>) -> bool {
    matches!((theirs, chosen), (Some(t), Some(c)) if t != c)
}

/// The fallback select may lock in (pure, tested): the set page settled the game's procedure (`ready`), or there is no
/// procedure to wait for.
pub fn fallback_may_lock(p: &Proc) -> bool {
    p.front != PF_FALLBACK || p.phase == PH_READY || p.phase == PH_PLAYING
}

/// The note's line (pure, tested; the plan's drafted lines).
pub fn note_line(p: &Proc) -> Option<String> {
    if p.note_frames == 0 {
        return None;
    }
    Some(match p.note {
        N_AUTO_STRIKE => "Time's up: random strike".into(),
        N_AUTO_BAN => "Time's up: random ban".into(),
        N_AUTO_PICK => "Time's up: random pick".into(),
        N_ORG_CHANGE => "Changed by organiser".into(),
        N_ORG_PAUSE => "Paused by organiser".into(),
        _ => return None,
    })
}

/// The select's procedure lines (pure, tested): `(status 1, status 2, status 3, prompt)`; empty strings leave the
/// panel's own. `name` the opponent's.
pub fn css_lines(p: &Proc, local_ready: bool) -> [String; 4] {
    let mut l: [String; 4] = Default::default();
    let name = p.name.as_str();
    match p.front {
        PF_FALLBACK => {
            if let Some(t) = p.b8 {
                if let Some(c) = p.chosen {
                    l[0] = format!("{name} picked {}.", stage_name(t));
                    l[1] = format!("Set stage: {}", stage_name(c));
                    l[3] = "A Play it anyway".into();
                }
                return l;
            }
            if p.phase == PH_PROCEDURE || p.phase == PH_REJOIN {
                l[2] = p.link.as_str().into();
                l[3] = "Continue on melee.rs".into();
            }
            return l;
        }
        PF_GUIDED => {}
        _ => return l,
    }
    if p.phase == PH_REJOIN {
        if !p.rejoin_me {
            l[1] = format!("Waiting for {name} {}", mmss(p.rejoin_secs));
        }
        return l;
    }
    if p.paused_org {
        l[2] = "Paused by organiser".into();
        return l;
    }
    if p.step == PS_OTHER {
        l[2] = p.link.as_str().into();
        l[3] = "Continue on melee.rs".into();
        return l;
    }
    if p.phase == PH_PROCEDURE && p.step == PS_CHAR {
        if p.mine {
            if !p.pending {
                l[1] = format!("Press START to lock in {}", mmss(p.secs));
            }
        } else {
            l[1] = format!("Waiting for {name} {}", mmss(p.secs));
        }
    }
    if !local_ready {
        // a later game: the winner's declaration is open to the loser before the loser's own
        if let Some(c) = p.opp_char {
            l[2] = format!("{name}: {}", fighter_name(c));
        }
    }
    if let Some(n) = note_line(p) {
        l[2] = n;
    }
    l
}

// ---- the stage select (G6) ----------------------------------------------------------------------------------------

/// What the strike screen does with an A press (pure, tested): `(request, sound)`. `hover` the hovered stage (None:
/// Random, or nothing).
pub fn sss_input(p: &Proc, hover: Option<u16>) -> (Option<ProcReq>, i32) {
    let my_step = p.phase == PH_PROCEDURE && p.mine && !p.pending && matches!(p.step, PS_STRIKE | PS_BAN | PS_PICK);
    match hover.and_then(|h| tile_of(p, h).map(|t| (h, t))) {
        Some((h, t)) if my_step && t.look == TL_OPEN => (Some(ProcReq::Stage { id: h }), 1),
        _ => (None, 3),
    }
}

/// The strike screen leaves for the select (pure, tested): the step is no longer a stage step (the last stage was
/// chosen, the next step is a declaration, the set waits, the set page took over). `flash` frames since it ended.
pub fn sss_leave(p: &Proc, flash: u16) -> bool {
    let stage_step = p.front == PF_GUIDED && p.phase == PH_PROCEDURE && matches!(p.step, PS_STRIKE | PS_BAN | PS_PICK);
    !stage_step && (p.chosen.is_none() || flash >= FLASH_FRAMES)
}

/// The strike screen's strip (pure, tested): the header with the score, the turn line with the timer, the coin or a
/// note, then one line per stage that is not open (struck / banned / won here / chosen, and by whom).
pub fn sss_lines(p: &Proc) -> std::vec::Vec<String> {
    let name = p.name.as_str();
    let mut v = std::vec::Vec::new();
    let head = if p.game_no <= 1 { "Game 1 \u{B7} Stage strikes".to_string() } else { format!("Game {} \u{B7} Counterpick", p.game_no) };
    v.push(format!("{head}   {}-{}", p.score[0], p.score[1]));
    let turn = match (p.step, p.mine) {
        _ if p.phase == PH_REJOIN => {
            if p.rejoin_me {
                String::new()
            } else {
                format!("Waiting for {name} {}", mmss(p.rejoin_secs))
            }
        }
        _ if p.paused_org => "Paused by organiser".into(),
        (PS_STRIKE, true) => format!("{} {}", if p.left >= 2 { "Strike 2 stages" } else { "Strike 1 stage" }, mmss(p.secs)),
        (PS_STRIKE, false) => format!("{name} is striking {}", mmss(p.secs)),
        (PS_BAN, true) => format!("Ban 1 stage {}", mmss(p.secs)),
        (PS_BAN, false) => format!("{name} is banning {}", mmss(p.secs)),
        (PS_PICK, true) => format!("Pick a stage {}", mmss(p.secs)),
        (PS_PICK, false) => format!("{name} is picking {}", mmss(p.secs)),
        _ => p.chosen.map_or(String::new(), |c| stage_name(c).to_string()),
    };
    v.push(turn);
    let third = note_line(p).or_else(|| {
        (p.game_no <= 1 && p.step == PS_STRIKE).then(|| match p.coin_mine {
            Some(true) => "Coin toss: you strike first".to_string(),
            Some(false) => format!("{name} strikes first"),
            None => String::new(),
        })
    });
    v.push(third.unwrap_or_default());
    for t in p.stages.iter().filter(|t| t.id != 0) {
        let who = if t.by_org { "organiser" } else if t.by_me { "You" } else { name };
        let line = match t.look {
            TL_STRUCK | TL_BANNED => format!("{}  {who}", stage_name(t.id)),
            TL_WON => format!("{}  Won here", stage_name(t.id)),
            TL_CHOSEN => stage_name(t.id).to_string(),
            _ => continue,
        };
        v.push(line);
    }
    v
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    const START: u32 = HSD_PAD_START as u32;

    fn tiles(looks: [(u8, bool); 6]) -> [StageTile; 6] {
        let mut t = [StageTile::default(); 6];
        for (i, (look, me)) in looks.iter().enumerate() {
            t[i] = StageTile { id: ONLINE_STAGES[i], look: *look, by_me: *me, by_org: false };
        }
        t
    }

    fn base() -> Proc {
        Proc { front: PF_GUIDED, phase: PH_PROCEDURE, game_no: 1, best_of: 3, step: PS_CHAR, mine: true, left: 1, secs: 42, name: "Zest".into(), ..Default::default() }
    }

    /// G4: the confirm's `Send` declares on my character step (START no longer does), a refused press elsewhere,
    /// `ready` locks in by itself.
    #[test]
    fn declare_step() {
        let p = base();
        let c = Some((2u8, 1u8));
        assert_eq!(guided_css(&p, 0, true, 2, 1, true, false, c, false), CssAct::Req(ProcReq::Declare { ck: 2, color: 1 }, 1));
        assert_eq!(guided_css(&p, 0, true, 2, 1, true, false, None, false), CssAct::None, "no confirm, nothing");
        assert_eq!(guided_css(&p, START, true, 2, 1, true, false, None, false), CssAct::None, "START declares nothing");
        assert_eq!(guided_css(&p, 0, false, -1, 0, true, false, None, false), CssAct::None, "no fighter: the vanilla select's");
        let sent = Proc { pending: true, ..p };
        assert_eq!(guided_css(&sent, START, true, 2, 1, true, false, None, false), CssAct::Sfx(3), "one declaration on its way");
        assert_eq!(guided_css(&sent, 0, true, 2, 1, true, false, c, false), CssAct::None, "never a second declaration");
        let theirs = Proc { mine: false, ..p };
        assert_eq!(guided_css(&theirs, START, true, 2, 1, true, false, None, false), CssAct::Sfx(3), "not my turn");
        // a stage step: both to the stage select
        let strike = Proc { step: PS_STRIKE, mine: false, ..p };
        assert_eq!(guided_css(&strike, 0, true, 2, 1, false, false, None, false), CssAct::ToSss);
        // ready: the declared fighter and its colour, the site's stage for the chooser only
        let ready = Proc { phase: PH_READY, step: PS_NONE, my_char: Some(20), my_color: 3, chosen: Some(31), ..p };
        assert_eq!(guided_css(&ready, 0, true, 2, 1, true, false, None, false), CssAct::Lock { ck: 20, color: 3, stage: Some(31) });
        assert_eq!(guided_css(&ready, 0, true, 2, 1, false, false, None, false), CssAct::Lock { ck: 20, color: 3, stage: None }, "the non-chooser sends no stage");
        assert_eq!(guided_css(&ready, 0, true, 2, 1, true, true, None, false), CssAct::None, "locked already");
        // a timed-out game-1 declaration: the door's fighter, once one is chosen
        let to = Proc { my_char: None, my_timed_out: true, ..ready };
        assert_eq!(guided_css(&to, 0, true, 9, 2, true, false, None, false), CssAct::Lock { ck: 9, color: 2, stage: Some(31) });
        assert_eq!(guided_css(&to, 0, false, -1, 0, true, false, None, false), CssAct::None);
    }

    /// Task 12: game 2's select goes to the board under the Counting / Score card with no visible pick (the door holds
    /// `set_pick`'s fighter); the exit waits while the set sequence holds it (until it says `Board`).
    #[test]
    fn board_exit_waits_for_the_sequence() {
        let ban = Proc { game_no: 2, step: PS_BAN, mine: false, ..base() };
        assert_eq!(guided_css(&ban, 0, true, 2, 1, false, false, None, true), CssAct::None, "the score is still showing");
        assert_eq!(guided_css(&ban, START, true, 2, 1, false, false, None, true), CssAct::None, "no refusal sound under the card");
        assert_eq!(guided_css(&ban, 0, true, 2, 1, false, false, None, false), CssAct::ToSss, "the sequence says Board");
        assert_eq!(guided_css(&Proc { step: PS_PICK, ..ban }, 0, true, 2, 1, false, false, None, false), CssAct::ToSss);
        // the hold is keyed on the game: a hold for another game holds nothing
        BOARD_HOLD.store(7, core::sync::atomic::Ordering::Relaxed);
        assert!(board_held(7) && !board_held(8) && !board_held(0));
        BOARD_HOLD.store(0, core::sync::atomic::Ordering::Relaxed);
        assert!(!board_held(7));
    }

    /// G7: the fallback's stage applied by itself, B8, and the wait for the set page.
    #[test]
    fn fallback_rules() {
        assert_eq!(fallback_stage(true, Some(8)), Some(8));
        assert_eq!(fallback_stage(false, Some(8)), None, "the non-chooser never sends a stage");
        assert_eq!(fallback_stage(true, None), None);
        assert!(b8_needed(Some(31), Some(8)));
        assert!(!b8_needed(Some(8), Some(8)));
        assert!(!b8_needed(None, Some(8)), "no stage from the chooser: nothing to compare");
        assert!(!b8_needed(Some(31), None));
        let fb = Proc { front: PF_FALLBACK, ..base() };
        assert!(!fallback_may_lock(&fb));
        assert!(fallback_may_lock(&Proc { phase: PH_READY, ..fb }));
        assert!(fallback_may_lock(&Proc { front: PF_OFF, ..fb }));
        let l = css_lines(&Proc { link: "melee.rs/ladder/sets/812".into(), ..fb }, false);
        assert_eq!((l[2].as_str(), l[3].as_str()), ("melee.rs/ladder/sets/812", "Continue on melee.rs"));
        let b8 = css_lines(&Proc { b8: Some(31), chosen: Some(8), ..fb }, false);
        assert_eq!(b8[0], "Zest picked Battlefield.");
        assert_eq!(b8[1], "Set stage: Yoshi's Story");
        assert_eq!(b8[3], "A Play it anyway");
    }

    /// G6: A on an open tile at my step strikes it; anything else is refused; the screen leaves after the last flash.
    #[test]
    fn strike_screen() {
        let p = Proc { step: PS_STRIKE, left: 2, stages: tiles([(TL_OPEN, false), (TL_OUT, false), (TL_OPEN, false), (TL_STRUCK, false), (TL_OPEN, false), (TL_OPEN, false)]), ..base() };
        assert_eq!(sss_input(&p, Some(31)), (Some(ProcReq::Stage { id: 31 }), 1));
        assert_eq!(sss_input(&p, Some(3)), (None, 3), "out of the pool");
        assert_eq!(sss_input(&p, Some(28)), (None, 3), "struck already");
        assert_eq!(sss_input(&p, None), (None, 3), "Random is off");
        assert_eq!(sss_input(&p, Some(99)), (None, 3));
        assert_eq!(sss_input(&Proc { mine: false, ..p }, Some(31)), (None, 3), "not my turn");
        assert_eq!(sss_input(&Proc { pending: true, ..p }, Some(31)), (None, 3), "one strike on its way");
        assert!(!sss_leave(&p, 0));
        let done = Proc { phase: PH_READY, step: PS_NONE, chosen: Some(8), ..p };
        assert!(!sss_leave(&done, 10), "the last stage flashes first");
        assert!(sss_leave(&done, FLASH_FRAMES));
        assert!(sss_leave(&Proc { step: PS_CHAR, ..p }, 0), "a declaration next: back to the select");
        assert!(sss_leave(&Proc { front: PF_FALLBACK, ..p }, 0), "the set page took over");
        assert_eq!(tile_of(&p, 28).map(|t| t.look), Some(TL_STRUCK));
    }

    #[test]
    fn strip_lines() {
        let p = Proc { step: PS_STRIKE, left: 2, coin_mine: Some(true), secs: 17, stages: tiles([(TL_OPEN, false), (TL_OUT, false), (TL_OPEN, false), (TL_STRUCK, true), (TL_OPEN, false), (TL_STRUCK, false)]), ..base() };
        let l = sss_lines(&p);
        assert_eq!(l[0], "Game 1 \u{B7} Stage strikes   0-0");
        assert_eq!(l[1], "Strike 2 stages 0:17");
        assert_eq!(l[2], "Coin toss: you strike first");
        assert_eq!(&l[3..], ["Dream Land  You".to_string(), "Final Destination  Zest".into()]);
        let theirs = sss_lines(&Proc { mine: false, coin_mine: Some(false), ..p });
        assert_eq!((theirs[1].as_str(), theirs[2].as_str()), ("Zest is striking 0:17", "Zest strikes first"));
        let g2 = Proc { game_no: 2, score: [1, 0], step: PS_BAN, mine: true, stages: tiles([(TL_OPEN, false), (TL_OPEN, false), (TL_WON, false), (TL_OPEN, false), (TL_OPEN, false), (TL_OPEN, false)]), ..base() };
        let l = sss_lines(&g2);
        assert_eq!(l[0], "Game 2 \u{B7} Counterpick   1-0");
        assert_eq!(l[1], "Ban 1 stage 0:42");
        assert_eq!(l[3], "Yoshi's Story  Won here");
        assert_eq!(sss_lines(&Proc { step: PS_PICK, mine: false, ..g2 })[1], "Zest is picking 0:42");
        let auto = Proc { note: N_AUTO_STRIKE, note_frames: 30, ..p };
        assert_eq!(sss_lines(&auto)[2], "Time's up: random strike");
        let rj = Proc { phase: PH_REJOIN, rejoin_secs: 119, mine: false, ..p };
        assert_eq!(sss_lines(&rj)[1], "Waiting for Zest 1:59");
    }

    /// G8: the select's lines for my turn, the opponent's, the opened declaration, notes and the waits.
    #[test]
    fn select_lines() {
        let p = base();
        assert_eq!(css_lines(&p, false)[1], "Press START to lock in 0:42");
        assert_eq!(css_lines(&Proc { mine: false, ..p }, false)[1], "Waiting for Zest 0:42");
        let g2 = Proc { game_no: 2, mine: true, opp_char: Some(20), ..p };
        assert_eq!(css_lines(&g2, false)[2], "Zest: Falco");
        assert_eq!(css_lines(&Proc { note: N_ORG_CHANGE, note_frames: 5, ..p }, false)[2], "Changed by organiser");
        assert_eq!(css_lines(&Proc { paused_org: true, ..p }, false)[2], "Paused by organiser");
        assert_eq!(css_lines(&Proc { phase: PH_REJOIN, rejoin_secs: 61, ..p }, false)[1], "Waiting for Zest 1:01");
        assert_eq!(css_lines(&Proc { step: PS_OTHER, link: "melee.rs/ladder/sets/9".into(), ..p }, false)[3], "Continue on melee.rs");
        assert_eq!(css_lines(&Proc { front: PF_OFF, ..p }, false), <[String; 4]>::default(), "no procedure: the panel's own");
        assert_eq!(fighter_name(25), "Ganondorf");
        assert_eq!(stage_name(28), "Dream Land");
    }

    // ---- the strike board (Task 9) ----

    const RIGHT: u32 = HSD_PAD_DPADRIGHT as u32;
    const LEFT: u32 = HSD_PAD_DPADLEFT as u32;
    const A: u32 = HSD_PAD_A as u32;
    const B: u32 = HSD_PAD_B as u32;

    /// The board's tests share the host cells (`PROC`, `OPT`, `BOARD_CONFIRM`, `BOARD_HOVER`): one at a time.
    pub(crate) static BOARD_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A strike step on my turn, every stage open; the cells reset, the cursor on `hover`.
    pub(crate) fn board_reset(p: Proc, hover: u8) {
        PROC.with(|x| *x = p);
        super::super::setflow_opt::OPT.with(|o| *o = Default::default());
        BOARD_CONFIRM.with(|c| *c = Default::default());
        BOARD_HOVER.store(hover, core::sync::atomic::Ordering::Relaxed);
        board_stick_reset();
    }

    pub(crate) fn strike_all_open() -> Proc {
        Proc { step: PS_STRIKE, left: 2, stages: tiles([(TL_OPEN, false); 6]), ..base() }
    }

    /// Runs `frames` (this frame's triggers); returns (requests written, opt notes, B masked per frame). A written
    /// request is taken off `req` / `OPT.mv` after each frame, as the host would (`pending` stays).
    fn run_board(frames: &[u32]) -> (usize, usize, std::vec::Vec<bool>) {
        let (mut reqs, mut notes, mut masked) = (0, 0, std::vec::Vec::new());
        for &t in frames {
            masked.push(board_frame_with(t, 0, &mut |_| {}));
            if PROC.with(|p| core::mem::take(&mut p.req)) != ProcReq::None {
                reqs += 1;
            }
            if super::super::setflow_opt::OPT.with(|o| o.mv.take()).is_some() {
                notes += 1;
            }
        }
        (reqs, notes, masked)
    }

    #[test]
    fn board_nav_moves_and_wraps() {
        let open = [true; 6];
        assert_eq!(board_nav(5, &open, true, RIGHT, 0), 0);
        assert_eq!(board_nav(0, &open, true, LEFT, 0), 5);
        assert_eq!(board_nav(2, &open, true, RIGHT, 0), 3);
        assert_eq!(board_nav(3, &open, true, 0, 0), 3, "no input: the same tile");
        assert_eq!(board_nav(3, &open, true, 0, 100), 4, "a stick flick right");
        assert_eq!(board_nav(3, &open, true, 0, -100), 2, "a stick flick left");
        assert_eq!(board_nav(3, &open, true, 0, 10), 3, "a stick inside the dead zone");
    }

    /// audit #3: on my step the cursor never lands on a struck tile; off it I can look anywhere.
    #[test]
    fn board_nav_skips_struck() {
        let (t, f) = (true, false);
        let open = [t, f, t, f, t, t];
        assert_eq!(board_nav(0, &open, true, RIGHT, 0), 2);
        assert_eq!(board_nav(2, &open, true, RIGHT, 0), 4);
        assert_eq!(board_nav(0, &open, true, LEFT, 0), 5);
        assert_eq!(board_nav(2, &[f; 6], true, RIGHT, 0), 2, "nothing open: the hover stays");
        assert_eq!(board_nav(0, &open, false, RIGHT, 0), 1, "not my step: nothing is skipped");
        // and A there is still refused
        let p = Proc { mine: false, stages: tiles([(TL_OPEN, false), (TL_STRUCK, true), (TL_OPEN, false), (TL_STRUCK, false), (TL_OPEN, false), (TL_OPEN, false)]), ..strike_all_open() };
        assert_eq!(sss_input(&p, Some(ONLINE_STAGES[1])).0, None);
        assert_eq!(sss_input(&p, Some(ONLINE_STAGES[0])).0, None, "not my turn");
    }

    #[test]
    fn board_a_strikes_hovered_tile() {
        let p = strike_all_open();
        let id = ONLINE_STAGES[4];
        assert_eq!(sss_input(&p, Some(id)), (Some(ProcReq::Stage { id }), 1));
    }

    #[test]
    fn board_first_a_writes_no_req() {
        let _g = BOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        board_reset(strike_all_open(), 4);
        board_frame_with(A, 0, &mut |_| {});
        assert_eq!(PROC.with(|p| p.req), ProcReq::None);
        assert_eq!(super::super::setflow_opt::OPT.with(|o| o.mv), None);
        assert_eq!(BOARD_CONFIRM.with(|c| c.ask), Some(ONLINE_STAGES[4]));
    }

    #[test]
    fn board_a_a_one_strike() {
        let _g = BOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        board_reset(strike_all_open(), 4);
        // A, a gap, A: the request goes out once; the later A's find the move pending
        let mut frames = vec![A];
        frames.extend([0; 10]);
        frames.extend([A, 0, A, 0, A]);
        let (reqs, notes, _) = run_board(&frames);
        assert_eq!((reqs, notes), (1, 1));
        assert!(PROC.with(|p| p.pending));
        // the written request was the asked tile
        board_reset(strike_all_open(), 4);
        board_frame_with(A, 0, &mut |_| {});
        board_frame_with(A, 0, &mut |_| {});
        assert_eq!(PROC.with(|p| p.req), ProcReq::Stage { id: ONLINE_STAGES[4] });
    }

    #[test]
    fn board_a_b_nothing() {
        let _g = BOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        board_reset(strike_all_open(), 4);
        let (reqs, notes, masked) = run_board(&[A, 0, B, 0, 0]);
        assert_eq!((reqs, notes), (0, 0));
        assert_eq!(BOARD_CONFIRM.with(|c| c.ask), None, "the ask is cleared");
        assert_eq!(masked, [false, false, true, false, false], "the question's B never reaches the stage select");
        // a hover move cancels the ask too
        board_reset(strike_all_open(), 4);
        let (reqs, _, _) = run_board(&[A, RIGHT, A]);
        assert_eq!(reqs, 0, "the A after a move asks again, never sends");
        assert_eq!(BOARD_CONFIRM.with(|c| c.ask), Some(ONLINE_STAGES[5]));
        assert_eq!(BOARD_HOVER.load(core::sync::atomic::Ordering::Relaxed), 5);
    }

    #[test]
    fn board_double_tap_one_strike() {
        let _g = BOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        board_reset(strike_all_open(), 4);
        let (reqs, notes, _) = run_board(&[A, 0, A, 0, 0, 0]);
        assert_eq!((reqs, notes), (1, 1));
    }

    /// The ask closes when the step stops being mine, and an A on a closed tile asks nothing.
    #[test]
    fn board_ask_clears_off_my_step() {
        let _g = BOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        board_reset(strike_all_open(), 4);
        board_frame_with(A, 0, &mut |_| {});
        PROC.with(|p| p.mine = false);
        board_frame_with(0, 0, &mut |_| {});
        assert_eq!(BOARD_CONFIRM.with(|c| c.ask), None);
        let p = Proc { stages: tiles([(TL_OPEN, false), (TL_STRUCK, true), (TL_OPEN, false), (TL_OPEN, false), (TL_OPEN, false), (TL_OPEN, false)]), ..strike_all_open() };
        board_reset(p, 1);
        let (reqs, _, _) = run_board(&[A]);
        assert_eq!(reqs, 0);
        assert_eq!(BOARD_HOVER.load(core::sync::atomic::Ordering::Relaxed), 2, "my step: the cursor steps off a struck tile");
        assert_eq!(BOARD_CONFIRM.with(|c| c.ask), Some(ONLINE_STAGES[2]), "a struck tile is never asked");
    }
}
