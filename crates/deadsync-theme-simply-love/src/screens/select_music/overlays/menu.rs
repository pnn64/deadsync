use super::super::*;

#[inline(always)]
pub(in crate::screens::select_music) fn show_select_music_menu(state: &mut State) {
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
pub(in crate::screens::select_music) fn hide_select_music_menu(state: &mut State) {
    state.select_music_menu = select_music_menu::State::Hidden;
    clear_menu_chord(state);
    clear_overlay_nav_hold(state);
    clear_nav_hold(state);
}

#[inline(always)]
pub(in crate::screens::select_music) fn try_open_select_music_menu(state: &mut State) -> bool {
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
pub(in crate::screens::select_music) fn try_open_select_music_menu_with_select_start(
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
pub(in crate::screens::select_music) fn try_change_difficulty_with_select(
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
pub(in crate::screens::select_music) fn update_select_hold_state(state: &mut State, ev: &InputEvent) {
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
pub(in crate::screens::select_music) fn build_pad_profile_menu_items(state: &State) -> Option<Vec<select_music_menu::Item>> {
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

pub(in crate::screens::select_music) fn build_select_music_menu(state: &State) -> select_music_menu::MenuLists {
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
pub(in crate::screens::select_music) fn rebuild_select_music_menu(state: &mut State) {
    let lists = build_select_music_menu(state);
    if let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu {
        menu_state.rebuild_entries(lists);
    }
}

#[inline(always)]
pub(in crate::screens::select_music) fn move_select_music_menu(state: &mut State, delta: isize) -> bool {
    let select_music_menu::State::Visible(ref mut menu_state) = state.select_music_menu else {
        return false;
    };
    select_music_menu::move_selection(menu_state, menu_state.cached_entries.len(), delta)
}

#[inline(always)]
pub(in crate::screens::select_music) fn show_test_input_overlay(state: &mut State) {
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
pub(in crate::screens::select_music) const fn hide_test_input_overlay(state: &mut State) {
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

pub(in crate::screens::select_music) fn show_pad_config_overlay(state: &mut State) {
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
pub(in crate::screens::select_music) const fn hide_pad_config_overlay(state: &mut State) {
    state.pad_config_overlay_visible = false;
}

pub(in crate::screens::select_music) fn show_lobby_overlay(state: &mut State) {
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

