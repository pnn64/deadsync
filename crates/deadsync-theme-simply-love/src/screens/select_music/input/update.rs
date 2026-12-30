use super::super::*;

pub(in crate::screens::select_music) fn process_smx_pad_profile_events(state: &mut State) {
    for event in std::mem::take(&mut state.smx_pad_profile_events) {
        match event {
            SmxPadProfileEvent::Applied { pad, preset, name } => {
                state.pad_config_intents.push(PadConfigIntent::Override {
                    pad,
                    applied: AppliedPadConfig { preset, name },
                });
            }
            SmxPadProfileEvent::Captured {
                pad,
                name,
                overwrite,
            } => {
                if overwrite {
                    state
                        .pad_config_intents
                        .push(PadConfigIntent::Invalidate { pad });
                } else {
                    state
                        .pad_config_intents
                        .push(PadConfigIntent::RefreshList { pad });
                    state.pad_config_intents.push(PadConfigIntent::Override {
                        pad,
                        applied: AppliedPadConfig {
                            preset: false,
                            name,
                        },
                    });
                    refresh_sibling_pad_list(state, pad, false);
                }
            }
        }
        queue_sfx(state, "assets/sounds/start.ogg");
    }
}

pub(in crate::screens::select_music) fn take_ready_song_reload_dirs(state: &mut State) -> Vec<PathBuf> {
    if srpg_shop_overlay_visible(state) {
        Vec::new()
    } else {
        std::mem::take(&mut state.ready_song_reload_dirs)
    }
}

pub fn update(state: &mut State, dt: f32, smx: &SmxAssignmentView, effects: &mut Vec<ThemeEffect>) {
    if state.pad_config_overlay_visible {
        // Hold-to-repeat for the pad editor's Up/Down/Left/Right.
        pad_config::update(&mut state.pad_config_overlay, dt);
    }
    let effect = update_impl(state, dt, smx);
    append_pending_runtime(state, effect, effects);
}

pub(in crate::screens::select_music) fn update_impl(state: &mut State, dt: f32, smx: &SmxAssignmentView) -> ThemeEffect {
    // The derived clone reallocates every string, so copy only on change.
    if state.smx_pads != smx.pads {
        state.smx_pads.clone_from(&smx.pads);
    }
    process_smx_pad_profile_events(state);
    let local_players = local_lobby_players(state.session);
    let lobby_locked = state.lobby_session.wait_reason(local_players).is_some();
    if state.lobby_notice_time_left > 0.0 {
        state.lobby_notice_time_left = (state.lobby_notice_time_left - dt.max(0.0)).max(0.0);
        if state.lobby_notice_time_left <= 0.0 {
            state.lobby_notice_text = None;
        }
    }
    if lobby_locked {
        clear_menu_chord(state);
        clear_p1_ud_chord(state);
        clear_p2_ud_chord(state);
        clear_overlay_nav_hold(state);
        clear_nav_hold(state);
        state.last_steps_nav_dir_p1 = None;
        state.last_steps_nav_time_p1 = None;
        state.last_steps_nav_dir_p2 = None;
        state.last_steps_nav_time_p2 = None;
    }
    let lobby_update = state.lobby_session.update(local_players);
    if lobby_update.disconnect_requested {
        queue_online(
            state,
            crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Disconnect),
        );
        set_lobby_notice(state, "Disconnected from lobby.");
    }

    if state.reload_ui.is_some() {
        let completed_song_packs = state
            .reload_ui
            .as_mut()
            .and_then(|reload| reload.done.then(|| reload.song_packs.take()))
            .flatten();
        if let Some(song_packs) = completed_song_packs {
            state.reload_ui = None;
            refresh_after_reload(state, song_packs);
        }
        return ThemeEffect::None;
    }

    if select_music_menu::update_song_search(&mut state.song_search, dt) {
        update_overlay_nav_hold(state);
        return ThemeEffect::None;
    }
    lobby_overlay::update_overlay(
        &mut state.lobby_overlay,
        dt,
        &state.lobby_session.runtime_view().snapshot,
    );
    queue_lobby_sounds(state);
    if pack_sync::poll(state) {
        if crate::screens::pack_sync::update(&mut state.pack_sync_overlay, dt) {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        return ThemeEffect::None;
    }
    if let SyncOverlayState::NullOrDie(overlay) = &mut state.sync_overlay {
        let outcome = tick_sync_song_hold(overlay);
        if outcome.play_hold_sfx {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        return ThemeEffect::None;
    }
    if matches!(state.sync_overlay, SyncOverlayState::Manual(_)) {
        return ThemeEffect::None;
    }
    if select_music_menu::update_replay_overlay(&mut state.replay_overlay, dt) {
        return ThemeEffect::None;
    }
    if let Some(overlay) = state.profile_switch_overlay.as_mut() {
        profile_boxes::update(overlay, dt);
        return ThemeEffect::None;
    }
    let reload_dirs = take_ready_song_reload_dirs(state);
    if !reload_dirs.is_empty() {
        return start_reload_song_dirs(state, reload_dirs);
    }

    if state.song_launch_prompt != SongLaunchPrompt::Hidden {
        return ThemeEffect::None;
    }

    if let ExitPromptState::Active {
        elapsed,
        switch_from,
        switch_elapsed,
        ..
    } = &mut state.exit_prompt
    {
        let dt = dt.max(0.0);
        *elapsed += dt;
        if switch_from.is_some() {
            *switch_elapsed += dt;
            if *switch_elapsed >= SL_EXIT_PROMPT_CHOICE_TWEEN_SECONDS {
                *switch_from = None;
                *switch_elapsed = 0.0;
            }
        }
    }

    select_music_menu::update_leaderboard_overlay(&mut state.leaderboard, dt);
    let download_count = state.downloads.len();
    select_music_menu::update_downloads_overlay(&mut state.downloads_overlay, download_count);
    select_music_menu::update_srpg_shop_overlay(
        &mut state.srpg_shop_overlay,
        &state.srpg_shop_snapshot,
    );

    state.time_since_selection_change += dt;
    if dt > 0.0 {
        state.selection_animation_timer += dt;
        if state.cdtitle_spin_elapsed < CDTITLE_SPIN_SECONDS {
            state.cdtitle_spin_elapsed =
                (state.cdtitle_spin_elapsed + dt).min(CDTITLE_SPIN_SECONDS);
        }
        state.cdtitle_anim_elapsed += dt;
        if let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu
            && menu_state.focus_anim_elapsed < select_music_menu::FOCUS_TWEEN_SECONDS
        {
            menu_state.focus_anim_elapsed =
                (menu_state.focus_anim_elapsed + dt).min(select_music_menu::FOCUS_TWEEN_SECONDS);
        }
    }
    if state.select_music_menu.is_visible() || srpg_shop_overlay_visible(state) {
        update_overlay_nav_hold(state);
    }

    let wheel_moving = state.chance_lock_velocity.is_none() && advance_nav_hold(state, dt);
    if let Some(velocity) = &mut state.chance_lock_velocity
        && dt > 0.0
    {
        let dt = dt.clamp(0.0, 0.1);
        let offset = state.wheel_offset_from_selection.clamp(-0.3, 0.3);
        *velocity = (*velocity - 7.0 * offset) * (1.0 - 4.0 * dt);
        let offset = velocity.mul_add(dt, offset).clamp(-0.3, 0.3);
        if offset.abs() < 0.01 && velocity.abs() < 0.01 {
            *velocity = 0.0;
            state.wheel_offset_from_selection = 0.0;
        } else {
            state.wheel_offset_from_selection = offset;
        }
    } else if wheel_moving {
        match state.nav_key_held_direction {
            Some(dir) => music_wheel_update_hold_scroll(state, dt, dir),
            None => music_wheel_settle_offset(state, dt),
        }
    } else {
        music_wheel_settle_offset(state, dt);
    }

    let selection_changed = state.selected_index != state.prev_selected_index;
    let wheel_change_handled = std::mem::take(&mut state.wheel_change_sound_handled);
    if wheel_change_sound_due(
        &mut state.fast_wheel_sound_elapsed,
        wheel_moving && !state.entries.is_empty(),
        state.policy.interaction.wheel_switch_speed,
        dt,
    ) || selection_changed && !wheel_change_handled {
        queue_audio(state, AudioRequest::PlayUiCue(deadsync_theme::UiCue::Wheel));
    }
    if selection_changed {
        state.prev_selected_index = state.selected_index;
        state.time_since_selection_change = 0.0;
        state.step_artist_cycle_base = state.session_elapsed;
        state.cdtitle_spin_elapsed = 0.0;
        state.cdtitle_anim_elapsed = 0.0;

        if focused_song(state).is_none() {
            state.displayed_chart_p1 = None;
            state.displayed_chart_p2 = None;
        }

        if let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index).cloned()
        {
            select_wheel_steps(state, song.as_ref());
        }
    }

    if matches!(
        state.entries.get(state.selected_index),
        Some(MusicWheelEntry::Random(WheelRandomAction::Portal))
    ) && allow_gs_fetch_for_selection(state)
    {
        prepare_portal_song(state);
    }
    let selected_song_for_cache = focused_song(state).cloned();
    if let Some(song) = selected_song_for_cache {
        let play_style = state.session.play_style;
        ensure_chart_cache_for_song(
            state,
            &song,
            play_style.chart_type(),
            play_style.is_versus(),
        );
    }

    sync_lobby_select_music(state);

    let overlays_block_delayed_updates = delayed_selection_updates_blocked(state);
    if overlays_block_delayed_updates && state.currently_playing_preview_song.is_some() {
        clear_preview(state);
    }

    maybe_clear_selected_pack_on_score(state, state.policy.interaction.new_pack_mode);

    // Keep banner/CDTitle aligned to the restored wheel selection even while
    // overlays are visible; only preview/GS fetches are paused under overlays.
    let selected_song = focused_song(state).cloned();
    clear_stale_preview(
        state,
        selected_song.as_ref(),
        state.policy.media.show_previews
            && !state.preview_music_muted
            && allow_gs_fetch_for_selection(state),
    );

    let selected_pack_banner = match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::PackHeader { banner_path, .. }) => banner_path.as_ref(),
        _ => None,
    };
    let new_banner = if state.policy.media.show_banners {
        selected_song
            .as_deref()
            .and_then(|song| song.banner_path.as_deref())
            .or_else(|| selected_pack_banner.map(Arc::as_ref))
    } else {
        None
    };
    let new_cdtitle = if state.policy.media.show_cdtitles {
        selected_song
            .as_deref()
            .and_then(|song| song.cdtitle_path.as_deref())
    } else {
        None
    };
    let new_folder_stats_banner_source = if state.policy.media.show_folder_stats {
        selected_group_header_for_folder_stats(state).and_then(|(_, _, path)| path)
    } else {
        None
    };
    let new_folder_stats_banner = new_folder_stats_banner_source.map(Arc::as_ref);
    let wheel_item_bg_layout = music_wheel::wheel_bg_layout(
        state.wheel_content_generation,
        state.entries.len(),
        state.selected_index,
        state.wheel_offset_from_selection,
        state.policy.media.song_select_bg_mode,
    );
    let wheel_item_bg_layout_changed = state.wheel_item_bg_layout != Some(wheel_item_bg_layout);

    if state
        .last_requested_banner_source
        .as_ref()
        .and_then(MediaPathSource::path)
        != new_banner
    {
        state.last_requested_banner_source = if !state.policy.media.show_banners {
            None
        } else if let Some(song) = selected_song
            .as_ref()
            .filter(|song| song.banner_path.is_some())
        {
            Some(MediaPathSource::SongBanner(song.clone()))
        } else {
            selected_pack_banner.cloned().map(MediaPathSource::Shared)
        };
        state.banner_high_quality_requested = false;
        return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::Banner(new_banner.map(Path::to_path_buf)),
        ));
    }
    if new_banner.is_some()
        && !state.banner_high_quality_requested
        && state.nav_key_held_direction.is_none()
        && state.wheel_offset_from_selection.abs() < 0.0001
    {
        state.banner_high_quality_requested = true;
        return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::Banner(new_banner.map(Path::to_path_buf)),
        ));
    }
    if state
        .last_requested_cdtitle_source
        .as_ref()
        .and_then(MediaPathSource::path)
        != new_cdtitle
    {
        if new_cdtitle.is_some() {
            state.cdtitle_spin_elapsed = 0.0;
            state.cdtitle_anim_elapsed = 0.0;
        }
        state.last_requested_cdtitle_source = if state.policy.media.show_cdtitles {
            selected_song
                .as_ref()
                .filter(|song| song.cdtitle_path.is_some())
                .cloned()
                .map(MediaPathSource::SongCdTitle)
        } else {
            None
        };
        return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::CdTitle(new_cdtitle.map(Path::to_path_buf)),
        ));
    }
    if state
        .last_requested_folder_stats_banner_source
        .as_ref()
        .and_then(MediaPathSource::path)
        != new_folder_stats_banner
    {
        let request_path = new_folder_stats_banner.map(Path::to_path_buf);
        let retained_source = new_folder_stats_banner_source
            .cloned()
            .map(MediaPathSource::Shared);
        state.last_requested_folder_stats_banner_source = retained_source;
        return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
            crate::SimplyLoveMediaRequest::PackBanner(request_path),
        ));
    }
    if wheel_item_bg_layout_changed {
        state.wheel_item_bg_layout = Some(wheel_item_bg_layout);
        if !music_wheel::visible_song_select_bg_paths_match(
            &state.entries,
            state.selected_index,
            state.wheel_offset_from_selection,
            state.policy.media.song_select_bg_mode,
            &state.last_requested_wheel_item_bg_paths,
        ) {
            let new_wheel_item_bg_paths = music_wheel::visible_song_select_bg_paths(
                &state.entries,
                state.selected_index,
                state.wheel_offset_from_selection,
                state.policy.media.song_select_bg_mode,
            );
            state.wheel_item_bg_revision += 1;
            state.wheel_item_bg_texture_keys.clear();
            state
                .wheel_item_bg_texture_keys
                .reserve(new_wheel_item_bg_paths.len());
            state.wheel_item_bg_texture_keys.extend(
                new_wheel_item_bg_paths
                    .iter()
                    .map(|path| Arc::<str>::from(path.to_string_lossy().as_ref())),
            );
            state
                .last_requested_wheel_item_bg_paths
                .clone_from(&new_wheel_item_bg_paths);
            return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                crate::SimplyLoveMediaRequest::WheelItemBackgrounds(new_wheel_item_bg_paths),
            ));
        }
    }

    if overlays_block_delayed_updates {
        return ThemeEffect::None;
    }

    // --- Delayed Updates ---
    if state.policy.media.show_previews
        && !state.preview_music_muted
        && allow_gs_fetch_for_selection(state)
    {
        sync_preview_song(
            state,
            selected_song.as_ref(),
            state.policy.media.preview_loop,
            state.policy.media.preview_starts_immediately,
        );
    } else if state.currently_playing_preview_song.is_some() {
        clear_preview(state);
    }

    let mut pending_effect =
        maybe_prewarm_replaygain_for_pack(state, state.policy.media.replay_gain);

    if allow_gs_fetch_for_selection(state) {
        let play_style = state.session.play_style;
        let target_chart_type = play_style.chart_type();
        let presentation = state.policy.presentation;
        let show_select_music_leaderboards =
            presentation.show_scorebox && presentation.scorebox_cycle_enabled;

        if let Some(song) = selected_song.as_ref() {
            let is_versus = play_style.is_versus();
            ensure_chart_cache_for_song(state, song, target_chart_type, is_versus);

            if !displayed_chart_matches(
                state.displayed_chart_p1.as_ref(),
                song,
                state.cached_chart_ix_p1,
            ) {
                state.displayed_chart_p1 =
                    state.cached_chart_ix_p1.map(|chart_ix| DisplayedChart {
                        song: song.clone(),
                        chart_ix,
                    });
            }
            let desired_hash_p1 = state
                .cached_chart_ix_p1
                .map(|ix| song.charts[ix].short_hash.as_str());

            if state.last_requested_chart_hash.as_deref() != desired_hash_p1 {
                state.last_requested_chart_hash = desired_hash_p1.map(str::to_string);
                return prepend_pending_effect(
                    pending_effect,
                    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                        crate::SimplyLoveMediaRequest::DensityGraph {
                            slot: DensityGraphSlot::SelectMusicP1,
                            chart_opt: state.cached_chart_ix_p1.map(|ix| {
                                let c = &song.charts[ix];
                                DensityGraphSource {
                                    max_nps: c.max_nps,
                                    measure_nps_vec: c.measure_nps_vec.clone(),
                                    measure_seconds_vec: c.measure_seconds_vec.clone(),
                                    first_second: c.first_second,
                                    last_second: song.precise_last_second(),
                                }
                            }),
                        },
                    )),
                );
            }

            if is_versus {
                if !displayed_chart_matches(
                    state.displayed_chart_p2.as_ref(),
                    song,
                    state.cached_chart_ix_p2,
                ) {
                    state.displayed_chart_p2 =
                        state.cached_chart_ix_p2.map(|chart_ix| DisplayedChart {
                            song: song.clone(),
                            chart_ix,
                        });
                }
                let desired_hash_p2 = state
                    .cached_chart_ix_p2
                    .map(|ix| song.charts[ix].short_hash.as_str());

                if show_select_music_leaderboards {
                    let online_active = state.scoreboxes
                        [profile_data::player_side_index(profile_data::PlayerSide::P2)]
                    .online_active;
                    if let Some(effect) = maybe_refresh_select_music_leaderboard(
                        &mut state.last_refreshed_leaderboard_hash_p2,
                        profile_data::PlayerSide::P2,
                        desired_hash_p2,
                        online_active,
                    ) {
                        pending_effect =
                            Some(prepend_pending_effect(pending_effect.take(), effect));
                    }
                }
                if state.last_requested_chart_hash_p2.as_deref() != desired_hash_p2 {
                    state.last_requested_chart_hash_p2 = desired_hash_p2.map(str::to_string);
                    return prepend_pending_effect(
                        pending_effect,
                        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                            crate::SimplyLoveMediaRequest::DensityGraph {
                                slot: DensityGraphSlot::SelectMusicP2,
                                chart_opt: state.cached_chart_ix_p2.map(|ix| {
                                    let c = &song.charts[ix];
                                    DensityGraphSource {
                                        max_nps: c.max_nps,
                                        measure_nps_vec: c.measure_nps_vec.clone(),
                                        measure_seconds_vec: c.measure_seconds_vec.clone(),
                                        first_second: c.first_second,
                                        last_second: song.precise_last_second(),
                                    }
                                }),
                            },
                        )),
                    );
                }
            } else {
                state.displayed_chart_p2 = None;
            }
            if show_select_music_leaderboards {
                let primary_side = if is_versus {
                    profile_data::PlayerSide::P1
                } else {
                    state.session.player_side
                };
                let online_active = state.scoreboxes
                    [profile_data::player_side_index(primary_side)]
                .online_active;
                if let Some(effect) = maybe_refresh_select_music_leaderboard(
                    &mut state.last_refreshed_leaderboard_hash,
                    primary_side,
                    desired_hash_p1,
                    online_active,
                ) {
                    pending_effect = Some(prepend_pending_effect(pending_effect.take(), effect));
                }
            }
        } else {
            state.displayed_chart_p1 = None;
            state.displayed_chart_p2 = None;
            state.cached_song = None;
            state.cached_chart_ix_p1 = None;
            state.cached_chart_ix_p2 = None;
            state.cached_edits = None;
            state.cached_standard_chart_ixs = [None; NUM_STANDARD_DIFFICULTIES];
        }
    }

    pending_effect.unwrap_or(ThemeEffect::None)
}


pub(in crate::screens::select_music) fn handle_song_delete_prompt_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if !ev.pressed
        || state
            .song_delete_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.pending)
    {
        return ThemeEffect::None;
    }
    match ev.action {
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => {
            if let Some(prompt) = state.song_delete_prompt.as_mut() {
                prompt.yes_selected = !prompt.yes_selected;
                prompt.error = None;
            }
            queue_sfx(state, "assets/sounds/change.ogg");
            ThemeEffect::None
        }
        VirtualAction::p1_back
        | VirtualAction::p2_back
        | VirtualAction::p1_select
        | VirtualAction::p2_select => {
            queue_sfx(state, "assets/sounds/start.ogg");
            close_song_delete_prompt(state);
            ThemeEffect::None
        }
        VirtualAction::p1_start | VirtualAction::p2_start => {
            queue_sfx(state, "assets/sounds/start.ogg");
            let Some(prompt) = state.song_delete_prompt.as_mut() else {
                return ThemeEffect::None;
            };
            if !prompt.yes_selected {
                close_song_delete_prompt(state);
                return ThemeEffect::None;
            }
            prompt.pending = true;
            prompt.error = None;
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
                crate::SimplyLoveContentRequest::DeleteSong {
                    simfile_path: prompt.simfile_path.clone(),
                },
            ))
        }
        _ => ThemeEffect::None,
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn begin_exit_prompt(state: &mut State) {
    state.exit_prompt = ExitPromptState::Active {
        elapsed: 0.0,
        active_choice: 0,
        switch_from: None,
        switch_elapsed: 0.0,
    };
    // Match SL's `MusicWheel:Move(0)` intent: stop any ongoing hold-scroll.
    clear_menu_chord(state);
    clear_nav_hold(state);
    state.exit_code = ExitCodeTracker::default();
}


pub(in crate::screens::select_music) fn handle_exit_prompt_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if !ev.pressed {
        return ThemeEffect::None;
    }
    let ExitPromptState::Active { active_choice, .. } = state.exit_prompt else {
        return ThemeEffect::None;
    };

    match ev.action {
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => {
            let ExitPromptState::Active {
                active_choice,
                switch_from,
                switch_elapsed,
                ..
            } = &mut state.exit_prompt
            else {
                return ThemeEffect::None;
            };
            let prev = *active_choice;
            *active_choice = 1 - prev;
            *switch_from = Some(prev);
            *switch_elapsed = 0.0;
            queue_sfx(state, "assets/sounds/change.ogg");
            ThemeEffect::None
        }

        VirtualAction::p1_back
        | VirtualAction::p2_back
        | VirtualAction::p1_select
        | VirtualAction::p2_select => {
            queue_sfx(state, "assets/sounds/start.ogg");
            state.exit_prompt = ExitPromptState::None;
            ThemeEffect::None
        }

        VirtualAction::p1_start | VirtualAction::p2_start => {
            queue_sfx(state, "assets/sounds/start.ogg");
            state.exit_prompt = ExitPromptState::None;
            if active_choice == 1 {
                ThemeEffect::Navigate(Screen::Menu)
            } else {
                ThemeEffect::None
            }
        }

        _ => ThemeEffect::None,
    }
}

