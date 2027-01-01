use super::*;

impl App {
    /// Apply a window focus change to all subsystems that care about it.
    ///
    /// Used by both the `WindowEvent::Focused` handler and the initial focus
    /// seed performed in `init_graphics` (and on renderer-switch window
    /// recreation). Always pushes the new focus state to the raw input
    /// backends so their gating flag stays in sync with the shell, and only
    /// runs the change-only side effects (capture sync, modifier reset,
    /// debounce/queue clear, redraw) when the shell focus actually toggled.
    pub(super) fn apply_window_focus_change(
        &mut self,
        focused: bool,
        now: Instant,
        window: Option<&Arc<Window>>,
    ) {
        if window.is_some() {
            if let Err(error) = self.state.shell.fullscreen_state.set_focused(focused) {
                warn!("Failed to change fullscreen focus: {error}");
            }
        }
        deadlib_input_native::set_raw_keyboard_window_focused(focused);
        let plan = apply_shell_window_focus(&mut self.state.shell, focused, now);
        if !plan.changed {
            return;
        }
        if plan.sync_gameplay_capture {
            self.sync_gameplay_input_capture();
        }
        debug!(
            "Window focus changed: focused={} screen={:?}",
            focused, self.state.screens.current_screen
        );
        if plan.clear_live_input {
            self.state.shell.interaction.controls_mut().clear();
            self.input.clear();
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            self.keyboard_handover.clear();
            self.lights.clear_button_pressed();
            self.clear_gameplay_input_events();
        } else if let (Some(reason), Some(w)) = (plan.redraw_reason, window) {
            self.request_redraw(w, reason);
        }
    }

    pub(super) fn sync_lights(&mut self, delta_time: f32, elapsed_seconds: f32, policy: LightingFramePolicy) {
        let active = lighting_frame_active(
            self.state.screens.current_screen,
            policy.driver,
            policy.smx_input,
            policy.smx_panel_lights,
        ) || deadsync_reflex::connected();
        if !active {
            if self.lighting_active {
                self.deactivate_lighting(policy.theme_index);
            }
            self.lighting_active = false;
            return;
        }
        self.lighting_active = true;
        self.sync_reflex_mappings();
        self.lights
            .set_gameplay_pad_lights(policy.gameplay_pad_lights);
        let plan = lighting_frame_plan(
            self.state.screens.current_screen,
            policy.smx_input,
            policy.smx_panel_lights,
        );
        if let Some(context) = plan.screen_mode {
            self.lights.set_mode(lights::screen_light_mode(context));
        }
        let generation = profile_data::runtime_profile_generation();
        let profiles = match &self.lighting_profiles {
            Some(profiles) if profiles.generation == generation
                && profiles.panels_enabled == plan.smx_panels_enabled => profiles,
            _ => self.lighting_profiles.insert(LightingProfiles::resolve(
                generation,
                plan.smx_panels_enabled,
                profile::get_session_snapshot(),
                &self.frame_config,
            )),
        };
        let session = profiles.session;
        let (bg_packs, judge_packs) = (profiles.background, profiles.judgment);
        self.lights.set_joined([
            session.side_joined(profile_data::PlayerSide::P1),
            session.side_joined(profile_data::PlayerSide::P2),
        ]);
        self.lights.set_hide_flags(self.current_light_hide_flags());
        self.sync_gameplay_light_blinks(
            plan.gameplay_target,
            policy.simplify_bass,
            plan.smx_panels_enabled,
            session.play_style,
            session.player_side,
        );
        self.sync_smx_pad_gifs(
            plan.smx_panels_enabled,
            policy.smx_input,
            policy.smx_idle_lights_black,
            policy.theme_index,
            bg_packs,
            judge_packs,
        );
        self.sync_smx_pad_blackout(
            plan.smx_panels_enabled,
            session.play_style,
            session.player_side,
        );
        if plan.smx_select_music_beat {
            // One f32 per frame; the driver drops it unless the background is
            // actually beat-locked.
            self.smx_panels
                .set_beat(self.state.screens.select_music_state.selection_anim_beat());
        }
        self.lights.tick(delta_time, elapsed_seconds);
        self.sync_reflex_lights(session.player_side);
    }

    pub(super) fn deactivate_lighting(&mut self, theme_index: i32) {
        self.gameplay_lights.clear();
        self.lights.clear_blinks();
        self.smx_panels.deactivate();
        let none = [config::options::SmxPackName::default(); 2];
        self.sync_smx_pad_gifs(false, false, false, theme_index, none, none);
        if self.smx_blackout_synced != [false; 2] {
            self.smx_blackout_synced = [false; 2];
            for pad in 0..deadsync_smx::panels::PADS {
                self.smx_panels.set_pad_blackout(pad, false);
            }
        }
    }

    pub(super) fn refresh_selection_profile_snapshot(&mut self, policy: (bool, bool, bool)) -> bool {
        let generation = profile_data::runtime_profile_generation();
        let source_dirty = self.selection_profile_snapshot.is_none()
            || self.selection_profile_generation != generation
            || self.selection_profile_policy != Some(policy);
        let changed = if source_dirty {
            let snapshot =
                profile_data::runtime_music_profile_snapshot(policy.0, policy.1, policy.2);
            let changed = self
                .selection_profile_snapshot
                .as_ref()
                .is_none_or(|previous| !Arc::ptr_eq(previous, &snapshot));
            self.selection_profile_generation = generation;
            self.selection_profile_policy = Some(policy);
            self.selection_profile_snapshot = Some(snapshot);
            changed
        } else {
            false
        };
        changed
    }

    pub(super) fn gameplay_stage_result(gameplay: &ActiveGameplayStage) -> stage_stats::StageSummary {
        let online = std::array::from_fn(|player| {
            if player >= gameplay.num_players().min(MAX_PLAYERS) {
                return Default::default();
            }
            (
                scores::groovestats_eval_state_from_gameplay(gameplay, player),
                deadsync_profile_gameplay::itl_eval_state_from_app_runtime(gameplay, player),
            )
        });
        deadsync_profile_gameplay::results::stage_result(&gameplay.gameplay, online)
    }

    pub(super) fn evaluation_entry(
        gameplay: &ActiveGameplayStage,
        stage: &stage_stats::StageSummary,
        stage_number: usize,
        config: &config::app_config::Config,
        judgment_preset: JudgmentPalettePreset,
    ) -> (
        EvaluationStageView<Arc<Noteskin>, profile_data::PlayerSide>,
        EvaluationHostContext,
    ) {
        let result = crate::session_results::evaluation_view(
            gameplay,
            stage,
            stage_number,
            config,
            |player| deadsync_assets::gameplay_presentation::field::preferred_mods_text(gameplay, player),
        );
        let profile = profile_data::runtime_music_profile_snapshot(
            config.enable_groovestats,
            config.enable_arrowcloud,
            config.auto_populate_gs_scores,
        );
        let context = evaluation_context_view(&profile, judgment_preset);
        (result, context)
    }

    pub(super) fn execute_evaluation_score_runtime(gameplay: &ActiveGameplayStage, pack_group: &str) {
        // Persist one score file per play, including fails and replay lane input,
        // unless the gameplay runtime marked the run as disqualified.
        deadsync_profile_gameplay::save_local_scores_from_app_runtime(gameplay);
        let _ = deadsync_profile_gameplay::save_itl_data_from_app_runtime(gameplay);
        scores::submit_groovestats_payloads_from_gameplay(gameplay, |player| {
            deadsync_profile_gameplay::itl_current_score_hundredths_from_runtime(gameplay, player)
        });
        scores::submit_arrowcloud_payloads_from_gameplay(gameplay, pack_group);
    }

    pub(super) fn finalize_gameplay_scores(&mut self, gameplay: &GameplayState) {
        Self::execute_evaluation_score_runtime(&gameplay.stage, &gameplay.pack_group);
        if let Some(arena) = self.arena.as_mut() {
            arena.finish(&gameplay.stage);
        }
    }

    pub(super) fn retry_evaluation_submissions(&self) -> bool {
        let mut retried = false;
        let queries = evaluation_views::chart_queries(self.state.screens.evaluation_stage.as_ref());
        for (side, chart_hash) in queries.into_iter().flatten() {
            retried |= scores::retry_groovestats_submit(chart_hash, side);
            retried |= scores::retry_arrowcloud_submit(chart_hash, side);
        }
        retried
    }

    pub(super) fn sync_arrowcloud_result_dialogs(&mut self) {
        let evaluation_active = self.state.screens.current_screen == CurrentScreen::Evaluation;
        let enabled = self.frame_config.show_arrowcloud_result_dialogs;
        let requests = deadsync_online::arrowcloud::take_result_dialog_requests();
        self.arrowcloud_result_ready_scratch.clear();
        if let Some(service) = self.arrowcloud_result_dialog.as_ref() {
            service.drain_ready(&mut self.arrowcloud_result_ready_scratch);
        }
        if !evaluation_active || !enabled {
            self.arrowcloud_result_ready_scratch.clear();
            return;
        }
        if requests.is_empty() && self.arrowcloud_result_ready_scratch.is_empty() {
            return;
        }

        let queries = evaluation_views::chart_queries(self.state.screens.evaluation_stage.as_ref());
        let is_current = |side, chart_hash: &str, token| {
            queries.iter().flatten().any(|(current_side, current_hash)| {
                *current_side == side && current_hash.eq_ignore_ascii_case(chart_hash)
            }) && deadsync_score::arrowcloud_submit_ui_token_matches(
                profile_data::player_side_index(side),
                chart_hash,
                token,
            )
        };
        for request in requests {
            if is_current(request.side, &request.chart_hash, request.token) {
                self.arrowcloud_result_dialog
                    .get_or_insert_with(arrowcloud_result_dialog::Service::new)
                    .submit(request);
            }
        }
        let state = &mut self.state.screens.evaluation_state;
        for ready in self.arrowcloud_result_ready_scratch.drain(..) {
            if is_current(ready.side, &ready.chart_hash, ready.token) {
                let side = ready.side;
                state.sync_result_dialog(side, ready.register_textures());
            }
        }
    }

    pub(super) fn sync_active_online_runtime_view(&mut self, now: Instant) {
        self.sync_arrowcloud_result_dialogs();
        match self.state.screens.current_screen {
            CurrentScreen::Gameplay => {
                // Offline stages cannot become lobby stages mid-song. Avoid the
                // snapshot/reconnect locks entirely unless this stage entered
                // Gameplay from a joined lobby (including reconnecting lobbies).
                let uses_live_lobby = self
                    .state
                    .screens
                    .gameplay_state
                    .as_ref()
                    .is_some_and(|state| state.lobby_session.uses_live_runtime());
                if !uses_live_lobby {
                    return;
                }
                if let Some(lobby) = self.gameplay_lobby.refresh_if_dirty(now)
                    && let Some(state) = self.state.screens.gameplay_state.as_mut()
                {
                    state.lobby_session.sync_runtime_view(lobby);
                }
            }
            CurrentScreen::Evaluation => {
                self.sync_evaluation_runtime_view(self.evaluation_policy, now);
            }
            _ => {}
        }
    }

    pub(super) fn scorebox_side_view(
        player: &profile_data::ScoreboxProfileView,
        chart_hash: Option<String>,
        leaderboards: Option<deadsync_score::CachedPlayerLeaderboardData>,
        pane_filter: deadsync_score::SelectMusicScoreboxFilter,
    ) -> ScoreboxSideView {
        let profile_id = player.leaderboard.persistent_profile_id();
        let local_itg = chart_hash.as_deref().and_then(|hash| {
            profile_id
                .and_then(|profile_id| scores::get_cached_local_score_for_profile(profile_id, hash))
                .map(|score| ScoreboxLocalView {
                    score_10000: score.score_percent * 10000.0,
                    failed: score.grade == deadsync_score::Grade::Failed,
                })
        });
        let local_ex = chart_hash.as_deref().and_then(|hash| {
            profile_id
                .and_then(|profile_id| {
                    scores::get_cached_local_ex_score_for_profile(profile_id, hash)
                })
                .map(|score| ScoreboxLocalView {
                    score_10000: score.percent * 100.0,
                    failed: score.is_fail,
                })
        });
        let local_hard_ex = chart_hash.as_deref().and_then(|hash| {
            profile_id
                .and_then(|profile_id| {
                    scores::get_cached_local_hard_ex_score_for_profile(profile_id, hash)
                })
                .map(|score| ScoreboxLocalView {
                    score_10000: score.percent * 100.0,
                    failed: score.is_fail,
                })
        });
        let local_itl = chart_hash.as_deref().and_then(|hash| {
            scores::get_cached_itl_score_for_profile(hash, profile_id).map(|score| {
                ScoreboxLocalView {
                    score_10000: f64::from(score.ex_hundredths),
                    failed: false,
                }
            })
        });
        let machine_itg = chart_hash.as_deref().and_then(|hash| {
            scores::get_machine_record_local(hash).map(|(name, score)| ScoreboxMachineView {
                name,
                score_10000: score.score_percent * 10000.0,
                failed: score.grade == deadsync_score::Grade::Failed,
            })
        });
        ScoreboxSideView {
            joined: player.joined,
            chart_hash,
            online_active: player.leaderboard.online_active(),
            show_ex_score: player.leaderboard.show_ex_score,
            pane_filter,
            display_name: Arc::clone(&player.display_name),
            groovestats_username: Arc::clone(&player.groovestats_username),
            player_initials: Arc::clone(&player.player_initials),
            local_itg,
            local_ex,
            local_hard_ex,
            local_itl,
            machine_itg,
            leaderboards,
        }
    }

    /// Translate the complete fixed wheel request in one pass so profiles,
    /// caches, and online snapshots are captured once per frame. The large
    /// entry match is intentionally kept here because splitting it would pass
    /// the same runtime context through several single-use wrappers.
    pub(super) fn prepare_music_wheel_runtime(
        request: MusicWheelRuntimeRequestRuntime<'_>,
        profiles: &profile_data::ScoreboxRuntimeView,
        display: MusicWheelDisplayPolicy,
    ) -> MusicWheelRuntime {
        let has_srpg = request.slots.iter().any(|slot| {
            matches!(
                slot,
                MusicWheelSlotRuntimeRequest::Song {
                    is_srpg_event: true,
                    ..
                }
            )
        });
        let has_event = has_srpg
            || request.slots.iter().any(|slot| {
                matches!(
                    slot,
                    MusicWheelSlotRuntimeRequest::Song {
                        is_itl_event: true,
                        ..
                    }
                )
            });
        let read_percentages = match request.score_mode {
            config::theme::SelectMusicWheelScoreMode::None => false,
            config::theme::SelectMusicWheelScoreMode::Events => has_event,
            config::theme::SelectMusicWheelScoreMode::All => true,
        };
        let read_event_scores = read_percentages && has_event;
        let joined = [profiles.sides[0].joined, profiles.sides[1].joined];
        let profile_ids: [Option<&str>; 2] = std::array::from_fn(|side_idx| {
            joined[side_idx]
                .then(|| profiles.sides[side_idx].leaderboard.persistent_profile_id())
                .flatten()
        });
        for side_idx in 0..2 {
            let Some(profile_id) = profile_ids[side_idx] else {
                continue;
            };
            if request.read_scores || read_percentages || has_srpg {
                scores::ensure_score_caches_loaded(profile_id);
            }
            if request.rank_source != MusicWheelRankSource::None || read_event_scores {
                scores::ensure_itl_wheel_caches_loaded(profile_id);
            }
        }
        let itl_contexts: [Option<scores::ItlWheelSideContext<'_>>; 2] =
            std::array::from_fn(|side_idx| {
                let fetch = request.sides[side_idx];
                (joined[side_idx]
                    && (request.rank_source != MusicWheelRankSource::None
                        || read_event_scores
                        || fetch.fetch_itl_rank
                        || fetch.fetch_itl_score
                        || fetch.fetch_srpg_score))
                    .then(|| {
                        scores::ItlWheelSideContext::for_profile(
                            &profiles.sides[side_idx].leaderboard,
                        )
                    })
            });
        for (side_idx, side_request) in request.sides.into_iter().enumerate() {
            if !joined[side_idx] {
                continue;
            }
            let Some(chart_hash) = side_request.chart_hash else {
                continue;
            };
            if let Some(context) = itl_contexts[side_idx].as_ref() {
                if side_request.fetch_itl_rank {
                    let _ = context.get_or_fetch_tournament_rank(chart_hash);
                }
                if side_request.fetch_itl_score {
                    let _ = context.get_or_fetch_self_ex_score(chart_hash);
                }
                if side_request.fetch_srpg_score {
                    let _ = context.get_or_fetch_srpg_self_score(chart_hash);
                }
            }
        }
        let overall_ranks: [Option<Arc<deadsync_score::OnlineItlOverallRanks>>; 2] =
            std::array::from_fn(|side_idx| {
                (joined[side_idx] && request.rank_source == MusicWheelRankSource::Overall).then(
                    || {
                        scores::get_cached_itl_tournament_overall_ranks_for_profile(
                            side_idx,
                            joined[side_idx],
                            &profiles.sides[side_idx].leaderboard,
                        )
                    },
                )
            });
        let favorite_queries = request.slots.map(|slot| match slot {
            MusicWheelSlotRuntimeRequest::Empty => profile_data::FavoriteMembershipQuery::None,
            MusicWheelSlotRuntimeRequest::Pack { key } => {
                profile_data::FavoriteMembershipQuery::Pack(key)
            }
            MusicWheelSlotRuntimeRequest::Series { key } => {
                profile_data::FavoriteMembershipQuery::Series(key)
            }
            MusicWheelSlotRuntimeRequest::Song { song, .. } => {
                profile_data::FavoriteMembershipQuery::Song(song)
            }
        });
        let favorite_membership =
            profile_data::runtime_favorite_membership_for_sides(joined, &favorite_queries);
        let unlock_song_dirs = request.slots.map(|slot| match slot {
            MusicWheelSlotRuntimeRequest::Song {
                unlock_song_dir, ..
            } => unlock_song_dir,
            _ => None,
        });
        let unlock_membership =
            scores::itl_song_folders_unlocked_with_profiles(&unlock_song_dirs, profile_ids);
        let score_queries: [Option<(&str, &str)>; MUSIC_WHEEL_SLOT_COUNT * 2] =
            std::array::from_fn(|query_idx| {
                let slot_idx = query_idx / 2;
                let side_idx = query_idx % 2;
                match request.slots[slot_idx] {
                    MusicWheelSlotRuntimeRequest::Song { chart_hashes, .. } => {
                        profile_ids[side_idx].zip(chart_hashes[side_idx])
                    }
                    _ => None,
                }
            });
        let (bundled_scores, wheel_only_scores) = if request.read_scores {
            (
                Some(scores::cached_best_and_wheel_scores(&score_queries)),
                None,
            )
        } else if read_percentages || has_srpg {
            (
                None,
                Some(deadsync_score::runtime_cached_wheel_scores(&score_queries)),
            )
        } else {
            (None, None)
        };
        let slots = std::array::from_fn(|slot_idx| {
            let mut view = MusicWheelSlotRuntime::default();
            match request.slots[slot_idx] {
                MusicWheelSlotRuntimeRequest::Empty => {}
                MusicWheelSlotRuntimeRequest::Pack { .. }
                | MusicWheelSlotRuntimeRequest::Series { .. } => {
                    for side_idx in 0..2 {
                        view.sides[side_idx].favorite =
                            joined[side_idx] && favorite_membership[slot_idx][side_idx];
                    }
                }
                MusicWheelSlotRuntimeRequest::Song {
                    song,
                    chart_hashes,
                    golf_pars,
                    has_edit,
                    is_srpg_event,
                    is_itl_event,
                    unlock_song_dir,
                    sync_pref,
                } => {
                    view.has_edit = has_edit;
                    view.is_srpg_event = is_srpg_event;
                    view.sync_pref = sync_pref;
                    view.golf_pars = golf_pars;
                    for side_idx in 0..2 {
                        if !joined[side_idx] {
                            continue;
                        }
                        let chart_hash = chart_hashes[side_idx];
                        let profile_id = profile_ids[side_idx];
                        let context = itl_contexts[side_idx].as_ref();
                        let side_view = &mut view.sides[side_idx];
                        side_view.favorite = favorite_membership[slot_idx][side_idx];
                        side_view.locked =
                            unlock_song_dir.is_some() && !unlock_membership[slot_idx][side_idx];
                        if let Some(chart_hash) = chart_hash {
                            let slot_query_idx = slot_idx * 2 + side_idx;
                            side_view.score = bundled_scores
                                .as_ref()
                                .and_then(|scores| scores[slot_query_idx].0);
                            side_view.itl_rank = match request.rank_source {
                                MusicWheelRankSource::None => None,
                                MusicWheelRankSource::Chart => context
                                    .and_then(|context| context.cached_tournament_rank(chart_hash)),
                                MusicWheelRankSource::Overall => overall_ranks[side_idx]
                                    .as_ref()
                                    .and_then(|ranks| ranks.get(chart_hash))
                                    .copied(),
                            };
                            let personal = bundled_scores
                                .as_ref()
                                .map(|scores| scores[slot_query_idx].1)
                                .or_else(|| {
                                    wheel_only_scores
                                        .as_ref()
                                        .map(|scores| scores[slot_query_idx])
                                })
                                .unwrap_or_default();
                            side_view.lamp = personal.lamp;
                            if is_srpg_event {
                                side_view.srpg_pass_rate_hundredths = personal.pass_rate_hundredths;
                            }
                            if read_percentages {
                                let online_event_score = context.and_then(|context| {
                                    if is_srpg_event {
                                        context.cached_srpg_self_score(chart_hash)
                                    } else if is_itl_event {
                                        context.cached_self_ex_score(chart_hash)
                                    } else {
                                        None
                                    }
                                });
                                // Use this player's exact chart, not the song's ITL path-map entry.
                                let local_itl = (is_itl_event && !is_srpg_event)
                                    .then(|| {
                                        profile_id.and_then(|id| {
                                            deadsync_score::cached_itl_chart_score(id, chart_hash)
                                        })
                                    })
                                    .flatten();
                                let online_itl_points = (is_itl_event && !is_srpg_event)
                                    .then(|| {
                                        online_event_score.and_then(|ex| {
                                            song.charts
                                                .iter()
                                                .find(|chart| chart.short_hash == chart_hash)
                                                .and_then(|chart| {
                                                    scores::itl_points_for_chart(chart, ex)
                                                })
                                        })
                                    })
                                    .flatten();
                                side_view.percentage = crate::select_music::resolve_wheel_score(
                                    crate::select_music::WheelScoreInput {
                                        mode: request.score_mode,
                                        score_type: request.score_type,
                                        show_fails: request.show_failed_scores,
                                        is_srpg: is_srpg_event,
                                        is_itl: is_itl_event,
                                        personal,
                                        online_event_score,
                                        online_itl_points,
                                        local_itl,
                                    },
                                );
                            }
                        }
                    }
                }
            }
            view
        });
        MusicWheelRuntime {
            joined,
            play_style: profiles.play_style,
            translated_titles: display.translated_titles,
            song_bg_dimmed: display.song_bg_dimmed,
            section_bg_dimmed: display.section_bg_dimmed,
            slots,
        }
    }

    pub(super) fn prepare_select_course_score(
        request: SelectCourseScoreRequest<'_>,
        profiles: &profile_data::ScoreboxRuntimeView,
    ) -> SelectCourseScoreView {
        let pane_side =
            if profile_data::is_single_p2_side(profiles.play_style, profiles.player_side) {
                profile_data::PlayerSide::P2
            } else {
                profile_data::PlayerSide::P1
            };
        let pane_profile = &profiles.sides[profile_data::player_side_index(pane_side)];
        let player_score_percent = request
            .course_hash
            .and_then(|hash| {
                pane_profile
                    .leaderboard
                    .persistent_profile_id()
                    .and_then(|profile_id| {
                        scores::get_cached_local_score_for_profile(profile_id, hash)
                    })
            })
            .filter(|score| {
                score.grade != deadsync_score::Grade::Failed || score.score_percent > 0.0
            })
            .map(|score| score.score_percent);
        let (machine_initials, machine_score_percent) = request
            .course_hash
            .and_then(scores::get_machine_record_local)
            .filter(|(_, score)| {
                score.grade != deadsync_score::Grade::Failed || score.score_percent > 0.0
            })
            .map_or((None, None), |(initials, score)| {
                (Some(initials), Some(score.score_percent))
            });
        SelectCourseScoreView {
            mode_show_ex_score: profiles.sides[0].leaderboard.show_ex_score,
            pane_show_ex_score: pane_profile.leaderboard.show_ex_score,
            player_initials: pane_profile.player_initials.to_string(),
            player_score_percent,
            machine_initials,
            machine_score_percent,
        }
    }

    pub(super) fn select_course_context(
        policy: SelectCoursePolicyView,
        profile: &profile_data::MusicProfileSnapshot,
    ) -> SelectCourseContextRuntime {
        let scorebox = &profile.scorebox;
        SelectCourseContextRuntime {
            policy,
            play_style: scorebox.play_style,
            player_side: scorebox.player_side,
            joined: scorebox.sides.each_ref().map(|side| side.joined),
            music_rate: profile.music_rate,
        }
    }

    pub(super) fn select_course_players(
        profile: &profile_data::MusicProfileSnapshot,
    ) -> [SelectFlowPlayerView; 2] {
        std::array::from_fn(|side_idx| {
            let side = &profile.scorebox.sides[side_idx];
            SelectFlowPlayerView {
                joined: side.joined,
                guest: side.guest,
                display_name: side.display_name.to_string(),
                avatar_texture_key: profile.avatar_texture_keys[side_idx]
                    .as_ref()
                    .map(ToString::to_string),
            }
        })
    }

    pub(super) fn sync_select_course_runtime_view(&mut self, policy: SelectCourseFramePolicy) {
        if self.state.screens.current_screen != CurrentScreen::SelectCourse {
            return;
        }
        let profile_snapshot_changed =
            self.refresh_selection_profile_snapshot(policy.profile_policy());
        let profile_snapshot = self
            .selection_profile_snapshot
            .as_ref()
            .expect("Select Course profile snapshot should be warmed");
        let profile_dirty = self.select_course_profile_rebuild || profile_snapshot_changed;
        self.select_course_profile_rebuild = false;
        if self.select_course_settings_rebuild || profile_dirty {
            let context = Self::select_course_context(policy.context, profile_snapshot);
            self.state.screens.select_course_state.sync_context(context);
        }
        self.select_course_settings_rebuild = false;

        let source = self.state.screens.select_course_state.runtime_token();
        let runtime_dirty = self.select_course_runtime_rebuild
            || self
                .select_course_runtime_key
                .as_ref()
                .is_none_or(|key| !key.matches(source, profile_snapshot, policy.wheel));
        let (music_wheel, score) = if runtime_dirty {
            let profile_view = &profile_snapshot.scorebox;
            let music_wheel = Self::prepare_music_wheel_runtime(
                self.state
                    .screens
                    .select_course_state
                    .music_wheel_runtime_request(),
                profile_view,
                policy.wheel,
            );
            let score = Self::prepare_select_course_score(
                self.state
                    .screens
                    .select_course_state
                    .score_runtime_request(),
                profile_view,
            );
            self.select_course_runtime_key = Some(SelectCourseRuntimeKey::new(
                source,
                profile_snapshot,
                policy.wheel,
            ));
            (Some(music_wheel), Some(score))
        } else {
            (None, None)
        };
        self.select_course_runtime_rebuild = false;
        let players = profile_dirty.then(|| Self::select_course_players(profile_snapshot));
        if players.is_none() && music_wheel.is_none() {
            return;
        }
        self.state
            .screens
            .select_course_state
            .sync_runtime_view(SelectCourseRuntime {
                players,
                music_wheel,
                score,
            });
    }

    /// Select Course advances its wheel from held input during `step_idle` too.
    /// Keep its retained wheel and score presentation on the same selection as
    /// actor construction without rebuilding anything on a steady frame.
    pub(super) fn sync_select_course_runtime_after_step(&mut self, policy: SelectCourseFramePolicy) {
        if self.state.screens.current_screen != CurrentScreen::SelectCourse {
            return;
        }
        let source = self.state.screens.select_course_state.runtime_token();
        let synced = self
            .select_course_runtime_key
            .as_ref()
            .map(|key| key.source);
        if post_step_sync_needed(synced, source) {
            self.sync_select_course_runtime_view(policy);
        }
    }

    pub(super) fn sync_main_menu_runtime_view(&mut self) {
        let view = crate::main_menu::runtime_view(self.state.coin.coin_balance());
        self.state.screens.menu_state.sync_runtime(view);
    }

    pub(super) fn coin_select_music_init_view(
        &self,
        mut view: SelectMusicInitHostRuntime,
    ) -> SelectMusicInitHostRuntime {
        view.show_random_entries = self
            .state
            .screens
            .wheel(CurrentScreen::SelectMusic)
            .is_some_and(|selection| selection.show_random_entries());
        let options = config::runtime::get().coin;
        let session = profile::get_session_snapshot();
        let premium_free = matches!(session.play_mode, profile_data::PlayMode::PremiumFree);
        let now = Instant::now();
        for pack in &mut view.song_packs {
            pack.songs.retain(|song| {
                if premium_free {
                    self.state
                        .coin
                        .premium_song_allowed(options, song.music_length_seconds, now)
                } else {
                    self.state.coin.song_allowed(
                        options,
                        song.precise_last_second(),
                        session.music_rate,
                        now,
                    )
                }
            });
        }
        view.song_packs.retain(|pack| !pack.songs.is_empty());
        view
    }

    pub(super) const fn sync_light_input(&mut self, ev: &InputEvent) {
        match light_input_route(ev.action, ev.pressed) {
            LightInputRoute::Pad {
                player,
                button,
                pressed,
            } => {
                self.lights.set_button_pressed(player, button, pressed);
            }
            LightInputRoute::Menu {
                player,
                button,
                pressed,
            } => {
                self.lights.set_menu_button_pressed(player, button, pressed);
            }
            LightInputRoute::Ignore => {}
        }
    }

    pub(super) fn current_light_hide_flags(&self) -> [HideFlags; 2] {
        let screen = self.state.screens.current_screen;
        let gameplay_state = match screen {
            CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_ref(),
            CurrentScreen::Practice => self
                .state
                .screens
                .practice_state
                .as_ref()
                .map(|state| &state.gameplay),
            _ => None,
        };
        gameplay_state.map_or_else(
            || [HideFlags::default(); 2],
            |state| {
                hide_flags_for_profiles(std::array::from_fn(|player| {
                    state.profiles()[player].hide_light_type
                }))
            },
        )
    }

    pub(super) fn sync_gameplay_light_blinks(
        &mut self,
        target: GameplayLightSyncTarget,
        simplify_bass: bool,
        smx_enabled: bool,
        play_style: profile_data::PlayStyle,
        player_side: profile_data::PlayerSide,
    ) {
        let gameplay = match target {
            GameplayLightSyncTarget::Gameplay => self.state.screens.gameplay_state.as_ref(),
            GameplayLightSyncTarget::Practice => self
                .state
                .screens
                .practice_state
                .as_ref()
                .map(|state| &state.gameplay),
            GameplayLightSyncTarget::Clear => None,
        };
        if let Some(gameplay) = gameplay {
            let notes = gameplay.notes();
            self.gameplay_lights.queue_blinks(
                &mut self.lights,
                lights::gameplay::GameplayLightFrame {
                    music_time_ns: gameplay.current_music_time_ns(),
                    chart_id: notes.as_ptr() as usize,
                    note_count: notes.len(),
                    note_times_ns: gameplay.note_time_cache_ns(),
                    cols_per_player: gameplay.cols_per_player(),
                },
                simplify_bass,
                |index| gameplay_pad_light_column(&notes[index]),
            );
            if smx_enabled {
                self.smx_panels.update(gameplay, play_style, player_side);
            } else {
                self.smx_panels.deactivate();
            }
            return;
        }
        self.gameplay_lights.clear();
        self.smx_panels.deactivate();
    }

    /// Keep the SMX pad GIF state in step with the options and the current screen:
    /// the full-pad background follows the screen role (and the current song's
    /// per-song/per-pack override, if any), and the judgement animation set
    /// follows the (enabled, pack) pair. Cheap per frame: lookups only happen
    /// when the toggle, screen role, pack, or current song folder changes, and
    /// the driver deduplicates the rest.
    pub(super) fn sync_smx_pad_gifs(
        &mut self,
        enabled: bool,
        smx_input: bool,
        idle_black: bool,
        theme_index: i32,
        bg_packs: [config::options::SmxPackName; 2],
        judge_packs: [config::options::SmxPackName; 2],
    ) {
        let frame_plan = smx_pad_gif_frame_plan(
            self.state.screens.current_screen,
            enabled,
            smx_input,
            self.state.screens.options_state.is_smx_config_view(),
            self.state.screens.evaluation_stage.as_ref(),
        );
        let role = frame_plan.role;

        // Idle-black mode: when the feature is on and the screen would normally
        // show a background (role is Some) but nothing resolves for it, keep the
        // worker active so the pads hold solid black instead of reverting to the
        // pad firmware's built-in lighting. Screens with no role (Init,
        // TestLights, pad assignment, the SMX options assignment preview) still
        // release the pads: they drive the LEDs themselves. Runs before the
        // dedup key check below because the option is not part of the key; the
        // driver dedups the value itself.
        self.smx_panels.set_idle_black(role.is_some() && idle_black);

        // A song rescan may have changed per-song/per-pack files; drop the
        // scoped cache and force a re-resolve (a recycled `Arc` pointer must not
        // read as the same song).
        let generation = deadsync_simfile::runtime_cache::song_cache_generation();
        if generation != self.smx_scoped_bg_generation {
            self.smx_scoped_bg_generation = generation;
            self.smx_scoped_bg_cache.clear();
            self.smx_bg_synced = None;
        }

        // The song whose per-song/per-pack background applies here: the playing
        // song in gameplay, the highlighted song on song select. Identified by
        // `Arc` pointer so the per-frame dedup never allocates.
        let song = frame_plan
            .current_song_needed
            .then(|| self.current_smx_song())
            .flatten();
        let song_id = song.as_ref().map(|s| std::sync::Arc::as_ptr(s) as usize);

        // On results screens, include the grade (and the difficulty of the chart
        // that earned it) in the key so a new result re-resolves to a
        // grade/difficulty-specific gif even when the role and song haven't changed.
        let result_context = frame_plan.result_context;
        let eval_grade = result_context.grade;
        let eval_difficulty = result_context.difficulty;

        let synced = SmxAnimationSyncKey::new(
            enabled,
            role,
            bg_packs,
            judge_packs,
            song_id,
            result_context.grade_sprite_state(),
            eval_difficulty,
        );
        if self.smx_bg_synced == Some(synced) {
            return;
        }
        let pack_changed = self
            .smx_bg_synced
            .is_none_or(|previous| previous.packs_changed(synced));
        self.smx_bg_synced = Some(synced);

        let song_dir = song
            .as_ref()
            .and_then(|s| s.simfile_path.parent())
            .map(Path::to_path_buf);
        // The song's tempo selects among BPM variants of a role (denser gif at
        // low tempo, sparser at high). `max_bpm` is the conservative pick: the
        // chosen variant stays under the pad's 30fps even at the song's fastest.
        let song_bpm = song
            .as_ref()
            .map(|s| s.max_bpm as f32)
            .filter(|b| b.is_finite() && *b > 0.0);

        // Resolve and push the background for each pad slot independently so P1 and P2
        // can show different packs in versus mode. Scoped (per-song/per-pack folder) gifs
        // are pack-independent and may resolve to the same Arc for both slots; the driver
        // deduplicates by pointer so no redundant work reaches the worker.
        for pad in 0..deadsync_smx::panels::PADS {
            let pack_str = (!bg_packs[pad].is_empty()).then_some(bg_packs[pad].as_str());
            let anim = role.and_then(|role| {
                // Resolution order: the song's own background, then its pack's, then
                // the global pack (selected -> basic), then the global `default`
                // role. `_25` is the baseline both pad layouts render; 16-LED pads
                // show its outer ring. Each tier picks the BPM-best variant.
                // Scoped (song/pack folder) gifs are authored by the song and sit
                // above pack policy, so the selected pack's `CanBeEmpty` does not
                // affect them.
                let scoped = song_dir
                    .as_deref()
                    .and_then(|dir| self.resolve_scoped_smx_background(dir, role, song_bpm));
                scoped.or_else(|| {
                    let registry = self.smx_gif_registry().clone();
                    let size = deadsync_smx::gifs::PadSize::Leds25;
                    // Global-registry role candidates, most specific first: on
                    // results screens the grade- and difficulty-specific roles
                    // (`results_role_candidates` documents and tests the exact
                    // order), then the screen role, then the global `default`
                    // role. A candidate the selected pack declares under
                    // `CanBeEmpty` (and doesn't supply) ends the chain with no
                    // animation at all: the pack opted that name out, so a later
                    // candidate must not resurrect one.
                    let mut candidates: Vec<String> = if role == "results" {
                        eval_grade
                            .map(|grade| {
                                deadsync_smx::panel_fx::results_role_candidates(
                                    grade.gif_suffix(),
                                    grade.gif_base().map(|base| base.gif_suffix()),
                                    eval_difficulty,
                                )
                            })
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    candidates.push(role.to_owned());
                    candidates.push("default".to_owned());
                    for name in &candidates {
                        if registry.background_declared_empty(pack_str, name, size) {
                            return None;
                        }
                        if let Some(anim) = registry.background(pack_str, name, size, song_bpm) {
                            // Only pack-resolved gifs get tinted; a per-song/pack
                            // scoped gif (the `scoped` branch above) is fully
                            // authored by the song and left as-is.
                            return Some(self.maybe_tint_smx_background(
                                pack_str,
                                role,
                                eval_difficulty,
                                anim,
                                theme_index,
                            ));
                        }
                    }
                    None
                })
            });
            let background = anim.map(|anim| {
                // A beat-suffixed gif beat-locks on song select, the one screen with
                // a live beat source (the music preview); elsewhere it plays realtime
                // rather than freezing on a stale beat.
                let clock = match anim.beats_per_loop {
                    Some(beats_per_loop) if frame_plan.beat_locked => {
                        deadsync_smx::panels::Clock::BeatLocked { beats_per_loop }
                    }
                    _ => deadsync_smx::panels::Clock::Realtime,
                };
                (anim, clock)
            });
            self.smx_panels.set_background_for_pad(pad, background);
        }

        if pack_changed {
            for pad in 0..deadsync_smx::panels::PADS {
                let gifs = if enabled {
                    let registry = self.smx_gif_registry().clone();
                    let judge_pack_str =
                        (!judge_packs[pad].is_empty()).then_some(judge_packs[pad].as_str());
                    deadsync_smx::panel_fx::JudgementGifs::resolve(&registry, judge_pack_str)
                } else {
                    deadsync_smx::panel_fx::JudgementGifs::default()
                };
                self.smx_panels.set_judgement_gifs_for_pad(pad, gifs);
            }
        }
    }

    /// Black out the unused pad slot when a single player is in game mode.
    /// In Versus / Doubles both pads are in use; in Single play the non-session slot
    /// gets solid black so only the pad the player stands on is lit.
    pub(super) fn sync_smx_pad_blackout(
        &mut self,
        enabled: bool,
        play_style: profile_data::PlayStyle,
        player_side: profile_data::PlayerSide,
    ) {
        let blackout = smx_pad_blackout(
            self.state.screens.current_screen,
            enabled,
            play_style,
            player_side,
        );
        if blackout != self.smx_blackout_synced {
            self.smx_blackout_synced = blackout;
            for (pad, &on) in blackout.iter().enumerate() {
                self.smx_panels.set_pad_blackout(pad, on);
            }
        }
    }

    /// The song whose per-song/per-pack SMX background applies on the current
    /// screen: the playing song in gameplay/practice, the highlighted song on
    /// song select. `None` elsewhere or with no song. A cheap `Arc` clone.
    pub(super) fn current_smx_song(&self) -> Option<std::sync::Arc<deadsync_chart::SongData>> {
        let screens = &self.state.screens;
        match screens.current_screen {
            CurrentScreen::Gameplay => screens.gameplay_state.as_ref().map(|gs| gs.song_arc()),
            CurrentScreen::Practice => screens
                .practice_state
                .as_ref()
                .map(|ps| ps.gameplay.song_arc()),
            CurrentScreen::SelectMusic => screens.select_music_state.highlighted_song(),
            _ => None,
        }
    }

    /// Resolve a per-song then per-pack background for `role` from the song
    /// folder's and pack folder's `smx-pad-lights/` subfolders, decoding once
    /// and caching the variant list (an empty list is the negative "no gif
    /// here" entry) so a folder is touched at most once per song-cache
    /// generation. Picks the BPM-best variant for `song_bpm`.
    pub(super) fn resolve_scoped_smx_background(
        &mut self,
        song_dir: &Path,
        role: &'static str,
        song_bpm: Option<f32>,
    ) -> Option<std::sync::Arc<deadsync_smx::gifs::FullPadAnim>> {
        let song_scope = song_dir.join("smx-pad-lights");
        let pack_scope = song_dir.parent().map(|p| p.join("smx-pad-lights"));
        for dir in std::iter::once(song_scope).chain(pack_scope) {
            let variants = self
                .smx_scoped_bg_cache
                .entry((dir.clone(), role))
                .or_insert_with(|| {
                    deadsync_smx::gifs::load_scoped_background(
                        &dir,
                        role,
                        deadsync_smx::gifs::PadSize::Leds25,
                    )
                });
            if let Some(anim) = deadsync_smx::gifs::select_variant(variants, song_bpm) {
                return Some(anim);
            }
        }
        None
    }

    /// Decode the SMX GIF assets on first use. A cold path: runs when the pad-gifs
    /// option first resolves a background, never per frame.
    pub(super) fn smx_gif_registry(&mut self) -> &std::sync::Arc<deadsync_smx::gifs::GifRegistry> {
        self.smx_gifs.get_or_insert_with(|| {
            let root = deadsync_assets::resolve_asset_path("assets");
            std::sync::Arc::new(deadsync_smx::gifs::GifRegistry::load(&root))
        })
    }

    /// Recolor a resolved background to the played chart's difficulty color if
    /// `pack` declares `role` under `MatchColorToDifficulty` in its
    /// `gifpack.ini`; otherwise returns `anim` unchanged. Reuses the same
    /// configured color scheme the rest of the UI uses for difficulty. Cheap:
    /// a cache keyed by (pack, role, difficulty) holds one tinted `Arc` per
    /// combination, recomputed only when the theme color or color scheme
    /// changes (never per frame).
    pub(super) fn maybe_tint_smx_background(
        &mut self,
        pack_str: Option<&str>,
        role: &'static str,
        difficulty: Option<&'static str>,
        anim: std::sync::Arc<deadsync_smx::gifs::FullPadAnim>,
        theme_index: i32,
    ) -> std::sync::Arc<deadsync_smx::gifs::FullPadAnim> {
        let Some(difficulty) = difficulty else {
            return anim;
        };
        if !self
            .smx_gif_registry()
            .background_wants_difficulty_tint(pack_str, role)
        {
            return anim;
        }
        let cache_key = (
            pack_str
                .unwrap_or(deadsync_smx::gifs::DEFAULT_PACK)
                .to_owned(),
            role,
            difficulty,
        );
        let difficulty_color_scheme = config::runtime::get().difficulty_color_scheme;
        if let Some((cached_theme, cached_scheme, cached_anim)) =
            self.smx_difficulty_tint_cache.get(&cache_key)
            && *cached_theme == theme_index
            && *cached_scheme == difficulty_color_scheme
        {
            return cached_anim.clone();
        }
        let target_rgba = (self.theme_palette.difficulty_rgba)(
            difficulty,
            theme_index,
            difficulty_color_scheme,
        )
        .map(|c| (c * 255.0).round() as u8);
        // The palette is sRGB for screen use; the pad LEDs are linear, so the
        // pastel difficulty colors read as off-white without this correction.
        let target_rgb =
            deadsync_smx::gifs::saturate_for_leds([target_rgba[0], target_rgba[1], target_rgba[2]]);
        let tinted = std::sync::Arc::new(deadsync_smx::gifs::tint_full_pad(&anim, target_rgb));
        self.smx_difficulty_tint_cache.insert(
            cache_key,
            (theme_index, difficulty_color_scheme, tinted.clone()),
        );
        tinted
    }

}
