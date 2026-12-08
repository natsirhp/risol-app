//! Snapshot-based undo/redo stack.
//!
//! Before every change the editor stores a copy of the document. Diagrams are
//! small, so whole-document snapshots are cheap and can never get out of sync
//! with the model (unlike hand-written inverse commands).

/// Undo/redo history over states of type `T`.
#[derive(Debug, Clone)]
pub struct History<T: Clone> {
    undo: Vec<T>,
    redo: Vec<T>,
    limit: usize,
    /// Tag of the last merged checkpoint, so continuous edits (dragging a
    /// slider, typing) become a single undo step.
    merge_tag: Option<String>,
}

impl<T: Clone> Default for History<T> {
    fn default() -> Self {
        Self::new(200)
    }
}

impl<T: Clone> History<T> {
    /// A history keeping at most `limit` undo steps.
    pub fn new(limit: usize) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), limit: limit.max(1), merge_tag: None }
    }

    /// Record `state` (the state *before* a change). Clears the redo stack.
    pub fn checkpoint(&mut self, state: &T) {
        self.undo.push(state.clone());
        if self.undo.len() > self.limit {
            let extra = self.undo.len() - self.limit;
            self.undo.drain(0..extra);
        }
        self.redo.clear();
        self.merge_tag = None;
    }

    /// Like [`checkpoint`](Self::checkpoint), but consecutive calls with the
    /// same tag only record the first one. Returns whether a step was added.
    pub fn checkpoint_merged(&mut self, state: &T, tag: &str) -> bool {
        if self.merge_tag.as_deref() == Some(tag) {
            return false;
        }
        self.checkpoint(state);
        self.merge_tag = Some(tag.to_string());
        true
    }

    /// End the current merge run, so the next merged checkpoint is a new step.
    pub fn break_merge(&mut self) {
        self.merge_tag = None;
    }

    /// Step back: `current` is replaced by the previous state. Returns false
    /// when there is nothing to undo.
    pub fn undo(&mut self, current: &mut T) -> bool {
        match self.undo.pop() {
            Some(prev) => {
                let now = std::mem::replace(current, prev);
                self.redo.push(now);
                self.merge_tag = None;
                true
            }
            None => false,
        }
    }

    /// Step forward again after an undo.
    pub fn redo(&mut self, current: &mut T) -> bool {
        match self.redo.pop() {
            Some(next) => {
                let now = std::mem::replace(current, next);
                self.undo.push(now);
                self.merge_tag = None;
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Forget everything (e.g. after opening another file).
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.merge_tag = None;
    }

    /// Drop the most recent checkpoint (used when an action turned out to
    /// change nothing).
    pub fn discard_last(&mut self) {
        self.undo.pop();
        self.merge_tag = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_and_redo_restore_states() {
        let mut h = History::new(10);
        let mut v = 1;
        h.checkpoint(&v);
        v = 2;
        h.checkpoint(&v);
        v = 3;
        assert!(h.undo(&mut v));
        assert_eq!(v, 2);
        assert!(h.undo(&mut v));
        assert_eq!(v, 1);
        assert!(!h.undo(&mut v));
        assert_eq!(v, 1);
        assert!(h.redo(&mut v));
        assert_eq!(v, 2);
        assert!(h.redo(&mut v));
        assert_eq!(v, 3);
        assert!(!h.redo(&mut v));
    }

    #[test]
    fn new_change_clears_redo() {
        let mut h = History::new(10);
        let mut v = 1;
        h.checkpoint(&v);
        v = 2;
        h.undo(&mut v);
        assert!(h.can_redo());
        h.checkpoint(&v);
        assert!(!h.can_redo());
    }

    #[test]
    fn limit_drops_oldest() {
        let mut h = History::new(3);
        let mut v = 0;
        for i in 1..=5 {
            h.checkpoint(&v);
            v = i;
        }
        assert_eq!(h.undo_len(), 3);
        while h.undo(&mut v) {}
        assert_eq!(v, 2);
    }

    #[test]
    fn merged_checkpoints_form_one_step() {
        let mut h = History::new(10);
        let mut v = 0;
        assert!(h.checkpoint_merged(&v, "slider"));
        v = 1;
        assert!(!h.checkpoint_merged(&v, "slider"));
        v = 2;
        assert_eq!(h.undo_len(), 1);
        h.break_merge();
        assert!(h.checkpoint_merged(&v, "slider"));
        v = 3;
        assert_eq!(h.undo_len(), 2);
        h.undo(&mut v);
        assert_eq!(v, 2);
        h.undo(&mut v);
        assert_eq!(v, 0);
    }

    #[test]
    fn different_tags_do_not_merge() {
        let mut h = History::new(10);
        let v = 0;
        h.checkpoint_merged(&v, "a");
        h.checkpoint_merged(&v, "b");
        assert_eq!(h.undo_len(), 2);
    }

    #[test]
    fn clear_and_discard() {
        let mut h = History::new(10);
        h.checkpoint(&1);
        h.checkpoint(&2);
        h.discard_last();
        assert_eq!(h.undo_len(), 1);
        h.clear();
        assert!(!h.can_undo() && !h.can_redo());
    }
}
