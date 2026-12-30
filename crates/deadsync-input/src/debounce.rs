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
    active_ix: usize,
    epoch: u32,
}

impl Default for SlotState {
    fn default() -> Self {
        Self {
            state: None,
            retired_input: None,
            due_at: None,
            scheduled_ix: NOT_SCHEDULED,
            active_ix: 0,
            epoch: 0,
        }
    }
}

impl SlotState {
    fn reported_action_mask(&self) -> u32 {
        self.state
            .filter(|state| state.held_reported)
            .map_or(0, |state| state.action_mask)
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
    // Held and debouncing slots, including releases awaiting pruning. Input
    // ages are sampled every frame with PAD Stick or a live song script.
    active_slots: Vec<usize>,
    pressed_action_mask: u32,
    // Multiple physical slots can report the same action as held.
    pressed_action_counts: [usize; 32],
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
            active_slots: Vec::new(),
            pressed_action_mask: 0,
            pressed_action_counts: [0; 32],
            epoch: 0,
        }
    }

    #[inline(always)]
    pub fn clear_and_reserve(&mut self, cap: usize) {
        self.due_slots.clear();
        self.retired_slots.clear();
        self.active_slots.clear();
        self.active_slots.reserve(cap);
        self.pressed_action_mask = 0;
        self.pressed_action_counts.fill(0);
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

    /// Settings changes are rare. Rebuild the existing heap in place so both
    /// shorter and longer windows take effect before the next timer flush.
    pub(crate) fn reschedule_deadlines(&mut self, windows: DebounceWindows) {
        self.due_slots.clear();
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if slot.epoch != self.epoch {
                continue;
            }
            slot.due_at = slot.state.and_then(|state| debounce_due_at(state, windows));
            slot.scheduled_ix = NOT_SCHEDULED;
            if slot.due_at.is_some() {
                slot.scheduled_ix = self.due_slots.len() as u32;
                self.due_slots.push(index);
            }
        }
        for index in (0..self.due_slots.len() / 2).rev() {
            self.sift_down(index);
        }
    }

    pub(crate) fn is_down(&self, slot: usize) -> bool {
        self.slots
            .get(slot)
            .filter(|slot| slot.epoch == self.epoch)
            .and_then(|slot| slot.state)
            .is_some_and(|state| state.held_reported)
    }

    pub(crate) const fn pressed_action_mask(&self) -> u32 {
        self.pressed_action_mask
    }

    fn update_pressed_actions(&mut self, slot: usize, previous: u32) {
        let current = self.slots[slot].reported_action_mask();
        let mut added = current & !previous;
        let mut removed = previous & !current;
        self.pressed_action_mask |= added;
        while added != 0 {
            let action = added.trailing_zeros() as usize;
            added &= added - 1;
            self.pressed_action_counts[action] += 1;
        }
        while removed != 0 {
            let action = removed.trailing_zeros() as usize;
            removed &= removed - 1;
            self.pressed_action_counts[action] -= 1;
            if self.pressed_action_counts[action] == 0 {
                self.pressed_action_mask &= !(1 << action);
            }
        }
    }

    pub(crate) fn accumulate_input_ages(&self, now: Instant, ages: &mut [f32; 32]) {
        for &slot in &self.active_slots {
            let state = self.slots[slot].state.as_ref().expect("active debounce slot");
            accumulate_input_age(ages, state.action_mask, state.last_reported_change_time, now);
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
    fn remove_active_slot(&mut self, slot: usize) {
        let index = self.slots[slot].active_ix;
        let removed = self.active_slots.swap_remove(index);
        debug_assert_eq!(removed, slot);
        if let Some(&moved) = self.active_slots.get(index) {
            self.slots[moved].active_ix = index;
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
    fn swap_due_slots(&mut self, lhs: usize, rhs: usize) {
        self.due_slots.swap(lhs, rhs);
        self.slots[self.due_slots[lhs]].scheduled_ix = lhs as u32;
        self.slots[self.due_slots[rhs]].scheduled_ix = rhs as u32;
    }

    #[inline(always)]
    fn sift_up(&mut self, mut ix: usize) -> usize {
        while ix != 0 {
            let parent = (ix - 1) / 2;
            if !self.due_slot_lt(self.due_slots[ix], self.due_slots[parent]) {
                break;
            }
            self.swap_due_slots(ix, parent);
            ix = parent;
        }
        ix
    }

    #[inline(always)]
    fn sift_down(&mut self, mut ix: usize) {
        loop {
            let left = ix.saturating_mul(2).saturating_add(1);
            if left >= self.due_slots.len() {
                return;
            }
            let right = left + 1;
            let child = if right < self.due_slots.len()
                && self.due_slot_lt(self.due_slots[right], self.due_slots[left])
            {
                right
            } else {
                left
            };
            if !self.due_slot_lt(self.due_slots[child], self.due_slots[ix]) {
                return;
            }
            self.swap_due_slots(ix, child);
            ix = child;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[inline(always)]
fn debounce_report_time(state: DebounceState, windows: DebounceWindows) -> Option<Instant> {
    let allowed_at = state.last_report_time.checked_add(windows.window)?;
    Some(allowed_at.max(state.last_raw_change_time))
}

/// Settles a pending edge through an event-time boundary. The caller separately
/// supplies when it emitted the result; receipt and emission do not move gates.
#[inline(always)]
fn debounce_emit_if_due(
    state: &mut DebounceState,
    input_slot: u32,
    settled_at: Instant,
    emitted_at: Instant,
    windows: DebounceWindows,
) -> Option<DebouncedEdge> {
    // ITGmania parity: the debounce gate compares against the last reported edge,
    // not just the last raw edge, so chatter inside the window is suppressed.
    if state.held_raw == state.held_reported {
        return None;
    }
    let report_time = debounce_report_time(*state, windows)?;
    if settled_at < report_time {
        return None;
    }
    state.last_report_time = report_time;
    state.held_reported = state.held_raw;
    state.last_reported_change_time = state.last_raw_change_time;
    Some(debounced_edge(*state, input_slot, state.held_reported, emitted_at))
}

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
    // A slot's raw events arrive in timestamp order. Settle only through this
    // event's timestamp, even when a queued batch reaches the thread much later.
    // Flush any due delayed edge before storing the new raw state, so a delayed
    // release can still report just ahead of a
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
    deadlib_log::debug!(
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
    deadlib_log::debug!(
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
    if state.held_raw != state.held_reported {
        debounce_report_time(state, windows)
    } else {
        // Retaining released state for one window keeps a rapid repress gated
        // by its release, including after a debounce settings change.
        state.last_report_time.checked_add(windows.window)
    }
}

#[inline(always)]
fn resolve_due_slot(
    slot_state: &mut SlotState,
    input_slot: u32,
    settled_at: Instant,
    emitted_at: Instant,
    windows: DebounceWindows,
) -> (Option<DebouncedEdge>, bool, Option<Instant>) {
    let Some(mut state) = slot_state.state else {
        return (None, false, None);
    };
    if state.held_raw && state.held_reported {
        return (None, false, None);
    }
    let Some(due_at) = debounce_due_at(state, windows) else {
        return (None, false, None);
    };
    if settled_at < due_at {
        return (None, false, Some(due_at));
    }
    if !state.held_raw && !state.held_reported {
        slot_state.retired_input = Some(RetiredInputTime {
            action_mask: state.action_mask,
            timestamp: state.last_reported_change_time,
            // Native cleanup uses `>` rather than `>=`. At equality the
            // released map entry survives until the next input update as well.
            pending_update: settled_at == due_at,
        });
        slot_state.state = None;
        return (None, true, None);
    }

    state.last_report_time = due_at;
    state.held_reported = state.held_raw;
    state.last_reported_change_time = state.last_raw_change_time;
    let edge = debounced_edge(state, input_slot, state.held_reported, emitted_at);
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
        due_at.checked_add(windows.prune_window())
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
/// Pass each slot's raw transitions in timestamp order. Its debounce decisions
/// use those event times, even when receipt is delayed by a queued batch.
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
    let debug_log = deadlib_log::log_enabled!(deadlib_log::Level::Debug);
    if states.slots[slot].state.is_none() && !pressed && !debug_log {
        return DebounceEdges::default();
    }
    let now = now();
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
    let previous_pressed = states.slots[slot].reported_action_mask();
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
    states.update_pressed_actions(slot, previous_pressed);

    if prune && !had_retired_input && states.slots[slot].retired_input.is_some() {
        states.retired_slots.push(slot);
    }
    if was_empty {
        if !prune {
            states.slots[slot].active_ix = states.active_slots.len();
            states.active_slots.push(slot);
        }
    } else if prune {
        states.remove_active_slot(slot);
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
            states.active_slots.len(),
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
    while let Some(edge) = next_due_edge(&mut states, now, now, windows) {
        flushed = true;
        emit(edge);
    }
    flushed
}

/// Removes one edge due by `settled_at`, preserving its physical timestamp.
///
/// Maintenance of expired slots precedes the next edge and uses the per-slot
/// due heap; no live-slot scan is required. The caller must first process queued
/// raw events through the supplied boundary. `emitted_at` is diagnostics only.
pub(crate) fn next_due_edge(
    states: &mut DebounceStore,
    settled_at: Instant,
    emitted_at: Instant,
    windows: DebounceWindows,
) -> Option<DebouncedEdge> {
    next_due_edge_for_snapshot(states, settled_at, emitted_at, windows, false)
}

pub(crate) fn next_due_edge_between_snapshots(
    states: &mut DebounceStore,
    settled_at: Instant,
    emitted_at: Instant,
    windows: DebounceWindows,
) -> Option<DebouncedEdge> {
    next_due_edge_for_snapshot(states, settled_at, emitted_at, windows, true)
}

fn next_due_edge_for_snapshot(
    states: &mut DebounceStore,
    settled_at: Instant,
    emitted_at: Instant,
    windows: DebounceWindows,
    between_snapshots: bool,
) -> Option<DebouncedEdge> {
    while let Some((next_slot, old_due_at)) = states.next_due_slot(settled_at) {
        let had_retired_input = states.slots[next_slot].retired_input.is_some();
        let previous_pressed = states.slots[next_slot].reported_action_mask();
        let (edge, remove, new_due_at, after_state) = {
            let slot_state = &mut states.slots[next_slot];
            let input_slot = next_slot.min(u32::MAX as usize) as u32;
            let (edge, remove, new_due_at) =
                resolve_due_slot(slot_state, input_slot, settled_at, emitted_at, windows);
            (edge, remove, new_due_at, slot_state.state)
        };
        states.update_pressed_actions(next_slot, previous_pressed);

        if remove {
            states.remove_active_slot(next_slot);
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
            && deadlib_log::log_enabled!(deadlib_log::Level::Debug)
        {
            log_debounce_due(
                next_slot,
                edge,
                after_state,
                states.slots[next_slot].due_at,
                states.active_slots.len(),
                emitted_at,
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
    fn sparse_input_ages_match_slot_scan_through_chatter_and_resets() {
        let mut store = DebounceStore::new();
        store.prepare_slots(512);
        let capacity = store.active_slots.capacity();
        let start = Instant::now();
        let windows = DebounceWindows::uniform(Duration::from_millis(5));
        for step in 0..400 {
            let now = start + Duration::from_millis(step);
            if step == 200 {
                store.prepare_slots(512);
            }
            store.begin_input_snapshot();
            let slot = [511, 2, 347, 100, 4][step as usize % 5];
            debounce_input_edge_in_store_mut(
                &mut store, slot, 1 << (slot % 3), InputSource::Gamepad,
                (step * 7 / 3) % 4 < 2, now, step, windows, || now,
            );
            while next_due_edge(&mut store, now, now, windows).is_some() {}
            let mut expected = [0.0; 32];
            let mut count = 0;
            for slot in &store.slots {
                if slot.epoch != store.epoch {
                    continue;
                }
                if let Some(state) = slot.state {
                    count += 1;
                    accumulate_input_age(
                        &mut expected, state.action_mask, state.last_reported_change_time, now,
                    );
                } else if let Some(retired) = slot.retired_input {
                    accumulate_input_age(&mut expected, retired.action_mask, retired.timestamp, now);
                }
            }
            let mut actual = [0.0; 32];
            store.accumulate_input_ages(now, &mut actual);
            assert_eq!(actual, expected);
            assert_eq!(store.active_slots.len(), count);
            assert_eq!(store.active_slots.capacity(), capacity);
        }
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
        assert_eq!(store.active_slots.len(), 0);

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
        assert_eq!(store.active_slots.len(), 1);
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
    fn pending_duplicate_preserves_state_until_its_event_time_is_due() {
        let windows = DebounceWindows::uniform(Duration::from_millis(200));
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
        let release = debounce_input_edge_in_store_mut(
            &mut store,
            0,
            TEST_MASK,
            InputSource::Keyboard,
            false,
            timestamp + Duration::from_millis(1),
            101,
            windows,
            || timestamp + Duration::from_millis(12),
        );
        assert!(release.first.is_none());
        assert!(release.second.is_none());
        let before = store.slots[0];

        let duplicate = debounce_input_edge_in_store_mut(
            &mut store,
            0,
            TEST_MASK,
            InputSource::Keyboard,
            false,
            timestamp + Duration::from_millis(150),
            999,
            windows,
            || timestamp + Duration::from_millis(500),
        );
        assert!(duplicate.first.is_none());
        assert!(duplicate.second.is_none());
        assert_eq!(store.slots[0], before);

        let due = debounce_input_edge_in_store_mut(
            &mut store,
            0,
            TEST_MASK,
            InputSource::Keyboard,
            false,
            timestamp + Duration::from_millis(200),
            1_000,
            windows,
            || timestamp + Duration::from_millis(500),
        );
        let edge = due.first.expect("the duplicate settles the original release");
        assert!(!edge.pressed);
        assert_eq!(edge.timestamp, timestamp + Duration::from_millis(1));
        assert_eq!(edge.timestamp_host_nanos, 101);
        assert_eq!(edge.stored_at, timestamp + Duration::from_millis(12));
        assert_eq!(edge.emitted_at, timestamp + Duration::from_millis(500));
        assert!(due.second.is_none());
    }

    #[test]
    fn delayed_batches_and_timer_cadence_preserve_reported_edges() {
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
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let host = |millis| 1_000_000_000 + millis * 1_000_000;
        let run = |received: [u64; 12], flush_every: u64| {
            assert!(received.windows(2).all(|pair| pair[0] <= pair[1]));
            for ((_, timestamp), receipt) in RAW.into_iter().zip(received) {
                assert!((timestamp..=timestamp + 500).contains(&receipt));
            }
            let mut store = DebounceStore::new();
            store.prepare_slots(1);
            let mut edges = Vec::new();
            let mut next = 0;
            let mut settled = 0;
            for now in 0..=1_000 {
                while next < RAW.len() && received[next] == now {
                    let (pressed, timestamp) = RAW[next];
                    let step = debounce_input_edge_in_store_mut(
                        &mut store,
                        0,
                        TEST_MASK,
                        InputSource::Gamepad,
                        pressed,
                        at(timestamp),
                        host(timestamp),
                        windows,
                        || at(now),
                    );
                    if next == 0 {
                        let first = step.second.expect("the first press emits on receipt");
                        assert_eq!(first.emitted_at, at(now));
                    }
                    edges.extend(
                        step.first.into_iter().chain(step.second).map(|edge| {
                            (edge.pressed, edge.timestamp, edge.timestamp_host_nanos)
                        }),
                    );
                    next += 1;
                }
                if now % flush_every != 0 {
                    continue;
                }
                // Each raw event is published at its timestamp. A caller may
                // advance its boundary only after the published batch drains,
                // even if the application thread was stalled for 500 ms.
                if next == RAW.len() || RAW[next].1 > now {
                    settled = now;
                }
                while let Some(edge) = next_due_edge(&mut store, at(settled), at(now), windows) {
                    edges.push((edge.pressed, edge.timestamp, edge.timestamp_host_nanos));
                }
            }
            edges
        };
        let immediate = RAW.map(|(_, timestamp)| timestamp);
        let expected = [
            (true, at(0), host(0)),
            (false, at(40), host(40)),
            (true, at(90), host(90)),
            (false, at(130), host(130)),
            (true, at(150), host(150)),
            (false, at(155), host(155)),
        ];
        assert_eq!(run(immediate, 1), expected);
        for received in [
            immediate,
            RAW.map(|(_, timestamp)| timestamp + 500),
            [0, 100, 100, 140, 200, 200, 250, 450, 450, 500, 500, 655],
            [400, 403, 409, 440, 452, 455, 490, 505, 508, 530, 650, 655],
        ] {
            for cadence in [1, 7, 16, 250] {
                assert_eq!(
                    run(received, cadence), expected,
                    "receipts {received:?}, timer {cadence}",
                );
            }
        }
    }

    #[test]
    fn late_emission_does_not_advance_the_settled_boundary_or_next_gate() {
        let windows = DebounceWindows::uniform(Duration::from_millis(20));
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut store = DebounceStore::new();
        store.prepare_slots(1);
        let feed = |store: &mut DebounceStore, pressed, timestamp, received| {
            debounce_input_edge_in_store_mut(
                store,
                0,
                TEST_MASK,
                InputSource::Keyboard,
                pressed,
                at(timestamp),
                timestamp + 1,
                windows,
                || at(received),
            )
        };
        assert!(feed(&mut store, true, 0, 100).second.is_some());
        assert!(feed(&mut store, false, 1, 101).second.is_none());
        assert!(next_due_edge(&mut store, at(19), at(500), windows).is_none());
        let release = next_due_edge(&mut store, at(20), at(500), windows).expect("settled release");
        assert_eq!(release.timestamp, at(1));
        assert_eq!(release.emitted_at, at(500));
        assert_eq!(store.slots[0].state.unwrap().last_report_time, at(20));

        let press = feed(&mut store, true, 30, 501);
        assert!(press.first.is_none() && press.second.is_none());
        assert!(next_due_edge(&mut store, at(39), at(550), windows).is_none());
        let press = next_due_edge(&mut store, at(40), at(550), windows).expect("next logical gate");
        assert!(press.pressed);
        assert_eq!(press.timestamp, at(30));
        assert_eq!(press.timestamp_host_nanos, 31);
        assert_eq!(press.emitted_at, at(550));
    }

    #[test]
    fn shorter_window_never_reports_before_the_raw_transition() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let long = DebounceWindows::uniform(Duration::from_millis(200));
        let short = DebounceWindows::uniform(Duration::from_millis(20));
        let mut store = DebounceStore::new();
        store.prepare_slots(1);
        for (pressed, timestamp) in [(true, 0), (false, 150)] {
            debounce_input_edge_in_store_mut(
                &mut store,
                0,
                TEST_MASK,
                InputSource::Keyboard,
                pressed,
                at(timestamp),
                timestamp + 1,
                long,
                || at(500),
            );
        }
        assert!(next_due_edge(&mut store, at(100), at(500), short).is_none());
        let release = next_due_edge(&mut store, at(200), at(500), short).expect("shortened release");
        assert_eq!(release.timestamp, at(150));
        assert_eq!(store.slots[0].state.unwrap().last_report_time, at(150));
        assert_eq!(store.due_slots.len(), 1);
        assert!(next_due_edge(&mut store, at(200), at(500), short).is_none());
        assert!(store.due_slots.is_empty());
    }

    #[test]
    fn zero_window_keeps_each_transition_in_a_late_batch() {
        let start = Instant::now();
        let windows = DebounceWindows::uniform(Duration::ZERO);
        let mut store = DebounceStore::new();
        store.prepare_slots(1);
        for (pressed, millis) in [(true, 0), (false, 1), (true, 2), (false, 3)] {
            let timestamp = start + Duration::from_millis(millis);
            let received = start + Duration::from_millis(500);
            let edges = debounce_input_edge_in_store_mut(
                &mut store,
                0,
                TEST_MASK,
                InputSource::Keyboard,
                pressed,
                timestamp,
                millis + 1,
                windows,
                || received,
            );
            assert!(edges.first.is_none());
            let edge = edges.second.expect("zero debounce emits on receipt");
            assert_eq!(edge.pressed, pressed);
            assert_eq!(edge.timestamp, timestamp);
            assert_eq!(edge.timestamp_host_nanos, millis + 1);
            assert_eq!(edge.stored_at, received);
            assert_eq!(edge.emitted_at, received);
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
            due0,
            windows,
            |edge| emitted.push(edge)
        ));
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted[0].action_mask, TEST_MASK);
        assert!(!emitted[0].pressed);
        assert_eq!(states.lock().unwrap().active_slots.len(), 2);

        emitted.clear();
        assert!(emit_due_debounce_edges_from(
            &states,
            due1,
            windows,
            |edge| emitted.push(edge)
        ));
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted[0].action_mask, TEST_MASK << 1);
        assert!(!emitted[0].pressed);
        assert_eq!(states.lock().unwrap().active_slots.len(), 2);

        emitted.clear();
        assert!(!emit_due_debounce_edges_from(
            &states,
            due0 + window,
            windows,
            |edge| emitted.push(edge)
        ));
        assert!(emitted.is_empty());
        assert_eq!(states.lock().unwrap().active_slots.len(), 1);

        emitted.clear();
        assert!(!emit_due_debounce_edges_from(
            &states,
            due1 + window,
            windows,
            |edge| emitted.push(edge)
        ));
        assert!(emitted.is_empty());
        assert_eq!(states.lock().unwrap().active_slots.len(), 0);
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
                    next_due_edge(&mut store, t0 + initial_window, t0 + initial_window, windows),
                    None
                );
                assert_eq!(store.due_slots.len(), 3);
            }
            let due = t0 + window;
            for slot in [2, 5, 7] {
                let edge = next_due_edge(&mut store, due, due, windows).expect("due release");
                assert_eq!(edge.input_slot, slot);
                assert!(!edge.pressed);
                assert_eq!(edge.timestamp, raw_release);
                assert_eq!(edge.timestamp_host_nanos, 123);
                assert_eq!(edge.stored_at, raw_release);
                assert_eq!(edge.emitted_at, due);
                assert_eq!(store.due_slots.len(), 3, "releases await cleanup");
            }
            assert_eq!(next_due_edge(&mut store, due, due, windows), None);
            assert_eq!(next_due_edge(&mut store, due + window, due + window, windows), None);
            assert!(store.due_slots.is_empty());
            assert_eq!(store.active_slots.len(), 0);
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
