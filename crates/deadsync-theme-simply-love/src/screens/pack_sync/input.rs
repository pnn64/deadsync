use super::*;

pub fn hide(state: &mut OverlayState) -> Option<crate::SimplyLoveSyncRequest> {
    let request = match state {
        OverlayState::Visible(overlay) if overlay.phase == OverlayPhase::Running => {
            Some(crate::SimplyLoveSyncRequest::CancelAnalysis(overlay.owner))
        }
        OverlayState::Hidden | OverlayState::Visible(_) => None,
    };
    *state = OverlayState::Hidden;
    request
}

pub fn begin(
    state: &mut OverlayState,
    owner: crate::SimplyLoveSyncOwner,
    pack_name: String,
    targets: Vec<TargetSpec>,
    confidence_percent: u8,
) -> Option<crate::SimplyLoveSyncRequest> {
    if targets.is_empty() {
        return None;
    }

    let min_confidence = f64::from(confidence_percent.min(100)) / 100.0;
    let (rows, request_targets) = build_rows(targets, min_confidence);
    let summary = Summary {
        total: rows.len(),
        ..Summary::default()
    };
    let phase = OverlayPhase::Running;
    let scroll_index = 0;
    let text = build_overlay_text(&pack_name, summary, min_confidence, phase, scroll_index);

    *state = OverlayState::Visible(Box::new(OverlayStateData {
        rows,
        summary,
        text,
        scroll_index,
        auto_follow: true,
        yes_selected: true,
        phase,
        min_confidence,
        owner,
        current_row: None,
        menu_lr_chord: screen_input::MenuLrChordTracker::default(),
        nav_hold: None,
        presentation_revision: 0,
        presentation: RefCell::new(None),
    }));
    Some(crate::SimplyLoveSyncRequest::StartAnalysis {
        owner,
        targets: request_targets,
        emit_freq_delta: false,
    })
}

pub const fn poll(state: &OverlayState) -> bool {
    matches!(state, OverlayState::Visible(_))
}

/// Advance held navigation, returning whether the list moved.
pub fn update(state: &mut OverlayState, dt: f32) -> bool {
    let OverlayState::Visible(overlay) = state else {
        return false;
    };
    let Some(hold) = overlay.nav_hold.as_mut() else {
        return false;
    };
    if !screen_input::advance_hold_repeat(
        &mut hold.held_for,
        &mut hold.next_repeat_at,
        screen_input::OVERLAY_NAV_REPEAT_INTERVAL,
        dt,
    ) {
        return false;
    }
    let delta = hold.delta;
    if !shift(overlay, delta) {
        return false;
    }
    overlay.invalidate_presentation();
    true
}

pub fn handle_input(
    state: &mut OverlayState,
    ev: &InputEvent,
    navigation: NavigationPolicy,
    effects: &mut Vec<crate::SimplyLoveEffect>,
) {
    if screen_input::dedicated_blocks_arrow(ev.action, navigation.only_dedicated_menu_buttons) {
        return;
    }

    let three_key_action = {
        let OverlayState::Visible(overlay) = state else {
            return;
        };
        if !ev.pressed
            && overlay
                .nav_hold
                .as_ref()
                .is_some_and(|hold| hold.action == ev.action)
        {
            overlay.nav_hold = None;
        }
        screen_input::three_key_menu_action_enabled(
            &mut overlay.menu_lr_chord,
            ev,
            navigation.dedicated_three_key(),
        )
    };
    if !ev.pressed {
        return;
    }

    let mut close_overlay = false;
    let mut apply_changes: Option<(crate::SimplyLoveSyncOwner, Vec<SongOffsetSyncChange>)> = None;
    let mut play_change = false;
    let mut play_start = false;

    {
        let OverlayState::Visible(overlay) = state else {
            return;
        };
        let page_delta = view_rows(overlay).saturating_sub(1).max(1) as isize;
        if navigation.dedicated_three_key()
            && let Some((_, nav)) = three_key_action
        {
            match overlay.phase {
                OverlayPhase::Running => match nav {
                    screen_input::ThreeKeyMenuAction::Prev => {
                        if shift_on_press(overlay, ev, -1) {
                            play_change = true;
                        }
                    }
                    screen_input::ThreeKeyMenuAction::Next => {
                        if shift_on_press(overlay, ev, 1) {
                            play_change = true;
                        }
                    }
                    screen_input::ThreeKeyMenuAction::Confirm
                    | screen_input::ThreeKeyMenuAction::Cancel => {
                        close_overlay = true;
                        play_start = true;
                    }
                },
                OverlayPhase::Review => match nav {
                    screen_input::ThreeKeyMenuAction::Prev => {
                        if choose_review_answer(overlay, true) {
                            play_change = true;
                        }
                    }
                    screen_input::ThreeKeyMenuAction::Next => {
                        if choose_review_answer(overlay, false) {
                            play_change = true;
                        }
                    }
                    screen_input::ThreeKeyMenuAction::Confirm => {
                        if can_save(overlay) && overlay.yes_selected {
                            apply_changes = prepare_save(overlay, false);
                        } else {
                            close_overlay = true;
                        }
                        play_start = true;
                    }
                    screen_input::ThreeKeyMenuAction::Cancel => {
                        close_overlay = true;
                        play_start = true;
                    }
                },
                OverlayPhase::Saving => {}
                OverlayPhase::Result => match nav {
                    screen_input::ThreeKeyMenuAction::Prev => {
                        if shift_on_press(overlay, ev, -1) {
                            play_change = true;
                        }
                    }
                    screen_input::ThreeKeyMenuAction::Next => {
                        if shift_on_press(overlay, ev, 1) {
                            play_change = true;
                        }
                    }
                    screen_input::ThreeKeyMenuAction::Confirm => {
                        apply_changes = prepare_save(overlay, true);
                        close_overlay = apply_changes.is_none();
                        play_start = true;
                    }
                    screen_input::ThreeKeyMenuAction::Cancel => {
                        close_overlay = true;
                        play_start = true;
                    }
                },
            }
        } else {
            match overlay.phase {
                OverlayPhase::Running => match ev.action {
                    VirtualAction::p1_up
                    | VirtualAction::p1_menu_up
                    | VirtualAction::p2_up
                    | VirtualAction::p2_menu_up => {
                        if shift_on_press(overlay, ev, -1) {
                            play_change = true;
                        }
                    }
                    VirtualAction::p1_down
                    | VirtualAction::p1_menu_down
                    | VirtualAction::p2_down
                    | VirtualAction::p2_menu_down => {
                        if shift_on_press(overlay, ev, 1) {
                            play_change = true;
                        }
                    }
                    VirtualAction::p1_left
                    | VirtualAction::p1_menu_left
                    | VirtualAction::p2_left
                    | VirtualAction::p2_menu_left => {
                        if shift_on_press(overlay, ev, -page_delta) {
                            play_change = true;
                        }
                    }
                    VirtualAction::p1_right
                    | VirtualAction::p1_menu_right
                    | VirtualAction::p2_right
                    | VirtualAction::p2_menu_right => {
                        if shift_on_press(overlay, ev, page_delta) {
                            play_change = true;
                        }
                    }
                    VirtualAction::p1_start
                    | VirtualAction::p2_start
                    | VirtualAction::p1_back
                    | VirtualAction::p2_back
                    | VirtualAction::p1_select
                    | VirtualAction::p2_select => {
                        close_overlay = true;
                        play_start = true;
                    }
                    _ => {}
                },
                OverlayPhase::Review => {
                    if let Some(delta) =
                        review_choice_delta(ev.action, navigation.only_dedicated_menu_buttons)
                    {
                        if choose_review_answer(overlay, delta < 0) {
                            play_change = true;
                        }
                    } else {
                        match ev.action {
                            VirtualAction::p1_up
                            | VirtualAction::p1_menu_up
                            | VirtualAction::p2_up
                            | VirtualAction::p2_menu_up => {
                                if shift_on_press(overlay, ev, -1) {
                                    play_change = true;
                                }
                            }
                            VirtualAction::p1_down
                            | VirtualAction::p1_menu_down
                            | VirtualAction::p2_down
                            | VirtualAction::p2_menu_down => {
                                if shift_on_press(overlay, ev, 1) {
                                    play_change = true;
                                }
                            }
                            VirtualAction::p1_menu_left | VirtualAction::p2_menu_left => {
                                if shift_on_press(overlay, ev, -page_delta) {
                                    play_change = true;
                                }
                            }
                            VirtualAction::p1_menu_right | VirtualAction::p2_menu_right => {
                                if shift_on_press(overlay, ev, page_delta) {
                                    play_change = true;
                                }
                            }
                            VirtualAction::p1_start | VirtualAction::p2_start => {
                                if can_save(overlay) && overlay.yes_selected {
                                    apply_changes = prepare_save(overlay, false);
                                } else {
                                    close_overlay = true;
                                }
                                play_start = true;
                            }
                            VirtualAction::p1_back
                            | VirtualAction::p2_back
                            | VirtualAction::p1_select
                            | VirtualAction::p2_select => {
                                close_overlay = true;
                                play_start = true;
                            }
                            _ => {}
                        }
                    }
                }
                OverlayPhase::Saving => {}
                OverlayPhase::Result => match ev.action {
                    VirtualAction::p1_up
                    | VirtualAction::p1_menu_up
                    | VirtualAction::p2_up
                    | VirtualAction::p2_menu_up => {
                        if shift_on_press(overlay, ev, -1) {
                            play_change = true;
                        }
                    }
                    VirtualAction::p1_down
                    | VirtualAction::p1_menu_down
                    | VirtualAction::p2_down
                    | VirtualAction::p2_menu_down => {
                        if shift_on_press(overlay, ev, 1) {
                            play_change = true;
                        }
                    }
                    VirtualAction::p1_left
                    | VirtualAction::p1_menu_left
                    | VirtualAction::p2_left
                    | VirtualAction::p2_menu_left => {
                        if shift_on_press(overlay, ev, -page_delta) {
                            play_change = true;
                        }
                    }
                    VirtualAction::p1_right
                    | VirtualAction::p1_menu_right
                    | VirtualAction::p2_right
                    | VirtualAction::p2_menu_right => {
                        if shift_on_press(overlay, ev, page_delta) {
                            play_change = true;
                        }
                    }
                    VirtualAction::p1_start | VirtualAction::p2_start => {
                        apply_changes = prepare_save(overlay, true);
                        close_overlay = apply_changes.is_none();
                        play_start = true;
                    }
                    VirtualAction::p1_back
                    | VirtualAction::p2_back
                    | VirtualAction::p1_select
                    | VirtualAction::p2_select => {
                        close_overlay = true;
                        play_start = true;
                    }
                    _ => {}
                },
            }
        }
    }

    if play_change {
        if let OverlayState::Visible(overlay) = state {
            overlay.invalidate_presentation();
        }
        effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
    }
    if play_start {
        effects.push(crate::effects::sfx("assets/sounds/start.ogg"));
    }
    if close_overlay && let Some(request) = hide(state) {
        effects.push(crate::SimplyLoveEffect::Runtime(
            crate::SimplyLoveRuntimeRequest::Sync(request),
        ));
    }
    if let Some((owner, changes)) = apply_changes
        && !changes.is_empty()
    {
        effects.push(crate::SimplyLoveEffect::Runtime(
            crate::SimplyLoveRuntimeRequest::Sync(
                crate::SimplyLoveSyncRequest::ApplySongOffsetBatch { owner, changes },
            ),
        ));
    }
}

pub(super) fn build_rows(
    targets: Vec<TargetSpec>,
    min_confidence: f64,
) -> (Vec<RowState>, Vec<crate::SimplyLoveSyncTarget>) {
    let mut rows = Vec::with_capacity(targets.len());
    let mut request_targets = Vec::with_capacity(targets.len());
    for (index, target) in targets.into_iter().enumerate() {
        let mut row = RowState {
            simfile_path: target.simfile_path,
            text: RowText {
                title: retained_text(format_args!("{}. {}", index + 1, target.song_title)),
                chart: retained_str(&target.chart_label),
                bar: TextContent::Static(""),
                result: TextContent::Static(""),
            },
            total_beats: 0,
            beats_processed: 0,
            final_bias_ms: None,
            final_confidence: None,
            cached: false,
            phase: RowPhase::Pending,
            error_text: None,
        };
        refresh_row_text(&mut row, min_confidence);
        rows.push(row);
        request_targets.push(crate::SimplyLoveSyncTarget {
            song: target.song,
            chart_ix: target.chart_ix,
        });
    }
    (rows, request_targets)
}

#[inline(always)]
pub(super) fn row_delta_seconds(row: &RowState) -> Option<f32> {
    row.final_bias_ms
        .map(|bias_ms| -(bias_ms as f32) * 0.001)
        .filter(|v| v.is_finite())
        .map(quantize_sync_offset_seconds)
}

/// The simfiles of rows the review has left null: no change to make, a fix an
/// earlier review saved, or one this review has saved already. A host that
/// records the pack's sync after a save needs these alongside the ones the
/// save in hand wrote.
pub(crate) fn settled_simfiles(state: &OverlayState) -> Vec<PathBuf> {
    let OverlayState::Visible(data) = state else {
        return Vec::new();
    };
    data.rows
        .iter()
        .filter(|row| {
            matches!(
                row_disposition(row, data.min_confidence),
                RowDisposition::NoChange
                    | RowDisposition::AlreadyApplied
                    | RowDisposition::Saved
                    | RowDisposition::CacheRefreshFailed
            )
        })
        .map(|row| row.simfile_path.clone())
        .collect()
}

pub(super) fn row_disposition(row: &RowState, min_confidence: f64) -> RowDisposition {
    match row.phase {
        RowPhase::Pending => RowDisposition::Pending,
        RowPhase::Running => RowDisposition::Running,
        RowPhase::Failed => RowDisposition::Failed,
        RowPhase::AlreadyApplied => RowDisposition::AlreadyApplied,
        RowPhase::Saved => RowDisposition::Saved,
        RowPhase::ReadOnly => RowDisposition::ReadOnly,
        RowPhase::SaveFailed => RowDisposition::SaveFailed,
        RowPhase::CacheRefreshFailed => RowDisposition::CacheRefreshFailed,
        RowPhase::Ready => {
            let Some(delta_seconds) = row_delta_seconds(row) else {
                return RowDisposition::Failed;
            };
            if delta_seconds.abs() < 0.000_001_f32 {
                return RowDisposition::NoChange;
            }
            if row.final_confidence.unwrap_or(0.0) < min_confidence {
                RowDisposition::BelowThreshold
            } else {
                RowDisposition::Eligible
            }
        }
    }
}

pub(super) const fn add_disposition(summary: &mut Summary, disposition: RowDisposition) {
    let counter = match disposition {
        RowDisposition::Pending | RowDisposition::Running => return,
        RowDisposition::Eligible => &mut summary.eligible,
        RowDisposition::BelowThreshold => &mut summary.below_threshold,
        RowDisposition::NoChange => &mut summary.no_change,
        RowDisposition::Failed => &mut summary.failed,
        RowDisposition::AlreadyApplied => &mut summary.already_applied,
        RowDisposition::Saved => &mut summary.saved,
        RowDisposition::ReadOnly => &mut summary.read_only,
        RowDisposition::SaveFailed => &mut summary.save_failed,
        RowDisposition::CacheRefreshFailed => &mut summary.cache_refresh_failed,
    };
    summary.analyzed += 1;
    *counter += 1;
}

pub(super) const fn remove_disposition(summary: &mut Summary, disposition: RowDisposition) {
    let counter = match disposition {
        RowDisposition::Pending | RowDisposition::Running => return,
        RowDisposition::Eligible => &mut summary.eligible,
        RowDisposition::BelowThreshold => &mut summary.below_threshold,
        RowDisposition::NoChange => &mut summary.no_change,
        RowDisposition::Failed => &mut summary.failed,
        RowDisposition::AlreadyApplied => &mut summary.already_applied,
        RowDisposition::Saved => &mut summary.saved,
        RowDisposition::ReadOnly => &mut summary.read_only,
        RowDisposition::SaveFailed => &mut summary.save_failed,
        RowDisposition::CacheRefreshFailed => &mut summary.cache_refresh_failed,
    };
    summary.analyzed = summary.analyzed.saturating_sub(1);
    *counter = counter.saturating_sub(1);
}

pub(super) fn replace_disposition(
    summary: &mut Summary,
    previous: RowDisposition,
    current: RowDisposition,
) -> bool {
    if previous == current {
        return false;
    }
    remove_disposition(summary, previous);
    add_disposition(summary, current);
    true
}

#[inline(always)]
pub(super) const fn can_save(overlay: &OverlayStateData) -> bool {
    overlay.summary.eligible > 0
}

pub(super) fn collect_changes(overlay: &OverlayStateData) -> Vec<SongOffsetSyncChange> {
    overlay
        .rows
        .iter()
        .filter(|row| row_disposition(row, overlay.min_confidence) == RowDisposition::Eligible)
        .filter_map(|row| {
            Some(SongOffsetSyncChange {
                simfile_path: row.simfile_path.clone(),
                delta_seconds: row_delta_seconds(row)?,
            })
        })
        .collect()
}

pub(super) fn collect_retry_changes(overlay: &OverlayStateData) -> Vec<SongOffsetSyncChange> {
    overlay
        .rows
        .iter()
        .filter(|row| {
            matches!(
                row_disposition(row, overlay.min_confidence),
                RowDisposition::ReadOnly | RowDisposition::SaveFailed
            )
        })
        .filter_map(|row| {
            Some(SongOffsetSyncChange {
                simfile_path: row.simfile_path.clone(),
                delta_seconds: row_delta_seconds(row)?,
            })
        })
        .collect()
}

pub(super) fn prepare_save(
    overlay: &mut OverlayStateData,
    retry_only: bool,
) -> Option<(crate::SimplyLoveSyncOwner, Vec<SongOffsetSyncChange>)> {
    let changes = if retry_only {
        collect_retry_changes(overlay)
    } else {
        collect_changes(overlay)
    };
    if changes.is_empty() {
        return None;
    }
    overlay.phase = OverlayPhase::Saving;
    overlay.nav_hold = None;
    overlay.current_row = None;
    overlay.auto_follow = false;
    overlay.scroll_index = overlay
        .scroll_index
        .min(scroll_limit(overlay.rows.len(), view_rows(overlay)));
    refresh_phase_text(overlay);
    refresh_pagination_text(overlay);
    overlay.invalidate_presentation();
    Some((overlay.owner, changes))
}

#[inline(always)]
pub(super) const fn choose_review_answer(overlay: &mut OverlayStateData, yes: bool) -> bool {
    if !can_save(overlay) || overlay.yes_selected == yes {
        return false;
    }
    overlay.yes_selected = yes;
    true
}

#[inline(always)]
pub(super) const fn review_choice_delta(action: VirtualAction, dedicated_menu_only: bool) -> Option<i8> {
    if dedicated_menu_only && action.is_gameplay_arrow() {
        return None;
    }
    match action {
        VirtualAction::p1_left | VirtualAction::p2_left => Some(-1),
        VirtualAction::p1_right | VirtualAction::p2_right => Some(1),
        VirtualAction::p1_menu_left | VirtualAction::p2_menu_left => {
            if dedicated_menu_only {
                Some(-1)
            } else {
                None
            }
        }
        VirtualAction::p1_menu_right | VirtualAction::p2_menu_right => {
            if dedicated_menu_only {
                Some(1)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[inline(always)]
pub(super) const fn scroll_limit(total: usize, view_rows: usize) -> usize {
    total.saturating_sub(view_rows)
}

pub(super) const fn view_rows(overlay: &OverlayStateData) -> usize {
    view_rows_for_phase(overlay.phase)
}

pub(super) const fn view_rows_for_phase(phase: OverlayPhase) -> usize {
    match phase {
        OverlayPhase::Running => VIEW_ROWS_RUNNING,
        OverlayPhase::Review | OverlayPhase::Saving | OverlayPhase::Result => VIEW_ROWS_REVIEW,
    }
}

#[inline(always)]
pub(super) fn progress(row: &RowState) -> f32 {
    match row.phase {
        RowPhase::Pending => 0.0,
        RowPhase::Running => {
            if row.total_beats == 0 {
                0.0
            } else {
                (row.beats_processed as f32 / row.total_beats as f32).clamp(0.0, 1.0)
            }
        }
        RowPhase::Ready
        | RowPhase::Failed
        | RowPhase::AlreadyApplied
        | RowPhase::Saved
        | RowPhase::ReadOnly
        | RowPhase::SaveFailed
        | RowPhase::CacheRefreshFailed => 1.0,
    }
}

pub(super) fn bar_text(row: &RowState, min_confidence: f64) -> TextContent {
    let text = match row_disposition(row, min_confidence) {
        RowDisposition::Pending => tr("PackSync", "StatusQueued"),
        RowDisposition::Running => match row.total_beats.max(row.beats_processed) {
            0 => tr("PackSync", "StatusStarting"),
            total => tr_fmt(
                "PackSync",
                "ProgressFormat",
                &[
                    ("current", &row.beats_processed.min(total).to_string()),
                    ("total", &total.to_string()),
                ],
            ),
        },
        RowDisposition::Eligible if row.cached => tr("PackSync", "StatusReadyCached"),
        RowDisposition::Eligible => tr("PackSync", "StatusReady"),
        RowDisposition::BelowThreshold => tr_fmt(
            "PackSync",
            "StatusBelowThresholdFormat",
            &[(
                "threshold",
                &confidence_threshold_percent(min_confidence).to_string(),
            )],
        ),
        RowDisposition::NoChange => tr("PackSync", "StatusNoChange"),
        RowDisposition::Failed => tr("PackSync", "StatusError"),
        RowDisposition::AlreadyApplied => tr("PackSync", "StatusAlreadyApplied"),
        RowDisposition::Saved => tr("PackSync", "StatusSaved"),
        RowDisposition::ReadOnly => tr("PackSync", "StatusReadOnly"),
        RowDisposition::SaveFailed => tr("PackSync", "StatusSaveFailed"),
        RowDisposition::CacheRefreshFailed => tr("PackSync", "StatusCacheRefreshFailed"),
    };
    retained_arc(text)
}

pub(super) fn result_text(row: &RowState, min_confidence: f64) -> TextContent {
    let confidence_pct = confidence_percent(row.final_confidence);
    match row_disposition(row, min_confidence) {
        RowDisposition::Pending => retained_arc(tr("PackSync", "StatusQueued")),
        RowDisposition::Running => {
            if let Some(bias_ms) = row.final_bias_ms {
                retained_text(format_args!("{bias_ms:+.2} ms"))
            } else {
                retained_arc(tr("PackSync", "StatusWorking"))
            }
        }
        RowDisposition::Eligible | RowDisposition::BelowThreshold => retained_arc(tr_fmt(
            "PackSync",
            "ResultConfidenceFormat",
            &[
                (
                    "adjustment",
                    &format!("{:+.0}", row_delta_seconds(row).unwrap_or(0.0) * 1_000.0),
                ),
                ("confidence", &confidence_pct.to_string()),
            ],
        )),
        RowDisposition::NoChange => retained_arc(tr_fmt(
            "PackSync",
            "ResultNoChangeFormat",
            &[("confidence", &confidence_pct.to_string())],
        )),
        RowDisposition::Failed => row
            .error_text
            .as_deref()
            .map(retained_str)
            .unwrap_or_else(|| retained_arc(tr("PackSync", "AnalysisFailed"))),
        RowDisposition::AlreadyApplied => retained_arc(tr("PackSync", "ResultAlreadyApplied")),
        RowDisposition::Saved => retained_arc(tr("PackSync", "ResultSaved")),
        RowDisposition::ReadOnly => retained_arc(tr("PackSync", "ResultReadOnly")),
        RowDisposition::SaveFailed | RowDisposition::CacheRefreshFailed => row
            .error_text
            .as_deref()
            .map(retained_str)
            .unwrap_or_else(|| retained_arc(tr("PackSync", "StatusError"))),
    }
}

pub(super) fn refresh_row_text(row: &mut RowState, min_confidence: f64) {
    let bar = bar_text(row, min_confidence);
    let result = result_text(row, min_confidence);
    row.text.bar = bar;
    row.text.result = result;
}

pub(super) const fn follow_row(overlay: &mut OverlayStateData, row_index: usize) {
    let view_rows = view_rows(overlay);
    if row_index < overlay.scroll_index {
        overlay.scroll_index = row_index;
        return;
    }
    let end = overlay.scroll_index + view_rows;
    if row_index >= end {
        overlay.scroll_index = row_index + 1 - view_rows;
    }
}

pub(super) fn shift_on_press(overlay: &mut OverlayStateData, ev: &InputEvent, delta: isize) -> bool {
    overlay.nav_hold = Some(NavHold {
        action: ev.action,
        delta,
        held_for: Duration::ZERO,
        next_repeat_at: screen_input::OVERLAY_NAV_INITIAL_HOLD_DELAY,
    });
    shift(overlay, delta)
}

pub(super) fn shift(overlay: &mut OverlayStateData, delta: isize) -> bool {
    let limit = scroll_limit(overlay.rows.len(), view_rows(overlay));
    let next = (overlay.scroll_index as isize + delta).clamp(0, limit as isize) as usize;
    if next == overlay.scroll_index {
        return false;
    }
    overlay.scroll_index = next;
    overlay.auto_follow = false;
    refresh_pagination_text(overlay);
    true
}

pub fn apply_event(state: &mut OverlayState, event: crate::SimplyLoveSyncEvent) {
    let OverlayState::Visible(overlay) = state else {
        return;
    };
    let previous_phase = overlay.phase;
    let previous_scroll = overlay.scroll_index;
    let mut summary_changed = false;
    match event {
        crate::SimplyLoveSyncEvent::RowStarted { index } => {
            if let Some(row) = overlay.rows.get_mut(index) {
                let previous = row_disposition(row, overlay.min_confidence);
                row.cached = false;
                row.total_beats = 0;
                row.beats_processed = 0;
                row.final_bias_ms = None;
                row.final_confidence = None;
                row.phase = RowPhase::Running;
                row.error_text = None;
                refresh_row_text(row, overlay.min_confidence);
                let current = row_disposition(row, overlay.min_confidence);
                summary_changed |= replace_disposition(&mut overlay.summary, previous, current);
                overlay.current_row = Some(index);
                if overlay.auto_follow {
                    follow_row(overlay, index);
                }
            }
        }
        crate::SimplyLoveSyncEvent::RowInit { index, total_beats } => {
            if let Some(row) = overlay.rows.get_mut(index) {
                row.total_beats = total_beats;
                refresh_row_text(row, overlay.min_confidence);
                if overlay.auto_follow && overlay.current_row == Some(index) {
                    follow_row(overlay, index);
                }
            }
        }
        crate::SimplyLoveSyncEvent::RowBeat {
            index,
            beats_processed,
            total_beats,
        } => {
            if let Some(row) = overlay.rows.get_mut(index) {
                let previous = row_disposition(row, overlay.min_confidence);
                row.cached = false;
                row.phase = RowPhase::Running;
                row.total_beats = row.total_beats.max(total_beats);
                row.beats_processed = row.beats_processed.max(beats_processed);
                refresh_row_text(row, overlay.min_confidence);
                let current = row_disposition(row, overlay.min_confidence);
                summary_changed |= replace_disposition(&mut overlay.summary, previous, current);
                if overlay.auto_follow && overlay.current_row == Some(index) {
                    follow_row(overlay, index);
                }
            }
        }
        crate::SimplyLoveSyncEvent::RowCached {
            index,
            result,
            applied,
        } => {
            if let Some(row) = overlay.rows.get_mut(index) {
                let previous = row_disposition(row, overlay.min_confidence);
                if !row.cached {
                    overlay.summary.cached = overlay.summary.cached.saturating_add(1);
                }
                row.cached = true;
                row.phase = if applied {
                    RowPhase::AlreadyApplied
                } else {
                    RowPhase::Ready
                };
                row.total_beats = 0;
                row.beats_processed = 0;
                row.final_bias_ms = Some(result.bias_ms);
                row.final_confidence = Some(result.confidence);
                row.error_text = None;
                refresh_row_text(row, overlay.min_confidence);
                let current = row_disposition(row, overlay.min_confidence);
                summary_changed |= replace_disposition(&mut overlay.summary, previous, current);
            }
        }
        crate::SimplyLoveSyncEvent::RowFinished { index, result } => {
            if let Some(row) = overlay.rows.get_mut(index) {
                let previous = row_disposition(row, overlay.min_confidence);
                if overlay.current_row == Some(index) {
                    overlay.current_row = None;
                }
                match result {
                    Ok(result) => {
                        row.cached = false;
                        row.phase = RowPhase::Ready;
                        row.final_bias_ms = Some(result.bias_ms);
                        row.final_confidence = Some(result.confidence);
                        row.beats_processed = row.beats_processed.max(row.total_beats);
                    }
                    Err(err) => {
                        row.cached = false;
                        row.phase = RowPhase::Failed;
                        row.error_text = Some(err);
                    }
                }
                refresh_row_text(row, overlay.min_confidence);
                let current = row_disposition(row, overlay.min_confidence);
                summary_changed |= replace_disposition(&mut overlay.summary, previous, current);
            }
        }
        crate::SimplyLoveSyncEvent::Finished => {
            overlay.phase = OverlayPhase::Review;
            overlay.current_row = None;
        }
        crate::SimplyLoveSyncEvent::Disconnected => {
            overlay.phase = OverlayPhase::Review;
            overlay.current_row = None;
        }
        crate::SimplyLoveSyncEvent::BatchSaveFinished { summary } => {
            for outcome in summary.outcomes {
                let Some(row) = overlay
                    .rows
                    .iter_mut()
                    .find(|row| row.simfile_path == outcome.simfile_path)
                else {
                    continue;
                };
                let previous = row_disposition(row, overlay.min_confidence);
                row.error_text = None;
                row.phase = match outcome.status {
                    deadsync_simfile::sync_offset::SongOffsetSaveStatus::Saved => RowPhase::Saved,
                    deadsync_simfile::sync_offset::SongOffsetSaveStatus::SkippedReadOnly => {
                        RowPhase::ReadOnly
                    }
                    deadsync_simfile::sync_offset::SongOffsetSaveStatus::WriteFailed(error) => {
                        row.error_text = Some(error);
                        RowPhase::SaveFailed
                    }
                    deadsync_simfile::sync_offset::SongOffsetSaveStatus::CacheRefreshFailed(
                        error,
                    ) => {
                        row.error_text = Some(error);
                        RowPhase::CacheRefreshFailed
                    }
                };
                refresh_row_text(row, overlay.min_confidence);
                let current = row_disposition(row, overlay.min_confidence);
                summary_changed |= replace_disposition(&mut overlay.summary, previous, current);
            }
            overlay.phase = OverlayPhase::Result;
            overlay.current_row = None;
        }
        crate::SimplyLoveSyncEvent::SongStream(_) | crate::SimplyLoveSyncEvent::SongFinished(_) => {
            return;
        }
    }

    overlay.scroll_index = overlay
        .scroll_index
        .min(scroll_limit(overlay.rows.len(), view_rows(overlay)));
    if overlay.auto_follow
        && let Some(index) = overlay.current_row
    {
        follow_row(overlay, index);
    }
    let phase_changed = overlay.phase != previous_phase;
    if phase_changed {
        overlay.nav_hold = None;
    }
    if summary_changed {
        refresh_counts_text(overlay);
    }
    if phase_changed || (summary_changed && overlay.phase == OverlayPhase::Review) {
        refresh_phase_text(overlay);
    }
    if phase_changed || overlay.scroll_index != previous_scroll {
        refresh_pagination_text(overlay);
    }
    overlay.invalidate_presentation();
}

