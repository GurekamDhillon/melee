//! The one place for the set-flow screens' player-facing wording. The owner approved the wording on Dec 8
//! (`menu/out_setflow/strings.txt`, plus LOCK IN? / confirm / back / COUNTING GAME {n}… / SET UNDER REVIEW, and later the
//! last five placeholders, and on Dec 8 every remaining one: `GameShort` .. `KeyStart`); BO{n} comes from the
//! approved header; `WaitingForSite` approved Dec 8 for the status plate. Nothing is a placeholder today. Every
//! key not in `PLACEHOLDERS` is approved; a new string is a placeholder (add it to `PLACEHOLDERS`) until the owner
//! approves it. `approved(k)` reads that status. `CountingGame` is templated: the caller replaces
//! `{n}`. The entries with data in them are templated the same way ({n} number, {name} player, {stage} stage) and
//! filled by `fill`. The A and B button letters are drawn as key caps (`nodes::key_cap`), not as glyphs the fonts lack. No
//! UNLOCK: the confirm step replaced it. KESTREL / MORROW and the mockups' stage names are test data and never in the table.

use super::slippi_css::Text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum S {
    YourStrike, Left, StrikingNow, Strikes, You, Opponent, Strike, Undo, IsStriking, WaitingFor, YourPick,
    Counterpick, Game, BanPick, Won, Banned, PickingNow, Ban, WonHere, Pick, LockedIn, Choosing, LockIn, LockInQ,
    Confirm, Back, CountingGame, SetUnderReview, NextLoserPicks, IfNeeded, SetOver, Wins, Continue, Connection,
    SetPaused, Disconnected, Reconnecting, HoldZToLeave, LeavingForfeits, WaitingForResult, DiscArt, ContinueOnSite,
    ForfeitSet, AForfeitBBack, BestOf, StrikeOrder, GameShort, NotCounted, SetForfeited, ResultSavedLater,
    ResultRefused, PickedStage, SetStage, PlayItAnyway, PausedByOrganiser, ChangedByOrganiser, OpponentDisconnected,
    TimeUpStrike, TimeUpBan, TimeUpPick, KeyStart, WaitingForSite, PickDsr, PickNotYourTurn, PickNotInPool,
    PickStale, PickNotSent,
}

impl S {
    pub const ALL: [S; 67] = [
        S::YourStrike, S::Left, S::StrikingNow, S::Strikes, S::You, S::Opponent, S::Strike, S::Undo, S::IsStriking,
        S::WaitingFor, S::YourPick, S::Counterpick, S::Game, S::BanPick, S::Won, S::Banned, S::PickingNow, S::Ban,
        S::WonHere, S::Pick, S::LockedIn, S::Choosing, S::LockIn, S::LockInQ, S::Confirm, S::Back, S::CountingGame,
        S::SetUnderReview, S::NextLoserPicks, S::IfNeeded, S::SetOver, S::Wins, S::Continue, S::Connection,
        S::SetPaused, S::Disconnected, S::Reconnecting, S::HoldZToLeave, S::LeavingForfeits, S::WaitingForResult,
        S::DiscArt, S::ContinueOnSite, S::ForfeitSet, S::AForfeitBBack, S::BestOf, S::StrikeOrder,
        S::GameShort, S::NotCounted, S::SetForfeited, S::ResultSavedLater, S::ResultRefused,
        S::PickedStage, S::SetStage, S::PlayItAnyway, S::PausedByOrganiser, S::ChangedByOrganiser,
        S::OpponentDisconnected, S::TimeUpStrike, S::TimeUpBan, S::TimeUpPick, S::KeyStart,
        S::WaitingForSite, S::PickDsr, S::PickNotYourTurn, S::PickNotInPool, S::PickStale, S::PickNotSent,
    ];
}

const TABLE: [(S, &str); 67] = [
    (S::YourStrike, "YOUR STRIKE"),
    (S::Left, "{n} left"),
    (S::StrikingNow, "striking now"),
    (S::Strikes, "STRIKES"),
    (S::You, "YOU"),
    (S::Opponent, "OPPONENT"),
    (S::Strike, "STRIKE"),
    (S::Undo, "UNDO"),
    (S::IsStriking, "IS STRIKING"),
    (S::WaitingFor, "WAITING FOR {name}"),
    (S::YourPick, "YOUR PICK"),
    (S::Counterpick, "counterpick"),
    (S::Game, "GAME {n}"),
    (S::BanPick, "BAN · PICK"),
    (S::Won, "won · {stage}"),
    (S::Banned, "banned {stage}"),
    (S::PickingNow, "picking now"),
    (S::Ban, "BAN"),
    (S::WonHere, "WON HERE"),
    (S::Pick, "PICK"),
    (S::LockedIn, "LOCKED IN"),
    (S::Choosing, "CHOOSING"),
    (S::LockIn, "LOCK IN"),
    (S::LockInQ, "LOCK IN?"),
    (S::Confirm, "confirm"),
    (S::Back, "back"),
    (S::CountingGame, "COUNTING GAME {n}…"),
    (S::SetUnderReview, "SET UNDER REVIEW"),
    (S::NextLoserPicks, "NEXT · LOSER PICKS"),
    (S::IfNeeded, "if needed"),
    (S::SetOver, "SET OVER"),
    (S::Wins, "{name} WINS"),
    (S::Continue, "CONTINUE"),
    (S::Connection, "CONNECTION"),
    (S::SetPaused, "set is paused"),
    (S::Disconnected, "DISCONNECTED"),
    (S::Reconnecting, "RECONNECTING"),
    (S::HoldZToLeave, "HOLD Z TO LEAVE"),
    (S::LeavingForfeits, "leaving forfeits the set"),
    (S::WaitingForResult, "WAITING FOR RESULT"),
    (S::DiscArt, "DISC ART"),
    (S::ContinueOnSite, "Continue on melee.rs"),
    (S::ForfeitSet, "Forfeit set?"),
    (S::AForfeitBBack, "A Forfeit  B Back"),
    // the score strip's meta plate: "BO3" from the approved header "WINNERS R2 · BO3 · GAME 1"
    (S::BestOf, "BO{n}"),
    (S::StrikeOrder, "1 · 2 · 1"),
    // the history rows' short game tag; new wording the owner has not seen
    (S::GameShort, "G{n}"),
    // the set-over card's final word and the set's problem: today's set-over panel's wording (the site's `void`,
    // faults G04, U01, U02), not yet approved for the card
    (S::NotCounted, "Not counted"),
    (S::SetForfeited, "Set forfeited"),
    (S::ResultSavedLater, "Result saved, sending later"),
    (S::ResultRefused, "Result refused"),
    // the fallback's status plate (Task 14): today's text-panel wording (slippi_proc's retired `css_lines`), not yet
    // approved for the plate. B8: the opponent's name plate, then "picked {stage}", the set's stage, A "Play it anyway"
    (S::PickedStage, "picked {stage}"),
    (S::SetStage, "Set stage: {stage}"),
    (S::PlayItAnyway, "Play it anyway"),
    (S::PausedByOrganiser, "Paused by organiser"),
    (S::ChangedByOrganiser, "Changed by organiser"),
    // a dropped link's error (Task 14, audit #13): Unranked's wording, now also the set's (slippi_css_host)
    (S::OpponentDisconnected, "Your opponent disconnected"),
    // the strike board's note when the site played a timed-out turn (the retired `slippi_proc::note_line`'s wording)
    (S::TimeUpStrike, "Time's up: random strike"),
    (S::TimeUpBan, "Time's up: random ban"),
    (S::TimeUpPick, "Time's up: random pick"),
    // the START button's key cap on the fallback's lock-in (the mockups' footer cap)
    (S::KeyStart, "START"),
    // the connection panel's status while the set waits for the site's word (a forfeit, a claim, a game that may have
    // decided the set; rust-port 407d01698's `ladder_ranked::WAITING_FOR_SITE`), approved for the plate Dec 8
    (S::WaitingForSite, "Waiting for the site"),
    // DRAFT (not approved): a ladder set's stage pick refused by the site (its 409 codes: dsr, not_your_turn,
    // not_in_pool, stale) or not sent, on the strike board's note plate; the player picks again
    (S::PickDsr, "You won your last game there"),
    (S::PickNotYourTurn, "Not your pick"),
    (S::PickNotInPool, "Not a legal stage"),
    (S::PickStale, "Pick changed: pick again"),
    (S::PickNotSent, "Pick not sent: try again"),
];

/// Entries the owner has not yet approved.
pub const PLACEHOLDERS: &[S] = &[S::PickDsr, S::PickNotYourTurn, S::PickNotInPool, S::PickStale, S::PickNotSent];

pub fn approved(k: S) -> bool {
    !PLACEHOLDERS.contains(&k)
}

/// `s(k)` with its one `{…}` slot (`{n}`, `{name}`, `{stage}`) replaced by `slot`; the wording around it stays the
/// owner's. An entry with no slot comes back unchanged. Text is cut at 48 bytes.
pub fn fill(k: S, slot: &str) -> Text<48> {
    let t = s(k);
    let mut out = String::new();
    match (t.find('{'), t.find('}')) {
        (Some(a), Some(b)) if a < b => {
            out.push_str(&t[..a]);
            out.push_str(slot);
            out.push_str(&t[b + 1..]);
        }
        _ => out.push_str(t),
    }
    Text::from(out.as_str())
}

pub fn s(k: S) -> &'static str {
    TABLE.iter().find(|(x, _)| *x == k).map(|(_, t)| *t).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The owner-approved wording (Dec 8): every line of menu/out_setflow/strings.txt that the table uses, plus the
    /// five extra words. Embedded as literals; the workspace file is not read at test time.
    const APPROVED: [&str; 62] = [
        "YOUR STRIKE", "{n} left", "striking now", "STRIKES", "YOU", "OPPONENT", "STRIKE", "UNDO", "IS STRIKING",
        "WAITING FOR {name}", "YOUR PICK", "counterpick", "GAME {n}", "BAN · PICK", "won · {stage}",
        "banned {stage}", "picking now", "BAN", "WON HERE", "PICK", "LOCKED IN", "CHOOSING", "LOCK IN",
        "NEXT · LOSER PICKS", "if needed", "SET OVER", "{name} WINS", "CONTINUE", "CONNECTION", "set is paused",
        "DISCONNECTED", "RECONNECTING", "HOLD Z TO LEAVE", "leaving forfeits the set",
        "LOCK IN?", "confirm", "back", "COUNTING GAME {n}…", "SET UNDER REVIEW",
        "WAITING FOR RESULT", "DISC ART", "Continue on melee.rs", "Forfeit set?", "A Forfeit  B Back", "BO{n}",
        "1 · 2 · 1",
        "G{n}", "Not counted", "Set forfeited", "Result saved, sending later", "Result refused", "picked {stage}",
        "Set stage: {stage}", "Play it anyway", "Paused by organiser", "Changed by organiser",
        "Your opponent disconnected", "Time's up: random strike", "Time's up: random ban", "Time's up: random pick",
        "START", "Waiting for the site",
    ];

    #[test]
    fn approved_entries_are_exactly_the_owner_approved_text() {
        let mut seen = 0;
        for k in S::ALL {
            if approved(k) {
                assert!(APPROVED.contains(&s(k)), "{:?} is marked approved but {:?} is not approved wording", k, s(k));
                seen += 1;
            }
        }
        assert_eq!(seen, APPROVED.len());
        for t in APPROVED {
            assert!(S::ALL.iter().any(|&k| s(k) == t && approved(k)), "approved text {:?} is not an approved entry", t);
        }
    }

    #[test]
    fn placeholders_are_exactly_the_non_approved_keys() {
        let want = [S::PickDsr, S::PickNotYourTurn, S::PickNotInPool, S::PickStale, S::PickNotSent];
        assert_eq!(PLACEHOLDERS, &want[..]);
        for k in S::ALL {
            assert_eq!(approved(k), !PLACEHOLDERS.contains(&k), "{:?}", k);
        }
    }

    #[test]
    fn fill_replaces_the_one_slot() {
        assert_eq!(fill(S::Wins, "KESTREL").as_str(), "KESTREL WINS");
        assert_eq!(fill(S::WaitingFor, "MORROW").as_str(), "WAITING FOR MORROW");
        assert_eq!(fill(S::Left, "2").as_str(), "2 left");
        assert_eq!(fill(S::Game, "2").as_str(), "GAME 2");
        assert_eq!(fill(S::Won, "Dream Land").as_str(), "won · Dream Land");
        assert_eq!(fill(S::Banned, "Yoshi's Story").as_str(), "banned Yoshi's Story");
        assert_eq!(fill(S::CountingGame, "3").as_str(), "COUNTING GAME 3…");
        assert_eq!(fill(S::BestOf, "3").as_str(), "BO3");
        assert_eq!(fill(S::GameShort, "2").as_str(), "G2");
        assert_eq!(fill(S::PickedStage, "Battlefield").as_str(), "picked Battlefield");
        assert_eq!(fill(S::SetStage, "Yoshi's Story").as_str(), "Set stage: Yoshi's Story");
        assert_eq!(s(S::StrikeOrder), "1 · 2 · 1");
        assert_eq!(fill(S::Undo, "x").as_str(), "UNDO"); // no slot: unchanged
    }

    #[test]
    fn no_table_string_embeds_test_data() {
        for k in S::ALL {
            for bad in ["KESTREL", "MORROW", "Dream Land", "Yoshi", "Battlefield"] {
                assert!(!s(k).contains(bad), "{:?}", k);
            }
        }
    }

    #[test]
    fn test_data_names_are_not_keys() {
        for k in S::ALL {
            assert!(!format!("{:?}", k).to_uppercase().contains("KESTREL"));
            assert!(!format!("{:?}", k).to_uppercase().contains("MORROW"));
        }
    }
}
