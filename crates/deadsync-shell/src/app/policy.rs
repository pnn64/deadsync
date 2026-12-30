use super::*;

pub(super) type FrameWorkMask = u16;

/// Compact, generation-built configuration used by the live frame loop.
///
/// The full `Config` remains the canonical persisted snapshot for broad screen
/// view construction. This policy is rebuilt only when that snapshot changes,
/// so gameplay does not copy or repeatedly resolve the full machine config.
#[derive(Clone, Copy)]
pub(super) struct FramePolicy {
    pub(super) smx: SmxFramePolicy,
    pub(super) lights: LightingFramePolicy,
    pub(super) theme_background_video: Option<&'static str>,
    pub(super) game_flag: config::theme::GameFlag,
    pub(super) gameplay_banner_mode: config::theme::GameplayBannerMode,
    pub(super) version_overlay_side: config::theme::VersionOverlaySide,
    pub(super) log_level: config::theme::LogLevel,
    pub(super) auto_screenshot_eval: u8,
    pub(super) machine_enable_heart_rate_monitors: bool,
    pub(super) show_video_backgrounds: bool,
    pub(super) show_select_music_banners: bool,
    pub(super) show_select_music_video_banners: bool,
    pub(super) show_course_individual_scores: bool,
    pub(super) show_version_overlay: bool,
    /// Requestline's alert settings while Requestline and ArrowCloud are both on.
    pub(super) requestline: Option<config::requestline::RequestlineOptions>,
}

impl FramePolicy {
    pub(super) fn from_config(
        config: &config::app_config::Config,
        background_video: Option<fn(&config::app_config::Config, bool) -> Option<&'static str>>,
    ) -> Self {
        Self {
            smx: SmxFramePolicy::from_config(config),
            lights: LightingFramePolicy::from_config(config),
            theme_background_video: background_video
                .and_then(|resolve| resolve(config, config.show_video_backgrounds)),
            game_flag: config.game_flag,
            gameplay_banner_mode: config.gameplay_banner_mode,
            version_overlay_side: config.version_overlay_side,
            log_level: config.log_level,
            auto_screenshot_eval: config.auto_screenshot_eval,
            machine_enable_heart_rate_monitors: config.machine_enable_heart_rate_monitors,
            show_video_backgrounds: config.show_video_backgrounds,
            show_select_music_banners: config.show_select_music_banners,
            show_select_music_video_banners: config.show_select_music_video_banners,
            show_course_individual_scores: config.show_course_individual_scores,
            show_version_overlay: config.show_version_overlay,
            requestline: (config.requestline.enabled && config.enable_arrowcloud)
                .then_some(config.requestline),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct SmxFramePolicy {
    pub(super) default_pad_config: logical_input::devices::SmxPadPreset,
    pub(super) default_light_brightness: u8,
    pub(super) input: bool,
    pub(super) manages_pad_config: bool,
    pub(super) underglow_theme: bool,
    pub(super) underglow_grb: bool,
    pub(super) use_fsrs: bool,
}

impl SmxFramePolicy {
    pub(super) const fn from_config(config: &config::app_config::Config) -> Self {
        Self {
            default_pad_config: config.smx_default_pad_config,
            default_light_brightness: config.smx_default_light_brightness,
            input: config.smx_input,
            manages_pad_config: config.smx_manages_pad_config,
            underglow_theme: config.smx_underglow_theme,
            underglow_grb: config.smx_underglow_grb,
            use_fsrs: config.use_fsrs,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct LightingFramePolicy {
    pub(super) driver: lights::DriverKind,
    pub(super) gameplay_pad_lights: lights::GameplayPadLightMode,
    pub(super) theme_index: i32,
    pub(super) simplify_bass: bool,
    pub(super) smx_input: bool,
    pub(super) smx_panel_lights: bool,
    pub(super) smx_idle_lights_black: bool,
}

impl LightingFramePolicy {
    pub(super) const fn from_config(config: &config::app_config::Config) -> Self {
        Self {
            driver: config.lights_driver,
            gameplay_pad_lights: config.lights_gameplay_pad_lights,
            theme_index: config.theme_color,
            simplify_bass: config.lights_simplify_bass,
            smx_input: config.smx_input,
            smx_panel_lights: config.smx_panel_lights,
            smx_idle_lights_black: config.smx_idle_lights_black,
        }
    }
}

/// The session and both profile stores publish the same revision. Keep their
/// lighting inputs together so a stable frame needs no profile locks or parsing.
pub(super) struct LightingProfiles {
    pub(super) generation: u64,
    pub(super) panels_enabled: bool,
    pub(super) session: profile_data::SessionSnapshot,
    pub(super) background: [config::options::SmxPackName; 2],
    pub(super) judgment: [config::options::SmxPackName; 2],
}

impl LightingProfiles {
    pub(super) fn resolve(
        generation: u64,
        panels_enabled: bool,
        session: profile_data::SessionSnapshot,
        config: &config::app_config::Config,
    ) -> Self {
        let (background, judgment) = if panels_enabled {
            profile::smx_gif_packs(
                config.smx_pad_gifs_pack,
                config.smx_judge_gifs_pack,
                config::options::SmxPackName::parse,
            )
        } else {
            let none = [config::options::SmxPackName::default(); 2];
            (none, none)
        };
        Self {
            generation,
            panels_enabled,
            session,
            background,
            judgment,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MusicWheelDisplayPolicy {
    pub(super) translated_titles: bool,
    pub(super) song_bg_dimmed: bool,
    pub(super) section_bg_dimmed: bool,
}

/// Config-generation policy for Select Course view preparation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SelectCourseFramePolicy {
    pub(super) context: SelectCoursePolicyView,
    pub(super) wheel: MusicWheelDisplayPolicy,
    pub(super) enable_groovestats: bool,
    pub(super) enable_arrowcloud: bool,
    pub(super) auto_populate_gs_scores: bool,
}

impl SelectCourseFramePolicy {
    pub(super) fn from_config(config: &config::app_config::Config) -> Self {
        Self {
            context: crate::profile_load::select_course_policy_view(config),
            wheel: MusicWheelDisplayPolicy::from_config(config),
            enable_groovestats: config.enable_groovestats,
            enable_arrowcloud: config.enable_arrowcloud,
            auto_populate_gs_scores: config.auto_populate_gs_scores,
        }
    }

    pub(super) const fn profile_policy(self) -> (bool, bool, bool) {
        (
            self.enable_groovestats,
            self.enable_arrowcloud,
            self.auto_populate_gs_scores,
        )
    }
}

#[derive(Debug)]
pub(super) struct SelectCourseRuntimeKey {
    pub(super) source: SelectCourseRuntimeToken,
    pub(super) profile_snapshot: Arc<profile_data::MusicProfileSnapshot>,
    pub(super) display: MusicWheelDisplayPolicy,
    pub(super) favorites_generation: u64,
    pub(super) score_generation: u64,
}

#[inline(always)]
pub(super) fn post_step_sync_needed<T: Copy + PartialEq>(synced: Option<T>, current: T) -> bool {
    synced != Some(current)
}

impl SelectCourseRuntimeKey {
    pub(super) fn new(
        source: SelectCourseRuntimeToken,
        profile_snapshot: &Arc<profile_data::MusicProfileSnapshot>,
        display: MusicWheelDisplayPolicy,
    ) -> Self {
        Self {
            source,
            profile_snapshot: Arc::clone(profile_snapshot),
            display,
            favorites_generation: profile_data::runtime_favorites_generation(),
            score_generation: deadsync_score::runtime_music_wheel_score_generation(),
        }
    }

    pub(super) fn matches(
        &self,
        source: SelectCourseRuntimeToken,
        profile_snapshot: &Arc<profile_data::MusicProfileSnapshot>,
        display: MusicWheelDisplayPolicy,
    ) -> bool {
        self.source == source
            && Arc::ptr_eq(&self.profile_snapshot, profile_snapshot)
            && self.display == display
            && self.favorites_generation == profile_data::runtime_favorites_generation()
            && self.score_generation == deadsync_score::runtime_music_wheel_score_generation()
    }
}

impl MusicWheelDisplayPolicy {
    pub(super) fn from_config(config: &config::app_config::Config) -> Self {
        let bar_color = config
            .machine_bar_color
            .resolve(config.visual_style.presentation_style(config.srpg_variant));
        Self {
            translated_titles: config.translated_titles,
            song_bg_dimmed: config.visual_style.is_srpg()
                || bar_color == config::theme::MachineBarColor::Transparent,
            section_bg_dimmed: bar_color == config::theme::MachineBarColor::Transparent,
        }
    }
}

// Static screen eligibility for dirty/runtime integration. Worker results stay
// queued while their bit is absent; cadence work remains explicit in `run_frame`.
pub(super) mod frame_work {
    use super::FrameWorkMask;

    pub const SMX_CONFIG: FrameWorkMask = 1 << 0;
    pub const MENU_AUTOPROMPT: FrameWorkMask = 1 << 1;
    pub const OPTIONS_VIEW: FrameWorkMask = 1 << 2;
    pub const CONTENT_RELOAD: FrameWorkMask = 1 << 3;
    pub const PROFILE_LOAD: FrameWorkMask = 1 << 4;
    pub const ASYNC_RESULTS: FrameWorkMask = 1 << 5;
    pub const ONLINE_VIEW: FrameWorkMask = 1 << 6;
    pub const HEART_RATE_CONFIG: FrameWorkMask = 1 << 7;
    pub const SELECT_MUSIC_VIEW: FrameWorkMask = 1 << 8;
    pub const SELECT_COURSE_VIEW: FrameWorkMask = 1 << 9;
    pub const CONTENT_BROWSER_VIEW: FrameWorkMask = 1 << 10;

    const NON_GAMEPLAY: FrameWorkMask = SMX_CONFIG | ASYNC_RESULTS | HEART_RATE_CONFIG;

    pub const fn screen_caps(screen: super::CurrentScreen) -> FrameWorkMask {
        match screen {
            super::CurrentScreen::Gameplay => ONLINE_VIEW,
            super::CurrentScreen::Practice => 0,
            super::CurrentScreen::Menu => NON_GAMEPLAY | MENU_AUTOPROMPT,
            super::CurrentScreen::Options => NON_GAMEPLAY | OPTIONS_VIEW | CONTENT_RELOAD,
            super::CurrentScreen::ContentBrowser => {
                NON_GAMEPLAY | CONTENT_BROWSER_VIEW | CONTENT_RELOAD
            }
            super::CurrentScreen::Init => NON_GAMEPLAY | CONTENT_RELOAD,
            super::CurrentScreen::ProfileLoad => NON_GAMEPLAY | PROFILE_LOAD,
            super::CurrentScreen::SelectMusic => NON_GAMEPLAY | CONTENT_RELOAD | SELECT_MUSIC_VIEW,
            super::CurrentScreen::SelectCourse => NON_GAMEPLAY | SELECT_COURSE_VIEW,
            super::CurrentScreen::Evaluation => NON_GAMEPLAY | ONLINE_VIEW,
            _ => NON_GAMEPLAY,
        }
    }
}

pub(super) const EVALUATION_RUNTIME_VIEWS: u8 = 1 << 0;
pub(super) const SELECT_MUSIC_RUNTIME_VIEWS: u8 = 1 << 1;
pub(super) const SELECT_COURSE_RUNTIME_VIEWS: u8 = 1 << 2;

pub(super) const fn screen_entry_runtime_views(screen: CurrentScreen) -> u8 {
    match screen {
        CurrentScreen::Evaluation => EVALUATION_RUNTIME_VIEWS,
        CurrentScreen::SelectMusic => SELECT_MUSIC_RUNTIME_VIEWS,
        CurrentScreen::SelectCourse => SELECT_COURSE_RUNTIME_VIEWS,
        _ => 0,
    }
}


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct InputRoutePolicy {
    pub(super) only_dedicated_menu_buttons: bool,
    pub(super) keyboard_features: bool,
    pub(super) smx_input: bool,
    pub(super) smx_panel_lights: bool,
}

impl InputRoutePolicy {
    pub(super) const fn from_config(cfg: &config::app_config::Config) -> Self {
        Self {
            only_dedicated_menu_buttons: cfg.only_dedicated_menu_buttons,
            keyboard_features: cfg.keyboard_features,
            smx_input: cfg.smx_input,
            smx_panel_lights: cfg.smx_panel_lights,
        }
    }

    pub(super) fn from_runtime() -> Self {
        let cfg = config::runtime::input_routing_config();
        Self {
            only_dedicated_menu_buttons: cfg.only_dedicated_menu_buttons,
            keyboard_features: cfg.keyboard_features,
            smx_input: cfg.smx_input,
            smx_panel_lights: cfg.smx_panel_lights,
        }
    }
}
