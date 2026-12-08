//! The fallback's status plate (set-flow screens plan, Task 14): a bracket set the set page runs (`PF_FALLBACK`: a
//! stock Slippi peer) shows the score strip and one plate in the strip's look over the vanilla select, in place of the
//! text panel's lines (retired for the set flows, `slippi_css::panel_lines_flow`). The plate says what the select is
//! waiting on: continue on melee.rs with the set page's link while the page runs the game's procedure, B8's question
//! (the chooser locked in on another stage: A plays it anyway), the organiser's pause or change, else the lock-in on
//! START (the fallback keeps today's START lock-in: `slippi_css::advance_of`). No mockup: the look is the owner's to
//! judge (Step 4, deferred). The set flows' one Z prompt ([`prompt_footer`]) is drawn here too.
//!
//! A board note (the site's timed-out strike, ban or pick: `N_AUTO_*`) is never the plate's (audit #10): it belongs to
//! the stage select it happened on.

use super::board::{key_cap, measure, plate, strip, text, with_alpha, word_plate};
use super::look::{self, LINE, ME, MUTED, SHEAR, STEEL, TEXT, TEXT2, THEM};
use melee_gx::ui::{self as gu, Atlas};
use melee_modes::tu::setflow_strings::{fill, s, S};
use melee_modes::tu::setflow_view::{fit_name, Prompt, Strip};
use melee_modes::tu::slippi_css::{Text, CONN_SUCCESS};
use melee_modes::tu::slippi_proc::*;
use melee_modhost::ui::cmd::{Batch, Pen, ALIGN_CENTER, ALIGN_LEFT, TEXT_BROADCAST, TEXT_TAG};

/// The select's link and lock-in, as the plate reads them (`Online`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub conn: u8,
    pub local_ready: bool,
    pub remote_ready: bool,
}

/// Everything the plate draws this frame (the layer builds it each tick on the fallback's select).
#[derive(Clone, Copy, Debug)]
pub struct PlateData {
    /// [`plate_line`].
    pub line: (S, Option<Text<48>>),
    /// B8's second line ([`b8_set_stage`]).
    pub set_stage: Option<Text<48>>,
    pub strip: Strip,
    pub frame: u32,
    /// The opponent's lock-in is in (under LOCKED IN: no "WAITING FOR" line).
    pub remote_ready: bool,
}

/// The set page's link, when the cell has one.
fn site_link(p: &Proc) -> Option<Text<48>> {
    (!p.link.is_empty()).then_some(p.link)
}

/// The plate's line (pure, tested): a key of the table and its data (a stage's name for `PickedStage`, the set page's
/// link for `ContinueOnSite`).
///
/// - The fallback: B8 (`PickedStage` with the chooser's stage), the organiser's pause, `ContinueOnSite` while the set
///   page runs the game's procedure (or waits for a rejoin there); then the link: `WaitingFor` (the opponent, filled
///   with `opp_name` when drawn) while it is not up, `LockedIn` once my lock-in went out (drawn with "WAITING FOR" the
///   opponent until theirs is in), else `LockIn` (START, today's rule).
/// - The guided procedure's lines the plate can carry: the organiser's pause, a step for the set page
///   (`ContinueOnSite`), the organiser's change or pause note; else `LockIn` (the guided select draws no plate:
///   its stamps and cards say the rest).
pub fn plate_line(p: &Proc, link: Link) -> (S, Option<Text<48>>) {
    if p.front == PF_FALLBACK {
        if let (Some(t), Some(_)) = (p.b8, p.chosen) {
            return (S::PickedStage, Some(stage_name(t).into()));
        }
        if p.paused_org {
            return (S::PausedByOrganiser, None);
        }
        if p.phase == PH_PROCEDURE || p.phase == PH_REJOIN {
            return (S::ContinueOnSite, site_link(p));
        }
        if link.conn != CONN_SUCCESS {
            return (S::WaitingFor, None);
        }
        if link.local_ready {
            return (S::LockedIn, None);
        }
        return (S::LockIn, None);
    }
    if p.paused_org {
        return (S::PausedByOrganiser, None);
    }
    if p.step == PS_OTHER {
        return (S::ContinueOnSite, site_link(p));
    }
    if p.note_frames > 0 {
        // the organiser's notes only: a timed-out turn's note is the board's
        match p.note {
            N_ORG_CHANGE => return (S::ChangedByOrganiser, None),
            N_ORG_PAUSE => return (S::PausedByOrganiser, None),
            _ => {}
        }
    }
    (S::LockIn, None)
}

/// B8's second line: the set's stage (pure, tested). None outside B8.
pub fn b8_set_stage(p: &Proc) -> Option<Text<48>> {
    match (p.front, p.b8, p.chosen) {
        (PF_FALLBACK, Some(_), Some(c)) => Some(fill(S::SetStage, stage_name(c))),
        _ => None,
    }
}

// ---- the layout (band units) ------------------------------------------------------------------------------------

/// The plate: under the score strip (its digits reach y 84), over the top of the vanilla grid; centred on the band.
const PL_Y: f32 = 92.0;
const PL_W: f32 = 376.0;
/// The footer's middle line (the board's `.foot`).
const FOOT_Y: f32 = 458.0;

/// A pill key cap with a word (`START`): the round cap's look, as wide as the word.
fn pill(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, y: f32, h: f32, key: &str) -> f32 {
    let size = h * 0.56;
    let w = measure(a, TEXT_TAG, size, key) + h * 0.8;
    b.shape(p, gu::SHAPE_BOX, x, y, w, h, h * 0.5, 1.0, 0.0, 0, TEXT2);
    text(b, p, a, x + w * 0.5, y + h * 0.18, TEXT_TAG, size, TEXT, ALIGN_CENTER, 0.0, key);
    w
}

/// The plate, into `b` (band space, layer MENU), over the vanilla select: the score strip, then the plate.
pub fn draw(b: &mut Batch, p: &mut Pen, a: &mut Atlas, d: &PlateData) {
    let a = &*a;
    strip(b, p, a, &d.strip);
    let (k, slot) = d.line;
    let b8 = k == S::PickedStage;
    let h = if b8 { 74.0 } else if slot.is_some() { 44.0 } else { 32.0 };
    let x = 320.0 - PL_W * 0.5;
    let y = PL_Y;
    // the raised face with its hairline and a hard shadow, the side in the colour of whose move it is
    b.shape(p, gu::SHAPE_GLOW, x, y + 8.0, PL_W, h, 4.0, 0.0, 16.0, 0x00000099, 0);
    b.shape(p, gu::SHAPE_BOX, x, y, PL_W, h, 3.0, 0.7, 0.0, look::RAISED, LINE);
    let side = if b8 || matches!(k, S::LockIn | S::LockedIn) { ME } else { STEEL };
    b.rect(p, a, x, y, 3.3, h, side, 0.0);
    let lx = x + 16.0;
    let size = 17.0;
    match k {
        S::PickedStage => {
            // B8: their name plate, "PICKED <stage>", the set's stage, then A PLAY IT ANYWAY
            let who = fit_name(d.strip.opp.as_str(), 12, "\u{2026}").as_str().to_uppercase();
            let pw = word_plate(b, p, a, lx + SHEAR * 10.0, y + 7.0, 14.0, 8.0, THEM, look::BG, &who);
            let words = fill(S::PickedStage, slot.as_ref().map_or("", |t| t.as_str())).as_str().to_uppercase();
            text(b, p, a, lx + pw + 12.0, y + 6.0, TEXT_BROADCAST, size, TEXT, ALIGN_LEFT, 0.0, &words);
            if let Some(st) = &d.set_stage {
                text(b, p, a, lx, y + 31.0, TEXT_TAG, 10.0, TEXT2, ALIGN_LEFT, 0.0, &st.as_str().to_uppercase());
            }
            let cap = 14.0;
            key_cap(b, p, a, lx, y + 50.0, cap, "A");
            text(b, p, a, lx + cap + 6.0, y + 49.0, TEXT_BROADCAST, 15.0, ME, ALIGN_LEFT, 0.0, &s(S::PlayItAnyway).to_uppercase());
        }
        S::LockIn => {
            // the fallback's lock-in: START (today's rule there), then LOCK IN
            let pw = pill(b, p, a, lx, y + 9.0, 14.0, s(S::KeyStart));
            text(b, p, a, lx + pw + 8.0, y + 6.0, TEXT_BROADCAST, size, TEXT, ALIGN_LEFT, 0.0, &s(S::LockIn).to_uppercase());
        }
        S::LockedIn => {
            // my lock-in went out: LOCKED IN on my plate, then the wait for theirs
            let pw = word_plate(b, p, a, lx + SHEAR * 10.0, y + 7.0, 14.0, 8.0, ME, 0xFFFF_FFFF, &s(S::LockedIn).to_uppercase());
            if !d.remote_ready {
                let who = fit_name(d.strip.opp.as_str(), 14, "\u{2026}").as_str().to_uppercase();
                text(b, p, a, lx + pw + 12.0, y + 6.0, TEXT_BROADCAST, size, TEXT2, ALIGN_LEFT, 0.0, &fill(S::WaitingFor, &who).as_str().to_uppercase());
            }
        }
        S::WaitingFor => {
            // the link is not up: waiting for the opponent (the set's one name)
            let who = fit_name(d.strip.opp.as_str(), 14, "\u{2026}").as_str().to_uppercase();
            text(b, p, a, lx, y + 6.0, TEXT_BROADCAST, size, TEXT2, ALIGN_LEFT, 0.0, &fill(S::WaitingFor, &who).as_str().to_uppercase());
        }
        _ => {
            text(b, p, a, lx, y + 6.0, TEXT_BROADCAST, size, TEXT, ALIGN_LEFT, 0.0, &s(k).to_uppercase());
            if let Some(t) = &slot {
                text(b, p, a, lx, y + 27.0, TEXT_TAG, 9.0, MUTED, ALIGN_LEFT, PL_W - 32.0, t.as_str());
            }
        }
    }
}

/// The set flows' one Z prompt (audit #8) at the foot of the select: HOLD Z TO LEAVE, or the question once the hold
/// completed (FORFEIT SET? with A forfeit, B back). Nothing outside a set.
pub fn prompt_footer(b: &mut Batch, p: &Pen, a: &Atlas, pr: Prompt) {
    match pr {
        Prompt::None => {}
        Prompt::HoldZ => {
            let size = 9.0;
            let w = s(S::HoldZToLeave);
            let tw = measure(a, TEXT_TAG, size, w);
            plate(b, p, a, 320.0 - tw * 0.5 - 10.0, FOOT_Y - 8.0, tw + 20.0, 16.0, with_alpha(look::BG, 0xC0));
            text(b, p, a, 320.0, FOOT_Y - size * 0.62, TEXT_TAG, size, TEXT2, ALIGN_CENTER, 0.0, w);
        }
        Prompt::Forfeit => {
            let q = s(S::ForfeitSet).to_uppercase();
            let ans = s(S::AForfeitBBack).to_uppercase();
            let (qw, aw) = (measure(a, TEXT_BROADCAST, 15.0, &q), measure(a, TEXT_TAG, 9.0, &ans));
            let total = qw + 14.0 + aw;
            let x = 320.0 - total * 0.5;
            plate(b, p, a, x - 12.0, FOOT_Y - 11.0, total + 24.0, 22.0, with_alpha(look::BG, 0xE0));
            text(b, p, a, x, FOOT_Y - 9.5, TEXT_BROADCAST, 15.0, ME, ALIGN_LEFT, 0.0, &q);
            text(b, p, a, x + qw + 14.0, FOOT_Y - 5.6, TEXT_TAG, 9.0, TEXT, ALIGN_LEFT, 0.0, &ans);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setflow::SetFlowLayer;
    use melee_modes::tu::setflow_strings::S;
    use melee_modes::tu::slippi_css::{Ladder, Online, CONN_IDLE, CONN_INITIALIZING, CONN_MATCHMAKING, CONN_OPPONENT_CONNECTING};
    use melee_types::{GS_CSS, GS_SSS};

    fn base() -> Proc {
        Proc { front: PF_GUIDED, phase: PH_PROCEDURE, game_no: 1, best_of: 3, step: PS_CHAR, mine: true, left: 1, secs: 42, name: "Zest".into(), ..Default::default() }
    }

    /// Linked, nobody locked in.
    fn up() -> Link {
        Link { conn: CONN_SUCCESS, local_ready: false, remote_ready: false }
    }

    fn line(k: S, slot: Option<&str>) -> (S, Option<melee_modes::tu::slippi_css::Text<48>>) {
        (k, slot.map(Into::into))
    }

    /// The cases of the retired `fallback_rules` / `select_lines` text asserts, as the table's keys.
    #[test]
    fn plate_lines() {
        let fb = Proc { front: PF_FALLBACK, ..base() };
        // the set page runs the game's procedure: continue there, with its link
        assert_eq!(plate_line(&Proc { link: "melee.rs/ladder/sets/812".into(), ..fb }, up()), line(S::ContinueOnSite, Some("melee.rs/ladder/sets/812")));
        assert_eq!(plate_line(&Proc { phase: PH_REJOIN, link: "melee.rs/ladder/sets/812".into(), ..fb }, up()).0, S::ContinueOnSite);
        // B8: the chooser locked in on another stage than the set's; A plays it anyway
        let b8 = Proc { b8: Some(31), chosen: Some(8), ..fb };
        assert_eq!(plate_line(&b8, up()), line(S::PickedStage, Some("Battlefield")));
        assert_eq!(b8_set_stage(&b8).map(|t| t.as_str().to_string()), Some("Set stage: Yoshi's Story".to_string()));
        assert_eq!(b8_set_stage(&fb), None);
        // the set page settled the game: the fallback locks in on START (today's rule)
        assert_eq!(plate_line(&Proc { phase: PH_READY, ..fb }, up()), line(S::LockIn, None));
        // the link and the lock-in (the set page settled the game): connecting, locked in (waiting for theirs, or both)
        let ready = Proc { phase: PH_READY, ..fb };
        for conn in [CONN_IDLE, CONN_INITIALIZING, CONN_MATCHMAKING, CONN_OPPONENT_CONNECTING] {
            assert_eq!(plate_line(&ready, Link { conn, ..up() }), line(S::WaitingFor, None), "conn {conn}: the link is not up");
        }
        assert_eq!(plate_line(&ready, Link { local_ready: true, ..up() }), line(S::LockedIn, None), "mine in, theirs not");
        assert_eq!(plate_line(&ready, Link { local_ready: true, remote_ready: true, ..up() }), line(S::LockedIn, None));
        assert_eq!(plate_line(&ready, Link { remote_ready: true, ..up() }), line(S::LockIn, None), "theirs in, mine not");
        // the set page's own steps win over the link's state
        assert_eq!(plate_line(&fb, Link { conn: CONN_MATCHMAKING, local_ready: true, ..up() }).0, S::ContinueOnSite);
        assert_eq!(plate_line(&b8, Link { local_ready: true, ..up() }).0, S::PickedStage);
        // the guided cases the plate carries: the organiser's pause and change, a step for the set page
        assert_eq!(plate_line(&Proc { paused_org: true, ..base() }, up()), line(S::PausedByOrganiser, None));
        assert_eq!(plate_line(&Proc { note: N_ORG_CHANGE, note_frames: 5, ..base() }, up()), line(S::ChangedByOrganiser, None));
        assert_eq!(plate_line(&Proc { note: N_ORG_PAUSE, note_frames: 5, ..base() }, up()), line(S::PausedByOrganiser, None));
        assert_eq!(plate_line(&Proc { step: PS_OTHER, link: "melee.rs/ladder/sets/9".into(), ..base() }, up()), line(S::ContinueOnSite, Some("melee.rs/ladder/sets/9")));
        // the words are the table's (the wording the text lines had)
        assert_eq!(melee_modes::tu::setflow_strings::s(S::ContinueOnSite), "Continue on melee.rs");
        assert_eq!(melee_modes::tu::setflow_strings::fill(S::PickedStage, "Battlefield").as_str(), "picked Battlefield");
        assert_eq!(melee_modes::tu::setflow_strings::s(S::PlayItAnyway), "Play it anyway");
        assert_eq!(melee_modes::tu::setflow_strings::s(S::PausedByOrganiser), "Paused by organiser");
    }

    /// Task 14 (audit #10): a board note (the site's timed-out strike) is the board's; the select's plate never shows it,
    /// before or after the stage select leaves.
    #[test]
    fn note_not_carried_to_css() {
        for note in [N_AUTO_STRIKE, N_AUTO_BAN, N_AUTO_PICK] {
            for p in [Proc { front: PF_FALLBACK, phase: PH_READY, ..base() }, Proc { step: PS_CHAR, ..base() }] {
                let with = plate_line(&Proc { note, note_frames: 30, ..p }, up());
                assert_eq!(with, plate_line(&p, up()), "note {note}: the plate is the same as without it");
            }
        }
        // the layer: the fallback's plate on the select after a stage step with a note
        let on = Online { mode: melee_modes::tu::slippi_online::MODE_DIRECT, conn: CONN_SUCCESS, chosen: true, ..Online::default() };
        let lad = Ladder { on: true, mid_set: true, ..Ladder::default() };
        let p = Proc { front: PF_FALLBACK, phase: PH_READY, note: N_AUTO_STRIKE, note_frames: 60, ..base() };
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_SSS as u8, true, &on, &lad, &p);
        sf.step(GS_CSS as u8, true, &on, &lad, &p);
        let d = sf.plate().expect("the fallback's plate on the select");
        assert_eq!(d.line, line(S::LockIn, None));
        // the board draws the note (one key per kind), only while it lasts
        use super::super::board::board_note;
        assert_eq!(board_note(&Proc { note: N_AUTO_STRIKE, note_frames: 30, ..base() }), Some(S::TimeUpStrike));
        assert_eq!(board_note(&Proc { note: N_AUTO_BAN, note_frames: 30, ..base() }), Some(S::TimeUpBan));
        assert_eq!(board_note(&Proc { note: N_AUTO_PICK, note_frames: 30, ..base() }), Some(S::TimeUpPick));
        assert_eq!(board_note(&Proc { note: N_AUTO_STRIKE, note_frames: 0, ..base() }), None, "the note's time is over");
        assert_eq!(board_note(&Proc { note: N_ORG_CHANGE, note_frames: 30, ..base() }), None, "the organiser's notes are the plate's");
        assert_eq!(melee_modes::tu::setflow_strings::s(S::TimeUpStrike), "Time's up: random strike");
        // the layer: a guided strike step with the note puts it on the board
        let strike = Proc { step: PS_STRIKE, mine: true, note: N_AUTO_STRIKE, note_frames: 30, ..base() };
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_SSS as u8, true, &on, &lad, &strike);
        assert_eq!(sf.board_data().expect("the board").note, Some(S::TimeUpStrike));
    }
}
