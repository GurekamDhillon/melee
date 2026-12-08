//! Set-flow screens: which screens a set's flow shows (task 1 of the set-flow screens plan). Pure logic.
//! Every player-facing word comes from [`super::setflow_strings`].

#![allow(dead_code)]

use super::slippi_css::*;
use super::slippi_online as so;
use super::slippi_proc::*;
pub use super::setflow_strings::{s, S};

/// Which flow the online select is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flow {
    /// Plain Direct, the queue select, or no set: the existing text panel.
    #[default]
    Off,
    /// A bracket set with the guided procedure: the stage board.
    Guided,
    /// A ladder set (random stage) or a bracket set without a procedure.
    Ladder,
    /// A bracket set on the fallback (the set page picks).
    Fallback,
    /// A bracket set whose procedure has not started.
    Pending,
}

/// The screens each flow draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Screens {
    pub board: bool,
    pub strip: bool,
    pub stamps: bool,
    pub cards: bool,
    pub panel: bool,
    pub plate: bool,
    pub text_panel: bool,
}

pub fn flow_of(o: &Online, lad: &Ladder, p: &Proc, prev: Flow) -> Flow {
    if !lad.on {
        return Flow::Off;
    }
    // the set-over and the post-match rejoin run on the ranked select, so this comes before the MODE_RANKED check
    if (lad.phase == LP_OVER || lad.phase == LP_REJOIN) && prev != Flow::Off {
        return prev;
    }
    if o.mode == so::MODE_RANKED || !lad.mid_set {
        return Flow::Off;
    }
    if lad.random_stage {
        return Flow::Ladder;
    }
    match p.front {
        PF_GUIDED => Flow::Guided,
        PF_FALLBACK => Flow::Fallback,
        PF_PENDING => Flow::Pending,
        // a bracket set without a procedure: the game owns the lock-in
        _ => Flow::Ladder,
    }
}

pub fn screens(f: Flow) -> Screens {
    let d = Screens::default();
    match f {
        Flow::Off => Screens { text_panel: true, ..d },
        Flow::Guided => Screens { board: true, strip: true, stamps: true, cards: true, panel: true, ..d },
        Flow::Ladder => Screens { strip: true, stamps: true, cards: true, panel: true, ..d },
        Flow::Fallback => Screens { strip: true, plate: true, panel: true, ..d },
        Flow::Pending => Screens { strip: true, panel: true, ..d },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn online() -> Online { Online::default() }

    #[test] fn every_string_is_set() { for k in S::ALL { assert!(!s(k).is_empty(), "{k:?}"); } }
    #[test] fn flow_mapping() {
        let set = Ladder { on: true, mid_set: true, ..Default::default() };
        let direct = Online { mode: so::MODE_DIRECT, conn: CONN_SUCCESS, ..online() };
        let g = Proc { front: PF_GUIDED, ..Default::default() };
        assert_eq!(flow_of(&direct, &set, &g, Flow::Off), Flow::Guided);
        assert_eq!(flow_of(&direct, &Ladder { random_stage: true, ..set }, &Proc::default(), Flow::Off), Flow::Ladder);
        assert_eq!(flow_of(&direct, &set, &Proc { front: PF_FALLBACK, ..g }, Flow::Off), Flow::Fallback);
        assert_eq!(flow_of(&direct, &set, &Proc { front: PF_PENDING, ..g }, Flow::Off), Flow::Pending);
        assert_eq!(flow_of(&direct, &Ladder::default(), &Proc::default(), Flow::Off), Flow::Off, "plain Direct unchanged");
        let queue = Online { mode: so::MODE_RANKED, ..direct.clone() };
        assert_eq!(flow_of(&queue, &Ladder { on: true, ..Default::default() }, &Proc::default(), Flow::Off), Flow::Off, "queue select unchanged");
        // LP_OVER / LP_REJOIN keep the set's flow (mid_set may be false by then)
        let over = Ladder { on: true, phase: LP_OVER, ..Default::default() };
        assert_eq!(flow_of(&direct, &over, &Proc::default(), Flow::Guided), Flow::Guided);
        // the set-over and post-match rejoin run on the ranked select (ladder_ranked.rs:800/835 `sc::begin(MODE_RANKED)`)
        assert_eq!(flow_of(&queue, &over, &Proc::default(), Flow::Guided), Flow::Guided, "latched before the MODE_RANKED check");
        assert_eq!(flow_of(&queue, &Ladder { phase: LP_REJOIN, ..over }, &Proc::default(), Flow::Ladder), Flow::Ladder);
    }
    #[test] fn screens_per_flow() {
        let g = screens(Flow::Guided);
        assert!(g.board && g.strip && g.stamps && g.cards && g.panel && !g.plate && !g.text_panel);
        let l = screens(Flow::Ladder);
        assert!(!l.board && l.strip && l.stamps && l.cards && l.panel && !l.text_panel);
        let f = screens(Flow::Fallback);
        assert!(!f.board && f.strip && f.plate && f.panel && !f.stamps && !f.text_panel);
        let p = screens(Flow::Pending);
        assert!(!p.board && p.strip && p.panel && !p.text_panel);
        assert_eq!(screens(Flow::Off), Screens { text_panel: true, ..Screens::default() });
    }
}
