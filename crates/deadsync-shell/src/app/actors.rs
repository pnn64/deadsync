use super::*;

impl App {
    pub(super) fn refresh_gameplay_background_path(
        state: &mut GameplayState,
        show_video_backgrounds: bool,
    ) -> Option<PathBuf> {
        let path = state
            .song_backgrounds()
            .active_path(state.song(), show_video_backgrounds)
            .cloned();
        let background = state.presentation.background_mut();
        background.current_background_key = path.as_deref().map(deadlib_assets::media_path_key);
        background.current_background_path.clone_from(&path);
        background.background_allow_video = show_video_backgrounds;
        background.background_path_dirty = false;
        path
    }

    pub(super) fn sync_live_gameplay_textures(&mut self) {
        let state = match self.state.screens.current_screen {
            CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_ref(),
            CurrentScreen::Practice => self.state.screens.practice_state.as_ref()
                .map(|state| &state.gameplay),
            _ => {
                self.gameplay_live_textures.reset();
                return;
            }
        };
        let Some(state) = state.filter(|state| state.song_lua.is_some()) else { return; };
        let Some(backend) = self.backend.as_mut() else { return; };
        let visuals = state.song_lua_visuals();
        self.gameplay_live_textures.sync(&mut self.asset_manager, backend,
            visuals.overlays.iter().chain(visuals.background_visual_layers.iter()
                .chain(&visuals.foreground_visual_layers).flat_map(|layer| &layer.overlays)));
    }

    pub(super) fn sync_gameplay_background(&mut self, show_video_backgrounds: bool) {
        if !matches!(
            self.state.screens.current_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        ) {
            return;
        }
        let background_worker_pending = self.dynamic_media.gameplay_bg_pending();
        let background_backend_ready = self.backend.is_some();
        let (bg_video_timing, foreground_videos_changed, banner_ownership_changed) = {
            let gs = match self.state.screens.current_screen {
                CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_mut(),
                CurrentScreen::Practice => self
                    .state
                    .screens
                    .practice_state
                    .as_mut()
                    .map(|state| &mut state.gameplay),
                _ => None,
            };
            let Some(gs) = gs else {
                return;
            };
            let foreground_videos_changed = gs.stage.refresh_song_foreground();
            let background_changed = gs.stage.gameplay.advance_song_background();
            let background = gs.presentation.background_mut();
            let had_pending_background_change = background.background_path_dirty;
            let video_mode_changed = background.background_allow_video != show_video_backgrounds;
            if background_changed {
                background.background_path_dirty = true;
            }
            let should_track_transition = background_changed || had_pending_background_change;
            let old_path_key = should_track_transition.then(|| background.current_background_key.clone());
            let old_texture_key =
                should_track_transition.then(|| background.background_texture_key.clone());
            if background.background_path_dirty || video_mode_changed {
                Self::refresh_gameplay_background_path(gs, show_video_backgrounds);
            }
            if should_track_transition
                && old_path_key
                    .as_ref()
                    .is_some_and(|key| key != &gs.presentation.background().current_background_key)
            {
                let transition = gs
                    .song_backgrounds()
                    .active_change()
                    .map(|change| change.transition.clone())
                    .unwrap_or_default();
                let old_texture_key = old_texture_key.expect("tracked background transition key");
                let start_time =
                    deadsync_core::song_time::song_time_ns_to_seconds(gs.current_music_time_ns());
                gs.presentation.begin_background_transition(old_texture_key, &transition, start_time);
            }
            let background_sync_due = had_pending_background_change
                || background_changed
                || video_mode_changed
                || background_worker_pending;
            if background_sync_due && !background_backend_ready {
                gs.presentation.background_mut().background_path_dirty = true;
            }
            (
                (background_sync_due && background_backend_ready).then(|| {
                    let backgrounds = gs.song_backgrounds();
                    BgVideoTiming {
                        current_sec: deadsync_core::song_time::song_time_ns_to_seconds(
                            gs.current_music_time_ns(),
                        ),
                        start_sec: backgrounds
                            .video_start_second(gs.presentation.background().current_background_path.as_deref()),
                        rate: backgrounds.active_change().map_or(1.0, |change| change.rate),
                    }
                }),
                foreground_videos_changed,
                had_pending_background_change || background_changed || video_mode_changed,
            )
        };
        if banner_ownership_changed {
            self.gameplay_banner_sync_key = None;
        }

        let gs = match self.state.screens.current_screen {
            CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_ref(),
            CurrentScreen::Practice => self
                .state
                .screens
                .practice_state
                .as_ref()
                .map(|state| &state.gameplay),
            _ => None,
        };
        let next_key = match (bg_video_timing, gs, self.backend.as_mut()) {
            (Some(timing), Some(gs), Some(backend)) => self.dynamic_media.sync_gameplay_background(
                &mut self.asset_manager,
                backend,
                gs.presentation.background().current_background_path.as_deref(),
                gs.presentation.background().current_background_key.as_deref(),
                show_video_backgrounds,
                timing,
            ),
            _ => None,
        };
        if let Some(key) = next_key {
            let key = Arc::<str>::from(key);
            match self.state.screens.current_screen {
                CurrentScreen::Gameplay => {
                    if let Some(gs) = self.state.screens.gameplay_state.as_mut() {
                        gs.presentation.background_mut().background_texture_key = key;
                    }
                }
                CurrentScreen::Practice => {
                    if let Some(ps) = self.state.screens.practice_state.as_mut() {
                        ps.gameplay.presentation.background_mut().background_texture_key = key;
                    }
                }
                _ => {}
            }
        }
        if foreground_videos_changed {
            let gs = match self.state.screens.current_screen {
                CurrentScreen::Gameplay => self.state.screens.gameplay_state.as_ref(),
                CurrentScreen::Practice => self
                    .state
                    .screens
                    .practice_state
                    .as_ref()
                    .map(|state| &state.gameplay),
                _ => None,
            };
            let Some(gs) = gs else {
                return;
            };
            let Some(backend) = self.backend.as_mut() else {
                return;
            };
            self.dynamic_media.sync_active_song_lua_videos(
                &mut self.asset_manager,
                backend,
                gs.stage.song_media.video_paths(),
            );
        }
    }

    pub(super) fn sync_theme_background_video(
        &mut self,
        ui_time_sec: f32,
        path: Option<&'static str>,
        enabled: bool,
    ) {
        if matches!(
            self.state.screens.current_screen,
            CurrentScreen::Gameplay | CurrentScreen::Practice
        ) || (self.state.screens.current_screen == CurrentScreen::Init
            && self.state.screens.attract.is_some())
        {
            return;
        }

        let Some(backend) = self.backend.as_mut() else {
            if let Some(overlays) = self.theme_overlays {
                (overlays.set_background_video_key)(None);
            }
            return;
        };
        let menu_movie = (self.state.screens.current_screen == CurrentScreen::Menu)
            .then(|| self.state.screens.menu_state.background_movie())
            .flatten();
        let movie = if enabled {
            menu_movie.or_else(|| path.map(|path| MenuBackgroundMovie { path, rate: 1.0 }))
        } else {
            None
        };
        self.dynamic_media.sync_ui_background(
            &mut self.asset_manager,
            backend,
            movie,
            ui_time_sec,
        );
        if let Some(overlays) = self.theme_overlays {
            let srpg_key = if menu_movie.is_none() {
                self.dynamic_media.ui_background_key().cloned()
            } else {
                None
            };
            (overlays.set_background_video_key)(srpg_key);
        }
    }

    pub(super) fn append_gameplay_offset_prompt_actors(&self, actors: &mut Vec<Actor>) {
        if self.state.screens.current_screen != CurrentScreen::Gameplay
            || self.state.gameplay_offset_save_prompt.is_none()
        {
            return;
        }
        let Some(gs) = self.state.screens.gameplay_state.as_ref() else {
            return;
        };
        let snapshot = gameplay_offset_snapshot(gs);
        if !gameplay_offset_saveable_changed(snapshot) {
            return;
        }
        let active_choice = self
            .state
            .gameplay_offset_save_prompt
            .as_ref()
            .map_or(0, |prompt| prompt.active_choice)
            .min(1);
        let title = gs.song().display_full_title(false);
        let prompt_text = gameplay_offset_prompt_text(title.as_str(), snapshot);
        if prompt_text.is_empty() {
            return;
        }

        let w = space::screen_width();
        let h = space::screen_height();
        let cx = w * 0.5;
        let cy = h * 0.5;
        let answer_y = cy + 120.0;
        let choice_yes_x = cx - 100.0;
        let choice_no_x = cx + 100.0;
        let cursor_x = [choice_yes_x, choice_no_x][active_choice as usize];
        let cursor_color = (self.theme_palette.accent_rgba)(gs.active_color_index());

        actors.push(deadlib_present::__act_from_builder!(
            (align(0.0, 0.0):
            xy(0.0, 0.0):
            zoomto(w, h):
            diffuse(0.0, 0.0, 0.0, 0.9):
            z(GAMEPLAY_OFFSET_PROMPT_Z_BACKDROP))
            deadsync_assets::present_dsl::SpriteBuilder::solid()
        ));
        actors.push(deadlib_present::__act_from_builder!(
            (align(0.5, 0.5):
            xy(cursor_x, answer_y):
            setsize(145.0, 40.0):
            diffuse(cursor_color[0], cursor_color[1], cursor_color[2], 1.0):
            z(GAMEPLAY_OFFSET_PROMPT_Z_CURSOR))
            deadsync_assets::present_dsl::SpriteBuilder::solid()
        ));
        actors.push(deadlib_present::__act_from_builder!(
            (align(0.5, 0.5):
            xy(cx, cy - 60.0):
            font("miso"):
            zoom(0.95):
            maxwidth(w - 100.0):
            settext(prompt_text):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(GAMEPLAY_OFFSET_PROMPT_Z_TEXT):
            horizalign(center))
            deadsync_assets::present_dsl::TextBuilder::new()
        ));
        actors.push(deadlib_present::__act_from_builder!(
            (align(0.5, 0.5):
            xy(choice_yes_x, answer_y):
            font("wendy"):
            zoom(0.72):
            settext("YES"):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(GAMEPLAY_OFFSET_PROMPT_Z_TEXT):
            horizalign(center))
            deadsync_assets::present_dsl::TextBuilder::new()
        ));
        actors.push(deadlib_present::__act_from_builder!(
            (align(0.5, 0.5):
            xy(choice_no_x, answer_y):
            font("wendy"):
            zoom(0.72):
            settext("NO"):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(GAMEPLAY_OFFSET_PROMPT_Z_TEXT):
            horizalign(center))
            deadsync_assets::present_dsl::TextBuilder::new()
        ));
    }

    pub(super) fn get_current_actors(
        &mut self,
        arrow_effect_time_s: f64,
        policy: FramePolicy,
    ) -> (
        Vec<Actor>,
        [f32; 4],
        Option<deadsync_song_lua::playback::GameplayActorSegments>,
    ) {
        const CLEAR: [f32; 4] = [0.03, 0.03, 0.03, 1.0];
        let screen_alpha_multiplier = if self.state.screens.current_screen == CurrentScreen::Menu {
            1.0
        } else {
            (self.state.screens.transitions.screen_alpha)(
                self.state.screens.current_screen,
                &self.state.shell.transition,
            )
        };

        let mut actors = std::mem::take(&mut self.actor_scratch);
        actors.clear();
        let mut gameplay_segments = None;

        if let Some((visit, presenter)) = self
            .pending_gameplay_init
            .as_ref()
            .and_then(|pending| pending.stage_card.as_ref())
            .zip(self.state.screens.stage_card.as_ref())
        {
            presenter.push_actors(&mut actors, visit.view(Instant::now()));
            return (actors, CLEAR, None);
        }

        if let Some(loading) = self.song_lua_loading() {
            let session = &self.state.session;
            self.state.screens.stage_presentation.push_loading(
                &mut actors,
                deadsync_theme::stage::StageLoadingView {
                    title: &loading.title,
                    stage_number: session.active_stage_number(),
                    course: session.course_run.is_some(),
                    color_index: loading.color_index,
                    elapsed: loading.presentation_elapsed(),
                    progress: loading.progress.fraction(),
                },
            );
            return (actors, CLEAR, None);
        }

        match self.state.screens.current_screen {
            CurrentScreen::Menu => {
                self.sync_main_menu_runtime_view();
                let update_tag = deadsync_updater::state::available_tag();
                self.state.screens.menu_state.push_actors(
                    &mut actors,
                    MainMenuFrame {
                        update_banner_tag: update_tag.as_deref(),
                        background_key: self.dynamic_media.ui_background_key(),
                        alpha_multiplier: screen_alpha_multiplier,
                        transition: &self.state.shell.transition,
                        visual_policy: (),
                    },
                );
            }
            CurrentScreen::Gameplay => {
                let stage_covered = self.state.screens.gameplay_outro.as_ref().is_some_and(|outro| {
                    matches!(self.state.shell.transition,
                        TransitionState::FadingOut { elapsed, .. } if outro.covers_stage(elapsed))
                });
                if !stage_covered && let Some(gs) = &mut self.state.screens.gameplay_state {
                    gs.presentation.refresh_frame(&mut gs.stage, &self.frame_config);
                    let smx_overlay_alpha = (self.gameplay_presentation.smx_overlay_alpha)(
                        gs.presentation.hide_song_intro(),
                        &self.state.shell.transition,
                    );
                    let hud_motion = if gs.presentation.has_hud() {
                        self.state.screens.stage_presentation.gameplay_motion(
                            screen_nav::stage_motion_view(
                                gs,
                                &self.state.shell.transition,
                                self.state.session.gameplay_restart_count > 0,
                            ),
                        )
                    } else {
                        Default::default()
                    };
                    gameplay_segments = Some(crate::gameplay_runtime::push_actors(
                        &mut actors,
                        gs,
                        &self.asset_manager,
                        GameplayRenderView {
                            hud_motion,
                            smx_overlay_alpha,
                            ..Default::default()
                        },
                        arrow_effect_time_s,
                        (),
                    ));
                }
            }
            CurrentScreen::Practice => {
                if let Some(ps) = &mut self.state.screens.practice_state {
                    ps.gameplay.presentation.refresh_frame(&mut ps.gameplay.stage, &self.frame_config);
                    gameplay_segments = Some(crate::gameplay_runtime::push_practice_actors(
                        &mut actors,
                        ps,
                        &self.asset_manager,
                        arrow_effect_time_s,
                        (),
                    ));
                }
            }
            CurrentScreen::Options => {
                let change = self.updater_view.refresh();
                self.state.screens.options_state.sync_updater_panels(
                    self.updater_view.view(),
                    change.update,
                    change.ffmpeg,
                    change.workshop,
                );
                let options_state = &self.state.screens.options_state;
                if let Some(presentation) = &mut self.state.screens.system_options_presentation {
                    use deadsync_theme::views::SystemOptionsPhase;

                    let (phase, overlay_alpha) = match self.state.shell.transition {
                        TransitionState::Idle => (SystemOptionsPhase::Steady, 1.0),
                        TransitionState::ActorsFadeIn { elapsed, duration }
                        | TransitionState::FadingIn { elapsed, duration } => (
                            SystemOptionsPhase::Entering(elapsed),
                            (elapsed / duration).clamp(0.0, 1.0),
                        ),
                        TransitionState::ActorsFadeOut { elapsed, duration, .. }
                        | TransitionState::FadingOut { elapsed, duration, .. } => (
                            SystemOptionsPhase::Leaving(elapsed),
                            1.0 - (elapsed / duration).clamp(0.0, 1.0),
                        ),
                    };
                    presentation.with_renderer(
                        phase,
                        arrow_effect_time_s,
                        &self.asset_manager,
                        &mut |renderer| {
                            options_state.push_actors(
                                &mut actors,
                                &self.asset_manager,
                                overlay_alpha,
                                Some(renderer),
                            );
                        },
                    );
                } else {
                    options_state.push_actors(
                        &mut actors,
                        &self.asset_manager,
                        screen_alpha_multiplier,
                        None,
                    );
                }
            }
            CurrentScreen::ContentBrowser => self
                .state
                .screens
                .content_browser_state
                .push_actors(&mut actors, &self.asset_manager),
            CurrentScreen::Credits => self.state.screens.credits_state.push_actors(&mut actors),
            CurrentScreen::ManageLocalProfiles => self
                .state
                .screens
                .manage_local_profiles_state
                .push_actors(&mut actors, &self.asset_manager, screen_alpha_multiplier),
            CurrentScreen::Mappings => self.state.screens.mappings_state.push_actors(
                &mut actors,
                &self.asset_manager,
                screen_alpha_multiplier,
            ),
            CurrentScreen::Input => self
                .state
                .screens
                .input_state
                .push_actors(&mut actors, policy.game_flag),
            CurrentScreen::ConfigurePads => {
                self.state.screens.pad_config_state.push_actors(&mut actors);
            }
            CurrentScreen::TestLights => self.state.screens.test_lights_state.push_actors(
                &mut actors,
                lights_test_view(self.lights.state_snapshot(), self.lights.mode()),
                screen_alpha_multiplier,
            ),
            CurrentScreen::OverscanAdjustment => self
                .state
                .screens
                .overscan_adjustment_state
                .push_actors(&mut actors, screen_alpha_multiplier),
            CurrentScreen::SmxAssignPads => self
                .state
                .screens
                .smx_assign_state
                .push_actors(&mut actors, screen_alpha_multiplier),
            CurrentScreen::PlayerOptions => {
                if let Some(pos) = &mut self.state.screens.player_options_state {
                    pos.push_actors(
                        &mut actors,
                        &self.asset_manager,
                        arrow_effect_time_s,
                        &self.state.shell.transition,
                    );
                }
            }
            CurrentScreen::SelectProfile => {
                let state = &self.state.screens.select_profile_state;
                if let Some(selection) = &self.state.screens.selection_presentation {
                    state.with_view(screen_alpha_multiplier, |view| {
                        selection.profile_picker()(&mut actors, view, false);
                    });
                } else {
                    state.push_actors(&mut actors, &self.asset_manager, screen_alpha_multiplier);
                }
            }
            CurrentScreen::SelectColor => self
                .state
                .screens
                .select_color()
                .push_actors(&mut actors, screen_alpha_multiplier),
            CurrentScreen::ArrowCloudLogin => self
                .state
                .screens
                .arrowcloud_login_state
                .push_actors(&mut actors, screen_alpha_multiplier),
            CurrentScreen::GrooveStatsLogin => self
                .state
                .screens
                .groovestats_login_state
                .push_actors(&mut actors, screen_alpha_multiplier),
            CurrentScreen::SelectStyle => {
                let screens = &mut self.state.screens;
                if let Some(selection) = &mut screens.selection_presentation {
                    screens.select_style_state.with_view(|view| {
                        selection.push_play_selection(&mut actors, view, arrow_effect_time_s);
                    });
                } else {
                    screens.select_style_state.push_actors(&mut actors);
                }
            }
            CurrentScreen::SelectPlayMode => {
                let screens = &mut self.state.screens;
                if let Some(selection) = &mut screens.selection_presentation {
                    screens.select_play_mode_state.with_view(|view| {
                        selection.push_play_selection(&mut actors, view, arrow_effect_time_s);
                    });
                } else {
                    screens
                        .select_play_mode_state
                        .push_actors(&mut actors, &self.asset_manager);
                }
            }
            CurrentScreen::ProfileLoad => {
                let state = &self.state.screens.profile_load_state;
                if let Some(selection) = &self.state.screens.selection_presentation {
                    selection.push_profile_load(
                        &mut actors,
                        &self.loading_label,
                        state.elapsed_seconds(),
                    );
                } else {
                    state.push_actors(&mut actors);
                }
            }
            CurrentScreen::SelectMusic => {
                let state = &self.state.screens.select_music_state;
                let stage_number = self.state.session.played_stages.len() + 1;
                if let Some(selection) = self.state.screens.wheel(CurrentScreen::SelectMusic) {
                    let loaded_banner = self.dynamic_media.loaded_banner_key()
                        .filter(|_| policy.show_select_music_banners);
                    let view = state.select_music_view(stage_number, loaded_banner);
                    selection.push_music(
                        &mut actors,
                        view,
                        self.wheel_media_frame(policy.show_select_music_banners),
                    );
                    state.push_overlays(
                        &mut actors,
                        &self.asset_manager,
                        false,
                        self.state.screens.selection_presentation.as_deref()
                            .map(|selection| selection.profile_picker()),
                    );
                } else {
                    state.push_actors(&mut actors, &self.asset_manager, stage_number);
                }
            }
            CurrentScreen::SelectCourse => {
                let state = &self.state.screens.select_course_state;
                if let Some(selection) = &self.state.screens.selection_presentation {
                    let loaded_banner = self.dynamic_media.loaded_banner_key()
                        .filter(|_| policy.show_select_music_banners);
                    let view = state.select_course_view(loaded_banner);
                    selection.push_course(
                        &mut actors,
                        view,
                        self.wheel_media_frame(policy.show_select_music_banners),
                    );
                    state.push_exit_prompt(&mut actors);
                } else {
                    state.push_actors(&mut actors, &self.asset_manager);
                }
            }
            CurrentScreen::Sandbox => self.state.screens.sandbox_state.push_actors(&mut actors),
            CurrentScreen::Init => {
                let screens = &mut self.state.screens;
                if screens.startup_load.is_loading() {
                    screens.startup_screen.push_loading(
                        &mut actors,
                        screens.startup_load.view(),
                        &self.frame_config,
                    );
                } else if let Some(intro) = &mut screens.attract {
                    if let Some(demo) = intro.demo.as_mut() {
                        let music_time = demo.stage.current_music_time_display();
                        intro.timeline.push_demo_underlay(&mut actors, music_time);
                        demo.stage.presentation.refresh_frame(&mut demo.stage.stage, &self.frame_config);
                        gameplay_segments = Some(crate::gameplay_runtime::push_actors(
                            &mut actors,
                            &mut demo.stage,
                            &self.asset_manager,
                            GameplayRenderView {
                                hide_gameplay_hud: demo.request.hide_gameplay_hud,
                                ..Default::default()
                            },
                            arrow_effect_time_s,
                            (),
                        ));
                        intro.timeline.push_demo_overlay(&mut actors, music_time);
                    } else {
                        intro.timeline.push_actors(&mut actors, intro.video_key.as_ref());
                    }
                } else {
                    screens.startup_screen.push_intro(&mut actors, &self.frame_config);
                }
            }
            CurrentScreen::Evaluation => {
                let screens = &mut self.state.screens;
                let departure_elapsed = match self.state.shell.transition {
                    TransitionState::FadingOut { elapsed, .. }
                        if screens.evaluation_departure.is_some() => Some(elapsed),
                    _ => None,
                };
                let overview = screens.evaluation_overview.as_ref().and_then(|page| {
                    let frame = screens.evaluation_state.capture_view();
                    (frame.overview || departure_elapsed.is_some()).then_some((page, frame.elapsed))
                });
                if let Some((page, elapsed)) = overview
                    && let Some(presentation) = screens.stage_presentation.evaluation_overview()
                {
                    presentation.push_overview(
                        &mut actors,
                        &self.asset_manager,
                        page.view(
                            &self.asset_manager,
                            self.evaluation_policy.translated_titles(),
                            elapsed,
                            departure_elapsed,
                        ),
                    );
                    screens
                        .evaluation_state
                        .push_overlays(&mut actors, &self.asset_manager);
                } else {
                    screens
                        .evaluation_state
                        .push_actors(&mut actors, &self.asset_manager);
                }
            }
            screen @ (CurrentScreen::EvaluationSummary
            | CurrentScreen::Initials
            | CurrentScreen::GameOver)
                if self.state.screens.session_end.is_some() =>
            {
                self.state.screens.session_end.as_ref().unwrap().push(
                    screen,
                    &mut actors,
                    &self.asset_manager,
                    &self.state.shell.transition,
                );
            }
            CurrentScreen::EvaluationSummary => {
                if let Some(post_song) = self.state.screens.post_song.as_mut() {
                    let stages = PostSelectStageView::new(
                        &self.state.session.played_stages,
                        &self.post_select_stage_indices,
                    );
                    post_song.evaluation_summary.sync_stage_rows(stages);
                    post_song.evaluation_summary.push_actors(
                        &mut actors,
                        stages,
                        &self.asset_manager,
                    );
                }
            }
            CurrentScreen::Initials => {
                if let Some(post_song) = self.state.screens.post_song.as_mut() {
                    let stages = PostSelectStageView::new(
                        &self.state.session.played_stages,
                        &self.post_select_stage_indices,
                    );
                    post_song.initials.sync_stage_texts(stages);
                    post_song
                        .initials
                        .push_actors(&mut actors, &self.asset_manager);
                }
            }
            CurrentScreen::GameOver => {
                if let Some(post_song) = self.state.screens.post_song.as_mut() {
                    post_song
                        .gameover
                        .sync_text(&self.state.session.played_stages);
                    post_song
                        .gameover
                        .push_actors(&mut actors, &self.asset_manager);
                }
            }
        }

        if self.frame_config.twitch.enabled {
            let screen = self.state.screens.current_screen;
            let sides = self.overlay_sides(screen);
            let (entries, revision) = self.twitch.snapshot();
            self.twitch_chat.push_chat(
                &mut actors,
                &self.asset_manager,
                deadsync_theme::views::TwitchChatView {
                    screen,
                    gameplay: self.state.screens.gameplay_state.as_ref().and_then(|state| {
                        state.presentation.chat_layout(&state.stage, &state.lobby_session)
                    }),
                    tournament: self.frame_config.tournament.enabled,
                    sides,
                    entries,
                    revision,
                    options: self.frame_config.twitch,
                },
            );
        }

        if self.state.shell.overlay_mode.shows_fps() {
            crate::overlays::stats_overlay::push(
                &mut actors,
                self.backend_type,
                self.state.shell.last_fps,
                self.state.shell.last_vpf,
                self.stats_overlay_timing(),
            );
            if self.state.shell.overlay_mode.shows_stutter() {
                let now_seconds = Instant::now()
                    .duration_since(self.state.shell.start_time)
                    .as_secs_f32();
                let stutters = self.state.shell.stutter_samples.visible(now_seconds);
                crate::overlays::stats_overlay::push_stutter(&mut actors, &stutters);
            }
        }

        if let (Some(arena), Some(overlays)) = (&self.arena, self.theme_overlays) {
            arena.draw(
                &mut actors,
                self.state.screens.current_screen,
                &self.state.screens.select_music_state,
                overlays.hard_tech_arena,
            );
        }
        self.push_frame_stats_overlay(&mut actors);

        // Bottom-corner build watermark so videos / screenshots always
        // carry the running version. Default on; user-toggleable via
        // Options, with a separate Left/Right side preference.
        if policy.show_version_overlay {
            crate::overlays::version_overlay::push(
                &mut actors,
                policy.version_overlay_side,
                policy.log_level,
                deadsync_version::current_static(),
                option_env!("DEADSYNC_BUILD_HASH"),
            );
        }

        // Gamepad connection overlay (always on top of screen, but below transitions)
        if let Some(message) = self.state.shell.interaction.shared_message() {
            crate::overlays::gamepad_overlay::push(
                &mut actors,
                crate::overlays::gamepad_overlay::Params {
                    message: Arc::clone(message),
                },
            );
        }
        self.append_gameplay_offset_prompt_actors(&mut actors);

        match &self.state.shell.transition {
            TransitionState::FadingOut { target, elapsed, .. } => {
                if let Some(outro) = self.state.screens.gameplay_outro.as_ref() {
                    outro.push_actors(&mut actors, *elapsed);
                } else if let Some(exit) = self.state.screens.evaluation_departure.as_ref() {
                    (exit.push_overlay)(&mut actors, *elapsed);
                } else {
                    let (out_actors, _) =
                        self.get_out_transition_for_route(self.state.screens.current_screen, *target);
                    actors.extend(out_actors);
                }
            }
            TransitionState::FadingIn { .. } => {
                let (in_actors, _) =
                    self.get_in_transition_for_screen(self.state.screens.current_screen);
                actors.extend(in_actors);
            }
            _ => {}
        }

        if self.state.screens.current_screen == CurrentScreen::Menu {
            self.state.screens.menu_state.push_exit_overlay(
                &mut actors,
                &self.state.shell.transition,
            );
        }

        let now = Instant::now();
        self.push_request_toast_actors(&mut actors, now);
        self.append_screenshot_overlay_actors(&mut actors, now);

        (actors, CLEAR, gameplay_segments)
    }

    /// Joined sides for the chat and request overlays, read once per screen.
    pub(super) fn overlay_sides(&mut self, screen: CurrentScreen) -> [bool; MAX_PLAYERS] {
        match self.twitch_chat_sides {
            Some((previous, sides)) if previous == screen => sides,
            _ => {
                let session = profile::get_session_snapshot();
                let sides = [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2]
                    .map(|side| session.side_joined(side));
                self.twitch_chat_sides = Some((screen, sides));
                sides
            }
        }
    }

    pub(super) fn push_frame_stats_overlay(&mut self, actors: &mut Vec<Actor>) {
        if !self.state.shell.frame_stats.enabled() {
            return;
        }

        // Target frame time for the graph reference lines: the monitor refresh period if
        // known, else the configured max-FPS cap. The controller falls back to its average.
        let refresh_ns = self.state.shell.last_present_stats.refresh_ns;
        let target_frame_us = frame_stats_target_us(
            refresh_ns,
            self.state
                .shell
                .background_frame_interval(self.state.screens.current_screen),
        );

        let in_gameplay = self.state.screens.current_screen == CurrentScreen::Gameplay;
        let display_clock = self
            .state
            .screens
            .gameplay_state
            .as_ref()
            .map(|gs| gs.display_clock_health())
            .unwrap_or_default();

        let audio = deadsync_audio_stream::get_output_timing_snapshot();
        let raw_callback_gap_ms =
            deadsync_audio_stream::timing_diag_last_callback_gap_ns() as f32 / 1_000_000.0;
        let fps = self.state.shell.last_fps;
        let Some(view) = self
            .state
            .shell
            .frame_stats
            .view(target_frame_us, raw_callback_gap_ms)
        else {
            return;
        };
        let summary = frame_stats_summary(
            view.metrics,
            FrameStatsSummaryContext {
                fps,
                display_error_seconds: display_clock.error_seconds,
                display_catching_up: display_clock.catching_up,
                in_gameplay,
                audio,
            },
        );
        let screen_w = deadlib_present::space::screen_width();
        let screen_h = deadlib_present::space::screen_height();
        // Always render the full overlay, including 2 players — the panel is narrow enough
        // (~half-screen) to sit in a corner or the bottom-center seam without covering either
        // notefield, so there's no need to drop to the stripped compact layout.
        crate::overlays::frame_stats_overlay::push(
            actors,
            view.samples,
            summary,
            view.anchor,
            false,
            view.style,
            [screen_w, screen_h],
        );
    }

}
