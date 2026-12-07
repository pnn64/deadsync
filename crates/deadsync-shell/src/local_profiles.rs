use deadsync_config as config;
use deadsync_profile::app_runtime as profile_runtime;
use deadsync_profile::compat as profile;
use deadsync_profile::picker::{ProfilePickerEntryView, ProfilePickerView};
use deadsync_profile::{ActiveProfile, NoteSkin, PLAYER_SLOTS, PlayerOptionsData, PlayerSide};
use deadsync_rules::scroll::ScrollSpeedSetting;
use deadsync_theme::app_requests::LocalProfileEvent;
use deadsync_theme::profile_picker::{LocalProfileView, ManageLocalProfilesView};
use std::str::FromStr;

pub(crate) fn configured_default_profiles() -> [Option<String>; PLAYER_SLOTS] {
    let (p1, p2) = config::runtime::default_profiles();
    [p1, p2]
}

pub(crate) fn machine_player_options_fallback() -> PlayerOptionsData {
    PlayerOptionsData {
        noteskin: NoteSkin::new(&config::runtime::machine_default_noteskin()),
        pad_light_brightness: config::runtime::get().smx_default_light_brightness.min(100),
        ..PlayerOptionsData::default()
    }
}

pub fn view() -> ManageLocalProfilesView {
    let config = config::runtime::get();
    let defaults = configured_default_profiles();
    ManageLocalProfilesView {
        profiles: profile::scan_local_profiles()
            .into_iter()
            .map(|profile| LocalProfileView {
                id: profile.id,
                display_name: profile.display_name,
            })
            .collect(),
        default_profile_ids: [
            profile_runtime::default_local_profile_id_for_side(&defaults, PlayerSide::P1),
            profile_runtime::default_local_profile_id_for_side(&defaults, PlayerSide::P2),
        ],
        dedicated_three_key_nav: config.three_key_navigation && config.only_dedicated_menu_buttons,
    }
}

pub fn picker_view() -> ProfilePickerView {
    let config = config::runtime::get();
    let default_options = profile::new_profile_player_options();
    let guest_options = profile::guest_player_options();
    let default_speed_mod = default_options.scroll_speed.to_string();
    let default_scroll_option = default_options.scroll_option;
    let player_options_section =
        deadsync_profile::player_options_section(profile::get_session_play_style());
    let profiles = profile::scan_local_profiles()
        .into_iter()
        .map(|summary| {
            let ini_path = profile::local_profile_dir_for_id(&summary.id).join("profile.ini");
            let content = std::fs::read_to_string(&ini_path).ok();
            let ini = content
                .as_deref()
                .map(deadlib_platform::ini::borrowed_ini_sections)
                .unwrap_or_default();
            let section = ini.get(player_options_section);
            let get_player_option = |key: &str| section.and_then(|values| values.get(key).copied());
            let speed_mod = get_player_option("ScrollSpeed")
                .map(|raw| {
                    let trimmed = raw.trim();
                    ScrollSpeedSetting::from_str(trimmed)
                        .map(|setting| format!("{setting}"))
                        .unwrap_or_else(|_| trimmed.to_owned())
                })
                .unwrap_or_else(|| default_speed_mod.clone());
            let scroll_option = get_player_option("Scroll")
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(|| {
                    let reverse = get_player_option("ReverseScroll")
                        .and_then(|value| value.parse::<u8>().ok())
                        .is_some_and(|value| value != 0);
                    if reverse {
                        deadsync_profile::ScrollOption::Reverse
                    } else {
                        default_scroll_option
                    }
                });
            let mini_indicator = get_player_option("MiniIndicator")
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(|| {
                    let subtractive = get_player_option("SubtractiveScoring")
                        .and_then(parse_ini_bool)
                        .unwrap_or(false);
                    let pacemaker = get_player_option("Pacemaker")
                        .and_then(parse_ini_bool)
                        .unwrap_or(false);
                    if subtractive {
                        deadsync_profile::MiniIndicator::SubtractiveScoring
                    } else if pacemaker {
                        deadsync_profile::MiniIndicator::Pacemaker
                    } else {
                        default_options.mini_indicator
                    }
                });
            let noteskin = get_player_option("NoteSkin")
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(|| default_options.noteskin.clone());
            let judgment = get_player_option("JudgmentGraphic")
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(|| default_options.judgment_graphic.clone());
            let total_songs_played =
                deadsync_online::score_compat::total_songs_played_for_profile(&summary.id);
            ProfilePickerEntryView {
                id: summary.id,
                display_name: summary.display_name,
                speed_mod,
                avatar_key: summary
                    .avatar_path
                    .map(|path| path.to_string_lossy().into_owned()),
                total_songs_played,
                scroll_option,
                mini_indicator,
                noteskin,
                judgment,
            }
        })
        .collect();
    let defaults = configured_default_profiles();
    ProfilePickerView {
        game: config.game_flag,
        guest: ProfilePickerEntryView {
            id: String::new(),
            display_name: String::new(),
            speed_mod: guest_options.scroll_speed.to_string(),
            avatar_key: None,
            total_songs_played: 0,
            scroll_option: guest_options.scroll_option,
            mini_indicator: guest_options.mini_indicator,
            noteskin: guest_options.noteskin,
            judgment: guest_options.judgment_graphic,
        },
        profiles,
        default_profiles: [
            profile_runtime::default_profile_for_side(&defaults, PlayerSide::P1),
            profile_runtime::default_profile_for_side(&defaults, PlayerSide::P2),
        ],
        three_key_navigation: config.three_key_navigation,
    }
}

fn parse_ini_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

pub fn create(display_name: &str) -> LocalProfileEvent {
    let result = profile_runtime::create_local_profile(
        display_name,
        &profile::new_profile_player_options(),
        configured_default_profiles(),
        config::runtime_update::update_default_profiles,
    )
    .map_err(|error| {
        deadlib_log::warn!("Failed to create local profile: {error}");
    });
    LocalProfileEvent::Created {
        result,
        view: view(),
    }
}

pub fn rename(profile_id: &str, display_name: &str) -> LocalProfileEvent {
    let result = profile::rename_local_profile(profile_id, display_name).map_err(|error| {
        deadlib_log::warn!("Failed to rename local profile {profile_id}: {error}");
    });
    LocalProfileEvent::Renamed {
        profile_id: profile_id.to_owned(),
        result,
        view: view(),
    }
}

pub fn set_default(side: PlayerSide, profile_id: String) -> LocalProfileEvent {
    profile_runtime::update_default_profile_for_side(
        configured_default_profiles(),
        side,
        &ActiveProfile::Local { id: profile_id },
        config::runtime_update::update_default_profiles,
    );
    LocalProfileEvent::DefaultSet { view: view() }
}

pub fn delete(profile_id: &str) -> LocalProfileEvent {
    let result = delete_profile(profile_id).map_err(|error| {
        deadlib_log::warn!("Failed to delete local profile {profile_id}: {error}");
    });
    LocalProfileEvent::Deleted {
        result,
        view: view(),
    }
}

pub(crate) fn delete_profile(profile_id: &str) -> std::io::Result<()> {
    profile_runtime::delete_local_profile_with_defaults(
        profile_id,
        configured_default_profiles(),
        config::runtime_update::update_default_profiles,
    )
}
