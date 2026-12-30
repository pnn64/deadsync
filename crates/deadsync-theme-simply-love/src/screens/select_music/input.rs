use super::*;

#[inline(always)]
pub(super) fn music_wheel_settle_offset(state: &mut State, dt: f32) {
    if dt <= 0.0 || state.wheel_offset_from_selection == 0.0 {
        return;
    }
    let off = state.wheel_offset_from_selection;
    let spin_speed = MUSIC_WHEEL_SETTLE_MIN_SPEED + off.abs() / MUSIC_WHEEL_SWITCH_SECONDS;
    if off > 0.0 {
        state.wheel_offset_from_selection = spin_speed.mul_add(-dt, off).max(0.0);
    } else {
        state.wheel_offset_from_selection = spin_speed.mul_add(dt, off).min(0.0);
    }
}

#[inline(always)]
pub(super) fn music_wheel_change(state: &mut State, dist: isize, sound: WheelChangeSound) {
    if dist == 0 {
        return;
    }
    if let Some(velocity) = &mut state.chance_lock_velocity {
        if !matches!(sound, WheelChangeSound::Silent) {
            *velocity = 7.0 * dist.signum() as f32;
            queue_sfx(state, "assets/sounds/expand.ogg");
        }
        return;
    }
    state.music_wheel_moved = true;
    let num_entries = state.entries.len();
    if num_entries == 0 {
        state.selected_index = 0;
        state.wheel_offset_from_selection = 0.0;
        state.time_since_selection_change = 0.0;
        return;
    }

    let direction = dist.signum();
    let index = wheel_entry_index(state.selected_index, direction, num_entries);
    if index != state.selected_index {
        state.portal_song = None;
        state.selected_index = index;
    }
    state.wheel_offset_from_selection += direction as f32;
    state.time_since_selection_change = 0.0;
    // Audio belongs to the wheel movement, not the final selected index of the
    // next update. Two presses between frames must play two independent clicks.
    state.wheel_change_sound_handled = true;
    if matches!(sound, WheelChangeSound::Immediate)
        || matches!(sound, WheelChangeSound::Automatic)
            && music_wheel_hold_spin_speed(state.policy.interaction.wheel_switch_speed)
                < MUSIC_WHEEL_MAX_SOUND_SPEED
    {
        queue_audio(state, AudioRequest::PlayUiCue(deadsync_theme::UiCue::Wheel));
    }
}

#[inline(always)]
pub(super) fn music_wheel_update_hold_scroll(state: &mut State, dt: f32, dir: NavDirection) {
    if dt <= 0.0 {
        return;
    }

    let moving = match dir {
        NavDirection::Left => -1.0,
        NavDirection::Right => 1.0,
    };

    let hold_spin_speed = music_wheel_hold_spin_speed(state.policy.interaction.wheel_switch_speed);
    state.wheel_offset_from_selection =
        (hold_spin_speed * moving).mul_add(-dt, state.wheel_offset_from_selection);
    state.wheel_offset_from_selection = state.wheel_offset_from_selection.clamp(-1.0, 1.0);

    let off = state.wheel_offset_from_selection;
    let passed_selection = (moving < 0.0 && off >= 0.0) || (moving > 0.0 && off <= 0.0);
    if !passed_selection {
        return;
    }

    let dist = if moving < 0.0 { -1 } else { 1 };
    music_wheel_change(state, dist, WheelChangeSound::Automatic);
}

#[inline(always)]
pub(super) fn current_preview_path(state: &State) -> Option<&Path> {
    state
        .currently_playing_preview_song
        .as_deref()
        .and_then(|song| song.music_path.as_deref())
}

#[inline(always)]
pub(super) fn clear_preview(state: &mut State) {
    state.currently_playing_preview_song = None;
    state.currently_playing_preview_start_sec = None;
    state.currently_playing_preview_length_sec = None;
    queue_audio(state, AudioRequest::StopMusic);
}

/// Requests `ReplayGain` analysis for every song in the currently-expanded
/// pack as soon as the pack changes. The shell runs it at background priority
/// so the foreground preview always jumps ahead of any pack-warm backlog. The
/// `last_replaygain_prewarmed_pack` guard prevents re-enqueueing every
/// frame while the same pack stays expanded.
pub(super) fn maybe_prewarm_replaygain_for_pack(
    state: &mut State,
    replaygain_enabled: bool,
) -> Option<ThemeEffect> {
    if !replaygain_enabled {
        return None;
    }
    let Some(pack) = state.expanded_pack_name.clone() else {
        state.last_replaygain_prewarmed_pack = None;
        return None;
    };
    if state.last_replaygain_prewarmed_pack.as_deref() == Some(pack.as_ref()) {
        return None;
    }
    let mut current_pack_key: Option<&str> = None;
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in state.group_entries.iter() {
        match entry {
            MusicWheelEntry::PackHeader { name, pack_key, .. } => {
                current_pack_key = Some(pack_key.as_deref().unwrap_or_else(|| name.as_ref()));
            }
            MusicWheelEntry::Song(song) if current_pack_key == Some(pack.as_ref()) => {
                if let Some(path) = song.music_path.clone() {
                    paths.push(path);
                }
            }
            MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_) => {}
        }
    }
    state.last_replaygain_prewarmed_pack = Some(pack);
    if paths.is_empty() {
        return None;
    }
    Some(ThemeEffect::Runtime(
        crate::SimplyLoveRuntimeRequest::Audio(deadsync_theme::AudioRequest::PrewarmReplayGain(
            paths,
        )),
    ))
}

#[inline(always)]
pub(super) fn prepend_pending_effect(pending: Option<ThemeEffect>, next: ThemeEffect) -> ThemeEffect {
    match pending {
        Some(pending) => ThemeEffect::sequence(pending, next),
        None => next,
    }
}

#[inline(always)]
pub(super) fn queue_audio(state: &mut State, request: AudioRequest) {
    state.pending_audio.push(request);
}

#[inline(always)]
pub(super) fn queue_profile(state: &mut State, request: crate::SimplyLoveProfileRequest) {
    state.pending_profile.push(request);
}

pub(super) fn set_session(
    state: &mut State,
    play_style: profile_data::PlayStyle,
    player_side: profile_data::PlayerSide,
    joined: [bool; 2],
) {
    state.session.play_style = play_style;
    state.session.player_side = player_side;
    state.session.joined = joined;
    queue_profile(
        state,
        crate::SimplyLoveProfileRequest::SetSession {
            play_style,
            player_side,
            joined,
        },
    );
}

pub(super) fn set_music_rate(state: &mut State, rate: f32) {
    state.session.music_rate = rate;
    queue_profile(state, crate::SimplyLoveProfileRequest::SetMusicRate(rate));
}

#[inline(always)]
pub(super) fn queue_sfx(state: &mut State, path: &'static str) {
    queue_audio(state, AudioRequest::PlaySfx(path));
}

#[inline(always)]
pub(super) fn queue_sync(state: &mut State, request: crate::SimplyLoveSyncRequest) {
    state.pending_sync.push(request);
}

#[inline(always)]
pub(super) fn queue_hardware(state: &mut State, request: crate::SimplyLoveHardwareRequest) {
    state.pending_hardware.push(request);
}

#[inline(always)]
pub(super) fn queue_online(state: &mut State, request: crate::SimplyLoveOnlineRequest) {
    state.pending_online.push(request);
}

pub(super) fn queue_lobby_sounds(state: &mut State) {
    let sounds = lobby_overlay::take_pending_sounds(&mut state.lobby_overlay);
    for sound in sounds {
        queue_sfx(state, sound.asset_path());
    }
}

pub(super) fn append_pending_runtime(state: &mut State, effect: ThemeEffect, effects: &mut Vec<ThemeEffect>) {
    effects.extend(
        state
            .pending_profile
            .drain(..)
            .map(|request| ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(request))),
    );
    effects.extend(
        state.pending_hardware.drain(..).map(|request| {
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Hardware(request))
        }),
    );
    effects.extend(
        state
            .pending_audio
            .drain(..)
            .map(|request| ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(request))),
    );
    effects.extend(
        state
            .pending_sync
            .drain(..)
            .map(|request| ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(request))),
    );
    effects.extend(
        state
            .pending_online
            .drain(..)
            .map(|request| ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Online(request))),
    );
    effects.extend(
        state.pending_search.drain(..).map(|request| {
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::SongSearch(request))
        }),
    );
    effect.append_to(effects);
}

#[inline(always)]
pub(super) fn sync_preview_song(
    state: &mut State,
    selected_song: Option<&Arc<SongData>>,
    loop_preview: bool,
    preview_starts_immediately: bool,
) {
    if !state.music_wheel_moved && !preview_starts_immediately {
        return;
    }
    let selected_path = selected_song.and_then(|song| song.music_path.as_deref());
    let current_path = current_preview_path(state);
    if current_path == selected_path {
        return;
    }

    state.currently_playing_preview_song = selected_song
        .filter(|song| song.music_path.is_some())
        .cloned();
    if let Some(song) = selected_song {
        if let Some(path) = song.music_path.clone() {
            let cut = compute_preview_cut(song);
            state.currently_playing_preview_start_sec = Some(cut.start_sec as f32);
            state.currently_playing_preview_length_sec = Some(cut.length_sec as f32);
            queue_audio(
                state,
                AudioRequest::PlayMusic {
                    path,
                    cut,
                    looping: loop_preview,
                    rate: state.session.music_rate,
                },
            );
        } else {
            state.currently_playing_preview_start_sec = None;
            state.currently_playing_preview_length_sec = None;
            queue_audio(state, AudioRequest::StopMusic);
        }
    } else {
        state.currently_playing_preview_start_sec = None;
        state.currently_playing_preview_length_sec = None;
        queue_audio(state, AudioRequest::StopMusic);
    }
}

#[inline(always)]
pub(super) fn clear_stale_preview(
    state: &mut State,
    selected_song: Option<&Arc<SongData>>,
    previews_ready: bool,
) {
    let should_clear = {
        let Some(current_path) = current_preview_path(state) else {
            return;
        };
        let selected_path = selected_song.and_then(|song| song.music_path.as_deref());
        !previews_ready || selected_path != Some(current_path)
    };
    if should_clear {
        clear_preview(state);
    }
}

#[inline(always)]
pub(super) fn preview_hotkey_allowed(state: &State) -> bool {
    state.song_launch_prompt == SongLaunchPrompt::Hidden
        && state.exit_prompt == ExitPromptState::None
        && !delayed_selection_updates_blocked(state)
}

#[inline(always)]
pub(super) fn preview_mute_allowed(state: &State) -> bool {
    preview_hotkey_allowed(state)
        && state
            .lobby_session
            .wait_reason(local_lobby_players(state.session))
            .is_none()
}

#[inline(always)]
pub(super) fn toggle_preview_mute(state: &mut State, resume_immediately: bool) {
    state.preview_music_muted = !state.preview_music_muted;
    if state.preview_music_muted {
        clear_preview(state);
    } else {
        state.time_since_selection_change = PREVIEW_DELAY_SECONDS;
        if resume_immediately
            && state.policy.media.show_previews
            && allow_gs_fetch_for_selection(state)
        {
            let selected_song = match state.entries.get(state.selected_index) {
                Some(MusicWheelEntry::Song(song)) => Some(song.clone()),
                _ => None,
            };
            sync_preview_song(
                state,
                selected_song.as_ref(),
                state.policy.media.preview_loop,
                true,
            );
        }
    }
}

#[inline(always)]
pub(super) const fn clear_menu_chord(state: &mut State) {
    state.menu_chord_mask = 0;
    state.menu_chord_left_pressed_at = None;
    state.menu_chord_right_pressed_at = None;
    state.wheel_nav_pressed = [[None; 2]; 2];
}

/// ITGmania excludes players holding Select when polling wheel directions.
/// Keep their physical holds so releasing Select can resume normal navigation.
pub(super) fn sync_wheel_nav_chord(state: &mut State) {
    let select_held = [state.p1_select_held, state.p2_select_held];
    let pressed_at = |dir: usize| {
        state
            .wheel_nav_pressed
            .iter()
            .enumerate()
            .filter(|(side, _)| !select_held[*side])
            .filter_map(|(_, held)| held[dir].map(|press| press.timestamp))
            .min()
    };
    let left = pressed_at(0);
    let right = pressed_at(1);
    state.menu_chord_left_pressed_at = left;
    state.menu_chord_right_pressed_at = right;
    state.menu_chord_mask = if left.is_some() { MENU_CHORD_LEFT } else { 0 }
        | if right.is_some() { MENU_CHORD_RIGHT } else { 0 };
}

pub(super) fn resume_wheel_nav_hold(state: &mut State) {
    let direction = match state.menu_chord_mask {
        MENU_CHORD_LEFT => Some(NavDirection::Left),
        MENU_CHORD_RIGHT => Some(NavDirection::Right),
        _ => None,
    };
    if direction != state.nav_key_held_direction {
        if let Some(dir) = direction {
            start_nav_hold(state, dir);
        } else {
            clear_nav_hold(state);
        }
    }
}

#[inline(always)]
pub(super) fn logic_dt_duration(dt: f32) -> Duration {
    if dt.is_finite() && dt > 0.0 {
        Duration::from_secs_f32(dt)
    } else {
        Duration::ZERO
    }
}

#[inline(always)]
pub(super) const fn clear_nav_hold(state: &mut State) {
    state.nav_key_held_direction = None;
    state.nav_key_held_elapsed = Duration::ZERO;
    state.fast_wheel_sound_elapsed = MUSIC_WHEEL_SOUND_INTERVAL;
}

#[inline(always)]
pub(super) const fn start_nav_hold(state: &mut State, dir: NavDirection) {
    state.nav_key_held_direction = Some(dir);
    state.nav_key_held_elapsed = Duration::ZERO;
}

#[inline(always)]
pub(super) fn nav_hold_started(state: &State) -> bool {
    state.nav_key_held_elapsed >= NAV_INITIAL_HOLD_DELAY
}

#[inline(always)]
pub(super) fn advance_nav_hold(state: &mut State, dt: f32) -> bool {
    if state.nav_key_held_direction.is_none() {
        state.nav_key_held_elapsed = Duration::ZERO;
        return false;
    }
    state.nav_key_held_elapsed += logic_dt_duration(dt);
    nav_hold_started(state)
}

/// WheelBase plays per-item clicks at low speeds, and timer-driven 15 Hz
/// clicks during fast automatic scrolling. Discrete taps always click.
pub(super) fn wheel_change_sound_due(
    elapsed: &mut Duration,
    auto_scrolling: bool,
    switch_speed: u8,
    dt: f32,
) -> bool {
    if !auto_scrolling || music_wheel_hold_spin_speed(switch_speed) < MUSIC_WHEEL_MAX_SOUND_SPEED {
        *elapsed = MUSIC_WHEEL_SOUND_INTERVAL;
        return false;
    }
    if !dt.is_finite() || dt <= 0.0 {
        return false;
    }

    *elapsed = (*elapsed + logic_dt_duration(dt)).min(MUSIC_WHEEL_SOUND_INTERVAL);
    if *elapsed < MUSIC_WHEEL_SOUND_INTERVAL {
        return false;
    }
    *elapsed = Duration::ZERO;
    true
}

pub(super) fn finish_favorite_toggle(state: &mut State, is_now_favorite: bool) {
    state.joined_favorites_entries = build_favorites_view_entries(
        &state.group_entries,
        &state.series_entries,
        state.session,
        &state.favorites,
    )
    .into();
    if matches!(state.sort_mode, WheelSortMode::Favorites(_)) {
        apply_wheel_sort(state, state.sort_mode);
    }
    queue_sfx(
        state,
        crate::screens::favorite_code::toggle_sfx(is_now_favorite),
    );
}

pub(super) fn toggle_favorite_for_selected_entry(state: &mut State, side: profile_data::PlayerSide) {
    let side_idx = profile_data::player_side_index(side);
    if state.profiles.local_profile_id(side).is_none() {
        return;
    }
    match state.entries.get(state.selected_index).cloned() {
        Some(MusicWheelEntry::Song(song)) => {
            let target_chart_type = state.session.play_style.chart_type();
            let steps_index = steps_index_for_side(
                state.session.play_style,
                side,
                state.selected_steps_index,
                state.p2_selected_steps_index,
            );
            if let Some(chart) = song.chart_for_steps_index(target_chart_type, steps_index) {
                let is_now_favorite = profile_data::toggle_favorite_hash(
                    &mut state.favorites.chart_hashes[side_idx],
                    &chart.short_hash,
                );
                queue_profile(
                    state,
                    crate::SimplyLoveProfileRequest::ToggleFavorite {
                        side,
                        chart_hash: chart.short_hash.clone(),
                    },
                );
                finish_favorite_toggle(state, is_now_favorite);
            }
        }
        Some(MusicWheelEntry::PackHeader {
            name,
            pack_key: None,
            parent_series: Some(_),
            ..
        }) => {
            let is_now_favorite = profile_data::toggle_favorited_series(
                &mut state.favorites.series_names[side_idx],
                &name,
            );
            queue_profile(
                state,
                crate::SimplyLoveProfileRequest::ToggleSeriesFavorite {
                    side,
                    series_name: name.to_string(),
                },
            );
            finish_favorite_toggle(state, is_now_favorite);
        }
        Some(MusicWheelEntry::PackHeader {
            pack_key: Some(pack_key),
            ..
        }) => {
            let is_now_favorite = profile_data::toggle_favorited_pack(
                &mut state.favorites.pack_names[side_idx],
                &pack_key,
            );
            queue_profile(
                state,
                crate::SimplyLoveProfileRequest::TogglePackFavorite {
                    side,
                    pack_name: pack_key.to_string(),
                },
            );
            finish_favorite_toggle(state, is_now_favorite);
        }
        Some(MusicWheelEntry::PackHeader { .. } | MusicWheelEntry::Random(_)) | None => {}
    }
}

#[inline(always)]
pub(super) const fn clear_p1_ud_chord(state: &mut State) {
    state.chord_mask_p1 = 0;
    state.p1_chord_up_pressed_at = None;
    state.p1_chord_down_pressed_at = None;
}

#[inline(always)]
pub(super) const fn clear_p2_ud_chord(state: &mut State) {
    state.chord_mask_p2 = 0;
    state.p2_chord_up_pressed_at = None;
    state.p2_chord_down_pressed_at = None;
}

#[inline(always)]
pub(super) const fn clear_overlay_nav_hold(state: &mut State) {
    state.overlay_nav_held_direction = None;
    state.overlay_nav_held_since = None;
    state.overlay_nav_last_scrolled_at = None;
}

#[inline(always)]
pub(super) fn start_overlay_nav_hold(state: &mut State, dir: NavDirection) {
    let now = Instant::now();
    state.overlay_nav_held_direction = Some(dir);
    state.overlay_nav_held_since = Some(now);
    state.overlay_nav_last_scrolled_at = Some(now);
}

#[inline(always)]
pub(super) fn release_overlay_nav_hold(state: &mut State, dir: NavDirection) {
    if state.overlay_nav_held_direction == Some(dir) {
        clear_overlay_nav_hold(state);
    }
}

#[inline(always)]
pub(super) const fn overlay_nav_delta(dir: NavDirection) -> isize {
    match dir {
        NavDirection::Left => -1,
        NavDirection::Right => 1,
    }
}

#[inline(always)]
pub(super) const fn overlay_nav_dir(action: VirtualAction) -> Option<NavDirection> {
    match action {
        VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p2_up
        | VirtualAction::p2_menu_up
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left => Some(NavDirection::Left),
        VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_down
        | VirtualAction::p2_menu_down
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => Some(NavDirection::Right),
        _ => None,
    }
}

#[inline(always)]
pub(super) const fn overlay_ud_dir(action: VirtualAction) -> Option<NavDirection> {
    match action {
        VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p2_up
        | VirtualAction::p2_menu_up => Some(NavDirection::Left),
        VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p2_down
        | VirtualAction::p2_menu_down => Some(NavDirection::Right),
        _ => None,
    }
}

/// True for a horizontal menu action; the song search uses it to flip scope.
#[inline(always)]
pub(super) const fn overlay_horizontal(action: VirtualAction) -> bool {
    matches!(
        action,
        VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left
            | VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right
    )
}

#[inline(always)]
pub(super) const fn wheel_lr_dir(dir: PadDir) -> Option<NavDirection> {
    match dir {
        PadDir::Left => Some(NavDirection::Left),
        PadDir::Right => Some(NavDirection::Right),
        _ => None,
    }
}

#[inline(always)]
pub(super) const fn input_side(action: VirtualAction) -> Option<profile_data::PlayerSide> {
    match action {
        VirtualAction::p1_up
        | VirtualAction::p1_down
        | VirtualAction::p1_left
        | VirtualAction::p1_right
        | VirtualAction::p1_start
        | VirtualAction::p1_back
        | VirtualAction::p1_menu_up
        | VirtualAction::p1_menu_down
        | VirtualAction::p1_menu_left
        | VirtualAction::p1_menu_right
        | VirtualAction::p1_select
        | VirtualAction::p1_operator
        | VirtualAction::p1_restart
        | VirtualAction::p1_center => Some(profile_data::PlayerSide::P1),
        VirtualAction::p2_up
        | VirtualAction::p2_down
        | VirtualAction::p2_left
        | VirtualAction::p2_right
        | VirtualAction::p2_start
        | VirtualAction::p2_back
        | VirtualAction::p2_menu_up
        | VirtualAction::p2_menu_down
        | VirtualAction::p2_menu_left
        | VirtualAction::p2_menu_right
        | VirtualAction::p2_select
        | VirtualAction::p2_operator
        | VirtualAction::p2_restart
        | VirtualAction::p2_center => Some(profile_data::PlayerSide::P2),
        VirtualAction::p1_coin
        | VirtualAction::p2_coin
        | VirtualAction::system_fast_forward
        | VirtualAction::system_slow_down => None,
    }
}

#[inline(always)]
pub(super) const fn exit_code_action_dir(action: VirtualAction) -> Option<NavDirection> {
    match action {
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left => Some(NavDirection::Left),
        VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => Some(NavDirection::Right),
        _ => None,
    }
}

#[inline(always)]
pub(super) const fn reset_exit_code_on_non_lr_press(state: &mut State, ev: &InputEvent) {
    if ev.pressed
        && exit_code_action_dir(ev.action).is_none()
        && let Some(side) = input_side(ev.action)
    {
        state.exit_code.reset(side);
    }
}

#[inline(always)]
pub(super) const fn direct_lr_blocked_by_dedicated_menu(
    action: VirtualAction,
    only_dedicated_menu_buttons: bool,
) -> bool {
    only_dedicated_menu_buttons
        && matches!(
            action,
            VirtualAction::p1_left
                | VirtualAction::p1_right
                | VirtualAction::p2_left
                | VirtualAction::p2_right
        )
}

#[inline(always)]
pub(super) const fn modal_blocks_arrow(state: &State, action: VirtualAction) -> bool {
    screen_input::dedicated_blocks_arrow(action, state.policy.dedicated_menu_only)
}


pub(super) fn collapse_expanded_pack(state: &mut State, pack: Arc<str>) {
    debug!("Up+Down combo: Collapsing pack '{pack}'.");
    rebuild_displayed_entries(state);
    if let Some(new_sel) = state
        .entries
        .iter()
        .position(|entry| entry.section_key() == Some(pack.as_ref()))
    {
        state.selected_index = new_sel;
        state.prev_selected_index = new_sel;
        state.time_since_selection_change = 0.0;
        // Clear delayed chart-driven panels immediately on folder close.
        state.displayed_chart_p1 = None;
        state.displayed_chart_p2 = None;
    }
}

pub(super) fn close_open_section_one_level(state: &mut State) {
    if state.chance_lock_velocity.is_some() {
        return;
    }
    if let Some(pack) = state.expanded_pack_name.take() {
        collapse_expanded_pack(state, pack);
        return;
    }
    let Some(series) = state.expanded_series_name.take() else {
        return;
    };
    debug!("Up+Down combo: Collapsing series '{series}'.");
    rebuild_displayed_entries(state);
    if let Some(new_sel) = state.entries.iter().position(|entry| {
        matches!(
            entry,
            MusicWheelEntry::PackHeader {
                name,
                pack_key: None,
                parent_series: Some(_),
                ..
            } if name.as_ref() == series.as_ref()
        )
    }) {
        state.selected_index = new_sel;
        state.prev_selected_index = new_sel;
        state.time_since_selection_change = 0.0;
        state.displayed_chart_p1 = None;
        state.displayed_chart_p2 = None;
    }
}

/// Steps `side`'s chart selection to the adjacent playable chart (easier =
/// toward the top of the steps list) with the easier/harder sound, shared by
/// the double-tap Up/Down and Select+Left/Right paths. No-op on pack headers
/// or when no playable chart exists in that direction.
pub(super) fn step_difficulty_for_side(state: &mut State, side: profile_data::PlayerSide, easier: bool) {
    let play_style = state.session.play_style;
    match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Random(WheelRandomAction::Reveal)) => {
            let last = STANDARD_DIFFICULTY_COUNT - 1;
            let preferred = steps_index_for_side(
                play_style,
                side,
                state.preferred_difficulty_index,
                state.p2_preferred_difficulty_index,
            )
            .min(last);
            let next = if easier {
                preferred.saturating_sub(1)
            } else {
                (preferred + 1).min(last)
            };
            if next != preferred {
                set_steps_index_for_side(state, play_style, side, next);
                queue_difficulty_sound(state, easier);
            }
            return;
        }
        Some(MusicWheelEntry::Random(WheelRandomAction::Portal)) => prepare_portal_song(state),
        _ => {}
    }
    let Some(song) = focused_song(state) else {
        return;
    };
    let target_chart_type = play_style.chart_type();
    let list_len = song.steps_len(target_chart_type);
    let cur = steps_index_for_side(
        play_style,
        side,
        state.selected_steps_index,
        state.p2_selected_steps_index,
    )
    .min(list_len.saturating_sub(1));

    let mut new_idx = None;
    if easier {
        for i in (0..cur).rev() {
            if song.chart_for_steps_index(target_chart_type, i).is_some() {
                new_idx = Some(i);
                break;
            }
        }
    } else {
        for i in (cur + 1)..list_len {
            if song.chart_for_steps_index(target_chart_type, i).is_some() {
                new_idx = Some(i);
                break;
            }
        }
    }

    if let Some(new_idx) = new_idx {
        set_steps_index_for_side(state, play_style, side, new_idx);
        state.step_artist_cycle_base = state.session_elapsed;
        queue_difficulty_sound(state, easier);
    }
}

pub(super) fn queue_difficulty_sound(state: &mut State, easier: bool) {
    let cue = if easier {
        "assets/sounds/easier.ogg"
    } else {
        "assets/sounds/harder.ogg"
    };
    queue_sfx(state, cue);
}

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

pub(super) fn handle_pad_dir_event(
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

pub(super) fn handle_pad_dir_impl(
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

pub(super) fn handle_pad_dir_p2(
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

pub(super) fn handle_confirm_impl(state: &mut State) -> ThemeEffect {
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

pub(super) fn confirm_song(state: &mut State, song: Arc<SongData>) -> ThemeEffect {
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

/// Maps a raw keyboard press to a Select Music menu action using the
/// user-configurable shortcut keys. Only fires on the main music wheel
/// (sort menu and song search hidden), ignores key repeats, and yields to
/// any mapped player/menu input so wheel navigation keeps priority. The
/// Practice Mode shortcut additionally requires a song (not a pack header)
/// to be selected, mirroring the sort-menu availability rule.
pub(super) fn configurable_shortcut_action(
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

pub(super) fn handle_mute_hotkey(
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
pub(super) fn key_bound_to_player_input(key: &RawKeyboardEvent) -> bool {
    with_keymap(|km| keymap_has_player_input(km, key))
}

#[inline(always)]
pub(super) fn keymap_has_player_input(km: &Keymap, key: &RawKeyboardEvent) -> bool {
    km.raw_key_event_has_action(key, |action| !action.is_system())
}

#[inline(always)]
pub(super) const fn take_song_search_ignored_text(state: &mut State) -> bool {
    if !state.song_search_ignore_next_text {
        return false;
    }
    state.song_search_ignore_next_text = false;
    true
}

/// Keyboard input for the open overlay, which owns every key while visible.
/// Control keys arrive via `key`, typed characters via `text`.
pub(super) fn handle_song_search_raw_key(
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

pub(super) fn finish_raw_key_result(
    state: &mut State,
    result: ThemeInputResult,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let start_len = effects.len();
    append_pending_runtime(state, result.effect, effects);
    result.consumed || effects.len() != start_len
}

pub(super) fn handle_srpg_shop_raw_key(state: &mut State, key: Option<&RawKeyboardEvent>) -> bool {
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

pub(super) fn handle_raw_key_event_impl(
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

pub(super) fn handle_input_impl(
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

pub(super) fn process_smx_pad_profile_events(state: &mut State) {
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

pub(super) fn take_ready_song_reload_dirs(state: &mut State) -> Vec<PathBuf> {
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

pub(super) fn update_impl(state: &mut State, dt: f32, smx: &SmxAssignmentView) -> ThemeEffect {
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


pub(super) fn handle_song_delete_prompt_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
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
pub(super) fn begin_exit_prompt(state: &mut State) {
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


pub(super) fn handle_exit_prompt_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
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

