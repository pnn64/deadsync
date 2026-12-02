//! Tracks raw input already posted to the application, independently of debounce.
//!
//! An empty queue does not prove that a driver has delivered every older native
//! event. It does let the game avoid settling timers ahead of its own backlog.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Instant;

#[derive(Clone, Debug, Default)]
pub(crate) struct PendingInputs(Arc<AtomicUsize>);

impl PendingInputs {
    /// Create before posting an event, and retain through its entire handler.
    pub(crate) fn track(&self) -> InputDeliveryGuard {
        self.0.fetch_add(1, Ordering::AcqRel);
        InputDeliveryGuard(self.0.clone())
    }

    fn is_empty(&self) -> bool {
        self.0.load(Ordering::Acquire) == 0
    }
}

/// Owns one queued input, including through rejection or a failed send.
#[derive(Debug)]
pub struct InputDeliveryGuard(Arc<AtomicUsize>);

impl Clone for InputDeliveryGuard {
    fn clone(&self) -> Self {
        self.0.fetch_add(1, Ordering::AcqRel);
        Self(self.0.clone())
    }
}

impl Drop for InputDeliveryGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InputBoundary {
    pub(crate) instant: Instant,
    pub(crate) host_nanos: u64,
}

impl InputBoundary {
    pub(crate) fn capture() -> Self {
        // Host time first: preemption between reads must leave gameplay's
        // boundary no later than the Instant used to settle debounce.
        let host_nanos = deadlib_platform::host_time::now_nanos();
        let instant = Instant::now();
        Self {
            instant,
            host_nanos,
        }
    }

    pub(crate) fn advance_if_drained(&mut self, pending: &PendingInputs, candidate: Self) -> bool {
        // The candidate must be captured before this check. An event published
        // afterward then cannot make this boundary follow its publication.
        if !pending.is_empty() {
            return false;
        }
        *self = candidate;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::UserEvent;
    use deadlib_platform::input::{KeyCode, RawKeyboardEvent};
    use deadsync_input::{InputBinding, Keymap, VirtualAction, keymap::InputState};
    use std::time::Duration;

    fn raw(pressed: bool, timestamp: Instant, host_nanos: u64) -> RawKeyboardEvent {
        RawKeyboardEvent {
            code: KeyCode::ArrowLeft,
            pressed,
            repeat: false,
            timestamp,
            host_nanos,
        }
    }

    fn boundary(start: Instant, millis: u64) -> InputBoundary {
        InputBoundary {
            instant: start + Duration::from_millis(millis),
            host_nanos: 1_000_000_000 + millis * 1_000_000,
        }
    }

    #[test]
    fn cloned_events_and_failed_sends_retain_their_delivery_guards() {
        let pending = PendingInputs::default();
        let start = Instant::now();
        let mut settled = boundary(start, 0);
        let event = UserEvent::Key(raw(true, start, 1_000_000_000), pending.track());
        let copied = event.clone();
        assert!(!settled.advance_if_drained(&pending, boundary(start, 100)));
        drop(event);
        assert!(!settled.advance_if_drained(&pending, boundary(start, 200)));

        let (sender, receiver) = std::sync::mpsc::channel();
        drop(receiver);
        let failed = sender.send(copied).unwrap_err();
        assert!(!settled.advance_if_drained(&pending, boundary(start, 300)));
        drop(failed);
        assert!(settled.advance_if_drained(&pending, boundary(start, 400)));
        assert_eq!(settled, boundary(start, 400));
    }

    #[test]
    fn rejected_events_release_after_the_handler_returns() {
        fn handle(event: UserEvent, pending: &PendingInputs) {
            if let UserEvent::Key(_, _delivery) = event {
                assert!(!pending.is_empty());
                return;
            }
        }
        let pending = PendingInputs::default();
        handle(
            UserEvent::Key(raw(true, Instant::now(), 1), pending.track()),
            &pending,
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn queued_chatter_settles_before_timer_flush_after_a_long_stall() {
        let mut keymap = Keymap::default();
        keymap.bind(
            VirtualAction::p1_left,
            &[InputBinding::Key(KeyCode::ArrowLeft)],
        );
        let mut input = InputState::new(&keymap, 0.02);
        let pending = PendingInputs::default();
        let start = Instant::now();
        let mut settled = boundary(start, 0);
        let emitted_at = boundary(start, 500).instant;
        let press = input.key_event(raw(true, start, settled.host_nanos));
        assert_eq!(input.map_key(press, || start).count(), 1);

        // All three edges were posted before the redraw. Handling only part of
        // the batch must not let its timer publish the transient release.
        let release = pending.track();
        let chatter = pending.track();
        let real_release = pending.track();
        let edge = input.key_event(raw(false, boundary(start, 1).instant, 1_001_000_000));
        assert_eq!(input.map_key(edge, || emitted_at).count(), 0);
        drop(release);
        assert!(!settled.advance_if_drained(&pending, boundary(start, 500)));
        assert!(input.next_due(settled.instant, emitted_at).is_none());

        let edge = input.key_event(raw(true, boundary(start, 5).instant, 1_005_000_000));
        assert_eq!(input.map_key(edge, || emitted_at).count(), 0);
        drop(chatter);
        assert!(!settled.advance_if_drained(&pending, boundary(start, 500)));
        assert!(input.next_due(settled.instant, emitted_at).is_none());

        let edge = input.key_event(raw(false, boundary(start, 40).instant, 1_040_000_000));
        let events: Vec<_> = input.map_key(edge, || emitted_at).collect();
        assert!(!events.is_empty());
        assert!(events.iter().all(|event| !event.pressed
            && event.timestamp == boundary(start, 40).instant
            && event.timestamp_host_nanos == 1_040_000_000
            && event.emitted_at == emitted_at));
        drop(real_release);
        assert!(settled.advance_if_drained(&pending, boundary(start, 500)));
        assert!(input.next_due(settled.instant, emitted_at).is_none());
        assert_eq!(input.pressed_action_mask(), 0);
    }

    #[test]
    fn boundary_advances_while_idle_but_input_clear_cannot_drop_queued_events() {
        let pending = PendingInputs::default();
        let mut input = InputState::new(&Keymap::default(), 0.02);
        let start = Instant::now();
        let mut settled = boundary(start, 0);
        assert!(!input.has_pending());
        assert!(settled.advance_if_drained(&pending, boundary(start, 100)));
        let queued = pending.track();
        input.clear();
        assert!(!settled.advance_if_drained(&pending, boundary(start, 200)));
        assert_eq!(settled, boundary(start, 100));
        drop(queued);
        assert!(settled.advance_if_drained(&pending, boundary(start, 300)));
    }
}
