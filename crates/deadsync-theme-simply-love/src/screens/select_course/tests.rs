#[cfg(test)]
mod effect_buffer_tests {
    use super::super::*;
    use deadsync_core::input::InputSource;
    use deadsync_theme::AudioRequest;

    fn press(action: VirtualAction) -> InputEvent {
        let now = Instant::now();
        InputEvent {
            action,
            input_slot: 0,
            pressed: true,
            source: InputSource::Keyboard,
            timestamp: now,
            timestamp_host_nanos: 0,
            stored_at: now,
            emitted_at: now,
        }
    }

    fn is_sfx(effect: &ThemeEffect, expected: &str) -> bool {
        matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                AudioRequest::PlaySfx(path)
            )) if *path == expected
        )
    }

    #[test]
    fn rating_cancel_appends_undo_sound_before_change_sound() {
        let mut effects = Vec::with_capacity(8);
        append_rating_cancel_sounds(&mut effects, Some("assets/sounds/easier.ogg"));

        assert_eq!(effects.capacity(), 8);
        assert_eq!(effects.len(), 2);
        assert!(is_sfx(&effects[0], "assets/sounds/easier.ogg"));
        assert!(is_sfx(&effects[1], "assets/sounds/change.ogg"));
    }

    #[test]
    fn exit_confirm_appends_start_sound_before_navigation() {
        let mut state = init(SelectCourseInitView::default());
        begin_exit_prompt(&mut state);
        let ExitPromptState::Active { active_choice, .. } = &mut state.exit_prompt else {
            unreachable!();
        };
        *active_choice = 1;
        let mut effects = Vec::with_capacity(8);

        handle_input(&mut state, &press(VirtualAction::p1_start), &mut effects);

        assert_eq!(effects.capacity(), 8);
        assert_eq!(effects.len(), 2);
        assert!(is_sfx(&effects[0], "assets/sounds/start.ogg"));
        assert!(matches!(effects[1], ThemeEffect::Navigate(Screen::Menu)));
    }

    #[test]
    fn selection_update_separates_sound_from_delayed_banner_request() {
        let mut state = init(SelectCourseInitView::default());
        state.selected_index = 1;
        state.last_requested_banner_source = Some(super::super::BannerSource::Shared(Arc::from(
            PathBuf::from("old-banner"),
        )));
        state.time_since_selection_change = BANNER_UPDATE_DELAY_SECONDS;
        let mut effects = Vec::with_capacity(8);

        update(&mut state, 0.0, &mut effects);

        assert_eq!(effects.capacity(), 8);
        assert_eq!(effects.len(), 1);
        assert!(is_sfx(&effects[0], "assets/sounds/change.ogg"));

        effects.clear();
        update(&mut state, BANNER_UPDATE_DELAY_SECONDS, &mut effects);

        assert!(matches!(
            effects.as_slice(),
            [ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Media(crate::SimplyLoveMediaRequest::Banner(None))
            )]
        ));
    }

    #[test]
    fn settled_banner_retains_wheel_source_without_repeat_request() {
        let mut state = init(SelectCourseInitView::default());
        let banner: Arc<Path> = Arc::from(PathBuf::from("course-banner.png"));
        state.entries = vec![MusicWheelEntry::PackHeader {
            name: Arc::from("Course"),
            original_index: 0,
            banner_path: Some(banner.clone()),
            song_count: 1,
            pack_key: Some(Arc::from("Course")),
            parent_series: None,
        }];
        state.selected_index = 0;
        state.prev_selected_index = 0;
        state.time_since_selection_change = BANNER_UPDATE_DELAY_SECONDS;
        let mut effects = Vec::with_capacity(8);

        update(&mut state, 0.0, &mut effects);

        assert!(matches!(
            effects.as_slice(),
            [ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Media(crate::SimplyLoveMediaRequest::Banner(
                    Some(path)
                ))
            )] if path == &PathBuf::from("course-banner.png")
        ));
        let Some(super::super::BannerSource::Shared(retained)) =
            state.last_requested_banner_source.as_ref()
        else {
            panic!("banner state should retain the selected wheel source");
        };
        assert!(Arc::ptr_eq(retained, &banner));

        state.banner_high_quality_requested = true;
        effects.clear();
        update(&mut state, 0.0, &mut effects);
        assert!(effects.is_empty());
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::super::*;
    use deadlib_present::actors::TextContent;

    #[test]
    fn course_mode_label_uses_static_actor_text() {
        let mut state = init(SelectCourseInitView::default());
        for (show_ex, expected) in [(false, "ITG"), (true, "EX")] {
            state.score_view.mode_show_ex_score = show_ex;
            let actors = get_actors(&state, &AssetManager::<()>::new());
            assert!(actors.iter().any(|actor| {
                matches!(
                    actor,
                    Actor::Text {
                        content: TextContent::Static(text),
                        ..
                    } if *text == expected
                )
            }));
        }
    }

    #[test]
    fn course_song_entry_compiles_actor_text_once() {
        let entry = CourseSongEntry::new(
            "Song Title".to_owned(),
            "hard".to_owned(),
            12,
            2,
            "Step Artist".to_owned(),
        );

        assert_eq!(entry.title.as_ref(), "Song Title");
        assert_eq!(entry.meter_text.as_ref(), "12");
        assert_eq!(entry.index_text.as_ref(), "#3");
        assert_eq!(entry.step_artist.as_ref(), "Step Artist");

        let title = Arc::clone(&entry.title);
        assert!(Arc::ptr_eq(&title, &entry.title));
    }

    #[test]
    fn course_score_text_rebuilds_only_for_changed_score_data() {
        let mut state = init(SelectCourseInitView::default());
        let score = SelectCourseScoreView {
            player_initials: "AAA".to_owned(),
            player_score_percent: Some(0.95),
            machine_initials: Some("MCH".to_owned()),
            machine_score_percent: Some(0.99),
            ..Default::default()
        };
        sync_runtime_view(
            &mut state,
            SelectCourseRuntimeView {
                score: Some(score.clone()),
                ..Default::default()
            },
        );
        let player_name = Arc::clone(&state.score_text.player_name);
        let player_score = Arc::clone(&state.score_text.player_score);

        assert_eq!(player_name.as_ref(), "AAA");
        assert_eq!(player_score.as_ref(), "95.00%");

        sync_runtime_view(
            &mut state,
            SelectCourseRuntimeView {
                score: Some(score),
                ..Default::default()
            },
        );
        assert!(Arc::ptr_eq(&state.score_text.player_name, &player_name));
        assert!(Arc::ptr_eq(&state.score_text.player_score, &player_score));

        sync_runtime_view(
            &mut state,
            SelectCourseRuntimeView {
                score: Some(SelectCourseScoreView {
                    player_initials: "BBB".to_owned(),
                    player_score_percent: Some(0.96),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        assert_eq!(state.score_text.player_name.as_ref(), "BBB");
        assert_eq!(state.score_text.player_score.as_ref(), "96.00%");
        assert!(!Arc::ptr_eq(&state.score_text.player_name, &player_name));
    }

    #[test]
    fn course_summary_compiles_actor_text_at_transition_time() {
        let summary = CourseSummaryText::selected(
            Arc::from("3"),
            Some(120.0),
            Some(180.0),
            125,
            2.0,
            Arc::from("A short course"),
        );

        assert_eq!(summary.songs.as_ref(), "3");
        assert_eq!(summary.bpm.as_ref(), "120-180");
        assert_eq!(summary.length.as_ref(), "1:03");
        assert_eq!(summary.description.as_ref(), "A short course");
    }

    #[test]
    fn course_stats_compile_actor_text_once() {
        let stats = CourseStatsText::new(
            &CourseTotals {
                steps: 100,
                jumps: 20,
                holds: 10,
                mines: 5,
                hands: 4,
                rolls: 3,
            },
            true,
        );

        assert_eq!(stats.steps.as_ref(), "100");
        assert_eq!(stats.jumps.as_ref(), "20");
        assert_eq!(stats.holds.as_ref(), "10");
        assert_eq!(stats.mines.as_ref(), "5");
        assert_eq!(stats.hands.as_ref(), "4");
        assert_eq!(stats.rolls.as_ref(), "3");

        let steps = Arc::clone(&stats.steps);
        assert!(Arc::ptr_eq(&steps, &stats.steps));
    }

    #[test]
    fn course_labels_remain_shared_while_locale_is_unchanged() {
        let mut labels = SelectCourseLabels::load();
        let title = Arc::clone(&labels.title);

        assert!(!labels.sync());
        assert!(Arc::ptr_eq(&labels.title, &title));
    }

    #[test]
    fn session_elapsed_sync_retains_text_until_the_visible_second_changes() {
        let mut state = init(SelectCourseInitView::default());
        sync_session_elapsed(&mut state, 125.1);
        let first = state.session_timer.text().to_owned();

        assert_eq!(first, "02:05");
        sync_session_elapsed(&mut state, 125.9);
        assert_eq!(state.session_timer.text(), first);

        sync_session_elapsed(&mut state, 126.0);
        assert_eq!(state.session_timer.text(), "02:06");
        assert_ne!(state.session_timer.text(), first);
    }

    #[test]
    fn runtime_updates_retain_clean_subviews_and_revise_filtered_content() {
        let mut state = init(SelectCourseInitView::default());
        let initial_token = runtime_token(&state);
        let mut context = state.context;
        context.policy.show_random_courses = !context.policy.show_random_courses;
        sync_context(&mut state, context);
        assert_ne!(initial_token, runtime_token(&state));

        sync_runtime_view(
            &mut state,
            SelectCourseRuntimeView {
                players: Some([
                    SelectFlowPlayerView {
                        joined: true,
                        display_name: "Alice".to_owned(),
                        ..Default::default()
                    },
                    SelectFlowPlayerView::default(),
                ]),
                music_wheel: Some(MusicWheelRuntimeView {
                    translated_titles: true,
                    ..Default::default()
                }),
                score: Some(SelectCourseScoreView {
                    player_initials: "AAA".to_owned(),
                    player_score_percent: Some(0.95),
                    ..Default::default()
                }),
            },
        );
        sync_runtime_view(&mut state, SelectCourseRuntimeView::default());

        assert_eq!(state.players[0].display_name, "Alice");
        assert!(state.music_wheel.translated_titles);
        assert_eq!(state.score_view.player_initials, "AAA");
        assert_eq!(state.score_view.player_score_percent, Some(0.95));
    }
}
