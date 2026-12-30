use super::super::*;
use deadlib_assets::AssetView;

pub fn handle_input(
    state: &mut State,
    asset_manager: &dyn AssetView,
    updater: &SimplyLoveUpdaterView,
    ev: &InputEvent,
    effects: &mut Vec<ThemeEffect>,
) {
    let effect = handle_input_impl(state, asset_manager, updater, ev, effects);
    append_pending_effects(state, effect, effects);
}

pub(in crate::screens::options) fn handle_input_impl(
    state: &mut State,
    asset_manager: &dyn AssetView,
    updater: &SimplyLoveUpdaterView,
    ev: &InputEvent,
    effects: &mut Vec<ThemeEffect>,
) -> ThemeEffect {
    use crate::screens::components::shared::{ffmpeg_overlay, update_overlay};

    match workshop_input(&updater.workshop, ev) {
        update_overlay::InputOutcome::Passthrough => {}
        update_overlay::InputOutcome::Consumed => return ThemeEffect::None,
        update_overlay::InputOutcome::Request(request) => {
            return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Updater(request));
        }
    }

    match update_overlay::handle_input(&updater.update, ev) {
        update_overlay::InputOutcome::Passthrough => {}
        update_overlay::InputOutcome::Consumed => return ThemeEffect::None,
        update_overlay::InputOutcome::Request(request) => {
            return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Updater(request));
        }
    }
    match ffmpeg_overlay::handle_input(&updater.ffmpeg, ev) {
        update_overlay::InputOutcome::Passthrough => {}
        update_overlay::InputOutcome::Consumed => return ThemeEffect::None,
        update_overlay::InputOutcome::Request(request) => {
            return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Updater(request));
        }
    }
    if state.reload_ui.is_some() {
        return ThemeEffect::None;
    }
    if state.search.is_open() {
        search::handle_input(state, ev);
        return ThemeEffect::None;
    }
    if let Some(effect) = handle_twitch_channel_input(state, ev) {
        return effect;
    }
    if let Some(effect) = handle_judgment_palette_input(state, ev) {
        return effect;
    }
    if let Some(effect) = handle_browser_input(state, ev) {
        return effect;
    }
    let dedicated_three_key = dedicated_three_key_nav(state);
    let three_key_action =
        screen_input::three_key_menu_action(&mut state.menu_lr_chord, ev, dedicated_three_key);
    if state.score_import_pack_picker.is_some() {
        if let Some((_, nav)) = three_key_action {
            match nav {
                screen_input::ThreeKeyMenuAction::Prev => {
                    pack_picker_step(state, -1);
                    queue_sfx(state, "assets/sounds/change.ogg");
                }
                screen_input::ThreeKeyMenuAction::Next => {
                    pack_picker_step(state, 1);
                    queue_sfx(state, "assets/sounds/change.ogg");
                }
                screen_input::ThreeKeyMenuAction::Confirm => {
                    if pack_picker_toggle_current(state) {
                        queue_sfx(state, "assets/sounds/start.ogg");
                    }
                }
                screen_input::ThreeKeyMenuAction::Cancel => {
                    close_score_import_pack_picker(state);
                    queue_sfx(state, "assets/sounds/change.ogg");
                }
            }
            return ThemeEffect::None;
        }
        if !ev.pressed {
            // Track release to disable hold-repeat.
            match ev.action {
                VirtualAction::p1_up
                | VirtualAction::p1_menu_up
                | VirtualAction::p2_up
                | VirtualAction::p2_menu_up => {
                    on_nav_release(state, NavDirection::Up);
                }
                VirtualAction::p1_down
                | VirtualAction::p1_menu_down
                | VirtualAction::p2_down
                | VirtualAction::p2_menu_down => {
                    on_nav_release(state, NavDirection::Down);
                }
                _ => {}
            }
            return ThemeEffect::None;
        }
        match ev.action {
            VirtualAction::p1_up
            | VirtualAction::p1_menu_up
            | VirtualAction::p2_up
            | VirtualAction::p2_menu_up => {
                pack_picker_step(state, -1);
                on_nav_press(state, NavDirection::Up);
                queue_sfx(state, "assets/sounds/change.ogg");
            }
            VirtualAction::p1_down
            | VirtualAction::p1_menu_down
            | VirtualAction::p2_down
            | VirtualAction::p2_menu_down => {
                pack_picker_step(state, 1);
                on_nav_press(state, NavDirection::Down);
                queue_sfx(state, "assets/sounds/change.ogg");
            }
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left => {
                pack_picker_page(state, -1);
                queue_sfx(state, "assets/sounds/change.ogg");
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right => {
                pack_picker_page(state, 1);
                queue_sfx(state, "assets/sounds/change.ogg");
            }
            VirtualAction::p1_start | VirtualAction::p2_start => {
                if pack_picker_toggle_current(state) {
                    queue_sfx(state, "assets/sounds/start.ogg");
                }
            }
            VirtualAction::p1_select | VirtualAction::p2_select => {
                toggle_all_score_import_packs(state);
                queue_sfx(state, "assets/sounds/start.ogg");
            }
            VirtualAction::p1_back | VirtualAction::p2_back => {
                close_score_import_pack_picker(state);
                queue_sfx(state, "assets/sounds/change.ogg");
            }
            _ => {}
        }
        return ThemeEffect::None;
    }
    if let Some(score_import) = state.score_import_ui.as_ref() {
        // After completion, any Confirm or Cancel input dismisses the overlay
        // — the worker has already finished, so no cancel signal is needed.
        if score_import.done {
            let dismiss = matches!(
                three_key_action,
                Some((
                    _,
                    screen_input::ThreeKeyMenuAction::Cancel
                        | screen_input::ThreeKeyMenuAction::Confirm
                ))
            ) || (ev.pressed
                && matches!(
                    ev.action,
                    VirtualAction::p1_back
                        | VirtualAction::p2_back
                        | VirtualAction::p1_start
                        | VirtualAction::p2_start
                ));
            if dismiss {
                clear_navigation_holds(state);
                state.score_import_ui = None;
                queue_sfx(state, "assets/sounds/start.ogg");
            }
            return ThemeEffect::None;
        }
        let cancel_requested = matches!(
            three_key_action,
            Some((_, screen_input::ThreeKeyMenuAction::Cancel))
        ) || (ev.pressed
            && matches!(ev.action, VirtualAction::p1_back | VirtualAction::p2_back));
        if cancel_requested {
            clear_navigation_holds(state);
            state.score_import_ui = None;
            queue_online(state, crate::SimplyLoveOnlineRequest::CancelScoreImport);
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        return ThemeEffect::None;
    }
    if let Some(apply_rg) = state.apply_replaygain_ui.as_mut() {
        // After completion, any Confirm/Start/Cancel dismisses the overlay.
        if apply_rg.finished {
            let dismiss = matches!(
                three_key_action,
                Some((
                    _,
                    screen_input::ThreeKeyMenuAction::Cancel
                        | screen_input::ThreeKeyMenuAction::Confirm
                ))
            ) || (ev.pressed
                && matches!(
                    ev.action,
                    VirtualAction::p1_back
                        | VirtualAction::p2_back
                        | VirtualAction::p1_start
                        | VirtualAction::p2_start
                ));
            if dismiss {
                clear_navigation_holds(state);
                state.apply_replaygain_ui = None;
                queue_sfx(state, "assets/sounds/start.ogg");
            }
            return ThemeEffect::None;
        }
        let cancel_requested = matches!(
            three_key_action,
            Some((_, screen_input::ThreeKeyMenuAction::Cancel))
        ) || (ev.pressed
            && matches!(ev.action, VirtualAction::p1_back | VirtualAction::p2_back));
        if cancel_requested && !apply_rg.cancel_requested {
            apply_rg.cancel_requested = true;
            queue_sfx(state, "assets/sounds/change.ogg");
            return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
                crate::SimplyLoveContentRequest::SkipReplayGain,
            ));
        }
        return ThemeEffect::None;
    }
    if !matches!(
        state.pack_sync_overlay,
        shared_pack_sync::OverlayState::Hidden
    ) {
        append_pending_effects(state, ThemeEffect::None, effects);
        handle_pack_sync_input(state, ev, effects);
        return ThemeEffect::None;
    }
    if let Some(confirm) = state.score_import_confirm.as_mut() {
        if let Some((_, nav)) = three_key_action {
            match nav {
                screen_input::ThreeKeyMenuAction::Prev => {
                    if confirm.active_choice > 0 {
                        confirm.active_choice -= 1;
                        queue_sfx(state, "assets/sounds/change.ogg");
                    }
                }
                screen_input::ThreeKeyMenuAction::Next => {
                    if confirm.active_choice < 1 {
                        confirm.active_choice += 1;
                        queue_sfx(state, "assets/sounds/change.ogg");
                    }
                }
                screen_input::ThreeKeyMenuAction::Confirm => {
                    let should_start = confirm.active_choice == 0;
                    queue_sfx(state, "assets/sounds/start.ogg");
                    if should_start {
                        clear_navigation_holds(state);
                        begin_score_import_from_confirm(state);
                    } else {
                        clear_navigation_holds(state);
                        state.score_import_confirm = None;
                    }
                }
                screen_input::ThreeKeyMenuAction::Cancel => {
                    clear_navigation_holds(state);
                    state.score_import_confirm = None;
                    queue_sfx(state, "assets/sounds/change.ogg");
                }
            }
            return ThemeEffect::None;
        }
        if !ev.pressed {
            return ThemeEffect::None;
        }
        match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left => {
                if confirm.active_choice > 0 {
                    confirm.active_choice -= 1;
                    queue_sfx(state, "assets/sounds/change.ogg");
                }
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right => {
                if confirm.active_choice < 1 {
                    confirm.active_choice += 1;
                    queue_sfx(state, "assets/sounds/change.ogg");
                }
            }
            VirtualAction::p1_start
            | VirtualAction::p1_select
            | VirtualAction::p2_start
            | VirtualAction::p2_select => {
                let should_start = confirm.active_choice == 0;
                queue_sfx(state, "assets/sounds/start.ogg");
                if should_start {
                    clear_navigation_holds(state);
                    begin_score_import_from_confirm(state);
                } else {
                    clear_navigation_holds(state);
                    state.score_import_confirm = None;
                }
            }
            VirtualAction::p1_back | VirtualAction::p2_back => {
                clear_navigation_holds(state);
                state.score_import_confirm = None;
                queue_sfx(state, "assets/sounds/change.ogg");
            }
            _ => {}
        }
        return ThemeEffect::None;
    }
    if let Some(confirm) = state.sync_pack_confirm.as_mut() {
        if let Some((_, nav)) = three_key_action {
            match nav {
                screen_input::ThreeKeyMenuAction::Prev => {
                    if confirm.active_choice > 0 {
                        confirm.active_choice -= 1;
                        queue_sfx(state, "assets/sounds/change.ogg");
                    }
                }
                screen_input::ThreeKeyMenuAction::Next => {
                    if confirm.active_choice < 1 {
                        confirm.active_choice += 1;
                        queue_sfx(state, "assets/sounds/change.ogg");
                    }
                }
                screen_input::ThreeKeyMenuAction::Confirm => {
                    let should_start = confirm.active_choice == 0;
                    queue_sfx(state, "assets/sounds/start.ogg");
                    clear_navigation_holds(state);
                    if should_start {
                        begin_pack_sync_from_confirm(state);
                    } else {
                        state.sync_pack_confirm = None;
                    }
                }
                screen_input::ThreeKeyMenuAction::Cancel => {
                    clear_navigation_holds(state);
                    state.sync_pack_confirm = None;
                    queue_sfx(state, "assets/sounds/change.ogg");
                }
            }
            return ThemeEffect::None;
        }
        if !ev.pressed {
            return ThemeEffect::None;
        }
        match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left => {
                if confirm.active_choice > 0 {
                    confirm.active_choice -= 1;
                    queue_sfx(state, "assets/sounds/change.ogg");
                }
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right => {
                if confirm.active_choice < 1 {
                    confirm.active_choice += 1;
                    queue_sfx(state, "assets/sounds/change.ogg");
                }
            }
            VirtualAction::p1_start
            | VirtualAction::p1_select
            | VirtualAction::p2_start
            | VirtualAction::p2_select => {
                let should_start = confirm.active_choice == 0;
                queue_sfx(state, "assets/sounds/start.ogg");
                clear_navigation_holds(state);
                if should_start {
                    begin_pack_sync_from_confirm(state);
                } else {
                    state.sync_pack_confirm = None;
                }
            }
            VirtualAction::p1_back | VirtualAction::p2_back => {
                clear_navigation_holds(state);
                state.sync_pack_confirm = None;
                queue_sfx(state, "assets/sounds/change.ogg");
            }
            _ => {}
        }
        return ThemeEffect::None;
    }
    // Ignore new navigation while a local submenu fade is in progress.
    if !matches!(state.submenu_transition, SubmenuTransition::None) {
        return ThemeEffect::None;
    }
    if dedicated_three_key_nav(state)
        && matches!(state.view, OptionsView::Main | OptionsView::Submenu(_))
        && dedicated_three_key_options_event(ev.action)
    {
        return handle_dedicated_three_key_options_input(state, asset_manager, ev);
    }
    if let Some((_, nav)) = three_key_action {
        return match nav {
            screen_input::ThreeKeyMenuAction::Prev => {
                move_options_selection_vertical(state, asset_manager, NavDirection::Up);
                on_nav_press(state, NavDirection::Up);
                state.menu_lr_undo = 1;
                ThemeEffect::None
            }
            screen_input::ThreeKeyMenuAction::Next => {
                move_options_selection_vertical(state, asset_manager, NavDirection::Down);
                on_nav_press(state, NavDirection::Down);
                state.menu_lr_undo = -1;
                ThemeEffect::None
            }
            screen_input::ThreeKeyMenuAction::Confirm => {
                state.menu_lr_undo = 0;
                clear_navigation_holds(state);
                activate_current_selection(state, asset_manager)
            }
            screen_input::ThreeKeyMenuAction::Cancel => {
                undo_three_key_selection(state, asset_manager);
                state.menu_lr_undo = 0;
                clear_navigation_holds(state);
                cancel_current_view(state)
            }
        };
    }

    match ev.action {
        VirtualAction::p1_back | VirtualAction::p2_back if ev.pressed => {
            return cancel_current_view(state);
        }
        VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p2_up
        | VirtualAction::p2_menu_up => {
            if ev.pressed {
                move_options_selection_vertical(state, asset_manager, NavDirection::Up);
                on_nav_press(state, NavDirection::Up);
            } else {
                on_nav_release(state, NavDirection::Up);
            }
        }
        VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p2_down
        | VirtualAction::p2_menu_down => {
            if ev.pressed {
                move_options_selection_vertical(state, asset_manager, NavDirection::Down);
                on_nav_press(state, NavDirection::Down);
            } else {
                on_nav_release(state, NavDirection::Down);
            }
        }
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left => {
            if !ev.pressed {
                // The press may have armed either hold (nav on a link row,
                // value-repeat on a choice row) and the cursor may have moved
                // since; releasing both is a no-op for the one not armed.
                on_nav_release(state, NavDirection::Up);
                on_lr_release(state, -1);
            } else if matches!(state.view, OptionsView::Main) || selected_row_lr_navigates(state) {
                move_options_selection_vertical(state, asset_manager, NavDirection::Up);
                on_nav_press(state, NavDirection::Up);
            } else {
                if let Some(action) =
                    apply_submenu_choice_delta(state, asset_manager, -1, NavWrap::Wrap)
                {
                    on_lr_press(state, -1);
                    return action;
                }
                on_lr_press(state, -1);
            }
        }
        VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => {
            if !ev.pressed {
                on_nav_release(state, NavDirection::Down);
                on_lr_release(state, 1);
            } else if matches!(state.view, OptionsView::Main) || selected_row_lr_navigates(state) {
                move_options_selection_vertical(state, asset_manager, NavDirection::Down);
                on_nav_press(state, NavDirection::Down);
            } else {
                if let Some(action) =
                    apply_submenu_choice_delta(state, asset_manager, 1, NavWrap::Wrap)
                {
                    on_lr_press(state, 1);
                    return action;
                }
                on_lr_press(state, 1);
            }
        }
        VirtualAction::p1_start | VirtualAction::p2_start if ev.pressed => {
            return activate_current_selection(state, asset_manager);
        }
        _ => {}
    }
    ThemeEffect::None
}
