use crate::{GAMEPLAY_HUD, OpenItgTheme};
use deadlib_assets::{EmbeddedPng, FontAssetSpec, TextureAssetSpec};
use deadsync_theme::{ThemeAssetManifest, ThemeResources, ThemeSounds, UiCue, UiSound};

pub(crate) const TITLE_CHROME: &str = "openitg/title-chrome.png";
pub(crate) const TITLE_GLINT: &str = "openitg/title-glint.png";
pub(crate) const TITLE_STREAK: &str = "openitg/title-streak.png";
pub(crate) const TITLE_FONT: &str = "openitg/title";
pub(crate) const MENU_HEADING_FONT: &str = "openitg/eurostile-glow";
pub(crate) const MENU_NORMAL_FONT: &str = "openitg/eurostile";
pub(crate) const GAMEPLAY_SCORE_FONT: &str = "openitg/futurist-metalic";
pub(crate) const EVALUATION_NUMBER_FONT: &str = "openitg/evaluation-numbers";
pub(crate) const TUTORIAL_FONT: &str = "openitg/tutorial";

macro_rules! png {
    ($name:literal) => {
        EmbeddedPng {
            key: concat!("openitg/", $name, ".png"),
            bytes: include_bytes!(concat!("../assets/", $name, ".png")),
        }
    };
}
macro_rules! wav {
    ($stem:literal) => {
        UiSound::EmbeddedWav {
            name: concat!("openitg/", $stem, ".wav"),
            bytes: include_bytes!(concat!("../assets/", $stem, ".wav")),
        }
    };
}

impl ThemeResources for OpenItgTheme {
    const SOUNDS: ThemeSounds = ThemeSounds {
        effects: &[],
        cues: &[
            (UiCue::Change, wav!("menu-move")),
            (
                UiCue::TitleMove,
                UiSound::File("assets/media/openitg/title-change.ogg"),
            ),
            (
                UiCue::Confirm,
                UiSound::File("assets/media/openitg/common-start.ogg"),
            ),
            (
                UiCue::Wheel,
                UiSound::File("assets/media/openitg/wheel-change.ogg"),
            ),
            (UiCue::NextRow, wav!("row-next")),
            (UiCue::PreviousRow, wav!("row-previous")),
            (UiCue::Value, wav!("value")),
            (UiCue::Easier, wav!("easier")),
            (UiCue::Harder, wav!("harder")),
            (
                UiCue::Expand,
                UiSound::File("assets/media/openitg/wheel-expand.ogg"),
            ),
            (UiCue::StageFailed, wav!("outro-failure")),
            (UiCue::OpenPlayerOptions, wav!("options-enter")),
        ],
    };

    fn asset_manifest() -> ThemeAssetManifest<impl Iterator<Item = TextureAssetSpec>> {
        ThemeAssetManifest {
            fonts: &[
                FontAssetSpec {
                    name: TUTORIAL_FONT,
                    ini_path: "assets/fonts/openitg/_big blue glow.ini",
                    fallback_font_name: Some(TITLE_FONT),
                },
                FontAssetSpec {
                    name: TITLE_FONT,
                    ini_path: "assets/fonts/openitg/_eurostile outline.ini",
                    fallback_font_name: Some("miso"),
                },
                FontAssetSpec {
                    name: MENU_HEADING_FONT,
                    ini_path: "assets/fonts/openitg/_eurostile blue glow.ini",
                    fallback_font_name: Some(TITLE_FONT),
                },
                FontAssetSpec {
                    name: MENU_NORMAL_FONT,
                    ini_path: "assets/fonts/openitg/_eurostile normal.ini",
                    fallback_font_name: Some(TITLE_FONT),
                },
                FontAssetSpec {
                    name: GAMEPLAY_SCORE_FONT,
                    ini_path: "assets/fonts/openitg/_futurist metalic.ini",
                    fallback_font_name: Some(MENU_NORMAL_FONT),
                },
                FontAssetSpec {
                    name: EVALUATION_NUMBER_FONT,
                    ini_path: "assets/fonts/openitg/_ScreenEvaluation numbers.ini",
                    fallback_font_name: Some(MENU_NORMAL_FONT),
                },
            ],
            textures: std::iter::empty(),
            embedded_pngs: &[
                png!("evaluation-arrow-sphere"),
                png!("evaluation-arrow-sphere-add"),
                png!("evaluation-award-flag-green"),
                png!("evaluation-award-flag-orange"),
                png!("evaluation-award-flag-pole"),
                png!("evaluation-award-flag-sphere-add"),
                png!("evaluation-award-metal-sphere-add"),
                png!("evaluation-award-ribbon-head-blue"),
                png!("evaluation-award-ribbon-head-green"),
                png!("evaluation-award-ribbon-head-orange"),
                png!("evaluation-award-ribbon-head-pink"),
                png!("evaluation-award-ribbon-head-purple"),
                png!("evaluation-award-ribbon-head-red"),
                png!("evaluation-award-ribbon-tail-blue"),
                png!("evaluation-award-ribbon-tail-green"),
                png!("evaluation-award-ribbon-tail-orange"),
                png!("evaluation-award-ribbon-tail-pink"),
                png!("evaluation-award-ribbon-tail-purple"),
                png!("evaluation-award-ribbon-tail-red"),
                png!("evaluation-award-sphere-blue"),
                png!("evaluation-award-sphere-bronze"),
                png!("evaluation-award-sphere-gold"),
                png!("evaluation-award-sphere-green"),
                png!("evaluation-award-sphere-silver"),
                png!("evaluation-award-wood"),
                png!("evaluation-award-you-rock"),
                png!("evaluation-barely"),
                png!("evaluation-banner-frame"),
                png!("evaluation-banner-mask"),
                png!("evaluation-cleared"),
                png!("evaluation-cleared-glow"),
                png!("evaluation-combo-max"),
                png!("evaluation-combo-p1"),
                png!("evaluation-combo-p2"),
                png!("evaluation-failed"),
                png!("evaluation-failed-glow"),
                png!("evaluation-gold"),
                png!("evaluation-grade-frame"),
                png!("evaluation-life-p1"),
                png!("evaluation-life-p2"),
                png!("evaluation-life-ffc-p1"),
                png!("evaluation-life-ffc-p2"),
                png!("evaluation-life-fec-p1"),
                png!("evaluation-life-fec-p2"),
                png!("evaluation-life-fgc-p1"),
                png!("evaluation-life-fgc-p2"),
                png!("evaluation-green"),
                png!("evaluation-orange"),
                png!("evaluation-plastic"),
                png!("evaluation-plastic-reverse"),
                png!("evaluation-purple"),
                png!("evaluation-red"),
                png!("evaluation-silver"),
                png!("evaluation-streak"),
                png!("evaluation-yellow"),
                png!("loading-course"),
                png!("loading-course-glow"),
                png!("loading-round-1-glow"),
                png!("loading-round-2-glow"),
                png!("loading-round-3-glow"),
                png!("loading-round-4-glow"),
                png!("loading-round-5-glow"),
                png!("loading-round-6-glow"),
                png!("outro-blue-streak"),
                png!("outro-depleted"),
                png!("outro-failed"),
                png!("outro-life"),
                png!("outro-pandemonium"),
                png!("outro-red-streak"),
                png!("outro-round"),
                png!("outro-vertex-two"),
                png!("attract-company-poster"),
                png!("attract-intro-1000"),
                png!("attract-intro-135"),
                png!("attract-intro-2"),
                png!("attract-intro-45"),
                png!("attract-intro-50"),
                png!("attract-intro-poster"),
                png!("attract-intro-ring"),
                png!("attract-logo-arrow"),
                png!("attract-logo-oitg"),
                png!("attract-logo-oitgglow"),
                png!("attract-logo-otherred"),
                png!("attract-logo-poster"),
                png!("attract-logo-roxor"),
                png!("attract-ranking-rule"),
                png!("attract-ranking-frame"),
                png!("demo-arrow"),
                png!("demo-focus-rect"),
                png!("demo-focus-square"),
                png!("demo-gradient"),
                png!("demo-instructions"),
                png!("demo-instructions-white"),
                png!("demo-light-frame"),
                png!("demo-light-dot"),
                png!("demo-light-green"),
                png!("demo-light-red"),
                png!("demo-light-yellow"),
                png!("demo-logo"),
                png!("demo-panel-glow"),
                png!("demo-platform"),
                png!("gameplay-difficulty"),
                png!("gameplay-danger-glow"),
                png!("gameplay-danger-text"),
                png!("gameplay-fallback"),
                png!("gameplay-life-background"),
                png!("gameplay-life-frame"),
                png!("gameplay-life-hot"),
                png!("gameplay-life-normal"),
                png!("gameplay-meter-frame"),
                png!("gameplay-meter-stream"),
                png!("gameplay-stage-1"),
                png!("gameplay-stage-2"),
                png!("gameplay-stage-3"),
                png!("gameplay-stage-4"),
                png!("gameplay-stage-5"),
                png!("gameplay-stage-6"),
                png!("gameplay-stage-event"),
                png!("gameplay-stage-final"),
                png!("gameplay-tip"),
                EmbeddedPng {
                    key: TITLE_CHROME,
                    bytes: include_bytes!("../assets/title-chrome.png"),
                },
                EmbeddedPng {
                    key: TITLE_GLINT,
                    bytes: include_bytes!("../assets/title-glint.png"),
                },
                EmbeddedPng {
                    key: TITLE_STREAK,
                    bytes: include_bytes!("../assets/title-streak.png"),
                },
                png!("selection-backdrop"),
                png!("selection-arrows"),
                png!("selection-dots"),
                png!("selection-cursor"),
                png!("selection-style-character"),
                png!("selection-mode-character"),
                png!("selection-explanation"),
                png!("selection-single"),
                png!("selection-versus"),
                png!("selection-double"),
                png!("selection-dance"),
                png!("selection-left-foot"),
                png!("selection-right-foot"),
                png!("selection-marathon"),
                png!("selection-flag"),
                png!("selection-platform"),
                png!("wheel-expanded"),
                png!("wheel-fallback-banner"),
                png!("wheel-banner-mask"),
                png!("wheel-frame-edge"),
                png!("wheel-frame-left"),
                png!("wheel-frame-middle"),
                png!("wheel-highlight"),
                png!("wheel-meter"),
                png!("wheel-mode"),
                png!("wheel-options-prompt"),
                png!("wheel-p1"),
                png!("wheel-p2"),
                png!("wheel-pane"),
                png!("wheel-section"),
                png!("wheel-song"),
                png!("options-cursor"),
                png!("options-frame"),
                png!("options-highlight"),
                png!("options-page"),
                png!("options-seat"),
                png!("options-seat-p1"),
                png!("options-seat-p2"),
                png!("options-underline"),
                EmbeddedPng {
                    key: GAMEPLAY_HUD.default_tap_atlas.key,
                    bytes: include_bytes!("../assets/tap-results.png"),
                },
                EmbeddedPng {
                    key: GAMEPLAY_HUD.default_hold_atlas.key,
                    bytes: include_bytes!("../assets/hold-results.png"),
                },
            ],
            texture_needs_repeat_sampler: |_| false,
        }
    }

    fn bundled_music_paths() -> impl Iterator<Item = &'static str> {
        [
            "assets/media/openitg/company.ogg",
            "assets/media/openitg/evaluation.ogg",
            "assets/media/openitg/intro.ogg",
            "assets/media/openitg/ranking.ogg",
        ]
        .into_iter()
    }
}
