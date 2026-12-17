use super::deferred_sample::DeferredSample;
#[cfg(target_os = "freebsd")]
pub(super) use super::devd::{DevdEvent, DevdWatch};
#[cfg(target_os = "freebsd")]
pub(super) use super::emit_hat_axis_edges;
use super::unix_time::{self, EventTimeCache, EventTimeSample};
pub(super) use super::{BackendHost, GpSystemEvent, PadBackend, PadOrderBackend, uuid_from_bytes};
pub(super) use deadlib_platform::input::{PadCode, PadEvent, PadId};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) struct ReceiptTime {
    sample: DeferredSample<EventTimeSample>,
    cache: EventTimeCache,
}

impl ReceiptTime {
    #[inline(always)]
    pub(super) const fn new() -> Self {
        Self {
            sample: DeferredSample::new(),
            cache: EventTimeCache::new(),
        }
    }

    #[inline(always)]
    pub(super) fn event_time(
        &mut self,
        host: BackendHost,
        sec: i64,
        usec: i64,
    ) -> (std::time::Instant, u64) {
        let sample = self
            .sample
            .get_or_init(|| unix_time::receipt_time(|| host.now_nanos()));
        self.cache.event_time(sample, sec, usec)
    }
}

/// Which path reads keyboard keys, and since when.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyboardOwner {
    /// evdev reads keys; window events do otherwise.
    pub evdev: bool,
    /// Host nanoseconds of the last switch, or 0 before any.
    pub since_nanos: u64,
}

// Bit 0 is `evdev`, the rest `since_nanos`, so both load together.
static KEYBOARD_OWNER: AtomicU64 = AtomicU64::new(0);

#[inline(always)]
pub fn keyboard_owner() -> KeyboardOwner {
    let word = KEYBOARD_OWNER.load(Ordering::Acquire);
    KeyboardOwner {
        evdev: word & 1 != 0,
        since_nanos: word >> 1,
    }
}

// Only the backend thread publishes, so the load and store don't race.
fn publish_keyboard_owner(evdev: bool) {
    if keyboard_owner().evdev != evdev {
        let now = deadlib_platform::host_time::now_nanos();
        KEYBOARD_OWNER.store(now << 1 | u64::from(evdev), Ordering::Release);
    }
}

#[cfg(target_os = "freebsd")]
mod freebsd;
#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "freebsd")]
pub use freebsd::{run, run_pad_only, set_keyboard_capture_enabled, set_keyboard_window_focused};
#[cfg(target_os = "linux")]
pub use linux::{run, run_pad_only, set_keyboard_capture_enabled, set_keyboard_window_focused};
