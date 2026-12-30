use super::*;

// ─── Edit logic ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UiAction {
    PrevBar,
    NextBar,
    Raise,
    Lower,
}

/// One focusable item in the Advanced view, traversed by Left/Right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AdvTarget {
    Sensor { button: usize, sensor: usize },
    SensorRelease { button: usize, sensor: usize },
    AutoRecal,
    Debounce,
}

pub(super) fn enter_advanced(state: &mut State) {
    let Some(slot) = selected_slot(state) else {
        return;
    };
    if let Some(pad) = state.pads.get(slot.pad) {
        // Load-cell pads are Simple-only.
        if !pad.supports_advanced {
            return;
        }
        state.advanced = Some(pad.device_id);
        state.adv_sel = 0;
        clear_hold(state);
    }
}

/// Build the Advanced focus list (column-major: a button's sensors, then the
/// next button, then the pad-level Extra Advanced controls).
pub(super) fn advanced_targets(state: &State) -> SmallVec<[AdvTarget; 18]> {
    let Some(dev) = state.advanced else {
        return SmallVec::new();
    };
    let Some(idx) = pad_index(state, dev) else {
        return SmallVec::new();
    };
    let pad = &state.pads[idx];
    let mut targets = SmallVec::new();
    for (b, button) in pad.buttons.iter().enumerate() {
        for s in 0..button.sensors.len() {
            targets.push(AdvTarget::Sensor {
                button: b,
                sensor: s,
            });
            if button.sensors[s].release_threshold.is_some() {
                targets.push(AdvTarget::SensorRelease {
                    button: b,
                    sensor: s,
                });
            }
        }
    }
    if pad.auto_recalibration.is_some() {
        targets.push(AdvTarget::AutoRecal);
    }
    if pad.debounce_micros.is_some() {
        targets.push(AdvTarget::Debounce);
    }
    targets
}

/// Start in the Advanced view: toggle the focused sensor / control.
pub(super) fn toggle_advanced_focused(state: &mut State, dev: PadDeviceId) {
    let targets = advanced_targets(state);
    if targets.is_empty() {
        return;
    }
    if state.adv_sel >= targets.len() {
        state.adv_sel = targets.len() - 1;
    }
    toggle_focused(state, dev, targets[state.adv_sel]);
}

pub(super) fn perform_advanced_ui_action(state: &mut State, dev: PadDeviceId, ui: UiAction, fine: bool) {
    let targets = advanced_targets(state);
    if targets.is_empty() {
        return;
    }
    if state.adv_sel >= targets.len() {
        state.adv_sel = targets.len() - 1;
    }
    match ui {
        UiAction::PrevBar => {
            state.adv_sel = (state.adv_sel + targets.len() - 1) % targets.len();
        }
        UiAction::NextBar => {
            state.adv_sel = (state.adv_sel + 1) % targets.len();
        }
        UiAction::Raise => edit_focused(state, dev, targets[state.adv_sel], true, fine),
        UiAction::Lower => edit_focused(state, dev, targets[state.adv_sel], false, fine),
    }
}

pub(super) fn edit_focused(state: &mut State, dev: PadDeviceId, target: AdvTarget, up: bool, fine: bool) {
    match target {
        AdvTarget::SensorRelease { button, sensor } => {
            let step = if fine { 1 } else { i32::from(THRESHOLD_STEP) };
            host::adjust_release(state, dev, button, sensor, if up { step } else { -step });
        }
        AdvTarget::Sensor { button, sensor } => {
            let step = if fine { 1 } else { i32::from(THRESHOLD_STEP) };
            adjust_sensor_threshold(state, dev, button, sensor, if up { step } else { -step });
        }
        AdvTarget::AutoRecal => {
            queue_unique(
                state,
                PadCommand::AutoRecalibration {
                    device: dev,
                    enabled: up,
                },
            );
        }
        AdvTarget::Debounce => {
            let Some(pad) = pad_by_device(state, dev) else {
                return;
            };
            let live = pad.debounce_micros.unwrap_or(DEBOUNCE_DEFAULT_US);
            let current = current_debounce(state, dev, live);
            let step = i32::from(if fine {
                DEBOUNCE_FINE_US
            } else {
                DEBOUNCE_STEP_US
            });
            let next = (i32::from(current) + if up { step } else { -step })
                .clamp(i32::from(DEBOUNCE_MIN_US), i32::from(DEBOUNCE_MAX_US))
                as u16;
            if next != current {
                queue_unique(
                    state,
                    PadCommand::Debounce {
                        device: dev,
                        micros: next,
                    },
                );
            }
        }
    }
}

pub(super) fn toggle_focused(state: &mut State, dev: PadDeviceId, target: AdvTarget) {
    match target {
        AdvTarget::SensorRelease { button, sensor } => {
            toggle_focused(state, dev, AdvTarget::Sensor { button, sensor });
        }
        AdvTarget::Sensor {
            button,
            sensor: disp,
        } => {
            let Some(pad) = pad_by_device(state, dev) else {
                return;
            };
            if !pad.supports_sensor_toggle {
                return;
            }
            let Some(sv) = pad.buttons.get(button).and_then(|b| b.sensors.get(disp)) else {
                return;
            };
            let fw = sv.firmware_index;
            let current = current_sensor_enabled(state, dev, button, fw, sv.enabled);
            queue_unique(
                state,
                PadCommand::SensorEnabled {
                    device: dev,
                    button,
                    sensor: fw,
                    enabled: !current,
                },
            );
        }
        AdvTarget::AutoRecal => {
            let Some(pad) = pad_by_device(state, dev) else {
                return;
            };
            let live = pad.auto_recalibration.unwrap_or(true);
            let current = current_auto_recal(state, dev, live);
            queue_unique(
                state,
                PadCommand::AutoRecalibration {
                    device: dev,
                    enabled: !current,
                },
            );
        }
        AdvTarget::Debounce => {}
    }
}

pub(super) fn adjust_simple_threshold(state: &mut State, delta: i32) {
    let Some(slot) = selected_slot(state) else {
        return;
    };
    let Some(pad) = state.pads.get(slot.pad) else {
        return;
    };
    if !pad.thresholds_editable {
        return;
    }
    let button = slot.button;
    let bar = &pad.buttons[button];
    let device = pad.device_id;
    let (min, max) = (
        i32::from(bar.min_raw_threshold),
        i32::from(bar.max_raw_threshold),
    );

    let Some(live_release) = bar.release_threshold else {
        // Per-sensor pads: nudge every sensor by the step on its own, so
        // offsets tuned in Advanced survive a Simple-view adjustment.
        if pad.supports_advanced && !bar.sensors.is_empty() {
            let sensors: SmallVec<[(usize, u16); 12]> = bar
                .sensors
                .iter()
                .map(|sv| (sv.firmware_index, sv.raw_threshold))
                .collect();
            for (fw, live) in sensors {
                let current = current_sensor_threshold(state, device, button, fw).unwrap_or(live);
                set_sensor_threshold(
                    state,
                    device,
                    button,
                    fw,
                    current,
                    i32::from(current) + delta,
                );
            }
            return;
        }
        // Single-threshold button: the backend derives its own release side.
        let current =
            pending_simple_threshold(state, device, button).unwrap_or(bar.aggregate_threshold);
        let next = (i32::from(current) + delta).clamp(min, max) as u16;
        if next == current {
            return;
        }
        queue_unique(
            state,
            PadCommand::Threshold {
                device,
                button,
                sensor: None,
                value: next,
            },
        );
        return;
    };

    // Dual-threshold (load-cell) button: the pair is queued as one command so
    // it reaches the pad in a single write.
    let (pending_press, pending_release) = pending_threshold_pair(state, device, button)
        .unwrap_or((bar.aggregate_threshold, live_release));
    let Some((press, release)) = step_threshold_pair(
        slot.kind,
        pending_press,
        pending_release,
        delta,
        threshold_gap(state),
        bar.min_raw_threshold,
        bar.max_raw_threshold,
    ) else {
        return;
    };
    queue_unique(
        state,
        PadCommand::ThresholdPair {
            device,
            button,
            press,
            release,
        },
    );
}

/// Step one side of a press/release pair by `delta`: move the edited
/// threshold, dragging the partner along when they would end up closer than
/// `gap`, keeping both inside `min..=max`. `None` when the edited threshold
/// can't move, or when the clamps would move it against the requested
/// direction (possible if the stored pair starts closer together than the
/// gap).
pub(super) fn step_threshold_pair(
    kind: ThresholdKind,
    press: u16,
    release: u16,
    delta: i32,
    gap: u16,
    min: u16,
    max: u16,
) -> Option<(u16, u16)> {
    let (press, release) = (i32::from(press), i32::from(release));
    let (gap, min, max) = (i32::from(gap), i32::from(min), i32::from(max));
    let (new_press, new_release) = match kind {
        ThresholdKind::Press => {
            let p = (press + delta).clamp(min + gap, max);
            (p, release.min(p - gap))
        }
        ThresholdKind::Release => {
            let r = (release + delta).clamp(min, max - gap);
            (press.max(r + gap), r)
        }
    };
    let (cur, new) = match kind {
        ThresholdKind::Press => (press, new_press),
        ThresholdKind::Release => (release, new_release),
    };
    if new == cur || (delta > 0) != (new > cur) {
        return None;
    }
    Some((new_press as u16, new_release as u16))
}

pub(super) fn adjust_sensor_threshold(
    state: &mut State,
    dev: PadDeviceId,
    button: usize,
    disp: usize,
    delta: i32,
) {
    let Some(pad) = pad_by_device(state, dev) else {
        return;
    };
    if !pad.thresholds_editable {
        return;
    }
    let Some(bar) = pad.buttons.get(button) else {
        return;
    };
    let Some(sv) = bar.sensors.get(disp) else {
        return;
    };
    let fw = sv.firmware_index;
    let live = sv.raw_threshold;
    let current = current_sensor_threshold(state, dev, button, fw).unwrap_or(live);
    set_sensor_threshold(state, dev, button, fw, current, i32::from(current) + delta);
}

/// Queue one sensor's threshold, clamped to the button's editable range;
/// a no-op when it wouldn't change from `current`.
pub(super) fn set_sensor_threshold(
    state: &mut State,
    dev: PadDeviceId,
    button: usize,
    fw: usize,
    current: u16,
    value: i32,
) {
    let Some(bar) = pad_by_device(state, dev).and_then(|p| p.buttons.get(button)) else {
        return;
    };
    let next = value.clamp(
        i32::from(bar.min_raw_threshold),
        i32::from(bar.max_raw_threshold),
    ) as u16;
    if next == current {
        return;
    }
    if let Some(release) = host::sensor_pair(state, dev, button, fw).map(|(_, release)| release) {
        let gap = current.saturating_sub(release).max(1);
        queue_unique(
            state,
            PadCommand::SensorThresholdPair {
                device: dev,
                button,
                sensor: fw,
                press: next,
                release: next.saturating_sub(gap),
            },
        );
        return;
    }
    queue_unique(
        state,
        PadCommand::Threshold {
            device: dev,
            button,
            sensor: Some(fw),
            value: next,
        },
    );
}

/// Replace any queued command of the same kind/target so a value can't pile up
/// multiple times in one frame, then push the new one.
pub(super) fn queue_unique(state: &mut State, cmd: PadCommand) {
    state.pending.retain(|c| !same_target(c, &cmd));
    state.pending.push(cmd);
}

pub(super) fn same_target(a: &PadCommand, b: &PadCommand) -> bool {
    use deadsync_theme::service_screens::PadCommand::*;
    match (a, b) {
        (
            SensorThresholdPair {
                device: d1,
                button: b1,
                sensor: s1,
                ..
            },
            SensorThresholdPair {
                device: d2,
                button: b2,
                sensor: s2,
                ..
            },
        ) => d1 == d2 && b1 == b2 && s1 == s2,
        (
            HostControl {
                device: d1,
                action: a1,
            },
            HostControl {
                device: d2,
                action: a2,
            },
        ) => d1 == d2 && a1 == a2,
        (
            Threshold {
                device: d1,
                button: b1,
                sensor: s1,
                ..
            },
            Threshold {
                device: d2,
                button: b2,
                sensor: s2,
                ..
            },
        ) => d1 == d2 && b1 == b2 && s1 == s2,
        (
            ThresholdPair {
                device: d1,
                button: b1,
                ..
            },
            ThresholdPair {
                device: d2,
                button: b2,
                ..
            },
        ) => d1 == d2 && b1 == b2,
        (
            SensorEnabled {
                device: d1,
                button: b1,
                sensor: s1,
                ..
            },
            SensorEnabled {
                device: d2,
                button: b2,
                sensor: s2,
                ..
            },
        ) => d1 == d2 && b1 == b2 && s1 == s2,
        (AutoRecalibration { device: d1, .. }, AutoRecalibration { device: d2, .. }) => d1 == d2,
        (Debounce { device: d1, .. }, Debounce { device: d2, .. }) => d1 == d2,
        _ => false,
    }
}

// ─── Pending / live value lookups ──────────────────────────────────────────────

/// Most recently queued Simple-mode (whole-button) threshold for a pad+button.
pub(super) fn pending_simple_threshold(state: &State, device: PadDeviceId, button: usize) -> Option<u16> {
    state.pending.iter().rev().find_map(|c| match *c {
        PadCommand::Threshold {
            device: d,
            button: b,
            sensor: None,
            value,
        } if d == device && b == button => Some(value),
        _ => None,
    })
}

/// Most recently queued press/release pair for a load-cell pad+button.
pub(super) fn pending_threshold_pair(state: &State, device: PadDeviceId, button: usize) -> Option<(u16, u16)> {
    state.pending.iter().rev().find_map(|c| match *c {
        PadCommand::ThresholdPair {
            device: d,
            button: b,
            press,
            release,
        } if d == device && b == button => Some((press, release)),
        _ => None,
    })
}

/// Queued per-sensor threshold, if any.
pub(super) fn current_sensor_threshold(
    state: &State,
    device: PadDeviceId,
    button: usize,
    sensor: usize,
) -> Option<u16> {
    state.pending.iter().rev().find_map(|c| match *c {
        PadCommand::SensorThresholdPair {
            device: d,
            button: b,
            sensor: s,
            press,
            ..
        } if d == device && b == button && s == sensor => Some(press),
        PadCommand::Threshold {
            device: d,
            button: b,
            sensor: Some(s),
            value,
        } if d == device && b == button && s == sensor => Some(value),
        _ => None,
    })
}

pub(super) fn current_sensor_enabled(
    state: &State,
    device: PadDeviceId,
    button: usize,
    sensor: usize,
    live: bool,
) -> bool {
    state
        .pending
        .iter()
        .rev()
        .find_map(|c| match *c {
            PadCommand::SensorEnabled {
                device: d,
                button: b,
                sensor: s,
                enabled,
            } if d == device && b == button && s == sensor => Some(enabled),
            _ => None,
        })
        .unwrap_or(live)
}

pub(super) fn current_auto_recal(state: &State, device: PadDeviceId, live: bool) -> bool {
    state
        .pending
        .iter()
        .rev()
        .find_map(|c| match *c {
            PadCommand::AutoRecalibration { device: d, enabled } if d == device => Some(enabled),
            _ => None,
        })
        .unwrap_or(live)
}

pub(super) fn current_debounce(state: &State, device: PadDeviceId, live: u16) -> u16 {
    state
        .pending
        .iter()
        .rev()
        .find_map(|c| match *c {
            PadCommand::Debounce { device: d, micros } if d == device => Some(micros),
            _ => None,
        })
        .unwrap_or(live)
}

pub(super) fn pad_index(state: &State, device: PadDeviceId) -> Option<usize> {
    state.pads.iter().position(|p| p.device_id == device)
}

pub(super) fn pad_by_device(state: &State, device: PadDeviceId) -> Option<&PadView> {
    state.pads.iter().find(|p| p.device_id == device)
}

/// One Simple-view cursor stop: a button's single threshold, or one of the
/// release/press pair on a dual-threshold (load-cell) button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SimpleSlot {
    pub(super) pad: usize,
    pub(super) button: usize,
    pub(super) kind: ThresholdKind,
}

/// How many Simple-view cursor stops a button holds: dual-threshold (load
/// cell) buttons get two, release (low) first then press (high), so stepping
/// right reads L-release, L-press, D-release, D-press, …
pub(super) fn button_stops(button: &ButtonView) -> usize {
    1 + usize::from(button.release_threshold.is_some())
}

/// Resolve the flat cursor index to its stop without materializing the list.
pub(super) fn selected_slot(state: &State) -> Option<SimpleSlot> {
    let mut rest = state.selected;
    for (p, pad) in state.pads.iter().enumerate() {
        for (b, button) in pad.buttons.iter().enumerate() {
            let stops = button_stops(button);
            if rest < stops {
                let kind = if stops == 2 && rest == 0 {
                    ThresholdKind::Release
                } else {
                    ThresholdKind::Press
                };
                return Some(SimpleSlot {
                    pad: p,
                    button: b,
                    kind,
                });
            }
            rest -= stops;
        }
    }
    None
}

/// Whether a pad has separately editable release thresholds (load cell).
pub(super) fn pad_has_release(pad: &PadView) -> bool {
    pad.buttons.iter().any(|b| b.release_threshold.is_some())
}

/// The gap load-cell edits keep between release and press.
pub(super) const fn threshold_gap(state: &State) -> u16 {
    if state.threshold_lock_off {
        UNLOCKED_THRESHOLD_GAP
    } else {
        LOCKED_THRESHOLD_GAP
    }
}

pub(super) fn total_bars(state: &State) -> usize {
    state
        .pads
        .iter()
        .flat_map(|p| p.buttons.iter())
        .map(button_stops)
        .sum()
}

/// Min/max live threshold across a button's enabled sensors (for the
/// Simple-view range display); a disabled sensor's stale threshold never
/// fires, so it shouldn't widen the range. Buttons with no enabled sensors
/// report `(0, 0)` (the Simple bar shows OFF instead of a threshold).
pub(super) fn sensor_threshold_range(button: &ButtonView) -> (u16, u16) {
    let mut mn = u16::MAX;
    let mut mx = 0u16;
    let mut any = false;
    for s in button.sensors.iter().filter(|s| s.enabled) {
        mn = mn.min(s.raw_threshold);
        mx = mx.max(s.raw_threshold);
        any = true;
    }
    if !any {
        return (0, 0);
    }
    (mn, mx)
}

/// Distinct enabled-sensor thresholds that diverge from a button's displayed
/// (max) threshold, for the Simple view's faded ghost lines after per-sensor
/// Advanced edits. Empty when every enabled sensor agrees.
pub(super) fn divergent_sensor_threshold_norms(button: &ButtonView) -> SmallVec<[f32; 4]> {
    let (_, mx) = sensor_threshold_range(button);
    let mut thresholds = SmallVec::<[u16; 4]>::new();
    for s in button.sensors.iter().filter(|s| s.enabled) {
        if s.raw_threshold != mx && !thresholds.contains(&s.raw_threshold) {
            thresholds.push(s.raw_threshold);
        }
    }
    thresholds
        .into_iter()
        .map(|value| button.value_curve.normalize(value))
        .collect()
}

pub(super) fn group_width(sensors: usize) -> f32 {
    if sensors == 0 {
        return ADV_BAR_W;
    }
    ((sensors - 1) as f32).mul_add(ADV_BAR_GAP, sensors as f32 * ADV_BAR_W)
}

pub(super) fn format_ms_text(micros: u16) -> TextContent {
    TextContent::inline_format(format_args!("{:.1} ms", f32::from(micros) / 1000.0))
        .expect("a u16 microsecond value fits inline milliseconds text")
}

pub(super) fn threshold_text(min: u16, max: u16) -> TextContent {
    if min == max {
        TextContent::inline_u16(max)
    } else {
        TextContent::inline_format(format_args!("{min}-{max}"))
            .expect("two u16 values and a separator fit inline text")
    }
}

pub(super) fn sensor_index_text(index: usize) -> TextContent {
    TextContent::inline_format(format_args!("{}", index + 1))
        .expect("sensor index fits inline text")
}

// ─── Input mapping ─────────────────────────────────────────────────────────────

pub(super) const fn ui_action(act: VirtualAction) -> Option<UiAction> {
    match act {
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left => Some(UiAction::PrevBar),
        VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => Some(UiAction::NextBar),
        VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p2_up
        | VirtualAction::p2_menu_up => Some(UiAction::Raise),
        VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p2_down
        | VirtualAction::p2_menu_down => Some(UiAction::Lower),
        _ => None,
    }
}

pub(super) const fn is_back(act: VirtualAction) -> bool {
    matches!(act, VirtualAction::p1_back | VirtualAction::p2_back)
}

pub(super) const fn is_start(act: VirtualAction) -> bool {
    matches!(act, VirtualAction::p1_start | VirtualAction::p2_start)
}

pub(super) const fn is_select(act: VirtualAction) -> bool {
    matches!(act, VirtualAction::p1_select | VirtualAction::p2_select)
}

pub(super) const fn is_dedicated_menu_action(act: VirtualAction) -> bool {
    matches!(
        act,
        VirtualAction::p1_menu_up
            | VirtualAction::p1_menu_down
            | VirtualAction::p1_menu_left
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_menu_up
            | VirtualAction::p2_menu_down
            | VirtualAction::p2_menu_left
            | VirtualAction::p2_menu_right
    )
}

/// Controls allowed from a gamepad source (so a pad's menu buttons work but
/// stepping on its panels doesn't move the cursor).
pub(super) const fn is_menu_control(act: VirtualAction) -> bool {
    is_dedicated_menu_action(act) || is_back(act) || is_start(act) || is_select(act)
}

