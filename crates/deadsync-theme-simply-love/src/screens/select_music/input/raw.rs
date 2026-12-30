use super::super::*;

/// Maps a raw keyboard press to a Select Music menu action using the
/// user-configurable shortcut keys. Only fires on the main music wheel
/// (sort menu and song search hidden), ignores key repeats, and yields to
/// any mapped player/menu input so wheel navigation keeps priority. The
/// Practice Mode shortcut additionally requires a song (not a pack header)
/// to be selected, mirroring the sort-menu availability rule.
pub(in crate::screens::select_music) fn configurable_shortcut_action(
    state: &State,
    key: Option<&RawKeyboardEvent>,
) -> Option<select_music_menu::Action> {
    let key = key?;
    if !key.pressed || key.repeat || key_bound_to_player_input(key) {
        return None;
    }
    if !matches!(state.select_music_menu, select_music_menu::State::Hidden)
        || !matches!(
            state.song_search,
            select_music_menu::SongSearchState::Hidden
        )
        || !matches!(
            state.leaderboard,
            select_music_menu::LeaderboardOverlayState::Hidden
        )
        || !matches!(
            state.downloads_overlay,
            select_music_menu::DownloadsOverlayState::Hidden
        )
        || !matches!(
            state.srpg_shop_overlay,
            select_music_menu::SrpgShopOverlayState::Hidden
        )
        || !preview_mute_allowed(state)
    {
        return None;
    }
    let shortcuts = state.policy.interaction;
    let code = key.code;
    if code == shortcuts.practice_shortcut {
        // Practice Mode is only available with a song (not a pack header)
        // selected. When unavailable, fall through so a duplicate key mapping
        // can still match another shortcut.
        let has_song_selected = matches!(
            state.entries.get(state.selected_index),
            Some(MusicWheelEntry::Song(_))
        );
        if has_song_selected {
            return Some(select_music_menu::Action::PracticeMode);
        }
    }
    if code == shortcuts.song_search_shortcut {
        return Some(select_music_menu::Action::SongSearch);
    }
    if code == shortcuts.reload_shortcut {
        return Some(select_music_menu::Action::ReloadSongsCourses);
    }
    if code == shortcuts.test_input_shortcut {
        return Some(select_music_menu::Action::TestInput);
    }
    None
}

pub(in crate::screens::select_music) fn handle_mute_hotkey(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    resume_immediately: bool,
) -> bool {
    let Some(key) = key else {
        return false;
    };
    if key.pressed
        && key.code == KeyCode::KeyM
        && !key.repeat
        && !key_bound_to_player_input(key)
        && preview_hotkey_allowed(state)
    {
        toggle_preview_mute(state, resume_immediately);
        return true;
    }
    false
}

pub fn handle_player_options_mute_hotkey(
    state: &mut State,
    key: &RawKeyboardEvent,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let consumed = handle_mute_hotkey(state, Some(key), true);
    let start_len = effects.len();
    append_pending_runtime(state, ThemeEffect::None, effects);
    consumed || effects.len() != start_len
}

#[inline(always)]
pub(in crate::screens::select_music) fn key_bound_to_player_input(key: &RawKeyboardEvent) -> bool {
    with_keymap(|km| keymap_has_player_input(km, key))
}

#[inline(always)]
pub(in crate::screens::select_music) fn keymap_has_player_input(km: &Keymap, key: &RawKeyboardEvent) -> bool {
    km.raw_key_event_has_action(key, |action| !action.is_system())
}

#[inline(always)]
pub(in crate::screens::select_music) const fn take_song_search_ignored_text(state: &mut State) -> bool {
    if !state.song_search_ignore_next_text {
        return false;
    }
    state.song_search_ignore_next_text = false;
    true
}

/// Keyboard input for the open overlay, which owns every key while visible.
/// Control keys arrive via `key`, typed characters via `text`.
pub(in crate::screens::select_music) fn handle_song_search_raw_key(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
    ctrl_held: bool,
    shift_held: bool,
    alt_held: bool,
    logo_held: bool,
) -> ThemeInputResult {
    if let Some(key) = key {
        // The opening shortcut is spent once a key reaches the open overlay. If
        // that key emitted no text the latch would otherwise survive and eat the
        // first character the user actually types.
        if key.pressed {
            state.song_search_ignore_next_text = false;
        }
        // Word delete, handled before the chord guard below claims the modifier.
        if key.pressed && key.code == KeyCode::Backspace && (ctrl_held || alt_held) {
            let mut changed = false;
            if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
                changed = select_music_menu::song_search_delete_word(open);
            }
            if changed {
                rebuild_song_search_matches(state);
            }
            return ThemeInputResult::consumed(ThemeEffect::None);
        }
        // Leave chords such as Cmd+Tab to the OS: don't read them, don't consume
        // them. Shift is exempt because Shift+Tab is ours.
        if ctrl_held || alt_held || logo_held {
            return ThemeInputResult::ignored();
        }
        if key.pressed {
            match key.code {
                KeyCode::Escape => {
                    cancel_song_search(state);
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                KeyCode::Backspace => {
                    let mut changed = false;
                    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
                        changed = select_music_menu::song_search_backspace(open);
                    }
                    if changed {
                        rebuild_song_search_matches(state);
                    }
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                // Tab completes; Shift+Tab switches scope.
                KeyCode::Tab => {
                    if shift_held {
                        toggle_song_search_scope(state);
                    } else {
                        accept_song_search_ghost(state);
                    }
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                KeyCode::ArrowRight => {
                    accept_song_search_ghost(state);
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                KeyCode::ArrowUp => {
                    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
                        let _ = select_music_menu::song_search_move(open, -1);
                    }
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                KeyCode::ArrowDown => {
                    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
                        let _ = select_music_menu::song_search_move(open, 1);
                    }
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    commit_song_search(state);
                    return ThemeInputResult::consumed(ThemeEffect::None);
                }
                _ => {}
            }
        }
        // Consume every other key so nothing leaks to virtual actions while open.
        return ThemeInputResult::consumed(ThemeEffect::None);
    }

    if let Some(text) = text {
        // Never type Ctrl-modified text, such as the redelivered chord that
        // opened this, nor the text a configurable shortcut emits as it opens.
        // Take the latch either way so a Ctrl chord cannot leave it set for a
        // later keystroke.
        let ignored = take_song_search_ignored_text(state);
        if ctrl_held || ignored {
            return ThemeInputResult::ignored();
        }
        if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
            // Named keys carry text too (Enter is "\r"), and those add nothing.
            // Re-ranking anyway would reset the highlight the user just moved.
            if select_music_menu::song_search_add_text(open, text) {
                rebuild_song_search_matches(state);
            }
        }
        return ThemeInputResult::ignored();
    }

    ThemeInputResult::consumed(ThemeEffect::None)
}

pub fn handle_raw_key_event(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let result = handle_raw_key_event_impl(state, key, text, false, false, false, false);
    finish_raw_key_result(state, result, effects)
}

pub fn handle_raw_key_event_with_modifiers(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
    ctrl_held: bool,
    shift_held: bool,
    alt_held: bool,
    logo_held: bool,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let result =
        handle_raw_key_event_impl(state, key, text, ctrl_held, shift_held, alt_held, logo_held);
    finish_raw_key_result(state, result, effects)
}

pub(in crate::screens::select_music) fn finish_raw_key_result(
    state: &mut State,
    result: ThemeInputResult,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let start_len = effects.len();
    append_pending_runtime(state, result.effect, effects);
    result.consumed || effects.len() != start_len
}

pub(in crate::screens::select_music) fn handle_srpg_shop_raw_key(state: &mut State, key: Option<&RawKeyboardEvent>) -> bool {
    if !srpg_shop_overlay_visible(state) {
        state.srpg_tab_held = false;
        return false;
    }
    let Some(key) = key else {
        return false;
    };
    match key.code {
        KeyCode::Tab => {
            state.srpg_tab_held = key.pressed;
            true
        }
        KeyCode::PageUp | KeyCode::PageDown => {
            if key.pressed && !key.repeat {
                let direction = if key.code == KeyCode::PageUp { -1 } else { 1 };
                srpg_shop_page(state, direction);
            }
            true
        }
        _ => false,
    }
}

pub(in crate::screens::select_music) fn handle_raw_key_event_impl(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
    ctrl_held: bool,
    shift_held: bool,
    alt_held: bool,
    logo_held: bool,
) -> ThemeInputResult {
    if state.chance_lock_velocity.is_some() {
        return ThemeInputResult::ignored();
    }
    if handle_srpg_shop_raw_key(state, key) {
        return ThemeInputResult::consumed(ThemeEffect::None);
    }
    if state.reload_ui.is_some() {
        return ThemeInputResult::ignored();
    }
    if state.song_delete_prompt.is_some() {
        return ThemeInputResult::ignored();
    }

    if !matches!(
        state.pack_sync_overlay,
        crate::screens::pack_sync::OverlayState::Hidden
    ) {
        if key.is_some_and(|key| key.pressed && key.code == KeyCode::Escape) {
            pack_sync::hide_overlay(state);
            state.song_search_ignore_next_back_select = true;
        }
        return ThemeInputResult::ignored();
    }

    if !matches!(state.sync_overlay, SyncOverlayState::Hidden) {
        if key.is_some_and(|key| key.pressed && key.code == KeyCode::Escape) {
            // Escape always closes the sync overlay outright, even from
            // Confirm mode. The two-press Confirm→Edit→close behavior is
            // still available via the gamepad BACK / virtual-action path.
            hide_sync_overlay(state);
            state.song_search_ignore_next_back_select = true;
        }
        return ThemeInputResult::ignored();
    }

    if !matches!(
        state.replay_overlay,
        select_music_menu::ReplayOverlayState::Hidden
    ) {
        if key.is_some_and(|key| key.pressed && key.code == KeyCode::Escape) {
            state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
            state.song_search_ignore_next_back_select = true;
            return ThemeInputResult::ignored();
        }
        return ThemeInputResult::ignored();
    }
    if state.pad_config_overlay_visible {
        // While the save name box is open, raw keys type the name (and keyboard
        // Enter/Esc confirm/cancel). Otherwise editing is virtual-action driven.
        if pad_config::is_saving(&state.pad_config_overlay) {
            match key {
                // Key-code path: Esc cancels, Enter confirms, Backspace deletes.
                Some(k) if k.pressed => match k.code {
                    KeyCode::Escape => {
                        let _ = pad_config::take_save(&mut state.pad_config_overlay);
                    }
                    KeyCode::Enter | KeyCode::NumpadEnter => {
                        if pad_config::save_name_nonempty(&state.pad_config_overlay) {
                            perform_pad_profile_save(state);
                        }
                    }
                    KeyCode::Backspace => {
                        pad_config::save_key_input(&mut state.pad_config_overlay, true, None);
                    }
                    // Up/Down toggle the "set as default" flag (the virtual-action
                    // path can't see them — we consume every key while typing).
                    KeyCode::ArrowUp | KeyCode::ArrowDown if !k.repeat => {
                        pad_config::toggle_save_default(&mut state.pad_config_overlay);
                    }
                    _ => {}
                },
                Some(_) => {}
                // Text path (key == None): typed characters for the name.
                None => {
                    pad_config::save_key_input(&mut state.pad_config_overlay, false, text);
                }
            }
            // Consume so this key isn't ALSO mapped to a virtual action and
            // re-processed (which would leak Enter/Back through to the pad UI).
            return ThemeInputResult::consumed(ThemeEffect::None);
        }
        // `0` tares the focused threshold(s) to the live reading, like Up+Down.
        if let Some(k) = key
            && pad_config::handle_raw_key_event_with_modifiers(&mut state.pad_config_overlay, k, shift_held)
        {
            return ThemeInputResult::consumed(ThemeEffect::None);
        }
        // Profiles management list: navigation / apply / set-default come through
        // virtual actions (handled in apply_edit); rename and delete are
        // keyboard-only (no spare gamepad buttons) and handled here.
        if pad_config::is_profiles_mode(&state.pad_config_overlay) {
            if let Some(k) = key
                && k.pressed
                && !k.repeat
            {
                match k.code {
                    KeyCode::KeyR => {
                        pad_config::begin_rename(&mut state.pad_config_overlay);
                        return ThemeInputResult::consumed(ThemeEffect::None);
                    }
                    KeyCode::Delete => {
                        if pad_config::delete_key(&mut state.pad_config_overlay) {
                            perform_pad_profile_delete(state);
                        }
                        return ThemeInputResult::consumed(ThemeEffect::None);
                    }
                    KeyCode::KeyO => {
                        perform_pad_profile_overwrite(state);
                        return ThemeInputResult::consumed(ThemeEffect::None);
                    }
                    _ => {}
                }
            }
            return ThemeInputResult::ignored();
        }
        return ThemeInputResult::ignored();
    }
    if state.test_input_overlay_visible {
        if let Some(key) = key {
            test_input::apply_raw_key_event(&mut state.test_input_overlay, key);
        }
        return ThemeInputResult::ignored();
    }
    if state.profile_switch_overlay.is_some() {
        return ThemeInputResult::ignored();
    }
    if !matches!(state.lobby_overlay, lobby_overlay::OverlayState::Hidden) {
        let effect = handle_lobby_overlay_raw_key(state, key, text);
        return if matches!(effect, ThemeEffect::None) {
            ThemeInputResult::ignored()
        } else {
            ThemeInputResult::consumed(effect)
        };
    }

    if handle_downloads_overlay_raw_key(state, key) {
        return ThemeInputResult::consumed(ThemeEffect::None);
    }

    if handle_mute_hotkey(state, key, false) {
        return ThemeInputResult::consumed(ThemeEffect::None);
    }

    if state
        .lobby_session
        .wait_reason(local_lobby_players(state.session))
        .is_some()
    {
        return ThemeInputResult::ignored();
    }

    // While the live search overlay is open it owns keyboard input.
    if state.song_search.is_open() {
        return handle_song_search_raw_key(
            state, key, text, ctrl_held, shift_held, alt_held, logo_held,
        );
    }

    // Swallow the text emitted by the shortcut key that just opened the overlay.
    if key.is_none() && text.is_some() && take_song_search_ignored_text(state) {
        return ThemeInputResult::ignored();
    }

    // Matches the Player Options setting search. Gated on `keyboard_features`
    // so keyboard-less cabinets never reach it.
    if state.policy.keyboard_features
        && ctrl_held
        && key.is_some_and(|k| k.pressed && !k.repeat && k.code == KeyCode::KeyF)
    {
        open_song_search(state);
        return ThemeInputResult::consumed(ThemeEffect::None);
    }

    if !key.is_some_and(|key| key.pressed) {
        return ThemeInputResult::ignored();
    }
    if let Some(key) = key
        && ctrl_held
        && key.code == KeyCode::Backspace
        && !key.repeat
        && begin_song_delete_prompt(state)
    {
        return ThemeInputResult::consumed(ThemeEffect::None);
    }
    if let Some(action) = configurable_shortcut_action(state, key) {
        let ignore_open_text = matches!(action, select_music_menu::Action::SongSearch);
        // Consume the key even when the dispatched action schedules no work,
        // so a successful raw shortcut stays single-action.
        let side = state.session.player_side;
        let effect = dispatch_menu_action(state, action, side);
        if ignore_open_text && state.song_search.is_open() {
            state.song_search_ignore_next_text = true;
        }
        return ThemeInputResult::consumed(effect);
    }
    if let Some(key) = key
        && ctrl_held
        && shift_held
        && key.code == KeyCode::KeyR
        && key.pressed
        && !key.repeat
        && state.policy.keyboard_features
        && !key_bound_to_player_input(key)
        && let Some(effect) = reload_selected_song(state)
    {
        return ThemeInputResult::consumed(effect);
    }
    if let Some(key) = key
        && key.code == KeyCode::F7
        && !key_bound_to_player_input(key)
    {
        let target_chart_type = state.session.play_style.chart_type();
        if let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index)
            && let Some(chart) =
                song.chart_for_steps_index(target_chart_type, state.selected_steps_index)
        {
            return ThemeInputResult::consumed(ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Online(
                    crate::SimplyLoveOnlineRequest::FetchGrade(chart.short_hash.clone()),
                ),
            ));
        }
    }
    ThemeInputResult::ignored()
}

pub fn handle_raw_pad_event(state: &mut State, pad_event: &PadEvent) {
    if !state.test_input_overlay_visible {
        return;
    }
    test_input::apply_raw_pad_event(&mut state.test_input_overlay, pad_event);
}

pub fn handle_input(
    state: &mut State,
    ev: &InputEvent,
    fine: bool,
    effects: &mut Vec<ThemeEffect>,
) {
    let game_action = ev.action;
    let mut menu_ev = *ev;
    if !state.pad_config_overlay_visible && !state.test_input_overlay_visible {
        let game = if state.session.play_style.is_pump() {
            GameFlag::Pump
        } else {
            GameFlag::Dance
        };
        menu_ev.action =
            screen_input::menu_action(ev.action, game, state.policy.dedicated_menu_only);
    }
    let effect = handle_input_impl(state, &menu_ev, fine, game_action, effects);
    append_pending_runtime(state, effect, effects);
}

pub(in crate::screens::select_music) fn handle_input_impl(
    state: &mut State,
    ev: &InputEvent,
    fine: bool,
    game_action: VirtualAction,
    effects: &mut Vec<ThemeEffect>,
) -> ThemeEffect {
    update_select_hold_state(state, ev);

    // The Configure Pads overlay is a focused modal: handle its input first, so
    // the pre-overlay logic (e.g. the ignore-next-back/select swallow used when
    // closing menus) can't eat the overlay's first Select/Back press.
    if state.pad_config_overlay_visible {
        return handle_pad_config_overlay_input(state, ev, fine);
    }

    if state.reload_ui.is_some() {
        return ThemeEffect::None;
    }

    if state.song_delete_prompt.is_some() {
        return handle_song_delete_prompt_input(state, ev);
    }

    if state.song_launch_prompt != SongLaunchPrompt::Hidden {
        if ev.pressed
            && matches!(ev.action, VirtualAction::p1_start | VirtualAction::p2_start)
            && state.song_launch_prompt == SongLaunchPrompt::OfferOptions
        {
            queue_sfx(state, "assets/sounds/start.ogg");
            return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongLaunch(
                SongLaunchRequest::PlayerOptions,
            ));
        }
        return ThemeEffect::None;
    }

    if matches!(
        state.song_search,
        select_music_menu::SongSearchState::Hidden
    ) && state.song_search_ignore_next_back_select
    {
        if matches!(
            ev.action,
            VirtualAction::p1_back
                | VirtualAction::p2_back
                | VirtualAction::p1_select
                | VirtualAction::p2_select
        ) {
            state.song_search_ignore_next_back_select = false;
            if ev.pressed {
                return ThemeEffect::None;
            }
        } else if ev.pressed {
            state.song_search_ignore_next_back_select = false;
        }
    }

    if !matches!(
        state.song_search,
        select_music_menu::SongSearchState::Hidden
    ) {
        return handle_song_search_input(state, ev);
    }

    if !matches!(state.lobby_overlay, lobby_overlay::OverlayState::Hidden) {
        return handle_lobby_overlay_input(state, ev);
    }

    if !matches!(
        state.pack_sync_overlay,
        crate::screens::pack_sync::OverlayState::Hidden
    ) {
        append_pending_runtime(state, ThemeEffect::None, effects);
        pack_sync::handle_input(state, ev, effects);
        return ThemeEffect::None;
    }

    if !matches!(state.sync_overlay, SyncOverlayState::Hidden) {
        return handle_sync_overlay_input(state, ev);
    }

    if !matches!(
        state.replay_overlay,
        select_music_menu::ReplayOverlayState::Hidden
    ) {
        return handle_replay_overlay_input(state, ev);
    }
    if state.test_input_overlay_visible {
        return handle_test_input_overlay_input(state, ev);
    }
    if state.profile_switch_overlay.is_some() {
        return handle_profile_switch_overlay_input(state, ev, effects);
    }

    let local_players = local_lobby_players(state.session);
    if state.lobby_session.handle_input(local_players, ev) {
        return ThemeEffect::None;
    }

    if state.exit_prompt != ExitPromptState::None {
        return handle_exit_prompt_input(state, ev);
    }

    if !matches!(
        state.leaderboard,
        select_music_menu::LeaderboardOverlayState::Hidden
    ) {
        return handle_leaderboard_input(state, ev);
    }

    if !matches!(
        state.downloads_overlay,
        select_music_menu::DownloadsOverlayState::Hidden
    ) {
        return handle_downloads_overlay_input(state, ev);
    }

    if !matches!(
        state.srpg_shop_overlay,
        select_music_menu::SrpgShopOverlayState::Hidden
    ) {
        return handle_srpg_shop_overlay_input(state, ev);
    }

    if state.select_music_menu.is_visible() {
        return handle_select_music_menu_input(state, ev);
    }

    if ev.pressed
        && let Some(side) = state.favorite_code.check(game_action, ev.timestamp)
    {
        toggle_favorite_for_selected_entry(state, side);
    }

    reset_exit_code_on_non_lr_press(state, ev);
    let only_dedicated_menu_buttons = state.policy.dedicated_menu_only;

    let play_style = state.session.play_style;
    if play_style.is_versus() {
        return match ev.action {
            action if direct_lr_blocked_by_dedicated_menu(action, only_dedicated_menu_buttons) => {
                ThemeEffect::None
            }
            VirtualAction::p1_left | VirtualAction::p1_menu_left => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P1, PadDir::Left, ev)
            }
            VirtualAction::p1_right | VirtualAction::p1_menu_right => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P1, PadDir::Right, ev)
            }
            VirtualAction::p1_up | VirtualAction::p1_menu_up => handle_pad_dir_impl(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Up,
                ev.pressed,
                ev.timestamp,
                None,
            ),
            VirtualAction::p1_down | VirtualAction::p1_menu_down => handle_pad_dir_impl(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Down,
                ev.pressed,
                ev.timestamp,
                None,
            ),
            VirtualAction::p1_start if ev.pressed => {
                if try_open_select_music_menu_with_select_start(
                    state,
                    state.p1_select_held,
                    ev.pressed,
                ) {
                    ThemeEffect::None
                } else {
                    handle_confirm_impl(state)
                }
            }
            VirtualAction::p1_back if ev.pressed => {
                begin_exit_prompt(state);
                ThemeEffect::None
            }
            VirtualAction::p1_select if ev.pressed => {
                register_pattern_info_select(
                    &mut state.pattern_info,
                    profile_data::PlayerSide::P1,
                    ev.timestamp,
                );
                ThemeEffect::None
            }

            VirtualAction::p2_left | VirtualAction::p2_menu_left => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P2, PadDir::Left, ev)
            }
            VirtualAction::p2_right | VirtualAction::p2_menu_right => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P2, PadDir::Right, ev)
            }
            VirtualAction::p2_up | VirtualAction::p2_menu_up => {
                handle_pad_dir_p2(state, PadDir::Up, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_down | VirtualAction::p2_menu_down => {
                handle_pad_dir_p2(state, PadDir::Down, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_start if ev.pressed => {
                if try_open_select_music_menu_with_select_start(
                    state,
                    state.p2_select_held,
                    ev.pressed,
                ) {
                    ThemeEffect::None
                } else {
                    handle_confirm_impl(state)
                }
            }
            VirtualAction::p2_back if ev.pressed => {
                begin_exit_prompt(state);
                ThemeEffect::None
            }
            VirtualAction::p2_select if ev.pressed => {
                register_pattern_info_select(
                    &mut state.pattern_info,
                    profile_data::PlayerSide::P2,
                    ev.timestamp,
                );
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        };
    }

    match state.session.player_side {
        profile_data::PlayerSide::P2 => match ev.action {
            action if direct_lr_blocked_by_dedicated_menu(action, only_dedicated_menu_buttons) => {
                ThemeEffect::None
            }
            VirtualAction::p2_left | VirtualAction::p2_menu_left => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P2, PadDir::Left, ev)
            }
            VirtualAction::p2_right | VirtualAction::p2_menu_right => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P2, PadDir::Right, ev)
            }
            VirtualAction::p2_up | VirtualAction::p2_menu_up => {
                handle_pad_dir_p2(state, PadDir::Up, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_down | VirtualAction::p2_menu_down => {
                handle_pad_dir_p2(state, PadDir::Down, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_start if ev.pressed => {
                if try_open_select_music_menu_with_select_start(
                    state,
                    state.p2_select_held,
                    ev.pressed,
                ) {
                    ThemeEffect::None
                } else {
                    handle_confirm_impl(state)
                }
            }
            VirtualAction::p2_back if ev.pressed => {
                begin_exit_prompt(state);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        },
        profile_data::PlayerSide::P1 => match ev.action {
            action if direct_lr_blocked_by_dedicated_menu(action, only_dedicated_menu_buttons) => {
                ThemeEffect::None
            }
            VirtualAction::p1_left | VirtualAction::p1_menu_left => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P1, PadDir::Left, ev)
            }
            VirtualAction::p1_right | VirtualAction::p1_menu_right => {
                handle_pad_dir_event(state, profile_data::PlayerSide::P1, PadDir::Right, ev)
            }
            VirtualAction::p1_up | VirtualAction::p1_menu_up => handle_pad_dir_impl(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Up,
                ev.pressed,
                ev.timestamp,
                None,
            ),
            VirtualAction::p1_down | VirtualAction::p1_menu_down => handle_pad_dir_impl(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Down,
                ev.pressed,
                ev.timestamp,
                None,
            ),
            VirtualAction::p1_start if ev.pressed => {
                if try_open_select_music_menu_with_select_start(
                    state,
                    state.p1_select_held,
                    ev.pressed,
                ) {
                    ThemeEffect::None
                } else {
                    handle_confirm_impl(state)
                }
            }
            VirtualAction::p1_back if ev.pressed => {
                begin_exit_prompt(state);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        },
    }
}

