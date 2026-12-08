//! Persistent, synchronous raster workers. The render thread participates in
//! the same bounded index queue as the background threads. A dispatch borrows
//! frame storage only until every participating worker has retired its job.
use std::{
    any::Any,
    io,
    panic::{self, AssertUnwindSafe},
    ptr,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
};

struct Completion {
    mutex: Mutex<()>,
    changed: Condvar,
}
impl Completion {
    fn new() -> Self {
        Self {
            mutex: Mutex::new(()),
            changed: Condvar::new(),
        }
    }
    #[cold]
    fn signal(&self) {
        // Pair with the waiter's check under this lock, so finishing just
        // before it sleeps cannot lose a notification. The count itself is
        // atomic; most worker completions need no lock at all.
        let _guard = self.mutex.lock().unwrap_or_else(|e| e.into_inner());
        self.changed.notify_one();
    }
    fn wait(&self, remaining: &AtomicUsize) {
        // A short tail spin avoids a syscall when the last stripe is about
        // to finish. Do not busy-wait through a long raster or stall.
        for _ in 0..64 {
            if remaining.load(Ordering::Acquire) == 0 {
                return;
            }
            std::hint::spin_loop();
        }
        let mut guard = self.mutex.lock().unwrap_or_else(|e| e.into_inner());
        while remaining.load(Ordering::Acquire) != 0 {
            guard = self.changed.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }
}

// Separate the dispatch slot from other workers' slots to avoid sharing a
// frequently written cache line while the render thread is submitting jobs.
#[repr(align(64))]
struct Slot {
    job: AtomicPtr<Job>,
    stop: AtomicBool,
}
struct Worker {
    slot: Arc<Slot>,
    thread: JoinHandle<()>,
}

/// The job header is scoped to a single `run` invocation. Only the numerical
/// claim/completion fields and panic result are mutated concurrently.
struct Job {
    context: *const (),
    invoke: unsafe fn(*const (), usize) -> u32,
    count: usize,
    next: AtomicUsize,
    remaining: AtomicUsize,
    sum: AtomicU64,
    panic: Mutex<Option<Box<dyn Any + Send>>>,
}
// SAFETY: run is the only constructor and installs a context whose shared
// closure is Sync. Its raw storage can be accessed only by the indexed
// trampoline; atomic claims give each index to at most one worker. InFlight
// retires every published pointer before either stack allocation can end.
unsafe impl Sync for Job {}

impl Job {
    fn work(&self) {
        let result = panic::catch_unwind(AssertUnwindSafe(|| {
            let mut count = 0u32;
            loop {
                let index = self.next.fetch_add(1, Ordering::Relaxed);
                if index >= self.count {
                    break;
                }
                // SAFETY: the fetch_add grants exclusive access to this
                // stripe; the context stays alive until this worker retires.
                count = count.saturating_add(unsafe { (self.invoke)(self.context, index) });
            }
            count
        }));
        match result {
            Ok(count) => {
                self.sum.fetch_add(u64::from(count), Ordering::Relaxed);
            }
            Err(payload) => {
                let mut first = self.panic.lock().unwrap_or_else(|e| e.into_inner());
                if first.is_none() {
                    *first = Some(payload);
                } else {
                    // A second panic payload may have a panicking destructor.
                    // Keep the first panic for the render thread and never
                    // allow a worker to escape before retiring its borrow.
                    std::mem::forget(payload);
                }
            }
        }
    }
}

fn worker(slot: &Slot, completion: &Completion) {
    loop {
        let job = slot.job.swap(ptr::null_mut(), Ordering::AcqRel);
        if job.is_null() {
            if slot.stop.load(Ordering::Acquire) {
                return;
            }
            // unpark's token also handles a publish racing with this park.
            thread::park();
            continue;
        }
        // SAFETY: winning the slot exchange transfers its participation
        // token. The owner cannot end the job until this token is retired.
        let task = unsafe { &*job };
        task.work();
        // This is the final access to task. The completion object belongs
        // to the pool, not to the stack job, so signaling after publishing
        // zero is safe even if the render thread immediately starts a frame.
        let last = task.remaining.fetch_sub(1, Ordering::AcqRel) == 1;
        if last {
            completion.signal();
        }
    }
}

/// Owns all published borrows, including if the render-thread callback panics.
struct InFlight<'a> {
    workers: &'a [Worker],
    completion: &'a Completion,
    job: &'a Job,
    dispatched: usize,
}
impl InFlight<'_> {
    fn dispatch(&mut self) {
        for worker in self.workers {
            worker
                .slot
                .job
                .store(ptr::from_ref(self.job).cast_mut(), Ordering::Release);
            self.dispatched += 1;
            worker.thread.thread().unpark();
        }
    }
}
impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        // The caller has already drained the index queue, or is unwinding.
        // Withdraw jobs that have not started: a late OS wake-up should not
        // extend the critical path of a completed frame. Every slot can
        // be claimed or withdrawn exactly once, never both.
        let mut cancelled = self.workers.len() - self.dispatched;
        for worker in &self.workers[..self.dispatched] {
            if !worker
                .slot
                .job
                .swap(ptr::null_mut(), Ordering::AcqRel)
                .is_null()
            {
                cancelled += 1;
            }
        }
        if cancelled != 0 {
            self.job.remaining.fetch_sub(cancelled, Ordering::AcqRel);
        }
        self.completion.wait(&self.job.remaining);
    }
}

struct Chunks<F> {
    pixels: *mut u32,
    pixel_len: usize,
    depth: *mut f32,
    depth_len: usize,
    chunk: usize,
    draw: F,
}
unsafe fn draw_chunk<F: Fn(usize, &mut [u32], &mut [f32]) -> u32 + Sync>(
    context: *const (),
    index: usize,
) -> u32 {
    // SAFETY: Job::work acquired this unique index, bounded by the shorter
    // chunk iterator. The two source borrows, closure and job are alive
    // through the join. No other participating stripe can overlap either
    // mutable slice, including the independently sized final chunks.
    let data = unsafe { &*context.cast::<Chunks<F>>() };
    let start = index * data.chunk;
    let pixels = unsafe {
        std::slice::from_raw_parts_mut(
            data.pixels.add(start),
            (data.pixel_len - start).min(data.chunk),
        )
    };
    let depth = unsafe {
        std::slice::from_raw_parts_mut(
            data.depth.add(start),
            (data.depth_len - start).min(data.chunk),
        )
    };
    (data.draw)(index, pixels, depth)
}

pub(super) struct WorkerPool {
    pub(super) threads: usize,
    workers: Vec<Worker>,
    completion: Arc<Completion>,
}
impl WorkerPool {
    pub(super) fn new(threads: usize) -> io::Result<Self> {
        if threads == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "worker pool requires at least one thread",
            ));
        }
        let mut pool = Self {
            threads,
            workers: Vec::with_capacity(threads - 1),
            completion: Arc::new(Completion::new()),
        };
        // Count the submitting/render thread in the configured thread limit.
        // A failed partial construction drops and joins the created workers.
        for index in 0..threads - 1 {
            let slot = Arc::new(Slot {
                job: AtomicPtr::new(ptr::null_mut()),
                stop: AtomicBool::new(false),
            });
            let worker_slot = Arc::clone(&slot);
            let completion = Arc::clone(&pool.completion);
            let thread = thread::Builder::new()
                .name(format!("software-render-{index}"))
                .spawn(move || worker(&worker_slot, &completion))?;
            pool.workers.push(Worker { slot, thread });
        }
        Ok(pool)
    }

    /// Equivalent to zipped, enumerated mutable chunk iterators with a
    /// saturating sum. Exactly one scoped submission is allowed at a time.
    pub(super) fn run<F: Fn(usize, &mut [u32], &mut [f32]) -> u32 + Sync + Send>(
        &mut self,
        pixels: &mut [u32],
        depth: &mut [f32],
        chunk: usize,
        draw: F,
    ) -> u32 {
        assert_ne!(chunk, 0, "stripe length must be positive");
        let count = pixels
            .len()
            .div_ceil(chunk)
            .min(depth.len().div_ceil(chunk));
        if count <= 1 || self.workers.is_empty() {
            return pixels
                .chunks_mut(chunk)
                .zip(depth.chunks_mut(chunk))
                .enumerate()
                .map(|(index, (p, d))| draw(index, p, d))
                .fold(0, u32::saturating_add);
        }
        let data = Chunks {
            pixels: pixels.as_mut_ptr(),
            pixel_len: pixels.len(),
            depth: depth.as_mut_ptr(),
            depth_len: depth.len(),
            chunk,
            draw,
        };
        let active = self.workers.len().min(count - 1);
        let job = Job {
            context: ptr::from_ref(&data).cast(),
            invoke: draw_chunk::<F>,
            count,
            next: AtomicUsize::new(0),
            remaining: AtomicUsize::new(active),
            sum: AtomicU64::new(0),
            panic: Mutex::new(None),
        };
        let mut flight = InFlight {
            workers: &self.workers[..active],
            completion: &self.completion,
            job: &job,
            dispatched: 0,
        };
        flight.dispatch();
        job.work();
        drop(flight);
        if let Some(payload) = job.panic.into_inner().unwrap_or_else(|e| e.into_inner()) {
            panic::resume_unwind(payload);
        }
        // Each participant contributes a saturated u32; summing in u64 is
        // exact for the bounded OS thread count. Clamp once at the join.
        job.sum.load(Ordering::Relaxed).min(u64::from(u32::MAX)) as u32
    }
}
impl Drop for WorkerPool {
    fn drop(&mut self) {
        // Exclusive ownership guarantees no in-flight submission. Signal
        // all workers first, then join, including on partial initialization.
        for worker in &self.workers {
            worker.slot.stop.store(true, Ordering::Release);
            worker.thread.thread().unpark();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.thread.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn zipped_tails_saturation_and_repeated_dispatch() {
        let mut pool = WorkerPool::new(8).unwrap();
        for len in [0, 1, 17, 31, 32, 33, 97, 257] {
            for other in [0, 1, 13, 32, 37, 95, 257] {
                for chunk in [1, 3, 32, 71] {
                    let mut pixels = vec![0; len];
                    let mut depth = vec![0.0; other];
                    let count = len.div_ceil(chunk).min(other.div_ceil(chunk));
                    let calls = (0..count).map(|_| AtomicUsize::new(0)).collect::<Vec<_>>();
                    let actual = pool.run(&mut pixels, &mut depth, chunk, |i, p, d| {
                        assert_eq!(
                            calls[i].fetch_add(1, Ordering::Relaxed),
                            0,
                            "duplicate chunk {i}"
                        );
                        p.fill((i + 1) as u32);
                        d.fill((i + 1) as f32);
                        if i == 0 { u32::MAX - 1 } else { 2 }
                    });
                    assert_eq!(
                        actual,
                        if count == 0 {
                            0
                        } else if count == 1 {
                            u32::MAX - 1
                        } else {
                            u32::MAX
                        }
                    );
                    for (i, p) in pixels.chunks(chunk).enumerate() {
                        assert!(
                            p.iter()
                                .all(|&value| value == if i < count { (i + 1) as u32 } else { 0 })
                        );
                    }
                    for (i, d) in depth.chunks(chunk).enumerate() {
                        assert!(d.iter().all(|&value|value==if i<count {(i+1) as f32}else{0.0}));
                    }
                    assert!(calls.iter().all(|calls| calls.load(Ordering::Relaxed) == 1));
                }
            }
        }
    }

    #[test]
    fn panics_join_before_return_and_pool_remains_usable() {
        let mut pool = WorkerPool::new(4).unwrap();
        for index in [0, 2, 7, 13] {
            let mut pixels = vec![0u32; 64];
            let mut depth = vec![0.0; 64];
            let panic = panic::catch_unwind(AssertUnwindSafe(|| {
                pool.run(&mut pixels, &mut depth, 4, |i, p, d| {
                    if i == index {
                        panic!("raster stripe panic {index}");
                    }
                    p.fill(5);
                    d.fill(1.0);
                    1
                })
            }));
            assert!(panic.is_err());
            // All outstanding borrows have been retired, even from workers
            // that were still waking during the panic. The next job is safe.
            let n = pool.run(&mut pixels, &mut depth, 4, |_, p, d| {
                p.fill(8);
                d.fill(2.0);
                1
            });
            assert_eq!(n, 16);
            assert!(pixels.iter().all(|&p| p == 8));
            assert!(depth.iter().all(|&d| d == 2.0));
        }
    }

    #[test]
    fn a_background_worker_panic_is_propagated_after_the_join() {
        let mut pool = WorkerPool::new(2).unwrap();
        let submitter = thread::current().id();
        let rendezvous = std::sync::Barrier::new(2);
        let caller_entered = AtomicBool::new(false);
        let worker_entered = AtomicBool::new(false);
        let mut pixels = [0; 128];
        let mut depth = [0.0; 128];
        let result = panic::catch_unwind(AssertUnwindSafe(|| {
            pool.run(&mut pixels, &mut depth, 4, |_, p, d| {
                if thread::current().id() == submitter {
                    if !caller_entered.swap(true, Ordering::Relaxed) {
                        rendezvous.wait();
                    }
                } else if !worker_entered.swap(true, Ordering::Relaxed) {
                    rendezvous.wait();
                    panic!("background raster panic");
                }
                p.fill(1);
                d.fill(1.0);
                0
            })
        }));
        assert!(worker_entered.load(Ordering::Relaxed));
        let payload = result.expect_err("worker panic must reach the submitter");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"background raster panic")
        );
        assert_eq!(
            pool.run(&mut pixels, &mut depth, 4, |_, p, d| {
                p.fill(2);
                d.fill(2.0);
                1
            }),
            32
        );
        assert!(pixels.iter().all(|&p| p == 2));
        assert!(depth.iter().all(|&d| d == 2.0));
    }

    #[test]
    fn pool_can_move_between_submitters_and_be_recreated() {
        for threads in [1, 2, 8, 3, 1] {
            let pool = WorkerPool::new(threads).unwrap();
            let pool = thread::spawn(move || {
                let mut pool = pool;
                let mut pixels = [0; 73];
                let mut depth = [0.0; 73];
                for _ in 0..64 {
                    assert_eq!(
                        pool.run(&mut pixels, &mut depth, 5, |_, p, d| {
                            p.fill(1);
                            d.fill(1.0);
                            1
                        }),
                        15
                    );
                }
                pool
            })
            .join()
            .unwrap();
            drop(pool);
        }
    }
}
