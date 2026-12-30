use super::super::*;

pub(in crate::screens::select_music) fn handle_leaderboard_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    match select_music_menu::handle_leaderboard_input(&mut state.leaderboard, ev) {
        select_music_menu::LeaderboardInputOutcome::ChangedPane => {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        select_music_menu::LeaderboardInputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        select_music_menu::LeaderboardInputOutcome::None => {}
    }

    ThemeEffect::None
}

pub(in crate::screens::select_music) fn handle_downloads_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    let total = state.downloads.len();
    match select_music_menu::handle_downloads_input(&mut state.downloads_overlay, ev, total) {
        select_music_menu::DownloadsInputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        select_music_menu::DownloadsInputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        select_music_menu::DownloadsInputOutcome::None => {}
    }

    ThemeEffect::None
}

pub(in crate::screens::select_music) fn handle_downloads_overlay_raw_key(state: &mut State, key: Option<&RawKeyboardEvent>) -> bool {
    if !downloads_overlay_visible(state) {
        return false;
    }
    let Some(key) = key else {
        return false;
    };
    if key.code != KeyCode::F5 {
        return false;
    }
    if key.pressed
        && !key.repeat
        && state
            .downloads
            .iter()
            .any(|download| download.complete && download.error_message.is_some())
    {
        queue_sfx(state, "assets/sounds/start.ogg");
        queue_online(state, crate::SimplyLoveOnlineRequest::RetryUnlockDownloads);
    }
    true
}

pub(in crate::screens::select_music) fn handle_srpg_shop_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }
    let dir = overlay_ud_dir(ev.action);
    if let Some(dir) = dir {
        if !ev.pressed {
            release_overlay_nav_hold(state, dir);
            return ThemeEffect::None;
        }
    } else if !ev.pressed {
        return ThemeEffect::None;
    } else {
        clear_overlay_nav_hold(state);
    }
    let outcome = select_music_menu::handle_srpg_shop_input(
        &mut state.srpg_shop_overlay,
        ev,
        &state.srpg_shop_snapshot,
    );
    match outcome {
        select_music_menu::SrpgShopInputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
        }
        select_music_menu::SrpgShopInputOutcome::Closed => {
            state.srpg_tab_held = false;
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        select_music_menu::SrpgShopInputOutcome::Refresh(side) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::RefreshSrpgShop { side },
            );
        }
        select_music_menu::SrpgShopInputOutcome::Download { shop_id, name, url } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::DownloadSrpgShopUnlock { shop_id, name, url },
            );
        }
        select_music_menu::SrpgShopInputOutcome::DownloadAll { shop_id, downloads } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            for download in downloads {
                queue_online(
                    state,
                    crate::SimplyLoveOnlineRequest::DownloadSrpgShopUnlock {
                        shop_id,
                        name: download.name,
                        url: download.url,
                    },
                );
            }
        }
        select_music_menu::SrpgShopInputOutcome::Purchase {
            shop_id,
            item_id,
            type_id,
        } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::PurchaseSrpgShopItem {
                    shop_id,
                    item_id,
                    type_id,
                },
            );
        }
        select_music_menu::SrpgShopInputOutcome::None => {
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
        }
    }
    ThemeEffect::None
}

pub(in crate::screens::select_music) fn handle_replay_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    match select_music_menu::handle_replay_input(&mut state.replay_overlay, ev) {
        select_music_menu::ReplayInputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
            ThemeEffect::None
        }
        select_music_menu::ReplayInputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
            ThemeEffect::None
        }
        select_music_menu::ReplayInputOutcome::StartGameplay(payload) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::StartReplay(payload))
        }
        select_music_menu::ReplayInputOutcome::None => ThemeEffect::None,
    }
}

pub(in crate::screens::select_music) fn handle_profile_switch_overlay_input(
    state: &mut State,
    ev: &InputEvent,
    effects: &mut Vec<ThemeEffect>,
) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    append_pending_runtime(state, ThemeEffect::None, effects);
    let Some(overlay) = &mut state.profile_switch_overlay else {
        return ThemeEffect::None;
    };
    let outcome = profile_boxes::handle_input(overlay, ev, effects);
    match outcome {
        profile_boxes::InputOutcome::Selected => {
            state.profile_switch_overlay = None;
            state.profile_switch_overlay_is_late_join = false;
        }
        profile_boxes::InputOutcome::Cancelled(_) => {
            let was_late_join = state.profile_switch_overlay_is_late_join;
            state.profile_switch_overlay = None;
            state.profile_switch_overlay_is_late_join = false;
            if was_late_join {
                // Cancelled mid-set join: revert to the single-player session
                // state so the late-joiner is fully unjoined again. No menu
                // to restore — the overlay was opened directly from a Start
                // press, not from the quick menu.
                cancel_late_join_session(state);
                queue_sfx(state, "assets/sounds/unjoin.ogg");
            } else {
                restore_select_music_menu_after_profile_overlay(state);
            }
        }
        profile_boxes::InputOutcome::Continue => {}
    }
    ThemeEffect::None
}

/// Revert the session to single-player after a late-join was cancelled from
/// the profile-switch overlay. Mirrors the inverse of `try_handle_late_join`.
pub(in crate::screens::select_music) fn cancel_late_join_session(state: &mut State) {
    let staying_side = state.session.player_side;
    let joined = match staying_side {
        profile_data::PlayerSide::P1 => [true, false],
        profile_data::PlayerSide::P2 => [false, true],
    };
    let style = if state.session.play_style.is_pump() {
        profile_data::PlayStyle::PumpSingle
    } else {
        profile_data::PlayStyle::Single
    };
    set_session(state, style, staying_side, joined);
}

pub(in crate::screens::select_music) fn handle_test_input_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    test_input::apply_virtual_input(&mut state.test_input_overlay, ev);
    let close_side = match ev.action {
        VirtualAction::p1_start | VirtualAction::p1_back => Some(profile_data::PlayerSide::P1),
        VirtualAction::p2_start | VirtualAction::p2_back => Some(profile_data::PlayerSide::P2),
        _ => None,
    };
    if ev.pressed && close_side.is_some_and(|side| state.session.side_joined(side)) {
        hide_test_input_overlay(state);
        queue_sfx(state, "assets/sounds/start.ogg");
    }
    ThemeEffect::None
}

pub(in crate::screens::select_music) fn handle_pad_config_overlay_input(state: &mut State, ev: &InputEvent, fine: bool) -> ThemeEffect {
    // Start drills into Advanced and Back steps back out of it, all handled
    // inside pad_config. Only a Back at the top (simple) level closes the
    // overlay, and only from a joined side.
    match pad_config::apply_edit(&mut state.pad_config_overlay, ev, fine) {
        pad_config::EditResult::ExitToParent => {
            let close_side = match ev.action {
                VirtualAction::p1_back => Some(profile_data::PlayerSide::P1),
                VirtualAction::p2_back => Some(profile_data::PlayerSide::P2),
                _ => None,
            };
            if close_side.is_some_and(|side| state.session.side_joined(side)) {
                hide_pad_config_overlay(state);
                queue_sfx(state, "assets/sounds/start.ogg");
            }
        }
        pad_config::EditResult::SaveRequested => perform_pad_profile_save(state),
        pad_config::EditResult::ApplyProfile => perform_pad_profile_apply(state),
        pad_config::EditResult::SetDefaultProfile => perform_pad_profile_set_default(state),
        pad_config::EditResult::Handled => {
            // Select opens the Profiles management list. begin_profiles self-gates
            // on `save_available` (set by the app: in-session SMX pad).
            if ev.pressed
                && matches!(
                    ev.action,
                    VirtualAction::p1_select | VirtualAction::p2_select
                )
            {
                pad_config::begin_profiles(&mut state.pad_config_overlay);
            }
        }
    }
    ThemeEffect::None
}

/// Request a recalled preset/saved config for the connected SMX pad on a side.
/// Shell reports successful hardware writes through `smx_pad_profile_events`.
pub(in crate::screens::select_music) fn request_pad_profile_recall(state: &mut State, p2: bool, preset: bool, name: &str) -> bool {
    // Player side is the slot (the SDK orders slot 0 = P1, slot 1 = P2 per the
    // pad→player assignment): P1 -> slot 0, P2 -> slot 1.
    let slot = usize::from(p2);
    if !state.smx_pads[slot].connected {
        return false;
    }
    let request = if preset {
        crate::SimplyLoveHardwareRequest::ApplySmxPadPreset {
            pad: slot,
            name: name.to_owned(),
        }
    } else {
        crate::SimplyLoveHardwareRequest::ApplySmxPadConfig {
            pad: slot,
            name: name.to_owned(),
        }
    };
    queue_hardware(state, request);
    true
}

/// Pure decision behind [`refresh_sibling_pad_list`]: given the edited `slot`
/// and the sibling slot's presence, return the intent to queue for the sibling
/// — or `None` when the sibling isn't present. Kept free of the global
/// SMX/session reads so it can be unit-tested.
pub(in crate::screens::select_music) fn sibling_refresh_intent(
    slot: usize,
    sibling_connected: bool,
    reresolve: bool,
) -> Option<PadConfigIntent> {
    if slot >= 2 || !sibling_connected {
        return None;
    }
    let other = 1 - slot;
    Some(if reresolve {
        PadConfigIntent::Invalidate { pad: other }
    } else {
        PadConfigIntent::RefreshList { pad: other }
    })
}

/// After a management edit to the machine's `padconfig.ini`, queue a refresh
/// for the *other* pad slot — the store is machine-global, so every edit is
/// visible to both pads. The config list is cached per pad slot, so without
/// this a config added/renamed/deleted via one pad stays invisible in the
/// sibling pad's list until something else invalidates it. `reresolve` picks
/// the stronger `Invalidate` (re-resolve + rebuild) for edits that can change
/// what the sibling should apply (delete); otherwise a list-only
/// `RefreshList`.
pub(in crate::screens::select_music) fn refresh_sibling_pad_list(state: &mut State, slot: usize, reresolve: bool) {
    let connected = slot < 2 && state.smx_pads[1 - slot].connected;
    if let Some(intent) = sibling_refresh_intent(slot, connected, reresolve) {
        state.pad_config_intents.push(intent);
    }
}

/// Handle a confirmed save box: rename an existing config, or capture the
/// cursor pad's live tuning as a new named config in the machine-global store.
/// SMX pads only.
pub(in crate::screens::select_music) fn perform_pad_profile_save(state: &mut State) {
    let Some(draft) = pad_config::take_save(&mut state.pad_config_overlay) else {
        return;
    };
    let name = draft.name.trim().to_owned();
    if name.is_empty() {
        return;
    }
    let Some(device) = pad_config::selected_device(&state.pad_config_overlay) else {
        return;
    };
    if device.backend != deadsync_input::fsr::BackendKind::Smx {
        return;
    }
    let slot = device.index;
    let Some(serial) = state.smx_pads.get(slot).map(|pad| pad.serial.clone()) else {
        return;
    };
    // Rename: just relabel the existing config (and honor the default toggle,
    // scoped to the pad being edited).
    if let Some(old) = draft.rename_of {
        queue_hardware(
            state,
            crate::SimplyLoveHardwareRequest::RenameSmxPadConfig {
                serial,
                old_name: old.clone(),
                new_name: name.clone(),
                set_default: draft.set_default,
            },
        );
        let pad = slot;
        if draft.set_default {
            // New default → re-resolve (applies it) and rebuild the list.
            state
                .pad_config_intents
                .push(PadConfigIntent::Invalidate { pad });
        } else {
            // Name changed but the applied config didn't → rebuild the list only.
            state
                .pad_config_intents
                .push(PadConfigIntent::RefreshList { pad });
            // If the renamed config was the active one, keep the marker following
            // it (checked against the mirror; the override updates the controller).
            if state.smx_applied[pad]
                .as_ref()
                .is_some_and(|a| !a.preset && a.name == old)
            {
                state.pad_config_intents.push(PadConfigIntent::Override {
                    pad,
                    applied: AppliedPadConfig {
                        preset: false,
                        name,
                    },
                });
            }
        }
        // The rename changed a name the sibling pad also lists; refresh its
        // cached copy so it doesn't show the stale name.
        refresh_sibling_pad_list(state, slot, false);
        queue_sfx(state, "assets/sounds/start.ogg");
        return;
    }
    queue_hardware(
        state,
        crate::SimplyLoveHardwareRequest::CaptureSmxPadConfig {
            pad: slot,
            name,
            set_default: draft.set_default,
            overwrite: false,
        },
    );
}

/// Resolve the profiles-list cursor to `(config_name, smx_slot)` for the
/// management actions. `None` unless the cursor pad is an in-session SMX pad
/// and the cursor is on a saved config (not "save new").
pub(in crate::screens::select_music) fn pad_overlay_profile_target(state: &State) -> Option<(String, usize)> {
    let device = pad_config::selected_device(&state.pad_config_overlay)?;
    if device.backend != deadsync_input::fsr::BackendKind::Smx {
        return None;
    }
    let name = pad_config::selected_profile_name(&state.pad_config_overlay)?;
    Some((name, device.index))
}

pub(in crate::screens::select_music) fn perform_pad_profile_apply(state: &mut State) {
    let Some((name, slot)) = pad_overlay_profile_target(state) else {
        return;
    };
    queue_hardware(
        state,
        crate::SimplyLoveHardwareRequest::ApplySmxPadConfig { pad: slot, name },
    );
}

/// Overwrite the cursor config with the pad's current live tuning, keeping its
/// name / default / serial. Lets the user re-capture into an existing profile
/// without retyping the name.
pub(in crate::screens::select_music) fn perform_pad_profile_overwrite(state: &mut State) {
    let Some((name, slot)) = pad_overlay_profile_target(state) else {
        return;
    };
    queue_hardware(
        state,
        crate::SimplyLoveHardwareRequest::CaptureSmxPadConfig {
            pad: slot,
            name,
            set_default: false,
            overwrite: true,
        },
    );
}

pub(in crate::screens::select_music) fn perform_pad_profile_set_default(state: &mut State) {
    if let Some((name, slot)) = pad_overlay_profile_target(state) {
        // Default is per pad: make this config the default for the cursor pad.
        let Some(serial) = state.smx_pads.get(slot).map(|pad| pad.serial.clone()) else {
            return;
        };
        queue_hardware(
            state,
            crate::SimplyLoveHardwareRequest::SetSmxPadConfigDefault { serial, name },
        );
        // A default change doesn't move the resolve signature, so ask the
        // controller to re-resolve (applies the new default + refreshes marker).
        state
            .pad_config_intents
            .push(PadConfigIntent::Invalidate { pad: slot });
        queue_sfx(state, "assets/sounds/start.ogg");
    }
}

pub(in crate::screens::select_music) fn perform_pad_profile_delete(state: &mut State) {
    if let Some((name, slot)) = pad_overlay_profile_target(state) {
        queue_hardware(
            state,
            crate::SimplyLoveHardwareRequest::DeleteSmxPadConfig { name },
        );
        // It may have been this pad's active/default config; re-resolve so the
        // controller falls back (and the marker updates).
        state
            .pad_config_intents
            .push(PadConfigIntent::Invalidate { pad: slot });
        // The delete removes the config for every pad; the sibling re-resolves
        // too in case it was that pad's default.
        refresh_sibling_pad_list(state, slot, true);
        queue_sfx(state, "assets/sounds/start.ogg");
    }
}

pub(in crate::screens::select_music) fn handle_select_music_menu_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    let dir = overlay_nav_dir(ev.action);
    if let Some(dir) = dir {
        if !ev.pressed {
            release_overlay_nav_hold(state, dir);
            return ThemeEffect::None;
        }
    } else if !ev.pressed {
        return ThemeEffect::None;
    } else {
        clear_overlay_nav_hold(state);
    }

    let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu else {
        return ThemeEffect::None;
    };

    let outcome = select_music_menu::handle_input(menu_state, ev);
    match outcome {
        select_music_menu::InputOutcome::None => {
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
            ThemeEffect::None
        }
        select_music_menu::InputOutcome::Moved => {
            queue_sfx(state, "assets/sounds/change.ogg");
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
            ThemeEffect::None
        }
        select_music_menu::InputOutcome::ToggleCategory(toggled_cat) => {
            let lists = build_select_music_menu(state);
            if let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu {
                menu_state.rebuild_entries(lists);
                let toggled_idx = menu_state
                    .cached_entries
                    .iter()
                    .position(|entry| {
                        matches!(
                            entry,
                            select_music_menu::Entry::CategoryHeader { category, .. }
                                if *category == toggled_cat
                        )
                    })
                    .unwrap_or(0);
                menu_state.selected_index = toggled_idx;
                menu_state.prev_selected_index = toggled_idx;
                menu_state.last_move_dir = 0;
                menu_state.focus_anim_elapsed = select_music_menu::FOCUS_TWEEN_SECONDS;
            }
            queue_sfx(state, "assets/sounds/start.ogg");
            ThemeEffect::None
        }
        select_music_menu::InputOutcome::ActivateAction(action, side) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            dispatch_menu_action(state, action, side)
        }
        select_music_menu::InputOutcome::Close => {
            queue_sfx(state, "assets/sounds/start.ogg");
            hide_select_music_menu(state);
            ThemeEffect::None
        }
    }
}

pub(in crate::screens::select_music) fn dispatch_menu_action(
    state: &mut State,
    action: select_music_menu::Action,
    side: profile_data::PlayerSide,
) -> ThemeEffect {
    match action {
        select_music_menu::Action::BackToMain => {
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortBySeries => apply_menu_sort(state, WheelSortMode::Series),
        select_music_menu::Action::SortByGroup => apply_menu_sort(state, WheelSortMode::Group),
        select_music_menu::Action::SortByTitle => apply_menu_sort(state, WheelSortMode::Title),
        select_music_menu::Action::SortByArtist => apply_menu_sort(state, WheelSortMode::Artist),
        select_music_menu::Action::SortByBpm => apply_menu_sort(state, WheelSortMode::Bpm),
        select_music_menu::Action::SortByLength => apply_menu_sort(state, WheelSortMode::Length),
        select_music_menu::Action::SortByMeter => apply_menu_sort(state, WheelSortMode::Meter),
        select_music_menu::Action::SortByPopularity => {
            apply_menu_sort(state, WheelSortMode::Popularity)
        }
        select_music_menu::Action::SortByRecent => apply_menu_sort(state, WheelSortMode::Recent),
        select_music_menu::Action::SortByGenre => apply_menu_sort(state, WheelSortMode::Genre),
        select_music_menu::Action::SortByTopGrades => {
            apply_menu_sort(state, WheelSortMode::TopGrades)
        }
        select_music_menu::Action::SortByPopularityP1 => {
            apply_wheel_sort(state, WheelSortMode::PopularityP1);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByPopularityP2 => {
            apply_wheel_sort(state, WheelSortMode::PopularityP2);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByRecentP1 => {
            apply_wheel_sort(state, WheelSortMode::RecentP1);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByRecentP2 => {
            apply_wheel_sort(state, WheelSortMode::RecentP2);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByTopGradesP1 => {
            apply_wheel_sort(state, WheelSortMode::TopGradesP1);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByTopGradesP2 => {
            apply_wheel_sort(state, WheelSortMode::TopGradesP2);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::PlayNextRequest => {
            // Nothing playable: stay in the menu, whose label says why.
            if requests::play_next(state) {
                hide_select_music_menu(state);
            }
            ThemeEffect::None
        }
        select_music_menu::Action::ToggleRequests => {
            // The menu relabels when the server's answer comes back.
            if let Some(open) = requests::toggled_open(state) {
                queue_online(
                    state,
                    crate::SimplyLoveOnlineRequest::Requestline(
                        crate::SimplyLoveRequestlineRequest::SetOpen { open },
                    ),
                );
            }
            ThemeEffect::None
        }
        select_music_menu::Action::CancelRequest => {
            if let Some(id) = requests::cancel_highlighted(state) {
                queue_online(
                    state,
                    crate::SimplyLoveOnlineRequest::Requestline(
                        crate::SimplyLoveRequestlineRequest::Remove { id },
                    ),
                );
            }
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::RequestlineStatus => ThemeEffect::None,
        select_music_menu::Action::SortByPlaylist(id) => {
            state.active_playlist_id = Some(id);
            apply_wheel_sort(state, WheelSortMode::Playlist);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ToggleFavorite => {
            toggle_favorite_for_selected_entry(state, side);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByFavorites => {
            apply_wheel_sort(state, WheelSortMode::Favorites(side));
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToSingle => {
            switch_single_player_style(state, profile_data::PlayStyle::Single);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToDouble => {
            switch_single_player_style(state, profile_data::PlayStyle::Double);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToVersus => {
            switch_two_player_style(state, profile_data::PlayStyle::Versus);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToRoutine => {
            switch_two_player_style(state, profile_data::PlayStyle::Routine);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToCouple => {
            switch_two_player_style(state, profile_data::PlayStyle::Couple);
            ThemeEffect::None
        }
        select_music_menu::Action::HardTechArena => {
            hide_select_music_menu(state);
            state.hard_tech_arena_requested = true;
            ThemeEffect::None
        }
        select_music_menu::Action::TestInput => {
            hide_select_music_menu(state);
            show_test_input_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ConfigurePads => {
            hide_select_music_menu(state);
            show_pad_config_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ApplyPadProfile {
            p2, preset, name, ..
        } => {
            hide_select_music_menu(state);
            let _ = request_pad_profile_recall(state, p2, preset, &name);
            ThemeEffect::None
        }
        select_music_menu::Action::SongSearch => {
            hide_select_music_menu(state);
            open_song_search(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchProfile => {
            show_profile_switch_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ReloadSongsCourses => {
            hide_select_music_menu(state);
            start_reload_songs_and_courses(state)
        }
        select_music_menu::Action::ShowLobbies => {
            hide_select_music_menu(state);
            show_lobby_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ViewDownloads => {
            hide_select_music_menu(state);
            show_downloads_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SrpgShop => {
            hide_select_music_menu(state);
            show_srpg_shop_overlay(state, side);
            ThemeEffect::None
        }
        select_music_menu::Action::NullOrDiePack => {
            hide_select_music_menu(state);
            pack_sync::show_from_selected(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SyncSong => {
            hide_select_music_menu(state);
            show_sync_song_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SyncPack => {
            hide_select_music_menu(state);
            show_sync_pack_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::PlayReplay => {
            hide_select_music_menu(state);
            show_replay_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::PracticeMode => {
            hide_select_music_menu(state);
            ThemeEffect::Navigate(Screen::Practice)
        }
        select_music_menu::Action::ShowLeaderboard => {
            hide_select_music_menu(state);
            show_leaderboard_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ShowSetSummary => {
            hide_select_music_menu(state);
            ThemeEffect::Navigate(crate::screens::Screen::EvaluationSummary)
        }
    }
}

pub(in crate::screens::select_music) fn apply_menu_sort(state: &mut State, sort: WheelSortMode) -> ThemeEffect {
    apply_wheel_sort(state, sort);
    hide_select_music_menu(state);
    if !state.policy.interaction.remember_last_sort {
        return ThemeEffect::None;
    }
    let Some(sort) = saved_sort(sort) else {
        return ThemeEffect::None;
    };
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Config(
        crate::SimplyLoveConfigRequest::SelectMusic(
            crate::SimplyLoveSelectMusicConfigRequest::LastSort(sort),
        ),
    ))
}

pub(in crate::screens::select_music) fn handle_song_search_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if state.song_search.is_hidden() {
        return ThemeEffect::None;
    }
    // Keyboard goes through the raw key path; only pad actions drive it here.
    if ev.source == InputSource::Keyboard {
        return ThemeEffect::None;
    }
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    // Vertical: move the highlight (with hold-to-repeat).
    if let Some(dir) = overlay_ud_dir(ev.action) {
        if !ev.pressed {
            release_overlay_nav_hold(state, dir);
            return ThemeEffect::None;
        }
        start_overlay_nav_hold(state, dir);
        if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
            let _ = select_music_menu::song_search_move(open, overlay_nav_delta(dir));
        }
        return ThemeEffect::None;
    }

    if !ev.pressed {
        return ThemeEffect::None;
    }

    // Horizontal: toggle the search scope (Songs <-> Packs).
    if overlay_horizontal(ev.action) {
        clear_overlay_nav_hold(state);
        toggle_song_search_scope(state);
        return ThemeEffect::None;
    }

    clear_overlay_nav_hold(state);
    match ev.action {
        VirtualAction::p1_start | VirtualAction::p2_start => {
            commit_song_search(state);
        }
        VirtualAction::p1_back
        | VirtualAction::p2_back
        | VirtualAction::p1_select
        | VirtualAction::p2_select => {
            cancel_song_search(state);
        }
        _ => {}
    }
    ThemeEffect::None
}

