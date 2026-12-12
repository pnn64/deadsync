//! Native CAMetalLayer worker and optional MTLDrawable callback.
//! Only the retained layer lease and drawable cross the thread boundary;
//! NSView, queue, encoders and all game resources remain on the render owner.
use super::*;
use crate::presentation::{AcquireStats, PresentationStats, PresentedSample, mailbox::Worker};
use std::{
    cell::Cell,
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

struct LayerLease(Obj);
// The layer is retained for the worker lifetime. The worker only calls
// nextDrawable, which Apple's background-rendering sample permits.
// The render owner drains the worker before explicit layer reconfiguration.
unsafe impl Send for LayerLease {}
struct WorkerDrawable(Obj);
// CAMetalDrawable is a retained Metal/CA resource, not an NSView. Only one
// thread owns our reference at a time; the consumer encodes and presents it.
unsafe impl Send for WorkerDrawable {}
impl LayerLease {
    fn acquire(&self, selector: Sel) -> Option<WorkerDrawable> {
        let _pool = Pool::new();
        let d: Id = unsafe { send0(self.0.id(), selector) };
        unsafe { Obj::retained(d, "CAMetalDrawable") }
            .ok()
            .map(WorkerDrawable)
    }
}
pub(super) struct DrawableLease {
    raw: Id,
    // Direct drawables are autoreleased by the caller's frame pool.
    // Worker results own one retained reference, dropped after commit.
    _retained: Option<Obj>,
    pub(super) worker_ns: Option<u64>,
    pub(super) held_ns: u64,
}
impl DrawableLease {
    pub(super) fn direct(raw: Id) -> Self {
        Self {
            raw,
            _retained: None,
            worker_ns: None,
            held_ns: 0,
        }
    }
    pub(super) fn id(&self) -> Id {
        self.raw
    }
}
pub(super) struct Acquirer {
    worker: Worker<WorkerDrawable>,
}
impl Acquirer {
    pub(super) fn new(layer: Id) -> Result<Self> {
        let lease = LayerLease(unsafe { Obj::retained(layer, "worker CAMetalLayer")? });
        // Selectors are process-lifetime Objective-C runtime identities.
        let selector = objc::sel(c"nextDrawable") as usize;
        let worker = Worker::new(move || lease.acquire(selector as Sel))
            .map_err(|e| Error::Driver(e.to_string()))?;
        Ok(Self { worker })
    }
    pub(super) fn begin(&self) {
        self.worker.request();
    }
    pub(super) fn take(
        &self,
        deadline: Instant,
        wait: WaitMode,
    ) -> std::result::Result<DrawableLease, DeferredReason> {
        let result = self
            .worker
            .take_until(deadline, wait)
            .ok_or(DeferredReason::DrawablePending)?;
        let WorkerDrawable(retained) =
            result.resource.ok_or(DeferredReason::DrawableUnavailable)?;
        Ok(DrawableLease {
            raw: retained.id(),
            _retained: Some(retained),
            worker_ns: Some(result.native_ns),
            held_ns: ns(result.ready_at.elapsed()),
        })
    }
    pub(super) fn quiesce(&self) {
        self.worker.quiesce();
    }
    pub(super) fn stats(&self) -> AcquireStats {
        self.worker.stats()
    }
}
const FEEDBACK_CAPACITY: usize = 256;
struct FeedbackShared {
    queue: Mutex<VecDeque<PresentedSample>>,
    registered: AtomicU64,
    callbacks: AtomicU64,
    timed: AtomicU64,
    untimed: AtomicU64,
    lost: AtomicU64,
}
pub(super) struct Feedback {
    shared: Arc<FeedbackShared>,
    supported: Cell<Option<bool>>,
}
fn host_ns(seconds: f64) -> Option<u64> {
    (seconds.is_finite() && seconds > 0.).then_some((seconds * 1e9) as u64)
}
impl FeedbackShared {
    fn push(&self, sample: PresentedSample) {
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        if sample.presented_host_ns.is_some() {
            self.timed.fetch_add(1, Ordering::Relaxed);
        } else {
            self.untimed.fetch_add(1, Ordering::Relaxed);
        }
        // Never block Core Animation or the render thread on telemetry.
        if let Ok(mut q) = self.queue.try_lock() {
            if q.len() == FEEDBACK_CAPACITY {
                q.pop_front();
                self.lost.fetch_add(1, Ordering::Relaxed);
            }
            q.push_back(sample);
        } else {
            self.lost.fetch_add(1, Ordering::Relaxed);
        }
    }
}
impl Feedback {
    pub(super) fn new() -> Self {
        Self {
            shared: Arc::new(FeedbackShared {
                queue: Mutex::new(VecDeque::with_capacity(FEEDBACK_CAPACITY)),
                registered: AtomicU64::new(0),
                callbacks: AtomicU64::new(0),
                timed: AtomicU64::new(0),
                untimed: AtomicU64::new(0),
                lost: AtomicU64::new(0),
            }),
            supported: Cell::new(None),
        }
    }
    pub(super) fn register(&self, drawable: Id, serial: u64) {
        let handler = objc::sel(c"addPresentedHandler:");
        let supported = if let Some(s) = self.supported.get() {
            s
        } else {
            let s = objc::responds(drawable, handler)
                && objc::responds(drawable, objc::sel(c"presentedTime"))
                && objc::responds(drawable, objc::sel(c"drawableID"));
            self.supported.set(Some(s));
            s
        };
        if !supported {
            return;
        }
        let block = Block {
            isa: ptr::addr_of!(_NSConcreteStackBlock),
            flags: BLOCK_HAS_COPY_DISPOSE | BLOCK_HAS_SIGNATURE,
            reserved: 0,
            invoke: presented,
            descriptor: &DESCRIPTOR,
            context: Arc::as_ptr(&self.shared),
            serial,
            registered_host_ns: host_ns(unsafe { CACurrentMediaTime() }).unwrap_or(0),
        };
        self.shared.registered.fetch_add(1, Ordering::Relaxed);
        // addPresentedHandler copies its escaping block according to the
        // Blocks ABI. Copy/dispose retain/release the captured Arc; the
        // callback never borrows renderer storage or retains a drawable.
        unsafe {
            send1::<(), _>(drawable, handler, &block as *const Block);
        }
    }
    pub(super) fn poll(&self, out: &mut [PresentedSample]) -> PresentationStats {
        let mut drained = 0;
        if let Ok(mut q) = self.shared.queue.try_lock() {
            for slot in out {
                let Some(sample) = q.pop_front() else {
                    break;
                };
                *slot = sample;
                drained += 1;
            }
        }
        PresentationStats {
            registered: self.shared.registered.load(Ordering::Relaxed),
            callbacks: self.shared.callbacks.load(Ordering::Relaxed),
            timed: self.shared.timed.load(Ordering::Relaxed),
            untimed: self.shared.untimed.load(Ordering::Relaxed),
            lost_samples: self.shared.lost.load(Ordering::Relaxed),
            drained,
        }
    }
}
// Apple/Clang Blocks ABI, pointer sized layout on both supported macOS ABIs.
// Descriptor and signature have static lifetime; only libSystem owns the
// copied block allocation. No per-frame Rust allocation for feedback.
unsafe extern "C" {
    static _NSConcreteStackBlock: c_void;
}
const BLOCK_HAS_COPY_DISPOSE: i32 = 1 << 25;
const BLOCK_HAS_SIGNATURE: i32 = 1 << 30;
#[repr(C)]
struct Block {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: unsafe extern "C" fn(*const Block, Id),
    descriptor: *const BlockDescriptor,
    context: *const FeedbackShared,
    serial: u64,
    registered_host_ns: u64,
}
#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
    copy: unsafe extern "C" fn(*mut Block, *const Block),
    dispose: unsafe extern "C" fn(*const Block),
    signature: *const std::ffi::c_char,
}
// Immutable descriptor contains only static function and string pointers.
unsafe impl Sync for BlockDescriptor {}
static DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: size_of::<Block>(),
    copy: copy_block,
    dispose: dispose_block,
    signature: c"v16@?0@8".as_ptr(),
};
unsafe extern "C" fn copy_block(_dst: *mut Block, src: *const Block) {
    unsafe {
        Arc::increment_strong_count((*src).context);
    }
}
unsafe extern "C" fn dispose_block(src: *const Block) {
    unsafe {
        Arc::decrement_strong_count((*src).context);
    }
}
unsafe extern "C" fn presented(block: *const Block, drawable: Id) {
    let b = unsafe { &*block };
    let ctx = unsafe { &*b.context };
    let (id, time) = if drawable.is_null() {
        (0, None)
    } else {
        (
            unsafe { send0::<usize>(drawable, objc::sel(c"drawableID")) } as u64,
            host_ns(unsafe { send0::<f64>(drawable, objc::sel(c"presentedTime")) }),
        )
    };
    ctx.push(PresentedSample {
        serial: b.serial,
        drawable_id: id,
        registered_host_ns: b.registered_host_ns,
        presented_host_ns: time,
        callback_host_ns: host_ns(unsafe { CACurrentMediaTime() }).unwrap_or(0),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feedback_queue_is_bounded_and_zero_time_is_not_display() {
        let f = Feedback::new();
        for serial in 0..(FEEDBACK_CAPACITY + 12) as u64 {
            f.shared.push(PresentedSample {
                serial,
                presented_host_ns: (serial % 2 == 0).then_some(serial + 1),
                ..Default::default()
            });
        }
        let mut out = [PresentedSample::default(); FEEDBACK_CAPACITY];
        let stats = f.poll(&mut out);
        assert_eq!(stats.drained, FEEDBACK_CAPACITY);
        assert_eq!(stats.lost_samples, 12);
        assert_eq!(stats.callbacks, (FEEDBACK_CAPACITY + 12) as u64);
        assert_eq!(stats.callbacks, stats.timed + stats.untimed);
        assert_eq!(out[0].serial, 12);
        assert_eq!(host_ns(0.), None);
        assert_eq!(host_ns(f64::NAN), None);
        assert_eq!(f.poll(&mut out).drained, 0);
    }
}
