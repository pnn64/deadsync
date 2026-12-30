use super::*;

/// `fine` (Shift held) makes adjustments use the fine step instead of coarse.
pub fn handle_input(state: &mut State, ev: &InputEvent, fine: bool) -> ThemeEffect {
    // FSR support off → the screen shows a disabled message (see build_content), so
    // don't let directional input edit the (possibly stale) pad snapshot; only Back
    // exits. Without this, edits made here queue and then apply the next time FSRs
    // are re-enabled.
    if !state.fsr_enabled {
        if ev.pressed && is_back(ev.action) {
            return ThemeEffect::Navigate(state.return_screen.unwrap_or(Screen::Options));
        }
        return ThemeEffect::None;
    }
    match apply_edit(state, ev, fine) {
        EditResult::ExitToParent => {
            ThemeEffect::Navigate(state.return_screen.unwrap_or(Screen::Options))
        }
        // Saving and profile management are only reachable from the in-session
        // overlay; the standalone Options screen never enters them, so the
        // non-exit results are all inert here.
        EditResult::Handled
        | EditResult::SaveRequested
        | EditResult::ApplyProfile
        | EditResult::SetDefaultProfile => ThemeEffect::None,
    }
}

/// Apply an edit for a press. Shared by the full screen and the Song Select
/// overlay. Returns whether Back at the top level asked to exit.
pub fn apply_edit(state: &mut State, ev: &InputEvent, fine: bool) -> EditResult {
    // Only keyboard or dedicated menu controls drive the UI; ignore raw pad
    // panels so testing a sensor doesn't move the cursor or change values.
    if (ev.source == InputSource::Gamepad || has_serial_pad(state)) && !is_menu_control(ev.action) {
        return EditResult::Handled;
    }
    if !ev.pressed {
        note_release(state, ev.action);
        return EditResult::Handled;
    }
    state.calibration_armed = None;

    // Name-entry box for saving the selected pad as a profile (text comes via
    // the raw-key path; here we handle the menu controls).
    if state.saving.is_some() {
        if is_back(ev.action) {
            state.saving = None;
        } else if is_start(ev.action) || is_select(ev.action) {
            if state
                .saving
                .as_ref()
                .is_some_and(|d| !d.name.trim().is_empty())
            {
                return EditResult::SaveRequested;
            }
        } else if matches!(
            ui_action(ev.action),
            Some(UiAction::Raise | UiAction::Lower)
        ) && let Some(d) = state.saving.as_mut()
        {
            d.set_default = !d.set_default;
        }
        return EditResult::Handled;
    }

    // Profiles management list (opened with Select from Simple/Advanced).
    if state.profiles_mode {
        return apply_profiles_edit(state, ev);
    }

    let total = total_bars(state);
    if total == 0 {
        // Allow Back to leave even with nothing connected.
        if is_back(ev.action) {
            return EditResult::ExitToParent;
        }
        return EditResult::Handled;
    }

    // Directional presses (both views): track the hold for repeat, and detect
    // the Up+Down chord, whose second key tares the focused threshold to the
    // live reading instead of stepping it.
    if let Some(ui) = ui_action(ev.action) {
        apply_direction_press(state, ui, fine);
        return EditResult::Handled;
    }

    if let Some(dev) = state.advanced {
        if is_back(ev.action) {
            state.advanced = None;
            state.adv_sel = 0;
            clear_hold(state);
        } else if is_start(ev.action) {
            toggle_advanced_focused(state, dev);
        }
        return EditResult::Handled;
    }

    // Simple view.
    if is_back(ev.action) {
        clear_hold(state);
        return EditResult::ExitToParent;
    }
    if is_start(ev.action) {
        // Start drills into Advanced; on Simple-only load-cell pads it instead
        // toggles the press/release lock.
        let cursor_pad = selected_slot(state).and_then(|s| state.pads.get(s.pad));
        match cursor_pad {
            Some(p) if p.supports_advanced => enter_advanced(state),
            Some(p) if pad_has_release(p) => state.threshold_lock_off = !state.threshold_lock_off,
            _ => {}
        }
        return EditResult::Handled;
    }
    EditResult::Handled
}

/// Run one directional action in whichever view is open. Shared by a press
/// and its hold-repeats.
pub(super) fn perform_ui_action(state: &mut State, ui: UiAction, fine: bool) {
    let total = total_bars(state);
    if total == 0 {
        return;
    }
    if let Some(dev) = state.advanced {
        perform_advanced_ui_action(state, dev, ui, fine);
        return;
    }
    let step = if fine { 1 } else { i32::from(THRESHOLD_STEP) };
    match ui {
        UiAction::PrevBar => state.selected = (state.selected + total - 1) % total,
        UiAction::NextBar => state.selected = (state.selected + 1) % total,
        UiAction::Raise => adjust_simple_threshold(state, step),
        UiAction::Lower => adjust_simple_threshold(state, -step),
    }
}

/// Only a fresh Up/Down press can complete the tare chord. Horizontal input
/// keeps navigating, even while both chord keys remain held.
pub(super) fn apply_direction_press(state: &mut State, ui: UiAction, fine: bool) {
    let fresh = match ui {
        UiAction::Raise => !std::mem::replace(&mut state.raise_held, true),
        UiAction::Lower => !std::mem::replace(&mut state.lower_held, true),
        UiAction::PrevBar | UiAction::NextBar => false,
    };
    let vertical = matches!(ui, UiAction::Raise | UiAction::Lower);
    if vertical && state.raise_held && state.lower_held {
        // A chord is a one-shot: neither key keeps stepping afterwards, even
        // if they are released one at a time.
        state.held = None;
        if fresh {
            tare_focused(state);
        }
        return;
    }
    state.tare_pair = if vertical {
        focused_threshold_pair(state)
    } else {
        None
    };
    begin_hold(state, ui, fine);
    perform_ui_action(state, ui, fine);
}

pub(super) fn focused_threshold_pair(state: &State) -> Option<ThresholdPairSnapshot> {
    if state.advanced.is_some() {
        return None;
    }
    let slot = selected_slot(state)?;
    let pad = state.pads.get(slot.pad)?;
    let bar = &pad.buttons[slot.button];
    let (press, release) = pending_threshold_pair(state, pad.device_id, slot.button)
        .unwrap_or((bar.aggregate_threshold, bar.release_threshold?));
    Some(ThresholdPairSnapshot {
        device: pad.device_id,
        button: slot.button,
        kind: slot.kind,
        press,
        release,
    })
}

/// (Re)start the hold-repeat timer for a directional press.
pub(super) fn begin_hold(state: &mut State, ui: UiAction, fine: bool) {
    let mut held = HeldNav {
        ui,
        fine,
        held_for: Duration::ZERO,
        next_repeat_at: HOLD_REPEAT_INITIAL_DELAY,
        interval: HOLD_REPEAT_INTERVAL_START,
    };
    screen_input::reset_hold_repeat(
        &mut held.held_for,
        &mut held.next_repeat_at,
        HOLD_REPEAT_INITIAL_DELAY,
    );
    state.held = Some(held);
}

pub(super) fn note_release(state: &mut State, action: VirtualAction) {
    let Some(ui) = ui_action(action) else {
        return;
    };
    match ui {
        UiAction::Raise => state.raise_held = false,
        UiAction::Lower => state.lower_held = false,
        UiAction::PrevBar | UiAction::NextBar => {}
    }
    if state.held.is_some_and(|h| h.ui == ui) {
        state.held = None;
        state.tare_pair = None;
    }
    if !state.raise_held && !state.lower_held {
        state.tare_pair = None;
    }
}

/// Forget any held direction (view change, modal open, screen exit).
pub(super) const fn clear_hold(state: &mut State) {
    state.held = None;
    state.raise_held = false;
    state.lower_held = false;
    state.tare_pair = None;
}

/// Snap the focused threshold(s) to the live reading ("tare": put a reference
/// weight on a panel, then press Up+Down, or `0` on a keyboard). Simple view: every sensor of the
/// cursor panel goes to its own reading on per-sensor pads; on load-cell pads
/// the focused side of the press/release pair goes to the panel's reading,
/// with the lock dragging the partner as usual. Advanced view: the focused
/// sensor alone. Clamped to the editable range like any edit.
pub(super) fn tare_focused(state: &mut State) -> bool {
    if state.saving.is_some() || state.profiles_mode {
        return false;
    }
    if selected_device(state)
        .and_then(|dev| pad_by_device(state, dev))
        .is_some_and(|pad| !pad.thresholds_editable)
    {
        return false;
    }
    let original_pair = state.tare_pair.take();
    if let Some(dev) = state.advanced {
        let targets = advanced_targets(state);
        let Some(
            &(AdvTarget::Sensor { button, sensor } | AdvTarget::SensorRelease { button, sensor }),
        ) = targets.get(state.adv_sel)
        else {
            return false;
        };
        let Some(sv) = pad_by_device(state, dev)
            .and_then(|pad| pad.buttons.get(button))
            .and_then(|bar| bar.sensors.get(sensor))
            .copied()
        else {
            return false;
        };
        if matches!(targets[state.adv_sel], AdvTarget::SensorRelease { .. }) {
            let Some((_, release)) = host::sensor_pair(state, dev, button, sv.firmware_index)
            else {
                return false;
            };
            host::adjust_release(
                state,
                dev,
                button,
                sensor,
                i32::from(sv.raw_value) - i32::from(release),
            );
        } else {
            let current = current_sensor_threshold(state, dev, button, sv.firmware_index)
                .unwrap_or(sv.raw_threshold);
            let delta = i32::from(sv.raw_value) - i32::from(current);
            adjust_sensor_threshold(state, dev, button, sensor, delta);
        }
        state.held = None;
        return true;
    }
    let Some(slot) = selected_slot(state) else {
        return false;
    };
    let Some(pad) = state.pads.get(slot.pad) else {
        return false;
    };
    let device = pad.device_id;
    let bar = &pad.buttons[slot.button];
    if pad.supports_advanced && bar.release_threshold.is_none() && !bar.sensors.is_empty() {
        // Per-sensor pad: each sensor to its own reading, so the panel trips
        // at exactly this load however it is spread across the sensors.
        let sensors: SmallVec<[(usize, u16, u16); 12]> = bar
            .sensors
            .iter()
            .map(|sv| (sv.firmware_index, sv.raw_threshold, sv.raw_value))
            .collect();
        for (fw, live, reading) in sensors {
            let current = current_sensor_threshold(state, device, slot.button, fw).unwrap_or(live);
            set_sensor_threshold(state, device, slot.button, fw, current, i32::from(reading));
        }
        state.held = None;
        return true;
    }
    let reading = i32::from(bar.aggregate_value);
    if let Some(live_release) = bar.release_threshold {
        let current = pending_threshold_pair(state, device, slot.button)
            .unwrap_or((bar.aggregate_threshold, live_release));
        // The first chord key already stepped (and may already have reached
        // hardware). Calibrate from the original pair so its partner drag is
        // undone, including when the reading equals the original threshold.
        let (press, release) = original_pair
            .filter(|p| p.device == device && p.button == slot.button && p.kind == slot.kind)
            .map_or(current, |p| (p.press, p.release));
        let focused = match slot.kind {
            ThresholdKind::Press => press,
            ThresholdKind::Release => release,
        };
        let next = step_threshold_pair(
            slot.kind,
            press,
            release,
            reading - i32::from(focused),
            threshold_gap(state),
            bar.min_raw_threshold,
            bar.max_raw_threshold,
        )
        .unwrap_or((press, release));
        if next != current {
            queue_unique(
                state,
                PadCommand::ThresholdPair {
                    device,
                    button: slot.button,
                    press: next.0,
                    release: next.1,
                },
            );
        }
    } else {
        let current =
            pending_simple_threshold(state, device, slot.button).unwrap_or(bar.aggregate_threshold);
        adjust_simple_threshold(state, reading - i32::from(current));
    }
    state.held = None;
    true
}

/// Keyboard `0` (main row or numpad) tares like the Up+Down chord, for
/// keyboard users who'd rather not chord. Returns whether the key was
/// consumed.
pub fn handle_raw_key_event(state: &mut State, key: &RawKeyboardEvent) -> bool {
    handle_raw_key_event_with_modifiers(state, key, false)
}

pub(super) fn has_serial_pad(state: &State) -> bool {
    state
        .pads
        .iter()
        .any(|pad| pad.device_id.backend == BackendKind::Teejusb)
}

pub fn handle_raw_key_event_with_modifiers(
    state: &mut State,
    key: &RawKeyboardEvent,
    fine: bool,
) -> bool {
    if host::handle_key(state, key) {
        return true;
    }
    if state.fsr_enabled && has_serial_pad(state) && !state.profiles_mode && state.saving.is_none()
    {
        // Upstream Arduino firmware emits letter keys. Consume gameplay keys
        // before keymap translation, and use physical arrows for editor control.
        // Keyboard events do not carry a USB device ID, so virtual lane actions
        // alone cannot distinguish a pad from the user's keyboard.
        let action = match key.code {
            KeyCode::ArrowLeft => Some(VirtualAction::p1_menu_left),
            KeyCode::ArrowRight => Some(VirtualAction::p1_menu_right),
            KeyCode::ArrowUp => Some(VirtualAction::p1_menu_up),
            KeyCode::ArrowDown => Some(VirtualAction::p1_menu_down),
            _ => None,
        };
        if let Some(action) = action {
            if !key.pressed {
                note_release(state, action);
            } else if !key.repeat {
                apply_direction_press(state, ui_action(action).unwrap(), fine);
            }
            return true;
        }
        if !matches!(
            key.code,
            KeyCode::Enter
                | KeyCode::NumpadEnter
                | KeyCode::Escape
                | KeyCode::Tab
                | KeyCode::ShiftLeft
                | KeyCode::ShiftRight
                | KeyCode::Digit0
                | KeyCode::Numpad0
        ) {
            return true;
        }
    }
    state.fsr_enabled
        && key.pressed
        && !key.repeat
        && matches!(key.code, KeyCode::Digit0 | KeyCode::Numpad0)
        && tare_focused(state)
}

/// Whether saving is available for the cursor pad (set by the app each frame).
pub const fn set_save_available(state: &mut State, available: bool) {
    state.save_available = available;
}

/// Whether `DeadSync` is managing pad config (set by the app each frame). Drives the
/// "edits here are temporary" caption on the standalone Configure Pads screen.
pub const fn set_managed_active(state: &mut State, active: bool) {
    state.managed_active = active;
}

/// Open the "save this pad as a profile" name-entry box. No-op if there are no
/// pads, if already saving, or if the cursor pad can't be saved (not an
/// in-session SMX pad). Works in both the Simple and Advanced views.
pub fn begin_save(state: &mut State) {
    if !state.save_available || state.pads.is_empty() || state.saving.is_some() {
        return;
    }
    clear_hold(state);
    state.saving = Some(SaveDraft::default());
}

/// Replace the cursor pad's saved-config list (pushed by the app each frame).
pub fn set_profiles(state: &mut State, profiles: Vec<ProfileListEntry>) {
    state.profiles = profiles;
    let count = state.profiles.len() + 1; // +1 for the "save new" row
    if state.profiles_sel >= count {
        state.profiles_sel = count - 1;
    }
}

/// Open the "Profiles" management list over the current view. Same gating as
/// `begin_save` (in-session SMX pad).
pub const fn begin_profiles(state: &mut State) {
    if !state.save_available || state.pads.is_empty() || state.saving.is_some() {
        return;
    }
    clear_hold(state);
    state.profiles_mode = true;
    state.profiles_sel = 0;
    state.delete_armed = false;
}

/// Clear any transient modal state (profiles list / save box). Called when the
/// overlay is (re)opened so it always lands on the Simple view.
pub fn reset_modes(state: &mut State) {
    state.profiles_mode = false;
    state.saving = None;
    state.delete_armed = false;
    state.profiles_sel = 0;
    // The press/release lock returns to ON each time the editor is entered,
    // like the official tool; "at your own risk" mode is opt-in per session.
    state.threshold_lock_off = false;
    clear_hold(state);
}

pub const fn is_profiles_mode(state: &State) -> bool {
    state.profiles_mode
}

/// The saved-config entry under the profiles-list cursor (`None` on the "save
/// new" row at index 0).
pub(super) fn profile_at_cursor(state: &State) -> Option<&ProfileListEntry> {
    if state.profiles_sel == 0 {
        return None;
    }
    state.profiles.get(state.profiles_sel - 1)
}

/// Name of the saved config under the profiles-list cursor, for the app to act
/// on (apply / set default / delete). `None` on the "save new" row.
pub fn selected_profile_name(state: &State) -> Option<String> {
    profile_at_cursor(state).map(|e| e.name.clone())
}

/// Open the rename box for the config under the profiles-list cursor, pre-filled
/// with its current name. No-op on the "save new" row.
pub fn begin_rename(state: &mut State) {
    if state.saving.is_some() {
        return;
    }
    let Some(entry) = profile_at_cursor(state) else {
        return;
    };
    state.saving = Some(SaveDraft {
        name: entry.name.clone(),
        set_default: entry.is_default,
        rename_of: Some(entry.name.clone()),
    });
    clear_hold(state);
}

/// Handle a Delete press in the profiles list: the first arms a confirm, the
/// second (returns `true`) tells the caller to actually delete the cursor config.
pub fn delete_key(state: &mut State) -> bool {
    if !state.profiles_mode || profile_at_cursor(state).is_none() {
        return false;
    }
    if state.delete_armed {
        state.delete_armed = false;
        true
    } else {
        state.delete_armed = true;
        false
    }
}

/// Edit handling while the Profiles management list is open. Navigation + apply
/// (Start) + set-default (Select); rename / delete arrive via raw keys. Back
/// disarms a pending delete, else closes the list.
pub(super) fn apply_profiles_edit(state: &mut State, ev: &InputEvent) -> EditResult {
    if is_back(ev.action) {
        clear_hold(state);
        if state.delete_armed {
            state.delete_armed = false;
        } else {
            state.profiles_mode = false;
        }
        return EditResult::Handled;
    }
    if let Some(ui) = ui_action(ev.action) {
        profiles_nav(state, ui);
        begin_hold(state, ui, false);
    }
    if state.profiles_sel == 0 {
        // "Save current as new" — Start or Select opens the name box.
        if is_start(ev.action) || is_select(ev.action) {
            begin_save(state);
        }
        return EditResult::Handled;
    }
    if is_start(ev.action) {
        return EditResult::ApplyProfile;
    }
    if is_select(ev.action) {
        return EditResult::SetDefaultProfile;
    }
    EditResult::Handled
}

/// Move the profiles-list cursor (Up/Left = previous, Down/Right = next).
pub(super) fn profiles_nav(state: &mut State, ui: UiAction) {
    let count = state.profiles.len() + 1; // row 0 = "save current as new"
    match ui {
        UiAction::Raise | UiAction::PrevBar => {
            state.profiles_sel = (state.profiles_sel + count - 1) % count;
        }
        UiAction::Lower | UiAction::NextBar => {
            state.profiles_sel = (state.profiles_sel + 1) % count;
        }
    }
    state.delete_armed = false;
}

pub const fn is_saving(state: &State) -> bool {
    state.saving.is_some()
}

/// Toggle the name box's "Set as default" flag (driven by Up/Down on the
/// keyboard, which the raw-key path otherwise swallows for text entry).
pub const fn toggle_save_default(state: &mut State) {
    if let Some(d) = state.saving.as_mut() {
        d.set_default = !d.set_default;
    }
}

/// Whether the save box currently has a non-blank name (ready to confirm).
pub fn save_name_nonempty(state: &State) -> bool {
    state
        .saving
        .as_ref()
        .is_some_and(|d| !d.name.trim().is_empty())
}

/// Take the confirmed save draft, clearing save mode.
pub const fn take_save(state: &mut State) -> Option<SaveDraft> {
    state.saving.take()
}

/// Feed a raw key into the name-entry box. `backspace` removes the last char;
/// otherwise printable characters from `text` are appended. Returns whether
/// save mode is active (i.e. the event was consumed by the name box).
pub fn save_key_input(state: &mut State, backspace: bool, text: Option<&str>) -> bool {
    let Some(draft) = state.saving.as_mut() else {
        return false;
    };
    if backspace {
        draft.name.pop();
    } else if let Some(text) = text {
        for c in text.chars() {
            if (c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
                && draft.name.chars().count() < MAX_PROFILE_NAME_LEN
            {
                draft.name.push(c);
            }
        }
    }
    true
}

/// The pad device the cursor is currently on — the Advanced pad if open,
/// otherwise the Simple-view cursor's pad.
pub fn selected_device(state: &State) -> Option<PadDeviceId> {
    if let Some(dev) = state.advanced {
        return Some(dev);
    }
    selected_slot(state)
        .and_then(|s| state.pads.get(s.pad))
        .map(|p| p.device_id)
}

