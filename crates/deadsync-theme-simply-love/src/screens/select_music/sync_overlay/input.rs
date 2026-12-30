use super::super::*;

pub(in crate::screens::select_music) fn unique_sync_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut unique = Vec::with_capacity(paths.len());
    for path in paths {
        if !unique.iter().any(|known| known == path) {
            unique.push(path.clone());
        }
    }
    unique
}

pub(in crate::screens::select_music) fn selected_pack_sync_paths(state: &State, target_pack_key: &str) -> Vec<PathBuf> {
    let mut current_pack_key: Option<&str> = None;
    let mut paths = Vec::new();
    for entry in state.group_entries.iter() {
        match entry {
            MusicWheelEntry::PackHeader {
                name,
                pack_key: entry_pack_key,
                ..
            } => {
                current_pack_key = Some(entry_pack_key.as_deref().unwrap_or_else(|| name.as_ref()));
            }
            MusicWheelEntry::Song(song) if current_pack_key == Some(target_pack_key) => {
                paths.push(song.simfile_path.clone());
            }
            MusicWheelEntry::Song(_) | MusicWheelEntry::Random(_) => {}
        }
    }
    unique_sync_paths(&paths)
}

pub(in crate::screens::select_music) fn prepare_sync_overlay(state: &mut State) {
    clear_preview(state);
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;
}

pub(in crate::screens::select_music) fn sync_overlay_apply_beat(
    overlay: &mut NullOrDieOverlayData,
    beat_seq: usize,
    row: Vec<f64>,
    freq_delta: Option<Vec<f64>>,
    refresh: &mut NullOrDieOverlayRefresh,
) {
    if let Some(freq_delta) = freq_delta
        && overlay.phase == NullOrDieOverlayPhase::Running
        && overlay.cols > 0
        && overlay.freq_rows > 0
        && freq_delta.len() == overlay.freq_rows.saturating_mul(overlay.cols)
    {
        if overlay.freq_domain.len() != freq_delta.len() {
            overlay.freq_domain.resize(freq_delta.len(), 0.0);
        }
        for (sum, value) in overlay.freq_domain.iter_mut().zip(freq_delta) {
            *sum += value;
        }
        refresh.heat();
    }

    if overlay.phase != NullOrDieOverlayPhase::Running
        || overlay.kernel_target != crate::SimplyLoveSyncKernelTarget::Digest
        || overlay.cols == 0
        || row.len() != overlay.cols
    {
        return;
    }

    overlay.beats_processed = overlay.beats_processed.max(beat_seq + 1);
    overlay.digest_rows = overlay.beats_processed;
    overlay.beat_digest.extend_from_slice(row.as_slice());
    for (sum, value) in overlay.digest_col_sums.iter_mut().zip(row.iter().copied()) {
        *sum += value;
    }
    overlay.convolution =
        sync_convolution_from_digest_sums(&overlay.digest_col_sums, overlay.kernel_type);
    overlay.preview_bias_ms = sync_peak_bias_ms(
        &overlay.convolution,
        &overlay.times_ms,
        overlay.edge_discard,
    );
    refresh.meshes();
}

pub(in crate::screens::select_music) fn sync_overlay_apply_event(
    overlay: &mut NullOrDieOverlayData,
    event: crate::SimplyLoveSyncStreamEvent,
    refresh: &mut NullOrDieOverlayRefresh,
) {
    match event {
        crate::SimplyLoveSyncStreamEvent::Init {
            cols,
            freq_rows,
            planned_beats,
            kernel_target,
            kernel,
            times_ms,
        } => {
            overlay.cols = cols;
            overlay.freq_rows = freq_rows;
            overlay.total_beats = planned_beats;
            overlay.digest_rows = 0;
            overlay.times_ms = times_ms;
            overlay.freq_domain.clear();
            overlay.beat_digest.clear();
            overlay.kernel_target = kernel_target;
            overlay.kernel_type = kernel;
            overlay.digest_col_sums = vec![0.0; cols];
            overlay.post_rows = 0;
            overlay.post_kernel.clear();
            overlay.convolution.clear();
            overlay.curve_mesh = None;
            overlay.beats_processed = 0;
            overlay.preview_bias_ms = None;
        }
        crate::SimplyLoveSyncStreamEvent::Beat {
            beat_seq,
            digest_row,
            freq_delta,
        } => sync_overlay_apply_beat(overlay, beat_seq, digest_row, freq_delta, refresh),
        crate::SimplyLoveSyncStreamEvent::Convolution {
            rows,
            post_kernel,
            convolution,
            edge_discard,
        } => {
            overlay.post_rows = rows;
            overlay.post_kernel = post_kernel;
            overlay.convolution = convolution;
            overlay.edge_discard = edge_discard;
            overlay.preview_bias_ms = sync_peak_bias_ms(
                &overlay.convolution,
                &overlay.times_ms,
                overlay.edge_discard,
            );
            refresh.meshes();
        }
        crate::SimplyLoveSyncStreamEvent::Done(estimate) => {
            overlay.final_bias_ms = Some(estimate.bias_ms);
            overlay.final_confidence = Some(estimate.confidence);
        }
    }
}

pub(in crate::screens::select_music) fn sync_overlay_apply_result(
    overlay: &mut NullOrDieOverlayData,
    result: Result<crate::SimplyLoveSyncSongResult, String>,
    refresh: &mut NullOrDieOverlayRefresh,
) {
    match result {
        Ok(result) => {
            overlay.result_cached = result.cached;
            if overlay.times_ms.is_empty() {
                overlay.times_ms.clone_from(&result.plot.times_ms);
                overlay.cols = result.plot.cols;
            }
            overlay.freq_rows = result.plot.freq_rows;
            overlay.freq_domain.clone_from(&result.plot.freq_domain);
            overlay.total_beats = overlay.total_beats.max(result.plot.digest_rows);
            overlay.beats_processed = overlay.beats_processed.max(result.plot.digest_rows);
            if overlay.beat_digest.len() != result.plot.beat_digest.len() {
                overlay.beat_digest.clone_from(&result.plot.beat_digest);
            }
            overlay.digest_rows = result.plot.digest_rows;
            overlay.post_rows = result.plot.post_rows;
            overlay.post_kernel.clone_from(&result.plot.post_kernel);
            if overlay.convolution.is_empty() {
                overlay.convolution.clone_from(&result.plot.convolution);
                overlay.edge_discard = result.plot.edge_discard;
            }
            overlay.final_bias_ms = Some(result.estimate.bias_ms);
            overlay.final_confidence = Some(result.estimate.confidence);
            if overlay.preview_bias_ms.is_none() {
                overlay.preview_bias_ms = sync_peak_bias_ms(
                    &overlay.convolution,
                    &overlay.times_ms,
                    overlay.edge_discard,
                );
            }
            set_sync_overlay_phase(overlay, NullOrDieOverlayPhase::Ready);
            refresh.meshes();
        }
        Err(err) => {
            set_sync_overlay_phase(overlay, NullOrDieOverlayPhase::Failed);
            overlay.error_text = Some(err);
        }
    }
}

pub(in crate::screens::select_music) fn apply_song_sync_events(
    overlay: &mut NullOrDieOverlayData,
    events: &mut Vec<crate::SimplyLoveSyncEvent>,
) {
    let has_events = !events.is_empty();
    let mut refresh = NullOrDieOverlayRefresh::default();
    for event in events.drain(..) {
        match event {
            crate::SimplyLoveSyncEvent::SongStream(event) => {
                sync_overlay_apply_event(overlay, event, &mut refresh);
            }
            crate::SimplyLoveSyncEvent::SongFinished(result) => {
                sync_overlay_apply_result(overlay, result, &mut refresh);
            }
            crate::SimplyLoveSyncEvent::RowStarted { .. }
            | crate::SimplyLoveSyncEvent::RowInit { .. }
            | crate::SimplyLoveSyncEvent::RowBeat { .. }
            | crate::SimplyLoveSyncEvent::RowCached { .. }
            | crate::SimplyLoveSyncEvent::RowFinished { .. }
            | crate::SimplyLoveSyncEvent::BatchSaveFinished { .. }
            | crate::SimplyLoveSyncEvent::Finished => {}
            crate::SimplyLoveSyncEvent::Disconnected => {
                if overlay.phase == NullOrDieOverlayPhase::Running {
                    set_sync_overlay_phase(overlay, NullOrDieOverlayPhase::Failed);
                    overlay.error_text =
                        Some(tr("SelectMusic", "SyncWorkerDisconnected").to_string());
                }
            }
        }
    }
    refresh.flush(overlay);
    if has_events {
        overlay.invalidate_presentation();
    }
}

pub fn apply_sync_analysis_events(
    state: &mut State,
    owner: crate::SimplyLoveSyncOwner,
    events: &mut Vec<crate::SimplyLoveSyncEvent>,
) {
    match owner {
        crate::SimplyLoveSyncOwner::SelectMusicSong => {
            if let SyncOverlayState::NullOrDie(overlay) = &mut state.sync_overlay {
                apply_song_sync_events(overlay, events);
            } else {
                events.clear();
            }
        }
        crate::SimplyLoveSyncOwner::SelectMusicPack => {
            for event in events.drain(..) {
                crate::screens::pack_sync::apply_event(&mut state.pack_sync_overlay, event);
            }
        }
        crate::SimplyLoveSyncOwner::OptionsPack
        | crate::SimplyLoveSyncOwner::ContentBrowserPack => {
            events.clear();
        }
    }
}

pub(in crate::screens::select_music) fn show_sync_song_overlay(state: &mut State) {
    let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index) else {
        return;
    };
    let song = song.clone();
    let target_chart_type = state.session.play_style.chart_type();
    let steps_index = selected_steps_index_for_sync(state);
    let chart_ix = selected_chart_ix_for_sync(song.as_ref(), target_chart_type, steps_index);
    let chart = chart_ix.and_then(|ix| song.charts.get(ix));
    let chart_label = chart.map(sync_chart_label).unwrap_or_default();

    prepare_sync_overlay(state);

    let graph_mode = state.sync_graph_mode;
    let graph_orientation = state.sync_graph_orientation;
    let graph_origin = state.sync_graph_origin;
    let confidence_threshold = f64::from(state.sync_confidence_percent) / 100.0;

    let simfile_path = song.simfile_path.clone();
    let song_title = song.display_full_title(false);

    let phase = if let (Some(chart_ix), Some(_)) = (chart_ix, chart) {
        queue_sync(
            state,
            crate::SimplyLoveSyncRequest::StartAnalysis {
                owner: crate::SimplyLoveSyncOwner::SelectMusicSong,
                targets: vec![crate::SimplyLoveSyncTarget {
                    song: song.clone(),
                    chart_ix,
                }],
                emit_freq_delta: matches!(graph_mode, SyncGraphMode::Frequency),
            },
        );
        NullOrDieOverlayPhase::Running
    } else {
        NullOrDieOverlayPhase::AnalysisUnavailable
    };

    state.sync_overlay = SyncOverlayState::NullOrDie(Box::new(NullOrDieOverlayData {
        simfile_path,
        song_title,
        chart_label,
        kernel_target: crate::SimplyLoveSyncKernelTarget::Digest,
        kernel_type: crate::SimplyLoveSyncKernel::Rising,
        graph_mode,
        graph_orientation,
        graph_origin,
        confidence_threshold,
        cols: 0,
        freq_rows: 0,
        total_beats: 0,
        digest_rows: 0,
        times_ms: Vec::new(),
        freq_domain: Vec::new(),
        beat_digest: Vec::new(),
        digest_col_sums: Vec::new(),
        post_rows: 0,
        post_kernel: Vec::new(),
        convolution: Vec::new(),
        curve_mesh: None,
        edge_discard: 2,
        beats_processed: 0,
        preview_bias_ms: None,
        final_bias_ms: None,
        final_confidence: None,
        result_cached: false,
        phase,
        phase_changed_at: Instant::now(),
        error_text: None,
        manual_delta_seconds: 0.0,
        nav_held_dir: None,
        nav_held_since: None,
        nav_last_tick_at: None,
        nav_last_sfx_at: None,
        confirm_selection: None,
        presentation_revision: 0,
        presentation: RefCell::new(None),
    }));
}

pub(in crate::screens::select_music) fn show_sync_pack_overlay(state: &mut State) {
    let Some(MusicWheelEntry::PackHeader { name, pack_key, .. }) =
        state.entries.get(state.selected_index)
    else {
        return;
    };
    let pack_name = name.to_string();
    let pack_key = pack_key.as_deref().unwrap_or_else(|| name.as_ref());
    let simfile_paths = selected_pack_sync_paths(state, pack_key);
    if simfile_paths.is_empty() {
        return;
    }
    prepare_sync_overlay(state);
    state.sync_overlay = SyncOverlayState::Manual(ManualSyncOverlayData {
        target: ManualSyncTarget::Pack {
            pack_name,
            simfile_paths,
        },
        delta_seconds: 0.0,
        yes_selected: true,
    });
}

pub(in crate::screens::select_music) fn sync_overlay_apply_action(overlay: &ManualSyncOverlayData) -> Option<ThemeEffect> {
    if !overlay.yes_selected || !manual_sync_has_change(overlay) {
        return None;
    }
    let delta_seconds = sync_quantized_offset(overlay.delta_seconds);
    match &overlay.target {
        ManualSyncTarget::Pack { simfile_paths, .. } => {
            let changes = unique_sync_paths(simfile_paths)
                .into_iter()
                .map(|simfile_path| SongOffsetSyncChange {
                    simfile_path,
                    delta_seconds,
                })
                .collect::<Vec<_>>();
            (!changes.is_empty()).then_some(ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Sync(
                    crate::SimplyLoveSyncRequest::ApplySongOffsetBatch {
                        owner: crate::SimplyLoveSyncOwner::SelectMusicPack,
                        changes,
                    },
                ),
            ))
        }
    }
}

pub(in crate::screens::select_music) fn handle_manual_sync_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if !ev.pressed {
        return ThemeEffect::None;
    }

    let mut close_overlay = false;
    let mut apply_action = None;
    let mut play_change = false;
    let mut play_start = false;

    {
        let SyncOverlayState::Manual(overlay) = &mut state.sync_overlay else {
            return ThemeEffect::None;
        };
        match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left => {
                overlay.delta_seconds += SYNC_ADJUST_STEP_SECONDS;
                play_change = true;
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right => {
                overlay.delta_seconds -= SYNC_ADJUST_STEP_SECONDS;
                play_change = true;
            }
            VirtualAction::p1_up
            | VirtualAction::p1_menu_up
            | VirtualAction::p2_up
            | VirtualAction::p2_menu_up => {
                if !overlay.yes_selected && manual_sync_has_change(overlay) {
                    overlay.yes_selected = true;
                    play_change = true;
                }
            }
            VirtualAction::p1_down
            | VirtualAction::p1_menu_down
            | VirtualAction::p2_down
            | VirtualAction::p2_menu_down => {
                if overlay.yes_selected && manual_sync_has_change(overlay) {
                    overlay.yes_selected = false;
                    play_change = true;
                }
            }
            VirtualAction::p1_start | VirtualAction::p2_start => {
                apply_action = sync_overlay_apply_action(overlay);
                close_overlay = true;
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

    if play_change {
        queue_sfx(state, "assets/sounds/change.ogg");
    }
    if play_start {
        queue_sfx(state, "assets/sounds/start.ogg");
    }
    if close_overlay {
        hide_sync_overlay(state);
    }
    apply_action.unwrap_or(ThemeEffect::None)
}

pub(in crate::screens::select_music) fn handle_null_or_die_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    let mut close_overlay = false;
    let mut apply_sync: Option<(PathBuf, f32)> = None;
    let mut play_change = false;
    let mut play_start = false;
    let mut play_unjoin = false;

    {
        let SyncOverlayState::NullOrDie(overlay) = &mut state.sync_overlay else {
            return ThemeEffect::None;
        };

        if !ev.pressed {
            match ev.action {
                VirtualAction::p1_left
                | VirtualAction::p1_menu_left
                | VirtualAction::p2_left
                | VirtualAction::p2_menu_left => {
                    if overlay.nav_held_dir == Some(1) {
                        clear_sync_song_hold(overlay);
                    }
                }
                VirtualAction::p1_right
                | VirtualAction::p1_menu_right
                | VirtualAction::p2_right
                | VirtualAction::p2_menu_right => {
                    if overlay.nav_held_dir == Some(-1) {
                        clear_sync_song_hold(overlay);
                    }
                }
                _ => {}
            }
        } else {
            match overlay.phase {
                NullOrDieOverlayPhase::Running => match ev.action {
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
                NullOrDieOverlayPhase::Ready
                | NullOrDieOverlayPhase::Failed
                | NullOrDieOverlayPhase::AnalysisUnavailable => match overlay.confirm_selection {
                    Some(selected) => match ev.action {
                        VirtualAction::p1_left
                        | VirtualAction::p1_menu_left
                        | VirtualAction::p2_left
                        | VirtualAction::p2_menu_left => {
                            let next = selected.step(-1);
                            if next != selected {
                                overlay.confirm_selection = Some(next);
                                overlay.invalidate_presentation();
                                play_change = true;
                            }
                        }
                        VirtualAction::p1_right
                        | VirtualAction::p1_menu_right
                        | VirtualAction::p2_right
                        | VirtualAction::p2_menu_right => {
                            let next = selected.step(1);
                            if next != selected {
                                overlay.confirm_selection = Some(next);
                                overlay.invalidate_presentation();
                                play_change = true;
                            }
                        }
                        VirtualAction::p1_start
                        | VirtualAction::p2_start
                        | VirtualAction::p1_select
                        | VirtualAction::p2_select => match selected {
                            ConfirmAction::Confirm => {
                                if combined_sync_has_change(overlay) {
                                    // Movement accumulated at 0.01 ms
                                    // granularity for fine-grained feel, but
                                    // commit to the simfile in clean whole-ms
                                    // increments — sub-ms precision is below
                                    // the audible threshold and below typical
                                    // frame timing, so the rounded value is
                                    // what the player actually experiences.
                                    let delta_seconds =
                                        sync_round_to_ms(combined_sync_quantized_delta(overlay));
                                    if delta_seconds.is_finite() && delta_seconds.abs() >= 0.000_5 {
                                        apply_sync =
                                            Some((overlay.simfile_path.clone(), delta_seconds));
                                    }
                                }
                                exit_confirm_mode(overlay);
                                close_overlay = true;
                                play_start = true;
                            }
                            ConfirmAction::Edit => {
                                exit_confirm_mode(overlay);
                                play_start = true;
                            }
                            ConfirmAction::Discard => {
                                exit_confirm_mode(overlay);
                                close_overlay = true;
                                play_unjoin = true;
                            }
                        },
                        VirtualAction::p1_back | VirtualAction::p2_back => {
                            // BACK in Confirm mode now cancels the entire
                            // overlay (matching the on-screen "BACK: CANCEL"
                            // hint) — discarding any pending manual nudge
                            // without applying it.
                            exit_confirm_mode(overlay);
                            close_overlay = true;
                            play_unjoin = true;
                        }
                        _ => {}
                    },
                    None => match ev.action {
                        VirtualAction::p1_left
                        | VirtualAction::p1_menu_left
                        | VirtualAction::p2_left
                        | VirtualAction::p2_menu_left => {
                            apply_sync_song_manual_nudge(overlay, SYNC_SONG_TAP_STEP_SECONDS);
                            begin_sync_song_hold(overlay, 1);
                            play_change = true;
                        }
                        VirtualAction::p1_right
                        | VirtualAction::p1_menu_right
                        | VirtualAction::p2_right
                        | VirtualAction::p2_menu_right => {
                            apply_sync_song_manual_nudge(overlay, -SYNC_SONG_TAP_STEP_SECONDS);
                            begin_sync_song_hold(overlay, -1);
                            play_change = true;
                        }
                        VirtualAction::p1_start
                        | VirtualAction::p2_start
                        | VirtualAction::p1_select
                        | VirtualAction::p2_select => {
                            // Always enter Confirm mode on SELECT/START so the
                            // user reaches a consistent review surface
                            // regardless of whether they nudged the offset.
                            // The Confirm button's apply path re-validates
                            // the delta and is a safe no-op when there is
                            // nothing to apply.
                            enter_confirm_mode(overlay);
                            play_start = true;
                        }
                        VirtualAction::p1_back | VirtualAction::p2_back => {
                            close_overlay = true;
                            play_start = true;
                        }
                        _ => {}
                    },
                },
            }
        }
    }

    if play_change {
        queue_sfx(state, "assets/sounds/change.ogg");
    }
    if play_start {
        queue_sfx(state, "assets/sounds/start.ogg");
    }
    if play_unjoin {
        queue_sfx(state, "assets/sounds/unjoin.ogg");
    }
    if close_overlay {
        hide_sync_overlay(state);
    }
    if let Some((simfile_path, delta_seconds)) = apply_sync {
        return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Sync(
            crate::SimplyLoveSyncRequest::ApplySongOffset {
                simfile_path,
                delta_seconds,
            },
        ));
    }
    ThemeEffect::None
}

pub(in crate::screens::select_music) fn handle_sync_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    match &state.sync_overlay {
        SyncOverlayState::Hidden => ThemeEffect::None,
        SyncOverlayState::Manual(_) => handle_manual_sync_overlay_input(state, ev),
        SyncOverlayState::NullOrDie(_) => handle_null_or_die_overlay_input(state, ev),
    }
}

