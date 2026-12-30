use super::{
    NavigationPolicy, OverlayPhase, OverlayState, OverlayStateData, RowDisposition, RowPhase,
    RowState, RowText, Summary, build_overlay_text, can_save, confidence_threshold_percent,
    refresh_row_text, result_text, review_choice_delta, row_disposition,
};
use crate::SimplyLoveEffect as ThemeEffect;
use deadlib_present::actors::{Actor, TextContent};
use deadsync_core::input::InputSource;
use deadsync_input::{InputEvent, VirtualAction};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

fn pack_row(bias_ms: f64, confidence: f64) -> RowState {
    let mut row = RowState {
        simfile_path: PathBuf::from("Songs/Test/song.ssc"),
        text: RowText {
            title: TextContent::Static("1. Test Song"),
            chart: TextContent::Static("Challenge"),
            bar: TextContent::Static(""),
            result: TextContent::Static(""),
        },
        total_beats: 100,
        beats_processed: 100,
        final_bias_ms: Some(bias_ms),
        final_confidence: Some(confidence),
        cached: false,
        phase: RowPhase::Ready,
        error_text: None,
    };
    refresh_row_text(&mut row, 0.80);
    row
}

fn overlay(phase: OverlayPhase) -> OverlayState {
    let rows = vec![pack_row(12.5, 0.87)];
    let summary = Summary {
        analyzed: 1,
        total: 1,
        eligible: 1,
        ..Summary::default()
    };
    OverlayState::Visible(Box::new(OverlayStateData {
        rows,
        summary,
        text: build_overlay_text("Test Pack", summary, 0.80, phase, 0),
        scroll_index: 0,
        auto_follow: false,
        yes_selected: true,
        phase,
        min_confidence: 0.80,
        owner: crate::SimplyLoveSyncOwner::SelectMusicPack,
        current_row: None,
        menu_lr_chord: crate::screens::input::MenuLrChordTracker::default(),
        nav_hold: None,
        presentation_revision: 0,
        presentation: RefCell::new(None),
    }))
}

fn press(action: VirtualAction) -> InputEvent {
    let now = Instant::now();
    InputEvent::new(action, 0, true, InputSource::Keyboard, now, 0, now, now)
}

fn scrollable_overlay(phase: OverlayPhase) -> OverlayState {
    let mut state = overlay(phase);
    let OverlayState::Visible(data) = &mut state else {
        unreachable!();
    };
    data.rows = (0..20).map(|_| pack_row(12.5, 0.87)).collect();
    data.summary.total = data.rows.len();
    data.scroll_index = 5;
    super::refresh_pagination_text(data);
    state
}

fn scroll_index(state: &OverlayState) -> usize {
    let OverlayState::Visible(data) = state else {
        panic!("overlay must remain visible");
    };
    data.scroll_index
}

#[test]
fn pack_sync_held_navigation_uses_overlay_timing_and_stops_on_release() {
    for phase in [
        OverlayPhase::Running,
        OverlayPhase::Review,
        OverlayPhase::Result,
    ] {
        for (action, delta) in [
            (VirtualAction::p1_up, -1),
            (VirtualAction::p1_menu_up, -1),
            (VirtualAction::p2_up, -1),
            (VirtualAction::p2_menu_up, -1),
            (VirtualAction::p1_down, 1),
            (VirtualAction::p1_menu_down, 1),
            (VirtualAction::p2_down, 1),
            (VirtualAction::p2_menu_down, 1),
        ] {
            let mut state = scrollable_overlay(phase);
            let mut effects = Vec::new();
            let event = press(action);
            super::handle_input(
                &mut state,
                &event,
                NavigationPolicy::default(),
                &mut effects,
            );
            assert_eq!(scroll_index(&state) as isize, 5 + delta);
            assert_eq!(effects.len(), 1);
            assert!(!super::update(&mut state, 0.374));
            assert!(super::update(&mut state, 0.002));
            assert_eq!(scroll_index(&state) as isize, 5 + 2 * delta);
            assert!(!super::update(&mut state, 0.123));
            assert!(super::update(&mut state, 0.002));
            assert_eq!(scroll_index(&state) as isize, 5 + 3 * delta);
            let OverlayState::Visible(data) = &state else {
                unreachable!()
            };
            assert_eq!(data.presentation_revision, 3);
            assert_eq!(
                data.text.pagination.as_deref(),
                super::pagination_text(
                    data.rows.len(),
                    data.scroll_index,
                    super::view_rows(data)
                )
                .as_deref()
            );

            super::handle_input(
                &mut state,
                &InputEvent {
                    pressed: false,
                    ..event
                },
                NavigationPolicy::default(),
                &mut effects,
            );
            assert!(!super::update(&mut state, 1.0));
            assert_eq!(scroll_index(&state) as isize, 5 + 3 * delta);
        }
    }
}

#[test]
fn pack_sync_held_navigation_reverses_and_clamps_at_list_edges() {
    let mut state = scrollable_overlay(OverlayPhase::Review);
    let mut effects = Vec::new();
    let navigation = NavigationPolicy::default();
    let down = press(VirtualAction::p1_menu_down);
    super::handle_input(&mut state, &down, navigation, &mut effects);
    assert!(super::update(&mut state, 0.376));
    assert_eq!(scroll_index(&state), 7);
    super::handle_input(
        &mut state,
        &press(VirtualAction::p2_menu_up),
        navigation,
        &mut effects,
    );
    super::handle_input(
        &mut state,
        &InputEvent {
            pressed: false,
            ..down
        },
        navigation,
        &mut effects,
    );
    assert!(!super::update(&mut state, 0.374));
    assert!(super::update(&mut state, 0.002));
    assert_eq!(scroll_index(&state), 5);
    for _ in 0..5 {
        assert!(super::update(&mut state, 0.125));
    }
    assert_eq!(scroll_index(&state), 0);
    assert!(!super::update(&mut state, 1.0));
    super::handle_input(&mut state, &down, navigation, &mut effects);
    // A slow frame still advances only one row, just like other menus.
    assert!(super::update(&mut state, 10.0));
    assert_eq!(scroll_index(&state), 2);
    for _ in 0..20 {
        super::update(&mut state, 0.126);
    }
    assert_eq!(scroll_index(&state), 20 - super::VIEW_ROWS_REVIEW);
    assert!(!super::update(&mut state, 0.125));
}

#[test]
fn pack_sync_held_navigation_respects_menu_policy_and_phase_changes() {
    let mut state = scrollable_overlay(OverlayPhase::Running);
    let mut effects = Vec::new();
    let navigation = NavigationPolicy {
        only_dedicated_menu_buttons: true,
        three_key_navigation: true,
    };
    super::handle_input(
        &mut state,
        &press(VirtualAction::p1_down),
        navigation,
        &mut effects,
    );
    assert!(!super::update(&mut state, 1.0));
    assert_eq!(scroll_index(&state), 5);
    let right = press(VirtualAction::p1_menu_right);
    super::handle_input(&mut state, &right, navigation, &mut effects);
    assert!(super::update(&mut state, 0.376));
    assert_eq!(scroll_index(&state), 7);
    super::apply_event(&mut state, crate::SimplyLoveSyncEvent::Finished);
    assert!(!super::update(&mut state, 1.0));
    super::handle_input(&mut state, &right, navigation, &mut effects);
    assert!(!super::update(&mut state, 1.0));
    let OverlayState::Visible(data) = &state else {
        unreachable!()
    };
    assert!(!data.yes_selected);
    assert_eq!(data.scroll_index, 7);

    super::handle_input(
        &mut state,
        &press(VirtualAction::p1_menu_down),
        navigation,
        &mut effects,
    );
    let OverlayState::Visible(data) = &mut state else {
        unreachable!()
    };
    assert!(super::prepare_save(data, false).is_some());
    assert!(!super::update(&mut state, 1.0));
    let _ = super::hide(&mut state);
    assert!(!super::update(&mut state, 1.0));
}

#[test]
fn pack_sync_presentation_reuses_stable_tree_and_rebuilds_for_progress_events() {
    let mut state = overlay(OverlayPhase::Running);
    let mut first = Vec::with_capacity(1);
    assert!(super::push_overlay(
        &mut first,
        &state,
        2,
        deadsync_config::theme::MachineFont::Mega,
    ));
    let Actor::SharedFrame {
        children: first_children,
        ..
    } = &first[0]
    else {
        panic!("pack sync should render one retained tree");
    };
    let first_children = Arc::clone(first_children);

    let mut stable = Vec::with_capacity(1);
    assert!(super::push_overlay(
        &mut stable,
        &state,
        2,
        deadsync_config::theme::MachineFont::Mega,
    ));
    let Actor::SharedFrame {
        children: stable_children,
        ..
    } = &stable[0]
    else {
        panic!("pack sync should remain retained");
    };
    assert!(Arc::ptr_eq(&first_children, stable_children));

    super::apply_event(
        &mut state,
        crate::SimplyLoveSyncEvent::RowBeat {
            index: 0,
            beats_processed: 65,
            total_beats: 128,
        },
    );
    let mut changed = Vec::with_capacity(1);
    assert!(super::push_overlay(
        &mut changed,
        &state,
        2,
        deadsync_config::theme::MachineFont::Mega,
    ));
    let Actor::SharedFrame {
        children: changed_children,
        ..
    } = &changed[0]
    else {
        panic!("pack sync should render one retained tree");
    };
    assert!(!Arc::ptr_eq(&first_children, changed_children));

    let OverlayState::Visible(data) = &state else {
        unreachable!();
    };
    let mut immediate = Vec::with_capacity(96);
    super::push_overlay_unreserved(
        &mut immediate,
        data,
        2,
        deadsync_config::theme::MachineFont::Mega,
    );
    assert_eq!(format!("{changed_children:#?}"), format!("{immediate:#?}"));
}

#[test]
fn pack_sync_row_below_threshold_is_skipped() {
    let row = pack_row(12.5, 0.79);
    assert_eq!(row_disposition(&row, 0.80), RowDisposition::BelowThreshold);
}

#[test]
fn pack_sync_result_text_labels_confidence() {
    let row = pack_row(-2.72, 0.87);
    let text = result_text(&row, 0.80);
    assert!(text.as_str().contains("+3 ms"));
    assert!(!text.as_str().contains("-2.72 ms"));
    assert!(text.as_str().contains("87% confidence"));
}

#[test]
fn pack_sync_uses_same_whole_millisecond_adjustment_as_song_sync() {
    let no_change = pack_row(-0.49, 0.87);
    assert_eq!(row_disposition(&no_change, 0.80), RowDisposition::NoChange);

    let eligible = pack_row(-0.50, 0.87);
    assert_eq!(row_disposition(&eligible, 0.80), RowDisposition::Eligible);
    assert_eq!(super::row_delta_seconds(&eligible), Some(0.001));
}

#[test]
fn pack_sync_row_text_refreshes_at_worker_events() {
    let mut state = overlay(OverlayPhase::Running);

    super::apply_event(
        &mut state,
        crate::SimplyLoveSyncEvent::RowStarted { index: 0 },
    );
    let OverlayState::Visible(overlay) = &state else {
        panic!("pack sync overlay should remain visible");
    };
    assert_eq!(overlay.rows[0].text.bar.as_str(), "Starting");
    assert_eq!(overlay.rows[0].text.result.as_str(), "Working");

    super::apply_event(
        &mut state,
        crate::SimplyLoveSyncEvent::RowBeat {
            index: 0,
            beats_processed: 25,
            total_beats: 100,
        },
    );
    let OverlayState::Visible(overlay) = &state else {
        panic!("pack sync overlay should remain visible");
    };
    assert!(overlay.rows[0].text.bar.as_str().contains("25"));
    assert!(overlay.rows[0].text.bar.as_str().contains("100"));
}

#[test]
fn pack_sync_summary_text_refreshes_at_source_transitions() {
    let mut state = overlay(OverlayPhase::Running);

    super::apply_event(
        &mut state,
        crate::SimplyLoveSyncEvent::RowStarted { index: 0 },
    );
    let OverlayState::Visible(overlay) = &state else {
        panic!("pack sync overlay should remain visible");
    };
    assert_eq!(overlay.summary.analyzed, 0);
    assert_eq!(overlay.summary.eligible, 0);
    assert!(overlay.text.counts.as_str().starts_with("0/1"));

    super::apply_event(
        &mut state,
        crate::SimplyLoveSyncEvent::RowFinished {
            index: 0,
            result: Ok(crate::SimplyLoveSyncResult {
                bias_ms: 12.5,
                confidence: 0.87,
            }),
        },
    );
    super::apply_event(&mut state, crate::SimplyLoveSyncEvent::Finished);
    let OverlayState::Visible(overlay) = &state else {
        panic!("pack sync overlay should remain visible");
    };
    assert_eq!(overlay.summary.analyzed, 1);
    assert_eq!(overlay.summary.eligible, 1);
    assert!(overlay.text.counts.as_str().starts_with("1/1"));
    assert!(overlay.text.prompt.as_str().contains('1'));
    assert!(overlay.text.help.as_str().contains("ACCEPT"));
}

#[test]
fn pack_sync_cached_unapplied_row_remains_saveable() {
    let mut state = overlay(OverlayPhase::Running);

    super::apply_event(
        &mut state,
        crate::SimplyLoveSyncEvent::RowCached {
            index: 0,
            result: crate::SimplyLoveSyncResult {
                bias_ms: 12.5,
                confidence: 0.87,
            },
            applied: false,
        },
    );
    super::apply_event(&mut state, crate::SimplyLoveSyncEvent::Finished);

    let OverlayState::Visible(overlay) = &state else {
        panic!("pack sync overlay should remain visible");
    };
    assert_eq!(overlay.summary.analyzed, 1);
    assert_eq!(overlay.summary.cached, 1);
    assert_eq!(overlay.summary.eligible, 1);
    assert_eq!(overlay.rows[0].text.bar.as_str(), "Ready (cached)");
    assert!(overlay.text.counts.as_str().starts_with("1/1"));
    assert!(can_save(overlay));
}

#[test]
fn pack_sync_cached_applied_row_is_not_offered_again() {
    let mut state = overlay(OverlayPhase::Running);

    super::apply_event(
        &mut state,
        crate::SimplyLoveSyncEvent::RowCached {
            index: 0,
            result: crate::SimplyLoveSyncResult {
                bias_ms: 12.5,
                confidence: 0.87,
            },
            applied: true,
        },
    );
    super::apply_event(&mut state, crate::SimplyLoveSyncEvent::Finished);

    let OverlayState::Visible(overlay) = &state else {
        panic!("pack sync overlay should remain visible");
    };
    assert_eq!(overlay.summary.analyzed, 1);
    assert_eq!(overlay.summary.cached, 1);
    assert_eq!(overlay.summary.eligible, 0);
    assert_eq!(overlay.summary.already_applied, 1);
    assert_eq!(overlay.rows[0].text.bar.as_str(), "Already applied");
    assert!(!can_save(overlay));
}

#[test]
fn pack_sync_oversized_row_text_is_pointer_shared() {
    let text = super::retained_str("an external pack label too long for inline text");
    let clone = text.clone();
    let (TextContent::Shared(text), TextContent::Shared(clone)) = (&text, &clone) else {
        panic!("oversized retained text should use shared storage");
    };
    assert!(std::sync::Arc::ptr_eq(text, clone));
}

#[test]
fn pack_sync_retains_localized_arc_without_copying() {
    let source =
        std::sync::Arc::<str>::from("a localized Pack Sync label too long for inline text");
    let text = super::retained_arc(std::sync::Arc::clone(&source));
    let TextContent::Shared(text) = text else {
        panic!("oversized localized text should keep shared storage");
    };
    assert!(std::sync::Arc::ptr_eq(&source, &text));
}

#[test]
fn pack_sync_runtime_policy_is_explicit_and_bounded() {
    assert_eq!(confidence_threshold_percent(0.805), 81);
    assert_eq!(confidence_threshold_percent(2.0), 100);
    assert!(
        NavigationPolicy {
            only_dedicated_menu_buttons: true,
            three_key_navigation: true,
        }
        .dedicated_three_key()
    );
    assert!(
        !NavigationPolicy {
            only_dedicated_menu_buttons: true,
            three_key_navigation: false,
        }
        .dedicated_three_key()
    );
}

#[test]
fn pack_sync_review_uses_menu_lr_in_dedicated_menu_mode() {
    assert_eq!(
        review_choice_delta(VirtualAction::p1_menu_left, true),
        Some(-1)
    );
    assert_eq!(
        review_choice_delta(VirtualAction::p1_menu_right, true),
        Some(1)
    );
    assert_eq!(review_choice_delta(VirtualAction::p1_left, true), None);
    assert_eq!(review_choice_delta(VirtualAction::p1_right, true), None);
}

#[test]
fn pack_sync_review_preserves_menu_lr_paging_without_dedicated_menu_mode() {
    assert_eq!(
        review_choice_delta(VirtualAction::p1_menu_left, false),
        None
    );
    assert_eq!(
        review_choice_delta(VirtualAction::p1_menu_right, false),
        None
    );
    assert_eq!(review_choice_delta(VirtualAction::p1_left, false), Some(-1));
    assert_eq!(review_choice_delta(VirtualAction::p1_right, false), Some(1));
}

#[test]
fn running_cancel_appends_sound_before_sync_cancel() {
    let mut state = overlay(OverlayPhase::Running);
    let mut effects = Vec::with_capacity(8);

    super::handle_input(
        &mut state,
        &press(VirtualAction::p1_start),
        NavigationPolicy::default(),
        &mut effects,
    );

    assert!(matches!(state, OverlayState::Hidden));
    assert!(matches!(
        effects.as_slice(),
        [
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(
                crate::SimplyLoveSyncRequest::CancelAnalysis(
                    crate::SimplyLoveSyncOwner::SelectMusicPack
                )
            )),
        ] if *path == "assets/sounds/start.ogg"
    ));
    assert_eq!(effects.capacity(), 8);
}

#[test]
fn review_confirm_appends_sound_before_offset_changes() {
    let mut state = overlay(OverlayPhase::Review);
    let mut effects = Vec::with_capacity(8);

    super::handle_input(
        &mut state,
        &press(VirtualAction::p1_start),
        NavigationPolicy::default(),
        &mut effects,
    );

    assert!(matches!(
        state,
        OverlayState::Visible(ref overlay) if overlay.phase == OverlayPhase::Saving
    ));
    assert!(matches!(
        effects.as_slice(),
        [
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(
                crate::SimplyLoveSyncRequest::ApplySongOffsetBatch { owner, changes }
            )),
        ] if *path == "assets/sounds/start.ogg"
            && *owner == crate::SimplyLoveSyncOwner::SelectMusicPack
            && matches!(changes.as_slice(), [change]
                if change.simfile_path == Path::new("Songs/Test/song.ssc")
                    && (change.delta_seconds + 0.013).abs() <= f32::EPSILON)
    ));
    assert_eq!(effects.capacity(), 8);
}

#[test]
fn failed_pack_save_requires_acknowledgement_and_can_retry() {
    let mut state = overlay(OverlayPhase::Saving);
    super::apply_event(
        &mut state,
        crate::SimplyLoveSyncEvent::BatchSaveFinished {
            summary: deadsync_simfile::sync_offset::SongOffsetSaveSummary {
                skipped_read_only: 1,
                first_skipped_path: Some(PathBuf::from("Songs/Test/song.ssc")),
                outcomes: vec![deadsync_simfile::sync_offset::SongOffsetSaveOutcome {
                    simfile_path: PathBuf::from("Songs/Test/song.ssc"),
                    delta_seconds: -0.013,
                    changed_tags: 0,
                    status:
                        deadsync_simfile::sync_offset::SongOffsetSaveStatus::SkippedReadOnly,
                }],
                ..deadsync_simfile::sync_offset::SongOffsetSaveSummary::default()
            },
        },
    );

    let OverlayState::Visible(overlay) = &state else {
        panic!("save result should remain visible");
    };
    assert_eq!(overlay.phase, OverlayPhase::Result);
    assert_eq!(overlay.summary.read_only, 1);
    assert_eq!(overlay.rows[0].text.bar.as_str(), "Read-only");
    assert!(overlay.text.help.as_str().contains("RETRY FAILED"));

    let mut effects = Vec::with_capacity(8);
    super::handle_input(
        &mut state,
        &press(VirtualAction::p1_start),
        NavigationPolicy::default(),
        &mut effects,
    );

    assert!(matches!(
        state,
        OverlayState::Visible(ref overlay) if overlay.phase == OverlayPhase::Saving
    ));
    assert!(matches!(
        effects.as_slice(),
        [
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            )),
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(
                crate::SimplyLoveSyncRequest::ApplySongOffsetBatch { owner, changes }
            )),
        ] if *path == "assets/sounds/start.ogg"
            && *owner == crate::SimplyLoveSyncOwner::SelectMusicPack
            && matches!(changes.as_slice(), [change]
                if change.simfile_path == Path::new("Songs/Test/song.ssc")
                    && (change.delta_seconds + 0.013).abs() <= f32::EPSILON)
    ));
}
