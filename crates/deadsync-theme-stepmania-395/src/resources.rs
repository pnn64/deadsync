use deadlib_assets::{EmbeddedPng, FontAssetSpec, TextureAssetSpec};
use deadsync_theme::{ThemeAssetManifest, ThemeResources, ThemeSounds, UiCue, UiSound};

use crate::StepManiaTheme;

pub(crate) const RANKING_FONT: &str = "stepmania-395/ranking";

pub(crate) const TITLE_FONT: &str = "stepmania-395/title";
pub(crate) const CREDITS_FONT: &str = "stepmania-395/credits";
pub(crate) const NORMAL_FONT: &str = "stepmania-395/normal";
pub(crate) const BPM_FONT: &str = "stepmania-395/bpm";
pub(crate) const WHEEL_FONT: &str = "stepmania-395/wheel";
pub(crate) const ITEM_FONT: &str = "stepmania-395/options";
pub(crate) const SCORE_FONT: &str = "stepmania-395/score";
pub(crate) const JUDGE_FONT: &str = "stepmania-395/judge";
pub(crate) const COMBO_FONT: &str = "stepmania-395/combo";
pub(crate) const PERCENT_FONT: &str = "stepmania-395/percent";
pub(crate) const STAGE_FONT: &str = "stepmania-395/stages";
pub(crate) const ENTRY_FONT: &str = "stepmania-395/name-entry";
pub(crate) const TIMER_FONT: &str = "stepmania-395/timer";
pub(crate) const SWOOSH: &str = "assets/media/stepmania-395/swoosh.ogg";
pub(crate) const RESULT_SWOOSH: &str = "assets/media/stepmania-395/result-swoosh.ogg";

macro_rules! png {
    ($name:literal) => {
        EmbeddedPng {
            key: concat!("stepmania-395/", $name),
            bytes: include_bytes!(concat!("../assets/", $name, ".png")),
        }
    };
}

impl ThemeResources for StepManiaTheme {
    const SOUNDS: ThemeSounds = ThemeSounds {
        effects: &[SWOOSH, RESULT_SWOOSH],
        cues: &[
            (
                UiCue::Change,
                UiSound::File("assets/media/stepmania-395/change.ogg"),
            ),
            (
                UiCue::Confirm,
                UiSound::File("assets/media/stepmania-395/start.ogg"),
            ),
            (
                UiCue::Wheel,
                UiSound::File("assets/media/stepmania-395/wheel.ogg"),
            ),
            (
                UiCue::NextRow,
                UiSound::File("assets/media/stepmania-395/next-row.ogg"),
            ),
            (
                UiCue::PreviousRow,
                UiSound::File("assets/media/stepmania-395/previous-row.ogg"),
            ),
            (
                UiCue::Value,
                UiSound::File("assets/media/stepmania-395/value.ogg"),
            ),
            (
                UiCue::Easier,
                UiSound::File("assets/media/stepmania-395/difficulty.ogg"),
            ),
            (
                UiCue::Harder,
                UiSound::File("assets/media/stepmania-395/difficulty.ogg"),
            ),
            (
                UiCue::OpenPlayerOptions,
                UiSound::File("assets/media/stepmania-395/options.ogg"),
            ),
            (
                UiCue::StageFailed,
                UiSound::File("assets/media/stepmania-395/failed.ogg"),
            ),
        ],
    };

    fn asset_manifest() -> ThemeAssetManifest<impl Iterator<Item = TextureAssetSpec>> {
        ThemeAssetManifest {
            fonts: &[
                FontAssetSpec {
                    name: CREDITS_FONT,
                    ini_path: "assets/fonts/stepmania-395/ScreenManager credits.ini",
                    fallback_font_name: Some(NORMAL_FONT),
                },
                FontAssetSpec {
                    name: BPM_FONT,
                    ini_path: "assets/fonts/stepmania-395/bpm.ini",
                    fallback_font_name: Some(NORMAL_FONT),
                },
                FontAssetSpec {
                    name: ENTRY_FONT,
                    ini_path: "assets/fonts/stepmania-395/name-entry.ini",
                    fallback_font_name: Some(NORMAL_FONT),
                },
                FontAssetSpec {
                    name: TIMER_FONT,
                    ini_path: "assets/fonts/stepmania-395/timer.ini",
                    fallback_font_name: Some(NORMAL_FONT),
                },
                FontAssetSpec {
                    name: STAGE_FONT,
                    ini_path: "assets/fonts/stepmania-395/stages.ini",
                    fallback_font_name: Some(NORMAL_FONT),
                },
                FontAssetSpec {
                    name: RANKING_FONT,
                    ini_path: "assets/fonts/stepmania-395/_ScreenRanking common.ini",
                    fallback_font_name: Some(NORMAL_FONT),
                },
                FontAssetSpec {
                    name: SCORE_FONT,
                    ini_path: "assets/fonts/stepmania-395/score.ini",
                    fallback_font_name: Some(NORMAL_FONT),
                },
                FontAssetSpec {
                    name: JUDGE_FONT,
                    ini_path: "assets/fonts/stepmania-395/judge.ini",
                    fallback_font_name: Some(NORMAL_FONT),
                },
                FontAssetSpec {
                    name: COMBO_FONT,
                    ini_path: "assets/fonts/stepmania-395/combo.ini",
                    fallback_font_name: Some(NORMAL_FONT),
                },
                FontAssetSpec {
                    name: PERCENT_FONT,
                    ini_path: "assets/fonts/stepmania-395/percent.ini",
                    fallback_font_name: Some(NORMAL_FONT),
                },
                FontAssetSpec {
                    name: ITEM_FONT,
                    ini_path: "assets/fonts/stepmania-395/_Arial 14 shadow.ini",
                    fallback_font_name: Some(NORMAL_FONT),
                },
                FontAssetSpec {
                    name: WHEEL_FONT,
                    ini_path: "assets/fonts/stepmania-395/_shared2.ini",
                    fallback_font_name: Some(TITLE_FONT),
                },
                FontAssetSpec {
                    name: TITLE_FONT,
                    ini_path: "assets/fonts/stepmania-395/_shared1.ini",
                    fallback_font_name: Some("miso"),
                },
                FontAssetSpec {
                    name: NORMAL_FONT,
                    ini_path: "assets/fonts/stepmania-395/Common Normal.ini",
                    fallback_font_name: Some(TITLE_FONT),
                },
            ],
            textures: std::iter::empty(),
            embedded_pngs: &[
                png!("title-pay"),
                png!("title-free"),
                png!("music-bpm-label"),
                png!("menu-style-single"),
                png!("menu-style-versus"),
                png!("menu-style-double"),
                png!("gameplay-fallback"),
                png!("gameplay-failed-right"),
                png!("gameplay-failed-left"),
                png!("attract-warning"),
                png!("gameplay-danger-tiles"),
                png!("gameplay-danger-glow"),
                png!("gameplay-danger-text"),
                png!("name-entry"),
                png!("game-over"),
                png!("loading-splash"),
                png!("attract-bullets"),
                png!("attract-demo"),
                png!("attract-ranking"),
                png!("training-background"),
                png!("training-feet"),
                png!("training-howtoplay"),
                png!("training-jumphands"),
                png!("training-jumpmessage"),
                png!("training-missmessage"),
                png!("training-note"),
                png!("training-pad-blue"),
                png!("training-pad-metal"),
                png!("training-pad-red"),
                png!("training-pad-white"),
                png!("training-receptor"),
                png!("training-taphand"),
                png!("training-tapmessage"),
                png!("course-banner-frame"),
                png!("course-explanation"),
                png!("course-header"),
                png!("course-track"),
                png!("mode-cursor"),
                png!("mode-explanation"),
                png!("mode-header"),
                png!("mode-info-1"),
                png!("mode-info-2"),
                png!("mode-info-3"),
                png!("mode-info-4"),
                png!("mode-info-5"),
                png!("mode-info-6"),
                png!("mode-info-7"),
                png!("mode-info-8"),
                png!("mode-more-1"),
                png!("mode-more-2"),
                png!("mode-ok"),
                png!("mode-picture-1"),
                png!("mode-picture-2"),
                png!("mode-picture-3"),
                png!("mode-picture-4"),
                png!("mode-picture-5"),
                png!("mode-picture-6"),
                png!("mode-picture-7"),
                png!("mode-picture-8"),
                png!("mode-shadow"),
                png!("profile-header"),
                png!("style-explanation"),
                png!("style-header"),
                png!("style-icon-1"),
                png!("style-icon-2"),
                png!("style-icon-3"),
                png!("style-icon-4"),
                png!("style-icon-5"),
                png!("style-info-1"),
                png!("style-info-2"),
                png!("style-info-3"),
                png!("style-info-4"),
                png!("style-info-5"),
                png!("style-picture-1"),
                png!("style-picture-2"),
                png!("style-picture-3"),
                png!("style-picture-4"),
                png!("style-picture-5"),
                png!("style-warning"),
                png!("gameplay-life-frame"),
                png!("gameplay-score-frame"),
                png!("gameplay-life-border"),
                png!("gameplay-life-normal"),
                png!("gameplay-life-hot"),
                png!("gameplay-difficulty"),
                png!("gameplay-judgments"),
                png!("gameplay-holds"),
                png!("gameplay-combo"),
                png!("gameplay-ready"),
                png!("gameplay-go"),
                png!("gameplay-in-right"),
                png!("gameplay-in-left"),
                png!("gameplay-out-right"),
                png!("gameplay-out-left"),
                png!("gameplay-cleared"),
                png!("gameplay-failed"),
                png!("evaluation-move-on"),
                png!("evaluation-header"),
                png!("evaluation-summary-header"),
                png!("evaluation-banner-frame"),
                png!("evaluation-grades"),
                png!("evaluation-grade-p1"),
                png!("evaluation-grade-p2"),
                png!("evaluation-judgments"),
                png!("evaluation-bonus-p1"),
                png!("evaluation-bonus-p2"),
                png!("evaluation-bar-possible-p1"),
                png!("evaluation-bar-possible-p2"),
                png!("evaluation-bar-actual-p1"),
                png!("evaluation-bar-actual-p2"),
                png!("evaluation-survived-p1"),
                png!("evaluation-survived-p2"),
                png!("evaluation-score"),
                png!("evaluation-machinerecord-1"),
                png!("evaluation-machinerecord-2"),
                png!("evaluation-machinerecord-3"),
                png!("evaluation-machinerecord-4"),
                png!("evaluation-machinerecord-5"),
                png!("evaluation-machinerecord-6"),
                png!("evaluation-machinerecord-7"),
                png!("evaluation-machinerecord-8"),
                png!("evaluation-machinerecord-9"),
                png!("evaluation-machinerecord-10"),
                png!("evaluation-personalrecord-1"),
                png!("evaluation-personalrecord-2"),
                png!("evaluation-personalrecord-3"),
                png!("evaluation-personalrecord-4"),
                png!("evaluation-personalrecord-5"),
                png!("evaluation-personalrecord-6"),
                png!("evaluation-personalrecord-7"),
                png!("evaluation-personalrecord-8"),
                png!("evaluation-personalrecord-9"),
                png!("evaluation-personalrecord-10"),
                png!("options-page"),
                png!("options-cursor"),
                png!("options-underline"),
                png!("options-header"),
                png!("options-icon"),
                png!("footer"),
                png!("music-background"),
                png!("music-song"),
                png!("music-section"),
                png!("music-highlight"),
                png!("music-banner-frame"),
                png!("music-banner-mask"),
                png!("music-fallback"),
                png!("music-difficulty"),
                png!("music-difficulty-p1"),
                png!("music-difficulty-p2"),
                png!("music-meter-p1"),
                png!("music-meter-p2"),
                png!("music-feet"),
                png!("music-options"),
                png!("music-header"),
                png!("music-radar"),
                png!("music-radar-labels"),
                png!("music-difficulties"),
                png!("music-stage-1"),
                png!("music-stage-2"),
                png!("music-stage-3"),
                png!("music-stage-4"),
                png!("music-stage-5"),
                png!("music-stage-6"),
                png!("music-stage-event"),
                png!("music-stage-final"),
                png!("music-sort-title"),
                png!("music-sort-artist"),
                png!("music-sort-bpm"),
                png!("music-sort-group"),
                png!("music-sort-popularity"),
                png!("music-sort-grades"),
                png!("stage-1"),
                png!("stage-2"),
                png!("stage-3"),
                png!("stage-4"),
                png!("stage-5"),
                png!("stage-6"),
                png!("stage-final"),
                png!("stage-event"),
                png!("stage-nonstop"),
                png!("stage-oni"),
                png!("stage-endless"),
                png!("stage-underline"),
                EmbeddedPng {
                    key: "stepmania-395/title-background",
                    bytes: include_bytes!("../assets/title-background.png"),
                },
                EmbeddedPng {
                    key: "stepmania-395/title-dance",
                    bytes: include_bytes!("../assets/title-dance.png"),
                },
                EmbeddedPng {
                    key: "stepmania-395/title-pump",
                    bytes: include_bytes!("../assets/title-pump.png"),
                },
                EmbeddedPng {
                    key: "stepmania-395/company",
                    bytes: include_bytes!("../assets/company.png"),
                },
                EmbeddedPng {
                    key: "stepmania-395/company-shadow",
                    bytes: include_bytes!("../assets/company-shadow.png"),
                },
            ],
            texture_needs_repeat_sampler: |_| false,
        }
    }

    fn bundled_music_paths() -> impl Iterator<Item = &'static str> {
        [
            "assets/media/stepmania-395/company.ogg",
            "assets/media/stepmania-395/menu.ogg",
            "assets/media/stepmania-395/name-entry.ogg",
            "assets/media/stepmania-395/ranking.ogg",
            "assets/media/stepmania-395/training.ogg",
        ]
        .into_iter()
    }
}
