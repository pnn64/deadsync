use super::*;
use deadsync_chart::{ArrowStats, ChartData, SongData, StaminaCounts, TechCounts};
use deadsync_theme_simply_love::screens::evaluation;

#[test]
fn screen_step_follows_transition_gate() {
    assert_eq!(
        frame_screen_step_plan(FrameScreenStepContext {
            current_screen: CurrentScreen::SelectMusic,
            transition_step_screen: false,
            gameplay_offset_prompt_active: false,
        }),
        FrameScreenStepPlan { step_screen: false }
    );
    assert_eq!(
        frame_screen_step_plan(FrameScreenStepContext {
            current_screen: CurrentScreen::SelectMusic,
            transition_step_screen: true,
            gameplay_offset_prompt_active: false,
        }),
        FrameScreenStepPlan { step_screen: true }
    );
}

#[test]
fn gameplay_offset_prompt_blocks_only_gameplay_screen_step() {
    assert_eq!(
        frame_screen_step_plan(FrameScreenStepContext {
            current_screen: CurrentScreen::Gameplay,
            transition_step_screen: true,
            gameplay_offset_prompt_active: true,
        }),
        FrameScreenStepPlan { step_screen: false }
    );
    assert_eq!(
        frame_screen_step_plan(FrameScreenStepContext {
            current_screen: CurrentScreen::Evaluation,
            transition_step_screen: true,
            gameplay_offset_prompt_active: true,
        }),
        FrameScreenStepPlan { step_screen: true }
    );
}

#[test]
fn select_music_frame_holds_only_after_entry_request_until_preload_ready() {
    assert!(holds_select_music_frame(
        CurrentScreen::SelectMusic,
        true,
        false
    ));
    assert!(!holds_select_music_frame(
        CurrentScreen::SelectMusic,
        false,
        false
    ));
    assert!(!holds_select_music_frame(
        CurrentScreen::SelectMusic,
        true,
        true
    ));
    assert!(!holds_select_music_frame(
        CurrentScreen::Gameplay,
        true,
        false
    ));
}

#[test]
fn pack_save_marks_only_written_outcomes_applied() {
    let outcome = |name: &str, status| sync_offset::SongOffsetSaveOutcome {
        simfile_path: PathBuf::from(name),
        delta_seconds: 0.001,
        changed_tags: usize::from(matches!(
            &status,
            sync_offset::SongOffsetSaveStatus::Saved
                | sync_offset::SongOffsetSaveStatus::CacheRefreshFailed(_)
        )),
        status,
    };
    let summary = sync_offset::SongOffsetSaveSummary {
        outcomes: vec![
            outcome("saved.ssc", sync_offset::SongOffsetSaveStatus::Saved),
            outcome(
                "readonly.ssc",
                sync_offset::SongOffsetSaveStatus::SkippedReadOnly,
            ),
            outcome(
                "failed.ssc",
                sync_offset::SongOffsetSaveStatus::WriteFailed("test".to_string()),
            ),
            outcome(
                "reload-failed.ssc",
                sync_offset::SongOffsetSaveStatus::CacheRefreshFailed("test".to_string()),
            ),
        ],
        ..sync_offset::SongOffsetSaveSummary::default()
    };

    let written = written_song_offset_changes(&summary);
    assert_eq!(written.len(), 2);
    assert_eq!(written[0].simfile_path, Path::new("saved.ssc"));
    assert_eq!(written[1].simfile_path, Path::new("reload-failed.ssc"));
}

#[test]
fn options_restores_main_row_only_from_standalone_main_list_children() {
    for from_main in [false, true] {
        for screen in [CurrentScreen::ManageLocalProfiles, CurrentScreen::Credits] {
            assert!(options_entry_restores_main_selection(screen, from_main));
        }
        for screen in [CurrentScreen::Mappings, CurrentScreen::Input] {
            assert_eq!(
                options_entry_restores_main_selection(screen, from_main),
                from_main,
            );
        }
        for screen in [
            CurrentScreen::Menu,
            CurrentScreen::ConfigurePads,
            CurrentScreen::TestLights,
            CurrentScreen::SmxAssignPads,
        ] {
            assert!(!options_entry_restores_main_selection(screen, from_main));
        }
    }
}

#[test]
fn song_play_returns_reuse_the_music_wheel() {
    for screen in [
        CurrentScreen::Gameplay,
        CurrentScreen::Practice,
        CurrentScreen::Evaluation,
    ] {
        assert!(resumes_music_wheel(screen));
    }

    for screen in [
        CurrentScreen::Menu,
        CurrentScreen::PlayerOptions,
        CurrentScreen::EvaluationSummary,
    ] {
        assert!(!resumes_music_wheel(screen));
    }
}

#[test]
fn gameplay_work_caps_defer_unrelated_integration() {
    assert_eq!(
        frame_work::screen_caps(CurrentScreen::Gameplay),
        frame_work::ONLINE_VIEW
    );
    assert_eq!(frame_work::screen_caps(CurrentScreen::Practice), 0);
}

#[test]
fn gameplay_background_owns_shared_banner_video_decoder() {
    let shared = Path::new("Abracadabra-bn.mp4");
    let pack = Path::new("pack-banner.mp4");
    let visible = [shared, pack];

    assert_eq!(
        independent_banner_video_paths(&visible, Some(shared)).as_slice(),
        [pack]
    );
    assert_eq!(
        independent_banner_video_paths(&visible, None).as_slice(),
        visible
    );
}

#[test]
fn menu_work_caps_match_screen_ownership() {
    let options = frame_work::screen_caps(CurrentScreen::Options);
    assert_ne!(options & frame_work::OPTIONS_VIEW, 0);
    assert_ne!(options & frame_work::CONTENT_RELOAD, 0);
    assert_eq!(options & frame_work::ONLINE_VIEW, 0);

    let select_music = frame_work::screen_caps(CurrentScreen::SelectMusic);
    assert_ne!(select_music & frame_work::SELECT_MUSIC_VIEW, 0);
    assert_eq!(select_music & frame_work::SELECT_COURSE_VIEW, 0);

    let select_course = frame_work::screen_caps(CurrentScreen::SelectCourse);
    assert_ne!(select_course & frame_work::SELECT_COURSE_VIEW, 0);
    assert_eq!(select_course & frame_work::SELECT_MUSIC_VIEW, 0);

    let evaluation = frame_work::screen_caps(CurrentScreen::Evaluation);
    assert_ne!(evaluation & frame_work::ONLINE_VIEW, 0);
    assert_ne!(evaluation & frame_work::ASYNC_RESULTS, 0);
    assert_eq!(evaluation & frame_work::CONTENT_RELOAD, 0);

    // The browser's own work runs on the browser alone, not on every
    // screen that shares a bit with it.
    let browser = frame_work::screen_caps(CurrentScreen::ContentBrowser);
    assert_ne!(browser & frame_work::CONTENT_BROWSER_VIEW, 0);
    assert_ne!(browser & frame_work::CONTENT_RELOAD, 0);
    for screen in [
        CurrentScreen::Menu,
        CurrentScreen::Options,
        CurrentScreen::SelectMusic,
    ] {
        assert_eq!(
            frame_work::screen_caps(screen) & frame_work::CONTENT_BROWSER_VIEW,
            0
        );
    }
}

#[test]
fn retained_runtime_views_invalidate_only_on_their_screen_entry() {
    assert_eq!(
        screen_entry_runtime_views(CurrentScreen::Evaluation),
        EVALUATION_RUNTIME_VIEWS
    );
    assert_eq!(
        screen_entry_runtime_views(CurrentScreen::SelectMusic),
        SELECT_MUSIC_RUNTIME_VIEWS
    );
    assert_eq!(
        screen_entry_runtime_views(CurrentScreen::SelectCourse),
        SELECT_COURSE_RUNTIME_VIEWS
    );
    assert_eq!(screen_entry_runtime_views(CurrentScreen::Menu), 0);
    assert_eq!(screen_entry_runtime_views(CurrentScreen::Gameplay), 0);
}

#[test]
fn frame_policy_stays_compact() {
    assert!(
        std::mem::size_of::<FramePolicy>() * 2
            < std::mem::size_of::<config::app_config::Config>(),
        "frame policy must stay less than half the full config size"
    );
}

#[test]
fn frame_policy_compiles_live_config_values() {
    let config = config::app_config::Config {
        smx_input: true,
        smx_panel_lights: true,
        show_video_backgrounds: false,
        show_select_music_banners: false,
        show_version_overlay: false,
        ..Default::default()
    };
    let mount = crate::theme_registry::mount(config::theme::ThemeFlag::SimplyLove);
    let policy = FramePolicy::from_config(
        &config,
        mount.overlays.map(|overlays| overlays.background_video),
    );

    assert!(policy.smx.input);
    assert!(policy.lights.smx_panel_lights);
    assert!(!policy.show_video_backgrounds);
    assert!(policy.theme_background_video.is_none());
    assert!(!policy.show_select_music_banners);
    assert!(!policy.show_version_overlay);
    for theme in [
        config::theme::ThemeFlag::StepMania395,
        config::theme::ThemeFlag::OpenItg,
    ] {
        let alt_mount = crate::theme_registry::mount(theme);
        assert!(alt_mount.overlays.is_none());
        let alt_policy = FramePolicy::from_config(
            &config,
            alt_mount.overlays.map(|overlays| overlays.background_video),
        );
        assert!(alt_policy.theme_background_video.is_none());
    }
}

#[test]
fn select_course_policy_compiles_only_runtime_inputs() {
    let config = config::app_config::Config {
        show_random_courses: false,
        show_most_played_courses: false,
        music_wheel_switch_speed: 23,
        global_offset_seconds: 0.025,
        three_key_navigation: true,
        only_dedicated_menu_buttons: true,
        translated_titles: false,
        enable_groovestats: false,
        enable_arrowcloud: false,
        auto_populate_gs_scores: true,
        ..Default::default()
    };
    let policy = SelectCourseFramePolicy::from_config(&config);

    assert!(!policy.context.show_random_courses);
    assert!(!policy.context.show_most_played_courses);
    assert_eq!(policy.context.music_wheel_switch_speed, 23);
    assert_eq!(policy.context.global_offset_seconds, 0.025);
    assert!(policy.context.dedicated_three_key_nav);
    assert!(!policy.wheel.translated_titles);
    assert_eq!(policy.profile_policy(), (false, false, true));
}

#[test]
fn wheel_banner_path_owns_shared_pack_banner_for_shell_command() {
    let banner: Arc<Path> = Arc::from(PathBuf::from("Packs/Test/banner.png"));
    let entry = MusicWheelEntry::PackHeader {
        name: Arc::from("Test"),
        original_index: 0,
        banner_path: Some(Arc::clone(&banner)),
        song_count: 0,
        pack_key: Some(Arc::from("Test")),
        parent_series: None,
    };

    assert_eq!(
        wheel_banner_path(Some(&entry)),
        Some(PathBuf::from("Packs/Test/banner.png"))
    );
    assert_eq!(wheel_banner_path(None), None);
}

fn test_chart(hash: &str) -> ChartData {
    test_chart_with("dance-single", "Hard", hash)
}

fn test_chart_with(chart_type: &str, difficulty: &str, hash: &str) -> ChartData {
    ChartData {
        radar_numerators: [0.0; 5],
        chart_type: chart_type.to_string(),
        difficulty: difficulty.to_string(),
        description: String::new(),
        chart_name: String::new(),
        meter: 9,
        step_artist: String::new(),
        music_file: String::new(),
        music_path: None,
        short_hash: hash.to_string(),
        stats: ArrowStats::default(),
        tech_counts: TechCounts::default(),
        mines_nonfake: 0,
        stamina_counts: StaminaCounts::default(),
        total_streams: 0,
        matrix_rating: 0.0,
        matrix_profile: Box::default(),
        max_nps: 0.0,
        sn_detailed_breakdown: String::new(),
        sn_partial_breakdown: String::new(),
        sn_simple_breakdown: String::new(),
        detailed_breakdown: String::new(),
        partial_breakdown: String::new(),
        simple_breakdown: String::new(),
        total_measures: 0,
        measure_nps_vec: Vec::new(),
        measure_seconds_vec: Vec::new(),
        first_second: 0.0,
        has_note_data: true,
        has_chart_attacks: false,
        possible_grade_points: 0,
        holds_total: 0,
        rolls_total: 0,
        mines_total: 0,
        display_bpm: None,
        min_bpm: 120.0,
        max_bpm: 120.0,
    }
}

fn test_song(path: &str, offset: f32, hashes: [&str; 2]) -> SongData {
    SongData {
        simfile_path: PathBuf::from(path),
        title: "Song".to_string(),
        subtitle: String::new(),
        translit_title: String::new(),
        translit_subtitle: String::new(),
        artist: String::new(),
        translit_artist: String::new(),
        genre: String::new(),
        banner_path: None,
        background_path: None,
        background_changes: Vec::new(),
        background_layer2_changes: Vec::new(),
        foreground_changes: Vec::new(),
        background_lua_changes: Vec::new(),
        foreground_lua_changes: Vec::new(),
        has_lua: false,
        cdtitle_path: None,
        music_path: None,
        display_bpm: String::new(),
        offset,
        sample_start: None,
        sample_length: None,
        min_bpm: 120.0,
        max_bpm: 120.0,
        normalized_bpms: "120.000".to_string(),
        song_timing: None,
        music_length_seconds: 0.0,
        first_second: 0.0,
        total_length_seconds: 0,
        precise_last_second_seconds: 0.0,
        precise_note_first_second_seconds: None,
        precise_note_last_second_seconds: None,
        last_second_hint: 0.0,
        charts: vec![test_chart(hashes[0]), test_chart(hashes[1])],
    }
}

#[test]
fn music_preferences_snap_missing_medium() {
    let chart_type = SelectMusicSessionRuntime::default().play_style.chart_type();
    let mut song = test_song("song.ssc", 0.0, ["hard", "unused"]);
    song.charts = vec![test_chart_with(chart_type, "Hard", "hard")];

    let cfg = config::app_config::Config::default();
    let mount = crate::theme_registry::mount(config::theme::ThemeFlag::SimplyLove);
    let mut state = (mount.select_music.init_placeholder)(&cfg);
    state
        .downcast_mut::<deadsync_theme_simply_love::screens::select_music::State>()
        .entries = vec![MusicWheelEntry::Song(Arc::new(song))];
    apply_music_preferences(&mut state, 2, 2);

    let [(p1_steps, p1_pref), (p2_steps, _)] = state.step_slots();
    assert_eq!(p1_steps, 3);
    assert_eq!(p2_steps, 3);
    assert_eq!(p1_pref, 2);
}

fn profile_music_session(
    play_style: profile_data::PlayStyle,
    player_side: profile_data::PlayerSide,
) -> SelectMusicSessionRuntime {
    SelectMusicSessionRuntime {
        play_style,
        player_side,
        joined: std::array::from_fn(|side| {
            play_style.is_versus() || side == profile_data::player_side_index(player_side)
        }),
        guest: [true; MAX_PLAYERS],
        music_rate: 1.0,
    }
}

fn sync_profile_music_session(
    state: &mut InstalledSelectMusic,
    session: SelectMusicSessionRuntime,
) {
    state.sync_runtime_view(crate::mounted_theme::SelectMusicRuntimeHost {
        session: Some(session),
        ..Default::default()
    });
}

fn profile_music_state(session: SelectMusicSessionRuntime) -> InstalledSelectMusic {
    let mut song = test_song("song.ssc", 0.0, ["easy", "expert"]);
    song.charts = vec![
        test_chart_with(session.play_style.chart_type(), "Easy", "easy"),
        test_chart_with(session.play_style.chart_type(), "Challenge", "expert"),
    ];
    for chart in &mut song.charts {
        chart.music_path = Some(PathBuf::from("song.ogg"));
    }
    let cfg = config::app_config::Config::default();
    let mount = crate::theme_registry::mount(config::theme::ThemeFlag::SimplyLove);
    let mut state = (mount.select_music.init_placeholder)(&cfg);
    sync_profile_music_session(&mut state, session);
    state
        .downcast_mut::<deadsync_theme_simply_love::screens::select_music::State>()
        .entries = vec![MusicWheelEntry::Song(Arc::new(song))];
    state.set_step_slot(0, 4, 4);
    state.set_step_slot(1, 1, 1);
    state.prime_displayed_chart_data();
    state
}

fn apply_test_music_profile_selection(
    state: &mut InstalledSelectMusic,
    previous: SelectMusicSessionRuntime,
    selected: SelectMusicSessionRuntime,
    changed_profiles: [bool; MAX_PLAYERS],
    preferred_difficulties: [usize; MAX_PLAYERS],
) {
    let updates = prepare_music_profile_selection(
        state,
        previous,
        selected,
        changed_profiles,
        preferred_difficulties,
    );
    sync_profile_music_session(state, selected);
    state.apply_profile_preferences(updates);
}

#[test]
fn music_profile_selection_retains_physical_charts_when_players_unjoin_and_rejoin() {
    use profile_data::{PlayStyle, PlayerSide};
    for (single, versus) in [
        (PlayStyle::Single, PlayStyle::Versus),
        (PlayStyle::PumpSingle, PlayStyle::PumpVersus),
    ] {
        let both = profile_music_session(versus, PlayerSide::P1);
        let solo_p2 = profile_music_session(single, PlayerSide::P2);
        let mut state = profile_music_state(both);
        state.set_step_slot(0, 1, 1);
        state.set_step_slot(1, 4, 4);
        state.prime_displayed_chart_data();

        apply_test_music_profile_selection(&mut state, both, solo_p2, [false; 2], [2; 2]);
        assert_eq!(state.step_slots()[0], (4, 4));

        apply_test_music_profile_selection(&mut state, solo_p2, both, [true, false], [2; 2]);
        let [(p1_steps, p1_pref), (p2_steps, p2_pref)] = state.step_slots();
        assert_eq!((p1_steps, p2_steps), (1, 4));
        assert_eq!((p1_pref, p2_pref), (2, 4));
    }
}

#[test]
fn music_profile_selection_preserves_current_charts_when_switching_to_guest() {
    use profile_data::{PlayStyle, PlayerSide};
    let guest = profile_music_session(PlayStyle::Versus, PlayerSide::P1);
    let local = SelectMusicSessionRuntime {
        guest: [false; 2],
        ..guest
    };
    for (selected, changed) in [(guest, [true; 2]), (local, [false; 2])] {
        let mut state = profile_music_state(local);
        apply_test_music_profile_selection(&mut state, local, selected, changed, [2; 2]);
        let [(p1_steps, p1_pref), (p2_steps, p2_pref)] = state.step_slots();
        assert_eq!((p1_steps, p2_steps), (4, 1));
        assert_eq!((p1_pref, p2_pref), (4, 1));
    }
}

#[test]
fn music_profile_selection_applies_local_preferences_only_to_changed_physical_side() {
    use profile_data::{PlayStyle, PlayerSide};
    for style in [PlayStyle::Single, PlayStyle::Versus, PlayStyle::PumpVersus] {
        for side in [PlayerSide::P1, PlayerSide::P2] {
            let guest = profile_music_session(style, side);
            let local = SelectMusicSessionRuntime {
                guest: [false; 2],
                ..guest
            };
            let mut state = profile_music_state(guest);
            let mut changed = [false; 2];
            changed[profile_data::player_side_index(side)] = true;
            apply_test_music_profile_selection(&mut state, guest, local, changed, [2, 4]);
            let expected = match (style.is_versus(), side) {
                (true, PlayerSide::P1) => (1, 1),
                (true, PlayerSide::P2) => (4, 4),
                (false, PlayerSide::P1) => (1, 1),
                (false, PlayerSide::P2) => (4, 1),
            };
            let [(p1_steps, _), (p2_steps, _)] = state.step_slots();
            assert_eq!((p1_steps, p2_steps), expected);
        }
    }
}

#[test]
fn music_profile_selection_new_solo_guest_starts_on_first_available_chart() {
    use profile_data::{PlayStyle, PlayerSide};
    for (old_side, new_side) in [
        (PlayerSide::P1, PlayerSide::P2),
        (PlayerSide::P2, PlayerSide::P1),
    ] {
        let previous = profile_music_session(PlayStyle::Single, old_side);
        let selected = profile_music_session(PlayStyle::Single, new_side);
        let mut state = profile_music_state(previous);
        apply_test_music_profile_selection(&mut state, previous, selected, [false; 2], [2; 2]);
        assert_eq!(state.step_slots()[0], (1, 2));
    }
}

fn test_score_info(
    song: Arc<SongData>,
    side: profile_data::PlayerSide,
    hash: &str,
    speed_mod: ScrollSpeedSetting,
    music_rate: f32,
) -> crate::session_results::EvaluationScoreView {
    deadsync_theme::views::EvaluationView {
        song: song.clone(),
        chart: Arc::new(test_chart(hash)),
        course_graph_stages: Vec::new(),
        side,
        profile_name: String::new(),
        score_valid: true,
        disqualified: false,
        expected_groovestats_submit: false,
        expected_arrowcloud_submit: false,
        groovestats: score_data::GrooveStatsEvalState::default(),
        itl: score_data::ItlEvalState::default(),
        judgment_counts: [0; judgment_rules::JUDGE_GRADE_COUNT],
        score_percent: 0.0,
        numeric_score: 0,
        radar_achievement: None,
        stages_passed: 0,
        earned_grade_points: 0,
        possible_grade_points: 0,
        grade: score_data::Grade::Tier01,
        speed_mod,
        mods_text: {
            let profile = profile::get_for_side(side);
            profile_data::evaluation_mods_text(&profile, speed_mod)
        },
        max_combo: 0,
        combo_runs: Arc::from([]),
        jumps: [0, 0],
        hands_achieved: 0,
        hands_total: 0,
        holds_held: 0,
        holds_held_for_score: 0,
        dropped_hold_or_roll: false,
        holds_total: 0,
        rolls_held: 0,
        rolls_held_for_score: 0,
        rolls_total: 0,
        mines_hit_for_score: 0,
        mines_avoided: 0,
        mines_total: 0,
        timing: timing_rules::TimingStats::default(),
        arrow_timing: deadsync_rules::timing::ArrowTimingStats::default(),
        scatter: Vec::new(),
        scatter_worst_window_ms: 45.0,
        histogram: timing_rules::HistogramMs::default(),
        graph_first_second: 0.0,
        graph_last_second: song.precise_last_second(),
        music_rate,
        life_history: Vec::new(),
        steps_life: Default::default(),
        fail_time: None,
        window_counts: timing_rules::WindowCounts::default(),
        window_counts_10ms: timing_rules::WindowCounts::default(),
        ex_score_percent: 0.0,
        hard_ex_score_percent: 0.0,
        calories_burned: 0.0,
        column_judgments: SmallVec::default(),
        noteskin: None,
        show_fa_plus_window: false,
        show_ex_score: false,
        show_hard_ex_score: false,
        show_fa_plus_pane: false,
        track_early_judgments: false,
        dim_post_fail_scatter: true,
        golf_score: None,
        golf_par: None,
        disabled_timing_windows: [false; 5],
        machine_records: Vec::new(),
        machine_record_highlight_rank: None,
        personal_records: Vec::new(),
        personal_record_highlight_rank: None,
        show_machine_personal_split: false,
    }
}

fn test_song_with_duration(path: &str, hash: &str, seconds: f32) -> Arc<SongData> {
    let mut song = test_song(path, 0.0, [hash, hash]);
    song.music_length_seconds = seconds;
    song.total_length_seconds = seconds.round() as i32;
    song.precise_last_second_seconds = seconds;
    Arc::new(song)
}

#[test]
fn evaluation_barely_animates_while_graph_actors_stay_cached() {
    use deadlib_present::actors::Actor;
    use deadsync_profile::{PlayStyle, PlayerSide};
    use deadsync_theme_simply_love::views::EvaluationContextView;

    let assets = RenderAssets::new();
    let label = deadsync_theme_simply_love::i18n::tr("Evaluation", "Barely");
    for (style, side) in [
        (PlayStyle::Single, PlayerSide::P1),
        (PlayStyle::Single, PlayerSide::P2),
        (PlayStyle::Versus, PlayerSide::P1),
    ] {
        let mut score = test_score_info(
            test_song_with_duration("barely.ssc", "barely", 100.0),
            side,
            "barely",
            ScrollSpeedSetting::default(),
            1.0,
        );
        score.life_history = vec![(0.0, 0.5), (50.0, 0.05), (100.0, 0.5)];
        let second = style.is_versus().then(|| {
            let mut second = score.clone();
            second.side = PlayerSide::P2;
            second
        });
        let mut state = evaluation::init_from_score_info(
            [Some(score), second],
            None,
            100.0,
            EvaluationContextView {
                play_style: style,
                player_side: side,
                ..Default::default()
            },
        );
        let count = if style.is_versus() { 2 } else { 1 };
        let mut cached_graphs = Vec::new();
        for (elapsed_us, alpha) in [
            (0_i64, 0.0),
            (2_100_000, 0.25),
            (2_600_000, 1.0),
            (3_000_000, 1.0),
        ] {
            state.screen_elapsed = elapsed_us as f32 / 1e6;
            let actors = evaluation::get_actors(&state, &assets);
            let graphs: Vec<_> = actors
                .iter()
                .filter_map(|actor| match actor {
                    Actor::SharedFrame {
                        z: 101, children, ..
                    } => Some(Arc::clone(children)),
                    _ => None,
                })
                .collect();
            assert_eq!(graphs.len(), count);
            if !cached_graphs.is_empty() {
                for (previous, current) in cached_graphs.iter().zip(&graphs) {
                    assert!(Arc::ptr_eq(previous, current), "static graph was rebuilt");
                }
            }
            cached_graphs = graphs;
            let markers: Vec<_> = actors
                .iter()
                .filter_map(|actor| match actor {
                    Actor::Text {
                        content,
                        color,
                        offset,
                        ..
                    } if content.as_str() == label.as_ref() => Some((color[3], offset)),
                    _ => None,
                })
                .collect();
            assert_eq!(
                markers.len(),
                count,
                "missing marker for {style:?}/{side:?}"
            );
            for (actual, _) in &markers {
                assert!((actual - alpha).abs() < 0.00001, "at {elapsed_us}us");
            }
            if style.is_versus() {
                assert!((markers[1].1[0] - markers[0].1[0] - 310.0).abs() < 0.0001);
            }
        }
    }
}

fn test_course_stage(song: Arc<SongData>) -> CourseStageRuntime {
    CourseStageRuntime {
        song,
        steps_index: [0; MAX_PLAYERS],
        jumps: [0; MAX_PLAYERS],
        preferred_difficulty_index: [0; MAX_PLAYERS],
        modifiers: String::new(),
        gain_seconds: 0.0,
        gain_lives: -1,
    }
}

fn test_player_stage_summary(
    chart: Arc<ChartData>,
    grade: score_data::Grade,
    score_percent: f64,
    earned_grade_points: i32,
    possible_grade_points: i32,
) -> stage_stats::PlayerStageSummary {
    stage_stats::PlayerStageSummary {
        judgment_counts: [0; 6],
        column_judgments: deadsync_score::ColumnJudgmentList::new(),
        fail_stream_progress: None,
        profile_name: "P1".to_string(),
        chart,
        score_valid: true,
        disqualified: false,
        groovestats: score_data::GrooveStatsEvalState::default(),
        itl: score_data::ItlEvalState::default(),
        grade,
        score_percent,
        numeric_score: 0,
        radar_achievement: None,
        stages_passed: u32::from(grade != score_data::Grade::Failed),
        earned_grade_points,
        possible_grade_points,
        ex_score_percent: 100.0,
        hard_ex_score_percent: 100.0,
        max_combo: 20,
        combo_runs: Arc::from([]),
        jumps: [0, 0],
        hands_achieved: 1,
        hands_total: 1,
        holds_held: 2,
        holds_held_for_score: 2,
        dropped_hold_or_roll: false,
        holds_total: 2,
        rolls_held: 1,
        rolls_held_for_score: 1,
        rolls_total: 1,
        mines_hit_for_score: 0,
        mines_avoided: 3,
        mines_total: 3,
        notes_hit: 20,
        calories_burned: 12.5,
        window_counts: timing_rules::WindowCounts {
            w0: 20,
            ..Default::default()
        },
        window_counts_10ms: timing_rules::WindowCounts {
            w0: 16,
            w1: 4,
            ..Default::default()
        },
        timing: timing_rules::TimingStats {
            mean_abs_ms: 10.0,
            mean_ms: 10.0,
            stddev_ms: 0.0,
            max_abs_ms: 10.0,
        },
        arrow_timing: deadsync_rules::timing::ArrowTimingStats::default(),
        scatter: vec![timing_rules::ScatterPoint {
            time_sec: 12.0,
            offset_ms: Some(10.0),
            direction_code: 1,
            miss_because_held: false,
            row_index: 0,
            quantization_idx: 0,
            parity_foot: timing_rules::ScatterFoot::Unknown,
        }],
        scatter_worst_window_ms: 45.0,
        histogram: timing_rules::HistogramMs {
            bins: vec![(10, 1)],
            smoothed: Vec::new(),
            max_count: 1,
            worst_observed_ms: 10.0,
            worst_window_ms: 45.0,
        },
        graph_first_second: 0.0,
        graph_last_second: 60.0,
        life_history: vec![(0.0, 1.0), (60.0, 0.0)],
        steps_life: Default::default(),
        fail_time: Some(60.0),
        show_w0: true,
        show_ex_score: true,
        show_hard_ex_score: true,
        show_fa_plus_pane: true,
        track_early_judgments: true,
        dim_post_fail_scatter: true,
        golf_score: None,
        golf_par: None,
    }
}

#[test]
fn course_eval_final_on_completion_or_failure() {
    assert!(!stage_stats::course_eval_is_final(1, 3, false));
    assert!(stage_stats::course_eval_is_final(1, 3, true));
    assert!(stage_stats::course_eval_is_final(3, 3, false));
}

#[test]
fn course_summary_uses_trail_totals_and_keeps_timing_graphs() {
    crate::tests::init_paths();
    let song_a = test_song_with_duration("Songs/Test/a.ssc", "a", 60.0);
    let song_b = test_song_with_duration("Songs/Test/b.ssc", "b", 90.0);
    let mut chart = test_chart("stage-a");
    chart.step_artist = "Stage Artist".to_string();
    chart.description = "Stage Description".to_string();
    chart.chart_name = "Stage Chart Name".to_string();
    let chart = Arc::new(chart);
    let mut stage_players: [Option<stage_stats::PlayerStageSummary>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    stage_players[0] = Some(test_player_stage_summary(
        chart,
        score_data::Grade::Failed,
        1.0,
        500,
        500,
    ));

    let mut course_display_totals = [CourseDisplayTotals::default(); MAX_PLAYERS];
    course_display_totals[0] = CourseDisplayTotals {
        possible_grade_points: 1000,
        total_steps: 40,
        holds_total: 4,
        rolls_total: 2,
        mines_total: 6,
    };
    let course = CourseRunState {
        endless_source: None,
        song: {
            let mut song = song_a.as_ref().clone();
            song.title = "Test Course".into();
            song.banner_path = None;
            Arc::new(song)
        },
        run: CourseRun {
            path: PathBuf::from("Courses/Test.crs"),
            score_hash: "course-hash".to_string(),
            course_difficulty_name: "Hard".to_string(),
            course_meter: Some(12),
            course_type: deadsync_rules::course::CourseType::Nonstop,
            lives: -1,
            stages: vec![test_course_stage(song_a.clone()), test_course_stage(song_b)],
            course_display_totals,
            progress: CourseProgress::new(1),
        },
        stage_summaries: vec![stage_stats::StageSummary {
            song: song_a,
            music_rate: 1.0,
            duration_seconds: 60.0,
            players: stage_players,
        }],
    };

    let summary = build_course_summary_stage(&course).expect("course summary");
    let player = summary.players[0].as_ref().expect("P1 summary");
    assert!((summary.duration_seconds - 150.0).abs() <= f32::EPSILON);
    assert!((player.score_percent - 0.5).abs() <= f64::EPSILON);
    assert_eq!(player.earned_grade_points, 500);
    assert_eq!(player.possible_grade_points, 1000);
    assert_eq!(player.holds_total, 4);
    assert_eq!(player.rolls_total, 2);
    assert_eq!(player.mines_total, 6);
    assert_eq!(player.grade, score_data::Grade::Failed);
    assert!(player.chart.step_artist.is_empty());
    assert!(player.chart.description.is_empty());
    assert!(player.chart.chart_name.is_empty());
    assert_eq!(player.scatter.len(), 1);
    assert!(!player.histogram.bins.is_empty());
    assert!((player.timing.mean_ms - 10.0).abs() <= f32::EPSILON);

    let course_page =
        score_info_from_stage(&summary, profile_data::PlayerSide::P1).expect("course page");
    let song_page =
        score_info_from_stage(&course.stage_summaries[0], profile_data::PlayerSide::P1)
            .expect("song page");
    assert!((course_page.score_percent - 0.5).abs() <= f64::EPSILON);
    assert!((song_page.score_percent - 1.0).abs() <= f64::EPSILON);
    assert!(!course_page.histogram.bins.is_empty());
    assert_eq!(course_page.scatter.len(), 1);
}

#[test]
fn routine_course_saves_and_highlights_only_the_shared_master_result() {
    crate::tests::init_paths();
    let song = test_song_with_duration("Songs/Test/a.ssc", "a", 60.0);
    let chart = Arc::new(test_chart("stage-a"));
    let stage = stage_stats::StageSummary {
        song: song.clone(),
        music_rate: 1.0,
        duration_seconds: 60.0,
        players: [
            Some(test_player_stage_summary(
                chart.clone(),
                score_data::Grade::Tier01,
                1.0,
                100,
                100,
            )),
            Some(test_player_stage_summary(
                chart,
                score_data::Grade::Tier01,
                0.4,
                20,
                50,
            )),
        ],
    };
    // An Endless cycle of two songs that ended after the first.
    let course = CourseRunState {
        endless_source: None,
        song: {
            let mut song = song.as_ref().clone();
            song.title = "Test Course".into();
            song.banner_path = None;
            Arc::new(song)
        },
        run: CourseRun {
            path: PathBuf::from("Courses/Test.crs"),
            score_hash: "routine-course-hash".to_string(),
            course_difficulty_name: "Hard".to_string(),
            course_meter: Some(12),
            course_type: deadsync_rules::course::CourseType::Endless,
            lives: -1,
            stages: vec![test_course_stage(song.clone()), test_course_stage(song)],
            course_display_totals: [
                CourseDisplayTotals {
                    possible_grade_points: 200,
                    ..CourseDisplayTotals::default()
                },
                CourseDisplayTotals {
                    possible_grade_points: 100,
                    ..CourseDisplayTotals::default()
                },
            ],
            progress: CourseProgress::new(1),
        },
        stage_summaries: vec![stage],
    };
    let summary = build_course_summary_stage(&course).expect("course summary");

    assert!(
        routine_shared_course_player(&course, &summary, profile_data::PlayStyle::Versus)
            .is_none()
    );
    let shared =
        routine_shared_course_player(&course, &summary, profile_data::PlayStyle::Routine)
            .expect("shared result");
    // The played songs only, as each participant's own result.
    assert_eq!(shared.possible_grade_points, 150);
    assert!((shared.score_percent - 0.8).abs() < 1e-12);

    let records = course_summary_records(&summary, Some(&shared));
    assert!(records[0].is_some_and(|record| std::ptr::eq(record, &shared)));
    assert!(records[1].is_none());
    let own = course_summary_records(&summary, None);
    assert!(own[0].is_some() && own[1].is_some());

    let graphs = std::array::from_fn(|_| Vec::new());
    let profiles = course_summary_profiles(
        &summary, profile_data::PlayStyle::Routine, profile_data::PlayerSide::P1,
    );
    let score_info = build_course_summary_score_info(
        &summary,
        Some(&shared),
        &graphs,
        profile_data::PlayStyle::Routine,
        &profiles,
    );
    let [Some(master), Some(partner)] = &score_info else {
        panic!("both course pages");
    };
    // Each page keeps its own percent beside its judgments.
    assert!((master.score_percent - 1.0).abs() < 1e-12);
    assert!((partner.score_percent - 0.4).abs() < 1e-12);
    // Nothing is saved for the partner, so it highlights no record.
    assert!(partner.machine_record_highlight_rank.is_none());
    assert!(partner.personal_record_highlight_rank.is_none());
}

#[test]
fn course_results_accumulate_without_evaluation_pages() {
    let song = test_song_with_duration("Songs/Test/course.ssc", "course", 60.0);
    let player = test_player_stage_summary(
        Arc::new(test_chart("stage")),
        score_data::Grade::Tier01,
        1.0,
        100,
        100,
    );
    let mut first_p2 = player.clone();
    first_p2.column_judgments = vec![
        deadsync_score::ColumnJudgments {
            w0: 1,
            w1: 2,
            early_w1: 1,
            early_total_w0: 1,
            held_miss: 1,
            ..Default::default()
        },
        deadsync_score::ColumnJudgments {
            w2: 3,
            miss: 1,
            early_w2: 2,
            early_total_w2: 2,
            ..Default::default()
        },
    ]
    .into();
    let mut second_p2 = player.clone();
    second_p2.column_judgments = vec![
        deadsync_score::ColumnJudgments {
            w0: 4,
            w3: 5,
            early_w3: 1,
            early_total_w3: 1,
            held_miss: 2,
            ..Default::default()
        },
        deadsync_score::ColumnJudgments::default(),
        deadsync_score::ColumnJudgments {
            w5: 6,
            early_w5: 3,
            early_total_w5: 4,
            ..Default::default()
        },
    ]
    .into();
    let mut ignored_p1 = player;
    ignored_p1.column_judgments = vec![deadsync_score::ColumnJudgments {
        w4: 1000,
        ..Default::default()
    }]
    .into();
    let stages = [
        stage_stats::StageSummary {
            song: song.clone(),
            music_rate: 1.0,
            duration_seconds: 60.0,
            players: [Some(ignored_p1), Some(first_p2)],
        },
        stage_stats::StageSummary {
            song: song.clone(),
            music_rate: 1.0,
            duration_seconds: 60.0,
            players: [None, Some(second_p2)],
        },
    ];
    let course = CourseRunState {
        endless_source: None,
        song: {
            let mut song = song.as_ref().clone();
            song.title = "Test Course".into();
            song.banner_path = None;
            Arc::new(song)
        },
        run: CourseRun {
            path: PathBuf::from("Courses/Test.crs"),
            score_hash: "course-hash".into(),
            course_difficulty_name: "Hard".into(),
            course_meter: Some(12),
            course_type: deadsync_rules::course::CourseType::Nonstop,
            lives: -1,
            stages: vec![test_course_stage(song.clone()), test_course_stage(song)],
            course_display_totals: [CourseDisplayTotals::default(); MAX_PLAYERS],
            progress: CourseProgress::new(1),
        },
        stage_summaries: Vec::new(),
    };
    let mut session = SessionState::new(0, [0; MAX_PLAYERS]);
    session.record_stage_result(stages[0].clone());
    assert_eq!(session.active_stage_number(), 2);
    session.course_run = Some(course.clone());
    assert_eq!(session.active_stage_number(), 1);
    session.record_stage_result(stages[0].clone());
    assert!(session.take_final_course(false).is_none());
    session
        .course_run
        .as_mut()
        .expect("active course")
        .run
        .progress
        .finish_entry(false);
    assert_eq!(session.active_stage_number(), 2);
    session.record_stage_result(stages[1].clone());
    let completed = session.take_final_course(false).expect("completed course");
    assert!(session.course_run.is_none());
    assert_eq!(session.played_stages.len(), 3);
    assert_eq!(session.course_individual_stage_indices, [1, 2]);
    let summary = build_course_summary_stage(&completed).expect("canonical course result");
    let player = summary.players[1].as_ref().expect("P2 result");
    assert_eq!(player.calories_burned, 25.0);
    assert_eq!(player.notes_hit, 40);
    assert_eq!(player.earned_grade_points, 200);
    let columns = &player.column_judgments;
    assert_eq!(columns.len(), 3);
    assert_eq!(columns[0].w0, 5);
    assert_eq!(columns[0].w1, 2);
    assert_eq!(columns[0].w3, 5);
    assert_eq!(columns[0].w4, 0);
    assert_eq!(columns[0].early_w1, 1);
    assert_eq!(columns[0].early_w3, 1);
    assert_eq!(columns[0].early_total_w0, 1);
    assert_eq!(columns[0].early_total_w3, 1);
    assert_eq!(columns[0].held_miss, 3);
    assert_eq!(columns[1].w2, 3);
    assert_eq!(columns[1].miss, 1);
    assert_eq!(columns[1].early_w2, 2);
    assert_eq!(columns[1].early_total_w2, 2);
    assert_eq!(columns[2].w5, 6);
    assert_eq!(columns[2].early_w5, 3);
    assert_eq!(columns[2].early_total_w5, 4);
    // Early failure finalizes from the same data with no evaluation screen.
    let mut failed = SessionState::new(0, [0; MAX_PLAYERS]);
    failed.course_run = Some(course);
    failed.record_stage_result(stages[0].clone());
    let completed = failed.take_final_course(true).expect("failed course");
    assert_eq!(completed.stage_summaries.len(), 1);
    assert!(build_course_summary_stage(&completed).is_some());
}

#[test]
fn evaluation_restart_payload_uses_result_side_for_single_p2() {
    let song = Arc::new(test_song("Songs/Test/song.ssc", 0.0, ["p1", "p2"]));
    let stage = stage_stats::StageSummary {
        song: Arc::clone(&song),
        players: [None, Some(test_player_stage_summary(
            Arc::new(test_chart("p2hash")), score_data::Grade::Tier01, 1.0, 100, 100,
        ))],
        music_rate: 1.5,
        duration_seconds: 60.0,
    };
    let player = Some((profile_data::PlayerSide::P2, ScrollSpeedSetting::MMod(777.0)));
    let payload = EvaluationStage::from_stage_result(&stage, [player, None])
        .expect("stage result should restart");

    assert!(Arc::ptr_eq(&payload.song, &song));
    assert_eq!(payload.chart_hashes(), ["", "p2hash"]);
    assert_eq!(payload.player_chart_queries(), [Some((profile_data::PlayerSide::P2, "p2hash")), None]);
    assert!((payload.music_rate - 1.5).abs() < f32::EPSILON);
    assert_eq!(payload.scroll_speed[0], ScrollSpeedSetting::default());
    assert_eq!(payload.scroll_speed[1], ScrollSpeedSetting::MMod(777.0));

    let versus = EvaluationStage::from_stage_result(&stage, [None, player]).unwrap();
    assert_eq!(versus.player_chart_queries(), [None, Some((profile_data::PlayerSide::P2, "p2hash"))]);
}

#[test]
fn evaluation_summary_return_to_stays_in_select_music_for_set_summary() {
    assert_eq!(
        evaluation_summary_return_to(CurrentScreen::SelectMusic, false),
        CurrentScreen::SelectMusic,
    );
}

#[test]
fn evaluation_summary_return_to_keeps_exit_flow_moving() {
    assert_eq!(
        evaluation_summary_return_to(CurrentScreen::SelectMusic, true),
        CurrentScreen::Initials,
    );
    assert_eq!(
        evaluation_summary_return_to(CurrentScreen::SelectCourse, true),
        CurrentScreen::Initials,
    );
}
