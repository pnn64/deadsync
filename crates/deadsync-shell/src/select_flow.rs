use crate::mounted_selection_flow::SelectFlowHostRuntime;
use deadsync_config as config;
use deadsync_profile::{PlayerSide, compat as profile};
use deadsync_theme::selection::SelectFlowPlayerView;

fn player_view(side: PlayerSide) -> SelectFlowPlayerView {
    let player = profile::get_for_side(side);
    SelectFlowPlayerView {
        joined: profile::is_session_side_joined(side),
        guest: profile::is_session_side_guest(side),
        display_name: player.display_name,
        avatar_texture_key: player.avatar_texture_key,
    }
}

pub(crate) fn players_view() -> [SelectFlowPlayerView; 2] {
    [player_view(PlayerSide::P1), player_view(PlayerSide::P2)]
}

pub(crate) fn runtime_view() -> SelectFlowHostRuntime {
    let cfg = config::runtime::get();
    let session = profile::get_session_snapshot();
    SelectFlowHostRuntime {
        primary_side: deadsync_profile::player_side_index(session.player_side),
        players: players_view(),
        game: cfg.game_flag,
        play_style: profile::get_session_play_style(),
        play_mode: profile::get_session_play_mode(),
        premium_free_available: cfg.coin.premium_free_available(),
        color_index: cfg.theme_color,
    }
}
