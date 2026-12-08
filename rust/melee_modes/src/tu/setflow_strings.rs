//! The one place for the set-flow screens' player-facing wording. Every word here is a placeholder awaiting the
//! owner's approval (`menu/out_setflow/strings.txt`, plus the coordinator's Dec 8 words for the confirm plate:
//! LOCK IN? / confirm / back). `CountingGame` is the one templated entry: the caller replaces `{n}`. The A and B
//! button letters are drawn as key caps (`nodes::key_cap`), not as glyphs the fonts lack. No UNLOCK: the confirm
//! step replaced it.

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

pub fn s(k: S) -> &'static str {
    TABLE.iter().find(|(x, _)| *x == k).map(|(_, t)| *t).unwrap_or("")
}
