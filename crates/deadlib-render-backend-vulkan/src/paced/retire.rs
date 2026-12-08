//! Queue-value retirement for resources which may still be referenced by
//! earlier command buffers. Submission values are monotonically increasing.
use std::collections::VecDeque;

pub(super) struct Retirement<T>(VecDeque<(u64, T)>);
impl<T> Default for Retirement<T> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}
impl<T> Retirement<T> {
    pub(super) fn push(&mut self, submission: u64, resource: T) {
        debug_assert!(self.0.back().is_none_or(|(last, _)| *last <= submission));
        self.0.push_back((submission, resource));
    }
    pub(super) fn collect(&mut self, completed: u64) {
        while self.0.front().is_some_and(|(value, _)| *value <= completed) {
            self.0.pop_front();
        }
    }
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}

#[test]
fn retirement_drops_only_completed_submissions() {
    use std::{cell::RefCell, rc::Rc};
    struct Tracked(u64, Rc<RefCell<Vec<u64>>>);
    impl Drop for Tracked {
        fn drop(&mut self) {
            self.1.borrow_mut().push(self.0);
        }
    }
    let dropped = Rc::new(RefCell::new(Vec::new()));
    let mut pending = Retirement::default();
    for value in [1, 3, 3, 7] {
        pending.push(value, Tracked(value, Rc::clone(&dropped)));
    }
    pending.collect(2);
    assert_eq!(*dropped.borrow(), [1]);
    assert_eq!(pending.len(), 3);
    pending.collect(3);
    assert_eq!(*dropped.borrow(), [1, 3, 3]);
    pending.collect(6);
    assert_eq!(pending.len(), 1);
    pending.collect(7);
    assert_eq!(*dropped.borrow(), [1, 3, 3, 7]);
    assert_eq!(pending.len(), 0);
}
