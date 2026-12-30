//! The executable connects installed themes to the application runtime.

use super::mounted_theme::{
    ChatPresentation, ContentBrowserMount, EvaluationMount, GameplayPresentationMount,
    InstalledArrowCloudLogin, InstalledContentBrowser,
    InstalledCredits, InstalledEvaluation, InstalledEvaluationSummary, InstalledGameOver,
    InstalledGrooveStatsLogin, InstalledInitials, InstalledManageLocalProfiles, InstalledMappings,
    InstalledMenu, InstalledOptions, InstalledOverscanAdjustment, InstalledPadConfig,
    InstalledProfileLoad, InstalledProfilePicker, InstalledSandbox, InstalledSelectColor,
    InstalledSelectCourse, InstalledSelectMusic, InstalledSelectPlayMode, InstalledSelectStyle,
    InstalledSmxAssign, InstalledTestInput, InstalledTestLights, MountedGameplay, MountedPractice,
    OptionsMount, PadConfigMount, PlayerOptionsEditorMount, PostSongMount,
    PracticePresentationFactory, RequestToastPresentation, STANDARD_SELECTION_FLOW,
    ScreenTransitionMount, SelectCourseMount, SelectMusicMount, SelectionFlowMount,
    ServiceScreensMount, StartupScreen, ThemeLocaleMount, ThemeMount, ThemeOverlaysMount,
    ThemePaletteMount, ThemeResourcesMount, collect_asset_manifest, gameplay_lobby_code,
    mount_player_options_editor, standard_gameplay_settings, standard_profile_picker,
};
use deadsync_config::theme::ThemeFlag;
use deadsync_theme::color::ThemePalette;
use deadsync_theme::select_music::{ThemeSelectCourse, ThemeSelectMusic};
use deadsync_theme::{Theme, ThemeResources, ThemeTransitionAudio, ThemeTransitions};
use deadsync_theme_openitg::{
    OpenItgIntro, OpenItgPlayerOptions, OpenItgSelectionPresentation, OpenItgSessionEnd,
    OpenItgStagePresentation, OpenItgStartup, OpenItgSystemOptions, OpenItgTheme,
};
use deadsync_theme_simply_love::SimplyLoveTheme;
use deadsync_theme_simply_love::screens::components::shared::{hard_tech_arena, visual_style_bg};
use deadsync_theme_simply_love::screens::{transition_audio::TransitionAudioContext, transitions};
use deadsync_theme_simply_love::views::{
    EvaluationContextView, EvaluationRuntimeView, MappingsRuntimeView, PostSongRuntimeView,
    SelectFlowRuntimeView, SelectMusicInitView, SelectMusicRuntimeView, SimplyLoveVisualPolicyView,
};
use deadsync_theme_stepmania_395::{
    StepManiaIntro, StepManiaMusicWheel, StepManiaPlayerOptions, StepManiaSessionEnd,
    StepManiaStageCard, StepManiaStagePresentation, StepManiaStartup, StepManiaSystemOptions,
    StepManiaTheme,
};

const SIMPLY_LOVE_GAMEPLAY: GameplayPresentationMount = GameplayPresentationMount {
    prepare: SimplyLoveTheme::prepare_gameplay_presentation,
    build: |stage, assets, view, config, init, scores| {
        MountedGameplay::new(SimplyLoveTheme::mount_gameplay(stage, assets, view, config, init, scores))
    },
    smx_overlay_alpha: transitions::gameplay_smx_overlay_alpha,
};

const OPENITG_GAMEPLAY: GameplayPresentationMount = GameplayPresentationMount {
    prepare: |_| {},
    build: |stage, assets, view, config, init, _| {
        MountedGameplay::standard(OpenItgTheme::mount_gameplay(
            stage, assets, view, standard_gameplay_settings(config), init, gameplay_lobby_code,
        ))
    },
    smx_overlay_alpha: |_, _| 1.0,
};

const STEPMANIA_GAMEPLAY: GameplayPresentationMount = GameplayPresentationMount {
    prepare: |_| {},
    build: |stage, assets, view, config, init, _| {
        MountedGameplay::standard(StepManiaTheme::mount_gameplay(
            stage, assets, view, standard_gameplay_settings(config), init, gameplay_lobby_code,
        ))
    },
    smx_overlay_alpha: |_, _| 1.0,
};

const FALLBACK_TRANSITIONS: ScreenTransitionMount = ScreenTransitionMount {
    kind: SimplyLoveTheme::transition_kind,
    actor_entry_seconds: SimplyLoveTheme::actor_entry_duration,
    actor_exit_seconds: SimplyLoveTheme::actor_exit_duration,
    skip_entry_fade: SimplyLoveTheme::skip_global_entry_fade,
    entry: |screen| SimplyLoveTheme::in_transition(screen, None),
    exit: SimplyLoveTheme::out_transition,
    screen_alpha: |screen, state| transitions::screen_fade_view(screen, state).screen_alpha,
    music: |from, to, kind, config| {
        SimplyLoveTheme::transition_audio(
            from,
            to,
            kind,
            TransitionAudioContext {
                menu_music_enabled: config.menu_music,
                holiday_active: deadsync_theme_simply_love::holiday::active(config),
                style: config.visual_style,
                variant: config.srpg_variant,
            },
        )
    },
    stop_screen_sfx_on_exit: SimplyLoveTheme::stop_screen_sfx_on_exit,
    entry_sound: SimplyLoveTheme::entry_sound,
    exit_sound: SimplyLoveTheme::exit_sound,
};

const fn palette<T: ThemePalette>() -> ThemePaletteMount {
    ThemePaletteMount {
        judgment_preset: T::JUDGMENT_PRESET,
        judgment_rgba: T::JUDGMENT_RGBA,
        accent_rgba: T::accent_rgba,
        underglow_rgba: T::underglow_rgba,
        difficulty_rgba: T::difficulty_rgba,
    }
}

const BASE_LOCALE: ThemeLocaleMount = ThemeLocaleMount {
    set_locale: deadsync_theme_simply_love::i18n::set_locale,
};

#[cfg_attr(test, allow(dead_code))]
pub fn init_locale(bundle: deadsync_assets::language::LanguageBundle) {
    deadsync_theme_simply_love::i18n::init(bundle);
}

#[cfg_attr(test, allow(dead_code))]
pub fn bundled_music_asset_paths(theme: ThemeFlag) -> Vec<&'static str> {
    let mut paths = std::collections::BTreeSet::new();
    match theme {
        ThemeFlag::StepMania395 => {
            paths.extend(StepManiaTheme::bundled_music_paths());
        }
        ThemeFlag::SimplyLove => {
            paths.extend(SimplyLoveTheme::bundled_music_paths());
        }
        ThemeFlag::OpenItg => {
            paths.extend(OpenItgTheme::bundled_music_paths());
        }
    }
    paths.into_iter().collect()
}

const BASE_OVERLAYS: ThemeOverlaysMount = ThemeOverlaysMount {
    hard_tech_arena: hard_tech_arena::push,
    tick_background: visual_style_bg::tick_global,
    set_background_video_key: visual_style_bg::set_srpg_background_key,
    background_video: |config, enabled| {
        SimplyLoveVisualPolicyView::from_config(config).background_video(enabled)
    },
};

fn profile_picker(
    view: deadsync_profile::picker::ProfilePickerView,
    context: deadsync_theme::profile_picker::ProfilePickerContext,
    config: &deadsync_config::app_config::Config,
    _language: &deadsync_assets::language::LanguageBundle,
) -> InstalledProfilePicker {
    InstalledProfilePicker::mount::<SimplyLoveTheme>(
        view,
        context,
        config,
        SimplyLoveVisualPolicyView::from_config,
    )
}

const BASE_SELECTION_FLOW: SelectionFlowMount = SelectionFlowMount {
    init_style: |runtime, config, _language| {
        InstalledSelectStyle::mount::<SimplyLoveTheme>(
            runtime,
            config,
            SimplyLoveVisualPolicyView::from_config,
            SelectFlowRuntimeView::from_host,
        )
    },
    init_mode: |runtime, config, _language| {
        InstalledSelectPlayMode::mount::<SimplyLoveTheme>(
            runtime,
            config,
            SimplyLoveVisualPolicyView::from_config,
            SelectFlowRuntimeView::from_host,
        )
    },
    init_color: Some(|runtime, config| {
        InstalledSelectColor::mount::<SimplyLoveTheme>(
            runtime,
            config,
            SimplyLoveVisualPolicyView::from_config,
            SelectFlowRuntimeView::from_host,
        )
    }),
    init_profile_load: |config| {
        InstalledProfileLoad::mount::<SimplyLoveTheme>(
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
};

const BASE_SELECT_COURSE: SelectCourseMount = SelectCourseMount {
    init_prepared: |catalog, init_view, config| {
        InstalledSelectCourse::mount_prepared::<SimplyLoveTheme>(
            catalog,
            init_view,
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
    stepchart_label: SimplyLoveTheme::course_stepchart_label,
};

const BASE_SELECT_MUSIC: SelectMusicMount = SelectMusicMount {
    init_placeholder: |config| {
        InstalledSelectMusic::mount_placeholder::<SimplyLoveTheme>(
            config,
            SimplyLoveVisualPolicyView::from_config,
            SelectMusicRuntimeView::from_host,
        )
    },
    init: |host, config| {
        InstalledSelectMusic::mount::<SimplyLoveTheme>(
            SelectMusicInitView::from_host(host, config),
            config,
            SimplyLoveVisualPolicyView::from_config,
            SelectMusicRuntimeView::from_host,
        )
    },
    resolve_wheel_banner: SimplyLoveTheme::resolve_wheel_banner,
};

const BASE_POST_SONG: PostSongMount = PostSongMount {
    init_summary: |runtime, config| {
        let view = runtime.map_or_else(PostSongRuntimeView::default, |host| {
            PostSongRuntimeView::from_host(host, config)
        });
        InstalledEvaluationSummary::mount::<SimplyLoveTheme>(
            view,
            None,
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
    init_summary_for_return: |runtime, return_to, config| {
        InstalledEvaluationSummary::mount::<SimplyLoveTheme>(
            PostSongRuntimeView::from_host(runtime, config),
            Some(return_to),
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
    init_initials: |runtime, config| {
        let view = runtime.map_or_else(PostSongRuntimeView::default, |host| {
            PostSongRuntimeView::from_host(host, config)
        });
        InstalledInitials::mount::<SimplyLoveTheme>(
            view,
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
    init_gameover: |runtime, config| {
        let view = runtime.map_or_else(PostSongRuntimeView::default, |host| {
            PostSongRuntimeView::from_host(host, config)
        });
        InstalledGameOver::mount::<SimplyLoveTheme>(
            view,
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
};

const BASE_PRACTICE: PracticePresentationFactory = |stage, gameplay, hud| {
    MountedPractice::new(
        deadsync_theme_simply_love::screens::practice::PracticePresentation::new_mounted(
            stage, gameplay, hud,
        ),
    )
};

const BASE_SERVICE_SCREENS: ServiceScreensMount = ServiceScreensMount {
    init_credits: |config| {
        InstalledCredits::mount::<SimplyLoveTheme>(config, SimplyLoveVisualPolicyView::from_config)
    },
    init_sandbox: |config| {
        InstalledSandbox::mount::<SimplyLoveTheme>(config, SimplyLoveVisualPolicyView::from_config)
    },
    init_overscan_adjustment: |config| {
        InstalledOverscanAdjustment::mount::<SimplyLoveTheme>(
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
    init_test_lights: |config| {
        InstalledTestLights::mount::<SimplyLoveTheme>(
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
    init_test_input: |config| {
        InstalledTestInput::mount::<SimplyLoveTheme>(
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
    init_smx_assign: |config| {
        InstalledSmxAssign::mount::<SimplyLoveTheme>(
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
    init_arrowcloud_login: |color_index, dedicated_three_key_nav, config| {
        InstalledArrowCloudLogin::mount::<SimplyLoveTheme>(
            color_index,
            dedicated_three_key_nav,
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
    init_groovestats_login: |color_index, dedicated_three_key_nav, config| {
        InstalledGrooveStatsLogin::mount::<SimplyLoveTheme>(
            color_index,
            dedicated_three_key_nav,
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
    init_mappings: |runtime, config| {
        InstalledMappings::mount::<SimplyLoveTheme>(
            runtime,
            config,
            SimplyLoveVisualPolicyView::from_config,
            MappingsRuntimeView::from_host,
        )
    },
    init_manage_local_profiles: |view, config| {
        InstalledManageLocalProfiles::mount::<SimplyLoveTheme>(
            view,
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
};

const BASE_OPTIONS: OptionsMount = OptionsMount {
    init: |view, config| {
        InstalledOptions::mount::<SimplyLoveTheme>(
            view,
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
};

const BASE_PAD_CONFIG: PadConfigMount = PadConfigMount {
    init: |config| {
        InstalledPadConfig::mount::<SimplyLoveTheme>(
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
};

const BASE_CONTENT_BROWSER: ContentBrowserMount = ContentBrowserMount {
    init: |config| {
        InstalledContentBrowser::mount::<SimplyLoveTheme>(
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
};

const BASE_PLAYER_OPTIONS_EDITOR: PlayerOptionsEditorMount = PlayerOptionsEditorMount {
    init: |entry, config| {
        mount_player_options_editor::<SimplyLoveTheme>(
            entry,
            config,
            SimplyLoveVisualPolicyView::from_config,
        )
    },
};

const BASE_EVALUATION: EvaluationMount = EvaluationMount {
    init: |stage, context, config, color_index| {
        InstalledEvaluation::mount::<SimplyLoveTheme>(
            stage,
            context.map_or_else(Default::default, |ctx| {
                EvaluationContextView::from_host(ctx, config)
            }),
            config,
            color_index,
            SimplyLoveVisualPolicyView::from_config,
            EvaluationRuntimeView::from_host,
        )
    },
    init_course: |scores,
                  routine_shared_score_percent,
                  duration_seconds,
                  context,
                  config,
                  color_index| {
        InstalledEvaluation::mount_course::<SimplyLoveTheme>(
            scores,
            routine_shared_score_percent,
            duration_seconds,
            EvaluationContextView::from_host(context, config),
            config,
            color_index,
            SimplyLoveVisualPolicyView::from_config,
            EvaluationRuntimeView::from_host,
        )
    },
};

pub(crate) fn mount(theme: ThemeFlag) -> ThemeMount {
    match theme {
        ThemeFlag::StepMania395 => ThemeMount {
            session_screen_support: StepManiaTheme::session_screen_support(),
            title: Box::new(|index, config| {
                InstalledMenu::mount::<StepManiaTheme>(index, config, |_| ())
            }),
            startup: |_| Box::new(StepManiaStartup::default()),
            transitions: ScreenTransitionMount {
                kind: StepManiaTheme::transition_kind,
                actor_entry_seconds: StepManiaTheme::actor_entry_duration,
                actor_exit_seconds: StepManiaTheme::actor_exit_duration,
                skip_entry_fade: StepManiaTheme::skip_global_entry_fade,
                entry: |screen| StepManiaTheme::in_transition(screen, ()),
                exit: StepManiaTheme::out_transition,
                screen_alpha: StepManiaTheme::screen_alpha,
                music: |from, to, kind, config| {
                    StepManiaTheme::transition_audio(from, to, kind, config.menu_music)
                },
                stop_screen_sfx_on_exit: StepManiaTheme::stop_screen_sfx_on_exit,
                entry_sound: StepManiaTheme::entry_sound,
                exit_sound: StepManiaTheme::exit_sound,
            },
            resources: resources::<StepManiaTheme>(),
            palette: palette::<StepManiaTheme>(),
            locale: BASE_LOCALE,
            overlays: None,
            profile_picker: standard_profile_picker,
            selection_flow: STANDARD_SELECTION_FLOW,
            select_course: BASE_SELECT_COURSE,
            select_music: BASE_SELECT_MUSIC,
            player_options_editor: BASE_PLAYER_OPTIONS_EDITOR,
            evaluation: BASE_EVALUATION,
            post_song: None,
            service_screens: BASE_SERVICE_SCREENS,
            options: BASE_OPTIONS,
            pad_config: BASE_PAD_CONFIG,
            content_browser: BASE_CONTENT_BROWSER,
            practice: BASE_PRACTICE,
            stage: Box::new(StepManiaStagePresentation::default()),
            stage_card: Some(Box::new(StepManiaStageCard)),
            session_end: Some(Box::new(StepManiaSessionEnd)),
            gameplay: STEPMANIA_GAMEPLAY,
            practice_gameplay: SIMPLY_LOVE_GAMEPLAY,
            selection: Some(Box::new(StepManiaMusicWheel::default())),
            music_wheel: None,
            player_options: Some(Box::new(|| Box::new(StepManiaPlayerOptions::default()))),
            system_options: Some(Box::new(StepManiaSystemOptions)),
            attract: Some(Box::new(StepManiaIntro::default())),
            chat: chat_overlay,
            request_toast,
        },
        ThemeFlag::SimplyLove => ThemeMount {
            session_screen_support: SimplyLoveTheme::session_screen_support(),
            title: Box::new(|index, config| {
                InstalledMenu::mount::<SimplyLoveTheme>(
                    index,
                    config,
                    SimplyLoveVisualPolicyView::from_config,
                )
            }),
            startup: startup_screen,
            transitions: FALLBACK_TRANSITIONS,
            resources: base_resources(),
            palette: palette::<SimplyLoveTheme>(),
            locale: BASE_LOCALE,
            overlays: Some(BASE_OVERLAYS),
            profile_picker,
            selection_flow: BASE_SELECTION_FLOW,
            select_course: BASE_SELECT_COURSE,
            select_music: BASE_SELECT_MUSIC,
            player_options_editor: BASE_PLAYER_OPTIONS_EDITOR,
            evaluation: BASE_EVALUATION,
            post_song: Some(BASE_POST_SONG),
            service_screens: BASE_SERVICE_SCREENS,
            options: BASE_OPTIONS,
            pad_config: BASE_PAD_CONFIG,
            content_browser: BASE_CONTENT_BROWSER,
            practice: BASE_PRACTICE,
            stage: Box::new(SimplyLoveTheme),
            stage_card: None,
            session_end: None,
            gameplay: SIMPLY_LOVE_GAMEPLAY,
            practice_gameplay: SIMPLY_LOVE_GAMEPLAY,
            selection: None,
            music_wheel: None,
            player_options: None,
            system_options: None,
            attract: None,
            chat: chat_overlay,
            request_toast,
        },
        ThemeFlag::OpenItg => ThemeMount {
            session_screen_support: OpenItgTheme::session_screen_support(),
            title: Box::new(|index, config| {
                InstalledMenu::mount::<OpenItgTheme>(index, config, |_| ())
            }),
            startup: |_| Box::new(OpenItgStartup::default()),
            transitions: ScreenTransitionMount {
                kind: OpenItgTheme::transition_kind,
                actor_entry_seconds: OpenItgTheme::actor_entry_duration,
                actor_exit_seconds: OpenItgTheme::actor_exit_duration,
                skip_entry_fade: OpenItgTheme::skip_global_entry_fade,
                entry: |screen| OpenItgTheme::in_transition(screen, ()),
                exit: OpenItgTheme::out_transition,
                screen_alpha: OpenItgTheme::screen_alpha,
                music: |from, to, kind, config| {
                    OpenItgTheme::transition_audio(from, to, kind, config.menu_music)
                },
                stop_screen_sfx_on_exit: OpenItgTheme::stop_screen_sfx_on_exit,
                entry_sound: OpenItgTheme::entry_sound,
                exit_sound: OpenItgTheme::exit_sound,
            },
            resources: resources::<OpenItgTheme>(),
            palette: palette::<OpenItgTheme>(),
            locale: BASE_LOCALE,
            overlays: None,
            profile_picker: standard_profile_picker,
            selection_flow: STANDARD_SELECTION_FLOW,
            select_course: BASE_SELECT_COURSE,
            select_music: BASE_SELECT_MUSIC,
            player_options_editor: BASE_PLAYER_OPTIONS_EDITOR,
            evaluation: BASE_EVALUATION,
            post_song: None,
            service_screens: BASE_SERVICE_SCREENS,
            options: BASE_OPTIONS,
            pad_config: BASE_PAD_CONFIG,
            content_browser: BASE_CONTENT_BROWSER,
            practice: BASE_PRACTICE,
            stage: Box::new(OpenItgStagePresentation::default()),
            stage_card: None,
            session_end: Some(Box::new(OpenItgSessionEnd)),
            gameplay: OPENITG_GAMEPLAY,
            practice_gameplay: SIMPLY_LOVE_GAMEPLAY,
            selection: Some(Box::new(OpenItgSelectionPresentation::default())),
            music_wheel: None,
            player_options: Some(Box::new(|| Box::new(OpenItgPlayerOptions::default()))),
            system_options: Some(Box::new(OpenItgSystemOptions::default())),
            attract: Some(Box::new(OpenItgIntro::default())),
            chat: chat_overlay,
            request_toast,
        },
    }
}

fn startup_screen(color_index: i32) -> Box<StartupScreen> {
    Box::new(deadsync_theme_simply_love::screens::init::State::new(
        color_index,
    ))
}

fn chat_overlay() -> Box<ChatPresentation> {
    Box::new(
        deadsync_theme_simply_love::screens::components::shared::twitch_chat::Overlay::default(),
    )
}

fn request_toast() -> Box<RequestToastPresentation> {
    Box::new(
        deadsync_theme_simply_love::screens::components::shared::request_toast::Popup::default(),
    )
}

fn base_resources() -> ThemeResourcesMount {
    ThemeResourcesMount {
        base_manifest: collect_asset_manifest::<SimplyLoveTheme>,
        base_sounds: SimplyLoveTheme::SOUNDS,
        fonts: &[],
        embedded_pngs: &[],
        sounds: deadsync_theme::ThemeSounds::default(),
    }
}

fn resources<T: ThemeResources>() -> ThemeResourcesMount {
    let manifest = T::asset_manifest();
    ThemeResourcesMount {
        base_manifest: collect_asset_manifest::<SimplyLoveTheme>,
        base_sounds: SimplyLoveTheme::SOUNDS,
        fonts: manifest.fonts,
        embedded_pngs: manifest.embedded_pngs,
        sounds: T::SOUNDS,
    }
}
