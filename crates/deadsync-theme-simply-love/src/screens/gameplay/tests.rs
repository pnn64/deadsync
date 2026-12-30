#[test]
fn pending_gameplay_keeps_intro_black() {
    let assets = AssetManager::<()>::new();
    let policy = crate::views::SimplyLoveVisualPolicyView::default();
    for (restart, expected_duration) in [
        (false, TRANSITION_IN_DURATION),
        (true, TRANSITION_IN_RESTART_DURATION),
    ] {
        let (actors, duration) = in_transition(None, &assets, restart, policy);
        assert_eq!(duration, expected_duration);
        let [Actor::Sprite { tint, z, .. }] = actors.as_slice() else {
            panic!("pending gameplay must show only a black cover");
        };
        assert_eq!(*tint, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(*z, 1200);
    }
}

#[test]
fn theme_hud_and_transition_stay_above_song_lua() {
    assert!(TOP_SCREEN_HUD_Z > deadsync_song_lua::playback::LUA_FOREGROUND_Z_MAX);
    let (transitions, _) = out_transition();
    let Actor::Sprite { z, .. } = &transitions[0] else {
        panic!("out transition is a black sprite");
    };
    assert!(*z > deadsync_song_lua::playback::LUA_FOREGROUND_Z_MAX);
}

use super::*;

use deadlib_present::actors::SpriteSource;

use deadlib_present::actors::SizeSpec;

#[test]
fn gameplay_host_preserves_semantic_actions() {
    use deadsync_gameplay::GameplayExit;

    assert!(matches!(
        <GameplayEffects<'_> as SongLuaGameplayHost>::gameplay_effect(GameplayAction::None),
        ThemeEffect::None
    ));
    for action in [
        GameplayAction::Navigate(GameplayExit::Complete),
        GameplayAction::NavigateNoFade(GameplayExit::Complete),
        GameplayAction::Navigate(GameplayExit::Cancel),
        GameplayAction::NavigateNoFade(GameplayExit::Cancel),
        GameplayAction::Restart,
    ] {
        assert!(matches!(
            <GameplayEffects<'_> as SongLuaGameplayHost>::gameplay_effect(action),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::GameplayAction(actual))
                if actual == action
        ));
    }
}

#[test]
fn song_lua_named_destinations_keep_immediate_navigation() {
    for (name, expected) in [
        (None, Screen::Evaluation),
        (Some(""), Screen::Evaluation),
        (Some("ScreenEvaluationStage"), Screen::Evaluation),
        (Some("ScreenSelectMusic"), Screen::SelectMusic),
        (Some("ScreenSelectCourse"), Screen::SelectCourse),
        (Some("ScreenTitleMenu"), Screen::Menu),
    ] {
        let effect = <GameplayEffects<'_> as SongLuaGameplayHost>::next_screen_effect(name).unwrap();
        assert!(matches!(effect, ThemeEffect::NavigateNoFade(screen) if screen == expected));
    }
    for name in ["ScreenUnknown", "ScreenGameplay"] {
        assert!(<GameplayEffects<'_> as SongLuaGameplayHost>::next_screen_effect(Some(name)).is_err());
    }
}

    #[test]
fn frame_scratch_pointer_transfer_preserves_storage() {
    let mut scratch = GameplayFrameScratch::default();
    scratch.lobby_hud_status_scratch = String::with_capacity(128);

    let mut owner = Some(Box::new(scratch));
    let address = std::ptr::from_ref(owner.as_deref().unwrap());

    let detached = owner.take().unwrap();
    assert_eq!(detached.lobby_hud_status_scratch.capacity(), 128);

    owner = Some(detached);

    assert_eq!(std::ptr::from_ref(owner.as_deref().unwrap()), address);
}

#[test]
fn step_stats_mode_preserves_option_behavior() {
    use profile_data::PlayStyle::{Double, Single, Versus};

    let cases = [
        (Single, 4, false, false, GameplayStepStatsMode::Hidden),
        (Single, 4, true, false, GameplayStepStatsMode::Side),
        (Single, 8, true, false, GameplayStepStatsMode::Hidden),
        (Double, 4, true, false, GameplayStepStatsMode::Side),
        (Double, 8, true, false, GameplayStepStatsMode::Double),
        (Double, 8, false, true, GameplayStepStatsMode::Hidden),
        (Versus, 8, false, false, GameplayStepStatsMode::Hidden),
        (Versus, 8, true, false, GameplayStepStatsMode::Versus),
        (Versus, 8, false, true, GameplayStepStatsMode::Versus),
    ];
    for (style, cols, p1, p2, expected) in cases {
        assert_eq!(gameplay_step_stats_mode(style, cols, p1, p2), expected);
    }
}

#[test]
fn notefield_width_preserves_lane_span_spacing_and_receptor_scale() {
    let columns = [-96, -32, 32, 96];
    assert_eq!(notefield_layout_width(&columns, [128, 128], 4, 1.0), 256.0);
    assert_eq!(notefield_layout_width(&columns, [128, 128], 4, 1.5), 352.0);
    assert_eq!(notefield_layout_width(&columns, [96, 48], 4, 1.0), 320.0);
    assert_eq!(
        notefield_layout_width(&columns, [128, 128], 0, 1.0),
        DEFAULT_NOTEFIELD_WIDTH
    );
}

#[test]
fn smx_sensor_value_content_preserves_value_and_idle_display() {
    let (value, value_color) = smx_sensor_value_content(Some(500));
    let (idle, idle_color) = smx_sensor_value_content(None);

    assert_eq!(value.as_str(), "500");
    assert!(matches!(value, TextContent::PrewarmedU16 { domain: 0, .. }));
    assert_eq!(value_color, SMX_SENSOR_VALUE_COLOR);
    assert_eq!(idle.as_str(), "--");
    assert_eq!(idle_color, SMX_SENSOR_VALUE_IDLE_COLOR);
}

#[test]
fn bpm_decimal_shows_authored_precision_without_trailing_zeroes() {
    assert_eq!(owned_bpm_text(f64::from(100.001_f32), true), "100.001");
    assert_eq!(owned_bpm_text(f64::from(133.33_f32), true), "133.33");
    assert_eq!(owned_bpm_text(100.000, true), "100");
    assert_eq!(owned_bpm_text(150.0, true), "150");
    assert_eq!(owned_bpm_text(100.001, false), "100");
}

#[test]
fn song_owned_hud_text_matches_numeric_formatting() {
    let mut bpm_plan = GameplayBpmTextPlan::new(0.0, false);
    for (bpm, show_decimal) in [
        (150.0, false),
        (133.33, true),
        (100.001, true),
        (f64::NAN, true),
        (f64::INFINITY, false),
        (150.0, false),
    ] {
        assert_eq!(
            bpm_plan.resolve(bpm, show_decimal).as_str(),
            owned_bpm_text(bpm, show_decimal)
        );
    }
    for thousandths in 0..=1_000_000u32 {
        let bpm = f64::from(thousandths) / 1_000.0;
        assert_eq!(
            bpm_plan.resolve(bpm, true).as_str(),
            owned_bpm_text(bpm, true),
            "decimal BPM mismatch at {bpm}",
        );
    }
    for bpm in [
        -100.0,
        -0.000_6,
        -0.0,
        f64::from(u32::MAX),
        f64::from(u32::MAX) + 0.499,
        f64::from(u32::MAX) + 1.0,
        f64::MAX,
    ] {
        for show_decimal in [false, true] {
            assert_eq!(
                bpm_plan.resolve(bpm, show_decimal).as_str(),
                owned_bpm_text(bpm, show_decimal),
                "BPM boundary mismatch at {bpm} decimal={show_decimal}",
            );
        }
    }
    assert!(matches!(
        bpm_plan.resolve(133.33, true),
        TextContent::FrameInline {
            slot: FRAME_TEXT_BPM,
            ..
        }
    ));
    let life_plan = GameplayLifeTextPlan::new();
    for key in 0..=1_000 {
        let life = key as f32 / 10.0;
        assert_eq!(
            life_plan.resolve(life, key as usize % MAX_PLAYERS).as_str(),
            format!("{:.1}%", key as f32 / 10.0)
        );
    }
    for life in [87.34, 87.35, f32::NAN, f32::INFINITY, 87.34] {
        let key = quantize_tenths_u32(life).min(1_000);
        assert_eq!(
            life_plan.resolve(life, 0).as_str(),
            format!("{:.1}%", key as f32 / 10.0)
        );
    }
}

#[test]
fn life_percent_text_resolves_for_enabled_meter_layouts() {
    let text_plan = GameplayLifeTextPlan::new();
    assert!(
        visible_life_percent_text(
            &text_plan,
            0,
            87.3,
            profile_data::LifeMeterType::Standard,
            false,
            true,
        )
        .is_none()
    );
    assert!(
        visible_life_percent_text(
            &text_plan,
            0,
            87.3,
            profile_data::LifeMeterType::Surround,
            true,
            true,
        )
        .is_none()
    );
    assert_eq!(
        visible_life_percent_text(
            &text_plan,
            0,
            100.0,
            profile_data::LifeMeterType::Vertical,
            true,
            true,
        )
        .as_ref()
        .map(TextContent::as_str),
        Some("100.0%")
    );
    assert_eq!(
        visible_life_percent_text(
            &text_plan,
            1,
            87.3,
            profile_data::LifeMeterType::Vertical,
            true,
            false,
        )
        .as_ref()
        .map(TextContent::as_str),
        Some("87.3%")
    );
    assert!(matches!(
        visible_life_percent_text(
            &text_plan,
            1,
            87.3,
            profile_data::LifeMeterType::Vertical,
            true,
            false,
        ),
        Some(TextContent::FrameInline { slot, .. }) if slot == FRAME_TEXT_LIFE_BASE + 1
    ));
}

#[test]
fn life_meter_visual_matches_theme_tween_and_finish_semantics() {
    let mut visual = LifeMeterVisual::new(0.5, false);
    visual.update(0.25, false, 0.0);
    assert_eq!(
        visual.rendered_life(profile_data::LifeMeterType::Standard),
        0.5
    );

    visual.update(0.25, false, LIFE_BOUNCE_S * 0.5);
    let bounce = deadlib_present::anim::bouncebegin_p(0.5);
    let expected = (0.25_f32 - 0.5).mul_add(bounce, 0.5);
    assert!(
        (visual.rendered_life(profile_data::LifeMeterType::Vertical) - expected).abs() <= 1e-6
    );

    visual.update(0.4, false, 0.0);
    assert_eq!(
        visual.rendered_life(profile_data::LifeMeterType::Standard),
        0.25
    );
    visual.update(0.4, false, LIFE_SMOOTH_S * 0.5);
    assert!(
        (visual.rendered_life(profile_data::LifeMeterType::Surround) - 0.325).abs() <= 1e-6
    );
}

#[test]
fn life_meter_visual_matches_hot_percent_and_vertical_swoosh_commands() {
    let mut visual = LifeMeterVisual::new(0.9, false);
    visual.update(1.0, false, 0.0);
    assert_eq!(
        visual.percent_visual(),
        LifePercentVisual {
            outer_w: 52.0,
            inner_w: 50.0,
            alpha: 1.0,
        }
    );
    assert_eq!(visual.vertical_swoosh_alpha, 1.0);

    visual.update(1.0, false, LIFE_PERCENT_FADE_S * 0.5);
    assert_eq!(visual.percent_visual().alpha, 0.75);
    visual.update(0.8, false, 0.0);
    assert_eq!(visual.percent_visual().alpha, 1.0);
    assert_eq!(visual.vertical_swoosh_alpha, 0.2);
}

#[test]
fn rainbow_life_color_matches_itgmania_actor_rainbow() {
    let start = rainbow_life_color(0.0);
    let quarter = rainbow_life_color(0.5);
    for (actual, expected) in start.into_iter().zip([1.0, 0.25, 0.25, 1.0]) {
        assert!((actual - expected).abs() <= 1e-6);
    }
    for (actual, expected) in quarter.into_iter().zip([0.0, 0.75, 0.75, 1.0]) {
        assert!((actual - expected).abs() <= 1e-6);
    }
}

#[test]
fn surround_life_color_preserves_responsive_rainbow_alpha() {
    let profile = profile_data::Profile {
        lifemeter_type: profile_data::LifeMeterType::Surround,
        rainbow_max: true,
        responsive_colors: true,
        ..profile_data::Profile::default()
    };
    let elapsed = 1.25;
    let color = surround_life_color(&profile, 1.0, elapsed);
    let rainbow = rainbow_life_color(elapsed);

    assert_eq!(&color[..3], &rainbow[..3]);
    assert_eq!(color[3], 0.2);
}

#[test]
fn rate_text_is_empty_only_for_normal_speed() {
    assert!(cached_rate_text(1.0).is_empty());
    assert!(cached_rate_text(f32::NAN).is_empty());
    assert!(cached_rate_text(f32::INFINITY).is_empty());
    assert!(!cached_rate_text(1.25).is_empty());
}

#[test]
fn sync_overlay_cache_preserves_text_and_refreshes_on_input_changes() {
    let replay_status = Arc::<str>::from("Replay (AutoPlay)");
    let inputs = [
        SyncOverlayTextInput {
            autoplay_enabled: false,
            replay_status: None,
            timing_tick_status: None,
            autosync_status: None,
            initial_global_offset: 0.0,
            global_offset: 0.0,
            initial_song_offset: 0.0,
            song_offset: 0.0,
        },
        SyncOverlayTextInput {
            autoplay_enabled: true,
            replay_status: None,
            timing_tick_status: None,
            autosync_status: None,
            initial_global_offset: 0.0,
            global_offset: 0.0,
            initial_song_offset: 0.0,
            song_offset: 0.0,
        },
        SyncOverlayTextInput {
            autoplay_enabled: true,
            replay_status: Some(&replay_status),
            timing_tick_status: Some("Assist Tick"),
            autosync_status: Some("AutoSync Song"),
            initial_global_offset: -0.010,
            global_offset: -0.007,
            initial_song_offset: 0.002,
            song_offset: -0.001,
        },
    ];
    let mut cache = SyncOverlayTextCache::default();
    for input in inputs {
        let expected = compose_sync_overlay_text(input);
        let actual = cache.resolve(input);
        assert_eq!(
            actual.as_ref().map(|(text, lines)| (text.as_ref(), *lines)),
            expected
                .as_ref()
                .map(|(text, lines)| (text.as_ref(), *lines))
        );
        let repeated = cache.resolve(input);
        assert_eq!(
            repeated
                .as_ref()
                .map(|(text, lines)| (text.as_ref(), *lines)),
            expected
                .as_ref()
                .map(|(text, lines)| (text.as_ref(), *lines))
        );
        if let (Some((actual, _)), Some((repeated, _))) = (&actual, &repeated) {
            assert!(Arc::ptr_eq(actual, repeated));
        }
    }
}

#[test]
fn idle_sync_overlay_bypasses_cache_without_changing_output() {
    let input = SyncOverlayTextInput {
        autoplay_enabled: false,
        replay_status: None,
        timing_tick_status: None,
        autosync_status: None,
        initial_global_offset: -0.012,
        global_offset: -0.012,
        initial_song_offset: 0.003,
        song_offset: 0.003,
    };
    let cache = RefCell::new(SyncOverlayTextCache::default());

    assert!(input.is_idle());
    assert!(compose_sync_overlay_text(input).is_none());
    assert!(resolve_sync_overlay_text(&cache, input).is_none());
    let cache = cache.borrow();
    assert!(!cache.initialized);
    assert!(cache.key.is_none());
    assert!(cache.value.is_none());
}

#[test]
fn gameplay_presentation_skeleton_builds_each_slot_once() {
    let builds = std::cell::Cell::new(0usize);
    let mut skeleton = GameplayPresentationSkeleton::default();
    let mut actors = Vec::new();

    for _ in 0..2 {
        skeleton.push(STATIC_HEADER, &mut actors, |children| {
            builds.set(builds.get() + 1);
            children.push(Actor::CameraPop);
        });
    }

    assert_eq!(builds.get(), 1);
    let [
        Actor::RetainedFrame { frame: first, .. },
        Actor::RetainedFrame { frame: second, .. },
    ] = actors.as_slice()
    else {
        panic!("static slots should emit retained frame wrappers");
    };
    assert!(Arc::ptr_eq(first, second));
}

fn ensure_i18n() {
    crate::i18n::init_for_tests();
}

#[test]
fn custom_gameplay_backdrop_covers_full_screen_under_song_ui() {
    let mut actors = Vec::new();
    let color = deadlib_present::color::Color::from_hex("#0c0c0c").unwrap();

    push_custom_gameplay_backdrop(&mut actors, color);

    let [
        Actor::Sprite {
            align,
            offset,
            size,
            source,
            tint,
            z,
            ..
        },
    ] = actors.as_slice()
    else {
        panic!("expected one custom backdrop actor");
    };
    assert_eq!(*align, [0.0, 0.0]);
    assert_eq!(*offset, [0.0, 0.0]);
    assert!(matches!(source, SpriteSource::Solid));
    assert_eq!(*tint, color.to_rgba());
    assert_eq!(*z, -99);
    match size {
        [SizeSpec::Px(w), SizeSpec::Px(h)] => {
            assert_eq!(*w, screen_width());
            assert_eq!(*h, screen_height());
        }
        other => panic!("expected fixed screen size, got {other:?}"),
    }
}

#[test]
fn black_gameplay_backdrop_preserves_legacy_header() {
    let mut actors = Vec::new();

    push_custom_gameplay_backdrop(&mut actors, deadlib_present::color::Color::BLACK);

    assert!(actors.is_empty());
    assert_eq!(
        gameplay_header_rgba(deadlib_present::color::Color::BLACK),
        [0.0, 0.0, 0.0, 0.85]
    );
}

#[test]
fn custom_gameplay_backdrop_tints_header() {
    let color = deadlib_present::color::Color::from_hex("#0c0c0c").unwrap();

    assert_eq!(gameplay_header_rgba(color), color.to_rgba());
}

#[test]
fn difficulty_meter_overlap_catches_shifted_targets() {
    assert!(ranges_overlap(
        90.0,
        TARGET_ARROW_PIXEL_SIZE,
        56.0,
        DIFFICULTY_METER_SIZE
    ));
    assert!(!ranges_overlap(
        115.0,
        TARGET_ARROW_PIXEL_SIZE,
        56.0,
        DIFFICULTY_METER_SIZE
    ));
}

#[test]
fn intro_text_width_cache_measures_once() {
    let cache = Cell::new(None);
    let calls = Cell::new(0);
    let first = cached_intro_text_width(&cache, || {
        calls.set(calls.get() + 1);
        123.5
    });
    let second = cached_intro_text_width(&cache, || {
        calls.set(calls.get() + 1);
        999.0
    });

    assert_eq!(first, 123.5);
    assert_eq!(second, first);
    assert_eq!(calls.get(), 1);
}

#[test]
fn difficulty_meter_overlap_uses_profile_target_offset() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let mut profile = profile_data::Profile::default();

    assert!(!saved_targets_hit_meter(&profile, 4, DIFFICULTY_METER_Y));

    profile.note_field_offset_y = -50;
    assert!(saved_targets_hit_meter(&profile, 4, DIFFICULTY_METER_Y));
}

#[test]
fn difficulty_meter_overlap_uses_profile_scroll_option() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let mut profile = profile_data::Profile {
        note_field_offset_y: -50,
        ..profile_data::Profile::default()
    };
    assert!(saved_targets_hit_meter(&profile, 4, DIFFICULTY_METER_Y));

    profile.scroll_option = profile_data::ScrollOption::Centered;
    assert!(!saved_targets_hit_meter(&profile, 4, DIFFICULTY_METER_Y));
}

#[test]
fn side_difficulty_meter_uses_player_side() {
    assert_eq!(
        side_difficulty_meter_x(profile_data::PlayerSide::P1),
        DIFFICULTY_METER_SIZE * 0.5
    );
    assert_eq!(
        side_difficulty_meter_x(profile_data::PlayerSide::P2),
        DIFFICULTY_METER_SIZE.mul_add(-0.5, screen_width())
    );
}

#[test]
fn gameplay_hud_offset_tracks_player_side() {
    assert_eq!(
        offset_gameplay_hud_x(200.0, profile_data::PlayerSide::P1, 20),
        180.0
    );
    assert_eq!(
        offset_gameplay_hud_x(200.0, profile_data::PlayerSide::P2, 20),
        220.0
    );
    assert_eq!(
        offset_gameplay_hud_x(200.0, profile_data::PlayerSide::P1, 0),
        200.0
    );
}

#[test]
fn gameplay_hud_offset_clamps_to_profile_range() {
    assert_eq!(
        offset_gameplay_hud_x(200.0, profile_data::PlayerSide::P1, -10),
        200.0
    );
    assert_eq!(
        offset_gameplay_hud_x(200.0, profile_data::PlayerSide::P2, 75),
        250.0
    );
}

#[test]
fn upper_nps_graph_tracks_centered_target_x_offset() {
    let center_x = screen_center_x();
    let graph_w = 226.0;

    assert_eq!(
        upper_nps_graph_x(profile_data::PlayerSide::P1, center_x, graph_w, 20),
        center_x - graph_w * 0.5 - 20.0
    );
    assert_eq!(
        upper_nps_graph_x(profile_data::PlayerSide::P2, center_x, graph_w, 20),
        center_x - graph_w * 0.5 + 20.0
    );
}

#[test]
fn upper_nps_graph_tracks_side_target_x_offset() {
    let center_x = screen_center_x();
    let graph_w = 226.0;
    let center_shift = widescale(45.0, 95.0);

    assert_eq!(
        upper_nps_graph_x(profile_data::PlayerSide::P1, center_x - 100.0, graph_w, 20),
        center_x - graph_w - center_shift - 20.0
    );
    assert_eq!(
        upper_nps_graph_x(profile_data::PlayerSide::P2, center_x + 100.0, graph_w, 20),
        center_x + center_shift + 20.0
    );
}

#[test]
fn doubles_bpm_ignores_position_option() {
    let center_x = screen_center_x();
    let double_field_width = 8.0 * 64.0;
    for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
        let bpm_x = |position, nps_graph_at_top| {
            gameplay_bpm_x(
                position,
                1,
                profile_data::PlayStyle::Double,
                side,
                center_x,
                double_field_width,
                nps_graph_at_top,
            )
        };

        assert_eq!(
            bpm_x(
                deadsync_config::theme::GameplayBpmPosition::TopCenter,
                false
            ),
            center_x
        );
        assert_eq!(
            bpm_x(
                deadsync_config::theme::GameplayBpmPosition::NearField,
                false
            ),
            center_x
        );

        let top_center = bpm_x(deadsync_config::theme::GameplayBpmPosition::TopCenter, true);
        let near_field = bpm_x(deadsync_config::theme::GameplayBpmPosition::NearField, true);
        assert_eq!(near_field, top_center);
        assert_ne!(top_center, center_x);
    }
}

fn test_lobby_player(screen_name: &str, ready: bool) -> lobby_data::LobbyPlayer {
    lobby_data::LobbyPlayer {
        label: "Local".to_string(),
        ready,
        screen_name: screen_name.to_string(),
        judgments: None,
        score: None,
        ex_score: None,
    }
}

fn test_joined_lobby(players: Vec<lobby_data::LobbyPlayer>) -> lobby_data::JoinedLobby {
    lobby_data::JoinedLobby {
        code: "ABCD".to_string(),
        players,
        song_info: None,
    }
}

#[test]
fn gameplay_requires_wait_for_solo_joined_lobby() {
    let joined = test_joined_lobby(vec![test_lobby_player("ScreenGameplay", false)]);
    assert!(lobby_data::gameplay_lobby_wait_required(Some(&joined)));
}

#[test]
fn gameplay_wait_text_requires_ready_up_for_solo_lobby_player() {
    ensure_i18n();
    let joined = test_joined_lobby(vec![test_lobby_player("ScreenGameplay", false)]);

    let expected = format!(
        "{}\n{}",
        tr("Lobby", "WaitingForReadyUp"),
        tr("Gameplay", "PressStartToReadyUp"),
    );
    let mut actual = String::new();
    assert!(write_gameplay_lobby_wait_text(
        &joined,
        false,
        None,
        &mut actual
    ));
    assert_eq!(actual, expected);
}

#[test]
fn gameplay_wait_text_unlocks_once_solo_lobby_player_is_ready() {
    let joined = test_joined_lobby(vec![test_lobby_player("ScreenGameplay", true)]);

    let mut actual = String::new();
    assert!(!write_gameplay_lobby_wait_text(
        &joined,
        true,
        None,
        &mut actual
    ));
    assert!(actual.is_empty());
}

#[test]
fn lobby_hud_visibility_starts_visible_for_each_gameplay_state() {
    let mut visibility = GameplayLobbyHudVisibility::default();

    assert!(visibility.should_render(true, false));
    assert!(!visibility.should_render(false, false));
    visibility.toggle();
    assert!(!visibility.should_render(true, false));
    assert!(visibility.should_render(true, true));
    visibility.toggle();
    assert!(visibility.should_render(true, false));
}

#[test]
fn banner_visibility_matches_step_statistics_layouts() {
    let empty = profile_data::StepStatisticsMask::empty();
    let both = profile_data::StepStatisticsMask::SONG_BANNER
        | profile_data::StepStatisticsMask::PACK_BANNER;

    assert_eq!(
        banner_visibility(profile_data::PlayStyle::Single, 4, true, false, both, empty),
        (true, true)
    );
    assert_eq!(
        banner_visibility(
            profile_data::PlayStyle::Single,
            4,
            false,
            false,
            both,
            empty
        ),
        (true, false)
    );
    assert_eq!(
        banner_visibility(profile_data::PlayStyle::Versus, 4, true, false, empty, both,),
        (true, false)
    );
    assert_eq!(
        banner_visibility(profile_data::PlayStyle::Double, 8, true, true, both, empty),
        (false, false)
    );
}
