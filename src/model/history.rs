//! Undo and redo.

use super::*;

/// Snapshot-based undo history.
#[derive(Default)]
pub struct History {
    pub(super) undo: std::collections::VecDeque<Project>,
    pub(super) redo: Vec<Project>,
}

impl History {
    pub fn push(&mut self, before: Project) {
        if self.undo.back() == Some(&before) {
            return;
        }
        self.undo.push_back(before);
        if self.undo.len() > 200 {
            self.undo.pop_front();
        }
        self.redo.clear();
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo(&mut self, current: &mut Project) -> bool {
        if let Some(p) = self.undo.pop_back() {
            self.redo.push(std::mem::replace(current, p));
            true
        } else {
            false
        }
    }
    pub fn redo(&mut self, current: &mut Project) -> bool {
        if let Some(p) = self.redo.pop() {
            self.undo.push_back(std::mem::replace(current, p));
            true
        } else {
            false
        }
    }
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}
