use super::*;
use crate::runtime_regression_tests::{regression_payload_with_segments, regression_song};

#[test]
fn course_entry_keeps_the_selected_difficulty_when_notes_share_a_hash() {
    let mut song = regression_song();
    song.charts[0].difficulty = "Easy".into();
    song.charts[0].meter = 5;
    let mut medium = song.charts[0].clone();
    medium.difficulty = "Medium".into();
    medium.meter = 7;
    song.charts.push(medium);

    let plan = CourseStagePlan {
        song: Arc::new(song),
        chart_index: 1,
        modifiers: String::new(),
        gain_seconds: 0.0,
        gain_lives: 0,
    };
    let stage = course_stage_runtime_from_plan(plan, "dance-single").unwrap();
    let entry = crate::stage_charts::gameplay_chart_entry_plan(
        &stage.song,
        stage.steps_index,
        stage.preferred_difficulty_index,
        crate::GameplayInputPlayStyle::Single,
        crate::GameplayInputPlayerSide::P1,
    );
    assert_eq!(entry.chart_indices, [1; MAX_PLAYERS]);
    assert_eq!(entry.charts[0].difficulty, "Medium");
    assert_eq!(entry.charts[0].meter, 7);
}

#[test]
fn reload_borrows_the_active_stage_and_retains_the_canonical_cursor() {
    let song = Arc::new(regression_song());
    let chart = &song.charts[0];
    let mut run = CourseRun::prepare(
        CourseSessionPlan {
            path: "tests/course.crs".into(),
            score_hash: "test-hash".into(),
            course_difficulty_name: "Hard".into(),
            course_meter: Some(8),
            course_type: CourseType::Oni,
            lives: 4,
            stages: [1, 2]
                .map(|gain_lives| CourseStagePlan {
                    song: Arc::clone(&song),
                    chart_index: 0,
                    modifiers: format!("stage-{gain_lives}"),
                    gain_seconds: 0.0,
                    gain_lives,
                })
                .into(),
        },
        "dance-single",
        |_, _, _| panic!("a single chart only needs its metadata"),
    )
    .unwrap()
    .unwrap();
    run.progress.finish_entry(false);

    let reload = run.entry(true);
    let next = run.entry(false);
    assert!(std::ptr::eq(reload.next_stage().unwrap(), &run.stages[0]));
    assert!(std::ptr::eq(next.next_stage().unwrap(), &run.stages[1]));
    assert_eq!(reload.stage_number(), 1);
    assert_eq!(next.stage_number(), 2);
    assert_eq!(reload.finite_stage_count(), Some(2));
    assert!(reload.lead_in_timing().is_none());
    let lead_in = next.lead_in_timing().unwrap();
    assert_eq!(lead_in.min_seconds_to_step, 4.0);
    assert_eq!(lead_in.min_seconds_to_music, 0.0);
    assert_eq!(
        reload.life_config(&chart.chart_type),
        [CourseLifeConfig::Battery {
            total_lives: 4,
            reward_lives: 1,
        }; MAX_PLAYERS],
    );
    assert_eq!(
        next.life_config(&chart.chart_type),
        [CourseLifeConfig::Battery {
            total_lives: 4,
            reward_lives: 2,
        }; MAX_PLAYERS],
    );
    assert_eq!(run.progress.next_stage_index(), 1);
}

#[test]
fn second_participant_missing_chart_does_not_commit_first_participants_totals() {
    let mut song = regression_song();
    song.charts[0].chart_type = "dance-routine".into();
    let song = Arc::new(song);
    let plan = CourseStagePlan {
        chart_index: 0,
        song,
        modifiers: String::new(),
        gain_seconds: 0.0,
        gain_lives: 0,
    };
    let mut stage = course_stage_runtime_from_plan(plan, "dance-routine").unwrap();
    stage.steps_index[1] = usize::MAX;
    let mut totals = [CourseDisplayTotals::default(); MAX_PLAYERS];
    let error = add_course_stage_totals_with_loader(
        &mut totals,
        &mut stage,
        "dance-routine",
        &mut |_, _, _| {
            Ok(vec![regression_payload_with_segments(
                Default::default(),
                96,
            )])
        },
    )
    .unwrap_err();
    assert!(error.contains("is missing"));
    for total in totals {
        assert_eq!(total.total_steps, 0);
        assert_eq!(total.possible_grade_points, 0);
    }
}
