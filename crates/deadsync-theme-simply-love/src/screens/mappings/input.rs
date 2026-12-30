use super::*;

pub(super) fn on_nav_press(state: &mut State, dir: NavDirection) {
    state.nav_key_held_direction = Some(dir);
    let now = Instant::now();
    state.nav_key_held_since = Some(now);
    state.nav_key_last_scrolled_at = Some(now);
}

pub(super) fn on_nav_release(state: &mut State, dir: NavDirection) {
    if state.nav_key_held_direction == Some(dir) {
        state.nav_key_held_direction = None;
        state.nav_key_held_since = None;
        state.nav_key_last_scrolled_at = None;
    }
}

#[inline(always)]
pub(super) const fn total_rows(game: GameFlag) -> usize {
    mapping_row_count(game) + 1
}

pub(super) const fn move_selection(state: &mut State, dir: NavDirection, wrap: NavWrap) -> ThemeEffect {
    let total = total_rows(state.runtime.game);
    if total == 0 {
        return ThemeEffect::None;
    }
    let old = state.selected_row;
    let last = total - 1;
    let new = match dir {
        NavDirection::Up => {
            if state.selected_row == 0 {
                match wrap {
                    NavWrap::Wrap => last,
                    NavWrap::Clamp => 0,
                }
            } else {
                state.selected_row - 1
            }
        }
        NavDirection::Down => {
            if state.selected_row >= last {
                match wrap {
                    NavWrap::Wrap => 0,
                    NavWrap::Clamp => last,
                }
            } else {
                state.selected_row + 1
            }
        }
    };
    if new != old {
        state.selected_row = new;
        state.three_key_focus = ThreeKeyFocus::Row;
        state.menu_lr_undo_slot = None;
        // Reset row tween; update() will compute from_y based on layout.
        state.cursor_row_anim_t = 0.0;
        state.cursor_row_anim_from_row = Some(old);
        return crate::effects::sfx(CHANGE_SFX);
    }
    ThemeEffect::None
}

#[inline(always)]
pub(super) fn set_active_slot(state: &mut State, new_slot: ActiveSlot) {
    let old_slot = state.active_slot;
    if new_slot == old_slot {
        return;
    }
    state.active_slot = new_slot;
    state.slot_anim_from = old_slot;
    state.slot_anim_to = new_slot;
    state.slot_anim_t = 0.0;
}

#[inline(always)]
pub(super) fn capture_debounce_window(state: &State) -> Duration {
    Duration::from_secs_f32(clamp_input_debounce_seconds(
        state.runtime.input_debounce_seconds,
    ))
}

#[inline(always)]
pub(super) fn begin_capture(state: &mut State, timestamp: Instant) {
    state.capture_active = true;
    state.capture_row = Some(state.selected_row);
    state.capture_slot = Some(state.active_slot);
    state.capture_pulse_t = 0.0;
    state.capture_ignore_until = Some(timestamp + capture_debounce_window(state));
    state.capture_keyboard_arming_key = None;
    state.nav_key_held_direction = None;
    state.nav_key_held_since = None;
    state.nav_key_last_scrolled_at = None;
    state.menu_lr_undo_row = 0;
    state.menu_lr_undo_slot = None;
}

#[inline(always)]
pub(super) fn begin_keyboard_capture(state: &mut State, keycode: KeyCode, timestamp: Instant) {
    begin_capture(state, timestamp);
    state.capture_keyboard_arming_key = Some(keycode);
}

#[inline(always)]
pub(super) fn capture_debounce_active(state: &State, timestamp: Instant) -> bool {
    state
        .capture_ignore_until
        .is_some_and(|until| timestamp < until)
}

#[inline(always)]
pub(super) const fn cancel_capture(state: &mut State) {
    state.capture_active = false;
    state.capture_row = None;
    state.capture_slot = None;
    state.capture_pulse_t = 0.0;
    state.capture_ignore_until = None;
    state.capture_keyboard_arming_key = None;
    state.three_key_focus = ThreeKeyFocus::Row;
    state.menu_lr_undo_row = 0;
    state.menu_lr_undo_slot = None;
}

#[inline(always)]
pub(super) fn focused_binding_target(state: &State) -> Option<(VirtualAction, usize)> {
    if state.selected_row >= mapping_row_count(state.runtime.game) {
        return None;
    }
    let (p1_act_opt, p2_act_opt) = row_actions(state.runtime.game, state.selected_row);
    match state.active_slot {
        ActiveSlot::P1Primary => p1_act_opt.map(|action| (action, 1)),
        ActiveSlot::P1Secondary => p1_act_opt.map(|action| (action, 2)),
        ActiveSlot::P2Primary => p2_act_opt.map(|action| (action, 1)),
        ActiveSlot::P2Secondary => p2_act_opt.map(|action| (action, 2)),
    }
}

pub(super) fn supports_three_key_nav(keymap: &Keymap) -> bool {
    let player_has = |left, right, start| {
        [left, right, start]
            .into_iter()
            .all(|action| keymap.binding_at(action, 0).is_some())
    };
    player_has(
        VirtualAction::p1_menu_left,
        VirtualAction::p1_menu_right,
        VirtualAction::p1_start,
    ) || player_has(
        VirtualAction::p2_menu_left,
        VirtualAction::p2_menu_right,
        VirtualAction::p2_start,
    )
}

pub(super) fn apply_keymap(state: &mut State, keymap: Keymap) {
    state.runtime.keymap = keymap;
    state.mapping_text = MappingText::new(state.runtime.game, &state.runtime.keymap);
    if state.runtime.dedicated_three_key_nav && !supports_three_key_nav(&state.runtime.keymap) {
        state.runtime.dedicated_three_key_nav = false;
    }
}

#[inline(always)]
pub(super) fn clear_focused_binding(state: &mut State) -> Option<SimplyLoveMappingsConfigRequest> {
    let Some((action, index)) = focused_binding_target(state) else {
        return None;
    };
    let (keymap, changed) = cleared_keymap(&state.runtime.keymap, action, index);
    if !changed {
        return None;
    }
    apply_keymap(state, keymap);
    Some(SimplyLoveMappingsConfigRequest::Clear { action, index })
}

pub(super) const RAW_NAV_ACTION_PRIORITY: [VirtualAction; 18] = [
    VirtualAction::p1_back,
    VirtualAction::p2_back,
    VirtualAction::p1_up,
    VirtualAction::p1_menu_up,
    VirtualAction::p2_up,
    VirtualAction::p2_menu_up,
    VirtualAction::p1_down,
    VirtualAction::p1_menu_down,
    VirtualAction::p2_down,
    VirtualAction::p2_menu_down,
    VirtualAction::p1_left,
    VirtualAction::p1_menu_left,
    VirtualAction::p2_left,
    VirtualAction::p2_menu_left,
    VirtualAction::p1_right,
    VirtualAction::p1_menu_right,
    VirtualAction::p2_right,
    VirtualAction::p2_menu_right,
];

#[inline(always)]
pub(super) fn keymap_raw_nav_action(keymap: &Keymap, key_event: &RawKeyboardEvent) -> Option<VirtualAction> {
    RAW_NAV_ACTION_PRIORITY
        .iter()
        .copied()
        .find(|&action| keymap.raw_key_event_has_action(key_event, |mapped| mapped == action))
        .or_else(|| {
            [
                VirtualAction::p1_start,
                VirtualAction::p2_start,
                VirtualAction::p1_select,
                VirtualAction::p2_select,
            ]
            .into_iter()
            .find(|&action| keymap.raw_key_event_has_action(key_event, |mapped| mapped == action))
        })
}

#[inline(always)]
pub(super) fn mapped_raw_nav_action(state: &State, key_event: &RawKeyboardEvent) -> Option<VirtualAction> {
    keymap_raw_nav_action(&state.runtime.keymap, key_event)
}

pub(super) const fn config_effect(request: SimplyLoveMappingsConfigRequest) -> ThemeEffect {
    ThemeEffect::Runtime(SimplyLoveRuntimeRequest::Config(
        SimplyLoveConfigRequest::Mappings(request),
    ))
}

pub(super) fn mapping_change_effect(
    path: &'static str,
    request: SimplyLoveMappingsConfigRequest,
) -> ThemeEffect {
    crate::effects::sfx_then(path, config_effect(request))
}

#[inline(always)]
pub(super) const fn input_event_from_raw(action: VirtualAction, key_event: &RawKeyboardEvent) -> InputEvent {
    InputEvent {
        action,
        input_slot: 0,
        pressed: key_event.pressed,
        source: InputSource::Keyboard,
        timestamp: key_event.timestamp,
        timestamp_host_nanos: key_event.host_nanos,
        stored_at: key_event.timestamp,
        emitted_at: key_event.timestamp,
    }
}

pub(super) fn repeat_navigation(state: &mut State, now: Instant) -> ThemeEffect {
    let (Some(direction), Some(held_since), Some(last_scrolled_at)) = (
        state.nav_key_held_direction,
        state.nav_key_held_since,
        state.nav_key_last_scrolled_at,
    ) else {
        return ThemeEffect::None;
    };
    if now.duration_since(held_since) <= NAV_INITIAL_HOLD_DELAY
        || now.duration_since(last_scrolled_at) < NAV_REPEAT_SCROLL_INTERVAL
    {
        return ThemeEffect::None;
    }
    let effect = move_selection(state, direction, NavWrap::Clamp);
    state.nav_key_last_scrolled_at = Some(now);
    effect
}

pub fn update(state: &mut State, dt: f32) -> ThemeEffect {
    // Hold-to-scroll for Up/Down.
    let effect = repeat_navigation(state, Instant::now());
    // Start vertical cursor tween when the selected row changes.
    if state.selected_row != state.prev_selected_row {
        // Duplicate layout math needed to compute row centers (mirrors get_actors()).
        let sw = screen_width();
        let sh = screen_height();

        let content_top = BAR_H;
        let content_bottom = sh - BAR_H;
        let content_h = (content_bottom - content_top).max(0.0);

        let content_left = LEFT_MARGIN_PX;
        let content_right = sw - RIGHT_MARGIN_PX;
        let avail_w = (content_right - content_left).max(0.0);
        let avail_h = (content_h - FIRST_ROW_TOP_MARGIN_PX - BOTTOM_MARGIN_PX).max(0.0);

        let total_w_base = SIDE_GAP_BASE.mul_add(2.0, SIDE_W_BASE.mul_add(2.0, DESC_W_BASE * 0.8));
        let rows_h_base =
            (VISIBLE_ROWS as f32).mul_add(ROW_H, ((VISIBLE_ROWS - 1) as f32) * ROW_GAP);

        let s_w = if total_w_base > 0.0 {
            avail_w / total_w_base
        } else {
            1.0
        };
        let s_h = if rows_h_base > 0.0 {
            avail_h / rows_h_base
        } else {
            1.0
        };
        let s = s_w.min(s_h).max(0.0);

        let first_row_y = content_top + FIRST_ROW_TOP_MARGIN_PX + TABLE_TOP_EXTRA_PX;

        let total = total_rows(state.runtime.game);
        let anchor_row: usize = 4;
        let max_offset = total.saturating_sub(VISIBLE_ROWS);
        let offset_rows = if total <= VISIBLE_ROWS {
            0
        } else {
            state
                .selected_row
                .saturating_sub(anchor_row)
                .min(max_offset)
        };

        let prev_idx = state.prev_selected_row;
        let i_prev_vis = (prev_idx as isize) - (offset_rows as isize);
        let row_step = (ROW_H + ROW_GAP) * s;
        let from_y_center =
            (0.5 * ROW_H).mul_add(s, (i_prev_vis as f32).mul_add(row_step, first_row_y));
        state.cursor_row_anim_from_y = from_y_center;
        state.cursor_row_anim_t = 0.0;
        state.cursor_row_anim_from_row = Some(prev_idx);
        state.prev_selected_row = state.selected_row;
    }

    // Advance vertical row tween, if any.
    if state.cursor_row_anim_t < 1.0 {
        if CURSOR_TWEEN_SECONDS > 0.0 {
            state.cursor_row_anim_t =
                (state.cursor_row_anim_t + dt / CURSOR_TWEEN_SECONDS).min(1.0);
        } else {
            state.cursor_row_anim_t = 1.0;
        }
        if state.cursor_row_anim_t >= 1.0 {
            state.cursor_row_anim_from_row = None;
        }
    }

    // Advance horizontal slot tween, if any.
    if state.slot_anim_t < 1.0 {
        if CURSOR_TWEEN_SECONDS > 0.0 {
            state.slot_anim_t = (state.slot_anim_t + dt / CURSOR_TWEEN_SECONDS).min(1.0);
        } else {
            state.slot_anim_t = 1.0;
        }
    }

    // Advance capture pulse timer for the "heartbeat" animation.
    if state.capture_active {
        // Slightly faster than 1 Hz for a snappier heartbeat.
        state.capture_pulse_t = (dt * 2.5).mul_add(std::f32::consts::PI, state.capture_pulse_t);
        if !state.capture_pulse_t.is_finite() {
            state.capture_pulse_t = 0.0;
        }
    } else {
        state.capture_pulse_t = 0.0;
    }
    effect
}

/// Raw keyboard handler used only while capturing a new mapping.
pub fn handle_raw_key_event(state: &mut State, key_event: &RawKeyboardEvent) -> ThemeEffect {
    if key_event.repeat {
        return ThemeEffect::None;
    }

    let is_pressed = key_event.pressed;
    let code = key_event.code;

    // If we're capturing, treat this as a candidate mapping; otherwise,
    // handle reserved raw navigation keys first and then fall back to the
    // currently mapped menu actions for whichever player owns the key.
    if state.capture_active {
        if state.capture_keyboard_arming_key == Some(code) {
            if !is_pressed {
                state.capture_keyboard_arming_key = None;
                state.capture_ignore_until =
                    Some(key_event.timestamp + capture_debounce_window(state));
            }
            return ThemeEffect::None;
        }
        if !is_pressed {
            return ThemeEffect::None;
        }
        if capture_debounce_active(state, key_event.timestamp) {
            return ThemeEffect::None;
        }
        // Match ITGmania's mapper behavior: function keys remain reserved,
        // but arrows, Enter, Escape, and other normal keys are valid bindings.
        if invalid_capture_key(code) {
            return ThemeEffect::None;
        }

        // Map the captured key into the appropriate binding slot based on
        // the active row and slot, then persist to deadsync.ini with unique
        // keyboard bindings across all P1/P2 actions.
        let mut effect = ThemeEffect::None;
        if let (Some(row_idx), Some(slot)) = (state.capture_row, state.capture_slot) {
            let (p1_act_opt, p2_act_opt) = row_actions(state.runtime.game, row_idx);
            let action_opt = match slot {
                ActiveSlot::P1Primary | ActiveSlot::P1Secondary => p1_act_opt,
                ActiveSlot::P2Primary | ActiveSlot::P2Secondary => p2_act_opt,
            };

            if let Some(action) = action_opt {
                let index = match slot {
                    ActiveSlot::P1Primary | ActiveSlot::P2Primary => 1,
                    ActiveSlot::P1Secondary | ActiveSlot::P2Secondary => 2,
                };
                let keymap =
                    updated_keymap_unique_keyboard(&state.runtime.keymap, action, index, code);
                apply_keymap(state, keymap);
                effect = mapping_change_effect(
                    CHANGE_VALUE_SFX,
                    SimplyLoveMappingsConfigRequest::BindKeyboard {
                        action,
                        index,
                        code,
                    },
                );
            }
        }

        // Any captured key ends capture.
        cancel_capture(state);

        return effect;
    }

    // Not capturing: only arrow keys, Enter, and Escape drive navigation.
    match code {
        KeyCode::ArrowUp => {
            if is_pressed {
                let effect = move_selection(state, NavDirection::Up, NavWrap::Wrap);
                on_nav_press(state, NavDirection::Up);
                return effect;
            } else {
                on_nav_release(state, NavDirection::Up);
            }
        }
        KeyCode::ArrowDown => {
            if is_pressed {
                let effect = move_selection(state, NavDirection::Down, NavWrap::Wrap);
                on_nav_press(state, NavDirection::Down);
                return effect;
            } else {
                on_nav_release(state, NavDirection::Down);
            }
        }
        KeyCode::ArrowLeft => {
            if is_pressed && state.selected_row < mapping_row_count(state.runtime.game) {
                set_active_slot(state, active_slot_prev(state.active_slot));
                return crate::effects::sfx(CHANGE_VALUE_SFX);
            }
        }
        KeyCode::ArrowRight => {
            if is_pressed && state.selected_row < mapping_row_count(state.runtime.game) {
                set_active_slot(state, active_slot_next(state.active_slot));
                return crate::effects::sfx(CHANGE_VALUE_SFX);
            }
        }
        KeyCode::Delete | KeyCode::Backspace => {
            if is_pressed && let Some(request) = clear_focused_binding(state) {
                return mapping_change_effect(CHANGE_SFX, request);
            }
        }
        KeyCode::Enter => {
            if is_pressed {
                if state.selected_row == mapping_row_count(state.runtime.game) {
                    return crate::effects::sfx_then(
                        START_SFX,
                        ThemeEffect::Navigate(Screen::Options),
                    );
                }
                if state.selected_row < mapping_row_count(state.runtime.game) {
                    begin_keyboard_capture(state, code, key_event.timestamp);
                    return crate::effects::sfx(CHANGE_VALUE_SFX);
                }
            }
        }
        KeyCode::Escape => {
            if is_pressed {
                return ThemeEffect::Navigate(Screen::Options);
            }
        }
        _ => {
            if let Some(action) = mapped_raw_nav_action(state, key_event) {
                let was_capture_active = state.capture_active;
                let action = handle_input(state, &input_event_from_raw(action, key_event));
                if !was_capture_active && state.capture_active {
                    state.capture_keyboard_arming_key = Some(code);
                }
                return action;
            }
        }
    }

    ThemeEffect::None
}

/// Raw gamepad handler used only while capturing a new mapping.
/// Returns whether the raw press was consumed and any runtime work it emitted.
pub fn handle_raw_pad_event(state: &mut State, pad_event: &PadEvent) -> (bool, ThemeEffect) {
    if !state.capture_active {
        return (false, ThemeEffect::None);
    }

    // Only react to press edges; releases and pure axis motion are ignored.
    let binding_opt = match *pad_event {
        PadEvent::RawButton {
            id,
            timestamp,
            code,
            pressed,
            ..
        } => {
            if !pressed {
                return (false, ThemeEffect::None);
            }
            let dev = usize::from(id);
            let code_u32 = code.into_u32();
            Some((
                InputBinding::GamepadCode(GamepadCodeBinding {
                    code_u32,
                    device: Some(dev),
                    uuid: None,
                }),
                timestamp,
            ))
        }
        PadEvent::Dir {
            id,
            timestamp,
            dir,
            pressed,
            ..
        } => {
            if !pressed {
                return (false, ThemeEffect::None);
            }
            let dev = usize::from(id);
            Some((InputBinding::PadDirOn { device: dev, dir }, timestamp))
        }
        PadEvent::RawAxis { .. } => None,
    };

    let Some((binding, timestamp)) = binding_opt else {
        return (false, ThemeEffect::None);
    };
    if capture_debounce_active(state, timestamp) {
        return (false, ThemeEffect::None);
    }

    let mut effect = ThemeEffect::None;
    if let (Some(row_idx), Some(slot)) = (state.capture_row, state.capture_slot) {
        let (p1_act_opt, p2_act_opt) = row_actions(state.runtime.game, row_idx);
        let action_opt = match slot {
            ActiveSlot::P1Primary | ActiveSlot::P1Secondary => p1_act_opt,
            ActiveSlot::P2Primary | ActiveSlot::P2Secondary => p2_act_opt,
        };

        if let Some(action) = action_opt {
            let index = match slot {
                ActiveSlot::P1Primary | ActiveSlot::P2Primary => 1,
                ActiveSlot::P1Secondary | ActiveSlot::P2Secondary => 2,
            };
            let keymap =
                updated_keymap_unique_gamepad(&state.runtime.keymap, action, index, binding);
            apply_keymap(state, keymap);
            effect = mapping_change_effect(
                CHANGE_VALUE_SFX,
                SimplyLoveMappingsConfigRequest::BindGamepad {
                    action,
                    index,
                    binding,
                },
            );
        }
    }

    // Any captured pad input ends capture.
    cancel_capture(state);
    (true, effect)
}

pub fn handle_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    let three_key_action = screen_input::three_key_menu_action_enabled(
        &mut state.menu_lr_chord,
        ev,
        state.runtime.dedicated_three_key_nav,
    );
    // While capturing, lock navigation and only allow backing out
    // of the screen; candidate keys are handled in handle_raw_key_event.
    if state.capture_active {
        if let Some((_, screen_input::ThreeKeyMenuAction::Cancel)) = three_key_action {
            cancel_capture(state);
            return crate::effects::sfx(CHANGE_SFX);
        }
        if ev.pressed && matches!(ev.action, VirtualAction::p1_back | VirtualAction::p2_back) {
            return ThemeEffect::Navigate(Screen::Options);
        }
        return ThemeEffect::None;
    }

    if state.runtime.dedicated_three_key_nav {
        match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left
                if !ev.pressed && matches!(state.three_key_focus, ThreeKeyFocus::Row) =>
            {
                state.menu_lr_undo_row = 0;
                on_nav_release(state, NavDirection::Up);
                return ThemeEffect::None;
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right
                if !ev.pressed && matches!(state.three_key_focus, ThreeKeyFocus::Row) =>
            {
                state.menu_lr_undo_row = 0;
                on_nav_release(state, NavDirection::Down);
                return ThemeEffect::None;
            }
            _ => {}
        }
        if let Some((_, nav)) = three_key_action {
            return match nav {
                screen_input::ThreeKeyMenuAction::Prev => {
                    if matches!(state.three_key_focus, ThreeKeyFocus::Row) {
                        let effect = move_selection(state, NavDirection::Up, NavWrap::Wrap);
                        on_nav_press(state, NavDirection::Up);
                        state.menu_lr_undo_row = 1;
                        effect
                    } else if state.selected_row < mapping_row_count(state.runtime.game) {
                        let prev_slot = state.active_slot;
                        set_active_slot(state, active_slot_prev(state.active_slot));
                        state.menu_lr_undo_slot = Some(prev_slot);
                        crate::effects::sfx(CHANGE_VALUE_SFX)
                    } else {
                        ThemeEffect::None
                    }
                }
                screen_input::ThreeKeyMenuAction::Next => {
                    if matches!(state.three_key_focus, ThreeKeyFocus::Row) {
                        let effect = move_selection(state, NavDirection::Down, NavWrap::Wrap);
                        on_nav_press(state, NavDirection::Down);
                        state.menu_lr_undo_row = -1;
                        effect
                    } else if state.selected_row < mapping_row_count(state.runtime.game) {
                        let prev_slot = state.active_slot;
                        set_active_slot(state, active_slot_next(state.active_slot));
                        state.menu_lr_undo_slot = Some(prev_slot);
                        crate::effects::sfx(CHANGE_VALUE_SFX)
                    } else {
                        ThemeEffect::None
                    }
                }
                screen_input::ThreeKeyMenuAction::Confirm => {
                    state.menu_lr_undo_row = 0;
                    if matches!(state.three_key_focus, ThreeKeyFocus::Row) {
                        if state.selected_row == mapping_row_count(state.runtime.game) {
                            crate::effects::sfx_then(
                                START_SFX,
                                ThemeEffect::Navigate(Screen::Options),
                            )
                        } else {
                            state.three_key_focus = ThreeKeyFocus::Slot;
                            state.menu_lr_undo_slot = None;
                            crate::effects::sfx(START_SFX)
                        }
                    } else if state.selected_row < mapping_row_count(state.runtime.game) {
                        begin_capture(state, ev.emitted_at);
                        crate::effects::sfx(CHANGE_VALUE_SFX)
                    } else {
                        ThemeEffect::None
                    }
                }
                screen_input::ThreeKeyMenuAction::Cancel => {
                    if matches!(state.three_key_focus, ThreeKeyFocus::Slot) {
                        if let Some(prev_slot) = state.menu_lr_undo_slot.take() {
                            set_active_slot(state, prev_slot);
                        }
                        state.three_key_focus = ThreeKeyFocus::Row;
                        crate::effects::sfx(CHANGE_SFX)
                    } else {
                        let move_effect = match state.menu_lr_undo_row {
                            1 => move_selection(state, NavDirection::Down, NavWrap::Wrap),
                            -1 => move_selection(state, NavDirection::Up, NavWrap::Wrap),
                            _ => ThemeEffect::None,
                        };
                        state.menu_lr_undo_row = 0;
                        let navigate = ThemeEffect::Navigate(Screen::Options);
                        match move_effect {
                            ThemeEffect::None => navigate,
                            effect => ThemeEffect::sequence(effect, navigate),
                        }
                    }
                }
            };
        }
    }

    match ev.action {
        VirtualAction::p1_back | VirtualAction::p2_back if ev.pressed => {
            return ThemeEffect::Navigate(Screen::Options);
        }
        VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p2_up
        | VirtualAction::p2_menu_up => {
            if ev.pressed {
                let effect = move_selection(state, NavDirection::Up, NavWrap::Wrap);
                on_nav_press(state, NavDirection::Up);
                return effect;
            } else {
                on_nav_release(state, NavDirection::Up);
            }
        }
        VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p2_down
        | VirtualAction::p2_menu_down => {
            if ev.pressed {
                let effect = move_selection(state, NavDirection::Down, NavWrap::Wrap);
                on_nav_press(state, NavDirection::Down);
                return effect;
            } else {
                on_nav_release(state, NavDirection::Down);
            }
        }
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left => {
            if ev.pressed && state.selected_row < mapping_row_count(state.runtime.game) {
                set_active_slot(state, active_slot_prev(state.active_slot));
                return crate::effects::sfx(CHANGE_VALUE_SFX);
            }
        }
        VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => {
            if ev.pressed && state.selected_row < mapping_row_count(state.runtime.game) {
                set_active_slot(state, active_slot_next(state.active_slot));
                return crate::effects::sfx(CHANGE_VALUE_SFX);
            }
        }
        VirtualAction::p1_start
        | VirtualAction::p1_select
        | VirtualAction::p2_start
        | VirtualAction::p2_select
            if ev.pressed =>
        {
            if state.selected_row == mapping_row_count(state.runtime.game) {
                return crate::effects::sfx_then(START_SFX, ThemeEffect::Navigate(Screen::Options));
            }

            // Begin capture on the currently focused slot in this row.
            if state.selected_row < mapping_row_count(state.runtime.game) {
                begin_capture(state, ev.emitted_at);
                return crate::effects::sfx(CHANGE_VALUE_SFX);
            }
        }
        _ => {}
    }
    ThemeEffect::None
}
