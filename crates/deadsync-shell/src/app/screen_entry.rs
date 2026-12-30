use super::*;

impl App {
    pub(super) fn reset_options_state_for_entry(&mut self, from: CurrentScreen) {
        let mut layout = deadsync_theme::system_options::SystemOptionsLayout::default();
        if let Some(presentation) = &mut self.state.screens.system_options_presentation {
            presentation.reset();
            layout = presentation.layout();
        }
        if from == CurrentScreen::OverscanAdjustment && layout.return_overscan_to_graphics {
            self.state.screens.options_state.open_graphics_submenu();
            return;
        }
        let old_options = &self.state.screens.options_state;
        let main_selection = options_entry_restores_main_selection(from, old_options.is_main_view())
            .then_some(old_options.selected());
        let current_color_index = self.state.screens.options_state.color_index();
        self.state.screens.options_state = (self.state.screens.options_mount.init)(
            options_init_view(
                &self.dirs,
                audio_requests::options_view(&self.audio),
                self.state.coin.bookkeeping(),
                layout,
                self.theme_palette.judgment_preset,
            ),
            &self.frame_config,
        );
        self.state
            .screens
            .options_state
            .set_color_index(current_color_index);
        if let Some(selected) = main_selection {
            self.state
                .screens
                .options_state
                .restore_main_selection(selected);
        }
        self.options_song_pack_generation =
            deadsync_simfile::runtime_cache::song_cache_generation();
        if main_selection.is_none()
            && matches!(
                from,
                CurrentScreen::Mappings | CurrentScreen::Input | CurrentScreen::ConfigurePads
            )
        {
            self.state.screens.options_state.open_input_submenu();
        } else if from == CurrentScreen::TestLights {
            self.state.screens.options_state.open_lights_submenu();
        } else if from == CurrentScreen::OverscanAdjustment {
            self.state.screens.options_state.open_graphics_submenu();
        } else if from == CurrentScreen::SmxAssignPads {
            self.state.screens.options_state.open_smx_config_submenu();
        }
    }


    pub(super) fn handle_audio_and_profile_on_fade(
        &mut self,
        prev: CurrentScreen,
        target: CurrentScreen,
    ) -> Vec<Command> {
        let config = config::runtime::get();
        let from_player_options = prev == CurrentScreen::PlayerOptions;
        let player_options = if from_player_options {
            let session = profile::get_session_snapshot();
            self.state
                .screens
                .player_options_state
                .as_ref()
                .map(|state| {
                    let selection = state.selection();
                    (selection.scroll_speeds, selection.preferred, selection.music_rate)
                })
                .or_else(|| {
                    self.state.pending_stage.as_ref().map(|start| {
                        (
                            start.options.scroll_speeds,
                            start.chart_difficulty_index,
                            start.options.music_rate,
                        )
                    })
                })
                .map(|(scroll_speed, chart_difficulty_index, music_rate)| PlayerOptionsTransition {
                    scroll_speed,
                    chart_difficulty_index,
                    music_rate,
                    play_style: session.play_style,
                    player_side: session.player_side,
                })
        } else {
            None
        };
        let submitted_music_rate = player_options.as_ref().map(|options| options.music_rate);
        let entry_music = (target == CurrentScreen::Evaluation).then(|| {
            use deadsync_theme::TransitionMusic;
            if prev == target {
                TransitionMusic::Keep
            } else {
                self.state.screens.stage_presentation.evaluation_audio().music_loop.map_or(
                    TransitionMusic::Stop,
                    |asset| TransitionMusic::Play {
                        path: deadsync_assets::resolve_asset_path(asset),
                        looping: true,
                    },
                )
            }
        });
        let transitions = self.state.screens.transitions;
        let plan = transition_effect_plan(
            TransitionEffectContext {
                previous: prev,
                target,
                entry_music,
                player_options,
                select_music_preferred_difficulty: (prev == CurrentScreen::SelectMusic)
                    .then_some(self.state.screens.select_music_state.step_slots()[0].1),
            },
            |from, to| (transitions.music)(from, to, deadsync_theme::TransitionKind::Global, &config),
            transitions.stop_screen_sfx_on_exit,
        );
        // Lua Sound actors and their detached overlapping voices belong to the
        // outgoing gameplay screen, including an authored gameplay reload.
        if plan.stop_screen_sfx {
            self.audio.stop_screen_sfx();
            self.ui_sfx.screen.clear();
        }
        if plan.clear_play_background
            && let Some(backend) = self.backend.as_mut()
        {
            self.dynamic_media
                .set_background(&mut self.asset_manager, backend, None, 0.0, false);
        }
        if from_player_options {
            for command in &plan.commands {
                if let Command::UpdateScrollSpeed { side, setting } = command {
                    debug!("Saved scroll speed ({side:?}): {setting}");
                }
            }
            if let Some(rate) = submitted_music_rate {
                debug!("Session music rate set to {rate:.2}x");
            }
        }
        if let Some(preferred) = plan.preferred_difficulty_index {
            self.state.session.preferred_difficulty_index = preferred;
            if from_player_options {
                debug!("Updated preferred difficulty index to {preferred} from PlayerOptions");
            }
        }
        plan.commands
    }

    /// Begin a new play session: start the session timer, clear per-session state,
    /// and drop the SMX managed-config resolve signatures so each connected pad's
    /// default is reasserted for the new session. (A manual Apply from a prior
    /// session writes the pad + marker but not the resolve signature, so without
    /// the reset the override would persist into the next session — unlike a full
    /// app restart, which always resolves fresh.) No-op if a session is active.
    pub(super) fn begin_play_session(&mut self) {
        if !self.state.session.begin_play_session(Instant::now()) {
            return;
        }
        let coin = config::runtime::get().coin;
        if matches!(coin.mode, config::coin::CoinMode::Home) {
            let _ = self.state.coin.begin_play(coin);
        }
        self.pad_config_sync.reset_signatures();
        debug!("Session timer started.");
    }

    pub(super) fn sync_profile_load_state(
        &mut self,
        profiles: &[profile_data::Profile; profile_data::PLAYER_SLOTS],
    ) {
        self.state.session.combo_carry = profile::combo_carry_for_profiles(profiles);
        let session = profile::get_session_snapshot();
        let play_style = session.play_style;
        let active_side = session.player_side;
        let active_ix = profile_data::player_side_index(active_side);
        self.state.session.preferred_difficulty_index =
            profile::preferred_difficulty_for_profile(&profiles[active_ix], play_style);

        if let Some(backend) = self.backend.as_mut() {
            self.dynamic_media.set_profile_avatar_for_side(
                &mut self.asset_manager,
                backend,
                profile_data::PlayerSide::P1,
                profiles[0].avatar_path.clone(),
            );
            self.dynamic_media.set_profile_avatar_for_side(
                &mut self.asset_manager,
                backend,
                profile_data::PlayerSide::P2,
                profiles[1].avatar_path.clone(),
            );
        }
    }

    pub(super) fn prepare_screen_state(&mut self, prev: CurrentScreen, target: CurrentScreen) {
        // A preview's audio stops with the screen; its download stops here,
        // and so does a pack sync measure that is still running. So does a
        // rip still looking for songs -- every counted request it would go on
        // to make is for a stage nobody is watching. A kept rip carries on.
        if prev == CurrentScreen::ContentBrowser && target != CurrentScreen::ContentBrowser {
            deadsync_online::smo_songs::runtime_preview_stop();
            deadsync_online::rip_packs::runtime_stop_search();
            self.sync_analysis
                .cancel(SyncOwner::ContentBrowserPack);
        }
        if prev == CurrentScreen::SelectColor {
            let idx = self.state.screens.select_color().color_index();
            self.sync_screen_color_index(idx);
        } else if prev == CurrentScreen::Options {
            let idx = self.state.screens.options_state.color_index();
            self.sync_screen_color_index(idx);
        }

        if target == CurrentScreen::Menu {
            self.state.session.reset_for_menu(profile::combo_carry());
            self.state.screens.course_evaluation.reset();
            self.state.screens.menu_state.reset();
        } else if target == CurrentScreen::Init {
            let active_color_index = self.state.screens.menu_state.color_index();
            self.state.screens.startup_screen.reset_intro(active_color_index);
            if matches!(prev, CurrentScreen::Menu | CurrentScreen::GameOver)
                && let Some(intro) = self.state.screens.attract.as_mut()
            {
                let (song_limit, course_limit) = intro.timeline.record_limits();
                intro.timeline.start_idle(
                    deadsync_profile_gameplay::cabinet_records::recent_records(song_limit, course_limit),
                );
            }
        } else if target == CurrentScreen::Options {
            self.reset_options_state_for_entry(prev);
        } else if target == CurrentScreen::ContentBrowser {
            self.state.screens.content_browser_state.on_enter();
            // Ready by the first preview: a Lua skin can take a moment to
            // compile, and the window should not open on bare squares.
            self.browser_skin
                .want(browser_skin::preview_noteskin_name());
            let color_index = self.state.screens.menu_state.color_index();
            self.state
                .screens
                .content_browser_state
                .set_color_index(color_index);
        } else if target == CurrentScreen::Credits {
            let color_index = self.state.screens.options_state.color_index();
            self.state.screens.credits_state =
                (self.state.screens.service_screens_mount.init_credits)(&self.frame_config);
            self.state
                .screens
                .credits_state
                .set_color_index(color_index);
        } else if target == CurrentScreen::ConfigurePads {
            deadsync_reflex::refresh();
            self.state
                .screens
                .pad_config_state
                .set_fsr_enabled(config::runtime::get().use_fsrs || deadsync_reflex::connected());
        } else if target == CurrentScreen::ManageLocalProfiles {
            let color_index = self.state.screens.options_state.color_index();
            self.state.screens.manage_local_profiles_state =
                (self.state.screens.service_screens_mount.init_manage_local_profiles)(
                    crate::local_profiles::view(),
                    &self.frame_config,
                );
            self.state
                .screens
                .manage_local_profiles_state
                .set_color_index(color_index);
        } else if target == CurrentScreen::Mappings {
            let color_index = self.state.screens.options_state.color_index();
            self.state.screens.mappings_state =
                (self.state.screens.service_screens_mount.init_mappings)(
                    crate::mappings::runtime_view(),
                    &self.frame_config,
                );
            self.state
                .screens
                .mappings_state
                .set_color_index(color_index);
        } else if target == CurrentScreen::Input {
            let config = config::runtime::get();
            self.state
                .screens
                .input_state
                .on_enter(config.three_key_navigation && config.only_dedicated_menu_buttons);
        } else if target == CurrentScreen::TestLights {
            let color_index = self.state.screens.options_state.color_index();
            self.state.screens.test_lights_state =
                (self.state.screens.service_screens_mount.init_test_lights)(&self.frame_config);
            self.state
                .screens
                .test_lights_state
                .set_color_index(color_index);
            self.state.screens.test_lights_state.on_enter();
            self.lights.set_test_auto_cycle();
        } else if target == CurrentScreen::OverscanAdjustment {
            let color_index = self.state.screens.options_state.color_index();
            self.state.screens.overscan_adjustment_state =
                (self.state.screens.service_screens_mount.init_overscan_adjustment)(
                    &self.frame_config,
                );
            self.state
                .screens
                .overscan_adjustment_state
                .set_color_index(color_index);
            self.state
                .screens
                .overscan_adjustment_state
                .on_enter(screen_nav::overscan_view());
        } else if target == CurrentScreen::SmxAssignPads {
            let color_index = self.state.screens.options_state.color_index();
            self.state.screens.smx_assign_state =
                (self.state.screens.service_screens_mount.init_smx_assign)(&self.frame_config);
            self.state
                .screens
                .smx_assign_state
                .set_color_index(color_index);
            self.state
                .screens
                .smx_assign_state
                .on_enter(&crate::smx_config::smx_assignment_view(), prev);
        } else if target == CurrentScreen::SelectProfile {
            let color_index = self.state.screens.select_profile_state.color_index();
            let view = crate::local_profiles::picker_view();
            let context = crate::screen_flow::profile_picker_context(
                prev,
                color_index,
                self.state.session.menu_start_side,
                || {
                    let session = profile::get_session_snapshot();
                    [
                        session.side_joined(profile_data::PlayerSide::P1),
                        session.side_joined(profile_data::PlayerSide::P2),
                    ]
                },
            );
            self.state.screens.select_profile_state = (self.state.screens.profile_picker_factory)(
                view,
                context,
                &self.frame_config,
                &self.language,
            );
        } else if target == CurrentScreen::SelectStyle {
            if let Some(selection) = self.state.screens.selection_presentation.as_mut() {
                selection.enter_play_selection();
            }
            let current_color_index = self.state.screens.select_style_state.color_index();
            self.state.screens.select_style_state = (self.state.screens.selection_flow_mount.init_style)(
                crate::select_flow::runtime_view(),
                &self.frame_config,
                &self.language,
            );
            self.state
                .screens
                .select_style_state
                .set_color_index(current_color_index);
        } else if target == CurrentScreen::SelectPlayMode {
            if let Some(selection) = self.state.screens.selection_presentation.as_mut() {
                selection.enter_play_selection();
            }
            let current_color_index = match prev {
                CurrentScreen::SelectStyle => self.state.screens.select_style_state.color_index(),
                CurrentScreen::SelectProfile => {
                    self.state.screens.select_profile_state.color_index()
                }
                CurrentScreen::Menu => self.state.screens.menu_state.color_index(),
                _ => self.state.screens.select_play_mode_state.color_index(),
            };
            self.state.screens.select_play_mode_state =
                (self.state.screens.selection_flow_mount.init_mode)(
                    crate::select_flow::runtime_view(),
                    &self.frame_config,
                    &self.language,
                );
            self.state
                .screens
                .select_play_mode_state
                .set_color_index(current_color_index);
            self.state.screens.select_play_mode_state.on_enter();
            if let Some(menu) = self
                .state
                .screens
                .selection_presentation
                .as_ref()
                .and_then(|selection| selection.play_mode_menu())
            {
                self.state
                    .screens
                    .select_play_mode_state
                    .set_menu(menu, self.state.session.preferred_difficulty_index);
            }
        } else if target == CurrentScreen::ProfileLoad {
            let current_color_index = match prev {
                CurrentScreen::SelectPlayMode => {
                    self.state.screens.select_play_mode_state.color_index()
                }
                CurrentScreen::SelectStyle => self.state.screens.select_style_state.color_index(),
                CurrentScreen::SelectProfile => {
                    self.state.screens.select_profile_state.color_index()
                }
                CurrentScreen::Menu => self.state.screens.menu_state.color_index(),
                _ => self.state.screens.profile_load_state.color_index(),
            };
            self.state.screens.profile_load_state =
                (self.state.screens.selection_flow_mount.init_profile_load)(&self.frame_config);
            self.state
                .screens
                .profile_load_state
                .set_color_index(current_color_index);
            let profiles =
                profile_data::app_runtime::load_default_profiles_for_joined_sides_with_defaults(
                    crate::local_profiles::configured_default_profiles(),
                );
            let profiles = if let Some(index) = self.state.session.pending_difficulty_index.take() {
                let session = profile::get_session_snapshot();
                for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
                    if session.side_joined(side) {
                        profile::update_preferred_difficulty_for_side(side, session.play_style, index);
                    }
                }
                std::array::from_fn(|side| profile::get_for_side(profile_data::player_side_for_index(side)))
            } else {
                profiles
            };
            self.sync_profile_load_state(&profiles);
            let play_mode = profile::get_session_play_mode();
            let select_music =
                self.coin_select_music_init_view(crate::select_music::init_view(&self.dirs));
            self.profile_load.start(play_mode, select_music);
        } else if target == CurrentScreen::PlayerOptions {
            if prev == CurrentScreen::SelectCourse {
                if !self.start_course_run_from_selected(StageLaunchTarget::PlayerOptions) {
                    self.state.screens.player_options_state = None;
                    return;
                }
                let color_index = self.state.screens.select_course_state.color_index();
                if !self.prepare_course_stage(color_index, true) {
                    self.state.screens.player_options_state = None;
                    warn!("Unable to prepare PlayerOptions for the selected course.");
                }
            } else {
                let selection = (prev == CurrentScreen::SelectMusic)
                    .then(|| self.take_ready_song_selection(StageLaunchTarget::PlayerOptions))
                    .flatten()
                    .or_else(|| self.state.screens.select_music_state.selected_song_choice())
                    .expect("cannot open player options without a selected song");
                let (chart_steps_index, preferred_difficulty_index) = selection.resolved_chart_slots(
                    gameplay_play_style_from_profile(profile::get_session_play_style()),
                );

                let color_index = self.state.screens.select_music_state.color_index();
                let return_screen = if prev == CurrentScreen::Practice {
                    CurrentScreen::Practice
                } else {
                    CurrentScreen::SelectMusic
                };
                self.state.screens.player_options_state =
                    Some(crate::player_options::PlayerOptionsState::new(
                        self.state.screens.player_options_editor,
                        PlayerOptionsEntry {
                            song: selection.song,
                            steps: chart_steps_index,
                            preferred: preferred_difficulty_index,
                            color_index,
                            return_screen,
                            fixed_stepchart_label: None,
                            noteskin_catalog: noteskin_catalog_view(&self.dirs),
                            smx_gif_catalog: crate::smx_config::smx_gif_catalog_view(),
                            heart_rate_devices: crate::heart_rate::devices_view(),
                            view: crate::player_options::init_view(self.theme_palette.judgment_preset),
                            scroll_speeds: None,
                        },
                        &self.frame_config,
                        self.state.screens.player_options_layout.as_ref(),
                    ));
            }
        } else if target == CurrentScreen::Gameplay && prev == CurrentScreen::Gameplay {
            if self.state.session.course_run.is_some() && self.pending_song_lua_reload.is_none() {
                let color_index = self.state.screens.gameplay_state.as_ref().map_or(
                    self.state.screens.select_course_state.color_index(),
                    |gs| gs.gameplay.active_color_index(),
                );
                if !self.prepare_course_stage(color_index, false) {
                    self.state.pending_stage = None;
                    warn!("Unable to prepare gameplay for the next course stage.");
                }
            }
        } else if matches!(target, CurrentScreen::Gameplay | CurrentScreen::Practice)
            && (prev == CurrentScreen::SelectMusic
                || (target == CurrentScreen::Gameplay && prev == CurrentScreen::SelectCourse))
            && self.state.screens.player_options_state.is_none()
            && self.state.pending_stage.is_none()
        {
            if prev == CurrentScreen::SelectCourse {
                if !self.start_course_run_from_selected(StageLaunchTarget::Gameplay) {
                    warn!("Unable to start gameplay: selected course has no playable stages.");
                    return;
                }
                let color_index = self.state.screens.select_course_state.color_index();
                if !self.prepare_course_stage(color_index, false) {
                    warn!("Unable to prepare gameplay for the selected course stage.");
                }
            } else {
                let selection = self
                    .take_ready_song_selection(StageLaunchTarget::Gameplay)
                    .or_else(|| self.state.screens.select_music_state.selected_song_choice())
                    .expect("cannot start Gameplay or Practice without a selected song");
                self.state.pending_stage = Some(self.stage_start_for_song_selection(selection));
            }
        }
        if target == CurrentScreen::PlayerOptions
            && let Some(state) = self.state.screens.player_options_state.as_mut()
        {
            state.prepare(&self.asset_manager);
        }
    }

    pub(super) fn sync_screen_color_index(&mut self, idx: i32) {
        self.state.screens.menu_state.set_color_index(idx);
        self.state.screens.select_profile_state.set_color_index(idx);
        self.state.screens.select_style_state.set_color_index(idx);
        self.state
            .screens
            .select_play_mode_state
            .set_color_index(idx);
        self.state.screens.profile_load_state.set_color_index(idx);
        self.state.screens.select_music_state.set_color_index(idx);
        self.state.screens.select_course_state.set_color_index(idx);
        self.state.screens.options_state.set_color_index(idx);
        self.state.screens.credits_state.set_color_index(idx);
        self.state
            .screens
            .manage_local_profiles_state
            .set_color_index(idx);
        self.state.screens.input_state.set_color_index(idx);
        self.state.screens.pad_config_state.set_color_index(idx);
        self.state.screens.test_lights_state.set_color_index(idx);
        self.state
            .screens
            .evaluation_summary_state
            .set_color_index(idx);
        self.state.screens.initials_state.set_color_index(idx);
        self.state.screens.gameover_state.set_color_index(idx);
        if let Some(gs) = self.state.screens.gameplay_state.as_mut() {
            gs.set_color_indices(idx, idx);
        }
    }

    pub(super) fn handle_screen_entry_on_fade(
        &mut self,
        prev: CurrentScreen,
        target: CurrentScreen,
    ) -> Vec<Command> {
        let mut commands = Vec::new();
        if target == CurrentScreen::PlayerOptions
            && self.state.screens.player_options_state.is_some()
        {
            self.ui_sfx.play_cue(&mut self.audio, UiCue::OpenPlayerOptions);
        }
        if matches!(target, CurrentScreen::Gameplay | CurrentScreen::Practice) {
            // The shared SRPG background is hidden for the whole stage. Clear
            // its key once on entry instead of taking its global mutex every
            // gameplay frame.
            (self.theme_overlays.set_background_video_key)(None);
        }
        if matches!(prev, CurrentScreen::Gameplay | CurrentScreen::Practice)
            && !matches!(target, CurrentScreen::Gameplay | CurrentScreen::Practice)
            && target != CurrentScreen::Evaluation
            && let Some(backend) = self.backend.as_mut()
        {
            self.dynamic_media
                .clear_gameplay_backgrounds(&mut self.asset_manager, backend);
        }
        if prev == CurrentScreen::Gameplay
            && !matches!(
                target,
                CurrentScreen::Gameplay | CurrentScreen::Evaluation | CurrentScreen::Practice
            )
            && self
                .state
                .screens
                .gameplay_state
                .as_ref()
                .is_some_and(|gameplay| gameplay.should_finalize_stage_result())
            && let Some(mut gameplay) = self.state.screens.gameplay_state.take()
        {
            crate::gameplay_runtime::exit(&mut gameplay, &mut self.state.screens.gameplay_telemetry);
            self.update_combo_carry_from_gameplay(&gameplay);
            self.finalize_gameplay_scores(&gameplay);
            let stage = Self::gameplay_stage_result(&gameplay.stage);
            let failed =
                stage_stats::all_players_failed(&stage, gameplay.setup.session.joined_sides);
            if self
                .record_stage_result(stage, failed, &config::runtime::get(), true)
                .is_some()
            {
                self.state.screens.course_evaluation.stages.clear();
            }
        }
        if target == CurrentScreen::Practice {
            self.audio.stop_music();
            if let Some((start, options_screen)) = self.take_stage_start() {
                // Preserve the editor cursor/selection across a returning
                // PlayerOptions->Practice trip and across an in-place Practice
                // chart reload (Ctrl+Shift+R re-enters Practice from Practice).
                let edit_snapshot = ((prev == CurrentScreen::PlayerOptions
                    && start.return_screen == CurrentScreen::Practice)
                    || prev == CurrentScreen::Practice)
                    .then(|| {
                        self.state
                            .screens
                            .practice_state
                            .as_ref()
                            .map(crate::gameplay_runtime::practice_edit_snapshot)
                    })
                    .flatten();
                let song_arc = Arc::clone(&start.song);
                let session = profile::get_session_snapshot();
                let play_style = session.play_style;
                let player_side = session.player_side;
                let chart_plan = gameplay_chart_entry_plan(
                    &song_arc,
                    start.options.chart_steps_index,
                    start.chart_difficulty_index,
                    play_style,
                    player_side,
                );
                let mut charts = chart_plan.charts;
                let chart_ixs = chart_plan.chart_indices;
                let resolved_steps_index = chart_plan.resolved_steps_index;
                let last_played_idx = profile_data::player_side_index(player_side);

                let cfg = config::runtime::get();
                self.state.play_input_policy = InputRoutePolicy::from_config(&cfg);
                let global_offset_seconds = cfg.global_offset_seconds;
                let pack_sync_offset_seconds =
                    song_loading::pack_sync_offset_for_song(song_arc.as_ref(), &cfg);
                let cabinet_light_plan = cabinet_light_plan(song_arc.as_ref(), chart_ixs[0]);
                let mut requested_chart_ixs = chart_ixs.to_vec();
                let light_payload_start = requested_chart_ixs.len();
                if let Some(plan) = cabinet_light_plan.as_ref() {
                    requested_chart_ixs.extend(plan.request_chart_ixs());
                }

                let payload_started = Instant::now();
                let gameplay_song = match song_loading::load_gameplay_charts(
                    song_arc.as_ref(),
                    &requested_chart_ixs,
                    global_offset_seconds,
                ) {
                    Ok(gameplay_song) => gameplay_song,
                    Err(e) => {
                        error!(
                            "Failed to load practice payload for '{}': {}",
                            song_arc.title, e
                        );
                        self.recover_player_options(start, options_screen);
                        return commands;
                    }
                };
                if let Some(plan) = cabinet_light_plan.as_ref() {
                    let (key, events) = cabinet_light_chart_from_loaded(
                        song_arc.as_ref(),
                        plan,
                        &gameplay_song[light_payload_start..],
                        global_offset_seconds,
                        pack_sync_offset_seconds,
                    );
                    self.gameplay_lights.set_cabinet_chart(key, events);
                }
                let mut gameplay_charts = take_player_charts(gameplay_song);
                let payload_ms = payload_started.elapsed().as_secs_f64() * 1000.0;

                if play_style.is_versus() {
                    self.state.screens.select_music_state.set_step_slot(
                        0,
                        resolved_steps_index[0],
                        start.chart_difficulty_index[0],
                    );
                    self.state.screens.select_music_state.set_step_slot(
                        1,
                        resolved_steps_index[1],
                        start.chart_difficulty_index[1],
                    );
                } else {
                    self.state.screens.select_music_state.set_step_slot(
                        0,
                        resolved_steps_index[last_played_idx],
                        start.chart_difficulty_index[last_played_idx],
                    );
                }

                let stage_options = start.options;
                let music_rate = stage_options.music_rate;
                let (player_profiles, scroll_speeds) = deadsync_profile_gameplay::stage_options::gameplay_profiles(
                    crate::player_options::active_profiles(),
                    &song_arc,
                    stage_options,
                    cfg.tournament,
                    play_style,
                    false,
                    cfg.enable_golf,
                );

                let mut gameplay_session = gameplay_session();
                let presentation_init = gameplay_presentation_init(
                    &player_profiles,
                    self.theme_palette.judgment_preset,
                );
                let presentation = self.practice_gameplay_presentation;
                let mut gameplay_startup = crate::gameplay_runtime::prepare_startup(
                    lobby_views::refresh(),
                    &charts,
                    &player_profiles,
                    &gameplay_session,
                    &mut self.state.screens.gameplay_score_cursor,
                );
                let practice_init =
                    crate::gameplay_runtime::practice_init(&cfg, &presentation_init.hud);
                let init_started = Instant::now();
                let metrics = self.state.shell.metrics;
                let viewport = gameplay_viewport(metrics);
                let display_size = space::current_window_px();
                let color_index = start.color_index;
                let loading = SongLuaLoading::for_song(&song_arc, cfg.song_lua_mode, color_index);
                let bake_progress = loading.as_ref().map(|loading| loading.progress.clone());
                let has_song_lua = !song_arc.background_lua_changes.is_empty()
                    || !song_arc.foreground_lua_changes.is_empty();
                let init_config = cfg.clone();
                let init = move || -> Result<GameplayState, String> {
                    space::set_current_metrics(metrics);
                    space::set_current_window_px(display_size.0, display_size.1);
                    let prepared_song_lua = crate::gameplay_entry::prepare_song_lua(
                        SONG_LUA_MEDIA_PROBES,
                        &song_arc,
                        &charts,
                        std::array::from_fn(|p| &gameplay_charts[p].timing),
                        &player_profiles,
                        &scroll_speeds,
                        music_rate,
                        viewport,
                        display_size,
                        init_config.display_aspect_ratio,
                        0.0,
                        &gameplay_session,
                        &gameplay_config_from_config(&init_config),
                        &init_config.video_renderer.to_string(),
                        song_lua_seed(),
                        init_config.song_lua_mode,
                        bake_progress,
                    );
                    if apply_song_lua_reload(
                        &song_arc, &mut charts, &mut gameplay_charts, &prepared_song_lua,
                        &mut gameplay_session,
                        |song, indices| {
                            song_loading::load_gameplay_charts(
                                song, indices, init_config.global_offset_seconds,
                            )
                        },
                    )? {
                        crate::gameplay_runtime::refresh_chart_scores(
                            &mut gameplay_startup, &charts, &player_profiles, &gameplay_session,
                        );
                    }
                    let (mut prepared, scene) = prepare_gameplay_stage(GameplayStageInput {
                        song: song_arc,
                        charts,
                        gameplay_charts,
                        viewport,
                        session: gameplay_session,
                        config: gameplay_config_from_config(&init_config),
                        active_color_index: color_index,
                        music_rate,
                        scroll_speed: scroll_speeds,
                        player_profiles,
                        replay_edges: None,
                        replay_offsets: None,
                        lead_in_timing: Some(LeadInTiming {
                            min_seconds_to_step: 0.0,
                            min_seconds_to_music: 0.0,
                        }),
                        course_display_carry: None,
                        course_display_totals: None,
                        course_display_timing: None,
                        course_modifiers: None,
                        course_life_config: [deadsync_gameplay::CourseLifeConfig::Bar; MAX_PLAYERS],
                        include_post_fail_passes: false,
                        combo_carry: [0; MAX_PLAYERS],
                        song_lua_data: prepared_song_lua,
                        mini_indicator: std::mem::take(&mut gameplay_startup.mini_indicator),
                    });
                    prepared.resolve_song_backgrounds(init_config.random_background_mode);
                    let view = GameplayStageView {
                        intro: GameplayStageIntro::Practice,
                        replay: None,
                        course: None,
                    };
                    (presentation.prepare)(&mut prepared);
                    let gs = crate::gameplay_runtime::present_stage(
                        prepared,
                        scene,
                        None,
                        gameplay_startup,
                        |stage, assets, scores| {
                            (presentation.build)(stage, assets, &view, &init_config, Some(presentation_init), scores)
                        },
                    );
                    Ok(gs)
                };
                let finish = PracticeInitFinish {
                    started: init_started,
                    payload_ms,
                    config: cfg,
                    init: practice_init,
                    edit_snapshot,
                };
                if has_song_lua {
                    self.state.screens.practice_state = None;
                    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
                    std::thread::Builder::new()
                        .name("practice-song-lua-prepare".to_string())
                        .stack_size(GAMEPLAY_PREPARE_STACK_BYTES)
                        .spawn(move || {
                            let _ = sender.send(init());
                        })
                        .expect("failed to start practice song Lua preparation worker");
                    self.pending_gameplay_init = Some(PendingGameplayInit {
                        receiver,
                        finish: PendingGameplayFinish::Practice(finish),
                        loading,
                        stage_card: None,
                        ready: None,
                    });
                } else {
                    match init() {
                        Ok(gs) => commands.extend(self.finish_practice_init(gs, finish)),
                        Err(error) => {
                            self.fail_gameplay_init(error);
                            return commands;
                        }
                    }
                }
            } else {
                panic!("Navigating to Practice without a stage selection!");
            }
        }
        if target == CurrentScreen::Gameplay {
            let retained_scene = self.pending_song_lua_reload.take();
            let lua_reload = retained_scene.is_some();
            let (retained_scene, held_inputs) = retained_scene.map_or_else(
                || (None, deadsync_input::HeldCallbackInputs::default()), |(scene, held)| (Some(scene), held));

            self.audio.stop_music();
            if prev != CurrentScreen::Gameplay {
                self.state.session.gameplay_restart_count = 0;
                self.state.session.restart_pending = false;
            }
            let mut course_display_carry = None;
            // The session cursor already points past the active stage. A Lua
            // screen replacement reloads that stage without recording it.
            let course_run = self.state.session.course_run.as_ref().map(|course| &course.run);
            let entry_course = course_run.map(|run| run.entry(lua_reload));
            let course_display_totals = course_run.map(|run| run.course_display_totals);
            let course_display_timing = entry_course.map(CourseEntry::display_timing);
            let course_modifiers = entry_course
                .and_then(CourseEntry::next_stage)
                .map(|stage| Arc::<str>::from(stage.modifiers.as_str()));
            let course_life_config = entry_course.map_or(
                [deadsync_gameplay::CourseLifeConfig::Bar; MAX_PLAYERS],
                |entry| entry.life_config(profile::get_session_play_style().chart_type()),
            );
            let lead_in_timing = entry_course.and_then(CourseEntry::lead_in_timing);
            let course_intro = entry_course.map(|entry| {
                (entry.stage_number(), entry.finite_stage_count())
            });
            if prev == CurrentScreen::Gameplay
                && !lua_reload
                && self.state.session.course_run.is_some()
                && let Some(gs) = self.state.screens.gameplay_state.as_mut()
            {
                crate::gameplay_runtime::exit(gs, &mut self.state.screens.gameplay_telemetry);
            }
            if prev == CurrentScreen::Gameplay
                && !lua_reload
                && self.state.session.course_run.is_some()
                && let Some(gameplay_results) = self.state.screens.gameplay_state.take()
            {
                self.update_combo_carry_from_gameplay(&gameplay_results);
                course_display_carry = Some(gameplay_results.course_display_carry());
                let color_idx = gameplay_results.active_color_index();
                self.finalize_gameplay_scores(&gameplay_results);
                let config = config::runtime::get();
                let stage = Self::gameplay_stage_result(&gameplay_results.stage);
                let evaluation_stage = EvaluationStage::from_gameplay_result(&gameplay_results.stage.gameplay, &stage);
                let failed = stage_stats::all_players_failed(
                    &stage,
                    gameplay_results.setup.session.joined_sides,
                );
                let stage_number = self.state.session.active_stage_number();
                let _ = self.record_stage_result(stage.clone(), failed, &config, false);
                let (init_view, context) = Self::evaluation_entry(
                    &gameplay_results,
                    &stage,
                    stage_number,
                    &config,
                    self.theme_palette.judgment_preset,
                );
                let overview = evaluation_views::prepare_overview(
                    self.state.screens.stage_presentation.evaluation_overview().is_some(),
                    &init_view.score_info,
                    init_view.routine_shared_score_percent,
                    init_view.stage_number,
                    context.play_style,
                    context.player_side,
                );
                let capture = EvaluationCapture::from_scores(&init_view.score_info);
                let eval_state = (self.state.screens.evaluation_mount.init)(
                    init_view,
                    Some(context),
                    &config,
                    color_idx,
                );
                self.state.screens.course_evaluation.stages.push(CourseEvaluationPage {
                    view: eval_state,
                    overview,
                    stage: evaluation_stage,
                    capture,
                });
            }

            if let Some((mut start, options_screen)) = self.take_stage_start() {
                let (replay_edges, replay_offsets, replay) =
                    if let Some(mut replay) = start.replay.take() {
                        let view = GameplayReplayView {
                            name: std::mem::take(&mut replay.name),
                            score_10000: replay.score,
                        };
                        let (edges, offsets) =
                            deadsync_profile_gameplay::stage_replay::prepare_stage_replay(replay);
                        (Some(edges), Some(offsets), Some(view))
                    } else {
                        (None, None, None)
                    };
                let song_arc = Arc::clone(&start.song);
                let session = profile::get_session_snapshot();
                let play_style = session.play_style;
                let player_side = session.player_side;
                let chart_plan = gameplay_chart_entry_plan(
                    &song_arc,
                    start.options.chart_steps_index,
                    start.chart_difficulty_index,
                    play_style,
                    player_side,
                );
                let last_played_commands = gameplay_last_played_commands(
                    song_arc.as_ref(),
                    &chart_plan,
                    start.chart_difficulty_index,
                    play_style,
                    player_side,
                );
                let mut charts = chart_plan.charts;
                let chart_ixs = chart_plan.chart_indices;
                let resolved_steps_index = chart_plan.resolved_steps_index;
                let last_played_idx = profile_data::player_side_index(player_side);

                let gameplay_entry_started = Instant::now();
                let cfg = config::runtime::get();
                self.state.play_input_policy = InputRoutePolicy::from_config(&cfg);
                let global_offset_seconds = cfg.global_offset_seconds;
                let pack_sync_offset_seconds =
                    song_loading::pack_sync_offset_for_song(song_arc.as_ref(), &cfg);
                let cabinet_light_plan = cabinet_light_plan(song_arc.as_ref(), chart_ixs[0]);
                let cabinet_light_key = cabinet_light_plan.as_ref().map(|plan| {
                    cabinet_light_key(
                        song_arc.as_ref(),
                        plan,
                        global_offset_seconds,
                        pack_sync_offset_seconds,
                    )
                });
                let reused_gameplay_charts =
                    if prev == CurrentScreen::Gameplay && self.state.session.course_run.is_none() {
                        self.state
                            .screens
                            .gameplay_state
                            .as_ref()
                            .filter(|current| {
                                deadsync_simfile::runtime_cache::can_reuse_quick_restart_payload(
                                    current.song(),
                                    [
                                        current.charts()[0].short_hash.as_str(),
                                        current.charts()[1].short_hash.as_str(),
                                    ],
                                    song_arc.as_ref(),
                                    [charts[0].short_hash.as_str(), charts[1].short_hash.as_str()],
                                )
                            })
                            .map(|current| current.gameplay_charts().clone())
                    } else {
                        None
                    };
                let reusing_gameplay_payload = reused_gameplay_charts.is_some();
                let payload_started = Instant::now();
                let mut preloaded_payload_ms = None;
                let mut prepared_song_lua = None;
                let mut gameplay_charts = if let Some(gameplay_charts) = reused_gameplay_charts {
                    debug!(
                        "Reusing gameplay payload for quick restart '{}'",
                        song_arc.title
                    );
                    match (cabinet_light_plan.as_ref(), cabinet_light_key.as_ref()) {
                        (Some(_), Some(key)) if self.gameplay_lights.cabinet_key_matches(key) => {
                            self.gameplay_lights.restart_cabinet_chart();
                        }
                        (Some(plan), _) => match load_cabinet_light_chart(
                            song_arc.as_ref(),
                            plan,
                            global_offset_seconds,
                            pack_sync_offset_seconds,
                        ) {
                            Ok((key, events)) => {
                                self.gameplay_lights.set_cabinet_chart(key, events);
                            }
                            Err(error) => {
                                warn!(
                                    "Failed to load cabinet light chart for '{}': {}",
                                    song_arc.title, error
                                );
                                self.gameplay_lights.clear();
                            }
                        },
                        _ => self.gameplay_lights.clear(),
                    }
                    gameplay_charts
                } else {
                    let mut requested_chart_ixs = chart_ixs.to_vec();
                    let light_payload_start = requested_chart_ixs.len();
                    if let Some(plan) = cabinet_light_plan.as_ref() {
                        requested_chart_ixs.extend(plan.request_chart_ixs());
                    }
                    let preload = (prev == CurrentScreen::SelectMusic).then(|| {
                        self.take_gameplay_preload(song_arc.as_ref(), &requested_chart_ixs)
                    });
                    let gameplay_song = if let Some(preload) = preload.flatten() {
                        preloaded_payload_ms = Some(preload.payload_ms);
                        prepared_song_lua = (preload.song_lua_mode == cfg.song_lua_mode)
                            .then_some(preload.song_lua);
                        preload.gameplay_song
                    } else {
                        match song_loading::load_gameplay_charts(
                            song_arc.as_ref(),
                            &requested_chart_ixs,
                            global_offset_seconds,
                        ) {
                            Ok(gameplay_song) => gameplay_song,
                            Err(e) => {
                                if self.interrupt_course_loading(&e) {
                                    commands.extend(
                                        self.prepare_global_fade_entry(CurrentScreen::Evaluation).1,
                                    );
                                    return commands;
                                }
                                error!(
                                    "Failed to load gameplay payload for '{}': {}",
                                    song_arc.title, e
                                );
                                self.recover_player_options(start, options_screen);
                                return commands;
                            }
                        }
                    };
                    if let Some(plan) = cabinet_light_plan.as_ref() {
                        let (key, events) = cabinet_light_chart_from_loaded(
                            song_arc.as_ref(),
                            plan,
                            &gameplay_song[light_payload_start..],
                            global_offset_seconds,
                            pack_sync_offset_seconds,
                        );
                        self.gameplay_lights.set_cabinet_chart(key, events);
                    } else {
                        self.gameplay_lights.clear();
                    }
                    take_player_charts(gameplay_song)
                };
                let payload_ms = preloaded_payload_ms
                    .unwrap_or_else(|| payload_started.elapsed().as_secs_f64() * 1000.0);

                // Keep SelectMusic's current stepchart in sync with what we're about to play.
                if play_style.is_versus() {
                    self.state.screens.select_music_state.set_step_slot(
                        0,
                        resolved_steps_index[0],
                        start.chart_difficulty_index[0],
                    );
                    self.state.screens.select_music_state.set_step_slot(
                        1,
                        resolved_steps_index[1],
                        start.chart_difficulty_index[1],
                    );
                } else {
                    self.state.screens.select_music_state.set_step_slot(
                        0,
                        resolved_steps_index[last_played_idx],
                        start.chart_difficulty_index[last_played_idx],
                    );
                }

                commands.extend(last_played_commands);

                let color_index = start.color_index;
                let course = self
                    .state
                    .session
                    .course_run
                    .as_ref()
                    .map(|course| Arc::clone(&course.song));
                let intro = if let Some((number, total)) = course_intro {
                    GameplayStageIntro::Course { number, total }
                } else if cfg.keyboard_features && self.state.session.gameplay_restart_count > 0 {
                    GameplayStageIntro::Restart(self.state.session.gameplay_restart_count)
                } else {
                    GameplayStageIntro::Song {
                        round: (!cfg.coin.event_mode())
                            .then(|| self.state.session.active_stage_number()),
                        event_name: deadsync_simfile::event_intro::song_event_name(&song_arc)
                            .map(Arc::from),
                    }
                };
                let combo_carry = self.state.session.combo_carry;
                let stage_options = start.options;
                let music_rate = stage_options.music_rate;
                let (player_profiles, scroll_speeds) = deadsync_profile_gameplay::stage_options::gameplay_profiles(
                    crate::player_options::active_profiles(),
                    &song_arc,
                    stage_options,
                    cfg.tournament,
                    play_style,
                    replay_offsets.is_some(),
                    cfg.enable_golf,
                );
                let mut gameplay_session = gameplay_session();
                let presentation_init = gameplay_presentation_init(
                    &player_profiles,
                    self.theme_palette.judgment_preset,
                );
                let presentation = self.gameplay_presentation;
                let mut gameplay_startup = crate::gameplay_runtime::prepare_startup(
                    self.gameplay_lobby.refresh_now(),
                    &charts,
                    &player_profiles,
                    &gameplay_session,
                    &mut self.state.screens.gameplay_score_cursor,
                );
                let include_post_fail_passes = self.state.session.course_run.is_some()
                    && cfg.autosubmit_course_scores_individually
                    && cfg.autosubmit_course_post_fail_passes;
                let init_started = Instant::now();
                let has_song_lua = !song_arc.background_lua_changes.is_empty()
                    || song_arc
                        .foreground_lua_changes
                        .iter()
                        .any(|change| change.path.is_file());
                let viewport = gameplay_viewport(self.state.shell.metrics);
                let gameplay_config = gameplay_config_from_config(&cfg);
                let video_renderer = cfg.video_renderer;
                let song_lua_prepared = prepared_song_lua.is_some();
                let init_config = cfg.clone();
                let finish = GameplayInitFinish {
                    started: init_started,
                    entry_started: gameplay_entry_started,
                    payload_ms,
                    restart: prev == CurrentScreen::Gameplay,
                    lua_reload,
                    reused_payload: reusing_gameplay_payload,
                    config: cfg,
                };
                let metrics = self.state.shell.metrics;
                let (pixel_width, pixel_height) = space::current_window_px();
                let display_aspect_ratio = finish.config.display_aspect_ratio;
                let song_lua_mode = finish.config.song_lua_mode;
                let stage_card = (!lua_reload && !finish.restart)
                    .then(|| self.begin_stage_card(finish.config.coin, &song_arc, music_rate))
                    .flatten();
                let loading = if !lua_reload && !song_lua_prepared {
                    SongLuaLoading::for_song(&song_arc, song_lua_mode, color_index)
                } else {
                    None
                };
                let bake_progress = loading.as_ref().map(|loading| loading.progress.clone());
                let init = move || {
                    space::set_current_metrics(metrics);
                    space::set_current_window_px(pixel_width, pixel_height);
                    let prepared_song_lua = if let Some(scene) = retained_scene {
                        deadsync_song_lua::playback::reload_song_lua(
                            &song_arc, scene, deadsync_assets::song_lua::reload_song_lua,
                        )?
                    } else {
                        prepared_song_lua.unwrap_or_else(|| {
                        crate::gameplay_entry::prepare_song_lua(
                            SONG_LUA_MEDIA_PROBES,
                            &song_arc,
                            &charts,
                            std::array::from_fn(|p| &gameplay_charts[p].timing),
                            &player_profiles,
                            &scroll_speeds,
                            music_rate,
                            viewport,
                            (pixel_width, pixel_height),
                            display_aspect_ratio,
                            0.0,
                            &gameplay_session,
                            &gameplay_config,
                            &video_renderer.to_string(),
                            song_lua_seed(),
                            song_lua_mode,
                            bake_progress,
                        )
                        })
                    };
                    if apply_song_lua_reload(
                        &song_arc, &mut charts, &mut gameplay_charts, &prepared_song_lua,
                        &mut gameplay_session,
                        |song, indices| {
                            song_loading::load_gameplay_charts(
                                song, indices, gameplay_config.global_offset_seconds,
                            )
                        },
                    )? {
                        crate::gameplay_runtime::refresh_chart_scores(
                            &mut gameplay_startup, &charts, &player_profiles, &gameplay_session,
                        );
                    }
                    let (mut prepared, scene) = prepare_gameplay_stage(GameplayStageInput {
                        song: song_arc,
                        charts,
                        gameplay_charts,
                        viewport,
                        session: gameplay_session,
                        config: gameplay_config,
                        active_color_index: color_index,
                        music_rate,
                        scroll_speed: scroll_speeds,
                        player_profiles,
                        replay_edges,
                        replay_offsets,
                        lead_in_timing,
                        course_display_carry,
                        course_display_totals,
                        course_display_timing,
                        course_modifiers,
                        course_life_config,
                        include_post_fail_passes,
                        combo_carry,
                        song_lua_data: prepared_song_lua,
                        mini_indicator: std::mem::take(&mut gameplay_startup.mini_indicator),
                    });
                    prepared.resolve_song_backgrounds(init_config.random_background_mode);
                    let course_title = course.as_ref().map(|course| course.title.as_str());
                    let view = GameplayStageView { intro, replay, course: course.clone() };
                    (presentation.prepare)(&mut prepared);
                    let mut state = crate::gameplay_runtime::present_stage(
                        prepared,
                        scene,
                        course_title,
                        gameplay_startup,
                        |stage, assets, scores| {
                            (presentation.build)(stage, assets, &view, &init_config, Some(presentation_init), scores)
                        },
                    );
                    state.song_lua.restore_held_inputs(held_inputs);
                    Ok(state)
                };
                if stage_card.is_some() || lua_reload || (has_song_lua && !song_lua_prepared) {
                    self.state.screens.gameplay_state = None;
                    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
                    std::thread::Builder::new()
                        .name("song-lua-prepare".to_string())
                        .stack_size(GAMEPLAY_PREPARE_STACK_BYTES)
                        .spawn(move || {
                            let _ = sender.send(init());
                        })
                        .expect("failed to start song Lua preparation worker");
                    self.pending_gameplay_init = Some(PendingGameplayInit {
                        receiver,
                        finish: PendingGameplayFinish::Gameplay(finish),
                        loading,
                        stage_card,
                        ready: None,
                    });
                } else {
                    match init() {
                        Ok(gs) => commands.extend(self.finish_gameplay_init(gs, &finish)),
                        Err(error) => {
                            if self.interrupt_course_loading(&error) {
                                commands.extend(
                                    self.prepare_global_fade_entry(CurrentScreen::Evaluation).1,
                                );
                            } else {
                                self.fail_gameplay_init(error);
                            }
                        }
                    }
                }
            } else {
                panic!("Navigating to Gameplay without a stage selection!");
            }
        }

        if target == CurrentScreen::Evaluation {
            let config = config::runtime::get();
            if let Some(gs) = self.state.screens.gameplay_state.as_mut() {
                crate::gameplay_runtime::exit(gs, &mut self.state.screens.gameplay_telemetry);
            }
            let gameplay_results = self.state.screens.gameplay_state.take();
            if let Some(gs) = gameplay_results.as_ref() {
                self.update_combo_carry_from_gameplay(gs);
            }
            if let (Some(backend), Some(gs)) = (self.backend.as_mut(), gameplay_results.as_ref())
                && let Some(path) = gs.song().banner_path.as_ref()
            {
                media_cache::ensure_banner_texture(
                    &mut self.asset_manager, backend, path, banner_cache_options,
                );
            }
            let color_idx = gameplay_results.as_ref().map_or(
                self.state.screens.evaluation_state.color_index(),
                |gs| gs.gameplay.active_color_index(),
            );
            if let Some(gameplay) = gameplay_results.as_ref() {
                self.finalize_gameplay_scores(gameplay);
            }
            let in_course_run = self.state.session.course_run.is_some();
            self.state.screens.evaluation_origin = if in_course_run {
                EvaluationOrigin::Course
            } else {
                EvaluationOrigin::Song
            };
            let ((init_view, context), evaluation_stage, failed, completed_course) = if let Some(gameplay) =
                gameplay_results.as_ref()
            {
                let stage = Self::gameplay_stage_result(&gameplay.stage);
                let failed =
                    stage_stats::all_players_failed(&stage, gameplay.setup.session.joined_sides);
                let stage_number = self.state.session.active_stage_number();
                let completed = self.record_stage_result(stage.clone(), failed, &config, true);
                let (view, ctx) = Self::evaluation_entry(
                    gameplay,
                    &stage,
                    stage_number,
                    &config,
                    self.theme_palette.judgment_preset,
                );
                (
                    (view, Some(ctx)),
                    EvaluationStage::from_gameplay_result(&gameplay.stage.gameplay, &stage),
                    failed,
                    completed,
                )
            } else {
                let completed = self.finish_course_result(false);
                if completed.is_some() {
                    self.state.coin.record_course_stage();
                }
                ((Default::default(), None), None, false, completed)
            };
            self.state.screens.evaluation_overview = evaluation_views::prepare_overview(
                self.state.screens.stage_presentation.evaluation_overview().is_some(),
                &init_view.score_info,
                init_view.routine_shared_score_percent,
                init_view.stage_number,
                context
                    .as_ref()
                    .map_or(profile_data::PlayStyle::Single, |ctx| ctx.play_style),
                context
                    .as_ref()
                    .map_or(profile_data::PlayerSide::P1, |ctx| ctx.player_side),
            );
            self.state.screens.evaluation_capture = EvaluationCapture::from_scores(&init_view.score_info);
            self.state.screens.evaluation_state =
                (self.state.screens.evaluation_mount.init)(init_view, context, &config, color_idx);
            self.state.screens.evaluation_stage = evaluation_stage;
            let session_elapsed = self.state.session.session_start_time.map_or(0.0, |start| {
                Instant::now().duration_since(start).as_secs_f32()
            });
            let gameplay_elapsed =
                stage_stats::total_stage_duration_seconds(&self.state.session.played_stages);
            self.state
                .screens
                .evaluation_state
                .sync_elapsed(session_elapsed, gameplay_elapsed);
            if in_course_run && gameplay_results.is_some() {
                self.state
                    .screens
                    .course_evaluation
                    .stages
                    .push(CourseEvaluationPage {
                        view: self.state.screens.evaluation_state.clone(),
                        overview: self.state.screens.evaluation_overview.clone(),
                        stage: self.state.screens.evaluation_stage.clone(),
                        capture: self.state.screens.evaluation_capture,
                    });
            }
            self.finalize_entered_evaluation(&config, failed, completed_course);
            self.evaluation_policy = evaluation_views::EvaluationFramePolicy::from_config(&config);
            self.mark_evaluation_runtime_dirty();
            self.sync_evaluation_runtime_view(self.evaluation_policy, Instant::now());
        }

        if target == CurrentScreen::EvaluationSummary {
            let color_idx = match prev {
                CurrentScreen::SelectMusic => {
                    self.state.screens.select_music_state.color_index()
                }
                CurrentScreen::SelectCourse => {
                    self.state.screens.select_course_state.color_index()
                }
                CurrentScreen::Evaluation => self.state.screens.evaluation_state.color_index(),
                _ => self.state.screens.evaluation_summary_state.color_index(),
            };
            let return_to = evaluation_summary_return_to(
                prev,
                std::mem::take(&mut self.state.session.pending_post_select_summary_exit),
            );
            let cfg = config::runtime::get();
            self.state.screens.evaluation_summary_state =
                (self.state.screens.post_song_mount.init_summary_for_return)(
                    crate::post_song::runtime_view(self.theme_palette.judgment_preset),
                    return_to,
                    &cfg,
                );
            self.state
                .screens
                .evaluation_summary_state
                .set_color_index(color_idx);

            let display_stages = self
                .post_select_display_stages(cfg.show_course_individual_scores)
                .into_owned();
            if let Some(ending) = self.state.screens.session_end.as_mut() {
                let session = profile::get_session_snapshot();
                ending.enter_summary(&display_stages, return_to, deadsync_theme::select_music::SessionStyleView {
                    double: session.play_style.is_double(),
                    versus: session.play_style.is_versus(),
                    primary_side: profile_data::player_side_index(session.player_side),
                });
            }
            if let Some(backend) = self.backend.as_mut() {
                for stage in display_stages.iter() {
                    if let Some(path) = stage.song.banner_path.as_ref() {
                        media_cache::ensure_banner_texture(
                            &mut self.asset_manager, backend, path, banner_cache_options,
                        );
                    }
                }
            }
        }

        if target == CurrentScreen::Initials {
            let color_idx = match prev {
                CurrentScreen::EvaluationSummary => {
                    self.state.screens.evaluation_summary_state.color_index()
                }
                CurrentScreen::SelectMusic => {
                    self.state.screens.select_music_state.color_index()
                }
                CurrentScreen::SelectCourse => {
                    self.state.screens.select_course_state.color_index()
                }
                CurrentScreen::Evaluation => self.state.screens.evaluation_state.color_index(),
                _ => self.state.screens.initials_state.color_index(),
            };
            let cfg = config::runtime::get();
            let display_stages = self
                .post_select_display_stages(cfg.show_course_individual_scores)
                .into_owned();
            let runtime = crate::post_song::initials_runtime_view(
                &display_stages,
                self.theme_palette.judgment_preset,
            );
            if let Some(ending) = self.state.screens.session_end.as_mut() {
                let records = crate::post_song::name_entry_records(
                    &display_stages,
                    &runtime,
                    cfg.translated_titles,
                );
                ending.enter_names(
                    runtime.players.each_ref().map(|player| player.name_entry_eligible),
                    runtime.players.each_ref().map(|player| player.player_initials.as_str()),
                    runtime.play_style.is_pump(),
                    matches!(runtime.play_style, profile_data::PlayStyle::Double | profile_data::PlayStyle::PumpDouble),
                    records,
                );
            }
            self.state.screens.initials_state =
                (self.state.screens.post_song_mount.init_initials)(Some(runtime), &cfg);
            self.state.screens.initials_state.set_color_index(color_idx);
            self.state
                .screens
                .initials_state
                .set_highscore_lists(&display_stages);

            if let Some(backend) = self.backend.as_mut() {
                for stage in display_stages.iter() {
                    if let Some(path) = stage.song.banner_path.as_ref() {
                        media_cache::ensure_banner_texture(
                            &mut self.asset_manager, backend, path, banner_cache_options,
                        );
                    }
                }
            }
        }

        if target == CurrentScreen::GameOver {
            if let Some(ending) = self.state.screens.session_end.as_mut() {
                ending.enter_game_over();
            }
            let color_idx = match prev {
                CurrentScreen::Initials => self.state.screens.initials_state.color_index(),
                CurrentScreen::EvaluationSummary => {
                    self.state.screens.evaluation_summary_state.color_index()
                }
                CurrentScreen::SelectMusic => {
                    self.state.screens.select_music_state.color_index()
                }
                CurrentScreen::SelectCourse => {
                    self.state.screens.select_course_state.color_index()
                }
                CurrentScreen::Evaluation => self.state.screens.evaluation_state.color_index(),
                _ => self.state.screens.gameover_state.color_index(),
            };
            let cfg = config::runtime::get();
            self.state.screens.gameover_state = (self.state.screens.post_song_mount.init_gameover)(
                Some(crate::post_song::gameover_runtime_view(
                    self.theme_palette.judgment_preset,
                )),
                &cfg,
            );
            self.state.screens.gameover_state.set_color_index(color_idx);
        }

        if target == CurrentScreen::SelectMusic {
            self.state.clear_course_runtime();
            self.begin_play_session();
            self.requestline.sync_library();
            let profile_session = profile::get_session_snapshot();
            if matches!(
                profile_session.play_mode,
                profile_data::PlayMode::PremiumFree
            ) && !self.state.coin.premium_free_active()
            {
                self.state.coin.start_premium_free(Instant::now());
            }

            match prev {
                CurrentScreen::PlayerOptions => {
                    self.state.screens.select_music_state.release_chance_lock();
                    self.state
                        .screens
                        .select_music_state
                        .sync_profile_picker(crate::local_profiles::picker_view());
                    let preferred = self.state.session.preferred_difficulty_index;
                    let slot0_steps = self.state.screens.select_music_state.step_slots()[0].0;
                    self.state
                        .screens
                        .select_music_state
                        .set_step_slot(0, slot0_steps, preferred);

                    if let Some(po) = self.state.screens.player_options_state.as_ref() {
                        let po = po.selection();
                        match profile_session.play_style {
                            profile_data::PlayStyle::Versus
                            | profile_data::PlayStyle::PumpVersus
                            | profile_data::PlayStyle::Couple
                            | profile_data::PlayStyle::PumpCouple
                            | profile_data::PlayStyle::Routine
                            | profile_data::PlayStyle::PumpRoutine => {
                                self.state.screens.select_music_state.set_step_slot(
                                    0,
                                    po.steps[0],
                                    po.preferred[0],
                                );
                                self.state.screens.select_music_state.set_step_slot(
                                    1,
                                    po.steps[1],
                                    po.preferred[1],
                                );
                            }
                            profile_data::PlayStyle::Single
                            | profile_data::PlayStyle::Double
                            | profile_data::PlayStyle::PumpSingle
                            | profile_data::PlayStyle::PumpDouble => {
                                let idx =
                                    profile_data::player_side_index(profile_session.player_side);
                                self.state.screens.select_music_state.set_step_slot(
                                    0,
                                    po.steps[idx],
                                    po.preferred[idx],
                                );
                            }
                        }
                    }

                    let (desired_steps_index, current_pref) =
                        self.state.screens.select_music_state.step_slots()[0];

                    if let Some(song) = self.state.screens.select_music_state.focused_song() {
                        let chart_type = profile_session.play_style.chart_type();
                        if song
                            .chart_for_steps_index(chart_type, desired_steps_index)
                            .is_none()
                        {
                            let mut best_match_index = None;
                            let mut min_diff = i32::MAX;
                            for i in 0..STANDARD_DIFFICULTY_COUNT {
                                if song.has_standard_difficulty(chart_type, i) {
                                    let diff = (i as i32 - preferred as i32).abs();
                                    if diff < min_diff {
                                        min_diff = diff;
                                        best_match_index = Some(i);
                                    }
                                }
                            }
                            if let Some(idx) = best_match_index {
                                self.state
                                    .screens
                                    .select_music_state
                                    .set_step_slot(0, idx, current_pref);
                            }
                        }
                    }

                    self.state
                        .screens
                        .select_music_state
                        .trigger_immediate_refresh();
                }
                previous if resumes_music_wheel(previous) => {
                    self.state
                        .screens
                        .select_music_state
                        .reset_preview_after_gameplay(crate::select_music::history_view());
                }
                CurrentScreen::EvaluationSummary => {
                    self.state
                        .screens
                        .select_music_state
                        .trigger_immediate_refresh();
                }
                CurrentScreen::ProfileLoad => {
                    self.state
                        .screens
                        .select_music_state
                        .trigger_immediate_refresh();
                }
                _ => {
                    let current_color_index = self.state.screens.select_music_state.color_index();
                    let init_view = self.coin_select_music_init_view(
                        crate::select_music::prepared_init_view(&self.dirs),
                    );
                    let cfg = config::runtime::get();
                    let mut refreshed =
                        (self.state.screens.select_music_mount.init)(init_view, &cfg);
                    refreshed.adopt_song_search_generation(&self.state.screens.select_music_state);
                    self.state.screens.select_music_state = refreshed;
                    self.state
                        .screens
                        .select_music_state
                        .set_color_index(current_color_index);
                    let preferred = self.state.session.preferred_difficulty_index;
                    self.state
                        .screens
                        .select_music_state
                        .set_step_slot(0, preferred, preferred);

                    let p2_pref = profile::preferred_difficulty_for_side(
                        profile_data::PlayerSide::P2,
                        profile_session.play_style,
                    );
                    self.state
                        .screens
                        .select_music_state
                        .set_step_slot(1, p2_pref, p2_pref);

                    // Treat the initial selection as already "settled" so preview/graphs can start
                    // immediately after the transition, matching ITG/Simply Love behavior.
                    self.state
                        .screens
                        .select_music_state
                        .trigger_immediate_refresh();
                }
            }
            let (session_elapsed, _) = self.state.screens.select_music_state.elapsed_times();
            let gameplay_elapsed =
                stage_stats::total_stage_duration_seconds(&self.state.session.played_stages);
            self.state
                .screens
                .select_music_state
                .sync_elapsed(session_elapsed, gameplay_elapsed);
            let coin_options = config::runtime::get().coin;
            let premium_seconds_left = matches!(
                profile::get_session_play_mode(),
                profile_data::PlayMode::PremiumFree
            )
            .then(|| {
                self.state
                    .coin
                    .premium_seconds_left(coin_options, Instant::now())
                    .unwrap_or_else(|| coin_options.premium_free_seconds())
            });
            self.state
                .screens
                .select_music_state
                .sync_premium_free_countdown(premium_seconds_left);

            // Prime the delayed panes (tech counts, breakdown, etc.) for the selected chart so they
            // render immediately on entry (no initial debounce delay).
            self.state
                .screens
                .select_music_state
                .prime_displayed_chart_data();

            let state = &self.state.screens.select_music_state;
            let song = state.focused_song();
            // Load the selected entry's banner during the fade-in so it appears immediately.
            let banner_path = state.banner_path();
            commands.push(Command::SetBanner(banner_path));
            commands.push(Command::SetCdTitle(
                song.and_then(|song| song.cdtitle_path.clone()),
            ));

            // Pre-render the density graph during the fade-in so the panel isn't blank on entry.
            let chart_type = profile_session.play_style.chart_type();
            let chart_to_graph = |steps_index| {
                let song = song?;
                let chart = song.chart_for_steps_index(chart_type, steps_index)?;
                Some(DensityGraphSource {
                    max_nps: chart.max_nps,
                    measure_nps_vec: chart.measure_nps_vec.clone(),
                    measure_seconds_vec: chart.measure_seconds_vec.clone(),
                    first_second: chart.first_second,
                    last_second: song.precise_last_second(),
                })
            };
            let slots = state.step_slots();
            commands.push(Command::SetDensityGraph {
                slot: DensityGraphSlot::SelectMusicP1,
                chart_opt: chart_to_graph(slots[0].0),
            });

            if profile_session.play_style.is_versus() {
                commands.push(Command::SetDensityGraph {
                    slot: DensityGraphSlot::SelectMusicP2,
                    chart_opt: chart_to_graph(slots[1].0),
                });
            }

            // PlayerOptions state is tied to a specific song selection; once we're back on
            // SelectMusic, drop it so direct Gameplay starts cannot reuse stale song data.
            self.state.screens.player_options_state = None;
        }

        if target == CurrentScreen::SelectCourse {
            let restore_course_selection = self
                .state
                .session
                .course_run
                .as_ref()
                .map(|course| {
                    (
                        course.run.path.clone(),
                        Some(course.run.course_difficulty_name.clone()),
                    )
                })
                .or_else(|| {
                    self.state
                        .session
                        .last_course_wheel_path
                        .as_ref()
                        .map(|path| {
                            (
                                path.clone(),
                                self.state.session.last_course_wheel_difficulty_name.clone(),
                            )
                        })
                });
            self.state.clear_course_runtime();
            self.begin_play_session();

            match prev {
                CurrentScreen::ProfileLoad | CurrentScreen::EvaluationSummary => {
                    self.state
                        .screens
                        .select_course_state
                        .trigger_immediate_refresh();
                }
                _ => {
                    let current_color_index = self.state.screens.select_course_state.color_index();
                    let cfg = config::runtime::get();
                    self.state.screens.select_course_state =
                        crate::profile_load::prepare_course_screen(
                            self.state.screens.select_course_mount,
                            &cfg,
                        );
                    self.state
                        .screens
                        .select_course_state
                        .set_color_index(current_color_index);
                    self.state
                        .screens
                        .select_course_state
                        .trigger_immediate_refresh();
                }
            }
            if let Some((course_path, course_diff_name)) = restore_course_selection.as_ref() {
                self.state
                    .screens
                    .select_course_state
                    .restore_selection_for_course(
                        course_path.as_path(),
                        course_diff_name.as_deref(),
                    );
            }

            let banner_path = self.state.screens.select_course_state.banner_path();
            commands.push(Command::SetBanner(banner_path));
            commands.push(Command::SetCdTitle(None));
        }
        if prev == CurrentScreen::PlayerOptions && target != CurrentScreen::PlayerOptions {
            self.state.screens.player_options_state = None;
        }
        commands
    }
}
