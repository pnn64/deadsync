use super::super::*;

pub(in crate::screens::select_music) fn open_song_search(state: &mut State) {
    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.song_search = select_music_menu::begin_song_search();
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.chart_type = state.session.play_style.chart_type();
    }
    rebuild_song_search_matches(state);
    state.song_search_ignore_next_text = false;
}

/// Queue an off-thread re-rank. The overlay keeps its previous matches until
/// [`apply_song_search_result`] lands, but the highlight resets now so it can
/// never point at a stale row.
pub(in crate::screens::select_music) fn rebuild_song_search_matches(state: &mut State) {
    let select_music_menu::SongSearchState::Open(open) = &state.song_search else {
        return;
    };
    let query = open.query.clone();
    let scope = open.scope;
    let chart_type = open.chart_type;

    state.song_search_generation = state.song_search_generation.wrapping_add(1);
    let generation = state.song_search_generation;

    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.request_generation = generation;
        open.selected_index = 0;
    }

    state
        .pending_search
        .push(crate::SimplyLoveSongSearchRequest::Rank {
            generation,
            query,
            scope,
            chart_type,
        });
}

/// Apply a ranking result, discarding it if a newer request superseded it.
pub fn apply_song_search_result(state: &mut State, result: crate::SimplyLoveSongSearchResult) {
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search
        && result.generation == open.request_generation
    {
        open.matches = result.matches;
        open.matches_generation = result.generation;
        open.has_result = true;
        let shown = select_music_menu::song_search_shown(open);
        open.selected_index = open.selected_index.min(shown.saturating_sub(1));
    }
}

/// Toggle the search scope (Songs ⇄ Packs) and re-rank, keeping the typed query.
pub(in crate::screens::select_music) fn toggle_song_search_scope(state: &mut State) {
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.scope = open.scope.toggled();
    }
    rebuild_song_search_matches(state);
}

/// Accept the ghost completion (Tab / →). No-op when none is offered.
pub(in crate::screens::select_music) fn accept_song_search_ghost(state: &mut State) {
    let accepted = match &state.song_search {
        select_music_menu::SongSearchState::Open(open) => {
            select_music_menu::song_search_completion(open).map(|c| c.accepted)
        }
        _ => None,
    };
    let Some(accepted) = accepted else {
        return;
    };
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.query = accepted;
    }
    rebuild_song_search_matches(state);
}

/// Jump the wheel to the focused result and close the overlay.
pub(in crate::screens::select_music) fn commit_song_search(state: &mut State) {
    let pick = match &state.song_search {
        select_music_menu::SongSearchState::Open(open) => {
            // While a re-rank is in flight the list still belongs to the older
            // query. Committing it would jump somewhere the user never saw for
            // what they typed, and the reload it triggers is not undoable, so
            // wait for the result instead. An empty list has nothing to
            // mis-commit, so Enter still just closes.
            if open.matches_generation != open.request_generation && !open.matches.is_empty() {
                return;
            }
            select_music_menu::song_search_focused_match(open).cloned()
        }
        _ => None,
    };
    close_song_search(state);
    match pick {
        Some(select_music_menu::SongSearchMatch::Song { candidate, .. }) => {
            let song = candidate.song;
            focus_song_from_search(state, &song);
            let song_packs = std::mem::take(&mut state.song_packs);
            refresh_after_reload(state, song_packs);
        }
        Some(select_music_menu::SongSearchMatch::Pack { name, .. }) => {
            focus_pack_from_search(state, &name);
            let song_packs = std::mem::take(&mut state.song_packs);
            refresh_after_reload(state, song_packs);
        }
        None => {}
    }
}

pub(in crate::screens::select_music) fn active_profile_choices(state: &State) -> [profile_data::ActiveProfile; 2] {
    std::array::from_fn(|idx| match &state.profiles.local_profile_ids[idx] {
        Some(id) => profile_data::ActiveProfile::Local { id: id.to_string() },
        None => profile_data::ActiveProfile::Guest,
    })
}

pub(in crate::screens::select_music) fn show_profile_switch_overlay(state: &mut State) {
    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;

    let mut overlay =
        profile_boxes::init_active(state.profile_picker.clone(), active_profile_choices(state));
    overlay.active_color_index = state.active_color_index;
    profile_boxes::set_fast_switch(&mut overlay, true);
    profile_boxes::set_joined(
        &mut overlay,
        state.session.side_joined(profile_data::PlayerSide::P1),
        state.session.side_joined(profile_data::PlayerSide::P2),
    );
    state.profile_switch_overlay = Some(overlay);
    state.profile_switch_overlay_is_late_join = false;
}

/// Open the profile-select overlay for a player who pressed Start mid-set to
/// late-join the session. The already-joined player is pre-readied with their
/// current profile; only `joining_side` needs to pick a profile. If the
/// joining player cancels, `handle_profile_switch_overlay_input` will revert
/// the late-join via `cancel_late_join_profile_overlay`.
pub fn open_late_join_profile_overlay(
    state: &mut State,
    joining_side: profile_data::PlayerSide,
    effects: &mut Vec<ThemeEffect>,
) {
    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;

    let mut overlay = profile_boxes::init_late_join(
        state.profile_picker.clone(),
        joining_side,
        active_profile_choices(state),
    );
    overlay.active_color_index = state.active_color_index;
    profile_boxes::set_fast_switch(&mut overlay, true);
    profile_boxes::enter_late_join(&mut overlay, joining_side);
    state.profile_switch_overlay = Some(overlay);
    state.profile_switch_overlay_is_late_join = true;
    append_pending_runtime(state, ThemeEffect::None, effects);
}

#[inline(always)]
pub(in crate::screens::select_music) fn restore_select_music_menu_after_profile_overlay(state: &mut State) {
    state.select_music_menu = select_music_menu::State::Visible(select_music_menu::open());
    rebuild_select_music_menu(state);
    clear_overlay_nav_hold(state);
}

#[inline(always)]
pub(in crate::screens::select_music) fn close_song_search(state: &mut State) {
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.song_search_ignore_next_text = false;
    clear_overlay_nav_hold(state);
}

#[inline(always)]
pub(in crate::screens::select_music) fn cancel_song_search(state: &mut State) {
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.song_search_ignore_next_text = false;
    clear_overlay_nav_hold(state);
    state.song_search_ignore_next_back_select = true;
}

pub(in crate::screens::select_music) fn focus_pack_from_search(state: &mut State, pack_name: &Arc<str>) {
    if state.sort_mode != WheelSortMode::Group {
        apply_wheel_sort(state, WheelSortMode::Group);
    }
    state.expanded_series_name = None;
    state.expanded_pack_name = Some(Arc::clone(pack_name));
    rebuild_displayed_entries(state);
    if let Some(index) = state.entries.iter().position(|entry| {
        matches!(entry, MusicWheelEntry::PackHeader { name, pack_key: Some(_), .. } if name.as_ref() == pack_name.as_ref())
    }) {
        state.selected_index = index;
    } else {
        state.selected_index = state
            .selected_index
            .min(state.entries.len().saturating_sub(1));
    }
    state.time_since_selection_change = 0.0;
    state.wheel_offset_from_selection = 0.0;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;
}

pub(in crate::screens::select_music) fn focus_song_from_search(state: &mut State, song: &Arc<SongData>) {
    if let Some(index) = song_entry_index(&state.entries, song) {
        focus_wheel_index(state, index);
        return;
    }

    if let Some(group_name) = group_name_for_song(&state.all_entries, song) {
        state.expanded_series_name = series_name_for_song(&state.all_entries, song);
        state.expanded_pack_name = Some(group_name);
        rebuild_displayed_entries(state);
        if let Some(index) = song_entry_index(&state.entries, song) {
            focus_wheel_index(state, index);
            return;
        }
    }

    if state.sort_mode != WheelSortMode::Group {
        apply_wheel_sort(state, WheelSortMode::Group);
    }
    if let Some(group_name) = group_name_for_song(&state.group_entries, song) {
        state.expanded_pack_name = Some(group_name);
        rebuild_displayed_entries(state);
    }
    let index = song_entry_index(&state.entries, song)
        .unwrap_or_else(|| state.selected_index.min(state.entries.len().saturating_sub(1)));
    focus_wheel_index(state, index);
}

/// Put the wheel on `index` of the displayed entries at once, without a
/// scroll, and drop media requested for the previous selection.
pub(in crate::screens::select_music) fn focus_wheel_index(state: &mut State, index: usize) {
    state.selected_index = index;
    state.time_since_selection_change = 0.0;
    state.wheel_offset_from_selection = 0.0;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;
}

pub(in crate::screens::select_music) fn begin_reload_ui(state: &mut State) -> bool {
    if state.reload_ui.is_some() {
        return false;
    }

    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;
    state.music_wheel_moved = false;

    state.reload_ui = Some(ReloadUiState::new());
    true
}

pub(in crate::screens::select_music) fn start_reload_songs_and_courses(state: &mut State) -> ThemeEffect {
    if !begin_reload_ui(state) {
        return ThemeEffect::None;
    }
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
        crate::SimplyLoveContentRequest::ReloadLibrary {
            songs_root: state.songs_root.clone(),
            courses_root: state.courses_root.clone(),
        },
    ))
}

pub(in crate::screens::select_music) fn start_reload_song_dirs(state: &mut State, pack_dirs: Vec<PathBuf>) -> ThemeEffect {
    if !begin_reload_ui(state) {
        return ThemeEffect::None;
    }
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
        crate::SimplyLoveContentRequest::ReloadSongDirs {
            songs_root: state.songs_root.clone(),
            pack_dirs,
        },
    ))
}

pub fn sync_reload_events(
    state: &mut State,
    events: impl IntoIterator<Item = ContentReloadEvent>,
) {
    let Some(reload) = state.reload_ui.as_mut() else {
        return;
    };
    for event in events {
        match event {
            ContentReloadEvent::Phase(phase) => {
                reload.set_phase(phase);
                reload.line2.clear();
                reload.line3.clear();
            }
            ContentReloadEvent::Song {
                done,
                total,
                pack,
                song,
            } => {
                reload.set_phase(ContentReloadPhase::Songs);
                reload.songs_done = done;
                reload.songs_total = total;
                reload.line2 = pack;
                reload.line3 = song;
            }
            ContentReloadEvent::Course {
                done,
                total,
                group,
                course,
            } => {
                reload.set_phase(ContentReloadPhase::Courses);
                reload.courses_done = done;
                reload.courses_total = total;
                reload.line2 = group;
                reload.line3 = course;
            }
            ContentReloadEvent::ReplayGain {
                done,
                total,
                line2,
                line3,
            } => {
                reload.set_phase(ContentReloadPhase::ReplayGain);
                reload.replaygain_done = done;
                reload.replaygain_total = total;
                reload.line2 = line2;
                reload.line3 = line3;
            }
            ContentReloadEvent::Artwork { .. }
            | ContentReloadEvent::Noteskins { .. } => {}
            ContentReloadEvent::Finished { song_packs } => {
                reload.done = true;
                reload.song_packs = Some(song_packs);
            }
        }
    }
}


pub(in crate::screens::select_music) fn select_music_menu_move(state: &mut State, delta: isize) -> bool {
    if !move_select_music_menu(state, delta) {
        return false;
    }
    queue_sfx(state, "assets/sounds/change.ogg");
    true
}

pub(in crate::screens::select_music) fn srpg_shop_move(state: &mut State, delta: isize) -> bool {
    if !select_music_menu::move_srpg_shop_selection(
        &mut state.srpg_shop_overlay,
        &state.srpg_shop_snapshot,
        delta,
    ) {
        return false;
    }
    queue_sfx(state, "assets/sounds/change.ogg");
    true
}

pub(in crate::screens::select_music) fn srpg_shop_page(state: &mut State, direction: isize) -> bool {
    if !select_music_menu::page_srpg_shop_selection(
        &mut state.srpg_shop_overlay,
        &state.srpg_shop_snapshot,
        direction,
    ) {
        return false;
    }
    queue_sfx(state, "assets/sounds/change.ogg");
    true
}

pub(in crate::screens::select_music) fn update_overlay_nav_hold(state: &mut State) {
    let Some(dir) = state.overlay_nav_held_direction else {
        return;
    };
    let Some(held_since) = state.overlay_nav_held_since else {
        clear_overlay_nav_hold(state);
        return;
    };
    let Some(last_at) = state.overlay_nav_last_scrolled_at else {
        clear_overlay_nav_hold(state);
        return;
    };

    let overlay_active = state.select_music_menu.is_visible()
        || srpg_shop_overlay_visible(state)
        || state.song_search.is_open();
    if !overlay_active {
        clear_overlay_nav_hold(state);
        return;
    }

    let accelerated = state.srpg_tab_held && srpg_shop_overlay_visible(state);
    let hold_delay = if accelerated {
        OVERLAY_NAV_INITIAL_HOLD_DELAY / SRPG_TAB_SCROLL_DIVISOR
    } else {
        OVERLAY_NAV_INITIAL_HOLD_DELAY
    };
    let repeat_interval = if accelerated {
        OVERLAY_NAV_REPEAT_SCROLL_INTERVAL / SRPG_TAB_SCROLL_DIVISOR
    } else {
        OVERLAY_NAV_REPEAT_SCROLL_INTERVAL
    };
    let now = Instant::now();
    if now.duration_since(held_since) < hold_delay || now.duration_since(last_at) < repeat_interval
    {
        return;
    }

    let moved = if srpg_shop_overlay_visible(state) {
        srpg_shop_move(state, overlay_nav_delta(dir))
    } else if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        select_music_menu::song_search_move(open, overlay_nav_delta(dir))
    } else {
        select_music_menu_move(state, overlay_nav_delta(dir))
    };
    if moved {
        state.overlay_nav_last_scrolled_at = Some(now);
    }
}

#[inline(always)]
pub(in crate::screens::select_music) const fn steps_index_for_side(
    play_style: profile_data::PlayStyle,
    side: profile_data::PlayerSide,
    selected_steps_index: usize,
    p2_selected_steps_index: usize,
) -> usize {
    match (play_style, side) {
        (
            profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine,
            profile_data::PlayerSide::P2,
        ) => p2_selected_steps_index,
        _ => selected_steps_index,
    }
}

pub(in crate::screens::select_music) const fn set_steps_index_for_side(
    state: &mut State,
    play_style: profile_data::PlayStyle,
    side: profile_data::PlayerSide,
    steps_index: usize,
) {
    if matches!(
        (play_style, side),
        (
            profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
                | profile_data::PlayStyle::Couple
                | profile_data::PlayStyle::PumpCouple
                | profile_data::PlayStyle::Routine
                | profile_data::PlayStyle::PumpRoutine,
            profile_data::PlayerSide::P2
        )
    ) {
        state.p2_selected_steps_index = steps_index;
        if steps_index < STANDARD_DIFFICULTY_COUNT {
            state.p2_preferred_difficulty_index = steps_index;
        }
    } else {
        state.selected_steps_index = steps_index;
        if steps_index < STANDARD_DIFFICULTY_COUNT {
            state.preferred_difficulty_index = steps_index;
        }
    }
}

pub const fn arena_joined_sides(state: &State) -> [bool; 2] {
    state.session.joined
}

pub fn hard_tech_arena_selection(
    state: &State,
    cmod: [bool; 2],
) -> Option<(bool, [Option<u32>; 2])> {
    use deadsync_score::hard_tech_arena::{PACK, cmod_penalty};
    if !preview_hotkey_allowed(state) {
        return None;
    }
    let Some(song) = focused_song(state)
        .filter(|song| deadsync_simfile::event_intro::song_pack_group(song) == Some(PACK))
    else {
        return Some((false, [None; 2]));
    };
    let penalties = std::array::from_fn(|i| {
        if !cmod[i] {
            return None;
        }
        let hash = selected_chart_hash(state, song, profile_data::player_side_for_index(i))?;
        cmod_penalty(hash)
    });
    Some((true, penalties))
}

pub(in crate::screens::select_music) fn selected_chart_hash_for_side(
    state: &State,
    song: &SongData,
    side: profile_data::PlayerSide,
) -> Option<String> {
    selected_chart_hash(state, song, side).map(str::to_owned)
}

pub(in crate::screens::select_music) fn selected_chart_hash<'a>(
    state: &State,
    song: &'a SongData,
    side: profile_data::PlayerSide,
) -> Option<&'a str> {
    let target_chart_type = state.session.play_style.chart_type();
    let steps_index = steps_index_for_side(
        state.session.play_style,
        side,
        state.selected_steps_index,
        state.p2_selected_steps_index,
    );
    song.chart_for_steps_index(target_chart_type, steps_index)
        .map(|c| c.short_hash.as_str())
}

pub(in crate::screens::select_music) fn show_leaderboard_overlay(state: &mut State) {
    let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index) else {
        return;
    };

    let chart_hash_p1 = selected_chart_hash_for_side(state, song, profile_data::PlayerSide::P1);
    let chart_hash_p2 = selected_chart_hash_for_side(state, song, profile_data::PlayerSide::P2);
    if let Some(overlay) = select_music_menu::show_leaderboard_overlay(
        chart_hash_p1,
        chart_hash_p2,
        state.scoreboxes.clone(),
    ) {
        state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
        state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
        state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
        state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
        state.sync_overlay = SyncOverlayState::Hidden;
        pack_sync::hide_overlay(state);
        state.profile_switch_overlay = None;
        hide_test_input_overlay(state);
        state.leaderboard = overlay;
        clear_preview(state);
    }
}

pub(in crate::screens::select_music) fn show_downloads_overlay(state: &mut State) {
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    state.downloads_overlay = select_music_menu::show_downloads_overlay();
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    clear_preview(state);
}

pub(in crate::screens::select_music) fn show_srpg_shop_overlay(state: &mut State, side: profile_data::PlayerSide) {
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    state.srpg_tab_held = false;
    state.srpg_shop_overlay = select_music_menu::show_srpg_shop_overlay(side);
    queue_online(
        state,
        crate::SimplyLoveOnlineRequest::RefreshSrpgShop { side },
    );
    clear_preview(state);
}

pub(in crate::screens::select_music) fn show_replay_overlay(state: &mut State) {
    if !state.policy.replays {
        return;
    }
    let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index) else {
        return;
    };
    let side = state.session.player_side;
    let Some(chart_hash) = selected_chart_hash_for_side(state, song, side) else {
        return;
    };
    if chart_hash.trim().is_empty() {
        return;
    }
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    queue_online(
        state,
        crate::SimplyLoveOnlineRequest::LoadMachineReplays {
            chart_hash,
            max_entries: select_music_menu::REPLAY_MAX_ENTRIES,
        },
    );
    clear_preview(state);
}

pub fn sync_machine_replays(state: &mut State, entries: Vec<score_data::MachineReplayEntry>) {
    state.replay_overlay = select_music_menu::begin_replay_overlay(entries);
}

