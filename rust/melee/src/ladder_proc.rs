//! A bracket set's procedure: the state, its parser and the pure helpers moved to the `melee_ladder` crate
//! (`melee_ladder::procedure`, shared with the melee.rs plugin) and are re-exported here at their old path. What stays
//! is the select's side: the procedure cell (`slippi_proc::Proc`) and its notes.
pub use melee_ladder::procedure::*;

/// The select's procedure cell from the site's state (pure, tested; plan G3): one tile per online stage in
/// `ONLINE_STAGES` order (a stage the state does not list is out of the pool). `front` is the caller's (`PF_*`);
/// the host-kept parts (the request, the note, the declared colour, B8) are left at their defaults.
pub fn to_cell(st: &ProcState, front: u8, name: &str, now: i64) -> melee_modes::tu::slippi_proc::Proc {
    use melee_modes::tu::slippi_css::ONLINE_STAGES;
    use melee_modes::tu::slippi_proc as sp;
    let mut p = sp::Proc { front, name: name.into(), rev: st.rev, set: st.set_id, missed: st.missed, ..Default::default() };
    p.phase = match st.phase {
        Phase::Procedure => sp::PH_PROCEDURE,
        Phase::Ready => sp::PH_READY,
        Phase::Playing => sp::PH_PLAYING,
        Phase::RejoinWait => sp::PH_REJOIN,
        Phase::Review => sp::PH_REVIEW,
        Phase::Done => sp::PH_DONE,
    };
    p.game_no = st.game_no;
    p.best_of = st.best_of;
    p.score = st.score;
    if let Some(s) = st.step {
        p.step = match s.kind {
            _ if s.who == Who::Site => sp::PS_SITE,
            StepKind::Character => sp::PS_CHAR,
            StepKind::Strike => sp::PS_STRIKE,
            StepKind::Ban => sp::PS_BAN,
            StepKind::Pick => sp::PS_PICK,
            StepKind::Coin | StepKind::RandomStage => sp::PS_SITE,
            StepKind::Unknown => sp::PS_OTHER,
        };
        p.left = s.left;
        p.secs = if st.paused.is_some() || s.deadline == 0 { -1 } else { (s.deadline - now).clamp(0, 5999) as i16 };
    } else {
        p.secs = -1;
    }
    p.mine = st.my_turn().is_some();
    for (i, &id) in ONLINE_STAGES.iter().enumerate() {
        let t = st.stages.iter().find(|s| s.id == id);
        p.stages[i] = sp::StageTile {
            id,
            look: match t.map(|t| t.cell) {
                None | Some(Cell::OutOfPool) => sp::TL_OUT,
                Some(Cell::Open) => sp::TL_OPEN,
                Some(Cell::Struck) => sp::TL_STRUCK,
                Some(Cell::Banned) => sp::TL_BANNED,
                Some(Cell::WonHere) => sp::TL_WON,
                Some(Cell::Chosen) => sp::TL_CHOSEN,
            },
            by_me: t.is_some_and(|t| t.by == Some(By::Me)),
            by_org: t.is_some_and(|t| t.by == Some(By::Organiser)),
        };
    }
    p.chosen = st.chosen_stage;
    p.my_char = st.my_char();
    p.my_timed_out = st.chars[0] == Char::TimedOut;
    p.opp_char = match st.chars[1] {
        Char::Id(c) => Some(c),
        _ => None,
    };
    p.coin_mine = st.first_mover_me;
    // no clock from the site: -1, never 0 (0:00 read as the wait running out; the panel shows the game's re-dial)
    p.rejoin_secs = -1;
    if let Some((until, me)) = st.rejoin {
        p.rejoin_secs = (until - now).clamp(0, 5999) as i16;
        p.rejoin_me = me;
    }
    p.paused_org = st.paused == Some(true);
    let link = st.web_url.trim_start_matches("https://").trim_start_matches("http://");
    p.link = link.into();
    p
}

/// The note a new state brings (pure, tested; plan G8): the site played a timed-out turn (`last_auto` changed, or a
/// side's missed count went up), or an organiser changed the set. `(note, this player's)`.
pub fn note_of(prev: Option<&ProcState>, st: &ProcState) -> Option<(u8, bool)> {
    use melee_modes::tu::slippi_proc as sp;
    let prev = prev.filter(|p| p.set_id == st.set_id)?;
    if prev.rev == st.rev {
        return None;
    }
    let missed_up = st.missed[0] > prev.missed[0] || st.missed[1] > prev.missed[1];
    if let Some((k, me)) = st.last_auto {
        if missed_up || prev.last_auto != st.last_auto {
            let n = match k {
                StepKind::Strike => sp::N_AUTO_STRIKE,
                StepKind::Ban => sp::N_AUTO_BAN,
                StepKind::Pick => sp::N_AUTO_PICK,
                _ => return None,
            };
            return Some((n, me));
        }
    }
    if st.by_organiser {
        return Some((sp::N_ORG_CHANGE, false));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_ladder::json::Json;

    const DOC: &str = SAMPLE_STATE;

    fn p(s: &str) -> ProcState {
        parse(&Json::parse(s).expect("json")).expect("a state")
    }

    #[test]
    fn cell_mapping() {
        use melee_modes::tu::slippi_proc as sp;
        let s = p(DOC);
        let c = to_cell(&s, sp::PF_GUIDED, "Zest", 1765119983);
        let ids: Vec<u16> = c.stages.iter().map(|t| t.id).collect();
        assert_eq!(ids, melee_modes::tu::slippi_css::ONLINE_STAGES.to_vec());
        assert_eq!(c.stages[0], sp::StageTile { id: 2, look: sp::TL_BANNED, by_me: false, by_org: false });
        assert_eq!(c.stages[2].look, sp::TL_WON);
        assert_eq!((c.step, c.mine, c.left, c.secs, c.phase, c.game_no, c.score), (sp::PS_PICK, true, 1, 17, sp::PH_PROCEDURE, 2, [1, 0]));
        assert_eq!(c.link.as_str(), "example.org/ladder/sets/812");
        assert_eq!((c.set, c.missed), (812, s.missed), "the set id and missed turns reach the cell");
        let rj = p(r#"{"set_id":5,"rev":7,"phase":"rejoin_wait","missed":{"me":2,"opponent":1}}"#);
        assert_eq!((to_cell(&rj, sp::PF_GUIDED, "", 0).set, to_cell(&rj, sp::PF_GUIDED, "", 0).missed), (5, [2, 1]));
        // Task 14: a rejoin wait with no `rejoin` clock from the site: none (-1), not 0:00 (the panel shows the re-dial)
        assert_eq!(to_cell(&rj, sp::PF_GUIDED, "", 0).rejoin_secs, -1);
        let rjc = p(r#"{"set_id":5,"rev":7,"phase":"rejoin_wait","rejoin":{"until":130,"side":"opponent"}}"#);
        assert_eq!(to_cell(&rjc, sp::PF_GUIDED, "", 100).rejoin_secs, 30);
        assert_eq!(c, to_cell(&s, sp::PF_GUIDED, "Zest", 1765119983), "stable");
        // a stage the state does not list is out of the pool
        let few = p(r#"{"set_id":5,"rev":1,"phase":"procedure","stages":[{"id":31,"state":"open"}]}"#);
        let c = to_cell(&few, sp::PF_GUIDED, "", 0);
        assert_eq!(c.stages.iter().filter(|t| t.look == sp::TL_OUT).count(), 5);
        assert_eq!(c.secs, -1, "no step: no clock");
        let site = p(r#"{"set_id":5,"rev":1,"phase":"procedure","step":{"kind":"coin","who":"site","left":1}}"#);
        assert_eq!(to_cell(&site, sp::PF_GUIDED, "", 0).step, sp::PS_SITE);
        let paused = p(r#"{"set_id":5,"rev":1,"phase":"procedure","paused":{"by":"organiser"},"step":{"kind":"strike","who":"me","left":1,"deadline":100}}"#);
        let c = to_cell(&paused, sp::PF_GUIDED, "", 50);
        assert_eq!((c.secs, c.paused_org), (-1, true), "the clock is stopped");
    }

    #[test]
    fn notes() {
        use melee_modes::tu::slippi_proc as sp;
        let a = p(r#"{"set_id":5,"rev":3,"phase":"procedure","missed":{"me":0,"opponent":0}}"#);
        let b = p(r#"{"set_id":5,"rev":4,"phase":"procedure","missed":{"me":0,"opponent":1},"last_auto":{"kind":"strike","who":"opponent"}}"#);
        assert_eq!(note_of(Some(&a), &b), Some((sp::N_AUTO_STRIKE, false)));
        assert_eq!(note_of(Some(&b), &b), None, "the same revision: shown once");
        // the same kind again by the same side: the missed count says it is a new one
        let c = p(r#"{"set_id":5,"rev":5,"phase":"procedure","missed":{"me":0,"opponent":2},"last_auto":{"kind":"strike","who":"opponent"}}"#);
        assert_eq!(note_of(Some(&b), &c), Some((sp::N_AUTO_STRIKE, false)));
        let d = p(r#"{"set_id":5,"rev":6,"phase":"procedure","missed":{"me":0,"opponent":0},"last_auto":{"kind":"strike","who":"opponent"}}"#);
        assert_eq!(note_of(Some(&c), &d), None, "a real move resets the count: no new note");
        let o = p(r#"{"set_id":5,"rev":7,"phase":"procedure","by_organiser":true}"#);
        assert_eq!(note_of(Some(&d), &o), Some((sp::N_ORG_CHANGE, false)));
        assert_eq!(note_of(None, &o), None);
    }
}
