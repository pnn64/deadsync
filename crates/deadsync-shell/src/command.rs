use deadsync_online::score_compat as scores;
use deadsync_profile::compat as profile;
use deadsync_profile::{PlayStyle, PlayerSide};
use deadsync_rules::scroll::ScrollSpeedSetting;
use deadsync_theme::views::DensityGraphView as DensityGraphSource;
use deadsync_theme::Screen as Screen;
use deadsync_theme::select_music::DensityGraphSlot;
use deadlib_log::{debug, warn};
use std::path::PathBuf;

pub struct CommandTimingResult {
    #[cfg(test)]
    pub kind: CommandKind,
    pub label: &'static str,
    pub elapsed_ms: f64,
    pub log: CommandTimingLog,
}

pub fn spawn_online_grade_fetch(hash: String) {
    debug!("Fetching online grade for chart hash: {hash}");
    let mut spawned = 0;
    for side in [PlayerSide::P1, PlayerSide::P2] {
        if !profile::is_session_side_joined(side) {
            continue;
        }
        let Some(profile_id) = profile::active_local_profile_id_for_side(side) else {
            continue;
        };
        let profile = profile::get_for_side(side);
        if profile.groovestats_api_key.is_empty() || profile.groovestats_username.is_empty() {
            continue;
        }

        spawned += 1;
        let hash = hash.clone();
        std::thread::spawn(move || {
            if let Err(e) = scores::fetch_and_store_grade(profile_id, profile, hash) {
                warn!("Failed to fetch online grade: {e}");
            }
        });
    }
    if spawned == 0 {
        warn!(
            "Skipping GrooveStats grade fetch: no joined local profile with GrooveStats configured"
        );
    }
}

/// Imperative effects executed by the shell after a screen update.
pub enum Command {
    ExitNow,
    Shutdown,
    SetBanner(Option<PathBuf>),
    SetCdTitle(Option<PathBuf>),
    SetPackBanner(Option<PathBuf>),
    SetWheelItemBackgrounds(Vec<PathBuf>),
    SetDensityGraph {
        slot: DensityGraphSlot,
        chart_opt: Option<DensityGraphSource>,
    },
    FetchOnlineGrade(String),
    PlayMusic {
        path: PathBuf,
        looped: bool,
        volume: f32,
    },
    StopMusic,
    SetDynamicBackground(Option<PathBuf>),
    UpdateScrollSpeed {
        side: PlayerSide,
        setting: ScrollSpeedSetting,
    },
    UpdateSessionMusicRate(f32),
    UpdatePreferredDifficulty(usize),
    UpdateLastPlayed {
        side: PlayerSide,
        play_style: PlayStyle,
        music_path: Option<PathBuf>,
        chart_hash: Option<String>,
        difficulty_index: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandKind {
    ExitNow,
    Shutdown,
    SetBanner,
    SetCdTitle,
    SetPackBanner,
    SetWheelItemBackgrounds,
    SetDensityGraph,
    FetchOnlineGrade,
    PlayMusic,
    StopMusic,
    SetDynamicBackground,
    UpdateScrollSpeed,
    UpdateSessionMusicRate,
    UpdatePreferredDifficulty,
    UpdateLastPlayed,
}

impl Command {
    #[inline(always)]
    pub const fn kind(&self) -> CommandKind {
        match self {
            Self::ExitNow => CommandKind::ExitNow,
            Self::Shutdown => CommandKind::Shutdown,
            Self::SetBanner(_) => CommandKind::SetBanner,
            Self::SetCdTitle(_) => CommandKind::SetCdTitle,
            Self::SetPackBanner(_) => CommandKind::SetPackBanner,
            Self::SetWheelItemBackgrounds(_) => CommandKind::SetWheelItemBackgrounds,
            Self::SetDensityGraph { .. } => CommandKind::SetDensityGraph,
            Self::FetchOnlineGrade(_) => CommandKind::FetchOnlineGrade,
            Self::PlayMusic { .. } => CommandKind::PlayMusic,
            Self::StopMusic => CommandKind::StopMusic,
            Self::SetDynamicBackground(_) => CommandKind::SetDynamicBackground,
            Self::UpdateScrollSpeed { .. } => CommandKind::UpdateScrollSpeed,
            Self::UpdateSessionMusicRate(_) => CommandKind::UpdateSessionMusicRate,
            Self::UpdatePreferredDifficulty(_) => CommandKind::UpdatePreferredDifficulty,
            Self::UpdateLastPlayed { .. } => CommandKind::UpdateLastPlayed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandTimingLog {
    None,
    CommandTiming,
    FrameCost,
    Slow,
}

pub const fn command_label(kind: CommandKind) -> &'static str {
    match kind {
        CommandKind::ExitNow => "ExitNow",
        CommandKind::Shutdown => "Shutdown",
        CommandKind::SetBanner => "SetBanner",
        CommandKind::SetCdTitle => "SetCdTitle",
        CommandKind::SetPackBanner => "SetPackBanner",
        CommandKind::SetWheelItemBackgrounds => "SetWheelItemBackgrounds",
        CommandKind::SetDensityGraph => "SetDensityGraph",
        CommandKind::FetchOnlineGrade => "FetchOnlineGrade",
        CommandKind::PlayMusic => "PlayMusic",
        CommandKind::StopMusic => "StopMusic",
        CommandKind::SetDynamicBackground => "SetDynamicBackground",
        CommandKind::UpdateScrollSpeed => "UpdateScrollSpeed",
        CommandKind::UpdateSessionMusicRate => "UpdateSessionMusicRate",
        CommandKind::UpdatePreferredDifficulty => "UpdatePreferredDifficulty",
        CommandKind::UpdateLastPlayed => "UpdateLastPlayed",
    }
}

pub const fn command_logs_frame_cost(kind: CommandKind) -> bool {
    matches!(
        kind,
        CommandKind::SetBanner
            | CommandKind::SetCdTitle
            | CommandKind::SetPackBanner
            | CommandKind::SetWheelItemBackgrounds
            | CommandKind::SetDensityGraph
            | CommandKind::SetDynamicBackground
            | CommandKind::PlayMusic
    )
}

pub fn command_timing_log(kind: CommandKind, elapsed_ms: f64) -> CommandTimingLog {
    if elapsed_ms >= 100.0 {
        CommandTimingLog::Slow
    } else if elapsed_ms >= 16.7 {
        CommandTimingLog::FrameCost
    } else if command_logs_frame_cost(kind) {
        CommandTimingLog::CommandTiming
    } else {
        CommandTimingLog::None
    }
}

pub fn command_timing_result(kind: CommandKind, elapsed_ms: f64) -> CommandTimingResult {
    CommandTimingResult {
        #[cfg(test)]
        kind,
        label: command_label(kind),
        elapsed_ms,
        log: command_timing_log(kind, elapsed_ms),
    }
}

pub fn log_command_timing_for_screen(timing: CommandTimingResult, screen: Screen) {
    match timing.log {
        CommandTimingLog::Slow => {
            warn!(
                "Slow command: {} took {:.2}ms on screen {:?}",
                timing.label, timing.elapsed_ms, screen
            );
        }
        CommandTimingLog::FrameCost => {
            debug!(
                "Frame-cost command: {} took {:.2}ms on screen {:?}",
                timing.label, timing.elapsed_ms, screen
            );
        }
        CommandTimingLog::CommandTiming => {
            debug!(
                "Command timing: {} took {:.2}ms on screen {:?}",
                timing.label, timing.elapsed_ms, screen
            );
        }
        CommandTimingLog::None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_timing_logs_match_command_cost() {
        assert_eq!(command_label(CommandKind::SetBanner), "SetBanner");
        assert!(command_logs_frame_cost(CommandKind::SetBanner));
        assert!(command_logs_frame_cost(CommandKind::PlayMusic));
        assert!(!command_logs_frame_cost(CommandKind::UpdateLastPlayed));
        assert_eq!(
            command_timing_log(CommandKind::UpdateLastPlayed, 1.0),
            CommandTimingLog::None,
        );
        assert_eq!(
            command_timing_log(CommandKind::SetBanner, 1.0),
            CommandTimingLog::CommandTiming,
        );
        assert_eq!(
            command_timing_log(CommandKind::UpdateLastPlayed, 16.7),
            CommandTimingLog::FrameCost,
        );
        assert_eq!(
            command_timing_log(CommandKind::UpdateLastPlayed, 100.0),
            CommandTimingLog::Slow,
        );
        let timing = command_timing_result(CommandKind::SetBanner, 1.0);
        assert_eq!(timing.kind, CommandKind::SetBanner);
        assert_eq!(timing.label, "SetBanner");
        assert_eq!(timing.log, CommandTimingLog::CommandTiming);
    }
}
