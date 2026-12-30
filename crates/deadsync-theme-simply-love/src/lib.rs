pub(crate) use deadlib_present::rgba_const;

pub mod color;
mod effects;
pub mod fonts;
pub mod holiday;
pub mod i18n;
mod i18n_runtime;
pub mod notefield_style;
mod resources;
#[doc(inline)]
pub use resources::SFX_PATHS;
pub mod scorebox;
pub mod step_stats;
pub mod step_stats_gifs;
pub mod views;
pub mod visual_styles;

pub use effects::{
    SimplyLoveAdvancedConfigRequest, SimplyLoveCoinConfigRequest, SimplyLoveConfigRequest,
    SimplyLoveContentRequest, SimplyLoveCourseConfigRequest, SimplyLoveDebugRequest,
    SimplyLoveEffect, SimplyLoveEffectRouteContext, SimplyLoveEffectRoutePlan,
    SimplyLoveGameplayConfigRequest, SimplyLoveGameplayPadLights, SimplyLoveGraphOrientation,
    SimplyLoveGraphOrigin, SimplyLoveHardwareRequest, SimplyLoveInputResult,
    SimplyLoveItgImportSummary, SimplyLoveItgProfileCandidate, SimplyLoveLightsConfigRequest,
    SimplyLoveLightsDriver, SimplyLoveLobbyRequest, SimplyLoveLocalProfileEvent,
    SimplyLoveMachineConfigRequest, SimplyLoveMappingsConfigRequest, SimplyLoveMediaRequest,
    SimplyLoveNullOrDieConfigRequest, SimplyLoveNullOrDieGraph, SimplyLoveOnlineConfigRequest,
    SimplyLoveOnlineRequest, SimplyLoveOptionsConfigRequest, SimplyLoveProfileImportEvent,
    SimplyLoveProfileRequest, SimplyLoveQrLoginEvent, SimplyLoveQrLoginPolicy,
    SimplyLoveQrLoginRequest, SimplyLoveQrLoginService, SimplyLoveQrLoginSlot,
    SimplyLoveQrLoginSlotAvailability, SimplyLoveRequestlineRequest, SimplyLoveRuntimeRequest,
    SimplyLoveScoreImportEvent, SimplyLoveScoreImportProfile, SimplyLoveScoreImportProgress,
    SimplyLoveScoreImportRequest, SimplyLoveScoreImportSummary, SimplyLoveSelectMusicConfigRequest,
    SimplyLoveSongSearchRequest, SimplyLoveSongSearchResult, SimplyLoveSrpgShopFolder,
    SimplyLoveSyncEvent, SimplyLoveSyncKernel, SimplyLoveSyncKernelTarget, SimplyLoveSyncOwner,
    SimplyLoveSyncPlotView, SimplyLoveSyncRequest, SimplyLoveSyncResult, SimplyLoveSyncSongResult,
    SimplyLoveSyncStreamEvent, SimplyLoveSyncTarget, SimplyLoveTournamentConfigRequest,
    SimplyLoveUpdaterRequest, effect_for_gameplay_exit, gameplay_action_for_effect,
    resolve_effect_route,
};

pub struct SimplyLoveTheme;

impl deadsync_theme::stage::StagePresentation<deadlib_present::actors::Actor> for SimplyLoveTheme {
    fn push_loading(
        &self,
        actors: &mut Vec<deadlib_present::actors::Actor>,
        view: deadsync_theme::stage::StageLoadingView<'_>,
    ) {
        screens::components::shared::song_lua_loading::push(
            actors, view.title.clone(), view.progress, view.color_index,
        );
    }
}

impl SimplyLoveTheme {
    pub fn resolve_song_lua_screen(name: Option<&str>) -> Result<screens::Screen, String> {
        screens::gameplay::song_lua_transition_screen(name)
    }
}

impl deadsync_theme::Theme for SimplyLoveTheme {
    type Screen = screens::Screen;
    type RuntimeRequest = SimplyLoveRuntimeRequest;

    fn session_screen_support() -> deadsync_core::session_flow::SessionNavigationPolicy {
        deadsync_core::session_flow::SessionNavigationPolicy {
            show_select_color: true,
            ..Default::default()
        }
    }

    #[inline(always)]
    fn screen_id(screen: Self::Screen) -> deadsync_theme::ThemeScreenId {
        screens::screen_id(screen)
    }
}

impl deadsync_theme::color::ThemeJudgmentPalette for SimplyLoveTheme {
    const JUDGMENT_PRESET: deadsync_theme::color::JudgmentPalettePreset = color::JUDGMENT_PRESET;
}

impl deadsync_theme::color::ThemePalette for SimplyLoveTheme {
    const JUDGMENT_RGBA: [[f32; 4]; 6] = color::JUDGMENT_RGBA;

    fn accent_rgba(active_color_index: i32) -> [f32; 4] {
        color::simply_love_rgba(active_color_index)
    }

    fn underglow_rgba(active_color_index: i32, lone_pad: bool) -> [[f32; 4]; 2] {
        color::underglow_rgba(active_color_index, lone_pad)
    }

    fn difficulty_rgba(
        difficulty_name: &str,
        active_color_index: i32,
        scheme: deadsync_theme::color::DifficultyColorScheme,
    ) -> [f32; 4] {
        color::difficulty_rgba_with_scheme(difficulty_name, active_color_index, scheme)
    }
}

impl deadsync_theme::ThemeResources for SimplyLoveTheme {
    const SOUNDS: deadsync_theme::ThemeSounds = deadsync_theme::ThemeSounds {
        effects: SFX_PATHS,
        cues: &resources::UI_CUES,
    };

    fn asset_manifest()
    -> deadsync_theme::ThemeAssetManifest<impl Iterator<Item = deadlib_assets::TextureAssetSpec>> {
        asset_manifest()
    }

    fn bundled_music_paths() -> impl Iterator<Item = &'static str> {
        resources::bundled_music_asset_paths()
    }
}

mod act_macro {
    macro_rules! act {
        (sprite($tex:literal): $($tail:tt)+) => {{
            ::deadlib_present::__act_from_builder!(
                ($($tail)+)
                ::deadsync_assets::present_dsl::SpriteBuilder::static_texture($tex)
            )
        }};
        (sprite($tex:expr): $($tail:tt)+) => {{
            ::deadlib_present::__act_from_builder!(
                ($($tail)+)
                ::deadsync_assets::present_dsl::SpriteBuilder::texture($tex)
            )
        }};
        (sprite_static($tex:expr): $($tail:tt)+) => {{
            ::deadlib_present::__act_from_builder!(
                ($($tail)+)
                ::deadsync_assets::present_dsl::SpriteBuilder::static_texture($tex)
            )
        }};
        (quad: $($tail:tt)+) => {{
            ::deadlib_present::__act_from_builder!(
                ($($tail)+)
                ::deadsync_assets::present_dsl::SpriteBuilder::solid()
            )
        }};
        (text: $($tail:tt)+) => {{
            ::deadlib_present::__act_from_builder!(
                ($($tail)+)
                ::deadsync_assets::present_dsl::TextBuilder::new()
            )
        }};
    }
    pub(crate) use act;
}
pub(crate) use act_macro::act;

#[must_use]
pub fn asset_manifest()
-> deadsync_theme::ThemeAssetManifest<impl Iterator<Item = deadlib_assets::TextureAssetSpec>> {
    deadsync_theme::ThemeAssetManifest {
        fonts: &resources::FONT_ASSETS,
        textures: resources::initial_texture_assets(),
        embedded_pngs: &[],
        texture_needs_repeat_sampler: resources::texture_needs_repeat_sampler,
    }
}

pub mod screens;

#[cfg(feature = "reference-tests")]
#[cfg(test)]
#[path = "../../../tests/support/workshop_fixture.rs"]
mod workshop_fixture;

#[cfg(test)]
mod tests {
    pub(crate) fn init_paths() {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let bundle = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(std::path::Path::parent)
                .expect("crate is under the workspace crates directory")
                .to_path_buf();
            let data =
                std::env::temp_dir().join(format!("deadsync-theme-paths-{}", std::process::id()));
            let dirs = deadsync_config::dirs::AppDirs {
                cache_dir: data.join("cache"),
                data_dir: data,
                exe_dir: bundle,
                portable: false,
            };
            dirs.ensure_dirs_exist();
            let mut assets = dirs.asset_paths(None);
            let packs = dirs.data_dir.join("fixture-packs");
            #[cfg(feature = "reference-tests")]
            crate::workshop_fixture::build_preview_workshop(&packs.join("workshop"), &dirs.exe_dir);
            assets.noteskin_pack_roots = vec![packs];
            deadsync_assets::init_paths(assets).expect("initialize fixture assets");
            deadsync_config::runtime::init_paths(dirs.config_path(), dirs.judgment_palettes_path())
                .expect("initialize fixture config");
            deadsync_profile::app_runtime::init_paths(
                dirs.profiles_root(),
                dirs.default_player_options_path(),
                dirs.pad_config_path(),
            )
            .expect("initialize fixture profiles");
            deadsync_simfile::app_runtime::init_paths(
                deadsync_simfile::app_runtime::ScanPaths {
                    song_cache: dirs.song_cache_dir(),
                    extra_songs: Vec::new(),
                    extra_courses: Vec::new(),
                    autogen_courses: dirs.courses_dir(),
                    song_movies: Vec::new(),
                    random_movies: Vec::new(),
                    bg_animations: Vec::new(),
                },
                |_| Ok(0.0),
            )
            .expect("initialize fixture scanning");
        });
    }

    #[test]
    fn screen_contract_is_reexported() {
        assert_eq!(
            super::screens::Screen::Menu.current_screen_file_name(),
            "ScreenTitleMenu"
        );
    }

    #[test]
    fn asset_manifest_adapts_current_theme_resources() {
        let manifest = super::asset_manifest();

        assert_eq!(manifest.fonts.len(), super::resources::FONT_ASSETS.len());
        assert!(manifest.textures.into_iter().any(|asset| {
            asset.key == "grades/goldstar (stretch).png"
                && asset.path == "grades/goldstar (stretch).png"
        }));
        assert!((manifest.texture_needs_repeat_sampler)(
            "grades/goldstar (stretch).png"
        ));
        assert!(!(manifest.texture_needs_repeat_sampler)("logo.png"));
    }
}

#[cfg(test)]
#[path = "../../../tests/support/allocations.rs"]
mod perf;
