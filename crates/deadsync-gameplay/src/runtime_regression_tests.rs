mod runtime_regression_tests {
    use super::*;
    include!("pad_stick_tests.rs");
    include!("replay_pad_stick_tests.rs");
    include!("stage_policy_tests.rs");
    include!("practice_session_tests.rs");
    include!("practice_editor_tests.rs");
    use deadsync_chart::notes::ParsedNote;
    use deadsync_chart::{
        ArrowStats, GameplayChartData, SongData, StaminaCounts, SyncPref, TechCounts,
    };
    use deadsync_core::song_time::SongTimeNs;
    use deadsync_input::{InputEvent, VirtualAction};
    use deadsync_rules::note::{HoldData, HoldResult, MineResult};
    use deadsync_rules::timing::{ComboSegment, DelaySegment, TimingData, TimingSegments};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Instant;

    #[derive(Clone)]
    pub(super) struct TestProfile {
        remove_mask_bits: u8,
        turn_option: GameplayTurnOption,
        attack_mode: GameplayAttackMode,
        column_flash_options: ColumnFlashOptions,
        tap_explosion_options: TapExplosionOptions,
        error_bar_options: GameplayErrorBarOptions,
        fantastic_options: FantasticWindowOptions,
        fantastic_feedback_options: FantasticFeedbackOptions,
        noteskin_name: &'static str,
        mini_percent: f32,
        pub(super) global_offset_shift_ms: i32,
        mini_indicator_options: GameplayMiniIndicatorOptions,
        target_score: GameplayTargetScoreSetting,
        target_score_kind: GameplayTargetScoreKind,
        target_score_miss_policy: GameplayTargetScoreMissPolicy,
        golf_enabled: bool,
        combo_milestones_enabled: bool,
    }

    impl Default for TestProfile {
        fn default() -> Self {
            Self {
                remove_mask_bits: 0,
                turn_option: GameplayTurnOption::None,
                attack_mode: GameplayAttackMode::On,
                column_flash_options: ColumnFlashOptions::default(),
                tap_explosion_options: TapExplosionOptions::default(),
                error_bar_options: GameplayErrorBarOptions::default(),
                fantastic_options: FantasticWindowOptions {
                    base_fa_plus_s: 0.0,
                    custom_fantastic_window_s: None,
                    fa_plus_10ms_blue_window: false,
                },
                fantastic_feedback_options: FantasticFeedbackOptions::default(),
                noteskin_name: DEFAULT_NOTESKIN_NAME,
                mini_percent: 0.0,
                global_offset_shift_ms: 0,
                mini_indicator_options: GameplayMiniIndicatorOptions::default(),
                target_score: GameplayTargetScoreSetting::default(),
                target_score_kind: GameplayTargetScoreKind::Itg,
                target_score_miss_policy: GameplayTargetScoreMissPolicy::Nothing,
                golf_enabled: false,
                combo_milestones_enabled: true,
            }
        }
    }

    const fn all_tap_explosion_options() -> TapExplosionOptions {
        TapExplosionOptions {
            fantastic: true,
            excellent: true,
            great: true,
            decent: true,
            way_off: true,
            miss: true,
            held: true,
            holding: true,
        }
    }

    fn error_bar_profile(options: GameplayErrorBarOptions) -> TestProfile {
        TestProfile {
            error_bar_options: options,
            ..TestProfile::default()
        }
    }

    impl GameplayProfileData for TestProfile {
        fn golf_scoring_enabled(&self) -> bool { self.golf_enabled }
        fn insert_mask_bits(&self) -> u8 {
            0
        }

        fn remove_mask_bits(&self) -> u8 {
            self.remove_mask_bits
        }

        fn holds_mask_bits(&self) -> u8 {
            0
        }

        fn appearance_mask_bits(&self) -> u8 {
            0
        }

        fn accel_mask_bits(&self) -> u8 {
            0
        }

        fn visual_mask_bits(&self) -> u16 {
            0
        }

        fn turn_option(&self) -> GameplayTurnOption {
            self.turn_option
        }

        fn attack_mode(&self) -> GameplayAttackMode {
            self.attack_mode
        }

        fn perspective_effects(&self) -> PerspectiveEffects {
            PerspectiveEffects::default()
        }

        fn scroll_effects(&self) -> ScrollEffects {
            ScrollEffects::default()
        }

        fn mini_indicator_options(&self) -> GameplayMiniIndicatorOptions {
            self.mini_indicator_options
        }

        fn target_score(&self) -> GameplayTargetScoreSetting {
            self.target_score
        }

        fn target_score_kind(&self) -> GameplayTargetScoreKind {
            self.target_score_kind
        }

        fn target_score_miss_policy(&self) -> GameplayTargetScoreMissPolicy {
            self.target_score_miss_policy
        }

        fn timing_disabled_windows(&self) -> [bool; 5] {
            [false; 5]
        }

        fn column_flash_options(&self) -> ColumnFlashOptions {
            self.column_flash_options
        }

        fn tap_explosion_options(&self) -> TapExplosionOptions {
            self.tap_explosion_options
        }

        fn fantastic_options(&self, base_fa_plus_s: f32) -> FantasticWindowOptions {
            FantasticWindowOptions {
                base_fa_plus_s,
                ..self.fantastic_options
            }
        }

        fn fantastic_feedback_options(&self) -> FantasticFeedbackOptions {
            self.fantastic_feedback_options
        }

        fn error_bar_options(&self) -> GameplayErrorBarOptions {
            self.error_bar_options
        }

        fn measure_counter_threshold(&self) -> Option<usize> {
            None
        }

        fn note_field_offset_x(&self) -> f32 {
            0.0
        }

        fn noteskin_name(&self) -> String {
            self.noteskin_name.to_string()
        }

        fn mini_percent(&self) -> f32 {
            self.mini_percent
        }

        fn global_offset_shift_ms(&self) -> i32 {
            self.global_offset_shift_ms
        }

        fn visual_delay_ms(&self) -> i32 {
            0
        }

        fn reverse_scroll(&self) -> bool {
            false
        }

        fn column_cues(&self) -> bool {
            false
        }

        fn crossover_cues(&self) -> bool {
            false
        }

        fn crossover_cue_duration_ms(&self) -> u16 {
            0
        }

        fn crossover_cue_quantization(&self) -> u8 {
            0
        }

        fn crossover_cue_brackets(&self) -> bool {
            false
        }

        fn carry_combo_between_songs(&self) -> bool {
            false
        }

        fn calculated_weight_pounds(&self) -> i32 {
            0
        }

        fn hide_lifebar(&self) -> bool {
            false
        }

        fn hide_danger(&self) -> bool {
            false
        }

        fn rescore_early_hits(&self) -> bool {
            false
        }

        fn hide_early_dw_judgments(&self) -> bool {
            false
        }

        fn hide_early_dw_flash(&self) -> bool {
            false
        }

        fn hide_early_dw_column_flash(&self) -> bool {
            false
        }

        fn combo_milestones_enabled(&self) -> bool {
            self.combo_milestones_enabled
        }
    }

    pub(super) struct NoSongLuaRuntime;

    impl SongLuaRuntimeBuilder<(), (), ()> for NoSongLuaRuntime {
        fn build_song_lua_runtime(
            self,
            params: SongLuaRuntimeWindowBuild<'_>,
        ) -> SongLuaRuntimeBuildOutput<(), (), ()> {
            (
                std::array::from_fn(|_| Vec::new()),
                std::array::from_fn(|_| Vec::new()),
                build_song_lua_runtime_visuals(
                    Vec::new(),
                    None,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    [(); MAX_PLAYERS],
                    std::array::from_fn(|_| Vec::new()),
                    std::array::from_fn(|_| Vec::new()),
                    std::array::from_fn(|_| Vec::new()),
                    (),
                    Vec::new(),
                    [false; MAX_PLAYERS],
                    [(); 4],
                    std::array::from_fn(|_| Vec::new()),
                    std::array::from_fn(|_| SongLuaNoteHideWindows::default()),
                    std::array::from_fn(|_| Vec::new()),
                    std::array::from_fn(|_| Vec::new()),
                    params.screen_width,
                    params.screen_height,
                ),
            )
        }
    }

    pub(super) type State = GameplayRuntimeState<TestProfile, (), (), ()>;

    fn assert_valid_hot_state_for_tests(state: &State, delta_time: f32, music_time_sec: f32) {
        debug_assert!(
            delta_time.is_finite() && delta_time >= 0.0,
            "invalid delta_time={delta_time}"
        );
        debug_assert!(
            music_time_sec.is_finite(),
            "invalid music_time_sec={music_time_sec}"
        );
        debug_assert!(
            state.setup.num_players > 0 && state.setup.num_players <= MAX_PLAYERS,
            "invalid num_players={}",
            state.setup.num_players
        );
        debug_assert!(
            state.setup.num_cols > 0 && state.setup.num_cols <= MAX_COLS,
            "invalid num_cols={}",
            state.setup.num_cols
        );
        debug_assert!(
            state.setup.cols_per_player > 0 && state.setup.cols_per_player <= MAX_COLS,
            "invalid cols_per_player={}",
            state.setup.cols_per_player
        );
        debug_assert_eq!(
            state.chart_runtime.notes.len(),
            state.chart_runtime.note_time_cache_ns.len()
        );
        debug_assert_eq!(
            state.chart_runtime.notes.len(),
            state.chart_runtime.hold_end_time_cache_ns.len()
        );
        debug_assert_eq!(
            state.chart_runtime.notes.len(),
            state.chart_runtime.note_displayed_beat_cache.len()
        );
        debug_assert!(
            state
                .chart_runtime
                .notes
                .iter()
                .enumerate()
                .all(|(note_index, note)| {
                    let timing =
                        &state.timing_runtime.timing_players[state.player_for_col(note.column)];
                    state.chart_runtime.note_time_cache_ns[note_index]
                        == timing.get_time_for_beat_ns(note.beat)
                        && state.chart_runtime.hold_end_time_cache_ns[note_index]
                            == note.hold.as_ref().map_or(INVALID_SONG_TIME_NS, |hold| {
                                timing.get_time_for_beat_ns(hold.end_beat)
                            })
                })
        );
        debug_assert_eq!(
            state.chart_runtime.notes.len(),
            state.chart_runtime.column_judgment_eligible.len()
        );
        debug_assert_eq!(
            state.chart_runtime.notes.len(),
            state.chart_runtime.lane_indices.note_itg_rows.len()
        );
        debug_assert!(
            state
                .chart_runtime
                .notes
                .iter()
                .zip(&state.chart_runtime.lane_indices.note_itg_rows)
                .all(|(note, &row)| row == beat_to_note_row(note.beat))
        );
        debug_assert!(
            state
                .chart_runtime
                .notes
                .iter()
                .enumerate()
                .all(|(note_index, note)| {
                    let timing =
                        &state.timing_runtime.timing_players[state.player_for_col(note.column)];
                    let cached = state.chart_runtime.note_displayed_beat_cache[note_index];
                    cached[0].to_bits() == timing.get_displayed_beat(note.beat).to_bits()
                        && cached[1].to_bits()
                            == timing
                                .get_displayed_beat(
                                    note.hold.as_ref().map_or(note.beat, |hold| hold.end_beat),
                                )
                                .to_bits()
                })
        );
        debug_assert!(
            state
                .chart_runtime
                .displayed_beat_monotonic
                .iter()
                .enumerate()
                .all(|(player, &cached)| cached
                    == state.source.gameplay_charts[player]
                        .timing_segments
                        .scrolls
                        .iter()
                        .all(|segment| segment.ratio.is_finite() && segment.ratio > f32::EPSILON))
        );
        debug_assert_eq!(
            state.chart_runtime.notes.len(),
            state.hold_runtime.hold_decay_active.len()
        );
        debug_assert_eq!(
            state.chart_runtime.notes.len(),
            state.chart_runtime.row_indices.note_row_entry_indices.len()
        );
        for player in 0..state.setup.num_players {
            let (start, end) = state.chart_runtime.note_ranges.range(player);
            debug_assert!(start <= end && end <= state.chart_runtime.notes.len());
            let (row_start, row_end) = state.chart_runtime.row_indices.row_entry_ranges[player];
            debug_assert!(row_start <= row_end && row_end <= state.chart_runtime.row_entries.len());
            debug_assert!(
                state.chart_runtime.row_indices.judged_row_cursor[player] >= row_start
                    && state.chart_runtime.row_indices.judged_row_cursor[player] <= row_end
            );
            debug_assert!(
                state.chart_runtime.mine_scan.next_tap_miss_cursor[player] >= start
                    && state.chart_runtime.mine_scan.next_tap_miss_cursor[player] <= end
            );
            debug_assert!(
                state.chart_runtime.mine_scan.next_mine_avoid_cursor[player] >= start
                    && state.chart_runtime.mine_scan.next_mine_avoid_cursor[player] <= end
            );
            debug_assert_eq!(
                state.chart_runtime.mine_scan.mine_note_ix[player].len(),
                state.chart_runtime.mine_scan.mine_note_time_ns[player].len()
            );
            debug_assert!(
                state.chart_runtime.mine_scan.next_mine_ix_cursor[player]
                    <= state.chart_runtime.mine_scan.mine_note_ix[player].len()
            );
        }
        for player in 0..state.setup.num_players {
            let (start, end) = state.chart_runtime.note_ranges.range(player);
            debug_assert!(
                state.chart_runtime.mine_scan.mine_note_time_ns[player]
                    .windows(2)
                    .all(|pair| pair[0] <= pair[1])
            );
            for &note_index in &state.chart_runtime.mine_scan.mine_note_ix[player] {
                let note_index = note_index.get();
                debug_assert!(note_index >= start && note_index < end);
                debug_assert!(matches!(
                    state.chart_runtime.notes[note_index].note_type,
                    NoteType::Mine
                ));
            }
        }
        for (note_index, note) in state.chart_runtime.notes.iter().enumerate() {
            if note.can_be_judged && !matches!(note.note_type, NoteType::Mine) {
                debug_assert!(
                    row_entry_for_note(
                        &state.chart_runtime.row_entries,
                        &state.chart_runtime.row_indices.note_row_entry_indices,
                        note_index
                    )
                    .is_some()
                );
            }
        }
        for (row_entry_index, row_entry) in state.chart_runtime.row_entries.iter().enumerate() {
            let first_note_index = row_entry.note_indices()[0].get();
            let player = state.player_for_col(state.chart_runtime.notes[first_note_index].column);
            debug_assert!(
                row_entry_index >= state.chart_runtime.row_indices.row_entry_ranges[player].0
                    && row_entry_index < state.chart_runtime.row_indices.row_entry_ranges[player].1
            );
            for &note_index in row_entry.note_indices() {
                let note_index = note_index.get();
                debug_assert!(note_index < state.chart_runtime.notes.len());
                debug_assert_eq!(
                    row_entry_index_for_note(
                        &state.chart_runtime.row_indices.note_row_entry_indices,
                        note_index,
                    ),
                    Some(row_entry_index)
                );
                let note = &state.chart_runtime.notes[note_index];
                debug_assert_eq!(note.row_index, row_entry.row_index.get());
                debug_assert!(note.can_be_judged);
                debug_assert!(!note.is_fake);
                debug_assert!(!matches!(note.note_type, NoteType::Mine));
            }
        }
        for col in 0..state.setup.num_cols {
            debug_assert!(
                state
                    .display
                    .notefield_motion
                    .column_scroll_dir(col)
                    .is_finite()
            );
            debug_assert!(
                state.chart_runtime.lane_indices.note_indices[col]
                    .windows(2)
                    .all(|pair| {
                        let left = pair[0].get();
                        let right = pair[1].get();
                        left < right
                            && state.chart_runtime.note_time_cache_ns[left]
                                <= state.chart_runtime.note_time_cache_ns[right]
                    })
            );
            for &note_index in &state.chart_runtime.lane_indices.note_indices[col] {
                let note_index = note_index.get();
                debug_assert!(note_index < state.chart_runtime.notes.len());
                debug_assert_eq!(state.chart_runtime.notes[note_index].column, col);
            }
            debug_assert_eq!(
                state.chart_runtime.lane_indices.note_row_indices(col).len(),
                state.chart_runtime.lane_indices.note_indices[col].len()
            );
            debug_assert!(
                state
                    .chart_runtime
                    .lane_indices
                    .note_row_indices(col)
                    .windows(2)
                    .all(|pair| {
                        let left = pair[0].get();
                        let right = pair[1].get();
                        (beat_to_note_row(state.chart_runtime.notes[left].beat), left)
                            <= (
                                beat_to_note_row(state.chart_runtime.notes[right].beat),
                                right,
                            )
                    })
            );
            for &note_index in state.chart_runtime.lane_indices.note_row_indices(col) {
                let note_index = note_index.get();
                debug_assert!(note_index < state.chart_runtime.notes.len());
                debug_assert_eq!(state.chart_runtime.notes[note_index].column, col);
            }
            debug_assert!(
                state.chart_runtime.lane_indices.hold_indices[col]
                    .windows(2)
                    .all(|pair| {
                        let left = pair[0].get();
                        let right = pair[1].get();
                        left < right
                            && state.chart_runtime.note_time_cache_ns[left]
                                <= state.chart_runtime.note_time_cache_ns[right]
                    })
            );
            for &note_index in &state.chart_runtime.lane_indices.hold_indices[col] {
                let note_index = note_index.get();
                debug_assert!(note_index < state.chart_runtime.notes.len());
                debug_assert_eq!(state.chart_runtime.notes[note_index].column, col);
                debug_assert!(matches!(
                    state.chart_runtime.notes[note_index].note_type,
                    NoteType::Hold | NoteType::Roll
                ));
            }
        }
        for col in state.setup.num_cols..MAX_COLS {
            debug_assert!(state.chart_runtime.lane_indices.note_indices[col].is_empty());
            debug_assert!(
                state
                    .chart_runtime
                    .lane_indices
                    .note_row_indices(col)
                    .is_empty()
            );
            debug_assert!(state.chart_runtime.lane_indices.hold_indices[col].is_empty());
        }
        let mut lane_positions = [0usize; MAX_COLS];
        for (note_index, note) in state.chart_runtime.notes.iter().enumerate() {
            if note.column >= state.setup.num_cols {
                continue;
            }
            let lane_pos = lane_positions[note.column];
            debug_assert_eq!(
                state.chart_runtime.lane_indices.note_indices[note.column]
                    .get(lane_pos)
                    .copied(),
                Some(ChartNoteIndex::from_validated(note_index))
            );
            lane_positions[note.column] += 1;
        }
        for col in 0..state.setup.num_cols {
            debug_assert_eq!(
                lane_positions[col],
                state.chart_runtime.lane_indices.note_indices[col].len()
            );
        }
    }

    fn test_row_to_beat(last_row: usize) -> Vec<f32> {
        (0..=last_row)
            .map(|row| row as f32 / ROWS_PER_BEAT as f32)
            .collect()
    }

    fn test_note(column: usize, row_index: usize, note_type: NoteType) -> Note {
        Note {
            participant: None,
            beat: row_index as f32 / ROWS_PER_BEAT as f32,
            quantization_idx: 0,
            column,
            note_type,
            row_index,
            result: None,
            early_result: None,
            hold: None,
            mine_result: None,
            is_fake: false,
            can_be_judged: true,
        }
    }

    fn note_with_judgment(
        column: usize,
        row_index: usize,
        note_type: NoteType,
        grade: JudgeGrade,
        time_error_ms: f32,
    ) -> Note {
        let mut note = test_note(column, row_index, note_type);
        note.result = Some(Judgment {
            time_error_ms,
            time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(time_error_ms, 1.0),
            grade,
            window: None,
            miss_because_held: false,
        });
        note
    }

    fn test_hold(column: usize, row_index: usize, end_row_index: usize) -> Note {
        let mut note = test_note(column, row_index, NoteType::Hold);
        note.hold = Some(HoldData {
            end_row_index,
            end_beat: end_row_index as f32 / ROWS_PER_BEAT as f32,
            result: None,
            life: 1.0,
            let_go_started_at: None,
            let_go_starting_life: 0.0,
            last_held_row_index: row_index,
            last_held_beat: row_index as f32 / ROWS_PER_BEAT as f32,
        });
        note
    }

    fn test_roll(column: usize, row_index: usize, end_row_index: usize) -> Note {
        let mut note = test_hold(column, row_index, end_row_index);
        note.note_type = NoteType::Roll;
        note
    }

    fn test_row_entry_with_times(
        notes: &[Note],
        note_time_cache_ns: &[SongTimeNs],
        row_index: usize,
        nonmine_note_indices: Vec<usize>,
    ) -> RowEntry {
        let mut row_note_indices = [usize::MAX; MAX_COLS];
        let nonmine_note_count = nonmine_note_indices.len() as u8;
        for (i, note_index) in nonmine_note_indices.into_iter().enumerate() {
            row_note_indices[i] = note_index;
        }
        build_row_entry(
            row_index,
            row_note_indices,
            nonmine_note_count,
            notes,
            note_time_cache_ns,
        )
    }

    fn enable_tap_explosion_durations(state: &mut State) {
        for player in 0..MAX_PLAYERS {
            for col in 0..MAX_COLS {
                for window in TAP_EXPLOSION_WINDOWS {
                    state.display.noteskin_effects.set_tap_explosion_duration(
                        player,
                        col,
                        window,
                        false,
                        Some(0.5),
                    );
                    state.display.noteskin_effects.set_tap_explosion_duration(
                        player,
                        col,
                        window,
                        true,
                        Some(0.5),
                    );
                }
            }
        }
    }

    fn set_single_judged_tap(
        state: &mut State,
        column: usize,
        row_index: usize,
        grade: JudgeGrade,
        time_error_ms: f32,
    ) {
        state.chart_runtime.notes = vec![note_with_judgment(
            column,
            row_index,
            NoteType::Tap,
            grade,
            time_error_ms,
        )];
        state.chart_runtime.note_time_cache_ns = vec![song_time_ns_from_seconds(1.0)];
        state.chart_runtime.row_entries = vec![test_row_entry_with_times(
            &state.chart_runtime.notes,
            &state.chart_runtime.note_time_cache_ns,
            row_index,
            vec![0],
        )];
        state.chart_runtime.row_indices.note_row_entry_indices = vec![0];
    }

    fn test_input_edge_at(
        lane: Lane,
        pressed: bool,
        event_music_time_ns: SongTimeNs,
    ) -> GameplayInputEdge {
        let now = std::time::Instant::now();
        GameplayInputEdge {
            lane,
            input_slot: 0,
            pressed,
            source: InputSource::Keyboard,
            record_replay: false,
            captured_at: now,
            captured_host_nanos: 0,
            stored_at: now,
            emitted_at: now,
            queued_at: now,
            event_music_time_ns,
        }
    }

    fn test_input_event(action: VirtualAction) -> InputEvent {
        test_input_event_with_source(action, true, InputSource::Keyboard)
    }

    fn test_input_event_with_source(
        action: VirtualAction,
        pressed: bool,
        source: InputSource,
    ) -> InputEvent {
        let now = Instant::now();
        InputEvent {
            action,
            input_slot: 0,
            pressed,
            source,
            timestamp: now,
            timestamp_host_nanos: 0,
            stored_at: now,
            emitted_at: now,
        }
    }

    fn regression_chart() -> ChartData {
        ChartData {
            radar_numerators: [0.0; 5],
            chart_type: "dance-single".to_string(),
            difficulty: "Challenge".to_string(),
            description: String::new(),
            chart_name: String::new(),
            meter: 12,
            step_artist: String::new(),
            music_file: String::new(),
            music_path: None,
            short_hash: "gameplay-regression".to_string(),
            stats: ArrowStats {
                total_arrows: 2,
                total_steps: 2,
                ..ArrowStats::default()
            },
            tech_counts: TechCounts::default(),
            mines_nonfake: 0,
            stamina_counts: StaminaCounts::default(),
            total_streams: 0,
            matrix_rating: 0.0,
            matrix_profile: Box::default(),
            max_nps: 2.0,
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
            min_bpm: 150.0,
            max_bpm: 150.0,
        }
    }

    fn test_chart(
        stats: ArrowStats,
        timing_segments: TimingSegments,
        chart_attacks: Option<&str>,
    ) -> ChartData {
        let bpms = timing_segments
            .bpms
            .iter()
            .map(|(_, bpm)| *bpm)
            .collect::<Vec<_>>();
        let min_bpm = bpms.iter().copied().reduce(f32::min).unwrap_or(120.0);
        let max_bpm = bpms.iter().copied().reduce(f32::max).unwrap_or(min_bpm);
        ChartData {
            radar_numerators: [0.0; 5],
            chart_type: "dance-single".to_string(),
            difficulty: "Challenge".to_string(),
            description: String::new(),
            chart_name: String::new(),
            meter: 12,
            step_artist: String::new(),
            music_file: String::new(),
            music_path: None,
            short_hash: "score-validity-test".to_string(),
            stats,
            tech_counts: TechCounts::default(),
            mines_nonfake: 0,
            stamina_counts: StaminaCounts::default(),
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
            has_chart_attacks: chart_attacks.is_some_and(|attacks| !attacks.trim().is_empty()),
            possible_grade_points: 0,
            holds_total: 0,
            rolls_total: 0,
            mines_total: 0,
            display_bpm: None,
            min_bpm: f64::from(min_bpm),
            max_bpm: f64::from(max_bpm),
        }
    }

    pub(super) fn regression_song() -> SongData {
        SongData {
            simfile_path: PathBuf::from("songs/Tests/gameplay-regression.ssc"),
            title: "Gameplay Regression".to_string(),
            subtitle: String::new(),
            translit_title: String::new(),
            translit_subtitle: String::new(),
            artist: "Tests".to_string(),
            translit_artist: String::new(),
            genre: String::new(),
            banner_path: None,
            background_path: None,
            background_changes: Vec::new(),
            background_layer2_changes: Vec::new(),
            foreground_changes: Vec::new(),
            background_lua_changes: Vec::new(),
            foreground_lua_changes: Vec::new(),
            has_lua: false,
            cdtitle_path: None,
            music_path: None,
            display_bpm: "150".to_string(),
            offset: 0.0,
            sample_start: None,
            sample_length: None,
            min_bpm: 150.0,
            max_bpm: 150.0,
            normalized_bpms: "0.000=150.000".to_string(),
            song_timing: None,
            music_length_seconds: 60.0,
            first_second: 0.0,
            total_length_seconds: 60,
            precise_last_second_seconds: 60.0,
            precise_note_first_second_seconds: None,
            precise_note_last_second_seconds: Some(60.0),
            last_second_hint: 0.0,
            charts: vec![regression_chart()],
        }
    }

    pub(super) fn regression_payload_with_segments(
        timing_segments: TimingSegments,
        last_row: usize,
    ) -> GameplayChartData {
        let row_to_beat = test_row_to_beat(last_row);
        let timing = TimingData::from_segments(0.0, 0.0, &timing_segments, &row_to_beat);
        GameplayChartData {
            notes: Vec::new(),
            parsed_notes: vec![
                ParsedNote {
                    player: 0,
                    row_index: 48,
                    column: 0,
                    note_type: NoteType::Tap,
                    tail_row_index: None,
                },
                ParsedNote {
                    player: 0,
                    row_index: 96,
                    column: 1,
                    note_type: NoteType::Tap,
                    tail_row_index: None,
                },
            ],
            row_to_beat,
            timing_segments,
            timing,
            chart_attacks: None,
        }
    }

    #[test]
    fn player_timing_preserves_chart_offsets_and_copy_on_write_isolation() {
        for play_style in [
            GameplayInputPlayStyle::Single,
            GameplayInputPlayStyle::Versus,
        ] {
            for separate_charts in [false, true] {
                for shifts in [[0, 0], [15, 15], [-15, -15], [0, 20], [15, -10]] {
                    let song = Arc::new(regression_song());
                    let chart = Arc::new(song.charts[0].clone());
                    let first = Arc::new(regression_payload_with_segments(
                        TimingSegments::default(),
                        96,
                    ));
                    let second = if separate_charts {
                        let mut data = (*first).clone();
                        data.timing.shift_song_offset_seconds(0.075);
                        Arc::new(data)
                    } else {
                        Arc::clone(&first)
                    };
                    let source = [first, second];
                    let config = GameplayConfig {
                        global_offset_seconds: -0.025,
                        machine_allow_per_player_global_offsets: true,
                        ..Default::default()
                    };
                    let mut state = init_gameplay_runtime(
                        song,
                        [Arc::clone(&chart), chart],
                        source.clone(),
                        GameplayViewport::default(),
                        GameplaySession {
                            play_style,
                            ..Default::default()
                        },
                        config,
                        SyncPref::Default,
                        GameplayMiniIndicatorData::default(),
                        GameplayNoteskinData::default(),
                        NoSongLuaRuntime,
                        empty_crossover_annotations,
                        5,
                        1.0,
                        [ScrollSpeedSetting::default(); MAX_PLAYERS],
                        std::array::from_fn(|p| TestProfile {
                            global_offset_shift_ms: shifts[p],
                            ..Default::default()
                        }),
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        [CourseLifeConfig::Bar; MAX_PLAYERS],
                        false,
                        [0; MAX_PLAYERS],
                    );
                    for player in 0..MAX_PLAYERS {
                        let active = if play_style.player_count() == 1 {
                            0
                        } else {
                            player
                        };
                        let mut expected = source[active].timing.clone();
                        expected.set_global_offset_seconds(-0.025 + shifts[active] as f32 / 1000.0);
                        for beat in [-4.0, 0.0, 1.0, 2.0, 16.0] {
                            assert_eq!(
                                state.timing_runtime.timing_players[player]
                                    .get_time_for_beat_ns(beat),
                                expected.get_time_for_beat_ns(beat)
                            );
                        }
                    }
                    let p2_before =
                        state.timing_runtime.timing_players[1].get_time_for_beat_ns(1.0);
                    Arc::make_mut(&mut state.timing_runtime.timing_players[0])
                        .shift_song_offset_seconds(0.125);
                    assert_eq!(
                        state.timing_runtime.timing_players[1].get_time_for_beat_ns(1.0),
                        p2_before
                    );
                }
            }
        }
    }

    fn regression_state() -> State {
        regression_state_with_profiles(std::array::from_fn(|_| TestProfile::default()))
    }

    fn regression_state_with_segments(timing_segments: TimingSegments, last_row: usize) -> State {
        regression_state_with_segments_and_profiles(
            timing_segments,
            last_row,
            std::array::from_fn(|_| TestProfile::default()),
        )
    }

    fn regression_state_with_profiles(profiles: [TestProfile; MAX_PLAYERS]) -> State {
        regression_state_with_segments_and_profiles(TimingSegments::default(), 96, profiles)
    }

    fn regression_state_with_session(session: GameplaySession) -> State {
        regression_state_with_session_and_config(session, GameplayConfig::default())
    }

    fn regression_state_with_session_and_config(
        session: GameplaySession,
        config: GameplayConfig,
    ) -> State {
        regression_state_with_session_profiles_and_scroll(
            session,
            config,
            std::array::from_fn(|_| TestProfile::default()),
            [ScrollSpeedSetting::default(); MAX_PLAYERS],
        )
    }

    fn regression_state_with_session_profiles_and_scroll(
        session: GameplaySession,
        config: GameplayConfig,
        profiles: [TestProfile; MAX_PLAYERS],
        scroll_speeds: [ScrollSpeedSetting; MAX_PLAYERS],
    ) -> State {
        let song = Arc::new(regression_song());
        let chart = Arc::new(song.charts[0].clone());
        let gameplay_chart = Arc::new(regression_payload_with_segments(
            TimingSegments::default(),
            96,
        ));
        init_gameplay_runtime(
            song,
            [chart.clone(), chart],
            [gameplay_chart.clone(), gameplay_chart],
            GameplayViewport::default(),
            session,
            config,
            SyncPref::Default,
            GameplayMiniIndicatorData::default(),
            GameplayNoteskinData::default(),
            NoSongLuaRuntime,
            empty_crossover_annotations,
            5,
            1.0,
            scroll_speeds,
            profiles,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            [CourseLifeConfig::Bar; MAX_PLAYERS],
            false,
            [0; MAX_PLAYERS],
        )
    }

    fn regression_state_with_segments_and_profiles(
        timing_segments: TimingSegments,
        last_row: usize,
        profiles: [TestProfile; MAX_PLAYERS],
    ) -> State {
        let song = Arc::new(regression_song());
        let chart = Arc::new(song.charts[0].clone());
        let gameplay_chart = Arc::new(regression_payload_with_segments(timing_segments, last_row));
        init_gameplay_runtime(
            song,
            [chart.clone(), chart],
            [gameplay_chart.clone(), gameplay_chart],
            GameplayViewport::default(),
            GameplaySession::default(),
            GameplayConfig::default(),
            SyncPref::Default,
            GameplayMiniIndicatorData::default(),
            GameplayNoteskinData::default(),
            NoSongLuaRuntime,
            empty_crossover_annotations,
            5,
            1.0,
            [ScrollSpeedSetting::default(); MAX_PLAYERS],
            profiles,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            [CourseLifeConfig::Bar; MAX_PLAYERS],
            false,
            [0; MAX_PLAYERS],
        )
    }

    fn hold_regression_state(play_style: GameplayInputPlayStyle) -> State {
        let mut timing_segments = TimingSegments::default();
        timing_segments.bpms = vec![(0.0, 120.0)];
        hold_regression_state_with_timing(play_style, timing_segments)
    }

    fn hold_regression_state_with_timing(
        play_style: GameplayInputPlayStyle,
        timing_segments: TimingSegments,
    ) -> State {
        hold_regression_state_with_timing_and_tail(play_style, timing_segments, 96)
    }

    fn hold_regression_state_with_timing_and_tail(
        play_style: GameplayInputPlayStyle,
        timing_segments: TimingSegments,
        tail_row: usize,
    ) -> State {
        hold_regression_state_with_notes(play_style, timing_segments, tail_row.max(96), vec![ParsedNote {
            player: 0,
            row_index: 48,
            column: 0,
            note_type: NoteType::Hold,
            tail_row_index: Some(tail_row),
        }])
    }

    fn hold_regression_state_with_notes(
        play_style: GameplayInputPlayStyle,
        timing_segments: TimingSegments,
        last_row: usize,
        notes: Vec<ParsedNote>,
    ) -> State {
        let mut song = regression_song();
        song.charts[0].chart_type = if play_style.is_pump() {
            "pump-single".to_string()
        } else {
            "dance-single".to_string()
        };
        song.charts[0].stats.total_arrows = notes.len() as u32;
        song.charts[0].stats.total_steps = notes.len() as u32;
        song.charts[0].holds_total = 1;
        song.charts[0].possible_grade_points = 10;
        let chart = Arc::new(song.charts[0].clone());
        let mut gameplay_chart =
            regression_payload_with_segments(timing_segments, last_row);
        gameplay_chart.parsed_notes = notes;
        init_gameplay_runtime(
            Arc::new(song),
            [chart.clone(), chart],
            [Arc::new(gameplay_chart.clone()), Arc::new(gameplay_chart)],
            GameplayViewport::default(),
            GameplaySession {
                play_style,
                ..GameplaySession::default()
            },
            GameplayConfig::default(),
            SyncPref::Default,
            GameplayMiniIndicatorData::default(),
            GameplayNoteskinData::default(),
            NoSongLuaRuntime,
            empty_crossover_annotations,
            5,
            1.0,
            [ScrollSpeedSetting::default(); MAX_PLAYERS],
            std::array::from_fn(|_| TestProfile::default()),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            [CourseLifeConfig::Bar; MAX_PLAYERS],
            false,
            [0; MAX_PLAYERS],
        )
    }

    fn update_hold_regression_frame(state: &mut State, music_nanos: SongTimeNs, delta: f32) {
        let snapshot = GameplayAudioSnapshot {
            stream_clock: GameplayStreamClockSnapshot {
                music_nanos,
                music_seconds_per_second: 0.0,
                has_music_mapping: true,
                valid_at_host_nanos: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        state.update_gameplay_frame(delta, snapshot, "unused", || 1);
    }

    fn set_regression_mine(
        state: &mut State,
        note_index: usize,
        column: usize,
        row_index: usize,
        time_ns: SongTimeNs,
    ) {
        state.chart_runtime.notes[note_index] = test_note(column, row_index, NoteType::Mine);
        state.chart_runtime.note_time_cache_ns[note_index] = time_ns;
        state.chart_runtime.mine_scan.mine_note_ix[0] =
            vec![ChartNoteIndex::from_validated(note_index)];
        state.chart_runtime.mine_scan.mine_note_time_ns[0] = vec![time_ns];
        state.chart_runtime.mine_scan.next_mine_ix_cursor[0] = 0;
        state.chart_runtime.mine_scan.next_mine_avoid_cursor[0] = note_index;
        state.progress.chart_totals.mines_total[0] = 1;
    }

    #[test]
    fn gameplay_target_scores_do_not_depend_on_indicator_visibility() {
        let song = Arc::new(regression_song());
        let chart = Arc::new(song.charts[0].clone());
        let gameplay_chart = Arc::new(regression_payload_with_segments(
            TimingSegments::default(),
            96,
        ));
        for mode in [
            GameplayMiniIndicatorMode::None,
            GameplayMiniIndicatorMode::Pacemaker,
        ] {
            for (targets, expected) in [
                (
                    [
                        GameplayTargetScoreSetting::Star2,
                        GameplayTargetScoreSetting::SPlus,
                    ],
                    [98.0, 94.0],
                ),
                (
                    [GameplayTargetScoreSetting::SpecifiedValue; MAX_PLAYERS],
                    [97.0, 96.0],
                ),
                (
                    [GameplayTargetScoreSetting::PersonalBest; MAX_PLAYERS],
                    [95.25, 93.5],
                ),
                (
                    [GameplayTargetScoreSetting::MachineBest; MAX_PLAYERS],
                    [99.5, 98.75],
                ),
                (
                    [GameplayTargetScoreSetting::GhostData; MAX_PLAYERS],
                    [6.0 / 7.0 * 100.0, 100.0],
                ),
            ] {
                let state = init_gameplay_runtime(
                    song.clone(),
                    [chart.clone(), chart.clone()],
                    [gameplay_chart.clone(), gameplay_chart.clone()],
                    GameplayViewport::default(),
                    GameplaySession {
                        play_style: GameplayInputPlayStyle::Versus,
                        ..GameplaySession::default()
                    },
                    GameplayConfig::default(),
                    SyncPref::Default,
                    GameplayMiniIndicatorData {
                        ghost_targets: [
                            GameplayGhostTarget {
                                score_type: GhostScoreType::Ex,
                                points: vec![3.0, 6.0],
                            },
                            GameplayGhostTarget {
                                score_type: GhostScoreType::HardEx,
                                points: vec![3.5, 7.0],
                            },
                        ],
                        specified_target_percent: [97.0, 96.0],
                        personal_best_percent: [Some(95.25), Some(93.5)],
                        machine_best_percent: [Some(99.5), Some(98.75)],
                        ..GameplayMiniIndicatorData::default()
                    },
                    GameplayNoteskinData::default(),
                    NoSongLuaRuntime,
                    empty_crossover_annotations,
                    5,
                    1.0,
                    [ScrollSpeedSetting::default(); MAX_PLAYERS],
                    std::array::from_fn(|player| TestProfile {
                        mini_indicator_options: GameplayMiniIndicatorOptions {
                            requested_mode: mode,
                            ..GameplayMiniIndicatorOptions::default()
                        },
                        target_score: targets[player],
                        ..TestProfile::default()
                    }),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    [CourseLifeConfig::Bar; MAX_PLAYERS],
                    false,
                    [0; MAX_PLAYERS],
                );
                assert_eq!(state.num_players(), MAX_PLAYERS);
                for player in 0..MAX_PLAYERS {
                    assert_eq!(
                        state.mini_indicator_target_score_percent(player),
                        expected[player],
                        "player {player}, mode {mode:?}, target {:?}",
                        targets[player],
                    );
                }
            }
        }
    }

    fn finalize_ghost_test_tap(state: &mut State, note_index: usize, offset_ms: f32) {
        let player = state.player_for_col(state.chart_runtime.notes[note_index].column);
        let row = state.chart_runtime.notes[note_index].row_index;
        let entry = row_entry_index_for_note(
            &state.chart_runtime.row_indices.note_row_entry_indices,
            note_index,
        )
        .unwrap();
        state.set_final_note_result(
            note_index,
            Judgment {
                time_error_ms: offset_ms,
                time_error_music_ns: song_time_ns_from_seconds(offset_ms / 1000.0),
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W1),
                miss_because_held: false,
            },
        );
        state.finalize_row_judgment(player, row, entry, false);
    }

    #[test]
    fn ghost_history_records_players_independently_and_only_saves_valid_passes() {
        let mut state = regression_state_with_session(GameplaySession {
            play_style: GameplayInputPlayStyle::Versus,
            ..GameplaySession::default()
        });
        for player in 0..2 {
            let (first, end) = state.note_range_for_player(player);
            finalize_ghost_test_tap(&mut state, first, if player == 0 { 0.0 } else { 20.0 });
            finalize_ghost_test_tap(&mut state, end - 1, 0.0);
        }
        assert_eq!(state.players()[0].ghost.recorded[0], [5.0, 10.0]);
        assert_eq!(state.players()[0].ghost.recorded[1], [3.5, 7.0]);
        assert_eq!(state.players()[1].ghost.recorded[1], [3.0, 6.5]);
        assert_eq!(state.players()[1].ghost.recorded[2], [3.0, 6.5]);
        assert!(state.ghost_history_for_save(0).is_none(), "unfinished run");
        state.progress.stage.song_completed_naturally = true;
        assert!(state.ghost_history_for_save(0).is_some());
        state.players_runtime.players[0].stage_failed = true;
        assert!(state.ghost_history_for_save(0).is_none());
        assert!(state.ghost_history_for_save(1).is_some());
        state.progress.stage.score_valid[1] = false;
        assert!(state.ghost_history_for_save(1).is_none());
        state.progress.stage.score_valid[1] = true;
        state.mark_autoplay_used();
        assert!(state.ghost_history_for_save(1).is_none());
    }

    #[test]
    fn ghost_history_includes_held_dropped_and_missed_hold_results() {
        for result in [HoldResult::Held, HoldResult::LetGo, HoldResult::Missed] {
            let mut state = hold_regression_state(GameplayInputPlayStyle::Single);
            finalize_ghost_test_tap(&mut state, 0, 0.0);
            match result {
                HoldResult::Held => state.handle_hold_success(0, 0),
                HoldResult::LetGo => state.handle_hold_let_go(0, 0, 500_000_000),
                HoldResult::Missed => state.handle_hold_missed(0, 0),
            }
            let histories = &state.players()[0].ghost.recorded;
            assert_eq!(
                histories[0],
                [
                    5.0,
                    if result == HoldResult::Held {
                        10.0
                    } else {
                        5.0
                    }
                ]
            );
            assert_eq!(
                histories[1],
                [3.5, if result == HoldResult::Held { 4.5 } else { 3.5 }]
            );
        }
    }

    #[test]
    fn ghost_history_counts_avoided_mines_without_lua_and_finalizes_last_mine() {
        for finalize_at_end in [false, true] {
            let mut state = regression_state_with_segments(
                TimingSegments {
                    bpms: vec![(0.0, 60.0)],
                    ..TimingSegments::default()
                },
                192,
            );
            set_regression_mine(&mut state, 1, 1, 96, 2_000_000_000);
            state.progress.chart_totals.mines_total[0] = 1;
            finalize_ghost_test_tap(&mut state, 0, 0.0);
            if finalize_at_end {
                state.finalize_completed_mines();
            } else {
                state.apply_time_based_mine_avoidance(3_000_000_000);
                state.dispatch_avoided_mine_judgments();
            }
            assert_eq!(state.players()[0].ghost.recorded[0], [5.0, 5.0]);
            assert_eq!(state.players()[0].ghost.recorded[1], [3.5, 3.5]);
            state.finalize_completed_mines();
            assert_eq!(
                state.players()[0].ghost.recorded[0].len(),
                2,
                "do not count the same mine twice"
            );
        }
    }

    #[test]
    fn ghost_history_includes_mine_penalties_and_skips_autoplay() {
        let mut state = regression_state();
        set_regression_mine(&mut state, 1, 1, 96, 2_000_000_000);
        state.progress.chart_totals.mines_total[0] = 1;
        finalize_ghost_test_tap(&mut state, 0, 0.0);
        state.chart_runtime.notes[1].mine_result = Some(MineResult::Hit);
        state
            .chart_runtime
            .mine_scan
            .pending_mine_hit_indices
            .push(ChartNoteIndex(1));
        state.apply_pending_mine_hits();
        assert_eq!(state.players()[0].ghost.recorded[0], [5.0, -1.0]);
        assert_eq!(state.players()[0].ghost.recorded[1], [3.5, 2.5]);
        assert_eq!(state.players()[0].ghost.recorded[2], [3.5, 2.5]);

        let mut autoplay = regression_state();
        autoplay.set_live_autoplay_enabled(true);
        finalize_ghost_test_tap(&mut autoplay, 0, 0.0);
        assert!(
            autoplay.players()[0]
                .ghost
                .recorded
                .iter()
                .all(Vec::is_empty)
        );
    }

    #[test]
    fn attack_flags_use_gameplay_wall_delta() {
        let mut state = regression_state();
        state.attacks_mut().mask_windows[0].push(
            build_song_lua_constant_attack_mask_window(
                0.0,
                1000.0,
                "*1.25 75% NoAttacks,*0.5 -50% RandomAttacks",
            )
            .expect("native attack flags"),
        );
        // Native PlayerOptions Current probes at 0, .25, .5 and .75 seconds.
        // Keep music time fixed to exercise the actual gameplay wall-delta path.
        for (delta, no_attack, rand_attack) in [
            (0.0, 0.0, 0.0),
            (0.25, 0.3125, -0.125),
            (0.25, 0.625, -0.25),
            (0.25, 0.75, -0.375),
        ] {
            state.run_pre_notes_phase(0, 0, 0, 0, delta, 1.0, 0, "unused");
            let flags = state.mods.attacks.attack_flags[0];
            assert!((flags.no_attack.expect("Current NoAttack") - no_attack).abs() < 0.0001);
            assert!((flags.rand_attack.expect("Current RandAttack") - rand_attack).abs() < 0.0001);
        }
    }

    #[test]
    fn attack_flags_approach_from_profile_base() {
        let mut state = regression_state();
        state.update_profile(0, |profile| profile.attack_mode = GameplayAttackMode::Off);
        state.attacks_mut().mask_windows[0].push(
            build_song_lua_constant_attack_mask_window(0.0, 1000.0, "*0.5 no NoAttacks")
                .expect("clear profile NoAttack gradually"),
        );
        state.run_pre_notes_phase(0, 0, 0, 0, 0.25, 1.0, 0, "unused");
        assert_eq!(state.mods.attacks.attack_flags[0].no_attack, Some(0.875));
    }

    #[test]
    fn expand_phase_uses_gameplay_wall_delta() {
        let mut state = regression_state();
        state.attacks_mut().mask_windows[0].push(
            build_song_lua_constant_attack_mask_window(0.0, 1000.0, "*9999 50% ExpandPeriod")
                .expect("native period modifier"),
        );
        // Expected phases come from unchanged native ArrowEffects::Update.
        // Song time remains fixed while wall delta crosses multiple wraps.
        for (delta, expected) in [
            (0_f32, 0_f32),
            (0.0166666675_f32, 0.0166666675_f32),
            (0.25_f32, 0.266666681_f32),
            (1_f32, 1.26666665_f32),
            (7_f32, 4.07787609_f32),
            (2_f32, 1.88908577_f32),
            (0.0500000007_f32, 1.93908572_f32),
            (0.0166666675_f32, 1.95575237_f32),
            (0.125_f32, 2.08075237_f32),
            (8_f32, 1.70317173_f32),
            (0.25_f32, 1.95317173_f32),
            (0_f32, 1.95317173_f32),
        ] {
            state.run_pre_notes_phase(0, 0, 0, 0, delta, 1.0, 0, "unused");
            assert!(
                (state.mods.expand_seconds[0] - expected).abs() < 0.00001,
                "delta={delta}, actual={}",
                state.mods.expand_seconds[0]
            );
        }
    }

    #[test]
    fn expand_phase_retains_idle_history_when_an_attack_enables_it() {
        let mut state = regression_state();
        assert!(state.mods.settled_notefield_options[0].is_some());
        state.run_pre_notes_phase(0, 0, 0, 0, 0.25, 1.0, 0, "unused");
        assert_eq!(state.mods.expand_seconds[0], 0.25);

        state.attacks_mut().mask_windows[0].push(
            build_song_lua_constant_attack_mask_window(
                0.0,
                10.0,
                "*9999 50% Expand,*9999 50% ExpandPeriod",
            )
            .expect("Expand attack"),
        );
        state.run_pre_notes_phase(0, 0, 0, 0, 0.125, 1.0, 0, "unused");
        assert!(state.mods.settled_notefield_options[0].is_none());
        assert_eq!(state.notefield_player_options(0).accel.expand, 0.5);
        assert_eq!(state.notefield_player_options(0).accel.expand_period, 0.5);
        assert_eq!(state.mods.expand_seconds[0], 0.375);
    }

    #[test]
    fn expand_phase_fast_path_matches_native_remainder() {
        for period in [-2.0, -1.0, -0.0, 0.0, 0.5, 1.0, f32::NAN] {
            let wrap = std::f32::consts::TAU / (period + 1.0);
            for seconds in [-0.0, 0.0, 0.125, wrap, f32::MAX, f32::INFINITY] {
                for delta in [-1.0, -0.0, 0.0, 0.016, 12.0] {
                    for (freeze, delay) in [(false, false), (true, false), (false, true), (true, true)] {
                        let expected = if !freeze || !delay {
                            (seconds + delta) % wrap
                        } else {
                            seconds
                        };
                        let actual = advance_expand_phase(seconds, delta, period, freeze, delay);
                        assert!(
                            expected.to_bits() == actual.to_bits()
                                || (expected.is_nan() && actual.is_nan()),
                            "seconds={seconds}, delta={delta}, period={period}: {expected:?} != {actual:?}",
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn regression_state_passes_hot_state_audit() {
        let state = regression_state();
        assert_valid_hot_state_for_tests(
            &state,
            0.0,
            state.clock.song_position.current_music_time_display,
        );
    }

    #[test]
    fn live_notefield_refresh_updates_direction_and_motion_together() {
        let mut state = regression_state();
        state.attacks_mut().scroll[0] = ScrollOverrides {
            reverse: Some(1.0),
            alternate: Some(1.0),
            ..ScrollOverrides::default()
        };
        state.attacks_mut().mini_percent[0] = Some(50.0);

        state.refresh_live_notefield_options(180.0);

        assert!(state.notefield_reverse_scroll(0));
        assert_eq!(
            (0..4)
                .map(|col| state.notefield_column_scroll_dir(col))
                .collect::<Vec<_>>(),
            vec![-1.0, 1.0, -1.0, 1.0]
        );
        assert!((state.field_zoom_for_player(0) - 0.75).abs() <= f32::EPSILON);
        assert!(state.display.notefield_motion.scroll_pixels_per_second(0) > 0.0);
    }

    #[test]
    fn live_notefield_mini_preserves_zero_and_small_signed_scale() {
        let mut state = regression_state();
        // Player::Update/PlayerNoteFieldPositioner use 1 - Mini / 2;
        // the +0.01 guard belongs only to ArrowEffects' reverse divisor.
        for (mini_percent, expected) in [(199.0, 0.005), (200.0, 0.0), (201.0, -0.005)] {
            state.attacks_mut().mini_percent[0] = Some(mini_percent);
            state.refresh_live_notefield_options(180.0);
            let actual = state.field_zoom_for_player(0);
            assert!(
                (actual - expected).abs() < 0.0000001,
                "Mini {mini_percent}: field scale {actual}, expected {expected}"
            );
            assert!(state.display.notefield_motion.scroll_pixels_per_second(0) > 0.0);
            assert!(state.display.notefield_motion.scroll_travel_time(0).is_finite());
        }
    }

    #[test]
    fn stable_notefield_refresh_rearms_for_profile_rate_and_bpm_changes() {
        let mut state = regression_state();
        let bpm = state.clock.song_position.current_bpm;
        assert!(!state.live_notefield_refresh_needed(bpm));

        state.update_profile(0, |profile| profile.mini_percent = 50.0);
        assert!(state.live_notefield_refresh_needed(bpm));
        state.refresh_live_notefield_options(bpm);
        assert!((state.field_zoom_for_player(0) - 0.75).abs() <= f32::EPSILON);
        assert!(!state.live_notefield_refresh_needed(bpm));

        assert!(state.set_music_rate(1.25));
        assert!(state.live_notefield_refresh_needed(bpm));
        state.refresh_live_notefield_options(bpm);
        assert!(state.live_notefield_refresh_needed(bpm + 1.0));
    }

    #[test]
    fn notefield_motion_rests_with_the_attack_options() {
        let mut state = regression_state();
        state.attacks_mut().mask_windows[0] = vec![
            build_song_lua_constant_attack_mask_window(0.0, 10.0, "*2 50% mini, *1000 reverse")
                .expect("mini attack"),
        ];
        let window = std::mem::take(&mut state.attacks_mut().mask_windows);
        *state.attacks_mut() = GameplayAttackRuntimeState::new(window, Default::default());
        let bpm = state.clock.song_position.current_bpm;
        let mut refresh = |state: &mut _, now: f32, delta: f32| {
            GameplayRuntimeState::refresh_player_attacks(state, 0, now, delta);
            let moved = state.live_notefield_refresh_needed(bpm);
            state.refresh_live_notefield_options(bpm);
            moved
        };
        assert!(refresh(&mut state, 1.0, 0.125));
        assert!((state.field_zoom_for_player(0) - 0.875).abs() <= f32::EPSILON);
        assert!(refresh(&mut state, 1.125, 0.125));
        assert!((state.field_zoom_for_player(0) - 0.75).abs() <= f32::EPSILON);
        assert!(
            !refresh(&mut state, 1.25, 0.125),
            "every option has arrived"
        );
        assert!(state.notefield_reverse_scroll(0));

        // An edit from outside moves the options again, from where it put them.
        state.attacks_mut().mini_percent[0] = Some(0.0);
        assert!(refresh(&mut state, 1.375, 0.125));
        assert_eq!(state.attacks().mini_percent[0], Some(25.0));
        assert!((state.field_zoom_for_player(0) - 0.875).abs() <= f32::EPSILON);

        let options = SongLuaPlayerOptions::default();
        assert!(state.publish_song_lua_player_options(0, &options));
        assert!(state.live_notefield_refresh_needed(bpm));
        state.refresh_live_notefield_options(bpm);
        assert!(!state.notefield_reverse_scroll(0));
        assert!(!state.publish_song_lua_player_options(0, &options));
        assert!(
            refresh(&mut state, 1.5, 0.125),
            "the attack below still moves"
        );
        assert!(!refresh(&mut state, 1.625, 0.125));
    }

    #[test]
    fn settled_notefield_options_follow_profile_practice_and_lua_updates() {
        let mut state = regression_state();
        assert!(state.mods.settled_notefield_options[0].is_some());
        assert_eq!(state.notefield_player_options(0).mini_percent, 0.0);

        state.update_profile(0, |profile| profile.mini_percent = 50.0);
        assert!(state.mods.settled_notefield_options[0].is_none());
        assert_eq!(state.notefield_player_options(0).mini_percent, 50.0);
        state.refresh_player_attacks(0, 0.0, 0.125);
        assert!(state.mods.settled_notefield_options[0].is_some());

        state.reset_practice_playback(0.0);
        assert!(state.mods.settled_notefield_options[0].is_none());
        state.refresh_seek_dependent_state();
        assert!(state.mods.settled_notefield_options[0].is_some());
        assert_eq!(state.notefield_player_options(0).mini_percent, 50.0);

        let options = SongLuaPlayerOptions {
            mini_percent: Some(25.0),
            ..SongLuaPlayerOptions::default()
        };
        assert!(state.publish_song_lua_player_options(0, &options));
        assert!(!state.publish_song_lua_player_options(0, &options));
        state.refresh_player_attacks(0, 0.0, 0.125);
        assert!(state.mods.settled_notefield_options[0].is_none());
        assert_eq!(state.notefield_player_options(0).mini_percent, 25.0);
    }

    #[test]
    fn shared_gameplay_clock_matches_authoritative_timing_queries() {
        let mut state = regression_state();
        assert!(Arc::ptr_eq(
            &state.timing_runtime.timing,
            &state.timing_runtime.timing_players[0],
        ));
        state.clock.visible_timing.global_visual_delay_seconds = 0.0;
        state.clock.visible_timing.player_visual_delay_seconds[0] = 0.0;

        let music_time_ns = song_time_ns_from_seconds(3.125);
        let expected = state
            .timing_runtime
            .timing
            .get_beat_info_from_time_ns(music_time_ns);
        state.update_song_position_from_time(music_time_ns, music_time_ns, music_time_ns);

        assert_eq!(
            state.clock.song_position.current_beat.to_bits(),
            expected.beat.to_bits()
        );
        assert_eq!(
            state.clock.song_position.current_bpm.to_bits(),
            expected.bpm.to_bits()
        );
        assert_eq!(
            state.clock.song_position.current_beat_display.to_bits(),
            expected.beat.to_bits(),
        );
        assert_eq!(state.visible_beat(0).to_bits(), expected.beat.to_bits());
        assert_eq!(
            state.notefield_search_beat(0).to_bits(),
            expected.beat.to_bits(),
        );

        let display_time_ns = song_time_ns_from_seconds(3.375);
        let expected_display = state
            .timing_runtime
            .timing
            .get_beat_info_from_time_ns(display_time_ns);
        state.update_song_position_from_time(music_time_ns, display_time_ns, display_time_ns);

        assert_eq!(
            state.clock.song_position.current_beat_display.to_bits(),
            expected_display.beat.to_bits(),
        );
        assert_eq!(
            state.clock.song_position.current_bpm_display.to_bits(),
            expected_display.bpm.to_bits(),
        );
        assert_eq!(
            state.visible_beat(0).to_bits(),
            expected_display.beat.to_bits(),
        );
        assert_eq!(
            state.notefield_search_beat(0).to_bits(),
            expected.beat.to_bits(),
        );
    }

    #[test]
    fn gameplay_init_prewarms_active_chart_buffers_only() {
        let mut profiles = std::array::from_fn(|_| TestProfile::default());
        profiles[0].error_bar_options = GameplayErrorBarOptions {
            mask_bits: GAMEPLAY_ERROR_BAR_AVERAGE,
            short_average_enabled: true,
            long_average_enabled: true,
            ..GameplayErrorBarOptions::default()
        };
        let mut state = regression_state_with_profiles(profiles);
        assert_eq!(state.display.density_graph.life_points[0].capacity(), 0);
        state.configure_density_graph(DensityGraphLayout {
            width: 400.0,
            height: 100.0,
            visible_seconds: 240.0,
            cursor_fraction: 0.25,
            ..DensityGraphLayout::default()
        });
        let note_range = state.chart_runtime.note_ranges.range(0);
        let row_range = state.chart_runtime.row_indices.row_entry_ranges[0];
        let note_count = note_range.1 - note_range.0;
        let row_count = row_range.1 - row_range.0;
        let expected_life = life_history_capacity(note_count, row_count, 0);
        let expected_error = error_avg_capacity(note_count, row_count);
        let expected_density = density_graph_life_capacity(
            state.display.density_graph.duration,
            state.display.density_graph.life_update_rate,
        );
        let active = &state.players_runtime.players[0];
        let inactive = &state.players_runtime.players[1];

        assert!(active.combo_milestones.capacity() >= COMBO_MILESTONE_CAPACITY);
        assert_eq!(active.life_history.len(), 1);
        assert_eq!(active.life_history[0].1, 0.5);
        assert!(active.life_history.capacity() >= expected_life);
        assert!(active.error_bar_avg_samples.capacity() >= expected_error);
        assert!(active.error_bar_long_avg_samples.capacity() >= expected_error);
        assert_eq!(
            state.display.density_graph.life_points[0].capacity(),
            expected_density
        );
        assert_eq!(state.display.density_graph.life_points[1].capacity(), 0);
        assert_eq!(inactive.combo_milestones.capacity(), 0);
        assert_eq!(inactive.life_history.capacity(), 0);
        assert_eq!(inactive.error_bar_avg_samples.capacity(), 0);
        assert_eq!(inactive.error_bar_long_avg_samples.capacity(), 0);
    }

    #[test]
    fn gameplay_init_does_not_prewarm_hidden_combo_milestones() {
        let mut profiles = std::array::from_fn(|_| TestProfile::default());
        profiles[0].combo_milestones_enabled = false;

        let state = regression_state_with_profiles(profiles);

        assert_eq!(
            state.players_runtime.players[0].combo_milestones.capacity(),
            0
        );
        assert!(state.players_runtime.players[0].combo_milestones.is_empty());
    }

    #[test]
    fn detached_player_timing_keeps_independent_clock_queries() {
        let mut state = regression_state();
        Arc::make_mut(&mut state.timing_runtime.timing_players[0]).shift_song_offset_seconds(0.125);
        state.clock.visible_timing.global_visual_delay_seconds = 0.0;
        state.clock.visible_timing.player_visual_delay_seconds[0] = 0.0;
        state.reset_time_to_beat_caches();
        assert!(!Arc::ptr_eq(
            &state.timing_runtime.timing,
            &state.timing_runtime.timing_players[0],
        ));

        let music_time_ns = song_time_ns_from_seconds(3.125);
        let expected_song = state
            .timing_runtime
            .timing
            .get_beat_info_from_time_ns(music_time_ns);
        let expected_player =
            state.timing_runtime.timing_players[0].get_beat_info_from_time_ns(music_time_ns);
        state.update_song_position_from_time(music_time_ns, music_time_ns, music_time_ns);

        assert_ne!(expected_song.beat.to_bits(), expected_player.beat.to_bits());
        assert_eq!(
            state.clock.song_position.current_beat.to_bits(),
            expected_song.beat.to_bits(),
        );
        assert_eq!(
            state.notefield_search_beat(0).to_bits(),
            expected_player.beat.to_bits(),
        );
        assert_eq!(
            state.visible_beat(0).to_bits(),
            expected_player.beat.to_bits(),
        );
    }

    #[test]
    fn player_clock_reuse_preserves_timing_boundaries_and_clock_changes() {
        use deadsync_rules::timing::{StopSegment, WarpSegment};
        let mut state = regression_state_with_session(GameplaySession {
            play_style: GameplayInputPlayStyle::Versus,
            ..GameplaySession::default()
        });
        state.timing_runtime.timing_players = std::array::from_fn(|player| {
            let mut timing = TimingData::from_segments(
                0.0,
                0.0,
                &TimingSegments {
                    bpms: vec![(0.0, 120.0), (4.0, 180.0), (8.0, 90.0)],
                    delays: vec![DelaySegment {
                        beat: 2.0,
                        duration: 0.125,
                    }],
                    stops: vec![StopSegment {
                        beat: 4.0,
                        duration: 0.25,
                    }],
                    warps: vec![WarpSegment {
                        beat: 6.0,
                        length: 1.0,
                    }],
                    ..TimingSegments::default()
                },
                &[],
            );
            timing.shift_song_offset_seconds(0.125 * (player + 1) as f32);
            Arc::new(timing)
        });
        state.reset_time_to_beat_caches();
        let mut times = Vec::new();
        for timing in &state.timing_runtime.timing_players {
            for beat in [-1.0, 0.0, 2.0, 4.0, 6.0, 7.0, 8.0, 12.0] {
                let time = timing.get_time_for_beat_ns(beat);
                for delta in [-1, 0, 1, 62_500_000, 125_000_000, 250_000_000] {
                    times.push(time + delta);
                }
            }
        }
        times.sort_unstable();
        times.dedup();
        for (scroll_shift, delays) in [
            (0, [0.0, 0.0]),
            (0, [0.1, -0.05]),
            (20_000_000, [0.0, 0.0]),
            (0, [0.0, 0.0]),
        ] {
            state.clock.visible_timing.global_visual_delay_seconds = 0.0;
            state.clock.visible_timing.player_visual_delay_seconds = delays;
            for &music_time in times.iter().chain(times.iter().rev()) {
                let visual_time = music_time + scroll_shift;
                state.update_song_position_from_time(
                    music_time,
                    music_time + 50_000_000,
                    visual_time,
                );
                for player in 0..MAX_PLAYERS {
                    let timing = &state.timing_runtime.timing_players[player];
                    let expected_search = timing.get_beat_for_time_ns(music_time);
                    let expected_visible = timing.get_beat_for_time_ns(visible_notefield_time_ns(
                        visual_time,
                        delays[player],
                    ));
                    assert_eq!(
                        state.notefield_search_beat(player).to_bits(),
                        expected_search.to_bits()
                    );
                    assert_eq!(
                        state.visible_beat(player).to_bits(),
                        expected_visible.to_bits(),
                        "player={player}, time={music_time}, shift={scroll_shift}, delays={delays:?}"
                    );
                }
            }
        }
    }

    fn scan_held_lanes(state: &mut State, time: SongTimeNs) -> [bool; MAX_COLS] {
        let (mask, inputs) = state.held_lane_snapshot();
        state.scan_held_lane_activity(time, mask, inputs);
        inputs
    }

    #[test]
    fn live_input_snapshots_leave_inactive_column_capacity_empty() {
        let mut state = regression_state();
        assert_eq!(state.setup.num_cols, 4);
        for (col, slot) in [(0, 10), (3, 11), (3, 12), (4, 13)] {
            state
                .control
                .input_state
                .update_slot(col, InputSource::Keyboard, slot, true);
        }

        let inputs = state.current_lane_inputs();

        assert_eq!(&inputs[..5], &[true, false, false, true, false]);
        assert!(inputs[5..].iter().all(|pressed| !pressed));

        let current_time = song_time_ns_from_seconds(1.5);
        let scanned = scan_held_lanes(&mut state, current_time);
        assert_eq!(scanned, inputs);
        assert_eq!(state.control.input_state.prev_inputs, inputs);
    }

    #[test]
    fn idle_held_lane_scan_only_latches_the_current_snapshot() {
        let mut state = regression_state();
        state.control.input_state.prev_inputs[0] = true;
        state.control.input_state.lane_pressed_since_ns[0] = Some(song_time_ns_from_seconds(0.9));
        let held_window_before = state.hold_runtime.tap_miss_held_at_note.clone();
        let pending_mines_before = state
            .chart_runtime
            .mine_scan
            .pending_mine_hit_indices
            .clone();

        let inputs = scan_held_lanes(&mut state, song_time_ns_from_seconds(1.1));

        assert!(inputs.iter().all(|pressed| !pressed));
        assert_eq!(state.control.input_state.prev_inputs, inputs);
        assert_eq!(state.hold_runtime.tap_miss_held_at_note, held_window_before);
        assert_eq!(
            state.chart_runtime.mine_scan.pending_mine_hit_indices,
            pending_mines_before
        );
    }

    #[test]
    fn held_miss_cursor_matches_rescans_across_input_changes_and_practice_reset() {
        let notes = [(48, 0), (49, 0), (50, 1), (51, 1), (52, 0)]
            .into_iter()
            .map(|(row_index, column)| ParsedNote {
                player: 0,
                row_index,
                column,
                note_type: NoteType::Tap,
                tail_row_index: None,
            })
            .collect();
        let mut state = hold_regression_state_with_notes(
            GameplayInputPlayStyle::Versus,
            TimingSegments {
                bpms: vec![(0.0, 60.0)],
                ..TimingSegments::default()
            },
            96,
            notes,
        );
        let times: [SongTimeNs; 5] = state.chart_runtime.note_time_cache_ns[..5].try_into().unwrap();
        let mut expected = vec![false; state.chart_runtime.notes.len()];
        let check_frame = |state: &mut State, expected: &mut [bool], lanes, time| {
            let inputs = lane_inputs_from_mask(lanes, state.setup.num_cols);
            state.control.input_state.physical_pressed_lane_mask = Some(lanes);
            track_held_misses_at_note_time_for_players(
                &state.chart_runtime.notes,
                &state.chart_runtime.note_time_cache_ns,
                expected,
                state.chart_runtime.note_ranges.ranges(),
                &state.chart_runtime.mine_scan.next_tap_miss_cursor,
                state.setup.num_players,
                state.setup.cols_per_player,
                &inputs,
                &state.control.input_state.lane_pressed_since_ns,
                time,
            );
            scan_held_lanes(state, time);
            assert_eq!(state.hold_runtime.tap_miss_held_at_note, expected);
        };
        let left = input_lane_bit(0);
        let down = input_lane_bit(1);
        let p2_left = input_lane_bit(4);

        state.press_input_lane(0, times[1] + 1);
        state.press_input_lane(1, times[2]);
        state.press_input_lane(4, times[0]);
        check_frame(&mut state, &mut expected, left, times[3]);
        assert!(expected.iter().all(|&held| !held));

        state.press_input_lane(0, times[1]);
        check_frame(&mut state, &mut expected, left, times[3]);
        assert_eq!(&expected[..5], &[false, true, false, false, false]);

        check_frame(&mut state, &mut expected, left | down | p2_left, times[3]);
        assert_eq!(&expected[..5], &[false, true, true, true, false]);
        assert!(expected[state.note_range_for_player(1).0]);

        state.release_input_lane(0);
        check_frame(&mut state, &mut expected, down | p2_left, times[3]);
        state.press_input_lane(0, times[0]);
        check_frame(&mut state, &mut expected, left | down, times[0]);
        check_frame(&mut state, &mut expected, left | down, times[4]);
        assert!(expected[..5].iter().all(|&held| held));

        state.reset_practice_playback(song_time_ns_to_seconds(times[2]));
        expected.fill(false);
        state.press_input_lane(0, times[0]);
        check_frame(&mut state, &mut expected, left, times[4]);
        assert_eq!(&expected[..5], &[false, false, false, false, true]);
    }

    #[test]
    fn held_miss_cursor_rechecks_pending_notes_after_offset_changes() {
        let mut state = regression_state();
        let first_time = state.chart_runtime.note_time_cache_ns[0];
        let press = first_time + 10_000_000;
        state.press_input_lane(0, press);
        state.control.input_state.physical_pressed_lane_mask = Some(input_lane_bit(0));
        scan_held_lanes(&mut state, press);
        assert!(!state.hold_runtime.tap_miss_held_at_note[0]);

        assert!(state.apply_song_offset_delta(-0.02));
        let shifted_time = state.chart_runtime.note_time_cache_ns[0];
        assert!(shifted_time > press);
        scan_held_lanes(&mut state, shifted_time);
        assert!(state.hold_runtime.tap_miss_held_at_note[0]);
    }

    #[test]
    fn idle_hold_housekeeping_preserves_chart_and_runtime_state() {
        let mut state = regression_state();
        assert!(state.hold_runtime.active_holds.iter().all(Option::is_none));
        assert!(state.hold_runtime.decaying_hold_indices.is_empty());
        assert!(state.hold_runtime.pending_missed_hold_indices.is_empty());
        let before = state
            .notes()
            .iter()
            .map(|note| {
                (
                    note.result
                        .as_ref()
                        .map(|result| (result.grade, result.time_error_ms.to_bits())),
                    note.hold.as_ref().map(|hold| {
                        (
                            hold.result,
                            hold.life.to_bits(),
                            hold.let_go_started_at,
                            hold.last_held_row_index,
                            hold.last_held_beat.to_bits(),
                        )
                    }),
                )
            })
            .collect::<Vec<_>>();

        state.update_active_holds(&[false; MAX_COLS], 1_000_000_000);
        state.decay_let_go_hold_life();
        state.resolve_pending_missed_holds(1_000_000_000);

        let after = state
            .notes()
            .iter()
            .map(|note| {
                (
                    note.result
                        .as_ref()
                        .map(|result| (result.grade, result.time_error_ms.to_bits())),
                    note.hold.as_ref().map(|hold| {
                        (
                            hold.result,
                            hold.life.to_bits(),
                            hold.let_go_started_at,
                            hold.last_held_row_index,
                            hold.last_held_beat.to_bits(),
                        )
                    }),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(after, before);
    }

    #[test]
    fn deferred_replay_scratch_still_applies_ready_edges() {
        let mut state = regression_state();
        state.progress.stage.autoplay_enabled = true;
        state.progress.replay = GameplayReplayRuntimeState::new(
            GameplayReplayInputState::new(vec![RecordedLaneEdge {
                lane_index: 0,
                pressed: true,
                source: InputSource::Keyboard,
                event_music_time_ns: 1_000_000_000,
            }]),
            false,
            0,
        );
        state.set_song_position_for_test(0.0, 1_000_000_000, 0.0, 1.0);

        state.run_autoplay_or_replay_frame(1_000_000_000);

        assert_eq!(state.pending_input_len(), 1);
        assert!(state.progress.stage.autoplay_used);
    }

    #[test]
    fn autoplay_judgment_tracks_player_and_survives_controller_changes() {
        let mut state = regression_state_with_segments(TimingSegments {
            bpms: vec![(0.0, 60.0)], ..TimingSegments::default()
        }, 96);
        assert!(!state.players_runtime.players[0].autoplay_judged);
        state.set_live_autoplay_enabled(true);
        assert!(!state.players_runtime.players[0].autoplay_judged, "controller selection is not a judgment");
        let note_time = state.chart_runtime.note_time_cache_ns[0];
        state.set_song_position_for_test(1.0, note_time, 1.0, 1.0);
        // Native float row crossing cannot distinguish a one-nanosecond lead.
        state.run_autoplay(note_time - 1_000_000);
        assert!(!state.players_runtime.players[0].autoplay_judged, "the note is still in the future");
        state.run_autoplay(note_time);
        state.update_judged_rows();
        assert!(state.players_runtime.players[0].autoplay_judged);
        assert!(!state.players_runtime.players[1].autoplay_judged);
        state.set_live_autoplay_enabled(false);
        state.set_last_mine_judgment(1, 4, MineResult::Avoided);
        assert!(state.players_runtime.players[0].autoplay_judged);
        assert!(!state.players_runtime.players[1].autoplay_judged);
    }

    #[test]
    fn replay_judgments_do_not_use_autoplay_controller() {
        let mut state = regression_state();
        state.progress.stage.autoplay_enabled = true;
        state.progress.replay.mode = true;
        state.set_last_mine_judgment(0, 0, MineResult::Hit);
        assert!(!state.players_runtime.players[0].autoplay_judged);
    }

    #[test]
    fn stage_failure_keeps_healthy_life_and_blocks_score() {
        let mut state = regression_state();
        state.players_runtime.players[0].stage_failed = true;
        for include in [false, true] {
            state.setup.include_post_fail_passes = include;
            assert!(state.player_score_is_blocked(0));
            assert!(!state.player_is_dead(0));
            assert_eq!(player_health_state(&state.players_runtime.players[0]), HealthState::Alive);
            assert!(state.individual_song_outcome(0).is_failing);
            assert_eq!(state.individual_song_outcome(0).life, 0.5);
            assert_eq!(state.individual_song_outcome(0).fail_time, None);
            assert!(state.all_joined_players_failed());
        }
    }

    fn set_state_timing(state: &mut State, timing: Arc<TimingData>) {
        state.timing_runtime.timing = Arc::clone(&timing);
        state.timing_runtime.timing_players[0] = Arc::clone(&timing);
        state.timing_runtime.timing_players[1] = timing;
        state.reset_time_to_beat_caches();
    }

    fn song_lua_test_timing() -> TimingData {
        TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 60.0)],
                ..TimingSegments::default()
            },
            &test_row_to_beat(16 * 48),
        )
    }

    fn song_lua_beat_mod(
        start: f32,
        limit: f32,
        span_mode: SongLuaRuntimeSpanMode,
        mods: &str,
    ) -> SongLuaRuntimeModWindow {
        SongLuaRuntimeModWindow {
            player: Some(1),
            unit: SongLuaRuntimeTimeUnit::Beat,
            start,
            limit,
            span_mode,
            mods: mods.to_string(),
        }
    }

    fn song_lua_beat_ease(
        start: f32,
        limit: f32,
        target: SongLuaRuntimeEaseTargetOwned,
        from: f32,
        to: f32,
        sustain: Option<f32>,
    ) -> SongLuaRuntimeEaseWindow {
        SongLuaRuntimeEaseWindow {
            approach_speed: None,
            player: Some(1),
            unit: SongLuaRuntimeTimeUnit::Beat,
            start,
            limit,
            span_mode: SongLuaRuntimeSpanMode::Len,
            target,
            from,
            to,
            easing: Some("linear".to_string()),
            sustain,
            opt1: None,
            opt2: None,
        }
    }

    fn input_settlement_state(debounce_seconds: f32) -> State {
        let mut state = hold_regression_state_with_notes(
            GameplayInputPlayStyle::Single,
            TimingSegments { bpms: vec![(0.0, 120.0)], ..TimingSegments::default() },
            96,
            vec![
                ParsedNote { player: 0, row_index: 48, column: 0, note_type: NoteType::Tap, tail_row_index: None },
                ParsedNote { player: 0, row_index: 48, column: 1, note_type: NoteType::Mine, tail_row_index: None },
            ],
        );
        state.apply_global_offset_delta(-state.global_offset_seconds());
        state.setup.config.input_debounce_seconds = debounce_seconds;
        state.set_current_music_time_ns(state.chart_runtime.note_time_cache_ns[0]);
        state
    }

    fn input_settlement_snapshot(state: &State, music_nanos: SongTimeNs, host: u64) -> GameplayAudioSnapshot {
        GameplayAudioSnapshot {
            stream_clock: GameplayStreamClockSnapshot {
                music_nanos,
                music_seconds_per_second: state.music_rate(),
                has_music_mapping: true,
                valid_at_host_nanos: host,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn update_input_settlement_frame(state: &mut State, music_nanos: SongTimeNs, host: u64, drained: Option<u64>) {
        state.set_input_drained_host_nanos(drained);
        let snapshot = input_settlement_snapshot(state, music_nanos, host);
        state.update_gameplay_frame(1.0 / 120.0, snapshot, "unused", || host.max(1));
    }

    const INPUT_SETTLEMENT_HOST: u64 = 9_000_000_000_000_000;

    #[test]
    fn refresh_scroll_changes_only_note_travel_and_resets_on_seek() {
        let mut game = input_settlement_state(0.0);
        let mut control = input_settlement_state(0.0);
        game.setup.config.note_scroll_clock = GameplayNoteScrollClock::RefreshAware;
        game.boundary.total_elapsed_in_screen = 1.0;
        control.boundary.total_elapsed_in_screen = 1.0;
        let start = game.clock.song_position.current_music_time_ns;
        for i in 0..=32 {
            let time = start + i * 2_500_000;
            let host = INPUT_SETTLEMENT_HOST + (time - start) as u64;
            let snapshot = input_settlement_snapshot(&game, time, host);
            game.set_note_scroll_refresh(Some(NoteScrollRefresh {
                sampled_ns: host,
                vblank_ns: host - host % 4_000_000,
                period_ns: 4_000_000,
                measured_latency_ns: None,
            }));
            let raw = control.advance_frame_clock(snapshot, 0.0025, || host);
            let frame = game.advance_frame_clock(snapshot, 0.0025, || host);
            assert_eq!(frame.song_clock.song_time_ns, time);
            assert_eq!(frame.music_time_ns, raw.music_time_ns);
            assert_eq!(frame.display_music_time_ns, raw.display_music_time_ns);
            assert_eq!(game.clock.song_position, control.clock.song_position);
            assert_eq!(
                game.settled_music_time_ns(time),
                control.settled_music_time_ns(time)
            );
            let correction = if i == 32 { 665_000 } else { 0 };
            assert_eq!(frame.visual_scroll_music_time_ns, time + correction);
        }
        game.set_current_music_time_ns(start);
        assert!(game.refresh_scroll.is_none());
        let snapshot = input_settlement_snapshot(&game, start, INPUT_SETTLEMENT_HOST);
        let frame = game.advance_frame_clock(snapshot, 0.0025, || INPUT_SETTLEMENT_HOST);
        assert_eq!(frame.visual_scroll_music_time_ns, start);
    }

    #[test]
    fn input_settlement_respects_default_margin_and_long_debounce() {
        for debounce in [0.02, 0.2] {
            let mut state = input_settlement_state(debounce);
            let deadline = state.chart_runtime.note_time_cache_ns[0]
                + state.timing_runtime.step_resolution_distance_ns;
            let now = deadline + 20_000_000;
            update_input_settlement_frame(&mut state, now, INPUT_SETTLEMENT_HOST, Some(INPUT_SETTLEMENT_HOST));
            assert_eq!(state.current_music_time_ns(), now, "the gameplay clock remains live");
            assert_eq!(state.chart_runtime.notes[0].result.is_some(), debounce == 0.02);
            assert_eq!(state.chart_runtime.notes[1].mine_result.is_some(), debounce == 0.02);

            update_input_settlement_frame(&mut state, deadline + 80_000_000,
                INPUT_SETTLEMENT_HOST + 60_000_000, Some(INPUT_SETTLEMENT_HOST + 60_000_000));
            assert_eq!(state.chart_runtime.notes[0].result.map(|judgment| judgment.grade), Some(JudgeGrade::Miss));
            assert_eq!(state.chart_runtime.notes[1].mine_result, Some(MineResult::Avoided));
        }
    }

    #[test]
    fn input_settlement_backlog_keeps_late_tap_and_mine_edges_judgeable() {
        let mut state = input_settlement_state(0.2);
        let note_time = state.chart_runtime.note_time_cache_ns[0];
        let now = note_time + state.timing_runtime.step_resolution_distance_ns + 20_000_000;
        let host = INPUT_SETTLEMENT_HOST + 200_000_000;
        update_input_settlement_frame(&mut state, now, host, Some(INPUT_SETTLEMENT_HOST));
        assert!(state.chart_runtime.notes[0].result.is_none());
        assert!(state.chart_runtime.notes[1].mine_result.is_none());

        let timing = &state.timing_runtime.player_judgment_timing[0];
        let edges = [
            (Lane::Left, note_time + timing.largest_tap_window_music_ns - 1_000_000),
            (Lane::Down, note_time + timing.profile_music_ns.mine_window_ns - 1_000_000),
        ];
        for (lane, time) in edges {
            let mut edge = test_input_edge_at(lane, true, time);
            edge.input_slot = lane.index() as u32;
            assert!(state.queue_pending_input_edge(lane.index(), edge));
        }
        update_input_settlement_frame(&mut state, now + 5_000_000,
            host + 5_000_000, Some(INPUT_SETTLEMENT_HOST));
        assert_ne!(state.chart_runtime.notes[0].result.expect("late tap judged").grade, JudgeGrade::Miss);
        assert_eq!(state.chart_runtime.notes[1].mine_result, Some(MineResult::Hit));
    }

    #[test]
    fn input_settlement_uses_audio_snapshot_rate_while_requested_rate_changes() {
        for deliver_press in [false, true] {
            let mut state = input_settlement_state(0.2);
            assert!(state.set_music_rate(2.0));
            assert!(state.set_music_rate(1.0));
            let note_time = state.chart_runtime.note_time_cache_ns[0];
            let now = note_time + state.timing_runtime.step_resolution_distance_ns + 80_000_000;
            let update = |state: &mut State, music, host| {
                state.set_input_drained_host_nanos(Some(host));
                let mut snapshot = input_settlement_snapshot(state, music, host);
                // Audio still plays buffered PCM at the old rate; input capture
                // must use this same mapping while its debounce time elapses.
                snapshot.stream_clock.music_seconds_per_second = 2.0;
                state.update_gameplay_frame(1.0 / 120.0, snapshot, "unused", || host);
            };
            update(&mut state, now, INPUT_SETTLEMENT_HOST);
            assert!(state.chart_runtime.notes[0].result.is_none(), "200 ms spans 400 ms of the buffered song clock");
            assert!(state.chart_runtime.notes[1].mine_result.is_none());

            let event_time = note_time
                + state.timing_runtime.player_judgment_timing[0].largest_tap_window_music_ns - 1_000_000;
            let captured_host = INPUT_SETTLEMENT_HOST - ((now - event_time) / 2) as u64;
            let emitted_host = captured_host + 200_000_000;
            let emitted_music = event_time + 400_000_000;
            if deliver_press {
                let mut edge = test_input_edge_at(Lane::Left, true, INVALID_SONG_TIME_NS);
                edge.captured_host_nanos = captured_host;
                assert!(state.queue_pending_input_edge(0, edge));
            }
            update(&mut state, emitted_music, emitted_host);
            if deliver_press {
                assert_ne!(state.chart_runtime.notes[0].result.expect("delayed mapped tap judged").grade, JudgeGrade::Miss);
                assert_eq!(state.control.input_state.lane_pressed_since_ns[0], Some(event_time));
            } else {
                assert!(state.chart_runtime.notes[0].result.is_none());
            }
            update(&mut state, emitted_music + 40_000_000, emitted_host + 20_000_000);
            let judgment = state.chart_runtime.notes[0].result.expect("tap resolved after settlement");
            assert_eq!(judgment.grade == JudgeGrade::Miss, !deliver_press);
            assert_eq!(state.chart_runtime.notes[1].mine_result, Some(MineResult::Avoided));
        }
    }

    #[test]
    fn input_settlement_reuses_only_matching_timing_and_debounce() {
        let mut state = input_settlement_state(0.02);
        let now = 1_000_000_000;
        let host = INPUT_SETTLEMENT_HOST;
        let check_settled = |state: &State, lag_music_ns: SongTimeNs, audio_rate| {
            let press_reach_ns = state.timing_runtime.player_judgment_timing[..state.num_players()]
                .iter()
                .map(|timing| {
                    timing
                        .largest_tap_window_music_ns
                        .max(timing.profile_music_ns.mine_window_ns)
                })
                .max()
                .unwrap_or(0);
            let margin_ns = state
                .timing_runtime
                .step_resolution_distance_ns
                .saturating_sub(press_reach_ns);
            let debounce = Duration::try_from_secs_f32(clamp_input_debounce_seconds(
                state.setup.config.input_debounce_seconds,
            ))
            .unwrap_or_default();
            let debounce_music_ns = clamp_song_time_ns(scaled_song_delta_ns(
                debounce.as_nanos() as i128,
                audio_rate,
            ));
            let delay = lag_music_ns
                .saturating_add(debounce_music_ns)
                .saturating_sub(margin_ns)
                .max(0);
            let expected = Some(clamp_song_time_ns(i128::from(now) - i128::from(delay)));
            assert_eq!(state.settled_music_time_ns(now), expected);
            assert_eq!(state.settled_music_time_ns(now), expected);
        };
        let advance = |state: &mut State, lag, rate| {
            state.set_input_drained_host_nanos(Some(host - lag));
            let mut snapshot = input_settlement_snapshot(state, now, host);
            snapshot.stream_clock.music_seconds_per_second = rate;
            state.advance_frame_clock(snapshot, 0.0, || host);
        };

        advance(&mut state, 90_000_000, 1.0);
        check_settled(&state, 90_000_000, 1.0);
        state.setup.config.input_debounce_seconds = 0.065;
        check_settled(&state, 90_000_000, 1.0);
        state.set_num_players(2);
        state.timing_runtime.player_judgment_timing[1]
            .profile_music_ns
            .mine_window_ns = 175_000_000;
        check_settled(&state, 90_000_000, 1.0);
        assert!(state.set_music_rate(1.25));
        check_settled(&state, 90_000_000, 1.0);
        advance(&mut state, 90_000_000, 1.5);
        check_settled(&state, 135_000_000, 1.5);
        advance(&mut state, 20_000_000, 1.5);
        check_settled(&state, 30_000_000, 1.5);
    }

    #[test]
    fn input_settlement_backlog_waits_until_transport_catches_up() {
        let mut state = input_settlement_state(0.02);
        let deadline = state.chart_runtime.note_time_cache_ns[0]
            + state.timing_runtime.step_resolution_distance_ns;
        for elapsed in [0, 250_000_000] {
            update_input_settlement_frame(&mut state, deadline + 20_000_000 + elapsed,
                INPUT_SETTLEMENT_HOST + 250_000_000 + elapsed as u64, Some(INPUT_SETTLEMENT_HOST));
            assert!(state.chart_runtime.notes[0].result.is_none());
            assert!(state.chart_runtime.notes[1].mine_result.is_none());
        }
        let host = INPUT_SETTLEMENT_HOST + 500_000_000;
        update_input_settlement_frame(&mut state, deadline + 270_000_000, host, Some(host));
        assert_eq!(state.chart_runtime.notes[0].result.map(|judgment| judgment.grade), Some(JudgeGrade::Miss));
        assert_eq!(state.chart_runtime.notes[1].mine_result, Some(MineResult::Avoided));
    }

    #[test]
    fn input_settlement_missing_clocks_wait_and_recover_without_epoch_math() {
        for (drained, clock_host) in [
            (None, INPUT_SETTLEMENT_HOST),
            (Some(0), INPUT_SETTLEMENT_HOST),
            (Some(INPUT_SETTLEMENT_HOST), 0),
        ] {
            let mut state = input_settlement_state(0.2);
            let now = state.chart_runtime.note_time_cache_ns[0]
                + state.timing_runtime.step_resolution_distance_ns + 80_000_000;
            update_input_settlement_frame(&mut state, now, clock_host, drained);
            assert_eq!(state.settled_music_time_ns(now), None);
            assert!(state.chart_runtime.notes[0].result.is_none());
            assert!(state.chart_runtime.notes[1].mine_result.is_none());
            update_input_settlement_frame(&mut state, now, INPUT_SETTLEMENT_HOST, Some(INPUT_SETTLEMENT_HOST));
            assert_eq!(state.chart_runtime.notes[0].result.map(|judgment| judgment.grade), Some(JudgeGrade::Miss));
            assert_eq!(state.chart_runtime.notes[1].mine_result, Some(MineResult::Avoided));
        }

        let mut state = input_settlement_state(0.2);
        state.set_input_drained_host_nanos(Some(INPUT_SETTLEMENT_HOST));
        let snapshot = input_settlement_snapshot(&state, INVALID_SONG_TIME_NS, INPUT_SETTLEMENT_HOST);
        state.advance_frame_clock(snapshot, 0.0, || INPUT_SETTLEMENT_HOST);
        assert_eq!(state.settled_music_time_ns(1_000_000_000), None);
        assert_eq!(state.settled_music_time_ns(INVALID_SONG_TIME_NS), None);
    }

    #[test]
    fn input_settlement_resets_tracked_input_but_keeps_direct_clients_direct() {
        let now = 800_000_000;
        let mut direct = input_settlement_state(0.2);
        direct.reset_practice_playback(0.0);
        assert_eq!(direct.settled_music_time_ns(now), Some(now));

        let mut tracked = input_settlement_state(0.2);
        tracked.set_input_drained_host_nanos(Some(INPUT_SETTLEMENT_HOST));
        let snapshot = input_settlement_snapshot(&tracked, now, INPUT_SETTLEMENT_HOST);
        tracked.advance_frame_clock(snapshot, 0.0, || INPUT_SETTLEMENT_HOST);
        assert!(tracked.settled_music_time_ns(now).is_some());
        tracked.reset_practice_playback(0.0);
        assert_eq!(tracked.settled_music_time_ns(now), None);
        let snapshot = input_settlement_snapshot(&tracked, now, INPUT_SETTLEMENT_HOST);
        tracked.advance_frame_clock(snapshot, 0.0, || INPUT_SETTLEMENT_HOST);
        assert_eq!(tracked.settled_music_time_ns(now), None, "reset requires a new boundary");
        tracked.set_input_drained_host_nanos(Some(INPUT_SETTLEMENT_HOST));
        tracked.advance_frame_clock(snapshot, 0.0, || INPUT_SETTLEMENT_HOST);
        assert!(tracked.settled_music_time_ns(now).is_some());
    }

    #[test]
    fn input_settlement_does_not_delay_replay_or_autoplay() {
        for replay in [false, true] {
            let mut state = input_settlement_state(0.2);
            if replay {
                state.progress.replay.mode = true;
            } else {
                state.set_live_autoplay_enabled(true);
            }
            let now = state.chart_runtime.note_time_cache_ns[0]
                + state.timing_runtime.step_resolution_distance_ns + 80_000_000;
            update_input_settlement_frame(&mut state, now, 0, None);
            assert_eq!(state.settled_music_time_ns(now), Some(now));
            assert!(state.chart_runtime.notes[0].result.is_some());
            assert_eq!(state.chart_runtime.notes[1].mine_result, Some(MineResult::Avoided));
            state.clock.song_position.current_music_time_ns = state.music_end_time_ns();
            assert!(matches!(state.finish_gameplay_if_ready(false),
                Some(GameplayAction::Navigate(GameplayExit::Complete))));
        }
    }

    #[test]
    fn input_settlement_delays_natural_completion_and_start_classification() {
        let end = 1_000_000_000;
        let mut state = input_settlement_state(0.2);
        state.clock.end_timing.set_note_and_music_end_times(end, end);
        for (now, drained) in [(end + 20_000_000, Some(INPUT_SETTLEMENT_HOST)), (end + 80_000_000, None)] {
            state.set_input_drained_host_nanos(drained);
            let snapshot = input_settlement_snapshot(&state, now, INPUT_SETTLEMENT_HOST);
            state.advance_frame_clock(snapshot, 0.0, || INPUT_SETTLEMENT_HOST);
            assert!(state.finish_gameplay_if_ready(false).is_none());
            assert!(!state.progress.stage.song_completed_naturally);
        }
        state.set_input_drained_host_nanos(Some(INPUT_SETTLEMENT_HOST));
        let snapshot = input_settlement_snapshot(&state, end + 80_000_000, INPUT_SETTLEMENT_HOST);
        state.advance_frame_clock(snapshot, 0.0, || INPUT_SETTLEMENT_HOST);
        assert!(matches!(state.finish_gameplay_if_ready(false),
            Some(GameplayAction::Navigate(GameplayExit::Complete))));
        assert!(state.progress.stage.song_completed_naturally);

        for (now, drained, natural) in [
            (end + 20_000_000, Some(INPUT_SETTLEMENT_HOST), false),
            (end + 80_000_000, None, false),
            (end + 80_000_000, Some(INPUT_SETTLEMENT_HOST), true),
        ] {
            let mut state = input_settlement_state(0.2);
            state.clock.end_timing.set_note_and_music_end_times(end, end);
            state.set_input_drained_host_nanos(drained);
            let snapshot = input_settlement_snapshot(&state, now, INPUT_SETTLEMENT_HOST);
            state.advance_frame_clock(snapshot, 0.0, || INPUT_SETTLEMENT_HOST);
            state.control.exit_input.hold_to_exit_key = Some(HoldToExitKey::Start);
            state.control.exit_input.hold_to_exit_start = Some(Instant::now() - Duration::from_secs(1));
            assert!(state.complete_hold_to_exit_if_ready(now));
            assert_eq!(state.progress.stage.song_completed_naturally, natural);
        }
    }

    fn assert_scheduled_aging_matches_rescan(tracked_input: bool) {
        use deadsync_rules::timing::{StopSegment, WarpSegment};

        let segments = TimingSegments {
            bpms: vec![(0.0, 120.0), (0.5, 60.0), (1.5, 180.0)],
            delays: vec![DelaySegment {
                beat: 1.0,
                duration: 0.25,
            }],
            stops: vec![StopSegment {
                beat: 2.0,
                duration: 0.125,
            }],
            warps: vec![WarpSegment {
                beat: 1.75,
                length: 0.25,
            }],
            ..TimingSegments::default()
        };
        let create = || {
            let mut state = regression_state_with_segments(segments.clone(), 4 * 48);
            let mine_time = state.timing_runtime.timing_players[0].get_time_for_beat_ns(2.0);
            set_regression_mine(&mut state, 1, 1, 96, mine_time);
            state.setup.config.input_debounce_seconds = 0.2;
            state
        };
        let mut scheduled = create();
        let mut reference = create();
        let mut previous = -200_000_000;
        let mut previous_settled = None;
        let mut settled_rewound = false;
        for frame in 0_i64..650 {
            let now = frame * 4_166_667 - 200_000_000;
            // Force a native cutoff query on each frame of the control run.
            reference.timing_runtime.time_to_beat_caches.note_aging_deadline = None;
            for state in [&mut scheduled, &mut reference] {
                if frame == 32 {
                    assert!(state.set_music_rate(1.25));
                }
                if frame == 64 {
                    assert!(state.apply_global_offset_delta(0.019));
                }
                if tracked_input {
                    let host = INPUT_SETTLEMENT_HOST + frame as u64 * 4_166_667;
                    let drained_frame = if (100..200).contains(&frame) { 99 } else { frame };
                    let drained = INPUT_SETTLEMENT_HOST + drained_frame as u64 * 4_166_667;
                    state.set_input_drained_host_nanos(Some(drained));
                    let snapshot = input_settlement_snapshot(state, now, host);
                    state.advance_frame_clock(snapshot, 1.0 / 240.0, || host);
                }
                state.update_song_position_from_time(now, now, now);
                state.run_post_input_gameplay_phases(
                    previous,
                    false,
                    now,
                    song_time_ns_to_seconds(now),
                    1.0 / 240.0,
                    false,
                    &mut GameplayUpdatePhaseTimings::default(),
                );
            }
            let settled = scheduled.settled_music_time_ns(now).expect("settled clock");
            settled_rewound |= previous_settled.is_some_and(|previous| settled < previous);
            previous_settled = Some(settled);
            let tap = |state: &State| {
                state.chart_runtime.notes[0].result.as_ref().map(|judgment| {
                    (judgment.grade, judgment.time_error_music_ns)
                })
            };
            assert_eq!(tap(&scheduled), tap(&reference), "time={now}");
            assert_eq!(
                scheduled.chart_runtime.notes[1].mine_result,
                reference.chart_runtime.notes[1].mine_result,
                "time={now}",
            );
            let scheduled_scan = &scheduled.chart_runtime.mine_scan;
            let reference_scan = &reference.chart_runtime.mine_scan;
            assert_eq!(scheduled_scan.next_tap_miss_cursor, reference_scan.next_tap_miss_cursor);
            assert_eq!(scheduled_scan.next_mine_ix_cursor, reference_scan.next_mine_ix_cursor);
            assert_eq!(
                scheduled_scan.pending_avoided_mine_judgments,
                reference_scan.pending_avoided_mine_judgments,
            );
            previous = now;
        }
        assert_eq!(
            scheduled.chart_runtime.notes[0].result.map(|judgment| judgment.grade),
            Some(JudgeGrade::Miss),
        );
        assert_eq!(scheduled.chart_runtime.notes[1].mine_result, Some(MineResult::Avoided));
        assert_eq!(settled_rewound, tracked_input, "rate changes and backlog exercise cutoff rewind");
    }

    #[test]
    fn scheduled_aging_preserves_tap_and_mine_judgment_frames() {
        assert_scheduled_aging_matches_rescan(false);
    }

    #[test]
    fn input_settlement_scheduled_aging_matches_rescan_across_rate_and_backlog() {
        assert_scheduled_aging_matches_rescan(true);
    }

    #[test]
    fn delayed_rows_do_not_time_miss_or_avoid_until_delay_finishes() {
        let timing_segments = TimingSegments {
            bpms: vec![(0.0, 60.0)],
            delays: vec![DelaySegment {
                beat: 1.0,
                duration: 2.0,
            }],
            ..TimingSegments::default()
        };
        let note_time_ns = song_time_ns_from_seconds(1.0);

        let mut tap_state =
            regression_state_with_segments(timing_segments.clone(), ROWS_PER_BEAT as usize * 4);
        tap_state.chart_runtime.note_time_cache_ns[0] = note_time_ns;
        let miss_distance_ns = max_step_distance_ns(
            &tap_state.timing_runtime.timing_profile,
            tap_state.music_rate(),
        );
        let inside_delay_music_time = note_time_ns
            .saturating_add(miss_distance_ns)
            .saturating_add(song_time_ns_from_seconds(0.5));
        tap_state.apply_time_based_tap_misses(inside_delay_music_time);
        assert!(tap_state.chart_runtime.notes[0].result.is_none());
        assert_eq!(tap_state.chart_runtime.mine_scan.next_tap_miss_cursor[0], 0);

        let after_delay_music_time = note_time_ns
            .saturating_add(miss_distance_ns)
            .saturating_add(song_time_ns_from_seconds(2.1));
        tap_state.apply_time_based_tap_misses(after_delay_music_time);
        assert_eq!(
            tap_state.chart_runtime.notes[0]
                .result
                .as_ref()
                .map(|j| j.grade),
            Some(JudgeGrade::Miss)
        );

        let mut mine_state =
            regression_state_with_segments(timing_segments, ROWS_PER_BEAT as usize * 4);
        set_regression_mine(&mut mine_state, 1, 0, ROWS_PER_BEAT as usize, note_time_ns);
        let mine_distance_ns = max_step_distance_ns(
            &mine_state.timing_runtime.timing_profile,
            mine_state.music_rate(),
        );
        let inside_delay_music_time = note_time_ns
            .saturating_add(mine_distance_ns)
            .saturating_add(song_time_ns_from_seconds(0.5));
        mine_state.apply_time_based_mine_avoidance(inside_delay_music_time);
        assert_eq!(mine_state.chart_runtime.notes[1].mine_result, None);
        assert_eq!(mine_state.chart_runtime.mine_scan.next_mine_ix_cursor[0], 0);
        assert_eq!(
            mine_state.chart_runtime.mine_scan.next_mine_avoid_cursor[0],
            1
        );

        let after_delay_music_time = note_time_ns
            .saturating_add(mine_distance_ns)
            .saturating_add(song_time_ns_from_seconds(2.1));
        mine_state.apply_time_based_mine_avoidance(after_delay_music_time);
        assert_eq!(
            mine_state.chart_runtime.notes[1].mine_result,
            Some(MineResult::Avoided)
        );
    }

    #[test]
    fn completed_song_counts_last_mine_as_avoided_at_end_cutoff() {
        let timing = Arc::new(TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 60.0)],
                ..TimingSegments::default()
            },
            &test_row_to_beat(ROWS_PER_BEAT as usize * 4),
        ));
        let mut state = regression_state();
        set_state_timing(&mut state, Arc::clone(&timing));

        let mine_row = ROWS_PER_BEAT as usize;
        let mine_time_ns = timing.get_time_for_beat_ns(1.0);
        set_regression_mine(&mut state, 0, 0, mine_row, mine_time_ns);
        let end_time_ns = mine_time_ns.saturating_add(max_step_distance_ns(
            &state.timing_runtime.timing_profile,
            state.music_rate(),
        ));

        state.apply_time_based_mine_avoidance(end_time_ns);
        assert_eq!(state.players_runtime.players[0].mines_avoided, 0);
        assert_eq!(state.chart_runtime.notes[0].mine_result, None);

        state.finalize_completed_mines();
        assert_eq!(state.players_runtime.players[0].mines_avoided, 1);
        assert_eq!(
            state.chart_runtime.notes[0].mine_result,
            Some(MineResult::Avoided)
        );
    }

    #[test]
    fn completed_rows_wait_for_the_phase_and_finalize_in_chart_order() {
        let notes = [(24, 0), (48, 0), (72, 0), (72, 1), (96, 0)]
            .into_iter()
            .map(|(row_index, column)| ParsedNote {
                player: 0,
                row_index,
                column,
                note_type: NoteType::Tap,
                tail_row_index: None,
            })
            .collect();
        let mut state = hold_regression_state_with_notes(
            GameplayInputPlayStyle::Single,
            TimingSegments {
                bpms: vec![(0.0, 60.0)],
                ..TimingSegments::default()
            },
            96,
            notes,
        );
        let hit = Judgment {
            time_error_ms: 0.0,
            time_error_music_ns: 0,
            grade: JudgeGrade::Fantastic,
            window: Some(TimingWindow::W1),
            miss_because_held: false,
        };
        let miss = Judgment {
            grade: JudgeGrade::Miss,
            window: None,
            ..hit
        };
        let resolution_ns = state.timing_runtime.step_resolution_distance_ns;
        let chord_due = state.chart_runtime.row_entries[2].time_ns - resolution_ns;
        let last_due = state.chart_runtime.row_entries[3].time_ns - resolution_ns;

        state.set_final_note_result(4, hit);
        state.set_final_note_result(2, miss);
        state.clock.song_position.current_music_time_ns = chord_due - 1;
        state.update_judged_rows();
        assert!(state
            .chart_runtime
            .row_entries
            .iter()
            .all(|row| row.final_outcome.is_none()));

        state.set_final_note_result(3, miss);
        state.set_final_note_result(0, hit);
        assert!(state.chart_runtime.row_entries[0].final_outcome.is_none());
        state.clock.song_position.current_music_time_ns = chord_due;
        state.update_judged_rows();
        let outcomes = |state: &State| -> [Option<JudgeGrade>; 4] {
            std::array::from_fn(|index| {
                state.chart_runtime.row_entries[index]
                    .final_outcome
                    .map(|outcome| outcome.final_grade)
            })
        };
        assert_eq!(
            outcomes(&state),
            [Some(JudgeGrade::Fantastic), None, Some(JudgeGrade::Miss), None]
        );
        assert_eq!(
            state.players_runtime.players[0].combo, 0,
            "miss finalizes after the earlier hit"
        );

        state.set_final_note_result(1, hit);
        state.update_judged_rows();
        assert_eq!(outcomes(&state)[1], Some(JudgeGrade::Fantastic));
        assert_eq!(state.chart_runtime.row_indices.judged_row_cursor[0], 3);

        state.reset_practice_playback(song_time_ns_to_seconds(
            state.chart_runtime.row_entries[1].time_ns,
        ));
        state.clock.song_position.current_music_time_ns = last_due;
        state.set_final_note_result(0, hit);
        state.update_judged_rows();
        assert_eq!(outcomes(&state), [None; 4]);
        state.set_final_note_result(4, hit);
        state.update_judged_rows();
        assert_eq!(
            outcomes(&state),
            [None, None, None, Some(JudgeGrade::Fantastic)]
        );
    }

    #[test]
    fn completed_row_respects_an_earlier_row_with_a_later_timestamp() {
        let mut state = regression_state();
        let later_time_ns = state.chart_runtime.row_entries[1].time_ns;
        state.chart_runtime.row_entries[0].time_ns = later_time_ns + 500_000_000;
        state
            .chart_runtime
            .row_indices
            .refresh_judged_row_time_order(&state.chart_runtime.row_entries);
        let resolution_ns = state.timing_runtime.step_resolution_distance_ns;
        state.set_final_note_result(
            1,
            Judgment {
                time_error_ms: 0.0,
                time_error_music_ns: 0,
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W1),
                miss_because_held: false,
            },
        );

        state.clock.song_position.current_music_time_ns = later_time_ns - resolution_ns;
        state.update_judged_rows();
        assert!(state.chart_runtime.row_entries[1].final_outcome.is_none());
        state.clock.song_position.current_music_time_ns += 500_000_000;
        state.update_judged_rows();
        assert!(state.chart_runtime.row_entries[1].final_outcome.is_some());
    }

    #[test]
    fn completed_song_finalizes_last_tap_miss_before_eval() {
        let mut state = regression_state();
        let (note_start, note_end) = state.note_range_for_player(0);
        let first_note = note_start;
        let last_note = note_end - 1;
        let first_row_entry = row_entry_index_for_note(
            &state.chart_runtime.row_indices.note_row_entry_indices,
            first_note,
        )
        .expect("first note has a row entry");
        let last_row_entry = row_entry_index_for_note(
            &state.chart_runtime.row_indices.note_row_entry_indices,
            last_note,
        )
        .expect("last note has a row entry");
        let miss_ix = judgment::judge_grade_ix(JudgeGrade::Miss);

        state.set_final_note_result(
            first_note,
            Judgment {
                time_error_ms: 0.0,
                time_error_music_ns: 0,
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W1),
                miss_because_held: false,
            },
        );
        state.clock.song_position.current_music_time_ns =
            state.chart_runtime.note_time_cache_ns[first_note].saturating_add(
                max_step_distance_ns(&state.timing_runtime.timing_profile, state.music_rate()),
            );
        assert!(!state.settle_completion_rows());
        assert!(
            state.chart_runtime.row_entries[first_row_entry]
                .final_outcome
                .is_some()
        );
        assert!(
            state.chart_runtime.row_entries[last_row_entry]
                .final_outcome
                .is_none()
        );

        let miss_time_ns = state.chart_runtime.note_time_cache_ns[last_note]
            .saturating_add(max_step_distance_ns(
                &state.timing_runtime.timing_profile,
                state.music_rate(),
            ))
            .saturating_add(song_time_ns_from_seconds(0.1));
        state.clock.song_position.current_music_time_ns = miss_time_ns;
        state.update_judged_rows();
        state.apply_time_based_tap_misses(miss_time_ns);
        assert_eq!(
            state.chart_runtime.notes[last_note]
                .result
                .as_ref()
                .map(|j| j.grade),
            Some(JudgeGrade::Miss)
        );
        assert_eq!(state.players_runtime.players[0].judgment_counts[miss_ix], 0);

        assert!(state.settle_completion_rows());
        assert_eq!(
            state.chart_runtime.row_entries[last_row_entry].final_outcome,
            Some(FinalizedRowOutcome {
                final_grade: JudgeGrade::Miss,
            })
        );
        assert_eq!(state.players_runtime.players[0].judgment_counts[miss_ix], 1);
    }

    #[test]
    fn fail_off_keeps_score() {
        let mut state = regression_state();
        state.setup.config.default_fail_type = GameplayFailType::Immediate;
        state.attacks_mut().mask_windows[0] = vec![
            build_course_modifier_mask_window("failoff").expect("fail mode window")
        ];
        state.refresh_player_attacks(0, 0.0, 0.0);
        assert_eq!(state.players_runtime.players[0].fail_type, GameplayFailType::Off);
        let rows = [0, 48];
        state.chart_runtime.notes = vec![
            note_with_judgment(0, rows[0], NoteType::Tap, JudgeGrade::Miss, 0.0),
            note_with_judgment(0, rows[1], NoteType::Tap, JudgeGrade::Fantastic, 4.0),
        ];
        state.chart_runtime.note_time_cache_ns = vec![
            song_time_ns_from_seconds(1.0), song_time_ns_from_seconds(1.5),
        ];
        state.chart_runtime.row_entries = rows.iter().enumerate().map(|(index, &row)| {
            test_row_entry_with_times(&state.chart_runtime.notes,
                &state.chart_runtime.note_time_cache_ns, row, vec![index])
        }).collect();
        state.players_runtime.players[0].life = 0.001;
        state.finalize_row_judgment(0, rows[0], 0, false);
        assert_eq!(state.players_runtime.players[0].life, 0.0);
        assert!(!state.player_score_is_blocked(0));
        assert!(state.finish_gameplay_if_ready(false).is_none());
        state.finalize_row_judgment(0, rows[1], 1, false);
        let player = &state.players_runtime.players[0];
        assert_eq!(player.scoring_counts.iter().sum::<u32>(), 2);
        assert_eq!(player.fail_time, None);
        assert!(player.failed_ex_score_inputs.is_none());
        assert!(state.force_fail_player(0));
        assert!(state.player_score_is_blocked(0));
    }

    #[test]
    fn no_lua_immediate_continue_does_not_heal_after_failed_row() {
        let mut state = regression_state();
        assert!(state.life_changed_callback.is_none());
        state.players_runtime.players[0].fail_type = GameplayFailType::ImmediateContinue;
        let rows = [0, 48];
        state.chart_runtime.notes = vec![
            note_with_judgment(0, rows[0], NoteType::Tap, JudgeGrade::Miss, 0.0),
            note_with_judgment(0, rows[1], NoteType::Tap, JudgeGrade::Fantastic, 0.0),
        ];
        state.chart_runtime.note_time_cache_ns = vec![
            song_time_ns_from_seconds(1.0), song_time_ns_from_seconds(1.5),
        ];
        state.chart_runtime.row_entries = rows.iter().enumerate().map(|(index, &row)| {
            test_row_entry_with_times(&state.chart_runtime.notes,
                &state.chart_runtime.note_time_cache_ns, row, vec![index])
        }).collect();
        state.players_runtime.players[0].life = 0.01;
        state.clock.song_position.current_music_time_ns = song_time_ns_from_seconds(1.0);
        state.finalize_row_judgment(0, rows[0], 0, false);
        let failed_at = state.players_runtime.players[0].fail_time;
        assert_eq!(failed_at, Some(1.0));
        assert!(state.players_runtime.players[0].is_failing);
        assert!(state.finish_gameplay_if_ready(false).is_none());
        state.players_runtime.players[0].combo_after_miss = 1;
        state.clock.song_position.current_music_time_ns = song_time_ns_from_seconds(1.5);
        state.finalize_row_judgment(0, rows[1], 1, false);
        let player = &state.players_runtime.players[0];
        assert_eq!(player.life, 0.0);
        assert!(player.is_failing);
        assert_eq!(player.fail_time, failed_at);
        assert!(state.player_score_is_blocked(0));
        assert!(state.finish_gameplay_if_ready(false).is_none());
    }

    #[test]
    fn easy_failure_keeps_playing() {
        let mut state = regression_state();
        Arc::make_mut(&mut state.source.charts[0]).difficulty = "Easy".into();
        state.setup.config.default_fail_type = GameplayFailType::Immediate;
        state.refresh_player_attacks(0, 0.0, 0.0);
        assert_eq!(state.players_runtime.players[0].fail_type, GameplayFailType::ImmediateContinue);
        state.players_runtime.players[0].life = 0.0;
        state.refresh_player_attacks(0, 0.1, 0.1);
        assert!(state.players_runtime.players[0].is_failing);
        assert!(state.finish_gameplay_if_ready(false).is_none());
        state.attacks_mut().mask_windows[0] = vec![
            build_course_modifier_mask_window("failimmediate").expect("fail mode window")
        ];
        state.refresh_player_attacks(0, 0.2, 0.1);
        assert_eq!(state.players_runtime.players[0].fail_type, GameplayFailType::ImmediateContinue);
        assert!(state.finish_gameplay_if_ready(false).is_none());
        Arc::make_mut(&mut state.source.charts[0]).difficulty = "Hard".into();
        state.refresh_player_attacks(0, 0.3, 0.1);
        assert_eq!(state.players_runtime.players[0].fail_type, GameplayFailType::Immediate);
        assert!(matches!(state.finish_gameplay_if_ready(false),
            Some(GameplayAction::Navigate(GameplayExit::Complete))));
    }

    #[test]
    fn fail_modes_finish_song() {
        for (modifiers, should_fail) in [("failoff", false), ("failatend", true)] {
            let mut state = regression_state();
            state.attacks_mut().mask_windows[0] = vec![
                build_course_modifier_mask_window(modifiers).expect("fail mode window")
            ];
            state.refresh_player_attacks(0, 0.0, 0.0);
            state.players_runtime.players[0].life = 0.0;
            assert!(!state.player_is_dead(0));
            assert!(state.finish_gameplay_if_ready(false).is_none());
            state.clock.song_position.current_music_time_ns = state.music_end_time_ns();
            assert!(matches!(state.finish_gameplay_if_ready(false),
                Some(GameplayAction::Navigate(GameplayExit::Complete))));
            assert_eq!(state.players_runtime.players[0].is_failing, should_fail);
            assert_eq!(state.individual_song_outcome(0).is_failing, should_fail);
        }
    }

    #[test]
    fn fail_exit_needs_all() {
        let mut state = regression_state();
        state.setup.num_players = 2;
        for player in &mut state.players_runtime.players {
            player.life = 0.0;
            player.is_failing = true;
            player.fail_type = GameplayFailType::Immediate;
        }
        for mode in [GameplayFailType::Off, GameplayFailType::EndOfSong,
            GameplayFailType::ImmediateContinue]
        {
            state.players_runtime.players[1].fail_type = mode;
            assert!(state.finish_gameplay_if_ready(false).is_none());
        }
        state.players_runtime.players[1].fail_type = GameplayFailType::Immediate;
        assert!(matches!(state.finish_gameplay_if_ready(false),
            Some(GameplayAction::Navigate(GameplayExit::Complete))));
    }

    #[test]
    fn column_judgments_include_fatal_frame_then_stop() {
        let mut state = regression_state();
        let rows = [0, 48, 96];
        state.chart_runtime.notes = vec![
            note_with_judgment(0, rows[0], NoteType::Tap, JudgeGrade::Miss, 0.0),
            note_with_judgment(0, rows[1], NoteType::Tap, JudgeGrade::Fantastic, 4.0),
            note_with_judgment(0, rows[2], NoteType::Tap, JudgeGrade::Excellent, 18.0),
        ];
        state.chart_runtime.note_time_cache_ns = vec![
            song_time_ns_from_seconds(1.0),
            song_time_ns_from_seconds(1.5),
            song_time_ns_from_seconds(2.0),
        ];
        state.chart_runtime.column_judgment_eligible = vec![false; 3];
        state.chart_runtime.row_entries = rows
            .iter()
            .enumerate()
            .map(|(note_index, &row_index)| {
                test_row_entry_with_times(
                    &state.chart_runtime.notes,
                    &state.chart_runtime.note_time_cache_ns,
                    row_index,
                    vec![note_index],
                )
            })
            .collect();
        state.players_runtime.players[0].life = 0.001;

        state.latch_column_judgment_health();
        state.finalize_row_judgment(0, rows[0], 0, false);
        assert!(state.players_runtime.players[0].is_failing);

        // HealthState_Dead is published after the update's JudgmentMessages,
        // so another judgment finalized in the fatal update is still tracked.
        state.finalize_row_judgment(0, rows[1], 1, false);
        state.latch_column_judgment_health();
        state.finalize_row_judgment(0, rows[2], 2, false);

        assert_eq!(
            state.chart_runtime.column_judgment_eligible,
            [true, true, false]
        );
        assert_eq!(
            state.players_runtime.players[0]
                .judgment_counts
                .iter()
                .sum::<u32>(),
            3
        );
    }

    #[test]
    fn mine_hit_side_effects_wait_until_after_active_holds() {
        let mut state = regression_state();
        let hold_end_ns = song_time_ns_from_seconds(1.0);
        state.chart_runtime.notes[0] = test_hold(0, 0, ROWS_PER_BEAT as usize);
        state.chart_runtime.hold_end_time_cache_ns[0] = hold_end_ns;
        set_regression_mine(&mut state, 1, 1, ROWS_PER_BEAT as usize, hold_end_ns);
        state.players_runtime.players[0].life = 0.04;
        state.set_active_hold(
            0,
            Some(ActiveHold {
                note_index: 0,
                start_time_ns: 0,
                end_time_ns: hold_end_ns,
                note_type: NoteType::Hold,
                let_go: false,
                is_pressed: true,
                life: MAX_HOLD_LIFE,
                last_update_time_ns: 0,
            }),
        );

        assert!(state.hit_mine(1, 1, 0));
        assert_eq!(
            state.chart_runtime.notes[1].mine_result,
            Some(MineResult::Hit)
        );
        assert_eq!(state.players_runtime.players[0].mines_hit, 0);
        assert!(!state.players_runtime.players[0].is_failing);

        let inputs = std::array::from_fn(|col| col == 0);
        state.update_active_holds(&inputs, hold_end_ns);
        assert_eq!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .and_then(|hold| hold.result),
            Some(HoldResult::Held)
        );
        assert_eq!(state.players_runtime.players[0].holds_held_for_score, 1);
        assert!(!state.players_runtime.players[0].is_failing);

        state.apply_pending_mine_hits();
        assert_eq!(state.players_runtime.players[0].mines_hit, 1);
        assert_eq!(state.players_runtime.players[0].mines_hit_for_score, 0);
        assert!(state.players_runtime.players[0].is_failing);
    }

    #[test]
    fn missed_hold_resolves_at_rounded_tail_row() {
        let mut state = regression_state();
        let note_time_ns = song_time_ns_from_seconds(1.0);
        let hold_end_ns = song_time_ns_from_seconds(2.0);
        state.progress.stage.score_missed_holds_rolls[0] = true;
        state.chart_runtime.notes[0] = test_hold(0, 48, 96);
        state.chart_runtime.note_time_cache_ns[0] = note_time_ns;
        state.chart_runtime.hold_end_time_cache_ns[0] = hold_end_ns;
        state.chart_runtime.notes[1].can_be_judged = false;

        let miss_time_ns = note_time_ns
            .saturating_add(max_step_distance_ns(
                &state.timing_runtime.timing_profile,
                state.music_rate(),
            ))
            .saturating_add(song_time_ns_from_seconds(0.1));
        state.apply_time_based_tap_misses(miss_time_ns);

        assert_eq!(
            state.chart_runtime.notes[0]
                .result
                .as_ref()
                .map(|judgment| judgment.grade),
            Some(JudgeGrade::Miss)
        );
        assert_eq!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .and_then(|h| h.result),
            None
        );
        assert_eq!(state.players_runtime.players[0].holds_let_go_for_score, 0);
        assert_eq!(state.players_runtime.players[0].holds_resolved_for_score, 0);

        let before = song_time_ns_from_seconds(state.timing_runtime.timing_players[0]
            .get_time_for_beat_exact(2.0 - 0.51 / 48.0));
        state.resolve_pending_missed_holds(before);
        assert_eq!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .and_then(|h| h.result),
            None
        );
        assert_eq!(state.players_runtime.players[0].holds_let_go_for_score, 0);
        assert_eq!(state.players_runtime.players[0].holds_resolved_for_score, 0);

        let rounded = song_time_ns_from_seconds(state.timing_runtime.timing_players[0]
            .get_time_for_beat_exact(2.0 - 0.49 / 48.0));
        assert!(rounded < hold_end_ns);
        state.resolve_pending_missed_holds(rounded);

        assert_eq!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .and_then(|hold| hold.result),
            Some(HoldResult::LetGo)
        );
        assert_eq!(state.players_runtime.players[0].holds_let_go_for_score, 1);
        assert_eq!(state.players_runtime.players[0].holds_resolved_for_score, 1);
        assert_eq!(
            state.display.hold_feedback.hold_judgments[0]
                .as_ref()
                .map(|info| info.result),
            Some(HoldResult::LetGo)
        );
    }

    #[test]
    fn unscored_missed_hold_emits_missed_feedback_at_hold_end() {
        let mut state = regression_state();
        let note_time_ns = song_time_ns_from_seconds(1.0);
        let hold_end_ns = song_time_ns_from_seconds(2.0);
        state.progress.stage.score_missed_holds_rolls[0] = false;
        state.chart_runtime.notes[0] = test_hold(0, 48, 96);
        state.chart_runtime.note_time_cache_ns[0] = note_time_ns;
        state.chart_runtime.hold_end_time_cache_ns[0] = hold_end_ns;
        state.chart_runtime.notes[1].can_be_judged = false;

        let miss_time_ns = note_time_ns
            .saturating_add(max_step_distance_ns(
                &state.timing_runtime.timing_profile,
                state.music_rate(),
            ))
            .saturating_add(song_time_ns_from_seconds(0.1));
        state.apply_time_based_tap_misses(miss_time_ns);

        assert_eq!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .and_then(|hold| hold.result),
            Some(HoldResult::Missed)
        );
        assert_eq!(state.players_runtime.players[0].holds_let_go_for_score, 0);
        assert_eq!(state.players_runtime.players[0].holds_resolved_for_score, 0);
        assert!(state.display.hold_feedback.hold_judgments[0].is_none());

        state.resolve_pending_missed_holds(hold_end_ns);

        assert_eq!(state.players_runtime.players[0].holds_let_go_for_score, 0);
        assert_eq!(state.players_runtime.players[0].holds_resolved_for_score, 1);
        assert_eq!(
            state.display.hold_feedback.hold_judgments[0]
                .as_ref()
                .map(|info| info.result),
            Some(HoldResult::Missed)
        );
    }

    #[test]
    fn catalog_note_end_keeps_the_cabinet_offset_at_initial_load() {
        let mut song = regression_song();
        song.last_second_hint = 0.0;
        song.precise_note_last_second_seconds = Some(75.25);
        song.precise_last_second_seconds = 75.25;
        song.total_length_seconds = 75;
        let chart = Arc::new(song.charts[0].clone());
        let payload = Arc::new(regression_payload_with_segments(
            TimingSegments::default(),
            96,
        ));
        let mut state = init_gameplay_runtime(
            Arc::new(song),
            [chart.clone(), chart],
            [payload.clone(), payload],
            GameplayViewport::default(),
            GameplaySession::default(),
            GameplayConfig { global_offset_seconds: -0.008, machine_pack_ini_offsets: true,
                machine_default_sync_pref: SyncPref::Itg, ..Default::default() },
            SyncPref::Itg,
            GameplayMiniIndicatorData::default(),
            GameplayNoteskinData::default(),
            NoSongLuaRuntime,
            empty_crossover_annotations,
            5,
            1.0,
            [ScrollSpeedSetting::default(); MAX_PLAYERS],
            std::array::from_fn(|_| TestProfile::default()),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            [CourseLifeConfig::Bar; MAX_PLAYERS],
            false,
            [0; MAX_PLAYERS],
        );
        let native_last = (75.25_f32 - (-0.009)) - (-0.008);
        assert_eq!(state.clock.end_timing.song_last_second_ns(), song_time_ns_from_seconds(native_last),
            "native catalog note timing includes the cabinet offset before the late-step window");
        state.clock.song_position.current_music_time_ns = state.music_end_time_ns() - 1;
        assert!(state.finish_gameplay_if_ready(false).is_none());
    }

    #[test]
    fn last_second_hint_survives_timing_changes() {
        let mut song = regression_song();
        song.last_second_hint = 75.25;
        song.precise_last_second_seconds = 75.25;
        song.total_length_seconds = 75;
        let chart = Arc::new(song.charts[0].clone());
        let payload = Arc::new(regression_payload_with_segments(
            TimingSegments::default(),
            96,
        ));
        let mut state = init_gameplay_runtime(
            Arc::new(song),
            [chart.clone(), chart],
            [payload.clone(), payload],
            GameplayViewport::default(),
            GameplaySession::default(),
            GameplayConfig::default(),
            SyncPref::Default,
            GameplayMiniIndicatorData::default(),
            GameplayNoteskinData::default(),
            NoSongLuaRuntime,
            empty_crossover_annotations,
            5,
            1.0,
            [ScrollSpeedSetting::default(); MAX_PLAYERS],
            std::array::from_fn(|_| TestProfile::default()),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            [CourseLifeConfig::Bar; MAX_PLAYERS],
            false,
            [0; MAX_PLAYERS],
        );
        assert_eq!(
            state.music_end_time_ns(),
            75_250_000_000 + max_step_distance_ns(&state.timing_runtime.timing_profile, 1.0)
        );
        for rate in [1.5, 0.75] {
            assert!(state.set_music_rate(rate));
            let end_ns =
                75_250_000_000 + max_step_distance_ns(&state.timing_runtime.timing_profile, rate);
            assert_eq!(state.music_end_time_ns(), end_ns);
            assert!(state.apply_global_offset_delta(0.125));
            assert_eq!(state.music_end_time_ns(), end_ns);
            state.clock.song_position.current_music_time_ns = end_ns - 1;
            assert!(state.finish_gameplay_if_ready(false).is_none());
        }
        state.clock.song_position.current_music_time_ns = state.music_end_time_ns();
        assert!(matches!(
            state.finish_gameplay_if_ready(false),
            Some(GameplayAction::Navigate(GameplayExit::Complete))
        ));
    }

    #[test]
    fn song_outro_uses_catalog_bound_when_selected_edit_runs_later() {
        let mut state = regression_state_with_session_and_config(GameplaySession::default(),
            GameplayConfig { global_offset_seconds: 0.0, ..Default::default() });
        let song = Arc::make_mut(&mut state.source.song);
        song.precise_note_last_second_seconds = Some(0.4);
        song.precise_last_second_seconds = 0.4;
        song.music_length_seconds = 8.0;
        state.clock.end_timing = state.clock.end_timing.with_song_last_second_ns(400_000_000);
        state.set_music_end_fade_timing(0.25, 5.0);
        for rate in [1.0, 1.5, 0.75] {
            state.set_music_rate(rate);
            let window = song_time_ns_to_seconds(max_step_distance_ns(
                &TimingProfile::default_itg_with_fa_plus(), rate));
            // The native float fade-alignment arithmetic can round a few ulps
            // above last+window even when it does not extend the transition.
            assert!((state.music_end_time_ns() - song_time_ns_from_seconds(0.4 + window)).abs() <= 1_000);
            assert!(state.notes_end_time_ns() > state.music_end_time_ns(),
                "the selected Edit still retains its own late-judgment boundary");
        }
        state.disable_score_for_practice();
        for rate in [1.0, 1.5, 0.75] {
            state.set_music_rate(rate);
            assert!(state.music_end_time_ns() >= state.notes_end_time_ns(),
                "practice must keep the selected Edit playable after rate changes");
        }
    }

    #[test]
    fn set_music_rate_rebuilds_judgment_and_end_times() {
        // Isolate rate scaling from cabinet calibration, covered separately above.
        let mut state = regression_state_with_session_and_config(GameplaySession::default(),
            GameplayConfig { global_offset_seconds: 0.0, ..Default::default() });
        let baseline_great_ns = state.timing_runtime.player_judgment_timing[0]
            .profile_music_ns
            .windows_ns[2];
        let baseline_notes_end = state.notes_end_time_ns();
        let baseline_music_end = state.music_end_time_ns();
        let song_last_second_ns = song_time_ns_from_seconds(state.source.song.precise_last_second());
        assert_eq!(
            baseline_music_end,
            song_last_second_ns + max_step_distance_ns(&state.timing_runtime.timing_profile, 1.0),
        );

        assert!(state.set_music_rate(1.5));
        assert!((state.music_rate() - 1.5).abs() < 1e-6);
        assert_eq!(
            state.timing_runtime.step_resolution_distance_ns,
            max_step_distance_ns(&state.timing_runtime.timing_profile, state.music_rate()),
        );

        let scaled_great_ns = state.timing_runtime.player_judgment_timing[0]
            .profile_music_ns
            .windows_ns[2];
        assert!(
            scaled_great_ns > baseline_great_ns,
            "music-rate=1.5 should widen the W3 window in song-time ns ({scaled_great_ns} vs {baseline_great_ns})",
        );
        assert!(
            state.notes_end_time_ns() > baseline_notes_end,
            "music-rate=1.5 should also widen the late-resolution slack on the note end time \
             ({} vs {})",
            state.notes_end_time_ns(),
            baseline_notes_end,
        );
        assert!(state.music_end_time_ns() > baseline_music_end);
        assert_eq!(
            state.music_end_time_ns(),
            song_last_second_ns + max_step_distance_ns(&state.timing_runtime.timing_profile, 1.5),
        );

        assert!(!state.set_music_rate(1.5));
        assert!(state.set_music_rate(f32::NAN));
        assert!((state.music_rate() - 1.0).abs() < 1e-6);
        assert!(state.set_music_rate(1.5));
        assert!(state.set_music_rate(-2.0));
        assert!((state.music_rate() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn active_hold_let_go_visual_row_uses_frame_target() {
        let mut state = regression_state();
        let timing = Arc::new(TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments::default(),
            &test_row_to_beat(ROWS_PER_BEAT as usize * 4),
        ));
        set_state_timing(&mut state, timing);

        let hold_end_ns = song_time_ns_from_seconds(2.0);
        state.chart_runtime.notes[0] = test_hold(0, 0, ROWS_PER_BEAT as usize * 2);
        state.chart_runtime.hold_end_time_cache_ns[0] = hold_end_ns;
        state.chart_runtime.notes[0]
            .hold
            .as_mut()
            .expect("test hold")
            .life = 0.25;
        state.set_active_hold(
            0,
            Some(ActiveHold {
                note_index: 0,
                start_time_ns: 0,
                end_time_ns: hold_end_ns,
                note_type: NoteType::Hold,
                let_go: false,
                is_pressed: false,
                life: 0.25,
                last_update_time_ns: 0,
            }),
        );

        let target_ns = song_time_ns_from_seconds(0.2);
        state.integrate_active_hold_to_time(0, target_ns);

        let hold = state.chart_runtime.notes[0]
            .hold
            .as_ref()
            .expect("test hold");
        assert_eq!(hold.result, Some(HoldResult::LetGo));
        assert!(state.hold_runtime.active_holds[0].is_none());
        assert!((hold.last_held_beat - 0.2).abs() <= 1e-6);
        assert!(hold.last_held_beat > TIMING_WINDOW_SECONDS_HOLD.mul_add(0.25, f32::EPSILON));
    }

    #[test]
    fn early_next_hold_start_settles_previous_same_column_hold() {
        let mut state = regression_state();
        let previous_end_ns = song_time_ns_from_seconds(1.0);
        let next_start_ns = song_time_ns_from_seconds(1.09375);
        let next_end_ns = song_time_ns_from_seconds(1.375);

        state.chart_runtime.notes[0] = test_hold(0, 0, ROWS_PER_BEAT as usize);
        state.chart_runtime.notes[1] =
            test_hold(0, ROWS_PER_BEAT as usize + 12, ROWS_PER_BEAT as usize * 2);
        state.chart_runtime.hold_end_time_cache_ns[0] = previous_end_ns;
        state.chart_runtime.hold_end_time_cache_ns[1] = next_end_ns;
        state.set_active_hold(
            0,
            Some(ActiveHold {
                note_index: 0,
                start_time_ns: 0,
                end_time_ns: previous_end_ns,
                note_type: NoteType::Hold,
                let_go: false,
                is_pressed: true,
                life: MAX_HOLD_LIFE,
                last_update_time_ns: song_time_ns_from_seconds(0.95),
            }),
        );

        state.start_active_hold(
            0,
            1,
            next_start_ns,
            next_end_ns,
            song_time_ns_from_seconds(0.95),
        );

        assert_eq!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .and_then(|hold| hold.result),
            Some(HoldResult::Held)
        );
        assert_eq!(
            state.hold_runtime.active_holds[0]
                .as_ref()
                .map(|active| active.note_index),
            Some(1)
        );
    }

    #[test]
    fn autoplay_short_hold_feedback_waits_for_next_player_update() {
        // Player::UpdateHoldNotes precedes CrossedRows. If one update crosses
        // both head and tail, only the tap head is judged in that update.
        for play_style in [GameplayInputPlayStyle::Single, GameplayInputPlayStyle::Versus] {
            let mut state = hold_regression_state_with_notes(
                play_style,
                TimingSegments { bpms: vec![(0.0, 120.0)], ..Default::default() },
                96,
                vec![
                    ParsedNote { player: 0, row_index: 48, column: 0,
                        note_type: NoteType::Hold, tail_row_index: Some(60) },
                    ParsedNote { player: 0, row_index: 72, column: 1,
                        note_type: NoteType::Tap, tail_row_index: None },
                ],
            );
            state.progress.stage.autoplay_enabled = true;
            state.apply_global_offset_delta(-state.global_offset_seconds());
            state.boundary.total_elapsed_in_screen = 1.0;
            update_hold_regression_frame(&mut state, 490_000_000, 0.01);
            update_hold_regression_frame(&mut state, 800_000_000, 0.31);
            for player in 0..state.setup.num_players {
                let note_index = state.note_range_for_player(player).0;
                let note = &state.chart_runtime.notes[note_index];
                assert!(note.result.is_some(), "{play_style:?} P{player}: tap head judged now");
                assert_eq!(note.hold.as_ref().unwrap().result, None,
                    "{play_style:?} P{player}: new head was not judged during the hold pass");
                assert!(state.display.hold_feedback.hold_judgments[note.column].is_none());
                assert_eq!(state.players_runtime.players[player].holds_resolved_for_score, 0);
                assert!(state.chart_runtime.notes[note_index + 1].result.is_some(),
                    "later crossed taps cannot settle the new hold in this update");
            }
            let tap_feedback = state.players_runtime.players[0].last_judgment.unwrap();
            update_hold_regression_frame(&mut state, 860_000_000, 0.06);
            for player in 0..state.setup.num_players {
                let note = &state.chart_runtime.notes[state.note_range_for_player(player).0];
                assert_eq!(note.hold.as_ref().unwrap().result, Some(HoldResult::Held));
                let feedback = state.display.hold_feedback.hold_judgments[note.column].unwrap();
                assert_eq!(feedback.result, HoldResult::Held);
                assert_eq!(feedback.started_at_screen_s, state.boundary.total_elapsed_in_screen);
                assert_eq!(state.players_runtime.players[player].holds_resolved_for_score, 0,
                    "autoplay suppresses hold points while publishing native feedback");
            }
            assert_eq!(state.players_runtime.players[0].last_judgment.unwrap().started_at_screen_s,
                tap_feedback.started_at_screen_s,
                "resolving the tail cannot judge the head again");
        }
    }

    #[test]
    fn autoplay_roll_life_matches_native_frame_order() {
        // Player::Update: test the previous frame's life (< 0.5), Step to
        // refill, then UpdateHoldNotes subtracts this frame's real delta.
        // Uneven frames exercise the crossing frame and two refill cycles.
        let samples = [
            (35_150_000, 0.90, false),
            (87_875_000, 0.75, false),
            (140_600_000, 0.60, false),
            (193_325_000, 0.45, false),
            (210_900_000, 0.95, true),
            (281_200_000, 0.75, false),
            (351_500_000, 0.55, false),
            (404_225_000, 0.40, false),
            (439_375_000, 0.90, true),
        ];
        for play_style in [
            GameplayInputPlayStyle::Single,
            GameplayInputPlayStyle::PumpSingle,
        ] {
            for rate in [0.5, 1.0, 1.5, 2.0] {
                let mut state = hold_regression_state_with_timing_and_tail(
                    play_style,
                    TimingSegments {
                        bpms: vec![(0.0, 120.0)],
                        ..TimingSegments::default()
                    },
                    240,
                );
                state.chart_runtime.notes[0].note_type = NoteType::Roll;
                state.progress.stage.autoplay_enabled = true;
                // Isolate roll life from float row-crossing rounding at a
                // calibrated head time (e.g. 0.516 s rounds below beat 1).
                state.apply_global_offset_delta(-state.global_offset_seconds());
                state.set_music_rate(rate);
                state.display.noteskin_effects.set_receptor_step_behavior(
                    0,
                    0,
                    Some("W1"),
                    GameplayReceptorStepBehavior::default(),
                );
                let start = state.chart_runtime.note_time_cache_ns[0];
                state.boundary.total_elapsed_in_screen = 1.0;
                update_hold_regression_frame(&mut state, start, 0.0);
                let head_result = state.chart_runtime.notes[0]
                    .result
                    .expect("autoplay must hit the actual roll head");
                let mut previous_real_ns = 0;
                for (real_ns, life, pulse) in samples {
                    let time = start + (real_ns as f64 * f64::from(rate)) as i64;
                    state
                        .display
                        .receptor_feedback
                        .set_bop_timer_for_test(0, 0.0);
                    let delta = (real_ns - previous_real_ns) as f32 / 1_000_000_000.0;
                    update_hold_regression_frame(&mut state, time, delta);
                    previous_real_ns = real_ns;
                    assert_eq!(state.display.receptor_feedback.bop_zoom(0) < 1.0, pulse);
                    let active = state.hold_runtime.active_holds[0]
                        .as_ref()
                        .unwrap_or_else(|| {
                            panic!(
                                "{play_style:?}, rate {rate}, real ns {real_ns}: roll ended early"
                            )
                        });
                    assert!(
                        (active.life - life).abs() < 0.00001,
                        "{play_style:?}, rate {rate}, real ns {real_ns}: {} != {life}",
                        active.life,
                    );
                    assert_eq!(active.last_update_time_ns, time);
                    let note = &state.chart_runtime.notes[0];
                    assert_eq!(note.hold.as_ref().expect("roll data").life, active.life);
                    let result = note.result.expect("head remains judged");
                    assert_eq!(result.grade, head_result.grade);
                    assert_eq!(result.time_error_music_ns, head_result.time_error_music_ns);
                }
            }
        }
    }

    #[test]
    fn beat_tick_survives_delay_enable_pause_and_practice_restart() {
        let mut state = regression_state_with_segments(TimingSegments {
            bpms: vec![(0.0, 120.0)],
            delays: vec![DelaySegment { beat: 4.0, duration: 2.0 }],
            ..Default::default()
        }, 480);
        state.drain_audio_commands().for_each(drop);
        state.apply_timing_tick_mode_command(GameplayTimingTickMode::Beat, 3.0);
        state.run_pre_notes_phase(3_000_000_000, 3_000_000_000, 3_000_000_000, 3_000_000_000, 0.0, 1.0, 1, "assist");
        assert_eq!(state.drain_audio_commands().count(), 0);
        let expected = vec![GameplayAudioCommand::PlayAssistTickAtMusicTime {
            path: MEASURE_TICK_SFX_PATH, music_seconds: 4.0,
        }];
        state.run_pre_notes_phase(3_960_000_000, 3_960_000_000, 3_960_000_000, 3_960_000_000, 0.0, 1.0, 1, "assist");
        assert_eq!(state.drain_audio_commands().collect::<Vec<_>>(), expected);
        state.set_gameplay_paused(true);
        state.drain_audio_commands().for_each(drop);
        state.run_pre_notes_phase(3_960_000_000, 3_960_000_000, 3_960_000_000, 3_960_000_000, 0.0, 0.0, 2, "assist");
        assert_eq!(state.drain_audio_commands().count(), 0);
        state.set_gameplay_paused(false);
        state.drain_audio_commands().for_each(drop);
        state.run_pre_notes_phase(3_960_000_000, 3_960_000_000, 3_960_000_000, 3_960_000_000, 0.0, 1.0, 2, "assist");
        assert_eq!(state.drain_audio_commands().collect::<Vec<_>>(), expected);
        state.run_pre_notes_phase(3_970_000_000, 3_970_000_000, 3_970_000_000, 3_970_000_000, 0.0, 1.0, 2, "assist");
        assert_eq!(state.drain_audio_commands().count(), 0, "no duplicate tick on following frame");

        state.start_practice_music_at(3.0, 3.0);
        state.drain_audio_commands().for_each(drop);
        state.run_pre_notes_phase(3_960_000_000, 3_960_000_000, 3_960_000_000, 3_960_000_000, 0.0, 1.0, 3, "assist");
        assert_eq!(state.drain_audio_commands().collect::<Vec<_>>(), expected);
    }

    #[test]
    fn beat_tick_uses_measure_and_beat_sounds_on_fractional_grid() {
        let mut state = regression_state_with_segments(TimingSegments {
            bpms: vec![(0.0, 120.0)],
            time_signatures: vec![deadsync_rules::timing::TimeSignatureSegment {
                beat: 0.0, numerator: 3, denominator: 8,
            }],
            ..Default::default()
        }, 480);
        state.drain_audio_commands().for_each(drop);
        state.apply_timing_tick_mode_command(GameplayTimingTickMode::Beat, 0.70);
        for (now, seconds, path) in [
            (710_000_000, 0.75, MEASURE_TICK_SFX_PATH),
            (1_210_000_000, 1.25, BEAT_TICK_SFX_PATH),
            (1_460_000_000, 1.5, MEASURE_TICK_SFX_PATH),
        ] {
            state.run_pre_notes_phase(now, now, now, now, 0.0, 1.0, 1, "assist");
            assert_eq!(state.drain_audio_commands().collect::<Vec<_>>(), vec![
                GameplayAudioCommand::PlayAssistTickAtMusicTime { path, music_seconds: seconds },
            ]);
        }
        state.apply_timing_tick_mode_command(GameplayTimingTickMode::Off, 1.6);
        state.run_pre_notes_phase(1_960_000_000, 1_960_000_000, 1_960_000_000, 1_960_000_000, 0.0, 1.0, 1, "assist");
        assert_eq!(state.drain_audio_commands().count(), 0);
    }

    #[test]
    fn gameplay_pause_skips_judgments_and_roll_decay_but_keeps_screen_time() {
        let mut state = hold_regression_state(GameplayInputPlayStyle::Single);
        state.chart_runtime.notes[0].note_type = NoteType::Roll;
        state.progress.stage.autoplay_enabled = true;
        state.apply_global_offset_delta(-state.global_offset_seconds());
        let start = state.chart_runtime.note_time_cache_ns[0];
        state.set_song_position_for_test(1.0, start, 0.0, 1.0);
        state.boundary.total_elapsed_in_screen = 1.0;
        let snapshot = GameplayAudioSnapshot {
            stream_clock: GameplayStreamClockSnapshot {
                music_nanos: start,
                music_seconds_per_second: 0.0,
                has_music_mapping: true,
                valid_at_host_nanos: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        state.drain_audio_commands().for_each(drop);
        state.set_gameplay_paused(true);
        state.set_gameplay_paused(true);
        assert_eq!(state.drain_audio_commands().collect::<Vec<_>>(), vec![GameplayAudioCommand::PauseMusic(true)]);
        let mut prepared = false;
        state.update_gameplay_frame_with_pre_player(0.5, snapshot, "unused", || 1, |_| prepared = true);
        assert!(prepared, "paused frames still prepare live actors");
        assert_eq!(state.boundary.total_elapsed_in_screen, 1.5);
        assert!(state.chart_runtime.notes[0].result.is_none(), "paused autoplay cannot judge");
        state.set_gameplay_paused(false);
        state.update_gameplay_frame(0.0, snapshot, "unused", || 1);
        assert!(state.chart_runtime.notes[0].result.is_some());
        let life = state.active_hold(0).unwrap().life;
        state.set_gameplay_paused(true);
        state.update_gameplay_frame(0.6, snapshot, "unused", || 1);
        assert_eq!(state.active_hold(0).unwrap().life, life);
        state.set_gameplay_paused(false);
        state.update_gameplay_frame(0.01, snapshot, "unused", || 1);
        assert!(state.active_hold(0).unwrap().life < life, "normal frame decay resumes");
        state.set_gameplay_paused(true);
        state.clock.song_position.current_music_time_ns = state.music_end_time_ns() + 1_000_000_000;
        assert!(state.finish_gameplay_if_ready(false).is_none(), "pause blocks screen completion");
        state.set_gameplay_paused(false);
        state.attacks_mut().cleared_for_outro = true;
        state.set_gameplay_paused(true);
        assert!(!state.control.paused, "native ignores pause requests during outro");
    }

    #[test]
    fn gameplay_attacks_use_previous_raw_music_time_despite_visual_delay() {
        let mut state = regression_state_with_segments(TimingSegments::default(), 960);
        state.boundary.total_elapsed_in_screen = 1.0;
        state.clock.visible_timing.global_visual_delay_seconds = 0.2;
        state.clock.visible_timing.player_visual_delay_seconds[0] = 0.1;
        state.set_current_music_time_ns(900_000_000);
        let mut masks = build_attack_mask_windows(&[ChartAttackWindow {
            start_second: 1.0,
            len_seconds: 1.0,
            mods: "*1000 100 movex1".to_string(),
        }]);
        masks.push(build_song_lua_constant_attack_mask_window(
            0.75, 3.0, "*1000 50 movey1",
        ).unwrap());
        *state.attacks_mut() = GameplayAttackRuntimeState::new(
            [masks, Vec::new()], [Vec::new(), Vec::new()],
        );

        for (music_nanos, expected_x) in [
            (1_100_000_000, None),
            (1_200_000_000, Some(1.0)),
            (2_100_000_000, Some(1.0)),
            (2_200_000_000, Some(0.9)),
        ] {
            let snapshot = GameplayAudioSnapshot {
                stream_clock: GameplayStreamClockSnapshot {
                    music_nanos,
                    music_seconds_per_second: 0.0,
                    has_music_mapping: true,
                    valid_at_host_nanos: music_nanos as u64,
                    ..Default::default()
                },
                ..Default::default()
            };
            state.update_gameplay_frame(0.1, snapshot, "unused", || 1);
            assert_eq!(state.current_music_time_ns(), music_nanos);
            assert_eq!(state.mods.attacks.visual[0].move_x_cols[0], expected_x);
            assert_eq!(state.mods.attacks.visual[0].move_y_cols[0], Some(0.5));
        }
    }

    #[test]
    fn native_player_option_clocks_do_not_replace_gameplay_clocks() {
        let make_state = || {
            regression_state_with_session(GameplaySession {
                play_style: GameplayInputPlayStyle::Versus,
                joined_sides: [true, true],
                ..GameplaySession::default()
            })
        };
        let mut state = make_state();
        let mut control = make_state();
        assert_eq!(state.setup.num_players, 2);
        let music = state.chart_runtime.note_time_cache_ns[0] + 10_000_000;
        for runtime in [&mut state, &mut control] {
            for appearance in &mut runtime.attacks_mut().current_appearance {
                appearance.sudden_offset = -1.0;
            }
            runtime.progress.stage.autoplay_enabled = true;
            // Start before the head so this exercises a normal audio advance,
            // without the first-frame guard rejecting a jump from preroll.
            runtime.set_current_music_time_ns(music - 20_000_000);
        }
        let assert_gameplay_clocks_match = |state: &State, control: &State| {
            assert_eq!(
                state.current_music_time_ns(),
                control.current_music_time_ns()
            );
            assert_eq!(
                state.clock.song_position.current_music_time_display,
                control.clock.song_position.current_music_time_display,
            );
            assert_eq!(
                state.boundary.total_elapsed_in_screen,
                control.boundary.total_elapsed_in_screen,
            );
            assert_eq!(state.mods.expand_seconds, control.mods.expand_seconds);
            for (actual, expected) in state
                .chart_runtime
                .notes
                .iter()
                .zip(&control.chart_runtime.notes)
            {
                let judgment = |note: &Note| {
                    note.result
                        .as_ref()
                        .map(|result| (result.grade, result.time_error_music_ns))
                };
                assert_eq!(
                    judgment(actual),
                    judgment(expected),
                    "judgment retains the song clock"
                );
            }
        };
        let snapshot = GameplayAudioSnapshot {
            stream_clock: GameplayStreamClockSnapshot {
                music_nanos: music,
                music_seconds_per_second: 0.0,
                has_music_mapping: true,
                valid_at_host_nanos: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let screen_start = state.boundary.total_elapsed_in_screen;
        state.set_player_option_clock_deltas([0.25, 0.5]);
        state.update_gameplay_frame(0.125, snapshot, "unused", || 1);
        control.update_gameplay_frame(0.125, snapshot, "unused", || 1);
        assert_gameplay_clocks_match(&state, &control);
        assert_eq!(state.mods.attacks.appearance[0].sudden_offset, -0.75);
        assert_eq!(state.mods.attacks.appearance[1].sudden_offset, -0.5);
        assert_eq!(control.mods.attacks.appearance[0].sudden_offset, -0.875);
        assert_eq!(control.mods.attacks.appearance[1].sudden_offset, -0.875);
        assert_eq!(state.current_music_time_ns(), music);
        assert_eq!(state.boundary.total_elapsed_in_screen - screen_start, 0.125);
        assert_eq!(state.mods.expand_seconds, [0.125; MAX_PLAYERS]);
        let head = state.chart_runtime.notes[0].result.as_ref().unwrap();
        assert_eq!(head.grade, JudgeGrade::Fantastic);

        // A captured timer is one-shot. The following ordinary update uses its
        // screen delta independently for both players, even if audio is still.
        state.update_gameplay_frame(0.125, snapshot, "unused", || 1);
        control.update_gameplay_frame(0.125, snapshot, "unused", || 1);
        assert_gameplay_clocks_match(&state, &control);
        assert_eq!(state.mods.attacks.appearance[0].sudden_offset, -0.625);
        assert_eq!(state.mods.attacks.appearance[1].sudden_offset, -0.375);
        assert_eq!(state.boundary.total_elapsed_in_screen - screen_start, 0.25);
        assert_eq!(state.mods.expand_seconds, [0.25; MAX_PLAYERS]);

        state.set_player_option_clock_deltas([0.0, 0.0]);
        state.update_gameplay_frame(0.125, snapshot, "unused", || 1);
        control.update_gameplay_frame(0.125, snapshot, "unused", || 1);
        assert_gameplay_clocks_match(&state, &control);
        assert_eq!(state.mods.attacks.appearance[0].sudden_offset, -0.625);
        assert_eq!(state.mods.attacks.appearance[1].sudden_offset, -0.375);
        assert_eq!(state.current_music_time_ns(), music);
        assert_eq!(state.boundary.total_elapsed_in_screen - screen_start, 0.375);
        assert_eq!(state.mods.expand_seconds, [0.375; MAX_PLAYERS]);
    }

    #[test]
    fn native_player_option_clocks_reset_and_reject_invalid_input() {
        let mut state = regression_state();
        state.set_player_option_clock_deltas([0.5, 0.25]);
        state.reset_practice_playback(0.0);
        state.attacks_mut().current_appearance[0].sudden_offset = -1.0;
        refresh_active_attack_masks(&mut state, 0.125);
        assert_eq!(
            state.mods.attacks.appearance[0].sudden_offset, -0.875,
            "a seek clears an unconsumed native timer"
        );

        for player in 0..MAX_PLAYERS {
            for invalid in [-0.01, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                state.attacks_mut().current_appearance[0].sudden_offset = -1.0;
                state.set_player_option_clock_deltas([0.25, 0.5]);
                let mut deltas = [0.25, 0.5];
                deltas[player] = invalid;
                let rejected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    state.set_player_option_clock_deltas(deltas);
                }));
                assert!(rejected.is_err(), "invalid player {player} delta {invalid}");
                refresh_active_attack_masks(&mut state, 0.125);
                assert_eq!(
                    state.mods.attacks.appearance[0].sudden_offset, -0.75,
                    "a rejected override must not replace the last valid input"
                );
            }
        }
    }

    #[test]
    fn hold_render_activation_follows_native_update_order() {
        for autoplay in [false, true] {
            for note_type in [NoteType::Hold, NoteType::Roll] {
                let mut state = hold_regression_state(GameplayInputPlayStyle::Single);
                state.chart_runtime.notes[0].note_type = note_type;
                state.progress.stage.autoplay_enabled = autoplay;
                state.apply_global_offset_delta(-state.global_offset_seconds());
                let start = state.chart_runtime.note_time_cache_ns[0];
                state.set_current_music_time_ns(start - 10_000_000);
                if !autoplay {
                    assert!(
                        state.queue_pending_input_edge(
                            0,
                            test_input_edge_at(Lane::Left, true, start),
                        )
                    );
                }
                let snapshot = GameplayAudioSnapshot {
                    stream_clock: GameplayStreamClockSnapshot {
                        music_nanos: start + 10_000_000,
                        music_seconds_per_second: 0.0,
                        has_music_mapping: true,
                        valid_at_host_nanos: 1,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                state.update_gameplay_frame(0.02, snapshot, "unused", || 1);
                assert_eq!(
                    state.chart_runtime.notes[0].result.as_ref().unwrap().grade,
                    JudgeGrade::Fantastic,
                    "input is scored immediately: autoplay={autoplay}, type={note_type:?}",
                );
                let life = state.active_hold(0).unwrap().life;
                assert!(life > 0.0, "hold simulation is already live");
                let judgment_count = state.players_runtime.players[0]
                    .judgment_counts
                    .iter()
                    .sum::<u32>();
                assert!(state.active_hold_for_render(0).is_none());
                assert_eq!(
                    hold_head_render_flags(state.active_hold_for_render(0), 1.02, 1.0),
                    (false, false),
                    "a new head keeps scrolling until the next native hold update",
                );

                state.set_gameplay_paused(true);
                state.update_gameplay_frame(0.25, snapshot, "unused", || 1);
                assert_eq!(state.active_hold(0).unwrap().life, life);
                assert!(state.active_hold_for_render(0).is_none());

                state.set_gameplay_paused(false);
                state.update_gameplay_frame(0.01, snapshot, "unused", || 1);
                assert_eq!(state.active_hold_for_render(0).unwrap().note_index, 0);
                assert_eq!(
                    hold_head_render_flags(state.active_hold_for_render(0), 1.02, 1.0),
                    (true, true),
                );
                assert_eq!(
                    state.players_runtime.players[0]
                        .judgment_counts
                        .iter()
                        .sum::<u32>(),
                    judgment_count,
                    "visual activation cannot score the head again",
                );
            }
        }
    }

    #[test]
    fn hold_render_activation_restores_and_resets_with_practice() {
        let mut state = hold_regression_state(GameplayInputPlayStyle::Single);
        let start = state.chart_runtime.note_time_cache_ns[0];
        let end = state.chart_runtime.hold_end_time_cache_ns[0];
        state.start_active_hold(0, 0, start, end, start);
        assert!(state.active_hold_for_render(0).is_none());
        let restored = state.active_hold(0).unwrap().clone();
        state.set_active_hold(0, Some(restored.clone()));
        assert_eq!(state.active_hold_for_render(0).unwrap().note_index, 0);
        assert!(state.active_hold_for_render(MAX_COLS).is_none());

        state.clear_active_holds();
        assert!(state.active_hold_for_render(0).is_none());
        state.start_active_hold(0, 0, start, end, start);
        assert!(
            state.active_hold_for_render(0).is_none(),
            "clearing drops the old identity"
        );
        state.set_active_hold(0, Some(restored));
        state.reset_practice_playback(song_time_ns_to_seconds(start));
        assert!(state.active_hold(0).is_none());
        state.start_active_hold(0, 0, start, end, start);
        assert!(
            state.active_hold_for_render(0).is_none(),
            "a seek cannot inherit activation"
        );

        let mut pump = hold_regression_state(GameplayInputPlayStyle::PumpSingle);
        let start = pump.chart_runtime.note_time_cache_ns[0];
        let end = pump.chart_runtime.hold_end_time_cache_ns[0];
        pump.start_active_hold(0, 0, start, end, start);
        assert_eq!(
            pump.active_hold_for_render(0).unwrap().note_index,
            0,
            "native Pump does not require a judged head before activation"
        );
    }

    #[test]
    fn autoplay_roll_uses_frame_time_when_audio_stalls() {
        let mut state = hold_regression_state(GameplayInputPlayStyle::Single);
        state.chart_runtime.notes[0].note_type = NoteType::Roll;
        state.progress.stage.autoplay_enabled = true;
        state.apply_global_offset_delta(-state.global_offset_seconds());
        let start = state.chart_runtime.note_time_cache_ns[0];
        state.set_song_position_for_test(1.0, start, 0.0, 1.0);
        let before_head = state.autoplay_roll_frame_notes();
        state.run_autoplay_or_replay_frame(start);
        state.advance_autoplay_roll_frame(&before_head, start, 0.3);
        state.update_active_holds(&[false; MAX_COLS], start);
        assert_eq!(state.hold_runtime.active_holds[0].as_ref().unwrap().life, 1.0,
            "a roll head is crossed after this frame's hold-life update");

        // Only 10 ms of audio progress, but a long native frame drains 60%.
        let at = start + 10_000_000;
        let before = state.autoplay_roll_frame_notes();
        state.run_autoplay_rolls(at);
        state.run_autoplay_or_replay_frame(at);
        state.advance_autoplay_roll_frame(&before, at, 0.6 * deadsync_rules::note::TIMING_WINDOW_SECONDS_ROLL);
        state.update_active_holds(&[false; MAX_COLS], at);
        assert!((state.hold_runtime.active_holds[0].as_ref().unwrap().life - 0.4).abs() < 0.00001);
        // Autoplay refills below half life before the next frame's drain.
        state.run_autoplay_rolls(at);
        state.run_autoplay_or_replay_frame(at);
        assert_eq!(state.hold_runtime.active_holds[0].as_ref().unwrap().life, 1.0);
        state.advance_autoplay_roll_frame(&before, at, 0.4);
        state.update_active_holds(&[false; MAX_COLS], at);
        assert!(state.hold_runtime.active_holds[0].is_none());
        assert_eq!(state.chart_runtime.notes[0].hold.as_ref().unwrap().result, Some(HoldResult::LetGo),
            "an audio stall does not stop native roll-life decay");
        assert_eq!(state.display.hold_feedback.hold_judgments[0].unwrap().result, HoldResult::LetGo);
    }

    #[test]
    fn autoplay_roll_clock_rewind_uses_current_rounded_head_row() {
        let mut state = hold_regression_state(GameplayInputPlayStyle::Single);
        state.chart_runtime.notes[0].note_type = NoteType::Roll;
        state.progress.stage.autoplay_enabled = true;
        state.apply_global_offset_delta(-state.global_offset_seconds());
        let start = state.chart_runtime.note_time_cache_ns[0];
        state.run_autoplay_or_replay_frame(start);
        let window = deadsync_rules::note::TIMING_WINDOW_SECONDS_ROLL;
        // Start, rewind below the head, cross its rounded row before its exact
        // timestamp, then move forward. Only in-range frames drain roll life.
        for (offset, delta, drained) in [
            (50_000_000, 0.05, 0.05),
            (-50_000_000, 0.1, 0.05),
            (-1_000_000, 0.02, 0.07),
            (20_000_000, 0.03, 0.1),
        ] {
            let before = state.autoplay_roll_frame_notes();
            let at = start + offset;
            state.run_autoplay_rolls(at);
            state.run_autoplay_or_replay_frame(at);
            state.advance_autoplay_roll_frame(&before, at, delta);
            state.update_active_holds(&[false; MAX_COLS], at);
            let life = state.active_hold(0).expect("roll remains active").life;
            assert!((life - (1.0 - drained / window)).abs() < 0.00001,
                "clock offset {offset}: wrong roll life {life}");
        }
        state.hold_runtime.active_holds[0].as_mut().unwrap().life = 0.4;
        state.chart_runtime.notes[0].hold.as_mut().unwrap().life = 0.4;
        state.run_autoplay_rolls(start - 50_000_000);
        state.run_autoplay_or_replay_frame(start - 50_000_000);
        assert_eq!(state.active_hold(0).unwrap().life, 0.4,
            "the previous head judgment does not refill before its current row");
        state.run_autoplay_rolls(start - 1_000_000);
        state.run_autoplay_or_replay_frame(start - 1_000_000);
        assert_eq!(state.active_hold(0).unwrap().life, 1.0,
            "a rounded head row can refill just before its exact timestamp");
    }

    #[test]
    fn autoplay_roll_threshold_is_strict_and_manual_taps_are_unthrottled() {
        for (autoplay, life, refilled) in [
            (true, 0.5, false),
            (true, f32::from_bits(0.5f32.to_bits() - 1), true),
            (false, 0.4, false),
            (false, 0.8, false),
        ] {
            let mut state = hold_regression_state(GameplayInputPlayStyle::Single);
            state.chart_runtime.notes[0].note_type = NoteType::Roll;
            let start = state.chart_runtime.note_time_cache_ns[0];
            let end = state.chart_runtime.hold_end_time_cache_ns[0];
            state.start_active_hold(0, 0, start, end, start);
            state.hold_runtime.active_holds[0]
                .as_mut()
                .expect("live roll")
                .life = life;
            state.chart_runtime.notes[0]
                .hold
                .as_mut()
                .expect("roll data")
                .life = life;
            state.progress.stage.autoplay_enabled = autoplay;
            for player in 0..state.setup.num_players {
                // The head has already crossed; this fixture isolates Roll
                // refill thresholds from the shared crossed-row head reset.
                state.chart_runtime.mine_scan.crossed_note_cursor[player] =
                    state.note_range_for_player(player).1;
            }
            state.set_song_position_for_test(1.0, start, 0.0, 1.0);
            state.run_autoplay_rolls(start);
            state.run_autoplay_or_replay_frame(start);
            let active = state.hold_runtime.active_holds[0]
                .as_ref()
                .expect("live roll");
            assert_eq!(active.life, if refilled { 1.0 } else { life });
            if !autoplay {
                state.refresh_roll_life_on_step(0, start + 1_000_000);
                let active = state.hold_runtime.active_holds[0]
                    .as_ref()
                    .expect("live roll");
                assert_eq!(active.life, 1.0, "manual taps refill at any positive life");
                assert_eq!(active.last_update_time_ns, start + 1_000_000);
            }
        }
    }

    #[test]
    fn roll_step_refreshes_before_event_time_decay() {
        let mut state = regression_state();
        let mut roll = test_roll(0, 0, ROWS_PER_BEAT as usize * 4);
        roll.result = Some(Judgment {
            time_error_ms: 0.0,
            time_error_music_ns: 0,
            grade: JudgeGrade::Fantastic,
            window: Some(TimingWindow::W1),
            miss_because_held: false,
        });
        state.chart_runtime.notes[0] = roll;

        let event_time_ns = song_time_ns_from_seconds(TIMING_WINDOW_SECONDS_ROLL + 0.01);
        state.set_active_hold(
            0,
            Some(ActiveHold {
                note_index: 0,
                start_time_ns: 0,
                end_time_ns: song_time_ns_from_seconds(2.0),
                note_type: NoteType::Roll,
                let_go: false,
                is_pressed: false,
                life: MAX_HOLD_LIFE,
                last_update_time_ns: 0,
            }),
        );
        state
            .pending_input
            .edges
            .push(test_input_edge_at(Lane::Left, true, event_time_ns));

        let clock = SongClockSnapshot {
            song_time_ns: event_time_ns,
            seconds_per_second: 1.0,
            mapped_audio: true,
            valid_at_host_nanos: 0,
            timing_diag_enabled: false,
            timing_diag_callback_gap_ns: 0,
        };
        let mut phase_timings = GameplayUpdatePhaseTimings::default();
        process_input_edges(&mut state, false, &mut phase_timings, clock);

        let active = state.hold_runtime.active_holds[0]
            .as_ref()
            .expect("roll should remain active after the body step");
        assert_eq!(active.life, MAX_HOLD_LIFE);
        assert_eq!(active.last_update_time_ns, event_time_ns);
        let hold = state.chart_runtime.notes[0]
            .hold
            .as_ref()
            .expect("roll hold data");
        assert_eq!(hold.result, None);
        assert_eq!(hold.life, MAX_HOLD_LIFE);
    }

    #[test]
    fn live_input_resolves_invalid_edge_time_from_song_clock() {
        let mut state = regression_state();
        let event_time_ns = song_time_ns_from_seconds(12.345);
        let mut edge = test_input_edge_at(Lane::Left, true, INVALID_SONG_TIME_NS);
        edge.captured_host_nanos = 7_000_000_000;
        state.pending_input.edges.push(edge);

        let clock = SongClockSnapshot {
            song_time_ns: event_time_ns,
            seconds_per_second: 1.0,
            mapped_audio: true,
            valid_at_host_nanos: 7_000_000_000,
            timing_diag_enabled: false,
            timing_diag_callback_gap_ns: 0,
        };
        let mut phase_timings = GameplayUpdatePhaseTimings::default();
        process_input_edges(&mut state, false, &mut phase_timings, clock);

        assert_eq!(
            state.control.input_state.lane_pressed_since_ns[0],
            Some(event_time_ns)
        );
    }

    #[test]
    fn live_input_uses_host_clock_for_note_judgment() {
        let mut state = regression_state();
        let event_time_ns = state.chart_runtime.note_time_cache_ns[0];
        let event_host_nanos = 90_000_000_000;
        let clock_delay_ns = 4_000_000;
        let mut edge = test_input_edge_at(Lane::Left, true, INVALID_SONG_TIME_NS);
        edge.captured_host_nanos = event_host_nanos;
        state.pending_input.edges.push(edge);

        let clock = SongClockSnapshot {
            song_time_ns: event_time_ns.saturating_add(clock_delay_ns),
            seconds_per_second: 1.0,
            mapped_audio: true,
            valid_at_host_nanos: event_host_nanos + clock_delay_ns as u64,
            timing_diag_enabled: false,
            timing_diag_callback_gap_ns: 0,
        };
        let mut phase_timings = GameplayUpdatePhaseTimings::default();
        process_input_edges(&mut state, false, &mut phase_timings, clock);

        let judgment = state.chart_runtime.notes[0]
            .result
            .as_ref()
            .expect("host-clocked input should judge the note");
        assert_eq!(judgment.grade, JudgeGrade::Fantastic);
        assert_eq!(judgment.time_error_music_ns, 0);
        assert_eq!(
            state.control.input_state.lane_pressed_since_ns[0],
            Some(event_time_ns)
        );
    }

    #[test]
    fn queued_input_batch_preserves_edge_order_and_drains_fully() {
        let mut state = regression_state();
        let press_time_ns = song_time_ns_from_seconds(12.0);
        let release_time_ns = song_time_ns_from_seconds(12.1);
        let mut press = test_input_edge_at(Lane::Left, true, press_time_ns);
        press.record_replay = true;
        let mut release = test_input_edge_at(Lane::Left, false, release_time_ns);
        release.record_replay = true;
        state.pending_input.edges.extend([press, release]);

        let clock = SongClockSnapshot {
            song_time_ns: release_time_ns,
            seconds_per_second: 1.0,
            mapped_audio: true,
            valid_at_host_nanos: 0,
            timing_diag_enabled: false,
            timing_diag_callback_gap_ns: 0,
        };
        let mut phase_timings = GameplayUpdatePhaseTimings::default();
        process_input_edges(&mut state, false, &mut phase_timings, clock);

        assert!(state.pending_input_is_empty());
        assert!(!state.lane_is_pressed(0));
        assert_eq!(
            state
                .recorded_replay_edges()
                .iter()
                .map(|edge| (edge.pressed, edge.event_music_time_ns))
                .collect::<Vec<_>>(),
            [(true, press_time_ns), (false, release_time_ns)]
        );
    }

    #[test]
    fn empty_live_press_steps_receptor() {
        let mut state = regression_state();
        let event_time_ns = song_time_ns_from_seconds(12.345);
        state
            .pending_input
            .edges
            .push(test_input_edge_at(Lane::Left, true, event_time_ns));

        let clock = SongClockSnapshot {
            song_time_ns: event_time_ns,
            seconds_per_second: 1.0,
            mapped_audio: true,
            valid_at_host_nanos: 0,
            timing_diag_enabled: false,
            timing_diag_callback_gap_ns: 0,
        };
        let mut phase_timings = GameplayUpdatePhaseTimings::default();
        process_input_edges(&mut state, false, &mut phase_timings, clock);

        assert!(state.display.receptor_feedback.bop_timers[0] > 0.0);
    }

    #[test]
    fn pump_preheld_hold_head_is_fantastic_and_scores_checkpoints() {
        let mut state = hold_regression_state(GameplayInputPlayStyle::PumpSingle);
        let head_time_ns = state.hold_runtime.pump_events[0].time_ns;
        let tail_time_ns = state
            .hold_runtime
            .pump_events
            .iter()
            .find(|event| event.kind == PumpHoldEventKind::Tail)
            .expect("pump hold tail event")
            .time_ns;
        let inputs = std::array::from_fn(|column| column == 0);

        pad_stick_input_snapshot(&mut state, true, 1.0);
        pad_stick_post_frame(
            &mut state,
            head_time_ns.saturating_sub(1_000_000),
            head_time_ns,
        );
        assert_eq!(state.players_runtime.players[0].scoring_counts[0], 1);
        assert_eq!(state.players_runtime.players[0].earned_grade_points, 5);
        state.process_pump_hold_events(head_time_ns, tail_time_ns, &inputs);

        let head = state.chart_runtime.notes[0]
            .result
            .as_ref()
            .expect("pre-held Pump head is judged");
        assert_eq!(head.grade, JudgeGrade::Fantastic);
        // CrossedRows uses native float seconds while the note cache uses ns.
        assert!(head.time_error_music_ns.abs() <= 1_000);
        assert_eq!(state.players_runtime.players[0].checkpoints_hit, 4);
        assert_eq!(state.players_runtime.players[0].combo, 5);
        assert_eq!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .and_then(|hold| hold.result),
            Some(HoldResult::Held)
        );
        assert_eq!(state.players_runtime.players[0].holds_held_for_score, 1);
        assert_eq!(state.players_runtime.players[0].scoring_counts[0], 1);
        // The finalized W1 head and Held tail contribute five points each.
        assert_eq!(state.players_runtime.players[0].earned_grade_points, 10);
        assert!(state.display.hold_feedback.hold_judgments[0].is_none());
    }

    #[test]
    fn chart_judgment_totals() {
        let segments = TimingSegments {
            combos: vec![
                ComboSegment {
                    beat: 0.0,
                    combo: 1,
                    miss_combo: 1,
                },
                ComboSegment {
                    beat: 1.0,
                    combo: 3,
                    miss_combo: 2,
                },
                ComboSegment {
                    beat: 2.0,
                    combo: 0,
                    miss_combo: 0,
                },
            ],
            ..TimingSegments::default()
        };
        for (row, grade, count, points) in [
            (47, JudgeGrade::Fantastic, 1, 5),
            (48, JudgeGrade::Fantastic, 3, 5),
            (49, JudgeGrade::Miss, 2, -12),
            (96, JudgeGrade::Great, 0, 2),
            (96, JudgeGrade::Decent, 0, 0),
        ] {
            let mut state = regression_state_with_segments(segments.clone(), 96);
            set_single_judged_tap(&mut state, 0, row, grade, 0.0);
            state.finalize_row_judgment(0, row, 0, false);

            let player = &state.players_runtime.players[0];
            let ix = judgment::display_judge_ix(grade);
            assert_eq!(player.judgment_counts[ix], count, "row {row}, {grade:?}");
            assert_eq!(player.scoring_counts[ix], 1);
            assert_eq!(player.earned_grade_points, points);
        }
    }

    #[test]
    fn pump_checkpoints_apply_chart_combo_multiplier() {
        let mut timing_segments = TimingSegments::default();
        timing_segments.bpms = vec![(0.0, 120.0)];
        timing_segments.combos = vec![ComboSegment {
            beat: 0.0,
            combo: 3,
            miss_combo: 2,
        }];
        let mut state =
            hold_regression_state_with_timing(GameplayInputPlayStyle::PumpSingle, timing_segments);
        let head_time_ns = state.hold_runtime.pump_events[0].time_ns;
        let tail_time_ns = state
            .hold_runtime
            .pump_events
            .iter()
            .find(|event| event.kind == PumpHoldEventKind::Tail)
            .expect("pump hold tail event")
            .time_ns;
        let inputs = std::array::from_fn(|column| column == 0);

        state.process_pump_hold_events(head_time_ns.saturating_sub(1), tail_time_ns, &inputs);

        assert_eq!(state.players_runtime.players[0].checkpoints_hit, 4);
        assert_eq!(state.players_runtime.players[0].combo, 12);
    }

    #[test]
    fn pump_checkpoint_schedule_uses_chart_tickcounts() {
        let mut timing_segments = TimingSegments::default();
        timing_segments.bpms = vec![(0.0, 120.0)];
        timing_segments.tickcounts = vec![deadsync_rules::timing::TickcountSegment {
            beat: 0.0,
            ticks: 2,
        }];

        let state =
            hold_regression_state_with_timing(GameplayInputPlayStyle::PumpSingle, timing_segments);

        assert_eq!(
            state
                .hold_runtime
                .pump_events
                .iter()
                .filter(|event| event.kind == PumpHoldEventKind::Checkpoint)
                .count(),
            2
        );
    }

    #[test]
    fn pump_missed_head_can_recover_before_first_checkpoint() {
        let mut timing_segments = TimingSegments::default();
        timing_segments.bpms = vec![(0.0, 120.0)];
        timing_segments.tickcounts = vec![deadsync_rules::timing::TickcountSegment {
            beat: 0.0,
            ticks: 1,
        }];
        let mut state =
            hold_regression_state_with_timing(GameplayInputPlayStyle::PumpSingle, timing_segments);
        let head_time_ns = state.chart_runtime.note_time_cache_ns[0];
        let checkpoints: Vec<SongTimeNs> = state
            .hold_runtime
            .pump_events
            .iter()
            .filter(|event| event.kind == PumpHoldEventKind::Checkpoint)
            .map(|event| event.time_ns)
            .collect();
        state.process_pump_hold_events(
            head_time_ns.saturating_sub(1),
            head_time_ns,
            &[false; MAX_COLS],
        );
        let miss_time_ns = head_time_ns
            .saturating_add(state.timing_runtime.step_resolution_distance_ns)
            .saturating_add(song_time_ns_from_seconds(0.1));
        assert!(miss_time_ns < checkpoints[0]);

        state.apply_time_based_tap_misses(miss_time_ns);
        assert_eq!(
            state.chart_runtime.notes[0]
                .result
                .as_ref()
                .map(|judgment| judgment.grade),
            Some(JudgeGrade::Miss)
        );
        assert!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .is_some_and(|hold| hold.result.is_none())
        );

        let regrab_time_ns = miss_time_ns.saturating_add(song_time_ns_from_seconds(0.01));
        state.integrate_active_hold_to_time(0, regrab_time_ns);
        state.sync_active_hold_pressed_state(0, true);
        let held_inputs = std::array::from_fn(|column| column == 0);
        state.process_pump_hold_events(miss_time_ns, checkpoints[0], &held_inputs);

        assert_eq!(state.players_runtime.players[0].checkpoints_hit, 1);
        assert_eq!(state.players_runtime.players[0].checkpoints_missed, 0);
        assert_eq!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .and_then(|hold| hold.result),
            Some(HoldResult::Held)
        );
    }

    #[test]
    fn pump_release_before_last_checkpoint_breaks_combo_and_lets_go() {
        let mut state = hold_regression_state(GameplayInputPlayStyle::PumpSingle);
        let checkpoints: Vec<SongTimeNs> = state
            .hold_runtime
            .pump_events
            .iter()
            .filter(|event| event.kind == PumpHoldEventKind::Checkpoint)
            .map(|event| event.time_ns)
            .collect();
        assert_eq!(checkpoints.len(), 4);
        let held_inputs = std::array::from_fn(|column| column == 0);
        let released_inputs = [false; MAX_COLS];

        let head_time_ns = state.hold_runtime.pump_events[0].time_ns;
        pad_stick_input_snapshot(&mut state, true, 1.0);
        pad_stick_post_frame(
            &mut state,
            head_time_ns.saturating_sub(1_000_000),
            head_time_ns,
        );
        assert_eq!(state.players_runtime.players[0].scoring_counts[0], 1);
        assert_eq!(state.players_runtime.players[0].earned_grade_points, 5);
        state.process_pump_hold_events(
            head_time_ns,
            checkpoints[1],
            &held_inputs,
        );
        state.process_pump_hold_events(checkpoints[1], checkpoints[3], &released_inputs);

        assert_eq!(state.players_runtime.players[0].checkpoints_hit, 3);
        assert_eq!(state.players_runtime.players[0].checkpoints_missed, 1);
        assert_eq!(state.players_runtime.players[0].combo, 0);
        assert_eq!(state.players_runtime.players[0].miss_combo, 1);
        assert_eq!(state.players_runtime.players[0].holds_let_go_for_score, 1);
        // The finalized W1 head contributes +5; the missed checkpoint costs 8.
        assert_eq!(state.players_runtime.players[0].earned_grade_points, -3);
        assert_eq!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .and_then(|hold| hold.result),
            Some(HoldResult::LetGo)
        );
    }

    #[test]
    fn pump_hold_head_edges_use_max_precision_and_keep_measured_offset() {
        let mut state = hold_regression_state(GameplayInputPlayStyle::PumpSingle);
        let head_time_ns = state.hold_runtime.pump_events[0].time_ns;
        let late_time_ns = head_time_ns.saturating_add(song_time_ns_from_seconds(0.02));

        assert!(state.judge_a_tap(0, late_time_ns));

        let judgment = state.chart_runtime.notes[0]
            .result
            .as_ref()
            .expect("Pump hold head judgment");
        assert_eq!(judgment.grade, JudgeGrade::Fantastic);
        assert_eq!(judgment.time_error_music_ns, late_time_ns - head_time_ns);
    }

    #[test]
    fn pump_short_hold_waits_for_late_head_judgment() {
        let mut timing_segments = TimingSegments::default();
        timing_segments.bpms = vec![(0.0, 120.0)];
        let mut state = hold_regression_state_with_timing_and_tail(
            GameplayInputPlayStyle::PumpSingle,
            timing_segments,
            55,
        );
        let head_time_ns = state.chart_runtime.note_time_cache_ns[0];
        let tail_time_ns = cached_hold_end_time_ns(state.chart_runtime.hold_end_time_cache_ns[0])
            .expect("short Pump hold tail time");

        state.process_pump_hold_events(
            head_time_ns.saturating_sub(1),
            tail_time_ns,
            &[false; MAX_COLS],
        );
        assert!(state.chart_runtime.notes[0].result.is_none());
        assert!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .is_some_and(|hold| hold.result.is_none())
        );

        assert!(state.judge_a_tap(
            0,
            tail_time_ns.saturating_add(song_time_ns_from_seconds(0.02))
        ));
        state.resolve_pending_pump_hold_tails();

        assert_eq!(
            state.chart_runtime.notes[0]
                .hold
                .as_ref()
                .and_then(|hold| hold.result),
            Some(HoldResult::Held)
        );
        assert!(state.hold_runtime.active_holds[0].is_none());
    }

    #[test]
    fn dance_preheld_hold_head_keeps_existing_itg_behavior() {
        let mut state = hold_regression_state(GameplayInputPlayStyle::Single);
        assert!(state.hold_runtime.pump_events.is_empty());
        let head_time_ns = state.chart_runtime.note_time_cache_ns[0];
        let inputs = std::array::from_fn(|column| column == 0);

        state.process_pump_hold_events(head_time_ns.saturating_sub(1), head_time_ns, &inputs);

        assert!(state.chart_runtime.notes[0].result.is_none());
        assert!(state.hold_runtime.active_holds[0].is_none());
        assert_eq!(state.players_runtime.players[0].combo, 0);
    }

    #[test]
    fn disabled_error_hud_does_not_record_tap_feedback() {
        let mut state = regression_state();
        state.boundary.total_elapsed_in_screen = 4.0;

        state.error_bar_register_tap(
            0,
            &Judgment {
                time_error_ms: 96.0,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(96.0, 1.0),
                grade: JudgeGrade::Decent,
                window: Some(TimingWindow::W4),
                miss_because_held: false,
            },
            1.0,
        );

        let player = &state.players_runtime.players[0];
        assert!(player.offset_indicator_text.is_none());
        assert!(player.error_bar_text.is_none());
        assert!(player.error_bar_mono_ticks.iter().all(Option::is_none));
        assert!(player.error_bar_color_ticks.iter().all(Option::is_none));
        assert!(player.error_bar_avg_ticks.iter().all(Option::is_none));
        assert!(player.error_bar_avg_samples.is_empty());
        assert!(player.error_bar_long_avg_samples.is_empty());
    }

    #[test]
    fn golf_scores_chords_once_and_leaves_disabled_player_untouched() {
        for enabled in [false, true] {
            let p1 = TestProfile { golf_enabled: enabled, ..TestProfile::default() };
            let mut state = regression_state_with_profiles([p1, TestProfile::default()]);
            let row = 48;
            state.chart_runtime.notes = vec![test_note(0, row, NoteType::Hold), test_note(1, row, NoteType::Tap)];
            state.chart_runtime.note_time_cache_ns = vec![song_time_ns_from_seconds(1.0); 2];
            state.chart_runtime.row_entries = vec![test_row_entry_with_times(&state.chart_runtime.notes, &state.chart_runtime.note_time_cache_ns, row, vec![0, 1])];
            state.chart_runtime.row_indices.row_entry_ranges = [(0, 1), (0, 0)];
            state.chart_runtime.row_indices.note_row_entry_indices = vec![0, 0];
            for (note, error) in [(0, 23.0), (1, 50.0)] {
                state.set_final_note_result(note, Judgment { time_error_ms: error, time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(error, 1.0), grade: JudgeGrade::Great, window: Some(TimingWindow::W3), miss_because_held: false });
            }
            state.finalize_row_judgment(0, row, 0, false);
            let taps = state.players()[0].golf_taps;
            assert_eq!(taps.judged_rows, u32::from(enabled));
            assert_eq!(taps.raw_strokes, if enabled { 30 } else { 0 });
            assert_eq!(state.players()[1].golf_taps.raw_strokes, 0);
            // Resolving the hold tail adds no second head tap.
            state.players_runtime.players[0].holds_resolved_for_score = 1;
            assert_eq!(state.players()[0].golf_score().raw_strokes, taps.raw_strokes + 100);
            assert_eq!(state.players()[0].golf_score().judged_rows, taps.judged_rows);
        }
    }

    #[test]
    fn jump_row_finalization_uses_row_judgment_for_error_bar_hud() {
        let p1 = error_bar_profile(GameplayErrorBarOptions {
            mask_bits: GAMEPLAY_ERROR_BAR_TEXT,
            error_ms_display: true,
            text_threshold_ms: 10,
            ..GameplayErrorBarOptions::default()
        });

        let mut state = regression_state_with_profiles([p1, TestProfile::default()]);
        let row_index = 48usize;
        state.chart_runtime.notes = vec![
            test_note(0, row_index, NoteType::Tap),
            test_note(1, row_index, NoteType::Tap),
        ];
        state.chart_runtime.note_time_cache_ns = vec![
            song_time_ns_from_seconds(1.0),
            song_time_ns_from_seconds(1.0),
        ];
        state.chart_runtime.row_entries = vec![test_row_entry_with_times(
            &state.chart_runtime.notes,
            &state.chart_runtime.note_time_cache_ns,
            row_index,
            vec![0, 1],
        )];
        state.chart_runtime.row_indices.row_entry_ranges = [(0, 1), (0, 0)];
        state.chart_runtime.row_indices.note_row_entry_indices = vec![0, 0];
        state.chart_runtime.row_indices.judged_row_cursor = [0; MAX_PLAYERS];
        state.clock.song_position.current_music_time_ns = song_time_ns_from_seconds(1.096);
        state.boundary.total_elapsed_in_screen = 12.0;
        state.players_runtime.players[0].stage_life_record.steps_seconds = 0.625;

        state.set_final_note_result(
            0,
            Judgment {
                time_error_ms: -12.0,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(-12.0, 1.0),
                grade: JudgeGrade::Great,
                window: Some(TimingWindow::W3),
                miss_because_held: false,
            },
        );
        state.set_final_note_result(
            1,
            Judgment {
                time_error_ms: 96.0,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(96.0, 1.0),
                grade: JudgeGrade::Decent,
                window: Some(TimingWindow::W4),
                miss_because_held: false,
            },
        );

        assert!(
            state.players_runtime.players[0]
                .offset_indicator_text
                .is_none()
        );
        assert!(state.players_runtime.players[0].error_bar_text.is_none());

        state.finalize_row_judgment(0, row_index, 0, false);

        let offset = state.players_runtime.players[0]
            .offset_indicator_text
            .expect("row-final judgment should drive the offset indicator");
        assert_eq!(offset.started_at, 12.0);
        assert_eq!(offset.offset_ms, 96.0);
        assert_eq!(offset.window, TimingWindow::W4);

        let early_late = state.players_runtime.players[0]
            .error_bar_text
            .expect("row-final judgment should drive the early/late text");
        assert_eq!(early_late.started_at, 12.0);
        assert!(!early_late.early);
        assert_eq!(early_late.offset_ms, 96.0);
        assert!(!early_late.scaled);

        let last = state.players_runtime.players[0]
            .last_judgment
            .as_ref()
            .expect("row-final judgment should update the judgment sprite");
        assert_eq!(last.judgment.grade, JudgeGrade::Decent);
        assert_eq!(last.judgment.time_error_ms, 96.0);
        assert_eq!(
            state.players_runtime.players[0].life_judgment_times.thresholds(),
            [0.625; 3],
        );
        assert_eq!(last.started_at_screen_s, 12.0);
    }

    #[test]
    fn error_bar_text_uses_10ms_blue_fantastic_threshold() {
        let mut p1 = error_bar_profile(GameplayErrorBarOptions {
            mask_bits: GAMEPLAY_ERROR_BAR_TEXT,
            text_threshold_ms: 10,
            show_fa_plus_window: true,
            ..GameplayErrorBarOptions::default()
        });
        p1.fantastic_options.fa_plus_10ms_blue_window = true;
        p1.fantastic_feedback_options.show_fa_plus_window = true;
        p1.fantastic_feedback_options.fa_plus_10ms_blue_window = true;

        let mut state = regression_state_with_profiles([p1, TestProfile::default()]);
        state.boundary.total_elapsed_in_screen = 4.0;

        state.error_bar_register_tap(
            0,
            &Judgment {
                time_error_ms: 8.0,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(8.0, 1.0),
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W0),
                miss_because_held: false,
            },
            1.0,
        );
        assert!(state.players_runtime.players[0].error_bar_text.is_none());

        state.error_bar_register_tap(
            0,
            &Judgment {
                time_error_ms: 12.0,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(12.0, 1.0),
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W0),
                miss_because_held: false,
            },
            1.1,
        );

        let text = state.players_runtime.players[0]
            .error_bar_text
            .expect("12ms should exceed Arrow Cloud's 10ms blue window");
        assert_eq!(text.started_at, 4.0);
        assert!(!text.early);
        assert_eq!(text.offset_ms, 12.0);
        assert!(!text.scaled);
    }

    #[test]
    fn text_error_bar_scalable_mode_surfaces_default_window_fantastics() {
        let p1 = error_bar_profile(GameplayErrorBarOptions {
            mask_bits: GAMEPLAY_ERROR_BAR_TEXT,
            text_scalable: true,
            text_threshold_ms: 10,
            ..GameplayErrorBarOptions::default()
        });

        let mut state = regression_state_with_profiles([p1, TestProfile::default()]);
        state.boundary.total_elapsed_in_screen = 4.0;

        state.error_bar_register_tap(
            0,
            &Judgment {
                time_error_ms: 10.0,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(10.0, 1.0),
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W1),
                miss_because_held: false,
            },
            1.0,
        );
        assert!(
            state.players_runtime.players[0].error_bar_text.is_none(),
            "10ms exactly should remain hidden"
        );

        state.error_bar_register_tap(
            0,
            &Judgment {
                time_error_ms: -10.1,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(-10.1, 1.0),
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W1),
                miss_because_held: false,
            },
            1.1,
        );

        let text = state.players_runtime.players[0]
            .error_bar_text
            .expect(">10ms should show even inside the default Fantastic window");
        assert_eq!(text.started_at, 4.0);
        assert!(text.early);
        assert_eq!(text.offset_ms, 10.1);
        assert!(text.scaled);
        assert_eq!(text.scale_start_ms, 10.0);
    }

    #[test]
    fn text_error_bar_scalable_mode_uses_custom_threshold() {
        let p1 = error_bar_profile(GameplayErrorBarOptions {
            mask_bits: GAMEPLAY_ERROR_BAR_TEXT,
            text_scalable: true,
            text_threshold_ms: 17,
            ..GameplayErrorBarOptions::default()
        });

        let mut state = regression_state_with_profiles([p1, TestProfile::default()]);
        state.boundary.total_elapsed_in_screen = 4.0;

        state.error_bar_register_tap(
            0,
            &Judgment {
                time_error_ms: 16.9,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(16.9, 1.0),
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W1),
                miss_because_held: false,
            },
            1.0,
        );
        assert!(
            state.players_runtime.players[0].error_bar_text.is_none(),
            "custom threshold should hide hits at or below the selected ms value"
        );

        state.error_bar_register_tap(
            0,
            &Judgment {
                time_error_ms: 17.1,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(17.1, 1.0),
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W1),
                miss_because_held: false,
            },
            1.1,
        );

        let text = state.players_runtime.players[0]
            .error_bar_text
            .expect("> custom threshold should show inside the default Fantastic window");
        assert!(!text.early);
        assert_eq!(text.offset_ms, 17.1);
        assert!(text.scaled);
        assert_eq!(text.scale_start_ms, 17.0);
    }

    #[test]
    fn text_error_bar_window_mode_preserves_default_threshold() {
        let p1 = error_bar_profile(GameplayErrorBarOptions {
            mask_bits: GAMEPLAY_ERROR_BAR_TEXT,
            text_threshold_ms: 10,
            ..GameplayErrorBarOptions::default()
        });

        let mut state = regression_state_with_profiles([p1, TestProfile::default()]);
        state.boundary.total_elapsed_in_screen = 4.0;

        state.error_bar_register_tap(
            0,
            &Judgment {
                time_error_ms: 12.0,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(12.0, 1.0),
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W1),
                miss_because_held: false,
            },
            1.0,
        );
        assert!(
            state.players_runtime.players[0].error_bar_text.is_none(),
            "legacy Text mode should keep the active-window threshold"
        );

        state.error_bar_register_tap(
            0,
            &Judgment {
                time_error_ms: 24.0,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(24.0, 1.0),
                grade: JudgeGrade::Excellent,
                window: Some(TimingWindow::W2),
                miss_because_held: false,
            },
            1.1,
        );

        let text = state.players_runtime.players[0]
            .error_bar_text
            .expect("legacy Text mode should still show hits outside the active window");
        assert_eq!(text.started_at, 4.0);
        assert!(!text.early);
        assert_eq!(text.offset_ms, 24.0);
        assert!(!text.scaled);
    }

    #[test]
    fn average_error_bar_can_show_long_term_only() {
        let p1 = error_bar_profile(GameplayErrorBarOptions {
            mask_bits: GAMEPLAY_ERROR_BAR_AVERAGE,
            short_average_enabled: false,
            long_average_enabled: true,
            long_average_threshold_ms: 1,
            long_average_intensity: 1.0,
            long_average_min_samples: 4,
            average_interval_ms: 400,
            ..GameplayErrorBarOptions::default()
        });
        let mut state = regression_state_with_profiles([p1, TestProfile::default()]);
        state.boundary.total_elapsed_in_screen = 4.0;

        for i in 0..4 {
            state.error_bar_register_tap(
                0,
                &Judgment {
                    time_error_ms: 10.0,
                    time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(10.0, 1.0),
                    grade: JudgeGrade::Fantastic,
                    window: Some(TimingWindow::W1),
                    miss_because_held: false,
                },
                i as f32 * 0.1,
            );
        }

        let player = &state.players_runtime.players[0];
        assert!(player.error_bar_avg_bar_started_at.is_none());
        assert!(player.error_bar_avg_ticks.iter().all(Option::is_none));
        assert!(player.error_bar_long_avg_visible);
        let long_tick = player
            .error_bar_long_avg_tick
            .expect("long-only Average should still emit the blue tick");
        assert!((long_tick.offset_s - 0.010).abs() <= 1e-6);
    }

    #[test]
    fn long_error_bar_threshold_accounts_for_intensity() {
        let p1 = error_bar_profile(GameplayErrorBarOptions {
            mask_bits: GAMEPLAY_ERROR_BAR_AVERAGE,
            short_average_enabled: false,
            long_average_enabled: true,
            long_average_threshold_ms: 4,
            long_average_intensity: 2.0,
            long_average_min_samples: 4,
            average_interval_ms: 400,
            ..GameplayErrorBarOptions::default()
        });
        let mut state = regression_state_with_profiles([p1, TestProfile::default()]);
        state.boundary.total_elapsed_in_screen = 4.0;

        for i in 0..4 {
            state.error_bar_register_tap(
                0,
                &Judgment {
                    time_error_ms: 2.5,
                    time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(2.5, 1.0),
                    grade: JudgeGrade::Fantastic,
                    window: Some(TimingWindow::W1),
                    miss_because_held: false,
                },
                i as f32 * 0.1,
            );
        }

        let player = &state.players_runtime.players[0];
        assert!(
            player.error_bar_long_avg_visible,
            "intensity should scale the long-term mean past the threshold"
        );
        let long_tick = player
            .error_bar_long_avg_tick
            .expect("blue long-term tick should be emitted once intensity-scaled");
        assert!((long_tick.offset_s - 0.0025).abs() <= 1e-6);
    }

    #[test]
    fn long_error_bar_stays_hidden_below_intensity_scaled_threshold() {
        let p1 = error_bar_profile(GameplayErrorBarOptions {
            mask_bits: GAMEPLAY_ERROR_BAR_AVERAGE,
            short_average_enabled: false,
            long_average_enabled: true,
            long_average_threshold_ms: 4,
            long_average_intensity: 1.0,
            long_average_min_samples: 4,
            average_interval_ms: 400,
            ..GameplayErrorBarOptions::default()
        });
        let mut state = regression_state_with_profiles([p1, TestProfile::default()]);
        state.boundary.total_elapsed_in_screen = 4.0;

        for i in 0..4 {
            state.error_bar_register_tap(
                0,
                &Judgment {
                    time_error_ms: 2.5,
                    time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(2.5, 1.0),
                    grade: JudgeGrade::Fantastic,
                    window: Some(TimingWindow::W1),
                    miss_because_held: false,
                },
                i as f32 * 0.1,
            );
        }

        assert!(!state.players_runtime.players[0].error_bar_long_avg_visible);
    }

    #[test]
    fn short_average_error_bar_applies_single_sample_correction_after_clamp() {
        let p1 = error_bar_profile(GameplayErrorBarOptions {
            mask_bits: GAMEPLAY_ERROR_BAR_AVERAGE,
            trim: GameplayErrorBarTrim::Off,
            short_average_enabled: true,
            short_average_intensity: 2.0,
            long_average_enabled: false,
            average_interval_ms: 400,
            ..GameplayErrorBarOptions::default()
        });
        let mut state = regression_state_with_profiles([p1, TestProfile::default()]);
        state.boundary.total_elapsed_in_screen = 1.0;
        let max_offset_s = state.timing_runtime.timing_profile.windows_s[4];

        state.error_bar_register_tap(
            0,
            &Judgment {
                time_error_ms: 500.0,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(500.0, 1.0),
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W1),
                miss_because_held: false,
            },
            0.0,
        );

        let tick = state.players_runtime.players[0]
            .error_bar_avg_ticks
            .iter()
            .flatten()
            .next()
            .copied()
            .expect("a single tap should register a short average tick");
        let expected = max_offset_s * 0.75;
        assert!(
            (tick.offset_s - expected).abs() <= 1e-6,
            "single-sample offset {} should equal clamp(offset * intensity) * 0.75 = {}",
            tick.offset_s,
            expected
        );
    }

    #[test]
    fn autosync_rate_correction_eliminates_the_measured_error() {
        for mode in [AutosyncMode::Song, AutosyncMode::Machine] {
            for rate in [0.5, 1.0, 1.5, 2.0] {
                for error_ms in [-10.0, 10.0] {
                    let mut state = regression_state_with_segments(
                        TimingSegments {
                            bpms: vec![(0.0, 120.0)],
                            ..TimingSegments::default()
                        },
                        96,
                    );
                    state.apply_global_offset_delta(-state.global_offset_seconds());
                    state.set_music_rate(rate);
                    state.set_autosync_mode(mode);
                    set_single_judged_tap(&mut state, 0, 48, JudgeGrade::Fantastic, error_ms);
                    state.refresh_timing_after_offset_change();
                    let song_offset = state.song_offset_seconds();
                    let global_offset = state.global_offset_seconds();
                    let error_ns = judgment::judgment_time_error_music_ns_from_ms(error_ms, rate);
                    let event_source_time_ns =
                        state.chart_runtime.note_time_cache_ns[0] + error_ns;

                    // Replay the same physical timing after correction, using the real
                    // mapped-clock and note-cache paths rather than only inspecting
                    // the offset setting. A second batch must remain centered.
                    for batch in 0..2 {
                        for _ in 0..AUTOSYNC_OFFSET_SAMPLE_COUNT {
                            let judgment =
                                autosync_judgment_at_source_time(&mut state, event_source_time_ns);
                            state.chart_runtime.notes[0].result = Some(judgment);
                            state.apply_autosync_for_row_hits(0);
                        }
                        let residual =
                            autosync_judgment_at_source_time(&mut state, event_source_time_ns);
                        assert!(
                            residual.time_error_ms.abs() < 0.001,
                            "mode={mode:?}, rate={rate}, error_ms={error_ms}, batch={batch}, residual_ms={}",
                            residual.time_error_ms,
                        );
                    }

                    let correction = -error_ms / 1000.0;
                    let (song_delta, global_delta) = match mode {
                        AutosyncMode::Song => (correction * rate, 0.0),
                        AutosyncMode::Machine => (0.0, correction),
                        AutosyncMode::Off => unreachable!(),
                    };
                    assert!(
                        (state.song_offset_seconds() - song_offset - song_delta).abs() <= 1e-6,
                        "mode={mode:?}, rate={rate}, error_ms={error_ms}"
                    );
                    assert!(
                        (state.global_offset_seconds() - global_offset - global_delta).abs()
                            <= 1e-6,
                        "mode={mode:?}, rate={rate}, error_ms={error_ms}"
                    );
                    assert_eq!(state.autosync_sample_count(), 0);
                    assert_eq!(state.autosync_standard_deviation(), 0.0);
                }
            }
        }
    }

    fn autosync_judgment_at_source_time(state: &mut State, source_time_ns: SongTimeNs) -> Judgment {
        let rate = state.music_rate();
        let clock = current_song_clock_snapshot(
            GameplayAudioSnapshot {
                stream_clock: GameplayStreamClockSnapshot {
                    music_nanos: source_time_ns,
                    music_seconds_per_second: rate,
                    has_music_mapping: true,
                    valid_at_host_nanos: 1,
                    ..GameplayStreamClockSnapshot::default()
                },
                ..GameplayAudioSnapshot::default()
            },
            rate,
            0.0,
        );
        let event_time_ns = song_clock_music_time_ns(clock, 1);
        let hit = state
            .note_hit_eval(0, state.chart_runtime.note_time_cache_ns[0], event_time_ns)
            .expect("autosync probe stays within the judgment window");
        state.build_final_note_hit_plan(0, hit, rate).judgment
    }

    #[test]
    fn autosync_discards_partial_samples_when_music_rate_changes() {
        for mode in [AutosyncMode::Song, AutosyncMode::Machine] {
            let mut state = regression_state();
            state.set_music_rate(0.5);
            state.set_autosync_mode(mode);
            for _ in 0..AUTOSYNC_OFFSET_SAMPLE_COUNT / 2 {
                state.apply_autosync_offset_correction(song_time_ns_from_seconds(0.010));
            }
            assert_eq!(
                state.autosync_sample_count(),
                AUTOSYNC_OFFSET_SAMPLE_COUNT / 2
            );
            let song_offset = state.song_offset_seconds();
            let global_offset = state.global_offset_seconds();
            assert!(!state.set_music_rate(0.5));
            assert_eq!(
                state.autosync_sample_count(),
                AUTOSYNC_OFFSET_SAMPLE_COUNT / 2
            );

            assert!(state.set_music_rate(2.0));
            assert_eq!(state.autosync_sample_count(), 0);
            for _ in 0..AUTOSYNC_OFFSET_SAMPLE_COUNT - 1 {
                state.apply_autosync_offset_correction(song_time_ns_from_seconds(-0.010));
            }
            assert_eq!(state.song_offset_seconds(), song_offset);
            assert_eq!(state.global_offset_seconds(), global_offset);
            state.apply_autosync_offset_correction(song_time_ns_from_seconds(-0.010));

            let (song_delta, global_delta) = match mode {
                AutosyncMode::Song => (-0.020, 0.0),
                AutosyncMode::Machine => (0.0, -0.010),
                AutosyncMode::Off => unreachable!(),
            };
            assert!((state.song_offset_seconds() - song_offset - song_delta).abs() < 1e-6);
            assert!((state.global_offset_seconds() - global_offset - global_delta).abs() < 1e-6);
        }
    }

    #[test]
    fn autosync_rate_noise_gate() {
        for mode in [AutosyncMode::Song, AutosyncMode::Machine] {
            for rate in [0.5, 1.0, 1.5, 2.0] {
                for spread_ms in [29.0, 30.0, 31.0] {
                    let mut state = regression_state();
                    state.set_music_rate(rate);
                    state.set_autosync_mode(mode);
                    set_single_judged_tap(&mut state, 0, 48, JudgeGrade::Great, 0.0);
                    let song_offset = state.song_offset_seconds();
                    let global_offset = state.global_offset_seconds();

                    for sample in 0..AUTOSYNC_OFFSET_SAMPLE_COUNT {
                        let error_ms = -10.0
                            + if sample % 2 == 0 {
                                spread_ms
                            } else {
                                -spread_ms
                            };
                        let error_ns =
                            judgment::judgment_time_error_music_ns_from_ms(error_ms, rate);
                        let hit = state
                            .note_hit_eval(0, 1_000_000_000, 1_000_000_000 + error_ns)
                            .expect("noise samples are inside the Great window");
                        state.chart_runtime.notes[0].result =
                            Some(state.build_final_note_hit_plan(0, hit, rate).judgment);
                        state.apply_autosync_for_row_hits(0);
                    }

                    // ITGmania accepts only standard deviations strictly below 30 ms.
                    let correction = if spread_ms < 30.0 { 0.010 } else { 0.0 };
                    let (song_delta, global_delta) = match mode {
                        AutosyncMode::Song => (correction * rate, 0.0),
                        AutosyncMode::Machine => (0.0, correction),
                        AutosyncMode::Off => unreachable!(),
                    };
                    assert!(
                        (state.song_offset_seconds() - song_offset - song_delta).abs() <= 1e-6,
                        "mode={mode:?}, rate={rate}, spread_ms={spread_ms}"
                    );
                    assert!(
                        (state.global_offset_seconds() - global_offset - global_delta).abs()
                            <= 1e-6,
                        "mode={mode:?}, rate={rate}, spread_ms={spread_ms}"
                    );
                    assert!(
                        (state.autosync_standard_deviation() - spread_ms / 1000.0).abs() <= 1e-6,
                        "mode={mode:?}, rate={rate}, spread_ms={spread_ms}"
                    );
                    assert_eq!(state.autosync_sample_count(), 0);
                }
            }
        }
    }

    #[test]
    fn hold_judgment_cleanup_uses_screen_time_boundary() {
        let mut state = regression_state();
        state.boundary.total_elapsed_in_screen = 5.0;
        state.display.hold_feedback.set_hold_judgment(
            0,
            Some(HoldJudgmentRenderInfo {
                result: HoldResult::Held,
                started_at_screen_s: 4.201,
                alternate: false,
            }),
        );
        state.tick_visual_effects(0.0);
        assert!(state.display.hold_feedback.hold_judgments[0].is_some());

        state.display.hold_feedback.set_hold_judgment(
            0,
            Some(HoldJudgmentRenderInfo {
                result: HoldResult::Held,
                started_at_screen_s: 4.2,
                alternate: false,
            }),
        );
        state.tick_visual_effects(0.0);
        assert!(state.display.hold_feedback.hold_judgments[0].is_none());
    }

    #[test]
    fn partial_jump_hit_clears_only_its_held_miss_state() {
        let mut state = regression_state();
        let row_index = 48;
        state.chart_runtime.notes = vec![
            test_note(0, row_index, NoteType::Tap),
            test_note(1, row_index, NoteType::Tap),
        ];
        state.chart_runtime.note_time_cache_ns = vec![song_time_ns_from_seconds(1.0); 2];
        state.chart_runtime.row_entries = vec![test_row_entry_with_times(
            &state.chart_runtime.notes,
            &state.chart_runtime.note_time_cache_ns,
            row_index,
            vec![0, 1],
        )];
        state.chart_runtime.row_indices.note_row_entry_indices = vec![0, 0];
        state.chart_runtime.row_indices.row_entry_ranges[0] = (0, 1);
        state.hold_runtime.tap_miss_held_at_note.fill(true);

        state.set_final_note_result(
            0,
            Judgment {
                time_error_ms: 0.0,
                time_error_music_ns: 0,
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W1),
                miss_because_held: false,
            },
        );

        assert!(!state.hold_runtime.tap_miss_held_at_note[0]);
        assert!(state.hold_runtime.tap_miss_held_at_note[1]);
        assert_eq!(
            state.chart_runtime.notes[0]
                .result
                .as_ref()
                .map(|judgment| judgment.grade),
            Some(JudgeGrade::Fantastic)
        );
        assert_eq!(state.stage_jumps_for_player(0), [0, 1]);
        state.set_final_note_result(1, state.chart_runtime.notes[0].result.unwrap());
        state.set_current_music_time_ns(song_time_ns_from_seconds(1.0));
        state.finalize_row_judgment(0, row_index, 0, true);
        assert_eq!(state.stage_jumps_for_player(0), [1, 1]);
        assert_eq!(state.players()[0].combo_runs.as_slice(), &[
            deadsync_rules::combo::ComboRun {
                start_second: 1.0,
                end_second: 1.0,
                count: 2,
                carried: 0,
            },
        ]);
    }

    #[test]
    fn held_miss_feedback_records_column_and_cleans_up() {
        let mut state = regression_state();
        state.boundary.total_elapsed_in_screen = 5.0;
        state.chart_runtime.notes = vec![test_note(2, 48, NoteType::Tap)];
        state.chart_runtime.note_time_cache_ns = vec![song_time_ns_from_seconds(1.0)];
        state.chart_runtime.row_entries = vec![test_row_entry_with_times(
            &state.chart_runtime.notes,
            &state.chart_runtime.note_time_cache_ns,
            48,
            vec![0],
        )];
        state.chart_runtime.row_indices.note_row_entry_indices = vec![0];

        state.set_final_note_result(
            0,
            Judgment {
                time_error_ms: 180.0,
                time_error_music_ns: song_time_ns_from_seconds(0.18),
                grade: JudgeGrade::Miss,
                window: None,
                miss_because_held: true,
            },
        );

        assert!(state.display.hold_feedback.held_miss_judgments[0].is_none());
        assert!(state.display.hold_feedback.held_miss_judgments[1].is_none());
        assert_eq!(
            state.display.hold_feedback.held_miss_judgments[2]
                .as_ref()
                .map(|info| info.started_at_screen_s),
            Some(5.0)
        );

        state.display.hold_feedback.set_held_miss(
            2,
            Some(HeldMissRenderInfo {
                started_at_screen_s: 5.0 - HELD_MISS_TOTAL_DURATION,
            }),
        );
        state.tick_visual_effects(0.0);
        assert!(state.display.hold_feedback.held_miss_judgments[2].is_none());
    }

    #[test]
    fn mine_judgment_feedback_records_result_column_and_time() {
        let mut state = regression_state();
        state.boundary.total_elapsed_in_screen = 9.25;

        state.set_last_mine_judgment(0, 2, MineResult::Avoided);

        let info = state.players_runtime.players[0]
            .last_mine_judgment
            .expect("mine judgment should be recorded");
        assert_eq!(info.result, MineResult::Avoided);
        assert_eq!(info.column, 2);
        assert_eq!(info.started_at_screen_s, 9.25);
    }

    #[test]
    fn course_display_carry_captures_current_life() {
        let mut state = regression_state();
        state.players_runtime.players[0].life = 0.32;

        let carry = state.course_display_carry();

        assert!((carry[0].life - 0.32).abs() <= f32::EPSILON);
    }

    #[test]
    fn course_stage_scores_keep_submission_totals_separate_from_display_totals() {
        let mut state = regression_state();
        state.progress.chart_totals =
            GameplayChartTotalsState::new([10, 10], [1, 1], [0, 0], [0, 0], [0, 0], [0, 0]);
        state.progress.course_display = GameplayCourseDisplayState::new(
            Some([
                CourseDisplayCarry {
                    scoring_counts: [3, 0, 0, 0, 0, 0],
                    window_counts: WindowCounts {
                        w0: 3,
                        ..WindowCounts::default()
                    },
                    window_counts_10ms_blue: WindowCounts {
                        w0: 3,
                        ..WindowCounts::default()
                    },
                    ..CourseDisplayCarry::default()
                },
                CourseDisplayCarry::default(),
            ]),
            Some([
                CourseDisplayTotals {
                    possible_grade_points: 100,
                    total_steps: 10,
                    ..CourseDisplayTotals::default()
                },
                CourseDisplayTotals::default(),
            ]),
            None,
        );
        state.players_runtime.players[0].scoring_counts = [1, 0, 0, 0, 0, 0];
        state.set_live_window_counts(
            0,
            WindowCounts {
                w0: 1,
                ..WindowCounts::default()
            },
            WindowCounts {
                w0: 1,
                ..WindowCounts::default()
            },
            WindowCounts::default(),
        );

        assert_eq!(state.stage_totals_for_player(0).total_steps, 1);
        assert_eq!(state.display_totals_for_player(0).total_steps, 10);
        assert!((state.stage_itg_score_percent(0) - 0.5).abs() <= f64::EPSILON);
        assert!((state.display_itg_score_percent(0) - 0.2).abs() <= f64::EPSILON);
        assert_eq!(state.stage_scored_ex_score_data(0).counts.w0, 1);
        assert_eq!(
            state
                .display_scored_ex_score_data(0, state.player_blue_window_ms(0))
                .counts
                .w0,
            4
        );
    }

    #[test]
    fn post_fail_pass_option_keeps_individual_score_accounting_live() {
        let mut state = regression_state();
        let player = &mut state.players_runtime.players[0];
        player.life = 0.0;
        player.is_failing = true;
        player.fail_time = Some(3.0);
        player.course_submit_life = Some(deadsync_rules::life::LifeMeter::course_submit_start());
        player.failed_ex_score_inputs = Some(ExScoreInputs::default());
        state.set_live_window_counts(
            0,
            WindowCounts {
                w0: 1,
                ..WindowCounts::default()
            },
            WindowCounts {
                w0: 1,
                ..WindowCounts::default()
            },
            WindowCounts::default(),
        );

        assert!(state.player_is_dead(0));
        assert!(state.player_score_is_blocked(0));
        assert_eq!(state.stage_scored_ex_score_data(0).counts.w0, 0);

        state.setup.include_post_fail_passes = true;

        assert!(state.player_is_dead(0));
        assert!(!state.player_score_is_blocked(0));
        assert_eq!(state.stage_scored_ex_score_data(0).counts.w0, 1);
        let outcome = state.individual_song_outcome(0);
        assert!(!outcome.is_failing);
        assert_eq!(outcome.fail_time, None);
    }

    #[test]
    fn autoplay_rows_do_not_record_ex_counts() {
        let mut state = regression_state();
        let row_index = 48usize;
        state.chart_runtime.notes = vec![test_note(0, row_index, NoteType::Tap)];
        state.chart_runtime.note_time_cache_ns = vec![song_time_ns_from_seconds(1.0)];
        state.chart_runtime.row_entries = vec![test_row_entry_with_times(
            &state.chart_runtime.notes,
            &state.chart_runtime.note_time_cache_ns,
            row_index,
            vec![0],
        )];
        state.chart_runtime.row_indices.row_entry_ranges = [(0, 1), (0, 0)];
        state.chart_runtime.row_indices.note_row_entry_indices = vec![0];
        state.progress.stage.autoplay_enabled = true;

        state.set_final_note_result(
            0,
            Judgment {
                time_error_ms: 0.0,
                time_error_music_ns: 0,
                grade: JudgeGrade::Fantastic,
                window: Some(TimingWindow::W0),
                miss_because_held: false,
            },
        );
        state.finalize_row_judgment(0, row_index, 0, false);

        assert_eq!(state.live_window_counts(0).w0, 0);
        let blue_window_ms = state.player_blue_window_ms(0);
        assert_eq!(state.display_ex_score_percent(0, blue_window_ms), 0.0);
        assert_eq!(state.display_itg_score_percent(0), 0.0);
        assert_eq!(state.players_runtime.players[0].current_possible_points, 0);
        assert!(state.players_runtime.players[0].last_judgment.is_some());
    }

    #[test]
    fn native_dance_progress() {
        // ITGmania ScoreKeeperNormal counts score progress per row even after
        // failure. Neither weighted judgments nor frozen score counts suffice.
        let timing = TimingSegments {
            combos: vec![ComboSegment { beat: 0.0, combo: 3, miss_combo: 2 }],
            ..TimingSegments::default()
        };
        let mut state = regression_state_with_segments(timing, 144);
        let rows = [0, 48, 96, 144];
        state.chart_runtime.notes = vec![
            note_with_judgment(0, rows[0], NoteType::Tap, JudgeGrade::Miss, 0.0),
            note_with_judgment(0, rows[1], NoteType::Tap, JudgeGrade::Miss, 0.0),
            note_with_judgment(0, rows[2], NoteType::Tap, JudgeGrade::Fantastic, 0.0),
            note_with_judgment(1, rows[2], NoteType::Tap, JudgeGrade::Fantastic, 0.0),
            note_with_judgment(0, rows[3], NoteType::Tap, JudgeGrade::Miss, 0.0),
        ];
        state.chart_runtime.note_time_cache_ns = [1.0, 2.0, 3.0, 3.0, 4.0]
            .map(song_time_ns_from_seconds).to_vec();
        state.chart_runtime.row_entries = [vec![0], vec![1], vec![2, 3], vec![4]]
            .into_iter().enumerate().map(|(ix, indices)| {
                test_row_entry_with_times(&state.chart_runtime.notes,
                    &state.chart_runtime.note_time_cache_ns, rows[ix], indices)
            }).collect();
        state.finalize_row_judgment(0, rows[0], 0, false);
        state.finalize_row_judgment(0, rows[1], 1, false);
        assert_eq!(state.players_runtime.players[0].current_possible_points, 10);
        assert_eq!(state.players_runtime.players[0].earned_grade_points, -24);
        assert!(state.force_fail_player(0));
        state.finalize_row_judgment(0, rows[2], 2, false);
        state.finalize_row_judgment(0, rows[3], 3, false);
        let player = &state.players_runtime.players[0];
        assert_eq!(player.current_possible_points, 20);
        assert_eq!(player.earned_grade_points, -24);
        assert_eq!(player.scoring_counts[judgment::judge_grade_ix(JudgeGrade::Miss)], 2);
        assert_eq!(player.judgment_counts[judgment::judge_grade_ix(JudgeGrade::Miss)], 6);
        assert_eq!(player.judgment_counts[judgment::judge_grade_ix(JudgeGrade::Fantastic)], 3);
        assert_eq!(state.stage_itg_score_inputs(0).expect("active player").current_possible_points, 20);
        reset_player_runtime_for_practice(&mut state.players_runtime.players[0], 0.0);
        assert_eq!(state.players_runtime.players[0].current_possible_points, 0);
    }

    #[test]
    fn cancelled_failed_stage_is_not_finalized() {
        let mut state = regression_state();
        assert!(!state.should_finalize_stage_result());
        state.force_fail_player(0);
        assert!(state.all_joined_players_failed());
        assert!(state.should_finalize_stage_result());

        state.begin_exit_transition(ExitTransitionKind::Cancel);
        assert!(!state.should_finalize_stage_result());
        state.progress.stage.song_completed_naturally = true;
        assert!(!state.should_finalize_stage_result());

        state
            .control
            .exit_input
            .exit_transition
            .as_mut()
            .unwrap()
            .started_at = Instant::now() - std::time::Duration::from_secs(2);
        assert_eq!(
            state.update_exit_transition(0.0),
            Some(GameplayAction::NavigateNoFade(GameplayExit::Cancel))
        );
        assert!(state.control.exit_input.exit_transition.is_none());
        assert!(!state.should_finalize_stage_result());

        let mut completed = regression_state();
        completed.progress.stage.song_completed_naturally = true;
        assert!(completed.should_finalize_stage_result());
    }

    #[test]
    fn begin_restart_exit_arms_cancel_transition_like_back_out() {
        let mut state = regression_state();
        assert!(state.control.exit_input.exit_transition.is_none());

        state.begin_restart_exit();

        let exit = state
            .control
            .exit_input
            .exit_transition
            .expect("begin_restart_exit should arm an exit_transition");
        assert_eq!(
            exit.kind,
            ExitTransitionKind::Cancel,
            "restart should reuse the fast Cancel out-fade for SL/zmod parity"
        );
        assert_eq!(
            state.drain_audio_commands().collect::<Vec<_>>(),
            vec![GameplayAudioCommand::StopMusic]
        );
    }

    #[test]
    fn gameplay_menu_input_uses_p2_buttons_for_double_p2() {
        let mut state = regression_state_with_session(GameplaySession {
            play_style: GameplayInputPlayStyle::Double,
            player_side: GameplayInputPlayerSide::P2,
            joined_sides: [false, true],
            ..GameplaySession::default()
        });

        handle_core_input(&mut state, &test_input_event(VirtualAction::p1_start));
        assert_eq!(state.control.exit_input.hold_to_exit_key, None);

        handle_core_input(&mut state, &test_input_event(VirtualAction::p2_start));
        assert_eq!(
            state.control.exit_input.hold_to_exit_key,
            Some(HoldToExitKey::Start)
        );
        assert!(state.control.exit_input.hold_to_exit_start.is_some());
    }

    #[test]
    fn gameplay_menu_input_uses_p2_buttons_for_versus() {
        let session = GameplaySession {
            play_style: GameplayInputPlayStyle::Versus,
            player_side: GameplayInputPlayerSide::P1,
            joined_sides: [true, true],
            ..GameplaySession::default()
        };

        let mut start_state = regression_state_with_session(session.clone());
        assert_eq!(start_state.setup.num_players, 2);
        handle_core_input(&mut start_state, &test_input_event(VirtualAction::p2_start));
        assert_eq!(
            start_state.control.exit_input.hold_to_exit_key,
            Some(HoldToExitKey::Start)
        );
        assert!(start_state.control.exit_input.hold_to_exit_start.is_some());

        let mut back_state = regression_state_with_session(session);
        assert_eq!(back_state.setup.num_players, 2);
        handle_core_input(&mut back_state, &test_input_event(VirtualAction::p2_back));
        assert_eq!(
            back_state.control.exit_input.hold_to_exit_key,
            Some(HoldToExitKey::Back)
        );
        assert!(back_state.control.exit_input.hold_to_exit_start.is_some());
    }

    #[test]
    fn gameplay_init_uses_p2_modifiers_for_double_p2() {
        let p1 = TestProfile {
            noteskin_name: "p1-runtime",
            mini_percent: 11.0,
            turn_option: GameplayTurnOption::Mirror,
            ..TestProfile::default()
        };
        let p2 = TestProfile {
            noteskin_name: "p2-runtime",
            mini_percent: 22.0,
            turn_option: GameplayTurnOption::Left,
            ..TestProfile::default()
        };
        let state = regression_state_with_session_profiles_and_scroll(
            GameplaySession {
                play_style: GameplayInputPlayStyle::Double,
                player_side: GameplayInputPlayerSide::P2,
                joined_sides: [false, true],
                ..GameplaySession::default()
            },
            GameplayConfig::default(),
            [p1, p2],
            [
                ScrollSpeedSetting::XMod(1.5),
                ScrollSpeedSetting::CMod(777.0),
            ],
        );

        assert_eq!(state.setup.num_players, 1);
        assert_eq!(
            state.scroll_speed_for_player(0),
            ScrollSpeedSetting::CMod(777.0)
        );
        assert_eq!(
            state.profiles_runtime.profiles[0].noteskin_name,
            "p2-runtime"
        );
        assert_eq!(state.profiles_runtime.profiles[0].mini_percent, 22.0);
        assert_eq!(
            state.profiles_runtime.profiles[0].turn_option,
            GameplayTurnOption::Left
        );
        assert_eq!(state.display.player_color_index, 3);
    }

    #[test]
    fn gameplay_lane_input_keeps_back_hold_active() {
        let mut state = regression_state_with_session(GameplaySession {
            play_style: GameplayInputPlayStyle::Single,
            player_side: GameplayInputPlayerSide::P1,
            joined_sides: [true, false],
            ..GameplaySession::default()
        });

        handle_core_input(&mut state, &test_input_event(VirtualAction::p1_back));
        let hold_start = state.control.exit_input.hold_to_exit_start;

        handle_core_input(
            &mut state,
            &test_input_event_with_source(VirtualAction::p1_left, true, InputSource::Gamepad),
        );
        handle_core_input(
            &mut state,
            &test_input_event_with_source(VirtualAction::p1_left, false, InputSource::Gamepad),
        );

        assert_eq!(
            state.control.exit_input.hold_to_exit_key,
            Some(HoldToExitKey::Back)
        );
        assert_eq!(state.control.exit_input.hold_to_exit_start, hold_start);
        assert_eq!(state.control.exit_input.hold_to_exit_aborted_at, None);
    }

    #[test]
    fn delayed_back_false_exits_song_on_first_press() {
        let mut config = GameplayConfig::default();
        config.delayed_back = false;
        let mut state =
            regression_state_with_session_and_config(GameplaySession::default(), config);

        handle_core_input(&mut state, &test_input_event(VirtualAction::p1_back));

        let exit = state.control.exit_input.exit_transition;
        assert!(
            exit.is_some(),
            "exit_transition should be armed immediately when delayed_back is false"
        );
        assert_eq!(
            exit.unwrap().kind,
            ExitTransitionKind::Cancel,
            "BACK should trigger a Cancel exit transition"
        );
        assert_eq!(
            state.control.exit_input.hold_to_exit_key, None,
            "hold_to_exit_key should remain unset in instant-back mode"
        );
    }

    #[test]
    fn delayed_back_true_preserves_hold_arming() {
        let mut config = GameplayConfig::default();
        config.delayed_back = true;
        let mut state =
            regression_state_with_session_and_config(GameplaySession::default(), config);

        handle_core_input(&mut state, &test_input_event(VirtualAction::p1_back));

        assert_eq!(
            state.control.exit_input.hold_to_exit_key,
            Some(HoldToExitKey::Back)
        );
        assert!(state.control.exit_input.hold_to_exit_start.is_some());
        assert!(
            state.control.exit_input.exit_transition.is_none(),
            "exit_transition should not fire until the hold elapses"
        );
    }

    #[test]
    fn begin_restart_exit_is_idempotent_when_already_exiting() {
        let mut state = regression_state();

        state.begin_exit_transition(ExitTransitionKind::Out);
        let original = state
            .control
            .exit_input
            .exit_transition
            .expect("primed exit");

        state.begin_restart_exit();
        let after = state
            .control
            .exit_input
            .exit_transition
            .expect("still exiting");
        assert_eq!(
            after.kind, original.kind,
            "begin_restart_exit must not overwrite an in-flight exit transition"
        );
    }

    #[test]
    fn positive_song_offset_delta_moves_notes_earlier_like_global_offset() {
        let mut song_state = regression_state();
        let mut global_state = regression_state();

        let song_offset_before = song_state.song_offset_seconds();
        let global_offset_before = global_state.global_offset_seconds();
        let song_before = song_state.chart_runtime.note_time_cache_ns[0];
        let global_before = global_state.chart_runtime.note_time_cache_ns[0];

        assert!(song_state.apply_song_offset_delta(0.010));
        assert!(global_state.apply_global_offset_delta(0.010));

        let song_after = song_state.chart_runtime.note_time_cache_ns[0];
        let global_after = global_state.chart_runtime.note_time_cache_ns[0];
        let expected_delta_ns = song_time_ns_from_seconds(0.010);
        let song_delta_ns = song_before - song_after;
        let global_delta_ns = global_before - global_after;

        assert!((song_state.song_offset_seconds() - (song_offset_before + 0.010)).abs() <= 1e-6);
        assert!(
            (global_state.global_offset_seconds() - (global_offset_before + 0.010)).abs() <= 1e-6
        );
        assert!((song_delta_ns - expected_delta_ns).abs() <= 1);
        assert!((global_delta_ns - expected_delta_ns).abs() <= 1);
        assert!((song_delta_ns - global_delta_ns).abs() <= 1);
    }

    #[test]
    fn global_offset_delta_preserves_player_shift() {
        let mut state = regression_state();
        let shift = 0.015_f32;

        state
            .clock
            .offsets
            .set_player_global_offset_shift_seconds(0, shift);
        let effective_offset = state
            .clock
            .offsets
            .effective_player_global_offset_seconds(0);
        Arc::make_mut(&mut state.timing_runtime.timing_players[0])
            .set_global_offset_seconds(effective_offset);
        state.refresh_timing_after_offset_change();

        let machine_before = state.global_offset_seconds();
        let effective_before = state.effective_player_global_offset_seconds(0);
        let note_before = state.chart_runtime.note_time_cache_ns[0];

        assert!((effective_before - (machine_before + shift)).abs() <= 1e-6);
        assert!(state.apply_global_offset_delta(0.010));

        let effective_after = state.effective_player_global_offset_seconds(0);
        let note_after = state.chart_runtime.note_time_cache_ns[0];

        assert!((state.global_offset_seconds() - (machine_before + 0.010)).abs() <= 1e-6);
        assert!((effective_after - (state.global_offset_seconds() + shift)).abs() <= 1e-6);
        assert_eq!(note_before - note_after, song_time_ns_from_seconds(0.010));
        assert_eq!(
            state.notefield_search_beat(0).to_bits(),
            state.timing_runtime.timing_players[0]
                .get_beat_for_time_ns(state.current_music_time_ns())
                .to_bits(),
        );
    }

    #[test]
    fn synced_raw_modifier_makes_first_offset_key_use_global_offset() {
        let mut state = regression_state();

        let song_before = state.song_offset_seconds();
        let global_before = state.global_offset_seconds();

        state.set_raw_modifier_state(true, false);
        let _ = state.handle_queued_raw_key_input(
            GameplayRawKeyInput::OffsetAdjust(GameplayOffsetAdjustKey::Increase),
            None,
            true,
            Instant::now(),
            0.0,
            true,
        );

        assert!((state.song_offset_seconds() - song_before).abs() <= 1e-6);
        assert!(
            (state.global_offset_seconds() - (global_before + OFFSET_ADJUST_STEP_SECONDS)).abs()
                <= 1e-6
        );
    }

    #[test]
    fn timing_tick_key_queues_session_command() {
        let mut state = regression_state();

        let action = state.handle_queued_raw_key_input(
            GameplayRawKeyInput::TimingTick,
            None,
            true,
            Instant::now(),
            0.0,
            true,
        );

        assert!(matches!(action, RawKeyAction::None));
        assert_eq!(state.timing_tick_status_line(), Some("Assist Tick"));
        assert_eq!(
            state.drain_session_commands().collect::<Vec<_>>(),
            vec![GameplaySessionCommand::SetTimingTickMode(
                GameplayTimingTickMode::Assist
            )]
        );
    }

    #[test]
    fn step_callback_reports_ghost_presses_without_release_or_explosion_messages() {
        let mut state = regression_state();
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed = Arc::clone(&calls);
        state.step_callback = Some(Box::new(move |_, column| observed.lock().unwrap().push(column)));
        assert!(!state.judge_a_tap(0, -10_000_000_000));
        assert_eq!(*calls.lock().unwrap(), [0], "ghost presses are still Player::Step calls");
        let _ = state.judge_a_lift(0, -10_000_000_000);
        state.spawn_tap_explosion_for_grade(1, JudgeGrade::Great, false);
        assert_eq!(*calls.lock().unwrap(), [0], "releases and feedback do not synthesize presses");
    }

    #[test]
    fn note_field_tap_callback_runs_before_mask_and_each_ghost() {
        let profile = TestProfile {
            tap_explosion_options: TapExplosionOptions {
                great: false,
                ..all_tap_explosion_options()
            },
            ..TestProfile::default()
        };
        let mut state = regression_state_with_profiles(std::array::from_fn(|_| profile.clone()));
        enable_tap_explosion_durations(&mut state);
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed = Arc::clone(&calls);
        state.note_field_tap_callback = Some(Box::new(move |game, tap| {
            assert!(game.display.visual_feedback.tap_explosions[1].is_none());
            observed.lock().unwrap().push((tap, game.boundary.total_elapsed_in_screen));
            GameplayNoteFieldTap { column: 3, score: "W1", bright: true, ..tap }
        }));
        for seconds in [1.0, 1.01] {
            state.boundary.total_elapsed_in_screen = seconds;
            state.spawn_tap_explosion_for_grade(1, JudgeGrade::Great, false);
            assert_eq!(calls.lock().unwrap().len(), if seconds == 1.0 { 1 } else { 2 });
            let ghost = state.display.visual_feedback.tap_explosions[3].as_ref().unwrap();
            assert_eq!(ghost.window, "W1");
            assert!(ghost.bright);
        }
        let calls = calls.lock().unwrap();
        assert_eq!(calls[0], (GameplayNoteFieldTap { player: 0, column: 1, score: "W3", bright: false }, 1.0));
        assert_eq!(calls[1].1, 1.01);
    }

    #[test]
    fn note_field_mine_callback_changes_ghost_without_suppressing_hit_sound() {
        let mut state = regression_state();
        state.setup.config.mine_hit_sound = true;
        state.drain_audio_commands().for_each(drop);
        state.note_field_tap_callback = Some(Box::new(|_, tap| {
            assert_eq!(tap.score, "HitMine");
            assert_eq!(tap.column, 1);
            GameplayNoteFieldTap { score: "None", ..tap }
        }));
        state.trigger_mine_explosion(1);
        assert!(state.display.visual_feedback.mine_explosions[1].is_none());
        assert_eq!(state.drain_audio_commands().collect::<Vec<_>>(),
            vec![GameplayAudioCommand::PlayPreloadedMineSfx {
                path: "assets/sounds/boom.ogg",
                player: 0,
                two_players: false,
            }]);
    }

    #[test]
    fn two_player_mine_audio_routes_to_each_players_panned_voice() {
        let mut state = regression_state();
        state.setup.num_players = 2;
        state.setup.config.mine_hit_sound = true;
        state.drain_audio_commands().for_each(drop);
        state.trigger_mine_explosion(0);
        state.trigger_mine_explosion(1);
        state.trigger_mine_explosion(state.setup.cols_per_player);
        assert_eq!(
            state.drain_audio_commands().collect::<Vec<_>>(),
            vec![
                GameplayAudioCommand::PlayPreloadedMineSfx {
                    path: "assets/sounds/boom.ogg",
                    player: 0,
                    two_players: true,
                },
                GameplayAudioCommand::PlayPreloadedMineSfx {
                    path: "assets/sounds/boom.ogg",
                    player: 1,
                    two_players: true,
                },
            ],
        );
    }

    #[test]
    fn tap_explosion_mask_disables_selected_tap_window() {
        let column = 1usize;
        let enabled_profile = TestProfile {
            tap_explosion_options: all_tap_explosion_options(),
            ..TestProfile::default()
        };
        let mut enabled =
            regression_state_with_profiles(std::array::from_fn(|_| enabled_profile.clone()));
        enable_tap_explosion_durations(&mut enabled);
        enabled.spawn_tap_explosion_for_grade(column, JudgeGrade::Great, false);
        assert!(enabled.display.visual_feedback.tap_explosions[column].is_some());

        let disabled_profile = TestProfile {
            tap_explosion_options: TapExplosionOptions {
                great: false,
                ..all_tap_explosion_options()
            },
            ..TestProfile::default()
        };
        let mut disabled =
            regression_state_with_profiles(std::array::from_fn(|_| disabled_profile.clone()));
        enable_tap_explosion_durations(&mut disabled);
        disabled.spawn_tap_explosion_for_grade(column, JudgeGrade::Great, false);
        assert!(disabled.display.visual_feedback.tap_explosions[column].is_none());
    }

    #[test]
    fn column_flash_mask_gates_completed_row_flash() {
        let row_index = 48usize;
        let column = 1usize;
        let build_state = |options| {
            let profile = TestProfile {
                column_flash_options: options,
                ..TestProfile::default()
            };
            let mut state =
                regression_state_with_profiles(std::array::from_fn(|_| profile.clone()));
            set_single_judged_tap(&mut state, column, row_index, JudgeGrade::Great, 0.0);
            state
        };

        let mut disabled = build_state(ColumnFlashOptions {
            enabled: true,
            excellent: true,
            ..ColumnFlashOptions::default()
        });
        disabled.trigger_completed_row_tap_explosions(0, 0);
        assert!(disabled.display.visual_feedback.column_flashes[column].is_none());
        let judged = disabled.display.visual_feedback.last_tap_judgments[column]
            .expect("masked column flash should still record the ungated tap judgment");
        assert_eq!(judged.grade, JudgeGrade::Great);

        let mut enabled = build_state(ColumnFlashOptions {
            enabled: true,
            great: true,
            ..ColumnFlashOptions::default()
        });
        enabled.trigger_completed_row_tap_explosions(0, 0);
        let flash = enabled.display.visual_feedback.column_flashes[column]
            .expect("Great should trigger column flash");
        assert_eq!(flash.grade, JudgeGrade::Great);
    }

    #[test]
    fn mine_hit_records_screen_time_and_refreshes_on_rehit() {
        let column = 1usize;
        let mut state = regression_state();
        state.setup.config.mine_hit_sound = false;

        state.boundary.total_elapsed_in_screen = 1.0;
        state.trigger_mine_explosion(column);
        let first = state.display.visual_feedback.mine_explosions[column]
            .as_ref()
            .expect("mine hit should set an explosion");
        assert_eq!(first.started_at_screen_s, 1.0);

        state.boundary.total_elapsed_in_screen = 1.5;
        state.trigger_mine_explosion(column);
        let second = state.display.visual_feedback.mine_explosions[column]
            .as_ref()
            .expect("re-hit should keep an explosion");
        assert_eq!(second.started_at_screen_s, 1.5);
    }

    fn fantastic_row_state(
        options: ColumnFlashOptions,
        time_error_ms: f32,
        window: TimingWindow,
    ) -> (State, usize, usize) {
        let row_index = 48usize;
        let column = 1usize;
        let profile = TestProfile {
            column_flash_options: options,
            fantastic_feedback_options: FantasticFeedbackOptions {
                show_fa_plus_window: true,
                ..FantasticFeedbackOptions::default()
            },
            ..TestProfile::default()
        };
        let mut state = regression_state_with_profiles(std::array::from_fn(|_| profile.clone()));
        set_single_judged_tap(
            &mut state,
            column,
            row_index,
            JudgeGrade::Fantastic,
            time_error_ms,
        );
        state.chart_runtime.notes[0]
            .result
            .as_mut()
            .expect("test note should carry a judgment")
            .window = Some(window);
        (state, row_index, column)
    }

    #[test]
    fn white_fantastic_column_flash_uses_only_white_mask() {
        let (mut disabled, _row_index, column) = fantastic_row_state(
            ColumnFlashOptions {
                enabled: true,
                blue_fantastic: true,
                ..ColumnFlashOptions::default()
            },
            18.0,
            TimingWindow::W1,
        );
        disabled.trigger_completed_row_tap_explosions(0, 0);
        assert!(disabled.display.visual_feedback.column_flashes[column].is_none());

        let (mut enabled, _row_index, column) = fantastic_row_state(
            ColumnFlashOptions {
                enabled: true,
                white_fantastic: true,
                ..ColumnFlashOptions::default()
            },
            18.0,
            TimingWindow::W1,
        );
        enabled.trigger_completed_row_tap_explosions(0, 0);
        let flash = enabled.display.visual_feedback.column_flashes[column]
            .expect("white Fantastic should flash");
        assert_eq!(flash.grade, JudgeGrade::Fantastic);
        assert!(!flash.blue_fantastic);
    }

    #[test]
    fn blue_fantastic_column_flash_uses_only_blue_mask() {
        let (mut disabled, _row_index, column) = fantastic_row_state(
            ColumnFlashOptions {
                enabled: true,
                white_fantastic: true,
                ..ColumnFlashOptions::default()
            },
            4.0,
            TimingWindow::W0,
        );
        disabled.trigger_completed_row_tap_explosions(0, 0);
        assert!(disabled.display.visual_feedback.column_flashes[column].is_none());

        let (mut enabled, _row_index, column) = fantastic_row_state(
            ColumnFlashOptions {
                enabled: true,
                blue_fantastic: true,
                ..ColumnFlashOptions::default()
            },
            4.0,
            TimingWindow::W0,
        );
        enabled.trigger_completed_row_tap_explosions(0, 0);
        let flash = enabled.display.visual_feedback.column_flashes[column]
            .expect("blue Fantastic should flash");
        assert_eq!(flash.grade, JudgeGrade::Fantastic);
        assert!(flash.blue_fantastic);
    }

    #[test]
    fn early_dw_column_flash_hide_is_independent_from_notefield_flash() {
        let column = 1usize;
        let judgment = Judgment {
            time_error_ms: -120.0,
            time_error_music_ns: song_time_ns_from_seconds(-0.12),
            grade: JudgeGrade::Decent,
            window: Some(TimingWindow::W4),
            miss_because_held: false,
        };
        let profile = TestProfile {
            column_flash_options: ColumnFlashOptions {
                enabled: true,
                decent: true,
                ..ColumnFlashOptions::default()
            },
            tap_explosion_options: all_tap_explosion_options(),
            ..TestProfile::default()
        };
        let build_state = || {
            let mut state =
                regression_state_with_profiles(std::array::from_fn(|_| profile.clone()));
            enable_tap_explosion_durations(&mut state);
            state
        };

        let mut hide_notefield = build_state();
        hide_notefield.render_provisional_early_rescore_feedback(
            0, column, &judgment, 1.0, true, true, false,
        );
        assert!(hide_notefield.display.visual_feedback.tap_explosions[column].is_none());
        assert!(hide_notefield.display.visual_feedback.column_flashes[column].is_some());

        let mut hide_column = build_state();
        hide_column.render_provisional_early_rescore_feedback(
            0, column, &judgment, 1.0, true, false, true,
        );
        assert!(hide_column.display.visual_feedback.tap_explosions[column].is_some());
        assert!(hide_column.display.visual_feedback.column_flashes[column].is_none());
    }

    #[test]
    fn tap_explosion_mask_disables_held_success_flash() {
        let column = 1usize;
        let enabled_profile = TestProfile {
            tap_explosion_options: all_tap_explosion_options(),
            ..TestProfile::default()
        };
        let mut enabled =
            regression_state_with_profiles(std::array::from_fn(|_| enabled_profile.clone()));
        enable_tap_explosion_durations(&mut enabled);
        enabled.trigger_hold_explosion(column);
        assert!(enabled.display.visual_feedback.tap_explosions[column].is_some());

        let disabled_profile = TestProfile {
            tap_explosion_options: TapExplosionOptions {
                held: false,
                ..all_tap_explosion_options()
            },
            ..TestProfile::default()
        };
        let mut disabled =
            regression_state_with_profiles(std::array::from_fn(|_| disabled_profile.clone()));
        enable_tap_explosion_durations(&mut disabled);
        disabled.trigger_hold_explosion(column);
        assert!(disabled.display.visual_feedback.tap_explosions[column].is_none());
    }

    #[test]
    fn white_fantastic_row_uses_bright_tap_explosion() {
        let profile = TestProfile {
            tap_explosion_options: all_tap_explosion_options(),
            fantastic_feedback_options: FantasticFeedbackOptions {
                show_fa_plus_window: true,
                ..FantasticFeedbackOptions::default()
            },
            ..TestProfile::default()
        };
        let mut state = regression_state_with_profiles(std::array::from_fn(|_| profile.clone()));
        enable_tap_explosion_durations(&mut state);
        let row_index = 48usize;
        let column = 1usize;
        set_single_judged_tap(&mut state, column, row_index, JudgeGrade::Fantastic, 18.0);
        state.chart_runtime.notes[0].result.as_mut().unwrap().window = Some(TimingWindow::W1);

        state.trigger_completed_row_tap_explosions(0, 0);

        let active = state.display.visual_feedback.tap_explosions[column]
            .expect("white Fantastic should flash");
        assert_eq!(active.window, "W1");
        assert!(active.bright);
    }

    #[test]
    fn blue_fantastic_row_uses_dim_tap_explosion() {
        let profile = TestProfile {
            tap_explosion_options: all_tap_explosion_options(),
            fantastic_feedback_options: FantasticFeedbackOptions {
                show_fa_plus_window: true,
                ..FantasticFeedbackOptions::default()
            },
            ..TestProfile::default()
        };
        let mut state = regression_state_with_profiles(std::array::from_fn(|_| profile.clone()));
        enable_tap_explosion_durations(&mut state);
        let row_index = 48usize;
        let column = 1usize;
        set_single_judged_tap(&mut state, column, row_index, JudgeGrade::Fantastic, 4.0);
        state.chart_runtime.notes[0].result.as_mut().unwrap().window = Some(TimingWindow::W0);

        state.trigger_completed_row_tap_explosions(0, 0);

        let active = state.display.visual_feedback.tap_explosions[column]
            .expect("blue Fantastic should flash");
        assert_eq!(active.window, "W1");
        assert!(!active.bright);
    }

    #[test]
    fn ten_ms_blue_window_uses_bright_tap_explosion_above_10ms() {
        let profile = TestProfile {
            fantastic_feedback_options: FantasticFeedbackOptions {
                show_fa_plus_window: true,
                fa_plus_10ms_blue_window: true,
                ..FantasticFeedbackOptions::default()
            },
            ..TestProfile::default()
        };
        let state = regression_state_with_profiles(std::array::from_fn(|_| profile.clone()));
        let judgment = Judgment {
            time_error_ms: 12.0,
            time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(12.0, 1.0),
            grade: JudgeGrade::Fantastic,
            window: Some(TimingWindow::W0),
            miss_because_held: false,
        };

        assert!(state.tap_judgment_uses_bright_explosion(0, &judgment));
    }

    #[test]
    fn split_15_10ms_keeps_dim_tap_explosion_above_10ms() {
        let profile = TestProfile {
            fantastic_feedback_options: FantasticFeedbackOptions {
                show_fa_plus_window: true,
                fa_plus_10ms_blue_window: true,
                split_15_10ms: true,
                ..FantasticFeedbackOptions::default()
            },
            ..TestProfile::default()
        };
        let state = regression_state_with_profiles(std::array::from_fn(|_| profile.clone()));
        let judgment = Judgment {
            time_error_ms: 12.0,
            time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(12.0, 1.0),
            grade: JudgeGrade::Fantastic,
            window: Some(TimingWindow::W0),
            miss_because_held: false,
        };

        assert!(!state.tap_judgment_uses_bright_explosion(0, &judgment));
    }

    #[test]
    fn synthetic_receptor_lift_overlaps_tap_explosion() {
        let profile = TestProfile {
            tap_explosion_options: all_tap_explosion_options(),
            ..TestProfile::default()
        };
        let mut state = regression_state_with_profiles(std::array::from_fn(|_| profile.clone()));
        let column = 0usize;
        state.display.noteskin_effects.set_receptor_glow_behavior(
            0,
            GameplayReceptorGlowBehavior {
                press_duration: 0.2,
                lift_finishes_press: true,
                duration: 0.12,
                ..GameplayReceptorGlowBehavior::default()
            },
        );

        enable_tap_explosion_durations(&mut state);
        set_single_judged_tap(&mut state, column, 48, JudgeGrade::Fantastic, 0.0);
        state.trigger_completed_row_tap_explosions(0, 0);
        state.trigger_receptor_score_pulse(column, "W1");
        assert!(state.display.visual_feedback.tap_explosions[column].is_some());
        assert_eq!(
            state.display.receptor_feedback.glow_press_timers[column],
            0.2
        );
        state.tick_visual_effects(1.0 / 120.0);

        assert_eq!(
            state.display.receptor_feedback.glow_press_timers[column],
            0.0
        );
        assert_eq!(
            state.display.receptor_feedback.glow_lift_timers[column],
            0.12
        );
        assert!(state.display.visual_feedback.tap_explosions[column].is_some());
    }

    #[test]
    fn hidden_song_lua_tap_keeps_native_flash_running() {
        let profile = TestProfile {
            tap_explosion_options: all_tap_explosion_options(),
            ..TestProfile::default()
        };
        let mut state = regression_state_with_profiles(std::array::from_fn(|_| profile.clone()));
        let row_index = 48usize;
        let column = 1usize;
        enable_tap_explosion_durations(&mut state);
        state.trigger_receptor_step_pulse(0);
        let supports_press_tween =
            state.display.receptor_feedback.glow_press_timers[0] > f32::EPSILON;
        state.display.receptor_feedback.clear_timers_for_test();
        set_single_judged_tap(&mut state, column, row_index, JudgeGrade::Great, 0.0);
        state.mods.song_lua_visuals.note_hides[0] =
            SongLuaNoteHideWindows::new(vec![SongLuaNoteHideWindowRuntime {
                column,
                start_beat: 0.0,
                end_beat: 2.0,
            }]);

        state.trigger_completed_row_tap_explosions(0, 0);

        assert!(state.display.visual_feedback.tap_explosions[column].is_some());
        assert_eq!(state.display.receptor_feedback.bop_timers[column], 0.0);
        assert_eq!(
            state.display.receptor_feedback.bop_behaviors[column].duration,
            0.0
        );
        if supports_press_tween {
            assert!(state.display.receptor_feedback.glow_press_timers[column] > 0.0);
            assert_eq!(
                state.display.receptor_feedback.glow_lift_timers[column],
                0.0
            );
        }
    }

    #[test]
    fn visible_tap_hit_uses_score_receptor_command_with_core_flash() {
        let profile = TestProfile {
            tap_explosion_options: all_tap_explosion_options(),
            ..TestProfile::default()
        };
        let mut state = regression_state_with_profiles(std::array::from_fn(|_| profile.clone()));
        let row_index = 48usize;
        let column = 1usize;
        let note_time = song_time_ns_from_seconds(1.0);
        enable_tap_explosion_durations(&mut state);
        state.chart_runtime.notes = vec![test_note(column, row_index, NoteType::Tap)];
        state.chart_runtime.note_time_cache_ns = vec![note_time];
        state.chart_runtime.hold_end_time_cache_ns = vec![note_time];
        for col in 0..MAX_COLS {
            state.chart_runtime.lane_indices.note_indices[col].clear();
            state.chart_runtime.lane_indices.hold_indices[col].clear();
        }
        state.chart_runtime.lane_indices.note_indices[column]
            .push(ChartNoteIndex::from_validated(0));
        state.chart_runtime.row_indices.note_row_entry_indices = vec![0];
        state.chart_runtime.row_entries = vec![test_row_entry_with_times(
            &state.chart_runtime.notes,
            &state.chart_runtime.note_time_cache_ns,
            row_index,
            vec![0],
        )];
        state.chart_runtime.row_indices.row_entry_ranges = [(0, 1), (0, 0)];
        assert!(state.judge_a_tap(column, note_time));
        assert!(state.display.visual_feedback.tap_explosions[column].is_some());
        assert_eq!(state.display.receptor_feedback.bop_timers[column], 0.0);
        assert_eq!(
            state.display.receptor_feedback.bop_behaviors[column].duration,
            0.0
        );
    }

    #[test]
    fn score_valid_rejects_nohands_when_chart_has_hands() {
        let profile = TestProfile {
            remove_mask_bits: REMOVE_MASK_BIT_NO_HANDS,
            ..TestProfile::default()
        };
        let chart = test_chart(
            ArrowStats {
                hands: 4,
                ..ArrowStats::default()
            },
            TimingSegments::default(),
            None,
        );

        assert!(
            !score_invalid_reason_lines_for_chart(
                &chart,
                &profile,
                ScrollSpeedSetting::default(),
                1.0
            )
            .is_empty()
        );
    }

    #[test]
    fn score_valid_keeps_turn_options_rankable() {
        let profile = TestProfile {
            turn_option: GameplayTurnOption::Mirror,
            ..TestProfile::default()
        };
        let chart = test_chart(ArrowStats::default(), TimingSegments::default(), None);

        assert!(
            score_invalid_reason_lines_for_chart(
                &chart,
                &profile,
                ScrollSpeedSetting::default(),
                1.0
            )
            .is_empty()
        );
    }

    #[test]
    fn score_valid_keeps_cmod_rankable_on_timing_changes() {
        let profile = TestProfile::default();
        let chart = test_chart(
            ArrowStats::default(),
            TimingSegments {
                bpms: vec![(0.0, 120.0), (32.0, 128.5)],
                ..TimingSegments::default()
            },
            None,
        );

        assert!(
            score_invalid_reason_lines_for_chart(
                &chart,
                &profile,
                ScrollSpeedSetting::CMod(600.0),
                1.0
            )
            .is_empty()
        );
    }

    #[test]
    fn score_valid_rejects_disabled_chart_attacks() {
        let profile = TestProfile {
            attack_mode: GameplayAttackMode::Off,
            ..TestProfile::default()
        };
        let chart = test_chart(
            ArrowStats::default(),
            TimingSegments::default(),
            Some("TIME=1.0:LEN=2.0:MODS=mirror"),
        );

        assert!(
            !score_invalid_reason_lines_for_chart(
                &chart,
                &profile,
                ScrollSpeedSetting::default(),
                1.0
            )
            .is_empty()
        );
    }

    #[test]
    fn chart_attack_sudden_offset_approaches_instead_of_snapping() {
        let mut state = regression_state();
        state.attacks_mut().mask_windows[0] = build_attack_mask_windows_for_player(
            Some(
                "TIME=0.000:LEN=3.000:MODS=*1000 sudden,*1000 -125% suddenoffset\
                 :TIME=0.083:LEN=3.000:MODS=*2.4 150% suddenoffset",
            ),
            GameplayAttackMode::On,
            0,
            0x1234,
            10.0,
        );

        state.clock.visible_timing.current_music_time[0] = 0.01;
        refresh_active_attack_masks(&mut state, 0.01);
        let start = state.effective_appearance_effects_for_player(0);
        assert!((start.sudden - 1.0).abs() <= 1e-6);
        assert!((start.sudden_offset + 1.25).abs() <= 1e-6);

        state.clock.visible_timing.current_music_time[0] = 0.10;
        refresh_active_attack_masks(&mut state, 0.09);
        let mid = state.effective_appearance_effects_for_player(0);
        assert!(mid.sudden_offset > -1.25);
        assert!(mid.sudden_offset < 1.5);

        state.clock.visible_timing.current_music_time[0] = 1.10;
        refresh_active_attack_masks(&mut state, 1.0);
        let late = state.effective_appearance_effects_for_player(0);
        assert!(late.sudden_offset > mid.sudden_offset);
        assert!(late.sudden_offset < 1.5);
    }

    #[test]
    fn chart_attack_runtime_mods_stop_after_len() {
        let mut state = regression_state();
        state.attacks_mut().mask_windows[0] = build_attack_mask_windows_for_player(
            Some("TIME=0.000:LEN=1.000:MODS=50% drunk"),
            GameplayAttackMode::On,
            0,
            0x1234,
            10.0,
        );

        state.clock.visible_timing.current_music_time[0] = 2.0;
        refresh_active_attack_masks(&mut state, 0.0);

        let visual = effective_visual_effects_for_player(&state, 0);
        assert!(visual.drunk.abs() <= 0.000_1);
    }

    #[test]
    fn practice_restart_reactivates_chart_attacks_after_outro_clear() {
        let mut state = regression_state();
        state.attacks_mut().mask_windows[0] = build_attack_mask_windows_for_player(
            Some("TIME=1.000:LEN=2.000:MODS=50% drunk"),
            GameplayAttackMode::On,
            0,
            0x1234,
            10.0,
        );

        state.seek_practice_display(1.5);
        assert!((effective_visual_effects_for_player(&state, 0).drunk - 0.5).abs() <= 0.000_1);

        state.begin_outro_attack_clear();
        refresh_active_attack_masks(&mut state, 20.0);
        assert!(state.mods.attacks.cleared_for_outro);
        assert!(effective_visual_effects_for_player(&state, 0).drunk.abs() <= 0.000_1);
        state.mods.song_lua_player_transforms[0].rotation_z = 45.0;

        state.start_practice_music_at(0.0, 1.0);
        assert!(!state.mods.attacks.cleared_for_outro);
        assert_eq!(
            state.mods.song_lua_player_transforms[0],
            SongLuaPlayerTransform::default()
        );

        state.seek_practice_display(1.5);
        assert!((effective_visual_effects_for_player(&state, 0).drunk - 0.5).abs() <= 0.000_1);
    }

    #[test]
    fn outro_attack_clear_keeps_player_rotationz_eases_alive() {
        let mut state = regression_state();
        let timing = song_lua_test_timing();
        let eases = vec![song_lua_beat_ease(
            1.0,
            1.0,
            SongLuaRuntimeEaseTargetOwned::Player(SongLuaEaseMaskTarget::PlayerRotationZ),
            0.0,
            5.0,
            Some(4.0),
        )];
        let (windows, unsupported) =
            build_song_lua_ease_windows_for_player(&eases, &timing, 0, 0.0, &[], |_| {});
        assert_eq!(unsupported, 0);
        state.attacks_mut().song_lua_ease_windows[0] = windows;
        state.clock.visible_timing.current_music_time[0] = 2.5;

        state.begin_outro_attack_clear();
        refresh_active_attack_masks(&mut state, 0.0);

        assert!((state.mods.song_lua_player_transforms[0].rotation_z - 5.0).abs() <= 0.0001);
    }

    #[test]
    fn song_lua_active_reset_cuts_overlapping_ease_tail() {
        let mut state = regression_state();
        let timing = song_lua_test_timing();
        let constants = build_song_lua_constant_windows_for_player(
            &[],
            &[song_lua_beat_mod(
                0.0,
                999.0,
                SongLuaRuntimeSpanMode::Len,
                "*1 0 Stealth, *1 0 PulseOuter",
            )],
            &timing,
            0,
            0.0,
        );
        let eases = vec![
            song_lua_beat_ease(
                4.0,
                2.0,
                SongLuaRuntimeEaseTargetOwned::Mod("Stealth".to_string()),
                0.0,
                45.0,
                None,
            ),
            song_lua_beat_ease(
                4.0,
                2.0,
                SongLuaRuntimeEaseTargetOwned::Mod("PulseOuter".to_string()),
                0.0,
                80.0,
                None,
            ),
            song_lua_beat_ease(
                4.0,
                2.0,
                SongLuaRuntimeEaseTargetOwned::Mod("PulsePeriod".to_string()),
                0.0,
                -80.0,
                None,
            ),
        ];
        let (windows, unsupported) =
            build_song_lua_ease_windows_for_player(&eases, &timing, 0, 0.0, &constants, |_| {});

        assert_eq!(unsupported, 0);
        let stealth = windows
            .iter()
            .find(|window| matches!(window.target, SongLuaEaseMaskTarget::AppearanceStealth))
            .unwrap();
        let pulse_outer = windows
            .iter()
            .find(|window| matches!(window.target, SongLuaEaseMaskTarget::VisualPulseOuter))
            .unwrap();
        let pulse_period = windows
            .iter()
            .find(|window| matches!(window.target, SongLuaEaseMaskTarget::VisualPulsePeriod))
            .unwrap();

        assert_eq!(stealth.sustain_end_second, 6.0);
        assert_eq!(pulse_outer.sustain_end_second, 6.0);
        assert_eq!(pulse_period.sustain_end_second, f32::MAX);
        assert!(song_lua_ease_window_value(stealth, 5.0).is_some());
        assert!(song_lua_ease_window_value(pulse_outer, 5.0).is_some());
        assert!(song_lua_ease_window_value(stealth, 6.25).is_none());
        assert!(song_lua_ease_window_value(pulse_outer, 6.25).is_none());

        state.attacks_mut().mask_windows[0] = constants;
        state.attacks_mut().song_lua_ease_windows[0] = windows;
        state.clock.visible_timing.current_music_time[0] = 5.99;
        refresh_active_attack_masks(&mut state, 0.0);
        let eased_stealth = state.effective_appearance_effects_for_player(0).stealth;
        assert!(eased_stealth > 0.4);
        assert!(effective_visual_effects_for_player(&state, 0).pulse_outer > 0.0);

        state.clock.visible_timing.current_music_time[0] = 6.016;
        refresh_active_attack_masks(&mut state, 0.026);
        let fading_stealth = state.effective_appearance_effects_for_player(0).stealth;
        assert!(fading_stealth > 0.0);
        assert!(fading_stealth < eased_stealth);

        state.clock.visible_timing.current_music_time[0] = 7.0;
        refresh_active_attack_masks(&mut state, 0.984);
        assert!(
            state
                .effective_appearance_effects_for_player(0)
                .stealth
                .abs()
                <= 0.000_1
        );
        assert!(
            effective_visual_effects_for_player(&state, 0)
                .pulse_outer
                .abs()
                <= 0.000_1
        );
    }

    #[test]
    // The expected decimal comes from the `314` percentage-form mod fixture.
    #[allow(clippy::approx_constant)]
    fn song_lua_constant_mods_persist_after_attack_window() {
        let mut state = regression_state();
        let timing = song_lua_test_timing();
        state.attacks_mut().mask_windows[0] = build_song_lua_constant_windows_for_player(
            &[],
            &[song_lua_beat_mod(
                0.0,
                1.0,
                SongLuaRuntimeSpanMode::Len,
                "*100 314 confusionoffset",
            )],
            &timing,
            0,
            0.0,
        );

        state.clock.visible_timing.current_music_time[0] = 2.0;
        refresh_active_attack_masks(&mut state, 2.0);

        let visual = effective_visual_effects_for_player(&state, 0);
        assert!((visual.confusion_offset - 3.14).abs() <= 0.000_1);
    }

    #[test]
    fn song_lua_constant_visual_scroll_and_mini_mods_approach() {
        let mut state = regression_state();
        let timing = song_lua_test_timing();
        state.attacks_mut().mask_windows[0] = build_song_lua_constant_windows_for_player(
            &[],
            &[song_lua_beat_mod(
                0.0,
                3.0,
                SongLuaRuntimeSpanMode::Len,
                "*10 50% flip, *10 10% reverse, *10 -100% mini",
            )],
            &timing,
            0,
            0.0,
        );

        state.clock.visible_timing.current_music_time[0] = 0.016;
        refresh_active_attack_masks(&mut state, 0.016);
        let visual = effective_visual_effects_for_player(&state, 0);
        let scroll = effective_scroll_effects_for_player(&state, 0);
        let mini = effective_mini_percent_for_player(&state, 0);
        assert!(visual.flip > 0.0);
        assert!(visual.flip < 0.5);
        assert!((scroll.reverse - 0.1).abs() <= 0.000_1);
        assert!(mini < 0.0);
        assert!(mini > -100.0);

        state.clock.visible_timing.current_music_time[0] = 1.016;
        refresh_active_attack_masks(&mut state, 1.0);
        let visual = effective_visual_effects_for_player(&state, 0);
        let mini = effective_mini_percent_for_player(&state, 0);
        assert!((visual.flip - 0.5).abs() <= 0.000_1);
        assert!((mini + 100.0).abs() <= 0.000_1);
    }

    #[test]
    fn song_lua_constant_mini_replaces_profile_mini() {
        let mut state = regression_state_with_profiles(std::array::from_fn(|player| TestProfile {
            mini_percent: if player == 0 { 50.0 } else { 0.0 },
            ..TestProfile::default()
        }));
        let timing = song_lua_test_timing();
        state.attacks_mut().mask_windows[0] = build_song_lua_constant_windows_for_player(
            &[],
            &[song_lua_beat_mod(
                0.0,
                3.0,
                SongLuaRuntimeSpanMode::Len,
                "*10 -100% mini",
            )],
            &timing,
            0,
            0.0,
        );

        state.clock.visible_timing.current_music_time[0] = 0.016;
        refresh_active_attack_masks(&mut state, 0.016);
        let mini = effective_mini_percent_for_player(&state, 0);
        assert!((mini - 34.0).abs() <= 0.000_1);

        state.clock.visible_timing.current_music_time[0] = 1.016;
        refresh_active_attack_masks(&mut state, 1.0);
        let mini = effective_mini_percent_for_player(&state, 0);
        assert!((mini + 100.0).abs() <= 0.000_1);
    }

    #[test]
    fn song_lua_eased_mini_replaces_profile_mini() {
        let mut state = regression_state_with_profiles(std::array::from_fn(|player| TestProfile {
            mini_percent: if player == 0 { 50.0 } else { 0.0 },
            ..TestProfile::default()
        }));
        let timing = song_lua_test_timing();
        let eases = vec![song_lua_beat_ease(
            0.0,
            4.0,
            SongLuaRuntimeEaseTargetOwned::Mod("mini".to_string()),
            0.0,
            -100.0,
            None,
        )];
        let (windows, unsupported) =
            build_song_lua_ease_windows_for_player(&eases, &timing, 0, 0.0, &[], |_| {});
        assert_eq!(unsupported, 0);
        state.attacks_mut().song_lua_ease_windows[0] = windows;

        state.clock.visible_timing.current_music_time[0] = 2.0;
        refresh_active_attack_masks(&mut state, 0.0);

        let mini = effective_mini_percent_for_player(&state, 0);
        assert!((mini + 50.0).abs() <= 0.000_1);
    }

    #[test]
    fn chart_attack_mini_overrides_profile_mini() {
        let mut state = regression_state_with_profiles(std::array::from_fn(|player| TestProfile {
            mini_percent: if player == 0 { 50.0 } else { 0.0 },
            ..TestProfile::default()
        }));
        state.attacks_mut().mask_windows[0] = build_attack_mask_windows_for_player(
            Some("TIME=0.000:LEN=3.000:MODS=*1000 25% mini"),
            GameplayAttackMode::On,
            0,
            0x1234,
            10.0,
        );

        state.clock.visible_timing.current_music_time[0] = 1.0;
        refresh_active_attack_masks(&mut state, 1.0);

        let mini = effective_mini_percent_for_player(&state, 0);
        assert!((mini - 25.0).abs() <= 0.000_1);
    }

    #[test]
    fn song_lua_active_reset_overrides_ended_constant_mods() {
        let mut state = regression_state();
        let timing = song_lua_test_timing();
        state.attacks_mut().mask_windows[0] = build_song_lua_constant_windows_for_player(
            &[],
            &[
                song_lua_beat_mod(
                    0.0,
                    9999.0,
                    SongLuaRuntimeSpanMode::End,
                    "*1000 no invert, *1000 no flip",
                ),
                song_lua_beat_mod(0.25, 0.25, SongLuaRuntimeSpanMode::Len, "*1000 invert"),
                song_lua_beat_mod(0.5, 0.25, SongLuaRuntimeSpanMode::Len, "*1000 flip"),
            ],
            &timing,
            0,
            0.0,
        );

        state.clock.visible_timing.current_music_time[0] = 0.6;
        refresh_active_attack_masks(&mut state, 0.6);
        let visual = effective_visual_effects_for_player(&state, 0);
        assert!((visual.flip - 1.0).abs() <= 0.000_1);
        assert!(visual.invert.abs() <= 0.000_1);

        state.clock.visible_timing.current_music_time[0] = 1.1;
        refresh_active_attack_masks(&mut state, 0.5);
        let reset = effective_visual_effects_for_player(&state, 0);
        assert!(reset.flip.abs() <= 0.000_1);
        assert!(reset.invert.abs() <= 0.000_1);
    }

    #[test]
    fn outro_attack_clear_phases_out_song_lua_visual_mods() {
        let mut state = regression_state();
        state.attacks_mut().visual[0].confusion_offset = Some(-12.56);
        state.attacks_mut().visual[0].tipsy = Some(0.75);
        state.attacks_mut().visibility[0].dark = Some(1.0);

        state.begin_outro_attack_clear();
        refresh_active_attack_masks(&mut state, 0.5);

        let visual = effective_visual_effects_for_player(&state, 0);
        let visibility = state.effective_visibility_effects_for_player(0);
        assert!(visual.confusion_offset > -12.56);
        assert!(visual.confusion_offset < -12.0);
        assert!(visual.tipsy > 0.0);
        assert!(visual.tipsy < 0.75);
        assert!((visibility.dark - 1.0).abs() <= 0.0001);

        refresh_active_attack_masks(&mut state, 20.0);

        let cleared = effective_visual_effects_for_player(&state, 0);
        let visibility = state.effective_visibility_effects_for_player(0);
        assert!(cleared.confusion_offset.abs() <= 0.0001);
        assert!(cleared.tipsy.abs() <= 0.0001);
        assert!(state.mods.attacks.visual[0].confusion_offset.is_none());
        assert!(state.mods.attacks.visual[0].tipsy.is_none());
        assert!((visibility.dark - 1.0).abs() <= 0.0001);
    }

    /// Routine notes owned by P1 at beats 1 and 2 (columns 0 and 1) and by P2
    /// at beat 1 (column 7), so both participants have a note on one row.
    fn routine_state() -> State {
        routine_state_for_style(GameplayInputPlayStyle::Routine)
    }

    fn routine_state_for_style(style: GameplayInputPlayStyle) -> State {
        assert!(style.is_routine());
        let song = Arc::new(regression_song());
        let mut chart = song.charts[0].clone();
        chart.chart_type = if style.is_pump() {
            "pump-routine"
        } else {
            "dance-routine"
        }
        .to_string();
        let chart = Arc::new(chart);
        let mut payload = regression_payload_with_segments(TimingSegments::default(), 96);
        payload.parsed_notes = [(0, 48, 0), (1, 48, style.cols_per_player() - 1), (0, 96, 1)]
            .into_iter()
            .map(|(player, row_index, column)| ParsedNote {
                player,
                row_index,
                column,
                note_type: NoteType::Tap,
                tail_row_index: None,
            })
            .collect();
        let payload = Arc::new(payload);
        init_gameplay_runtime(
            song,
            [chart.clone(), chart],
            [payload.clone(), payload],
            GameplayViewport::default(),
            GameplaySession {
                play_style: style,
                joined_sides: [true, true],
                ..Default::default()
            },
            GameplayConfig::default(),
            SyncPref::Default,
            GameplayMiniIndicatorData::default(),
            GameplayNoteskinData::default(),
            NoSongLuaRuntime,
            empty_crossover_annotations,
            5,
            1.0,
            [ScrollSpeedSetting::default(); MAX_PLAYERS],
            std::array::from_fn(|_| TestProfile::default()),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            [CourseLifeConfig::Bar; MAX_PLAYERS],
            false,
            [0; MAX_PLAYERS],
        )
    }

    fn routine_note(state: &State, column: usize) -> usize {
        state
            .chart_runtime
            .notes
            .iter()
            .position(|note| note.column == column)
            .expect("routine note in column")
    }

    /// Step the shared pads as live input does, at `time_ns`.
    fn routine_step(state: &mut State, lanes: &[Lane], time_ns: SongTimeNs) {
        for &lane in lanes {
            assert!(state.queue_pending_input_edge(lane.index(), test_input_edge_at(lane, true, time_ns)));
        }
        let clock = SongClockSnapshot {
            song_time_ns: time_ns,
            seconds_per_second: 1.0,
            mapped_audio: true,
            valid_at_host_nanos: 0,
            timing_diag_enabled: false,
            timing_diag_callback_gap_ns: 0,
        };
        let mut phase_timings = GameplayUpdatePhaseTimings::default();
        process_input_edges(state, false, &mut phase_timings, clock);
        let beat = state.timing_runtime.timing.get_beat_for_time_ns(time_ns);
        let seconds = song_time_ns_to_seconds(time_ns);
        state.set_song_position_for_test(beat, time_ns, beat, seconds);
        state.update_judged_rows();
    }

    fn judged(counts: &judgment::JudgeCounts) -> u32 {
        counts.iter().sum()
    }

    #[test]
    fn routine_simultaneous_notes_of_different_participants_are_two_judged_rows() {
        for style in [
            GameplayInputPlayStyle::Routine,
            GameplayInputPlayStyle::PumpRoutine,
        ] {
            let mut state = routine_state_for_style(style);
            let width = style.cols_per_player();
            assert_eq!(state.num_players(), 2);
            assert_eq!(state.num_cols(), 2 * width);
            let p1 = routine_note(&state, 0);
            let p2 = routine_note(&state, 2 * width - 1);
            assert_eq!(state.chart_runtime.notes[p1].participant, Some(0));
            assert_eq!(state.chart_runtime.notes[p2].participant, Some(1));
            assert_eq!(
                state.chart_runtime.notes[p1].row_index,
                state.chart_runtime.notes[p2].row_index
            );
            assert!(
                !state
                    .chart_runtime
                    .notes
                    .iter()
                    .any(|note| note.column == width - 1 || note.column == width)
            );

            let time_ns = state.chart_runtime.note_time_cache_ns[p1];
            // Use the actual physical input route: in Pump, P2Right maps to
            // field column 9, then broadcasts to participant 2's column 19.
            for physical in [Lane::Left, Lane::P2Right] {
                assert!(state.queue_live_input_edge(physical, |lane, _, _, _| {
                    test_input_edge_at(lane, true, time_ns)
                }));
            }
            routine_step(&mut state, &[], time_ns);
            assert!(state.lane_is_pressed(0) && state.lane_is_pressed(width));
            assert!(state.lane_is_pressed(width - 1) && state.lane_is_pressed(2 * width - 1));
            for note in [p1, p2] {
                let result = state.chart_runtime.notes[note]
                    .result
                    .as_ref()
                    .expect("note judged");
                assert_eq!(result.grade, JudgeGrade::Fantastic);
            }
            for player in &state.players_runtime.players {
                assert_eq!(judged(&player.judgment_counts), 1);
                assert_eq!(player.combo, 1);
            }
            for physical in [Lane::Left, Lane::P2Right] {
                assert!(state.queue_live_input_edge(physical, |lane, _, _, _| {
                    test_input_edge_at(lane, false, time_ns + 1)
                }));
            }
            routine_step(&mut state, &[], time_ns + 1);
            for column in [0, width, width - 1, 2 * width - 1] {
                assert!(
                    !state.lane_is_pressed(column),
                    "release missed column {column}"
                );
            }
        }
    }

    #[test]
    fn routine_participants_judge_independently_into_one_shared_score() {
        let mut state = routine_state();
        let p1_first = routine_note(&state, 0);
        let p1_second = routine_note(&state, 1);
        let p2 = routine_note(&state, 15);
        let first_time_ns = state.chart_runtime.note_time_cache_ns[p1_first];
        // P2 is late by a Great/Decent amount while P1 is exact.
        routine_step(&mut state, &[Lane::Left], first_time_ns);
        routine_step(
            &mut state,
            &[Lane::P2Right],
            first_time_ns.saturating_add(song_time_ns_from_seconds(0.12)),
        );
        let second_time_ns = state.chart_runtime.note_time_cache_ns[p1_second];
        routine_step(&mut state, &[Lane::Down], second_time_ns);

        let grade = |note: usize| state.chart_runtime.notes[note].result.as_ref().unwrap().grade;
        assert_eq!(grade(p1_first), JudgeGrade::Fantastic);
        assert_eq!(grade(p1_second), JudgeGrade::Fantastic);
        assert!(!matches!(grade(p2), JudgeGrade::Fantastic | JudgeGrade::Miss));
        let players = &state.players_runtime.players;
        assert_eq!(players[0].judgment_counts[0], 2);
        assert_eq!(judged(&players[0].judgment_counts), 2);
        assert_eq!(players[1].judgment_counts[0], 0);
        assert_eq!(judged(&players[1].judgment_counts), 1);

        // ScoreKeeperShared: both parts' points over both parts' possible points.
        let first = state.stage_itg_score_inputs(0).unwrap();
        let second = state.stage_itg_score_inputs(1).unwrap();
        assert_eq!(first.possible_grade_points, 2 * second.possible_grade_points);
        let points = |inputs: ItgScoreInputs| {
            judgment::itg_grade_points_with_checkpoints(
                &inputs.scoring_counts,
                inputs.holds_held_for_score,
                inputs.rolls_held_for_score,
                inputs.mines_hit_for_score,
                inputs.checkpoints_hit,
                inputs.checkpoints_missed,
            )
        };
        let expected = judgment::calculate_itg_score_percent_from_points(
            points(first) + points(second),
            first.possible_grade_points + second.possible_grade_points,
        );
        let shared = state.routine_shared_itg_score_percent().unwrap();
        assert!((shared - expected).abs() < 1e-12);
        assert!(shared < state.stage_itg_score_percent(0));
        assert!(shared > state.stage_itg_score_percent(1));
        assert_ne!(
            shared,
            (state.stage_itg_score_percent(0) + state.stage_itg_score_percent(1)) / 2.0
        );

        // CombinedLifeMeterShared: one meter changed by both participants.
        assert_eq!(players[0].life, players[1].life);
        assert_ne!(players[0].life_history, players[1].life_history,
            "native PlayerStageStats records only its own life events");
        for player in players {
            assert_eq!(player.life_history.last().unwrap().1, 0.5,
                "combined-meter history reads the independent tug-life value");
        }
    }

    #[test]
    fn routine_team_scoring_has_ordered_callbacks_and_independent_failure() {
        let mut state = routine_state();
        let first = state.chart_runtime.note_time_cache_ns[routine_note(&state, 0)];
        let second = state.chart_runtime.note_time_cache_ns[routine_note(&state, 1)];
        state.mark_player_stage_failed_from_script(0);
        assert!(!state.players()[1].stage_failed);
        assert!(
            !state
                .players_runtime
                .routine
                .as_ref()
                .unwrap()
                .stats
                .stage_failed
        );
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let capture = seen.clone();
        state.tap_row_judgment_callback = Some(Box::new(move |state, player, _, _| {
            let team = &state.players_runtime.routine.as_ref().unwrap().stats;
            capture
                .lock()
                .unwrap()
                .push((player, team.earned_grade_points, team.combo));
        }));
        routine_step(&mut state, &[Lane::Left, Lane::P2Right], first);
        assert_eq!(*seen.lock().unwrap(), [(0, 0, 0), (1, 5, 1)]);
        assert_eq!(state.players()[0].earned_grade_points, 0);
        assert_eq!(state.players()[1].earned_grade_points, 5);
        assert_eq!(
            state
                .players_runtime
                .routine
                .as_ref()
                .unwrap()
                .stats
                .earned_grade_points,
            10
        );
        state.mark_routine_stage_failed_from_script();
        assert!(!state.players()[1].stage_failed);
        routine_step(&mut state, &[Lane::Down], second);
        let team = &state.players_runtime.routine.as_ref().unwrap().stats;
        assert_eq!(
            (
                team.earned_grade_points,
                team.current_possible_points,
                team.combo
            ),
            (10, 15, 3)
        );
        assert_eq!(team.judgment_counts, [3, 0, 0, 0, 0, 0]);
        assert_eq!(team.recorded_max_combo, 0);
        assert_eq!(state.players()[0].recorded_max_combo, 2);
        assert_eq!(state.players()[1].recorded_max_combo, 1);
        assert!((state.routine_shared_stage_itg_score_percent().unwrap() - 0.6666).abs() < 1e-12);
        assert_eq!(
            state.routine_shared_itg_score_percent(),
            state.routine_shared_stage_itg_score_percent()
        );
    }

    #[test]
    fn routine_secondary_scorekeeper_records_holds_mines_and_weighted_checkpoints() {
        let mut team = RoutineStageStats::default();
        team.hold(NoteType::Hold, HoldResult::Held);
        team.mine_hit();
        team.checkpoint(0, 2, 3, 4);
        assert_eq!(team.stats.earned_grade_points, 5 - 6 - 8);
        assert_eq!(team.stats.checkpoints_missed, 4);
        assert_eq!(team.stats.miss_combo, 4);
        team.checkpoint(1, 1, 3, 4);
        assert_eq!(
            team.stats.miss_combo, 4,
            "a mixed checkpoint resets the old miss streak"
        );
        team.stats.stage_failed = true;
        let frozen = team.stats.earned_grade_points;
        team.hold(NoteType::Roll, HoldResult::Held);
        team.mine_hit();
        team.checkpoint(1, 0, 3, 4);
        assert_eq!(team.stats.earned_grade_points, frozen);
        assert_eq!(
            (
                team.stats.holds_held,
                team.stats.rolls_held,
                team.stats.mines_hit
            ),
            (1, 1, 2)
        );
        assert_eq!(
            (
                team.stats.combo,
                team.stats.miss_combo,
                team.stats.current_possible_points
            ),
            (3, 0, 10)
        );
        assert_eq!(team.stats.recorded_max_combo, 0);
        assert!(team.stats.life_history.is_empty());
    }

    #[test]
    fn routine_life_writes_share_the_meter_but_preserve_individual_history() {
        for style in [GameplayInputPlayStyle::Routine, GameplayInputPlayStyle::PumpRoutine] {
            let mut state = routine_state_for_style(style);
            assert!(state.players().iter().all(|p| p.life == 0.5 && p.life_history.is_empty()));
            state.set_player_life_from_script(0, 0.8);
            assert!(state.players().iter().all(|p| p.life == 0.8));
            assert_eq!(state.players()[0].life_history.last().unwrap().1, 0.5);
            assert!(state.players()[1].life_history.is_empty());
            let p1_history = state.players()[0].life_history.clone();
            state.set_player_life_from_script(1, 0.2);
            assert!(state.players().iter().all(|p| p.life == 0.2));
            assert_eq!(state.players()[0].life_history, p1_history);
            assert_eq!(state.players()[1].life_history.last().unwrap().1, 0.5);
            state.record_player_life_from_script(1, 0.);
            assert!(state.players().iter().all(|p| p.life == 0.2));
            assert_eq!(state.players()[0].life_history, p1_history);
            assert_eq!(state.players()[1].life_history.last().unwrap().1, 0.);
            for player in &mut state.players_runtime.players {
                reset_player_runtime_for_practice(player, 0.);
                assert!(player.life_history.is_empty());
                apply_course_life_event(player, 1., 0.008, CourseLifeEvent::Tap(JudgeGrade::Fantastic));
                assert_eq!(player.life_history.last().unwrap().1, 0.5);
                assert!(player.life > 0.5);
            }
        }
    }

    #[test]
    fn routine_hud_shows_the_shared_score_for_both_participants() {
        let mut state = routine_state();
        let p1_first = routine_note(&state, 0);
        let p1_second = routine_note(&state, 1);
        let first_time_ns = state.chart_runtime.note_time_cache_ns[p1_first];
        // P1 is exact while P2 is late, so their own scores differ.
        routine_step(&mut state, &[Lane::Left], first_time_ns);
        routine_step(
            &mut state,
            &[Lane::P2Right],
            first_time_ns.saturating_add(song_time_ns_from_seconds(0.12)),
        );
        let second_time_ns = state.chart_runtime.note_time_cache_ns[p1_second];
        routine_step(&mut state, &[Lane::Down], second_time_ns);

        let shared = state.routine_shared_itg_score_inputs().unwrap();
        let own = |player| state.participant_display_itg_score_inputs(player).unwrap();
        assert!(itg_score_percent_from_inputs(own(0)) > itg_score_percent_from_inputs(shared));
        assert!(itg_score_percent_from_inputs(own(1)) < itg_score_percent_from_inputs(shared));
        // Simply Love's Score.lua shows the shared score in both HUD modes.
        for player in 0..2 {
            for mode in [
                GameplayScoreDisplayMode::Normal,
                GameplayScoreDisplayMode::Predictive,
            ] {
                assert_eq!(
                    state.display_gameplay_itg_score_percent(player, mode),
                    display_itg_score_percent_for_mode(shared, mode),
                );
            }
            assert_eq!(
                state.display_predictive_itg_score_percent(player),
                predictive_itg_score_percent_from_inputs(shared),
            );
        }
        assert_ne!(
            predictive_itg_score_percent_from_inputs(own(0)),
            predictive_itg_score_percent_from_inputs(shared),
        );
        // Judgments and EX scores stay with each participant.
        assert_ne!(
            state.display_ex_score_percent(0, state.player_blue_window_ms(0)),
            state.display_ex_score_percent(1, state.player_blue_window_ms(1)),
        );
        assert_ne!(
            state.players_runtime.players[0].judgment_counts,
            state.players_runtime.players[1].judgment_counts,
        );
    }

    #[test]
    fn routine_shared_course_score_keeps_earlier_songs() {
        let mut state = routine_state();
        let stage_points = [
            state.stage_totals_for_player(0).possible_grade_points,
            state.stage_totals_for_player(1).possible_grade_points,
        ];
        let stage_steps = [
            state.stage_totals_for_player(0).total_steps,
            state.stage_totals_for_player(1).total_steps,
        ];
        // The previous song was all Greats, the current one all Fantastics.
        let carry = |player: usize| CourseDisplayCarry {
            scoring_counts: [0, 0, stage_steps[player], 0, 0, 0],
            ..CourseDisplayCarry::default()
        };
        let totals = |player: usize| CourseDisplayTotals {
            possible_grade_points: 2 * stage_points[player],
            total_steps: 2 * stage_steps[player],
            ..CourseDisplayTotals::default()
        };
        state.progress.course_display = GameplayCourseDisplayState::new(
            Some([carry(0), carry(1)]),
            Some([totals(0), totals(1)]),
            None,
        );
        for player in 0..2 {
            state.players_runtime.players[player].scoring_counts =
                [stage_steps[player], 0, 0, 0, 0, 0];
        }
        state
            .players_runtime
            .routine
            .as_mut()
            .unwrap()
            .stats
            .scoring_counts = [stage_steps.iter().sum(), 0, 0, 0, 0, 0];

        // Individual-song saves keep the current song only.
        assert_eq!(state.routine_shared_stage_itg_score_percent(), Some(1.0));
        // Course display and evaluation score Greats (2) and Fantastics (5)
        // over the whole course of both participants.
        let course = state.routine_shared_itg_score_percent().unwrap();
        assert!((course - 0.7).abs() < 1e-12, "{course}");
        let hud = state.display_gameplay_itg_score_percent(1, GameplayScoreDisplayMode::Normal);
        assert!((hud - 70.0).abs() < 1e-9, "{hud}");
    }

    #[test]
    fn routine_failing_one_participant_fails_both() {
        let mut state = routine_state();
        assert!(state.force_fail_player(1));
        assert!(state.player_is_dead(0) && state.player_is_dead(1));
        assert_eq!(state.players_runtime.players[0].fail_time, state.players_runtime.players[1].fail_time);
        // The partner's EX score freezes at the shared failure too.
        assert!(state.players_runtime.players[0].failed_ex_score_inputs.is_some());
        assert!(state.players_runtime.players[1].failed_ex_score_inputs.is_some());
    }

    #[test]
    fn regular_versus_steps_are_not_shared() {
        let mut state = regression_state_with_session(GameplaySession {
            play_style: GameplayInputPlayStyle::Versus,
            joined_sides: [true, true],
            ..Default::default()
        });
        assert!(state.queue_pending_input_edge(0, test_input_edge_at(Lane::Left, true, 0)));
        assert_eq!(state.pending_input_len(), 1);
    }
}
