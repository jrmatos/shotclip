//! Undo/redo as snapshots of the item list (items are tiny next to the image).

use std::time::{Duration, Instant};

use super::Item;

#[derive(Default)]
pub struct History {
    undo: Vec<Vec<Item>>,
    redo: Vec<Vec<Item>>,
    /// Last coalescing tag, so a slider drag or a burst of restyles is one undo step.
    last: Option<(u64, Instant)>,
}

const COALESCE: Duration = Duration::from_millis(800);
const LIMIT: usize = 200;

impl History {
    /// Record `items` as the state to return to before a mutation.
    pub fn checkpoint(&mut self, items: &[Item]) {
        self.last = None;
        self.push(items);
    }

    /// Like `checkpoint`, but merged with the previous call if it had the same `tag` recently.
    pub fn checkpoint_coalesced(&mut self, items: &[Item], tag: u64) {
        let now = Instant::now();
        if let Some((t, at)) = self.last
            && t == tag
            && now - at < COALESCE
        {
            self.last = Some((tag, now));
            return;
        }
        self.push(items);
        self.last = Some((tag, now));
    }

    fn push(&mut self, items: &[Item]) {
        self.undo.push(items.to_vec());
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Drop the last checkpoint (the mutation turned out to be a no-op).
    pub fn discard_last(&mut self) {
        self.undo.pop();
        self.last = None;
    }

    pub fn undo(&mut self, current: &mut Vec<Item>) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(current, prev));
        self.last = None;
        true
    }

    pub fn redo(&mut self, current: &mut Vec<Item>) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(current, next));
        self.last = None;
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotate::{Shape, Style, pt};

    fn item(id: u32) -> Item {
        Item {
            id,
            shape: Shape::Line {
                from: pt(0.0, 0.0),
                to: pt(1.0, 1.0),
            },
            style: Style::default(),
        }
    }

    #[test]
    fn undo_redo_roundtrip() {
        let mut h = History::default();
        let mut items = vec![];
        h.checkpoint(&items);
        items.push(item(1));
        h.checkpoint(&items);
        items.push(item(2));
        assert!(h.undo(&mut items));
        assert_eq!(items.len(), 1);
        assert!(h.undo(&mut items));
        assert!(items.is_empty());
        assert!(!h.undo(&mut items));
        assert!(h.redo(&mut items));
        assert!(h.redo(&mut items));
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn coalesces_same_tag() {
        let mut h = History::default();
        let mut items = vec![item(1)];
        h.checkpoint_coalesced(&items, 7);
        items[0].style.width = 2.0;
        h.checkpoint_coalesced(&items, 7);
        items[0].style.width = 3.0;
        assert!(h.undo(&mut items));
        assert_eq!(items[0].style.width, Style::default().width);
        assert!(!h.can_undo());
    }
}
