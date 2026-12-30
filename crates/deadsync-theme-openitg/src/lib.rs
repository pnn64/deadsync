//! OpenITG-inspired presentation for DeadSync's shared game and session flow.

mod demonstration;
mod evaluation;
mod gameplay;
mod gameplay_outro;
mod gameplay_screen;
mod intro;
mod menu;
mod option_explanation;
mod play_selection;
mod player_options;
mod post_game;
mod presentation;
mod profile_picker;
mod resources;
mod select_music;
mod selection_presentation;
mod stage_loading;
mod stage_mount;
mod startup;
mod system_options;

use deadlib_present::actors::Actor;
use deadsync_theme::{Screen, Theme, ThemeScreenId, ThemeTransitions, TransitionKind};

pub use demonstration::{OpenItgTrainingFeedback, push_training_underlay};
pub use evaluation::{EVALUATION_OVERVIEW_SETTLED_SECONDS, OpenItgEvaluation};
pub use gameplay::GAMEPLAY_HUD;
pub use gameplay_outro::GameplayOutro;
pub use intro::{OpenItgDemonstration, OpenItgIntro, OpenItgIntroMedia};
pub use menu::MenuState;
pub use play_selection::{PlaySelectionCarousel, push_profile_load_actors};
pub use player_options::OpenItgPlayerOptions;
pub use post_game::OpenItgSessionEnd;
pub use profile_picker::push_profile_picker_actors;
pub use select_music::{
    WHEEL_BANNER_FADE, WHEEL_TO_PLAYER_OPTIONS_SECONDS, WheelBannerFrame, WheelBannerMotion,
    push_select_course_actors, push_select_music_actors,
};
pub use selection_presentation::OpenItgSelectionPresentation;
pub use stage_loading::push_stage_loading_actors;
pub use stage_mount::OpenItgStagePresentation;
pub use startup::OpenItgStartup;
pub use system_options::OpenItgSystemOptions;

/// The OpenITG-inspired theme.
pub struct OpenItgTheme;

impl Theme for OpenItgTheme {
    type Screen = Screen;
    type RuntimeRequest = std::convert::Infallible;

    fn screen_id(screen: Self::Screen) -> ThemeScreenId {
        ThemeScreenId::new(match screen {
            Screen::Init => "ScreenAttract",
            Screen::Options => "ScreenOptionsMenu",
            _ => screen.current_screen_file_name(),
        })
    }
}

impl ThemeTransitions for OpenItgTheme {
    type Actor = Actor;
    type EntryContext<'a> = ();

    fn transition_kind(from: Self::Screen, to: Self::Screen) -> TransitionKind {
        if matches!(from, Screen::Menu | Screen::PlayerOptions)
            || matches!(to, Screen::Menu | Screen::PlayerOptions)
        {
            TransitionKind::Actors
        } else {
            TransitionKind::Direct
        }
    }

    fn actor_entry_duration(screen: Self::Screen) -> Option<f32> {
        match screen {
            Screen::Menu => Some(menu::ENTRY_SECONDS),
            Screen::PlayerOptions => Some(player_options::ENTRY_SECONDS),
            _ => None,
        }
    }

    fn actor_exit_duration(screen: Self::Screen) -> f32 {
        match screen {
            Screen::Menu => menu::EXIT_SECONDS,
            Screen::PlayerOptions => player_options::TRANSITION_SECONDS,
            _ => 0.0,
        }
    }

    fn skip_global_entry_fade(_from: Self::Screen, _to: Self::Screen) -> bool {
        false
    }

    fn out_transition(from: Self::Screen, _to: Self::Screen) -> (Vec<Self::Actor>, f32) {
        let duration = Self::actor_exit_duration(from);
        let actors = if from == Screen::PlayerOptions {
            vec![presentation::black_fade(duration, false)]
        } else {
            // The title actors fade themselves using the shared clock.
            Vec::new()
        };
        (actors, duration)
    }

    fn in_transition(screen: Self::Screen, (): Self::EntryContext<'_>) -> (Vec<Self::Actor>, f32) {
        let duration = Self::actor_entry_duration(screen).unwrap_or_default();
        (Vec::new(), duration)
    }
}

const OPENITG_JUDGMENT_RGBA: [[f32; 4]; 6] = [
    deadlib_present::color::rgba_hex("#21CCE8"),
    deadlib_present::color::rgba_hex("#FBBE03"),
    deadlib_present::color::rgba_hex("#56FF48"),
    deadlib_present::color::rgba_hex("#B45CFF"),
    deadlib_present::color::rgba_hex("#C9855E"),
    deadlib_present::color::rgba_hex("#FF3030"),
];

const OPENITG_JUDGMENT_PALETTE: deadsync_theme::color::JudgmentPalette =
    deadsync_theme::color::JudgmentPalette::new(
        [
            OPENITG_JUDGMENT_RGBA[0],
            deadlib_present::color::rgba_hex("#FFFFFF"),
            OPENITG_JUDGMENT_RGBA[1],
            OPENITG_JUDGMENT_RGBA[2],
            OPENITG_JUDGMENT_RGBA[3],
            OPENITG_JUDGMENT_RGBA[4],
            OPENITG_JUDGMENT_RGBA[5],
        ],
        [
            deadlib_present::color::rgba_hex("#0C4E59"),
            deadlib_present::color::rgba_hex("#595959"),
            deadlib_present::color::rgba_hex("#594301"),
            deadlib_present::color::rgba_hex("#1E5919"),
            deadlib_present::color::rgba_hex("#3F2059"),
            deadlib_present::color::rgba_hex("#593B29"),
            deadlib_present::color::rgba_hex("#591010"),
        ],
        [
            deadlib_present::color::rgba_hex("#08363E"),
            deadlib_present::color::rgba_hex("#444444"),
            deadlib_present::color::rgba_hex("#433301"),
            deadlib_present::color::rgba_hex("#174413"),
            deadlib_present::color::rgba_hex("#301844"),
            deadlib_present::color::rgba_hex("#352319"),
            deadlib_present::color::rgba_hex("#440C0C"),
        ],
    );

impl deadsync_theme::color::ThemeJudgmentPalette for OpenItgTheme {
    const JUDGMENT_PRESET: deadsync_theme::color::JudgmentPalettePreset =
        deadsync_theme::color::JudgmentPalettePreset {
            id: "openitg",
            name: "OpenITG",
            palette: OPENITG_JUDGMENT_PALETTE,
            dim_peaks: [0x59, 0x44],
        };
}

impl deadsync_theme::color::ThemePalette for OpenItgTheme {
    const JUDGMENT_RGBA: [[f32; 4]; 6] = OPENITG_JUDGMENT_RGBA;

    fn accent_rgba(_active_color_index: i32) -> [f32; 4] {
        deadlib_present::color::rgba_hex("#FBBE03")
    }

    fn underglow_rgba(_active_color_index: i32, lone_pad: bool) -> [[f32; 4]; 2] {
        let p1 = deadlib_present::color::rgba_hex("#FBBE03");
        let p2 = if lone_pad {
            p1
        } else {
            deadlib_present::color::rgba_hex("#56FF48")
        };
        [p1, p2]
    }

    fn difficulty_rgba(
        difficulty_name: &str,
        _active_color_index: i32,
        _scheme: deadsync_theme::color::DifficultyColorScheme,
    ) -> [f32; 4] {
        const COLORS: [[f32; 4]; 6] = [
            deadlib_present::color::rgba_hex("#E2ABF5"),
            deadlib_present::color::rgba_hex("#B2FFB5"),
            deadlib_present::color::rgba_hex("#F2F2AA"),
            deadlib_present::color::rgba_hex("#EBA4AB"),
            deadlib_present::color::rgba_hex("#AADCF2"),
            deadlib_present::color::rgba_hex("#F7F7F7"),
        ];
        let (row, _, _) = select_music::difficulty_style(difficulty_name);
        COLORS[row.min(COLORS.len() - 1)]
    }
}
