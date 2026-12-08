//! Optimistic moves of the set-flow screens: a sent move shows at once as pending, then the site confirms it or it
//! rolls back. Decisions never read the projection (`Shown`): only the view-model does.

use super::slippi_css::HostCell;
use super::slippi_proc::{Proc, ProcReq, PF_GUIDED, PH_REJOIN, PS_BAN, PS_CHAR, PS_PICK, PS_STRIKE, TL_BANNED, TL_CHOSEN, TL_STRUCK};

/// A move the site has not answered in this many frames rolls back (mirrors `ladder_ranked::SENT_FRAMES`).
pub const OPT_OVERDUE_FRAMES: u16 = 300;
/// A rolled-back tile shakes this long (250 ms).
pub const SHAKE_FRAMES: u16 = 15;

/// The move this player sent and the site has not settled yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Optimism {
    pub mv: Option<ProcReq>,
    /// The site's revision the move was made on.
    pub base_rev: u32,
    pub game_no: u8,
    /// Frames the move has waited at `base_rev`.
    pub frames: u16,
    /// Frames left of a rollback's shake, and its stage id (0: a declaration).
    pub shake: u16,
    pub shake_id: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    Idle,
    Pending,
    Confirmed,
    RolledBack,
}

pub static OPT: HostCell<Optimism> = HostCell::new(&melee_hoststate::SELECT_OPT, Optimism::default);

/// A move went out (only on a confirm's `Send`): note it with the revision and game it was made on.
pub fn opt_note(o: &mut Optimism, r: ProcReq, p: &Proc) {
    o.mv = Some(r);
    o.base_rev = p.rev;
    o.game_no = p.game_no;
    o.frames = 0;
}

fn roll_back(o: &mut Optimism, id: u16) -> Settle {
    o.mv = None;
    o.frames = 0;
    o.shake = SHAKE_FRAMES;
    o.shake_id = id;
    Settle::RolledBack
}

fn confirm(o: &mut Optimism) -> Settle {
    o.mv = None;
    o.frames = 0;
    o.shake = 0;
    Settle::Confirmed
}

/// Once per frame against the site's `Proc`: whether the noted move is still pending, or settled now.
pub fn opt_tick(o: &mut Optimism, p: &Proc) -> Settle {
    o.shake = o.shake.saturating_sub(1);
    let Some(mv) = o.mv else { return Settle::Idle };
    if p.front != PF_GUIDED || p.game_no != o.game_no {
        *o = Optimism::default();
        return Settle::Idle;
    }
    // a drop never settles the move: while the set waits for a player, the clock to overdue stands still
    let overdue = |o: &mut Optimism| {
        if p.phase == PH_REJOIN {
            return false;
        }
        o.frames = o.frames.saturating_add(1);
        o.frames >= OPT_OVERDUE_FRAMES
    };
    match mv {
        // a blind declaration: a rev bump at PS_CHAR alone is the opponent's declaration, not an answer (agy #4)
        ProcReq::Declare { ck, .. } => {
            if let Some(c) = p.my_char {
                if c == ck { confirm(o) } else { roll_back(o, 0) }
            } else if p.step != PS_CHAR || overdue(o) {
                roll_back(o, 0)
            } else {
                Settle::Pending
            }
        }
        ProcReq::Stage { id } => {
            if p.rev != o.base_rev {
                let shown = p.stages.iter().any(|t| t.id == id && t.by_me && matches!(t.look, TL_STRUCK | TL_BANNED | TL_CHOSEN));
                if shown || p.chosen == Some(id) { confirm(o) } else { roll_back(o, id) }
            } else if overdue(o) {
                roll_back(o, id)
            } else {
                Settle::Pending
            }
        }
        // Keep (B8) shows nothing on the site to check against: any answer settles it
        ProcReq::Keep | ProcReq::None => {
            if p.rev != o.base_rev {
                confirm(o)
            } else if overdue(o) {
                roll_back(o, 0)
            } else {
                Settle::Pending
            }
        }
    }
}

/// What the move's pending look covers beside the site's `Proc`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Pending {
    /// The stage tile overlaid by a pending strike / ban / pick.
    pub(super) tile: Option<u16>,
    /// My declaration is pending.
    pub(super) mine: bool,
}

/// The site's `Proc` with the pending move overlaid: for the view-model only (`setflow_view.rs`); decisions read the
/// site's `Proc`, never this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown(pub(super) Proc, pub(super) Pending);

pub fn project(p: &Proc, o: &Optimism) -> Shown {
    let mut q = *p;
    let mut pend = Pending::default();
    if p.front == PF_GUIDED && p.game_no == o.game_no {
        match o.mv {
            Some(ProcReq::Stage { id }) => {
                let look = match p.step {
                    PS_STRIKE => Some(TL_STRUCK),
                    PS_BAN => Some(TL_BANNED),
                    PS_PICK => Some(TL_CHOSEN),
                    _ => None,
                };
                if let (Some(look), Some(t)) = (look, q.stages.iter_mut().find(|t| t.id == id)) {
                    t.look = look;
                    t.by_me = true;
                    pend.tile = Some(id);
                }
            }
            Some(ProcReq::Declare { ck, color }) => {
                q.my_char = Some(ck);
                q.my_color = color;
                pend.mine = true;
            }
            _ => {}
        }
    }
    Shown(q, pend)
}

/// Task 3 moves these to `setflow_view.rs` (`pub(super)`).
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TileView {
    look: u8,
    by_me: bool,
    pending: bool,
}

#[cfg(test)]
fn view_tile(s: &Shown, id: u16) -> TileView {
    let t = s.0.stages.iter().find(|t| t.id == id).copied().unwrap_or_default();
    TileView { look: t.look, by_me: t.by_me, pending: s.1.tile == Some(id) }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StampView {
    ck: Option<u8>,
    pending: bool,
}

#[cfg(test)]
fn stamp_mine(s: &Shown) -> StampView {
    StampView { ck: s.0.my_char, pending: s.1.mine }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::slippi_css::ONLINE_STAGES;
    use super::super::slippi_proc::*;

    fn strike_proc() -> Proc {
        let mut stages = [StageTile::default(); 6];
        for (i, t) in stages.iter_mut().enumerate() {
            *t = StageTile { id: ONLINE_STAGES[i], look: TL_OPEN, by_me: false, by_org: false };
        }
        Proc { front: PF_GUIDED, phase: PH_PROCEDURE, step: PS_STRIKE, mine: true, rev: 10, game_no: 1, stages, ..Default::default() }
    }
    #[test] fn pending_shows_at_once() {
        let p = strike_proc(); let mut o = Optimism::default();
        opt_note(&mut o, ProcReq::Stage { id: 31 }, &p);
        assert_eq!(opt_tick(&mut o, &p), Settle::Pending);
        let sh = project(&p, &o);
        assert_eq!(view_tile(&sh, 31).look, TL_STRUCK); assert!(view_tile(&sh, 31).by_me && view_tile(&sh, 31).pending);
    }
    #[test] fn confirmed_when_site_shows_it() {
        let p = strike_proc(); let mut o = Optimism::default(); opt_note(&mut o, ProcReq::Stage { id: 31 }, &p);
        let mut q = p; q.rev = 11; q.stages[4] = StageTile { id: 31, look: TL_STRUCK, by_me: true, by_org: false };
        assert_eq!(opt_tick(&mut o, &q), Settle::Confirmed); assert!(o.mv.is_none() && o.shake == 0);
    }
    #[test] fn refusal_rolls_back_once() {
        let p = strike_proc(); let mut o = Optimism::default(); opt_note(&mut o, ProcReq::Stage { id: 31 }, &p);
        let q = Proc { rev: 11, ..p }; // the site moved on without my strike (a 409's state)
        assert_eq!(opt_tick(&mut o, &q), Settle::RolledBack); assert_eq!(o.shake, SHAKE_FRAMES); assert_eq!(o.shake_id, 31);
        assert_eq!(opt_tick(&mut o, &q), Settle::Idle, "no second rollback");
        assert_eq!(view_tile(&project(&q, &o), 31).look, TL_OPEN);
    }
    #[test] fn overdue_rolls_back() {
        let p = strike_proc(); let mut o = Optimism::default(); opt_note(&mut o, ProcReq::Stage { id: 31 }, &p);
        for _ in 0..OPT_OVERDUE_FRAMES - 1 { assert_eq!(opt_tick(&mut o, &p), Settle::Pending); }
        assert_eq!(opt_tick(&mut o, &p), Settle::RolledBack);
    }
    #[test] fn drop_keeps_pending_until_site() {
        let p = strike_proc(); let mut o = Optimism::default(); opt_note(&mut o, ProcReq::Stage { id: 31 }, &p);
        let rj = Proc { phase: PH_REJOIN, ..p }; // same rev: the set waits, nothing settled
        assert_eq!(opt_tick(&mut o, &rj), Settle::Pending);
    }
    /// A drop longer than the overdue time never settles the move: it waits for the site's word.
    #[test] fn long_drop_never_goes_overdue() {
        let p = strike_proc(); let mut o = Optimism::default(); opt_note(&mut o, ProcReq::Stage { id: 31 }, &p);
        let rj = Proc { phase: PH_REJOIN, ..p };
        for i in 0..OPT_OVERDUE_FRAMES + 10 {
            assert_eq!(opt_tick(&mut o, &rj), Settle::Pending, "tick {i}");
            assert!(o.mv.is_some());
        }
        let d = Proc { step: PS_CHAR, ..strike_proc() }; let mut o2 = Optimism::default();
        opt_note(&mut o2, ProcReq::Declare { ck: 20, color: 1 }, &d);
        let drj = Proc { phase: PH_REJOIN, ..d };
        for _ in 0..OPT_OVERDUE_FRAMES + 10 { assert_eq!(opt_tick(&mut o2, &drj), Settle::Pending); }
        assert!(o2.mv.is_some(), "the CSS declaration offer stays closed through the drop");
    }
    #[test] fn front_change_clears_a_shake() {
        let p = strike_proc(); let mut o = Optimism::default(); opt_note(&mut o, ProcReq::Stage { id: 31 }, &p);
        assert_eq!(opt_tick(&mut o, &Proc { rev: 11, ..p }), Settle::RolledBack);
        opt_note(&mut o, ProcReq::Stage { id: 32 }, &Proc { rev: 11, ..p });
        assert_eq!(opt_tick(&mut o, &Proc { rev: 11, front: PF_FALLBACK, ..p }), Settle::Idle);
        assert_eq!((o.shake, o.shake_id), (0, 0));
    }
    #[test] fn game_change_or_front_change_drops_silently() {
        let p = strike_proc(); let mut o = Optimism::default(); opt_note(&mut o, ProcReq::Stage { id: 31 }, &p);
        assert_eq!(opt_tick(&mut o, &Proc { front: PF_FALLBACK, ..p }), Settle::Idle); assert_eq!(o.shake, 0);
    }
    /// A blind declaration: the opponent declaring first bumps the rev while mine is still in flight (agy #4).
    #[test] fn opponent_declares_first_no_false_rollback() {
        let p = Proc { step: PS_CHAR, ..strike_proc() }; let mut o = Optimism::default();
        opt_note(&mut o, ProcReq::Declare { ck: 20, color: 1 }, &p);
        let theirs = Proc { rev: 11, opp_char: None, my_char: None, ..p }; // still PS_CHAR, their declaration in
        assert_eq!(opt_tick(&mut o, &theirs), Settle::Pending, "a rev bump at PS_CHAR without my_char is not a refusal");
        assert!(o.mv.is_some(), "the move stays noted, so the CSS offer stays closed and nothing is sent twice");
        let moved_on = Proc { rev: 12, step: PS_STRIKE, my_char: None, ..p };
        assert_eq!(opt_tick(&mut o, &moved_on), Settle::RolledBack, "the step left PS_CHAR without my fighter");
    }
    #[test] fn declare_pending_then_confirmed() {
        let p = Proc { step: PS_CHAR, ..strike_proc() }; let mut o = Optimism::default();
        opt_note(&mut o, ProcReq::Declare { ck: 20, color: 1 }, &p);
        assert!(stamp_mine(&project(&p, &o)).pending);
        let q = Proc { rev: 11, my_char: Some(20), ..p };
        assert_eq!(opt_tick(&mut o, &q), Settle::Confirmed);
    }
    /// Never act on a projection: the decisions read the site's Proc only.
    #[test] fn decisions_ignore_the_projection() {
        let p = Proc { step: PS_CHAR, ..strike_proc() }; let mut o = Optimism::default();
        opt_note(&mut o, ProcReq::Declare { ck: 20, color: 1 }, &p);
        let _shown = project(&p, &o);
        assert_eq!(guided_css(&p, 0, true, 20, 1, true, false), CssAct::None, "no lock-in on an optimistic declaration");
        let last = Proc { step: PS_STRIKE, left: 1, ..strike_proc() }; let mut o2 = Optimism::default();
        opt_note(&mut o2, ProcReq::Stage { id: 31 }, &last);
        assert!(!sss_leave(&last, FLASH_FRAMES), "the board stays until the site ends the step");
    }
    /// The cell lives in the host's slot, as `PROC` does.
    #[test] fn opt_cell_is_the_host_slot() {
        assert_eq!(OPT.slot(), &melee_hoststate::SELECT_OPT as *const _);
    }
}
