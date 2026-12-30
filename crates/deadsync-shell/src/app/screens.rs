use super::*;

/// Active screen data bundle.
pub struct ScreensState {
    pub(super) current_screen: CurrentScreen,
    pub(super) session_screen_support: deadsync_core::session_flow::SessionNavigationPolicy,
    pub(super) menu_state: crate::title_menu::InstalledMenu,
    pub(super) gameplay_state: Option<GameplayState>,
    pub(super) gameplay_outro: Option<Box<dyn deadsync_theme::stage::StageOutroPresentation<Actor>>>,
    pub(super) evaluation_departure: Option<deadsync_theme::stage::EvaluationDeparture<Actor>>,
    pub(super) stage_presentation: Box<dyn deadsync_theme::stage::StagePresentation<Actor>>,
    pub(super) stage_card: Option<Box<dyn deadsync_theme::stage::StageCardPresentation<Actor>>>,
    pub(super) session_end: Option<crate::post_game::SessionEndRuntime>,
    pub(super) practice_state: Option<PracticeState>,
    pub(super) gameplay_score_cursor: crate::gameplay_runtime::ScoreRuntimeCursor,
    pub(super) gameplay_telemetry: crate::gameplay_runtime::GameplayTelemetryCursor,
    pub(super) options_mount: OptionsMount,
    pub(super) options_state: InstalledOptions,
    pub(super) system_options_presentation: Option<Box<dyn deadsync_theme::system_options::SystemOptionsPresentation<Actor>>>,
    pub(super) service_screens_mount: ServiceScreensMount,
    pub(super) content_browser_state: InstalledContentBrowser,
    pub(super) credits_state: InstalledCredits,
    pub(super) manage_local_profiles_state: InstalledManageLocalProfiles,
    pub(super) mappings_state: InstalledMappings,
    pub(super) input_state: InstalledTestInput,
    pub(super) pad_config_state: InstalledPadConfig,
    pub(super) test_lights_state: InstalledTestLights,
    pub(super) overscan_adjustment_state: InstalledOverscanAdjustment,
    pub(super) smx_assign_state: InstalledSmxAssign,
    /// Latched while a same-jumper SMX conflict is being auto-prompted, so the
    /// assignment screen is only opened once per conflict episode (cleared when
    /// the conflict resolves). See `App::maybe_autoprompt_smx_assign`.
    pub(super) smx_autoprompt_latched: bool,
    pub(super) smx_options_light_preview: deadsync_smx::OptionsLightPreview,
    pub(super) smx_po_light_preview: deadsync_smx::PlayerOptionsLightPreview,
    pub(super) player_options_state: Option<crate::player_options::PlayerOptionsState>,
    pub(super) player_options_editor: PlayerOptionsEditorMount,
    pub(super) player_options_layout: Option<PlayerOptionsLayoutFactory>,
    pub(super) startup_load: StartupLoad,
    pub(super) startup_screen: Box<StartupScreen>,
    pub(super) transitions: ScreenTransitionMount,
    pub(super) attract: Option<attract_demo::AttractRuntime>,
    pub(super) profile_picker_factory: ProfilePickerFactory,
    pub(super) select_profile_state: InstalledProfilePicker,
    pub(super) selection_flow_mount: SelectionFlowMount,
    pub(super) select_color_state: Option<InstalledSelectColor>,
    pub(super) arrowcloud_login_state: InstalledArrowCloudLogin,
    pub(super) groovestats_login_state: InstalledGrooveStatsLogin,
    pub(super) select_style_state: InstalledSelectStyle,
    pub(super) select_play_mode_state: InstalledSelectPlayMode,
    pub(super) selection_presentation: Option<Box<dyn deadsync_theme::selection::SelectionPresentation<Actor>>>,
    pub(super) music_wheel: Option<Box<dyn deadsync_theme::selection::MusicWheelPresentation<Actor>>>,
    pub(super) profile_load_state: InstalledProfileLoad,
    pub(super) select_music_mount: SelectMusicMount,
    pub(super) select_music_state: InstalledSelectMusic,
    pub(super) stage_launch: StageLaunch<StageSelection>,
    pub(super) select_course_mount: SelectCourseMount,
    pub(super) select_course_state: InstalledSelectCourse,
    pub(super) sandbox_state: InstalledSandbox,
    pub(super) evaluation_mount: EvaluationMount,
    pub(super) evaluation_state: EvaluationState,
    pub(super) evaluation_overview: Option<evaluation_views::ResultOverview>,
    pub(super) evaluation_origin: EvaluationOrigin,
    pub(super) evaluation_stage: Option<EvaluationStage>,
    pub(super) evaluation_capture: EvaluationCapture,
    pub(super) course_evaluation: evaluation_views::CourseEvaluationPages,
    pub(super) post_song: Option<PostSongScreens>,
}

pub(super) struct PostSongScreens {
    pub(super) mount: PostSongMount,
    pub(super) evaluation_summary: InstalledEvaluationSummary,
    pub(super) initials: InstalledInitials,
    pub(super) gameover: InstalledGameOver,
}


impl ScreensState {
    pub(super) fn select_color(&self) -> &InstalledSelectColor {
        self.select_color_state.as_ref().expect("Select Color is mounted")
    }

    pub(super) fn select_color_mut(&mut self) -> &mut InstalledSelectColor {
        self.select_color_state.as_mut().expect("Select Color is mounted")
    }

    pub(super) fn advance_session_end_entry(&mut self, delta: f32) {
        if matches!(
            self.current_screen,
            CurrentScreen::EvaluationSummary | CurrentScreen::Initials | CurrentScreen::GameOver
        )
            && let Some(ending) = self.session_end.as_mut()
        {
            ending.advance_entry(self.current_screen, delta);
        }
    }

    pub(super) fn wheel(
        &self,
        screen: CurrentScreen,
    ) -> Option<&dyn deadsync_theme::selection::MusicWheelPresentation<Actor>> {
        if screen == CurrentScreen::SelectMusic
            && let Some(wheel) = self.music_wheel.as_deref()
        {
            return Some(wheel);
        }
        self.selection_presentation.as_deref().map(|selection| {
            selection as &dyn deadsync_theme::selection::MusicWheelPresentation<Actor>
        })
    }

    pub(super) fn wheel_mut(
        &mut self,
        screen: CurrentScreen,
    ) -> Option<&mut dyn deadsync_theme::selection::MusicWheelPresentation<Actor>> {
        if screen == CurrentScreen::SelectMusic
            && let Some(wheel) = self.music_wheel.as_deref_mut()
        {
            return Some(wheel);
        }
        self.selection_presentation.as_deref_mut().map(|selection| {
            selection as &mut dyn deadsync_theme::selection::MusicWheelPresentation<Actor>
        })
    }

    pub(super) fn refresh_visual_policies(&mut self, config: &config::app_config::Config) {
        self.menu_state.refresh_visual_policy(config);
        self.select_profile_state.refresh_visual_policy(config);
        if let Some(pos) = self.player_options_state.as_mut() {
            pos.refresh_visual_policy(config);
        }
        self.evaluation_state.refresh_visual_policy(config);
        self.select_style_state.refresh_visual_policy(config);
        self.select_play_mode_state.refresh_visual_policy(config);
        if let Some(color) = self.select_color_state.as_mut() {
            color.refresh_visual_policy(config);
        }
        self.profile_load_state.refresh_visual_policy(config);
        if let Some(post_song) = self.post_song.as_mut() {
            post_song.evaluation_summary.refresh_visual_policy(config);
            post_song.initials.refresh_visual_policy(config);
            post_song.gameover.refresh_visual_policy(config);
        }
        self.content_browser_state.refresh_visual_policy(config);
        self.credits_state.refresh_visual_policy(config);
        self.manage_local_profiles_state
            .refresh_visual_policy(config);
        self.mappings_state.refresh_visual_policy(config);
        self.input_state.refresh_visual_policy(config);
        self.pad_config_state.refresh_visual_policy(config);
        self.test_lights_state.refresh_visual_policy(config);
        self.overscan_adjustment_state.refresh_visual_policy(config);
        self.smx_assign_state.refresh_visual_policy(config);
        self.arrowcloud_login_state.refresh_visual_policy(config);
        self.groovestats_login_state.refresh_visual_policy(config);
        self.sandbox_state.refresh_visual_policy(config);
        self.options_state.refresh_visual_policy(config);
        self.select_music_state.refresh_visual_policy(config);
        self.select_course_state.refresh_visual_policy(config);
    }

    pub(super) fn new(
        dirs: &AppDirs,
        cfg: &config::app_config::Config,
        color_index: i32,
        preferred_difficulty_index: usize,
        dedicated_three_key_nav: bool,
        audio_options: AudioOptionsView,
        bookkeeping: crate::coin::Bookkeeping,
        language: &deadsync_assets::language::LanguageBundle,
        mount: ThemeMount,
    ) -> Self {
        let judgment_preset = mount.palette.judgment_preset;
        let menu_state = (mount.title)(color_index, cfg);
        let profile_picker_factory = mount.profile_picker;
        let selection_flow_mount = mount.selection_flow;
        let select_course_mount = mount.select_course;
        let select_music_mount = mount.select_music;
        let player_options_editor = mount.player_options_editor;
        let evaluation_mount = mount.evaluation;
        let post_song_mount = mount.post_song;
        let service_screens_mount = mount.service_screens;
        let options_mount = mount.options;
        let pad_config_mount = mount.pad_config;
        let content_browser_mount = mount.content_browser;

        let select_profile_state = (profile_picker_factory)(
            crate::local_profiles::picker_view(),
            ProfilePickerContext {
                color_index,
                joined: None,
                fast_switch: false,
            },
            cfg,
            language,
        );

        let select_flow_view = crate::select_flow::runtime_view();
        let select_color_state = mount
            .session_screen_support
            .show_select_color
            .then_some(selection_flow_mount.init_color)
            .flatten()
            .map(|init_color| {
                let mut view = select_flow_view.clone();
                view.color_index = color_index;
                init_color(view, cfg)
            });

        let arrowcloud_login_state =
            (service_screens_mount.init_arrowcloud_login)(color_index, dedicated_three_key_nav, cfg);

        let groovestats_login_state = (service_screens_mount.init_groovestats_login)(
            color_index,
            dedicated_three_key_nav,
            cfg,
        );

        let mut select_music_state = (select_music_mount.init_placeholder)(cfg);
        select_music_state.set_color_index(color_index);
        select_music_state.set_step_slot(0, preferred_difficulty_index, preferred_difficulty_index);

        let mut select_course_state =
            crate::profile_load::prepare_course_screen(select_course_mount, cfg);
        select_course_state.set_color_index(color_index);

        let mut select_style_state =
            (selection_flow_mount.init_style)(select_flow_view.clone(), cfg, language);
        select_style_state.set_color_index(color_index);

        let mut select_play_mode_state =
            (selection_flow_mount.init_mode)(select_flow_view, cfg, language);
        select_play_mode_state.set_color_index(color_index);

        let mut profile_load_state = (selection_flow_mount.init_profile_load)(cfg);
        profile_load_state.set_color_index(color_index);

        let system_options_presentation = mount.system_options;
        let options_layout = system_options_presentation
            .as_ref()
            .map_or_else(Default::default, |presentation| presentation.layout());
        let mut options_state = (options_mount.init)(
            options_init_view(
                dirs,
                audio_options,
                bookkeeping,
                options_layout,
                judgment_preset,
            ),
            cfg,
        );
        options_state.set_color_index(color_index);

        let mut content_browser_state = (content_browser_mount.init)(cfg);
        content_browser_state.set_color_index(color_index);
        let mut credits_state = (service_screens_mount.init_credits)(cfg);
        credits_state.set_color_index(color_index);

        let mut manage_local_profiles_state = (service_screens_mount.init_manage_local_profiles)(
            crate::local_profiles::view(),
            cfg,
        );
        manage_local_profiles_state.set_color_index(color_index);

        let mut mappings_state =
            (service_screens_mount.init_mappings)(crate::mappings::runtime_view(), cfg);
        mappings_state.set_color_index(color_index);

        let mut input_state = (service_screens_mount.init_test_input)(cfg);
        input_state.set_color_index(color_index);

        let mut test_lights_state = (service_screens_mount.init_test_lights)(cfg);
        test_lights_state.set_color_index(color_index);

        let mut overscan_adjustment_state = (service_screens_mount.init_overscan_adjustment)(cfg);
        overscan_adjustment_state.set_color_index(color_index);

        let mut smx_assign_state = (service_screens_mount.init_smx_assign)(cfg);
        smx_assign_state.set_color_index(color_index);

        let mut pad_config_state = (pad_config_mount.init)(cfg);
        pad_config_state.set_color_index(color_index);

        let sandbox_state = (service_screens_mount.init_sandbox)(cfg);

        let evaluation_state =
            (evaluation_mount.init)(Default::default(), None, cfg, color_index);

        debug_assert!(
            mount.session_end.is_some() || post_song_mount.is_some(),
            "theme must provide either session_end or post_song",
        );
        let post_song = if mount.session_end.is_none() {
            post_song_mount.map(|mount| {
                let mut evaluation_summary = (mount.init_summary)(None, cfg);
                evaluation_summary.set_color_index(color_index);

                let mut initials = (mount.init_initials)(None, cfg);
                initials.set_color_index(color_index);

                let mut gameover = (mount.init_gameover)(None, cfg);
                gameover.set_color_index(color_index);

                PostSongScreens {
                    mount,
                    evaluation_summary,
                    initials,
                    gameover,
                }
            })
        } else {
            None
        };

        Self {
            current_screen: CurrentScreen::Init,
            menu_state,
            gameplay_state: None,
            practice_state: None,
            gameplay_score_cursor: crate::gameplay_runtime::ScoreRuntimeCursor::default(),
            gameplay_telemetry: crate::gameplay_runtime::GameplayTelemetryCursor::default(),
            options_mount,
            options_state,
            system_options_presentation,
            service_screens_mount,
            content_browser_state,
            credits_state,
            manage_local_profiles_state,
            mappings_state,
            input_state,
            pad_config_state,
            test_lights_state,
            overscan_adjustment_state,
            smx_assign_state,
            smx_autoprompt_latched: false,
            smx_options_light_preview: deadsync_smx::OptionsLightPreview::default(),
            smx_po_light_preview: deadsync_smx::PlayerOptionsLightPreview::default(),
            player_options_state: None,
            player_options_editor,
            player_options_layout: mount.player_options,
            startup_load: StartupLoad::default(),
            startup_screen: (mount.startup)(color_index),
            transitions: mount.transitions,
            attract: mount.attract.map(attract_demo::AttractRuntime::new),
            gameplay_outro: None,
            evaluation_departure: None,
            stage_presentation: mount.stage,
            stage_card: mount.stage_card,
            session_end: mount.session_end.map(crate::post_game::SessionEndRuntime::new),
            session_screen_support: mount.session_screen_support,
            profile_picker_factory,
            select_profile_state,
            selection_flow_mount,
            select_color_state,
            arrowcloud_login_state,
            groovestats_login_state,
            select_style_state,
            select_play_mode_state,
            selection_presentation: mount.selection,
            music_wheel: mount.music_wheel,
            profile_load_state,
            select_music_mount,
            select_music_state,
            stage_launch: StageLaunch::default(),
            select_course_mount,
            select_course_state,
            sandbox_state,
            evaluation_mount,
            evaluation_state,
            evaluation_overview: None,
            evaluation_origin: EvaluationOrigin::Song,
            evaluation_stage: None,
            evaluation_capture: EvaluationCapture::default(),
            course_evaluation: Default::default(),
            post_song,
        }
    }

    pub(super) fn step_idle(
        &mut self,
        delta_time: f32,
        now: Instant,
        session: &SessionState,
        premium_seconds_left: Option<u32>,
        asset_manager: &RenderAssets,
        audio: &mut deadsync_audio_stream::AudioControl,
        gameplay_sfx: &GameplaySfx,
        music_clock: &mut deadsync_audio_stream::MusicClock,
        smx_assignment: Option<&SmxAssignmentView>,
        effects: &mut Vec<ThemeEffect>,
    ) {
        if matches!(
            self.current_screen,
            CurrentScreen::EvaluationSummary | CurrentScreen::Initials | CurrentScreen::GameOver
        )
            && let Some(ending) = self.session_end.as_mut()
        {
            if let Some(effect) = ending.advance(self.current_screen, delta_time) {
                effects.push(effect);
            }
            return;
        }
        let (effect, _) = match self.current_screen {
            CurrentScreen::Gameplay => unreachable!("gameplay has its own frame handoff"),
            CurrentScreen::Practice => {
                if let Some(ps) = self.practice_state.as_mut() {
                    crate::gameplay_runtime::update_practice(
                        ps,
                        delta_time,
                        audio,
                        gameplay_sfx,
                        music_clock,
                        &mut self.gameplay_score_cursor,
                        effects,
                    );
                }
                (None, false)
            }
            CurrentScreen::Init => {
                let effect = if self.startup_load.is_loading() {
                    self.startup_load.complete_if_finished();
                    ThemeEffect::None
                } else if let Some(intro) = self.attract.as_mut() {
                    if intro.timeline.demonstration().is_none() && intro.timeline.advance(delta_time) {
                        ThemeEffect::NavigateNoFade(CurrentScreen::Menu)
                    } else {
                        ThemeEffect::None
                    }
                } else {
                    self.startup_screen.advance_intro(delta_time)
                };
                (Some(effect), false)
            }
            CurrentScreen::Options => {
                self.options_state.update(
                    delta_time,
                    asset_manager,
                    smx_assignment.expect("Options requires the live SMX assignment view"),
                    effects,
                );
                (None, false)
            }
            CurrentScreen::ContentBrowser => {
                self.content_browser_state.update(delta_time);
                (None, false)
            }
            CurrentScreen::Credits => {
                self.credits_state.update(delta_time);
                (None, false)
            }
            CurrentScreen::ManageLocalProfiles => {
                self.manage_local_profiles_state.update(delta_time, effects);
                (None, false)
            }
            CurrentScreen::Mappings => (Some(self.mappings_state.update(delta_time)), false),
            CurrentScreen::Input => (self.input_state.update(delta_time), false),
            CurrentScreen::ConfigurePads => (self.pad_config_state.update(delta_time), false),
            CurrentScreen::TestLights => (self.test_lights_state.update(delta_time), false),
            CurrentScreen::OverscanAdjustment => {
                self.overscan_adjustment_state.update(delta_time);
                (None, false)
            }
            CurrentScreen::SmxAssignPads => {
                self.smx_assign_state.update(
                    delta_time,
                    smx_assignment.expect("SMX assignment requires the live assignment view"),
                    effects,
                );
                (None, false)
            }
            CurrentScreen::PlayerOptions => {
                if let Some(state) = self.player_options_state.as_mut() {
                    state.update(delta_time, asset_manager, effects);
                }
                (None, false)
            }
            CurrentScreen::Sandbox => {
                self.sandbox_state.update(delta_time);
                (None, false)
            }
            CurrentScreen::SelectProfile => {
                self.select_profile_state.update(delta_time);
                (None, false)
            }
            CurrentScreen::SelectColor => {
                self.select_color_mut().update(delta_time);
                (None, false)
            }
            CurrentScreen::ArrowCloudLogin => {
                self.arrowcloud_login_state.update(delta_time, effects);
                (None, false)
            }
            CurrentScreen::GrooveStatsLogin => {
                self.groovestats_login_state.update(delta_time, effects);
                (None, false)
            }
            CurrentScreen::SelectStyle => (self.select_style_state.update(delta_time), false),
            CurrentScreen::SelectPlayMode => {
                (self.select_play_mode_state.update(delta_time), false)
            }
            CurrentScreen::ProfileLoad => (self.profile_load_state.update(delta_time), false),
            CurrentScreen::Evaluation => {
                let (session_elapsed, _) = self.evaluation_state.elapsed_times();
                let session_elapsed = session.session_start_time.map_or(session_elapsed, |start| {
                    now.duration_since(start).as_secs_f32()
                });
                let gameplay_elapsed =
                    stage_stats::total_stage_duration_seconds(&session.played_stages);
                self.evaluation_state
                    .sync_elapsed(session_elapsed, gameplay_elapsed);
                (Some(self.evaluation_state.update(delta_time)), false)
            }
            CurrentScreen::EvaluationSummary => {
                if let Some(post_song) = self.post_song.as_mut() {
                    post_song.evaluation_summary.update(delta_time);
                }
                (None, false)
            }
            CurrentScreen::Initials => {
                if let Some(post_song) = self.post_song.as_mut() {
                    post_song.initials.update(delta_time, effects);
                }
                (None, false)
            }
            CurrentScreen::GameOver => (
                self.post_song
                    .as_mut()
                    .and_then(|post_song| post_song.gameover.update(delta_time)),
                false,
            ),
            CurrentScreen::SelectMusic => {
                let (session_elapsed, _) = self.select_music_state.elapsed_times();
                let session_elapsed = session.session_start_time.map_or(session_elapsed, |start| {
                    now.duration_since(start).as_secs_f32()
                });
                let gameplay_elapsed =
                    stage_stats::total_stage_duration_seconds(&session.played_stages);
                self.select_music_state
                    .sync_elapsed(session_elapsed, gameplay_elapsed);
                self.select_music_state
                    .sync_premium_free_countdown(premium_seconds_left);
                if premium_seconds_left.is_some()
                    && !self.select_music_state.has_selectable_songs()
                {
                    (Some(ThemeEffect::Navigate(CurrentScreen::Menu)), false)
                } else {
                    self.select_music_state.update(
                        delta_time,
                        smx_assignment.expect("Select Music requires the live SMX assignment view"),
                        effects,
                    );
                    (None, false)
                }
            }
            CurrentScreen::SelectCourse => {
                if let Some(start) = session.session_start_time {
                    self.select_course_state
                        .sync_session_elapsed(now.duration_since(start).as_secs_f32());
                }
                self.select_course_state.update(delta_time, effects);
                (None, false)
            }
            CurrentScreen::Menu => (
                Some(self.menu_state.update(delta_time, MainMenuPhase::Active)),
                false,
            ),
        };
        if let Some(effect) = effect {
            effect.append_to(effects);
        }
    }
}

