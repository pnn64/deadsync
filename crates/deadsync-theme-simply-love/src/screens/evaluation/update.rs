use super::*;

// Keyboard input is handled centrally via the virtual dispatcher in app

pub(super) fn event_overlay_page_count(progress: &[score_data::EventProgress]) -> usize {
    progress
        .iter()
        .map(|event| event.overlay_pages.len().max(1))
        .sum::<usize>()
        .max(1)
}

pub(super) fn event_progress_page(
    progress: &[score_data::EventProgress],
    mut page_idx: usize,
) -> Option<(&score_data::EventProgress, usize)> {
    for event in progress {
        let page_count = event.overlay_pages.len().max(1);
        if page_idx < page_count {
            return Some((event, page_idx));
        }
        page_idx -= page_count;
    }
    progress.first().map(|event| (event, 0))
}

pub(super) fn show_pending_result_dialogs(state: &mut State) -> bool {
    if state.event_overlay_visible {
        return false;
    }
    let mut found = false;
    for dialog in state.result_dialogs.iter_mut().flatten() {
        if !dialog.shown {
            dialog.shown = true;
            found = true;
        }
    }
    state.result_dialog_visible |= found;
    found
}

pub(super) fn sync_result_dialog_sfx(state: &mut State) -> ThemeEffect {
    let mut effect = ThemeEffect::None;
    for dialog in state.result_dialogs.iter_mut().flatten() {
        if dialog.shown && !dialog.sfx_played {
            dialog.sfx_played = true;
            effect = ThemeEffect::sequence(effect, crate::effects::sfx("assets/sounds/prompt.ogg"));
        }
    }
    effect
}

pub(super) fn dismiss_event_overlay(state: &mut State) {
    state.event_overlay_visible = false;
    let _ = show_pending_result_dialogs(state);
}

pub(super) fn dismiss_result_dialogs(state: &mut State) {
    state.result_dialog_visible = false;
    for dialog in &mut state.result_dialogs {
        if dialog.as_ref().is_some_and(|dialog| dialog.shown) {
            *dialog = None;
        }
    }
    if state.event_overlay_pending {
        state.event_overlay_pending = false;
        state.event_overlay_visible = true;
    }
}

/// Adds decoded `ArrowCloud` result-dialog textures for a player. The shell
/// validates the chart/token before this handoff; this function also requires
/// the side to be present in the current Evaluation state.
pub fn sync_arrowcloud_result_dialog(
    state: &mut State,
    side: profile_data::PlayerSide,
    texture_keys: Box<[Arc<str>]>,
) -> bool {
    if !state
        .score_info
        .iter()
        .flatten()
        .any(|score| score.side == side)
    {
        return false;
    }
    let Some(dialog) = ResultDialog::new(texture_keys) else {
        return false;
    };
    state.result_dialogs[profile_data::player_side_index(side)] = Some(dialog);
    if !state.event_overlay_visible {
        let _ = show_pending_result_dialogs(state);
    }
    true
}

pub(super) fn sync_submit_event_progress(state: &mut State) {
    let mut found_new = false;
    for player_idx in 0..MAX_PLAYERS {
        if state.score_info[player_idx].is_none() {
            continue;
        }
        // Move each delivered update once; later frames find it empty and keep
        // the displayed copy, instead of cloning the same pages every frame.
        let progress = &mut state.submissions[player_idx].event_progress;
        if progress.is_empty() {
            continue;
        }
        let was_empty = state.event_progress[player_idx].is_empty();
        found_new |= was_empty;
        let page_count = event_overlay_page_count(progress.as_slice());
        if was_empty {
            state.event_overlay_page[player_idx] = 0;
            state.event_progress_revision[player_idx] =
                state.event_progress_revision[player_idx].wrapping_add(1);
        } else if state.event_overlay_page[player_idx] >= page_count {
            state.event_overlay_page[player_idx] = page_count - 1;
        }
        state.event_progress[player_idx] = std::mem::take(progress);
    }
    if found_new && !state.event_overlay_shown {
        state.event_overlay_shown = true;
        if state.result_dialog_visible {
            state.event_overlay_pending = true;
        } else {
            state.event_overlay_visible = true;
        }
    }
}

/// Content cues selected once on evaluation entry and prepared by the shell.
#[derive(Clone, Debug, Default)]
pub struct SfxPaths {
    pub personal_best: Option<std::path::PathBuf>,
    pub world_record: Option<std::path::PathBuf>,
    pub nice: Option<std::path::PathBuf>,
}

impl SfxPaths {
    /// Chooses the optional content cues for the upcoming evaluation visit.
    #[must_use]
    pub fn choose(custom_sounds_enabled: bool) -> Self {
        if !custom_sounds_enabled {
            return Self::default();
        }

        Self {
            personal_best: deadsync_assets::audio_folder::random_sfx("assets/sounds/evaluation_pb"),
            world_record: deadsync_assets::audio_folder::random_sfx("assets/sounds/evaluation_wr"),
            nice: deadsync_assets::audio_folder::random_sfx("assets/sounds/evaluation_nice"),
        }
    }

    /// Iterates selected files for preparation before evaluation updates begin.
    pub fn iter(&self) -> impl Iterator<Item = &std::path::Path> {
        [
            self.personal_best.as_deref(),
            self.world_record.as_deref(),
            self.nice.as_deref(),
        ]
        .into_iter()
        .flatten()
    }
}

/// Selects the pass/fail entry cue before the shell prepares and plays it.
#[must_use]
pub fn entry_sfx(
    failed: bool,
    visual_style: deadsync_config::theme::VisualStyle,
    srpg_variant: deadsync_config::theme::SrpgVariant,
    custom_sounds_enabled: bool,
) -> Option<std::path::PathBuf> {
    entry_sfx_for_style(
        failed,
        visual_styles::srpg10_active(visual_style, srpg_variant),
        visual_styles::ecs15_active(visual_style, srpg_variant),
        custom_sounds_enabled,
    )
}

pub(super) fn entry_sfx_for_style(
    failed: bool,
    srpg10: bool,
    ecs15: bool,
    custom_sounds_enabled: bool,
) -> Option<std::path::PathBuf> {
    if srpg10 {
        Some(
            if failed {
                visual_styles::SRPG10_EVAL_FAILED_SFX
            } else {
                visual_styles::SRPG10_EVAL_PASSED_SFX
            }
            .into(),
        )
    } else if ecs15 {
        Some(
            if failed {
                visual_styles::ECS15_EVAL_FAILED_SFX
            } else {
                visual_styles::ECS15_EVAL_PASSED_SFX
            }
            .into(),
        )
    } else if custom_sounds_enabled {
        deadsync_assets::audio_folder::random_sfx(if failed {
            "assets/sounds/evaluation_fail"
        } else {
            "assets/sounds/evaluation_pass"
        })
    } else {
        None
    }
}

/// Fires a one-shot PB / WR sound effect (zmod parity, issue #375) when the
/// `GrooveStats` submit response first lands with a record banner. Triggers
/// once per evaluation visit; subsequent retries or repeated banners do not
/// re-fire the SFX.
pub(super) fn sync_submit_record_sfx(state: &mut State) -> ThemeEffect {
    if state.submit_record_sfx_played {
        return ThemeEffect::None;
    }
    let mut best: Option<score_data::GrooveStatsSubmitRecordBanner> = None;
    for player_idx in 0..MAX_PLAYERS {
        if state.score_info[player_idx].is_none() {
            continue;
        }
        let Some(banner) = state.submissions[player_idx].record_banner else {
            continue;
        };
        // WorldRecord{,Ex} beats PersonalBest if any joined player earned it.
        best = Some(match (best, banner) {
            (Some(score_data::GrooveStatsSubmitRecordBanner::WorldRecord), _)
            | (Some(score_data::GrooveStatsSubmitRecordBanner::WorldRecordEx), _) => best.unwrap(),
            (_, score_data::GrooveStatsSubmitRecordBanner::WorldRecord)
            | (_, score_data::GrooveStatsSubmitRecordBanner::WorldRecordEx) => banner,
            _ => best.unwrap_or(banner),
        });
    }
    let Some(banner) = best else {
        return ThemeEffect::None;
    };
    let path = match banner {
        score_data::GrooveStatsSubmitRecordBanner::WorldRecord
        | score_data::GrooveStatsSubmitRecordBanner::WorldRecordEx => &state.sfx_paths.world_record,
        score_data::GrooveStatsSubmitRecordBanner::PersonalBest => &state.sfx_paths.personal_best,
    }
    .clone();
    state.submit_record_sfx_played = true;
    path.map_or(ThemeEffect::None, |path| {
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlayScreenSfxPath(path),
        ))
    })
}

/// Returns `true` if a `69` appears anywhere notable in a player's score,
/// mirroring Simply Love's `IsNice()` (`ScreenEvaluation` PerPlayer/Upper/nice.lua).
///
/// Checks, as substrings of their textual form: the ITG percentage
/// (e.g. `98.69`), every tap-note judgment count (Fantastic..Miss), the radar
/// actual + possible counts for Holds / Rolls / Mines / Hands, the chart
/// difficulty meter, and the song title.
/// Stack-only check for whether a value's decimal rendering contains "69" — the
/// Simply Love "Nice" easter egg. Evaluation initialization runs this predicate
/// once per result and retains the boolean for update and actor construction.
pub(super) struct Nice69Buf {
    pub(super) bytes: [u8; 48],
    pub(super) len: usize,
}

impl Nice69Buf {
    pub(super) const fn new() -> Self {
        Self {
            bytes: [0; 48],
            len: 0,
        }
    }
    pub(super) const fn reset(&mut self) {
        self.len = 0;
    }
    pub(super) fn contains_69(&self) -> bool {
        self.bytes[..self.len].windows(2).any(|w| w == b"69")
    }
    pub(super) fn has_display<T: std::fmt::Display>(&mut self, value: T) -> bool {
        use std::fmt::Write as _;
        self.reset();
        let _ = write!(self, "{value}");
        self.contains_69()
    }
    pub(super) fn has_fixed2(&mut self, value: f64) -> bool {
        use std::fmt::Write as _;
        self.reset();
        let _ = write!(self, "{value:.2}");
        self.contains_69()
    }
}

impl std::fmt::Write for Nice69Buf {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let b = s.as_bytes();
        let end = self.len + b.len();
        if end > self.bytes.len() {
            return Err(std::fmt::Error);
        }
        self.bytes[self.len..end].copy_from_slice(b);
        self.len = end;
        Ok(())
    }
}

pub(super) fn score_info_is_nice(si: &ScoreInfo) -> bool {
    let mut buf = Nice69Buf::new();

    if buf.has_fixed2(si.score_percent * 100.0) {
        return true;
    }
    if si
        .judgment_counts
        .iter()
        .any(|count| buf.has_display(count))
    {
        return true;
    }
    let radar_values = [
        si.holds_held,
        si.holds_total,
        si.rolls_held,
        si.rolls_total,
        si.mines_avoided,
        si.mines_hit_for_score,
        si.mines_total,
        si.hands_achieved,
        si.hands_total,
    ];
    if radar_values.iter().any(|value| buf.has_display(value)) {
        return true;
    }
    if buf.has_display(si.chart.meter) {
        return true;
    }
    si.song.title.contains("69")
}

/// Fires a one-shot "Nice" SFX (Simply Love parity) the first time the
/// Evaluation screen shows a score that [`score_info_is_nice`]. Plays at most
/// once per evaluation visit, regardless of how many joined players are nice.
///
/// The sound is sourced from the `assets/sounds/evaluation_nice` folder
/// (one is chosen at random, files starting with `_` are ignored). It ships
/// with Simply Love's `nice.ogg` bundled; drop additional `.ogg` files in to
/// randomize, or disable the clip via `MachineNiceSound`.
pub(super) fn sync_nice_sfx(state: &mut State) -> ThemeEffect {
    if state.nice_sfx_played || !state.context.policy.machine_nice_sound {
        return ThemeEffect::None;
    }
    if !state.nice_scores.contains(&true) {
        return ThemeEffect::None;
    }
    let path = state.sfx_paths.nice.clone();
    state.nice_sfx_played = true;
    path.map_or(ThemeEffect::None, |path| {
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlayScreenSfxPath(path),
        ))
    })
}

pub(super) fn sync_missing_submit_status_fallbacks(state: &mut State) {
    for player_idx in 0..MAX_PLAYERS {
        let Some(si) = state.score_info[player_idx].as_ref() else {
            continue;
        };
        let chart_hash = si.chart.short_hash.as_str();

        if si.expected_groovestats_submit
            && state.submissions[player_idx].groovestats_status.is_none()
            && state.submit_groovestats_fallback[player_idx].is_none()
        {
            state.submit_groovestats_fallback[player_idx] =
                Some(score_data::GrooveStatsSubmitUiStatus::Rejected {
                    reason: score_data::RejectReason::InvalidScore,
                });
            warn!(
                "Missing {} submit status for {:?} ({}); rendering evaluation footer as failed.",
                active_groovestats_service_name(state.groovestats_service),
                si.side,
                chart_hash,
            );
        }

        if si.expected_arrowcloud_submit
            && state.submissions[player_idx].arrowcloud_status.is_none()
            && state.submit_arrowcloud_fallback[player_idx].is_none()
        {
            state.submit_arrowcloud_fallback[player_idx] =
                Some(score_data::ArrowCloudSubmitUiStatus::Rejected {
                    reason: score_data::RejectReason::InvalidScore,
                });
            warn!(
                "Missing ArrowCloud submit status for {:?} ({}); rendering evaluation footer as failed.",
                si.side, chart_hash,
            );
        }
    }
}

pub(super) fn submit_source(state: &State, player_idx: usize) -> SubmitSource {
    let Some(score) = state.score_info[player_idx].as_ref() else {
        return SubmitSource::default();
    };
    let submission = &state.submissions[player_idx];
    SubmitSource {
        service: state.groovestats_service,
        machine_font: state.context.policy.machine_font,
        expected_gs: score.expected_groovestats_submit,
        expected_ac: score.expected_arrowcloud_submit,
        gs_status: submission
            .groovestats_status
            .or(state.submit_groovestats_fallback[player_idx]),
        ac_status: submission
            .arrowcloud_status
            .or(state.submit_arrowcloud_fallback[player_idx]),
        record_banner: submission.record_banner,
        gs_retry_secs: submission.groovestats_next_retry_secs,
        ac_retry_secs: submission.arrowcloud_next_retry_secs,
        gs_retry_auto: submission.groovestats_next_retry_is_auto,
        ac_retry_auto: submission.arrowcloud_next_retry_is_auto,
    }
}

pub(super) fn sync_submit_text(state: &mut State) {
    let sources: [SubmitSource; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| submit_source(state, player_idx));
    for (presentation, source) in state.submit_text.iter_mut().zip(sources) {
        presentation.sync(source);
    }
}

#[inline(always)]
pub fn sync_runtime_view(state: &mut State, view: EvaluationRuntimeView) {
    if let Some(context) = view.context {
        state.context = context;
    }
    if let Some(lobby) = view.lobby {
        state.lobby_session.sync_runtime_view(lobby);
    }
    if let Some(service) = view.groovestats_service {
        state.groovestats_service = service;
    }
    if let Some(submissions) = view.submissions {
        for revision in &mut state.event_progress_revision {
            *revision = revision.wrapping_add(1);
        }
        state.submissions = submissions;
    }
    if let Some(scoreboxes) = view.scoreboxes {
        state.online_records = std::array::from_fn(|player_idx| {
            eval_panes::OnlineRecordsPresentation::new_with_palette(
                &scoreboxes[player_idx],
                state.context.players[player_idx].judgment_palette,
            )
        });
    }
    if let Some(favorites) = view.favorites {
        state.favorites = favorites;
    }
    sync_submit_text(state);
}

#[inline(always)]
pub const fn leaderboard_requests(state: &State) -> [bool; MAX_PLAYERS] {
    state.leaderboards_requested
}

pub(super) fn update_evaluation_lobby(state: &mut State) -> ThemeEffect {
    let local = evaluation_lobby_players(state);
    let score_info = &state.score_info;
    let mut effect = ThemeEffect::None;
    state.lobby_session.update(
        local,
        |side| evaluation_lobby_player_facts(score_info, side),
        |action| {
            let request = match action {
                EvaluationLobbyAction::Disconnect => crate::SimplyLoveLobbyRequest::Disconnect,
                EvaluationLobbyAction::UpdateMachineStats {
                    p1_ready,
                    p2_ready,
                    p1_stats,
                    p2_stats,
                } => crate::SimplyLoveLobbyRequest::UpdateMachineStats {
                    screen_name: EVALUATION_SCREEN_NAME,
                    p1_ready,
                    p2_ready,
                    p1_stats,
                    p2_stats,
                },
            };
            effect = ThemeEffect::sequence(
                std::mem::replace(&mut effect, ThemeEffect::None),
                crate::effects::lobby(request),
            );
        },
    );
    effect
}

pub fn update(state: &mut State, dt: f32) -> ThemeEffect {
    if dt > 0.0 {
        state.screen_elapsed += dt;
    }
    state.footer_clock.update(dt);

    let mut effect = update_evaluation_lobby(state);
    sync_submit_event_progress(state);
    sync_missing_submit_status_fallbacks(state);
    sync_submit_text(state);
    effect = ThemeEffect::sequence(effect, sync_submit_record_sfx(state));
    effect = ThemeEffect::sequence(effect, sync_nice_sfx(state));
    effect = ThemeEffect::sequence(effect, sync_result_dialog_sfx(state));
    let play_style = state.context.play_style;
    for controller_idx in 0..MAX_PLAYERS {
        if state.active_pane[controller_idx] != EvalPane::QrCode {
            continue;
        }
        let controller = profile_data::player_side_for_index(controller_idx);
        let player_idx = profile_data::runtime_player_index(play_style, controller);
        let Some(si) = state.score_info.get(player_idx).and_then(|s| s.as_ref()) else {
            continue;
        };
        let gs_side = profile_data::runtime_player_side(
            play_style,
            state.context.player_side,
            controller_idx,
        );
        if matches!(
            state.submissions[player_idx]
                .groovestats_status
                .or(state.submit_groovestats_fallback[player_idx]),
            Some(score_data::GrooveStatsSubmitUiStatus::Submitted)
        ) {
            state.active_pane[controller_idx] = EvalPane::GrooveStats;
            state.leaderboards_requested[player_idx] = true;
            if !play_style.is_versus() {
                let has_gs = eval_has_gs_pane(
                    state.allow_online_panes,
                    state.context.policy.enable_groovestats,
                );
                let player = &state.context.players[profile_data::player_side_index(gs_side)];
                let mut panes = eval_pane_cycle(
                    si.show_hard_ex_score,
                    false,
                    has_gs,
                    eval_has_srpg_pane(has_gs, si),
                    eval_has_itl_pane(has_gs, si),
                    eval_has_arrowcloud_pane(
                        state.allow_online_panes,
                        state.context.policy.enable_groovestats,
                        state.context.policy.enable_arrowcloud,
                        player.groovestats_linked && player.arrowcloud_linked,
                    ),
                    eval_has_test_input_pane(state.context.policy.only_dedicated_menu_buttons),
                    eval_has_arrow_timing_pane(si),
                );
                if si.golf_score.is_some() {
                    panes.push(EvalPane::Golf);
                }
                let other_idx = 1 - controller_idx;
                state.active_pane[controller_idx] = eval_pane_skip_duplicate(
                    state.active_pane[controller_idx],
                    state.active_pane[other_idx],
                    1,
                    &panes,
                );
            }
        }
    }
    effect
}

pub(super) fn evaluation_lobby_players(state: &State) -> LocalLobbyPlayers {
    LocalLobbyPlayers {
        joined: std::array::from_fn(|idx| state.context.players[idx].joined),
        player_side: state.context.player_side,
    }
}

pub(super) fn evaluation_lobby_player_facts(
    scores: &[Option<ScoreInfo>; MAX_PLAYERS],
    side: profile_data::PlayerSide,
) -> Option<EvaluationPlayerStatsFacts> {
    let score = scores.iter().flatten().find(|score| score.side == side)?;
    Some(EvaluationPlayerStatsFacts {
        window_counts: score.window_counts,
        total_steps: score.chart.stats.total_steps,
        mines_total: score.mines_total,
        mines_avoided: score.mines_avoided,
        holds_held: score.holds_held,
        holds_total: score.holds_total,
        rolls_held: score.rolls_held,
        rolls_total: score.rolls_total,
        score_percent: score.score_percent,
        ex_score_percent: score.ex_score_percent,
    })
}

pub(super) fn evaluation_lobby_status_label(state: &State) -> Option<&str> {
    match state
        .lobby_session
        .wait_reason(evaluation_lobby_players(state))?
    {
        LobbyWaitReason::Reconnecting => state
            .lobby_session
            .runtime_view()
            .reconnect_status_text
            .as_deref(),
        LobbyWaitReason::WaitingForGameplay => Some("Waiting for players to finish gameplay..."),
        // These reasons are used by music selection, not Evaluation.
        LobbyWaitReason::WaitingForEvaluation | LobbyWaitReason::WaitingForSync => None,
    }
}

pub(super) fn evaluation_lobby_status_text_into<'a>(state: &State, text: &'a mut String) -> Option<&'a str> {
    let lock_text = evaluation_lobby_status_label(state)?;
    text.clear();
    text.push_str(lock_text);
    text.push('\n');
    if let Some(elapsed) = state.lobby_session.disconnect_hold_elapsed() {
        use std::fmt::Write as _;

        let remaining =
            (state.lobby_session.runtime_view().disconnect_hold_seconds - elapsed).ceil() as i32;
        let remaining = remaining.max(0);
        let _ = write!(
            text,
            "Continue holding &START; for {remaining} more second{} to disconnect...",
            if remaining == 1 { "" } else { "s" }
        );
    } else {
        text.push_str("Hold &START; to disconnect from the lobby.");
    }
    Some(text.as_str())
}

pub fn submission_retry_available(state: &State) -> bool {
    state.submissions.iter().any(|submission| {
        submission
            .groovestats_status
            .is_some_and(score_data::GrooveStatsSubmitUiStatus::can_retry)
            || submission
                .arrowcloud_status
                .is_some_and(score_data::ArrowCloudSubmitUiStatus::can_retry)
    })
}

/// Returns true if any controller currently has the `TestInput` pane active.
pub fn test_input_pane_active(state: &State) -> bool {
    state
        .active_pane
        .iter()
        .any(|&pane| matches!(pane, EvalPane::TestInput))
}

/// Refresh Snek's binary sensor indicators for the Evaluation Test Input pane.
/// The shell owns HID polling and calls this only while that pane is active.
pub fn set_snek_sensor_state(
    state: &mut State,
    connected: bool,
    read_error: bool,
    sensors: [[[bool; 4]; 4]; 2],
    revision: u64,
) {
    test_input::set_snek_sensor_state(
        &mut state.test_input_state,
        connected,
        read_error,
        sensors,
        revision,
    );
}

#[inline(always)]
pub(super) const fn eval_player_color_rgba(
    side: profile_data::PlayerSide,
    active_color_index: i32,
) -> [f32; 4] {
    match side {
        profile_data::PlayerSide::P1 => color::simply_love_rgba(active_color_index),
        profile_data::PlayerSide::P2 => color::simply_love_rgba(active_color_index - 2),
    }
}

pub fn all_joined_players_failed(state: &State) -> bool {
    let play_style = state.context.play_style;
    let mut found_player = false;
    for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
        if !state.context.players[profile_data::player_side_index(side)].joined {
            continue;
        }
        let idx = profile_data::runtime_player_index(play_style, side);
        let Some(score) = state.score_info.get(idx).and_then(|s| s.as_ref()) else {
            continue;
        };
        found_player = true;
        if score.grade != score_data::Grade::Failed {
            return false;
        }
    }

    if found_player {
        return true;
    }

    // Fallback if join-state bookkeeping is unavailable: mirror the same
    // "any pass means CLEARED" semantics over available score entries.
    let mut any = false;
    for score in state.score_info.iter().flatten() {
        any = true;
        if score.grade != score_data::Grade::Failed {
            return false;
        }
    }
    any
}

#[inline(always)]
pub(super) const fn stage_in_stinger_texture_key(failed: bool, disqualified: bool) -> Option<&'static str> {
    if failed || disqualified {
        Some("evaluation/failed.png")
    } else {
        Some("evaluation/cleared.png")
    }
}

pub(super) fn stage_in_result(state: &State) -> (bool, bool) {
    let failed = all_joined_players_failed(state);
    let disqualified = state
        .score_info
        .iter()
        .flatten()
        .any(|score| score.disqualified);
    (failed, disqualified)
}

#[inline(always)]
pub(super) const fn stage_in_stinger_seconds(failed: bool, srpg10: bool) -> f32 {
    if srpg10 {
        if failed {
            SRPG10_EVAL_FAILED_SECONDS
        } else {
            SRPG10_EVAL_PASSED_SECONDS
        }
    } else {
        EVAL_STAGE_IN_TOTAL_SECONDS
    }
}

pub(super) fn build_srpg10_failed_stinger() -> Vec<Actor> {
    vec![
        act!(sprite_static(visual_styles::SRPG10_EVAL_PAINT):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoomto(screen_width() + 350.0, screen_height() + 200.0):
            z(SRPG10_EVAL_Z):
            decelerate(0.75): zoomto(screen_width() + 250.0, screen_height()):
            sleep(SRPG10_EVAL_FAILED_SECONDS - 1.25):
            linear(0.5): alpha(0.0):
            linear(0.0): visible(false)
        ),
        act!(quad:
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, 0.8):
            z(SRPG10_EVAL_Z + 1):
            sleep(1.5):
            linear(0.375): alpha(1.0):
            sleep(0.625):
            linear(0.5): alpha(0.0):
            linear(0.0): visible(false)
        ),
        act!(sprite_static(visual_styles::SRPG10_EVAL_RED_LINES):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoom(SRPG10_EVAL_ZOOM):
            z(SRPG10_EVAL_Z + 2):
            alpha(0.0):
            accelerate(0.1): alpha(1.0):
            sleep(SRPG10_EVAL_FAILED_SECONDS - 0.6):
            linear(0.5): alpha(0.0):
            linear(0.0): visible(false)
        ),
        act!(sprite_static(visual_styles::SRPG10_EVAL_EXPEDITION_FAILED):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoom(SRPG10_EVAL_ZOOM):
            z(SRPG10_EVAL_Z + 3):
            alpha(0.0):
            linear(0.375): alpha(1.0):
            sleep(SRPG10_EVAL_FAILED_SECONDS - 0.875):
            linear(0.5): alpha(0.0):
            linear(0.0): visible(false)
        ),
    ]
}

pub(super) fn build_srpg10_passed_stinger() -> Vec<Actor> {
    vec![
        act!(sprite_static(visual_styles::SRPG10_EVAL_PASS_BG):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoom(SRPG10_EVAL_ZOOM):
            z(SRPG10_EVAL_Z):
            sleep(0.5):
            linear(0.5): alpha(0.0):
            linear(0.0): visible(false)
        ),
        act!(sprite_static(visual_styles::SRPG10_EVAL_GOLD_LEAF_BG):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoom(SRPG10_EVAL_ZOOM):
            z(SRPG10_EVAL_Z + 1):
            decelerate(0.1): zoom(0.5):
            sleep(0.4):
            linear(0.5): alpha(0.0):
            linear(0.0): visible(false)
        ),
        act!(sprite_static(visual_styles::SRPG10_EVAL_VICTORY):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoom(0.5):
            z(SRPG10_EVAL_Z + 2):
            decelerate(0.1): zoom(0.3):
            sleep(0.4):
            linear(0.5): alpha(0.0):
            linear(0.0): visible(false)
        ),
    ]
}

pub(super) fn build_stage_in_stinger(state: &State) -> Vec<Actor> {
    let (failed, disqualified) = stage_in_result(state);
    let failed = failed || disqualified;
    let srpg10 = state.context.policy.srpg10_visuals;
    if state.screen_elapsed > stage_in_stinger_seconds(failed, srpg10) {
        return vec![];
    }

    if srpg10 {
        return if failed {
            build_srpg10_failed_stinger()
        } else {
            build_srpg10_passed_stinger()
        };
    }

    let texture_key = stage_in_stinger_texture_key(failed, disqualified);
    let mut actors = vec![act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, 1.0): z(1250):
        sleep(EVAL_STAGE_IN_BLACK_DELAY_SECONDS):
        linear(EVAL_STAGE_IN_BLACK_FADE_SECONDS): alpha(0.0):
        linear(0.0): visible(false)
    )];
    if let Some(texture_key) = texture_key {
        actors.push(act!(sprite_static(texture_key):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoom(0.8):
            z(1251):
            alpha(0.0):
            accelerate(EVAL_STAGE_IN_TEXT_FADE_IN_SECONDS): alpha(1.0):
            sleep(EVAL_STAGE_IN_TEXT_HOLD_SECONDS):
            decelerate(EVAL_STAGE_IN_TEXT_FADE_OUT_SECONDS): alpha(0.0):
            linear(0.0): visible(false)
        ));
    }
    actors
}

pub(super) fn push_result_dialog_overlay(actors: &mut Vec<Actor>, state: &State) {
    let panel_count = state
        .result_dialogs
        .iter()
        .flatten()
        .filter(|dialog| dialog.shown)
        .count();
    if panel_count == 0 {
        return;
    }

    actors.push(act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0):
        setsize(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, 0.75): z(RESULT_DIALOG_OVERLAY_Z)
    ));

    let max_image_width = (screen_width() - 40.0).min(360.0);
    let max_image_height = (screen_height() - 40.0).min(440.0);
    let mut ordinal = 0_usize;
    for dialog in state
        .result_dialogs
        .iter()
        .flatten()
        .filter(|dialog| dialog.shown)
    {
        let Some(texture_key) = dialog.texture_keys.get(dialog.page) else {
            continue;
        };
        let Some(meta) = deadlib_assets::texture_dims(texture_key.as_ref()) else {
            continue;
        };
        if meta.w == 0 || meta.h == 0 {
            continue;
        }
        let scale = (max_image_width / meta.w as f32)
            .min(max_image_height / meta.h as f32)
            .min(1.0)
            * RESULT_IMAGE_MANUAL_SCALE;
        let image_width = meta.w as f32 * scale;
        let image_height = meta.h as f32 * scale;
        let center_x = if panel_count == 1 {
            screen_center_x()
        } else {
            screen_center_x() + (ordinal as f32 * 2.0 - 1.0) * RESULT_DIALOG_SIDE_OFFSET
        };
        let center_y = screen_center_y();
        actors.push(act!(quad:
            align(0.5, 0.5): xy(center_x, center_y):
            setsize(image_width, image_height):
            diffuse(0.0, 0.0, 0.0, 0.9): z(RESULT_DIALOG_OVERLAY_Z + 1)
        ));
        actors.push(act!(sprite(Arc::clone(texture_key)):
            align(0.5, 0.5): xy(center_x, center_y): zoom(scale):
            z(RESULT_DIALOG_OVERLAY_Z + 2)
        ));
        // Keep the two-pixel border inside the image bounds, as in layoutBoxToImage.
        for (x, y, w, h) in [
            (0.0, 1.0 - image_height * 0.5, image_width, 2.0),
            (0.0, image_height * 0.5 - 1.0, image_width, 2.0),
            (
                1.0 - image_width * 0.5,
                0.0,
                2.0,
                (image_height - 4.0).max(0.0),
            ),
            (
                image_width * 0.5 - 1.0,
                0.0,
                2.0,
                (image_height - 4.0).max(0.0),
            ),
        ] {
            actors.push(act!(quad:
                align(0.5, 0.5): xy(center_x + x, center_y + y): setsize(w, h):
                diffuse(1.0, 1.0, 1.0, 1.0): z(RESULT_DIALOG_OVERLAY_Z + 3)
            ));
        }
        if dialog.texture_keys.len() > 1 {
            let page_y = center_y + image_height * 0.5 + 16.0;
            actors.push(act!(text:
                font("miso"): settext(Arc::clone(&dialog.page_text)):
                align(0.5, 0.5): xy(center_x, page_y): zoom(0.6):
                z(RESULT_DIALOG_OVERLAY_Z + 3)
            ));
            actors.push(act!(text:
                font("miso"): settext("&MENULEFT;"):
                align(0.5, 0.5): xy(center_x - image_width * 0.5 - 22.0, center_y): zoom(0.8):
                z(RESULT_DIALOG_OVERLAY_Z + 3)
            ));
            actors.push(act!(text:
                font("miso"): settext("&MENURiGHT;"):
                align(0.5, 0.5): xy(center_x + image_width * 0.5 + 22.0, center_y): zoom(0.8):
                z(RESULT_DIALOG_OVERLAY_Z + 3)
            ));
        }
        ordinal += 1;
    }
}

/// Phases of the eval auto-screenshot state machine. Advances strictly forward
/// as eval-screen state evolves; the screenshot is taken when we reach `Ready`.
///
/// ```text
///   IntroPlaying
///        v   (intro/rolling-numbers animation finishes)
///   WaitingForGrooveStats
///        v   (GS submit reaches a terminal status; the network layer
///             times out / errors on its own, so no extra cap here)
///   WaitingForModalDismissal
///        v   (user dismisses event/result dialogs; skipped if none opened)
///   Ready
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AutoScreenshotPhase {
    IntroPlaying,
    WaitingForGrooveStats,
    WaitingForModalDismissal,
    Ready,
}

pub fn auto_screenshot_ready(state: &State) -> bool {
    auto_screenshot_phase(state) == AutoScreenshotPhase::Ready
}

pub(super) fn auto_screenshot_phase(state: &State) -> AutoScreenshotPhase {
    let elapsed = state.screen_elapsed;

    let (failed, disqualified) = stage_in_result(state);
    if elapsed < auto_screenshot_intro_done_seconds(state, failed || disqualified) {
        return AutoScreenshotPhase::IntroPlaying;
    }

    if waiting_for_groovestats_submit(state) {
        return AutoScreenshotPhase::WaitingForGrooveStats;
    }

    if state.event_overlay_visible
        || state.event_overlay_pending
        || state.result_dialog_visible
        || state
            .result_dialogs
            .iter()
            .flatten()
            .any(|dialog| !dialog.shown)
    {
        return AutoScreenshotPhase::WaitingForModalDismissal;
    }

    AutoScreenshotPhase::Ready
}

#[inline(always)]
pub(super) const fn auto_screenshot_intro_done_seconds(state: &State, failed: bool) -> f32 {
    stage_in_stinger_seconds(failed, state.context.policy.srpg10_visuals)
        .max(eval_panes::pane_stats::rolling_numbers_approach_seconds())
}

/// True if any player expected a `GrooveStats` submit and the response
/// (terminal status or event progress) hasn't arrived yet.
pub(super) fn waiting_for_groovestats_submit(state: &State) -> bool {
    for player_idx in 0..MAX_PLAYERS {
        let Some(si) = state.score_info[player_idx].as_ref() else {
            continue;
        };
        if !si.expected_groovestats_submit {
            continue;
        }
        if !state.event_progress[player_idx].is_empty() {
            continue;
        }
        let status = state.submissions[player_idx]
            .groovestats_status
            .or(state.submit_groovestats_fallback[player_idx]);
        match status {
            None | Some(score_data::GrooveStatsSubmitUiStatus::Submitting) => return true,
            Some(score_data::GrooveStatsSubmitUiStatus::Submitted) => {
                if !state.submissions[player_idx].event_progress.is_empty() {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

