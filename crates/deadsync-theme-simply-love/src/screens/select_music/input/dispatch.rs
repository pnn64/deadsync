use super::super::*;

pub fn handle_pad_dir(
    state: &mut State,
    side: profile_data::PlayerSide,
    dir: PadDir,
    pressed: bool,
    timestamp: Instant,
    effects: &mut Vec<ThemeEffect>,
) {
    let effect = handle_pad_dir_impl(state, side, dir, pressed, timestamp, None);
    append_pending_runtime(state, effect, effects);
}

pub(in crate::screens::select_music) fn handle_pad_dir_event(
    state: &mut State,
    side: profile_data::PlayerSide,
    dir: PadDir,
    ev: &InputEvent,
) -> ThemeEffect {
    handle_pad_dir_impl(
        state,
        side,
        dir,
        ev.pressed,
        ev.timestamp,
        Some(InputId::from_event(ev)),
    )
}

pub(in crate::screens::select_music) fn handle_pad_dir_impl(
    state: &mut State,
    side: profile_data::PlayerSide,
    dir: PadDir,
    pressed: bool,
    timestamp: Instant,
    input: Option<InputId>,
) -> ThemeEffect {
    if let Some(nav_dir) = wheel_lr_dir(dir) {
        let side_idx = profile_data::player_side_index(side);
        let dir_idx = usize::from(nav_dir == NavDirection::Right);
        let held = &mut state.wheel_nav_pressed[side_idx][dir_idx];
        let already_held =
            input.is_some() && held.as_ref().is_some_and(|press| press.input == input);
        if pressed {
            if held.is_none() {
                *held = Some(WheelNavPress { input, timestamp });
            }
        } else {
            if input.is_some() && held.as_ref().is_none_or(|press| press.input != input) {
                return ThemeEffect::None;
            }
            *held = None;
        }
        sync_wheel_nav_chord(state);
        let select_held = match side {
            profile_data::PlayerSide::P1 => state.p1_select_held,
            profile_data::PlayerSide::P2 => state.p2_select_held,
        };
        if try_change_difficulty_with_select(
            state,
            side,
            select_held,
            nav_dir == NavDirection::Left,
            // A single physical edge may have both gameplay and menu bindings.
            pressed && !already_held,
        ) {
            return ThemeEffect::None;
        }
    }
    let exit_code_entered =
        pressed && wheel_lr_dir(dir).is_some_and(|dir| state.exit_code.check(side, dir, timestamp));

    #[inline(always)]
    fn finish(state: &mut State, exit_code_entered: bool) -> ThemeEffect {
        if exit_code_entered {
            begin_exit_prompt(state);
        }
        ThemeEffect::None
    }

    if pressed {
        match dir {
            PadDir::Right => {
                // Simply Love [ScreenSelectMusic]: CodeSortList4 = "Left-Right".
                if try_open_select_music_menu(state) {
                    return finish(state, exit_code_entered);
                }
                if state.menu_chord_mask & (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
                    == (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
                {
                    // ITGmania: the newly pressed opposite direction steps once,
                    // then automatic hold scrolling stops while both are down.
                    music_wheel_change(state, 1, WheelChangeSound::Immediate);
                    clear_nav_hold(state);
                    return finish(state, exit_code_entered);
                }
                if state.nav_key_held_direction == Some(NavDirection::Right) {
                    return finish(state, exit_code_entered);
                }
                music_wheel_change(state, 1, WheelChangeSound::Immediate);
                start_nav_hold(state, NavDirection::Right);
            }
            PadDir::Left => {
                if try_open_select_music_menu(state) {
                    return finish(state, exit_code_entered);
                }
                if state.menu_chord_mask & (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
                    == (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
                {
                    // ITGmania: the newly pressed opposite direction steps once,
                    // then automatic hold scrolling stops while both are down.
                    music_wheel_change(state, -1, WheelChangeSound::Immediate);
                    clear_nav_hold(state);
                    return finish(state, exit_code_entered);
                }
                if state.nav_key_held_direction == Some(NavDirection::Left) {
                    return finish(state, exit_code_entered);
                }
                music_wheel_change(state, -1, WheelChangeSound::Immediate);
                start_nav_hold(state, NavDirection::Left);
            }
            PadDir::Up | PadDir::Down => {
                let is_up = matches!(dir, PadDir::Up);
                if matches!(
                    state.entries.get(state.selected_index),
                    Some(MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_))
                ) {
                    let now = timestamp;

                    if state.last_steps_nav_dir_p1 == Some(dir)
                        && state
                            .last_steps_nav_time_p1
                            .is_some_and(|t| now.duration_since(t) < DOUBLE_TAP_WINDOW)
                    {
                        step_difficulty_for_side(state, profile_data::PlayerSide::P1, is_up);
                        state.last_steps_nav_dir_p1 = None;
                        state.last_steps_nav_time_p1 = None;
                    } else {
                        state.last_steps_nav_dir_p1 = Some(dir);
                        state.last_steps_nav_time_p1 = Some(now);
                    }
                }

                state.chord_mask_p1 |= chord_bit(dir);
                if is_up {
                    state.p1_chord_up_pressed_at = Some(timestamp);
                } else {
                    state.p1_chord_down_pressed_at = Some(timestamp);
                }

                if state.chord_mask_p1 & (CHORD_UP | CHORD_DOWN) == (CHORD_UP | CHORD_DOWN)
                    && chord_times_are_simultaneous(
                        state.p1_chord_up_pressed_at,
                        state.p1_chord_down_pressed_at,
                    )
                {
                    close_open_section_one_level(state);
                }
            }
        }
    } else {
        match dir {
            PadDir::Up => {
                state.chord_mask_p1 &= !CHORD_UP;
                state.p1_chord_up_pressed_at = None;
            }
            PadDir::Down => {
                state.chord_mask_p1 &= !CHORD_DOWN;
                state.p1_chord_down_pressed_at = None;
            }
            PadDir::Left | PadDir::Right => {
                if state.menu_chord_mask == 0
                    && let Some(held_dir) = state.nav_key_held_direction
                    && nav_hold_started(state)
                    && state.wheel_offset_from_selection.abs() < MUSIC_WHEEL_STOP_SPINDOWN_THRESHOLD
                {
                    music_wheel_change(
                        state,
                        if held_dir == NavDirection::Left {
                            -1
                        } else {
                            1
                        },
                        WheelChangeSound::Silent,
                    );
                }
                resume_wheel_nav_hold(state);
            }
        }
    }
    finish(state, exit_code_entered)
}

pub(in crate::screens::select_music) fn handle_pad_dir_p2(
    state: &mut State,
    dir: PadDir,
    pressed: bool,
    timestamp: Instant,
) -> ThemeEffect {
    if !(matches!(dir, PadDir::Up | PadDir::Down)) {
        return ThemeEffect::None;
    }
    if pressed {
        let is_up = matches!(dir, PadDir::Up);
        if matches!(
            state.entries.get(state.selected_index),
            Some(MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_))
        ) {
            let now = timestamp;

            if state.last_steps_nav_dir_p2 == Some(dir)
                && state
                    .last_steps_nav_time_p2
                    .is_some_and(|t| now.duration_since(t) < DOUBLE_TAP_WINDOW)
            {
                step_difficulty_for_side(state, profile_data::PlayerSide::P2, is_up);
                state.last_steps_nav_dir_p2 = None;
                state.last_steps_nav_time_p2 = None;
            } else {
                state.last_steps_nav_dir_p2 = Some(dir);
                state.last_steps_nav_time_p2 = Some(now);
            }
        }

        state.chord_mask_p2 |= chord_bit(dir);
        if is_up {
            state.p2_chord_up_pressed_at = Some(timestamp);
        } else {
            state.p2_chord_down_pressed_at = Some(timestamp);
        }

        if state.chord_mask_p2 & (CHORD_UP | CHORD_DOWN) == (CHORD_UP | CHORD_DOWN)
            && chord_times_are_simultaneous(
                state.p2_chord_up_pressed_at,
                state.p2_chord_down_pressed_at,
            )
        {
            close_open_section_one_level(state);
        }
    } else {
        match dir {
            PadDir::Up => {
                state.chord_mask_p2 &= !CHORD_UP;
                state.p2_chord_up_pressed_at = None;
            }
            PadDir::Down => {
                state.chord_mask_p2 &= !CHORD_DOWN;
                state.p2_chord_down_pressed_at = None;
            }
            _ => {}
        }
    }
    ThemeEffect::None
}

pub fn handle_confirm(state: &mut State, effects: &mut Vec<ThemeEffect>) {
    let effect = handle_confirm_impl(state);
    append_pending_runtime(state, effect, effects);
}

pub(in crate::screens::select_music) fn handle_confirm_impl(state: &mut State) -> ThemeEffect {
    clear_nav_hold(state);
    if state.song_launch_prompt != SongLaunchPrompt::Hidden {
        return ThemeEffect::None;
    }
    if state.entries.is_empty() {
        queue_sfx(state, "assets/sounds/expand.ogg");
        return ThemeEffect::None;
    }
    match state.entries.get(state.selected_index).cloned() {
        Some(MusicWheelEntry::Song(song)) => confirm_song(state, song),
        Some(MusicWheelEntry::Random(WheelRandomAction::Portal)) => {
            prepare_portal_song(state);
            if let Some(song) = focused_song(state).cloned() {
                confirm_song(state, song)
            } else {
                ThemeEffect::None
            }
        }
        Some(MusicWheelEntry::Random(WheelRandomAction::Reveal)) => {
            if let Some(song) = choose_random_song(state, WheelRandomAction::Reveal) {
                focus_song_from_search(state, &song);
                select_wheel_steps(state, &song);
                state.wheel_offset_from_selection = 0.3;
                state.chance_lock_velocity = Some(0.0);
                state.wheel_change_sound_handled = true;
                queue_sfx(state, "assets/sounds/start.ogg");
            }
            ThemeEffect::None
        }
        Some(entry @ MusicWheelEntry::PackHeader { .. }) if entry.is_series_header() => {
            let MusicWheelEntry::PackHeader { name, .. } = entry else {
                unreachable!();
            };
            queue_sfx(state, "assets/sounds/expand.ogg");
            if state.expanded_series_name.as_deref() == Some(name.as_ref()) {
                state.expanded_series_name = None;
            } else {
                state.expanded_series_name = Some(Arc::clone(&name));
            }
            state.expanded_pack_name = None;
            rebuild_displayed_entries(state);
            state.selected_index = state
                .entries
                .iter()
                .position(|entry| {
                    matches!(
                        entry,
                        MusicWheelEntry::PackHeader {
                            name: header_name,
                            pack_key: None,
                            parent_series: Some(_),
                            ..
                        } if header_name == &name
                    )
                })
                .unwrap_or(0);
            state.prev_selected_index = state.selected_index;
            state.time_since_selection_change = 0.0;
            ThemeEffect::None
        }
        Some(MusicWheelEntry::PackHeader {
            name,
            pack_key,
            parent_series,
            ..
        }) => {
            queue_sfx(state, "assets/sounds/expand.ogg");
            let target = pack_key
                .as_ref()
                .map_or_else(|| Arc::clone(&name), Arc::clone);
            if state.policy.interaction.new_pack_mode == NewPackMode::OpenPack
                && state.new_pack_names.remove(target.as_ref())
            {
                let profile_ids = joined_local_profile_ids(state.session, &state.profiles);
                for (idx, profile_id) in state.profiles.local_profile_ids.iter().enumerate() {
                    if profile_id.as_ref().is_some_and(|id| {
                        profile_ids
                            .iter()
                            .any(|profile_id| profile_id == id.as_ref())
                    }) {
                        state.known_packs.names[idx].insert(target.to_string());
                    }
                }
                if !profile_ids.is_empty() {
                    queue_profile(
                        state,
                        crate::SimplyLoveProfileRequest::MarkPacksKnown {
                            profile_ids,
                            pack_names: vec![target.to_string()],
                        },
                    );
                }
            }
            if state.expanded_pack_name.as_deref() == Some(target.as_ref()) {
                state.expanded_pack_name = None;
            } else {
                // ITGmania's SetOpenSections clears the parent when a
                // top-level pack opens and preserves it for a child pack.
                state.expanded_series_name = parent_series;
                state.expanded_pack_name = Some(Arc::clone(&target));
            }
            rebuild_displayed_entries(state);
            if let Some(new_sel) = state
                .entries
                .iter()
                .position(|entry| entry.section_key() == Some(target.as_ref()))
            {
                state.selected_index = new_sel;
            } else {
                state.selected_index = 0;
            }
            state.prev_selected_index = state.selected_index;
            state.time_since_selection_change = 0.0;
            ThemeEffect::None
        }
        None => ThemeEffect::None,
    }
}

pub(in crate::screens::select_music) fn confirm_song(state: &mut State, song: Arc<SongData>) -> ThemeEffect {
    publish_lobby_confirmed_song_selection(state);
    queue_sfx(state, "assets/sounds/start.ogg");
    if state.policy.media.show_previews && !state.preview_music_muted {
        sync_preview_song(
            state,
            Some(&song),
            state.policy.media.preview_loop,
            state.policy.media.preview_starts_immediately,
        );
    }
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongLaunch(
        SongLaunchRequest::Confirm(song_choice(state, song)),
    ))
}

