//! Undo and redo of whole looks.
use std::vec::Vec;

const STEPS: usize = 64;

pub(super) struct History<T> {
    undo: Vec<T>,
    redo: Vec<T>,
    row: Option<usize>,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), row: None }
    }
}

impl<T: PartialEq> History<T> {
    /// Before a change: how things are. A menu's `row` that is stepped again and again is one step.
    pub fn mark(&mut self, was: T, row: Option<usize>) {
        if row.is_some() && row == self.row {
            return;
        }
        self.row = row;
        self.redo.clear();
        self.undo.push(was);
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
    }

    /// The menu is closed: its rows are new steps the next time.
    pub fn settle(&mut self) {
        self.row = None;
    }

    /// Drop the last step if it leads to nothing new.
    pub fn forget(&mut self, now: &T) {
        if self.undo.last() == Some(now) {
            self.undo.pop();
        }
    }

    pub fn undo(&mut self, now: T) -> Option<T> {
        self.settle();
        let was = self.undo.pop()?;
        self.redo.push(now);
        Some(was)
    }

    pub fn redo(&mut self, now: T) -> Option<T> {
        self.settle();
        let next = self.redo.pop()?;
        self.undo.push(now);
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_one_step_and_redo_ends_at_a_change() {
        let mut h = History::default();
        h.mark(0, None);
        (1..5).for_each(|v| h.mark(v, Some(2)));
        assert_eq!(h.undo(5), Some(1));
        assert_eq!(h.undo(1), Some(0));
        assert_eq!(h.undo(0), None);
        assert_eq!(h.redo(0), Some(1));
        h.mark(1, None);
        assert_eq!(h.redo(9), None);
        h.forget(&1);
        assert_eq!(h.undo(9), Some(0));
        (0..100).for_each(|v| h.mark(v, None));
        assert_eq!((0..).take_while(|_| h.undo(0).is_some()).count(), STEPS);
    }
}
