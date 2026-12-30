//! Bounded presentation handoff and display-feedback contracts. The mailbox
//! owns no scene commands: a producer can only deliver one drawable/resource.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AcquireMode {
    /// Original late synchronous CAMetalLayer acquisition.
    #[default]
    Direct,
    /// Request on a worker when an upload slot is reusable. Call
    /// prepare_drawable shortly before a paced draw to overlap acquisition.
    Demand,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AcquireStats {
    pub worker_calls: u64,
    pub worker_unavailable: u64,
    pub worker_max_ns: u64,
    pub pending_deferrals: u64,
}
/// Core Animation reports presentation in Mach host-time, not song time.
/// A zero/absent displayed time is not a successful display timestamp.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresentedSample {
    pub serial: u64,
    pub drawable_id: u64,
    pub registered_host_ns: u64,
    pub presented_host_ns: Option<u64>,
    pub callback_host_ns: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresentationStats {
    pub registered: u64,
    pub callbacks: u64,
    pub timed: u64,
    pub untimed: u64,
    pub lost_samples: u64,
    pub drained: usize,
}

#[cfg(any(test, target_os = "macos"))]
pub(crate) mod mailbox {
    use super::AcquireStats;
    use crate::WaitMode;
    use std::{
        cell::{Cell, UnsafeCell},
        marker::PhantomData,
        sync::{
            Arc, Condvar, Mutex,
            atomic::{AtomicU8, AtomicU64, Ordering},
        },
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };
    const IDLE: u8 = 0;
    const REQUESTED: u8 = 1;
    const RUNNING: u8 = 2;
    const READY: u8 = 3;
    const STOP: u8 = 4;
    pub(crate) struct Delivery<T> {
        pub(crate) resource: Option<T>,
        pub(crate) native_ns: u64,
        pub(crate) ready_at: Instant,
    }
    pub(crate) enum Poll<T> {
        Ready(Delivery<T>),
        Pending,
        Idle,
    }
    struct Shared<T> {
        state: AtomicU8,
        delivery: UnsafeCell<Option<Delivery<T>>>,
        wake_mu: Mutex<()>,
        wake_cv: Condvar,
        calls: AtomicU64,
        unavailable: AtomicU64,
        max_ns: AtomicU64,
    }
    // Single producer owns the cell only in RUNNING; the single consumer
    // takes it only after an acquire load of READY and releases IDLE after
    // removing the value. STOP never transfers it; final Arc destruction
    // drops any unpublished resource after the worker exits.
    unsafe impl<T: Send> Sync for Shared<T> {}
    pub(crate) struct Worker<T: Send + 'static> {
        shared: Arc<Shared<T>>,
        thread: Option<JoinHandle<()>>,
        deferrals: Cell<u64>,
        _single_consumer: PhantomData<Cell<()>>,
    }
    impl<T: Send + 'static> Worker<T> {
        pub(crate) fn new(
            mut acquire: impl FnMut() -> Option<T> + Send + 'static,
        ) -> std::io::Result<Self> {
            let shared = Arc::new(Shared {
                state: AtomicU8::new(IDLE),
                delivery: UnsafeCell::new(None),
                wake_mu: Mutex::new(()),
                wake_cv: Condvar::new(),
                calls: AtomicU64::new(0),
                unavailable: AtomicU64::new(0),
                max_ns: AtomicU64::new(0),
            });
            let worker = shared.clone();
            let thread = thread::Builder::new()
                .name("metal-drawable".into())
                .spawn(move || {
                    loop {
                        match worker.state.compare_exchange(
                            REQUESTED,
                            RUNNING,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        ) {
                            Ok(_) => {
                                let start = Instant::now();
                                let value = acquire();
                                let ready_at = Instant::now();
                                let ns = nanos(ready_at.duration_since(start));
                                worker.calls.fetch_add(1, Ordering::Relaxed);
                                worker.max_ns.fetch_max(ns, Ordering::Relaxed);
                                if value.is_none() {
                                    worker.unavailable.fetch_add(1, Ordering::Relaxed);
                                }
                                // RUNNING has exclusive access. STOP may replace the
                                // state, but never reads this cell before join.
                                unsafe {
                                    *worker.delivery.get() = Some(Delivery {
                                        resource: value,
                                        native_ns: ns,
                                        ready_at,
                                    });
                                }
                                if worker
                                    .state
                                    .compare_exchange(
                                        RUNNING,
                                        READY,
                                        Ordering::Release,
                                        Ordering::Relaxed,
                                    )
                                    .is_err()
                                {
                                    let _guard = worker
                                        .wake_mu
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    worker.wake_cv.notify_one();
                                    break;
                                }
                                let _guard = worker
                                    .wake_mu
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                worker.wake_cv.notify_one();
                            }
                            Err(STOP) => {
                                let _guard = worker
                                    .wake_mu
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                worker.wake_cv.notify_one();
                                break;
                            }
                            Err(_) => thread::park(),
                        }
                    }
                })?;
            Ok(Self {
                shared,
                thread: Some(thread),
                deferrals: Cell::new(0),
                _single_consumer: PhantomData,
            })
        }
        pub(crate) fn request(&self) {
            if self
                .shared
                .state
                .compare_exchange(IDLE, REQUESTED, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                self.thread.as_ref().expect("live worker").thread().unpark();
            }
        }
        fn poll(&self) -> Poll<T> {
            match self.shared.state.load(Ordering::Acquire) {
                READY => {
                    // Only this consumer can observe and clear READY.
                    let v = unsafe {
                        (&mut *self.shared.delivery.get())
                            .take()
                            .expect("published delivery")
                    };
                    self.shared.state.store(IDLE, Ordering::Release);
                    Poll::Ready(v)
                }
                IDLE | STOP => Poll::Idle,
                _ => Poll::Pending,
            }
        }
        pub(crate) fn take_until(&self, deadline: Instant, wait: WaitMode) -> Option<Delivery<T>> {
            let start = Instant::now();
            loop {
                match self.poll() {
                    Poll::Ready(v) => return Some(v),
                    Poll::Idle => return None,
                    Poll::Pending => {}
                }
                let now = Instant::now();
                if now >= deadline {
                    self.deferrals.set(self.deferrals.get().saturating_add(1));
                    return None;
                }
                if wait == WaitMode::Adaptive
                    && now.duration_since(start) >= Duration::from_micros(30)
                {
                    let remaining = deadline.saturating_duration_since(now);
                    if remaining > Duration::from_micros(50) {
                        let guard = self
                            .shared
                            .wake_mu
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        let state = self.shared.state.load(Ordering::Acquire);
                        if state == REQUESTED || state == RUNNING {
                            let _ = self.shared.wake_cv.wait_timeout(guard, remaining);
                        }
                    } else {
                        core::hint::spin_loop();
                    }
                } else {
                    core::hint::spin_loop();
                }
            }
        }
        /// Cold lifecycle operation: cancel unstarted demand, or drain the
        /// one pending/ready delivery before reconfiguring the native layer.
        pub(crate) fn quiesce(&self) {
            loop {
                if self
                    .shared
                    .state
                    .compare_exchange(REQUESTED, IDLE, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    return;
                }
                match self.poll() {
                    Poll::Idle | Poll::Ready(_) => return,
                    Poll::Pending => {
                        let guard = self
                            .shared
                            .wake_mu
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        let state = self.shared.state.load(Ordering::Acquire);
                        if state == REQUESTED || state == RUNNING {
                            let _ = self
                                .shared
                                .wake_cv
                                .wait_timeout(guard, Duration::from_millis(1));
                        }
                    }
                }
            }
        }
        pub(crate) fn stats(&self) -> AcquireStats {
            AcquireStats {
                worker_calls: self.shared.calls.load(Ordering::Relaxed),
                worker_unavailable: self.shared.unavailable.load(Ordering::Relaxed),
                worker_max_ns: self.shared.max_ns.load(Ordering::Relaxed),
                pending_deferrals: self.deferrals.get(),
            }
        }
    }
    impl<T: Send + 'static> Drop for Worker<T> {
        fn drop(&mut self) {
            if let Some(thread) = self.thread.take() {
                self.shared.state.store(STOP, Ordering::Release);
                thread.thread().unpark();
                let _ = thread.join();
            }
        }
    }
    fn nanos(d: Duration) -> u64 {
        d.as_nanos().min(u128::from(u64::MAX)) as u64
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        #[test]
        fn stalled_worker_is_single_bounded_request() {
            let gate = Arc::new(AtomicBool::new(false));
            let wgate = gate.clone();
            let started = Arc::new(AtomicUsize::new(0));
            let ws = started.clone();
            let w = Worker::new(move || {
                ws.fetch_add(1, Ordering::SeqCst);
                let until = Instant::now() + Duration::from_secs(2);
                while !wgate.load(Ordering::Acquire) && Instant::now() < until {
                    thread::sleep(Duration::from_micros(100));
                }
                Some(42)
            })
            .unwrap();
            w.request();
            let limit = Instant::now() + Duration::from_secs(2);
            while started.load(Ordering::SeqCst) == 0 {
                assert!(Instant::now() < limit);
                thread::yield_now();
            }
            for _ in 0..20 {
                w.request();
                assert!(
                    w.take_until(
                        Instant::now() + Duration::from_micros(300),
                        WaitMode::Adaptive
                    )
                    .is_none()
                );
            }
            assert_eq!(started.load(Ordering::SeqCst), 1);
            assert_eq!(w.stats().pending_deferrals, 20);
            gate.store(true, Ordering::Release);
            let v = w
                .take_until(Instant::now() + Duration::from_secs(2), WaitMode::Adaptive)
                .unwrap();
            assert_eq!(v.resource, Some(42));
            assert!(v.native_ns > 0 && v.ready_at <= Instant::now());
            assert_eq!(w.stats().worker_calls, 1);
        }
        #[test]
        fn nil_then_ready_and_quiesce() {
            let mut n = 0usize;
            let w = Worker::new(move || {
                n += 1;
                (n > 1).then_some(n)
            })
            .unwrap();
            w.request();
            assert!(
                w.take_until(Instant::now() + Duration::from_secs(2), WaitMode::Adaptive)
                    .unwrap()
                    .resource
                    .is_none()
            );
            assert_eq!(w.stats().worker_unavailable, 1);
            w.request();
            w.quiesce();
            w.request();
            assert!(
                w.take_until(Instant::now() + Duration::from_secs(2), WaitMode::Adaptive)
                    .unwrap()
                    .resource
                    .is_some()
            );
        }
        #[test]
        fn published_resource_drops_on_shutdown() {
            struct DropCount(Arc<AtomicUsize>);
            impl Drop for DropCount {
                fn drop(&mut self) {
                    self.0.fetch_add(1, Ordering::SeqCst);
                }
            }
            let count = Arc::new(AtomicUsize::new(0));
            let c = count.clone();
            let w = Worker::new(move || Some(DropCount(c.clone()))).unwrap();
            w.request();
            let limit = Instant::now() + Duration::from_secs(2);
            while w.shared.state.load(Ordering::Acquire) != READY {
                assert!(Instant::now() < limit);
                thread::yield_now();
            }
            drop(w);
            assert_eq!(count.load(Ordering::SeqCst), 1);
        }
        #[test]
        fn shutdown_drains_inflight_delivery() {
            struct DropCount(Arc<AtomicUsize>);
            impl Drop for DropCount {
                fn drop(&mut self) {
                    self.0.fetch_add(1, Ordering::SeqCst);
                }
            }
            let count = Arc::new(AtomicUsize::new(0));
            let started = Arc::new(AtomicBool::new(false));
            let c = count.clone();
            let s = started.clone();
            let w = Worker::new(move || {
                s.store(true, Ordering::Release);
                thread::sleep(Duration::from_millis(20));
                Some(DropCount(c.clone()))
            })
            .unwrap();
            w.request();
            let until = Instant::now() + Duration::from_secs(2);
            while !started.load(Ordering::Acquire) {
                assert!(Instant::now() < until);
                thread::yield_now();
            }
            drop(w);
            assert_eq!(count.load(Ordering::SeqCst), 1);
        }
        #[test]
        fn wakes_promptly_on_delivery() {
            let gate = Arc::new(AtomicBool::new(false));
            let wgate = gate.clone();
            let w = Worker::new(move || {
                while !wgate.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(1));
                }
                Some(7usize)
            })
            .unwrap();
            w.request();
            let release = thread::spawn(move || {
                thread::sleep(Duration::from_millis(10));
                gate.store(true, Ordering::Release);
            });
            let v = w
                .take_until(Instant::now() + Duration::from_secs(2), WaitMode::Adaptive)
                .unwrap();
            release.join().unwrap();
            assert_eq!(v.resource, Some(7));
            // Immediate condvar wakeup after worker publishes delivery.
            assert!(v.ready_at.elapsed() < Duration::from_millis(50));
        }
    }
}
