use super::super::*;

pub(in crate::screens::select_music) fn handle_lobby_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    let outcome = lobby_overlay::handle_input(
        &mut state.lobby_overlay,
        ev,
        &state.lobby_session.runtime_view().snapshot,
    );
    apply_lobby_input_outcome(state, outcome)
}

pub(in crate::screens::select_music) fn handle_lobby_overlay_raw_key(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
) -> ThemeEffect {
    let outcome = lobby_overlay::handle_raw_key(&mut state.lobby_overlay, key, text);
    apply_lobby_input_outcome(state, outcome)
}

pub(in crate::screens::select_music) fn apply_lobby_input_outcome(
    state: &mut State,
    outcome: lobby_overlay::InputOutcome,
) -> ThemeEffect {
    queue_lobby_sounds(state);
    match outcome {
        lobby_overlay::InputOutcome::None => {}
        lobby_overlay::InputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        lobby_overlay::InputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        lobby_overlay::InputOutcome::ConnectRequested
        | lobby_overlay::InputOutcome::SearchRequested => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Search),
            );
        }
        lobby_overlay::InputOutcome::CreateRequested(password) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Create {
                    password,
                }),
            );
        }
        lobby_overlay::InputOutcome::JoinRequested { code, password } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Join {
                    code,
                    password,
                }),
            );
        }
        lobby_overlay::InputOutcome::LeaveRequested => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Leave),
            );
        }
    }
    ThemeEffect::None
}


pub(in crate::screens::select_music) fn debug_screen_name(screen_name: &str) -> String {
    let screen_name = screen_name.trim();
    if screen_name.is_empty() || screen_name.eq_ignore_ascii_case("NoScreen") {
        return "NoScreen".to_string();
    }
    screen_name
        .strip_prefix("Screen")
        .unwrap_or(screen_name)
        .to_string()
}

pub(in crate::screens::select_music) const fn local_lobby_players(session: SelectMusicSessionView) -> LocalLobbyPlayers {
    LocalLobbyPlayers {
        joined: session.joined,
        player_side: session.player_side,
    }
}

pub(in crate::screens::select_music) fn set_lobby_notice(state: &mut State, text: impl Into<String>) {
    state.lobby_notice_text = Some(text.into());
    state.lobby_notice_time_left = 2.5;
}


pub(in crate::screens::select_music) fn sync_chart_label(chart: &ChartData) -> String {
    lobby_selection::chart_label(chart)
}

pub(crate) fn selected_chart_ix_for_sync(
    song: &SongData,
    chart_type: &str,
    steps_index: usize,
) -> Option<usize> {
    let standard = song.standard_chart_indices(chart_type);
    let edits = song.edit_chart_indices_sorted(chart_type);
    chart_ix_for_steps_index(&standard, steps_index, edits.as_slice())
}

pub(in crate::screens::select_music) fn local_lobby_song_selection(state: &State) -> LocalSongSelection {
    LocalSongSelection {
        play_style: state.session.play_style,
        player_side: state.session.player_side,
        music_rate: state.session.music_rate,
        selected_steps: [state.selected_steps_index, state.p2_selected_steps_index],
        preferred_steps: [
            state.preferred_difficulty_index,
            state.p2_preferred_difficulty_index,
        ],
    }
}

pub(in crate::screens::select_music) fn build_local_lobby_song_info(state: &State) -> Option<lobby_data::LobbySongInfo> {
    let song = focused_song(state)?;
    lobby_selection::local_song_info(song.as_ref(), local_lobby_song_selection(state))
}

pub(in crate::screens::select_music) fn apply_remote_lobby_song_selection(
    state: &mut State,
    song_info: &lobby_data::LobbySongInfo,
) -> bool {
    let Some(target_song) = lobby_selection::resolve_remote_song(
        song_info.song_path.as_str(),
        state.group_entries.iter().filter_map(|entry| match entry {
            MusicWheelEntry::Song(song) => Some(song),
            _ => None,
        }),
        &state.song_packs,
    ) else {
        return false;
    };

    let old_song_path = selected_song_arc(state)
        .and_then(|song| lobby_song_path(song.as_ref(), &state.song_scan_roots));
    let old_rate = state.session.music_rate;
    focus_song_from_search(state, &target_song);

    let options = lobby_selection::remote_song_options(
        target_song.as_ref(),
        song_info,
        local_lobby_song_selection(state),
        old_rate,
    );
    if let Some(chart) = options.chart {
        let (selected_steps, preferred_difficulty) = if chart.player_index == 1 {
            (
                &mut state.p2_selected_steps_index,
                &mut state.p2_preferred_difficulty_index,
            )
        } else {
            (
                &mut state.selected_steps_index,
                &mut state.preferred_difficulty_index,
            )
        };
        *selected_steps = chart.steps_index;
        if let Some(index) = chart.preferred_difficulty_index {
            *preferred_difficulty = index;
        }
    }
    if let Some(rate) = options.music_rate {
        set_music_rate(state, rate);
    }

    state.prev_selected_index = state.selected_index;
    state.time_since_selection_change = 0.0;
    state.wheel_offset_from_selection = 0.0;
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;
    state.step_artist_cycle_base = state.session_elapsed;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;

    if options.should_clear_preview(old_song_path.as_deref(), target_song.as_ref()) {
        clear_preview(state);
    }

    true
}

pub(in crate::screens::select_music) fn publish_lobby_confirmed_song_selection(state: &mut State) {
    let snapshot = &state.lobby_session.runtime_view().snapshot;
    let Some(song_info) = lobby_selection::confirmed_song_to_publish(
        snapshot,
        local_lobby_players(state.session),
        || build_local_lobby_song_info(state),
    ) else {
        return;
    };

    queue_online(
        state,
        crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::SelectSong(song_info)),
    );
}

pub(in crate::screens::select_music) fn sync_lobby_select_music(state: &mut State) {
    let snapshot = std::sync::Arc::clone(&state.lobby_session.runtime_view().snapshot);
    sync_lobby_select_music_with(state, &snapshot);
}

pub(in crate::screens::select_music) fn sync_lobby_select_music_with(state: &mut State, snapshot: &lobby_data::Snapshot) {
    let step = state
        .lobby_session
        .prepare_selection_sync(snapshot, state.wheel_content_generation);
    if let Some(presence) = step.presence {
        queue_online(
            state,
            crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::UpdateMachineState {
                screen_name: presence.screen_name,
                ready: presence.ready,
            }),
        );
    }

    let Some(song_info) = step.remote_to_apply else {
        return;
    };
    let outcome = if apply_remote_lobby_song_selection(state, song_info) {
        RemoteSelectionOutcome::Resolved
    } else {
        let matched_path = lobby_selection::resolve_remote_song(
            song_info.song_path.as_str(),
            state.group_entries.iter().filter_map(|entry| match entry {
                MusicWheelEntry::Song(song) => Some(song),
                _ => None,
            }),
            &state.song_packs,
        )
        .and_then(|song| lobby_song_path(song.as_ref(), &state.song_scan_roots));
        let players = snapshot
            .joined_lobby
            .as_ref()
            .map_or(&[][..], |joined| joined.players.as_slice());
        let player_screens = players
            .iter()
            .map(|player| {
                format!(
                    "{}={}",
                    player.label,
                    debug_screen_name(player.screen_name.as_str())
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        warn!(
            "Lobby remote song could not be resolved locally: remote_path='{}' matched_path={:?} local_selected={:?} screens=[{}]",
            song_info.song_path,
            matched_path,
            build_local_lobby_song_info(state).map(|song| song.song_path),
            player_screens,
        );
        RemoteSelectionOutcome::Unresolved
    };
    state.lobby_session.record_selection_attempt(
        song_info,
        state.wheel_content_generation,
        outcome,
    );
}

pub(in crate::screens::select_music) fn select_music_lobby_lock_text(state: &State) -> Option<String> {
    match state
        .lobby_session
        .wait_reason(local_lobby_players(state.session))?
    {
        LobbyWaitReason::Reconnecting => state
            .lobby_session
            .runtime_view()
            .reconnect_status_text
            .clone(),
        LobbyWaitReason::WaitingForGameplay => {
            Some(tr("Lobby", "WaitingForPlayersGameplay").to_string())
        }
        LobbyWaitReason::WaitingForEvaluation => {
            Some(tr("Lobby", "WaitingForPlayersEvaluation").to_string())
        }
        LobbyWaitReason::WaitingForSync => Some(tr("Lobby", "WaitingForSync").to_string()),
    }
}

pub(in crate::screens::select_music) fn select_music_lobby_status_text(state: &State) -> Option<String> {
    if let Some(text) = state.lobby_notice_text.clone() {
        return Some(text);
    }
    let mut text = select_music_lobby_lock_text(state)?;
    text.push('\n');
    if let Some(elapsed) = state.lobby_session.disconnect_hold_elapsed() {
        let remaining =
            (state.lobby_session.runtime_view().disconnect_hold_seconds - elapsed).ceil() as i32;
        let remaining = remaining.max(0);
        i18n::tr_fmt_into(
            &mut text,
            "Lobby",
            "DisconnectHoldingFormat",
            &[
                ("remaining", &remaining.to_string()),
                ("s", if remaining == 1 { "" } else { "s" }),
            ],
        );
    } else {
        text.push_str(&tr("Lobby", "DisconnectBasicPrompt"));
    }
    Some(text)
}


pub(in crate::screens::select_music) fn switch_single_player_style(state: &mut State, new_style: profile_data::PlayStyle) {
    hide_select_music_menu(state);

    let new_style = match (state.session.play_style.is_pump(), new_style.is_double()) {
        (true, true) => profile_data::PlayStyle::PumpDouble,
        (true, false) => profile_data::PlayStyle::PumpSingle,
        (false, true) => profile_data::PlayStyle::Double,
        (false, false) => profile_data::PlayStyle::Single,
    };

    let p1_joined = state.session.side_joined(profile_data::PlayerSide::P1);
    let p2_joined = state.session.side_joined(profile_data::PlayerSide::P2);
    let side = match (p1_joined, p2_joined) {
        (true, false) => profile_data::PlayerSide::P1,
        (false, true) => profile_data::PlayerSide::P2,
        _ => state.session.player_side,
    };
    let joined = match side {
        profile_data::PlayerSide::P1 => [true, false],
        profile_data::PlayerSide::P2 => [false, true],
    };
    set_session(state, new_style, side, joined);
    finish_style_switch(state);
}

/// Simply Love's SortMenu ChangeStyle between the styles both joined players
/// share; `new_style` names the dance style and follows the current game.
pub(in crate::screens::select_music) fn switch_two_player_style(state: &mut State, new_style: profile_data::PlayStyle) {
    hide_select_music_menu(state);
    let new_style = match (state.session.play_style.is_pump(), new_style) {
        (false, style) => style,
        (true, profile_data::PlayStyle::Routine) => profile_data::PlayStyle::PumpRoutine,
        (true, profile_data::PlayStyle::Couple) => profile_data::PlayStyle::PumpCouple,
        (true, _) => profile_data::PlayStyle::PumpVersus,
    };
    let side = state.session.player_side;
    set_session(state, new_style, side, [true, true]);
    finish_style_switch(state);
}

pub(in crate::screens::select_music) fn finish_style_switch(state: &mut State) {
    refresh_after_style_switch(state);
    // The style switch remaps which profile each pad uses, so re-resolve both
    // pads (the controller recomputes each pad's active marker). The refresh
    // rebuilt `state`, but the markers are mirrored from the app controller each
    // frame, so they aren't lost.
    state
        .pad_config_intents
        .push(PadConfigIntent::Invalidate { pad: 0 });
    state
        .pad_config_intents
        .push(PadConfigIntent::Invalidate { pad: 1 });
    state.selection_animation_timer = 0.0;
    state.scorebox_cycle_clocks = Default::default();
    state.scorebox_fetch_phase = Default::default();
    deadlib_present::runtime::clear_all();
}

