use super::*;

pub fn handle_raw_pad_event(state: &mut State, pad_event: &PadEvent) {
    test_input::apply_raw_pad_event(&mut state.test_input_state, pad_event);
}

pub fn handle_raw_key_event(state: &mut State, key_event: &RawKeyboardEvent) {
    test_input::apply_raw_key_event(&mut state.test_input_state, key_event);
}

#[inline]
pub(super) fn prepend_sfx(path_opt: Option<&'static str>, effect: ThemeEffect) -> ThemeEffect {
    let Some(path) = path_opt else {
        return effect;
    };
    if matches!(effect, ThemeEffect::None) {
        crate::effects::sfx(path)
    } else {
        crate::effects::sfx_then(path, effect)
    }
}

pub(super) fn favorite_toggle_effect(
    side: profile_data::PlayerSide,
    is_now_favorite: bool,
) -> ThemeEffect {
    let sound = crate::screens::favorite_code::toggle_sfx(is_now_favorite);
    ThemeEffect::sequence(
        crate::effects::sfx(sound),
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::ToggleEvaluationFavorite { side },
        )),
    )
}


pub fn handle_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    handle_input_impl(state, ev, false)
}

pub fn handle_session_input(state: &mut State, ev: &InputEvent) -> ThemeEffect {
    handle_input_impl(state, ev, true)
}

pub(super) fn handle_input_impl(state: &mut State, ev: &InputEvent, game_session: bool) -> ThemeEffect {
    // Feed virtual input through the test_input state so the highlight feedback on the
    // EvalPane::TestInput pad reflects MENU buttons / Start / Select while the pane is active.
    test_input::apply_virtual_input(&mut state.test_input_state, ev);

    // When the TestInput pane is active and OnlyDedicatedMenuButtons is on, gameplay
    // arrow presses are routed here purely to drive the pad's highlight feedback —
    // they must NOT also trigger pane cycling, favorite-code tracking, or other
    // arrow-driven side effects. Short-circuit before the rest of the handler.
    if ev.action.is_gameplay_arrow()
        && state.context.policy.only_dedicated_menu_buttons
        && test_input_pane_active(state)
    {
        return ThemeEffect::None;
    }

    let chord_side = if state.context.policy.three_key_navigation {
        state.menu_lr_chord.update(ev)
    } else {
        None
    };
    if !ev.pressed
        && let Some(side) = screen_input::menu_lr_side(ev.action)
    {
        state.menu_lr_undo[profile_data::player_side_index(side)] = 0;
    }
    // Track favorite pad code on arrow presses (not menu buttons)
    let mut favorite_effect = ThemeEffect::None;
    if ev.pressed
        && let Some(side) = state.favorite_code.check(ev.action, ev.timestamp)
        && !state.context.players[profile_data::player_side_index(side)].guest
    {
        // Toggle favorite for the chart that was just played
        for (player_idx, si) in state
            .score_info
            .iter()
            .enumerate()
            .filter_map(|(player_idx, score_info)| score_info.as_ref().map(|si| (player_idx, si)))
        {
            if si.side == side {
                state.favorites[player_idx] = !state.favorites[player_idx];
                favorite_effect = favorite_toggle_effect(
                    side,
                    state.favorites[player_idx],
                );
                break;
            }
        }
    }
    let local = evaluation_lobby_players(state);
    if state.lobby_session.handle_input(local, ev) {
        return ThemeEffect::sequence(favorite_effect, ThemeEffect::None);
    }
    if !ev.pressed {
        return ThemeEffect::sequence(favorite_effect, ThemeEffect::None);
    }
    if !game_session && state.auto_advance_seconds.is_some() {
        return ThemeEffect::sequence(favorite_effect, ThemeEffect::None);
    }
    if state.event_overlay_visible {
        let play_style = state.context.play_style;
        let mut shift_event_page = |controller: profile_data::PlayerSide, dir: i32| {
            let player_idx = profile_data::runtime_player_index(play_style, controller);
            let Some(si) = state.score_info.get(player_idx).and_then(|s| s.as_ref()) else {
                return false;
            };
            if si.side != controller {
                return false;
            }
            let Some(progress) = state.event_progress.get(player_idx) else {
                return false;
            };
            let page_count = event_overlay_page_count(progress.as_slice());
            if page_count <= 1 {
                return false;
            }
            let old_page = state.event_overlay_page[player_idx];
            state.event_overlay_page[player_idx] =
                (state.event_overlay_page[player_idx] as i32 + dir).rem_euclid(page_count as i32)
                    as usize;
            state.event_overlay_page[player_idx] != old_page
        };
        if let Some(side) = chord_side {
            let undo = state.menu_lr_undo[profile_data::player_side_index(side)];
            state.menu_lr_undo[profile_data::player_side_index(side)] = 0;
            if undo != 0 {
                let _ = shift_event_page(side, i32::from(undo));
            }
            return ThemeEffect::sequence(
                favorite_effect,
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                    crate::SimplyLoveMediaRequest::Screenshot(Some(side)),
                )),
            );
        }
        return ThemeEffect::sequence(
            favorite_effect,
            match ev.action {
                VirtualAction::p1_back
                | VirtualAction::p1_start
                | VirtualAction::p2_back
                | VirtualAction::p2_start => {
                    dismiss_event_overlay(state);
                    ThemeEffect::None
                }
                VirtualAction::p1_left | VirtualAction::p1_menu_left => {
                    state.menu_lr_undo
                        [profile_data::player_side_index(profile_data::PlayerSide::P1)] =
                        if shift_event_page(profile_data::PlayerSide::P1, -1) {
                            1
                        } else {
                            0
                        };
                    ThemeEffect::None
                }
                VirtualAction::p1_right | VirtualAction::p1_menu_right => {
                    state.menu_lr_undo
                        [profile_data::player_side_index(profile_data::PlayerSide::P1)] =
                        if shift_event_page(profile_data::PlayerSide::P1, 1) {
                            -1
                        } else {
                            0
                        };
                    ThemeEffect::None
                }
                VirtualAction::p2_left | VirtualAction::p2_menu_left => {
                    state.menu_lr_undo
                        [profile_data::player_side_index(profile_data::PlayerSide::P2)] =
                        if shift_event_page(profile_data::PlayerSide::P2, -1) {
                            1
                        } else {
                            0
                        };
                    ThemeEffect::None
                }
                VirtualAction::p2_right | VirtualAction::p2_menu_right => {
                    state.menu_lr_undo
                        [profile_data::player_side_index(profile_data::PlayerSide::P2)] =
                        if shift_event_page(profile_data::PlayerSide::P2, 1) {
                            -1
                        } else {
                            0
                        };
                    ThemeEffect::None
                }
                _ => ThemeEffect::None,
            },
        );
    }
    if state.result_dialog_visible {
        let mut shift_result_page = |controller: profile_data::PlayerSide, direction: i32| {
            state.result_dialogs[profile_data::player_side_index(controller)]
                .as_mut()
                .is_some_and(|dialog| dialog.shift_page(direction))
        };
        if let Some(side) = chord_side {
            let side_idx = profile_data::player_side_index(side);
            let undo = state.menu_lr_undo[side_idx];
            state.menu_lr_undo[side_idx] = 0;
            if undo != 0 {
                let _ = shift_result_page(side, i32::from(undo));
            }
            return ThemeEffect::sequence(
                favorite_effect,
                ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                    crate::SimplyLoveMediaRequest::Screenshot(Some(side)),
                )),
            );
        }
        return ThemeEffect::sequence(
            favorite_effect,
            match ev.action {
                VirtualAction::p1_back
                | VirtualAction::p1_start
                | VirtualAction::p2_back
                | VirtualAction::p2_start => {
                    dismiss_result_dialogs(state);
                    ThemeEffect::None
                }
                VirtualAction::p1_left | VirtualAction::p1_menu_left => {
                    state.menu_lr_undo
                        [profile_data::player_side_index(profile_data::PlayerSide::P1)] =
                        if shift_result_page(profile_data::PlayerSide::P1, -1) {
                            1
                        } else {
                            0
                        };
                    ThemeEffect::None
                }
                VirtualAction::p1_right | VirtualAction::p1_menu_right => {
                    state.menu_lr_undo
                        [profile_data::player_side_index(profile_data::PlayerSide::P1)] =
                        if shift_result_page(profile_data::PlayerSide::P1, 1) {
                            -1
                        } else {
                            0
                        };
                    ThemeEffect::None
                }
                VirtualAction::p2_left | VirtualAction::p2_menu_left => {
                    state.menu_lr_undo
                        [profile_data::player_side_index(profile_data::PlayerSide::P2)] =
                        if shift_result_page(profile_data::PlayerSide::P2, -1) {
                            1
                        } else {
                            0
                        };
                    ThemeEffect::None
                }
                VirtualAction::p2_right | VirtualAction::p2_menu_right => {
                    state.menu_lr_undo
                        [profile_data::player_side_index(profile_data::PlayerSide::P2)] =
                        if shift_result_page(profile_data::PlayerSide::P2, 1) {
                            -1
                        } else {
                            0
                        };
                    ThemeEffect::None
                }
                _ => ThemeEffect::None,
            },
        );
    }
    let play_style = state.context.play_style;
    let enable_groovestats = state.context.policy.enable_groovestats;
    let enable_arrowcloud = state.context.policy.enable_arrowcloud;
    let only_dedicated_menu_buttons = state.context.policy.only_dedicated_menu_buttons;
    let arrowcloud_linked: [bool; MAX_PLAYERS] = std::array::from_fn(|player_idx| {
        let player = &state.context.players[player_idx];
        player.groovestats_linked && player.arrowcloud_linked
    });
    let player_idx_for_controller = |controller: profile_data::PlayerSide| {
        if play_style.is_versus() {
            profile_data::player_side_index(controller)
        } else {
            0
        }
    };
    let mut shift_pane_for = |controller: profile_data::PlayerSide, dir: i32| {
        let controller_idx = profile_data::player_side_index(controller);
        let player_idx = player_idx_for_controller(controller);
        let Some(si) = state.score_info.get(player_idx).and_then(|s| s.as_ref()) else {
            return false;
        };
        let old_pane = state.active_pane[controller_idx];
        let has_hard_ex = si.show_hard_ex_score;
        let has_online_panes = state.allow_online_panes;
        let gs_side = if play_style.is_versus() {
            controller
        } else {
            state.context.player_side
        };
        if has_online_panes {
            state.leaderboards_requested[player_idx] = true;
        }
        let has_gs = eval_has_gs_pane(has_online_panes, enable_groovestats);
        let has_qr = has_gs
            && !matches!(
                state.submissions[player_idx]
                    .groovestats_status
                    .or(state.submit_groovestats_fallback[player_idx]),
                Some(score_data::GrooveStatsSubmitUiStatus::Submitted)
            );
        let has_itl = eval_has_itl_pane(has_gs, si);
        let has_srpg = eval_has_srpg_pane(has_gs, si);
        let has_arrowcloud = eval_has_arrowcloud_pane(
            has_online_panes,
            enable_groovestats,
            enable_arrowcloud,
            arrowcloud_linked[profile_data::player_side_index(gs_side)],
        );

        let mut panes = eval_pane_cycle(
            has_hard_ex,
            has_qr,
            has_gs,
            has_srpg,
            has_itl,
            has_arrowcloud,
            eval_has_test_input_pane(only_dedicated_menu_buttons),
            eval_has_arrow_timing_pane(si),
        );
        if si.golf_score.is_some() {
            panes.push(EvalPane::Golf);
        }
        state.active_pane[controller_idx] =
            eval_pane_shift_in_cycle(state.active_pane[controller_idx], dir, &panes);

        // Don't allow duplicate panes in single/double.
        if !play_style.is_versus() {
            let other_idx = 1 - controller_idx;
            state.active_pane[controller_idx] = eval_pane_skip_duplicate(
                state.active_pane[controller_idx],
                state.active_pane[other_idx],
                dir,
                &panes,
            );
        }
        state.active_pane[controller_idx] != old_pane
    };
    let mut shift_graph_for = |controller: profile_data::PlayerSide, dir: i32| {
        let controller_idx = profile_data::player_side_index(controller);
        let player_idx = player_idx_for_controller(controller);
        let Some(si) = state.score_info.get(player_idx).and_then(|s| s.as_ref()) else {
            return;
        };

        state.active_graph[controller_idx] = eval_graph_shift(
            state.active_graph[controller_idx],
            dir,
            si.show_fa_plus_pane,
            si.show_hard_ex_score,
        );

        // Single/double have one lower graph; keep both controller slots in sync.
        if !play_style.is_versus() {
            let other_idx = 1 - controller_idx;
            state.active_graph[other_idx] = state.active_graph[controller_idx];
        }
    };
    if let Some(side) = chord_side {
        let undo = state.menu_lr_undo[profile_data::player_side_index(side)];
        state.menu_lr_undo[profile_data::player_side_index(side)] = 0;
        if undo != 0 {
            let _ = shift_pane_for(side, i32::from(undo));
        }
        return ThemeEffect::sequence(
            favorite_effect,
            ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Media(
                crate::SimplyLoveMediaRequest::Screenshot(Some(side)),
            )),
        );
    }

    let effect = match ev.action {
        VirtualAction::p1_back
        | VirtualAction::p1_start
        | VirtualAction::p2_back
        | VirtualAction::p2_start => {
            if game_session {
                ThemeEffect::LeaveEvaluation
            } else if state.return_to_course {
                ThemeEffect::Navigate(Screen::SelectCourse)
            } else {
                prepend_sfx(Some("assets/sounds/start.ogg"), ThemeEffect::Navigate(Screen::SelectMusic))
            }
        }
        VirtualAction::p1_right | VirtualAction::p1_menu_right => {
            state.menu_lr_undo[profile_data::player_side_index(profile_data::PlayerSide::P1)] =
                if shift_pane_for(profile_data::PlayerSide::P1, 1) {
                    -1
                } else {
                    0
                };
            ThemeEffect::None
        }
        VirtualAction::p1_left | VirtualAction::p1_menu_left => {
            state.menu_lr_undo[profile_data::player_side_index(profile_data::PlayerSide::P1)] =
                if shift_pane_for(profile_data::PlayerSide::P1, -1) {
                    1
                } else {
                    0
                };
            ThemeEffect::None
        }
        VirtualAction::p1_up | VirtualAction::p1_menu_up => {
            shift_graph_for(profile_data::PlayerSide::P1, -1);
            ThemeEffect::None
        }
        VirtualAction::p1_down | VirtualAction::p1_menu_down => {
            shift_graph_for(profile_data::PlayerSide::P1, 1);
            ThemeEffect::None
        }
        VirtualAction::p2_right | VirtualAction::p2_menu_right => {
            state.menu_lr_undo[profile_data::player_side_index(profile_data::PlayerSide::P2)] =
                if shift_pane_for(profile_data::PlayerSide::P2, 1) {
                    -1
                } else {
                    0
                };
            ThemeEffect::None
        }
        VirtualAction::p2_left | VirtualAction::p2_menu_left => {
            state.menu_lr_undo[profile_data::player_side_index(profile_data::PlayerSide::P2)] =
                if shift_pane_for(profile_data::PlayerSide::P2, -1) {
                    1
                } else {
                    0
                };
            ThemeEffect::None
        }
        VirtualAction::p2_up | VirtualAction::p2_menu_up => {
            shift_graph_for(profile_data::PlayerSide::P2, -1);
            ThemeEffect::None
        }
        VirtualAction::p2_down | VirtualAction::p2_menu_down => {
            shift_graph_for(profile_data::PlayerSide::P2, 1);
            ThemeEffect::None
        }
        _ => ThemeEffect::None,
    };
    ThemeEffect::sequence(favorite_effect, effect)
}

