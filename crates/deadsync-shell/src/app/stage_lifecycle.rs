use super::*;

impl App {
    #[inline(always)]
    pub(super) fn gameplay_preload_holds_frame(&self) -> bool {
        self.gameplay_preload.as_ref().is_some_and(|pending| {
            holds_select_music_frame(
                self.state.screens.current_screen,
                pending.enter_requested,
                pending.ready.is_some(),
            )
        })
    }

    pub(super) fn preload_gameplay(&mut self) {
        if self.state.screens.current_screen != CurrentScreen::SelectMusic
            || self.gameplay_preload.is_some()
        {
            return;
        }
        let Some(StageSelection::Song(selection)) = self.state.screens.stage_launch.preload_selection()
        else {
            return;
        };
        let session = profile::get_session_snapshot();
        let play_style = session.play_style;
        let (steps, preferred) =
            selection.resolved_chart_slots(gameplay_play_style_from_profile(play_style));
        let song = Arc::clone(&selection.song);
        let player_side = session.player_side;
        let plan = gameplay_chart_entry_plan(&song, steps, preferred, play_style, player_side);
        let cfg = config::runtime::get();
        let profiles = crate::player_options::active_profiles();
        let options = StageOptions::from_profiles(play_style, steps, session.music_rate, &profiles);
        let (player_profiles, scroll_speeds) = deadsync_profile_gameplay::stage_options::gameplay_profiles(
            profiles,
            &song,
            options,
            cfg.tournament,
            play_style,
            false,
            cfg.enable_golf,
        );
        let mut requested_chart_ixs = plan.chart_indices.to_vec();
        if let Some(light_plan) = cabinet_light_plan(song.as_ref(), plan.chart_indices[0]) {
            requested_chart_ixs.extend(light_plan.request_chart_ixs());
        }
        let song_path = song.simfile_path.clone();
        let charts = plan.charts;
        let gameplay_session = gameplay_session();
        let metrics = self.state.shell.metrics;
        let viewport = gameplay_viewport(self.state.shell.metrics);
        let display_size = space::current_window_px();
        let display_aspect_ratio = cfg.display_aspect_ratio;
        let gameplay_config = gameplay_config_from_config(&cfg);
        let music_rate = session.music_rate;
        let video_renderer = cfg.video_renderer;
        let global_offset_seconds = cfg.global_offset_seconds;
        let song_lua_mode = cfg.song_lua_mode;
        let color_index = self.state.screens.select_music_state.color_index();
        let loading = SongLuaLoading::for_song(&song, song_lua_mode, color_index);
        let bake_progress = loading.as_ref().map(|loading| loading.progress.clone());
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let spawn = std::thread::Builder::new()
            .name("select-music-gameplay-preload".to_string())
            .stack_size(GAMEPLAY_PREPARE_STACK_BYTES)
            .spawn(move || {
                space::set_current_metrics(metrics);
                let started = Instant::now();
                let payload_started = Instant::now();
                let result = song_loading::load_gameplay_charts(
                    song.as_ref(),
                    &requested_chart_ixs,
                    global_offset_seconds,
                )
                .map(|gameplay_song| {
                    let payload_ms = payload_started.elapsed().as_secs_f64() * 1000.0;
                    let song_lua = crate::gameplay_entry::prepare_song_lua(
                        SONG_LUA_MEDIA_PROBES,
                        song.as_ref(),
                        &charts,
                        std::array::from_fn(|player| &gameplay_song[player].timing),
                        &player_profiles,
                        &scroll_speeds,
                        music_rate,
                        viewport,
                        display_size,
                        display_aspect_ratio,
                        0.0,
                        &gameplay_session,
                        &gameplay_config,
                        &video_renderer.to_string(),
                        song_lua_seed(),
                        song_lua_mode,
                        bake_progress,
                    );
                    GameplayPreload {
                        song_path,
                        requested_chart_ixs,
                        gameplay_song,
                        song_lua,
                        song_lua_mode,
                        payload_ms,
                        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                    }
                });
                let _ = sender.send(result);
            });
        match spawn {
            Ok(_) => {
                self.gameplay_preload = Some(PendingGameplayPreload {
                    receiver,
                    ready: None,
                    enter_requested: false,
                    loading,
                });
            }
            Err(error) => warn!("Failed to start Select Music gameplay preload: {error}"),
        }
    }

    pub(super) fn defer_gameplay_entry(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let Some(pending) = self.gameplay_preload.as_mut() else {
            return false;
        };
        pending.enter_requested = true;
        if pending.ready.is_some() {
            self.on_fade_complete(CurrentScreen::Gameplay, event_loop);
        }
        true
    }

    pub(super) fn poll_gameplay_preload(&mut self, event_loop: &ActiveEventLoop) {
        let Some(pending) = self.gameplay_preload.as_mut() else {
            return;
        };
        if self.state.screens.current_screen == CurrentScreen::SelectMusic
            && self.state.screens.stage_launch.prompt() == StageLaunchPrompt::EnteringOptions
        {
            // A Start press selected Player Options before the normal prompt
            // deadline. Do not let a completed speculative preload redirect it.
            pending.enter_requested = false;
        }
        if pending.ready.is_none() {
            match pending.receiver.try_recv() {
                Ok(result) => pending.ready = Some(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let enter_requested = pending.enter_requested;
                    self.gameplay_preload = None;
                    warn!("Select Music gameplay preload stopped without returning a result");
                    if enter_requested {
                        self.on_fade_complete(CurrentScreen::Gameplay, event_loop);
                    }
                    return;
                }
            }
        }
        if self
            .gameplay_preload
            .as_ref()
            .is_some_and(|pending| pending.enter_requested)
        {
            self.on_fade_complete(CurrentScreen::Gameplay, event_loop);
        }
    }

    pub(super) fn take_gameplay_preload(
        &mut self,
        song: &SongData,
        requested_chart_ixs: &[usize],
    ) -> Option<GameplayPreload> {
        let pending = self.gameplay_preload.take()?;
        let preload = match pending.ready? {
            Ok(preload) => preload,
            Err(error) => {
                warn!("Select Music gameplay preload failed: {error}");
                return None;
            }
        };
        if preload.song_path != song.simfile_path
            || preload.requested_chart_ixs != requested_chart_ixs
        {
            warn!("Discarding stale Select Music gameplay preload");
            return None;
        }
        info!(
            "Select Music gameplay preload: song='{}' payload_ms={:.3} elapsed_ms={:.3}",
            song.title, preload.payload_ms, preload.elapsed_ms,
        );
        Some(preload)
    }

    pub(super) fn finish_gameplay_init(
        &mut self,
        mut gs: GameplayState,
        finish: &GameplayInitFinish,
    ) -> Vec<Command> {
        if let Some(hud) = self.state.screens.stage_presentation.gameplay_hud() {
            gs.presentation.install_hud(hud);
        }
        self.gameplay_live_textures.reset();
        // ITGmania destroys the previous Player sounds before a restart or
        // the next course stage. Gameplay-to-gameplay skips screen exit.
        self.audio.stop_mine_sfx();
        // Releases can arrive while the replacement Lua screen is prepared.
        gs.stage.song_lua.reconcile_held_inputs(|event| self.input.is_down(event));
        gs.stage.song_lua.queue_inputs(self.pending_gameplay_lua_inputs.drain(..));
        if let Some(case) = &self.live_case {
            gs.gameplay.set_live_autoplay_enabled(case.autoplay());
        }
        crate::gameplay_runtime::sync_initial_scores(&mut gs);
        let init_ms = finish.started.elapsed().as_secs_f64() * 1000.0;

        let sfx_prewarm_started = Instant::now();
        self.gameplay_sfx = prewarm_gameplay_sfx(
            &mut self.audio,
            gs.song_lua_visuals(),
            &gs.stage.song_media.sound_paths,
        );
        let sfx_prewarm_ms = sfx_prewarm_started.elapsed().as_secs_f64() * 1000.0;
        let background_path =
            Self::refresh_gameplay_background_path(&mut gs, finish.config.show_video_backgrounds);
        let asset_prewarm_started = Instant::now();
        if let Some(backend) = self.backend.as_mut() {
            prewarm_gameplay_assets(
                &mut self.asset_manager,
                backend,
                [
                    &gs.noteskin_assets.noteskin,
                    &gs.noteskin_assets.mine_noteskin,
                    &gs.noteskin_assets.receptor_noteskin,
                    &gs.noteskin_assets.tap_explosion_noteskin,
                ],
                gs.song(),
                gs.song_backgrounds().changes(),
                gs.song_lua_visuals(),
            );
            self.dynamic_media.set_gameplay_background_paths(
                &mut self.asset_manager,
                backend,
                gs.song(),
                gs.song_backgrounds().changes(),
            );
            self.dynamic_media.sync_active_song_lua_videos(
                &mut self.asset_manager,
                backend,
                gs.stage.song_media.video_paths(),
            );
            prewarm_gameplay_banners(
                &mut self.dynamic_media,
                &mut self.asset_manager,
                backend,
                &gs,
                finish.config.gameplay_banner_mode,
            );
        }
        let asset_prewarm_ms = asset_prewarm_started.elapsed().as_secs_f64() * 1000.0;
        let text_prewarm_started = Instant::now();
        prewarm_gameplay_text_layout_cache(
            &self.asset_manager,
            &self.state.shell.metrics,
            &mut self.gameplay_text_layout_cache,
            &mut self.gameplay_compose_scratch,
            &mut self.actor_scratch,
            &mut gs,
            &finish.config,
            false,
        );
        let text_prewarm_ms = text_prewarm_started.elapsed().as_secs_f64() * 1000.0;
        let total_ms = finish.entry_started.elapsed().as_secs_f64() * 1000.0;
        let song = gs.song();
        let payload_source = if finish.reused_payload {
            "reuse"
        } else {
            "load"
        };
        if total_ms >= 50.0 {
            info!(
                "Gameplay transition timing: song='{}' restart={} payload_source={} payload_ms={:.3} init_ms={init_ms:.3} sfx_prewarm_ms={sfx_prewarm_ms:.3} asset_prewarm_ms={asset_prewarm_ms:.3} text_prewarm_ms={text_prewarm_ms:.3} elapsed_ms={total_ms:.3}",
                song.title, finish.restart, payload_source, finish.payload_ms,
            );
        } else {
            debug!(
                "Gameplay transition timing: song='{}' restart={} payload_source={} payload_ms={:.3} init_ms={init_ms:.3} sfx_prewarm_ms={sfx_prewarm_ms:.3} asset_prewarm_ms={asset_prewarm_ms:.3} text_prewarm_ms={text_prewarm_ms:.3} elapsed_ms={total_ms:.3}",
                song.title, finish.restart, payload_source, finish.payload_ms,
            );
        }
        if !finish.lua_reload && let Some(arena) = self.arena.as_mut() {
            arena.start(&gs);
        }
        if !finish.restart && !finish.lua_reload {
            let side = crate::requestline::requests_side();
            // The requests profile's chart; another player's in versus.
            if let Some(player) =
                (0..gs.num_players()).find(|&player| gs.runtime_player_side(player) == side)
            {
                self.requestline.song_started(song, &gs.charts()[player].short_hash);
            }
        }
        let commands = vec![
            Command::SetPackBanner(gs.presentation.pack_banner_path().map(Path::to_path_buf)),
            Command::SetDynamicBackground(background_path),
        ];
        // Reconcile chart timing and any video fallback once after the deferred
        // command installs the initial media.
        gs.presentation.background_mut().background_path_dirty = true;
        let song_start_sfx = if finish.lua_reload || !config::runtime::get().custom_sounds_enabled {
            None
        } else {
            deadsync_assets::gameplay_presentation::start_sfx(self.state.session.gameplay_restart_count)
        }
            .and_then(|path| {
                self.audio.prepare_sfx(&deadsync_assets::resolve_asset_path(
                    path.to_string_lossy().as_ref(),
                ))
            });
        // Song Lua can change the player count during stage preparation.
        let player_count = gs.num_players();
        if self.state.screens.current_screen == CurrentScreen::Gameplay
            && player_count != profile::get_session_play_style().player_count()
        {
            crate::navigation::write_current_screen_file(
                crate::navigation::current_screen_file_name(CurrentScreen::Gameplay, player_count),
                &self.dirs.current_screen_path(),
            );
        }
        self.state.screens.gameplay_state = Some(gs);
        if let Some(gs) = self.state.screens.gameplay_state.as_mut() {
            crate::gameplay_runtime::enter(
                gs,
                &mut self.state.screens.gameplay_telemetry,
                self.state.play_input_policy.smx_input,
                &mut self.audio,
                &self.gameplay_sfx,
                &mut self.music_clock,
            );
        }
        if let Some(sound) = song_start_sfx {
            self.audio.play_sfx(&sound);
        }
        if let Some(course) = self.state.session.course_run.as_mut() {
            course.run.progress.finish_entry(finish.lua_reload);
        }
        commands
    }

    pub(super) fn poll_pending_gameplay_init(&mut self, event_loop: &ActiveEventLoop) {
        let Some(result) = self
            .pending_gameplay_init
            .as_mut()
            .map(|pending| pending.poll(Instant::now()))
        else {
            return;
        };
        match result {
            Ok(Some(gs)) => {
                let pending = self
                    .pending_gameplay_init
                    .take()
                    .expect("received Gameplay state requires a pending worker");
                let (commands, target) = match pending.finish {
                    PendingGameplayFinish::Gameplay(finish) => {
                        (self.finish_gameplay_init(gs, &finish), CurrentScreen::Gameplay)
                    }
                    PendingGameplayFinish::Practice(finish) => {
                        (self.finish_practice_init(gs, finish), CurrentScreen::Practice)
                    }
                };
                if self.state.screens.current_screen == target {
                    // Start the prepared intro with the song, after loading.
                    let (_, duration) = self.get_in_transition_for_screen(target);
                    self.state.shell.transition = TransitionState::FadingIn {
                        elapsed: 0.0,
                        duration,
                    };
                    self.sync_gameplay_input_capture();
                }
                self.run_commands(commands, event_loop);
                // Loading time is not gameplay time. Prevent the completion
                // frame from becoming the next frame's simulation delta.
                self.state.shell.last_frame_time = Instant::now();
            }
            Ok(None) => {}
            Err(error) => self.fail_gameplay_init(error),
        }
    }

    pub(super) fn fail_gameplay_init(&mut self, error: String) {
        self.pending_gameplay_init = None;
        if self.interrupt_course_loading(&error) {
            self.handle_navigation_action(CurrentScreen::Evaluation);
            return;
        }
        error!("Unable to prepare gameplay: {error}");
        self.state.shell.interaction.show_message(
            "Unable to prepare gameplay".to_string(), Instant::now(),
        );
        self.handle_navigation_action(CurrentScreen::SelectMusic);
    }

    /// A failed next-stage load has no gameplay result of its own. Keep the
    /// completed songs and finish the course through the evaluation lifecycle.
    pub(super) fn interrupt_course_loading(&mut self, error: &str) -> bool {
        let Some(course) = self.state.session.course_run.as_mut() else {
            return false;
        };
        if !course.run.progress.interrupt_loading(course.stage_summaries.len()) {
            return false;
        }
        error!("Unable to prepare next course stage: {error}");
        self.state.shell.interaction.show_message(
            "Unable to prepare next course stage".to_string(),
            Instant::now(),
        );
        self.state.screens.player_options_state = None;
        self.state.pending_stage = None;
        self.pending_gameplay_init = None;
        // A failed Lua screen replacement can still have an unfinished stage.
        // Only completed, already recorded songs belong in this result.
        if let Some(mut gameplay) = self.state.screens.gameplay_state.take() {
            crate::gameplay_runtime::exit(&mut gameplay, &mut self.state.screens.gameplay_telemetry);
        }
        true
    }


    pub(super) fn maybe_begin_gameplay_offset_prompt(
        &mut self,
        from: CurrentScreen,
        target: CurrentScreen,
        navigate_no_fade: bool,
    ) -> bool {
        if self.state.gameplay_offset_save_prompt.is_some() {
            return true;
        }
        let Some(gs) = self.state.screens.gameplay_state.as_ref() else {
            return false;
        };
        if !gameplay_offset_prompt_needed(
            from,
            self.state.session.course_run.is_some(),
            gameplay_offset_snapshot(gs),
        ) {
            return false;
        }
        self.state.gameplay_offset_save_prompt =
            Some(GameplayOffsetSavePrompt::new(target, navigate_no_fade));
        true
    }

    pub(super) fn finalize_gameplay_offset_prompt(
        &mut self,
        save_changes: bool,
        event_loop: &ActiveEventLoop,
    ) {
        let Some(prompt) = self.state.gameplay_offset_save_prompt.take() else {
            return;
        };
        if save_changes {
            let mut song_offset_change: Option<(PathBuf, f32)> = None;
            if let Some(gs) = self.state.screens.gameplay_state.as_ref() {
                let targets = gameplay_offset_save_targets(gameplay_offset_snapshot(gs));
                if let Some(global_offset) = targets.global_seconds {
                    config::runtime_update::update_global_offset(global_offset);
                }
                if let Some(delta) = targets.song_delta_seconds {
                    song_offset_change = Some((gs.song().simfile_path.clone(), delta));
                }
            }
            if let Some((simfile_path, delta_seconds)) = song_offset_change {
                let changes = [sync_offset::SongOffsetSyncChange {
                    simfile_path,
                    delta_seconds,
                }];
                let summary = self.save_song_offset_changes(&changes);
                let written = written_song_offset_changes(&summary);
                if !written.is_empty() {
                    self.sync_analysis.refresh_applied(&written);
                }
                if save_summary_needs_attention(&summary) {
                    warn!(
                        "Failed to save all song offset sync changes: {}",
                        save_summary_text(&summary)
                    );
                }
            }
        }
        if prompt.navigate_no_fade {
            if matches!(self.state.shell.transition, TransitionState::Idle) {
                self.on_fade_complete(prompt.target, event_loop);
            }
            return;
        }
        self.handle_navigation_action_after_prompt(prompt.target);
    }

    pub(super) fn route_gameplay_offset_prompt_input(
        &mut self,
        event_loop: &ActiveEventLoop,
        ev: &InputEvent,
    ) -> bool {
        if self.state.screens.current_screen != CurrentScreen::Gameplay
            || self.state.gameplay_offset_save_prompt.is_none()
        {
            return false;
        }
        let input = route_offset_prompt_input(
            self.state
                .gameplay_offset_save_prompt
                .as_mut()
                .expect("prompt presence checked above"),
            ev.pressed,
            (self.state.screens.service_screens_mount.menu_action)(
                ev.action,
                config::runtime::get().game_flag,
                self.state.play_input_policy.only_dedicated_menu_buttons,
            ),
            self.state.play_input_policy.only_dedicated_menu_buttons,
        );
        match input {
            OffsetPromptInput::Consumed => {}
            OffsetPromptInput::ChoiceChanged => {
                self.ui_sfx.play_cue(&mut self.audio, UiCue::Change);
            }
            OffsetPromptInput::Decide(save_changes) => {
                self.ui_sfx.play_cue(&mut self.audio, UiCue::Confirm);
                self.finalize_gameplay_offset_prompt(save_changes, event_loop);
            }
        }
        true
    }

    pub(super) fn update_combo_carry_from_gameplay(&mut self, gs: &GameplayState) {
        let num_players = gs.num_players().min(MAX_PLAYERS);
        let player_combos =
            std::array::from_fn(|idx| (idx < num_players).then(|| gs.players()[idx].combo));
        persist_gameplay_combo_carry(&mut self.state.session, gs.autoplay_used(), player_combos);
    }

    pub(super) fn start_course_run_from_selected(&mut self, target: StageLaunchTarget) -> bool {
        let start = match self.state.screens.stage_launch.take_ready(target) {
            Some(StageSelection::Course(selection)) => selection.start(),
            _ => self.state.screens.select_course_state.selected_start(),
        };
        let Some(start) = start else {
            warn!("Unable to start course run: selected course has no playable stages.");
            return false;
        };
        let course_path = start.plan.path.clone();
        let course_difficulty_name = start.plan.course_difficulty_name.clone();
        let Some(course_run) = build_course_run_from_selection(
            start,
            profile::get_session_play_style().chart_type(),
        ) else {
            warn!("Unable to start course run: failed to resolve course stages.");
            return false;
        };
        self.state.session.last_course_wheel_path = Some(course_path.clone());
        self.state.session.last_course_wheel_difficulty_name = Some(course_difficulty_name.clone());
        record_last_played_course(course_path.as_path(), course_difficulty_name.as_str());
        self.state.session.course_run = Some(course_run);
        self.state.screens.course_evaluation.reset();
        true
    }

    pub(super) fn prepare_course_stage(&mut self, color_index: i32, show_player_options: bool) -> bool {
        let Some(course_run) = self.state.session.course_run.as_ref() else {
            return false;
        };
        let Some(stage) = course_run.run.next_stage() else {
            return false;
        };
        let label = (self.state.screens.select_course_mount.stepchart_label)(
            &course_run.run.course_difficulty_name,
            course_run.run.course_meter,
        );
        if show_player_options {
            self.state.screens.player_options_state =
                Some(crate::player_options::PlayerOptionsState::new(
                    self.state.screens.player_options_editor,
                    PlayerOptionsEntry {
                        song: Arc::clone(&stage.song),
                        steps: stage.steps_index,
                        preferred: stage.preferred_difficulty_index,
                        color_index,
                        return_screen: CurrentScreen::SelectCourse,
                        fixed_stepchart_label: Some(label),
                        noteskin_catalog: noteskin_catalog_view(&self.dirs),
                        smx_gif_catalog: crate::smx_config::smx_gif_catalog_view(),
                        heart_rate_devices: crate::heart_rate::devices_view(),
                        view: crate::player_options::init_view(self.theme_palette.judgment_preset),
                        scroll_speeds: None,
                    },
                    &self.frame_config,
                    self.state.screens.player_options_layout.as_ref(),
                ));
        } else {
            let mut start = StageStart::from_current_profiles(
                stage.song.clone(),
                stage.steps_index,
                stage.preferred_difficulty_index,
                color_index,
                CurrentScreen::SelectCourse,
            );
            start.fixed_stepchart_label = Some(label);
            self.state.pending_stage = Some(start);
        }
        true
    }

    pub(super) fn prepare_restart_stage(
        &mut self,
        song: Arc<deadsync_chart::SongData>,
        chart_hashes: [&str; MAX_PLAYERS],
        music_rate: f32,
        scroll_speed: [ScrollSpeedSetting; MAX_PLAYERS],
        active_color_index: i32,
        return_screen: CurrentScreen,
    ) -> bool {
        let session = profile::get_session_snapshot();
        let play_style = session.play_style;
        let player_side = session.player_side;
        let target_chart_type = play_style.chart_type();
        let fallback_steps = self.state.session.preferred_difficulty_index;
        let chart_steps_index = restart_chart_steps(
            song.as_ref(),
            chart_hashes,
            target_chart_type,
            fallback_steps,
            play_style,
            player_side,
        );

        let mut start = StageStart::from_profiles(
            song,
            chart_steps_index,
            chart_steps_index,
            active_color_index,
            return_screen,
            session,
            &crate::player_options::active_profiles(),
        );
        start.options.music_rate = music_rate;
        start.options.scroll_speeds = scroll_speed;
        self.state.pending_stage = Some(start);
        true
    }

    pub(super) fn prepare_gameplay_restart(&mut self) -> bool {
        match gameplay_restart_prepare_source(
            self.state.screens.current_screen,
            self.state.screens.gameplay_state.is_some(),
            self.state.screens.evaluation_stage.is_some(),
        ) {
            RestartPrepareSource::Gameplay => {
                let Some(gs) = self.state.screens.gameplay_state.as_ref() else {
                    return false;
                };
                let song = gs.song_arc();
                let chart_hashes = [
                    gs.charts()[0].short_hash.clone(),
                    gs.charts()[1].short_hash.clone(),
                ];
                let music_rate = gs.music_rate();
                let scroll_speed = [gs.scroll_speed_for_player(0), gs.scroll_speed_for_player(1)];
                let active_color_index = gs.active_color_index();
                self.prepare_restart_stage(
                    song,
                    [chart_hashes[0].as_str(), chart_hashes[1].as_str()],
                    music_rate,
                    scroll_speed,
                    active_color_index,
                    CurrentScreen::Gameplay,
                )
            }
            RestartPrepareSource::Evaluation => {
                let Some(payload) = self.state.screens.evaluation_stage.clone() else {
                    return false;
                };
                let active_color_index = self.state.screens.evaluation_state.color_index();
                self.prepare_restart_stage(
                    Arc::clone(&payload.song),
                    payload.chart_hashes(),
                    payload.music_rate,
                    payload.scroll_speed,
                    active_color_index,
                    CurrentScreen::Gameplay,
                )
            }
            RestartPrepareSource::Unavailable => false,
        }
    }

    pub(super) fn prepare_practice_from_eval(&mut self) -> bool {
        match practice_restart_prepare_source(
            self.state.screens.current_screen,
            self.state.screens.evaluation_stage.is_some(),
        ) {
            RestartPrepareSource::Evaluation => {
                let Some(payload) = self.state.screens.evaluation_stage.clone() else {
                    return false;
                };
                let active_color_index = self.state.screens.evaluation_state.color_index();
                self.prepare_restart_stage(
                    Arc::clone(&payload.song),
                    payload.chart_hashes(),
                    payload.music_rate,
                    payload.scroll_speed,
                    active_color_index,
                    CurrentScreen::Practice,
                )
            }
            RestartPrepareSource::Gameplay | RestartPrepareSource::Unavailable => false,
        }
    }

    pub(super) fn try_gameplay_restart(&mut self, event_loop: &ActiveEventLoop, label: &str) -> bool {
        let restartable = self.prepare_gameplay_restart();
        match gameplay_restart_route(
            self.state.screens.current_screen,
            restartable,
            self.state.screens.gameplay_state.is_some(),
        ) {
            GameplayRestartRoute::MissingState => {
                deadlib_log::warn!("Ignored {label} restart: no restartable stage state.");
                return false;
            }
            GameplayRestartRoute::FastGameplayExit => {
                // SL/zmod parity: if we're already in Gameplay, run the fast Cancel
                // exit (~0.5s) instead of the full ~1.5s gameplay out-transition.
                // The Cancel navigation is intercepted in `handle_action` and
                // redirected back to Gameplay, which uses a shortened in-transition.
                if let Some(gs) = self.state.screens.gameplay_state.as_mut() {
                    let already_exiting = gs.exit_transition_active();
                    gs.begin_restart_exit();
                    crate::gameplay_runtime::drain(
                        gs,
                        &mut self.audio,
                        &self.gameplay_sfx,
                        &mut self.music_clock,
                    );
                    if let Some(plan) = fast_gameplay_restart_plan(
                        self.state.session.gameplay_restart_count,
                        already_exiting,
                        gs.exit_transition_active(),
                    ) {
                        self.state.session.gameplay_restart_count = plan.restart_count;
                        self.state.session.restart_pending = plan.restart_pending;
                    }
                }
                return true;
            }
            GameplayRestartRoute::Navigate(target) => {
                if let Err(e) = self.handle_action(ThemeEffect::Navigate(target), event_loop) {
                    deadlib_log::error!("Failed to restart Gameplay with {label}: {e}");
                } else {
                    self.state.session.gameplay_restart_count =
                        self.state.session.gameplay_restart_count.saturating_add(1);
                }
            }
        }
        true
    }

    pub(super) fn try_gameplay_reload(&mut self, event_loop: &ActiveEventLoop, label: &str) -> bool {
        let eval_payload = self.state.screens.evaluation_stage.as_ref();
        let simfile_path = match gameplay_reload_source(
            self.state.screens.current_screen,
            self.state.screens.gameplay_state.is_some(),
            eval_payload.is_some(),
        ) {
            GameplayReloadSource::Gameplay => self
                .state
                .screens
                .gameplay_state
                .as_ref()
                .map(|gs| gs.song().simfile_path.clone()),
            GameplayReloadSource::Evaluation => {
                eval_payload.map(|payload| payload.song.simfile_path.clone())
            }
            GameplayReloadSource::Unavailable => None,
        };
        let Some(simfile_path) = simfile_path else {
            deadlib_log::warn!("Ignored {label} reload: no restartable stage state.");
            return false;
        };

        let updated_song = match song_loading::reload_song_in_cache(simfile_path.as_path()) {
            Ok(song) => song,
            Err(e) => {
                deadlib_log::warn!(
                    "Ignored {label} reload for '{}': {e}",
                    simfile_path.display()
                );
                return false;
            }
        };
        self.state
            .screens
            .select_music_state
            .refresh_from_song_packs(deadsync_simfile::runtime_cache::get_song_cache().clone());

        if !self.try_gameplay_restart(event_loop, label) {
            return false;
        }

        if let Some(stage) = self.state.pending_stage.as_mut() {
            let _ = deadsync_simfile::runtime_cache::replace_song_arc_if_same_simfile(
                &mut stage.song,
                &updated_song,
            );
        }
        true
    }

    /// SL-zmod parity (`BGAnimations/ScreenEvaluation common/Shared/RestartHandler.lua`):
    /// Ctrl+P on the Evaluation screen re-enters the just-played chart in
    /// Practice mode. Mirrors `try_gameplay_restart`, but routes to
    /// `CurrentScreen::Practice` and does not touch
    /// `gameplay_restart_count` / `restart_pending` (those are gameplay-only).
    pub(super) fn try_practice_from_eval(&mut self, event_loop: &ActiveEventLoop, label: &str) -> bool {
        let eval_payload_available = self.state.screens.evaluation_stage.is_some();
        if !practice_from_eval_allowed(self.state.screens.current_screen, eval_payload_available) {
            return false;
        }
        if !self.prepare_practice_from_eval() {
            deadlib_log::warn!("Ignored {label} practice: no replayable evaluation payload.");
            return false;
        }
        if let Err(e) =
            self.handle_action(ThemeEffect::Navigate(CurrentScreen::Practice), event_loop)
        {
            deadlib_log::error!("Failed to enter Practice with {label}: {e}");
            return false;
        }
        true
    }

    pub(super) fn try_practice_reload(&mut self, event_loop: &ActiveEventLoop, label: &str) -> bool {
        if !practice_reload_allowed(
            self.state.screens.current_screen,
            self.state.screens.practice_state.is_some(),
        ) {
            return false;
        }
        let Some((
            simfile_path,
            old_song,
            music_rate,
            scroll_speed,
            active_color_index,
            old_hashes,
            old_difficulties,
        )) = self.state.screens.practice_state.as_ref().map(|ps| {
            let gs = &ps.gameplay;
            (
                gs.song().simfile_path.clone(),
                gs.song_arc(),
                gs.music_rate(),
                [gs.scroll_speed_for_player(0), gs.scroll_speed_for_player(1)],
                gs.active_color_index(),
                [
                    gs.charts()[0].short_hash.clone(),
                    gs.charts()[1].short_hash.clone(),
                ],
                [
                    gs.charts()[0].difficulty.clone(),
                    gs.charts()[1].difficulty.clone(),
                ],
            )
        })
        else {
            deadlib_log::warn!("Ignored {label} reload: no practice stage state.");
            return false;
        };

        let updated_song = match song_loading::reload_song_in_cache(simfile_path.as_path()) {
            Ok(song) => song,
            Err(e) => {
                deadlib_log::warn!(
                    "Ignored {label} reload for '{}': {e}",
                    simfile_path.display()
                );
                return false;
            }
        };
        self.state
            .screens
            .select_music_state
            .refresh_from_song_packs(deadsync_simfile::runtime_cache::get_song_cache().clone());

        let target_chart_type = profile::get_session_play_style().chart_type();
        let new_hashes = deadsync_simfile::runtime_cache::reloaded_chart_hashes_for_restart(
            old_song.as_ref(),
            updated_song.as_ref(),
            target_chart_type,
            [old_hashes[0].as_str(), old_hashes[1].as_str()],
            [old_difficulties[0].as_str(), old_difficulties[1].as_str()],
        );

        if !self.prepare_restart_stage(
            updated_song,
            [new_hashes[0].as_str(), new_hashes[1].as_str()],
            music_rate,
            scroll_speed,
            active_color_index,
            CurrentScreen::Practice,
        ) {
            deadlib_log::warn!("Ignored {label} reload: could not rebuild practice options.");
            return false;
        }
        if let Err(e) =
            self.handle_action(ThemeEffect::Navigate(CurrentScreen::Practice), event_loop)
        {
            deadlib_log::error!("Failed to reload Practice with {label}: {e}");
            return false;
        }
        true
    }

    pub(super) fn current_gameplay_stage_failed(&self) -> bool {
        let Some(gs) = self.state.screens.gameplay_state.as_ref() else {
            return false;
        };
        gs.all_joined_players_failed()
    }

    pub(super) fn record_stage_result(
        &mut self,
        stage: stage_stats::StageSummary,
        failed: bool,
        config: &config::app_config::Config,
        charge_stage: bool,
    ) -> Option<(CourseRunState, stage_stats::StageSummary)> {
        for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
            if let Some(player) = &stage.players[profile_data::player_side_index(side)] {
                profile::add_stage_calories_for_side(side, player.calories_burned);
            }
        }
        // Intermediate course songs historically do not consume another credit.
        if charge_stage {
            if self.state.session.course_run.is_some() {
                self.state.coin.record_course_stage();
            } else {
                let gave_up = !failed
                    && stage
                        .players
                        .iter()
                        .flatten()
                        .any(|player| !player.score_valid && !player.disqualified);
                self.state.coin.record_stage(
                    config.coin,
                    stage.song.precise_last_second(),
                    stage.music_rate,
                    gave_up,
                );
            }
        }
        self.state.session.record_stage_result(stage);
        self.finish_course_result(failed)
    }

    pub(super) fn finish_course_result(
        &mut self,
        failed: bool,
    ) -> Option<(CourseRunState, stage_stats::StageSummary)> {
        let course = self.state.session.take_final_course(failed)?;
        self.state.screens.course_evaluation.clear_pages();
        let summary = build_course_summary_stage(&course)?;
        let routine_shared =
            routine_shared_course_player(&course, &summary, profile::get_session_play_style());
        let records = course_summary_records(&summary, routine_shared.as_ref());
        for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
            if let Some(player) = records[profile_data::player_side_index(side)] {
                scores::save_local_summary_score_for_side(
                    &course.run.score_hash,
                    side,
                    summary.music_rate,
                    player,
                );
            }
        }
        self.state.session.played_stages.push(summary.clone());
        Some((course, summary))
    }

    pub(super) fn finalize_entered_evaluation(
        &mut self,
        config: &config::app_config::Config,
        failed: bool,
        completed_course: Option<(CourseRunState, stage_stats::StageSummary)>,
    ) {
        if let Some(backend) = self.backend.as_mut() {
            self.dynamic_media
                .clear_gameplay_backgrounds(&mut self.asset_manager, backend);
        }

        // The cue follows the completed stage, even when its screen is replaced
        // by the course summary below. Result bookkeeping has already finished.
        use deadsync_theme::stage::EvaluationFallbackSounds;
        let audio = self.state.screens.stage_presentation.evaluation_audio();
        if audio.fallback_sounds != EvaluationFallbackSounds::None {
            let (deferred_sfx, entry_sfx) = self
                .state
                .screens
                .evaluation_state
                .prepare_audio(failed, config);
            self.ui_sfx
                .prepare_screen(&mut self.audio, deferred_sfx.iter().map(PathBuf::as_path));
            if audio.fallback_sounds == EvaluationFallbackSounds::All
                && let Some(path) = entry_sfx
                && let Some(sound) = self.audio.prepare_sfx(&deadsync_assets::resolve_asset_path(
                    path.to_string_lossy().as_ref(),
                ))
            {
                self.audio.play_screen_sfx(&sound);
            }
        }

        let gameplay_elapsed =
            stage_stats::total_stage_duration_seconds(&self.state.session.played_stages);
        if let Some((course_run, course_stage)) = completed_course {
            let mut per_song_pages = std::mem::take(&mut self.state.screens.course_evaluation.stages);
            let course_graph_stages = build_course_graph_stages(
                &course_run,
                profile::get_session_play_style().chart_type(),
            );
            let routine_shared = routine_shared_course_player(
                &course_run,
                &course_stage,
                profile::get_session_play_style(),
            );
            let mut course_page = build_course_summary_eval_state(
                self.state.screens.evaluation_mount,
                &course_stage,
                routine_shared.as_ref(),
                &course_graph_stages,
                self.state.screens.evaluation_state.color_index(),
                config,
                self.state.screens.stage_presentation.evaluation_overview().is_some(),
                self.theme_palette.judgment_preset,
            );
            let mut song_views: Vec<&mut EvaluationState> =
                per_song_pages.iter_mut().map(|page| &mut page.view).collect();
            self.state.screens.evaluation_state.prepare_course_pages(
                &mut course_page.view,
                &mut song_views,
                gameplay_elapsed,
            );
            self.state.screens.evaluation_state = course_page.view.clone();
            self.state.screens.evaluation_overview = course_page.overview.clone();
            self.state.screens.evaluation_stage = course_page.stage.clone();
            self.state.screens.evaluation_capture = course_page.capture;
            self.prepare_current_evaluation_banner();

            let mut pages = Vec::with_capacity(per_song_pages.len().saturating_add(1));
            pages.push(course_page);
            pages.extend(per_song_pages);
            self.state.screens.course_evaluation.replace_pages(pages);
        } else {
            self.state.screens.course_evaluation.clear_pages();
        }

        let (session_elapsed, _) = self.state.screens.evaluation_state.elapsed_times();
        self.state
            .screens
            .evaluation_state
            .sync_elapsed(session_elapsed, gameplay_elapsed);
    }

    pub(super) fn post_select_display_stages(
        &self,
        show_course_individual_scores: bool,
    ) -> Cow<'_, [stage_stats::StageSummary]> {
        post_select_display_stages(
            &self.state.session.played_stages,
            &self.state.session.course_individual_stage_indices,
            show_course_individual_scores,
        )
    }

    pub(super) fn sync_post_select_stages(
        &mut self,
        show_course_individual_scores: bool,
        show_video_banners: bool,
    ) {
        if !matches!(
            self.state.screens.current_screen,
            CurrentScreen::EvaluationSummary | CurrentScreen::Initials
        ) {
            self.post_select_stage_key = None;
            return;
        }
        let key = PostSelectStageKey {
            stage_count: self.state.session.played_stages.len(),
            hidden_count: self.state.session.course_individual_stage_indices.len(),
            show_individual: show_course_individual_scores,
            video_banners: show_video_banners,
        };
        if self.post_select_stage_key == Some(key) {
            return;
        }
        fill_stage_indices(
            &mut self.post_select_stage_indices,
            key.stage_count,
            &self.state.session.course_individual_stage_indices,
            show_course_individual_scores,
        );
        if self.state.screens.current_screen == CurrentScreen::EvaluationSummary {
            self.state
                .screens
                .evaluation_summary_state
                .mark_stage_rows_dirty();
        } else if self.state.screens.current_screen == CurrentScreen::Initials {
            self.state.screens.initials_state.mark_stage_texts_dirty();
        }
        self.post_select_stage_key = Some(key);
        self.post_select_banners_dirty = true;
    }

    pub(super) fn post_select_display_stage_count(&self, show_course_individual_scores: bool) -> usize {
        post_select_display_stage_count(
            self.state.session.played_stages.len(),
            &self.state.session.course_individual_stage_indices,
            show_course_individual_scores,
        )
    }

    pub(super) fn step_course_eval_page(&mut self, delta: i32) {
        let Some(CourseEvaluationPage { view: mut page, overview, stage, capture }) =
            self.state.screens.course_evaluation.step(delta)
        else {
            return;
        };
        self.state.screens.evaluation_state.resume_page(&mut page);
        self.state.screens.evaluation_state = page;
        self.state.screens.evaluation_overview = overview;
        self.state.screens.evaluation_stage = stage;
        self.state.screens.evaluation_capture = capture;
        self.prepare_current_evaluation_banner();
        self.mark_evaluation_runtime_dirty();
        self.sync_evaluation_runtime_view(self.evaluation_policy, Instant::now());
        self.ui_sfx.play_cue(&mut self.audio, UiCue::Change);
    }

    pub(super) fn prepare_current_evaluation_banner(&mut self) {
        if let Some(backend) = self.backend.as_mut()
            && let Some(path) = self.state.screens.evaluation_stage.as_ref()
                .and_then(|stage| stage.song.banner_path.as_deref())
        {
            media_cache::ensure_banner_texture(
                &mut self.asset_manager, backend, path, banner_cache_options,
            );
        }
    }

}
