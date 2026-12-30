use super::*;

pub(super) const fn trigger_invalid_choice(state: &mut State, is_p1: bool) -> ThemeEffect {
    if is_p1 {
        state.p1_shake_t = 0.0;
        // Simply Love `InvalidChoiceMessageCommand` starts with `finishtweening()`,
        // so ensure any join pulse is fully settled before we shake.
        state.p1_join_pulse_t = JOIN_PULSE_DURATION;
    } else {
        state.p2_shake_t = 0.0;
        state.p2_join_pulse_t = JOIN_PULSE_DURATION;
    }
    crate::effects::sfx("assets/sounds/boom.ogg")
}

pub(super) fn shift_choice(state: &mut State, side: profile_data::PlayerSide, dir: i32) -> bool {
    let player = profile_data::player_side_index(side);
    if state.seats.states()[player] != PickerSeat::Choosing {
        return false;
    }
    let (selected_index, preview_slot) = match side {
        profile_data::PlayerSide::P1 => {
            (&mut state.p1_selected_index, &mut state.p1_preview_noteskin)
        }
        profile_data::PlayerSide::P2 => {
            (&mut state.p2_selected_index, &mut state.p2_preview_noteskin)
        }
    };
    let old_index = *selected_index;
    if dir < 0 {
        if *selected_index > 0 {
            *selected_index -= 1;
        }
    } else if *selected_index + 1 < state.choices.len() {
        *selected_index += 1;
    }
    if *selected_index == old_index {
        return false;
    }
    let new_index = *selected_index;
    *preview_slot =
        preview_noteskin_for_choice(&mut state.noteskin_cache, &state.choices, new_index);
    // Seed the scroller offset so the rows visually start at the old position and
    // tween toward the new selection. Accumulates across rapid presses.
    let delta = new_index as f32 - old_index as f32;
    match side {
        profile_data::PlayerSide::P1 => state.p1_scroll_anim += delta,
        profile_data::PlayerSide::P2 => state.p2_scroll_anim += delta,
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputOutcome {
    Continue,
    Selected,
    Cancelled(Screen),
}

pub(super) const MAX_INPUT_EFFECTS: usize = 2;

pub(super) fn handle_cancel(
    state: &mut State,
    side: profile_data::PlayerSide,
    effects: &mut Vec<ThemeEffect>,
) -> InputOutcome {
    match state.seats.back(side) {
        PickerBack::SeatChanged => {
            effects.push(crate::effects::sfx("assets/sounds/unjoin.ogg"));
            InputOutcome::Continue
        }
        PickerBack::OtherJoined => InputOutcome::Continue,
        PickerBack::Cancelled => {
            state.exit_anim = true;
            let _ = exit_anim_t(true);
            InputOutcome::Cancelled(if state.fast_switch {
                Screen::SelectMusic
            } else {
                Screen::Menu
            })
        }
    }
}

pub(super) fn handle_start(
    state: &mut State,
    side: profile_data::PlayerSide,
    effects: &mut Vec<ThemeEffect>,
) -> InputOutcome {
    let indices = [state.p1_selected_index, state.p2_selected_index];
    let choices = indices.map(|index| state.choices.get(index).map(|choice| &choice.kind));
    match state.seats.start(side, choices) {
        PickerStart::Waiting => InputOutcome::Continue,
        PickerStart::Joined => {
            let player = profile_data::player_side_index(side);
            let preview = preview_noteskin_for_choice(
                &mut state.noteskin_cache,
                &state.choices,
                indices[player],
            );
            match side {
                profile_data::PlayerSide::P1 => {
                    state.p1_join_pulse_t = 0.0;
                    state.p1_preview_noteskin = preview;
                }
                profile_data::PlayerSide::P2 => {
                    state.p2_join_pulse_t = 0.0;
                    state.p2_preview_noteskin = preview;
                }
            }
            effects.push(crate::effects::sfx("assets/sounds/start.ogg"));
            InputOutcome::Continue
        }
        PickerStart::DuplicateProfile => {
            effects.push(trigger_invalid_choice(state, side == profile_data::PlayerSide::P1));
            InputOutcome::Continue
        }
        PickerStart::Confirmed => {
            state.exit_anim = true;
            let _ = exit_anim_t(true);
            let [p1_joined, p2_joined] = state.seats.states().map(PickerSeat::joined);
            let selected_profile = |choice: Option<&profile_data::ActiveProfile>, joined: bool| {
                choice
                    .filter(|_| joined)
                    .cloned()
                    .unwrap_or(profile_data::ActiveProfile::Guest)
            };
            let [p1, p2] = choices;
            let p1 = selected_profile(p1, p1_joined);
            let p2 = selected_profile(p2, p2_joined);
            effects.extend([
                crate::effects::sfx("assets/sounds/start.ogg"),
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                    crate::SimplyLoveProfileRequest::Select {
                        p1,
                        p2,
                        p1_joined,
                        p2_joined,
                        fast_switch: state.fast_switch,
                    },
                )),
            ]);
            InputOutcome::Selected
        }
    }
}

pub fn handle_input(
    state: &mut State,
    ev: &InputEvent,
    effects: &mut Vec<ThemeEffect>,
) -> InputOutcome {
    let start_len = effects.len();
    let outcome = handle_input_impl(state, ev, effects);
    debug_assert!(effects.len() - start_len <= MAX_INPUT_EFFECTS);
    outcome
}

pub(super) fn handle_input_impl(
    state: &mut State,
    ev: &InputEvent,
    effects: &mut Vec<ThemeEffect>,
) -> InputOutcome {
    let chord_side = if state.three_key_navigation {
        state.menu_lr_chord.update(ev)
    } else {
        None
    };
    if !ev.pressed {
        if let Some(side) = screen_input::menu_lr_side(ev.action) {
            state.menu_lr_undo[profile_data::player_side_index(side)] = 0;
        }
        return InputOutcome::Continue;
    }
    if state.exit_anim {
        return InputOutcome::Continue;
    }
    if let Some(side) = chord_side {
        let undo = state.menu_lr_undo[profile_data::player_side_index(side)];
        state.menu_lr_undo[profile_data::player_side_index(side)] = 0;
        if undo != 0 {
            let _ = shift_choice(state, side, i32::from(undo));
        }
        return handle_cancel(state, side, effects);
    }

    match ev.action {
        VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p1_left
        | VirtualAction::p1_menu_left => {
            let shifted = shift_choice(state, profile_data::PlayerSide::P1, -1);
            state.menu_lr_undo[profile_data::player_side_index(profile_data::PlayerSide::P1)] =
                if shifted { 1 } else { 0 };
            if shifted {
                effects.push(crate::effects::sfx("assets/sounds/expand.ogg"));
            }
            InputOutcome::Continue
        }
        VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p1_right
        | VirtualAction::p1_menu_right => {
            let shifted = shift_choice(state, profile_data::PlayerSide::P1, 1);
            state.menu_lr_undo[profile_data::player_side_index(profile_data::PlayerSide::P1)] =
                if shifted { -1 } else { 0 };
            if shifted {
                effects.push(crate::effects::sfx("assets/sounds/expand.ogg"));
            }
            InputOutcome::Continue
        }
        VirtualAction::p1_start => handle_start(state, profile_data::PlayerSide::P1, effects),
        VirtualAction::p1_back | VirtualAction::p1_select => {
            handle_cancel(state, profile_data::PlayerSide::P1, effects)
        }
        VirtualAction::p2_up
        | VirtualAction::p2_menu_up
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left => {
            let shifted = shift_choice(state, profile_data::PlayerSide::P2, -1);
            state.menu_lr_undo[profile_data::player_side_index(profile_data::PlayerSide::P2)] =
                if shifted { 1 } else { 0 };
            if shifted {
                effects.push(crate::effects::sfx("assets/sounds/expand.ogg"));
            }
            InputOutcome::Continue
        }
        VirtualAction::p2_down
        | VirtualAction::p2_menu_down
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => {
            let shifted = shift_choice(state, profile_data::PlayerSide::P2, 1);
            state.menu_lr_undo[profile_data::player_side_index(profile_data::PlayerSide::P2)] =
                if shifted { -1 } else { 0 };
            if shifted {
                effects.push(crate::effects::sfx("assets/sounds/expand.ogg"));
            }
            InputOutcome::Continue
        }
        VirtualAction::p2_start => handle_start(state, profile_data::PlayerSide::P2, effects),
        VirtualAction::p2_back | VirtualAction::p2_select => {
            handle_cancel(state, profile_data::PlayerSide::P2, effects)
        }
        _ => InputOutcome::Continue,
    }
}

