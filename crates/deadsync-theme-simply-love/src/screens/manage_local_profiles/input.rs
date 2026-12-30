use super::*;

pub(super) fn handle_import_picker_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if !ev.pressed {
        return ThemeEffect::None;
    }
    match ev.action {
        VirtualAction::p1_back | VirtualAction::p2_back => {
            cancel_import_picker(state);
            ThemeEffect::None
        }
        VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p2_up
        | VirtualAction::p2_menu_up
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left => {
            move_import_picker_selected(state, NavDirection::Up);
            crate::effects::sfx("assets/sounds/change.ogg")
        }
        VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_down
        | VirtualAction::p2_menu_down
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => {
            move_import_picker_selected(state, NavDirection::Down);
            crate::effects::sfx("assets/sounds/change.ogg")
        }
        VirtualAction::p1_start | VirtualAction::p2_start => confirm_import_picker(state),
        _ => ThemeEffect::None,
    }
}

#[inline(always)]
pub(super) fn activate_selected_row(state: &mut State) -> ThemeEffect {
    let total = state.rows.len();
    if total == 0 {
        return ThemeEffect::None;
    }
    let sel = state.selected.min(total - 1);
    let start_row = state.rows[sel].kind.clone();
    match start_row {
        RowKind::CreateNew => {
            begin_name_entry_create(state);
            ThemeEffect::None
        }
        RowKind::ImportItg => begin_import_picker(state),
        RowKind::Exit => crate::effects::sfx_then(
            "assets/sounds/start.ogg",
            ThemeEffect::Navigate(Screen::Options),
        ),
        RowKind::Profile { id, display_name } => {
            begin_profile_menu(state, &id, &display_name);
            crate::effects::sfx("assets/sounds/start.ogg")
        }
    }
}

#[inline(always)]
pub(super) const fn undo_nav_move(state: &mut State, undo: i8) {
    match undo {
        1 => move_selected(state, NavDirection::Down, NavWrap::Wrap),
        -1 => move_selected(state, NavDirection::Up, NavWrap::Wrap),
        _ => {}
    }
}

#[inline(always)]
pub(super) const fn undo_profile_menu_move(state: &mut State, undo: i8) {
    match undo {
        1 => move_profile_menu_selected(state, NavDirection::Down),
        -1 => move_profile_menu_selected(state, NavDirection::Up),
        _ => {}
    }
}

pub fn handle_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if state.import_job.is_some() {
        // While an import runs, the only interaction is Back to request a clean
        // cancel; everything else is swallowed so the modal stays put.
        if ev.pressed && matches!(ev.action, VirtualAction::p1_back | VirtualAction::p2_back) {
            return request_import_cancel(state);
        }
        return ThemeEffect::None;
    }
    if state.import_browse_pending {
        return ThemeEffect::None;
    }
    if state.import_message.is_some() {
        if ev.pressed
            && matches!(
                ev.action,
                VirtualAction::p1_start
                    | VirtualAction::p2_start
                    | VirtualAction::p1_back
                    | VirtualAction::p2_back
            )
        {
            return dismiss_import_message(state);
        }
        return ThemeEffect::None;
    }

    let three_key_action = screen_input::three_key_menu_action(
        &mut state.menu_lr_chord,
        ev,
        state.dedicated_three_key_nav,
    );
    if state.dedicated_three_key_nav {
        match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left
                if !ev.pressed =>
            {
                state.menu_lr_undo = 0;
                on_nav_release(state, NavDirection::Up);
                return ThemeEffect::None;
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right
                if !ev.pressed =>
            {
                state.menu_lr_undo = 0;
                on_nav_release(state, NavDirection::Down);
                return ThemeEffect::None;
            }
            _ => {}
        }
        if let Some((_, nav)) = three_key_action {
            if state.import_picker.is_some() {
                return match nav {
                    screen_input::ThreeKeyMenuAction::Prev => {
                        move_import_picker_selected(state, NavDirection::Up);
                        crate::effects::sfx("assets/sounds/change.ogg")
                    }
                    screen_input::ThreeKeyMenuAction::Next => {
                        move_import_picker_selected(state, NavDirection::Down);
                        crate::effects::sfx("assets/sounds/change.ogg")
                    }
                    screen_input::ThreeKeyMenuAction::Confirm => confirm_import_picker(state),
                    screen_input::ThreeKeyMenuAction::Cancel => {
                        cancel_import_picker(state);
                        ThemeEffect::None
                    }
                };
            }
            if state.name_entry.is_some() {
                return match nav {
                    screen_input::ThreeKeyMenuAction::Confirm => confirm_name_entry(state),
                    screen_input::ThreeKeyMenuAction::Cancel => {
                        cancel_name_entry(state);
                        ThemeEffect::None
                    }
                    _ => ThemeEffect::None,
                };
            }
            if state.delete_confirm.is_some() {
                return match nav {
                    screen_input::ThreeKeyMenuAction::Confirm => confirm_delete(state),
                    screen_input::ThreeKeyMenuAction::Cancel => {
                        cancel_delete_confirm(state);
                        ThemeEffect::None
                    }
                    _ => ThemeEffect::None,
                };
            }
            if state.profile_menu.is_some() {
                return match nav {
                    screen_input::ThreeKeyMenuAction::Prev => {
                        move_profile_menu_selected(state, NavDirection::Up);
                        on_nav_press(state, NavDirection::Up);
                        state.menu_lr_undo = 1;
                        crate::effects::sfx("assets/sounds/change.ogg")
                    }
                    screen_input::ThreeKeyMenuAction::Next => {
                        move_profile_menu_selected(state, NavDirection::Down);
                        on_nav_press(state, NavDirection::Down);
                        state.menu_lr_undo = -1;
                        crate::effects::sfx("assets/sounds/change.ogg")
                    }
                    screen_input::ThreeKeyMenuAction::Confirm => {
                        state.menu_lr_undo = 0;
                        confirm_profile_menu(state)
                    }
                    screen_input::ThreeKeyMenuAction::Cancel => {
                        undo_profile_menu_move(state, state.menu_lr_undo);
                        state.menu_lr_undo = 0;
                        cancel_profile_menu(state);
                        ThemeEffect::None
                    }
                };
            }
            return match nav {
                screen_input::ThreeKeyMenuAction::Prev => {
                    move_selected(state, NavDirection::Up, NavWrap::Wrap);
                    on_nav_press(state, NavDirection::Up);
                    state.menu_lr_undo = 1;
                    ThemeEffect::None
                }
                screen_input::ThreeKeyMenuAction::Next => {
                    move_selected(state, NavDirection::Down, NavWrap::Wrap);
                    on_nav_press(state, NavDirection::Down);
                    state.menu_lr_undo = -1;
                    ThemeEffect::None
                }
                screen_input::ThreeKeyMenuAction::Confirm => {
                    state.menu_lr_undo = 0;
                    activate_selected_row(state)
                }
                screen_input::ThreeKeyMenuAction::Cancel => {
                    undo_nav_move(state, state.menu_lr_undo);
                    state.menu_lr_undo = 0;
                    ThemeEffect::Navigate(Screen::Options)
                }
            };
        }
    }
    if state.import_picker.is_some() {
        return handle_import_picker_input(state, ev);
    }
    if state.name_entry.is_some() {
        return match ev.action {
            VirtualAction::p1_start | VirtualAction::p2_start if ev.pressed => {
                confirm_name_entry(state)
            }
            VirtualAction::p1_back | VirtualAction::p2_back if ev.pressed => {
                cancel_name_entry(state);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        };
    }

    if state.delete_confirm.is_some() {
        return match ev.action {
            VirtualAction::p1_start | VirtualAction::p2_start if ev.pressed => {
                confirm_delete(state)
            }
            VirtualAction::p1_back | VirtualAction::p2_back if ev.pressed => {
                cancel_delete_confirm(state);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        };
    }

    if state.profile_menu.is_some() {
        return match ev.action {
            VirtualAction::p1_back | VirtualAction::p2_back if ev.pressed => {
                cancel_profile_menu(state);
                ThemeEffect::None
            }
            VirtualAction::p1_up
            | VirtualAction::p1_menu_up
            | VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_up
            | VirtualAction::p2_menu_up
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left
                if ev.pressed =>
            {
                move_profile_menu_selected(state, NavDirection::Up);
                crate::effects::sfx("assets/sounds/change.ogg")
            }
            VirtualAction::p1_down
            | VirtualAction::p1_menu_down
            | VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_down
            | VirtualAction::p2_menu_down
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right
                if ev.pressed =>
            {
                move_profile_menu_selected(state, NavDirection::Down);
                crate::effects::sfx("assets/sounds/change.ogg")
            }
            VirtualAction::p1_start | VirtualAction::p2_start if ev.pressed => {
                confirm_profile_menu(state)
            }
            _ => ThemeEffect::None,
        };
    }

    match ev.action {
        VirtualAction::p1_back | VirtualAction::p2_back if ev.pressed => {
            return ThemeEffect::Navigate(Screen::Options);
        }
        VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p2_up
        | VirtualAction::p2_menu_up
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left => {
            if ev.pressed {
                move_selected(state, NavDirection::Up, NavWrap::Wrap);
                on_nav_press(state, NavDirection::Up);
            } else {
                on_nav_release(state, NavDirection::Up);
            }
        }
        VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_down
        | VirtualAction::p2_menu_down
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => {
            if ev.pressed {
                move_selected(state, NavDirection::Down, NavWrap::Wrap);
                on_nav_press(state, NavDirection::Down);
            } else {
                on_nav_release(state, NavDirection::Down);
            }
        }
        VirtualAction::p1_start | VirtualAction::p2_start if ev.pressed => {
            return activate_selected_row(state);
        }
        _ => {}
    }

    ThemeEffect::None
}

/// # Panics
///
/// Panics if an internal state invariant is violated.
pub fn handle_raw_key_event(state: &mut State, key_event: &RawKeyboardEvent) -> ThemeInputResult {
    if state.name_entry.is_none() {
        return ThemeInputResult::ignored();
    }
    if !key_event.pressed {
        // Let releases clear any keymap state established by the press that
        // opened this modal. Name entry ignores mapped release events.
        return ThemeInputResult::ignored();
    }
    match key_event.code {
        KeyCode::Backspace => {
            let entry = state
                .name_entry
                .as_mut()
                .expect("name entry presence checked above");
            let _ = entry.value.pop();
            entry.presentation.sync(&entry.value);
            entry.error = None;
        }
        KeyCode::Escape if !key_event.repeat => cancel_name_entry(state),
        KeyCode::Enter | KeyCode::NumpadEnter if !key_event.repeat => {
            return ThemeInputResult::consumed(confirm_name_entry(state));
        }
        _ => {}
    }
    ThemeInputResult::consumed(ThemeEffect::None)
}

pub fn handle_text(state: &mut State, text: &str) -> ThemeEffect {
    let Some(entry) = state.name_entry.as_mut() else {
        return ThemeEffect::None;
    };
    let mut len = entry.value.chars().count();
    for ch in text.chars() {
        if ch.is_control() {
            continue;
        }
        if len >= NAME_MAX_LEN {
            break;
        }
        entry.value.push(ch);
        len += 1;
    }
    entry.presentation.sync(&entry.value);
    entry.error = None;
    ThemeEffect::None
}

#[must_use]
pub fn in_transition() -> (Vec<Actor>, f32) {
    transitions::fade_in_black(TRANSITION_IN_DURATION, 1100)
}

#[must_use]
pub fn out_transition() -> (Vec<Actor>, f32) {
    transitions::fade_out_black(TRANSITION_OUT_DURATION, 1200)
}

