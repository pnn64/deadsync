use super::*;
use crate::gameplay_regression_tests::tests::{build_mounted_test_state, with_session};
use deadsync_chart::{SongPack, SyncPref};
use deadsync_core::input::InputSource;
use deadsync_gameplay::course_progress::CourseProgress;
use deadsync_gameplay::{GameplayInputPlayStyle, GameplaySession, GameplayViewport};
use deadsync_simfile::{
    cache::build_song_meta,
    song::{ParseSongOptions, parse_song_bytes},
};
use deadsync_theme_simply_love::screens::select_course;
use deadsync_theme_simply_love::views::{
    SelectCourseContextView, SelectCourseInitView, SimplyLoveVisualPolicyView,
};
use deadsync_theme_simply_love::SimplyLoveTheme;

// App owns the complete screen/runtime state. As with the compositor
// integration tests, give debug builds enough stack for construction/moves.
pub(super) fn on_app_thread(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name("endless-transition".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

pub(super) fn finish_pending_stage(app: &mut App) {
    if let Some(pending) = app.pending_gameplay_init.take() {
        let state = pending
            .receiver
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .unwrap();
        match pending.finish {
            PendingGameplayFinish::Gameplay(finish) => {
                app.finish_gameplay_init(state, &finish);
            }
            PendingGameplayFinish::Practice(finish) => {
                app.finish_practice_init(state, finish);
            }
        }
    }
}

fn fixture(root: &std::path::Path, name: &str, pump: bool) -> Arc<SongData> {
    let path = root.join("Songs/PR845").join(name).join("partner.sm");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let kind = if pump {
        "pump-routine"
    } else {
        "dance-routine"
    };
    let first = if pump { "1000000000" } else { "10000000" };
    let second = if pump { "0000000001" } else { "00000001" };
    let source = format!(
        "#TITLE:{name};\n#BPMS:0=120;\n#NOTES:{kind}::Hard:3:0,0,0,0,0:\n{first}\n&\n{second}\n;\n"
    );
    std::fs::write(&path, &source).unwrap();
    let parsed = parse_song_bytes(
        source.as_bytes(),
        "sm",
        &path,
        &ParseSongOptions::new(Vec::new(), Vec::new(), Vec::new()),
        |_| 2.0,
    )
    .unwrap();
    Arc::new(build_song_meta(parsed, 0.0))
}

pub(super) fn test_app(root: &std::path::Path) -> App {
    test_app_with_theme(root, config::theme::ThemeFlag::SimplyLove)
}

pub(super) fn test_app_with_theme(root: &std::path::Path, theme_flag: config::theme::ThemeFlag) -> App {
    crate::tests::init_paths();
    let dirs = AppDirs {
        data_dir: root.join("data"),
        cache_dir: root.join("cache"),
        exe_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap(),
        portable: false,
    };
    dirs.ensure_dirs_exist();
    let cfg = config::app_config::Config {
        video_renderer: BackendType::Software,
        theme_flag,
        ..Default::default()
    };
    App::new(
        dirs,
        0,
        0,
        0,
        cfg,
        profile_data::Profile::default(),
        deadsync_audio_stream::AudioControl::without_audio(),
        deadsync_audio_stream::MusicClock::without_audio(),
        None,
        Arc::new(deadsync_assets::language::load_for_tests("en")),
        crate::theme_registry::mount(theme_flag),
    )
}

fn prepare_course_wheel(
    app: &mut App,
    root: &std::path::Path,
    pump: bool,
) -> (PathBuf, Arc<SongData>, Arc<SongData>) {
    let a = fixture(root, "A", pump);
    let b = fixture(root, "B", pump);
    let course_path = root.join("endless.crs");
    std::fs::write(
        &course_path,
        "#COURSE:PR845 transition;\n#REPEAT:YES;\n#SONG:PR845/A:Hard;\n#SONG:PR845/B:Hard;\n",
    )
    .unwrap();
    let course = deadsync_simfile::course::parse_course_file(&course_path).unwrap();
    let style = if pump {
        profile_data::PlayStyle::PumpRoutine
    } else {
        profile_data::PlayStyle::Routine
    };
    let state = select_course::init(SelectCourseInitView {
        song_packs: vec![SongPack {
            group_name: "PR845".into(),
            name: "PR845".into(),
            sort_title: "PR845".into(),
            translit_title: String::new(),
            series: String::new(),
            folder_series: String::new(),
            year: 0,
            sync_pref: SyncPref::Default,
            directory: root.join("Songs/PR845"),
            banner_path: None,
            songs: vec![a.clone(), b.clone()],
        }],
        courses: vec![(course_path.clone(), course)],
        last_course_path: Some(course_path.clone()),
        last_course_difficulty: Some("Hard".into()),
        context: SelectCourseContextView {
            play_style: style,
            joined: [true, true],
            ..Default::default()
        },
        ..Default::default()
    });
    app.state.screens.select_course_state = InstalledSelectCourse::from_state::<SimplyLoveTheme>(
        state,
        &app.frame_config,
        SimplyLoveVisualPolicyView::from_config,
    );
    app.state
        .screens
        .select_course_state
        .restore_selection_for_course(&course_path, Some("Hard"));
    (course_path, a, b)
}

fn prepare_boundary(app: &mut App, root: &std::path::Path, pump: bool) -> Arc<SongData> {
    let (course_path, a, b) = prepare_course_wheel(app, root, pump);
    let style = profile::get_session_play_style();
    let mut start = app
        .state
        .screens
        .select_course_state
        .selected_start()
        .expect("real selected course plan");
    assert_eq!(start.plan.stages.len(), 2);
    // The previous cycle contains A. The fresh cycle must append A then B.
    start.plan.stages.truncate(1);
    let mut run =
        build_course_run_from_selection(start, style.chart_type()).unwrap();
    run.run.progress = CourseProgress::new(1);
    app.state.session.begin_play_session(Instant::now());
    app.state.session.last_course_wheel_path = Some(course_path);
    app.state.session.course_run = Some(run);
    let mut stage = build_mounted_test_state(
        &a.simfile_path,
        GameplayViewport::new(640.0, 480.0),
        GameplaySession {
            play_style: if pump {
                GameplayInputPlayStyle::PumpRoutine
            } else {
                GameplayInputPlayStyle::Routine
            },
            joined_sides: [true, true],
            ..Default::default()
        },
        std::array::from_fn(|_| profile_data::Profile::default()),
        app.gameplay_presentation,
    );
    stage.progress.stage.song_completed_naturally = true;
    app.state.screens.gameplay_state = Some(stage);
    app.state.screens.current_screen = CurrentScreen::Gameplay;
    b
}

fn press_course_start(app: &mut App) {
    let now = Instant::now();
    let event = InputEvent::new(
        VirtualAction::p1_start,
        0,
        true,
        InputSource::Keyboard,
        now,
        0,
        now,
        now,
    );
    let mut effects = Vec::new();
    app.state
        .screens
        .select_course_state
        .handle_input(&event, &mut effects);
    let mut effects = effects.into_iter();
    assert!(matches!(
        effects.next(),
        Some(ThemeEffect::Runtime(RuntimeRequest::Audio(
            AudioRequest::PlaySfx("assets/sounds/start.ogg")
        )))
    ));
    let Some(ThemeEffect::Runtime(RuntimeRequest::CourseLaunch(request))) = effects.next()
    else {
        panic!("course Start should signal launch intent");
    };
    assert!(effects.next().is_none());
    app.request_stage_launch(
        CurrentScreen::SelectCourse,
        request.map_selection(StageSelection::Course),
    );
}

#[test]
fn openitg_course_wheel_draws_the_prepared_rating_and_tracklist() {
    on_app_thread(|| {
        let root = tempfile::tempdir().unwrap();
        let mut app = test_app_with_theme(root.path(), config::theme::ThemeFlag::OpenItg);
        let (_, first_song, second_song) = prepare_course_wheel(&mut app, root.path(), false);
        app.state.screens.current_screen = CurrentScreen::SelectCourse;
        app.state.shell.transition = TransitionState::Idle;
        let (actors, _, _) = app.get_current_actors(0.0, app.frame_policy);
        let has_text = |label: &str| {
            actors.iter().any(|actor| matches!(actor,
                Actor::Text { content, .. } if content.as_str() == label
            ))
        };
        let view = app.state.screens.select_course_state.select_course_view(None);
        let course = view.item.expect("prepared course");
        assert!(has_text("PICK A COURSE"));
        assert_eq!(course.title, "PR845 transition");
        assert!(has_text(course.rating.expect("prepared rating")));
        assert!(has_text(&first_song.title));
        assert!(has_text(&second_song.title));
    });
}

#[test]
fn course_launch_uses_confirmed_rating_after_wheel_replacement() {
    on_app_thread(|| {
        with_session(
            profile_data::PlayStyle::Routine,
            profile_data::PlayerSide::P1,
            true,
            true,
            || {
                for options in [false, true] {
                    let root = tempfile::tempdir().unwrap();
                    let mut app = test_app(root.path());
                    let (course_path, first_song, _) =
                        prepare_course_wheel(&mut app, root.path(), false);
                    app.state.screens.current_screen = CurrentScreen::SelectCourse;
                    app.state.shell.transition = TransitionState::Idle;
                    let rating = select_course::selected_course_choice(
                        app.state
                            .screens
                            .select_course_state
                            .downcast_ref::<select_course::State>(),
                    )
                    .unwrap()
                    .difficulty;
                    press_course_start(&mut app);
                    assert_eq!(app.advance_stage_launch(1.25), None);
                    let (remaining, target) = if options {
                        press_course_start(&mut app);
                        (1.35, CurrentScreen::PlayerOptions)
                    } else {
                        (0.25, CurrentScreen::Gameplay)
                    };

                    app.state.screens.select_course_state =
                        InstalledSelectCourse::from_state::<SimplyLoveTheme>(
                            select_course::init(Default::default()),
                            &app.frame_config,
                            SimplyLoveVisualPolicyView::from_config,
                        );
                    assert!(!app.state.screens.select_course_state.has_selected());
                    assert_eq!(app.advance_stage_launch(remaining), Some(target));
                    assert!(app.theme_effect_scratch.is_empty());
                    assert!(!app.reject_missing_course_plan(CurrentScreen::SelectCourse, target));
                    assert_eq!(app.prepare_global_fade_entry(target).0, target);

                    let course = app.state.session.course_run.as_ref().unwrap();
                    assert_eq!(course.run.path, course_path);
                    assert_eq!(
                        course.run.course_difficulty_name,
                        deadsync_simfile::course::difficulty_label(rating)
                    );
                    assert!(course.endless_source.is_some());
                    if options {
                        let options = app.state.screens.player_options_state.as_ref().unwrap();
                        assert!(Arc::ptr_eq(options.selection().song, &first_song));
                    } else {
                        finish_pending_stage(&mut app);
                        let gameplay = app.state.screens.gameplay_state.as_ref().unwrap();
                        assert!(Arc::ptr_eq(&gameplay.song_arc(), &first_song));
                        assert_eq!(gameplay.pack_group.as_ref(), "PR845 transition");
                        let (intro, _) = app.get_in_transition_for_screen(CurrentScreen::Gameplay);
                        assert!(crate::gameplay_regression_tests::tests::actor_tree_has_text(&intro, "STAGE 1"));
                    }
                }
            },
        );
    });
}

#[test]
fn endless_failed_renewal_finishes_with_course_evaluation_and_completed_song() {
    on_app_thread(|| {
        use config::theme::ThemeFlag;

        for pump in [false, true] {
            for (failure, theme) in [
                ("payload", ThemeFlag::SimplyLove),
                ("plan", ThemeFlag::OpenItg),
                ("cursor", ThemeFlag::SimplyLove),
            ] {
                let style = if pump {
                    profile_data::PlayStyle::PumpRoutine
                } else {
                    profile_data::PlayStyle::Routine
                };
                with_session(style, profile_data::PlayerSide::P1, true, true, || {
                    let root = tempfile::Builder::new()
                        .prefix(&format!("pr845-transition-failure-{pump}-{failure}-"))
                        .tempdir()
                        .unwrap();
                    let mut app = test_app_with_theme(root.path(), theme);
                    let b = prepare_boundary(&mut app, root.path(), pump);
                    match failure {
                        // The run retains B's metadata, but its payload load fails.
                        "payload" => std::fs::remove_file(&b.simfile_path).unwrap(),
                        "plan" => {
                            app.state
                                .session
                                .course_run
                                .as_mut()
                                .unwrap()
                                .endless_source = None;
                        }
                        "cursor" => {
                            app.state
                                .session
                                .course_run
                                .as_mut()
                                .unwrap()
                                .run
                                .progress = CourseProgress::new(2)
                        }
                        _ => unreachable!(),
                    }
                    let (target, _) = app.prepare_global_fade_entry(CurrentScreen::Gameplay);
                    assert_eq!(target, CurrentScreen::Evaluation);
                    assert_eq!(
                        app.state.shell.interaction.message(),
                        Some("Unable to prepare next course stage")
                    );
                    assert_eq!(app.state.screens.current_screen, CurrentScreen::Evaluation);
                    assert!(app.state.session.course_run.is_none());
                    assert!(app.state.screens.player_options_state.is_none());
                    assert!(app.state.pending_stage.is_none());
                    assert!(app.pending_gameplay_init.is_none());
                    assert!(app.state.screens.gameplay_state.is_none());
                    assert_eq!(app.state.session.played_stages.len(), 2);
                    assert_eq!(app.state.session.played_stages[0].song.title, "A");
                    assert_eq!(
                        app.state.session.played_stages[1].song.title,
                        "PR845 transition"
                    );
                    assert!(app.state.screens.course_evaluation.stages.is_empty());
                    assert_eq!(app.state.screens.course_evaluation.pages.len(), 2);
                    assert_eq!(app.state.screens.evaluation_origin, EvaluationOrigin::Course);
                    app.state
                        .screens
                        .evaluation_state
                        .downcast_mut::<deadsync_theme_simply_love::screens::evaluation::State>()
                        .screen_elapsed = 3.0;
                    let clocks = app.state.screens.evaluation_state.elapsed_times();
                    app.step_course_eval_page(-1);
                    assert_eq!(
                        app.state
                            .screens
                            .evaluation_state
                            .downcast_ref::<deadsync_theme_simply_love::screens::evaluation::State>()
                            .screen_elapsed,
                        3.0
                    );
                    assert_eq!(app.state.screens.evaluation_state.elapsed_times(), clocks);
                    assert_eq!(
                        app.state
                            .screens
                            .evaluation_state
                            .downcast_ref::<deadsync_theme_simply_love::screens::evaluation::State>()
                            .score_info[0]
                            .as_ref()
                            .unwrap()
                            .song
                            .title,
                        "A",
                    );
                    let completed_song = Arc::clone(&app.state.session.played_stages[0].song);
                    assert!(Arc::ptr_eq(
                        &app.state.screens.course_evaluation.pages[1]
                            .view
                            .downcast_ref::<deadsync_theme_simply_love::screens::evaluation::State>()
                            .score_info,
                        &app.state
                            .screens
                            .evaluation_state
                            .downcast_ref::<deadsync_theme_simply_love::screens::evaluation::State>()
                            .score_info,
                    ));
                    app.state
                        .screens
                        .evaluation_state
                        .downcast_mut::<deadsync_theme_simply_love::screens::evaluation::State>()
                        .score_info = Arc::new([None, None]);
                    if theme == ThemeFlag::OpenItg {
                        let page = app.state.screens.evaluation_overview.as_ref().expect("mounted song overview");
                        let view = page.view(&app.asset_manager, false, 5.0, None);
                        assert_eq!(view.title.as_ref(), "A");
                        assert!(view.players[0].is_some());
                    }
                    let stage = app.state.screens.evaluation_stage.as_ref().unwrap();
                    let first = stage.players().next().unwrap();
                    let title = screenshot::current_song_title(&app.state).unwrap();
                    assert_eq!(title.title, completed_song.title);
                    assert_eq!(title.meter, Some(first.chart.meter));
                    let lit_player = stage.players().min_by_key(|player| player.grade.to_sprite_state()).unwrap();
                    let lighting = crate::lighting::smx_result_context(CurrentScreen::Evaluation, Some(stage));
                    assert_eq!(lighting.grade, Some(lit_player.grade));
                    assert_eq!(lighting.difficulty, Some(deadsync_smx::gifs::difficulty_tag(&lit_player.chart.difficulty)));

                    let screenshot_mask = config::theme::AUTO_SS_FAILS | config::theme::AUTO_SS_CLEARS;
                    app.state
                        .screens
                        .evaluation_state
                        .downcast_mut::<deadsync_theme_simply_love::screens::evaluation::State>()
                        .screen_elapsed = 10.0;
                    app.update_evaluation_capture(screenshot_mask);
                    assert_eq!(app.state.shell.screenshot.take_pending_request(), Some(None));
                    app.update_evaluation_capture(screenshot_mask);
                    assert!(!app.state.shell.screenshot.pending());

                    let side = profile_data::PlayerSide::P2;
                    let chart_hash = app.state.session.played_stages[0].players[1]
                        .as_ref().unwrap().chart.short_hash.clone();
                    score_data::groovestats_set_submit_ui_status(
                        1, &chart_hash, 1, score_data::GrooveStatsSubmitUiStatus::TimedOut,
                    );
                    app.sync_evaluation_runtime_view(app.evaluation_policy, Instant::now());
                    let retry_available = app.evaluation_submission_retry_available();
                    score_data::groovestats_reset_submit_ui_status(1, &chart_hash);
                    assert!(retry_available);

                    let _profiles = ScoreProfiles::new();
                    let was_favorite = profile_data::runtime_profile_has_favorite_for_side(side, &chart_hash);
                    let favorite = profile_data::requests::ProfileRequest::ToggleEvaluationFavorite { side };
                    app.handle_profile_request(favorite.clone());
                    let is_favorite = profile_data::runtime_profile_has_favorite_for_side(side, &chart_hash);
                    app.handle_profile_request(favorite);
                    assert_ne!(is_favorite, was_favorite);

                    assert!(app.prepare_gameplay_restart());
                    let restart = app.state.pending_stage.take().expect("restart selection");
                    assert!(Arc::ptr_eq(&restart.song, &completed_song));
                    assert_eq!(restart.return_screen, CurrentScreen::Gameplay);
                    assert!(app.prepare_practice_from_eval());
                    let practice = app.state.pending_stage.take().expect("practice selection");
                    assert!(Arc::ptr_eq(&practice.song, &completed_song));
                    assert_eq!(practice.return_screen, CurrentScreen::Practice);
                    assert_eq!(practice.options, restart.options);
                    app.step_course_eval_page(1);
                    if theme == ThemeFlag::OpenItg {
                        let page = app.state.screens.evaluation_overview.as_ref().expect("mounted course overview");
                        let view = page.view(&app.asset_manager, false, 5.0, None);
                        assert!(view.course_summary);
                        assert_eq!(view.title.as_ref(), "PR845 transition");
                        let first = view.players[0].as_ref().expect("P1's Routine result");
                        let second = view.players[1].as_ref().expect("P2's Routine result");
                        assert_eq!(first.percent, second.percent);
                        assert_eq!(first.grade, second.grade);
                        assert!(first.individual_percent.is_some());
                        assert!(second.individual_percent.is_some());
                    }
                    assert_eq!(
                        app.state
                            .screens
                            .evaluation_state
                            .downcast_ref::<deadsync_theme_simply_love::screens::evaluation::State>()
                            .score_info[0]
                            .as_ref()
                            .unwrap()
                            .song
                            .title,
                        "PR845 transition",
                    );
                    assert_eq!(
                        app.state.screens.evaluation_stage.as_ref().unwrap().song.title,
                        "PR845 transition",
                    );
                    app.state.clear_course_runtime();
                    assert!(app.state.screens.course_evaluation.pages.is_empty());
                    assert_eq!(app.state.session.played_stages.len(), 2);
                    assert_eq!(
                        app.state.session.last_course_wheel_path.as_deref(),
                        Some(root.path().join("endless.crs").as_path())
                    );
                    app.state.shell.transition = TransitionState::Idle;
                    app.state
                        .screens
                        .evaluation_state
                        .downcast_mut::<deadsync_theme_simply_love::screens::evaluation::State>()
                        .screen_elapsed = 5.0;
                    app.leave_evaluation();
                    assert!(matches!(
                        app.state.shell.transition,
                        TransitionState::FadingOut { target: CurrentScreen::SelectCourse, .. }
                            | TransitionState::ActorsFadeOut { target: CurrentScreen::SelectCourse, .. }
                    ));
                    assert_eq!(app.state.screens.evaluation_departure.is_some(), theme == ThemeFlag::OpenItg);
                });
            }
        }
    });
}

#[test]
fn endless_renewal_survives_replacing_the_course_wheel_and_extends_totals() {
    on_app_thread(|| {
        with_session(
            profile_data::PlayStyle::Routine,
            profile_data::PlayerSide::P1,
            true,
            true,
            || {
                let root = tempfile::Builder::new()
                    .prefix("pr845-transition-success-")
                    .tempdir()
                    .unwrap();
                let mut app = test_app(root.path());
                prepare_boundary(&mut app, root.path(), false);
                app.state.screens.select_course_state =
                    InstalledSelectCourse::from_state::<SimplyLoveTheme>(
                        select_course::init(SelectCourseInitView::default()),
                        &app.frame_config,
                        SimplyLoveVisualPolicyView::from_config,
                    );
                assert!(!app.state.screens.select_course_state.has_selected());
                let before = app
                    .state
                    .session
                    .course_run
                    .as_ref()
                    .unwrap()
                    .run
                    .course_display_totals;
                let (target, _) = app.prepare_global_fade_entry(CurrentScreen::Gameplay);
                assert_eq!(target, CurrentScreen::Gameplay);
                let run = app.state.session.course_run.as_ref().unwrap();
                assert_eq!(run.run.stages.len(), 3);
                for (after, before) in run.run.course_display_totals.iter().zip(before) {
                    assert_eq!(
                        after.possible_grade_points,
                        3 * before.possible_grade_points
                    );
                    assert_eq!(after.total_steps, 3 * before.total_steps);
                }
                assert_eq!(app.state.session.played_stages.len(), 1);
                finish_pending_stage(&mut app);
                assert_eq!(
                    app.state
                        .session
                        .course_run
                        .as_ref()
                        .unwrap()
                        .run
                        .progress
                        .next_stage_index(),
                    2
                );
                assert_eq!(
                    app.state
                        .screens
                        .gameplay_state
                        .as_ref()
                        .unwrap()
                        .song()
                        .title,
                    "A"
                );
                // Complete A and then B: B is inside the prepared cycle, so it
                // must not renew. The following boundary must renew again.
                for expected_cursor in [3, 4] {
                    app.state
                        .screens
                        .gameplay_state
                        .as_mut()
                        .unwrap()
                        .progress
                        .stage
                        .song_completed_naturally = true;
                    let (target, _) = app.prepare_global_fade_entry(CurrentScreen::Gameplay);
                    assert_eq!(target, CurrentScreen::Gameplay);
                    finish_pending_stage(&mut app);
                    assert_eq!(
                        app.state
                            .session
                            .course_run
                            .as_ref()
                            .unwrap()
                            .run
                            .progress
                            .next_stage_index(),
                        expected_cursor
                    );
                }
                let run = app.state.session.course_run.as_ref().unwrap();
                assert_eq!(run.run.stages.len(), 5);
                for (after, before) in run.run.course_display_totals.iter().zip(before) {
                    assert_eq!(
                        after.possible_grade_points,
                        5 * before.possible_grade_points
                    );
                }
                assert_eq!(
                    app.state
                        .session
                        .played_stages
                        .iter()
                        .map(|stage| stage.song.title.as_str())
                        .collect::<Vec<_>>(),
                    ["A", "A", "B"]
                );
            },
        );
    });
}

/// Profiles live under the test services' root and are removed after restoring
/// the active identities, including when an assertion unwinds.
struct ScoreProfiles {
    previous: [profile_data::ActiveProfile; MAX_PLAYERS],
    directories: [tempfile::TempDir; MAX_PLAYERS],
}
impl ScoreProfiles {
    fn new() -> Self {
        let root = profile_data::app_runtime::profiles_root();
        std::fs::create_dir_all(&root).unwrap();
        let directories = std::array::from_fn(|_| {
            tempfile::Builder::new()
                .prefix("pr858-score-profile-")
                .tempdir_in(&root)
                .unwrap()
        });
        let previous = profile_data::runtime_active_profiles();
        let profiles = std::array::from_fn(|side| profile_data::ActiveProfile::Local {
            // Non-GUID ids resolve to these exact temporary profile folders.
            id: directories[side]
                .path()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned(),
        });
        let _ = profile_data::runtime_set_active_profiles(profiles);
        Self {
            previous,
            directories,
        }
    }
}
impl Drop for ScoreProfiles {
    fn drop(&mut self) {
        let _ = profile_data::runtime_set_active_profiles(self.previous.clone());
    }
}

#[test]
fn interrupted_endless_saves_accumulated_routine_score_and_all_evaluation_pages() {
    on_app_thread(|| {
        for pump in [false, true] {
            let style = if pump {
                profile_data::PlayStyle::PumpRoutine
            } else {
                profile_data::PlayStyle::Routine
            };
            with_session(style, profile_data::PlayerSide::P1, true, true, || {
                let root = tempfile::Builder::new()
                    .prefix("pr858-endless-result-")
                    .tempdir()
                    .unwrap();
                let mut app = test_app(root.path());
                let b = prepare_boundary(&mut app, root.path(), pump);
                let profiles = ScoreProfiles::new();
                let score_hash = app
                    .state
                    .session
                    .course_run
                    .as_ref()
                    .unwrap()
                    .run
                    .score_hash
                    .clone();
                // Finish the previous cycle and both songs of the next cycle.
                for _ in 0..2 {
                    let (target, _) = app.prepare_global_fade_entry(CurrentScreen::Gameplay);
                    assert_eq!(target, CurrentScreen::Gameplay);
                    finish_pending_stage(&mut app);
                    app.state
                        .screens
                        .gameplay_state
                        .as_mut()
                        .unwrap()
                        .progress
                        .stage
                        .song_completed_naturally = true;
                }
                assert_eq!(app.state.session.played_stages.len(), 2);
                assert_eq!(app.state.screens.course_evaluation.stages.len(), 2);
                std::fs::remove_file(&b.simfile_path).unwrap();
                let (target, _) = app.prepare_global_fade_entry(CurrentScreen::Gameplay);
                assert_eq!(target, CurrentScreen::Evaluation);
                assert!(app.state.session.course_run.is_none());
                assert!(app.state.screens.gameplay_state.is_none());
                assert!(app.pending_gameplay_init.is_none());
                assert_eq!(app.state.session.played_stages.len(), 4);
                assert_eq!(app.state.screens.course_evaluation.pages.len(), 4);
                assert!(app.state.screens.course_evaluation.stages.is_empty());
                assert_eq!(app.state.session.played_stages[0].song.title, "A");
                assert_eq!(app.state.session.played_stages[1].song.title, "A");
                assert_eq!(app.state.session.played_stages[2].song.title, "B");
                assert_eq!(
                    app.state.session.played_stages[3].song.title,
                    "PR845 transition"
                );
                assert_eq!(app.state.screens.evaluation_origin, EvaluationOrigin::Course);
                for (side, directory) in profiles.directories.iter().enumerate() {
                    let index = score_data::load_local_score_index_from_root(
                        &directory.path().join("scores/local"),
                    );
                    assert_eq!(
                        index.best_itg.contains_key(&score_hash),
                        side == 0,
                        "Routine saves the accumulated course result for its master only"
                    );
                }
            });
        }
    });
}

#[test]
fn course_stage_load_failures_preserve_recorded_results_and_evaluation_pages() {
    on_app_thread(|| {
        for pump in [false, true] {
            for endless in [false, true] {
                for worker_failure in [false, true] {
                    let style = if pump {
                        profile_data::PlayStyle::PumpRoutine
                    } else {
                        profile_data::PlayStyle::Routine
                    };
                    with_session(style, profile_data::PlayerSide::P1, true, true, || {
                        let root = tempfile::tempdir().unwrap();
                        let mut app = test_app(root.path());
                        let b = prepare_boundary(&mut app, root.path(), pump);
                        let profiles = ScoreProfiles::new();
                        let (target, _) = app.prepare_global_fade_entry(CurrentScreen::Gameplay);
                        assert_eq!(target, CurrentScreen::Gameplay);
                        finish_pending_stage(&mut app);
                        let stages_played = app.state.coin.bookkeeping().stages_played;
                        let course = app.state.session.course_run.as_mut().unwrap();
                        if !endless {
                            course.run.course_type = deadsync_rules::course::CourseType::Nonstop;
                        }
                        let score_hash = course.run.score_hash.clone();
                        // Nonzero earned points distinguish the accumulated result
                        // from a saved empty result or the next, unplayed song.
                        for player in course.stage_summaries[0].players.iter_mut().flatten() {
                            assert_eq!(player.possible_grade_points, 5);
                            player.earned_grade_points = 2;
                            player.score_percent = 0.4;
                            player.grade = score_data::score_to_grade(4000.0);
                        }
                        let completed_songs = if worker_failure {
                            // Exercise preparation failure with recorded history and an
                            // unfinished replacement stage. It must not become a result.
                            app.fail_gameplay_init("course preparation worker failed".into());
                            assert!(matches!(
                                app.state.shell.transition,
                                TransitionState::FadingOut {
                                    target: CurrentScreen::Evaluation,
                                    ..
                                }
                            ));
                            app.prepare_global_fade_entry(CurrentScreen::Evaluation);
                            1
                        } else {
                            app.state
                                .screens
                                .gameplay_state
                                .as_mut()
                                .unwrap()
                                .progress
                                .stage
                                .song_completed_naturally = true;
                            // B was validated during renewal, but disappears while A
                            // is playing. This transition is inside the prepared cycle.
                            std::fs::remove_file(&b.simfile_path).unwrap();
                            let (target, _) =
                                app.prepare_global_fade_entry(CurrentScreen::Gameplay);
                            assert_eq!(target, CurrentScreen::Evaluation);
                            2
                        };
                        assert_eq!(app.state.screens.current_screen, CurrentScreen::Evaluation);
                        assert!(app.state.session.course_run.is_none());
                        assert!(app.pending_gameplay_init.is_none());
                        assert!(app.state.screens.gameplay_state.is_none());
                        assert!(app.state.screens.player_options_state.is_none());
                        assert!(app.state.pending_stage.is_none());
                        assert_eq!(
                            app.state.shell.interaction.message(),
                            Some("Unable to prepare next course stage")
                        );
                        assert_eq!(app.state.session.played_stages.len(), completed_songs + 1);
                        assert_eq!(
                            app.state.screens.course_evaluation.pages.len(),
                            completed_songs + 1
                        );
                        assert!(app.state.screens.course_evaluation.stages.is_empty());
                        assert_eq!(app.state.screens.evaluation_origin, EvaluationOrigin::Course);
                        assert_eq!(
                            app.state.coin.bookkeeping().stages_played,
                            stages_played + 1
                        );
                        for stage in &app.state.session.played_stages[..completed_songs] {
                            assert_eq!(stage.song.title, "A");
                        }
                        let summary = app.state.session.played_stages.last().unwrap();
                        assert_eq!(summary.song.title, "PR845 transition");
                        for player in summary.players.iter().flatten() {
                            assert!(player.score_valid);
                            assert_ne!(player.grade, score_data::Grade::Failed);
                        }
                        for (side, directory) in profiles.directories.iter().enumerate() {
                            let index = score_data::load_local_score_index_from_root(
                                &directory.path().join("scores/local"),
                            );
                            assert_eq!(index.best_itg.contains_key(&score_hash), side == 0);
                            if let Some(score) = index.best_itg.get(&score_hash) {
                                let expected = if !endless {
                                    0.1333 // ITG truncates the displayed percentage.
                                } else if worker_failure {
                                    0.4
                                } else {
                                    0.2
                                };
                                assert!((score.score_percent - expected).abs() < 1e-9);
                            }
                        }
                    });
                }
            }
        }
    });
}

#[test]
fn preparation_failure_without_completed_course_songs_keeps_existing_exit() {
    on_app_thread(|| {
        with_session(
            profile_data::PlayStyle::Routine,
            profile_data::PlayerSide::P1,
            true,
            true,
            || {
                let root = tempfile::tempdir().unwrap();
                let mut app = test_app(root.path());
                prepare_boundary(&mut app, root.path(), false);
                app.fail_gameplay_init("initial preparation failed".into());
                assert!(matches!(
                    app.state.shell.transition,
                    TransitionState::FadingOut {
                        target: CurrentScreen::SelectMusic,
                        ..
                    }
                ));
                assert!(
                    !app.state
                        .session
                        .course_run
                        .as_ref()
                        .unwrap()
                        .run
                        .progress
                        .is_interrupted()
                );
                assert!(app.state.session.played_stages.is_empty());
            },
        );
    });
}
