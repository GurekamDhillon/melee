//! port: the Nucleus page's Sort and filter page (Y on the list): what its rows say and do; mnrows.rs is the page. A on the
//! last row clears everything, B or Start goes back to the list.
#![allow(static_mut_refs, clippy::missing_safety_doc)]

use super::menu_rows::NUCLEUS_SEL;
use super::mnnucleus::reopen;
use super::mnrows::{self, next, Head, Key, Line, Screen, Then};
use super::nucleus_page::{fit, PageQuery, Sort, Tab, CAN_INSTALL, FIGHTERS, TABS};
use std::sync::Arc;

const OPTION_ROWS: usize = 4;
const SORT: usize = 0;
const FIGHTER: usize = 1;
const SHOW: usize = 2;
const CLEAR: usize = 3;
const LABELS: [&str; OPTION_ROWS] = ["Sort", "Fighter", "Show", "Clear all"];
const SORTS: [(Sort, &str); 5] =
    [(Sort::Updated, "Recently updated"), (Sort::Newest, "Newest"), (Sort::Downloads, "Most downloaded"), (Sort::Likes, "Most liked"), (Sort::Title, "Title")];

/// `at` moved by `dir` places round a ring of `n`.
fn turn(at: usize, dir: i32, n: usize) -> usize {
    (at as i32 + dir.signum()).rem_euclid(n as i32) as usize
}

/// Left or right on a row; wraps. False: nothing changed.
pub fn change(q: &mut PageQuery, row: usize, dir: i32) -> bool {
    if dir == 0 || greyed(q, row) {
        return false;
    }
    match row {
        SORT => q.sort = SORTS[turn(SORTS.iter().position(|s| s.0 == q.sort).unwrap_or(0), dir, SORTS.len())].0,
        FIGHTER => {
            // Any, then the fighters by name
            let mut ring: std::vec::Vec<Option<u8>> = (0..FIGHTERS.len() as u8).map(Some).collect();
            ring.sort_by_key(|f| FIGHTERS[f.unwrap() as usize]);
            ring.insert(0, None);
            q.fighter = ring[turn(ring.iter().position(|f| *f == q.fighter).unwrap_or(0), dir, ring.len())];
        }
        SHOW => q.can_install = !q.can_install,
        _ => return false,
    }
    true
}

/// What a row reads.
pub fn value(q: &PageQuery, row: usize) -> String {
    match row {
        SORT => SORTS.iter().find(|s| s.0 == q.sort).map_or("", |s| s.1).into(),
        FIGHTER => q.fighter.and_then(|f| FIGHTERS.get(f as usize)).map_or("Any".into(), |f| fit(f, 24)),
        SHOW => if q.can_install { CAN_INSTALL } else { "Everything" }.into(),
        _ => String::new(),
    }
}

/// A row that means nothing on this category: greyed and stepped over.
fn greyed(q: &PageQuery, row: usize) -> bool {
    match row {
        FIGHTER => !q.takes_fighter(),
        SORT | SHOW => q.local(),
        _ => false,
    }
}

/// The description bar's line for a row.
fn about(q: &PageQuery, row: usize) -> &'static str {
    match row {
        SORT => "Choose the list's order.",
        FIGHTER => "List one fighter's mods.",
        SHOW if q.can_install => "List only mods that can be installed.",
        SHOW => "List every mod.",
        _ => "Press A to clear the search and all filters.",
    }
}

fn lines(q: &PageQuery) -> Vec<Line> {
    (0..OPTION_ROWS).map(|i| Line { key: i.to_string(), label: LABELS[i].into(), value: value(q, i), step: i != CLEAR, off: greyed(q, i), help: about(q, i).into() }).collect()
}

fn next_row(q: &PageQuery, row: usize, dir: i32) -> usize {
    next(&lines(q), row, dir)
}

/// What the page changes.
static mut QUERY: PageQuery = PageQuery { tab: Tab::All, sort: Sort::Updated, fighter: None, can_install: false, text: String::new() };

static SCREEN: Screen = Screen {
    name: "nucleus options",
    light: NUCLEUS_SEL,
    shown: OPTION_ROWS,
    head: || Head::Words("Sort and filter".into(), TABS.iter().find(|t| t.0 == unsafe { QUERY.tab }).map_or("", |t| t.1).into()),
    lines: || Arc::new(lines(unsafe { &QUERY })),
    press,
    // 12: the rows' way out, before the list comes back
    back: Some(|| unsafe { reopen(QUERY.clone(), 12) }),
};

unsafe fn press(key: Key, line: &Line) -> Then {
    match key {
        Key::Side(dir) => _ = change(&mut QUERY, line.key.parse().unwrap_or(CLEAR), dir),
        _ => QUERY.clear(),
    }
    Then::Stay
}

pub unsafe fn open(q: &PageQuery) {
    QUERY = q.clone();
    mnrows::open(&SCREEN, next_row(q, CLEAR, 1), 0);
}

#[cfg(test)]
mod tests {
    use super::super::nucleus_page::Tab;
    use super::*;

    #[test]
    fn sort_cycles() {
        let mut q = PageQuery::default();
        let mut seen = vec![];
        for _ in 0..5 {
            assert!(change(&mut q, SORT, 1));
            seen.push(q.sort);
        }
        assert_eq!(seen, [Sort::Newest, Sort::Downloads, Sort::Likes, Sort::Title, Sort::Updated]);
        assert!(change(&mut q, SORT, -1));
        assert_eq!(q.sort, Sort::Title);
        assert!(!change(&mut q, SORT, 0));
    }

    #[test]
    fn fighter_cycles() {
        let mut names = FIGHTERS.to_vec();
        names.sort();
        let mut q = PageQuery::default();
        for n in &names {
            assert!(change(&mut q, FIGHTER, 1));
            assert_eq!(FIGHTERS[q.fighter.unwrap() as usize], *n);
        }
        assert!(change(&mut q, FIGHTER, 1));
        assert_eq!(q.fighter, None);
        assert!(change(&mut q, FIGHTER, -1));
        assert_eq!(FIGHTERS[q.fighter.unwrap() as usize], names[26]);
    }

    #[test]
    fn show_toggles() {
        let mut q = PageQuery::default();
        for dir in [1, 1, -1, -1] {
            let was = q.can_install;
            assert!(change(&mut q, SHOW, dir));
            assert_eq!(q.can_install, !was);
        }
        assert_eq!(value(&q, SHOW), "Everything");
        q.can_install = true;
        assert_eq!(value(&q, SHOW), "Can be installed");
    }

    #[test]
    fn clear_all() {
        let mut q = PageQuery { tab: Tab::Effects, sort: Sort::Likes, fighter: Some(1), can_install: true, text: "fox".into() };
        let was = q.clone();
        assert!(!change(&mut q, CLEAR, 1) && !change(&mut q, CLEAR, -1));
        assert_eq!(q, was);
        q.clear();
        assert_eq!(q, PageQuery { tab: Tab::Effects, ..PageQuery::default() });
    }

    #[test]
    fn values() {
        let mut q = PageQuery::default();
        for want in ["Recently updated", "Newest", "Most downloaded", "Most liked", "Title"] {
            assert_eq!(value(&q, SORT), want);
            change(&mut q, SORT, 1);
        }
        assert_eq!(value(&q, FIGHTER), "Any");
        q.fighter = Some(1);
        assert_eq!(value(&q, FIGHTER), "Fox");
        assert_eq!(value(&q, CLEAR), "");
    }

    /// Fighter means nothing to stages, menus and music: it keeps its value, cannot change and is stepped over.
    #[test]
    fn fighter_is_skipped_where_it_means_nothing() {
        for (tab, _) in TABS {
            let mut q = PageQuery { tab, fighter: Some(1), ..PageQuery::default() };
            let on = matches!(tab, Tab::All | Tab::Fighters | Tab::Effects);
            assert_eq!(change(&mut q, FIGHTER, 1), on);
            assert_eq!(q.fighter == Some(1), !on);
            if q.local() {
                // nothing to choose here but the search's end
                assert!(!change(&mut q, SORT, 1) && !change(&mut q, SHOW, 1) && next_row(&q, CLEAR, 1) == CLEAR && next_row(&q, CLEAR, -1) == CLEAR);
                continue;
            }
            assert_eq!(next_row(&q, SORT, 1), if on { FIGHTER } else { SHOW });
            assert_eq!(next_row(&q, SHOW, -1), if on { FIGHTER } else { SORT });
            assert_eq!((next_row(&q, CLEAR, 1), next_row(&q, SORT, -1)), (SORT, CLEAR));
        }
    }
}
