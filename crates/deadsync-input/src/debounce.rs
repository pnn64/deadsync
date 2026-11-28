#[cfg(test)]
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::InputSource;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DebounceState {
    action_mask: u32,
    source: InputSource,
    held_raw: bool,
    held_reported: bool,
    last_raw_change_time: Instant,
    last_reported_change_time: Instant,
    last_raw_change_host_nanos: u64,
    last_raw_store_time: Instant,
    last_report_time: Instant,
}

const NOT_SCHEDULED: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RetiredInputTime {
    action_mask: u32,
    timestamp: Instant,
    // A raw or between-frame cleanup can precede the next Player update.
    // Native keeps the released input in that update's pre-prune snapshot.
    pending_update: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SlotState {
    state: Option<DebounceState>,
    retired_input: Option<RetiredInputTime>,
    due_at: Option<Instant>,
    scheduled_ix: u32,
    epoch: u32,
}

impl Default for SlotState {
    fn default() -> Self {
        Self {
            state: None,
            retired_input: None,
            due_at: None,
            scheduled_ix: NOT_SCHEDULED,
            epoch: 0,
        }
    }
}

#[derive(Debug, Default)]
pub struct DebounceStore {
    slots: Vec<SlotState>,
    // At most one retired timestamp per physical slot. Preallocated with slots;
    // native's input snapshot remains readable for the update that prunes it.
    retired_slots: Vec<usize>,
    // Indexed min-heap: each slot occurs at most once, so input chatter updates
    // bounded storage instead of appending stale records until the next drain.
    due_slots: Vec<usize>,
    active_len: usize,
    epoch: u32,
}

impl DebounceStore {
    #[inline(always)]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: Vec::new(),
            retired_slots: Vec::new(),
            due_slots: Vec::new(),
            active_len: 0,
            epoch: 0,
        }
    }

    #[inline(always)]
    pub fn clear_and_reserve(&mut self, cap: usize) {
        self.due_slots.clear();
        self.retired_slots.clear();
        self.active_len = 0;
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.slots.fill(SlotState::default());
            self.epoch = 1;
        }
        if self.slots.capacity() < cap {
            self.slots.reserve(cap.saturating_sub(self.slots.len()));
        }
        self.due_slots.reserve(cap);
        self.retired_slots.reserve(cap);
    }

    #[inline(always)]
    pub fn prepare_slots(&mut self, len: usize) {
        self.clear_and_reserve(len);
        if self.slots.len() < len {
            self.slots.resize(len, SlotState::default());
        } else {
            self.slots.truncate(len);
        }
    }

    pub(crate) const fn has_scheduled_work(&self) -> bool {
        !self.due_slots.is_empty()
    }

    pub(crate) fn is_down(&self, slot: usize) -> bool {
        self.slots
            .get(slot)
            .filter(|slot| slot.epoch == self.epoch)
            .and_then(|slot| slot.state)
            .is_some_and(|state| state.held_reported)
    }

    pub(crate) fn pressed_action_mask(&self) -> u32 {
        if self.active_len == 0 {
            return 0;
        }
        let mut mask = 0;
        for slot in &self.slots {
            if slot.epoch == self.epoch
                && let Some(state) = slot.state
                && state.held_reported
            {
                mask |= state.action_mask;
            }
        }
        mask
    }

    pub(crate) fn accumulate_input_ages(&self, now: Instant, ages: &mut [f32; 32]) {
        if self.active_len != 0 {
            for slot in &self.slots {
                if slot.epoch != self.epoch {
                    continue;
                }
                if let Some(state) = slot.state {
                    accumulate_input_age(
                        ages, state.action_mask, state.last_reported_change_time, now,
                    );
                }
            }
        }
        for &slot in &self.retired_slots {
            let slot = &self.slots[slot];
            // A physical re-press replaces its old released timestamp even
            // before the snapshot reaches its next update boundary.
            if slot.state.is_none()
                && let Some(retired) = slot.retired_input
            {
                accumulate_input_age(ages, retired.action_mask, retired.timestamp, now);
            }
        }
    }

    pub(crate) fn begin_input_snapshot(&mut self) {
        self.rebuild_input_snapshot(true);
    }

    pub(crate) fn rebuild_input_snapshot(&mut self, is_update: bool) {
        let mut index = 0;
        while index < self.retired_slots.len() {
            let slot = &mut self.slots[self.retired_slots[index]];
            if let Some(retired) = slot.retired_input.as_mut()
                && retired.pending_update
            {
                if is_update {
                    retired.pending_update = false;
                }
                index += 1;
            } else {
                slot.retired_input = None;
                self.retired_slots.swap_remove(index);
            }
        }
    }

    #[inline(always)]
    fn ensure_slot(&mut self, slot: usize) {
        if slot >= self.slots.len() {
            self.slots.resize(slot + 1, SlotState::default());
        }
        if self.slots[slot].epoch != self.epoch {
            self.slots[slot] = SlotState {
                epoch: self.epoch,
                ..SlotState::default()
            };
        }
    }

    #[inline(always)]
    fn refresh_due_slot(
        &mut self,
        slot: usize,
        old_due_at: Option<Instant>,
        new_due_at: Option<Instant>,
    ) {
        if old_due_at == new_due_at {
            return;
        }
        match (old_due_at, new_due_at) {
            (None, Some(due_at)) => {
                let scheduled_ix = self.due_slots.len();
                self.slots[slot].due_at = Some(due_at);
                self.slots[slot].scheduled_ix = scheduled_ix.min(u32::MAX as usize) as u32;
                self.due_slots.push(slot);
                self.sift_up(scheduled_ix);
            }
            (Some(_), None) => self.unschedule_slot(slot),
            (Some(old_due_at), Some(due_at)) => {
                self.slots[slot].due_at = Some(due_at);
                let ix = self.slots[slot].scheduled_ix as usize;
                // Only one heap direction can be disturbed by a deadline change.
                if due_at < old_due_at {
                    self.sift_up(ix);
                } else {
                    self.sift_down(ix);
                }
            }
            (None, None) => {}
        }
    }

    #[inline(always)]
    fn unschedule_slot(&mut self, slot: usize) {
        let scheduled_ix = self.slots[slot].scheduled_ix as usize;
        debug_assert!(scheduled_ix < self.due_slots.len());
        self.due_slots.swap_remove(scheduled_ix);
        self.slots[slot].due_at = None;
        self.slots[slot].scheduled_ix = NOT_SCHEDULED;
        if scheduled_ix < self.due_slots.len() {
            let moved_slot = self.due_slots[scheduled_ix];
            self.slots[moved_slot].scheduled_ix = scheduled_ix as u32;
            self.repair_due_slot(moved_slot);
        }
    }

    #[inline(always)]
    fn due_slot_lt(&self, lhs: usize, rhs: usize) -> bool {
        let lhs_due = self.slots[lhs]
            .due_at
            .expect("scheduled debounce slot must have a deadline");
        let rhs_due = self.slots[rhs]
            .due_at
            .expect("scheduled debounce slot must have a deadline");
        (lhs_due, lhs) < (rhs_due, rhs)
    }

    #[inline(always)]
    fn sift_up(&mut self, mut ix: usize) -> usize {
        if ix == 0 {
            return ix;
        }
        let start = ix;
        let slot = self.due_slots[ix];
        let key = (
            self.slots[slot]
                .due_at
                .expect("scheduled debounce slot must have a deadline"),
            slot,
        );
        while ix != 0 {
            let parent = (ix - 1) / 2;
            let parent_slot = self.due_slots[parent];
            let parent_key = (
                self.slots[parent_slot]
                    .due_at
                    .expect("scheduled debounce slot must have a deadline"),
                parent_slot,
            );
            if key >= parent_key {
                break;
            }
            self.due_slots[ix] = parent_slot;
            self.slots[parent_slot].scheduled_ix = ix as u32;
            ix = parent;
        }
        if ix != start {
            self.due_slots[ix] = slot;
            self.slots[slot].scheduled_ix = ix as u32;
        }
        ix
    }

    #[inline(always)]
    fn sift_down(&mut self, mut ix: usize) {
        let mut left = ix.saturating_mul(2).saturating_add(1);
        if left >= self.due_slots.len() {
            return;
        }
        let start = ix;
        let slot = self.due_slots[ix];
        let key = (
            self.slots[slot]
                .due_at
                .expect("scheduled debounce slot must have a deadline"),
            slot,
        );
        loop {
            let right = left + 1;
            let child = if right < self.due_slots.len()
                && self.due_slot_lt(self.due_slots[right], self.due_slots[left])
            {
                right
            } else {
                left
            };
            let child_slot = self.due_slots[child];
            let child_key = (
                self.slots[child_slot]
                    .due_at
                    .expect("scheduled debounce slot must have a deadline"),
                child_slot,
            );
            if child_key >= key {
                break;
            }
            self.due_slots[ix] = child_slot;
            self.slots[child_slot].scheduled_ix = ix as u32;
            ix = child;
            left = ix.saturating_mul(2).saturating_add(1);
            if left >= self.due_slots.len() {
                break;
            }
        }
        if ix != start {
            self.due_slots[ix] = slot;
            self.slots[slot].scheduled_ix = ix as u32;
        }
    }

    #[inline(always)]
    fn repair_due_slot(&mut self, slot: usize) {
        let ix = self.slots[slot].scheduled_ix as usize;
        // Moving upward already establishes order with both children.
        if self.sift_up(ix) == ix {
            self.sift_down(ix);
        }
    }

    #[inline(always)]
    fn next_due_slot(&self, now: Instant) -> Option<(usize, Instant)> {
        let &slot = self.due_slots.first()?;
        let due_at = self.slots[slot]
            .due_at
            .expect("scheduled debounce slot must have a deadline");
        if due_at > now {
            return None;
        }
        Some((slot, due_at))
    }
}

fn accumulate_input_age(
    ages: &mut [f32; 32],
    mut actions: u32,
    timestamp: Instant,
    now: Instant,
) {
    // GetSecsHeld measures the original timestamp of a reported transition,
    // including releases. InputMapper takes the maximum over physical bindings.
    let seconds = now.saturating_duration_since(timestamp).as_secs_f32();
    while actions != 0 {
        let action = actions.trailing_zeros() as usize;
        actions &= actions - 1;
        ages[action] = ages[action].max(seconds);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DebouncedEdge {
    pub action_mask: u32,
    pub input_slot: u32,
    pub pressed: bool,
    pub source: InputSource,
    pub timestamp: Instant,
    pub timestamp_host_nanos: u64,
    pub stored_at: Instant,
    pub emitted_at: Instant,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DebounceEdges {
    pub first: Option<DebouncedEdge>,
    pub second: Option<DebouncedEdge>,
}

/// The longest an input can take to reach the main thread after its
/// timestamp: a backend thread waking and the hop across. A decision about a
/// moment waits this long past it, so no input from before that moment is
/// still on its way, and the same presses always give the same result.
pub const INPUT_ARRIVAL_SLACK: Duration = Duration::from_millis(10);

#[derive(Clone, Copy, Debug)]
pub struct DebounceWindows {
    window: Duration,
}

impl DebounceWindows {
    #[inline(always)]
    #[must_use]
    pub const fn uniform(window: Duration) -> Self {
        // ITGmania InputFilter parity: one global debounce window gates both
        // press and release edges for every input binding.
        Self { window }
    }

    #[inline(always)]
    const fn prune_window(self) -> Duration {
        self.window
    }
}

#[inline(always)]
fn instant_delta_us(target: Instant, now: Instant) -> i128 {
    if target >= now {
        target.duration_since(now).as_micros() as i128
    } else {
        -(now.duration_since(target).as_micros() as i128)
    }
}

#[inline(always)]
fn due_delta_us(due_at: Option<Instant>, now: Instant) -> Option<i128> {
    due_at.map(|due_at| instant_delta_us(due_at, now))
}

#[inline(always)]
const fn debounced_edge(
    state: DebounceState,
    input_slot: u32,
    pressed: bool,
    emitted_at: Instant,
) -> DebouncedEdge {
    DebouncedEdge {
        action_mask: state.action_mask,
        input_slot,
        pressed,
        source: state.source,
        timestamp: state.last_raw_change_time,
        timestamp_host_nanos: state.last_raw_change_host_nanos,
        stored_at: state.last_raw_store_time,
        emitted_at,
    }
}

/// The moment a pending edge reports: once it has happened and a window has
/// passed since the last report, whichever comes later. It depends only on
/// event times, never on when a thread got to the edge.
#[inline(always)]
fn debounce_report_time(state: DebounceState, windows: DebounceWindows) -> Option<Instant> {
    let allowed_at = state.last_report_time.checked_add(windows.window)?;
    Some(allowed_at.max(state.last_raw_change_time))
}

/// Reports the pending edge if it reports by `decide_at`, an event time;
/// `emitted_at` is when this thread did so, for diagnostics.
#[inline(always)]
fn debounce_emit_if_due(
    state: &mut DebounceState,
    input_slot: u32,
    decide_at: Instant,
    emitted_at: Instant,
    windows: DebounceWindows,
) -> Option<DebouncedEdge> {
    // ITGmania parity: the debounce gate compares against the last reported edge,
    // not just the last raw edge, so chatter inside the window is suppressed.
    if state.held_raw == state.held_reported {
        return None;
    }
    let report_time = debounce_report_time(*state, windows)?;
    if decide_at < report_time {
        return None;
    }
    state.last_report_time = report_time;
    state.held_reported = state.held_raw;
    state.last_reported_change_time = state.last_raw_change_time;
    Some(debounced_edge(*state, input_slot, state.held_reported, emitted_at))
}

/// Stores a raw edge stamped `timestamp` and received at `now`. Every
/// decision is made at `timestamp`; a slot's edges arrive in time order.
#[inline(always)]
fn debounce_step(
    state: &mut DebounceState,
    action_mask: u32,
    source: InputSource,
    pressed: bool,
    timestamp: Instant,
    timestamp_host_nanos: u64,
    now: Instant,
    input_slot: u32,
    windows: DebounceWindows,
) -> DebounceEdges {
    // ITGmania InputFilter parity: flush any due delayed edge before storing
    // the new raw state, so a delayed release can still report just ahead of a
    // later repress instead of being silently lost.
    let first = debounce_emit_if_due(state, input_slot, timestamp, now, windows);
    let second = if state.held_raw != pressed {
        state.action_mask = action_mask;
        state.source = source;
        state.held_raw = pressed;
        state.last_raw_change_time = timestamp;
        state.last_raw_change_host_nanos = timestamp_host_nanos;
        state.last_raw_store_time = now;
        debounce_emit_if_due(state, input_slot, timestamp, now, windows)
    } else {
        // The first check already handled this unchanged raw state.
        None
    };
    DebounceEdges { first, second }
}

#[cold]
fn log_debounce_store(
    slot: usize,
    action_mask: u32,
    source: InputSource,
    pressed: bool,
    before_state: Option<DebounceState>,
    after_state: Option<DebounceState>,
    edges: DebounceEdges,
    due_at: Option<Instant>,
    active_len: usize,
    now: Instant,
) {
    log::debug!(
        concat!(
            "INPUT DEBOUNCE EDGE: slot={} source={:?} action_mask={:#010x} raw_pressed={} ",
            "before_held_raw={:?} before_held_reported={:?} ",
            "after_held_raw={:?} after_held_reported={:?} ",
            "emitted_first={} emitted_second={} first_pressed={:?} second_pressed={:?} ",
            "due_us={:?} active_len={}"
        ),
        slot,
        source,
        action_mask,
        pressed,
        before_state.map(|state| state.held_raw),
        before_state.map(|state| state.held_reported),
        after_state.map(|state| state.held_raw),
        after_state.map(|state| state.held_reported),
        edges.first.is_some(),
        edges.second.is_some(),
        edges.first.map(|edge| edge.pressed),
        edges.second.map(|edge| edge.pressed),
        due_delta_us(due_at, now),
        active_len,
    );
}

#[cold]
fn log_debounce_due(
    slot: usize,
    edge: DebouncedEdge,
    after_state: Option<DebounceState>,
    due_at: Option<Instant>,
    active_len: usize,
    now: Instant,
) {
    log::debug!(
        concat!(
            "INPUT DEBOUNCE DUE: slot={} source={:?} action_mask={:#010x} pressed={} ",
            "after_held_raw={:?} after_held_reported={:?} next_due_us={:?} active_len={}"
        ),
        slot,
        edge.source,
        edge.action_mask,
        edge.pressed,
        after_state.map(|state| state.held_raw),
        after_state.map(|state| state.held_reported),
        due_delta_us(due_at, now),
        active_len,
    );
}

#[inline(always)]
fn should_prune_debounce_state(
    state: DebounceState,
    now: Instant,
    windows: DebounceWindows,
) -> bool {
    !state.held_raw
        && !state.held_reported
        && now.duration_since(state.last_report_time) >= windows.prune_window()
}

#[inline(always)]
fn debounce_due_at(state: DebounceState, windows: DebounceWindows) -> Option<Instant> {
    if state.held_raw && state.held_reported {
        return None;
    }
    // Pending edges and fully released slots share the same deadline. Retaining
    // released state for one window keeps a rapid repress gated by its release.
    state.last_report_time.checked_add(windows.window)
}

/// Settles a slot whose deadline has passed by `settled`, the time by which
/// every input has arrived; `now` dates the emitted edge.
#[inline(always)]
fn resolve_due_slot(
    slot_state: &mut SlotState,
    input_slot: u32,
    settled: Instant,
    now: Instant,
    windows: DebounceWindows,
) -> (Option<DebouncedEdge>, bool, Option<Instant>) {
    let Some(mut state) = slot_state.state else {
        return (None, false, None);
    };
    if state.held_raw && state.held_reported {
        return (None, false, None);
    }
    if settled.duration_since(state.last_report_time) < windows.window {
        return (
            None,
            false,
            state.last_report_time.checked_add(windows.window),
        );
    }
    if !state.held_raw && !state.held_reported {
        slot_state.retired_input = Some(RetiredInputTime {
            action_mask: state.action_mask,
            timestamp: state.last_reported_change_time,
            // Native cleanup uses `>` rather than `>=`. At equality the
            // released map entry survives until the next input update as well.
            pending_update: settled.duration_since(state.last_report_time) == windows.window,
        });
        slot_state.state = None;
        return (None, true, None);
    }

    let Some(report_time) = debounce_report_time(state, windows) else {
        return (None, false, None);
    };
    state.last_report_time = report_time;
    state.held_reported = state.held_raw;
    state.last_reported_change_time = state.last_raw_change_time;
    let edge = debounced_edge(state, input_slot, state.held_reported, now);
    if !state.held_raw && windows.window.is_zero() {
        slot_state.retired_input = Some(RetiredInputTime {
            action_mask: state.action_mask,
            timestamp: state.last_reported_change_time,
            pending_update: true,
        });
        slot_state.state = None;
        return (Some(edge), true, None);
    }
    let new_due_at = if state.held_raw {
        None
    } else {
        report_time.checked_add(windows.prune_window())
    };
    slot_state.state = Some(state);
    (Some(edge), false, new_due_at)
}

#[cfg(test)]
fn debounce_input_edge_in_store(
    states: &Mutex<DebounceStore>,
    slot: usize,
    action_mask: u32,
    source: InputSource,
    pressed: bool,
    timestamp: Instant,
    timestamp_host_nanos: u64,
    windows: DebounceWindows,
) -> DebounceEdges {
    let mut states = states.lock().unwrap();
    debounce_input_edge_in_store_mut(
        &mut states,
        slot,
        action_mask,
        source,
        pressed,
        timestamp,
        timestamp_host_nanos,
        windows,
        || timestamp,
    )
}

/// Debounces a physical edge, reading receipt time only when its state can change.
///
/// `now` is called at most once; raw timestamps are preserved independently.
///
/// # Panics
///
/// Panics if an internal state invariant is violated.
pub fn debounce_input_edge_in_store_mut(
    states: &mut DebounceStore,
    slot: usize,
    action_mask: u32,
    source: InputSource,
    pressed: bool,
    timestamp: Instant,
    timestamp_host_nanos: u64,
    windows: DebounceWindows,
    now: impl FnOnce() -> Instant,
) -> DebounceEdges {
    states.ensure_slot(slot);
    // Native backends can repeat a held value (IOHID deliberately does). Once
    // raw and reported state agree, another identical value cannot emit,
    // reschedule, or update timestamps.
    if states.slots[slot]
        .state
        .is_some_and(|state| state.held_raw == pressed && state.held_reported == pressed)
    {
        return DebounceEdges::default();
    }
    let debug_log = log::log_enabled!(log::Level::Debug);
    if states.slots[slot].state.is_none() && !pressed && !debug_log {
        return DebounceEdges::default();
    }
    let now = now();
    // Decisions are made at the edge's own timestamp; `now`, its receipt,
    // only dates diagnostics.
    if states.slots[slot].state.is_some_and(|state| {
        state.held_raw == pressed
            && state.held_reported != pressed
            && debounce_report_time(state, windows).is_none_or(|report| timestamp < report)
    }) {
        return DebounceEdges::default();
    }
    let input_slot = slot.min(u32::MAX as usize) as u32;
    let was_empty = states.slots[slot].state.is_none();
    let had_retired_input = states.slots[slot].retired_input.is_some();
    let old_due_at = states.slots[slot].due_at;
    let before_state = if debug_log {
        states.slots[slot].state
    } else {
        None
    };

    let (edges, prune, new_due_at) = {
        let slot_state = &mut states.slots[slot];
        let state = slot_state.state.get_or_insert_with(|| DebounceState {
            action_mask,
            source,
            held_raw: false,
            held_reported: false,
            last_raw_change_time: timestamp,
            last_reported_change_time: timestamp,
            last_raw_change_host_nanos: timestamp_host_nanos,
            last_raw_store_time: now,
            last_report_time: timestamp
                .checked_sub(windows.prune_window())
                .unwrap_or(timestamp),
        });
        let edges = debounce_step(
            state,
            action_mask,
            source,
            pressed,
            timestamp,
            timestamp_host_nanos,
            now,
            input_slot,
            windows,
        );
        let prune = should_prune_debounce_state(*state, timestamp, windows);
        let new_due_at = if prune {
            if !was_empty || edges.first.is_some() || edges.second.is_some() {
                slot_state.retired_input = Some(RetiredInputTime {
                    action_mask: state.action_mask,
                    timestamp: state.last_reported_change_time,
                    pending_update: true,
                });
            }
            slot_state.state = None;
            None
        } else {
            debounce_due_at(*state, windows)
        };
        (edges, prune, new_due_at)
    };

    if prune && !had_retired_input && states.slots[slot].retired_input.is_some() {
        states.retired_slots.push(slot);
    }
    if was_empty {
        if !prune {
            states.active_len += 1;
        }
    } else if prune {
        states.active_len = states.active_len.saturating_sub(1);
    }
    states.refresh_due_slot(slot, old_due_at, new_due_at);
    if debug_log {
        log_debounce_store(
            slot,
            action_mask,
            source,
            pressed,
            before_state,
            states.slots[slot].state,
            edges,
            states.slots[slot].due_at,
            states.active_len,
            now,
        );
    }
    edges
}

#[cfg(test)]
fn emit_due_debounce_edges_from(
    states: &Mutex<DebounceStore>,
    now: Instant,
    windows: DebounceWindows,
    mut emit: impl FnMut(DebouncedEdge),
) -> bool {
    let mut states = states.lock().unwrap();
    let mut flushed = false;
    while let Some(edge) = next_due_edge(&mut states, now, windows) {
        flushed = true;
        emit(edge);
    }
    flushed
}

/// Removes one due edge, preserving its physical timestamp.
///
/// Maintenance of expired slots precedes the next edge and uses the per-slot
/// due heap; no live-slot scan is required.
pub(crate) fn next_due_edge(
    states: &mut DebounceStore,
    now: Instant,
    windows: DebounceWindows,
) -> Option<DebouncedEdge> {
    next_due_edge_for_snapshot(states, now, windows, false)
}

pub(crate) fn next_due_edge_between_snapshots(
    states: &mut DebounceStore,
    now: Instant,
    windows: DebounceWindows,
) -> Option<DebouncedEdge> {
    next_due_edge_for_snapshot(states, now, windows, true)
}

fn next_due_edge_for_snapshot(
    states: &mut DebounceStore,
    now: Instant,
    windows: DebounceWindows,
    between_snapshots: bool,
) -> Option<DebouncedEdge> {
    // A raw edge from before a deadline may still be on its way, and could
    // change what the deadline reports; settle only what every input has
    // reached.
    let settled = now.checked_sub(INPUT_ARRIVAL_SLACK)?;
    while let Some((next_slot, old_due_at)) = states.next_due_slot(settled) {
        let had_retired_input = states.slots[next_slot].retired_input.is_some();
        let (edge, remove, new_due_at, after_state) = {
            let slot_state = &mut states.slots[next_slot];
            let input_slot = next_slot.min(u32::MAX as usize) as u32;
            let (edge, remove, new_due_at) =
                resolve_due_slot(slot_state, input_slot, settled, now, windows);
            (edge, remove, new_due_at, slot_state.state)
        };

        if remove {
            states.active_len = states.active_len.saturating_sub(1);
            if between_snapshots
                && let Some(retired) = states.slots[next_slot].retired_input.as_mut()
            {
                retired.pending_update = true;
            }
            if !had_retired_input {
                states.retired_slots.push(next_slot);
            }
        }
        // A delayed release keeps its slot for cleanup. Update its deadline
        // directly instead of removing and reinserting the same heap entry.
        states.refresh_due_slot(next_slot, Some(old_due_at), new_due_at);
        if let Some(edge) = edge
            && log::log_enabled!(log::Level::Debug)
        {
            log_debounce_due(
                next_slot,
                edge,
                after_state,
                states.slots[next_slot].due_at,
                states.active_len,
                now,
            );
        }
        if edge.is_some() {
            return edge;
        }
    }
    None
}


#[cfg(test)]
mod tests {
    use super::*;

    const TEST_MASK: u32 = 1 << 3;
    const TEST_SLOT: u32 = 7;

    fn base_state(now: Instant, window: Duration) -> DebounceState {
        DebounceState {
            action_mask: TEST_MASK,
            source: InputSource::Keyboard,
            held_raw: false,
            held_reported: false,
            last_raw_change_time: now,
            last_reported_change_time: now,
            last_raw_change_host_nanos: 0,
            last_raw_store_time: now,
            last_report_time: now.checked_sub(window).unwrap_or(now),
        }
    }

    fn assert_edge(
        edge: Option<DebouncedEdge>,
        action_mask: u32,
        source: InputSource,
        pressed: bool,
        timestamp: Instant,
        timestamp_host_nanos: u64,
        stored_at: Instant,
        emitted_at: Instant,
    ) {
        let edge = edge.expect("expected debounced edge");
        assert_eq!(edge.action_mask, action_mask);
        assert_eq!(edge.input_slot, TEST_SLOT);
        assert_eq!(edge.source, source);
        assert_eq!(edge.pressed, pressed);
        assert_eq!(edge.timestamp, timestamp);
        assert_eq!(edge.timestamp_host_nanos, timestamp_host_nanos);
        assert_eq!(edge.stored_at, stored_at);
        assert_eq!(edge.emitted_at, emitted_at);
    }

    #[test]
    fn clear_and_reserve_presizes_bounded_schedule() {
        let mut store = DebounceStore::new();
        store.clear_and_reserve(8);
        assert!(store.slots.capacity() >= 8);
        assert!(store.due_slots.capacity() >= 8);

        store.clear_and_reserve(16);
        assert!(store.slots.capacity() >= 16);
        assert!(store.due_slots.capacity() >= 16);
    }

    #[test]
    fn first_released_value_keeps_slot_empty_and_next_press_exact() {
        let windows = DebounceWindows::uniform(Duration::from_millis(20));
        let timestamp = Instant::now();
        let mut store = DebounceStore::new();
        store.prepare_slots(1);

        let released = debounce_input_edge_in_store_mut(
            &mut store,
            0,
            TEST_MASK,
            InputSource::Keyboard,
            false,
            timestamp,
            10,
            windows,
            || timestamp,
        );
        assert!(released.first.is_none());
        assert!(released.second.is_none());
        assert!(store.slots[0].state.is_none());
        assert!(store.slots[0].due_at.is_none());
        assert!(store.due_slots.is_empty());
        assert_eq!(store.active_len, 0);

        let pressed = debounce_input_edge_in_store_mut(
            &mut store,
            0,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            timestamp,
            11,
            windows,
            || timestamp,
        );
        let edge = pressed.second.expect("first press emits immediately");
        assert!(pressed.first.is_none());
        assert!(edge.pressed);
        assert_eq!(edge.timestamp, timestamp);
        assert_eq!(edge.timestamp_host_nanos, 11);
        assert_eq!(store.active_len, 1);
    }

    #[test]
    fn debounce_keeps_short_tap_and_delays_release() {
        let window = Duration::from_millis(20);
        let windows = DebounceWindows::uniform(window);
        let t0 = Instant::now();
        let t0_host = 100;
        let mut state = base_state(t0, window);

        let press = debounce_step(
            &mut state,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            t0,
            t0_host,
            t0,
            TEST_SLOT,
            windows,
        );
        assert!(press.first.is_none());
        assert_edge(
            press.second,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            t0,
            t0_host,
            t0,
            t0,
        );

        let release_ts = t0 + Duration::from_millis(1);
        let release_host = 101;
        let release = debounce_step(
            &mut state,
            TEST_MASK,
            InputSource::Keyboard,
            false,
            release_ts,
            release_host,
            release_ts,
            TEST_SLOT,
            windows,
        );
        assert!(release.first.is_none());
        assert!(release.second.is_none());

        assert_edge(
            debounce_emit_if_due(
                &mut state,
                TEST_SLOT,
                t0 + Duration::from_millis(21),
                t0 + Duration::from_millis(21),
                windows,
            ),
            TEST_MASK,
            InputSource::Keyboard,
            false,
            release_ts,
            release_host,
            release_ts,
            t0 + Duration::from_millis(21),
        );
    }

    #[test]
    fn debounce_cancels_quick_release_repress_chatter() {
        let window = Duration::from_millis(20);
        let windows = DebounceWindows::uniform(window);
        let t0 = Instant::now();
        let mut state = base_state(t0, window);

        let press = debounce_step(
            &mut state,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            t0,
            100,
            t0,
            TEST_SLOT,
            windows,
        );
        assert!(press.first.is_none());
        assert!(press.second.is_some());

        let release_ts = t0 + Duration::from_millis(1);
        let release = debounce_step(
            &mut state,
            TEST_MASK,
            InputSource::Keyboard,
            false,
            release_ts,
            101,
            release_ts,
            TEST_SLOT,
            windows,
        );
        assert!(release.first.is_none());
        assert!(release.second.is_none());

        let repress_ts = t0 + Duration::from_millis(5);
        let repress = debounce_step(
            &mut state,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            repress_ts,
            105,
            repress_ts,
            TEST_SLOT,
            windows,
        );
        assert!(repress.first.is_none());
        assert!(repress.second.is_none());

        assert_eq!(
            debounce_emit_if_due(
                &mut state,
                TEST_SLOT,
                t0 + Duration::from_millis(25),
                t0 + Duration::from_millis(25),
                windows,
            ),
            None
        );
    }

    #[test]
    fn settled_duplicate_skips_clock_independent_state_changes() {
        let window = Duration::from_millis(20);
        let windows = DebounceWindows::uniform(window);
        let timestamp = Instant::now();
        let mut store = DebounceStore::new();
        store.prepare_slots(1);

        let press = debounce_input_edge_in_store_mut(
            &mut store,
            0,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            timestamp,
            100,
            windows,
            || timestamp,
        );
        assert!(press.second.is_some());
        let before = store.slots[0];

        let duplicate = debounce_input_edge_in_store_mut(
            &mut store,
            0,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            timestamp + Duration::from_secs(1),
            999,
            windows,
            || timestamp,
        );

        assert!(duplicate.first.is_none());
        assert!(duplicate.second.is_none());
        assert_eq!(store.slots[0].due_at, before.due_at);
        let after = store.slots[0].state.expect("settled state");
        let before = before.state.expect("settled state");
        assert_eq!(after.last_raw_change_time, before.last_raw_change_time);
        assert_eq!(
            after.last_raw_change_host_nanos,
            before.last_raw_change_host_nanos
        );
        assert_eq!(after.last_raw_store_time, before.last_raw_store_time);
        assert_eq!(after.last_report_time, before.last_report_time);
    }

    #[test]
    fn pending_duplicate_preserves_state_until_its_window_is_due() {
        let window = Duration::from_millis(200);
        let windows = DebounceWindows::uniform(window);
        let timestamp = Instant::now();
        let mut store = DebounceStore::new();
        store.prepare_slots(1);
        let feed = |store: &mut DebounceStore, pressed, at: Duration, host, received: Duration| {
            debounce_input_edge_in_store_mut(
                store,
                0,
                TEST_MASK,
                InputSource::Keyboard,
                pressed,
                timestamp + at,
                host,
                windows,
                || timestamp + received,
            )
        };
        assert!(feed(&mut store, true, Duration::ZERO, 100, Duration::ZERO).second.is_some());
        let release = feed(&mut store, false, Duration::ZERO, 101, Duration::ZERO);
        assert!(release.first.is_none() && release.second.is_none());

        // A repeated value stamped inside the window changes nothing, however
        // late it arrives.
        let late = feed(&mut store, false, Duration::from_millis(150), 999, Duration::from_secs(1));
        assert!(late.first.is_none() && late.second.is_none());
        let pending = store.slots[0].state.expect("pending release");
        assert_eq!(pending.last_raw_change_host_nanos, 101);
        assert!(pending.held_reported);

        // One stamped once the window has passed reports the pending release.
        let due = feed(&mut store, false, window, 1_000, window + Duration::from_millis(1));
        let edge = due.first.expect("due release");
        assert!(!edge.pressed);
        assert_eq!(edge.timestamp, timestamp);
        assert!(due.second.is_none());
    }

    #[test]
    fn reported_edges_depend_only_on_event_times() {
        // Taps with chatter, and a release only the timer reports. Each event
        // is received late by its own delay, up to the arrival slack, and the
        // timer runs at different rates.
        const RAW: [(bool, u64); 12] = [
            (true, 0),
            (false, 3),
            (true, 9),
            (false, 40),
            (true, 52),
            (false, 55),
            (true, 90),
            (false, 105),
            (true, 108),
            (false, 130),
            (true, 150),
            (false, 155),
        ];
        let windows = DebounceWindows::uniform(Duration::from_millis(20));
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let run = |delays: [u64; 12], flush_every: u64| {
            let mut store = DebounceStore::new();
            store.prepare_slots(1);
            let mut edges = Vec::new();
            let mut clock = 0;
            let mut flush_until = |store: &mut DebounceStore, until: u64, edges: &mut Vec<_>| {
                while clock + flush_every <= until {
                    clock += flush_every;
                    while let Some(edge) = next_due_edge(store, at(clock), windows) {
                        edges.push((edge.pressed, edge.timestamp));
                    }
                }
            };
            let mut last_received = 0;
            for ((pressed, stamp), delay) in RAW.into_iter().zip(delays) {
                let received = stamp + delay;
                assert!(received >= last_received, "one input's events arrive in order");
                last_received = received;
                flush_until(&mut store, received, &mut edges);
                let step = debounce_input_edge_in_store_mut(
                    &mut store,
                    0,
                    TEST_MASK,
                    InputSource::Gamepad,
                    pressed,
                    at(stamp),
                    stamp,
                    windows,
                    || at(received),
                );
                edges.extend(
                    step.first
                        .into_iter()
                        .chain(step.second)
                        .map(|edge| (edge.pressed, edge.timestamp)),
                );
            }
            flush_until(&mut store, 300, &mut edges);
            edges
        };
        let reference = run([0; 12], 1);
        assert_eq!(
            reference,
            [
                (true, at(0)),
                (false, at(40)),
                (true, at(90)),
                (false, at(130)),
                (true, at(150)),
                (false, at(155)),
            ]
        );
        // In the first jittered run the release stamped 105 ms, inside the
        // window after the press at 90 ms, arrives at 115 ms, after it.
        let jittered = [
            [9, 6, 0, 10, 0, 7, 0, 10, 7, 10, 0, 5],
            [0, 10, 4, 0, 10, 8, 3, 0, 10, 0, 10, 6],
        ];
        for (delays, flush_every) in [
            ([0; 12], 7),
            (jittered[0], 1),
            (jittered[0], 5),
            (jittered[1], 16),
            ([10; 12], 3),
        ] {
            assert_eq!(
                run(delays, flush_every),
                reference,
                "delays {delays:?} ms, flushed every {flush_every} ms"
            );
        }
    }

    #[test]
    fn debounce_flushes_due_release_before_new_press() {
        let window = Duration::from_millis(20);
        let windows = DebounceWindows::uniform(window);
        let t0 = Instant::now();
        let mut state = base_state(t0, window);

        let press = debounce_step(
            &mut state,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            t0,
            100,
            t0,
            TEST_SLOT,
            windows,
        );
        assert!(press.first.is_none());
        assert!(press.second.is_some());

        let release_ts = t0 + Duration::from_millis(1);
        let release = debounce_step(
            &mut state,
            TEST_MASK,
            InputSource::Keyboard,
            false,
            release_ts,
            101,
            release_ts,
            TEST_SLOT,
            windows,
        );
        assert!(release.first.is_none());
        assert!(release.second.is_none());

        let repress_ts = t0 + Duration::from_millis(30);
        let repress = debounce_step(
            &mut state,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            repress_ts,
            130,
            repress_ts,
            TEST_SLOT,
            windows,
        );
        assert_edge(
            repress.first,
            TEST_MASK,
            InputSource::Keyboard,
            false,
            release_ts,
            101,
            release_ts,
            repress_ts,
        );
        assert!(repress.second.is_none());

        assert_edge(
            debounce_emit_if_due(
                &mut state,
                TEST_SLOT,
                t0 + Duration::from_millis(50),
                t0 + Duration::from_millis(50),
                windows,
            ),
            TEST_MASK,
            InputSource::Keyboard,
            true,
            repress_ts,
            130,
            repress_ts,
            t0 + Duration::from_millis(50),
        );
    }

    #[test]
    fn due_queue_emits_slots_in_due_order() {
        let window = Duration::from_millis(20);
        let windows = DebounceWindows::uniform(window);
        let states = Mutex::new(DebounceStore::new());
        let t0 = Instant::now();

        let press0 = debounce_input_edge_in_store(
            &states,
            0,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            t0,
            100,
            windows,
        );
        assert!(press0.first.is_none());
        assert!(press0.second.is_some());

        let release0_ts = t0 + Duration::from_millis(1);
        let release0 = debounce_input_edge_in_store(
            &states,
            0,
            TEST_MASK,
            InputSource::Keyboard,
            false,
            release0_ts,
            101,
            windows,
        );
        assert!(release0.first.is_none());
        assert!(release0.second.is_none());

        let press1_ts = t0 + Duration::from_millis(5);
        let press1 = debounce_input_edge_in_store(
            &states,
            1,
            TEST_MASK << 1,
            InputSource::Gamepad,
            true,
            press1_ts,
            200,
            windows,
        );
        assert!(press1.first.is_none());
        assert!(press1.second.is_some());

        let release1_ts = t0 + Duration::from_millis(10);
        let release1 = debounce_input_edge_in_store(
            &states,
            1,
            TEST_MASK << 1,
            InputSource::Gamepad,
            false,
            release1_ts,
            201,
            windows,
        );
        assert!(release1.first.is_none());
        assert!(release1.second.is_none());

        let (due0, due1) = {
            let guard = states.lock().unwrap();
            (
                guard.slots[0].due_at.expect("slot 0 due time"),
                guard.slots[1].due_at.expect("slot 1 due time"),
            )
        };
        assert!(due0 <= due1, "earlier release should become due first");

        let mut emitted = Vec::new();
        assert!(emit_due_debounce_edges_from(
            &states,
            due0 + INPUT_ARRIVAL_SLACK,
            windows,
            |edge| emitted.push(edge)
        ));
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted[0].action_mask, TEST_MASK);
        assert!(!emitted[0].pressed);
        assert_eq!(states.lock().unwrap().active_len, 2);

        emitted.clear();
        assert!(emit_due_debounce_edges_from(
            &states,
            due1 + INPUT_ARRIVAL_SLACK,
            windows,
            |edge| emitted.push(edge)
        ));
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted[0].action_mask, TEST_MASK << 1);
        assert!(!emitted[0].pressed);
        assert_eq!(states.lock().unwrap().active_len, 2);

        emitted.clear();
        assert!(!emit_due_debounce_edges_from(
            &states,
            due0 + window + INPUT_ARRIVAL_SLACK,
            windows,
            |edge| emitted.push(edge)
        ));
        assert!(emitted.is_empty());
        assert_eq!(states.lock().unwrap().active_len, 1);

        emitted.clear();
        assert!(!emit_due_debounce_edges_from(
            &states,
            due1 + window + INPUT_ARRIVAL_SLACK,
            windows,
            |edge| emitted.push(edge)
        ));
        assert!(emitted.is_empty());
        assert_eq!(states.lock().unwrap().active_len, 0);
    }

    #[test]
    fn delayed_releases_keep_deadline_order_after_rescheduling() {
        let t0 = Instant::now();
        let initial_window = Duration::from_millis(20);
        let raw_release = t0 + Duration::from_millis(1);
        for window in [initial_window, Duration::from_millis(50)] {
            let mut store = DebounceStore::new();
            store.prepare_slots(8);
            for slot in [7, 2, 5] {
                for (pressed, timestamp) in [(true, t0), (false, raw_release)] {
                    debounce_input_edge_in_store_mut(
                        &mut store,
                        slot,
                        TEST_MASK,
                        InputSource::Gamepad,
                        pressed,
                        timestamp,
                        123,
                        DebounceWindows::uniform(initial_window),
                        || timestamp,
                    );
                }
            }
            let windows = DebounceWindows::uniform(window);
            if window > initial_window {
                // A settings change postpones the existing deadlines without
                // emitting edges or adding duplicate scheduled slots.
                assert_eq!(
                    next_due_edge(&mut store, t0 + initial_window + INPUT_ARRIVAL_SLACK, windows),
                    None
                );
                assert_eq!(store.due_slots.len(), 3);
            }
            let due = t0 + window;
            let settled = due + INPUT_ARRIVAL_SLACK;
            for slot in [2, 5, 7] {
                let edge = next_due_edge(&mut store, settled, windows).expect("due release");
                assert_eq!(edge.input_slot, slot);
                assert!(!edge.pressed);
                assert_eq!(edge.timestamp, raw_release);
                assert_eq!(edge.timestamp_host_nanos, 123);
                assert_eq!(edge.stored_at, raw_release);
                assert_eq!(edge.emitted_at, settled);
                assert_eq!(store.due_slots.len(), 3, "releases await cleanup");
            }
            assert_eq!(next_due_edge(&mut store, settled, windows), None);
            assert_eq!(next_due_edge(&mut store, settled + window, windows), None);
            assert!(store.due_slots.is_empty());
            assert_eq!(store.active_len, 0);
        }
    }

    #[test]
    fn due_schedule_matches_ordered_reference_after_mixed_updates() {
        let t0 = Instant::now();
        let mut store = DebounceStore::new();
        let mut deadlines = [None; 32];
        store.prepare_slots(deadlines.len());
        let mut random = 0x1234_5678_9abc_def0_u64;

        for step in 0..4096 {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
            let slot = (random >> 32) as usize % deadlines.len();
            // Include unchanged deadlines, cancellation, earlier/later updates,
            // and ties between different slots.
            let new_due = match (random >> 16) % 4 {
                0 => None,
                1 => deadlines[slot],
                _ => Some(t0 + Duration::from_millis((random >> 48) % 16)),
            };
            store.refresh_due_slot(slot, deadlines[slot], new_due);
            deadlines[slot] = new_due;

            if step % 3 == 0 {
                let now = t0 + Duration::from_millis((random >> 40) % 16);
                let expected = deadlines
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, &due)| due.map(|due| (due, slot)))
                    .min()
                    .filter(|&(due, _)| due <= now)
                    .map(|(_, slot)| slot);
                assert_eq!(
                    store.next_due_slot(now).map(|(slot, _)| slot),
                    expected,
                    "step {step}"
                );
                if let Some(slot) = expected {
                    store.unschedule_slot(slot);
                    deadlines[slot] = None;
                }
            }

            assert_eq!(
                store.due_slots.len(),
                deadlines.iter().filter(|due| due.is_some()).count(),
            );
            for (slot, &due) in deadlines.iter().enumerate() {
                assert_eq!(store.slots[slot].due_at, due);
                let ix = store.slots[slot].scheduled_ix;
                if due.is_some() {
                    assert_eq!(store.due_slots[ix as usize], slot);
                } else {
                    assert_eq!(ix, NOT_SCHEDULED);
                }
            }
        }

        let mut remaining: Vec<_> = deadlines
            .iter()
            .enumerate()
            .filter_map(|(slot, &due)| due.map(|due| (due, slot)))
            .collect();
        remaining.sort_unstable();
        let now = t0 + Duration::from_millis(16);
        for (due, slot) in remaining {
            assert_eq!(store.next_due_slot(now), Some((slot, due)));
            store.unschedule_slot(slot);
        }
        assert_eq!(store.next_due_slot(now), None);
    }

    #[test]
    fn due_schedule_removes_slot_after_chatter_cancel() {
        let window = Duration::from_millis(20);
        let windows = DebounceWindows::uniform(window);
        let states = Mutex::new(DebounceStore::new());
        let t0 = Instant::now();

        let press = debounce_input_edge_in_store(
            &states,
            3,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            t0,
            100,
            windows,
        );
        assert!(press.second.is_some());

        let release_ts = t0 + Duration::from_millis(1);
        let release = debounce_input_edge_in_store(
            &states,
            3,
            TEST_MASK,
            InputSource::Keyboard,
            false,
            release_ts,
            101,
            windows,
        );
        assert!(release.first.is_none());
        assert!(release.second.is_none());
        let due_at = states.lock().unwrap().slots[3].due_at.expect("pending due");

        let repress_ts = t0 + Duration::from_millis(5);
        let repress = debounce_input_edge_in_store(
            &states,
            3,
            TEST_MASK,
            InputSource::Keyboard,
            true,
            repress_ts,
            105,
            windows,
        );
        assert!(repress.first.is_none());
        assert!(repress.second.is_none());
        assert!(states.lock().unwrap().slots[3].due_at.is_none());
        assert!(states.lock().unwrap().due_slots.is_empty());

        let mut emitted = Vec::new();
        assert!(!emit_due_debounce_edges_from(
            &states,
            due_at,
            windows,
            |edge| emitted.push(edge),
        ));
        assert!(emitted.is_empty());
    }
}
