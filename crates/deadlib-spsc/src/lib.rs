//! A bounded, wait-free single-producer single-consumer queue.
//!
//! [`queue`] allocates all storage up front. [`Producer::push`] and
//! [`Consumer::pop`] never block, allocate or free, so either end can live on
//! a realtime thread. Each end belongs to one thread at a time.

use std::cell::UnsafeCell;
use std::fmt;
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Keeps the two positions on separate cache lines.
#[repr(align(128))]
struct CachePadded<T>(T);

/// Positions run over `0..2 * capacity`, so a full queue (positions
/// `capacity` apart) differs from an empty one (equal positions).
struct Shared<T> {
    /// The producer's next position; only the producer stores it.
    tail: CachePadded<AtomicUsize>,
    /// The consumer's next position; only the consumer stores it.
    head: CachePadded<AtomicUsize>,
    slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
}

// SAFETY: a slot is written only by the producer while it lies outside the
// consumer's range and read only by the consumer inside it. The release
// stores and acquire loads of the positions hand each slot over between them.
unsafe impl<T: Send> Sync for Shared<T> {}

impl<T> Shared<T> {
    fn capacity(&self) -> usize {
        self.slots.len()
    }

    fn next(&self, position: usize) -> usize {
        if position + 1 < 2 * self.capacity() {
            position + 1
        } else {
            0
        }
    }

    /// Items between `head` and `tail`.
    fn distance(&self, head: usize, tail: usize) -> usize {
        if tail >= head {
            tail - head
        } else {
            2 * self.capacity() - head + tail
        }
    }

    fn slot(&self, position: usize) -> &UnsafeCell<MaybeUninit<T>> {
        let capacity = self.capacity();
        &self.slots[if position < capacity {
            position
        } else {
            position - capacity
        }]
    }
}

impl<T> Drop for Shared<T> {
    fn drop(&mut self) {
        // Both ends are gone; drop what was pushed but never popped.
        let tail = *self.tail.0.get_mut();
        let mut head = *self.head.0.get_mut();
        while head != tail {
            // SAFETY: slots from `head` to `tail` hold initialized items, and
            // no end remains to touch them.
            unsafe { (*self.slot(head).get()).assume_init_drop() };
            head = self.next(head);
        }
    }
}

/// A queue holding up to `capacity` items, split into its two ends.
///
/// # Panics
///
/// When `capacity` exceeds `usize::MAX / 2`.
#[must_use]
pub fn queue<T>(capacity: usize) -> (Producer<T>, Consumer<T>) {
    assert!(capacity <= usize::MAX / 2, "queue capacity overflows");
    let shared = Arc::new(Shared {
        tail: CachePadded(AtomicUsize::new(0)),
        head: CachePadded(AtomicUsize::new(0)),
        slots: (0..capacity)
            .map(|_| UnsafeCell::new(MaybeUninit::uninit()))
            .collect(),
    });
    (
        Producer {
            shared: Arc::clone(&shared),
            tail: 0,
            head_seen: 0,
        },
        Consumer {
            shared,
            head: 0,
            tail_seen: 0,
        },
    )
}

/// The writing end.
pub struct Producer<T> {
    shared: Arc<Shared<T>>,
    tail: usize,
    /// The consumer's position as last read; it only moves forward.
    head_seen: usize,
}

/// The reading end.
pub struct Consumer<T> {
    shared: Arc<Shared<T>>,
    head: usize,
    /// The producer's position as last read; it only moves forward.
    tail_seen: usize,
}

/// A push into a full queue; the item comes back.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PushError<T> {
    Full(T),
}

/// A pop from an empty queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopError {
    Empty,
}

impl<T> fmt::Debug for PushError<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Full(..)")
    }
}

impl<T> fmt::Display for PushError<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("queue is full")
    }
}

impl<T> std::error::Error for PushError<T> {}

impl fmt::Display for PopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("queue is empty")
    }
}

impl std::error::Error for PopError {}

impl<T> Producer<T> {
    /// Appends `value`, or hands it back when the queue is full.
    ///
    /// # Errors
    ///
    /// [`PushError::Full`] when every slot is taken.
    pub fn push(&mut self, value: T) -> Result<(), PushError<T>> {
        let shared = &*self.shared;
        if shared.distance(self.head_seen, self.tail) == shared.capacity() {
            self.head_seen = shared.head.0.load(Ordering::Acquire);
            if shared.distance(self.head_seen, self.tail) == shared.capacity() {
                return Err(PushError::Full(value));
            }
        }
        // SAFETY: this slot is outside the consumer's range, which the
        // acquire load above (or an earlier one) established, so only this
        // end touches it until the release store below publishes it.
        unsafe { (*shared.slot(self.tail).get()).write(value) };
        self.tail = shared.next(self.tail);
        shared.tail.0.store(self.tail, Ordering::Release);
        Ok(())
    }

    /// Free slots.
    #[must_use]
    pub fn slots(&self) -> usize {
        let head = self.shared.head.0.load(Ordering::Acquire);
        self.shared.capacity() - self.shared.distance(head, self.tail)
    }
}

impl<T> Consumer<T> {
    /// Removes the oldest item.
    ///
    /// # Errors
    ///
    /// [`PopError::Empty`] when nothing is queued.
    pub fn pop(&mut self) -> Result<T, PopError> {
        let shared = &*self.shared;
        if self.head == self.tail_seen {
            self.tail_seen = shared.tail.0.load(Ordering::Acquire);
            if self.head == self.tail_seen {
                return Err(PopError::Empty);
            }
        }
        // SAFETY: the acquire load of `tail` showed this slot written and
        // published, and the producer leaves it alone until `head` passes it.
        let value = unsafe { (*shared.slot(self.head).get()).assume_init_read() };
        self.head = shared.next(self.head);
        shared.head.0.store(self.head, Ordering::Release);
        Ok(value)
    }

    /// Items ready to pop.
    #[must_use]
    pub fn slots(&self) -> usize {
        let tail = self.shared.tail.0.load(Ordering::Acquire);
        self.shared.distance(self.head, tail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::thread;

    #[test]
    fn fills_to_capacity_and_keeps_fifo_order() {
        for capacity in 0..8 {
            let (mut producer, mut consumer) = queue(capacity);
            assert_eq!((producer.slots(), consumer.slots()), (capacity, 0));
            for value in 0..capacity {
                producer.push(value).unwrap();
            }
            assert_eq!(producer.push(99), Err(PushError::Full(99)));
            assert_eq!((producer.slots(), consumer.slots()), (0, capacity));
            for value in 0..capacity {
                assert_eq!(consumer.pop(), Ok(value));
            }
            assert_eq!(consumer.pop(), Err(PopError::Empty));
        }
    }

    #[test]
    fn matches_a_deque_through_many_wraparounds() {
        let mut state = 0x2545_f491_u32;
        for capacity in 1..=9 {
            let (mut producer, mut consumer) = queue(capacity);
            let mut model = VecDeque::new();
            for value in 0..20_000_u32 {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                if !state.is_multiple_of(3) {
                    let pushed = producer.push(value);
                    if model.len() < capacity {
                        assert_eq!(pushed, Ok(()));
                        model.push_back(value);
                    } else {
                        assert_eq!(pushed, Err(PushError::Full(value)));
                    }
                } else {
                    assert_eq!(consumer.pop().ok(), model.pop_front());
                }
                assert_eq!(consumer.slots(), model.len());
                assert_eq!(producer.slots(), capacity - model.len());
            }
        }
    }

    #[test]
    fn drops_every_item_exactly_once() {
        struct Counted(Arc<AtomicUsize>);
        impl Drop for Counted {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let drops = Arc::new(AtomicUsize::new(0));
        let (mut producer, mut consumer) = queue(4);
        for _ in 0..3 {
            assert!(producer.push(Counted(Arc::clone(&drops))).is_ok());
        }
        drop(consumer.pop().unwrap());
        assert_eq!(drops.load(Ordering::Relaxed), 1);
        if let Err(PushError::Full(_)) = producer.push(Counted(Arc::clone(&drops))) {
            panic!("a slot was free");
        }
        drop(producer);
        assert_eq!(drops.load(Ordering::Relaxed), 1);
        drop(consumer);
        assert_eq!(drops.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn drops_wrapped_items_after_either_endpoint_is_dropped() {
        struct Counted {
            id: usize,
            drops: Arc<[AtomicUsize; 6]>,
        }
        impl Drop for Counted {
            fn drop(&mut self) {
                self.drops[self.id].fetch_add(1, Ordering::Relaxed);
            }
        }
        for consumer_first in [false, true] {
            let drops = Arc::new(std::array::from_fn(|_| AtomicUsize::new(0)));
            let counted = |id| Counted {
                id,
                drops: Arc::clone(&drops),
            };
            let (mut producer, mut consumer) = queue(3);
            for id in 0..3 {
                producer.push(counted(id)).unwrap();
            }
            for id in 0..2 {
                let value = consumer.pop().unwrap();
                assert_eq!(value.id, id);
                drop(value);
            }
            for id in 3..5 {
                producer.push(counted(id)).unwrap();
            }
            let rejected = producer.push(counted(5)).unwrap_err();
            assert_eq!(drops[5].load(Ordering::Relaxed), 0);
            drop(rejected);
            assert_eq!(drops[5].load(Ordering::Relaxed), 1);

            if consumer_first {
                drop(consumer);
                assert_eq!(drops[2].load(Ordering::Relaxed), 0);
                drop(producer);
            } else {
                drop(producer);
                for id in 2..5 {
                    let value = consumer.pop().unwrap();
                    assert_eq!(value.id, id);
                    drop(value);
                }
                assert!(matches!(consumer.pop(), Err(PopError::Empty)));
                drop(consumer);
            }
            for count in drops.iter() {
                assert_eq!(count.load(Ordering::Relaxed), 1);
            }
        }
    }

    #[test]
    #[should_panic(expected = "queue capacity overflows")]
    fn rejects_capacity_that_cannot_encode_a_full_queue() {
        let _ = queue::<()>(usize::MAX / 2 + 1);
    }

    #[test]
    fn hands_items_across_threads_in_order() {
        const COUNT: u64 = 1_000_000;
        for capacity in [1, 7, 64] {
            let (mut producer, mut consumer) = queue(capacity);
            let writer = thread::spawn(move || {
                let mut value = 0;
                while value < COUNT {
                    match producer.push(value) {
                        Ok(()) => value += 1,
                        Err(PushError::Full(_)) => thread::yield_now(),
                    }
                }
            });
            let mut expected = 0;
            while expected < COUNT {
                match consumer.pop() {
                    Ok(value) => {
                        assert_eq!(value, expected);
                        expected += 1;
                    }
                    Err(PopError::Empty) => thread::yield_now(),
                }
            }
            writer.join().unwrap();
            assert_eq!(consumer.pop(), Err(PopError::Empty));
        }
    }
}
