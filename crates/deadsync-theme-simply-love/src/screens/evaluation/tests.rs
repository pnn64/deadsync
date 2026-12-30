use super::{
    CellIcon, CourseGraphStage, EvalGraphPane, EvalPane, GRAPH_LIFE_SAMPLE_COUNT, Nice69Buf,
    SimplyLoveGrooveStatsService, SubmitFooterCell, active_groovestats_service_name,
    build_course_density_graph_mesh, build_fail_label_text, cached_fail_label_text,
    course_graph_stage_spans, course_graph_stripe_actors, eval_graph_cycle,
    eval_graph_pane_label, eval_graph_x, eval_pane_cycle, eval_pane_shift,
    eval_pane_skip_duplicate, fail_seconds_remaining, graph_display_life_points,
    leaderboard_requests, life_record_lerp_at, stage_in_stinger_texture_key,
    submission_retry_available, submit_footer_gs_label, submit_footer_gs_label_for,
    submit_footer_lines, sync_runtime_view,
};
use crate::i18n;
use crate::views::EvaluationRuntimeView;
use deadlib_present::actors::{Actor, TextAlign};
use deadsync_chart::ChartData;
use deadsync_core::input::InputSource;
use deadsync_input::{InputEvent, VirtualAction};
use deadsync_score as score_data;
use std::sync::Arc;
use std::time::Instant;

fn press(action: VirtualAction) -> InputEvent {
    let now = Instant::now();
    InputEvent::new(action, 0, true, InputSource::Keyboard, now, 0, now, now)
}

#[test]
fn evaluation_session_emits_a_departure_and_keeps_its_cue_separate() {
    use super::{Screen, ThemeEffect, handle_input, handle_session_input};
    use crate::SimplyLoveTheme;
    use deadsync_core::session_flow::EvaluationOrigin;
    use deadsync_theme::{UiCue, stage::StagePresentation};

    let mut state = super::init(Default::default(), Default::default());
    state.return_to_course = true;
    state.auto_advance_seconds = Some(1.0);
    let start = press(VirtualAction::p1_start);
    assert!(matches!(handle_session_input(&mut state, &start), ThemeEffect::LeaveEvaluation));
    assert!(matches!(handle_input(&mut state, &start), ThemeEffect::None));
    state.auto_advance_seconds = None;
    assert!(matches!(
        handle_input(&mut state, &start),
        ThemeEffect::Navigate(Screen::SelectCourse),
    ));

    let back = press(VirtualAction::p2_back);
    assert!(matches!(handle_session_input(&mut state, &back), ThemeEffect::LeaveEvaluation));
    assert_eq!(
        SimplyLoveTheme.evaluation_departure_cue(EvaluationOrigin::Song),
        Some(UiCue::Confirm),
    );
    assert_eq!(
        SimplyLoveTheme.evaluation_departure_cue(EvaluationOrigin::Course),
        None
    );
}

#[test]
fn fail_label_appends_stream_measure_progress() {
    assert_eq!(&*cached_fail_label_text(125.9, None), "2:05");
    assert_eq!(&*cached_fail_label_text(125.9, Some((3, 8))), "2:05\n3/8");
}

#[test]
fn barely_requires_a_pass_and_sampled_life_strictly_between_zero_and_ten_percent() {
    for (life, expected) in [
        (-0.1, None),
        (0.0, None),
        (0.0001, Some(0)),
        (0.05, Some(0)),
        (0.0999, Some(0)),
        (0.1, None),
        (1.0, None),
    ] {
        let history = [(0.0, life), (100.0, life)];
        assert_eq!(
            super::barely_marker_sample(&history, 0.0, 100.0, false),
            expected
        );
        assert_eq!(
            super::barely_marker_sample(&history, 0.0, 100.0, true),
            None
        );
    }
    assert_eq!(super::barely_marker_sample(&[], 0.0, 100.0, false), None);
    assert_eq!(
        super::barely_marker_sample(&[(0.0, 0.05)], 0.0, 0.0, false),
        None
    );
}

#[test]
fn barely_uses_the_first_minimum_of_the_same_hundred_samples_as_the_life_line() {
    let history = [(0.0, 0.5), (60.0, 0.05), (70.0, 0.05), (110.0, 0.5)];
    assert_eq!(
        super::barely_marker_sample(&history, 10.0, 110.0, false),
        Some(50)
    );
    for width in [300.0, 610.0] {
        let points = graph_display_life_points(&history, 10.0, -2.0, 110.0, width, 64.0)
            .expect("valid life graph");
        let (_, left, step) = super::graph_display_life_layout(10.0, -2.0, 110.0, width)
            .expect("valid life graph layout");
        assert_eq!(points[50][0], 50.0_f32.mul_add(step, left));
        assert!((points[50][1] - 61.8).abs() < 0.0001);
    }
    // ITGmania samples i / 100, not i / 99: neither the endpoint nor a
    // short dip between sample times should trigger the marker.
    let end_dip = [(0.0, 0.5), (99.0, 0.5), (100.0, 0.05)];
    let short_dip = [(0.0, 0.5), (49.0, 0.5), (49.5, 0.05), (50.0, 0.5)];
    assert_eq!(
        super::barely_marker_sample(&end_dip, 0.0, 100.0, false),
        None
    );
    assert_eq!(
        super::barely_marker_sample(&short_dip, 0.0, 100.0, false),
        None
    );
}

#[test]
fn barely_matches_simply_loves_bounce_and_arrow_pulse() {
    for (elapsed_us, expected_y, expected_alpha) in [
        (0_i64, 12.0, 0.0),
        (2_000_000, 12.0, 0.0),
        (2_100_000, 19.5, 0.25),
        (2_200_000, 42.0, 1.0),
        (2_300_000, 30.75, 1.0),
        (2_400_000, 27.0, 1.0),
        (2_500_000, 30.75, 1.0),
        (2_600_000, 42.0, 1.0),
        (3_000_000, 42.0, 1.0),
    ] {
        let [text, arrow] = super::build_barely_marker([123.0, 32.0], elapsed_us as f32 / 1e6);
        let Actor::Text {
            offset,
            color,
            scale,
            ..
        } = text
        else {
            panic!("Barely text missing");
        };
        assert_eq!(offset[0], 123.0);
        assert!((offset[1] - expected_y).abs() < 0.0001, "at {elapsed_us}us");
        assert!((color[3] - expected_alpha).abs() < 0.00001);
        assert_eq!(scale, [0.75; 2]);
        let Actor::Sprite {
            offset: arrow_offset,
            scale,
            rot_z_deg,
            ..
        } = arrow
        else {
            panic!("Barely arrow missing");
        };
        assert_eq!(arrow_offset, [offset[0], offset[1] + 10.0]);
        assert_eq!(scale, [0.5; 2]);
        assert_eq!(rot_z_deg, -90.0);
    }
    for (elapsed, expected_alpha) in [(3.0, 1.0), (3.25, 0.6), (3.5, 0.2), (4.0, 1.0)] {
        let [_, Actor::Sprite { tint, .. }] = super::build_barely_marker([0.0, 32.0], elapsed)
        else {
            panic!("Barely arrow missing");
        };
        assert!((tint[3] - expected_alpha).abs() < 0.00001);
    }
}

#[test]
fn step_artist_text_trims_deduplicates_and_cycles() {
    let text = super::StepArtistText::new(" Alice ", "Alice", " Challenge ");

    assert_eq!(text.len(), 2);
    assert_eq!(text.joined.as_ref(), "Alice\nChallenge");
    assert_eq!(
        text.cycled(0.0).map(std::convert::AsRef::as_ref),
        Some("Alice")
    );
    assert_eq!(
        text.cycled(2.0).map(std::convert::AsRef::as_ref),
        Some("Challenge")
    );
    assert_eq!(
        text.cycled(4.0).map(std::convert::AsRef::as_ref),
        Some("Alice")
    );
}

#[test]
fn step_artist_text_handles_empty_sources_and_invalid_time() {
    let empty = super::StepArtistText::new(" ", "", "  ");
    assert_eq!(empty.len(), 0);
    assert!(empty.joined.is_empty());
    assert!(empty.cycled(0.0).is_none());

    let text = super::StepArtistText::new("Author", "", "");
    assert_eq!(
        text.cycled(f32::NAN).map(std::convert::AsRef::as_ref),
        Some("Author")
    );
    assert_eq!(
        text.cycled(f32::INFINITY).map(std::convert::AsRef::as_ref),
        Some("Author")
    );
    assert_eq!(
        text.cycled(-1.0).map(std::convert::AsRef::as_ref),
        Some("Author")
    );
}

#[test]
fn result_text_compiles_shared_actor_fields() {
    let text = super::ResultText::new(
        16,
        "Artist",
        Some(std::path::Path::new("Songs/Pack/Song/banner.png")),
        "Title Mix".to_owned(),
        "Title Mix".to_owned(),
    );

    assert_eq!(text.meter.as_ref(), "16");
    assert_eq!(text.artist.as_ref(), "Artist");
    assert!(text.banner_key.is_some());
    assert_eq!(text.full_title(false).as_ref(), "Title Mix");
    assert!(Arc::ptr_eq(text.full_title(false), text.full_title(true)));

    let translated = super::ResultText::new(
        9,
        "Artist",
        None,
        "Original".to_owned(),
        "Translated".to_owned(),
    );
    assert_eq!(translated.full_title(true).as_ref(), "Translated");
    assert!(!Arc::ptr_eq(
        translated.full_title(false),
        translated.full_title(true)
    ));
}

#[test]
fn elapsed_sync_retains_timer_text_until_the_visible_second_changes() {
    let mut state = super::init(Default::default(), Default::default());
    super::sync_elapsed(&mut state, 65.1, 3_600.0);
    let session_text = state.session_timer.text().to_owned();

    assert_eq!(super::elapsed_times(&state), (65.1, 3_600.0));
    assert_eq!(session_text, "01:05");
    assert_eq!(state.gameplay_timer.text(), "1:00:00");

    super::sync_elapsed(&mut state, 65.9, 3_600.9);
    assert_eq!(state.session_timer.text(), session_text);

    super::sync_elapsed(&mut state, 66.0, 3_601.0);
    assert_eq!(state.session_timer.text(), "01:06");
    assert_ne!(state.session_timer.text(), session_text);
}

#[test]
fn result_dialog_pages_wrap_without_rebuilding_immutable_keys() {
    let keys: Box<[Arc<str>]> =
        vec![Arc::from("first"), Arc::from("second")].into_boxed_slice();
    let mut dialog = super::ResultDialog::new(keys).unwrap();
    let first_key = Arc::clone(&dialog.texture_keys[0]);

    assert_eq!(dialog.page, 0);
    assert!(dialog.shift_page(-1));
    assert_eq!(dialog.page, 1);
    assert_eq!(dialog.page_text.as_ref(), "2 / 2");
    assert!(dialog.shift_page(1));
    assert_eq!(dialog.page, 0);
    assert!(Arc::ptr_eq(&first_key, &dialog.texture_keys[0]));
}

#[test]
fn result_dialog_and_event_overlays_open_sequentially() {
    let mut state = super::init(Default::default(), Default::default());
    state.event_overlay_visible = true;
    state.result_dialogs[0] =
        super::ResultDialog::new(vec![Arc::<str>::from("result")].into_boxed_slice());

    assert!(!super::show_pending_result_dialogs(&mut state));
    assert!(!state.result_dialog_visible);
    assert!(matches!(
        super::update(&mut state, 0.0),
        super::ThemeEffect::None
    ));
    super::dismiss_event_overlay(&mut state);
    assert!(state.result_dialog_visible);
    assert!(!state.event_overlay_visible);
    assert!(matches!(
        super::update(&mut state, 0.0),
        super::ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlaySfx("assets/sounds/prompt.ogg")
        ))
    ));
    assert!(matches!(
        super::update(&mut state, 0.0),
        super::ThemeEffect::None
    ));

    state.event_overlay_pending = true;
    super::dismiss_result_dialogs(&mut state);
    assert!(!state.result_dialog_visible);
    assert!(state.event_overlay_visible);
    assert!(state.result_dialogs[0].is_none());
    assert!(matches!(
        super::update(&mut state, 0.0),
        super::ThemeEffect::None
    ));
}

#[test]
fn result_dialog_input_pages_and_dismisses_before_normal_evaluation_actions() {
    let mut state = super::init(Default::default(), Default::default());
    state.result_dialogs[0] = super::ResultDialog::new(
        vec![Arc::<str>::from("first"), Arc::<str>::from("second")].into_boxed_slice(),
    );
    assert!(super::show_pending_result_dialogs(&mut state));
    assert!(matches!(
        super::update(&mut state, 0.0),
        super::ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlaySfx("assets/sounds/prompt.ogg")
        ))
    ));

    assert!(matches!(
        super::handle_input(&mut state, &press(VirtualAction::p1_right)),
        crate::SimplyLoveEffect::None
    ));
    assert_eq!(state.result_dialogs[0].as_ref().unwrap().page, 1);
    assert!(matches!(
        super::update(&mut state, 0.0),
        super::ThemeEffect::None
    ));

    assert!(matches!(
        super::handle_input(&mut state, &press(VirtualAction::p1_start)),
        crate::SimplyLoveEffect::None
    ));
    assert!(!state.result_dialog_visible);
    assert!(state.result_dialogs[0].is_none());
}

#[test]
fn scatter_cycle_includes_quantization_and_real_foot_parity() {
    assert_eq!(
        eval_graph_cycle(false, false),
        vec![
            EvalGraphPane::Itg,
            EvalGraphPane::Arrow,
            EvalGraphPane::Quant,
            EvalGraphPane::FootParity,
        ]
    );
    assert_eq!(eval_graph_pane_label(EvalGraphPane::Quant), "Quantization");
    assert_eq!(eval_graph_pane_label(EvalGraphPane::FootParity), "Foot");
}

#[test]
fn fail_label_centers_each_line() {
    let Actor::Text { align_text, .. } = build_fail_label_text("9:49\n23/352".into(), 0.0, 0.0)
    else {
        panic!("failure label should be text");
    };
    assert_eq!(align_text, TextAlign::Center);
}

#[test]
fn prepared_score_service_selects_boogiestats_labels() {
    i18n::init_for_tests();

    assert_eq!(
        submit_footer_gs_label_for(SimplyLoveGrooveStatsService::BoogieStats),
        crate::i18n::tr("SubmitStatus", "BSLabel")
    );
    assert_eq!(
        active_groovestats_service_name(SimplyLoveGrooveStatsService::BoogieStats),
        "BoogieStats"
    );
}

#[test]
fn retry_availability_uses_prepared_submission_status() {
    let mut state = super::init(Default::default(), Default::default());
    assert!(!submission_retry_available(&state));

    state.submissions[0].groovestats_status =
        Some(score_data::GrooveStatsSubmitUiStatus::NetworkError);
    assert!(submission_retry_available(&state));

    state.submissions[0].groovestats_status =
        Some(score_data::GrooveStatsSubmitUiStatus::Submitted);
    assert!(!submission_retry_available(&state));

    state.submissions[1].arrowcloud_status =
        Some(score_data::ArrowCloudSubmitUiStatus::TimedOut);
    assert!(submission_retry_available(&state));
}

#[test]
fn leaderboard_requests_are_plain_screen_state() {
    let mut state = super::init(Default::default(), Default::default());
    assert_eq!(leaderboard_requests(&state), [false, false]);

    state.leaderboards_requested[1] = true;
    assert_eq!(leaderboard_requests(&state), [false, true]);
}

#[test]
fn partial_runtime_view_retains_clean_subviews() {
    let mut state = super::init(Default::default(), Default::default());
    state.context.players[0].display_name = "Retained".to_owned();
    state.favorites = [true, false];
    state.groovestats_service = SimplyLoveGrooveStatsService::BoogieStats;
    let mut submissions: [crate::views::EvaluationSubmissionView; 2] =
        std::array::from_fn(|_| crate::views::EvaluationSubmissionView::default());
    submissions[0].groovestats_status = Some(score_data::GrooveStatsSubmitUiStatus::Submitted);
    let view = EvaluationRuntimeView {
        submissions: Some(submissions),
        ..Default::default()
    };

    sync_runtime_view(&mut state, view);

    assert_eq!(state.context.players[0].display_name, "Retained");
    assert_eq!(state.favorites, [true, false]);
    assert_eq!(
        state.groovestats_service,
        SimplyLoveGrooveStatsService::BoogieStats
    );
    assert_eq!(
        state.submissions[0].groovestats_status,
        Some(score_data::GrooveStatsSubmitUiStatus::Submitted)
    );

    sync_runtime_view(&mut state, EvaluationRuntimeView::default());
    assert_eq!(
        state.submissions[0].groovestats_status,
        Some(score_data::GrooveStatsSubmitUiStatus::Submitted)
    );
}

#[test]
fn nice69_buf_matches_string_contains_semantics() {
    // The allocation-free Nice69Buf must agree with the old
    // `format!(...).contains("69")` / `to_string().contains("69")` logic.
    let mut buf = Nice69Buf::new();

    // Integer decimal renderings.
    assert!(buf.has_display(69u32));
    assert!(buf.has_display(169u32));
    assert!(buf.has_display(690u32));
    assert!(buf.has_display(1692u32));
    assert!(!buf.has_display(96u32)); // reversed digits must NOT match
    assert!(!buf.has_display(609u32)); // dot/zero break adjacency
    assert!(!buf.has_display(0u32));
    assert!(buf.has_display(-69i32)); // sign does not affect the "69" run

    // Two-decimal float rendering, mirroring `{:.2}`.
    assert!(buf.has_fixed2(69.00)); // "69.00"
    assert!(buf.has_fixed2(12.69)); // ".69" fractional
    assert!(!buf.has_fixed2(6.90)); // "6.90" — dot breaks 6|9 adjacency
    assert!(!buf.has_fixed2(12.34));
}

#[test]
fn nice_eligibility_is_compiled_and_preserved_by_state_clone() {
    let mut state = super::init(Default::default(), Default::default());
    assert_eq!(state.nice_scores, [false; 2]);

    state.nice_scores = [true, false];
    assert_eq!(state.nice_scores, [true, false]);
}

fn test_course_graph_stage(song_last_second: f32) -> CourseGraphStage {
    CourseGraphStage {
        chart: Arc::new(ChartData {
            radar_numerators: [0.0; 5],
            chart_type: "dance-single".to_string(),
            difficulty: "Hard".to_string(),
            description: String::new(),
            chart_name: String::new(),
            meter: 10,
            step_artist: String::new(),
            music_file: String::new(),
            music_path: None,
            short_hash: String::new(),
            stats: deadsync_chart::ArrowStats::default(),
            tech_counts: deadsync_chart::TechCounts::default(),
            mines_nonfake: 0,
            stamina_counts: deadsync_chart::StaminaCounts::default(),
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
        }),
        song_last_second,
        step_seconds: song_last_second,
    }
}

#[test]
fn course_graph_stage_spans_match_trail_entry_seconds() {
    let stages = [
        test_course_graph_stage(10.0),
        test_course_graph_stage(30.0),
        test_course_graph_stage(10.0),
    ];

    let spans = course_graph_stage_spans(&stages, 500.0);

    assert_eq!(spans.len(), 3);
    assert!((spans[0].0 - 0.0).abs() < 0.001);
    assert!((spans[0].1 - 100.0).abs() < 0.001);
    assert!((spans[1].0 - 100.0).abs() < 0.001);
    assert!((spans[1].1 - 300.0).abs() < 0.001);
    assert!((spans[2].0 - 400.0).abs() < 0.001);
    assert!((spans[2].1 - 100.0).abs() < 0.001);
}

fn test_course_density_stage(song_last_second: f32, max_nps: f64) -> CourseGraphStage {
    let mut stage = test_course_graph_stage(song_last_second);
    let chart = Arc::make_mut(&mut stage.chart);
    chart.max_nps = max_nps;
    chart.measure_nps_vec = vec![max_nps, max_nps, 0.0];
    chart.measure_seconds_vec = vec![0.0, song_last_second * 0.5, song_last_second];
    stage
}

#[test]
fn course_density_fills_width_at_rate_and_uses_course_peak() {
    let stages = [
        test_course_density_stage(10.0, 5.0),
        test_course_density_stage(10.0, 10.0),
    ];

    let mesh = build_course_density_graph_mesh(&stages, 200.0, 64.0, 1.5)
        .expect("course density mesh");
    let max_x = mesh.iter().map(|v| v.pos[0]).fold(0.0_f32, f32::max);
    let first_stage_top = mesh
        .iter()
        .filter(|v| v.pos[0] < 99.9)
        .map(|v| v.pos[1])
        .fold(f32::INFINITY, f32::min);
    let second_stage_top = mesh
        .iter()
        .filter(|v| v.pos[0] >= 100.0)
        .map(|v| v.pos[1])
        .fold(f32::INFINITY, f32::min);

    assert!((max_x - 200.0).abs() < 0.001);
    assert!((first_stage_top - 32.0).abs() < 0.001);
    assert!(second_stage_top.abs() < 0.001);
}

#[test]
fn life_and_fail_positions_do_not_use_scatter_padding() {
    assert!((eval_graph_x(100.0, 0.0, 100.0, 300.0) - 300.0).abs() < 0.001);
    assert!((eval_graph_x(50.0, 0.0, 100.0, 300.0) - 150.0).abs() < 0.001);
}

#[test]
fn evaluation_life_line_matches_graph_display_sampling_and_offset() {
    let points =
        graph_display_life_points(&[(-2.0, 0.5), (12.0, 1.0)], 2.0, 0.0, 12.0, 120.0, 64.0)
            .expect("valid GraphDisplay samples");

    assert_eq!(points.len(), GRAPH_LIFE_SAMPLE_COUNT);
    assert!((points[0][0] - 20.0).abs() < 0.001);
    assert!((points[GRAPH_LIFE_SAMPLE_COUNT - 1][0] - 120.0).abs() < 0.001);
    // GraphDisplay samples at i/100, so its final i=99 value is just shy
    // of the record endpoint even though it is drawn at the right edge.
    let final_life = 1.0 - (points[GRAPH_LIFE_SAMPLE_COUNT - 1][1] - 1.0) / 64.0;
    assert!((final_life - 0.995).abs() < 0.001);
}

#[test]
fn evaluation_life_sampling_anchors_at_chart_start() {
    let history = [(-2.0, 0.5), (1.0, 0.2), (6.0, 1.0)];

    assert!((life_record_lerp_at(&history, 2.0, 2.0) - 0.5).abs() < 0.001);
    assert!((life_record_lerp_at(&history, 2.0, 4.0) - 0.75).abs() < 0.001);
}

#[test]
fn evaluation_life_sampling_keeps_long_plateau_before_drop() {
    let shift = deadsync_rules::life::LIFE_HISTORY_SAME_TIME_SHIFT;
    let history = [(0.0, 1.0), (60.0 - shift, 1.0), (60.0, 0.8)];

    assert!((life_record_lerp_at(&history, 0.0, 30.0) - 1.0).abs() < 0.001);
    assert!((life_record_lerp_at(&history, 0.0, 59.0) - 1.0).abs() < 0.001);
    assert!((life_record_lerp_at(&history, 0.0, 60.0) - 0.8).abs() < 0.001);
}

#[test]
fn fail_remaining_time_uses_precise_song_end_and_rate() {
    let remaining = fail_seconds_remaining(100.75, 40.25, 1.5);
    assert!((remaining - 40.333_332).abs() < 0.001);
}

#[test]
fn course_graph_stripes_stay_below_scatter_mesh() {
    let stages = [
        test_course_graph_stage(10.0),
        test_course_graph_stage(30.0),
        test_course_graph_stage(10.0),
    ];

    let stripes = course_graph_stripe_actors(&stages, 500.0, 64.0, false);

    assert_eq!(stripes.len(), 2);
    for stripe in stripes {
        let Actor::Sprite { z, .. } = stripe else {
            panic!("course graph stripe should be a quad sprite");
        };
        assert_eq!(
            z, 0,
            "stripe quads are placed in a z=2 parent frame; local z must stay 0 so they do not draw over the z=3 scatter mesh"
        );
    }
}

fn icon_glyph(icon: &CellIcon) -> &'static str {
    match icon {
        CellIcon::Spinner => "◐",
        CellIcon::Hourglass => "⧗",
        CellIcon::Check => "✔",
        CellIcon::Refresh => "↻",
        CellIcon::Rejected => "⊘",
    }
}

fn cell_text(cell: &SubmitFooterCell) -> String {
    let (prefix, suffix) = cell.sprite_render_parts();
    let mut s = String::with_capacity(prefix.len() + suffix.len() + 6);
    s.push_str(prefix);
    s.push_str(icon_glyph(&cell.icon));
    s.push_str(suffix);
    s
}

fn cells_text(cells: &[SubmitFooterCell]) -> Vec<String> {
    cells.iter().map(cell_text).collect()
}

#[test]
fn submit_presentation_reuses_text_until_source_changes() {
    i18n::init_for_tests();
    let mut presentation = super::SubmitPresentation::default();
    let mut source = super::SubmitSource {
        expected_gs: true,
        gs_status: Some(score_data::GrooveStatsSubmitUiStatus::NetworkError),
        record_banner: Some(score_data::GrooveStatsSubmitRecordBanner::PersonalBest),
        gs_retry_secs: Some(4),
        ..Default::default()
    };

    assert!(presentation.sync(source));
    let generation = presentation.generation;
    let prefix = Arc::clone(&presentation.cells[0].prefix);
    assert_eq!(cells_text(&presentation.cells), vec!["[GS ⧗ 4s Network]"]);
    assert_eq!(presentation.record_text.as_deref(), Some("Personal Best!"));
    assert!(presentation.record_font.is_some());

    assert!(!presentation.sync(source));
    assert_eq!(presentation.generation, generation);
    assert!(Arc::ptr_eq(&presentation.cells[0].prefix, &prefix));

    source.gs_retry_secs = Some(3);
    assert!(presentation.sync(source));
    assert_eq!(presentation.generation, generation.wrapping_add(1));
    assert_eq!(cells_text(&presentation.cells), vec!["[GS ⧗ 3s Network]"]);
}

#[test]
fn submit_footer_lines_empty_when_no_backends_expected() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(false, false, None, None, None, None, false, false);
    assert!(cells.is_empty());
}

#[test]
fn submit_footer_lines_pending_with_no_status_yet_shows_spinner() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(true, false, None, None, None, None, false, false);
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ◐]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_single_backend_submitting() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::Submitting),
        None,
        None,
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ◐]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_single_backend_submitted() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::Submitted),
        None,
        None,
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ✔]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_single_backend_rejected() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::Rejected {
            reason: score_data::RejectReason::InvalidScore,
        }),
        None,
        None,
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ⊘ Invalid Score]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_timed_out_no_retry_armed_shows_f5() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::TimedOut),
        None,
        None,
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ↻ F5 Timeout]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_timed_out_with_auto_countdown_shows_hourglass() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::TimedOut),
        None,
        Some(7),
        None,
        true,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ⧗ 7s Timeout]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_timed_out_auto_due_now_shows_spinner() {
    i18n::init_for_tests();
    // The retry tick fires when retry_in_secs hits 0 with auto budget left;
    // the cell collapses to the spinner because the request is on the wire
    // (status will flip to Submitting on the next tick).
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::TimedOut),
        None,
        Some(0),
        None,
        true,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ◐]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_timed_out_after_auto_exhaustion_uses_hourglass() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::TimedOut),
        None,
        Some(12),
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ⧗ 12s Timeout]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_network_error_no_cooldown_shows_f5() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::NetworkError),
        None,
        None,
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ↻ F5 Network]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_network_error_with_cooldown_shows_hourglass() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::NetworkError),
        None,
        Some(4),
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ⧗ 4s Network]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_network_error_zero_cooldown_collapses_to_f5() {
    i18n::init_for_tests();
    // Manual cooldown with no auto budget: Some(0) means cooldown elapsed,
    // user can press F5 now. No countdown rendered.
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::NetworkError),
        None,
        Some(0),
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ↻ F5 Network]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_server_error_includes_http_status() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::ServerError { http_status: 503 }),
        None,
        None,
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ↻ F5 Server 503]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_server_error_with_cooldown_shows_hourglass() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        false,
        Some(score_data::GrooveStatsSubmitUiStatus::ServerError { http_status: 502 }),
        None,
        Some(8),
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![format!("[{} ⧗ 8s Server 502]", submit_footer_gs_label())]
    );
}

#[test]
fn submit_footer_lines_both_backends_both_submitting() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        true,
        Some(score_data::GrooveStatsSubmitUiStatus::Submitting),
        Some(score_data::ArrowCloudSubmitUiStatus::Submitting),
        None,
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![
            format!("[{} ◐]", submit_footer_gs_label()),
            "[AC ◐]".to_string()
        ]
    );
}

#[test]
fn submit_footer_lines_both_backends_both_submitted() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        true,
        Some(score_data::GrooveStatsSubmitUiStatus::Submitted),
        Some(score_data::ArrowCloudSubmitUiStatus::Submitted),
        None,
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![
            format!("[{} ✔]", submit_footer_gs_label()),
            "[AC ✔]".to_string()
        ]
    );
}

#[test]
fn submit_footer_lines_both_backends_mixed_states() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        true,
        Some(score_data::GrooveStatsSubmitUiStatus::Submitted),
        Some(score_data::ArrowCloudSubmitUiStatus::TimedOut),
        None,
        Some(8),
        false,
        true,
    );
    assert_eq!(
        cells_text(&cells),
        vec![
            format!("[{} ✔]", submit_footer_gs_label()),
            "[AC ⧗ 8s Timeout]".to_string()
        ]
    );
}

#[test]
fn submit_footer_lines_both_backends_both_rejected() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        true,
        Some(score_data::GrooveStatsSubmitUiStatus::Rejected {
            reason: score_data::RejectReason::InvalidScore,
        }),
        Some(score_data::ArrowCloudSubmitUiStatus::Rejected {
            reason: score_data::RejectReason::InvalidScore,
        }),
        None,
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![
            format!("[{} ⊘ Invalid Score]", submit_footer_gs_label()),
            "[AC ⊘ Invalid Score]".to_string()
        ]
    );
}

#[test]
fn submit_footer_lines_both_backends_one_done_one_f5() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        true,
        Some(score_data::GrooveStatsSubmitUiStatus::Submitted),
        Some(score_data::ArrowCloudSubmitUiStatus::NetworkError),
        None,
        None,
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![
            format!("[{} ✔]", submit_footer_gs_label()),
            "[AC ↻ F5 Network]".to_string()
        ]
    );
}

#[test]
fn submit_footer_lines_both_backends_one_pending_one_waiting() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        true,
        true,
        Some(score_data::GrooveStatsSubmitUiStatus::Submitting),
        Some(score_data::ArrowCloudSubmitUiStatus::ServerError { http_status: 502 }),
        None,
        Some(4),
        false,
        false,
    );
    assert_eq!(
        cells_text(&cells),
        vec![
            format!("[{} ◐]", submit_footer_gs_label()),
            "[AC ⧗ 4s Server 502]".to_string()
        ]
    );
}

#[test]
fn submit_footer_cell_arrowcloud_label_uses_ac() {
    i18n::init_for_tests();
    let cells = submit_footer_lines(
        false,
        true,
        None,
        Some(score_data::ArrowCloudSubmitUiStatus::Submitted),
        None,
        None,
        false,
        false,
    );
    assert_eq!(cells_text(&cells), vec!["[AC ✔]".to_string()]);
}

#[test]
fn eval_pane_shift_uses_single_cycle_order() {
    let cycle = [
        EvalPane::Standard,
        EvalPane::FaPlus,
        EvalPane::Column,
        EvalPane::MachineRecords,
        EvalPane::QrCode,
        EvalPane::GrooveStats,
        EvalPane::GrooveStatsEx,
        EvalPane::ArrowCloud,
        EvalPane::Timing,
        EvalPane::TimingEx,
        EvalPane::TestInput,
    ];

    for window in cycle.windows(2) {
        assert_eq!(
            eval_pane_shift(window[0], 1, false, true, true, false, false, true),
            window[1]
        );
        assert_eq!(
            eval_pane_shift(window[1], -1, false, true, true, false, false, true),
            window[0]
        );
    }

    assert_eq!(
        eval_pane_shift(
            cycle[cycle.len() - 1],
            1,
            false,
            true,
            true,
            false,
            false,
            true,
        ),
        cycle[0]
    );
    assert_eq!(
        eval_pane_shift(cycle[0], -1, false, true, true, false, false, true),
        cycle[cycle.len() - 1]
    );
}

#[test]
fn eval_pane_shift_adds_itl_pane_when_active() {
    let cycle = [
        EvalPane::Standard,
        EvalPane::FaPlus,
        EvalPane::Column,
        EvalPane::MachineRecords,
        EvalPane::QrCode,
        EvalPane::GrooveStats,
        EvalPane::GrooveStatsEx,
        EvalPane::Itl,
        EvalPane::ArrowCloud,
        EvalPane::Timing,
        EvalPane::TimingEx,
        EvalPane::TestInput,
    ];

    for window in cycle.windows(2) {
        assert_eq!(
            eval_pane_shift(window[0], 1, false, true, true, false, true, true),
            window[1]
        );
        assert_eq!(
            eval_pane_shift(window[1], -1, false, true, true, false, true, true),
            window[0]
        );
    }
}

#[test]
fn eval_pane_shift_adds_srpg_pane_for_event_songs() {
    let cycle = [
        EvalPane::Standard,
        EvalPane::FaPlus,
        EvalPane::Column,
        EvalPane::MachineRecords,
        EvalPane::QrCode,
        EvalPane::GrooveStats,
        EvalPane::GrooveStatsEx,
        EvalPane::Srpg,
        EvalPane::ArrowCloud,
        EvalPane::Timing,
        EvalPane::TimingEx,
        EvalPane::TestInput,
    ];

    for window in cycle.windows(2) {
        assert_eq!(
            eval_pane_shift(window[0], 1, false, true, true, true, false, true),
            window[1]
        );
        assert_eq!(
            eval_pane_shift(window[1], -1, false, true, true, true, false, true),
            window[0]
        );
    }
}

#[test]
fn eval_pane_shift_keeps_hard_ex_cycle_symmetric() {
    let cycle = [
        EvalPane::Standard,
        EvalPane::FaPlus,
        EvalPane::HardEx,
        EvalPane::Column,
        EvalPane::MachineRecords,
        EvalPane::QrCode,
        EvalPane::GrooveStats,
        EvalPane::GrooveStatsEx,
        EvalPane::ArrowCloud,
        EvalPane::Timing,
        EvalPane::TimingEx,
        EvalPane::TimingHardEx,
        EvalPane::TestInput,
    ];

    for window in cycle.windows(2) {
        assert_eq!(
            eval_pane_shift(window[0], 1, true, true, true, false, false, true),
            window[1]
        );
        assert_eq!(
            eval_pane_shift(window[1], -1, true, true, true, false, false, true),
            window[0]
        );
    }

    assert_eq!(
        eval_pane_shift(
            cycle[cycle.len() - 1],
            1,
            true,
            true,
            true,
            false,
            false,
            true,
        ),
        cycle[0]
    );
    assert_eq!(
        eval_pane_shift(cycle[0], -1, true, true, true, false, false, true),
        cycle[cycle.len() - 1]
    );
}

#[test]
fn eval_pane_skip_duplicate_advances_auto_switch_collision() {
    let panes = eval_pane_cycle(false, false, true, false, false, false, false, false);

    assert_eq!(
        eval_pane_skip_duplicate(EvalPane::GrooveStats, EvalPane::GrooveStats, 1, &panes),
        EvalPane::GrooveStatsEx
    );
}

#[test]
fn stage_in_stinger_uses_failed_text_for_disqualified_runs() {
    assert_eq!(
        stage_in_stinger_texture_key(false, true),
        Some("evaluation/failed.png")
    );
}

#[test]
fn stage_in_stinger_keeps_failed_text_when_failed() {
    assert_eq!(
        stage_in_stinger_texture_key(true, true),
        Some("evaluation/failed.png")
    );
}

#[test]
fn ecs15_evaluation_uses_dedicated_pass_and_fail_cues() {
    use super::entry_sfx;
    use crate::SimplyLoveTheme;
    use crate::visual_styles;
    use crate::views::{SimplyLoveVisualPolicyView, VisualBackgroundView};
    use deadsync_config::theme::{SrpgVariant, VisualStyle};
    use deadsync_theme::evaluation::ThemeEvaluation;
    assert_eq!(
        entry_sfx(false, VisualStyle::Srpg9, SrpgVariant::Ecs15, false),
        Some(visual_styles::ECS15_EVAL_PASSED_SFX.into())
    );
    assert_eq!(
        entry_sfx(true, VisualStyle::Srpg9, SrpgVariant::Ecs15, false),
        Some(visual_styles::ECS15_EVAL_FAILED_SFX.into())
    );
    assert_eq!(
        entry_sfx(false, VisualStyle::Srpg9, SrpgVariant::Srpg10, false),
        Some(visual_styles::SRPG10_EVAL_PASSED_SFX.into())
    );

    crate::tests::init_paths();
    let mut state =
        SimplyLoveTheme::init_evaluation(Default::default(), Default::default(), 0);
    let ecs15 = SimplyLoveVisualPolicyView {
        background: VisualBackgroundView::Ecs15,
        ..Default::default()
    };
    let (_, cue) = SimplyLoveTheme::prepare_evaluation_audio(&mut state, true, ecs15, false);
    assert_eq!(cue, Some(visual_styles::ECS15_EVAL_FAILED_SFX.into()));

    let srpg10 = SimplyLoveVisualPolicyView {
        srpg10_tint: true,
        ..Default::default()
    };
    let (_, cue) = SimplyLoveTheme::prepare_evaluation_audio(&mut state, false, srpg10, false);
    assert_eq!(cue, Some(visual_styles::SRPG10_EVAL_PASSED_SFX.into()));

    let (deferred, cue) =
        SimplyLoveTheme::prepare_evaluation_audio(&mut state, false, Default::default(), false);
    assert!(cue.is_none());
    assert_eq!(deferred.count(), 0);
}

#[cfg(test)]
mod input_audio_effect_tests {
    use super::super::{Screen, ThemeEffect, favorite_toggle_effect, prepend_sfx, profile_data};
    use deadsync_theme::AudioRequest;

    fn assert_sfx_then(effect: ThemeEffect, expected_path: &str, expected_next: Screen) {
        let ThemeEffect::Batch(effects) = effect else {
            panic!("sound followed by navigation should be an ordered batch");
        };

        assert_eq!(effects.len(), 2);
        assert!(matches!(
            &effects[0],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                AudioRequest::PlaySfx(path)
            )) if *path == expected_path
        ));
        assert!(matches!(effects[1], ThemeEffect::Navigate(screen) if screen == expected_next));
    }

    #[test]
    fn nice_sfx_uses_entry_selection_once() {
        let mut state = super::super::init(Default::default(), Default::default());
        state.nice_scores = [true, false];
        state.sfx_paths.nice = Some("selected/nice.ogg".into());
        state.context.policy.machine_nice_sound = false;
        assert!(matches!(
            super::super::sync_nice_sfx(&mut state),
            ThemeEffect::None
        ));
        state.context.policy.machine_nice_sound = true;
        assert!(matches!(
            super::super::sync_nice_sfx(&mut state),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                AudioRequest::PlayScreenSfxPath(path)
            )) if path == std::path::Path::new("selected/nice.ogg")
        ));
        assert!(matches!(
            super::super::sync_nice_sfx(&mut state),
            ThemeEffect::None
        ));
    }

    #[test]
    fn missing_nice_sfx_does_not_pick_a_late_replacement() {
        let mut state = super::super::init(Default::default(), Default::default());
        state.nice_scores = [true, true];
        state.context.policy.machine_nice_sound = true;
        assert!(matches!(
            super::super::sync_nice_sfx(&mut state),
            ThemeEffect::None
        ));
        state.sfx_paths.nice = Some("late/nice.ogg".into());
        assert!(matches!(
            super::super::sync_nice_sfx(&mut state),
            ThemeEffect::None
        ));
    }

    #[test]
    fn favorite_sfx_keys_precede_following_effect() {
        for path in [
            "assets/sounds/start.ogg",
            "assets/sounds/common_invalid.ogg",
        ] {
            assert_sfx_then(
                prepend_sfx(Some(path), ThemeEffect::Navigate(Screen::SelectCourse)),
                path,
                Screen::SelectCourse,
            );
        }
    }

    #[test]
    fn standalone_sfx_has_no_empty_trailing_effect() {
        let effect = prepend_sfx(Some("assets/sounds/start.ogg"), ThemeEffect::None);

        assert!(matches!(
            effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                AudioRequest::PlaySfx(path)
            )) if path == "assets/sounds/start.ogg"
        ));
    }

    #[test]
    fn absent_sfx_leaves_effect_unchanged() {
        let effect = prepend_sfx(None, ThemeEffect::Navigate(Screen::SelectCourse));

        assert!(matches!(
            effect,
            ThemeEffect::Navigate(Screen::SelectCourse)
        ));
    }

    #[test]
    fn favorite_sfx_and_navigation_stay_flat_and_ordered() {
        let navigation = prepend_sfx(
            Some("assets/sounds/start.ogg"),
            ThemeEffect::Navigate(Screen::SelectMusic),
        );
        let effect = prepend_sfx(Some("assets/sounds/common_invalid.ogg"), navigation);
        let ThemeEffect::Batch(effects) = effect else {
            panic!("favorite and navigation sounds should remain ordered");
        };

        assert_eq!(effects.len(), 3);
        assert!(matches!(
            &effects[0],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                AudioRequest::PlaySfx(path)
            )) if *path == "assets/sounds/common_invalid.ogg"
        ));
        assert!(matches!(
            &effects[1],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                AudioRequest::PlaySfx(path)
            )) if *path == "assets/sounds/start.ogg"
        ));
        assert!(matches!(
            effects[2],
            ThemeEffect::Navigate(Screen::SelectMusic)
        ));
    }

    #[test]
    fn favorite_sound_precedes_typed_persistence() {
        let effect = favorite_toggle_effect(profile_data::PlayerSide::P2, true);
        let ThemeEffect::Batch(effects) = effect else {
            panic!("favorite sound and persistence should remain ordered");
        };

        assert!(matches!(
            &effects[0],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                AudioRequest::PlaySfx(path)
            )) if *path == "assets/sounds/start.ogg"
        ));
        assert!(matches!(
            &effects[1],
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
                crate::SimplyLoveProfileRequest::ToggleEvaluationFavorite { side }
            )) if *side == profile_data::PlayerSide::P2
        ));
    }
}
