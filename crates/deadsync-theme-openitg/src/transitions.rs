use deadlib_present::actors::Actor;
use deadsync_theme::{
    Screen, ThemeTransitionAudio, ThemeTransitions, TransitionKind, TransitionMusic,
};

use crate::{OpenItgTheme, evaluation, menu, player_options, presentation};

const DEFAULT_TRANSITION_SECONDS: f32 = 0.3;

impl ThemeTransitions for OpenItgTheme {
    type Actor = Actor;
    type EntryContext<'a> = ();

    fn transition_kind(from: Self::Screen, to: Self::Screen) -> TransitionKind {
        if (from, to) == (Screen::Init, Screen::Menu) {
            TransitionKind::Direct
        } else if from == Screen::Menu || to == Screen::Menu {
            TransitionKind::Actors
        } else {
            TransitionKind::Global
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
            _ => DEFAULT_TRANSITION_SECONDS,
        }
    }

    fn skip_global_entry_fade(_from: Self::Screen, _to: Self::Screen) -> bool {
        false
    }

    fn out_transition(from: Self::Screen, _to: Self::Screen) -> (Vec<Self::Actor>, f32) {
        match from {
            // The title actors fade themselves using the shared clock.
            Screen::Menu => (Vec::new(), menu::EXIT_SECONDS),
            Screen::PlayerOptions => (
                vec![presentation::black_fade(
                    player_options::TRANSITION_SECONDS,
                    false,
                )],
                player_options::TRANSITION_SECONDS,
            ),
            Screen::Gameplay | Screen::Practice | Screen::Init => (Vec::new(), 0.0),
            Screen::Evaluation => (Vec::new(), evaluation::DEPARTURE_SECONDS),
            _ => (
                vec![presentation::black_fade(DEFAULT_TRANSITION_SECONDS, false)],
                DEFAULT_TRANSITION_SECONDS,
            ),
        }
    }

    fn in_transition(screen: Self::Screen, (): Self::EntryContext<'_>) -> (Vec<Self::Actor>, f32) {
        match screen {
            Screen::Menu => (Vec::new(), menu::ENTRY_SECONDS),
            Screen::PlayerOptions => (Vec::new(), player_options::ENTRY_SECONDS),
            Screen::Gameplay | Screen::Practice | Screen::Init | Screen::GameOver => {
                (Vec::new(), 0.0)
            }
            Screen::Evaluation => (Vec::new(), DEFAULT_TRANSITION_SECONDS),
            _ => (
                vec![presentation::black_fade(DEFAULT_TRANSITION_SECONDS, true)],
                DEFAULT_TRANSITION_SECONDS,
            ),
        }
    }
}

impl ThemeTransitionAudio for OpenItgTheme {
    type AudioContext = bool;

    fn transition_audio(
        from: Screen,
        to: Screen,
        _kind: TransitionKind,
        music_enabled: bool,
    ) -> TransitionMusic {
        if matches!(
            (from, to),
            (Screen::SelectMusic, Screen::PlayerOptions)
                | (Screen::PlayerOptions, Screen::SelectMusic)
        ) {
            return TransitionMusic::Keep;
        }
        match to {
            Screen::Initials if music_enabled => TransitionMusic::Play {
                path: "assets/media/openitg/ranking.ogg".into(),
                looping: true,
            },
            Screen::Menu
            | Screen::Options
            | Screen::Init
            | Screen::GameOver
            | Screen::EvaluationSummary
            | Screen::SelectProfile
            | Screen::SelectStyle
            | Screen::SelectPlayMode
            | Screen::SelectCourse => TransitionMusic::Stop,
            _ => TransitionMusic::Keep,
        }
    }

    fn stop_screen_sfx_on_exit(_from: Screen, _to: Screen) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_kinds_and_audio_use_native_openitg_policy() {
        assert_eq!(
            OpenItgTheme::transition_kind(Screen::Init, Screen::Menu),
            TransitionKind::Direct
        );
        assert_eq!(
            OpenItgTheme::transition_kind(Screen::Menu, Screen::SelectProfile),
            TransitionKind::Actors
        );
        assert_eq!(
            OpenItgTheme::transition_kind(Screen::Evaluation, Screen::SelectMusic),
            TransitionKind::Global
        );
        assert_eq!(
            OpenItgTheme::transition_audio(
                Screen::SelectMusic,
                Screen::PlayerOptions,
                TransitionKind::Global,
                true,
            ),
            TransitionMusic::Keep
        );
        assert_eq!(
            OpenItgTheme::transition_audio(
                Screen::EvaluationSummary,
                Screen::Initials,
                TransitionKind::Global,
                true,
            ),
            TransitionMusic::Play {
                path: "assets/media/openitg/ranking.ogg".into(),
                looping: true,
            }
        );
        assert_eq!(
            OpenItgTheme::transition_audio(
                Screen::Evaluation,
                Screen::Menu,
                TransitionKind::Actors,
                true,
            ),
            TransitionMusic::Stop
        );
    }
}
