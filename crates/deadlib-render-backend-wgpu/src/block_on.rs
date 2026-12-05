//! A synchronous executor for the renderer's native WGPU futures.
//!
//! Adapter/device creation may suspend, whereas native error-scope pops
//! normally complete on the first poll. Reuse the waker on the same thread
//! when no future has retained it, avoiding an allocation per error scope.

use std::{
    cell::Cell,
    future::{Future, IntoFuture},
    pin::pin,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU8, Ordering, fence},
    },
    task::{Context, Poll, Wake, Waker},
    thread::{self, Thread},
};

const IDLE: u8 = 0;
const NOTIFIED: u8 = 1;
const WAITING: u8 = 2;

struct Signal {
    state: AtomicU8,
    thread: OnceLock<Thread>,
}

impl Signal {
    #[inline]
    fn notify(&self) {
        // Only a waiter needs a park token. A self-wake or a wake before
        // the next poll is recorded without calling Thread::unpark().
        if self.state.swap(NOTIFIED, Ordering::AcqRel) == WAITING {
            // WAITING is published only after the thread was initialized.
            self.thread.get().unwrap().unpark();
        }
    }

    #[inline]
    fn wait(&self) {
        if self.state.load(Ordering::Relaxed) != NOTIFIED {
            // The overwhelmingly common ready path never obtains a thread
            // handle. Initialize it before publishing WAITING to any waker.
            self.thread.get_or_init(thread::current);
            if self
                .state
                .compare_exchange(IDLE, WAITING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                while self.state.load(Ordering::Acquire) == WAITING {
                    thread::park();
                }
            }
        }
        // A wake racing the park decision is either seen above or unparks
        // the waiter. Consume all notifications before the upcoming poll,
        // including a coalesced wake that arrived during this transition.
        self.state.swap(IDLE, Ordering::Acquire);
    }
}

impl Wake for Signal {
    #[inline]
    fn wake(self: Arc<Self>) {
        self.notify();
    }

    #[inline]
    fn wake_by_ref(self: &Arc<Self>) {
        self.notify();
    }
}

struct Parker {
    signal: Arc<Signal>,
    waker: Waker,
}

impl Parker {
    #[cold]
    fn new() -> Self {
        let signal = Arc::new(Signal {
            state: AtomicU8::new(IDLE),
            thread: OnceLock::new(),
        });
        let waker = Waker::from(signal.clone());
        Self { signal, waker }
    }

    #[inline]
    fn acquire() -> Self {
        let cached = CACHE.try_with(Cell::take).ok().flatten();
        // There are two owned references: `signal` and `waker`. If another
        // waker still exists, it must keep its original notification state;
        // reusing it could wake an unrelated later future. Once the count is
        // two no external waker remains to clone or wake this signal. Check
        // at acquisition, not release: the preceding future may have returned
        // a waker which the caller dropped before starting the next future.
        if let Some(parker) = cached {
            if Arc::strong_count(&parker.signal) == 2 {
                // strong_count is a relaxed load. Synchronize with the last
                // external Arc release before clearing its notification, so
                // a preceding wake cannot cross this reset on weakly ordered
                // architectures.
                fence(Ordering::Acquire);
                parker.signal.state.store(IDLE, Ordering::Relaxed);
                return parker;
            }
        }
        Self::new()
    }

    #[inline]
    fn recycle(self) {
        let _ = CACHE.try_with(|slot| slot.set(Some(self)));
    }
}

thread_local! {
    static CACHE: Cell<Option<Parker>> = const { Cell::new(None) };
}

/// Drive a future synchronously on the calling thread, without a runtime.
// Keep the parking machinery out of the caller's texture-upload routine;
// this boundary measured faster in the release renderer A/B comparison.
#[inline(never)]
pub(super) fn block_on<F: IntoFuture>(future: F) -> F::Output {
    // Take ownership rather than holding a TLS borrow across poll: a future
    // can invoke block_on recursively. Such an invocation gets its own waker.
    let parker = Parker::acquire();

    let result = {
        let mut future = pin!(future.into_future());
        let mut context = Context::from_waker(&parker.waker);
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => value,
            // Retain the previous executor's speculative second poll before
            // waiting. All subsequent pending polls require a notification.
            Poll::Pending => loop {
                match future.as_mut().poll(&mut context) {
                    Poll::Ready(value) => break value,
                    Poll::Pending => parker.signal.wait(),
                }
            },
        }
    };
    // Drop the future before returning its parker to the cache. Retained
    // wakers are checked before the next invocation reuses it.
    parker.recycle();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::{poll_fn, ready},
        sync::{atomic::AtomicBool, mpsc},
        time::Duration,
    };

    #[test]
    fn ready_retry_and_self_wake() {
        assert_eq!(block_on(ready(7)), 7);
        struct IntoReady(u32);
        impl IntoFuture for IntoReady {
            type Output = u32;
            type IntoFuture = std::future::Ready<u32>;
            fn into_future(self) -> Self::IntoFuture {
                ready(self.0)
            }
        }
        assert_eq!(block_on(IntoReady(9)), 9);
        assert_eq!(block_on(async { ready(11).await }), 11);

        // The former executor performed a second poll before sleeping,
        // even if the initial poll did not issue a wake.
        let mut polls = 0;
        assert_eq!(
            block_on(poll_fn(|_| {
                polls += 1;
                if polls == 1 {
                    Poll::Pending
                } else {
                    Poll::Ready(13)
                }
            })),
            13
        );
        assert_eq!(polls, 2);

        let mut polls = 0;
        assert_eq!(
            block_on(poll_fn(|cx| {
                polls += 1;
                if polls == 100 {
                    Poll::Ready(21)
                } else {
                    cx.waker().wake_by_ref();
                    cx.waker().clone().wake();
                    Poll::Pending
                }
            })),
            21
        );
        assert_eq!(polls, 100);
    }

    #[test]
    fn worker_wakes_before_or_during_park() {
        // Repeatedly exercise both races: a fast wake can arrive before the
        // speculative retry, or after the caller has decided to sleep.
        let (send, receive) = mpsc::channel::<(Arc<AtomicBool>, Waker)>();
        let worker = thread::spawn(move || {
            for (i, (ready, waker)) in receive.into_iter().enumerate() {
                if i % 4 == 0 {
                    thread::sleep(Duration::from_micros(100));
                }
                ready.store(true, Ordering::Release);
                if i % 2 == 0 {
                    waker.wake();
                } else {
                    waker.wake_by_ref();
                }
            }
        });
        for i in 0..512 {
            let ready = Arc::new(AtomicBool::new(false));
            let mut sent = false;
            let result = block_on(poll_fn(|cx| {
                if ready.load(Ordering::Acquire) {
                    return Poll::Ready(i);
                }
                if !sent {
                    sent = true;
                    send.send((ready.clone(), cx.waker().clone())).unwrap();
                }
                Poll::Pending
            }));
            assert_eq!(result, i);
        }
        drop(send);
        worker.join().unwrap();
    }

    #[test]
    fn retained_waker_cannot_wake_the_next_future() {
        let previous = block_on(poll_fn(|cx| Poll::Ready(cx.waker().clone())));
        let main = thread::current();
        let (send, receive) = mpsc::channel::<Waker>();
        let ready = Arc::new(AtomicBool::new(false));
        let worker_ready = ready.clone();
        let worker = thread::spawn(move || {
            let next = receive.recv().unwrap();
            // Neither a retained signal, nor an unrelated thread park
            // token, should cause another poll of the new future.
            for _ in 0..32 {
                previous.wake_by_ref();
                main.unpark();
                thread::yield_now();
            }
            thread::sleep(Duration::from_millis(1));
            worker_ready.store(true, Ordering::Release);
            next.wake();
        });
        let mut polls = 0;
        block_on(poll_fn(|cx| {
            polls += 1;
            if ready.load(Ordering::Acquire) {
                return Poll::Ready(());
            }
            assert!(polls <= 2, "unrelated wake polled the future");
            if polls == 1 {
                send.send(cx.waker().clone()).unwrap();
            }
            Poll::Pending
        }));
        worker.join().unwrap();
    }

    #[test]
    fn reuses_only_unreferenced_wakers() {
        let retained = block_on(poll_fn(|cx| Poll::Ready(cx.waker().clone())));
        let next = block_on(poll_fn(|cx| Poll::Ready(cx.waker().clone())));
        assert!(!retained.will_wake(&next));
        let last_data = next.data();
        drop(next);
        let address = block_on(poll_fn(|cx| Poll::Ready(cx.waker().data())));
        assert_eq!(last_data, address);
        retained.wake();
    }

    #[test]
    fn nested_executor_and_panic_leave_cache_usable() {
        let value = block_on(poll_fn(|outer| {
            Poll::Ready(block_on(poll_fn(|inner| {
                assert!(!outer.waker().will_wake(inner.waker()));
                Poll::Ready(42)
            })))
        }));
        assert_eq!(value, 42);
        let panic = std::panic::catch_unwind(|| block_on(async { panic!("future panic") }));
        assert!(panic.is_err());
        assert_eq!(block_on(ready(17)), 17);
    }
}
