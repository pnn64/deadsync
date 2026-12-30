//! Native Rust presentation using the bundled StepMania 3.95 theme assets.

mod evaluation;
mod gameplay;
mod gameplay_transition;
mod intro;
mod menu;
mod options;
mod play_selection;
mod post_game;
mod presentation;
mod radar;
mod ranking;
mod resources;
mod select_music;
mod selection;
mod stage;
mod stage_presentation;
mod startup;
mod training_pad;
mod transitions;
mod tutorial;

use deadsync_theme::{
    Screen, Theme, ThemeScreenId, ThemeTransitionAudio, TransitionKind, TransitionMusic,
};

pub use intro::StepManiaIntro;
pub use menu::MenuState;
pub use options::{StepManiaPlayerOptions, StepManiaSystemOptions};
pub use post_game::StepManiaSessionEnd;
pub use select_music::StepManiaMusicWheel;
pub use stage::StepManiaStageCard;
pub use stage_presentation::StepManiaStagePresentation;
pub use startup::StepManiaStartup;

pub struct StepManiaTheme;

impl ThemeTransitionAudio for StepManiaTheme {
    type AudioContext = bool;

    fn transition_audio(
        from: Screen,
        to: Screen,
        _kind: TransitionKind,
        music_enabled: bool,
    ) -> TransitionMusic {
        match to {
            Screen::Menu
            | Screen::Options
            | Screen::Init
            | Screen::GameOver
            | Screen::EvaluationSummary => TransitionMusic::Stop,
            Screen::Initials if music_enabled => TransitionMusic::Play {
                path: "assets/media/stepmania-395/name-entry.ogg".into(),
                looping: true,
            },
            Screen::SelectProfile | Screen::SelectStyle | Screen::SelectPlayMode
                if music_enabled =>
            {
                if matches!(
                    from,
                    Screen::SelectProfile
                        | Screen::ProfileLoad
                        | Screen::SelectStyle
                        | Screen::SelectPlayMode
                ) {
                    return TransitionMusic::Keep;
                }
                TransitionMusic::Play {
                    path: "assets/media/stepmania-395/menu.ogg".into(),
                    looping: true,
                }
            }
            _ => TransitionMusic::Keep,
        }
    }

    fn stop_screen_sfx_on_exit(_from: Screen, _to: Screen) -> bool {
        true
    }

    fn entry_sound(screen: Screen) -> Option<&'static str> {
        match screen {
            Screen::SelectProfile
            | Screen::SelectStyle
            | Screen::SelectPlayMode
            | Screen::SelectMusic
            | Screen::SelectCourse
            | Screen::Options
            | Screen::PlayerOptions => Some(resources::SWOOSH),
            Screen::Evaluation | Screen::EvaluationSummary => Some(resources::RESULT_SWOOSH),
            _ => None,
        }
    }

    fn exit_sound(from: Screen, _to: Screen) -> Option<&'static str> {
        match from {
            Screen::SelectProfile
            | Screen::SelectStyle
            | Screen::SelectPlayMode
            | Screen::Options
            | Screen::PlayerOptions => Some(resources::SWOOSH),
            Screen::Evaluation | Screen::EvaluationSummary => Some(resources::RESULT_SWOOSH),
            _ => None,
        }
    }
}

impl Theme for StepManiaTheme {
    type Screen = Screen;
    type RuntimeRequest = std::convert::Infallible;

    fn screen_id(screen: Screen) -> ThemeScreenId {
        ThemeScreenId::new(screen.current_screen_file_name())
    }
}

const STEPMANIA_JUDGMENT_RGBA: [[f32; 4]; 6] = [
    deadlib_present::color::rgba_hex("#21CCE8"),
    deadlib_present::color::rgba_hex("#F7D828"),
    deadlib_present::color::rgba_hex("#5CE05C"),
    deadlib_present::color::rgba_hex("#4D94FF"),
    deadlib_present::color::rgba_hex("#D97A36"),
    deadlib_present::color::rgba_hex("#FF3030"),
];

const STEPMANIA_JUDGMENT_PALETTE: deadsync_theme::color::JudgmentPalette =
    deadsync_theme::color::JudgmentPalette::new(
        [
            STEPMANIA_JUDGMENT_RGBA[0],
            deadlib_present::color::rgba_hex("#FFFFFF"),
            STEPMANIA_JUDGMENT_RGBA[1],
            STEPMANIA_JUDGMENT_RGBA[2],
            STEPMANIA_JUDGMENT_RGBA[3],
            STEPMANIA_JUDGMENT_RGBA[4],
            STEPMANIA_JUDGMENT_RGBA[5],
        ],
        [
            deadlib_present::color::rgba_hex("#0C4E59"),
            deadlib_present::color::rgba_hex("#595959"),
            deadlib_present::color::rgba_hex("#594E0E"),
            deadlib_present::color::rgba_hex("#245924"),
            deadlib_present::color::rgba_hex("#1B3459"),
            deadlib_present::color::rgba_hex("#593216"),
            deadlib_present::color::rgba_hex("#591010"),
        ],
        [
            deadlib_present::color::rgba_hex("#08363E"),
            deadlib_present::color::rgba_hex("#444444"),
            deadlib_present::color::rgba_hex("#443B0B"),
            deadlib_present::color::rgba_hex("#1C441C"),
            deadlib_present::color::rgba_hex("#152844"),
            deadlib_present::color::rgba_hex("#442611"),
            deadlib_present::color::rgba_hex("#440C0C"),
        ],
    );

impl deadsync_theme::color::ThemeJudgmentPalette for StepManiaTheme {
    const JUDGMENT_PRESET: deadsync_theme::color::JudgmentPalettePreset =
        deadsync_theme::color::JudgmentPalettePreset {
            id: "stepmania-395",
            name: "StepMania 3.95",
            palette: STEPMANIA_JUDGMENT_PALETTE,
            dim_peaks: [0x59, 0x44],
        };
}

impl deadsync_theme::color::ThemePalette for StepManiaTheme {
    const JUDGMENT_RGBA: [[f32; 4]; 6] = STEPMANIA_JUDGMENT_RGBA;

    fn accent_rgba(_active_color_index: i32) -> [f32; 4] {
        [0.2, 0.75, 1.0, 1.0]
    }

    fn underglow_rgba(_active_color_index: i32, lone_pad: bool) -> [[f32; 4]; 2] {
        let p1 = [0.2, 0.6, 1.0, 1.0];
        let p2 = if lone_pad { p1 } else { [1.0, 0.2, 0.2, 1.0] };
        [p1, p2]
    }

    fn difficulty_rgba(
        difficulty_name: &str,
        _active_color_index: i32,
        _scheme: deadsync_theme::color::DifficultyColorScheme,
    ) -> [f32; 4] {
        select_music::difficulty_color(difficulty_name)
    }
}
