use super::super::*;

#[inline(always)]
pub(in crate::screens::select_music) fn hide_sync_overlay(state: &mut State) {
    if matches!(
        &state.sync_overlay,
        SyncOverlayState::NullOrDie(overlay)
            if overlay.phase == NullOrDieOverlayPhase::Running
    ) {
        queue_sync(
            state,
            crate::SimplyLoveSyncRequest::CancelAnalysis(
                crate::SimplyLoveSyncOwner::SelectMusicSong,
            ),
        );
    }
    state.sync_overlay = SyncOverlayState::Hidden;
}

#[inline(always)]
pub(in crate::screens::select_music) const fn selected_steps_index_for_sync(state: &State) -> usize {
    match (state.session.play_style, state.session.player_side) {
        (
            profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine,
            profile_data::PlayerSide::P2,
        ) => state.p2_selected_steps_index,
        _ => state.selected_steps_index,
    }
}


#[inline(always)]
pub(in crate::screens::select_music) fn sync_kernel_row(kind: crate::SimplyLoveSyncKernel) -> [f64; 5] {
    if kind == crate::SimplyLoveSyncKernel::Loudest {
        [1.0, 3.0, 10.0, 3.0, 1.0]
    } else {
        [1.0, 1.0, 0.0, -1.0, -1.0]
    }
}

pub(in crate::screens::select_music) fn sync_convolution_from_digest_sums(
    col_sums: &[f64],
    kind: crate::SimplyLoveSyncKernel,
) -> Vec<f64> {
    let cols = col_sums.len();
    if cols == 0 {
        return Vec::new();
    }
    let kernel = sync_kernel_row(kind);
    let mut out = vec![0.0; cols];
    for (c, out_val) in out.iter_mut().enumerate() {
        let mut sum = 0.0;
        for (k, &weight) in kernel.iter().enumerate() {
            let cc = (c as isize - k as isize + 2).rem_euclid(cols as isize) as usize;
            sum = col_sums[cc].mul_add(weight, sum);
        }
        *out_val = sum * 5.0;
    }
    out
}

pub(in crate::screens::select_music) fn sync_peak_bias_ms(convolution: &[f64], times_ms: &[f64], edge_discard: usize) -> Option<f64> {
    if convolution.is_empty() {
        return None;
    }
    let edge = edge_discard.min(convolution.len().saturating_sub(1) / 2);
    if convolution.len() <= edge.saturating_mul(2) {
        return None;
    }
    let mut peak_ix = edge;
    let mut peak_val = f64::NEG_INFINITY;
    for (i, &value) in convolution
        .iter()
        .enumerate()
        .skip(edge)
        .take(convolution.len().saturating_sub(edge * 2))
    {
        if value > peak_val {
            peak_val = value;
            peak_ix = i;
        }
    }
    if times_ms.len() == convolution.len() {
        times_ms.get(peak_ix).copied()
    } else {
        let half = (convolution.len() / 2) as isize;
        Some((peak_ix as isize - half) as f64)
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn sync_apply_delta_seconds(overlay: &NullOrDieOverlayData) -> Option<f32> {
    overlay
        .final_bias_ms
        .map(|bias_ms| -(bias_ms as f32) * 0.001)
        .filter(|v| v.is_finite())
}

#[inline(always)]
pub(in crate::screens::select_music) fn sync_delta_seconds_to_bias_ms(delta_seconds: f32) -> f64 {
    -f64::from(delta_seconds) * 1000.0
}

pub(in crate::screens::select_music) fn suggested_sync_delta_seconds(overlay: &NullOrDieOverlayData) -> Option<f32> {
    if overlay.phase != NullOrDieOverlayPhase::Ready {
        return None;
    }
    sync_apply_delta_seconds(overlay)
}

pub(in crate::screens::select_music) fn combined_sync_delta_seconds(overlay: &NullOrDieOverlayData) -> f32 {
    let suggested = suggested_sync_delta_seconds(overlay).unwrap_or(0.0);
    suggested + overlay.manual_delta_seconds
}

pub(in crate::screens::select_music) fn combined_sync_quantized_delta(overlay: &NullOrDieOverlayData) -> f32 {
    sync_quantized_offset(combined_sync_delta_seconds(overlay))
}

pub(in crate::screens::select_music) fn combined_sync_has_change(overlay: &NullOrDieOverlayData) -> bool {
    combined_sync_quantized_delta(overlay).abs() >= 0.000_005
}

pub(in crate::screens::select_music) fn sync_marker_bias_ms(overlay: &NullOrDieOverlayData) -> Option<f64> {
    let combined = combined_sync_delta_seconds(overlay);
    if combined.abs() >= 0.000_001 {
        Some(sync_delta_seconds_to_bias_ms(combined))
    } else {
        overlay.preview_bias_ms
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn sync_quantized_offset(v: f32) -> f32 {
    (v / 0.000_01).round() * 0.000_01
}

/// Rounds a candidate sync delta to the nearest whole millisecond. Used at
/// apply time for the Sync Song overlay so that the value committed to the
/// simfile lands on a clean 1 ms boundary, even though the LEFT/RIGHT
/// movement behavior accumulates at 0.01 ms granularity for a smooth feel
/// while nudging.
#[inline(always)]
pub(in crate::screens::select_music) fn sync_round_to_ms(v: f32) -> f32 {
    (v * 1_000.0).round() / 1_000.0
}

pub(in crate::screens::select_music) fn sync_song_hold_tick_interval(hold_elapsed: Duration) -> Duration {
    // Each tier fires a single 1 ms nudge at this interval. Effective speeds
    // mirror the legacy 0.01 ms × 30 Hz ramp: 0.3 / 3 / 15 / 30 / 60 ms/sec.
    let secs = hold_elapsed.as_secs_f32();
    if secs < 0.5 {
        Duration::from_nanos(3_333_333_333) // ~0.3 Hz → 0.3 ms/sec
    } else if secs < 1.5 {
        Duration::from_nanos(333_333_333) // ~3 Hz → 3 ms/sec
    } else if secs < 3.0 {
        Duration::from_nanos(66_666_667) // ~15 Hz → 15 ms/sec
    } else if secs < 5.0 {
        Duration::from_nanos(33_333_333) // ~30 Hz → 30 ms/sec
    } else {
        Duration::from_nanos(16_666_667) // ~60 Hz → 60 ms/sec
    }
}

pub(in crate::screens::select_music) fn apply_sync_song_manual_nudge(overlay: &mut NullOrDieOverlayData, delta_seconds: f32) {
    overlay.manual_delta_seconds += delta_seconds;
    overlay.invalidate_presentation();
}

pub(in crate::screens::select_music) fn begin_sync_song_hold(overlay: &mut NullOrDieOverlayData, dir: i8) {
    let now = Instant::now();
    overlay.nav_held_dir = Some(dir);
    overlay.nav_held_since = Some(now);
    overlay.nav_last_tick_at = Some(now);
    overlay.nav_last_sfx_at = Some(now);
}

pub(in crate::screens::select_music) const fn clear_sync_song_hold(overlay: &mut NullOrDieOverlayData) {
    overlay.nav_held_dir = None;
    overlay.nav_held_since = None;
    overlay.nav_last_tick_at = None;
    overlay.nav_last_sfx_at = None;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::screens::select_music) enum ConfirmAction {
    Confirm,
    Edit,
    Discard,
}

impl ConfirmAction {
    pub(super) const ALL: [Self; 3] = [Self::Edit, Self::Confirm, Self::Discard];

    pub(in crate::screens::select_music) const fn index(self) -> usize {
        match self {
            Self::Edit => 0,
            Self::Confirm => 1,
            Self::Discard => 2,
        }
    }

    pub(in crate::screens::select_music) fn step(self, dir: i8) -> Self {
        let next = (self.index() as i32 + i32::from(dir)).clamp(0, 2) as usize;
        Self::ALL[next]
    }
}

pub(in crate::screens::select_music) fn enter_confirm_mode(overlay: &mut NullOrDieOverlayData) {
    if overlay.confirm_selection.is_some() {
        return;
    }
    // Default to the Confirm button (now the middle of [Edit] [Confirm]
    // [Discard]) so SELECT-SELECT activates the most likely intent: apply
    // the change and close. LEFT navigates to Edit (return to nudging),
    // RIGHT to Discard.
    overlay.confirm_selection = Some(ConfirmAction::Confirm);
    overlay.invalidate_presentation();
    // Cancel any in-progress LEFT/RIGHT nudge ramp so it can't keep mutating
    // the sync delta after the user has switched modes.
    clear_sync_song_hold(overlay);
}

pub(in crate::screens::select_music) fn exit_confirm_mode(overlay: &mut NullOrDieOverlayData) {
    if overlay.confirm_selection.is_some() {
        overlay.invalidate_presentation();
    }
    overlay.confirm_selection = None;
    clear_sync_song_hold(overlay);
}

#[derive(Default)]
pub(in crate::screens::select_music) struct SyncTickOutcome {
    pub(in crate::screens::select_music) play_hold_sfx: bool,
}

pub(in crate::screens::select_music) fn tick_sync_song_hold(overlay: &mut NullOrDieOverlayData) -> SyncTickOutcome {
    let mut outcome = SyncTickOutcome::default();
    if !matches!(
        overlay.phase,
        NullOrDieOverlayPhase::Ready
            | NullOrDieOverlayPhase::Failed
            | NullOrDieOverlayPhase::AnalysisUnavailable
    ) {
        clear_sync_song_hold(overlay);
        exit_confirm_mode(overlay);
        return outcome;
    }

    // While the user is reviewing in Confirm mode, LEFT/RIGHT navigates
    // buttons rather than nudging — never let an in-flight ramp keep
    // applying nudges to the sync delta in the background.
    if overlay.confirm_selection.is_some() {
        clear_sync_song_hold(overlay);
        return outcome;
    }

    if let Some(dir) = overlay.nav_held_dir {
        let (Some(held_since), Some(last_tick)) =
            (overlay.nav_held_since, overlay.nav_last_tick_at)
        else {
            clear_sync_song_hold(overlay);
            return outcome;
        };

        let now = Instant::now();
        let hold_elapsed = now.saturating_duration_since(held_since);
        let mut nav_should_sfx = false;
        let tick_interval = sync_song_hold_tick_interval(hold_elapsed);
        if hold_elapsed >= SYNC_SONG_HOLD_INITIAL_DELAY
            && now.saturating_duration_since(last_tick) >= tick_interval
        {
            let step = SYNC_SONG_TAP_STEP_SECONDS * f32::from(dir);
            apply_sync_song_manual_nudge(overlay, step);
            overlay.nav_last_tick_at = Some(now);

            nav_should_sfx = match overlay.nav_last_sfx_at {
                None => true,
                Some(t) => now.saturating_duration_since(t) >= SYNC_SONG_HOLD_SFX_INTERVAL,
            };
            if nav_should_sfx {
                overlay.nav_last_sfx_at = Some(now);
            }
        }
        outcome.play_hold_sfx = nav_should_sfx;
    }

    outcome
}

pub(in crate::screens::select_music) fn sync_action_label_short(apply_ms: f32) -> Arc<str> {
    let magnitude = apply_ms.abs();
    if magnitude < 0.5 {
        tr("SelectMusic", "SyncActionNoChange")
    } else if apply_ms > 0.0 {
        tr("SelectMusic", "SyncActionAdvanceShort")
    } else {
        tr("SelectMusic", "SyncActionDelayShort")
    }
}

pub(in crate::screens::select_music) enum SyncStatusLine {
    Plain(Arc<str>),
    Labeled { label: Arc<str>, value: Arc<str> },
}

pub(in crate::screens::select_music) fn build_sync_status_lines(overlay: &NullOrDieOverlayData) -> Vec<SyncStatusLine> {
    let manual_q_seconds = sync_quantized_offset(overlay.manual_delta_seconds);
    let manual_q_ms = manual_q_seconds * 1000.0;
    let has_manual = manual_q_ms.abs() >= 0.001;

    let labeled = |label_key: &str, value: Arc<str>| -> SyncStatusLine {
        SyncStatusLine::Labeled {
            label: tr("SelectMusic", label_key),
            value,
        }
    };

    match overlay.phase {
        NullOrDieOverlayPhase::Running => {
            let progress = match overlay.total_beats.max(overlay.beats_processed) {
                0 => tr("SelectMusic", "BeatZero"),
                total => tr_fmt(
                    "SelectMusic",
                    "BeatProgress",
                    &[
                        ("current", &overlay.beats_processed.min(total).to_string()),
                        ("total", &total.to_string()),
                    ],
                ),
            };
            let line = match sync_beat_rate(overlay) {
                Some(rate) => {
                    let rate_text = tr_fmt(
                        "SelectMusic",
                        "SyncBeatRate",
                        &[("rate", &rate.to_string())],
                    );
                    Arc::from(format!("{progress}  ·  {rate_text}"))
                }
                None => progress,
            };
            vec![SyncStatusLine::Plain(line)]
        }
        NullOrDieOverlayPhase::Ready => {
            let suggested_seconds = sync_apply_delta_seconds(overlay).unwrap_or(0.0);
            let suggested_ms = suggested_seconds * 1000.0;
            let confidence_pct = sync_confidence_percent(overlay.final_confidence);
            let total_seconds = suggested_seconds + manual_q_seconds;
            let apply_ms = sync_round_to_ms(total_seconds) * 1000.0;

            vec![
                labeled(
                    "SyncRowLabelSuggested",
                    tr_fmt(
                        "SelectMusic",
                        "SyncValueWithConfidence",
                        &[
                            ("ms", &format!("{suggested_ms:+.2}")),
                            ("confidence", &confidence_pct.to_string()),
                        ],
                    ),
                ),
                labeled(
                    "SyncRowLabelManual",
                    tr_fmt(
                        "SelectMusic",
                        "SyncValueMs",
                        &[("ms", &format!("{manual_q_ms:+.2}"))],
                    ),
                ),
                labeled(
                    "SyncRowLabelAdjust",
                    tr_fmt(
                        "SelectMusic",
                        "SyncValueWithAction",
                        &[
                            ("ms", &format!("{apply_ms:+.0}")),
                            ("action", &sync_action_label_short(apply_ms)),
                        ],
                    ),
                ),
            ]
        }
        NullOrDieOverlayPhase::Failed => {
            let err: Arc<str> = overlay
                .error_text
                .as_deref()
                .map(Arc::from)
                .unwrap_or_else(|| tr("SelectMusic", "UnknownSyncError"));
            if has_manual {
                let apply_ms = sync_round_to_ms(manual_q_seconds) * 1000.0;
                vec![
                    SyncStatusLine::Plain(err),
                    labeled(
                        "SyncRowLabelManual",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueMs",
                            &[("ms", &format!("{manual_q_ms:+.2}"))],
                        ),
                    ),
                    labeled(
                        "SyncRowLabelAdjust",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueWithAction",
                            &[
                                ("ms", &format!("{apply_ms:+.0}")),
                                ("action", &sync_action_label_short(apply_ms)),
                            ],
                        ),
                    ),
                ]
            } else {
                vec![SyncStatusLine::Plain(err)]
            }
        }
        NullOrDieOverlayPhase::AnalysisUnavailable => {
            if has_manual {
                let apply_ms = sync_round_to_ms(manual_q_seconds) * 1000.0;
                vec![
                    labeled(
                        "SyncRowLabelManual",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueMs",
                            &[("ms", &format!("{manual_q_ms:+.2}"))],
                        ),
                    ),
                    labeled(
                        "SyncRowLabelAdjust",
                        tr_fmt(
                            "SelectMusic",
                            "SyncValueWithAction",
                            &[
                                ("ms", &format!("{apply_ms:+.0}")),
                                ("action", &sync_action_label_short(apply_ms)),
                            ],
                        ),
                    ),
                ]
            } else {
                vec![SyncStatusLine::Plain(tr(
                    "SelectMusic",
                    "SyncAnalysisUnavailable",
                ))]
            }
        }
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn sync_confidence_percent(confidence: Option<f64>) -> u32 {
    (confidence.unwrap_or(0.0).clamp(0.0, 1.0) * 100.0).round() as u32
}

pub(in crate::screens::select_music) fn sync_low_confidence_warning(confidence: Option<f64>, threshold: f64) -> Option<String> {
    let confidence = confidence?;
    if confidence >= threshold {
        return None;
    }
    let confidence_pct = sync_confidence_percent(Some(confidence));
    let threshold_pct = (threshold.clamp(0.0, 1.0) * 100.0).round() as u32;
    Some(
        tr_fmt(
            "SelectMusic",
            "SyncLowConfidenceWarning",
            &[
                ("confidence_pct", &confidence_pct.to_string()),
                ("threshold_pct", &threshold_pct.to_string()),
            ],
        )
        .to_string(),
    )
}

pub(in crate::screens::select_music) fn sync_graph_label(overlay: &NullOrDieOverlayData) -> Arc<str> {
    if overlay.graph_mode == SyncGraphMode::PostKernelFingerprint
        && (overlay.post_rows == 0
            || overlay.post_kernel.len() != overlay.post_rows.saturating_mul(overlay.cols))
    {
        tr("SelectMusic", "PostKernelBuilding")
    } else {
        Arc::from(overlay.graph_mode.label())
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn manual_sync_has_change(overlay: &ManualSyncOverlayData) -> bool {
    sync_quantized_offset(overlay.delta_seconds).abs() >= 0.000_1
}

pub(in crate::screens::select_music) fn sync_direction(delta: f32) -> &'static str {
    if delta > 0.0 { "earlier" } else { "later" }
}

pub(in crate::screens::select_music) fn sync_overlay_title(overlay: &ManualSyncOverlayData) -> std::sync::Arc<str> {
    match overlay.target {
        ManualSyncTarget::Pack { .. } => tr("SelectMusic", "ManualSyncPackTitle"),
    }
}

pub(in crate::screens::select_music) fn sync_overlay_subtitle(overlay: &ManualSyncOverlayData) -> String {
    match &overlay.target {
        ManualSyncTarget::Pack {
            pack_name,
            simfile_paths,
        } => tr_fmt(
            "SelectMusic",
            "ManualSyncPackSubtitle",
            &[
                ("pack", pack_name),
                ("count", &unique_sync_paths(simfile_paths).len().to_string()),
            ],
        )
        .to_string(),
    }
}

pub(in crate::screens::select_music) fn sync_overlay_change_line(overlay: &ManualSyncOverlayData) -> Option<String> {
    let delta = sync_quantized_offset(overlay.delta_seconds);
    if delta.abs() < 0.000_1 {
        return None;
    }
    let direction = sync_direction(delta);
    match &overlay.target {
        ManualSyncTarget::Pack { .. } => Some(format!(
            "Pack offsets move by {delta:+.3} (notes {direction})"
        )),
    }
}

pub(in crate::screens::select_music) fn sync_overlay_prompt_text(overlay: &ManualSyncOverlayData) -> String {
    let Some(change_line) = sync_overlay_change_line(overlay) else {
        return tr("SelectMusic", "ManualSyncNoChange").to_string();
    };

    let mut prompt = String::with_capacity(256);
    match &overlay.target {
        ManualSyncTarget::Pack {
            pack_name,
            simfile_paths,
        } => {
            prompt.push_str(&tr_fmt(
                "SelectMusic",
                "ManualSyncPackFilesLine",
                &[("count", &unique_sync_paths(simfile_paths).len().to_string())],
            ));
            prompt.push('\n');
            prompt.push_str(pack_name);
            prompt.push_str(":\n\n");
        }
    }
    prompt.push_str(&change_line);
    prompt.push_str("\n\n");
    prompt.push_str(&tr("SelectMusic", "SyncSaveQuestion"));
    prompt.push('\n');
    prompt.push_str(&tr("SelectMusic", "SyncDiscardWarning"));
    prompt
}

