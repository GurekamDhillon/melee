//! The one place for the set-flow screens' player-facing wording. The owner approved the wording on Dec 8
//! (`menu/out_setflow/strings.txt`, plus LOCK IN? / confirm / back / COUNTING GAME {n}… / SET UNDER REVIEW). Every
//! key not in `PLACEHOLDERS` is approved; a new string is a placeholder (add it to `PLACEHOLDERS`) until the owner
//! approves it. `approved(k)` reads that status. `CountingGame` is the one templated entry: the caller replaces
//! `{n}`. The A and B button letters are drawn as key caps (`nodes::key_cap`), not as glyphs the fonts lack. No
//! UNLOCK: the confirm step replaced it. The names in WaitingFor / Wins are the approved mockups' invented tags.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum S {
    YourStrike, Left, StrikingNow, Strikes, You, Opponent, Strike, Undo, IsStriking, WaitingFor, YourPick,
    Counterpick, Game, BanPick, Won, Banned, PickingNow, Ban, WonHere, Pick, LockedIn, Choosing, LockIn, LockInQ,
    Confirm, Back, CountingGame, SetUnderReview, NextLoserPicks, IfNeeded, SetOver, Wins, Continue, Connection,
    SetPaused, Disconnected, Reconnecting, HoldZToLeave, LeavingForfeits, WaitingForResult, DiscArt, ContinueOnSite,
    ForfeitSet, AForfeitBBack,
}

impl S {
    pub const ALL: [S; 44] = [
        S::YourStrike, S::Left, S::StrikingNow, S::Strikes, S::You, S::Opponent, S::Strike, S::Undo, S::IsStriking,
        S::WaitingFor, S::YourPick, S::Counterpick, S::Game, S::BanPick, S::Won, S::Banned, S::PickingNow, S::Ban,
        S::WonHere, S::Pick, S::LockedIn, S::Choosing, S::LockIn, S::LockInQ, S::Confirm, S::Back, S::CountingGame,
        S::SetUnderReview, S::NextLoserPicks, S::IfNeeded, S::SetOver, S::Wins, S::Continue, S::Connection,
        S::SetPaused, S::Disconnected, S::Reconnecting, S::HoldZToLeave, S::LeavingForfeits, S::WaitingForResult,
        S::DiscArt, S::ContinueOnSite, S::ForfeitSet, S::AForfeitBBack,
    ];
}

const TABLE: [(S, &str); 44] = [
    (S::YourStrike, "YOUR STRIKE"),
    (S::Left, "1 left"),
    (S::StrikingNow, "striking now"),
    (S::Strikes, "STRIKES"),
    (S::You, "YOU"),
    (S::Opponent, "OPPONENT"),
    (S::Strike, "STRIKE"),
    (S::Undo, "UNDO"),
    (S::IsStriking, "IS STRIKING"),
    (S::WaitingFor, "WAITING FOR MORROW"),
    (S::YourPick, "YOUR PICK"),
    (S::Counterpick, "counterpick"),
    (S::Game, "GAME 2"),
    (S::BanPick, "BAN · PICK"),
    (S::Won, "won · Dream Land"),
    (S::Banned, "banned Yoshi's Story"),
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
    (S::Wins, "KESTREL WINS"),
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
];

/// Entries the owner has not yet approved.
pub const PLACEHOLDERS: &[S] = &[S::WaitingForResult, S::DiscArt, S::ContinueOnSite, S::ForfeitSet, S::AForfeitBBack];

pub fn approved(k: S) -> bool {
    !PLACEHOLDERS.contains(&k)
}

pub fn s(k: S) -> &'static str {
    TABLE.iter().find(|(x, _)| *x == k).map(|(_, t)| *t).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The owner-approved wording (Dec 8): every line of menu/out_setflow/strings.txt that the table uses, plus the
    /// five extra words. Embedded as literals; the workspace file is not read at test time.
    const APPROVED: [&str; 39] = [
        "YOUR STRIKE", "1 left", "striking now", "STRIKES", "YOU", "OPPONENT", "STRIKE", "UNDO", "IS STRIKING",
        "WAITING FOR MORROW", "YOUR PICK", "counterpick", "GAME 2", "BAN · PICK", "won · Dream Land",
        "banned Yoshi's Story", "picking now", "BAN", "WON HERE", "PICK", "LOCKED IN", "CHOOSING", "LOCK IN",
        "NEXT · LOSER PICKS", "if needed", "SET OVER", "KESTREL WINS", "CONTINUE", "CONNECTION", "set is paused",
        "DISCONNECTED", "RECONNECTING", "HOLD Z TO LEAVE", "leaving forfeits the set",
        "LOCK IN?", "confirm", "back", "COUNTING GAME {n}…", "SET UNDER REVIEW",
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
        let want = [S::WaitingForResult, S::DiscArt, S::ContinueOnSite, S::ForfeitSet, S::AForfeitBBack];
        assert_eq!(PLACEHOLDERS, &want[..]);
        for k in S::ALL {
            assert_eq!(approved(k), !PLACEHOLDERS.contains(&k), "{:?}", k);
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
