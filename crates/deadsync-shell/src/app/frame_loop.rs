use super::*;

impl App {
    #[inline(always)]
    pub(super) fn redraw_interval_state(&self) -> FrameIntervalState {
        self.state
            .shell
            .frame_interval_state(self.state.screens.current_screen)
    }

    #[inline(always)]
    pub(super) fn apply_present_back_pressure(&self) -> bool {
        if self.state.shell.vsync_enabled
            || self.state.shell.frame_loop.frame_interval().is_some()
        {
            return false;
        }
        #[cfg(target_os = "macos")]
        if self.backend_type == BackendType::OpenGL {
            return true;
        }
        self.state.shell.present_mode_policy == PresentModePolicy::Mailbox
    }

    #[inline(always)]
    pub(super) fn accepts_live_input(&self) -> bool {
        self.pending_gameplay_init.is_none()
            && !self.gameplay_preload_holds_frame()
            && foreground_input_active(
                self.state.shell.frame_loop.window_focused(),
                self.state.shell.frame_loop.surface_active(),
            )
    }


    #[inline(always)]
    pub(super) fn stats_overlay_timing(&self) -> Option<TimingHealth> {
        if !self.state.shell.overlay_mode.shows_timing() {
            return None;
        }
        let display_clock = self
            .state
            .screens
            .gameplay_state
            .as_ref()
            .map(|gs| gs.display_clock_health())
            .unwrap_or_default();
        Some(timing_health(
            self.state.shell.last_present_stats,
            display_clock.error_seconds,
            display_clock.catching_up,
            deadsync_audio_stream::get_output_timing_snapshot(),
        ))
    }

    #[inline(always)]
    pub(super) fn request_redraw(&mut self, window: &Window, reason: &'static str) {
        self.state
            .shell
            .note_redraw_requested(Instant::now(), reason);
        window.request_redraw();
    }

    #[inline(always)]
    pub(super) fn request_redraw_if_needed(&mut self, reason: &'static str) {
        if !self.state.shell.redraw_pending()
            && let Some(window) = self.window.as_deref()
        {
            self.state.shell.note_redraw_requested(Instant::now(), reason);
            window.request_redraw();
        }
    }

    #[inline(always)]
    pub(super) fn chain_continuous_redraw(&mut self) {
        if self.redraw_interval_state().interval.is_none()
            && !self.state.shell.should_skip_compose_and_draw()
        {
            self.request_redraw_if_needed("chain");
        }
    }

    pub(super) fn step_idle_screen(&mut self, dt: f32, now: Instant, event_loop: &ActiveEventLoop) {
        if self.state.screens.current_screen == CurrentScreen::Init {
            self.state.screens.startup_load.start_if_pending(
                &mut self.content_reload,
                &self.dirs,
                self.audio.is_available(),
            );
        }
        let smx_assignment = matches!(
            self.state.screens.current_screen,
            CurrentScreen::Options
                | CurrentScreen::SmxAssignPads
                | CurrentScreen::SelectMusic
        )
        .then(crate::smx_config::smx_assignment_view);
        let premium_seconds_left = (self.state.screens.current_screen
            == CurrentScreen::SelectMusic
            && matches!(
                profile::get_session_play_mode(),
                profile_data::PlayMode::PremiumFree
            ))
        .then(|| {
            let coin_options = config::runtime::get().coin;
            self.state
                .coin
                .premium_seconds_left(coin_options, now)
                .unwrap_or_else(|| coin_options.premium_free_seconds())
        });
        debug_assert!(self.theme_effect_scratch.is_empty());
        self.state.screens.step_idle(
            dt,
            now,
            &self.state.session,
            premium_seconds_left,
            &self.asset_manager,
            &mut self.audio,
            &self.gameplay_sfx,
            &mut self.music_clock,
            smx_assignment.as_ref(),
            &mut self.theme_effect_scratch,
        );
        let _ = self.drain_theme_effects(event_loop);
        self.sync_attract_media();
        self.step_attract_demonstration(dt);
        if let Some(target) = self.advance_stage_launch(dt) {
            let _ = self.drain_theme_effects(event_loop);
            self.handle_immediate_navigation(target, event_loop);
        }
    }

    pub(super) fn sync_attract_media(&mut self) {
        let screens = &mut self.state.screens;
        if screens.current_screen != CurrentScreen::Init || screens.startup_load.is_loading() {
            return;
        }
        let Some(backend) = self.backend.as_mut() else {
            return;
        };
        let Some(intro) = screens.attract.as_mut() else {
            return;
        };
        let Some(media) = intro.update_media() else {
            return;
        };
        let movie = media.movie.filter(|_| config::runtime::get().show_video_backgrounds);
        let key = self.dynamic_media.set_background(
            &mut self.asset_manager,
            backend,
            movie.map(deadsync_assets::resolve_asset_path),
            0.0,
            true,
        );
        intro.video_key = (key != "__black").then(|| Arc::from(key));
        debug!(
            "Attract media movie={:?} music={:?} video_active={}",
            media.movie, media.music, self.dynamic_media.has_gameplay_video()
        );
        if let Some(path) = media.music {
            self.audio.play_music(
                deadsync_assets::resolve_asset_path(path),
                deadlib_audio::stream::Cut::default(),
                media.loop_music,
                1.0,
            );
        } else {
            self.audio.stop_music();
        }
    }

    pub(super) fn log_frame_loop_mode(&mut self, mode: FrameLoopMode) {
        if !self.state.shell.note_frame_loop_mode(mode) {
            return;
        }
        let screen = self.state.screens.current_screen;
        let focused = self.state.shell.frame_loop.window_focused();
        let occluded = self.state.shell.frame_loop.window_occluded();
        let surface_active = self.state.shell.frame_loop.surface_active();
        let max_fps = self
            .state
            .shell
            .frame_loop
            .frame_interval()
            .map(|interval| (1.0 / interval.as_secs_f64()).round() as u32)
            .unwrap_or(0);
        match mode {
            FrameLoopMode::Poll => debug!(
                "Frame pacing: poll screen={screen:?} focused={focused} occluded={occluded} surface_active={surface_active} vsync={} present={} max_fps={max_fps}",
                self.state.shell.vsync_enabled, self.state.shell.present_mode_policy,
            ),
            FrameLoopMode::WaitPending => debug!(
                "Frame pacing: wait_pending screen={screen:?} focused={focused} occluded={occluded} surface_active={surface_active} vsync={} present={} max_fps={max_fps}",
                self.state.shell.vsync_enabled, self.state.shell.present_mode_policy,
            ),
            FrameLoopMode::Scheduled(reason, interval) => debug!(
                "Frame pacing: scheduled reason={} interval_ms={:.3} screen={screen:?} focused={focused} occluded={occluded} surface_active={surface_active} vsync={} present={} max_fps={max_fps}",
                reason.as_str(),
                interval.as_secs_f64() * 1000.0,
                self.state.shell.vsync_enabled,
                self.state.shell.present_mode_policy,
            ),
        }
    }

    #[inline(always)]
    pub(super) fn collect_frame_phase_timings(&self) -> bool {
        self.state.shell.frame_stats.enabled()
            || stutter_diag_enabled()
            || self.state.shell.gameplay_pacing_trace.capture_active()
            || deadlib_log::log_enabled!(
                target: "deadsync_shell::frame_pacing_trace",
                deadlib_log::Level::Trace
            )
    }

    #[cfg(any(
        all(windows, target_pointer_width = "64", not(target_vendor = "win7")),
        target_os = "linux",
        target_os = "freebsd"
    ))]
    fn sync_note_scroll_refresh(&mut self, window: &Window) {
        use deadlib_window::monitor::RefreshSampler;
        use deadsync_gameplay::{GameplayNoteScrollClock, NoteScrollRefresh};

        let screens = &mut self.state.screens;
        let active = match screens.current_screen {
            CurrentScreen::Gameplay => screens.gameplay_state.as_mut(),
            CurrentScreen::Practice => screens.practice_state.as_mut().map(|s| &mut s.gameplay),
            _ => None,
        };
        let Some(game) = active.filter(|game| {
            game.setup.config.note_scroll_clock == GameplayNoteScrollClock::RefreshAware
        }) else {
            self.refresh_sampler = None;
            return;
        };

        // This estimate targets uncapped Vulkan Mailbox. Check the actual
        // swapchain mode in case of driver fallback.
        let shell = &self.state.shell;
        let supported = self.backend_type == BackendType::Vulkan
            && !shell.vsync_enabled
            && shell.frame_loop.frame_interval().is_none()
            && shell.frame_loop.surface_active()
            && !shell.frame_loop.window_occluded()
            && shell.present_mode_policy == PresentModePolicy::Mailbox
            && shell.last_present_stats.mode == deadlib_render_core::PresentModeTrace::Mailbox
            && self
                .live_case
                .as_ref()
                .and_then(|case| case.vulkan_wait_after_present())
                != Some(false);
        if !supported {
            self.refresh_sampler = None;
            game.set_note_scroll_refresh(None);
            return;
        }
        #[cfg(windows)]
        let refresh = {
            let sampler = self
                .refresh_sampler
                .get_or_insert_with(|| RefreshSampler::new(window));
            sampler.latest(window).map(|s| NoteScrollRefresh {
                sampled_ns: s.sampled_ns,
                vblank_ns: s.vblank_ns,
                period_ns: s.period_ns,
                measured_latency_ns: None,
            })
        };
        #[cfg(not(windows))]
        let refresh = {
            // Arm every frame while RefreshAware is active so the measured
            // sample-to-scanout latency window tracks compositor shifts quickly.
            let sampler = self
                .refresh_sampler
                .get_or_insert_with(|| RefreshSampler::with_interval_ns(window, 0));
            sampler.latest_feedback(window).and_then(|fb| {
                if !fb.is_vsync() {
                    return None;
                }
                let sample = fb.refresh_sample()?;
                Some(NoteScrollRefresh {
                    sampled_ns: sample.sampled_ns,
                    vblank_ns: sample.vblank_ns,
                    period_ns: sample.period_ns,
                    measured_latency_ns: fb.latency_ns(),
                })
            })
        };
        game.set_note_scroll_refresh(refresh);
    }

    fn queue_active_video_frames_inner(
        dynamic_media: &mut crate::dynamic_media::DynamicMedia,
        asset_manager: &mut RenderAssets,
        screens: &mut crate::app::ScreensState,
        current_screen: CurrentScreen,
        total_elapsed: f32,
    ) {
        let gameplay_time = if dynamic_media.has_gameplay_video() {
            match current_screen {
                CurrentScreen::Gameplay => screens.gameplay_state.as_ref().map(|state| {
                    deadsync_core::song_time::song_time_ns_to_seconds(
                        state.current_music_time_ns(),
                    )
                }),
                CurrentScreen::Practice => screens.practice_state.as_ref().map(|state| {
                    deadsync_core::song_time::song_time_ns_to_seconds(
                        state.gameplay.current_music_time_ns(),
                    )
                }),
                _ => None,
            }
        } else {
            None
        };
        let ui_video_time = screens
            .attract
            .as_ref()
            .filter(|_| current_screen == CurrentScreen::Init)
            .map_or(total_elapsed, |intro| intro.timeline.playback_time());
        dynamic_media.queue_video_frames(asset_manager, gameplay_time, ui_video_time);
        let song = match current_screen {
            CurrentScreen::Gameplay => screens.gameplay_state.as_mut(),
            CurrentScreen::Practice => screens
                .practice_state
                .as_mut()
                .map(|state| &mut state.gameplay),
            _ => None,
        };
        if let Some(state) = song {
            state.stage.for_each_song_video_position(|path, seconds, looped| {
                dynamic_media.queue_song_lua_video_frame(asset_manager, path, seconds, looped);
            });
        }
    }

    pub(super) fn run_frame(
        &mut self,
        event_loop: &ActiveEventLoop,
        window: Arc<Window>,
        redraw_started: Instant,
        request_to_redraw_us: u32,
        redraw_request_reason: &'static str,
    ) {
        let prev_frame_end = self.state.shell.last_frame_end_time;
        // A transition or lobby-only update can skip the audio sample.
        self.state.screens.gameplay_telemetry.frame_clock = None;
        let pre_redraw_gap_us = elapsed_us_between(redraw_started, prev_frame_end);
        let delta_time = redraw_started
            .duration_since(self.state.shell.last_frame_time)
            .as_secs_f32();
        self.state.shell.last_frame_time = redraw_started;
        let total_elapsed = redraw_started
            .duration_since(self.state.shell.start_time)
            .as_secs_f32();

        // Tab acceleration scales non-gameplay screen dt. Gameplay, Practice,
        // and gameplay steps under evaluation transitions stay on wall-clock
        // `delta_time`. See issue #174.
        let tab_acceleration_allowed = !matches!(
            self.state.screens.current_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        );
        let logic_dt = self
            .state
            .shell
            .interaction
            .controls()
            .logic_delta(delta_time, tab_acceleration_allowed);

        let mut collect_phase_timings = self.collect_frame_phase_timings();
        let mut upload_us: u32 = 0;
        let mut draw_us: u32 = 0;
        let mut draw_stats = renderer::DrawStats::default();
        let input_started = collect_phase_timings.then(Instant::now);
        self.input.begin_input_snapshot();
        if let Err(e) = self.flush_due_input_events(event_loop, false) {
            error!("Failed to handle debounced input: {e}");
            event_loop.exit();
            return;
        }
        let input_us: u32 = input_started.map_or(0, elapsed_us_since);
        collect_phase_timings = self.collect_frame_phase_timings();

        self.preload_gameplay();
        self.poll_gameplay_preload(event_loop);
        self.poll_pending_gameplay_init(event_loop);

        let screens = &mut self.state.screens;
        let mut sampled_ages = None;
        for state in screens.gameplay_state.iter_mut().chain(
            screens
                .practice_state
                .iter_mut()
                .map(|state| &mut state.gameplay),
        ) {
            if state.progress.replay.mode {
                continue;
            }
            state.set_input_drained_host_nanos(Some(self.settled_input.host_nanos));
            let pressed_actions = self.input.pressed_action_mask();
            // A live chart can enable a positive PAD Stick in a frame callback.
            if state.pad_stick_seconds() > 0.0 || state.song_lua.is_some() {
                let ages = sampled_ages
                    .get_or_insert_with(|| self.input.input_age_by_action(Instant::now()));
                state.set_input_snapshot(*ages, pressed_actions);
            } else {
                state.set_pressed_input_snapshot(pressed_actions);
            }
        }

        // Keep the last selection frame for ordinary loads. Baked Lua draws
        // progress instead while the background worker holds the handoff.
        if self.gameplay_preload_holds_frame() && self.song_lua_loading().is_none() {
            self.state.shell.last_frame_end_time = Instant::now();
            return;
        }

        // Upload active gameplay/practice video frames before arming display
        // feedback and sampling the audio clock so heavy YUV uploads do not
        // inflate sample-to-present latency on video frame boundaries.
        let mut pre_step_video_uploaded = false;
        let pre_step_screen = self.state.screens.current_screen;
        if matches!(
            pre_step_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        ) && !self.state.shell.should_skip_compose_and_draw()
            && self.dynamic_media.has_active_video()
            && let Some(backend) = &mut self.backend
        {
            let upload_started = collect_phase_timings.then(Instant::now);
            Self::queue_active_video_frames_inner(
                &mut self.dynamic_media,
                &mut self.asset_manager,
                &mut self.state.screens,
                pre_step_screen,
                total_elapsed,
            );
            self.asset_manager.drain_texture_uploads(
                backend,
                TextureUploadBudget {
                    max_uploads: LIVE_TEXTURE_UPLOAD_MAX_OPS,
                    max_bytes: LIVE_TEXTURE_UPLOAD_MAX_BYTES,
                },
            );
            upload_us = upload_us.saturating_add(upload_started.map_or(0, elapsed_us_since));
            pre_step_video_uploaded = true;
        }
        #[cfg(any(
            all(windows, target_pointer_width = "64", not(target_vendor = "win7")),
            target_os = "linux",
            target_os = "freebsd"
        ))]
        self.sync_note_scroll_refresh(&window);

        let work_caps = frame_work::screen_caps(self.state.screens.current_screen);
        let maintenance_started = collect_phase_timings.then(Instant::now);
        // Compile config changes only after the critical input path. Stable
        // frames read one generation atomic; a mutation pays the full snapshot
        // copy and policy rebuild once, attributed to maintenance.
        if let Some((generation, config)) =
            config::runtime::snapshot_if_changed(self.frame_config_generation)
        {
            self.lights.set_driver(
                config.lights_driver,
                config.lights_com_port.as_str(),
                config.pac_drive_light_ordering,
            );
            // Rip Packs reports rips to itgcontent.net only while Share Rips
            // is on; a change made on any screen reaches it this frame.
            deadsync_online::rip_packs::runtime_set_sharing(config.share_rips);
            self.frame_config = config;
            self.frame_config_generation = generation;
            self.frame_policy = FramePolicy::from_config(
                &config,
                self.theme_overlays.map(|overlays| overlays.background_video),
            );
            self.state.screens.refresh_visual_policies(&config);
            self.lighting_profiles = None;
            self.select_music_policy =
                select_music_views::SelectMusicFramePolicy::from_config(&config);
            self.select_course_policy = SelectCourseFramePolicy::from_config(&config);
            self.evaluation_policy = evaluation_views::EvaluationFramePolicy::from_config(&config);
            self.select_music_settings_rebuild = true;
            self.select_music_unlock_rebuild = true;
            self.select_course_settings_rebuild = true;
            self.evaluation_context_rebuild = true;
            self.evaluation_scoreboxes_rebuild = true;
            self.evaluation_submissions_rebuild = true;
        }
        let frame_policy = self.frame_policy;
        self.twitch.sync(self.frame_config.twitch);
        self.requestline.poll();
        self.update_requestline_alerts(
            frame_policy.requestline,
            maintenance_started.unwrap_or(redraw_started),
        );
        if work_caps & frame_work::SMX_CONFIG != 0 {
            self.reconcile_smx_assignment(frame_policy.smx);
            self.apply_smx_managed_preset(frame_policy.smx);
            self.drive_smx_light_brightness(frame_policy.smx);
        }
        if work_caps & frame_work::MENU_AUTOPROMPT != 0 {
            self.maybe_autoprompt_smx_assign(frame_policy.smx);
        }
        if work_caps & frame_work::OPTIONS_VIEW != 0 {
            self.sync_options_song_packs();
            self.sync_options_stepmaniaonline();
            self.sync_options_requestline();
        }
        if work_caps & frame_work::CONTENT_BROWSER_VIEW != 0 {
            self.sync_content_browser_stepmaniaonline();
        }
        if work_caps & frame_work::CONTENT_RELOAD != 0 {
            self.sync_content_reload_events();
        }
        if work_caps & frame_work::PROFILE_LOAD != 0 {
            self.poll_profile_load();
        }
        if work_caps & frame_work::ASYNC_RESULTS != 0 {
            self.poll_profile_import();
            self.poll_qr_login();
            self.poll_score_import();
            self.poll_sync_analysis();
            self.poll_song_search();
            self.poll_apply_replaygain();
            self.poll_pack_banners();
        }
        if work_caps & frame_work::HEART_RATE_CONFIG != 0 {
            self.heart_rate.sync(
                frame_policy.machine_enable_heart_rate_monitors,
                self.state.screens.current_screen == CurrentScreen::PlayerOptions,
            );
            if self.state.screens.current_screen == CurrentScreen::PlayerOptions
                && let Some(state) = self.state.screens.player_options_state.as_mut()
            {
                self.heart_rate.refresh_player_options(state);
            }
            if self.state.screens.current_screen == CurrentScreen::Evaluation {
                crate::heart_rate::refresh_evaluation(
                    &mut self.state.screens.evaluation_state,
                    frame_policy.machine_enable_heart_rate_monitors,
                );
            }
        }
        let (maintenance_us, update_started) = if let Some(started) = maintenance_started {
            let now = Instant::now();
            (elapsed_us_between(now, started), Some(now))
        } else {
            (0, None)
        };
        deadlib_present::runtime::tick(logic_dt);
        if let Some(overlays) = self.theme_overlays {
            (overlays.tick_background)(logic_dt);
        }
        self.fsr_monitor.poll_pending_saves();
        let standalone_snek_test = self.state.screens.current_screen == CurrentScreen::Input;
        let select_music_snek_test = self.state.screens.current_screen == CurrentScreen::SelectMusic
            && self
                .state
                .screens
                .select_music_state
                .test_input_overlay_visible();
        let evaluation_snek_test = self.state.screens.current_screen == CurrentScreen::Evaluation
            && self.state.screens.evaluation_state.test_input_pane_active();
        let snek_test_active =
            (standalone_snek_test || select_music_snek_test || evaluation_snek_test)
            && frame_policy.game_flag == config::theme::GameFlag::Dance
            && self.frame_config.snek_sensor_debugging;
        self.fsr_monitor.set_snek_test_active(snek_test_active);
        if snek_test_active {
            let snapshot = self.fsr_monitor.snek_sensor_snapshot();
            if standalone_snek_test {
                self.state.screens.input_state.set_snek_sensors(
                    snapshot.connected,
                    snapshot.read_error,
                    snapshot.sensors,
                    snapshot.revision,
                );
            } else if select_music_snek_test {
                self.state
                    .screens
                    .select_music_state
                    .set_snek_sensor_state(
                        snapshot.connected,
                        snapshot.read_error,
                        snapshot.sensors,
                        snapshot.revision,
                    );
            } else {
                self.state.screens.evaluation_state.sync_snek_sensors(
                    snapshot.connected,
                    snapshot.read_error,
                    snapshot.sensors,
                    snapshot.revision,
                );
            }
        }
        let smx_screen_work = smx_runtime::screen_work(
            self.state.screens.current_screen,
            self.fsr_pads_active,
            self.state.screens.smx_options_light_preview.is_active(),
            self.state.screens.smx_po_light_preview.is_active(),
        );
        if smx_screen_work & smx_runtime::PAD_CONFIG_FSR != 0 {
            self.sync_pad_config_fsr(frame_policy.smx);
        }
        if smx_screen_work & smx_runtime::OPTIONS_LIGHTS != 0 {
            self.drive_smx_options_lights(delta_time, frame_policy.smx);
        }
        if smx_screen_work & smx_runtime::PLAYER_OPTIONS_LIGHTS != 0 {
            self.drive_smx_player_options_lights(delta_time, frame_policy.smx);
        }
        self.state.shell.interaction.update_message(redraw_started);
        if self.frame_config.enable_hard_tech_arena || self.arena.is_some() {
            self.sync_hard_tech_arena();
        }
        if work_caps & frame_work::ONLINE_VIEW != 0 {
            self.sync_active_online_runtime_view(redraw_started);
        }
        if work_caps & frame_work::SELECT_MUSIC_VIEW != 0 {
            self.heart_rate.refresh_select_music(
                &mut self.state.screens.select_music_state,
                frame_policy.machine_enable_heart_rate_monitors,
            );
            self.sync_select_music_runtime_view(self.select_music_policy);
        }
        if work_caps & frame_work::SELECT_COURSE_VIEW != 0 {
            self.sync_select_course_runtime_view(self.select_course_policy);
        }
        let tick_menu_attract = self.state.screens.current_screen == CurrentScreen::Menu
            && matches!(
                self.state.shell.transition,
                TransitionState::ActorsFadeIn { .. } | TransitionState::FadingIn { .. }
            );
        // Keep the loading cover alive even if preparation outlasts the intro.
        let transition_dt = if self.pending_gameplay_init.is_some()
            || self.gameplay_preload_holds_frame()
        {
            0.0
        } else {
            logic_dt
        };
        let tick_gameplay = tick_gameplay_during_transition(
            self.state.screens.current_screen,
            &self.state.shell.transition,
        );
        if matches!(
            self.state.shell.transition,
            TransitionState::FadingIn { .. } | TransitionState::ActorsFadeIn { .. }
        ) {
            self.state.screens.advance_session_end_entry(transition_dt);
        }
        let transition_plan = self.state.shell.transition.advance_frame(transition_dt);
        if transition_plan.sync_input_capture {
            self.sync_gameplay_input_capture();
        }
        if tick_gameplay {
            // Keep gameplay stepping under evaluation fades so late judgments
            // and HUD animations settle while transition input remains blocked.
            self.step_gameplay(delta_time, true, event_loop);
            if self.state.screens.gameplay_outro.as_ref().is_some_and(|outro| outro.stop_tail_audio_when_frozen())
                && !tick_gameplay_during_transition(
                    self.state.screens.current_screen,
                    &self.state.shell.transition,
                )
            {
                // Stop any tail audio at the same boundary that freezes results.
                self.audio.stop_music();
                self.audio.stop_mine_sfx();
            }
        }
        if tick_menu_attract {
            self.state.screens.menu_state.update(logic_dt, MainMenuPhase::Entering)
                .append_to(&mut self.theme_effect_scratch);
        }
        if !self.theme_effect_scratch.is_empty() {
            let _ = self.drain_theme_effects(event_loop);
        }
        let step_plan = frame_screen_step_plan(FrameScreenStepContext {
            current_screen: self.state.screens.current_screen,
            transition_step_screen: transition_plan.step_screen,
            gameplay_offset_prompt_active: self.state.gameplay_offset_save_prompt.is_some(),
        });
        if transition_plan.step_screen && !self.gameplay_preload_holds_frame() {
            if step_plan.step_screen
                && self.state.screens.current_screen == CurrentScreen::Gameplay
            {
                self.step_gameplay(logic_dt, false, event_loop);
            } else if step_plan.step_screen {
                self.step_idle_screen(logic_dt, redraw_started, event_loop);
            }
            self.update_evaluation_capture(frame_policy.auto_screenshot_eval);
        }
        if self.gameplay_preload_holds_frame() && self.song_lua_loading().is_none() {
            // Navigation was requested while stepping this frame. Do not draw
            // the now-cleared Select Music prompt state; retain the framebuffer
            // that was presented immediately before the original deadline.
            self.state.shell.last_frame_end_time = Instant::now();
            return;
        }
        self.sync_select_music_runtime_after_step(self.select_music_policy);
        self.sync_select_course_runtime_after_step(self.select_course_policy);
        match transition_plan.completion {
            Some(TransitionCompletion::ActorFadeOut(target)) => {
                self.finish_actor_fade_out(target, event_loop);
            }
            Some(TransitionCompletion::GlobalFadeOut(target)) => {
                self.on_fade_complete(target, event_loop);
            }
            None => {}
        }
        self.sync_lights(delta_time, total_elapsed, frame_policy.lights);
        let update_us: u32 = update_started.map_or(0, elapsed_us_since);
        collect_phase_timings = self.collect_frame_phase_timings();

        if self.window.as_ref().map(|w| w.id()) != Some(window.id()) {
            self.state.shell.last_frame_end_time = Instant::now();
            return;
        }
        if self.state.shell.should_skip_compose_and_draw() {
            self.state.shell.current_frame_vpf = 0;
            self.state.shell.last_frame_end_time = Instant::now();
            return;
        }

        self.sync_gameplay_background(frame_policy.show_video_backgrounds);
        self.sync_theme_background_video(
            total_elapsed,
            frame_policy.theme_background_video,
            frame_policy.show_video_backgrounds,
        );
        self.sync_post_select_stages(
            frame_policy.show_course_individual_scores,
            frame_policy.show_select_music_video_banners,
        );
        self.sync_live_gameplay_textures();
        let actor_build_started = Instant::now();
        let arrow_effect_time_s = arrow_effect_time_seconds(actor_build_started);
        let (mut actors, clear_color, gameplay_segments) =
            self.get_current_actors(arrow_effect_time_s, frame_policy);
        let actor_build_us = if collect_phase_timings {
            elapsed_us_since(actor_build_started)
        } else {
            0
        };
        self.state.shell.update_fps_stats(redraw_started);
        let screens = &self.state.screens;
        let current_screen = screens.current_screen;
        let show_select_music_video_banners = frame_policy.show_select_music_video_banners;
        let show_select_music_banners = frame_policy.show_select_music_banners;
        let gameplay_banner_mode = frame_policy.gameplay_banner_mode;
        if !matches!(
            current_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        ) {
            self.gameplay_banner_sync_key = None;
        }
        if let Some(backend) = &mut self.backend {
            let upload_started = collect_phase_timings.then(Instant::now);
            {
                match current_screen {
                    CurrentScreen::SelectMusic => {
                        self.dynamic_media.expire_outgoing_banners(
                            &mut self.asset_manager,
                            backend,
                            Some(redraw_started),
                        );
                        let desired_path = if show_select_music_video_banners
                            && show_select_music_banners
                        {
                            screens.select_music_state.video_banner_path()
                        } else {
                            None
                        };
                        self.dynamic_media.sync_active_banner_video(
                            &mut self.asset_manager,
                            backend,
                            desired_path,
                            true,
                        );
                    }
                    CurrentScreen::SelectCourse => {
                        self.dynamic_media.expire_outgoing_banners(
                            &mut self.asset_manager,
                            backend,
                            Some(redraw_started),
                        );
                        let desired_path = if show_select_music_video_banners
                            && show_select_music_banners
                        {
                            screens.select_course_state.video_banner_path()
                        } else {
                            None
                        };
                        self.dynamic_media.sync_active_banner_video(
                            &mut self.asset_manager,
                            backend,
                            desired_path,
                            true,
                        );
                    }
                    CurrentScreen::Evaluation => {
                        let desired_path = if show_select_music_video_banners {
                            screens
                                .evaluation_stage
                                .as_ref()
                                .and_then(|stage| stage.song.banner_path.as_deref())
                        } else {
                            None
                        };
                        self.dynamic_media.sync_active_banner_video(
                            &mut self.asset_manager,
                            backend,
                            desired_path,
                            true,
                        );
                    }
                    CurrentScreen::EvaluationSummary | CurrentScreen::Initials => {
                        if self.post_select_banners_dirty
                            || self.dynamic_media.banner_sync_pending()
                        {
                            let mut paths: SmallVec<[&Path; 8]> = SmallVec::new();
                            if show_select_music_video_banners {
                                paths.extend(self.post_select_stage_indices.iter().filter_map(
                                    |&index| {
                                        self.state
                                            .session
                                            .played_stages
                                            .get(index)?
                                            .song
                                            .banner_path
                                            .as_deref()
                                    },
                                ));
                            }
                            self.dynamic_media.sync_active_banner_videos(
                                &mut self.asset_manager,
                                backend,
                                &paths,
                                true,
                            );
                            self.post_select_banners_dirty = false;
                        }
                    }
                    CurrentScreen::Gameplay | CurrentScreen::Practice => {
                        let state = match current_screen {
                            CurrentScreen::Gameplay => screens.gameplay_state.as_ref(),
                            CurrentScreen::Practice => {
                                screens.practice_state.as_ref().map(|state| &state.gameplay)
                            }
                            _ => None,
                        };
                        if let Some(state) = state {
                            let sync_key = GameplayBannerSyncKey {
                                screen: current_screen,
                                window_px: space::current_window_px(),
                                mode: gameplay_banner_mode,
                            };
                            if self.gameplay_banner_sync_key != Some(sync_key)
                                || self.dynamic_media.banner_sync_pending()
                            {
                                sync_gameplay_banners(
                                    &mut self.dynamic_media,
                                    &mut self.asset_manager,
                                    backend,
                                    state,
                                    gameplay_banner_mode,
                                );
                                self.gameplay_banner_sync_key = Some(sync_key);
                            }
                        }
                    }
                    _ => {
                        self.dynamic_media.sync_active_banner_video(
                            &mut self.asset_manager,
                            backend,
                            None,
                            true,
                        );
                    }
                }
            }
            if !pre_step_video_uploaded && self.dynamic_media.has_active_video() {
                Self::queue_active_video_frames_inner(
                    &mut self.dynamic_media,
                    &mut self.asset_manager,
                    &mut self.state.screens,
                    current_screen,
                    total_elapsed,
                );
            }
            self.asset_manager.queue_pending_generated_textures();
            self.asset_manager.drain_texture_uploads(
                backend,
                TextureUploadBudget {
                    max_uploads: LIVE_TEXTURE_UPLOAD_MAX_OPS,
                    max_bytes: LIVE_TEXTURE_UPLOAD_MAX_BYTES,
                },
            );
            upload_us = upload_us.saturating_add(upload_started.map_or(0, elapsed_us_since));
        }
        if self.state.screens.current_screen == CurrentScreen::PlayerOptions
            && let Some(state) = self.state.screens.player_options_state.as_mut()
            && let Some(backend) = self.backend.as_mut()
        {
            self.option_previews
                .update(state, &mut self.asset_manager, backend);
        } else {
            self.option_previews.idle();
        }
        #[cfg(target_os = "macos")]
        if let Some(backend) = &self.backend {
            backend.prepare_drawable();
        }
        let fonts = self.asset_manager.fonts();
        let build_screen_started = collect_phase_timings.then(Instant::now);
        let collect_text_layout_stats = stutter_diag_enabled();
        let uses_gameplay_present = gameplay_segments.is_some() || matches!(
            self.state.screens.current_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        );
        let collect_pacing_stats = uses_gameplay_present
            && (self.state.shell.gameplay_pacing_trace.capture_active()
                || deadlib_log::log_enabled!(
                    target: "deadsync_shell::frame_pacing_trace",
                    deadlib_log::Level::Trace
                ));
        let gameplay_state = match self.state.screens.current_screen {
            CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_ref(),
            CurrentScreen::Practice => self
                .state
                .screens
                .practice_state
                .as_ref()
                .map(|state| &state.gameplay),
            CurrentScreen::Init => self
                .state
                .screens
                .attract
                .as_ref()
                .and_then(|intro| intro.demo.as_ref())
                .map(|demo| &demo.stage),
            _ => None,
        };
        let actor_resources = gameplay_state.map(|state| state.stage.actor_resources());
        let render_targets = gameplay_state.map_or(&[][..], |state| state.stage.render_targets());
        let segmented_actors = gameplay_segments.as_ref().map(|segments| {
            segments.segments(
                gameplay_state
                    .expect("gameplay segments require gameplay state")
                    .song_frame(),
                &actors,
            )
        });
        let (mut screen, text_layout, compose_frame) = if uses_gameplay_present {
            let text_layout_cache = &mut self.gameplay_text_layout_cache;
            let compose_scratch = &mut self.gameplay_compose_scratch;
            text_layout_cache.begin_frame_stats(collect_text_layout_stats);
            compose_scratch.begin_frame_stats(collect_pacing_stats);
            let screen = if let (Some(actor_segments), Some(actor_resources)) =
                (segmented_actors.as_ref(), actor_resources)
            {
                compose::build_passes(
                    (*actor_segments).clone(),
                    render_targets,
                    clear_color,
                    &self.state.shell.metrics,
                    fonts,
                    total_elapsed,
                    text_layout_cache,
                    compose_scratch,
                    self.asset_manager.texture_context(),
                    Some(actor_resources),
                )
            } else if let Some(actor_resources) = actor_resources {
                compose::build_passes(
                    std::iter::once(compose::ActorSegment::new(&actors)),
                    render_targets,
                    clear_color,
                    &self.state.shell.metrics,
                    fonts,
                    total_elapsed,
                    text_layout_cache,
                    compose_scratch,
                    self.asset_manager.texture_context(),
                    Some(actor_resources),
                )
            } else {
                compose::build_screen_cached_with_scratch_and_texture_context(
                    &actors,
                    clear_color,
                    &self.state.shell.metrics,
                    fonts,
                    total_elapsed,
                    text_layout_cache,
                    compose_scratch,
                    self.asset_manager.texture_context(),
                )
            };
            (
                screen,
                text_layout_cache.frame_stats(),
                compose_scratch.frame_stats(),
            )
        } else {
            let text_layout_cache = &mut self.ui_text_layout_cache;
            let compose_scratch = &mut self.ui_compose_scratch;
            text_layout_cache.begin_frame_stats(collect_text_layout_stats);
            compose_scratch.begin_frame_stats(false);
            let screen = if let Some(actor_resources) = actor_resources {
                compose::build_screen_cached_with_scratch_and_texture_context_and_actor_resources(
                    &actors,
                    clear_color,
                    &self.state.shell.metrics,
                    fonts,
                    total_elapsed,
                    text_layout_cache,
                    compose_scratch,
                    self.asset_manager.texture_context(),
                    actor_resources,
                )
            } else {
                compose::build_screen_cached_with_scratch_and_texture_context(
                    &actors,
                    clear_color,
                    &self.state.shell.metrics,
                    fonts,
                    total_elapsed,
                    text_layout_cache,
                    compose_scratch,
                    self.asset_manager.texture_context(),
                )
            };
            (
                screen,
                text_layout_cache.frame_stats(),
                compose_scratch.frame_stats(),
            )
        };
        drop(segmented_actors);
        let build_screen_us = build_screen_started.map_or(0, elapsed_us_since);
        let compose_us: u32 = actor_build_us.saturating_add(build_screen_us);
        let compose_breakdown: ComposeBreakdown = ComposeBreakdown {
            actor_build_us,
            build_screen_us,
            render_ops: saturating_u32(screen.ops.len()),
            render_cameras: saturating_u32(screen.cameras.len()),
            text_layout,
        };

        let apply_present_back_pressure = self
            .live_case
            .as_ref()
            .and_then(|case| case.vulkan_wait_after_present())
            .unwrap_or_else(|| self.apply_present_back_pressure());
        let mut clock = crate::frame_pacing_trace::FrameClockSample::default();
        let mut capture_screenshot = false;
        if let Some(backend) = &mut self.backend {
            if self.state.shell.screenshot.pending() {
                backend.request_screenshot();
            }
            let draw_started = collect_phase_timings.then(Instant::now);
            let capture_clock = self.state.shell.gameplay_pacing_trace.capture_active();
            match backend.draw(
                &screen,
                self.asset_manager.textures(),
                apply_present_back_pressure,
            ) {
                Ok(stats) => {
                    if capture_clock && let Some(started) = draw_started {
                        let returned = Instant::now();
                        let host_ns = deadlib_platform::host_time::now_nanos();
                        clock = crate::frame_pacing_trace::FrameClockSample::new(
                            self.state.screens.gameplay_telemetry.frame_clock,
                            started,
                            returned,
                            host_ns,
                            &stats,
                        );
                    }
                    draw_stats = stats;
                    self.state.shell.current_frame_vpf = stats.vertices;
                    self.state.shell.last_present_stats = stats.present_stats;
                    draw_us = draw_started.map_or(0, elapsed_us_since);
                    capture_screenshot = !stats.present_deferred;
                }
                Err(e) => {
                    error!("Failed to draw frame: {e}");
                    event_loop.exit();
                    return;
                }
            }
        }
        if uses_gameplay_present {
            self.gameplay_compose_scratch.recycle_frame(&mut screen);
        } else {
            self.ui_compose_scratch.recycle_frame(&mut screen);
        }
        let gameplay_storage = if uses_gameplay_present
            && (self.state.shell.gameplay_pacing_trace.capture_active()
                || self.live_case.is_some()
                || deadlib_log::log_enabled!(
                    target: "deadsync_shell::frame_pacing_trace",
                    deadlib_log::Level::Trace
                )) {
            GameplayStorageSample::new(
                actors.capacity(),
                self.gameplay_compose_scratch.storage_stats(),
                draw_stats.storage,
            )
        } else {
            GameplayStorageSample::default()
        };
        if capture_screenshot {
            self.capture_pending_screenshot(redraw_started);
        }
        let frame_finished = Instant::now();
        let frame_seconds = frame_finished.duration_since(prev_frame_end).as_secs_f32();
        self.state.shell.last_frame_end_time = frame_finished;
        self.chain_continuous_redraw();
        let total_elapsed_end = frame_finished
            .duration_since(self.state.shell.start_time)
            .as_secs_f32();
        let frame_host_nanos =
            if self.state.shell.frame_stats.enabled() || stutter_diag_enabled() {
                deadlib_platform::host_time::now_nanos()
            } else {
                0
            };
        let current_screen = self.state.screens.current_screen;
        self.state
            .shell
            .update_stutter_samples(current_screen, frame_seconds, total_elapsed_end);
        let display_clock = if collect_phase_timings {
            self.state
                .screens
                .gameplay_state
                .as_ref()
                .map(|state| state.display_clock_health())
                .unwrap_or_default()
        } else {
            Default::default()
        };
        self.state.shell.record_frame_stats_sample(
            frame_host_nanos,
            frame_seconds,
            maintenance_us,
            input_us,
            update_us,
            compose_us,
            upload_us,
            draw_us,
            draw_stats,
            display_clock.error_seconds,
            display_clock.catching_up,
        );
        self.record_stutter_diag_frame(
            frame_host_nanos,
            self.state.screens.current_screen,
            frame_seconds,
            pre_redraw_gap_us,
            request_to_redraw_us,
            redraw_request_reason,
            maintenance_us,
            input_us,
            update_us,
            compose_us,
            upload_us,
            draw_us,
            draw_stats,
            display_clock.error_seconds,
            display_clock.catching_up,
        );
        trace_frame_stutter(
            frame_seconds,
            self.state
                .shell
                .expected_frame_seconds(self.state.screens.current_screen),
            total_elapsed_end,
            self.state.screens.current_screen,
            pre_redraw_gap_us,
            request_to_redraw_us,
            redraw_request_reason,
            maintenance_us,
            input_us,
            update_us,
            compose_us,
            upload_us,
            draw_us,
            &actors,
            draw_stats,
            compose_breakdown,
            display_clock.error_seconds,
            display_clock.catching_up,
        );
        self.trace_stutter_diag_dump_if_needed(
            frame_host_nanos,
            total_elapsed_end,
            self.state.screens.current_screen,
            frame_seconds,
        );
        let pacing_report = self.state.shell.gameplay_pacing_trace.record_frame(
            frame_finished,
            uses_gameplay_present,
            frame_seconds,
            pre_redraw_gap_us,
            request_to_redraw_us,
            redraw_request_reason,
            draw_us,
            draw_stats,
            GameplayPacingPhases {
                clock,
                maintenance_us,
                actor_build_us,
                build_screen_us,
                compose_us,
                sort_us: compose_frame.sort_us,
                sort_fallback: compose_frame.sort_fallback,
                sprite_gathered: compose_frame.sprite_gathered,
                sprite_runs_before: compose_frame.sprite_runs_before,
                sprite_runs_after: compose_frame.sprite_runs_after,
                upload_us,
                storage: gameplay_storage,
            },
            display_clock.error_seconds,
            display_clock.catching_up,
        );
        if let Some(report) = pacing_report {
            self.finish_live_case(report, event_loop);
        } else {
            // The warmup counter advances only after a complete shipping-path
            // Gameplay frame. Starting here makes the next frame sample one.
            self.advance_live_case_capture(frame_finished, gameplay_storage);
        }
        actors.clear();
        self.actor_scratch = actors;
    }


    #[inline(always)]
    pub(super) fn record_stutter_diag_frame(
        &mut self,
        frame_host_nanos: u64,
        screen: CurrentScreen,
        frame_seconds: f32,
        pre_redraw_gap_us: u32,
        request_to_redraw_us: u32,
        redraw_request_reason: &'static str,
        maintenance_us: u32,
        input_us: u32,
        update_us: u32,
        compose_us: u32,
        upload_us: u32,
        draw_us: u32,
        draw_stats: renderer::DrawStats,
        display_error_seconds: f32,
        display_catching_up: bool,
    ) {
        if !stutter_diag_enabled() {
            return;
        }
        let expected_seconds = self.state.shell.expected_frame_seconds(screen);
        self.state.shell.stutter_diag.record_frame(
            frame_host_nanos,
            screen,
            frame_seconds,
            expected_seconds,
            pre_redraw_gap_us,
            request_to_redraw_us,
            redraw_request_reason,
            maintenance_us,
            input_us,
            update_us,
            compose_us,
            upload_us,
            draw_us,
            draw_stats,
            display_error_seconds,
            display_catching_up,
        );
    }

    pub(super) fn dump_stutter_diag_window(
        &self,
        now_host_nanos: u64,
        total_elapsed: f32,
        screen: CurrentScreen,
        stutter_severity: u8,
        audio_triggered: bool,
        display_triggered: bool,
    ) {
        let mut frames = Vec::with_capacity(STUTTER_DIAG_FRAME_CAPACITY);
        self.state
            .shell
            .stutter_diag
            .collect_recent(now_host_nanos, &mut frames);
        let mut audio_events = Vec::with_capacity(32);
        deadsync_audio_stream::collect_stutter_diag_events(
            now_host_nanos,
            STUTTER_DIAG_WINDOW_NS,
            &mut audio_events,
        );
        let mut display_events = Vec::with_capacity(32);
        if let Some(gameplay_state) = self.state.screens.gameplay_state.as_ref() {
            gameplay_state.collect_display_clock_stutter_diag_events(
                now_host_nanos,
                STUTTER_DIAG_WINDOW_NS,
                &mut display_events,
            );
        }
        for_each_stutter_diag_line(
            StutterDiagDumpContext {
                now_host_nanos,
                total_elapsed,
                screen,
                stutter_severity,
                audio_triggered,
                display_triggered,
            },
            &frames,
            &display_events,
            &audio_events,
            |line| trace!("{line}"),
        );
    }

    pub(super) fn trace_stutter_diag_dump_if_needed(
        &mut self,
        now_host_nanos: u64,
        total_elapsed: f32,
        screen: CurrentScreen,
        frame_seconds: f32,
    ) {
        if !stutter_diag_enabled() {
            return;
        }
        if now_host_nanos == 0 {
            return;
        }
        let expected = self.state.shell.expected_frame_seconds(screen);
        let stutter_severity = stutter_severity(frame_seconds, expected);
        let audio_trigger_seq = deadsync_audio_stream::stutter_diag_trigger_seq();
        let display_trigger_seq = self
            .state
            .screens
            .gameplay_state
            .as_ref()
            .map(|gs| gs.display_clock_stutter_diag_trigger_seq())
            .unwrap_or(0);
        let Some((audio_triggered, display_triggered)) =
            self.state.shell.stutter_diag.take_dump_trigger(
                now_host_nanos,
                stutter_severity,
                audio_trigger_seq,
                display_trigger_seq,
            )
        else {
            return;
        };
        self.dump_stutter_diag_window(
            now_host_nanos,
            total_elapsed,
            screen,
            stutter_severity,
            audio_triggered,
            display_triggered,
        );
    }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FrameScreenStepContext {
    pub(super) current_screen: CurrentScreen,
    pub(super) transition_step_screen: bool,
    pub(super) gameplay_offset_prompt_active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FrameScreenStepPlan {
    pub(super) step_screen: bool,
}

#[inline(always)]
pub(super) const fn frame_screen_step_plan(context: FrameScreenStepContext) -> FrameScreenStepPlan {
    FrameScreenStepPlan {
        step_screen: context.transition_step_screen
            && !(matches!(context.current_screen, CurrentScreen::Gameplay)
                && context.gameplay_offset_prompt_active),
    }
}

