use super::*;

#[must_use]
pub fn init(init_view: SelectMusicInitView) -> State {
    let started = Instant::now();
    debug!("Preparing SelectMusic state...");
    let song_cache = &init_view.song_packs;

    let target_chart_type = init_view.session.play_style.chart_type();
    let total_packs = song_cache.len();
    let total_songs: usize = song_cache.iter().map(|p| p.songs.len()).sum();
    let interaction = init_view.policy.interaction;
    let new_pack_mode = interaction.new_pack_mode;
    let clear_new_packs_on_score = new_pack_mode == NewPackMode::HasScore;
    let joined_profile_ids = joined_local_profile_ids(init_view.session, &init_view.profiles);

    let mut all_entries = Vec::with_capacity(total_packs.saturating_add(total_songs));
    let mut scanned_pack_names = Vec::with_capacity(total_packs);
    let mut pack_total_seconds_by_index = vec![0.0_f64; total_packs];
    let pack_color_indices = song_group_color_indices(song_cache);
    let mut wheel_song_meta =
        FxHashMap::with_capacity_and_hasher(total_songs, deadlib_hash::FxBuildHasher::default());
    let mut scored_pack_names = FxHashSet::default();

    let last_played = init_view.last_played.clone();
    let max_diff_index = STANDARD_DIFFICULTY_COUNT.saturating_sub(1);
    let initial_diff_index = if max_diff_index == 0 {
        0
    } else {
        last_played.difficulty_index.min(max_diff_index)
    };

    let mut last_song_arc: Option<Arc<SongData>> = None;
    let mut last_pack_key: Option<Arc<str>> = None;
    let last_path = last_played.song_music_path.as_deref();

    let mut matched_packs = 0usize;
    let mut matched_songs = 0usize;

    // Filter and build entries in one pass
    for (i, pack) in song_cache.iter().enumerate() {
        let mut pack_key: Option<String> = None;
        let mut pack_header_index: Option<usize> = None;
        let mut pack_song_count = 0usize;
        let mut pack_total_seconds = 0.0_f64;
        let mut pack_has_cached_score = false;

        for song in &pack.songs {
            let mut has_target_chart_type = false;
            let mut has_edit = false;
            for chart in &song.charts {
                if !chart.chart_type.eq_ignore_ascii_case(target_chart_type) {
                    continue;
                }
                has_target_chart_type = true;
                if chart.difficulty.eq_ignore_ascii_case("edit") {
                    has_edit = true;
                    break;
                }
            }
            if !has_target_chart_type {
                continue;
            }
            let is_itl_unlock_pack = song_pack_and_dir_name(song)
                .is_some_and(|(pack_dir, _)| score_data::is_itl_unlocks_pack(pack_dir));
            wheel_song_meta.insert(
                Arc::as_ptr(song) as usize,
                music_wheel::wheel_song_meta(
                    song,
                    target_chart_type,
                    has_edit,
                    is_itl_unlock_pack,
                    pack.sync_pref,
                ),
            );
            if clear_new_packs_on_score
                && !pack_has_cached_score
                && song_has_cached_score(song, &init_view.history, init_view.session)
            {
                pack_has_cached_score = true;
            }

            let pack_key = pack_key.get_or_insert_with(|| {
                matched_packs += 1;
                let name = pack.name.clone();
                let key = pack.group_name.clone();
                all_entries.push(MusicWheelEntry::PackHeader {
                    name: Arc::from(name),
                    original_index: i,
                    banner_path: pack.banner_path.as_deref().map(Arc::from),
                    song_count: 0,
                    pack_key: Some(Arc::from(key.as_str())),
                    parent_series: None,
                });
                pack_header_index = Some(all_entries.len() - 1);
                key
            });

            pack_song_count += 1;
            matched_songs += 1;
            pack_total_seconds += f64::from(song_music_length(song));
            all_entries.push(MusicWheelEntry::Song(song.clone()));

            // Check for last played song
            if last_song_arc.is_none()
                && let Some(last_path) = last_path
                && song
                    .music_path
                    .as_ref()
                    .is_some_and(|p| p.to_string_lossy() == last_path)
            {
                last_song_arc = Some(song.clone());
                last_pack_key = Some(Arc::from(pack_key.as_str()));
            }
        }

        if let Some(key) = pack_key {
            write_header_song_count(&mut all_entries, pack_header_index, pack_song_count);
            // Compute cache for get_actors (HOT PATH OPTIMIZATION)
            if pack_has_cached_score {
                scored_pack_names.insert(key.clone());
            }
            scanned_pack_names.push(key);
            pack_total_seconds_by_index[i] = pack_total_seconds;
        }
    }

    let series_entries: Arc<[MusicWheelEntry]> = build_series_grouped_entries_from(
        &all_entries,
        song_cache.as_slice(),
        interaction.series_source,
    )
    .into();
    let title_entries = build_title_grouped_entries(&all_entries).into();
    let artist_entries = build_artist_grouped_entries(&all_entries).into();
    let genre_entries = build_genre_grouped_entries(&all_entries).into();
    let bpm_entries = build_bpm_grouped_entries(&all_entries).into();
    let length_entries = build_length_grouped_entries(&all_entries).into();
    let meter_entries = build_meter_grouped_entries(&all_entries, target_chart_type).into();
    let ranking_songs = songs_from_entries(&all_entries);
    let mut ranking = score_data::SongRankingIndex::new(&ranking_songs);
    ranking.prepare_song_order(song_title_cmp);
    let mut ranking_workspace = score_data::SongRankingWorkspace::default();
    let popularity_entries =
        build_popularity_grouped_entries(&ranking, &mut ranking_workspace, &init_view.history)
            .into();
    let recent_entries =
        build_recent_grouped_entries(&ranking, &mut ranking_workspace, &init_view.history).into();
    let top_grades_entries = build_top_grades_grouped_entries(
        &ranking,
        &mut ranking_workspace,
        target_chart_type,
        &init_view.history,
    )
    .into();

    // Per-player sort entries use shell-prepared history and side-specific grades.
    let p1_history =
        &init_view.history.sides[profile_data::player_side_index(profile_data::PlayerSide::P1)];
    let p2_history =
        &init_view.history.sides[profile_data::player_side_index(profile_data::PlayerSide::P2)];
    let popularity_p1_entries: Arc<[MusicWheelEntry]> = if p1_history.available {
        build_popularity_grouped_entries_for_profile(&ranking, &mut ranking_workspace, p1_history)
    } else {
        Vec::default()
    }
    .into();
    let popularity_p2_entries: Arc<[MusicWheelEntry]> = if p2_history.available {
        build_popularity_grouped_entries_for_profile(&ranking, &mut ranking_workspace, p2_history)
    } else {
        Vec::default()
    }
    .into();
    let recent_p1_entries: Arc<[MusicWheelEntry]> = if p1_history.available {
        build_recent_grouped_entries_for_profile(&ranking, &mut ranking_workspace, p1_history)
    } else {
        Vec::default()
    }
    .into();
    let recent_p2_entries: Arc<[MusicWheelEntry]> = if p2_history.available {
        build_recent_grouped_entries_for_profile(&ranking, &mut ranking_workspace, p2_history)
    } else {
        Vec::default()
    }
    .into();
    let top_grades_p1_entries = build_top_grades_grouped_entries_for_side(
        &ranking,
        &mut ranking_workspace,
        target_chart_type,
        p1_history,
    )
    .into();
    let top_grades_p2_entries = build_top_grades_grouped_entries_for_side(
        &ranking,
        &mut ranking_workspace,
        target_chart_type,
        p2_history,
    )
    .into();
    let joined_favorites_entries = build_favorites_view_entries(
        &all_entries,
        &series_entries,
        init_view.session,
        &init_view.favorites,
    )
    .into();
    let song_lookup = (!init_view.playlists.is_empty())
        .then(|| build_playlist_song_lookup(&all_entries, &init_view.song_scan_roots));
    let playlist_library = song_lookup.as_ref().map_or_else(Vec::new, |lookup| {
        build_playlist_library(&init_view.playlists, lookup)
    });

    let mut known_packs = init_view.known_packs;
    let (new_pack_names, pending_profile) = sync_new_pack_names(
        &joined_profile_ids,
        scanned_pack_names,
        &scored_pack_names,
        new_pack_mode,
        &init_view.profiles,
        &mut known_packs,
    );
    // ITGmania falls back to the first selectable song and opens its group.
    let initial_expanded_pack_name = last_pack_key.or_else(|| first_header_name(&all_entries));
    let initial_sort = WheelSortMode::from(interaction.initial_sort);
    let group_entries: Arc<[MusicWheelEntry]> = all_entries.into();
    let cached_sort_capacity = [
        &group_entries,
        &series_entries,
        &title_entries,
        &artist_entries,
        &genre_entries,
        &bpm_entries,
        &length_entries,
        &meter_entries,
        &popularity_entries,
        &recent_entries,
        &top_grades_entries,
        &popularity_p1_entries,
        &popularity_p2_entries,
        &recent_p1_entries,
        &recent_p2_entries,
        &top_grades_p1_entries,
        &top_grades_p2_entries,
        &joined_favorites_entries,
    ]
    .into_iter()
    .map(|entries| entries.len())
    .max()
    .unwrap_or(0);
    let folder_stats = FolderStatsCache::new(&group_entries);

    let mut state = State {
        all_entries: Arc::clone(&group_entries),
        wheel_sections: WheelSectionIndex::default(),
        series_entries,
        group_entries,
        folder_stats,
        title_entries,
        artist_entries,
        genre_entries,
        bpm_entries,
        length_entries,
        meter_entries,
        popularity_entries,
        recent_entries,
        top_grades_entries,
        popularity_p1_entries,
        popularity_p2_entries,
        recent_p1_entries,
        recent_p2_entries,
        top_grades_p1_entries,
        top_grades_p2_entries,
        joined_favorites_entries,
        playlist_entries: Arc::from([]),
        song_lookup,
        requests: requests::Requests::default(),
        playlist_library,
        playlist_views: init_view.playlists,
        history: init_view.history,
        active_playlist_id: None,
        entries: Vec::with_capacity(
            cached_sort_capacity + 2 * usize::from(interaction.show_random_entries),
        ),
        wheel_content_generation: next_wheel_content_generation(),
        selected_index: 0,
        selected_steps_index: initial_diff_index,
        preferred_difficulty_index: initial_diff_index,
        p2_selected_steps_index: initial_diff_index,
        p2_preferred_difficulty_index: initial_diff_index,
        active_color_index: color::DEFAULT_COLOR_INDEX,
        selection_animation_timer: 0.0,
        scorebox_cycle_clocks: Default::default(),
        scorebox_fetch_phase: Default::default(),
        wheel_offset_from_selection: 0.0,
        chance_lock_velocity: None,
        random_song_pool: None,
        portal_song: None,
        song_launch_prompt: SongLaunchPrompt::Hidden,
        exit_prompt: ExitPromptState::None,
        song_delete_prompt: None,
        reload_ui: None,
        song_search: select_music_menu::SongSearchState::Hidden,
        song_search_generation: 0,
        pending_search: Vec::new(),
        song_search_ignore_next_back_select: false,
        song_search_ignore_next_text: false,
        replay_overlay: select_music_menu::ReplayOverlayState::Hidden,
        lobby_overlay: lobby_overlay::OverlayState::Hidden,
        sync_overlay: SyncOverlayState::Hidden,
        pack_sync_overlay: crate::screens::pack_sync::OverlayState::Hidden,
        hard_tech_arena_enabled: false,
        hard_tech_arena_requested: false,
        test_input_overlay_visible: false,
        test_input_overlay: test_input::State::default(),
        pad_config_overlay_visible: false,
        pad_config_overlay: pad_config::State::default(),
        smx_applied: [None, None],
        smx_pads: std::array::from_fn(|_| SmxAssignmentPadView::default()),
        smx_pad_profile_events: Vec::new(),
        pad_config_intents: Vec::new(),
        pad_profiles: Default::default(),
        profile_picker: init_view.profile_picker,
        profile_switch_overlay: None,
        profile_switch_overlay_is_late_join: false,
        select_music_menu: select_music_menu::State::Hidden,
        leaderboard: select_music_menu::LeaderboardOverlayState::Hidden,
        downloads_overlay: select_music_menu::DownloadsOverlayState::Hidden,
        srpg_shop_overlay: select_music_menu::SrpgShopOverlayState::Hidden,
        sort_mode: WheelSortMode::Group,
        expanded_series_name: None,
        expanded_pack_name: initial_expanded_pack_name,
        last_replaygain_prewarmed_pack: None,
        pending_audio: Vec::new(),
        pending_profile,
        pending_sync: Vec::new(),
        pending_hardware: Vec::new(),
        pending_online: Vec::new(),
        bg: visual_style_bg::State::new(),
        labels: RefCell::new(SelectMusicLabels::load()),
        info_box_actor_cache: RefCell::new(InfoBoxActorCache::default()),
        panels: RefCell::default(),
        matrix_rating_cache: RefCell::new(MatrixRatingCache::default()),
        last_requested_banner_source: None,
        last_requested_cdtitle_source: None,
        last_requested_folder_stats_banner_source: None,
        last_requested_wheel_item_bg_paths: Vec::new(),
        wheel_item_bg_texture_keys: Vec::new(),
        wheel_item_bg_revision: 0,
        wheel_item_bg_layout: None,
        banner_high_quality_requested: false,
        cdtitle_spin_elapsed: 0.0,
        cdtitle_anim_elapsed: 0.0,
        current_banner_key: Arc::<str>::from("banner1.png"),
        current_cdtitle_key: None,
        last_requested_chart_hash: None,
        current_graph_mesh: None,
        current_graph_mesh_p2: None,
        displayed_chart_p1: None,
        displayed_chart_p2: None,
        last_requested_chart_hash_p2: None,
        last_refreshed_leaderboard_hash: None,
        last_refreshed_leaderboard_hash_p2: None,
        chord_mask_p1: 0,
        chord_mask_p2: 0,
        menu_chord_mask: 0,
        p1_chord_up_pressed_at: None,
        p1_chord_down_pressed_at: None,
        p2_chord_up_pressed_at: None,
        p2_chord_down_pressed_at: None,
        p1_select_held: false,
        p2_select_held: false,
        pattern_info: PatternInfoState::default(),
        menu_chord_left_pressed_at: None,
        menu_chord_right_pressed_at: None,
        wheel_nav_pressed: [[None; 2]; 2],
        exit_code: ExitCodeTracker::default(),
        favorite_code: crate::screens::favorite_code::FavoriteCodeTracker::default(),
        last_steps_nav_dir_p1: None,
        last_steps_nav_time_p1: None,
        last_steps_nav_dir_p2: None,
        last_steps_nav_time_p2: None,
        nav_key_held_direction: None,
        nav_key_held_elapsed: Duration::ZERO,
        fast_wheel_sound_elapsed: MUSIC_WHEEL_SOUND_INTERVAL,
        wheel_change_sound_handled: false,
        overlay_nav_held_direction: None,
        overlay_nav_held_since: None,
        overlay_nav_last_scrolled_at: None,
        srpg_tab_held: false,
        currently_playing_preview_song: None,
        currently_playing_preview_start_sec: None,
        currently_playing_preview_length_sec: None,
        audio_playback: deadsync_theme::views::AudioPlaybackView::default(),
        lobby_session: SelectMusicLobbySession::default(),
        lobby_hud_cache: RefCell::new(lobby_hud::LobbyHudCache::default()),
        arrow_bounce_offset: 0.0,
        policy: init_view.policy,
        session: init_view.session,
        profiles: init_view.profiles,
        last_played: init_view.last_played,
        favorites: init_view.favorites,
        known_packs,
        music_wheel: MusicWheelRuntimeView::default(),
        music_wheel_revision: 0,
        downloads: Vec::new(),
        srpg_shop_snapshot: Arc::default(),
        scoreboxes: Default::default(),
        scorebox_presentation: Default::default(),
        unlock_downloads_available: false,
        ready_song_reload_dirs: Vec::new(),
        sync_graph_mode: SyncGraphMode::PostKernelFingerprint,
        sync_graph_orientation: GraphOrientation::Vertical,
        sync_graph_origin: GraphOrigin::Bottom,
        sync_confidence_percent: 80,
        songs_root: init_view.songs_root,
        song_scan_roots: init_view.song_scan_roots,
        song_packs: init_view.song_packs,
        courses_root: init_view.courses_root,
        preview_music_muted: false,
        music_wheel_moved: false,
        session_elapsed: 0.0,
        gameplay_elapsed: 0.0,
        session_timer: timers::TimerText::default(),
        gameplay_timer: timers::TimerText::default(),
        heart_rate_view: heart_rate::HeartRateView::default(),
        prev_selected_index: 0,
        time_since_selection_change: 0.0,
        lobby_notice_text: None,
        lobby_notice_time_left: 0.0,
        step_artist_cycle_base: 0.0,
        cached_song: None,
        cached_bpm_timeline: BpmTimeline::default(),
        cached_chart_type: "",
        cached_steps_index_p1: usize::MAX,
        cached_steps_index_p2: usize::MAX,
        cached_chart_ix_p1: None,
        cached_chart_ix_p2: None,
        cached_edits: None,
        cached_standard_chart_ixs: [None; NUM_STANDARD_DIFFICULTIES],
        wheel_song_meta,
        pack_total_seconds_by_index,
        pack_color_indices,
        new_pack_names,
    };

    // Index on the worker: cleaning every title is the part of setup that grows
    // with the library, and this runs on the render thread. Drained on `update`.
    state
        .pending_search
        .push(crate::SimplyLoveSongSearchRequest::BuildIndex {
            entries: Arc::clone(&state.group_entries),
        });

    let rebuild_started = Instant::now();
    rebuild_displayed_entries(&mut state);

    // Restore selection
    let restored_last_song = if let Some(last_song) = last_song_arc {
        if let Some(idx) = song_entry_index(&state.entries, &last_song) {
            state.selected_index = idx;
            true
        } else {
            false
        }
    } else {
        false
    };

    if !restored_last_song && let Some(idx) = first_song_entry_index(&state.entries) {
        state.selected_index = idx;
    }

    apply_wheel_sort(&mut state, initial_sort);
    let rebuild_dur = rebuild_started.elapsed();
    let built_entries_len = state.all_entries.len();
    let displayed_entries_len = state.entries.len();

    if let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index).cloned() {
        let chart_hash = if restored_last_song {
            last_played.chart_hash.as_deref()
        } else {
            None
        };
        if apply_initial_steps_for_song(&mut state, song.as_ref(), target_chart_type, chart_hash) {
            state.prev_selected_index = state.selected_index;
            debug!(
                "SelectMusic state ready: chart_type={target_chart_type} matched {matched_songs} songs in {matched_packs}/{total_packs} packs ({} total songs), entries {built_entries_len}→{displayed_entries_len}, rebuild {:?}, total {:?}.",
                total_songs,
                rebuild_dur,
                started.elapsed()
            );
            return state;
        }
    }

    state.prev_selected_index = state.selected_index;
    debug!(
        "SelectMusic state ready: chart_type={target_chart_type} matched {matched_songs} songs in {matched_packs}/{total_packs} packs ({} total songs), entries {built_entries_len}→{displayed_entries_len}, rebuild {:?}, total {:?}.",
        total_songs,
        rebuild_dur,
        started.elapsed()
    );
    state
}

#[must_use]
pub fn init_placeholder() -> State {
    let session = SelectMusicSessionView::default();
    let last_played = SelectMusicLastPlayedView::default();
    let max_diff_index = STANDARD_DIFFICULTY_COUNT.saturating_sub(1);
    let initial_diff_index = if max_diff_index == 0 {
        0
    } else {
        last_played.difficulty_index.min(max_diff_index)
    };

    State {
        all_entries: Arc::from([]),
        wheel_sections: WheelSectionIndex::default(),
        series_entries: Arc::from([]),
        group_entries: Arc::from([]),
        folder_stats: FolderStatsCache::default(),
        title_entries: Arc::from([]),
        artist_entries: Arc::from([]),
        genre_entries: Arc::from([]),
        bpm_entries: Arc::from([]),
        length_entries: Arc::from([]),
        meter_entries: Arc::from([]),
        popularity_entries: Arc::from([]),
        recent_entries: Arc::from([]),
        top_grades_entries: Arc::from([]),
        popularity_p1_entries: Arc::from([]),
        popularity_p2_entries: Arc::from([]),
        recent_p1_entries: Arc::from([]),
        recent_p2_entries: Arc::from([]),
        top_grades_p1_entries: Arc::from([]),
        top_grades_p2_entries: Arc::from([]),
        joined_favorites_entries: Arc::from([]),
        playlist_entries: Arc::from([]),
        song_lookup: None,
        requests: requests::Requests::default(),
        playlist_library: Vec::new(),
        playlist_views: Vec::new(),
        history: SelectMusicHistoryView::default(),
        active_playlist_id: None,
        entries: Vec::new(),
        wheel_content_generation: next_wheel_content_generation(),
        selected_index: 0,
        selected_steps_index: initial_diff_index,
        preferred_difficulty_index: initial_diff_index,
        p2_selected_steps_index: initial_diff_index,
        p2_preferred_difficulty_index: initial_diff_index,
        active_color_index: color::DEFAULT_COLOR_INDEX,
        selection_animation_timer: 0.0,
        scorebox_cycle_clocks: Default::default(),
        scorebox_fetch_phase: Default::default(),
        wheel_offset_from_selection: 0.0,
        chance_lock_velocity: None,
        random_song_pool: None,
        portal_song: None,
        song_launch_prompt: SongLaunchPrompt::Hidden,
        exit_prompt: ExitPromptState::None,
        song_delete_prompt: None,
        reload_ui: None,
        song_search: select_music_menu::SongSearchState::Hidden,
        song_search_generation: 0,
        pending_search: Vec::new(),
        song_search_ignore_next_back_select: false,
        song_search_ignore_next_text: false,
        replay_overlay: select_music_menu::ReplayOverlayState::Hidden,
        lobby_overlay: lobby_overlay::OverlayState::Hidden,
        sync_overlay: SyncOverlayState::Hidden,
        pack_sync_overlay: crate::screens::pack_sync::OverlayState::Hidden,
        hard_tech_arena_enabled: false,
        hard_tech_arena_requested: false,
        test_input_overlay_visible: false,
        test_input_overlay: test_input::State::default(),
        pad_config_overlay_visible: false,
        pad_config_overlay: pad_config::State::default(),
        smx_applied: [None, None],
        smx_pads: std::array::from_fn(|_| SmxAssignmentPadView::default()),
        smx_pad_profile_events: Vec::new(),
        pad_config_intents: Vec::new(),
        pad_profiles: Default::default(),
        profile_picker: ProfilePickerView::default(),
        profile_switch_overlay: None,
        profile_switch_overlay_is_late_join: false,
        select_music_menu: select_music_menu::State::Hidden,
        leaderboard: select_music_menu::LeaderboardOverlayState::Hidden,
        downloads_overlay: select_music_menu::DownloadsOverlayState::Hidden,
        srpg_shop_overlay: select_music_menu::SrpgShopOverlayState::Hidden,
        sort_mode: WheelSortMode::Group,
        expanded_series_name: None,
        expanded_pack_name: None,
        last_replaygain_prewarmed_pack: None,
        pending_audio: Vec::new(),
        pending_profile: Vec::new(),
        pending_sync: Vec::new(),
        pending_hardware: Vec::new(),
        pending_online: Vec::new(),
        bg: visual_style_bg::State::new(),
        labels: RefCell::new(SelectMusicLabels::load()),
        info_box_actor_cache: RefCell::new(InfoBoxActorCache::default()),
        panels: RefCell::default(),
        matrix_rating_cache: RefCell::new(MatrixRatingCache::default()),
        last_requested_banner_source: None,
        last_requested_cdtitle_source: None,
        last_requested_folder_stats_banner_source: None,
        last_requested_wheel_item_bg_paths: Vec::new(),
        wheel_item_bg_texture_keys: Vec::new(),
        wheel_item_bg_revision: 0,
        wheel_item_bg_layout: None,
        banner_high_quality_requested: false,
        cdtitle_spin_elapsed: 0.0,
        cdtitle_anim_elapsed: 0.0,
        current_banner_key: Arc::<str>::from("banner1.png"),
        current_cdtitle_key: None,
        last_requested_chart_hash: None,
        current_graph_mesh: None,
        current_graph_mesh_p2: None,
        displayed_chart_p1: None,
        displayed_chart_p2: None,
        last_requested_chart_hash_p2: None,
        last_refreshed_leaderboard_hash: None,
        last_refreshed_leaderboard_hash_p2: None,
        chord_mask_p1: 0,
        chord_mask_p2: 0,
        menu_chord_mask: 0,
        p1_chord_up_pressed_at: None,
        p1_chord_down_pressed_at: None,
        p2_chord_up_pressed_at: None,
        p2_chord_down_pressed_at: None,
        p1_select_held: false,
        p2_select_held: false,
        pattern_info: PatternInfoState::default(),
        menu_chord_left_pressed_at: None,
        menu_chord_right_pressed_at: None,
        wheel_nav_pressed: [[None; 2]; 2],
        exit_code: ExitCodeTracker::default(),
        favorite_code: crate::screens::favorite_code::FavoriteCodeTracker::default(),
        last_steps_nav_dir_p1: None,
        last_steps_nav_time_p1: None,
        last_steps_nav_dir_p2: None,
        last_steps_nav_time_p2: None,
        nav_key_held_direction: None,
        nav_key_held_elapsed: Duration::ZERO,
        fast_wheel_sound_elapsed: MUSIC_WHEEL_SOUND_INTERVAL,
        wheel_change_sound_handled: false,
        overlay_nav_held_direction: None,
        overlay_nav_held_since: None,
        overlay_nav_last_scrolled_at: None,
        srpg_tab_held: false,
        currently_playing_preview_song: None,
        currently_playing_preview_start_sec: None,
        currently_playing_preview_length_sec: None,
        audio_playback: deadsync_theme::views::AudioPlaybackView::default(),
        lobby_session: SelectMusicLobbySession::default(),
        lobby_hud_cache: RefCell::new(lobby_hud::LobbyHudCache::default()),
        arrow_bounce_offset: 0.0,
        policy: SelectMusicPolicyView::default(),
        session,
        profiles: SelectMusicProfileView::default(),
        last_played,
        favorites: deadsync_profile::FavoriteSnapshot::default(),
        known_packs: deadsync_profile::KnownPackSnapshot::default(),
        music_wheel: MusicWheelRuntimeView::default(),
        music_wheel_revision: 0,
        downloads: Vec::new(),
        srpg_shop_snapshot: Arc::default(),
        scoreboxes: Default::default(),
        scorebox_presentation: Default::default(),
        unlock_downloads_available: false,
        ready_song_reload_dirs: Vec::new(),
        sync_graph_mode: SyncGraphMode::PostKernelFingerprint,
        sync_graph_orientation: GraphOrientation::Vertical,
        sync_graph_origin: GraphOrigin::Bottom,
        sync_confidence_percent: 80,
        songs_root: PathBuf::new(),
        song_scan_roots: Vec::new(),
        song_packs: Vec::new(),
        courses_root: PathBuf::new(),
        preview_music_muted: false,
        music_wheel_moved: false,
        session_elapsed: 0.0,
        gameplay_elapsed: 0.0,
        session_timer: timers::TimerText::default(),
        gameplay_timer: timers::TimerText::default(),
        heart_rate_view: heart_rate::HeartRateView::default(),
        prev_selected_index: 0,
        time_since_selection_change: 0.0,
        lobby_notice_text: None,
        lobby_notice_time_left: 0.0,
        step_artist_cycle_base: 0.0,
        cached_song: None,
        cached_bpm_timeline: BpmTimeline::default(),
        cached_chart_type: "",
        cached_steps_index_p1: usize::MAX,
        cached_steps_index_p2: usize::MAX,
        cached_chart_ix_p1: None,
        cached_chart_ix_p2: None,
        cached_edits: None,
        cached_standard_chart_ixs: [None; NUM_STANDARD_DIFFICULTIES],
        wheel_song_meta: FxHashMap::default(),
        pack_total_seconds_by_index: Vec::new(),
        pack_color_indices: Vec::new(),
        new_pack_names: FxHashSet::default(),
    }
}

pub(super) fn refresh_after_reload(state: &mut State, song_packs: Vec<SongPack>) {
    let selected_song = selected_song_arc(state);
    let selected_simfile_path = selected_song.as_ref().map(|song| song.simfile_path.clone());
    let selected_pack_key = if let Some(song) = selected_song.as_ref() {
        group_name_for_song(&state.entries, song)
    } else {
        match state.entries.get(state.selected_index) {
            Some(MusicWheelEntry::PackHeader {
                pack_key: Some(pack_key),
                ..
            }) => Some(Arc::clone(pack_key)),
            _ => None,
        }
    };
    let target_chart_type = state.session.play_style.chart_type();
    let selected_hash_p1 = selected_song
        .as_ref()
        .and_then(|song| song.chart_for_steps_index(target_chart_type, state.selected_steps_index))
        .map(|chart| chart.short_hash.clone());
    let selected_hash_p2 = selected_song
        .as_ref()
        .and_then(|song| {
            song.chart_for_steps_index(target_chart_type, state.p2_selected_steps_index)
        })
        .map(|chart| chart.short_hash.clone());

    let sort_mode = state.sort_mode;
    let active_playlist_id = state.active_playlist_id.clone();
    let expanded_series_name = state.expanded_series_name.clone();
    let expanded_pack_name = state.expanded_pack_name.clone();
    let active_color_index = state.active_color_index;
    let old_steps_index_p1 = state.selected_steps_index;
    let old_steps_index_p2 = state.p2_selected_steps_index;
    let session_elapsed = state.session_elapsed;
    let gameplay_elapsed = state.gameplay_elapsed;
    let preferred_difficulty_index = state.preferred_difficulty_index;
    let p2_preferred_difficulty_index = state.p2_preferred_difficulty_index;
    let pending_audio = std::mem::take(&mut state.pending_audio);
    let pending_profile = std::mem::take(&mut state.pending_profile);
    let audio_playback = state.audio_playback;
    let arrow_bounce_offset = state.arrow_bounce_offset;
    let policy = state.policy;
    let scoreboxes = state.scoreboxes.clone();
    let scorebox_presentation = state.scorebox_presentation.clone();
    let unlock_downloads_available = state.unlock_downloads_available;
    let ready_song_reload_dirs = std::mem::take(&mut state.ready_song_reload_dirs);
    // The worker and its channels outlive this rebuild, so the request counter
    // has to as well; restarting it at 0 would make in-flight results look
    // current again.
    let song_search_generation = state.song_search_generation;
    let init_view = SelectMusicInitView {
        songs_root: state.songs_root.clone(),
        song_scan_roots: state.song_scan_roots.clone(),
        courses_root: state.courses_root.clone(),
        song_packs,
        playlists: state.playlist_views.clone(),
        history: state.history.clone(),
        session: state.session,
        profiles: state.profiles.clone(),
        profile_picker: state.profile_picker.clone(),
        last_played: state.last_played.clone(),
        favorites: state.favorites.clone(),
        known_packs: state.known_packs.clone(),
        policy,
    };

    let mut refreshed = init(init_view);
    refreshed.active_color_index = active_color_index;
    refreshed.preferred_difficulty_index = preferred_difficulty_index;
    refreshed.p2_preferred_difficulty_index = p2_preferred_difficulty_index;
    sync_elapsed(&mut refreshed, session_elapsed, gameplay_elapsed);
    refreshed.active_playlist_id = active_playlist_id;
    refreshed.pending_audio = pending_audio;
    refreshed.pending_profile = pending_profile;
    refreshed.audio_playback = audio_playback;
    refreshed.arrow_bounce_offset = arrow_bounce_offset;
    refreshed.policy = policy;
    // The shell sends settings only when they change, not after a wheel rebuild.
    refreshed.sync_graph_mode = state.sync_graph_mode;
    refreshed.sync_graph_orientation = state.sync_graph_orientation;
    refreshed.sync_graph_origin = state.sync_graph_origin;
    refreshed.sync_confidence_percent = state.sync_confidence_percent;
    refreshed.scoreboxes = scoreboxes;
    refreshed.scorebox_presentation = scorebox_presentation;
    refreshed.scorebox_cycle_clocks = state.scorebox_cycle_clocks.clone();
    refreshed.scorebox_fetch_phase = state.scorebox_fetch_phase;
    refreshed.unlock_downloads_available = unlock_downloads_available;
    refreshed.ready_song_reload_dirs = ready_song_reload_dirs;
    refreshed.song_search_generation = song_search_generation;

    requests::carry_over(state, &mut refreshed);
    if sort_mode != refreshed.sort_mode {
        apply_wheel_sort(&mut refreshed, sort_mode);
    }

    // Preserve collapsed sections too; init otherwise reopens the last played pack.
    refreshed.expanded_series_name = expanded_series_name.filter(|expanded| {
        refreshed.all_entries.iter().any(|entry| {
            matches!(
                entry,
                MusicWheelEntry::PackHeader {
                    name,
                    pack_key: None,
                    parent_series: Some(_),
                    ..
                } if name.as_ref() == expanded.as_ref()
            )
        })
    });
    refreshed.expanded_pack_name = expanded_pack_name.filter(|expanded| {
        refreshed
            .all_entries
            .iter()
            .any(|entry| entry.section_key() == Some(expanded.as_ref()))
    });
    rebuild_displayed_entries(&mut refreshed);

    let mut restored = false;
    if let Some(simfile_path) = selected_simfile_path {
        if let Some(index) = refreshed.entries.iter().position(|entry| {
            matches!(entry, MusicWheelEntry::Song(song) if song.simfile_path == simfile_path)
        }) {
            refreshed.selected_index = index;
            restored = true;
        } else if let Some(pack_key) = selected_pack_key.as_ref()
            && refreshed.expanded_pack_name.as_deref() != Some(pack_key.as_ref())
            && refreshed
                .all_entries
                .iter()
                .any(|entry| entry.section_key() == Some(pack_key.as_ref()))
        {
            refreshed.expanded_pack_name = Some(pack_key.clone());
            rebuild_displayed_entries(&mut refreshed);
            if let Some(index) = refreshed.entries.iter().position(|entry| {
                matches!(entry, MusicWheelEntry::Song(song) if song.simfile_path == simfile_path)
            }) {
                refreshed.selected_index = index;
                restored = true;
            }
        }
    }

    if !restored
        && let Some(pack_key) = selected_pack_key
        && let Some(index) = refreshed
            .entries
            .iter()
            .position(|entry| entry.section_key() == Some(pack_key.as_ref()))
    {
        refreshed.selected_index = index;
    }

    refreshed.selected_index = refreshed
        .selected_index
        .min(refreshed.entries.len().saturating_sub(1));
    refreshed.prev_selected_index = refreshed.selected_index;
    refreshed.time_since_selection_change = 0.0;
    refreshed.wheel_offset_from_selection = 0.0;

    if let Some(MusicWheelEntry::Song(song)) = refreshed.entries.get(refreshed.selected_index) {
        let mut restored_p1 = false;
        if let Some(hash) = selected_hash_p1.as_deref()
            && let Some(index) = song.steps_index_for_chart_hash(target_chart_type, hash)
        {
            refreshed.selected_steps_index = index;
            if index < STANDARD_DIFFICULTY_COUNT {
                refreshed.preferred_difficulty_index = index;
            }
            restored_p1 = true;
        }
        if !restored_p1
            && song
                .chart_for_steps_index(target_chart_type, old_steps_index_p1)
                .is_some()
        {
            refreshed.selected_steps_index = old_steps_index_p1;
        } else if !restored_p1
            && let Some(index) =
                song.best_steps_index(target_chart_type, refreshed.preferred_difficulty_index)
        {
            refreshed.selected_steps_index = index;
        }

        let mut restored_p2 = false;
        if let Some(hash) = selected_hash_p2.as_deref()
            && let Some(index) = song.steps_index_for_chart_hash(target_chart_type, hash)
        {
            refreshed.p2_selected_steps_index = index;
            if index < STANDARD_DIFFICULTY_COUNT {
                refreshed.p2_preferred_difficulty_index = index;
            }
            restored_p2 = true;
        }
        if !restored_p2
            && song
                .chart_for_steps_index(target_chart_type, old_steps_index_p2)
                .is_some()
        {
            refreshed.p2_selected_steps_index = old_steps_index_p2;
        } else if !restored_p2
            && let Some(index) =
                song.best_steps_index(target_chart_type, refreshed.p2_preferred_difficulty_index)
        {
            refreshed.p2_selected_steps_index = index;
        }
    }

    trigger_immediate_refresh(&mut refreshed);
    *state = refreshed;
}

pub fn finish_song_deletion(state: &mut State, result: Result<Vec<SongPack>, String>) {
    match result {
        Ok(song_packs) => {
            state.song_delete_prompt = None;
            refresh_after_reload(state, song_packs);
        }
        Err(error) => {
            if let Some(prompt) = state.song_delete_prompt.as_mut() {
                prompt.pending = false;
                prompt.error = Some(
                    tr_fmt("SelectMusic", "SongDeletionFailed", &[("error", &error)]).to_string(),
                );
            }
        }
    }
}

pub(super) fn refresh_after_style_switch(state: &mut State) {
    let sort_mode = state.sort_mode;
    let active_playlist_id = state.active_playlist_id.clone();
    let active_color_index = state.active_color_index;
    let session_elapsed = state.session_elapsed;
    let gameplay_elapsed = state.gameplay_elapsed;
    let pending_audio = std::mem::take(&mut state.pending_audio);
    let pending_profile = std::mem::take(&mut state.pending_profile);
    let audio_playback = state.audio_playback;
    let arrow_bounce_offset = state.arrow_bounce_offset;
    let policy = state.policy;
    let scoreboxes = state.scoreboxes.clone();
    let scorebox_presentation = state.scorebox_presentation.clone();
    let unlock_downloads_available = state.unlock_downloads_available;
    let ready_song_reload_dirs = std::mem::take(&mut state.ready_song_reload_dirs);
    // The worker and its channels outlive this rebuild, so the request counter
    // has to as well; restarting it at 0 would make in-flight results look
    // current again.
    let song_search_generation = state.song_search_generation;
    let song_packs = std::mem::take(&mut state.song_packs);
    let init_view = SelectMusicInitView {
        songs_root: state.songs_root.clone(),
        song_scan_roots: state.song_scan_roots.clone(),
        courses_root: state.courses_root.clone(),
        song_packs,
        playlists: state.playlist_views.clone(),
        history: state.history.clone(),
        session: state.session,
        profiles: state.profiles.clone(),
        profile_picker: state.profile_picker.clone(),
        last_played: state.last_played.clone(),
        favorites: state.favorites.clone(),
        known_packs: state.known_packs.clone(),
        policy,
    };

    let mut refreshed = init(init_view);
    refreshed.active_color_index = active_color_index;
    refreshed.active_playlist_id = active_playlist_id;
    sync_elapsed(&mut refreshed, session_elapsed, gameplay_elapsed);
    refreshed.pending_audio = pending_audio;
    refreshed.pending_profile = pending_profile;
    refreshed.audio_playback = audio_playback;
    refreshed.arrow_bounce_offset = arrow_bounce_offset;
    refreshed.policy = policy;
    refreshed.sync_graph_mode = state.sync_graph_mode;
    refreshed.sync_graph_orientation = state.sync_graph_orientation;
    refreshed.sync_graph_origin = state.sync_graph_origin;
    refreshed.sync_confidence_percent = state.sync_confidence_percent;
    refreshed.scoreboxes = scoreboxes;
    refreshed.scorebox_presentation = scorebox_presentation;
    refreshed.scorebox_cycle_clocks = state.scorebox_cycle_clocks.clone();
    refreshed.scorebox_fetch_phase = state.scorebox_fetch_phase;
    refreshed.unlock_downloads_available = unlock_downloads_available;
    refreshed.ready_song_reload_dirs = ready_song_reload_dirs;
    refreshed.song_search_generation = song_search_generation;

    requests::carry_over(state, &mut refreshed);
    if sort_mode != refreshed.sort_mode {
        apply_wheel_sort(&mut refreshed, sort_mode);
    }

    trigger_immediate_refresh(&mut refreshed);
    *state = refreshed;
}

