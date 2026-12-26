impl<Profile, OverlayActor, CapturedActor, StateDelta>
    GameplayRuntimeState<Profile, OverlayActor, CapturedActor, StateDelta>
where
    Profile: GameplayProfileData,
{
    /// The meter identity belongs to P1 for routine's shared life bar. This
    /// boundary does not itself change the meter or publish Player history.
    pub fn notify_life_changed(&mut self, player: usize) {
        let owner = if self.setup.session.play_style.is_routine() { 0 } else { player };
        if let Some(mut callback) = self.life_changed_callback.take() {
            callback(self, owner);
            self.life_changed_callback = Some(callback);
        }
    }

    fn apply_player_life_event(
        &mut self,
        player: usize,
        seconds: f32,
        delta: f32,
        event: CourseLifeEvent,
    ) {
        // The retained Lua scene installs the synchronous Player boundary and
        // owns failure commitment after its actor update. Ordinary gameplay
        // has no such boundary, so it retains its permanent failure policy.
        if self.life_changed_callback.is_none() {
            apply_course_life_event(&mut self.players_runtime.players[player], seconds, delta, event);
            self.share_routine_life(player);
            return;
        }
        let owner = if self.setup.session.play_style.is_routine() { 0 } else { player };
        let failed = self.players_runtime.players[owner].stage_failed;
        let broadcast = matches!(self.players_runtime.players[player].course_life, CourseLifeState::Bar)
            && !failed;
        let record = apply_course_life_event_before_record(
            &mut self.players_runtime.players[player], seconds, delta, event, failed);
        self.share_routine_life(player);
        if broadcast { self.notify_life_changed(player); }
        if matches!(self.players_runtime.players[player].course_life, CourseLifeState::Bar) {
            let runtime = &mut self.players_runtime.players[player];
            if !runtime.stage_failed && runtime.life > 0.0 {
                runtime.is_failing = false;
                runtime.fail_time = None;
            }
            self.share_routine_life(player);
        }
        // A listener may have called SetLife. Player::ChangeLifeRecord reads
        // the actual meter after the synchronous broadcast has returned.
        if record {
            let runtime = &mut self.players_runtime.players[player];
            runtime.stage_life_record.record(runtime.life_record_source.value(runtime.life));
        }
    }

    /// Player::SetLife writes the meter directly, even after stage failure.
    /// Failure policy is evaluated by the normal screen update afterwards.
    pub fn set_player_life_from_script(&mut self, player: usize, life: f32) {
        if player >= self.setup.num_players.min(MAX_PLAYERS) { return; }
        let seconds = self.current_music_time_seconds();
        let runtime = &mut self.players_runtime.players[player];
        let old = runtime.life;
        runtime.stage_life_record.record(runtime.life_record_source.value(old));
        runtime.life = life.clamp(0.0, 1.0);
        runtime.stage_life_record.record(runtime.life_record_source.value(runtime.life));
        deadsync_rules::life::record_life_change(
            &mut runtime.life_history, seconds,
            runtime.life_record_source.value(old), runtime.life_record_source.value(runtime.life));
        self.display.density_graph.life_dirty[player] = true;
        self.share_routine_life(player);
    }

    pub fn mark_player_stage_failed_from_script(&mut self, player: usize) {
        if player < self.setup.num_players.min(MAX_PLAYERS) {
            self.players_runtime.players[player].stage_failed = true;
        }
    }

    pub fn mark_routine_stage_failed_from_script(&mut self) {
        if let Some(routine) = self.players_runtime.routine.as_mut() {
            routine.stats.stage_failed = true;
        }
    }

    /// PlayerStageStats can record a failed exit without changing LifeMeter.
    /// Runtime history timestamps use the same music-time domain as judgments.
    pub fn record_player_life_from_script(&mut self, player: usize, life: f32) {
        if player >= self.setup.num_players.min(MAX_PLAYERS) { return; }
        let seconds = self.current_music_time_seconds();
        let gameplay_seconds = self.boundary.gameplay_seconds;
        let runtime = &mut self.players_runtime.players[player];
        let before = runtime.life_history.last().map_or(runtime.life, |&(_, life)| life);
        deadsync_rules::life::record_life_change(&mut runtime.life_history, seconds, before, life);
        // SM_NotesEnded records failed life against gameplay time, unlike
        // Player::ChangeLifeRecord's accumulated steps-time axis.
        runtime.stage_life_record.record_at(gameplay_seconds, life);
        self.display.density_graph.life_dirty[player] = true;
    }

    /// Routine has one CombinedLifeMeterShared fed by both Players. Both
    /// runtimes hold identical meters, so after either changes, copying it to
    /// the other is the same as changing one shared meter; failing one fails
    /// both, as ScreenGameplay does for TwoPlayersSharedSides.
    pub fn share_routine_life(&mut self, from: usize) {
        if !self.setup.session.play_style.is_routine() || from >= MAX_PLAYERS {
            return;
        }
        let to = 1 - from;
        let [first, second] = &mut self.players_runtime.players;
        let (source, target) = if from == 0 {
            (&*first, second)
        } else {
            (&*second, first)
        };
        let fails_now = source.is_failing && !target.is_failing;
        target.life = source.life;
        target.combo_after_miss = source.combo_after_miss;
        target.is_failing = source.is_failing;
        target.fail_time = source.fail_time;
        target.course_life = source.course_life;
        target.course_submit_life = source.course_submit_life;
        // Each PlayerStageStats owns its own history. Sharing a physical
        // meter neither records life for the other participant nor aliases it.
        self.display.density_graph.life_dirty[to] |= self.display.density_graph.life_dirty[from];
        if fails_now {
            self.capture_failed_ex_score_inputs(to, self.player_blue_window_ms(to));
        }
    }

    #[inline(always)]
    pub fn player_blue_window_ms(&self, player_idx: usize) -> f32 {
        let base = self.default_fa_plus_window_s();
        if player_idx >= self.setup.num_players {
            return base * 1000.0;
        }
        blue_fantastic_window_ms_from_profile(base, &self.profiles_runtime.profiles[player_idx])
    }

    pub fn refresh_live_notefield_options(&mut self, current_bpm: f32) {
        let mut scrolls = [ScrollEffects::default(); MAX_PLAYERS];
        for (player, scroll) in scrolls.iter_mut().enumerate().take(self.setup.num_players) {
            *scroll = effective_scroll_effects_for_player(self, player);
        }
        for player in 0..self.setup.num_players {
            let scroll = scrolls[player];
            let first_reverse = scroll.reverse_percent_for_column(0, self.setup.cols_per_player);
            self.display
                .notefield_motion
                .set_reverse_scroll(player, first_reverse > 0.5);
            let start = player.saturating_mul(self.setup.cols_per_player);
            let end = (start + self.setup.cols_per_player)
                .min(self.setup.num_cols)
                .min(MAX_COLS);
            for (local_col, col) in (start..end).enumerate() {
                let reverse = if local_col == 0 {
                    first_reverse
                } else {
                    scroll.reverse_percent_for_column(local_col, self.setup.cols_per_player)
                };
                self.display
                    .notefield_motion
                    .set_column_scroll_dir(col, 2.0f32.mul_add(-reverse, 1.0));
            }
        }
        for player in 0..self.setup.num_players {
            let scroll_speed = self.effective_scroll_speed_for_player(player);
            let reference_bpm = self.display.notefield_motion.scroll_reference_bpm();
            let mut dynamic_speed =
                scroll_speed.pixels_per_second(current_bpm, reference_bpm, self.music_rate());
            if !dynamic_speed.is_finite() || dynamic_speed <= 0.0 {
                dynamic_speed = ScrollSpeedSetting::default().pixels_per_second(
                    current_bpm,
                    reference_bpm,
                    self.music_rate(),
                );
            }
            let visual_mask = effective_visual_mask_for_player(self, player);
            let mini_percent = effective_mini_percent_for_player(self, player);
            let mini = self.profiles_runtime.profiles[player]
                .effective_mini_value_with_visual_mask(visual_mask, mini_percent);
            // Player applies raw Mini scale. ArrowEffects clamps only the
            // divisor used to position the reverse receptor row.
            let field_zoom = mini.mul_add(-0.5, 1.0);

            let perspective = effective_perspective_effects_for_player(self, player);
            let draw_scale = self.profiles_runtime.profiles[player]
                .draw_scale_for_tilt_with_visual_mask(perspective.tilt, visual_mask, mini_percent);
            let draw_distance_before =
                draw_distance_before_targets(self.setup.viewport.height(), draw_scale);
            let mut travel_time = scroll_speed.travel_time_seconds(
                draw_distance_before,
                current_bpm,
                reference_bpm,
                self.music_rate(),
            );
            if !travel_time.is_finite() || travel_time <= 0.0 {
                travel_time = draw_distance_before / dynamic_speed.max(f32::EPSILON);
            }
            self.display.notefield_motion.set_player_motion(
                player,
                dynamic_speed,
                field_zoom,
                travel_time,
            );
        }
        self.display.notefield_motion.mark_refreshed(current_bpm);
        self.mods.options_moved = false;
    }

    #[inline(always)]
    fn live_notefield_refresh_needed(&self, current_bpm: f32) -> bool {
        let dynamic_motion = self.mods.options_moved
            && (self.mods.attacks.cleared_for_outro
                || (0..self.setup.num_players).any(|player| {
                    self.mods.song_lua_player_options[player].is_some()
                        || !self.mods.attacks.mask_windows[player].is_empty()
                        || !self.mods.attacks.song_lua_ease_windows[player].is_empty()
                }));
        self.display
            .notefield_motion
            .refresh_needed(current_bpm, dynamic_motion)
    }

    pub fn refresh_seek_dependent_state(&mut self) {
        self.attacks_mut().reset_window_times();
        // A seek reconstructs settled targets; a zero-length live update keeps
        // Current unchanged, as PlayerOptions::Approach does.
        refresh_active_attack_masks(self, f32::MAX);
        self.refresh_live_notefield_options(self.clock.song_position.current_bpm);
    }

    pub fn set_music_rate(&mut self, rate: f32) -> bool {
        let normalized = normalized_song_rate(rate);
        let timing_profile = self.timing_runtime.timing_profile;
        let player_judgment_timing = std::array::from_fn(|player| {
            build_player_judgment_timing(
                timing_profile,
                &self.profiles_runtime.profiles[player],
                normalized,
            )
        });
        self.set_music_rate_with_player_judgment_timing(rate, player_judgment_timing)
    }

    pub fn error_bar_register_tap(
        &mut self,
        player: usize,
        judgment: &Judgment,
        tap_music_time_s: f32,
    ) {
        let options = self.profiles_runtime.profiles[player].error_bar_options();
        if !gameplay_error_hud_active(options) {
            return;
        }
        let show_text = options.mask_bits & GAMEPLAY_ERROR_BAR_TEXT != 0;
        let show_monochrome = options.mask_bits & GAMEPLAY_ERROR_BAR_MONOCHROME != 0;
        let show_colorful = options.mask_bits & GAMEPLAY_ERROR_BAR_COLORFUL != 0;
        let show_highlight = options.mask_bits & GAMEPLAY_ERROR_BAR_HIGHLIGHT != 0;
        let show_average = options.mask_bits & GAMEPLAY_ERROR_BAR_AVERAGE != 0;
        let show_text_scalable = options.text_scalable;
        let text_error_bar_threshold_ms = options.text_threshold_ms;
        let show_fa_plus_window = options.show_fa_plus_window;
        let blue_fantastic_window_s = self.player_blue_window_ms(player) / 1000.0;
        let error_bar_trim = options.trim;
        let error_bar_multi_tick = options.multi_tick;
        let error_ms_display = options.error_ms_display;
        let short_avg_enabled = options.short_average_enabled;
        let short_avg_intensity = options.short_average_intensity;
        let long_avg_enabled = options.long_average_enabled;
        let long_avg_threshold_s = options.long_average_threshold_ms as f32 / 1000.0;
        let long_avg_intensity = options.long_average_intensity;
        let long_avg_min_samples = options.long_average_min_samples as usize;
        let average_interval_ms = options.average_interval_ms;
        let Some(window) = judgment.window else {
            return;
        };

        let now = self.boundary.total_elapsed_in_screen;
        let offset_s = judgment.time_error_ms / 1000.0;
        let p = &mut self.players_runtime.players[player];

        if error_ms_display {
            p.offset_indicator_text = Some(OffsetIndicatorText {
                started_at: now,
                offset_ms: judgment.time_error_ms,
                window,
            });
        }

        if show_text {
            let threshold_s = if show_text_scalable {
                text_error_bar_threshold_ms as f32 / 1000.0
            } else if show_fa_plus_window {
                blue_fantastic_window_s
            } else {
                self.timing_runtime.timing_profile.windows_s[0]
            };
            if offset_s.abs() > threshold_s {
                p.error_bar_text = Some(ErrorBarText {
                    started_at: now,
                    early: offset_s < 0.0,
                    offset_ms: judgment.time_error_ms.abs(),
                    scaled: show_text_scalable,
                    scale_start_ms: text_error_bar_threshold_ms as f32,
                });
            } else {
                p.error_bar_text = None;
            }
        } else {
            p.error_bar_text = None;
        }

        if !(show_monochrome || show_colorful || show_highlight || show_average) {
            return;
        }

        let max_window_ix = gameplay_error_bar_trim_max_window_ix(error_bar_trim);
        let max_offset_s = self.timing_runtime.timing_profile.windows_s[max_window_ix];
        let clamped_offset_s = if max_offset_s.is_finite() && max_offset_s > 0.0 {
            offset_s.clamp(-max_offset_s, max_offset_s)
        } else {
            offset_s
        };

        let tick = ErrorBarTick {
            started_at: now,
            offset_s: clamped_offset_s,
            window,
        };

        if show_monochrome {
            error_bar_push_tick(
                &mut p.error_bar_mono_ticks,
                &mut p.error_bar_mono_next,
                error_bar_multi_tick,
                tick,
            );
        }

        if show_colorful || show_highlight {
            error_bar_push_tick(
                &mut p.error_bar_color_ticks,
                &mut p.error_bar_color_next,
                error_bar_multi_tick,
                tick,
            );
            p.error_bar_color_bar_started_at = Some(now);
        }

        if show_highlight {
            let is_top = if show_fa_plus_window {
                window == TimingWindow::W0
            } else {
                window == TimingWindow::W1
            };
            let flash_window = if offset_s.abs() > max_offset_s {
                match max_window_ix {
                    0 => TimingWindow::W1,
                    1 => TimingWindow::W2,
                    2 => TimingWindow::W3,
                    3 => TimingWindow::W4,
                    _ => TimingWindow::W5,
                }
            } else {
                window
            };
            let wi = error_bar_window_ix(flash_window);
            if is_top {
                p.error_bar_color_flash_early[wi] = Some(now);
                p.error_bar_color_flash_late[wi] = Some(now);
            } else if offset_s < 0.0 {
                p.error_bar_color_flash_early[wi] = Some(now);
            } else {
                p.error_bar_color_flash_late[wi] = Some(now);
            }
        }

        if show_average {
            if short_avg_enabled {
                let (avg_raw, avg_count) = error_bar_average_offset_s(
                    &mut p.error_bar_avg_samples,
                    tap_music_time_s,
                    offset_s,
                    average_interval_ms,
                );
                let mut avg = avg_raw * short_avg_intensity;
                if max_offset_s.is_finite() && max_offset_s > 0.0 {
                    avg = avg.clamp(-max_offset_s, max_offset_s);
                }
                if avg_count == 1 {
                    avg *= 0.75;
                }
                error_bar_push_tick(
                    &mut p.error_bar_avg_ticks,
                    &mut p.error_bar_avg_next,
                    error_bar_multi_tick,
                    ErrorBarTick {
                        started_at: now,
                        offset_s: avg,
                        window,
                    },
                );
                p.error_bar_avg_bar_started_at = Some(now);
            }

            if long_avg_enabled {
                let (long_mean, long_len) = error_bar_long_term_offset_s(
                    &mut p.error_bar_long_avg_samples,
                    &mut p.error_bar_long_avg_total,
                    tap_music_time_s,
                    offset_s,
                    average_interval_ms,
                );
                if long_len >= long_avg_min_samples
                    && long_mean.abs() * long_avg_intensity >= long_avg_threshold_s
                {
                    p.error_bar_long_avg_tick = Some(ErrorBarTick {
                        started_at: now,
                        offset_s: long_mean,
                        window,
                    });
                    p.error_bar_long_avg_visible = true;
                } else {
                    p.error_bar_long_avg_visible = false;
                }
            } else {
                p.error_bar_long_avg_visible = false;
            }
        }
    }

    #[inline(always)]
    pub fn render_provisional_early_rescore_feedback(
        &mut self,
        player: usize,
        column: usize,
        judgment: &Judgment,
        current_time: f32,
        hide_early_dw_judgments: bool,
        hide_early_dw_flash: bool,
        hide_early_dw_column_flash: bool,
    ) {
        if !hide_early_dw_judgments {
            self.set_last_judgment(player, *judgment);
            self.error_bar_register_tap(player, judgment, current_time);
        }

        if !hide_early_dw_flash {
            self.trigger_receptor_glow_pulse(column);
            self.spawn_tap_explosion_for_grade(column, judgment.grade, false);
        }

        if !hide_early_dw_column_flash {
            self.trigger_column_flash_for_judgment(player, column, judgment);
        }
    }

    pub fn apply_pending_mine_hits(&mut self) {
        if self
            .chart_runtime
            .mine_scan
            .pending_mine_hit_indices
            .is_empty()
        {
            return;
        }

        let pending = std::mem::take(&mut self.chart_runtime.mine_scan.pending_mine_hit_indices);
        let scoring_blocked = self.autoplay_blocks_scoring();
        let current_music_time = self.current_music_time_seconds();

        let mut cursor = 0usize;
        let mut events = [None; 8];
        loop {
            let update = collect_pending_mine_hit_events(
                &self.chart_runtime.notes,
                &pending,
                cursor,
                self.setup.num_players,
                self.setup.cols_per_player,
                &mut events,
            );
            cursor = update.next_cursor;

            for event in events.iter().take(update.event_count).flatten() {
                let column = event.column;
                let player = event.player;

                let side_effect_plan = mine_hit_side_effect_plan(scoring_blocked);
                if side_effect_plan.apply_life_change {
                    self.apply_player_life_event(
                        player,
                        current_music_time,
                        side_effect_plan.life_delta,
                        CourseLifeEvent::Mine,
                    );
                    self.share_routine_life(player);
                }
                if side_effect_plan.capture_failed_ex_score_inputs {
                    self.capture_failed_ex_score_inputs(player, self.player_blue_window_ms(player));
                }
                let mut player_state = mine_hit_player_state(&self.players_runtime.players[player]);
                let player_update = apply_mine_hit_player_state(
                    &mut player_state,
                    scoring_blocked,
                    self.player_score_is_blocked(player),
                );
                let combo_milestones_enabled =
                    self.profiles_runtime.profiles[player].combo_milestones_enabled();
                apply_mine_hit_player_update(
                    &mut self.players_runtime.players[player],
                    player_state,
                    player_update,
                    combo_milestones_enabled,
                );

                if !scoring_blocked && let Some(routine) = self.players_runtime.routine.as_mut() {
                    routine.mine_hit();
                }
                self.display.receptor_feedback.clear_lift_glow(column);
                self.trigger_mine_explosion(column);
                self.set_last_mine_judgment(player, column, MineResult::Hit);
                if player_update.counted_for_score {
                    update_itg_grade_totals(&mut self.players_runtime.players[player]);
                }
                self.record_ghost_judgment(player);
            }
            if !update.stopped || update.event_count == 0 {
                break;
            }
        }
        recycle_pending_mine_hit_batch(
            &mut self.chart_runtime.mine_scan.pending_mine_hit_indices,
            pending,
        );
    }

    #[inline(always)]
    pub fn tap_judgment_uses_bright_explosion(
        &self,
        player_idx: usize,
        judgment: &Judgment,
    ) -> bool {
        let Some(profile) = self.profiles_runtime.profiles.get(player_idx) else {
            return false;
        };
        tap_judgment_uses_bright_explosion_from_profile(profile, judgment)
    }

    #[inline(always)]
    pub fn column_flash_enabled_for_player(
        &self,
        player_idx: usize,
        grade: JudgeGrade,
        blue_fantastic: bool,
    ) -> bool {
        let Some(profile) = self.profiles_runtime.profiles.get(player_idx) else {
            return false;
        };
        column_flash_enabled_for_options(
            column_flash_options_from_profile(profile),
            grade,
            blue_fantastic,
        )
    }

    #[inline(always)]
    pub fn tap_explosion_enabled_for_player(&self, player_idx: usize, window_key: &str) -> bool {
        let Some(profile) = self.profiles_runtime.profiles.get(player_idx) else {
            return false;
        };
        tap_explosion_enabled_for_options(tap_explosion_options_from_profile(profile), window_key)
    }

    #[inline(always)]
    pub fn record_step_calories_for_lane(
        &mut self,
        lane_idx: usize,
        event_music_time_ns: SongTimeNs,
    ) {
        let player = self.player_for_col(lane_idx);
        let weight_pounds = self.profiles_runtime.profiles[player].calculated_weight_pounds();
        self.record_step_calories_for_player(player, event_music_time_ns, weight_pounds);
    }

    #[inline(always)]
    pub fn trigger_column_flash(&mut self, column: usize, grade: JudgeGrade, blue_fantastic: bool) {
        if column >= self.display.visual_feedback.column_flashes.len() {
            return;
        }
        // Record the judgment unconditionally for feedback consumers (SMX panel lighting),
        // before the on-screen column-flash mask gate below.
        self.display.visual_feedback.last_tap_judgments[column] = Some(ColumnTapJudgment {
            grade,
            blue_fantastic,
            at_screen_s: self.boundary.total_elapsed_in_screen,
        });
        let player = self.player_for_col(column);
        if !self.column_flash_enabled_for_player(player, grade, blue_fantastic) {
            return;
        }
        self.display.visual_feedback.set_column_flash(
            column,
            Some(ActiveColumnFlash {
                grade,
                blue_fantastic,
                started_at_screen_s: self.boundary.total_elapsed_in_screen,
            }),
        );
    }

    #[inline(always)]
    pub fn trigger_column_flash_for_grade(&mut self, column: usize, grade: JudgeGrade) {
        self.trigger_column_flash(column, grade, false);
    }

    #[inline(always)]
    pub fn trigger_column_flash_for_judgment(
        &mut self,
        player_idx: usize,
        column: usize,
        judgment: &Judgment,
    ) {
        let blue_fantastic = judgment.grade == JudgeGrade::Fantastic
            && !self.tap_judgment_uses_bright_explosion(player_idx, judgment);
        self.trigger_column_flash(column, judgment.grade, blue_fantastic);
    }

    #[inline(always)]
    pub fn spawn_tap_explosion_for_grade(
        &mut self,
        column: usize,
        grade: JudgeGrade,
        bright: bool,
    ) {
        let Some(window_key) = grade_to_window(grade) else {
            return;
        };
        self.note_field_did_tap_note(column, window_key, bright);
    }

    #[inline(always)]
    pub fn trigger_hold_explosion(&mut self, column: usize) {
        // Hold success uses the noteskin's `HeldCommand` (matching ITGMania), which
        // is plumbed through the parser as the "Held" pseudo-window.
        self.spawn_tap_explosion(column, "Held", false);
    }

    fn notify_hold_judgment(&mut self, player: usize, note_index: usize, result: HoldResult) {
        if let Some(mut callback) = self.hold_judgment_callback.take() {
            callback(self, player, note_index, result);
            self.hold_judgment_callback = Some(callback);
        }
    }

    pub fn handle_hold_let_go(
        &mut self,
        column: usize,
        note_index: usize,
        let_go_time_ns: SongTimeNs,
    ) {
        let player = self.player_for_col(column);
        let scoring_blocked = self.autoplay_blocks_scoring();
        let note_type = self.chart_runtime.notes[note_index].note_type;
        let player_dead = self.player_score_is_blocked(player);
        let Some(update) = apply_hold_let_go_update(
            self.chart_runtime.notes[note_index].hold.as_mut(),
            &mut self.hold_runtime.hold_decay_active,
            &mut self.hold_runtime.decaying_hold_indices,
            note_index,
            note_type,
            let_go_time_ns,
            scoring_blocked,
            player_dead,
        ) else {
            return;
        };
        self.notify_hold_judgment(player, note_index, update.result);
        let mut player_state = hold_resolution_player_state(&self.players_runtime.players[player]);
        let player_update =
            apply_hold_let_go_player_state(&mut player_state, update.stats_update, scoring_blocked);
        apply_hold_resolution_player_state(&mut self.players_runtime.players[player], player_state);
        if !scoring_blocked {
            let failed = self.players_runtime.players[player].stage_failed;
            self.players_runtime.players[player].stage_score.hold(update.result, failed);
        }
        if !scoring_blocked && let Some(routine) = self.players_runtime.routine.as_mut() {
            routine.hold(note_type, update.result);
        }
        if update.effects.show_judgment {
            self.mark_autoplay_judged(player);
            self.display.hold_feedback.set_hold_judgment(
                column,
                Some(hold_judgment_render_info(
                    update.result,
                    self.boundary.total_elapsed_in_screen,
                )),
            );
        }
        if player_update.apply_life_change {
            let current_music_time = self.current_music_time_seconds();
            self.apply_player_life_event(
                player,
                current_music_time,
                player_update.life_delta,
                CourseLifeEvent::HoldLetGo,
            );
            self.share_routine_life(player);
        }
        if player_update.capture_failed_ex_score_inputs {
            self.capture_failed_ex_score_inputs(player, self.player_blue_window_ms(player));
        }
        if hold_resolution_updates_grade_totals(
            update.result,
            player_update.stats_update,
            self.player_score_is_blocked(player),
        ) {
            update_itg_grade_totals(&mut self.players_runtime.players[player]);
        }
        let combo_milestones_enabled =
            self.profiles_runtime.profiles[player].combo_milestones_enabled();
        apply_combo_update(
            &mut self.players_runtime.players[player],
            player_update.combo_update,
            combo_milestones_enabled,
        );
        self.record_ghost_judgment(player);
        if update.effects.reset_receptor_glow {
            self.display.receptor_feedback.clear_lift_glow(column);
        }
    }

    pub fn handle_hold_success(&mut self, column: usize, note_index: usize) {
        let player = self.player_for_col(column);
        let scoring_blocked = self.autoplay_blocks_scoring();
        let note_type = self.chart_runtime.notes[note_index].note_type;
        let score_before_life = self.life_changed_callback.is_some();
        let player_dead = if score_before_life {
            self.players_runtime.players[player].stage_failed
        } else {
            self.player_score_is_blocked(player)
        };
        let Some(update) = apply_hold_success_update(
            self.chart_runtime.notes[note_index].hold.as_mut(),
            &mut self.hold_runtime.hold_decay_active,
            note_index,
            note_type,
            scoring_blocked,
            player_dead,
        ) else {
            return;
        };
        // Player::UpdateHoldNotes sends SetHoldJudgment before HandleHoldScore,
        // even when autoplay suppresses points and normal meter changes.
        self.notify_hold_judgment(player, note_index, update.result);
        let mut player_state = hold_resolution_player_state(&self.players_runtime.players[player]);
        let player_update = apply_hold_success_player_state(
            &mut player_state,
            update.stats_update,
            scoring_blocked,
        );
        apply_hold_resolution_player_state(&mut self.players_runtime.players[player], player_state);
        if !scoring_blocked {
            let failed = self.players_runtime.players[player].stage_failed;
            self.players_runtime.players[player].stage_score.hold(update.result, failed);
        }
        if !scoring_blocked && let Some(routine) = self.players_runtime.routine.as_mut() {
            routine.hold(note_type, update.result);
        }
        // Native HandleHoldScore publishes actual dance points before Player
        // changes life. A synchronous LifeChanged listener must see this Held
        // score even though its life history still describes the prior meter.
        if score_before_life && hold_resolution_updates_grade_totals(
            update.result,
            player_update.stats_update,
            self.players_runtime.players[player].stage_failed,
        ) {
            update_itg_grade_totals(&mut self.players_runtime.players[player]);
        }
        if player_update.apply_life_change {
            let current_music_time = self.current_music_time_seconds();
            self.apply_player_life_event(
                player,
                current_music_time,
                player_update.life_delta,
                CourseLifeEvent::HoldHeld,
            );
            self.share_routine_life(player);
        }
        if player_update.capture_failed_ex_score_inputs {
            self.capture_failed_ex_score_inputs(player, self.player_blue_window_ms(player));
        }
        if !score_before_life && hold_resolution_updates_grade_totals(
            update.result,
            player_update.stats_update,
            self.player_score_is_blocked(player),
        ) {
            update_itg_grade_totals(&mut self.players_runtime.players[player]);
        }
        let combo_milestones_enabled =
            self.profiles_runtime.profiles[player].combo_milestones_enabled();
        apply_combo_update(
            &mut self.players_runtime.players[player],
            player_update.combo_update,
            combo_milestones_enabled,
        );
        self.record_ghost_judgment(player);
        if update.effects.trigger_hold_explosion {
            self.trigger_hold_explosion(column);
        }
        if update.effects.show_judgment {
            self.mark_autoplay_judged(player);
            self.display.hold_feedback.set_hold_judgment(
                column,
                Some(hold_judgment_render_info(
                    update.result,
                    self.boundary.total_elapsed_in_screen,
                )),
            );
        }
    }

    fn handle_hold_missed(&mut self, column: usize, note_index: usize) {
        let player = self.player_for_col(column);
        self.notify_hold_judgment(player, note_index, HoldResult::Missed);
        self.mark_autoplay_judged(player);
        let stats_update = hold_result_stats_update(
            self.chart_runtime.notes[note_index].note_type,
            HoldResult::Missed,
            self.autoplay_blocks_scoring(),
            self.player_score_is_blocked(player),
        );
        let mut stats = hold_result_stats_state(&self.players_runtime.players[player]);
        apply_hold_result_stats_update(&mut stats, stats_update);
        set_hold_result_stats_state(&mut self.players_runtime.players[player], stats);
        if !self.autoplay_blocks_scoring()
            && let Some(routine) = self.players_runtime.routine.as_mut()
        {
            routine.hold(
                self.chart_runtime.notes[note_index].note_type,
                HoldResult::Missed,
            );
        }
        self.record_ghost_judgment(player);
        self.display.hold_feedback.set_hold_judgment(
            column,
            Some(hold_judgment_render_info(
                HoldResult::Missed,
                self.boundary.total_elapsed_in_screen,
            )),
        );
    }

    #[inline(always)]
    fn resolve_active_hold(&mut self, column: usize, resolution: ActiveHoldResolution) {
        match resolution {
            ActiveHoldResolution::LetGo {
                note_index,
                time_ns,
            } => self.handle_hold_let_go(column, note_index, time_ns),
            ActiveHoldResolution::Success { note_index } => {
                self.handle_hold_success(column, note_index);
            }
        }
    }

    #[inline(always)]
    pub fn start_active_hold(
        &mut self,
        column: usize,
        note_index: usize,
        start_time_ns: SongTimeNs,
        end_time_ns: SongTimeNs,
        current_time_ns: SongTimeNs,
    ) {
        if column >= self.setup.num_cols {
            return;
        }
        let player = self.player_for_col(column);
        let rate = self.music_rate();
        // A fast same-column hold jack can hit the next head early while the
        // previous hold is still alive. ITG stores hold state per TapNote; settle
        // the previous non-overlapping hold before replacing this column slot.
        if let Some(event) = settle_replaced_active_hold_column(
            &mut self.hold_runtime.active_holds,
            &mut self.chart_runtime.notes,
            column,
            note_index,
            start_time_ns,
            &self.timing_runtime.timing_players[player],
            rate,
        ) {
            self.resolve_active_hold(event.column, event.resolution);
        }
        let _ = start_active_hold_column(
            &mut self.hold_runtime.active_holds,
            &mut self.chart_runtime.notes,
            column,
            note_index,
            start_time_ns,
            end_time_ns,
            current_time_ns,
        );
        self.hold_runtime.sync_active_hold_col(column);
    }

    #[inline(always)]
    pub fn integrate_active_hold_to_time(&mut self, column: usize, target_time_ns: SongTimeNs) {
        if column >= self.setup.num_cols || song_time_ns_invalid(target_time_ns) {
            return;
        }

        let player = self.player_for_col(column);
        let rate = self.music_rate();
        if self.setup.session.play_style.is_pump() {
            let Some(active) = self.hold_runtime.active_holds[column].as_mut() else {
                return;
            };
            let note_index = active.note_index;
            let Some(note) = self.chart_runtime.notes.get_mut(note_index) else {
                return;
            };
            let Some(hold) = note.hold.as_mut() else {
                return;
            };
            advance_pump_active_hold_to_time(
                active,
                hold,
                &self.timing_runtime.timing_players[player],
                note.row_index,
                note.beat,
                target_time_ns,
                rate,
            );
            return;
        }
        let resolution = integrate_active_hold_column(
            &mut self.hold_runtime.active_holds,
            &mut self.chart_runtime.notes,
            column,
            &self.timing_runtime.timing_players[player],
            target_time_ns,
            rate,
        );
        self.hold_runtime.sync_active_hold_col(column);
        if let Some(resolution) = resolution {
            self.resolve_active_hold(column, resolution);
        }
    }

    pub fn update_active_holds(&mut self, inputs: &[bool; MAX_COLS], current_time_ns: SongTimeNs) {
        let active_mask = self.hold_runtime.active_hold_mask();
        if active_mask == 0 {
            return;
        }
        if self.setup.session.play_style.is_pump() {
            for column in 0..self.setup.num_cols.min(MAX_COLS) {
                self.update_pump_active_hold(column, inputs[column], current_time_ns);
            }
            return;
        }
        let timing_players: [&_; MAX_PLAYERS] =
            std::array::from_fn(|player| self.timing_runtime.timing_players[player].as_ref());
        let live_autoplay = self.live_autoplay_enabled();
        let rate = self.music_rate();
        let mut events = [None; MAX_COLS];
        let update = update_active_hold_columns_masked(
            &mut self.hold_runtime.active_holds,
            active_mask,
            &mut self.chart_runtime.notes,
            inputs,
            self.setup.num_cols,
            self.setup.cols_per_player,
            self.setup.num_players,
            &timing_players,
            current_time_ns,
            rate,
            live_autoplay,
            &mut events,
        );
        self.hold_runtime
            .set_active_hold_mask(update.remaining_mask);
        for event in events.iter().take(update.event_count).flatten() {
            self.resolve_active_hold(event.column, event.resolution);
        }
    }

    fn autoplay_roll_frame_notes(&self) -> [Option<usize>; MAX_COLS] {
        let mut notes = [None; MAX_COLS];
        let mut mask = self.hold_runtime.active_roll_mask();
        while mask != 0 {
            let column = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            notes[column] = self.hold_runtime.active_holds[column].as_ref().map(|hold| hold.note_index);
        }
        notes
    }

    fn advance_autoplay_roll_frame(
        &mut self,
        previous_roll_notes: &[Option<usize>; MAX_COLS],
        music_time_ns: SongTimeNs,
        delta_time: f32,
    ) {
        if !self.live_autoplay_enabled() || self.setup.session.play_style.is_pump() {
            return;
        }
        let mut mask = self.hold_runtime.active_roll_mask();
        while mask != 0 {
            let column = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let Some(active) = self.hold_runtime.active_holds[column].as_mut() else { continue; };
            let note = &mut self.chart_runtime.notes[active.note_index];
            let Some(hold) = note.hold.as_mut() else { continue; };
            // CrossedRows starts new rolls after UpdateHoldNotes. Identify an
            // already-judged head by note identity: the audio clock can move
            // backward across its timestamp without making it a new head.
            if previous_roll_notes[column] == Some(active.note_index) && !active.let_go {
                let player = player_index_for_column(self.setup.num_players, self.setup.cols_per_player, column);
                let timing = &self.timing_runtime.timing_players[player];
                let beat = timing.get_beat_for_time(song_time_ns_to_seconds(music_time_ns));
                // Native hold logic is bounded by the current rounded row,
                // including when a clock correction crosses the head again.
                if beat_to_note_row(beat) >= beat_to_note_row(note.beat) {
                    advance_hold_last_held(hold, timing, beat, note.row_index, note.beat);
                    active.life = (active.life - delta_time / deadsync_rules::note::TIMING_WINDOW_SECONDS_ROLL).max(0.0);
                    hold.life = active.life;
                }
            }
            // The ordinary hold pass still resolves the tail or LetGo, but
            // must not subtract a second interval from the music clock.
            active.last_update_time_ns = music_time_ns.max(active.start_time_ns);
        }
    }

    fn update_pump_active_hold(
        &mut self,
        column: usize,
        lane_pressed: bool,
        target_time_ns: SongTimeNs,
    ) {
        let live_autoplay = self.live_autoplay_enabled();
        let rate = self.music_rate();
        let Some(active) = self.hold_runtime.active_holds[column].as_mut() else {
            return;
        };
        active.is_pressed = active_hold_counts_as_pressed(live_autoplay, lane_pressed);
        let note_index = active.note_index;
        let Some(note) = self.chart_runtime.notes.get_mut(note_index) else {
            return;
        };
        let Some(hold) = note.hold.as_mut() else {
            return;
        };
        let player =
            player_index_for_column(self.setup.num_players, self.setup.cols_per_player, column);
        advance_pump_active_hold_to_time(
            active,
            hold,
            &self.timing_runtime.timing_players[player],
            note.row_index,
            note.beat,
            target_time_ns,
            rate,
        );
    }

    fn advance_pump_holds_for_player(
        &mut self,
        player: usize,
        inputs: &[bool; MAX_COLS],
        target_time_ns: SongTimeNs,
    ) {
        let (col_start, col_end) = self.player_col_range(player);
        for column in col_start..col_end.min(MAX_COLS) {
            self.update_pump_active_hold(column, inputs[column], target_time_ns);
        }
    }

    fn start_unstepped_pump_hold(&mut self, event: PumpHoldEvent, lane_pressed: bool) {
        let note_index = event.note_index.get();
        let column = usize::from(event.column);
        let Some(end_time_ns) = self
            .chart_runtime
            .hold_end_time_cache_ns
            .get(note_index)
            .copied()
            .and_then(cached_hold_end_time_ns)
        else {
            return;
        };
        self.start_active_hold(
            column,
            note_index,
            event.time_ns,
            end_time_ns,
            event.time_ns,
        );
        let initial_life = if lane_pressed {
            MAX_HOLD_LIFE
        } else {
            PUMP_INITIAL_HOLD_LIFE
        };
        if let Some(active) = self.hold_runtime.active_holds[column].as_mut()
            && active.note_index == note_index
        {
            active.life = initial_life;
            active.is_pressed = lane_pressed;
            active.last_update_time_ns = event.time_ns;
        }
        if let Some(hold) = self.chart_runtime.notes[note_index].hold.as_mut() {
            hold.life = initial_life;
            hold.let_go_started_at = None;
            hold.let_go_starting_life = 0.0;
        }
    }

    fn apply_pump_checkpoint(&mut self, player: usize, row_start: usize, row_end: usize) {
        let mut held = 0u32;
        let mut missed = 0u32;
        let mut held_columns = 0 as LaneMask;
        let mut has_tap = false;
        for event_ix in row_start..row_end {
            let event = self.hold_runtime.pump_events[event_ix];
            if event.kind != PumpHoldEventKind::Checkpoint {
                continue;
            }
            has_tap |= event.has_tap;
            let note_index = event.note_index.get();
            let column = usize::from(event.column);
            let active_held =
                self.hold_runtime.active_holds[column]
                    .as_ref()
                    .is_some_and(|active| {
                        active.note_index == note_index && active.life > 0.0 && !active.let_go
                    });
            if active_held {
                held = held.saturating_add(1);
                held_columns |= 1 << column;
                self.hold_runtime.pump_checkpoint_hits[note_index] =
                    self.hold_runtime.pump_checkpoint_hits[note_index].saturating_add(1);
            } else {
                missed = missed.saturating_add(1);
                self.hold_runtime.pump_checkpoint_misses[note_index] =
                    self.hold_runtime.pump_checkpoint_misses[note_index].saturating_add(1);
            }
        }
        if held.saturating_add(missed) == 0 || has_tap {
            return;
        }

        let checkpoint_hit = missed == 0;
        if checkpoint_hit {
            let mut columns = held_columns;
            while columns != 0 {
                let column = columns.trailing_zeros() as usize;
                columns &= columns - 1;
                self.trigger_hold_explosion(column);
            }
        }
        if self.autoplay_blocks_scoring() {
            return;
        }

        let checkpoint_beat =
            note_row_to_beat(self.hold_runtime.pump_events[row_start].row_index.get() as i32);
        let (combo_multiplier, miss_combo_multiplier) = combo_multipliers_at_beat(
            &self.source.gameplay_charts[player].timing_segments.combos,
            checkpoint_beat,
        );
        if let Some(routine) = self.players_runtime.routine.as_mut() {
            routine.checkpoint(held, missed, combo_multiplier, miss_combo_multiplier);
        }
        if self.player_score_is_blocked(player) {
            return;
        }
        let grade = if checkpoint_hit {
            JudgeGrade::Fantastic
        } else {
            JudgeGrade::Miss
        };
        let combo_milestones_enabled =
            self.profiles_runtime.profiles[player].combo_milestones_enabled();
        let player_runtime = &mut self.players_runtime.players[player];
        if checkpoint_hit {
            player_runtime.checkpoints_hit = player_runtime.checkpoints_hit.saturating_add(1);
        } else {
            player_runtime.checkpoints_missed = player_runtime.checkpoints_missed.saturating_add(1);
        }
        let mut combo_state = player_combo_state(player_runtime);
        let previous_combo = combo_state.combo;
        let combo_update = combo::apply_row_combo_state(
            &mut combo_state,
            grade,
            combo_multiplier,
            miss_combo_multiplier,
        );
        write_player_combo_state(player_runtime, combo_state);
        update_itg_grade_totals(player_runtime);
        // Native checkpoint handling updates ComboList before ChangeLife;
        // PlayerStageStats:MaxCombo reads that list during the notification.
        let checkpoint_second =
            song_time_ns_to_seconds(self.hold_runtime.pump_events[row_start].time_ns);
        player_runtime.record_combo(previous_combo, checkpoint_second);
        let life_delta = if checkpoint_hit {
            deadsync_rules::life::LIFE_HELD
        } else {
            deadsync_rules::life::LIFE_LET_GO
        };
        self.apply_player_life_event(
            player,
            checkpoint_second,
            life_delta,
            if checkpoint_hit {
                CourseLifeEvent::CheckpointHit
            } else {
                CourseLifeEvent::CheckpointMiss
            },
        );
        let player_runtime = &mut self.players_runtime.players[player];
        apply_combo_update(player_runtime, combo_update, combo_milestones_enabled);
        self.share_routine_life(player);
        if !checkpoint_hit {
            self.capture_failed_ex_score_inputs(player, self.player_blue_window_ms(player));
        }
    }

    fn queue_pump_hold_tail(&mut self, note_index: usize) {
        let Some(pending) = self.hold_runtime.pump_pending_tail.get_mut(note_index) else {
            return;
        };
        if !*pending {
            *pending = true;
            self.hold_runtime.pump_pending_tail_indices.push(note_index);
        }
    }

    fn resolve_pump_hold_tail_ready(&mut self, note_index: usize, column: usize) {
        let active_life = self.hold_runtime.active_holds[column]
            .as_ref()
            .filter(|active| active.note_index == note_index)
            .map_or(0.0, |active| active.life);
        let note_type = self.chart_runtime.notes[note_index].note_type;
        let head_hit = self.chart_runtime.notes[note_index]
            .result
            .as_ref()
            .is_some_and(|judgment| judgment.grade != JudgeGrade::Miss);
        let hits = self.hold_runtime.pump_checkpoint_hits[note_index];
        let misses = self.hold_runtime.pump_checkpoint_misses[note_index];
        let held = match note_type {
            NoteType::Hold => misses == 0 && (hits > 0 || head_hit),
            NoteType::Roll => active_life > 0.0,
            _ => false,
        };
        self.hold_runtime.pump_pending_tail[note_index] = false;
        if self.hold_runtime.active_holds[column]
            .as_ref()
            .is_some_and(|active| active.note_index == note_index)
        {
            self.hold_runtime.active_holds[column] = None;
            self.hold_runtime.sync_active_hold_col(column);
        }
        if let Some(hold) = self.chart_runtime.notes[note_index].hold.as_mut() {
            hold.life = active_life;
        }
        if held {
            self.handle_hold_success(column, note_index);
        } else {
            let tail_time_ns =
                cached_hold_end_time_ns(self.chart_runtime.hold_end_time_cache_ns[note_index])
                    .unwrap_or(self.clock.song_position.current_music_time_ns);
            self.handle_hold_let_go(column, note_index, tail_time_ns);
            self.hold_runtime.hold_decay_active[note_index] = false;
        }
        // Pump themes hide the terminal hold judgment while retaining its score,
        // life change, statistics, and Held explosion.
        self.display.hold_feedback.set_hold_judgment(column, None);
    }

    fn resolve_pump_hold_tail(&mut self, event: PumpHoldEvent) {
        let note_index = event.note_index.get();
        if self.chart_runtime.notes[note_index].result.is_none() {
            self.queue_pump_hold_tail(note_index);
            return;
        }
        self.resolve_pump_hold_tail_ready(note_index, usize::from(event.column));
    }

    fn resolve_pending_pump_hold_tails(&mut self) {
        let mut index = 0;
        while index < self.hold_runtime.pump_pending_tail_indices.len() {
            let note_index = self.hold_runtime.pump_pending_tail_indices[index];
            if self
                .chart_runtime
                .notes
                .get(note_index)
                .is_none_or(|note| note.result.is_none())
            {
                index += 1;
                continue;
            }
            let column = self.chart_runtime.notes[note_index].column;
            self.resolve_pump_hold_tail_ready(note_index, column);
            self.hold_runtime
                .pump_pending_tail_indices
                .swap_remove(index);
        }
    }

    fn process_pump_hold_events_until(
        &mut self,
        music_time_ns: SongTimeNs,
        inputs: &[bool; MAX_COLS],
    ) {
        while self.hold_runtime.pump_event_cursor < self.hold_runtime.pump_events.len() {
            let row_start = self.hold_runtime.pump_event_cursor;
            let first = self.hold_runtime.pump_events[row_start];
            if first.time_ns > music_time_ns {
                break;
            }
            let mut row_end = row_start + 1;
            while row_end < self.hold_runtime.pump_events.len() {
                let event = self.hold_runtime.pump_events[row_end];
                if (event.time_ns, event.row_index, event.player)
                    != (first.time_ns, first.row_index, first.player)
                {
                    break;
                }
                row_end += 1;
            }
            self.hold_runtime.pump_event_cursor = row_end;
            self.advance_pump_holds_for_player(usize::from(first.player), inputs, first.time_ns);

            for event_ix in row_start..row_end {
                let event = self.hold_runtime.pump_events[event_ix];
                if event.kind != PumpHoldEventKind::Head {
                    continue;
                }
                let note_index = event.note_index.get();
                let column = usize::from(event.column);
                let lane_pressed = self.live_autoplay_enabled() || inputs[column];
                let active_matches = self.hold_runtime.active_holds[column]
                    .as_ref()
                    .is_some_and(|active| active.note_index == note_index);
                if !active_matches {
                    self.start_unstepped_pump_hold(event, lane_pressed);
                }
            }
            self.apply_pump_checkpoint(usize::from(first.player), row_start, row_end);
            for event_ix in row_start..row_end {
                let event = self.hold_runtime.pump_events[event_ix];
                if event.kind == PumpHoldEventKind::Tail {
                    self.resolve_pump_hold_tail(event);
                }
            }
        }
    }

    fn process_pump_hold_events(
        &mut self,
        previous_music_time_ns: SongTimeNs,
        music_time_ns: SongTimeNs,
        inputs: &[bool; MAX_COLS],
    ) {
        if !self.setup.session.play_style.is_pump() {
            return;
        }
        if music_time_ns < previous_music_time_ns {
            self.hold_runtime.reanchor_pump_events(music_time_ns);
            return;
        }
        self.process_pump_hold_events_until(music_time_ns, inputs);
    }

    fn process_pump_hold_events_before_input(&mut self, music_time_ns: SongTimeNs) {
        if !self.setup.session.play_style.is_pump() {
            return;
        }
        let pressed_lane_mask = self.control.input_state.pressed_lane_mask()
            & input_lane_mask(self.setup.num_cols.min(MAX_COLS));
        let inputs = lane_inputs_from_mask(pressed_lane_mask, self.setup.num_cols.min(MAX_COLS));
        self.process_pump_hold_events_until(music_time_ns, &inputs);
    }

    #[inline(always)]
    pub fn resolve_pending_missed_holds(&mut self, current_time_ns: SongTimeNs) {
        if self.hold_runtime.pending_missed_hold_indices.is_empty() {
            return;
        }
        let mut player_rows = [0; MAX_PLAYERS];
        for (player, row) in player_rows.iter_mut().enumerate().take(self.setup.num_players) {
            let position = self.timing_runtime.time_to_beat_caches.notefield_search_info(
                player, &self.timing_runtime.timing_players[player], current_time_ns);
            *row = beat_to_note_row(position.beat);
        }
        let mut current_rows_by_column = [0; MAX_COLS];
        let mut score_missed_holds_rolls_by_column = [false; MAX_COLS];
        for col in 0..self.setup.num_cols.min(MAX_COLS) {
            let player = self.player_for_col(col);
            current_rows_by_column[col] = player_rows[player];
            score_missed_holds_rolls_by_column[col] =
                self.progress.stage.score_missed_holds_rolls[player];
        }
        let mut events = [None; 8];
        loop {
            let update = collect_pending_missed_hold_resolutions(
                &self.chart_runtime.notes,
                &mut self.hold_runtime.pending_missed_hold_resolution,
                &mut self.hold_runtime.pending_missed_hold_indices,
                current_time_ns,
                &current_rows_by_column[..self.setup.num_cols.min(MAX_COLS)],
                &score_missed_holds_rolls_by_column[..self.setup.num_cols.min(MAX_COLS)],
                &mut events,
            );
            for event in events.iter().take(update.event_count).flatten() {
                let event = *event;
                match event.resolution {
                    PendingMissedHoldResolution::None => {}
                    PendingMissedHoldResolution::ShowMissedFeedback => {
                        self.handle_hold_missed(event.column, event.note_index);
                    }
                    PendingMissedHoldResolution::ScoreLetGo => {
                        self.handle_hold_let_go(event.column, event.note_index, event.time_ns);
                    }
                }
            }
            if update.finished || update.event_count == 0 {
                break;
            }
        }
    }

    #[inline(always)]
    pub fn spawn_tap_explosion(&mut self, column: usize, window_key: &'static str, bright: bool) {
        let player = self.player_for_col(column);
        if !self.tap_explosion_enabled_for_player(player, window_key) {
            return;
        }
        let local_col = local_column_for_field(self.setup.cols_per_player, column);
        let spawn_duration = self
            .display
            .noteskin_effects
            .tap_explosion_duration(player, local_col, window_key, bright);
        if let Some(duration) = spawn_duration {
            let effect_started_at_screen_s = self.display.visual_feedback.tap_effect_start(
                column,
                window_key,
                bright,
                self.boundary.total_elapsed_in_screen,
            );
            self.display.visual_feedback.set_tap_explosion(
                column,
                Some(ActiveTapExplosion {
                    window: window_key,
                    bright,
                    elapsed: 0.0,
                    duration,
                    start_beat: self.clock.song_position.current_beat,
                    effect_started_at_screen_s,
                }),
            );
        }
    }

    #[inline(always)]
    fn spawn_mine_explosion(&mut self, column: usize) {
        let player = self.player_for_col(column);
        let duration = self
            .display
            .noteskin_effects
            .mine_explosion_duration(player);
        self.display.visual_feedback.set_mine_explosion(
            column,
            Some(ActiveMineExplosion {
                elapsed: 0.0,
                duration,
                started_at_screen_s: self.boundary.total_elapsed_in_screen,
            }),
        );
    }

    #[inline(always)]
    pub fn trigger_mine_explosion(&mut self, column: usize) {
        self.note_field_did_tap_note(column, "HitMine", false);
        if self.setup.config.mine_hit_sound {
            let player = self.player_for_col(column) as u8;
            self.push_audio_command(GameplayAudioCommand::PlayPreloadedMineSfx {
                path: "assets/sounds/boom.ogg",
                player,
                two_players: self.setup.num_players == 2,
            });
        }
    }

    /// Invoke the screen's engine callback before rendering. Its return values
    /// change only the ghost column, score and brightness, as in NoteField.cpp.
    fn note_field_did_tap_note(&mut self, column: usize, score: &'static str, bright: bool) {
        let player = self.player_for_col(column);
        let mut tap = GameplayNoteFieldTap {
            player, column: local_column_for_field(self.setup.cols_per_player, column),
            score, bright,
        };
        if let Some(mut callback) = self.note_field_tap_callback.take() {
            tap = callback(self, tap);
            self.note_field_tap_callback = Some(callback);
        }
        let column = player * self.setup.cols_per_player + tap.column;
        if tap.column >= self.setup.cols_per_player { return; }
        match tap.score {
            "HitMine" => self.spawn_mine_explosion(column),
            "W1" | "W2" | "W3" | "W4" | "W5" | "Miss" =>
                self.spawn_tap_explosion(column, tap.score, tap.bright),
            _ => {},
        }
    }

    #[inline(always)]
    pub fn trigger_tap_judgment_explosion(
        &mut self,
        player_idx: usize,
        column: usize,
        judgment: &Judgment,
    ) {
        self.trigger_column_flash_for_judgment(player_idx, column, judgment);
        let Some(window_key) = grade_to_window(judgment.grade) else {
            return;
        };
        let bright = self.tap_judgment_uses_bright_explosion(player_idx, judgment);
        self.note_field_did_tap_note(column, window_key, bright);
    }

    #[inline(always)]
    pub fn trigger_completed_row_tap_explosions(&mut self, player_idx: usize, note_index: usize) {
        let Some(plan) = ({
            let Some(row_entry) = row_entry_for_note(
                &self.chart_runtime.row_entries,
                &self.chart_runtime.row_indices.note_row_entry_indices,
                note_index,
            ) else {
                return;
            };
            completed_row_tap_feedback_plan(&self.chart_runtime.notes, row_entry)
        }) else {
            return;
        };

        for &note_index in &plan.note_indices[..plan.note_count] {
            let note = &self.chart_runtime.notes[note_index];
            let column = note.column;
            // NoteField::DidTapNote always starts the native ghost as well as
            // the Lua callback. Its zoom is sampled at draw time, so a flash
            // started on the final hidden tap grows back with the receptor.
            self.trigger_tap_judgment_explosion(player_idx, column, &plan.judgment);
        }
    }

    #[inline(always)]
    pub fn register_provisional_early_result(&mut self, note_index: usize, judgment: Judgment) {
        apply_provisional_early_note_result(
            &mut self.chart_runtime.notes,
            &mut self.chart_runtime.row_entries,
            &self.chart_runtime.row_indices.note_row_entry_indices,
            note_index,
            judgment,
        );
    }

    #[inline(always)]
    pub fn set_final_note_result(&mut self, note_index: usize, judgment: Judgment) {
        if judgment.grade != JudgeGrade::Miss
            && let Some(held_at_note) = self.hold_runtime.tap_miss_held_at_note.get_mut(note_index)
        {
            *held_at_note = false;
        }
        let update = apply_final_note_result_to_rows(
            &mut self.chart_runtime.notes,
            &mut self.chart_runtime.row_entries,
            &self.chart_runtime.row_indices.note_row_entry_indices,
            note_index,
            judgment,
            MAX_COLS,
        );
        if let Some(row_entry_index) = update.ready_row_entry {
            self.chart_runtime.row_indices.queue_judged_row(row_entry_index);
        }
        let effects = update.effects;
        if let Some(column) = effects.trigger_miss_flash_column {
            self.trigger_column_flash_for_grade(column, judgment.grade);
        }
        if let Some(column) = effects.held_miss_column {
            self.display.hold_feedback.set_held_miss(
                column,
                Some(held_miss_render_info(self.boundary.total_elapsed_in_screen)),
            );
        }
    }

    #[inline(always)]
    pub fn update_danger_fx(&mut self) {
        let now = self.boundary.total_elapsed_in_screen;
        for player in 0..self.setup.num_players {
            if self.profiles_runtime.profiles[player].hide_lifebar() {
                self.display.danger_fx.reset_player(player);
                continue;
            }

            let health = player_health_state(&self.players_runtime.players[player]);
            let hide_danger = self.profiles_runtime.profiles[player].hide_danger();
            self.display
                .danger_fx
                .update_player(player, health, now, hide_danger);
        }
    }

    #[inline(always)]
    pub fn tick_visual_effects(&mut self, delta_time: f32) {
        let lane_counts = *self.lane_input_counts();
        self.display.receptor_feedback.tick(
            &self.display.noteskin_effects,
            self.setup.num_cols,
            self.setup.num_players,
            self.setup.cols_per_player,
            &lane_counts,
            delta_time,
        );
        self.sync_receptor_target_pressed();
        self.display.toggle_flash.tick(delta_time);
        for player in 0..self.setup.num_players {
            if self.profiles_runtime.profiles[player].combo_milestones_enabled() {
                tick_player_combo_milestones(&mut self.players_runtime.players[player], delta_time);
            }
        }
        let now = self.boundary.total_elapsed_in_screen;
        self.display.visual_feedback.tick(delta_time, now);
        self.display.hold_feedback.tick(now);
    }

    pub fn finalize_completed_mines(&mut self) {
        self.dispatch_avoided_mine_judgments();
        let mines_hit: [u32; MAX_PLAYERS] = std::array::from_fn(|player| {
            self.players_runtime
                .players
                .get(player)
                .map(player_mines_hit)
                .unwrap_or(0)
        });
        let update = finalize_completed_mine_avoidance_for_players(
            &mut self.chart_runtime.notes,
            self.chart_runtime.note_ranges.ranges(),
            &self.progress.chart_totals.mines_total,
            &mines_hit,
            self.setup.num_players,
        );
        for player in 0..update.players_finalized {
            let newly_avoided = update.mines_avoided[player]
                .saturating_sub(self.players_runtime.players[player].mines_avoided);
            set_player_mines_avoided(
                &mut self.players_runtime.players[player],
                update.mines_avoided[player],
            );
            for _ in 0..newly_avoided {
                self.record_ghost_judgment(player);
            }
        }
    }

    #[inline(always)]
    pub fn score_rows_finalized(&self) -> bool {
        score_rows_finalized_for_players(
            &self.chart_runtime.row_entries,
            &self.chart_runtime.row_indices.row_entry_ranges,
            self.setup.num_players,
        )
    }

    /// Music time whose automatic misses and mine avoids can be finalized.
    /// A live queue without a correlated drain boundary is not settled yet.
    pub fn settled_music_time_ns(&self, music_time_ns: SongTimeNs) -> Option<SongTimeNs> {
        if song_time_ns_invalid(music_time_ns) {
            return None;
        }
        self.input_resolution_delay_ns()
            .map(|delay| clamp_song_time_ns(i128::from(music_time_ns) - i128::from(delay)))
    }

    fn input_resolution_delay_ns(&self) -> Option<SongTimeNs> {
        if self.progress.replay.mode
            || self.live_autoplay_enabled()
            || self.control.input_state.drain == GameplayInputDrain::Direct
        {
            return Some(0);
        }
        let drain_timing = self.control.input_state.drain_timing?;
        let players = self.setup.num_players.min(MAX_PLAYERS);
        // Setup and timing fields can change independently of the audio snapshot.
        let key = GameplayInputSettlementKey {
            debounce_bits: self.setup.config.input_debounce_seconds.to_bits(),
            // Buffered audio can retain the previous rate after a rate change.
            audio_rate_bits: drain_timing.seconds_per_second.to_bits(),
            step_resolution_distance_ns: self.timing_runtime.step_resolution_distance_ns,
            players,
            press_windows: std::array::from_fn(|player| {
                if player < players {
                    let timing = &self.timing_runtime.player_judgment_timing[player];
                    [
                        timing.largest_tap_window_music_ns,
                        timing.profile_music_ns.mine_window_ns,
                    ]
                } else {
                    [0; 2]
                }
            }),
        };
        let settlement = self
            .input_settlement
            .get()
            .filter(|cached| cached.key == key)
            .unwrap_or_else(|| {
                let settlement = GameplayInputSettlement::new(key);
                self.input_settlement.set(Some(settlement));
                settlement
            });
        Some(
            drain_timing
                .lag_music_ns
                .saturating_add(settlement.debounce_music_ns)
                .saturating_sub(settlement.margin_ns)
                .max(0),
        )
    }

    fn next_note_aging_rows(&self) -> [Option<usize>; MAX_PLAYERS] {
        let active_players = self.setup.num_players.min(MAX_PLAYERS);
        let GameplayChartRuntimeState {
            notes,
            note_time_cache_ns,
            note_ranges,
            mine_scan,
            ..
        } = &self.chart_runtime;
        std::array::from_fn(|player| {
            if player >= active_players {
                return None;
            }
            let tap = next_time_based_tap_miss_row(
                notes,
                note_time_cache_ns.len(),
                mine_scan.next_tap_miss_cursor[player],
                player_note_range_for_ranges(note_ranges.ranges(), active_players, player),
            );
            let mine = mine_scan.mine_note_ix[player]
                .get(mine_scan.next_mine_ix_cursor[player])
                .map(|index| notes[index.get()].row_index);
            [tap, mine].into_iter().flatten().min()
        })
    }

    #[inline]
    fn note_aging_cutoff_rows_when_due(
        &mut self,
        music_time_ns: SongTimeNs,
    ) -> Option<[usize; MAX_PLAYERS]> {
        let next_rows = self.next_note_aging_rows();
        let timing = &mut self.timing_runtime;
        let player_refs = timing.timing_players.each_ref().map(Arc::as_ref);
        timing.time_to_beat_caches.note_aging_cutoff_rows_when_due(
            &player_refs,
            timing.step_resolution_distance_ns,
            music_time_ns,
            self.setup.num_players,
            next_rows,
        )
    }

    fn schedule_next_note_aging_deadline(&mut self, music_time_ns: SongTimeNs) {
        let next_rows = self.next_note_aging_rows();
        let timing = &mut self.timing_runtime;
        let seconds = missed_note_cutoff_seconds(music_time_ns, timing.step_resolution_distance_ns);
        let player_refs = timing.timing_players.each_ref().map(Arc::as_ref);
        timing
            .time_to_beat_caches
            .schedule_note_aging_deadline(&player_refs, seconds, next_rows);
    }

    #[inline(always)]
    fn missed_note_cutoff_rows(&mut self, music_time_ns: SongTimeNs) -> [usize; MAX_PLAYERS] {
        let num_players = self.setup.num_players;
        let GameplayTimingRuntimeState {
            timing_players,
            time_to_beat_caches,
            step_resolution_distance_ns,
            ..
        } = &mut self.timing_runtime;
        let player_refs = std::array::from_fn(|player| timing_players[player].as_ref());
        time_to_beat_caches.missed_note_cutoff_rows_with_distance(
            &player_refs,
            *step_resolution_distance_ns,
            music_time_ns,
            num_players,
        )
    }

    #[inline(always)]
    pub fn apply_time_based_mine_avoidance(&mut self, music_time_ns: SongTimeNs) {
        let cutoff_rows = self.missed_note_cutoff_rows(music_time_ns);
        self.apply_time_based_mine_avoidance_with_cutoff(music_time_ns, &cutoff_rows);
    }

    #[inline(always)]
    fn apply_time_based_mine_avoidance_with_cutoff(
        &mut self,
        music_time_ns: SongTimeNs,
        cutoff_rows: &[usize; MAX_PLAYERS],
    ) {
        if !time_based_mine_avoidance_work_ready_for_players(
            &self.chart_runtime.notes,
            &self.chart_runtime.mine_scan.mine_note_ix,
            &self.chart_runtime.mine_scan.next_mine_ix_cursor,
            cutoff_rows,
            self.setup.num_players,
        ) {
            // Song setup, seeks, and full scans keep both mine cursors paired.
            // With no due mine, neither cursor can change on this frame.
            return;
        }
        let music_time_sec = song_time_ns_to_seconds(music_time_ns);
        let log_mine_avoid = deadlib_log::log_enabled!(deadlib_log::Level::Trace);
        if !self.autoplay_blocks_scoring() || self.avoided_mine_judgment_callback.is_some() {
            for player in 0..self.setup.num_players.min(MAX_PLAYERS) {
                let start = self.chart_runtime.mine_scan.next_mine_ix_cursor[player];
                let indices = &self.chart_runtime.mine_scan.mine_note_ix[player];
                let end = mine_avoid_cursor_end(&self.chart_runtime.notes, indices, start, cutoff_rows[player]);
                for index in &indices[start.min(indices.len())..end] {
                    let note = &self.chart_runtime.notes[index.get()];
                    if mine_can_be_avoided(note) {
                        self.chart_runtime.mine_scan.pending_avoided_mine_judgments.push((player, note.column));
                    }
                }
            }
        }
        let player_updates = apply_time_based_mine_avoidance_for_players(
            &mut self.chart_runtime.notes,
            &self.chart_runtime.mine_scan.mine_note_ix,
            &self.chart_runtime.mine_scan.next_mine_ix_cursor,
            cutoff_rows,
            self.chart_runtime.note_ranges.ranges(),
            self.setup.num_players,
        );
        for player in 0..player_updates.players_scanned {
            let update = player_updates.updates[player];
            if let Some(event) = update.last_avoided {
                if log_mine_avoid {
                    let row_index = event.row_index;
                    let column = event.column;
                    deadlib_log::trace!(
                        "MINE AVOIDED: Row {row_index}, Col {column}, Time: {music_time_sec:.2}s"
                    );
                }
                self.set_last_mine_judgment(player, event.column, MineResult::Avoided);
            }
            if update.avoided_count > 0 {
                add_player_mines_avoided(
                    &mut self.players_runtime.players[player],
                    update.avoided_count,
                );
            }
            self.chart_runtime.mine_scan.next_mine_ix_cursor[player] = update.mine_end;
            self.chart_runtime.mine_scan.next_mine_avoid_cursor[player] =
                update.next_mine_avoid_cursor;
        }
    }

    #[inline(always)]
    pub fn apply_time_based_tap_misses(&mut self, music_time_ns: SongTimeNs) {
        let cutoff_rows = self.missed_note_cutoff_rows(music_time_ns);
        self.apply_time_based_tap_misses_with_cutoff(music_time_ns, &cutoff_rows);
    }

    #[inline(always)]
    fn apply_time_based_tap_misses_with_cutoff(
        &mut self,
        music_time_ns: SongTimeNs,
        cutoff_rows: &[usize; MAX_PLAYERS],
    ) {
        if !time_based_tap_miss_work_ready_for_players(
            &self.chart_runtime.notes,
            &self.chart_runtime.note_time_cache_ns,
            &self.chart_runtime.mine_scan.next_tap_miss_cursor,
            self.chart_runtime.note_ranges.ranges(),
            cutoff_rows,
            self.setup.num_players,
        ) {
            return;
        }
        let rate = normalized_song_rate(self.music_rate());
        let music_time_sec = song_time_ns_to_seconds(music_time_ns);
        let mut miss_events = [None; 16];
        loop {
            let update = collect_time_based_tap_misses_for_players(
                &mut self.chart_runtime.notes,
                &self.chart_runtime.note_time_cache_ns,
                &self.hold_runtime.tap_miss_held_at_note,
                &mut self.hold_runtime.hold_decay_active,
                &mut self.hold_runtime.decaying_hold_indices,
                &mut self.chart_runtime.mine_scan.next_tap_miss_cursor,
                self.chart_runtime.note_ranges.ranges(),
                cutoff_rows,
                music_time_ns,
                rate,
                &self.progress.stage.score_missed_holds_rolls,
                self.setup.num_players,
                &mut miss_events,
            );
            for player_event in miss_events.iter().take(update.event_count).flatten() {
                let player = player_event.player;
                let event = player_event.event;
                let pump_hold_miss = self.setup.session.play_style.is_pump()
                    && matches!(
                        self.chart_runtime.notes[event.note_index].note_type,
                        NoteType::Hold | NoteType::Roll
                    );
                if pump_hold_miss {
                    let column = self.chart_runtime.notes[event.note_index].column;
                    let active_life = self.hold_runtime.active_holds[column]
                        .as_ref()
                        .filter(|active| active.note_index == event.note_index)
                        .map_or(PUMP_INITIAL_HOLD_LIFE, |active| active.life);
                    if let Some(hold) = self.chart_runtime.notes[event.note_index].hold.as_mut() {
                        hold.result = None;
                        hold.life = active_life;
                    }
                    self.hold_runtime.hold_decay_active[event.note_index] = false;
                } else if event.queue_missed_hold_resolution {
                    self.queue_missed_hold_resolution(event.note_index);
                }
                self.set_final_note_result(event.note_index, event.judgment);
                let judgment_time_error_ms = event.judgment.time_error_ms;
                if deadlib_log::log_enabled!(deadlib_log::Level::Debug) {
                    let note_time = song_time_ns_to_seconds(event.note_time_ns);
                    let song_offset_s = self.clock.offsets.song_offset_seconds();
                    let global_offset_s = self.effective_player_global_offset_seconds(player);
                    let lead_in_s = self.clock.audio_clock.stream_lead_in_seconds(rate);
                    let stream_pos_s = self.clock.audio_clock.stream_position_seconds();
                    let expected_stream_for_note_s = note_time / rate + lead_in_s;
                    let expected_stream_for_miss_s = music_time_sec / rate + lead_in_s;
                    let stream_delta_note_ms = (stream_pos_s - expected_stream_for_note_s) * 1000.0;
                    let stream_delta_miss_ms = (stream_pos_s - expected_stream_for_miss_s) * 1000.0;

                    deadlib_log::debug!(
                        concat!(
                            "TIMING MISS: row={}, col={}, beat={:.3}, ",
                            "song_offset_s={:.4}, global_offset_s={:.4}, ",
                            "note_time_s={:.6}, miss_time_s={:.6}, ",
                            "offset_ms={:.2}, miss_because_held={}, rate={:.3}, lead_in_s={:.4}, ",
                            "stream_pos_s={:.6}, stream_note_s={:.6}, stream_delta_note_ms={:.2}, ",
                            "stream_miss_s={:.6}, stream_delta_miss_ms={:.2}"
                        ),
                        event.row_index,
                        event.column,
                        event.beat,
                        song_offset_s,
                        global_offset_s,
                        note_time,
                        music_time_sec,
                        judgment_time_error_ms,
                        event.miss_because_held,
                        rate,
                        lead_in_s,
                        stream_pos_s,
                        expected_stream_for_note_s,
                        stream_delta_note_ms,
                        expected_stream_for_miss_s,
                        stream_delta_miss_ms,
                    );
                }
                deadlib_log::debug!("MISSED (time-based): Row {}", event.row_index);
            }
            if !update.stopped || update.event_count == 0 {
                break;
            }
        }
    }

    fn latch_column_judgment_health(&mut self) {
        self.players_runtime.column_judgments_active = std::array::from_fn(|player| {
            player < self.setup.num_players && !self.player_score_is_blocked(player)
        });
    }

    pub fn finalize_row_judgment(
        &mut self,
        player: usize,
        row_index: usize,
        row_entry_index: usize,
        skip_life_change: bool,
    ) {
        let (col_start, col_end) = self.player_col_range(player);
        let Some(plan) = row_finalization_plan_for_entry(
            &self.chart_runtime.notes,
            &self.chart_runtime.row_entries[row_entry_index],
            self.autoplay_blocks_scoring(),
            skip_life_change,
        ) else {
            return;
        };
        self.apply_autosync_for_row_hits(row_entry_index);
        let final_judgment = plan.judgment;
        self.chart_runtime.row_entries[row_entry_index].final_outcome = Some(plan.outcome);
        if self.players_runtime.column_judgments_active[player] {
            let row = &self.chart_runtime.row_entries[row_entry_index];
            let note_indices = row.nonmine_note_indices;
            let note_count = usize::from(row.nonmine_note_count);
            for &note_index in &note_indices[..note_count] {
                if let Some(eligible) = self
                    .chart_runtime
                    .column_judgment_eligible
                    .get_mut(note_index.get())
                {
                    *eligible = true;
                }
            }
        }
        // Native UpdateJudgedRows broadcasts before HandleTapRowScore changes
        // counts or life. Lua SetLife therefore participates in this row's
        // subsequent life change, rather than overwriting it after the frame.
        if let Some(mut callback) = self.tap_row_judgment_callback.take() {
            callback(self, player, row_entry_index, final_judgment);
            self.tap_row_judgment_callback = Some(callback);
        }
        record_player_live_timing_stats(&mut self.players_runtime.players[player], &final_judgment);
        if self.profiles_runtime.profiles[player].golf_scoring_enabled() {
            self.players_runtime.players[player].golf_taps.record_tap(
                (final_judgment.grade != JudgeGrade::Miss).then_some(final_judgment.time_error_ms),
            );
        }
        if plan.record_display_window_counts {
            self.progress.window_counts.record_judgment(
                player,
                &final_judgment,
                self.player_blue_window_ms(player),
            );
        }
        let current_music_time = self.current_music_time_seconds();
        if plan.apply_player_state {
            let beat = self.timing_runtime.timing_players[player]
                .get_beat_for_row(row_index)
                .unwrap_or(0.0);
            let (combo_multiplier, miss_combo_multiplier) = combo_multipliers_at_beat(
                &self.source.gameplay_charts[player].timing_segments.combos,
                beat,
            );
            let combo_milestones_enabled =
                self.profiles_runtime.profiles[player].combo_milestones_enabled();
            // ScoreKeeperNormal::HandleTapNoteScoreInternal checks committed
            // stage failure after JudgmentMessage. A Lua SetLife(0) in that
            // callback must not suppress this row's dance points before the
            // retained scene reaches its post-actor failure boundary.
            let player_dead = if self.life_changed_callback.is_some() {
                self.players_runtime.players[player].stage_failed
            } else {
                self.player_score_is_blocked(player)
            };
            let p = &mut self.players_runtime.players[player];
            let carried_holds_down = carried_holds_down_at_row(
                &self.chart_runtime.notes,
                &self.hold_runtime.active_holds,
                (col_start, col_end),
                row_index,
            );
            let mut row_state = row_finalization_player_state(p);
            let previous_combo = row_state.combo.combo;
            let update = apply_row_finalization_player_state(
                &mut row_state,
                &final_judgment,
                plan.note_count,
                carried_holds_down,
                player_dead,
                self.setup.session.play_style.is_pump(),
                combo_multiplier,
                miss_combo_multiplier,
            );
            set_row_finalization_player_state(p, row_state);
            // Native integer scoring tests committed stage failure, which is
            // later than reaching zero life during this judgment callback.
            p.stage_score.tap(final_judgment.grade, p.stage_failed);
            if update.update_grade_totals {
                update_itg_grade_totals(p);
            }
            // Player updates its best combo before ChangeLife broadcasts.
            p.record_combo(previous_combo, current_music_time);
            if let Some(routine) = self.players_runtime.routine.as_mut() {
                routine.tap_row(
                    &final_judgment,
                    plan.note_count,
                    self.setup.session.play_style.is_pump(),
                    combo_multiplier,
                    miss_combo_multiplier,
                );
            }
            if plan.apply_life_change {
                p.life_judgment_times.record(
                    final_judgment.grade, p.stage_life_record.steps_seconds,
                );
                self.apply_player_life_event(
                    player,
                    current_music_time,
                    plan.life_delta,
                    CourseLifeEvent::Tap(final_judgment.grade),
                );
            }
            let p = &mut self.players_runtime.players[player];
            apply_combo_update(p, update.combo_update, combo_milestones_enabled);
            self.share_routine_life(player);
        }
        if plan.show_final_visual {
            // Arrow Cloud's gameplay HUD uses the row-final JudgmentMessage for
            // offset/error-bar visuals, not individual note hits inside a chord.
            self.set_last_judgment(player, final_judgment);
            self.error_bar_register_tap(player, &final_judgment, self.current_music_time_seconds());
        }
        if plan.capture_failed_ex_score_inputs {
            self.capture_failed_ex_score_inputs(player, self.player_blue_window_ms(player));
        }
        self.record_ghost_judgment(player);
    }

    pub fn update_judged_rows(&mut self) {
        let lookahead_time_ns = self
            .clock
            .song_position
            .current_music_time_ns
            .saturating_add(self.timing_runtime.step_resolution_distance_ns);
        for player in 0..self.setup.num_players {
            let mut ready = self.chart_runtime.row_indices.ready_judged_row_at_time(
                player,
                &self.chart_runtime.row_entries,
                lookahead_time_ns,
            );
            if ready.is_none() {
                continue;
            }
            // An out-of-order timestamp can block later rows. Autosync and
            // judgment callbacks can also change eligibility within a batch.
            if !self.chart_runtime.row_indices.judged_row_times_ordered[player]
                || self.autosync_mode() != AutosyncMode::Off
                || self.tap_row_judgment_callback.is_some()
                || self.life_changed_callback.is_some()
            {
                self.scan_ready_judged_rows(player, lookahead_time_ns);
                continue;
            }
            while let Some(index) = ready {
                self.chart_runtime.row_indices.ready_judged_rows[player].pop();
                let row = &self.chart_runtime.row_entries[index];
                self.finalize_row_judgment(
                    player,
                    row.row_index.get(),
                    index,
                    row.had_provisional_early_hit,
                );
                ready = self.chart_runtime.row_indices.ready_judged_row_at_time(
                    player,
                    &self.chart_runtime.row_entries,
                    lookahead_time_ns,
                );
            }
            let indices = &mut self.chart_runtime.row_indices;
            indices.judged_row_cursor[player] = advance_judged_row_cursor_for_entries(
                &self.chart_runtime.row_entries,
                indices.row_entry_ranges[player],
                indices.judged_row_cursor[player],
                lookahead_time_ns,
            );
        }
    }

    fn scan_ready_judged_rows(&mut self, player: usize, lookahead_time_ns: SongTimeNs) {
        let (row_start, row_end) = self.chart_runtime.row_indices.row_entry_ranges[player];
        let mut scan_start =
            self.chart_runtime.row_indices.judged_row_cursor[player].max(row_start);
        let mut next_cursor = row_end;
        let mut events = [None; 8];
        loop {
            let update = collect_ready_judged_row_events(
                &self.chart_runtime.row_entries,
                (row_start, row_end),
                scan_start,
                lookahead_time_ns,
                &mut events,
            );
            scan_start = update.next_scan_start;
            next_cursor = next_cursor.min(update.next_cursor);
            for event in events.iter().take(update.event_count).flatten() {
                self.finalize_row_judgment(
                    player,
                    event.row_index,
                    event.row_entry_index,
                    event.skip_life_change,
                );
            }
            if !update.stopped || update.event_count == 0 {
                break;
            }
        }
        self.chart_runtime.row_indices.judged_row_cursor[player] = next_cursor;
    }

    #[inline(always)]
    pub fn settle_completion_rows(&mut self) -> bool {
        self.update_judged_rows();
        self.score_rows_finalized()
    }

    #[inline(always)]
    pub fn start_active_hold_for_hit(
        &mut self,
        note_index: usize,
        column: usize,
        hit: NoteHitEval,
        current_time_ns: SongTimeNs,
    ) {
        let hold_end_time_ns = self
            .chart_runtime
            .hold_end_time_cache_ns
            .get(note_index)
            .copied()
            .and_then(cached_hold_end_time_ns);
        if let Some(plan) = hit_active_hold_start(
            self.chart_runtime.notes[note_index].note_type,
            note_index,
            column,
            hit.note_time_ns,
            hold_end_time_ns,
            current_time_ns,
        ) {
            self.start_active_hold(
                plan.column,
                plan.note_index,
                plan.start_time_ns,
                plan.end_time_ns,
                plan.current_time_ns,
            );
        }
    }

    fn dispatch_avoided_mine_judgments(&mut self) {
        let mut pending =
            std::mem::take(&mut self.chart_runtime.mine_scan.pending_avoided_mine_judgments);
        for &(player, _) in &pending {
            self.record_ghost_judgment(player);
        }
        if let Some(mut callback) = self.avoided_mine_judgment_callback.take() {
            for &(player, column) in &pending {
                callback(self, player, column);
            }
            self.avoided_mine_judgment_callback = Some(callback);
        }
        pending.clear();
        self.chart_runtime.mine_scan.pending_avoided_mine_judgments = pending;
    }

    pub fn run_autoplay(&mut self, now_music_time_ns: SongTimeNs) {
        if self.live_autoplay_enabled() {
            self.cross_pad_stick_rows(now_music_time_ns);
        }
    }

    fn run_autoplay_rolls(&mut self, now_music_time_ns: SongTimeNs) {
        if !self.live_autoplay_enabled() {
            return;
        }
        let mut roll_cols = [usize::MAX; MAX_COLS];
        let roll_count = collect_active_autoplay_roll_columns_indexed(
            self.hold_runtime.active_roll_mask(),
            self.setup.num_cols,
            &mut roll_cols,
        );
        for col in roll_cols.into_iter().take(roll_count) {
            let Some(active) = self.hold_runtime.active_holds[col].as_mut() else {
                continue;
            };
            // Player::Update taps autoplay rolls only below half life, before
            // UpdateHoldNotes drains this frame. Keep last_update_time_ns so
            // the refill does not skip that drain or shift the next pulse.
            if active.life >= 0.5 {
                continue;
            }
            let player = player_index_for_column(self.setup.num_players, self.setup.cols_per_player, col);
            let row = beat_to_note_row(self.timing_runtime.timing_players[player]
                .get_beat_for_time(song_time_ns_to_seconds(now_music_time_ns)));
            let note = &mut self.chart_runtime.notes[active.note_index];
            let Some(hold) = note.hold.as_mut() else {
                continue;
            };
            // IsHoldNoteAtRow and the head fallback use the same rounded row
            // as UpdateHoldNotes, rather than exact start/end timestamps.
            if row < beat_to_note_row(note.beat) || row > beat_to_note_row(hold.end_beat) {
                continue;
            }
            active.life = MAX_HOLD_LIFE;
            hold.life = MAX_HOLD_LIFE;
            // Native Step also presses the receptor; it does not rescore the
            // hidden roll head or flash another tap judgment.
            self.trigger_receptor_score_pulse(col, "W1");
        }
    }

    pub fn collect_ready_replay_edges(
        &mut self,
        events: &mut [Option<RecordedLaneEdge>; MAX_COLS],
    ) -> usize {
        if !self.stage_autoplay_enabled() || !self.progress.replay.mode {
            return 0;
        }
        self.progress.replay.input.collect_ready(
            self.clock.song_position.current_music_time_ns,
            self.setup.num_cols,
            events,
        )
    }

    pub fn run_autoplay_or_replay_phase(
        &mut self,
        now_music_time_ns: SongTimeNs,
        replay_events: &mut [Option<RecordedLaneEdge>; MAX_COLS],
    ) {
        if self.progress.replay.mode {
            let event_count = self.collect_ready_replay_edges(replay_events);
            for edge in replay_events.iter().take(event_count).flatten().copied() {
                handle_replay_edge(self, edge);
                self.mark_autoplay_used();
            }
        } else {
            self.run_autoplay(now_music_time_ns);
        }
    }

    #[inline(always)]
    pub fn run_autoplay_or_replay_frame(&mut self, now_music_time_ns: SongTimeNs) {
        if self.progress.replay.mode {
            let mut replay_events = [None; MAX_COLS];
            self.run_autoplay_or_replay_phase(now_music_time_ns, &mut replay_events);
        } else {
            self.run_autoplay(now_music_time_ns);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run_pre_notes_phase(
        &mut self,
        previous_music_time_ns: SongTimeNs,
        music_time_ns: SongTimeNs,
        display_music_time_ns: SongTimeNs,
        visual_scroll_music_time_ns: SongTimeNs,
        delta_time: f32,
        seconds_per_second: f32,
        assist_sfx_generation: u64,
        assist_tick_sfx_path: &'static str,
    ) {
        self.update_song_position_from_time(
            music_time_ns,
            display_music_time_ns,
            visual_scroll_music_time_ns,
        );
        match (self.control.paused, self.control.tick_mode) {
            (false, GameplayTimingTickMode::Assist) => {
                self.control
                    .beat_tick
                    .note_disabled(assist_sfx_generation);

                let song_row = self.assist_row_no_offset_ns(music_time_ns);

                self.run_assist_clap(
                    song_row,
                    music_time_ns,
                    seconds_per_second,
                    assist_sfx_generation,
                    assist_tick_sfx_path,
                );
            }

            (false, GameplayTimingTickMode::Beat) => {
                self.control
                    .assist_clap
                    .note_disabled(assist_sfx_generation);

                self.run_beat_tick(
                    music_time_ns,
                    seconds_per_second,
                    assist_sfx_generation,
                );
            }

            _ => {
                self.control
                    .assist_clap
                    .note_disabled(assist_sfx_generation);

                self.control
                    .beat_tick
                    .note_disabled(assist_sfx_generation);
            }
        }
        // GameState updates timed attacks before ScreenGameplay samples this
        // frame's audio position. Lua windows still read the new visible time.
        refresh_active_attack_masks_at_time(
            self, delta_time, Some(song_time_ns_to_seconds(previous_music_time_ns)),
        );
        // Keep the native wall-clock phase even when Expand is currently off.
        // A later attack or profile update can expose the accumulated phase.
        for player in 0..self.setup.num_players.min(MAX_PLAYERS) {
            let expand_period = self.mods.settled_notefield_options[player]
                .as_ref()
                .map_or_else(
                    || {
                        let override_period = match &self.mods.song_lua_player_options[player] {
                            Some(options) => options.accel.expand_period,
                            None => self.mods.attacks.accel[player].expand_period,
                        };
                        merge_attack_value(0.0, override_period)
                    },
                    |options| options.accel.expand_period,
                );
            self.mods.expand_seconds[player] = advance_expand_phase(
                self.mods.expand_seconds[player],
                delta_time,
                expand_period,
                self.is_in_freeze(),
                self.is_in_delay(),
            );
        }

        let current_bpm = self.clock.song_position.current_bpm;
        if self.live_notefield_refresh_needed(current_bpm) {
            self.refresh_live_notefield_options(current_bpm);
        }
    }

    pub fn run_post_input_gameplay_phases(
        &mut self,
        previous_music_time_ns: SongTimeNs,
        holds_before_autoplay: bool,
        music_time_ns: SongTimeNs,
        music_time_sec: f32,
        delta_time: f32,
        trace_enabled: bool,
        phase_timings: &mut GameplayUpdatePhaseTimings,
    ) {
        let held_mines_started = if trace_enabled {
            Some(Instant::now())
        } else {
            None
        };
        // Native UpdateHoldNotes precedes CrossedRows for every preference
        // value. A crossed head keeps its freshly reset life for this frame.
        let previous_active_holds_us = phase_timings.active_holds_us;
        let (pressed_lane_mask, current_inputs) = self.held_lane_snapshot();
        self.process_pump_hold_events(previous_music_time_ns, music_time_ns, &current_inputs);
        if !holds_before_autoplay {
            let started = trace_enabled.then(Instant::now);
            self.update_active_holds(&current_inputs, music_time_ns);
            if let Some(started) = started {
                phase_timings.active_holds_us = elapsed_us_since(started);
            }
        }
        // Holds and crossed rows use the same post-input lane snapshot.
        self.scan_held_lane_activity(music_time_ns, pressed_lane_mask, current_inputs);
        if let Some(started) = held_mines_started {
            phase_timings.held_mines_us = elapsed_us_since(started)
                .saturating_sub(phase_timings.active_holds_us.saturating_sub(previous_active_holds_us));
        }
        self.apply_pending_mine_hits();

        let hold_decay_started = if trace_enabled {
            Some(Instant::now())
        } else {
            None
        };
        self.decay_let_go_hold_life();
        self.resolve_pending_missed_holds(music_time_ns);
        if let Some(started) = hold_decay_started {
            phase_timings.hold_decay_us = elapsed_us_since(started);
        }

        let visuals_started = if trace_enabled {
            Some(Instant::now())
        } else {
            None
        };
        self.tick_visual_effects(delta_time);
        if let Some(started) = visuals_started {
            phase_timings.visuals_us = elapsed_us_since(started);
        }

        let judged_rows_started = if trace_enabled {
            Some(Instant::now())
        } else {
            None
        };
        // ITGmania resolves already-complete rows before it promotes overdue
        // mines/taps to avoids/misses.
        self.update_judged_rows();
        self.dispatch_avoided_mine_judgments();
        if let Some(started) = judged_rows_started {
            phase_timings.judged_rows_us = elapsed_us_since(started);
        }

        let mine_avoid_started = if trace_enabled {
            Some(Instant::now())
        } else {
            None
        };
        let note_aging = self.settled_music_time_ns(music_time_ns).and_then(|settled| {
            self.note_aging_cutoff_rows_when_due(settled).map(|rows| (settled, rows))
        });
        if let Some((settled, rows)) = &note_aging {
            self.apply_time_based_mine_avoidance_with_cutoff(*settled, rows);
        }
        if let Some(started) = mine_avoid_started {
            phase_timings.mine_avoid_us = elapsed_us_since(started);
        }

        let tap_miss_started = if trace_enabled {
            Some(Instant::now())
        } else {
            None
        };
        if let Some((settled, rows)) = &note_aging {
            self.apply_time_based_tap_misses_with_cutoff(*settled, rows);
        }
        self.resolve_pending_pump_hold_tails();
        if let Some((settled, _)) = note_aging {
            self.schedule_next_note_aging_deadline(settled);
        }
        if let Some(started) = tap_miss_started {
            phase_timings.tap_miss_us = elapsed_us_since(started);
        }

        let density_started = if trace_enabled {
            Some(Instant::now())
        } else {
            None
        };
        self.update_density_graph(music_time_sec, trace_enabled, phase_timings);
        if let Some(started) = density_started {
            phase_timings.density_us = elapsed_us_since(started);
        }

        let danger_started = if trace_enabled {
            Some(Instant::now())
        } else {
            None
        };
        self.update_danger_fx();
        if let Some(started) = danger_started {
            phase_timings.danger_us = elapsed_us_since(started);
        }
    }

    #[inline(always)]
    fn held_lane_snapshot(&self) -> (LaneMask, [bool; MAX_COLS]) {
        let columns = self.setup.num_cols.min(MAX_COLS);
        let mask = self.pad_stick_pressed_lane_mask() & input_lane_mask(columns);
        (mask, lane_inputs_from_mask(mask, columns))
    }

    #[inline(always)]
    fn scan_held_lane_activity(
        &mut self,
        music_time_ns: SongTimeNs,
        pressed_lane_mask: LaneMask,
        current_inputs: [bool; MAX_COLS],
    ) {
        self.cross_pad_stick_rows(music_time_ns);
        if pressed_lane_mask != 0 {
            self.track_held_misses_with_mask(&current_inputs, pressed_lane_mask, music_time_ns);
        }
        self.set_previous_lane_inputs(current_inputs);
    }

    #[inline(always)]
    fn closest_lane_note_search_cached(
        &mut self,
        column: usize,
        player: usize,
        current_time_ns: SongTimeNs,
    ) -> LaneNoteSearch {
        let rows = self.timing_runtime.time_to_beat_caches.lane_search_rows(
            player,
            &self.timing_runtime.timing_players[player],
            current_time_ns,
        );
        let lane_indices = &mut self.chart_runtime.lane_indices;
        closest_lane_note_search_with_rows_from_cursor(
            &lane_indices.note_indices[column],
            &self.chart_runtime.notes,
            &self.chart_runtime.note_time_cache_ns,
            &self.timing_runtime.timing_players[player],
            current_time_ns,
            rows,
            &mut lane_indices.note_search_cursors[column],
        )
    }

    #[inline(always)]
    pub fn judge_a_tap(&mut self, column: usize, current_time_ns: SongTimeNs) -> bool {
        let hit = self.judge_a_tap_internal(column, current_time_ns);
        self.dispatch_step_callback(column);
        hit
    }

    fn judge_a_tap_internal(&mut self, column: usize, current_time_ns: SongTimeNs) -> bool {
        let player = self.player_for_col(column);
        let search = self.closest_lane_note_search_cached(column, player, current_time_ns);
        self.judge_a_tap_with_search(column, current_time_ns, search, None)
    }

    fn judge_a_tap_with_search(
        &mut self, column: usize, current_time_ns: SongTimeNs, search: LaneNoteSearch,
        synthetic_step: Option<SyntheticStepTiming>,
    ) -> bool {
        let rate = normalized_song_rate(self.music_rate());
        let timing_hit_log = timing_hit_log_enabled();
        let input_log = gameplay_input_log_enabled();
        let player = self.player_for_col(column);
        let rescore_early_hits = self.profiles_runtime.profiles[player].rescore_early_hits();
        let hide_early_dw_judgments =
            self.profiles_runtime.profiles[player].hide_early_dw_judgments();
        let hide_early_dw_flash = self.profiles_runtime.profiles[player].hide_early_dw_flash();
        let hide_early_dw_column_flash =
            self.profiles_runtime.profiles[player].hide_early_dw_column_flash();
        let scoring_blocked = self.autoplay_blocks_scoring();
        let lane_notes = &self.chart_runtime.lane_indices.note_indices[column];
        let current_row_index = search.current_row_index;
        if let Some((note_index, _)) = search.candidate {
            let note_row_index = self.chart_runtime.notes[note_index].row_index;
            let note_type = self.chart_runtime.notes[note_index].note_type;
            let time_error_music_ns =
                current_time_ns.saturating_sub(self.chart_runtime.note_time_cache_ns[note_index]);

            if matches!(note_type, NoteType::Mine) {
                if self.chart_runtime.notes[note_index].is_fake {
                    log_tap_judge_candidate(
                        input_log,
                        "fake_mine_ignored",
                        player,
                        column,
                        current_row_index,
                        current_time_ns,
                        note_index,
                        &self.chart_runtime.notes[note_index],
                        self.chart_runtime.note_time_cache_ns[note_index],
                        rate,
                    );
                    return false;
                }
                let hit = self.hit_mine(column, note_index, time_error_music_ns);
                log_tap_judge_candidate(
                    input_log,
                    if hit {
                        "mine_hit"
                    } else {
                        "mine_outside_window"
                    },
                    player,
                    column,
                    current_row_index,
                    current_time_ns,
                    note_index,
                    &self.chart_runtime.notes[note_index],
                    self.chart_runtime.note_time_cache_ns[note_index],
                    rate,
                );
                return hit;
            }
            if !lane_edge_matches_note_type(true, note_type) {
                log_tap_judge_candidate(
                    input_log,
                    "note_type_mismatch",
                    player,
                    column,
                    current_row_index,
                    current_time_ns,
                    note_index,
                    &self.chart_runtime.notes[note_index],
                    self.chart_runtime.note_time_cache_ns[note_index],
                    rate,
                );
                return false;
            }

            let note_time_ns = self.chart_runtime.note_time_cache_ns[note_index];
            let w5_ns = self.timing_runtime.player_judgment_timing[player]
                .profile_music_ns.windows_ns[4];
            // Native Pump hold heads use the first enabled judgment whenever
            // they are not too early, including synthetic steps beyond W5 late.
            // Their measured offset remains the actual offset of that step.
            let hit = if self.setup.session.play_style.is_pump()
                && matches!(note_type, NoteType::Hold | NoteType::Roll)
                && w5_ns != 0
                && time_error_music_ns >= w5_ns.saturating_neg()
            {
                self.note_hit_eval(player, note_time_ns, note_time_ns)
                    .map(|mut hit| {
                        hit.measured_offset_music_ns = time_error_music_ns;
                        hit
                    })
            } else {
                self.note_hit_eval(player, note_time_ns, current_time_ns)
            };
            let Some(hit) = hit else {
                log_tap_judge_candidate(
                    input_log,
                    "outside_tap_window",
                    player,
                    column,
                    current_row_index,
                    current_time_ns,
                    note_index,
                    &self.chart_runtime.notes[note_index],
                    self.chart_runtime.note_time_cache_ns[note_index],
                    rate,
                );
                return false;
            };
            let (song_offset_s, global_offset_s, lead_in_s, stream_pos_s) = if timing_hit_log {
                (
                    self.clock.offsets.song_offset_seconds(),
                    self.effective_player_global_offset_seconds(player),
                    self.clock.audio_clock.stream_lead_in_seconds(rate),
                    self.clock.audio_clock.stream_position_seconds(),
                )
            } else {
                (0.0, 0.0, 0.0, 0.0)
            };
            if self.chart_runtime.notes[note_index].is_fake {
                log_tap_judge_candidate(
                    input_log,
                    "fake_hit",
                    player,
                    column,
                    current_row_index,
                    current_time_ns,
                    note_index,
                    &self.chart_runtime.notes[note_index],
                    self.chart_runtime.note_time_cache_ns[note_index],
                    rate,
                );
                let hit_plan = self.build_final_note_hit_plan(player, hit, rate);
                let judgment = hit_plan.judgment;
                self.set_final_note_result(note_index, judgment);
                log_timing_hit_detail(
                    timing_hit_log,
                    stream_pos_s,
                    hit.grade,
                    note_row_index,
                    self.chart_runtime.notes[note_index].column,
                    self.chart_runtime.notes[note_index].beat,
                    song_offset_s,
                    global_offset_s,
                    hit.note_time_ns,
                    hit_plan.judgment_event_time_ns,
                    self.current_music_time_seconds(),
                    rate,
                    lead_in_s,
                );
                self.trigger_receptor_glow_pulse(column);
                return true;
            }
            let Some(row_entry) = row_entry_for_note(
                &self.chart_runtime.row_entries,
                &self.chart_runtime.row_indices.note_row_entry_indices,
                note_index,
            ) else {
                debug_assert!(false, "missing row entry for note {note_index}");
                return false;
            };
            let row_rescore_track_count = count_rescore_tracks_on_row(row_entry);
            let row_note_count = usize::from(row_entry.unresolved_nonlift_count);

            if rescore_early_hits
                && let Some(early_rescore_decision) = early_rescore_hit_decision(
                    row_rescore_track_count,
                    hit,
                    self.chart_runtime.notes[note_index].early_result.is_some(),
                )
            {
                let note_col = self.chart_runtime.notes[note_index].column;

                if matches!(
                    early_rescore_decision,
                    EarlyRescoreHitDecision::Provisional
                        | EarlyRescoreHitDecision::DuplicateProvisional
                ) {
                    log_tap_judge_candidate(
                        input_log,
                        match early_rescore_decision {
                            EarlyRescoreHitDecision::DuplicateProvisional => {
                                "provisional_early_duplicate"
                            }
                            _ => "provisional_early_hit",
                        },
                        player,
                        column,
                        current_row_index,
                        current_time_ns,
                        note_index,
                        &self.chart_runtime.notes[note_index],
                        self.chart_runtime.note_time_cache_ns[note_index],
                        rate,
                    );
                    if early_rescore_decision == EarlyRescoreHitDecision::Provisional {
                        let plan = provisional_early_hit_plan(hit, rate, scoring_blocked);
                        let judgment = plan.judgment;
                        self.register_provisional_early_result(note_index, judgment);
                        let current_music_time = self.current_music_time_seconds();
                        if plan.apply_life_change {
                            self.apply_player_life_event(
                                player,
                                current_music_time,
                                plan.life_delta,
                                CourseLifeEvent::Tap(judgment.grade),
                            );
                            self.share_routine_life(player);
                        }
                        if plan.capture_failed_ex_score_inputs {
                            self.capture_failed_ex_score_inputs(
                                player,
                                self.player_blue_window_ms(player),
                            );
                        }
                        self.render_provisional_early_rescore_feedback(
                            player,
                            note_col,
                            &judgment,
                            song_time_ns_to_seconds(current_time_ns),
                            hide_early_dw_judgments,
                            hide_early_dw_flash,
                            hide_early_dw_column_flash,
                        );
                        // Zmod parity: provisional early W4/W5 (with Rescore Early Hits enabled)
                        // should immediately drive EarlyHit-style visuals, but the later finalized
                        // W4/W5 should not produce a second bad popup/tick.
                        log_timing_hit_detail(
                            timing_hit_log,
                            stream_pos_s,
                            hit.grade,
                            note_row_index,
                            note_col,
                            self.chart_runtime.notes[note_index].beat,
                            song_offset_s,
                            global_offset_s,
                            hit.note_time_ns,
                            current_time_ns,
                            self.current_music_time_seconds(),
                            rate,
                            lead_in_s,
                        );

                        self.start_active_hold_after_step(
                            note_index, note_col, hit, current_time_ns, synthetic_step,
                        );
                    }
                    return true;
                }

                if early_rescore_decision == EarlyRescoreHitDecision::IgnoreBadRehit {
                    log_tap_judge_candidate(
                        input_log,
                        "provisional_bad_rehit_ignored",
                        player,
                        column,
                        current_row_index,
                        current_time_ns,
                        note_index,
                        &self.chart_runtime.notes[note_index],
                        self.chart_runtime.note_time_cache_ns[note_index],
                        rate,
                    );
                    return true;
                }
                // FinalSingleTrackHit is judged below like any other lead note.
            } else if row_note_count == 0 {
                log_tap_judge_candidate(
                    input_log,
                    "no_row_judge_indices",
                    player,
                    column,
                    current_row_index,
                    current_time_ns,
                    note_index,
                    &self.chart_runtime.notes[note_index],
                    self.chart_runtime.note_time_cache_ns[note_index],
                    rate,
                );
                return false;
            }

            let note_col = self.chart_runtime.notes[note_index].column;
            log_tap_judge_candidate(
                input_log,
                "hit",
                player,
                column,
                current_row_index,
                current_time_ns,
                note_index,
                &self.chart_runtime.notes[note_index],
                self.chart_runtime.note_time_cache_ns[note_index],
                rate,
            );
            let hit_plan = self.build_final_note_hit_plan(player, hit, rate);
            let judgment = hit_plan.judgment;
            self.set_final_note_result(note_index, judgment);

            log_timing_hit_detail(
                timing_hit_log,
                stream_pos_s,
                hit.grade,
                note_row_index,
                note_col,
                self.chart_runtime.notes[note_index].beat,
                song_offset_s,
                global_offset_s,
                hit.note_time_ns,
                hit_plan.judgment_event_time_ns,
                self.current_music_time_seconds(),
                rate,
                lead_in_s,
            );

            self.trigger_completed_row_tap_explosions(player, note_index);
            if let Some(window_key) = hit_plan.receptor_window {
                self.trigger_receptor_score_pulse(note_col, window_key);
            }
            self.start_active_hold_after_step(
                note_index, note_col, hit, current_time_ns, synthetic_step,
            );
            return true;
        }
        if input_log {
            deadlib_log::debug!(
                concat!(
                    "GAMEPLAY TAP JUDGE: reason=no_candidate, player={}, lane={}, ",
                    "current_row={}, search_rows={}..{}, search_indices={}..{}, ",
                    "lane_notes={}, event_time_s={:.6}, current_time_s={:.6}"
                ),
                player,
                column,
                current_row_index,
                search.search_start_row,
                search.search_end_row,
                search.search_start_idx,
                search.search_end_idx,
                lane_notes.len(),
                song_time_ns_to_seconds(current_time_ns),
                self.current_music_time_seconds(),
            );
        }
        false
    }

    /// Judge lift notes on button release. Mirrors tap judging's per-note path but
    /// only matches `NoteType::Lift`.
    pub fn judge_a_lift(&mut self, column: usize, current_time_ns: SongTimeNs) -> bool {
        let rate = normalized_song_rate(self.music_rate());
        let timing_hit_log = timing_hit_log_enabled();
        let player = self.player_for_col(column);
        let rescore_early_hits = self.profiles_runtime.profiles[player].rescore_early_hits();
        let hide_early_dw_judgments =
            self.profiles_runtime.profiles[player].hide_early_dw_judgments();
        let hide_early_dw_flash = self.profiles_runtime.profiles[player].hide_early_dw_flash();
        let hide_early_dw_column_flash =
            self.profiles_runtime.profiles[player].hide_early_dw_column_flash();
        let scoring_blocked = self.autoplay_blocks_scoring();
        let search = self.closest_lane_note_search_cached(column, player, current_time_ns);
        let Some((note_index, _)) = search.candidate else {
            return false;
        };
        if !lane_edge_matches_note_type(false, self.chart_runtime.notes[note_index].note_type) {
            return false;
        }

        let Some(hit) = self.note_hit_eval(
            player,
            self.chart_runtime.note_time_cache_ns[note_index],
            current_time_ns,
        ) else {
            return false;
        };
        let (song_offset_s, global_offset_s, lead_in_s, stream_pos_s) = if timing_hit_log {
            (
                self.clock.offsets.song_offset_seconds(),
                self.effective_player_global_offset_seconds(player),
                self.clock.audio_clock.stream_lead_in_seconds(rate),
                self.clock.audio_clock.stream_position_seconds(),
            )
        } else {
            (0.0, 0.0, 0.0, 0.0)
        };

        let note_col = self.chart_runtime.notes[note_index].column;
        let note_row_index = self.chart_runtime.notes[note_index].row_index;
        let note_beat = self.chart_runtime.notes[note_index].beat;

        if rescore_early_hits {
            let Some(row_entry) = row_entry_for_note(
                &self.chart_runtime.row_entries,
                &self.chart_runtime.row_indices.note_row_entry_indices,
                note_index,
            ) else {
                debug_assert!(false, "missing row entry for note {note_index}");
                return false;
            };
            let row_rescore_track_count = count_rescore_tracks_on_row(row_entry);
            if let Some(early_rescore_decision) = early_rescore_hit_decision(
                row_rescore_track_count,
                hit,
                self.chart_runtime.notes[note_index].early_result.is_some(),
            ) {
                if early_rescore_decision == EarlyRescoreHitDecision::Provisional {
                    let plan = provisional_early_hit_plan(hit, rate, scoring_blocked);
                    let judgment = plan.judgment;
                    self.register_provisional_early_result(note_index, judgment);
                    let current_music_time = self.current_music_time_seconds();
                    if plan.apply_life_change {
                        self.apply_player_life_event(
                            player,
                            current_music_time,
                            plan.life_delta,
                            CourseLifeEvent::Tap(judgment.grade),
                        );
                        self.share_routine_life(player);
                    }
                    if plan.capture_failed_ex_score_inputs {
                        self.capture_failed_ex_score_inputs(
                            player,
                            self.player_blue_window_ms(player),
                        );
                    }
                    self.render_provisional_early_rescore_feedback(
                        player,
                        note_col,
                        &judgment,
                        song_time_ns_to_seconds(current_time_ns),
                        hide_early_dw_judgments,
                        hide_early_dw_flash,
                        hide_early_dw_column_flash,
                    );

                    log_timing_hit_detail(
                        timing_hit_log,
                        stream_pos_s,
                        hit.grade,
                        note_row_index,
                        note_col,
                        note_beat,
                        song_offset_s,
                        global_offset_s,
                        hit.note_time_ns,
                        current_time_ns,
                        self.current_music_time_seconds(),
                        rate,
                        lead_in_s,
                    );
                    return true;
                }

                if matches!(
                    early_rescore_decision,
                    EarlyRescoreHitDecision::DuplicateProvisional
                        | EarlyRescoreHitDecision::IgnoreBadRehit
                ) {
                    return true;
                }
            }
        }

        let hit_plan = self.build_final_note_hit_plan(player, hit, rate);
        let judgment = hit_plan.judgment;
        self.set_final_note_result(note_index, judgment);

        log_timing_hit_detail(
            timing_hit_log,
            stream_pos_s,
            hit.grade,
            note_row_index,
            note_col,
            note_beat,
            song_offset_s,
            global_offset_s,
            hit.note_time_ns,
            hit_plan.judgment_event_time_ns,
            self.current_music_time_seconds(),
            rate,
            lead_in_s,
        );

        self.trigger_completed_row_tap_explosions(player, note_index);
        if let Some(window_key) = hit_plan.receptor_window {
            self.trigger_receptor_score_pulse(note_col, window_key);
        }
        true
    }

    pub fn track_held_misses(&mut self, inputs: &[bool; MAX_COLS], music_time_ns: SongTimeNs) {
        let mut pressed_lanes = 0;
        for (column, &pressed) in inputs.iter().enumerate() {
            if pressed {
                pressed_lanes |= input_lane_bit(column);
            }
        }
        self.track_held_misses_with_mask(inputs, pressed_lanes, music_time_ns);
    }

    #[inline]
    fn track_held_misses_with_mask(
        &mut self,
        inputs: &[bool; MAX_COLS],
        pressed_lanes: LaneMask,
        music_time_ns: SongTimeNs,
    ) {
        let num_players = self.setup.num_players.min(MAX_PLAYERS);
        let cols_per_player = self.setup.cols_per_player;
        let input_state = &mut self.control.input_state;
        let press_changes = input_state.take_held_miss_press_changes();
        let pressed_since_ns = &input_state.lane_pressed_since_ns;
        let tracking = &mut self.hold_runtime.held_miss_tracking;
        tracking.update_pressed_lanes(
            pressed_lanes,
            press_changes,
            pressed_since_ns,
            num_players,
            cols_per_player,
        );
        for player in 0..num_players {
            let cursor = &mut tracking.cursors[player];
            let tap_miss_cursor = self.chart_runtime.mine_scan.next_tap_miss_cursor[player];
            // Aging may advance beyond the cached future note on unusual timing.
            if music_time_ns < cursor.next_note_time_ns && tap_miss_cursor <= cursor.next_note {
                continue;
            }
            let col_range = player_column_range(cols_per_player, player);
            let player_lanes = input_lane_mask(col_range.1) & !input_lane_mask(col_range.0);
            if pressed_lanes & player_lanes == 0 {
                continue;
            }
            let note_range = player_note_range_for_ranges(
                self.chart_runtime.note_ranges.ranges(),
                num_players,
                player,
            );
            let start = cursor.next_note.max(tap_miss_cursor).max(note_range.0);
            let note_times = &self.chart_runtime.note_time_cache_ns;
            cursor.next_note = track_held_misses_at_note_time_for_player(
                &self.chart_runtime.notes,
                note_times,
                &mut self.hold_runtime.tap_miss_held_at_note,
                note_range,
                col_range,
                start,
                inputs,
                pressed_since_ns,
                music_time_ns,
            );
            cursor.next_note_time_ns = if cursor.next_note < note_range.1 {
                note_times.get(cursor.next_note).copied().unwrap_or(i64::MAX)
            } else {
                i64::MAX
            };
            if cursor.next_note > start {
                cursor.checked_through_ns = cursor.checked_through_ns.max(music_time_ns);
            }
        }
    }
}
