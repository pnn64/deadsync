use super::super::*;


#[inline(always)]
pub(in crate::screens::select_music) fn allow_gs_fetch_for_selection(state: &State) -> bool {
    (state.chance_lock_velocity.is_some()
        || (state.nav_key_held_direction.is_none()
            && state.wheel_offset_from_selection.abs() < 0.0001))
        && state.time_since_selection_change >= PREVIEW_DELAY_SECONDS
}

#[inline(always)]
pub(in crate::screens::select_music) const fn delayed_selection_updates_blocked(state: &State) -> bool {
    state.song_delete_prompt.is_some()
        || state.select_music_menu.is_visible()
        || !matches!(
            state.song_search,
            select_music_menu::SongSearchState::Hidden
        )
        || !matches!(
            state.leaderboard,
            select_music_menu::LeaderboardOverlayState::Hidden
        )
        || !matches!(
            state.downloads_overlay,
            select_music_menu::DownloadsOverlayState::Hidden
        )
        || !matches!(
            state.srpg_shop_overlay,
            select_music_menu::SrpgShopOverlayState::Hidden
        )
        || !matches!(state.lobby_overlay, lobby_overlay::OverlayState::Hidden)
        || !matches!(
            state.pack_sync_overlay,
            crate::screens::pack_sync::OverlayState::Hidden
        )
        || !matches!(state.sync_overlay, SyncOverlayState::Hidden)
        || !matches!(
            state.replay_overlay,
            select_music_menu::ReplayOverlayState::Hidden
        )
        || state.profile_switch_overlay.is_some()
        || state.test_input_overlay_visible
        || state.pad_config_overlay_visible
}

#[inline(always)]
pub(in crate::screens::select_music) fn maybe_refresh_select_music_leaderboard(
    last_refreshed_hash: &mut Option<String>,
    side: profile_data::PlayerSide,
    chart_hash: Option<&str>,
    online_active: bool,
) -> Option<ThemeEffect> {
    let Some(chart_hash) = chart_hash else {
        return None;
    };
    if last_refreshed_hash.as_deref() == Some(chart_hash) || !online_active {
        return None;
    }
    *last_refreshed_hash = Some(chart_hash.to_string());
    Some(ThemeEffect::Runtime(
        crate::SimplyLoveRuntimeRequest::Online(
            crate::SimplyLoveOnlineRequest::RefreshPlayerLeaderboard {
                chart_hash: chart_hash.to_string(),
                side,
                max_entries: SELECT_MUSIC_LEADERBOARD_NUM_ENTRIES,
            },
        ),
    ))
}


#[inline(always)]
pub(in crate::screens::select_music) fn selected_chart_cache_matches(state: &State, play_style: profile_data::PlayStyle) -> bool {
    let Some(song) = focused_song(state) else {
        return false;
    };
    state
        .cached_song
        .as_ref()
        .is_some_and(|cached_song| Arc::ptr_eq(cached_song, song))
        && state.cached_chart_type == play_style.chart_type()
}

pub(in crate::screens::select_music) fn immediate_selected_charts(
    state: &State,
    play_style: profile_data::PlayStyle,
) -> [Option<&ChartData>; 2] {
    let Some(song) = focused_song(state) else {
        return [None, None];
    };
    if !selected_chart_cache_matches(state, play_style) {
        return [None, None];
    }
    let p1 = state
        .cached_chart_ix_p1
        .and_then(|chart_ix| song.charts.get(chart_ix));
    let p2 = play_style
        .is_versus()
        .then(|| {
            state
                .cached_chart_ix_p2
                .and_then(|chart_ix| song.charts.get(chart_ix))
        })
        .flatten();
    [p1, p2]
}

/// Compact exact identity for the inputs used to build the fixed wheel
/// request. Score/profile generations remain shell-owned and are checked
/// alongside this token.
pub type MusicWheelRuntimeToken =
    deadsync_theme::select_music::MusicWheelRuntimeToken<profile_data::PlayStyle>;

pub fn music_wheel_runtime_token(state: &State) -> MusicWheelRuntimeToken {
    let play_style = state.session.play_style;
    MusicWheelRuntimeToken {
        content_generation: state.wheel_content_generation,
        selected_index: state.selected_index,
        preferred_difficulty: [
            state.preferred_difficulty_index,
            state.p2_preferred_difficulty_index,
        ],
        cached_chart_ix: [state.cached_chart_ix_p1, state.cached_chart_ix_p2],
        chart_cache_matches: selected_chart_cache_matches(state, play_style),
        play_style,
        fetch_allowed: allow_gs_fetch_for_selection(state),
        wheel_policy_bits: state.policy.wheel.token_bits(),
        show_golf_pars: state.policy.presentation.show_golf_pars,
    }
}

pub fn scorebox_runtime_request(state: &State) -> SelectMusicScoreboxRequest<'_> {
    let charts = immediate_selected_charts(state, state.session.play_style);
    SelectMusicScoreboxRequest {
        chart_hashes: charts.map(|chart| chart.map(|chart| chart.short_hash.as_str())),
        leaderboards_allowed: allow_gs_fetch_for_selection(state),
        max_entries: SELECT_MUSIC_LEADERBOARD_NUM_ENTRIES,
    }
}

pub fn leaderboard_runtime_request(state: &State) -> Option<SelectMusicLeaderboardRequest<'_>> {
    select_music_menu::leaderboard_runtime_request(&state.leaderboard)
}

pub fn music_wheel_runtime_request(state: &State) -> MusicWheelRuntimeRequest<'_> {
    let policy = state.policy.wheel;
    let play_style = state.session.play_style;
    let charts = immediate_selected_charts(state, play_style);
    let slots = music_wheel::runtime_slot_requests(
        &state.entries,
        state.selected_index,
        charts,
        [
            state.preferred_difficulty_index,
            state.p2_preferred_difficulty_index,
        ],
        play_style,
        Some(&state.wheel_song_meta),
        music_wheel::WheelSlotOptions {
            sort_meter: meter_sort_section_meter(
                state.sort_mode,
                state.expanded_pack_name.as_deref(),
            ),
            show_golf_pars: state.policy.presentation.show_golf_pars,
        },
    );
    let (selected_chart_hashes, selected_is_srpg, selected_is_itl) =
        match slots[MUSIC_WHEEL_SLOT_COUNT / 2] {
            MusicWheelSlotRuntimeRequest::Song {
                chart_hashes,
                is_srpg_event,
                is_itl_event,
                ..
            } => (chart_hashes, is_srpg_event, is_itl_event),
            _ => ([None, None], false, false),
        };
    let (fetch_itl_rank, fetch_itl_score, fetch_srpg_score) = music_wheel::itl_fetch_flags(
        allow_gs_fetch_for_selection(state),
        policy.itl_rank_mode,
        policy.score_mode,
        selected_is_srpg,
        selected_is_itl,
    );
    let sides = std::array::from_fn(|side_idx| MusicWheelSideRuntimeRequest {
        chart_hash: selected_chart_hashes[side_idx],
        fetch_itl_rank,
        fetch_itl_score,
        fetch_srpg_score,
    });
    let rank_source = match policy.itl_rank_mode {
        deadsync_config::theme::SelectMusicItlRankMode::None => MusicWheelRankSource::None,
        deadsync_config::theme::SelectMusicItlRankMode::Chart => MusicWheelRankSource::Chart,
        deadsync_config::theme::SelectMusicItlRankMode::Overall => MusicWheelRankSource::Overall,
    };
    MusicWheelRuntimeRequest {
        read_scores: policy.show_grades || policy.show_lamps,
        rank_source,
        score_mode: policy.score_mode,
        score_type: policy.score_type,
        show_failed_scores: policy.show_failed_scores,
        sides,
        slots,
    }
}

