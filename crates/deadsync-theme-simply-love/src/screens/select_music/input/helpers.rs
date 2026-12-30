use super::super::*;

#[inline(always)]
pub(in crate::screens::select_music) fn music_wheel_settle_offset(state: &mut State, dt: f32) {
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
pub(in crate::screens::select_music) fn music_wheel_change(state: &mut State, dist: isize, sound: WheelChangeSound) {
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
pub(in crate::screens::select_music) fn music_wheel_update_hold_scroll(state: &mut State, dt: f32, dir: NavDirection) {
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
pub(in crate::screens::select_music) fn current_preview_path(state: &State) -> Option<&Path> {
    state
        .currently_playing_preview_song
        .as_deref()
        .and_then(|song| song.music_path.as_deref())
}

#[inline(always)]
pub(in crate::screens::select_music) fn clear_preview(state: &mut State) {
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
pub(in crate::screens::select_music) fn maybe_prewarm_replaygain_for_pack(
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
pub(in crate::screens::select_music) fn prepend_pending_effect(pending: Option<ThemeEffect>, next: ThemeEffect) -> ThemeEffect {
    match pending {
        Some(pending) => ThemeEffect::sequence(pending, next),
        None => next,
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn queue_audio(state: &mut State, request: AudioRequest) {
    state.pending_audio.push(request);
}

#[inline(always)]
pub(in crate::screens::select_music) fn queue_profile(state: &mut State, request: crate::SimplyLoveProfileRequest) {
    state.pending_profile.push(request);
}

pub(in crate::screens::select_music) fn set_session(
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

pub(in crate::screens::select_music) fn set_music_rate(state: &mut State, rate: f32) {
    state.session.music_rate = rate;
    queue_profile(state, crate::SimplyLoveProfileRequest::SetMusicRate(rate));
}

#[inline(always)]
pub(in crate::screens::select_music) fn queue_sfx(state: &mut State, path: &'static str) {
    queue_audio(state, AudioRequest::PlaySfx(path));
}

#[inline(always)]
pub(in crate::screens::select_music) fn queue_sync(state: &mut State, request: crate::SimplyLoveSyncRequest) {
    state.pending_sync.push(request);
}

#[inline(always)]
pub(in crate::screens::select_music) fn queue_hardware(state: &mut State, request: crate::SimplyLoveHardwareRequest) {
    state.pending_hardware.push(request);
}

#[inline(always)]
pub(in crate::screens::select_music) fn queue_online(state: &mut State, request: crate::SimplyLoveOnlineRequest) {
    state.pending_online.push(request);
}

pub(in crate::screens::select_music) fn queue_lobby_sounds(state: &mut State) {
    let sounds = lobby_overlay::take_pending_sounds(&mut state.lobby_overlay);
    for sound in sounds {
        queue_sfx(state, sound.asset_path());
    }
}

pub(in crate::screens::select_music) fn append_pending_runtime(state: &mut State, effect: ThemeEffect, effects: &mut Vec<ThemeEffect>) {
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
pub(in crate::screens::select_music) fn sync_preview_song(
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
pub(in crate::screens::select_music) fn clear_stale_preview(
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
pub(in crate::screens::select_music) fn preview_hotkey_allowed(state: &State) -> bool {
    state.song_launch_prompt == SongLaunchPrompt::Hidden
        && state.exit_prompt == ExitPromptState::None
        && !delayed_selection_updates_blocked(state)
}

#[inline(always)]
pub(in crate::screens::select_music) fn preview_mute_allowed(state: &State) -> bool {
    preview_hotkey_allowed(state)
        && state
            .lobby_session
            .wait_reason(local_lobby_players(state.session))
            .is_none()
}

#[inline(always)]
pub(in crate::screens::select_music) fn toggle_preview_mute(state: &mut State, resume_immediately: bool) {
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
pub(in crate::screens::select_music) const fn clear_menu_chord(state: &mut State) {
    state.menu_chord_mask = 0;
    state.menu_chord_left_pressed_at = None;
    state.menu_chord_right_pressed_at = None;
    state.wheel_nav_pressed = [[None; 2]; 2];
}

/// ITGmania excludes players holding Select when polling wheel directions.
/// Keep their physical holds so releasing Select can resume normal navigation.
pub(in crate::screens::select_music) fn sync_wheel_nav_chord(state: &mut State) {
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

pub(in crate::screens::select_music) fn resume_wheel_nav_hold(state: &mut State) {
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
pub(in crate::screens::select_music) fn logic_dt_duration(dt: f32) -> Duration {
    if dt.is_finite() && dt > 0.0 {
        Duration::from_secs_f32(dt)
    } else {
        Duration::ZERO
    }
}

#[inline(always)]
pub(in crate::screens::select_music) const fn clear_nav_hold(state: &mut State) {
    state.nav_key_held_direction = None;
    state.nav_key_held_elapsed = Duration::ZERO;
    state.fast_wheel_sound_elapsed = MUSIC_WHEEL_SOUND_INTERVAL;
}

#[inline(always)]
pub(in crate::screens::select_music) const fn start_nav_hold(state: &mut State, dir: NavDirection) {
    state.nav_key_held_direction = Some(dir);
    state.nav_key_held_elapsed = Duration::ZERO;
}

#[inline(always)]
pub(in crate::screens::select_music) fn nav_hold_started(state: &State) -> bool {
    state.nav_key_held_elapsed >= NAV_INITIAL_HOLD_DELAY
}

#[inline(always)]
pub(in crate::screens::select_music) fn advance_nav_hold(state: &mut State, dt: f32) -> bool {
    if state.nav_key_held_direction.is_none() {
        state.nav_key_held_elapsed = Duration::ZERO;
        return false;
    }
    state.nav_key_held_elapsed += logic_dt_duration(dt);
    nav_hold_started(state)
}

/// WheelBase plays per-item clicks at low speeds, and timer-driven 15 Hz
/// clicks during fast automatic scrolling. Discrete taps always click.
pub(in crate::screens::select_music) fn wheel_change_sound_due(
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

pub(in crate::screens::select_music) fn finish_favorite_toggle(state: &mut State, is_now_favorite: bool) {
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

pub(in crate::screens::select_music) fn toggle_favorite_for_selected_entry(state: &mut State, side: profile_data::PlayerSide) {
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
pub(in crate::screens::select_music) const fn clear_p1_ud_chord(state: &mut State) {
    state.chord_mask_p1 = 0;
    state.p1_chord_up_pressed_at = None;
    state.p1_chord_down_pressed_at = None;
}

#[inline(always)]
pub(in crate::screens::select_music) const fn clear_p2_ud_chord(state: &mut State) {
    state.chord_mask_p2 = 0;
    state.p2_chord_up_pressed_at = None;
    state.p2_chord_down_pressed_at = None;
}

#[inline(always)]
pub(in crate::screens::select_music) const fn clear_overlay_nav_hold(state: &mut State) {
    state.overlay_nav_held_direction = None;
    state.overlay_nav_held_since = None;
    state.overlay_nav_last_scrolled_at = None;
}

#[inline(always)]
pub(in crate::screens::select_music) fn start_overlay_nav_hold(state: &mut State, dir: NavDirection) {
    let now = Instant::now();
    state.overlay_nav_held_direction = Some(dir);
    state.overlay_nav_held_since = Some(now);
    state.overlay_nav_last_scrolled_at = Some(now);
}

#[inline(always)]
pub(in crate::screens::select_music) fn release_overlay_nav_hold(state: &mut State, dir: NavDirection) {
    if state.overlay_nav_held_direction == Some(dir) {
        clear_overlay_nav_hold(state);
    }
}

#[inline(always)]
pub(in crate::screens::select_music) const fn overlay_nav_delta(dir: NavDirection) -> isize {
    match dir {
        NavDirection::Left => -1,
        NavDirection::Right => 1,
    }
}

#[inline(always)]
pub(in crate::screens::select_music) const fn overlay_nav_dir(action: VirtualAction) -> Option<NavDirection> {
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
pub(in crate::screens::select_music) const fn overlay_ud_dir(action: VirtualAction) -> Option<NavDirection> {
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
pub(in crate::screens::select_music) const fn overlay_horizontal(action: VirtualAction) -> bool {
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
pub(in crate::screens::select_music) const fn wheel_lr_dir(dir: PadDir) -> Option<NavDirection> {
    match dir {
        PadDir::Left => Some(NavDirection::Left),
        PadDir::Right => Some(NavDirection::Right),
        _ => None,
    }
}

#[inline(always)]
pub(in crate::screens::select_music) const fn input_side(action: VirtualAction) -> Option<profile_data::PlayerSide> {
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
pub(in crate::screens::select_music) const fn exit_code_action_dir(action: VirtualAction) -> Option<NavDirection> {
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
pub(in crate::screens::select_music) const fn reset_exit_code_on_non_lr_press(state: &mut State, ev: &InputEvent) {
    if ev.pressed
        && exit_code_action_dir(ev.action).is_none()
        && let Some(side) = input_side(ev.action)
    {
        state.exit_code.reset(side);
    }
}

#[inline(always)]
pub(in crate::screens::select_music) const fn direct_lr_blocked_by_dedicated_menu(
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
pub(in crate::screens::select_music) const fn modal_blocks_arrow(state: &State, action: VirtualAction) -> bool {
    screen_input::dedicated_blocks_arrow(action, state.policy.dedicated_menu_only)
}


pub(in crate::screens::select_music) fn collapse_expanded_pack(state: &mut State, pack: Arc<str>) {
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

pub(in crate::screens::select_music) fn close_open_section_one_level(state: &mut State) {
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
pub(in crate::screens::select_music) fn step_difficulty_for_side(state: &mut State, side: profile_data::PlayerSide, easier: bool) {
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

pub(in crate::screens::select_music) fn queue_difficulty_sound(state: &mut State, easier: bool) {
    let cue = if easier {
        "assets/sounds/easier.ogg"
    } else {
        "assets/sounds/harder.ogg"
    };
    queue_sfx(state, cue);
}

