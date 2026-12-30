use super::super::*;
use deadlib_assets::AssetView;
use deadsync_profile as profile_data;

pub(in crate::screens::options) const fn qr_login_policy_from_index(index: usize) -> crate::SimplyLoveQrLoginPolicy {
    match index {
        0 => crate::SimplyLoveQrLoginPolicy::Always,
        2 => crate::SimplyLoveQrLoginPolicy::Disabled,
        _ => crate::SimplyLoveQrLoginPolicy::Sometimes,
    }
}

pub(in crate::screens::options) const fn srpg_shop_folder_from_index(index: usize) -> crate::SimplyLoveSrpgShopFolder {
    match index {
        1 => crate::SimplyLoveSrpgShopFolder::Shops,
        2 => crate::SimplyLoveSrpgShopFolder::Faction,
        _ => crate::SimplyLoveSrpgShopFolder::Unlocks,
    }
}

pub(in crate::screens::options) const fn lights_driver_from_index(index: usize) -> crate::SimplyLoveLightsDriver {
    match index {
        1 => crate::SimplyLoveLightsDriver::Snek,
        2 => crate::SimplyLoveLightsDriver::Litboard,
        3 => crate::SimplyLoveLightsDriver::Win32Serial,
        4 => crate::SimplyLoveLightsDriver::Fusion,
        5 => crate::SimplyLoveLightsDriver::Gpb,
        6 => crate::SimplyLoveLightsDriver::PacDrive,
        7 => crate::SimplyLoveLightsDriver::PiuioLeds,
        8 => crate::SimplyLoveLightsDriver::Itgio,
        9 => crate::SimplyLoveLightsDriver::HidBlueDot,
        10 => crate::SimplyLoveLightsDriver::Stac2,
        11 => crate::SimplyLoveLightsDriver::MinimaidHid,
        _ => crate::SimplyLoveLightsDriver::Off,
    }
}

pub(in crate::screens::options) const fn gameplay_pad_lights_from_index(index: usize) -> crate::SimplyLoveGameplayPadLights {
    if index == 1 {
        crate::SimplyLoveGameplayPadLights::Chart
    } else {
        crate::SimplyLoveGameplayPadLights::Input
    }
}

pub(in crate::screens::options) fn single_pad_assignment_request(
    view: &SmxAssignmentView,
    player_index: usize,
) -> Option<crate::SimplyLoveHardwareRequest> {
    let serial = view
        .pads
        .iter()
        .find(|pad| pad.connected && !pad.serial.is_empty())?
        .serial
        .clone();
    let (p1_serial, p2_serial) = if player_index == 1 {
        (None, Some(serial))
    } else {
        (Some(serial), None)
    };
    Some(crate::SimplyLoveHardwareRequest::AssignSmxPads {
        p1_serial,
        p2_serial,
    })
}

pub(in crate::screens::options) fn move_main_selection(state: &mut State, dir: NavDirection) {
    let total = visible_items(state).len();
    if total == 0 {
        return;
    }
    state.selected = match dir {
        NavDirection::Up => {
            if state.selected == 0 {
                total - 1
            } else {
                state.selected - 1
            }
        }
        NavDirection::Down => (state.selected + 1) % total,
    };
}

pub(in crate::screens::options) fn move_options_selection_vertical(
    state: &mut State,
    asset_manager: &dyn AssetView,
    dir: NavDirection,
) {
    match state.view {
        OptionsView::Main => move_main_selection(state, dir),
        OptionsView::Submenu(kind) => {
            move_submenu_selection_vertical(state, asset_manager, kind, dir, NavWrap::Wrap);
        }
    }
}

pub(in crate::screens::options) const fn start_side(action: VirtualAction) -> Option<profile_data::PlayerSide> {
    match action {
        VirtualAction::p1_start => Some(profile_data::PlayerSide::P1),
        VirtualAction::p2_start => Some(profile_data::PlayerSide::P2),
        _ => None,
    }
}

pub(in crate::screens::options) const fn on_start_press(state: &mut State, side: profile_data::PlayerSide) {
    let idx = profile_data::player_side_index(side);
    state.start_input[idx].held = true;
    let start_input = &mut state.start_input[idx];
    screen_input::reset_hold_repeat(
        &mut start_input.held_for,
        &mut start_input.next_repeat_at,
        NAV_INITIAL_HOLD_DELAY,
    );
}

pub(in crate::screens::options) fn clear_start_hold(state: &mut State, side: profile_data::PlayerSide) {
    let idx = profile_data::player_side_index(side);
    state.start_input[idx] = OptionsStartInput::default();
}

pub(in crate::screens::options) const fn dedicated_three_key_options_event(action: VirtualAction) -> bool {
    matches!(
        action,
        VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left
            | VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right
            | VirtualAction::p1_start
            | VirtualAction::p2_start
            | VirtualAction::p1_select
            | VirtualAction::p2_select
    )
}

pub(in crate::screens::options) const fn dedicated_three_key_menu_nav(view: OptionsView) -> bool {
    matches!(
        view,
        OptionsView::Main | OptionsView::Submenu(SubmenuKind::Input)
    )
}

/// Whether Left/Right on the focused submenu row should fall through to
/// vertical navigation (like the main menu) instead of cycling a value: true
/// for rows with nothing to cycle, i.e. pure link/action rows (a single
/// localized "Open" choice), rows with no choices, and the Exit row. Value
/// rows keep Left/Right, including ones whose single choice is a placeholder
/// for a numeric Left/Right adjustment (e.g. the volume sliders).
pub(in crate::screens::options) fn selected_row_lr_navigates(state: &State) -> bool {
    let OptionsView::Submenu(kind) = state.view else {
        return false;
    };
    let rows = submenu_rows(kind);
    let Some(row_idx) = submenu_visible_row_to_actual(state, kind, state.sub_selected) else {
        return true; // Exit row: nothing to cycle.
    };
    let Some(row) = rows.get(row_idx) else {
        return false;
    };
    let open_link = matches!(
        row.choices,
        [Choice::Localized(key)] if key.section == "Common" && key.key == "Open"
    );
    open_link || row_choices(state, kind, rows, row_idx).is_empty()
}

pub(in crate::screens::options) fn handle_dedicated_three_key_start_nav(
    state: &mut State,
    asset_manager: &dyn AssetView,
    kind: SubmenuKind,
    side: profile_data::PlayerSide,
    repeated: bool,
) -> ThemeEffect {
    if screen_input::menu_lr_both_held(&state.menu_lr_chord, side) {
        move_submenu_selection_vertical(
            state,
            asset_manager,
            kind,
            NavDirection::Up,
            NavWrap::Clamp,
        );
        return ThemeEffect::None;
    }
    if selected_row_lr_navigates(state) {
        if repeated {
            return ThemeEffect::None;
        }
        clear_navigation_holds(state);
        return activate_current_selection(state, asset_manager);
    }
    move_submenu_selection_vertical(
        state,
        asset_manager,
        kind,
        NavDirection::Down,
        NavWrap::Clamp,
    );
    ThemeEffect::None
}

pub(in crate::screens::options) fn repeat_held_dedicated_three_key_start(
    state: &mut State,
    asset_manager: &dyn AssetView,
    side: profile_data::PlayerSide,
    dt: f32,
) -> Option<ThemeEffect> {
    let OptionsView::Submenu(kind) = state.view else {
        clear_start_hold(state, side);
        return None;
    };
    if dedicated_three_key_menu_nav(state.view) {
        clear_start_hold(state, side);
        return None;
    }
    let idx = profile_data::player_side_index(side);
    if !state.start_input[idx].held {
        return None;
    }
    let start_input = &mut state.start_input[idx];
    if !screen_input::advance_hold_repeat(
        &mut start_input.held_for,
        &mut start_input.next_repeat_at,
        NAV_REPEAT_SCROLL_INTERVAL,
        dt,
    ) {
        return None;
    }
    let action = handle_dedicated_three_key_start_nav(state, asset_manager, kind, side, true);
    (!matches!(action, ThemeEffect::None)).then_some(action)
}

pub(in crate::screens::options) fn handle_dedicated_three_key_options_input(
    state: &mut State,
    asset_manager: &dyn AssetView,
    ev: &InputEvent,
) -> ThemeEffect {
    if !ev.pressed {
        match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left => {
                state.menu_lr_undo = 0;
                on_nav_release(state, NavDirection::Up);
                on_lr_release(state, -1);
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right => {
                state.menu_lr_undo = 0;
                on_nav_release(state, NavDirection::Down);
                on_lr_release(state, 1);
            }
            VirtualAction::p1_start => clear_start_hold(state, profile_data::PlayerSide::P1),
            VirtualAction::p2_start => clear_start_hold(state, profile_data::PlayerSide::P2),
            VirtualAction::p1_select | VirtualAction::p2_select => {
                on_nav_release(state, NavDirection::Up);
            }
            _ => {}
        }
        return ThemeEffect::None;
    }

    if dedicated_three_key_menu_nav(state.view) {
        return match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left => {
                move_options_selection_vertical(state, asset_manager, NavDirection::Up);
                on_nav_press(state, NavDirection::Up);
                ThemeEffect::None
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right => {
                move_options_selection_vertical(state, asset_manager, NavDirection::Down);
                on_nav_press(state, NavDirection::Down);
                ThemeEffect::None
            }
            VirtualAction::p1_start | VirtualAction::p2_start => {
                clear_navigation_holds(state);
                activate_current_selection(state, asset_manager)
            }
            VirtualAction::p1_select | VirtualAction::p2_select => {
                move_options_selection_vertical(state, asset_manager, NavDirection::Up);
                on_nav_press(state, NavDirection::Up);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        };
    }

    match state.view {
        OptionsView::Submenu(kind) => match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left => {
                if selected_row_lr_navigates(state) {
                    move_options_selection_vertical(state, asset_manager, NavDirection::Up);
                    on_nav_press(state, NavDirection::Up);
                    return ThemeEffect::None;
                }
                if let Some(action) =
                    apply_submenu_choice_delta(state, asset_manager, -1, NavWrap::Wrap)
                {
                    on_lr_press(state, -1);
                    return action;
                }
                on_lr_press(state, -1);
                ThemeEffect::None
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right => {
                if selected_row_lr_navigates(state) {
                    move_options_selection_vertical(state, asset_manager, NavDirection::Down);
                    on_nav_press(state, NavDirection::Down);
                    return ThemeEffect::None;
                }
                if let Some(action) =
                    apply_submenu_choice_delta(state, asset_manager, 1, NavWrap::Wrap)
                {
                    on_lr_press(state, 1);
                    return action;
                }
                on_lr_press(state, 1);
                ThemeEffect::None
            }
            VirtualAction::p1_start | VirtualAction::p2_start => {
                let Some(side) = start_side(ev.action) else {
                    return ThemeEffect::None;
                };
                on_start_press(state, side);
                handle_dedicated_three_key_start_nav(state, asset_manager, kind, side, false)
            }
            VirtualAction::p1_select | VirtualAction::p2_select => {
                move_options_selection_vertical(state, asset_manager, NavDirection::Up);
                on_nav_press(state, NavDirection::Up);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        },
        OptionsView::Main => ThemeEffect::None,
    }
}

/// The submenu a given submenu sits under (`None` = it opens straight off the
/// main options list). The single source of truth for back navigation: when we
/// return to a parent submenu we must also restore *its* parent link, otherwise
/// a third-level page (e.g. SMX Config) would strand its parent (Input Options)
/// with no way back to the Input launcher.
pub(in crate::screens::options) const fn submenu_parent_kind_of(
    state: &State,
    kind: SubmenuKind,
) -> Option<SubmenuKind> {
    match kind {
        SubmenuKind::Graphics if state.split_graphics => Some(SubmenuKind::GraphicsBasic),
        SubmenuKind::InputBackend => Some(SubmenuKind::Input),
        SubmenuKind::SmxConfig => Some(SubmenuKind::InputBackend),
        SubmenuKind::GrooveStats | SubmenuKind::ArrowCloud | SubmenuKind::ScoreImport => {
            Some(SubmenuKind::OnlineScoring)
        }
        SubmenuKind::NullOrDieOptions | SubmenuKind::SyncPacks => Some(SubmenuKind::NullOrDie),
        _ => None,
    }
}

pub(in crate::screens::options) const fn cancel_current_view(state: &mut State) -> ThemeEffect {
    match state.view {
        OptionsView::Main => ThemeEffect::Navigate(Screen::Menu),
        OptionsView::Submenu(_) => {
            if let Some(parent_kind) = state.submenu_parent_kind {
                state.pending_submenu_kind = Some(parent_kind);
                // Restore the parent's own parent so a further Back keeps climbing.
                state.pending_submenu_parent_kind = submenu_parent_kind_of(state, parent_kind);
                state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
            } else {
                state.submenu_transition = SubmenuTransition::FadeOutToMain;
            }
            state.submenu_fade_t = 0.0;
            ThemeEffect::None
        }
    }
}

pub(in crate::screens::options) fn undo_three_key_selection(state: &mut State, asset_manager: &dyn AssetView) {
    match state.menu_lr_undo {
        1 => match state.view {
            OptionsView::Main => {
                let total = visible_items(state).len();
                if total > 0 {
                    state.selected = (state.selected + 1) % total;
                }
            }
            OptionsView::Submenu(kind) => {
                move_submenu_selection_vertical(
                    state,
                    asset_manager,
                    kind,
                    NavDirection::Down,
                    NavWrap::Wrap,
                );
            }
        },
        -1 => match state.view {
            OptionsView::Main => {
                let total = visible_items(state).len();
                if total > 0 {
                    state.selected = if state.selected == 0 {
                        total - 1
                    } else {
                        state.selected - 1
                    };
                }
            }
            OptionsView::Submenu(kind) => {
                move_submenu_selection_vertical(
                    state,
                    asset_manager,
                    kind,
                    NavDirection::Up,
                    NavWrap::Wrap,
                );
            }
        },
        _ => {}
    }
}

