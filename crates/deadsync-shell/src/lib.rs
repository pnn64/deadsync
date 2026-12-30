// Source-level architecture guards intentionally distinguish crate-private adapters.
#![allow(clippy::redundant_pub_crate)]

pub mod app;

mod apply_replaygain;
mod coin;
mod command;
mod content_reload;
mod course;
mod diagnostics;
mod dynamic_media;
mod frame_pacing_trace;
mod frame_stats;
mod frame_stutter;
pub mod gameplay_entry;
mod gameplay_prewarm;
mod gameplay_runtime;
mod graphics;
mod heart_rate;
mod input;
mod input_backend;
mod input_delivery;
mod input_trace;
mod interaction;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod keyboard_handover;
mod latest_worker_value;
mod twitch;
mod lighting;
pub mod live_case;
mod local_profiles;
mod main_menu;
mod mounted_content_browser;
mod mounted_evaluation;
mod mounted_options;
mod mounted_pad_config;
mod mounted_player_options;
mod mounted_post_song;
mod mounted_profile_picker;
mod mounted_select_course;
mod mounted_select_music;
mod mounted_selection_flow;
mod mounted_service_screens;
pub mod mounted_theme;
mod title_menu;
mod mappings;
mod navigation;
mod offset_prompt;
mod options_runtime;
mod overlays;
mod pad_config;
mod player_options;
mod post_song;
mod post_game;
mod profile_import;
mod profile_load;
mod profile_session;
mod qr_login;
mod requestline;
mod restart;
mod runtime;
mod score_import;
mod screen_flow;
mod screenshot;
mod select_flow;
mod select_music;
mod session;
mod session_results;
mod smx_config;
mod song_loading;
mod song_search;
mod standard_selection;
mod stutter_diag;
mod sync_analysis;
mod sync_analysis_cache;
mod transition_effects;
mod window;
mod window_state;
mod workshop;

pub(crate) use command::Command;
pub(crate) use course::CourseRunState;
pub(crate) use deadsync_theme::views::FrameStatsSample;
pub(crate) use frame_pacing_trace::GameplayPacingTrace;
pub(crate) use frame_stats::FrameStatsController;
pub(crate) use input::UserEvent;
pub(crate) use input_trace::GameplayInputTrace;
#[cfg(test)]
pub(crate) use interaction::ExitIntent;
pub(crate) use interaction::ShellInteractionState;
pub(crate) use runtime::ShellState;
pub(crate) use session::SessionState;
pub(crate) use stutter_diag::StutterDiagRecorder;

pub(crate) use deadsync_theme::Screen as ThemeScreen;
pub(crate) type TransitionState = deadsync_theme::TransitionState<ThemeScreen>;

#[cfg(test)]
#[path = "../../../src/theme_registry.rs"]
mod theme_registry;

#[cfg(test)]
mod tests {
    pub(crate) fn init_paths() {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let data =
                std::env::temp_dir().join(format!("deadsync-shell-paths-{}", std::process::id()));
            let bundle = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(std::path::Path::parent)
                .expect("crate is under the workspace crates directory")
                .to_path_buf();
            let dirs = deadsync_config::dirs::AppDirs {
                cache_dir: data.join("cache"),
                data_dir: data,
                exe_dir: bundle,
                portable: false,
            };
            dirs.ensure_dirs_exist();
            crate::app::init_paths(&dirs).expect("initialize test services");
        });
    }
}

#[cfg(test)]
mod gameplay_regression_tests;
