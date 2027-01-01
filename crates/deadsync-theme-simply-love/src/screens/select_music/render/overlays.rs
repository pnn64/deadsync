use super::super::*;

#[derive(Clone, Copy)]
struct ResolvedScoreboxSlot {
    side_index: usize,
    center_x: f32,
    center_y: f32,
    zoom: f32,
    z_boost: i16,
    elapsed_seconds: f32,
    rows_alpha: f32,
    steady_pane: Option<usize>,
    plan_revision: u64,
}

fn emit_scorebox_slot(
    actors: &mut Vec<Actor>,
    plan: &gs_scorebox::SelectMusicScoreboxPlan,
    slot: &ResolvedScoreboxSlot,
) {
    if slot.z_boost == 0 {
        plan.push_actors(
            actors,
            slot.center_x,
            slot.center_y,
            slot.zoom,
            slot.elapsed_seconds,
            slot.rows_alpha,
        );
        return;
    }
    let mut children = Vec::with_capacity(4 + gs_scorebox::SCOREBOX_NUM_ENTRIES * 6);
    plan.push_actors(
        &mut children,
        slot.center_x,
        slot.center_y,
        slot.zoom,
        slot.elapsed_seconds,
        slot.rows_alpha,
    );
    if !children.is_empty() {
        actors.push(Actor::Frame {
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            background: None,
            z: slot.z_boost,
            children,
        });
    }
}

pub(in crate::screens::select_music) fn push_scoreboxes(
    actors: &mut Vec<Actor>,
    state: &State,
    charts: [Option<&ChartData>; 2],
    screen: PanelScreen,
    scorebox_plans: &mut [gs_scorebox::SelectMusicScoreboxPlan; 2],
    scoreboxes_panel: &mut Panel<ScoreboxesInput>,
) {
    let presentation = state.policy.presentation;
    // GrooveStats scorebox placement.
    // Auto keeps the current layout, including pane placement for both-GS versus.
    // StepPane forces the scorebox into the pane area whenever it is shown.
    if !presentation.show_scorebox || !presentation.scorebox_cycle_enabled {
        return;
    }
    let allow_gs_fetch = allow_gs_fetch_for_selection(state);
    if !allow_gs_fetch {
        return;
    }

    let play_style = state.session.play_style;
    let solo_side = solo_runtime_side(play_style, state.session.player_side);
    let is_versus = play_style.is_versus();
    let selected_chart_hashes = charts.map(|chart| chart.map(|chart| chart.short_hash.as_str()));

    let pane_layout = select_pane::layout();
    let scorebox_zoom = widescale(0.95, 1.0);
    let scorebox_side_inset = 320.0;
    let fit_scorebox_x = |center_x: f32, zoom: f32| {
        let screen_w = screen_width();
        let half_w = crate::scorebox::SCOREBOX_W * zoom * 0.5;
        if screen_w <= half_w * 2.0 {
            screen_w * 0.5
        } else {
            center_x.clamp(half_w, screen_w - half_w)
        }
    };
    let scorebox_center_wheel = fit_scorebox_x(
        screen_width().mul_add(0.25, -5.0) + scorebox_side_inset,
        scorebox_zoom,
    );
    let footer_top = screen_height() - 32.0;
    let scorebox_center_y_p1_single = footer_top - 44.0;
    let tech_box_bottom_y = screen_center_y() + 111.0 + 32.0;
    let pane_to_tech_gap = pane_layout.pane_top - tech_box_bottom_y;
    let scorebox_center_y_above_pane =
        40.0f32.mul_add(-scorebox_zoom, pane_layout.pane_top) - pane_to_tech_gap;
    let p1_online =
        state.scoreboxes[profile_data::player_side_index(profile_data::PlayerSide::P1)]
            .online_active;
    let p2_online =
        state.scoreboxes[profile_data::player_side_index(profile_data::PlayerSide::P2)]
            .online_active;
    let both_online_versus = is_versus && p1_online && p2_online;
    let force_step_pane = presentation.scorebox_in_step_pane;
    let use_pane_scorebox = both_online_versus || force_step_pane || (is_versus && !is_wide());

    let mut resolved = [None::<ResolvedScoreboxSlot>; 2];
    let mut resolved_count = 0usize;
    let mut resolve_slot = |side: profile_data::PlayerSide,
                            center_x: f32,
                            center_y: f32,
                            zoom: f32,
                            z_boost: i16| {
        let side_index = profile_data::player_side_index(side);
        let runtime = &state.scoreboxes[side_index];
        if !runtime.online_active {
            return;
        }
        let slot = profile_data::runtime_player_index(play_style, side);
        let Some(chart_hash) = selected_chart_hashes[slot] else {
            return;
        };
        if runtime.chart_hash.as_deref() != Some(chart_hash) {
            return;
        }
        let Some(snapshot) = runtime.leaderboards.as_ref() else {
            return;
        };
        let fetch = gs_scorebox::SelectMusicScoreboxFetch::at(
            state.scorebox_fetch_phase[side_index],
            state.selection_animation_timer,
        );
        let plan = &mut scorebox_plans[side_index];
        plan.sync(snapshot, runtime, fetch.within_loading_grace);
        if plan.is_empty() {
            return;
        }
        let elapsed_seconds =
            state.scorebox_cycle_clocks[side_index].elapsed_seconds(state.selection_animation_timer);
        let steady_pane = (fetch.rows_alpha == 1.0)
            .then(|| plan.steady_pane(elapsed_seconds))
            .flatten();
        resolved[resolved_count] = Some(ResolvedScoreboxSlot {
            side_index,
            center_x,
            center_y,
            zoom,
            z_boost,
            elapsed_seconds,
            rows_alpha: fetch.rows_alpha,
            steady_pane,
            plan_revision: plan.revision(),
        });
        resolved_count += 1;
    };

    let pane_scorebox_zoom = widescale(0.60, 0.64);
    let pane_scorebox_width = 162.0 * pane_scorebox_zoom;
    let pane_scorebox_center_y = pane_layout.pane_height.mul_add(0.5, pane_layout.pane_top);
    let pane_right_inset = 4.0;
    let pane_box_center_x = |pane_cx: f32| {
        fit_scorebox_x(
            pane_layout.pane_width.mul_add(0.5, pane_cx)
                - pane_scorebox_width * 0.5
                - pane_right_inset,
            pane_scorebox_zoom,
        )
    };

    if use_pane_scorebox {
        if is_versus {
            resolve_slot(
                profile_data::PlayerSide::P1,
                pane_box_center_x(screen_width().mul_add(0.25, -5.0)),
                pane_scorebox_center_y,
                pane_scorebox_zoom,
                60,
            );
            resolve_slot(
                profile_data::PlayerSide::P2,
                pane_box_center_x(screen_width().mul_add(0.75, 5.0)),
                pane_scorebox_center_y,
                pane_scorebox_zoom,
                60,
            );
        } else if solo_side == profile_data::PlayerSide::P2 {
            resolve_slot(
                profile_data::PlayerSide::P2,
                pane_box_center_x(screen_width().mul_add(0.75, 5.0)),
                pane_scorebox_center_y,
                pane_scorebox_zoom,
                60,
            );
        } else {
            resolve_slot(
                profile_data::PlayerSide::P1,
                pane_box_center_x(screen_width().mul_add(0.25, -5.0)),
                pane_scorebox_center_y,
                pane_scorebox_zoom,
                60,
            );
        }
    } else if is_versus {
        // A sole scorebox belongs beside the wheel; the opposite slot overlaps chart UI.
        let sole_online_side = match (p1_online, p2_online) {
            (true, false) => Some(profile_data::PlayerSide::P1),
            (false, true) => Some(profile_data::PlayerSide::P2),
            _ => None,
        };
        if let Some(side) = sole_online_side {
            resolve_slot(
                side,
                scorebox_center_wheel,
                scorebox_center_y_above_pane,
                scorebox_zoom,
                0,
            );
        }
    } else if solo_side == profile_data::PlayerSide::P2 {
        resolve_slot(
            profile_data::PlayerSide::P2,
            scorebox_center_wheel,
            scorebox_center_y_above_pane,
            scorebox_zoom,
            0,
        );
    } else {
        resolve_slot(
            profile_data::PlayerSide::P1,
            scorebox_center_wheel,
            scorebox_center_y_p1_single,
            scorebox_zoom,
            0,
        );
    }

    if resolved_count == 0 {
        return;
    }

    let active_slots = &resolved[..resolved_count];
    let all_steady = active_slots
        .iter()
        .all(|slot| slot.is_some_and(|slot| slot.steady_pane.is_some()));
    if all_steady {
        let input = ScoreboxesInput {
            screen,
            registry_generation: deadlib_assets::texture_registry_generation(),
            slots: resolved.map(|slot| {
                let slot = slot?;
                Some(ScoreboxSlotInput {
                    plan_revision: slot.plan_revision,
                    pane_index: slot.steady_pane?,
                    center_x_bits: slot.center_x.to_bits(),
                    center_y_bits: slot.center_y.to_bits(),
                    zoom_bits: slot.zoom.to_bits(),
                    z_boost: slot.z_boost,
                })
            }),
        };
        let plans = &*scorebox_plans;
        scoreboxes_panel.push(
            actors,
            input,
            || (),
            |actors, _| {
                for slot in active_slots.iter().flatten() {
                    emit_scorebox_slot(actors, &plans[slot.side_index], slot);
                }
            },
            |(), _| {},
        );
    } else {
        for slot in active_slots.iter().flatten() {
            emit_scorebox_slot(actors, &scorebox_plans[slot.side_index], slot);
        }
    }
}

pub(in crate::screens::select_music) fn push_difficulty_arrows(actors: &mut Vec<Actor>, state: &State, selection_animation_beat: f32) {
    let play_style = state.session.play_style;
    let is_versus = play_style.is_versus();
    let is_p2_solo =
        solo_runtime_side(play_style, state.session.player_side) == profile_data::PlayerSide::P2;
    // Bouncing Arrow (SL parity: bounce + effectperiod(1) + effectoffset(-10*GlobalOffsetSeconds))
    let bounce = sl_arrow_bounce01(selection_animation_beat, state.arrow_bounce_offset);
    let dx_p1 = -3.0 * bounce;
    let dx_p2 = 3.0 * bounce;
    const VISIBLE_STEPS_SLOTS: usize = SELECT_MUSIC_DIFFICULTY_ROWS;
    let [lst_cx, lst_cy] = steps_list_center();
    let (difficulty_rows, [sel_p1, sel_p2]) = selected_difficulty_rows(state);
    let top_index = difficulty_rows[0].step_index;
    if is_versus {
        let slot_p1 = (sel_p1.saturating_sub(top_index)).min(VISIBLE_STEPS_SLOTS - 1);
        let y_p1 = ((slot_p1 as i32 - 2) as f32).mul_add(30.0, lst_cy) + 1.0;
        actors.push(act!(sprite("meter_arrow.png"):
            align(0.0, 0.5):
            xy(screen_center_x() - 53.0 + dx_p1, y_p1):
            rotationz(0.0):
            zoom(0.575):
            z(122)
        ));

        let slot_p2 = (sel_p2.saturating_sub(top_index)).min(VISIBLE_STEPS_SLOTS - 1);
        let y_p2 = ((slot_p2 as i32 - 2) as f32).mul_add(30.0, lst_cy) + 1.0;
        actors.push(act!(sprite("meter_arrow.png"):
            align(0.0, 0.5):
            xy(lst_cx + 8.0 + dx_p2, y_p2):
            rotationz(180.0):
            zoom(0.575):
            z(122)
        ));
    } else {
        let arrow_slot = (sel_p1.saturating_sub(top_index)).min(VISIBLE_STEPS_SLOTS - 1);
        let arrow_y = ((arrow_slot as i32 - 2) as f32).mul_add(30.0, lst_cy) + 1.0;
        let (arrow_x0, arrow_dx, arrow_rot) = if is_p2_solo {
            let x0 = lst_cx + 8.0;
            (x0, dx_p2, 180.0)
        } else {
            (screen_center_x() - 53.0, dx_p1, 0.0)
        };
        actors.push(act!(sprite("meter_arrow.png"):
            align(0.0, 0.5):
            xy(arrow_x0 + arrow_dx, arrow_y):
            rotationz(arrow_rot):
            zoom(0.575):
            z(122)
        ));
    }
}

/// Draw the existing auxiliary screens over whichever wheel layout the shell mounted.
pub fn push_select_music_overlays(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
    show_launch_prompt: bool,
    profile_picker_renderer: Option<
        fn(&mut Vec<Actor>, deadsync_theme::profile_picker::ProfilePickerScreenView<'_>, bool),
    >,
) {
    if let Some(reload) = &state.reload_ui {
        push_reload_overlay(actors, reload, state.active_color_index);
        return;
    }

    if select_music_menu::push_song_search_overlay(
        actors,
        &state.song_search,
        state.active_color_index,
        state.policy.machine_font,
        asset_manager,
    ) {
        return;
    }
    if let Some(overlay) = state.profile_switch_overlay.as_ref() {
        if let Some(render) = profile_picker_renderer {
            profile_boxes::with_screen_view(overlay, 1.0, |view| render(actors, view, true));
            return;
        }
        actors.push(act!(quad:
            align(0.0, 0.0):
            xy(0.0, 0.0):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, 0.8):
            z(1450)
        ));
        profile_boxes::push_box_actors_with_z(
            actors,
            overlay,
            asset_manager,
            1.0,
            1451,
            visual_policy,
        );
        return;
    }
    if select_music_menu::push_replay_overlay(
        actors,
        &state.replay_overlay,
        state.active_color_index,
        state.policy.machine_font,
    ) {
        return;
    }
    if pack_sync::push_overlay(
        actors,
        &state.pack_sync_overlay,
        state.active_color_index,
        state.policy.machine_font,
    ) {
        return;
    }
    if push_sync_overlay(
        actors,
        &state.sync_overlay,
        state.active_color_index,
        state.policy.machine_font,
    ) {
        return;
    }
    if state.pad_config_overlay_visible {
        actors.push(act!(quad:
            align(0.0, 0.0):
            xy(0.0, 0.0):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, 0.7):
            z(1451)
        ));
        pad_config::push_content(actors, &state.pad_config_overlay, true);
        return;
    }
    if state.test_input_overlay_visible {
        let play_style = state.session.play_style;
        let (mut show_p1, mut show_p2, pad_spacing) = match play_style {
            profile_data::PlayStyle::Double | profile_data::PlayStyle::PumpDouble => {
                (true, true, 105.0)
            }
            profile_data::PlayStyle::Single
            | profile_data::PlayStyle::Versus
            | profile_data::PlayStyle::PumpSingle
            | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine => (
                state.session.side_joined(profile_data::PlayerSide::P1),
                state.session.side_joined(profile_data::PlayerSide::P2),
                125.0,
            ),
        };
        if !show_p1 && !show_p2 {
            match state.session.player_side {
                profile_data::PlayerSide::P1 => show_p1 = true,
                profile_data::PlayerSide::P2 => show_p2 = true,
            }
        }
        test_input::push_select_music_overlay(
            actors,
            &state.test_input_overlay,
            if play_style.is_pump() {
                GameFlag::Pump
            } else {
                GameFlag::Dance
            },
            state.active_color_index,
            show_p1,
            show_p2,
            pad_spacing,
        );
        return;
    }
    if lobby_overlay::push_overlay(
        actors,
        &state.lobby_overlay,
        state.active_color_index,
        &state.lobby_session.runtime_view().snapshot,
        state
            .lobby_session
            .runtime_view()
            .reconnect_status_text
            .as_deref(),
        state.policy.machine_font,
    ) {
        return;
    }

    if let Some(joined) = state
        .lobby_session
        .runtime_view()
        .snapshot
        .joined_lobby
        .as_ref()
    {
        let mut cache = state.lobby_hud_cache.borrow_mut();
        lobby_hud::push_cached_panel(
            actors,
            &mut cache,
            lobby_hud::CachedRenderParams {
                screen_name: "ScreenSelectMusic",
                joined,
                z: 1288,
                show_song_info: true,
                status_text: None,
                joined_sides: state.session.joined,
                player_side: state.session.player_side,
            },
        );
    }

    if let select_music_menu::State::Visible(ref menu_state) = state.select_music_menu {
        select_music_menu::push_overlay(
            actors,
            select_music_menu::RenderParams {
                machine_font: state.policy.machine_font,
                entries: &menu_state.cached_entries,
                selected_index: menu_state.selected_index,
                prev_selected_index: menu_state.prev_selected_index,
                last_move_dir: menu_state.last_move_dir,
                focus_anim_elapsed: menu_state.focus_anim_elapsed,
                selected_color: color::simply_love_rgba(state.active_color_index),
            },
        );
    }

    select_music_menu::push_leaderboard_overlay(
        actors,
        &state.leaderboard,
        state.policy.machine_font,
    );
    select_music_menu::push_downloads_overlay(
        actors,
        &state.downloads_overlay,
        state.active_color_index,
        &state.downloads,
        state.policy.machine_font,
    );
    select_music_menu::push_srpg_shop_overlay(
        actors,
        &state.srpg_shop_overlay,
        &state.srpg_shop_snapshot,
        state.policy.machine_font,
    );

    let lobby_status_text = select_music_lobby_status_text(state);
    if let Some(text) = lobby_status_text {
        actors.push(act!(text:
            font("miso"):
            settext(text):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_height() - 78.0):
            zoom(0.9):
            diffuse(1.0, 0.92, 0.35, 1.0):
            z(1300):
            horizalign(center)
        ));
    }

    // Simply Love ScreenSelectMusic out transition: "Press &START; for options"
    if show_launch_prompt && state.song_launch_prompt != SongLaunchPrompt::Hidden {
        actors.push(act!(quad:
            align(0.0, 0.0): xy(0.0, 0.0):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, 0.0):
            cropbottom(1.0):
            fadebottom(0.5):
            z(1400):
            linear(TRANSITION_OUT_DURATION): cropbottom(-0.5): alpha(1.0)
        ));

        match state.song_launch_prompt {
            SongLaunchPrompt::OfferOptions => {
                actors.push(act!(text:
                    font(machine_font_key(state.policy.machine_font, FontRole::Header)):
                    settext(tr("SelectMusic", "PressStartForOptions")):
                    align(0.5, 0.5):
                    xy(screen_center_x(), screen_center_y()):
                    zoom(0.75):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(1401)
                ));
            }
            SongLaunchPrompt::EnteringOptions => {
                // Fade out "Press Start for options"
                actors.push(act!(text:
                    font(machine_font_key(state.policy.machine_font, FontRole::Header)):
                    settext(tr("SelectMusic", "PressStartForOptions")):
                    align(0.5, 0.5):
                    xy(screen_center_x(), screen_center_y()):
                    zoom(0.75):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(1401):
                    linear(ENTERING_OPTIONS_FADE_OUT_SECONDS): alpha(0.0)
                ));

                // Fade in "Entering Options..." after 0.1s hibernate
                actors.push(act!(text:
                    font(machine_font_key(state.policy.machine_font, FontRole::Header)):
                    settext(tr("SelectMusic", "EnteringOptions")):
                    align(0.5, 0.5):
                    xy(screen_center_x(), screen_center_y()):
                    zoom(0.75):
                    diffuse(1.0, 1.0, 1.0, 0.0):
                    z(1401):
                    sleep(ENTERING_OPTIONS_FADE_OUT_SECONDS + ENTERING_OPTIONS_HIBERNATE_SECONDS):
                    linear(ENTERING_OPTIONS_FADE_IN_SECONDS): alpha(1.0):
                    sleep(ENTERING_OPTIONS_HOLD_SECONDS)
                ));
            }
            SongLaunchPrompt::Hidden => {}
        }
    }

    // Simply Love "Exit from Event Mode" prompt overlay.
    if let ExitPromptState::Active {
        elapsed,
        active_choice,
        switch_from,
        switch_elapsed,
    } = state.exit_prompt
    {
        let choices_alpha = if elapsed <= SL_EXIT_PROMPT_CHOICES_DELAY_SECONDS {
            0.0
        } else {
            ((elapsed - SL_EXIT_PROMPT_CHOICES_DELAY_SECONDS) / SL_EXIT_PROMPT_CHOICES_FADE_SECONDS)
                .clamp(0.0, 1.0)
        };
        let p2_color = color::simply_love_rgba(state.active_color_index - 2);

        actors.push(act!(quad:
            align(0.0, 0.0): xy(0.0, 0.0):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, SL_EXIT_PROMPT_BG_ALPHA):
            z(1500)
        ));
        actors.push(act!(text:
            font("miso"):
            settext(tr("SelectMusic", "ExitGamePrompt")):
            align(0.5, 0.0):
            xy(screen_center_x(), screen_center_y() + SL_EXIT_PROMPT_PROMPT_Y_OFFSET):
            zoom(SL_EXIT_PROMPT_PROMPT_ZOOM):
            maxwidth(420.0):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(1501):
            horizalign(center)
        ));

        let zoom_no = exit_prompt_choice_zoom(0, active_choice, switch_from, switch_elapsed);
        let zoom_yes = exit_prompt_choice_zoom(1, active_choice, switch_from, switch_elapsed);
        let cx = screen_center_x();
        push_exit_prompt_choice(
            actors,
            cx - SL_EXIT_PROMPT_CHOICE_X_OFFSET,
            SL_EXIT_PROMPT_CHOICE_Y,
            tr("Common", "No"),
            tr("SelectMusic", "KeepPlayingInfo"),
            active_choice == 0,
            zoom_no,
            p2_color,
            choices_alpha,
            1502,
            state.policy.machine_font,
        );
        push_exit_prompt_choice(
            actors,
            cx + SL_EXIT_PROMPT_CHOICE_X_OFFSET,
            SL_EXIT_PROMPT_CHOICE_Y,
            tr("Common", "Yes"),
            tr("SelectMusic", "FinishedInfo"),
            active_choice == 1,
            zoom_yes,
            p2_color,
            choices_alpha,
            1502,
            state.policy.machine_font,
        );
    }

    push_song_delete_prompt(actors, state);
}

pub(in crate::screens::select_music) fn push_song_delete_prompt(actors: &mut Vec<Actor>, state: &State) {
    let Some(prompt) = state.song_delete_prompt.as_ref() else {
        return;
    };
    let cx = screen_center_x();
    let cy = screen_center_y();
    let pane_w = 720.0_f32.min(screen_width() - 40.0);
    let pane_h = 260.0;
    let accent = color::simply_love_rgba(state.active_color_index);
    let question = tr_fmt(
        "SelectMusic",
        "PermanentlyDeleteSong",
        &[("title", &prompt.title), ("path", &prompt.directory)],
    );

    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, 0.9):
        z(SONG_DELETE_PROMPT_Z)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, cy):
        zoomto(pane_w, pane_h):
        diffuse(0.02, 0.02, 0.02, 1.0):
        z(SONG_DELETE_PROMPT_Z + 1)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(question):
        align(0.5, 0.5):
        xy(cx, cy - 70.0):
        zoom(0.92):
        maxwidth(pane_w - 52.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(SONG_DELETE_PROMPT_Z + 2):
        horizalign(center)
    ));

    let no_x = cx - 100.0;
    let yes_x = cx + 100.0;
    let choice_x = if prompt.yes_selected { yes_x } else { no_x };
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(choice_x, cy + 30.0):
        zoomto(150.0, 42.0):
        diffuse(accent[0], accent[1], accent[2], 1.0):
        z(SONG_DELETE_PROMPT_Z + 2)
    ));
    for (label, x) in [(tr("Common", "No"), no_x), (tr("Common", "Yes"), yes_x)] {
        actors.push(act!(text:
            font(machine_font_key(state.policy.machine_font, FontRole::Header)):
            settext(label):
            align(0.5, 0.5):
            xy(x, cy + 30.0):
            zoom(0.72):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(SONG_DELETE_PROMPT_Z + 3):
            horizalign(center)
        ));
    }

    let status = if prompt.pending {
        tr("SelectMusic", "SongDeletionPending")
    } else if let Some(error) = prompt.error.as_deref() {
        Arc::from(error)
    } else {
        tr("SelectMusic", "SongDeletionHelp")
    };
    let status_color = if prompt.error.is_some() {
        [1.0, 0.3, 0.3, 1.0]
    } else {
        [0.85, 0.85, 0.85, 1.0]
    };
    actors.push(act!(text:
        font("miso"):
        settext(status):
        align(0.5, 0.5):
        xy(cx, cy + 92.0):
        zoom(0.72):
        maxwidth(pane_w - 40.0):
        diffuse(status_color[0], status_color[1], status_color[2], status_color[3]):
        z(SONG_DELETE_PROMPT_Z + 3):
        horizalign(center)
    ));
}

pub fn get_actors(state: &State, asset_manager: &dyn AssetView, stage_number: usize) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(256);
    push_actors(
        &mut actors,
        state,
        asset_manager,
        stage_number,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    actors
}


#[inline(always)]
pub(in crate::screens::select_music) fn exit_prompt_choice_zoom(
    choice: u8,
    active_choice: u8,
    switch_from: Option<u8>,
    switch_elapsed: f32,
) -> f32 {
    #[inline(always)]
    fn lerp(a: f32, b: f32, t: f32) -> f32 {
        (b - a).mul_add(t, a)
    }

    if let Some(from) = switch_from {
        let t = (switch_elapsed / SL_EXIT_PROMPT_CHOICE_TWEEN_SECONDS).clamp(0.0, 1.0);
        if choice == from {
            return lerp(SL_EXIT_PROMPT_ACTIVE_ZOOM, SL_EXIT_PROMPT_INACTIVE_ZOOM, t);
        }
        if choice == active_choice {
            return lerp(SL_EXIT_PROMPT_INACTIVE_ZOOM, SL_EXIT_PROMPT_ACTIVE_ZOOM, t);
        }
    }

    [SL_EXIT_PROMPT_INACTIVE_ZOOM, SL_EXIT_PROMPT_ACTIVE_ZOOM][usize::from(choice == active_choice)]
}

#[allow(clippy::too_many_arguments)]
pub(in crate::screens::select_music) fn push_exit_prompt_choice(
    out: &mut Vec<Actor>,
    cx: f32,
    cy: f32,
    label: std::sync::Arc<str>,
    info: std::sync::Arc<str>,
    active: bool,
    choice_zoom: f32,
    active_rgba: [f32; 4],
    alpha: f32,
    z: i16,
    machine_font: deadsync_config::theme::MachineFont,
) {
    let mut rgba = [1.0; 4];
    if active {
        rgba = active_rgba;
    }
    rgba[3] *= alpha;

    out.push(act!(text:
        align(0.5, 0.5):
        xy(cx, cy):
        font(machine_font_key(machine_font, FontRole::Header)):
        zoom(SL_EXIT_PROMPT_LABEL_ZOOM * choice_zoom):
        settext(label):
        diffuse(rgba[0], rgba[1], rgba[2], rgba[3]):
        z(z):
        horizalign(center)
    ));
    out.push(act!(text:
        align(0.5, 0.5):
        xy(cx, SL_EXIT_PROMPT_INFO_Y_OFFSET.mul_add(choice_zoom, cy)):
        font("miso"):
        zoom(SL_EXIT_PROMPT_INFO_ZOOM * choice_zoom):
        settext(info):
        diffuse(rgba[0], rgba[1], rgba[2], rgba[3]):
        z(z):
        horizalign(center)
    ));
}

