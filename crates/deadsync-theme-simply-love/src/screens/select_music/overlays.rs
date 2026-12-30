use super::*;

#[inline(always)]
pub(super) fn show_select_music_menu(state: &mut State) {
    state.select_music_menu = select_music_menu::State::Visible(select_music_menu::open());
    rebuild_select_music_menu(state);
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.exit_code = ExitCodeTracker::default();
    clear_preview(state);
    queue_sfx(state, "assets/sounds/start.ogg");
}

#[inline(always)]
pub(super) fn hide_select_music_menu(state: &mut State) {
    state.select_music_menu = select_music_menu::State::Hidden;
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
}

#[inline(always)]
pub(super) fn try_open_select_music_menu(state: &mut State) -> bool {
    if state.chance_lock_velocity.is_none()
        && state.menu_chord_mask & (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
        == (MENU_CHORD_LEFT | MENU_CHORD_RIGHT)
        && chord_times_are_simultaneous(
            state.menu_chord_left_pressed_at,
            state.menu_chord_right_pressed_at,
        )
    {
        // Simply Love parity: Left+Right / MenuLeft+MenuRight code opens SortMenu
        // without leaving the current wheel selection. Our input path moves on the
        // first press, so cancel that first move before opening the menu.
        match state.nav_key_held_direction {
            Some(NavDirection::Left) => music_wheel_change(state, 1, WheelChangeSound::Silent),
            Some(NavDirection::Right) => music_wheel_change(state, -1, WheelChangeSound::Silent),
            None => {}
        }
        show_select_music_menu(state);
        true
    } else {
        false
    }
}

#[inline(always)]
pub(super) fn try_open_select_music_menu_with_select_start(
    state: &mut State,
    select_held: bool,
    pressed: bool,
) -> bool {
    if !pressed || !select_held || state.chance_lock_velocity.is_some() {
        return false;
    }
    // Simply Love parity: holding Select and pressing Start opens SortMenu.
    show_select_music_menu(state);
    true
}

/// SL enables ITGmania's SelectMenuChangesDifficulty: Select+Left/Right
/// changes the player's chart. Gameplay arrows follow the same path when
/// dedicated-menu-only navigation is disabled. Consume releases as well as
/// presses, including on headers and at the ends of the difficulty list.
#[inline(always)]
pub(super) fn try_change_difficulty_with_select(
    state: &mut State,
    side: profile_data::PlayerSide,
    select_held: bool,
    easier: bool,
    pressed: bool,
) -> bool {
    if !select_held {
        return false;
    }
    if pressed {
        step_difficulty_for_side(state, side, easier);
    }
    true
}

#[inline(always)]
pub(super) fn update_select_hold_state(state: &mut State, ev: &InputEvent) {
    let held = match ev.action {
        VirtualAction::p1_select => &mut state.p1_select_held,
        VirtualAction::p2_select => &mut state.p2_select_held,
        _ => return,
    };
    if *held == ev.pressed {
        return;
    }
    *held = ev.pressed;
    sync_wheel_nav_chord(state);
    resume_wheel_nav_hold(state);
}

/// Quick-recall "Pad Profile" menu items: for each connected, in-play SMX pad,
/// the built-in presets plus the machine's saved configs (the store is
/// machine-global, so a guest pad lists them too). Selecting one applies it to
/// that physical pad. `None` hides the category.
pub(super) fn build_pad_profile_menu_items(state: &State) -> Option<Vec<select_music_menu::Item>> {
    if !state.policy.fsr_profiles {
        return None;
    }
    let style = state.session.play_style;
    let mut pads: Vec<(bool, usize)> = Vec::new(); // (p2, slot)
    for slot in 0..2 {
        if !state.smx_pads[slot].connected {
            continue;
        }
        // Player side is the slot (the SDK orders slot 0 = P1, slot 1 = P2 per the
        // pad→player assignment), not the raw jumper bit.
        let is_p2 = slot == 1;
        // In play? Doubles/Versus drive both pads; Singles only the joined side.
        let in_play = match style {
            profile_data::PlayStyle::Double
            | profile_data::PlayStyle::Versus
            | profile_data::PlayStyle::PumpDouble
            | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine => true,
            profile_data::PlayStyle::Single | profile_data::PlayStyle::PumpSingle => {
                state.session.side_joined(if is_p2 {
                    profile_data::PlayerSide::P2
                } else {
                    profile_data::PlayerSide::P1
                })
            }
        };
        if !in_play {
            continue;
        }
        pads.push((is_p2, slot));
    }
    if pads.is_empty() {
        return None;
    }
    let show_side = pads.len() > 1;
    let mut items = Vec::new();
    for (p2, slot) in &pads {
        let prefix = if show_side {
            if *p2 { "P2 " } else { "P1 " }
        } else {
            ""
        };
        let applied = state.smx_applied[*slot].as_ref();
        // The main label goes in `bottom_label` (the large line); `top_label` is
        // the small flavor line, matching every other menu item's two-line style.
        // `* ` marks the active config; `(default)` is independent. The star goes
        // in the top (flavor) line, which renders in miso — the bold machine font
        // used for the main line has no `*` glyph (it shows a button sprite).
        for preset in ["Low", "Medium", "High"] {
            let active = applied.is_some_and(|a| a.preset && a.name == preset);
            let star = if active { "* " } else { "" };
            items.push(select_music_menu::pad_profile_item(
                format!("{star}{prefix}{}", tr("SelectMusicMenu", "Sensitivity")),
                tr("SelectMusicMenu", preset).to_string(),
                *p2,
                true,
                preset,
                active,
            ));
        }
        for c in &state.pad_profiles[*slot] {
            let active = applied.is_some_and(|a| !a.preset && a.name == c.name);
            let star = if active { "* " } else { "" };
            let default = if c.is_default { format!(" ({})", tr("Common", "Default")) } else { String::new() };
            items.push(select_music_menu::pad_profile_item(
                format!("{star}{prefix}{}", tr("SelectMusicMenu", "PadProfile")),
                format!("{}{default}", c.name),
                *p2,
                false,
                c.name.clone(),
                active,
            ));
        }
    }
    Some(items)
}

pub(super) fn build_select_music_menu(state: &State) -> select_music_menu::MenuLists {
    let replays_enabled = state.policy.replays;
    let downloads_enabled = state.unlock_downloads_available;
    let has_song_selected = matches!(
        state.entries.get(state.selected_index),
        Some(MusicWheelEntry::Song(_))
    );
    let has_pack_selected = state
        .entries
        .get(state.selected_index)
        .and_then(MusicWheelEntry::pack_key)
        .is_some();
    let has_series_selected = state
        .entries
        .get(state.selected_index)
        .is_some_and(MusicWheelEntry::is_series_header);
    let p1_joined = state.session.side_joined(profile_data::PlayerSide::P1);
    let p2_joined = state.session.side_joined(profile_data::PlayerSide::P2);
    let single_player_joined = p1_joined ^ p2_joined;

    let mut standalone = Vec::with_capacity(10);
    standalone.push(select_music_menu::ITEM_GO_BACK);
    if state.policy.profile_switch {
        standalone.push(select_music_menu::ITEM_SWITCH_PROFILE);
    }
    standalone.push(select_music_menu::ITEM_SONG_SEARCH);
    if state.hard_tech_arena_enabled {
        standalone.push(select_music_menu::ITEM_HARD_TECH_ARENA);
    }
    if has_song_selected {
        standalone.push(select_music_menu::ITEM_PRACTICE_MODE);
        standalone.push(select_music_menu::ITEM_SHOW_LEADERBOARD);
        standalone.push(select_music_menu::ITEM_TOGGLE_FAVORITE);
    } else if has_pack_selected || has_series_selected {
        standalone.push(select_music_menu::ITEM_TOGGLE_FAVORITE);
    }
    // Favorites shortcut (only when favorites exist)
    let any_has_favorites = state.joined_favorites_entries.len() > 1;
    if any_has_favorites {
        standalone.push(select_music_menu::ITEM_SORT_BY_FAVORITES);
    }

    let sorts = select_music_menu::SORT_ITEMS.to_vec();

    let p1_has_profile = p1_joined
        && state
            .profiles
            .local_profile_id(profile_data::PlayerSide::P1)
            .is_some();
    let p2_has_profile = p2_joined
        && state
            .profiles
            .local_profile_id(profile_data::PlayerSide::P2)
            .is_some();
    let profile_items = if p1_has_profile || p2_has_profile {
        let mut items = Vec::with_capacity(8);
        if p1_has_profile {
            items.push(select_music_menu::ITEM_SORT_BY_POPULARITY_P1);
            items.push(select_music_menu::ITEM_SORT_BY_RECENT_P1);
            items.push(select_music_menu::ITEM_SORT_BY_TOP_GRADES_P1);
        }
        if p2_has_profile {
            items.push(select_music_menu::ITEM_SORT_BY_POPULARITY_P2);
            items.push(select_music_menu::ITEM_SORT_BY_RECENT_P2);
            items.push(select_music_menu::ITEM_SORT_BY_TOP_GRADES_P2);
        }
        // Favorites sort (if any player has favorites)
        let any_has_favorites = state.joined_favorites_entries.len() > 1;
        if any_has_favorites {
            items.push(select_music_menu::ITEM_SORT_BY_FAVORITES);
        }
        Some(items)
    } else {
        None
    };

    let mut advanced = Vec::with_capacity(10);
    advanced.push(select_music_menu::ITEM_TEST_INPUT);
    if state.policy.fsr_profiles {
        advanced.push(select_music_menu::ITEM_CONFIGURE_PADS);
    }
    advanced.push(select_music_menu::ITEM_RELOAD_SONGS_COURSES);
    advanced.push(select_music_menu::ITEM_SHOW_LOBBIES);
    if downloads_enabled {
        advanced.push(select_music_menu::ITEM_VIEW_DOWNLOADS);
    }
    if state.policy.interaction.show_srpg_shop {
        advanced.push(select_music_menu::ITEM_SRPG_SHOP);
    }
    advanced.push(select_music_menu::ITEM_SET_SUMMARY);
    if has_pack_selected {
        advanced.push(select_music_menu::ITEM_NULL_OR_DIE_PACK);
        advanced.push(select_music_menu::ITEM_SYNC_PACK);
    }
    if has_song_selected {
        advanced.push(select_music_menu::ITEM_SYNC_SONG);
        if replays_enabled {
            advanced.push(select_music_menu::ITEM_PLAY_REPLAY);
        }
    }

    let styles = match (state.session.play_style, single_player_joined) {
        (profile_data::PlayStyle::Single | profile_data::PlayStyle::PumpSingle, true) => {
            Some(vec![select_music_menu::ITEM_SWITCH_TO_DOUBLE])
        }
        (profile_data::PlayStyle::Double | profile_data::PlayStyle::PumpDouble, true) => {
            Some(vec![select_music_menu::ITEM_SWITCH_TO_SINGLE])
        }
        // Simply Love's SortMenu offers the two-player styles once both
        // players are joined: Versus, Couples (Routine) and Half Couple.
        (style, false) if style.player_count() == 2 => Some(
            [
                (style.is_couple() || style.is_routine())
                    .then_some(select_music_menu::ITEM_SWITCH_TO_VERSUS),
                (!style.is_routine()).then_some(select_music_menu::ITEM_SWITCH_TO_ROUTINE),
                (!style.is_couple()).then_some(select_music_menu::ITEM_SWITCH_TO_COUPLE),
            ]
            .into_iter()
            .flatten()
            .collect(),
        ),
        _ => None,
    };
    let playlists = if state.playlist_library.is_empty() {
        None
    } else {
        Some(
            state
                .playlist_library
                .iter()
                .map(|playlist| {
                    select_music_menu::playlist_item(
                        playlist.menu_entry.top_label.clone(),
                        playlist.menu_entry.bottom_label.clone(),
                        playlist.menu_entry.id.clone(),
                    )
                })
                .collect(),
        )
    };

    select_music_menu::MenuLists {
        requestline: requests::menu_items(state),
        standalone,
        sorts,
        profile: profile_items,
        advanced,
        pad_profile: build_pad_profile_menu_items(state),
        styles,
        playlists,
    }
}

#[inline(always)]
pub(super) fn rebuild_select_music_menu(state: &mut State) {
    let lists = build_select_music_menu(state);
    if let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu {
        menu_state.rebuild_entries(lists);
    }
}

#[inline(always)]
pub(super) fn move_select_music_menu(state: &mut State, delta: isize) -> bool {
    let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu else {
        return false;
    };
    select_music_menu::move_selection(menu_state, menu_state.cached_entries.len(), delta)
}

#[inline(always)]
pub(super) fn show_test_input_overlay(state: &mut State) {
    clear_preview(state);
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.test_input_overlay_visible = true;
    test_input::clear(&mut state.test_input_overlay);
}

#[inline(always)]
pub(super) const fn hide_test_input_overlay(state: &mut State) {
    state.test_input_overlay_visible = false;
}

/// Refresh Snek's binary sensor indicators while the Test Input overlay is
/// visible. HID ownership and polling remain in the shell.
pub fn set_snek_sensor_state(
    state: &mut State,
    connected: bool,
    read_error: bool,
    sensors: [[[bool; 4]; 4]; 2],
    revision: u64,
) {
    test_input::set_snek_sensor_state(
        &mut state.test_input_overlay,
        connected,
        read_error,
        sensors,
        revision,
    );
}

pub(super) fn show_pad_config_overlay(state: &mut State) {
    clear_preview(state);
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.test_input_overlay_visible = false;
    state.pad_config_overlay_visible = true;
    state.pad_config_overlay.active_color_index = state.active_color_index;
    pad_config::set_fsr_enabled(&mut state.pad_config_overlay, state.policy.fsr_profiles);
    pad_config::reset_modes(&mut state.pad_config_overlay);

    // Show the pads for the active sides. Doubles and Versus both drive two
    // physical pads (in Versus the second side may be a guest, but its pad is
    // still in play and tunable), so show both; Singles shows just the joined side.
    let (mut p1, mut p2) = match state.session.play_style {
        profile_data::PlayStyle::Double
        | profile_data::PlayStyle::Versus
        | profile_data::PlayStyle::PumpDouble
        | profile_data::PlayStyle::PumpVersus
        | profile_data::PlayStyle::Couple
        | profile_data::PlayStyle::PumpCouple
        | profile_data::PlayStyle::Routine
        | profile_data::PlayStyle::PumpRoutine => (true, true),
        profile_data::PlayStyle::Single | profile_data::PlayStyle::PumpSingle => (
            state.session.side_joined(profile_data::PlayerSide::P1),
            state.session.side_joined(profile_data::PlayerSide::P2),
        ),
    };
    if !p1 && !p2 {
        match state.session.player_side {
            profile_data::PlayerSide::P1 => p1 = true,
            profile_data::PlayerSide::P2 => p2 = true,
        }
    }
    pad_config::set_filter(
        &mut state.pad_config_overlay,
        pad_config::PadFilter::Sides { p1, p2 },
    );
}

#[inline(always)]
pub(super) const fn hide_pad_config_overlay(state: &mut State) {
    state.pad_config_overlay_visible = false;
}

pub(super) fn show_lobby_overlay(state: &mut State) {
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.lobby_overlay = lobby_overlay::show_overlay();
    queue_online(
        state,
        crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Search),
    );
    clear_preview(state);
}

pub(super) fn open_song_search(state: &mut State) {
    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.song_search = select_music_menu::begin_song_search();
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.chart_type = state.session.play_style.chart_type();
    }
    rebuild_song_search_matches(state);
    state.song_search_ignore_next_text = false;
}

/// Queue an off-thread re-rank. The overlay keeps its previous matches until
/// [`apply_song_search_result`] lands, but the highlight resets now so it can
/// never point at a stale row.
pub(super) fn rebuild_song_search_matches(state: &mut State) {
    let select_music_menu::SongSearchState::Open(open) = &state.song_search else {
        return;
    };
    let query = open.query.clone();
    let scope = open.scope;
    let chart_type = open.chart_type;

    state.song_search_generation = state.song_search_generation.wrapping_add(1);
    let generation = state.song_search_generation;

    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.request_generation = generation;
        open.selected_index = 0;
    }

    state
        .pending_search
        .push(crate::SimplyLoveSongSearchRequest::Rank {
            generation,
            query,
            scope,
            chart_type,
        });
}

/// Apply a ranking result, discarding it if a newer request superseded it.
pub fn apply_song_search_result(state: &mut State, result: crate::SimplyLoveSongSearchResult) {
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search
        && result.generation == open.request_generation
    {
        open.matches = result.matches;
        open.matches_generation = result.generation;
        open.has_result = true;
        let shown = select_music_menu::song_search_shown(open);
        open.selected_index = open.selected_index.min(shown.saturating_sub(1));
    }
}

/// Toggle the search scope (Songs ⇄ Packs) and re-rank, keeping the typed query.
pub(super) fn toggle_song_search_scope(state: &mut State) {
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.scope = open.scope.toggled();
    }
    rebuild_song_search_matches(state);
}

/// Accept the ghost completion (Tab / →). No-op when none is offered.
pub(super) fn accept_song_search_ghost(state: &mut State) {
    let accepted = match &state.song_search {
        select_music_menu::SongSearchState::Open(open) => {
            select_music_menu::song_search_completion(open).map(|c| c.accepted)
        }
        _ => None,
    };
    let Some(accepted) = accepted else {
        return;
    };
    if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        open.query = accepted;
    }
    rebuild_song_search_matches(state);
}

/// Jump the wheel to the focused result and close the overlay.
pub(super) fn commit_song_search(state: &mut State) {
    let pick = match &state.song_search {
        select_music_menu::SongSearchState::Open(open) => {
            // While a re-rank is in flight the list still belongs to the older
            // query. Committing it would jump somewhere the user never saw for
            // what they typed, and the reload it triggers is not undoable, so
            // wait for the result instead. An empty list has nothing to
            // mis-commit, so Enter still just closes.
            if open.matches_generation != open.request_generation && !open.matches.is_empty() {
                return;
            }
            select_music_menu::song_search_focused_match(open).cloned()
        }
        _ => None,
    };
    close_song_search(state);
    match pick {
        Some(select_music_menu::SongSearchMatch::Song { candidate, .. }) => {
            let song = candidate.song;
            focus_song_from_search(state, &song);
            let song_packs = std::mem::take(&mut state.song_packs);
            refresh_after_reload(state, song_packs);
        }
        Some(select_music_menu::SongSearchMatch::Pack { name, .. }) => {
            focus_pack_from_search(state, &name);
            let song_packs = std::mem::take(&mut state.song_packs);
            refresh_after_reload(state, song_packs);
        }
        None => {}
    }
}

pub(super) fn active_profile_choices(state: &State) -> [profile_data::ActiveProfile; 2] {
    std::array::from_fn(|idx| match &state.profiles.local_profile_ids[idx] {
        Some(id) => profile_data::ActiveProfile::Local { id: id.to_string() },
        None => profile_data::ActiveProfile::Guest,
    })
}

pub(super) fn show_profile_switch_overlay(state: &mut State) {
    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;

    let mut overlay =
        profile_boxes::init_active(state.profile_picker.clone(), active_profile_choices(state));
    overlay.active_color_index = state.active_color_index;
    profile_boxes::set_fast_switch(&mut overlay, true);
    profile_boxes::set_joined(
        &mut overlay,
        state.session.side_joined(profile_data::PlayerSide::P1),
        state.session.side_joined(profile_data::PlayerSide::P2),
    );
    state.profile_switch_overlay = Some(overlay);
    state.profile_switch_overlay_is_late_join = false;
}

/// Open the profile-select overlay for a player who pressed Start mid-set to
/// late-join the session. The already-joined player is pre-readied with their
/// current profile; only `joining_side` needs to pick a profile. If the
/// joining player cancels, `handle_profile_switch_overlay_input` will revert
/// the late-join via `cancel_late_join_profile_overlay`.
pub fn open_late_join_profile_overlay(
    state: &mut State,
    joining_side: profile_data::PlayerSide,
    effects: &mut Vec<ThemeEffect>,
) {
    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;

    let mut overlay = profile_boxes::init_late_join(
        state.profile_picker.clone(),
        joining_side,
        active_profile_choices(state),
    );
    overlay.active_color_index = state.active_color_index;
    profile_boxes::set_fast_switch(&mut overlay, true);
    profile_boxes::enter_late_join(&mut overlay, joining_side);
    state.profile_switch_overlay = Some(overlay);
    state.profile_switch_overlay_is_late_join = true;
    append_pending_runtime(state, ThemeEffect::None, effects);
}

#[inline(always)]
pub(super) fn restore_select_music_menu_after_profile_overlay(state: &mut State) {
    state.select_music_menu = select_music_menu::State::Visible(select_music_menu::open());
    rebuild_select_music_menu(state);
    clear_overlay_nav_hold(state);
}

#[inline(always)]
pub(super) fn close_song_search(state: &mut State) {
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.song_search_ignore_next_text = false;
    clear_overlay_nav_hold(state);
}

#[inline(always)]
pub(super) fn cancel_song_search(state: &mut State) {
    state.song_search = select_music_menu::SongSearchState::Hidden;
    state.song_search_ignore_next_text = false;
    clear_overlay_nav_hold(state);
    state.song_search_ignore_next_back_select = true;
}

pub(super) fn focus_pack_from_search(state: &mut State, pack_name: &Arc<str>) {
    if state.sort_mode != WheelSortMode::Group {
        apply_wheel_sort(state, WheelSortMode::Group);
    }
    state.expanded_series_name = None;
    state.expanded_pack_name = Some(Arc::clone(pack_name));
    rebuild_displayed_entries(state);
    if let Some(index) = state.entries.iter().position(|entry| {
        matches!(entry, MusicWheelEntry::PackHeader { name, pack_key: Some(_), .. } if name.as_ref() == pack_name.as_ref())
    }) {
        state.selected_index = index;
    } else {
        state.selected_index = state
            .selected_index
            .min(state.entries.len().saturating_sub(1));
    }
    state.time_since_selection_change = 0.0;
    state.wheel_offset_from_selection = 0.0;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;
}

pub(super) fn focus_song_from_search(state: &mut State, song: &Arc<SongData>) {
    if let Some(index) = song_entry_index(&state.entries, song) {
        focus_wheel_index(state, index);
        return;
    }

    if let Some(group_name) = group_name_for_song(&state.all_entries, song) {
        state.expanded_series_name = series_name_for_song(&state.all_entries, song);
        state.expanded_pack_name = Some(group_name);
        rebuild_displayed_entries(state);
        if let Some(index) = song_entry_index(&state.entries, song) {
            focus_wheel_index(state, index);
            return;
        }
    }

    if state.sort_mode != WheelSortMode::Group {
        apply_wheel_sort(state, WheelSortMode::Group);
    }
    if let Some(group_name) = group_name_for_song(&state.group_entries, song) {
        state.expanded_pack_name = Some(group_name);
        rebuild_displayed_entries(state);
    }
    let index = song_entry_index(&state.entries, song)
        .unwrap_or_else(|| state.selected_index.min(state.entries.len().saturating_sub(1)));
    focus_wheel_index(state, index);
}

/// Put the wheel on `index` of the displayed entries at once, without a
/// scroll, and drop media requested for the previous selection.
pub(super) fn focus_wheel_index(state: &mut State, index: usize) {
    state.selected_index = index;
    state.time_since_selection_change = 0.0;
    state.wheel_offset_from_selection = 0.0;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;
}

pub(super) fn begin_reload_ui(state: &mut State) -> bool {
    if state.reload_ui.is_some() {
        return false;
    }

    clear_preview(state);
    state.select_music_menu = select_music_menu::State::Hidden;
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    clear_menu_chord(state);
    clear_p1_ud_chord(state);
    clear_p2_ud_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;
    state.music_wheel_moved = false;

    state.reload_ui = Some(ReloadUiState::new());
    true
}

pub(super) fn start_reload_songs_and_courses(state: &mut State) -> ThemeEffect {
    if !begin_reload_ui(state) {
        return ThemeEffect::None;
    }
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
        crate::SimplyLoveContentRequest::ReloadLibrary {
            songs_root: state.songs_root.clone(),
            courses_root: state.courses_root.clone(),
        },
    ))
}

pub(super) fn start_reload_song_dirs(state: &mut State, pack_dirs: Vec<PathBuf>) -> ThemeEffect {
    if !begin_reload_ui(state) {
        return ThemeEffect::None;
    }
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Content(
        crate::SimplyLoveContentRequest::ReloadSongDirs {
            songs_root: state.songs_root.clone(),
            pack_dirs,
        },
    ))
}

pub fn sync_reload_events(
    state: &mut State,
    events: impl IntoIterator<Item = ContentReloadEvent>,
) {
    let Some(reload) = state.reload_ui.as_mut() else {
        return;
    };
    for event in events {
        match event {
            ContentReloadEvent::Phase(phase) => {
                reload.set_phase(phase);
                reload.line2.clear();
                reload.line3.clear();
            }
            ContentReloadEvent::Song {
                done,
                total,
                pack,
                song,
            } => {
                reload.set_phase(ContentReloadPhase::Songs);
                reload.songs_done = done;
                reload.songs_total = total;
                reload.line2 = pack;
                reload.line3 = song;
            }
            ContentReloadEvent::Course {
                done,
                total,
                group,
                course,
            } => {
                reload.set_phase(ContentReloadPhase::Courses);
                reload.courses_done = done;
                reload.courses_total = total;
                reload.line2 = group;
                reload.line3 = course;
            }
            ContentReloadEvent::ReplayGain {
                done,
                total,
                line2,
                line3,
            } => {
                reload.set_phase(ContentReloadPhase::ReplayGain);
                reload.replaygain_done = done;
                reload.replaygain_total = total;
                reload.line2 = line2;
                reload.line3 = line3;
            }
            ContentReloadEvent::Artwork { .. }
            | ContentReloadEvent::Noteskins { .. } => {}
            ContentReloadEvent::Finished { song_packs } => {
                reload.done = true;
                reload.song_packs = Some(song_packs);
            }
        }
    }
}


pub(super) fn select_music_menu_move(state: &mut State, delta: isize) -> bool {
    if !move_select_music_menu(state, delta) {
        return false;
    }
    queue_sfx(state, "assets/sounds/change.ogg");
    true
}

pub(super) fn srpg_shop_move(state: &mut State, delta: isize) -> bool {
    if !select_music_menu::move_srpg_shop_selection(
        &mut state.srpg_shop_overlay,
        &state.srpg_shop_snapshot,
        delta,
    ) {
        return false;
    }
    queue_sfx(state, "assets/sounds/change.ogg");
    true
}

pub(super) fn srpg_shop_page(state: &mut State, direction: isize) -> bool {
    if !select_music_menu::page_srpg_shop_selection(
        &mut state.srpg_shop_overlay,
        &state.srpg_shop_snapshot,
        direction,
    ) {
        return false;
    }
    queue_sfx(state, "assets/sounds/change.ogg");
    true
}

pub(super) fn update_overlay_nav_hold(state: &mut State) {
    let Some(dir) = state.overlay_nav_held_direction else {
        return;
    };
    let Some(held_since) = state.overlay_nav_held_since else {
        clear_overlay_nav_hold(state);
        return;
    };
    let Some(last_at) = state.overlay_nav_last_scrolled_at else {
        clear_overlay_nav_hold(state);
        return;
    };

    let overlay_active = state.select_music_menu.is_visible()
        || srpg_shop_overlay_visible(state)
        || state.song_search.is_open();
    if !overlay_active {
        clear_overlay_nav_hold(state);
        return;
    }

    let accelerated = state.srpg_tab_held && srpg_shop_overlay_visible(state);
    let hold_delay = if accelerated {
        OVERLAY_NAV_INITIAL_HOLD_DELAY / SRPG_TAB_SCROLL_DIVISOR
    } else {
        OVERLAY_NAV_INITIAL_HOLD_DELAY
    };
    let repeat_interval = if accelerated {
        OVERLAY_NAV_REPEAT_SCROLL_INTERVAL / SRPG_TAB_SCROLL_DIVISOR
    } else {
        OVERLAY_NAV_REPEAT_SCROLL_INTERVAL
    };
    let now = Instant::now();
    if now.duration_since(held_since) < hold_delay || now.duration_since(last_at) < repeat_interval
    {
        return;
    }

    let moved = if srpg_shop_overlay_visible(state) {
        srpg_shop_move(state, overlay_nav_delta(dir))
    } else if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
        select_music_menu::song_search_move(open, overlay_nav_delta(dir))
    } else {
        select_music_menu_move(state, overlay_nav_delta(dir))
    };
    if moved {
        state.overlay_nav_last_scrolled_at = Some(now);
    }
}

#[inline(always)]
pub(super) const fn steps_index_for_side(
    play_style: profile_data::PlayStyle,
    side: profile_data::PlayerSide,
    selected_steps_index: usize,
    p2_selected_steps_index: usize,
) -> usize {
    match (play_style, side) {
        (
            profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine,
            profile_data::PlayerSide::P2,
        ) => p2_selected_steps_index,
        _ => selected_steps_index,
    }
}

pub(super) const fn set_steps_index_for_side(
    state: &mut State,
    play_style: profile_data::PlayStyle,
    side: profile_data::PlayerSide,
    steps_index: usize,
) {
    if matches!(
        (play_style, side),
        (
            profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
                | profile_data::PlayStyle::Couple
                | profile_data::PlayStyle::PumpCouple
                | profile_data::PlayStyle::Routine
                | profile_data::PlayStyle::PumpRoutine,
            profile_data::PlayerSide::P2
        )
    ) {
        state.p2_selected_steps_index = steps_index;
        if steps_index < STANDARD_DIFFICULTY_COUNT {
            state.p2_preferred_difficulty_index = steps_index;
        }
    } else {
        state.selected_steps_index = steps_index;
        if steps_index < STANDARD_DIFFICULTY_COUNT {
            state.preferred_difficulty_index = steps_index;
        }
    }
}

pub const fn arena_joined_sides(state: &State) -> [bool; 2] {
    state.session.joined
}

pub fn hard_tech_arena_selection(
    state: &State,
    cmod: [bool; 2],
) -> Option<(bool, [Option<u32>; 2])> {
    use deadsync_score::hard_tech_arena::{PACK, cmod_penalty};
    if !preview_hotkey_allowed(state) {
        return None;
    }
    let Some(song) = focused_song(state)
        .filter(|song| deadsync_simfile::event_intro::song_pack_group(song) == Some(PACK))
    else {
        return Some((false, [None; 2]));
    };
    let penalties = std::array::from_fn(|i| {
        if !cmod[i] {
            return None;
        }
        let hash = selected_chart_hash(state, song, profile_data::player_side_for_index(i))?;
        cmod_penalty(hash)
    });
    Some((true, penalties))
}

pub(super) fn selected_chart_hash_for_side(
    state: &State,
    song: &SongData,
    side: profile_data::PlayerSide,
) -> Option<String> {
    selected_chart_hash(state, song, side).map(str::to_owned)
}

pub(super) fn selected_chart_hash<'a>(
    state: &State,
    song: &'a SongData,
    side: profile_data::PlayerSide,
) -> Option<&'a str> {
    let target_chart_type = state.session.play_style.chart_type();
    let steps_index = steps_index_for_side(
        state.session.play_style,
        side,
        state.selected_steps_index,
        state.p2_selected_steps_index,
    );
    song.chart_for_steps_index(target_chart_type, steps_index)
        .map(|c| c.short_hash.as_str())
}

pub(super) fn show_leaderboard_overlay(state: &mut State) {
    let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index) else {
        return;
    };

    let chart_hash_p1 = selected_chart_hash_for_side(state, song, profile_data::PlayerSide::P1);
    let chart_hash_p2 = selected_chart_hash_for_side(state, song, profile_data::PlayerSide::P2);
    if let Some(overlay) = select_music_menu::show_leaderboard_overlay(
        chart_hash_p1,
        chart_hash_p2,
        state.scoreboxes.clone(),
    ) {
        state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
        state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
        state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
        state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
        state.sync_overlay = SyncOverlayState::Hidden;
        pack_sync::hide_overlay(state);
        state.profile_switch_overlay = None;
        hide_test_input_overlay(state);
        state.leaderboard = overlay;
        clear_preview(state);
    }
}

pub(super) fn show_downloads_overlay(state: &mut State) {
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    state.downloads_overlay = select_music_menu::show_downloads_overlay();
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    clear_preview(state);
}

pub(super) fn show_srpg_shop_overlay(state: &mut State, side: profile_data::PlayerSide) {
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    state.srpg_tab_held = false;
    state.srpg_shop_overlay = select_music_menu::show_srpg_shop_overlay(side);
    queue_online(
        state,
        crate::SimplyLoveOnlineRequest::RefreshSrpgShop { side },
    );
    clear_preview(state);
}

pub(super) fn show_replay_overlay(state: &mut State) {
    if !state.policy.replays {
        return;
    }
    let Some(MusicWheelEntry::Song(song)) = state.entries.get(state.selected_index) else {
        return;
    };
    let side = state.session.player_side;
    let Some(chart_hash) = selected_chart_hash_for_side(state, song, side) else {
        return;
    };
    if chart_hash.trim().is_empty() {
        return;
    }
    state.leaderboard = select_music_menu::LeaderboardOverlayState::Hidden;
    state.replay_overlay = select_music_menu::ReplayOverlayState::Hidden;
    state.downloads_overlay = select_music_menu::DownloadsOverlayState::Hidden;
    state.srpg_shop_overlay = select_music_menu::SrpgShopOverlayState::Hidden;
    state.lobby_overlay = lobby_overlay::OverlayState::Hidden;
    state.sync_overlay = SyncOverlayState::Hidden;
    pack_sync::hide_overlay(state);
    state.profile_switch_overlay = None;
    hide_test_input_overlay(state);
    queue_online(
        state,
        crate::SimplyLoveOnlineRequest::LoadMachineReplays {
            chart_hash,
            max_entries: select_music_menu::REPLAY_MAX_ENTRIES,
        },
    );
    clear_preview(state);
}

pub fn sync_machine_replays(state: &mut State, entries: Vec<score_data::MachineReplayEntry>) {
    state.replay_overlay = select_music_menu::begin_replay_overlay(entries);
}

pub(super) fn handle_lobby_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    let outcome = lobby_overlay::handle_input(
        &mut state.lobby_overlay,
        ev,
        &state.lobby_session.runtime_view().snapshot,
    );
    apply_lobby_input_outcome(state, outcome)
}

pub(super) fn handle_lobby_overlay_raw_key(
    state: &mut State,
    key: Option<&RawKeyboardEvent>,
    text: Option<&str>,
) -> ThemeEffect {
    let outcome = lobby_overlay::handle_raw_key(&mut state.lobby_overlay, key, text);
    apply_lobby_input_outcome(state, outcome)
}

pub(super) fn apply_lobby_input_outcome(
    state: &mut State,
    outcome: lobby_overlay::InputOutcome,
) -> ThemeEffect {
    queue_lobby_sounds(state);
    match outcome {
        lobby_overlay::InputOutcome::None => {}
        lobby_overlay::InputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        lobby_overlay::InputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        lobby_overlay::InputOutcome::ConnectRequested
        | lobby_overlay::InputOutcome::SearchRequested => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Search),
            );
        }
        lobby_overlay::InputOutcome::CreateRequested(password) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Create {
                    password,
                }),
            );
        }
        lobby_overlay::InputOutcome::JoinRequested { code, password } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Join {
                    code,
                    password,
                }),
            );
        }
        lobby_overlay::InputOutcome::LeaveRequested => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::Leave),
            );
        }
    }
    ThemeEffect::None
}


pub(super) fn debug_screen_name(screen_name: &str) -> String {
    let screen_name = screen_name.trim();
    if screen_name.is_empty() || screen_name.eq_ignore_ascii_case("NoScreen") {
        return "NoScreen".to_string();
    }
    screen_name
        .strip_prefix("Screen")
        .unwrap_or(screen_name)
        .to_string()
}

pub(super) const fn local_lobby_players(session: SelectMusicSessionView) -> LocalLobbyPlayers {
    LocalLobbyPlayers {
        joined: session.joined,
        player_side: session.player_side,
    }
}

pub(super) fn set_lobby_notice(state: &mut State, text: impl Into<String>) {
    state.lobby_notice_text = Some(text.into());
    state.lobby_notice_time_left = 2.5;
}


pub(super) fn sync_chart_label(chart: &ChartData) -> String {
    lobby_selection::chart_label(chart)
}

pub(crate) fn selected_chart_ix_for_sync(
    song: &SongData,
    chart_type: &str,
    steps_index: usize,
) -> Option<usize> {
    let standard = song.standard_chart_indices(chart_type);
    let edits = song.edit_chart_indices_sorted(chart_type);
    chart_ix_for_steps_index(&standard, steps_index, edits.as_slice())
}

pub(super) fn local_lobby_song_selection(state: &State) -> LocalSongSelection {
    LocalSongSelection {
        play_style: state.session.play_style,
        player_side: state.session.player_side,
        music_rate: state.session.music_rate,
        selected_steps: [state.selected_steps_index, state.p2_selected_steps_index],
        preferred_steps: [
            state.preferred_difficulty_index,
            state.p2_preferred_difficulty_index,
        ],
    }
}

pub(super) fn build_local_lobby_song_info(state: &State) -> Option<lobby_data::LobbySongInfo> {
    let song = focused_song(state)?;
    lobby_selection::local_song_info(song.as_ref(), local_lobby_song_selection(state))
}

pub(super) fn apply_remote_lobby_song_selection(
    state: &mut State,
    song_info: &lobby_data::LobbySongInfo,
) -> bool {
    let Some(target_song) = lobby_selection::resolve_remote_song(
        song_info.song_path.as_str(),
        state.group_entries.iter().filter_map(|entry| match entry {
            MusicWheelEntry::Song(song) => Some(song),
            _ => None,
        }),
        &state.song_packs,
    ) else {
        return false;
    };

    let old_song_path = selected_song_arc(state)
        .and_then(|song| lobby_song_path(song.as_ref(), &state.song_scan_roots));
    let old_rate = state.session.music_rate;
    focus_song_from_search(state, &target_song);

    let options = lobby_selection::remote_song_options(
        target_song.as_ref(),
        song_info,
        local_lobby_song_selection(state),
        old_rate,
    );
    if let Some(chart) = options.chart {
        let (selected_steps, preferred_difficulty) = if chart.player_index == 1 {
            (
                &mut state.p2_selected_steps_index,
                &mut state.p2_preferred_difficulty_index,
            )
        } else {
            (
                &mut state.selected_steps_index,
                &mut state.preferred_difficulty_index,
            )
        };
        *selected_steps = chart.steps_index;
        if let Some(index) = chart.preferred_difficulty_index {
            *preferred_difficulty = index;
        }
    }
    if let Some(rate) = options.music_rate {
        set_music_rate(state, rate);
    }

    state.prev_selected_index = state.selected_index;
    state.time_since_selection_change = 0.0;
    state.wheel_offset_from_selection = 0.0;
    clear_nav_hold(state);
    state.last_steps_nav_dir_p1 = None;
    state.last_steps_nav_time_p1 = None;
    state.last_steps_nav_dir_p2 = None;
    state.last_steps_nav_time_p2 = None;
    state.step_artist_cycle_base = state.session_elapsed;
    state.last_requested_banner_source = None;
    state.last_requested_cdtitle_source = None;
    state.last_requested_folder_stats_banner_source = None;
    clear_wheel_item_bg(state);
    state.cdtitle_spin_elapsed = 0.0;
    state.cdtitle_anim_elapsed = 0.0;
    state.last_requested_chart_hash = None;
    state.last_requested_chart_hash_p2 = None;

    if options.should_clear_preview(old_song_path.as_deref(), target_song.as_ref()) {
        clear_preview(state);
    }

    true
}

pub(super) fn publish_lobby_confirmed_song_selection(state: &mut State) {
    let snapshot = &state.lobby_session.runtime_view().snapshot;
    let Some(song_info) = lobby_selection::confirmed_song_to_publish(
        snapshot,
        local_lobby_players(state.session),
        || build_local_lobby_song_info(state),
    ) else {
        return;
    };

    queue_online(
        state,
        crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::SelectSong(song_info)),
    );
}

pub(super) fn sync_lobby_select_music(state: &mut State) {
    let snapshot = std::sync::Arc::clone(&state.lobby_session.runtime_view().snapshot);
    sync_lobby_select_music_with(state, &snapshot);
}

pub(super) fn sync_lobby_select_music_with(state: &mut State, snapshot: &lobby_data::Snapshot) {
    let step = state
        .lobby_session
        .prepare_selection_sync(snapshot, state.wheel_content_generation);
    if let Some(presence) = step.presence {
        queue_online(
            state,
            crate::SimplyLoveOnlineRequest::Lobby(crate::SimplyLoveLobbyRequest::UpdateMachineState {
                screen_name: presence.screen_name,
                ready: presence.ready,
            }),
        );
    }

    let Some(song_info) = step.remote_to_apply else {
        return;
    };
    let outcome = if apply_remote_lobby_song_selection(state, song_info) {
        RemoteSelectionOutcome::Resolved
    } else {
        let matched_path = lobby_selection::resolve_remote_song(
            song_info.song_path.as_str(),
            state.group_entries.iter().filter_map(|entry| match entry {
                MusicWheelEntry::Song(song) => Some(song),
                _ => None,
            }),
            &state.song_packs,
        )
        .and_then(|song| lobby_song_path(song.as_ref(), &state.song_scan_roots));
        let players = snapshot
            .joined_lobby
            .as_ref()
            .map_or(&[][..], |joined| joined.players.as_slice());
        let player_screens = players
            .iter()
            .map(|player| {
                format!(
                    "{}={}",
                    player.label,
                    debug_screen_name(player.screen_name.as_str())
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        warn!(
            "Lobby remote song could not be resolved locally: remote_path='{}' matched_path={:?} local_selected={:?} screens=[{}]",
            song_info.song_path,
            matched_path,
            build_local_lobby_song_info(state).map(|song| song.song_path),
            player_screens,
        );
        RemoteSelectionOutcome::Unresolved
    };
    state.lobby_session.record_selection_attempt(
        song_info,
        state.wheel_content_generation,
        outcome,
    );
}

pub(super) fn select_music_lobby_lock_text(state: &State) -> Option<String> {
    match state
        .lobby_session
        .wait_reason(local_lobby_players(state.session))?
    {
        LobbyWaitReason::Reconnecting => state
            .lobby_session
            .runtime_view()
            .reconnect_status_text
            .clone(),
        LobbyWaitReason::WaitingForGameplay => {
            Some(tr("Lobby", "WaitingForPlayersGameplay").to_string())
        }
        LobbyWaitReason::WaitingForEvaluation => {
            Some(tr("Lobby", "WaitingForPlayersEvaluation").to_string())
        }
        LobbyWaitReason::WaitingForSync => Some(tr("Lobby", "WaitingForSync").to_string()),
    }
}

pub(super) fn select_music_lobby_status_text(state: &State) -> Option<String> {
    if let Some(text) = state.lobby_notice_text.clone() {
        return Some(text);
    }
    let mut text = select_music_lobby_lock_text(state)?;
    text.push('\n');
    if let Some(elapsed) = state.lobby_session.disconnect_hold_elapsed() {
        let remaining =
            (state.lobby_session.runtime_view().disconnect_hold_seconds - elapsed).ceil() as i32;
        let remaining = remaining.max(0);
        i18n::tr_fmt_into(
            &mut text,
            "Lobby",
            "DisconnectHoldingFormat",
            &[
                ("remaining", &remaining.to_string()),
                ("s", if remaining == 1 { "" } else { "s" }),
            ],
        );
    } else {
        text.push_str(&tr("Lobby", "DisconnectBasicPrompt"));
    }
    Some(text)
}


pub(super) fn switch_single_player_style(state: &mut State, new_style: profile_data::PlayStyle) {
    hide_select_music_menu(state);

    let new_style = match (state.session.play_style.is_pump(), new_style.is_double()) {
        (true, true) => profile_data::PlayStyle::PumpDouble,
        (true, false) => profile_data::PlayStyle::PumpSingle,
        (false, true) => profile_data::PlayStyle::Double,
        (false, false) => profile_data::PlayStyle::Single,
    };

    let p1_joined = state.session.side_joined(profile_data::PlayerSide::P1);
    let p2_joined = state.session.side_joined(profile_data::PlayerSide::P2);
    let side = match (p1_joined, p2_joined) {
        (true, false) => profile_data::PlayerSide::P1,
        (false, true) => profile_data::PlayerSide::P2,
        _ => state.session.player_side,
    };
    let joined = match side {
        profile_data::PlayerSide::P1 => [true, false],
        profile_data::PlayerSide::P2 => [false, true],
    };
    set_session(state, new_style, side, joined);
    finish_style_switch(state);
}

/// Simply Love's SortMenu ChangeStyle between the styles both joined players
/// share; `new_style` names the dance style and follows the current game.
pub(super) fn switch_two_player_style(state: &mut State, new_style: profile_data::PlayStyle) {
    hide_select_music_menu(state);
    let new_style = match (state.session.play_style.is_pump(), new_style) {
        (false, style) => style,
        (true, profile_data::PlayStyle::Routine) => profile_data::PlayStyle::PumpRoutine,
        (true, profile_data::PlayStyle::Couple) => profile_data::PlayStyle::PumpCouple,
        (true, _) => profile_data::PlayStyle::PumpVersus,
    };
    let side = state.session.player_side;
    set_session(state, new_style, side, [true, true]);
    finish_style_switch(state);
}

pub(super) fn finish_style_switch(state: &mut State) {
    refresh_after_style_switch(state);
    // The style switch remaps which profile each pad uses, so re-resolve both
    // pads (the controller recomputes each pad's active marker). The refresh
    // rebuilt `state`, but the markers are mirrored from the app controller each
    // frame, so they aren't lost.
    state
        .pad_config_intents
        .push(PadConfigIntent::Invalidate { pad: 0 });
    state
        .pad_config_intents
        .push(PadConfigIntent::Invalidate { pad: 1 });
    state.selection_animation_timer = 0.0;
    state.scorebox_cycle_clocks = Default::default();
    state.scorebox_fetch_phase = Default::default();
    deadlib_present::runtime::clear_all();
}

pub(super) fn handle_leaderboard_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    match select_music_menu::handle_leaderboard_input(&mut state.leaderboard, ev) {
        select_music_menu::LeaderboardInputOutcome::ChangedPane => {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        select_music_menu::LeaderboardInputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        select_music_menu::LeaderboardInputOutcome::None => {}
    }

    ThemeEffect::None
}

pub(super) fn handle_downloads_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    let total = state.downloads.len();
    match select_music_menu::handle_downloads_input(&mut state.downloads_overlay, ev, total) {
        select_music_menu::DownloadsInputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
        }
        select_music_menu::DownloadsInputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        select_music_menu::DownloadsInputOutcome::None => {}
    }

    ThemeEffect::None
}

pub(super) fn handle_downloads_overlay_raw_key(state: &mut State, key: Option<&RawKeyboardEvent>) -> bool {
    if !downloads_overlay_visible(state) {
        return false;
    }
    let Some(key) = key else {
        return false;
    };
    if key.code != KeyCode::F5 {
        return false;
    }
    if key.pressed
        && !key.repeat
        && state
            .downloads
            .iter()
            .any(|download| download.complete && download.error_message.is_some())
    {
        queue_sfx(state, "assets/sounds/start.ogg");
        queue_online(state, crate::SimplyLoveOnlineRequest::RetryUnlockDownloads);
    }
    true
}

pub(super) fn handle_srpg_shop_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }
    let dir = overlay_ud_dir(ev.action);
    if let Some(dir) = dir {
        if !ev.pressed {
            release_overlay_nav_hold(state, dir);
            return ThemeEffect::None;
        }
    } else if !ev.pressed {
        return ThemeEffect::None;
    } else {
        clear_overlay_nav_hold(state);
    }
    let outcome = select_music_menu::handle_srpg_shop_input(
        &mut state.srpg_shop_overlay,
        ev,
        &state.srpg_shop_snapshot,
    );
    match outcome {
        select_music_menu::SrpgShopInputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
        }
        select_music_menu::SrpgShopInputOutcome::Closed => {
            state.srpg_tab_held = false;
            queue_sfx(state, "assets/sounds/start.ogg");
        }
        select_music_menu::SrpgShopInputOutcome::Refresh(side) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::RefreshSrpgShop { side },
            );
        }
        select_music_menu::SrpgShopInputOutcome::Download { shop_id, name, url } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::DownloadSrpgShopUnlock { shop_id, name, url },
            );
        }
        select_music_menu::SrpgShopInputOutcome::DownloadAll { shop_id, downloads } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            for download in downloads {
                queue_online(
                    state,
                    crate::SimplyLoveOnlineRequest::DownloadSrpgShopUnlock {
                        shop_id,
                        name: download.name,
                        url: download.url,
                    },
                );
            }
        }
        select_music_menu::SrpgShopInputOutcome::Purchase {
            shop_id,
            item_id,
            type_id,
        } => {
            queue_sfx(state, "assets/sounds/start.ogg");
            queue_online(
                state,
                crate::SimplyLoveOnlineRequest::PurchaseSrpgShopItem {
                    shop_id,
                    item_id,
                    type_id,
                },
            );
        }
        select_music_menu::SrpgShopInputOutcome::None => {
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
        }
    }
    ThemeEffect::None
}

pub(super) fn handle_replay_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    match select_music_menu::handle_replay_input(&mut state.replay_overlay, ev) {
        select_music_menu::ReplayInputOutcome::ChangedSelection => {
            queue_sfx(state, "assets/sounds/change.ogg");
            ThemeEffect::None
        }
        select_music_menu::ReplayInputOutcome::Closed => {
            queue_sfx(state, "assets/sounds/start.ogg");
            ThemeEffect::None
        }
        select_music_menu::ReplayInputOutcome::StartGameplay(payload) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::StartReplay(payload))
        }
        select_music_menu::ReplayInputOutcome::None => ThemeEffect::None,
    }
}

pub(super) fn handle_profile_switch_overlay_input(
    state: &mut State,
    ev: &InputEvent,
    effects: &mut Vec<ThemeEffect>,
) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    append_pending_runtime(state, ThemeEffect::None, effects);
    let Some(overlay) = &mut state.profile_switch_overlay else {
        return ThemeEffect::None;
    };
    let outcome = profile_boxes::handle_input(overlay, ev, effects);
    match outcome {
        profile_boxes::InputOutcome::Selected => {
            state.profile_switch_overlay = None;
            state.profile_switch_overlay_is_late_join = false;
        }
        profile_boxes::InputOutcome::Cancelled(_) => {
            let was_late_join = state.profile_switch_overlay_is_late_join;
            state.profile_switch_overlay = None;
            state.profile_switch_overlay_is_late_join = false;
            if was_late_join {
                // Cancelled mid-set join: revert to the single-player session
                // state so the late-joiner is fully unjoined again. No menu
                // to restore — the overlay was opened directly from a Start
                // press, not from the quick menu.
                cancel_late_join_session(state);
                queue_sfx(state, "assets/sounds/unjoin.ogg");
            } else {
                restore_select_music_menu_after_profile_overlay(state);
            }
        }
        profile_boxes::InputOutcome::Continue => {}
    }
    ThemeEffect::None
}

/// Revert the session to single-player after a late-join was cancelled from
/// the profile-switch overlay. Mirrors the inverse of `try_handle_late_join`.
pub(super) fn cancel_late_join_session(state: &mut State) {
    let staying_side = state.session.player_side;
    let joined = match staying_side {
        profile_data::PlayerSide::P1 => [true, false],
        profile_data::PlayerSide::P2 => [false, true],
    };
    let style = if state.session.play_style.is_pump() {
        profile_data::PlayStyle::PumpSingle
    } else {
        profile_data::PlayStyle::Single
    };
    set_session(state, style, staying_side, joined);
}

pub(super) fn handle_test_input_overlay_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    test_input::apply_virtual_input(&mut state.test_input_overlay, ev);
    let close_side = match ev.action {
        VirtualAction::p1_start | VirtualAction::p1_back => Some(profile_data::PlayerSide::P1),
        VirtualAction::p2_start | VirtualAction::p2_back => Some(profile_data::PlayerSide::P2),
        _ => None,
    };
    if ev.pressed && close_side.is_some_and(|side| state.session.side_joined(side)) {
        hide_test_input_overlay(state);
        queue_sfx(state, "assets/sounds/start.ogg");
    }
    ThemeEffect::None
}

pub(super) fn handle_pad_config_overlay_input(state: &mut State, ev: &InputEvent, fine: bool) -> ThemeEffect {
    // Start drills into Advanced and Back steps back out of it, all handled
    // inside pad_config. Only a Back at the top (simple) level closes the
    // overlay, and only from a joined side.
    match pad_config::apply_edit(&mut state.pad_config_overlay, ev, fine) {
        pad_config::EditResult::ExitToParent => {
            let close_side = match ev.action {
                VirtualAction::p1_back => Some(profile_data::PlayerSide::P1),
                VirtualAction::p2_back => Some(profile_data::PlayerSide::P2),
                _ => None,
            };
            if close_side.is_some_and(|side| state.session.side_joined(side)) {
                hide_pad_config_overlay(state);
                queue_sfx(state, "assets/sounds/start.ogg");
            }
        }
        pad_config::EditResult::SaveRequested => perform_pad_profile_save(state),
        pad_config::EditResult::ApplyProfile => perform_pad_profile_apply(state),
        pad_config::EditResult::SetDefaultProfile => perform_pad_profile_set_default(state),
        pad_config::EditResult::Handled => {
            // Select opens the Profiles management list. begin_profiles self-gates
            // on `save_available` (set by the app: in-session SMX pad).
            if ev.pressed
                && matches!(
                    ev.action,
                    VirtualAction::p1_select | VirtualAction::p2_select
                )
            {
                pad_config::begin_profiles(&mut state.pad_config_overlay);
            }
        }
    }
    ThemeEffect::None
}

/// Request a recalled preset/saved config for the connected SMX pad on a side.
/// Shell reports successful hardware writes through `smx_pad_profile_events`.
pub(super) fn request_pad_profile_recall(state: &mut State, p2: bool, preset: bool, name: &str) -> bool {
    // Player side is the slot (the SDK orders slot 0 = P1, slot 1 = P2 per the
    // pad→player assignment): P1 -> slot 0, P2 -> slot 1.
    let slot = usize::from(p2);
    if !state.smx_pads[slot].connected {
        return false;
    }
    let request = if preset {
        crate::SimplyLoveHardwareRequest::ApplySmxPadPreset {
            pad: slot,
            name: name.to_owned(),
        }
    } else {
        crate::SimplyLoveHardwareRequest::ApplySmxPadConfig {
            pad: slot,
            name: name.to_owned(),
        }
    };
    queue_hardware(state, request);
    true
}

/// Pure decision behind [`refresh_sibling_pad_list`]: given the edited `slot`
/// and the sibling slot's presence, return the intent to queue for the sibling
/// — or `None` when the sibling isn't present. Kept free of the global
/// SMX/session reads so it can be unit-tested.
pub(super) fn sibling_refresh_intent(
    slot: usize,
    sibling_connected: bool,
    reresolve: bool,
) -> Option<PadConfigIntent> {
    if slot >= 2 || !sibling_connected {
        return None;
    }
    let other = 1 - slot;
    Some(if reresolve {
        PadConfigIntent::Invalidate { pad: other }
    } else {
        PadConfigIntent::RefreshList { pad: other }
    })
}

/// After a management edit to the machine's `padconfig.ini`, queue a refresh
/// for the *other* pad slot — the store is machine-global, so every edit is
/// visible to both pads. The config list is cached per pad slot, so without
/// this a config added/renamed/deleted via one pad stays invisible in the
/// sibling pad's list until something else invalidates it. `reresolve` picks
/// the stronger `Invalidate` (re-resolve + rebuild) for edits that can change
/// what the sibling should apply (delete); otherwise a list-only
/// `RefreshList`.
pub(super) fn refresh_sibling_pad_list(state: &mut State, slot: usize, reresolve: bool) {
    let connected = slot < 2 && state.smx_pads[1 - slot].connected;
    if let Some(intent) = sibling_refresh_intent(slot, connected, reresolve) {
        state.pad_config_intents.push(intent);
    }
}

/// Handle a confirmed save box: rename an existing config, or capture the
/// cursor pad's live tuning as a new named config in the machine-global store.
/// SMX pads only.
pub(super) fn perform_pad_profile_save(state: &mut State) {
    let Some(draft) = pad_config::take_save(&mut state.pad_config_overlay) else {
        return;
    };
    let name = draft.name.trim().to_owned();
    if name.is_empty() {
        return;
    }
    let Some(device) = pad_config::selected_device(&state.pad_config_overlay) else {
        return;
    };
    if device.backend != deadsync_input::fsr::BackendKind::Smx {
        return;
    }
    let slot = device.index;
    let Some(serial) = state.smx_pads.get(slot).map(|pad| pad.serial.clone()) else {
        return;
    };
    // Rename: just relabel the existing config (and honor the default toggle,
    // scoped to the pad being edited).
    if let Some(old) = draft.rename_of {
        queue_hardware(
            state,
            crate::SimplyLoveHardwareRequest::RenameSmxPadConfig {
                serial,
                old_name: old.clone(),
                new_name: name.clone(),
                set_default: draft.set_default,
            },
        );
        let pad = slot;
        if draft.set_default {
            // New default → re-resolve (applies it) and rebuild the list.
            state
                .pad_config_intents
                .push(PadConfigIntent::Invalidate { pad });
        } else {
            // Name changed but the applied config didn't → rebuild the list only.
            state
                .pad_config_intents
                .push(PadConfigIntent::RefreshList { pad });
            // If the renamed config was the active one, keep the marker following
            // it (checked against the mirror; the override updates the controller).
            if state.smx_applied[pad]
                .as_ref()
                .is_some_and(|a| !a.preset && a.name == old)
            {
                state.pad_config_intents.push(PadConfigIntent::Override {
                    pad,
                    applied: AppliedPadConfig {
                        preset: false,
                        name,
                    },
                });
            }
        }
        // The rename changed a name the sibling pad also lists; refresh its
        // cached copy so it doesn't show the stale name.
        refresh_sibling_pad_list(state, slot, false);
        queue_sfx(state, "assets/sounds/start.ogg");
        return;
    }
    queue_hardware(
        state,
        crate::SimplyLoveHardwareRequest::CaptureSmxPadConfig {
            pad: slot,
            name,
            set_default: draft.set_default,
            overwrite: false,
        },
    );
}

/// Resolve the profiles-list cursor to `(config_name, smx_slot)` for the
/// management actions. `None` unless the cursor pad is an in-session SMX pad
/// and the cursor is on a saved config (not "save new").
pub(super) fn pad_overlay_profile_target(state: &State) -> Option<(String, usize)> {
    let device = pad_config::selected_device(&state.pad_config_overlay)?;
    if device.backend != deadsync_input::fsr::BackendKind::Smx {
        return None;
    }
    let name = pad_config::selected_profile_name(&state.pad_config_overlay)?;
    Some((name, device.index))
}

pub(super) fn perform_pad_profile_apply(state: &mut State) {
    let Some((name, slot)) = pad_overlay_profile_target(state) else {
        return;
    };
    queue_hardware(
        state,
        crate::SimplyLoveHardwareRequest::ApplySmxPadConfig { pad: slot, name },
    );
}

/// Overwrite the cursor config with the pad's current live tuning, keeping its
/// name / default / serial. Lets the user re-capture into an existing profile
/// without retyping the name.
pub(super) fn perform_pad_profile_overwrite(state: &mut State) {
    let Some((name, slot)) = pad_overlay_profile_target(state) else {
        return;
    };
    queue_hardware(
        state,
        crate::SimplyLoveHardwareRequest::CaptureSmxPadConfig {
            pad: slot,
            name,
            set_default: false,
            overwrite: true,
        },
    );
}

pub(super) fn perform_pad_profile_set_default(state: &mut State) {
    if let Some((name, slot)) = pad_overlay_profile_target(state) {
        // Default is per pad: make this config the default for the cursor pad.
        let Some(serial) = state.smx_pads.get(slot).map(|pad| pad.serial.clone()) else {
            return;
        };
        queue_hardware(
            state,
            crate::SimplyLoveHardwareRequest::SetSmxPadConfigDefault { serial, name },
        );
        // A default change doesn't move the resolve signature, so ask the
        // controller to re-resolve (applies the new default + refreshes marker).
        state
            .pad_config_intents
            .push(PadConfigIntent::Invalidate { pad: slot });
        queue_sfx(state, "assets/sounds/start.ogg");
    }
}

pub(super) fn perform_pad_profile_delete(state: &mut State) {
    if let Some((name, slot)) = pad_overlay_profile_target(state) {
        queue_hardware(
            state,
            crate::SimplyLoveHardwareRequest::DeleteSmxPadConfig { name },
        );
        // It may have been this pad's active/default config; re-resolve so the
        // controller falls back (and the marker updates).
        state
            .pad_config_intents
            .push(PadConfigIntent::Invalidate { pad: slot });
        // The delete removes the config for every pad; the sibling re-resolves
        // too in case it was that pad's default.
        refresh_sibling_pad_list(state, slot, true);
        queue_sfx(state, "assets/sounds/start.ogg");
    }
}

pub(super) fn handle_select_music_menu_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    let dir = overlay_nav_dir(ev.action);
    if let Some(dir) = dir {
        if !ev.pressed {
            release_overlay_nav_hold(state, dir);
            return ThemeEffect::None;
        }
    } else if !ev.pressed {
        return ThemeEffect::None;
    } else {
        clear_overlay_nav_hold(state);
    }

    let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu else {
        return ThemeEffect::None;
    };

    let outcome = select_music_menu::handle_input(menu_state, ev);
    match outcome {
        select_music_menu::InputOutcome::None => {
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
            ThemeEffect::None
        }
        select_music_menu::InputOutcome::Moved => {
            queue_sfx(state, "assets/sounds/change.ogg");
            if let Some(dir) = dir {
                start_overlay_nav_hold(state, dir);
            }
            ThemeEffect::None
        }
        select_music_menu::InputOutcome::ToggleCategory(toggled_cat) => {
            let lists = build_select_music_menu(state);
            if let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu {
                menu_state.rebuild_entries(lists);
                let toggled_idx = menu_state
                    .cached_entries
                    .iter()
                    .position(|entry| {
                        matches!(
                            entry,
                            select_music_menu::Entry::CategoryHeader { category, .. }
                                if *category == toggled_cat
                        )
                    })
                    .unwrap_or(0);
                menu_state.selected_index = toggled_idx;
                menu_state.prev_selected_index = toggled_idx;
                menu_state.last_move_dir = 0;
                menu_state.focus_anim_elapsed = select_music_menu::FOCUS_TWEEN_SECONDS;
            }
            queue_sfx(state, "assets/sounds/start.ogg");
            ThemeEffect::None
        }
        select_music_menu::InputOutcome::ActivateAction(action, side) => {
            queue_sfx(state, "assets/sounds/start.ogg");
            dispatch_menu_action(state, action, side)
        }
        select_music_menu::InputOutcome::Close => {
            queue_sfx(state, "assets/sounds/start.ogg");
            hide_select_music_menu(state);
            ThemeEffect::None
        }
    }
}

pub(super) fn dispatch_menu_action(
    state: &mut State,
    action: select_music_menu::Action,
    side: profile_data::PlayerSide,
) -> ThemeEffect {
    match action {
        select_music_menu::Action::BackToMain => {
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortBySeries => apply_menu_sort(state, WheelSortMode::Series),
        select_music_menu::Action::SortByGroup => apply_menu_sort(state, WheelSortMode::Group),
        select_music_menu::Action::SortByTitle => apply_menu_sort(state, WheelSortMode::Title),
        select_music_menu::Action::SortByArtist => apply_menu_sort(state, WheelSortMode::Artist),
        select_music_menu::Action::SortByBpm => apply_menu_sort(state, WheelSortMode::Bpm),
        select_music_menu::Action::SortByLength => apply_menu_sort(state, WheelSortMode::Length),
        select_music_menu::Action::SortByMeter => apply_menu_sort(state, WheelSortMode::Meter),
        select_music_menu::Action::SortByPopularity => {
            apply_menu_sort(state, WheelSortMode::Popularity)
        }
        select_music_menu::Action::SortByRecent => apply_menu_sort(state, WheelSortMode::Recent),
        select_music_menu::Action::SortByGenre => apply_menu_sort(state, WheelSortMode::Genre),
        select_music_menu::Action::SortByTopGrades => {
            apply_menu_sort(state, WheelSortMode::TopGrades)
        }
        select_music_menu::Action::SortByPopularityP1 => {
            apply_wheel_sort(state, WheelSortMode::PopularityP1);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByPopularityP2 => {
            apply_wheel_sort(state, WheelSortMode::PopularityP2);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByRecentP1 => {
            apply_wheel_sort(state, WheelSortMode::RecentP1);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByRecentP2 => {
            apply_wheel_sort(state, WheelSortMode::RecentP2);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByTopGradesP1 => {
            apply_wheel_sort(state, WheelSortMode::TopGradesP1);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByTopGradesP2 => {
            apply_wheel_sort(state, WheelSortMode::TopGradesP2);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::PlayNextRequest => {
            // Nothing playable: stay in the menu, whose label says why.
            if requests::play_next(state) {
                hide_select_music_menu(state);
            }
            ThemeEffect::None
        }
        select_music_menu::Action::ToggleRequests => {
            // The menu relabels when the server's answer comes back.
            if let Some(open) = requests::toggled_open(state) {
                queue_online(
                    state,
                    crate::SimplyLoveOnlineRequest::Requestline(
                        crate::SimplyLoveRequestlineRequest::SetOpen { open },
                    ),
                );
            }
            ThemeEffect::None
        }
        select_music_menu::Action::CancelRequest => {
            if let Some(id) = requests::cancel_highlighted(state) {
                queue_online(
                    state,
                    crate::SimplyLoveOnlineRequest::Requestline(
                        crate::SimplyLoveRequestlineRequest::Remove { id },
                    ),
                );
            }
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::RequestlineStatus => ThemeEffect::None,
        select_music_menu::Action::SortByPlaylist(id) => {
            state.active_playlist_id = Some(id);
            apply_wheel_sort(state, WheelSortMode::Playlist);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ToggleFavorite => {
            toggle_favorite_for_selected_entry(state, side);
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SortByFavorites => {
            apply_wheel_sort(state, WheelSortMode::Favorites(side));
            hide_select_music_menu(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToSingle => {
            switch_single_player_style(state, profile_data::PlayStyle::Single);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToDouble => {
            switch_single_player_style(state, profile_data::PlayStyle::Double);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToVersus => {
            switch_two_player_style(state, profile_data::PlayStyle::Versus);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToRoutine => {
            switch_two_player_style(state, profile_data::PlayStyle::Routine);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchToCouple => {
            switch_two_player_style(state, profile_data::PlayStyle::Couple);
            ThemeEffect::None
        }
        select_music_menu::Action::HardTechArena => {
            hide_select_music_menu(state);
            state.hard_tech_arena_requested = true;
            ThemeEffect::None
        }
        select_music_menu::Action::TestInput => {
            hide_select_music_menu(state);
            show_test_input_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ConfigurePads => {
            hide_select_music_menu(state);
            show_pad_config_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ApplyPadProfile {
            p2, preset, name, ..
        } => {
            hide_select_music_menu(state);
            let _ = request_pad_profile_recall(state, p2, preset, &name);
            ThemeEffect::None
        }
        select_music_menu::Action::SongSearch => {
            hide_select_music_menu(state);
            open_song_search(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SwitchProfile => {
            show_profile_switch_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ReloadSongsCourses => {
            hide_select_music_menu(state);
            start_reload_songs_and_courses(state)
        }
        select_music_menu::Action::ShowLobbies => {
            hide_select_music_menu(state);
            show_lobby_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ViewDownloads => {
            hide_select_music_menu(state);
            show_downloads_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SrpgShop => {
            hide_select_music_menu(state);
            show_srpg_shop_overlay(state, side);
            ThemeEffect::None
        }
        select_music_menu::Action::NullOrDiePack => {
            hide_select_music_menu(state);
            pack_sync::show_from_selected(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SyncSong => {
            hide_select_music_menu(state);
            show_sync_song_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::SyncPack => {
            hide_select_music_menu(state);
            show_sync_pack_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::PlayReplay => {
            hide_select_music_menu(state);
            show_replay_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::PracticeMode => {
            hide_select_music_menu(state);
            ThemeEffect::Navigate(Screen::Practice)
        }
        select_music_menu::Action::ShowLeaderboard => {
            hide_select_music_menu(state);
            show_leaderboard_overlay(state);
            ThemeEffect::None
        }
        select_music_menu::Action::ShowSetSummary => {
            hide_select_music_menu(state);
            ThemeEffect::Navigate(crate::screens::Screen::EvaluationSummary)
        }
    }
}

pub(super) fn apply_menu_sort(state: &mut State, sort: WheelSortMode) -> ThemeEffect {
    apply_wheel_sort(state, sort);
    hide_select_music_menu(state);
    if !state.policy.interaction.remember_last_sort {
        return ThemeEffect::None;
    }
    let Some(sort) = saved_sort(sort) else {
        return ThemeEffect::None;
    };
    ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Config(
        crate::SimplyLoveConfigRequest::SelectMusic(
            crate::SimplyLoveSelectMusicConfigRequest::LastSort(sort),
        ),
    ))
}

pub(super) fn handle_song_search_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    if state.song_search.is_hidden() {
        return ThemeEffect::None;
    }
    // Keyboard goes through the raw key path; only pad actions drive it here.
    if ev.source == InputSource::Keyboard {
        return ThemeEffect::None;
    }
    if modal_blocks_arrow(state, ev.action) {
        return ThemeEffect::None;
    }

    // Vertical: move the highlight (with hold-to-repeat).
    if let Some(dir) = overlay_ud_dir(ev.action) {
        if !ev.pressed {
            release_overlay_nav_hold(state, dir);
            return ThemeEffect::None;
        }
        start_overlay_nav_hold(state, dir);
        if let select_music_menu::SongSearchState::Open(open) = &mut state.song_search {
            let _ = select_music_menu::song_search_move(open, overlay_nav_delta(dir));
        }
        return ThemeEffect::None;
    }

    if !ev.pressed {
        return ThemeEffect::None;
    }

    // Horizontal: toggle the search scope (Songs <-> Packs).
    if overlay_horizontal(ev.action) {
        clear_overlay_nav_hold(state);
        toggle_song_search_scope(state);
        return ThemeEffect::None;
    }

    clear_overlay_nav_hold(state);
    match ev.action {
        VirtualAction::p1_start | VirtualAction::p2_start => {
            commit_song_search(state);
        }
        VirtualAction::p1_back
        | VirtualAction::p2_back
        | VirtualAction::p1_select
        | VirtualAction::p2_select => {
            cancel_song_search(state);
        }
        _ => {}
    }
    ThemeEffect::None
}

