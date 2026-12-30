use super::*;

/// Prepare Simply Love fragments; chart order and captures are chosen by shared playback.
pub fn frame_layers<'a>(
    state: &'a impl GameplayScreenView,
    scratch: &'a mut GameplayFrameScratch,
    asset_manager: &'a dyn AssetView,
    view: ActorViewOverride,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) -> impl FnMut(
    deadsync_song_lua::playback::ScreenLayer,
    &mut Vec<Actor>,
    deadsync_song_lua::playback::FieldLayout,
) + 'a {
    use deadsync_song_lua::playback::{FieldLayout, ScreenLayer};
    let GameplayFrameScratch {
        lobby_hud_cache,
        lobby_hud_status_scratch,
        bpm_text,
        score_counters,
        presentation_skeleton,
        step_stats,
    } = scratch;
    presentation_skeleton.prepare();
    let presentation = state.presentation();
    let play_style = presentation.hud_snapshot.play_style;
    let player_side = presentation.hud_snapshot.player_side;
    let is_p2_single = profile_data::is_single_p2_side(play_style, player_side);
    let runtime_player_is_p2 = profile_data::runtime_player_is_p2(play_style, player_side);
    let policy = presentation.runtime_view.policy;
    let notefield_view = view.notefield;
    let center_1player_notefield =
        policy.center_single_notefield || notefield_view.force_center_1player;
    let centered_single_notefield =
        play_style.is_single() && state.num_players() == 1 && center_1player_notefield;
    let player_color = color::decorative_rgba(state.player_color_index());
    move |layer,
          actors,
          FieldLayout {
              per_player_fields,
              playfield_center_x,
          }| match layer {
        ScreenLayer::Background => {
            push_background(
                actors,
                state,
                &presentation.background,
                presentation.hud.as_ref().map(|hud| hud.fallback_background),
                policy.background_brightness,
                policy.background_color,
            );
        }
        ScreenLayer::ExitPrompt => {
            const HOLD_FADE_IN_S: f32 = 1.0 / 8.0;
            const ABORT_FADE_OUT_S: f32 = 0.5;

            let y = screen_height() - 116.0;
            let exit_prompt = state.exit_prompt_state();
            let msg: Option<(Arc<str>, f32)> = if gameplay_lobby_wait_active(state) {
                None
            } else if let (Some(key), Some(start)) =
                (exit_prompt.hold_to_exit_key, exit_prompt.hold_to_exit_start)
            {
                let text = match key {
                    HoldToExitKey::Start => tr("Gameplay", "ContinueHoldingStartGiveUp"),
                    HoldToExitKey::Back => tr("Gameplay", "ContinueHoldingBackGiveUp"),
                };
                let alpha = (start.elapsed().as_secs_f32() / HOLD_FADE_IN_S).clamp(0.0, 1.0);
                Some((text, alpha))
            } else if let Some(exit) = &exit_prompt.exit_transition {
                let t = exit.started_at.elapsed().as_secs_f32();
                match exit.kind {
                    ExitTransitionKind::Out => {
                        let alpha = (1.0 - t / ABORT_FADE_OUT_S).clamp(0.0, 1.0);
                        Some((tr("Gameplay", "ContinueHoldingStartGiveUp"), alpha))
                    }
                    ExitTransitionKind::Cancel => {
                        Some((tr("Gameplay", "ContinueHoldingBackGiveUp"), 1.0))
                    }
                }
            } else if let Some(at) = exit_prompt.hold_to_exit_aborted_at {
                let alpha = (1.0 - at.elapsed().as_secs_f32() / ABORT_FADE_OUT_S).clamp(0.0, 1.0);
                Some((tr("Gameplay", "DontGoBack"), alpha))
            } else {
                None
            };

            if let Some((text, alpha)) = msg
                && alpha > 0.0
            {
                actors.push(act!(text:
                    font("miso"):
                    settext(text):
                    align(0.5, 0.5):
                    xy(screen_center_x(), y):
                    zoom(0.75):
                    shadowlength(2.0):
                    diffuse(1.0, 1.0, 1.0, alpha):
                    z(1000)
                ));
            }
        }
        ScreenLayer::Lobby => {
            let joined_lobby = state.lobby().runtime_view().snapshot.joined_lobby.is_some();
            if presentation.lobby_hud_visibility
                .should_render(joined_lobby, gameplay_lobby_wait_active(state))
            {
                let has_status = write_gameplay_lobby_hud_status(state, lobby_hud_status_scratch);
                let joined = state
                    .lobby()
                    .runtime_view()
                    .snapshot
                    .joined_lobby
                    .as_ref()
                    .expect("checked joined lobby");
                lobby_hud::push_cached_panel(
                    actors,
                    lobby_hud_cache,
                    lobby_hud::CachedRenderParams {
                        screen_name: "ScreenGameplay",
                        joined,
                        z: 995,
                        show_song_info: false,
                        status_text: has_status.then_some(lobby_hud_status_scratch.as_str()),
                        joined_sides: presentation.runtime_view.joined,
                        player_side: presentation.runtime_view.player_side,
                    },
                );
            }
        }
        ScreenLayer::ExitFade => {
            if let Some(exit) = &state.exit_prompt_state().exit_transition {
                let alpha = exit_transition_alpha(exit);
                if alpha > 0.0 {
                    actors.push(act!(quad:
                        align(0.0, 0.0): xy(0.0, 0.0):
                        zoomto(screen_width(), screen_height()):
                        diffuse(0.0, 0.0, 0.0, alpha):
                        z(1500)
                    ));
                }
            }
        }
        ScreenLayer::Danger => {
            if let Some(hud) = &presentation.hud {
                if policy.background_brightness <= 0.0 {
                    return;
                }
                let both_sides = play_style.is_double() || play_style.is_routine();
                let count = if play_style.is_routine() {
                    1
                } else {
                    state.num_players()
                };
                if hud.warning_scope == deadsync_theme::views::GameplayWarningScope::AllPlayers {
                    let mut active = false;
                    let mut clock = 0.0f32;
                    let all_low = count > 0 && (0..count).all(|index| {
                        let profile = &state.profiles()[index];
                        let player = &state.players()[index];
                        let failed = player.is_failing || player.life <= 0.0;
                        active |= !failed;
                        clock = clock.max(presentation.warning_seconds[index]);
                        player.life < hud.danger_threshold
                            && !profile.hide_lifebar
                            && !profile.hide_danger
                    });
                    if all_low && active {
                        (hud.background_warning)(
                            actors,
                            GameplayBackgroundWarningView {
                                p2: false,
                                both_sides: true,
                                failed: false,
                                danger_seconds: clock,
                                brightness: policy.background_brightness,
                            },
                        );
                    }
                    return;
                }
                for player_idx in 0..count {
                    let profile = &state.profiles()[player_idx];
                    let player = &state.players()[player_idx];
                    let failed = player.is_failing || player.life <= 0.0;
                    if (!profile.hide_lifebar && failed)
                        || shows_life_warning(profile, player.life, failed, hud.danger_threshold)
                    {
                        (hud.background_warning)(
                            actors,
                            GameplayBackgroundWarningView {
                                p2: is_p2_single || player_idx > 0,
                                both_sides,
                                failed,
                                danger_seconds: presentation.warning_seconds[player_idx],
                                brightness: policy.background_brightness,
                            },
                        );
                    }
                }
                return;
            }
            let sw = screen_width();
            let sh = screen_height();
            let cx = screen_center_x();

            for player_idx in 0..state.num_players() {
                let hide_lifebar = state
                    .profile(player_idx)
                    .is_none_or(|profile| profile.hide_lifebar);
                let Some(rgba) = state.danger_overlay_rgba(player_idx, hide_lifebar) else {
                    continue;
                };
                // Routine's participants share one life meter and one danger state.
                if play_style.is_routine() && player_idx > 0 {
                    continue;
                }
                let (x, w, fl, fr) = match play_style {
                    profile_data::PlayStyle::Double | profile_data::PlayStyle::PumpDouble
                    | profile_data::PlayStyle::Routine
                    | profile_data::PlayStyle::PumpRoutine => (0.0, sw, 0.0, 0.0),
                    profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
                    | profile_data::PlayStyle::Couple
                    | profile_data::PlayStyle::PumpCouple => {
                        if player_idx == 0 {
                            (0.0, cx, 0.0, 0.1)
                        } else {
                            (cx, sw - cx, 0.1, 0.0)
                        }
                    }
                    profile_data::PlayStyle::Single | profile_data::PlayStyle::PumpSingle => {
                        if centered_single_notefield {
                            (0.0, sw, 0.0, 0.0)
                        } else if is_p2_single {
                            (cx, sw - cx, 0.1, 0.0)
                        } else {
                            (0.0, cx, 0.0, 0.1)
                        }
                    }
                };

                actors.push(act!(quad:
                    align(0.0, 0.0): xy(x, 0.0):
                    zoomto(w, sh):
                    fadeleft(fl): faderight(fr):
                    diffuse(rgba[0], rgba[1], rgba[2], rgba[3]):
                    z(-99)
                ));
            }
        }
        ScreenLayer::Filter => {
            // Simply Love draws Routine's background filter for the master
            // player only, since both fields share one position.
            let filter_players = if play_style.is_routine() { 1 } else { state.num_players() };
            let has_background_filter = per_player_fields.iter().any(|&(player_idx, _)| {
                player_idx != usize::MAX
                    && player_idx < filter_players
                    && state.profiles()[player_idx].background_filter.alpha() > 0.0
            });
            if has_background_filter {
                presentation_skeleton.push(STATIC_FILTER, actors, |actors| {
                    for &(player_idx, field_x) in &per_player_fields {
                        if player_idx == usize::MAX || player_idx >= filter_players {
                            continue;
                        }
                        let filter_alpha = state.profiles()[player_idx].background_filter.alpha();
                        if filter_alpha <= 0.0 {
                            continue;
                        }
                        actors.push(act!(quad:
                            align(0.5, 0.5): xy(field_x, screen_center_y()):
                            zoomto(presentation.notefield_width(player_idx), screen_height()):
                            diffuse(0.0, 0.0, 0.0, filter_alpha):
                            z(-99)
                        ));
                    }
                });
            }
        }
        ScreenLayer::Header => {
            if presentation.hud.is_some() {
                return;
            }
            let header_rgba = gameplay_header_rgba(policy.background_color);
            presentation_skeleton.push(STATIC_HEADER, actors, |actors| {
                actors.push(act!(quad:
                    align(0.5, 0.0): xy(screen_center_x(), 0.0):
                    setsize(screen_width(), 80.0):
                    diffuse(header_rgba[0], header_rgba[1], header_rgba[2], header_rgba[3]):
                    z(83)
                ));
            });
        }
        ScreenLayer::Hud => {
            let clamped_width = screen_width().clamp(640.0, 854.0);
            let score_x_p1 = screen_center_x() - clamped_width / 4.3;
            let score_x_p2 = screen_center_x() + clamped_width / 2.75;
            let diff_x_p1 = screen_center_x() - widescale(292.5, 342.5);
            let diff_x_p2 = screen_center_x() + widescale(292.5, 342.5);

            let mut players = [(0usize, profile_data::PlayerSide::P1, 0.0, 0.0, 0.0, 0.0); 2];
            let player_count = match play_style {
                profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
                | profile_data::PlayStyle::Couple
                | profile_data::PlayStyle::PumpCouple
                | profile_data::PlayStyle::Routine
                | profile_data::PlayStyle::PumpRoutine => {
                    players[0] = (
                        0,
                        profile_data::PlayerSide::P1,
                        per_player_fields[0].1,
                        diff_x_p1,
                        score_x_p1,
                        score_x_p2,
                    );
                    players[1] = (
                        1,
                        profile_data::PlayerSide::P2,
                        per_player_fields[1].1,
                        diff_x_p2,
                        score_x_p2,
                        score_x_p1,
                    );
                    2
                }
                _ if runtime_player_is_p2 => {
                    players[0] = (
                        0,
                        profile_data::PlayerSide::P2,
                        per_player_fields[0].1,
                        diff_x_p2,
                        score_x_p2,
                        score_x_p1,
                    );
                    1
                }
                _ => {
                    players[0] = (
                        0,
                        profile_data::PlayerSide::P1,
                        per_player_fields[0].1,
                        diff_x_p1,
                        score_x_p1,
                        score_x_p2,
                    );
                    1
                }
            };

            let is_ultrawide = screen_width() / screen_height().max(1.0) > (21.0 / 9.0);
            let graph = state.gameplay.density_graph_view();

            for &(player_idx, player_side, field_x, _, _, _) in &players[..player_count] {
                if !state.profiles()[player_idx].nps_graph_at_top {
                    continue;
                }
                let graph_w = graph.top_w[player_idx];
                let graph_h = graph.top_h;
                let graph_mesh_h = graph.top_mesh_h(player_idx);
                if graph_w <= 0.0 || graph_h <= 0.0 || graph_mesh_h <= 0.0 {
                    continue;
                }
                let x = upper_nps_graph_x(
                    player_side,
                    field_x,
                    graph_w,
                    state.profiles()[player_idx].note_field_offset_x,
                );
                let y_bottom = 71.0;
                let y_top = y_bottom - graph_h;
                let y_mesh_top = y_bottom - graph_mesh_h;
                let graph_bg_alpha = if state.profiles()[player_idx].transparent_density_graph_bg {
                    0.5
                } else {
                    1.0
                };

                let static_slot = [STATIC_NPS_P1, STATIC_NPS_P2][player_idx.min(1)];
                presentation_skeleton.push(static_slot, actors, |actors| {
                    actors.push(act!(quad:
                        align(0.0, 0.0): xy(x, y_top):
                        zoomto(graph_w, graph_h):
                        diffuse(30.0 / 255.0, 40.0 / 255.0, 47.0 / 255.0, graph_bg_alpha):
                        z(84)
                    ));
                });

                if let Some(mesh) = &presentation.density_graph.top_mesh[player_idx]
                    && !mesh.is_empty()
                {
                    actors.push(Actor::Mesh {
                        align: [0.0, 0.0],
                        offset: [x, y_mesh_top],
                        size: [SizeSpec::Px(graph_w), SizeSpec::Px(graph_mesh_h)],
                        tint: [1.0; 4],
                        vertices: mesh.clone(),
                        vertex_color_encoding: Default::default(),
                        visible: true,
                        blend: BlendMode::Alpha,
                        z: 85,
                    });
                }

                let duration = (graph.last_second - graph.first_second).max(0.001_f32);
                let progress_w = (((state.current_music_time_display() - graph.first_second)
                    / duration)
                    * graph_w)
                    .clamp(0.0, graph_w);
                if progress_w > 0.0 {
                    actors.push(act!(quad:
                        align(0.0, 0.0): xy(x, y_top):
                        zoomto(progress_w, graph_h):
                        diffuse(0.0, 0.0, 0.0, 0.85):
                        z(86)
                    ));
                }
            }

            // SMX overlays are placed relative to each player's notefield, mirrored
            // by side: the FSR sensor display sits just outside the notefield's outer
            // edge (P1: left, P2: right) and the input mini-pad just outside the inner
            // edge (P1: right, P2: left). Build per-slot geometry (side + edges) here,
            // where the notefield layout is known.
            if policy.smx_input {
                let is_doubles = play_style.is_double();
                let is_centered_single = centered_single_notefield;
                let mut field_geom: [Option<(profile_data::PlayerSide, f32, f32)>; 2] =
                    [None, None];
                for &(player_idx, player_side, field_x, ..) in &players[..player_count] {
                    if player_idx < 2 {
                        let half_w = presentation.notefield_width(player_idx) * 0.5;
                        field_geom[player_idx] =
                            Some((player_side, field_x - half_w, field_x + half_w));
                    }
                }
                // Combine shell-transition alpha (FadingIn/FadingOut) with the
                // in-gameplay exit animation alpha. The exit animation runs under
                // Idle shell state (NavigateNoFade paths: restart, back-out) so
                // view.smx_overlay_alpha alone doesn't cover it.
                let exit_alpha = state
                    .exit_prompt_state()
                    .exit_transition
                    .as_ref()
                    .map_or(1.0, |exit| 1.0 - exit_transition_alpha(exit));
                let smx_overlay_alpha = view.smx_overlay_alpha.min(exit_alpha);
                if state.profiles()[0].smx_fsr_display || state.profiles()[1].smx_fsr_display {
                    let before = actors.len();
                    push_smx_sensor_display(
                        actors,
                        state,
                        &field_geom,
                        is_doubles,
                        is_centered_single,
                    );
                    if smx_overlay_alpha < 1.0 {
                        for a in &mut actors[before..] {
                            a.mul_alpha(smx_overlay_alpha);
                        }
                    }
                }
                if state.profiles()[0].smx_pad_input_display
                    || state.profiles()[1].smx_pad_input_display
                {
                    let before = actors.len();
                    push_smx_pad_input_display(
                        actors,
                        state,
                        &field_geom,
                        is_doubles,
                        is_centered_single,
                    );
                    if smx_overlay_alpha < 1.0 {
                        for a in &mut actors[before..] {
                            a.mul_alpha(smx_overlay_alpha);
                        }
                    }
                }
            }

            let score_alphas = gameplay_score_leader_alphas(state);
            for &(player_idx, player_side, field_x, diff_x, score_x_normal, score_x_other) in
                &players[..player_count]
            {
                let profile = &state.profiles()[player_idx];
                // Difficulty Box
                let y = DIFFICULTY_METER_Y;
                let chart = &state.charts()[player_idx];
                let hud_golf = presentation.hud.as_ref().and_then(|_| {
                    crate::screens::components::gameplay::golf::score(state, player_idx)
                });
                if let Some(hud) = &presentation.hud
                    && hud_golf.is_none()
                {
                    (hud.difficulty)(
                        actors,
                        GameplayDifficultyView {
                            p2: player_side == profile_data::PlayerSide::P2,
                            reverse: profile.reverse_scroll,
                            difficulty: &chart.difficulty,
                            description: &chart.description,
                            meter: chart.meter,
                            motion: view.hud_motion,
                        },
                    );
                } else {
                    let static_slot = [STATIC_DIFFICULTY_P1, STATIC_DIFFICULTY_P2][player_idx.min(1)];
                    presentation_skeleton.push(static_slot, actors, |actors| {
                let diff_x = difficulty_meter_x(
                    state,
                    profile,
                    player_idx,
                    player_side,
                    field_x,
                    presentation.notefield_width(player_idx),
                    diff_x,
                );
                if let Some((_, par)) = hud_golf.or_else(|| {
                    crate::screens::components::gameplay::golf::score(state, player_idx)
                }) {
                    crate::screens::components::gameplay::golf::push_par_badge(
                        actors, presentation.machine_font(), par, [diff_x, y],
                    );
                    return;
                }
                let difficulty_color = color::difficulty_rgba_with_scheme(
                    &chart.difficulty,
                    state.active_color_index(),
                    policy.difficulty_color_scheme,
                );
                let meter_text = cached_meter_text(chart.meter);
                let meter_detail_text = color::difficulty_display_name_for_song(
                    &chart.difficulty,
                    &state.song().title,
                    true,
                );
                actors.push(act!(quad:
                    align(0.5, 0.5): xy(diff_x, y): zoomto(30.0, 30.0):
                    diffuse(difficulty_color[0], difficulty_color[1], difficulty_color[2], 1.0):
                    z(90)
                ));
                let meter_y = if policy.zmod_rating_box_text {
                    -4.0
                } else {
                    0.0
                };
                actors.push(act!(text:
                    font(machine_font_key(presentation.machine_font(), FontRole::Header)): settext(meter_text): align(0.5, 0.5): xy(diff_x, y + meter_y):
                    zoom(0.4): diffuse(0.0, 0.0, 0.0, 1.0): z(90)
                ));
                if policy.zmod_rating_box_text {
                    actors.push(act!(text:
                        font("miso"):
                        settext(meter_detail_text):
                        align(0.5, 0.5): xy(diff_x, y + 9.5):
                        zoom(0.5):
                        diffuse(0.0, 0.0, 0.0, 1.0):
                        z(90)
                    ));
                }
                    });
                }

                // Score Display
                let note_field_is_centered = (field_x - screen_center_x()).abs() < 1.0;
                let nps_graph_at_top = state.profiles()[player_idx].nps_graph_at_top;
                let single_score_swapped = state.num_players() == 1
                    && !play_style.is_double()
                    && nps_graph_at_top
                    && !note_field_is_centered;
                let score_in_single_step_stats = profile.score_position
                    == profile_data::ScorePosition::StepStatistics
                    && !profile.step_statistics.is_empty()
                    && play_style.is_single()
                    && state.num_cols() <= 4;
                let score_in_versus_step_stats = profile.score_position
                    == profile_data::ScorePosition::StepStatistics
                    && !profile.step_statistics.is_empty()
                    && play_style.is_versus()
                    && is_wide()
                    && !is_ultrawide;
                let step_stats_score_pos = if score_in_single_step_stats {
                    Some(step_stats_score_pos(
                        player_side,
                        score_x_other,
                        note_field_is_centered,
                    ))
                } else {
                    None
                };
                let score_x = if let Some(pos) = step_stats_score_pos {
                    pos.score_x
                } else if single_score_swapped {
                    score_x_other
                } else {
                    score_x_normal
                };
                let score_y = step_stats_score_pos.map_or(56.0, |pos| pos.score_y);
                let score_zoom = step_stats_score_pos.map_or(0.5, |_| 0.2);
                let hide_score_for_top_graph =
                    state.num_players() > 1 && nps_graph_at_top && !is_ultrawide;

                if !profile.hide_score && !hide_score_for_top_graph && !score_in_versus_step_stats {
                    let show_ex_score = profile.show_ex_score;
                    let (score_value, mut score_color, is_golf) =
                        score_value_color(state, player_idx);
                    let show_hard_ex_score = show_ex_score && profile.show_hard_ex_score && !is_golf;
                    let score_mode = score_display_mode_from_profile(profile.score_display_mode);
                    // EX and H.EX share one score snapshot.
                    let ex_score = show_ex_score.then(|| {
                        state.display_scored_ex_score_data(
                            player_idx,
                            player_blue_window_ms(state, player_idx),
                        )
                    });
                    score_color[3] *= score_alphas[player_idx];

                    let is_p2_side = player_side == profile_data::PlayerSide::P2;
                    if let Some(hud) = &presentation.hud
                        && step_stats_score_pos.is_none()
                        && !single_score_swapped
                        && !show_hard_ex_score
                        && !is_golf
                    {
                        (hud.percentage_score)(
                            actors,
                            GameplayScoreView {
                                p2: is_p2_side,
                                doubles: play_style.is_double(),
                                numeric_score: state.players()[player_idx].stage_score.score,
                                percent: score_value,
                                rgba: score_color,
                                ex: show_ex_score,
                                motion: view.hud_motion,
                            },
                        );
                    } else {
                        // EX keeps the normal anchor. On P2 H.EX is placed to its left.
                        score_counters[player_idx][0].push(
                            actors,
                            asset_manager.fonts(),
                            ScoreCounterParams {
                                value: score_value,
                                font: machine_font_key(
                                    presentation.machine_font(),
                                    FontRole::Numbers,
                                ),
                                position: [score_x, score_y],
                                align: [1.0, 1.0],
                                text_align: TextAlign::Right,
                                zoom: score_zoom,
                                color: score_color,
                                z: 90,
                            },
                        );
                    }

                    crate::screens::components::gameplay::golf::push_details(
                        actors,
                        state,
                        player_idx,
                        [score_x, score_y],
                        score_zoom,
                    );
                    if show_hard_ex_score && let Some(ex_score) = &ex_score {
                        let hard_ex_percent =
                            deadsync_gameplay::display_hard_ex_score_percent_for_mode(
                                ex_score, score_mode,
                            );
                        let mut hex = color::HARD_EX_SCORE_RGBA;
                        hex[3] *= score_alphas[player_idx];
                        let (hard_ex_x, hard_ex_y) = if let Some(pos) = step_stats_score_pos {
                            (pos.hard_ex_x, pos.hard_ex_y)
                        } else if single_score_swapped {
                            let swapped_base = if is_p2_side {
                                screen_center_x() - clamped_width / 4.3
                            } else {
                                screen_center_x() + clamped_width / 4.3
                            };
                            (swapped_base + 115.0, score_y)
                        } else if is_p2_side {
                            // Arrow Cloud: HardEX uses /4.3 on P2 (while EX uses /2.75).
                            (screen_center_x() + clamped_width / 4.3, score_y)
                        } else {
                            (score_x, score_y)
                        };
                        let hard_ex_zoom = step_stats_score_pos.map_or(0.25, |_| 0.13);

                        score_counters[player_idx][1].push(
                            actors,
                            asset_manager.fonts(),
                            ScoreCounterParams {
                                value: hard_ex_percent.max(0.0),
                                font: machine_font_key(presentation.machine_font(), FontRole::Numbers),
                                position: [hard_ex_x, hard_ex_y],
                                align: if is_p2_side { [1.0, 0.0] } else { [0.0, 0.0] },
                                text_align: if is_p2_side {
                                    TextAlign::Right
                                } else {
                                    TextAlign::Left
                                },
                                zoom: hard_ex_zoom,
                                color: hex,
                                z: 90,
                            },
                        );
                    }
                }
            }
            // Simply Love shows live BPM in its own header.
            if presentation.hud.is_none() {
                let display_bpm = display_bpm(state.current_bpm_display(), state.music_rate());
                let bpm_text = bpm_text.resolve(display_bpm, policy.show_bpm_decimal);
                // Final world-space positions derived from analyzing the SM Lua transforms.
                // The parent frame is bottom-aligned to y=52, and its children are positioned
                // relative to that y-coordinate, with a zoom of 1.33 applied to the whole group.
                let frame_origin_y = 51.0;
                let frame_zoom = 1.33;
                // The BPM text is at y=0 relative to the frame's origin. Its final position is just the origin.
                let bpm_center_y = frame_origin_y;
                // The Rate text is at y=12 relative to the frame's origin. Its offset is scaled by the frame's zoom.
                let rate_center_y = 12.0f64.mul_add(frame_zoom, frame_origin_y);
                let bpm_final_zoom = 1.0 * frame_zoom;
                let rate_final_zoom = 0.5 * frame_zoom;
                let bpm_x = gameplay_bpm_x(
                    policy.bpm_position,
                    state.num_players(),
                    play_style,
                    player_side,
                    playfield_center_x,
                    presentation.notefield_width(0),
                    state.profiles()[0].nps_graph_at_top,
                );
                actors.push(act!(text:
                    font("miso"): settext(bpm_text):
                    align(0.5, 0.5): xy(bpm_x, bpm_center_y):
                    zoom(bpm_final_zoom): horizalign(center): z(90)
                ));
                if !presentation.rate_text.is_empty() {
                    actors.push(act!(text:
                        font("miso"): settext(Arc::clone(&presentation.rate_text)):
                        align(0.5, 0.5): xy(bpm_x, rate_center_y):
                        zoom(rate_final_zoom): horizalign(center): z(90)
                    ));
                }
            }
            let progress = song_meter_progress(
                song_time_ns_to_seconds(state.current_music_time_ns()),
                state.song().precise_first_second(),
                state.song().precise_last_second(),
            );
            if let Some(hud) = &presentation.hud {
                (hud.song_meter)(
                    actors,
                    GameplaySongMeterView {
                        title: &presentation.song_full_title,
                        rate: &presentation.rate_text,
                        progress,
                        motion: view.hud_motion,
                    },
                );
            } else {
                let w = widescale(310.0, 417.0);
                let h = 22.0;
                let box_cx = screen_center_x();
                let box_cy = 20.0;
                let box_left = box_cx - w * 0.5;
                presentation_skeleton.push(STATIC_SONG_METER, actors, |actors| {
                actors.push(act!(quad:
                    align(0.5, 0.5): xy(box_cx, box_cy): zoomto(w, h):
                    diffuse(1.0, 1.0, 1.0, 1.0): z(90)
                ));
                actors.push(act!(quad:
                    align(0.5, 0.5): xy(box_cx, box_cy): zoomto(w - 4.0, h - 4.0):
                    diffuse(0.0, 0.0, 0.0, 1.0): z(91)
                ));
                actors.push(act!(text:
                    font("miso"): settext(presentation.song_full_title.clone()): align(0.5, 0.5): xy(box_cx, box_cy):
                    zoom(0.8): shadowlength(0.6): maxwidth(screen_width() / 2.5 - 10.0):
                    horizalign(center): z(93)
                ));
            });
                if progress > f32::EPSILON {
                    actors.push(act!(quad:
                    align(0.0, 0.5): xy(box_left + 2.0, box_cy): zoomto((w - 4.0) * progress, h - 4.0):
                    diffuse(player_color[0], player_color[1], player_color[2], 1.0): z(92)
                ));
                }
            }
            // --- Life Meter ---
            {
                let player_life_color = |player_idx: usize| -> [f32; 4] {
                    let color_index = match play_style {
                        profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
                        | profile_data::PlayStyle::Couple
                        | profile_data::PlayStyle::PumpCouple
                        | profile_data::PlayStyle::Routine
                        | profile_data::PlayStyle::PumpRoutine => {
                            if player_idx == 0 {
                                state.active_color_index()
                            } else {
                                state.active_color_index() - 2
                            }
                        }
                        _ => {
                            if runtime_player_is_p2 {
                                state.active_color_index() - 2
                            } else {
                                state.active_color_index()
                            }
                        }
                    };
                    if visual_policy.srpg10_tint {
                        color::srpg10_rgba(color_index)
                    } else {
                        color::decorative_rgba(color_index)
                    }
                };
                let show_standard_life_percent =
                    screen_width() / screen_height().max(1.0) >= (16.0 / 9.0);

                let mut life_players = [(0usize, profile_data::PlayerSide::P1); 2];
                let life_player_count = match play_style {
                    profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
                    | profile_data::PlayStyle::Couple
                    | profile_data::PlayStyle::PumpCouple
                    | profile_data::PlayStyle::Routine
                    | profile_data::PlayStyle::PumpRoutine => {
                        life_players[0] = (0, profile_data::PlayerSide::P1);
                        life_players[1] = (1, profile_data::PlayerSide::P2);
                        2
                    }
                    _ if runtime_player_is_p2 => {
                        life_players[0] = (0, profile_data::PlayerSide::P2);
                        1
                    }
                    _ => {
                        life_players[0] = (0, profile_data::PlayerSide::P1);
                        1
                    }
                };

                for &(player_idx, side) in &life_players[..life_player_count] {
                    if state.profiles()[player_idx].hide_lifebar {
                        continue;
                    }

                    // Latch-to-zero for rendering the very frame we die.
                    let player = &state.players()[player_idx];
                    let dead = player.is_failing || player.life <= 0.0;
                    let actual_life = visible_life(player.life, dead);
                    let profile = &state.profiles()[player_idx];
                    let life_visual = presentation.life_meter_visuals[player_idx];
                    let life_for_render = life_visual.rendered_life(profile.lifemeter_type);
                    let is_hot = life_visual.is_hot;
                    if let Some(hud) = &presentation.hud
                        && profile.lifemeter_type == profile_data::LifeMeterType::Standard
                    {
                        (hud.standard_life)(
                            actors,
                            GameplayLifeView {
                                p2: side == profile_data::PlayerSide::P2,
                                level: life_for_render,
                                failed: dead,
                                hot: is_hot,
                                song_beat: state.current_beat(),
                                percent_label: (profile.show_life_percent
                                    && show_standard_life_percent)
                                    .then_some(actual_life * 100.0),
                                motion: view.hud_motion,
                            },
                        );
                        continue;
                    }
                    let percent_visual = life_visual.percent_visual();
                    let life_percent_text = visible_life_percent_text(
                        &presentation.life_percent_text,
                        player_idx,
                        actual_life * 100.0,
                        profile.lifemeter_type,
                        profile.show_life_percent,
                        show_standard_life_percent,
                    );
                    let static_life_slot = [STATIC_LIFE_P1, STATIC_LIFE_P2][player_idx.min(1)];

                    match profile.lifemeter_type {
                        profile_data::LifeMeterType::Standard => {
                            let life_color = life_fill_color(
                                profile,
                                actual_life,
                                dead,
                                life_visual.hot_age,
                                || player_life_color(player_idx),
                            );
                            let w = 136.0;
                            let h = 18.0;
                            let meter_cy = 20.0;
                            let meter_cx = screen_center_x()
                                + match play_style {
                                    profile_data::PlayStyle::Versus
                                    | profile_data::PlayStyle::PumpVersus
                                    | profile_data::PlayStyle::Couple
                                    | profile_data::PlayStyle::PumpCouple
                                    | profile_data::PlayStyle::Routine
                                    | profile_data::PlayStyle::PumpRoutine => match side {
                                        profile_data::PlayerSide::P1 => -widescale(238.0, 288.0),
                                        profile_data::PlayerSide::P2 => widescale(238.0, 288.0),
                                    },
                                    _ => match side {
                                        profile_data::PlayerSide::P1 => -widescale(238.0, 288.0),
                                        profile_data::PlayerSide::P2 => widescale(238.0, 288.0),
                                    },
                                };

                            // Frames/border
                            presentation_skeleton.push(static_life_slot, actors, |actors| {
                                actors.push(act!(quad:
                                align(0.5, 0.5): xy(meter_cx, meter_cy): zoomto(w + 4.0, h + 4.0):
                                diffuse(1.0, 1.0, 1.0, 1.0): z(90)
                            ));
                                actors.push(act!(quad:
                                    align(0.5, 0.5): xy(meter_cx, meter_cy): zoomto(w, h):
                                    diffuse(0.0, 0.0, 0.0, 1.0): z(91)
                                ));
                            });

                            let filled_width = w * life_for_render;
                            // Never draw swoosh if dead OR nothing to fill.
                            if filled_width > 0.0 && !dead {
                                // Logic Parity:
                                // velocity = -(songposition:GetCurBPS() * 0.5)
                                // if songposition:GetFreeze() or songposition:GetDelay() then velocity = 0 end
                                let velocity_x = life_swoosh_velocity_x(state, player_idx);

                                let swoosh_alpha = if is_hot { 1.0 } else { 0.2 };

                                // MeterSwoosh
                                actors.push(act!(sprite("swoosh.png"):
                                    align(0.0, 0.5):
                                    xy(meter_cx - w / 2.0, meter_cy):
                                    zoomto(filled_width, h):
                                    diffusealpha(swoosh_alpha):
                                    texcoordvelocity(velocity_x, 0.0):
                                    z(93)
                                ));

                                // MeterFill
                                actors.push(act!(quad:
                                    align(0.0, 0.5):
                                    xy(meter_cx - w / 2.0, meter_cy):
                                    zoomto(filled_width, h):
                                    diffuse(life_color[0], life_color[1], life_color[2], 1.0):
                                    z(92)
                                ));
                            }

                            if let Some(life_percent_text) = life_percent_text {
                                let life_text_color = player_life_color(player_idx);
                                let (outer_x, inner_x, text_x, align_x) =
                                    if side == profile_data::PlayerSide::P1 {
                                        (meter_cx - 76.0, meter_cx - 77.0, meter_cx - 77.0, 1.0)
                                    } else {
                                        (meter_cx + 76.0, meter_cx + 77.0, meter_cx + 78.0, 0.0)
                                    };
                                actors.push(act!(quad:
                            align(align_x, 0.5): xy(outer_x, meter_cy):
                            zoomto(percent_visual.outer_w, 18.0):
                            diffuse(life_text_color[0], life_text_color[1], life_text_color[2], percent_visual.alpha):
                            z(94)
                        ));
                                actors.push(act!(quad:
                                    align(align_x, 0.5): xy(inner_x, meter_cy):
                                    zoomto(percent_visual.inner_w, 16.0):
                                    diffuse(0.0, 0.0, 0.0, percent_visual.alpha):
                                    z(95)
                                ));
                                actors.push(act!(text:
                            font("miso"): settext(life_percent_text):
                            align(align_x, 0.5): xy(text_x, meter_cy):
                            zoom(1.0):
                            diffuse(life_text_color[0], life_text_color[1], life_text_color[2], percent_visual.alpha):
                            z(96)
                        ));
                            }
                        }
                        profile_data::LifeMeterType::Surround => {
                            let sw = screen_width();
                            let sh = screen_height();
                            let w = sw * 0.5;
                            let h = sh - 80.0;
                            let y = 80.0;
                            let croptop = 1.0 - life_for_render;

                            if play_style.is_double() {
                                // Double: two quads flanking left/right, moving in unison.
                                actors.push(act!(quad:
                                    align(0.0, 0.0): xy(0.0, y):
                                    zoomto(w, h):
                                    diffuse(0.2, 0.2, 0.2, 1.0):
                                    faderight(0.8):
                                    croptop(croptop):
                                    z(-98)
                                ));
                                actors.push(act!(quad:
                                    align(1.0, 0.0): xy(sw, y):
                                    zoomto(w, h):
                                    diffuse(0.2, 0.2, 0.2, 1.0):
                                    fadeleft(0.8):
                                    croptop(croptop):
                                    z(-98)
                                ));
                                // Only one player in Double style.
                                break;
                            }

                            let surround_color =
                                surround_life_color(profile, actual_life, life_visual.hot_age);

                            match side {
                                profile_data::PlayerSide::P1 => {
                                    actors.push(act!(quad:
                                align(0.0, 0.0): xy(0.0, y):
                                zoomto(w, h):
                                diffuse(surround_color[0], surround_color[1], surround_color[2], surround_color[3]):
                                faderight(0.8):
                                croptop(croptop):
                                z(-98)
                            ));
                                }
                                profile_data::PlayerSide::P2 => {
                                    actors.push(act!(quad:
                                align(1.0, 0.0): xy(sw, y):
                                zoomto(w, h):
                                diffuse(surround_color[0], surround_color[1], surround_color[2], surround_color[3]):
                                fadeleft(0.8):
                                croptop(croptop):
                                z(-98)
                            ));
                                }
                            }
                        }
                        profile_data::LifeMeterType::Vertical => {
                            let life_color = life_fill_color(
                                profile,
                                actual_life,
                                dead,
                                life_visual.hot_age,
                                || player_life_color(player_idx),
                            );
                            let bar_w = 16.0;
                            let bar_h = 250.0;

                            let x = {
                                // SL: default to _screen.cx +/- SL_WideScale(302, 400).
                                let mut x = screen_center_x()
                                    + match side {
                                        profile_data::PlayerSide::P1 => -widescale(302.0, 400.0),
                                        profile_data::PlayerSide::P2 => widescale(302.0, 400.0),
                                    };

                                // SL: Double and Center1Player sit next to the notefield.
                                if play_style.is_double() || centered_single_notefield {
                                    let half_nf = presentation.notefield_width(player_idx) * 0.5;
                                    x = screen_center_x()
                                        + match side {
                                            profile_data::PlayerSide::P1 => -(half_nf + 10.0),
                                            profile_data::PlayerSide::P2 => half_nf + 10.0,
                                        };
                                } else if screen_width() / screen_height().max(1.0) > (21.0 / 9.0)
                                    && state.num_players() > 1
                                    && !profile.step_statistics.is_empty()
                                {
                                    x = screen_center_x()
                                        + match side {
                                            profile_data::PlayerSide::P1 => -60.0,
                                            profile_data::PlayerSide::P2 => 60.0,
                                        };
                                }

                                x
                            };

                            let cy = bar_h + 10.0;
                            // Frames/border
                            presentation_skeleton.push(static_life_slot, actors, |actors| {
                                actors.push(act!(quad:
                                    align(0.5, 0.5): xy(x, cy): zoomto(bar_w + 2.0, bar_h + 2.0):
                                    diffuse(1.0, 1.0, 1.0, 1.0): z(90)
                                ));
                                actors.push(act!(quad:
                                    align(0.5, 0.5): xy(x, cy): zoomto(bar_w, bar_h):
                                    diffuse(0.0, 0.0, 0.0, 1.0): z(91)
                                ));
                            });

                            let filled_h = bar_h * life_for_render;

                            // MeterFill
                            if filled_h > 0.0 {
                                actors.push(act!(quad:
                                    align(0.0, 1.0):
                                    xy(x - bar_w * 0.5, cy + bar_h * 0.5):
                                    zoomto(bar_w, filled_h):
                                    diffuse(life_color[0], life_color[1], life_color[2], 1.0):
                                    z(92)
                                ));
                            }

                            // MeterSwoosh
                            if filled_h > 0.0 && !dead {
                                let velocity_x = life_swoosh_velocity_x(state, player_idx);
                                let swoosh_alpha = life_visual.vertical_swoosh_alpha;

                                actors.push(act!(sprite("swoosh.png"):
                                    align(0.5, 0.5):
                                    xy(x, (cy + bar_h * 0.5) - filled_h * 0.5):
                                    zoomto(filled_h, bar_w):
                                    diffusealpha(swoosh_alpha):
                                    rotationz(90.0):
                                    texcoordvelocity(velocity_x, 0.0):
                                    z(93)
                                ));
                            }

                            if let Some(life_percent_text) = life_percent_text {
                                let life_text_color = player_life_color(player_idx);
                                let text_y = cy + bar_h * 0.5 - (bar_h * life_for_render);
                                let (outer_x, inner_x, text_x, align_x) =
                                    if side == profile_data::PlayerSide::P1 {
                                        (x + 10.0, x + 11.0, x + 12.0, 0.0)
                                    } else {
                                        (x - 11.0, x - 12.0, x - 13.0, 1.0)
                                    };
                                actors.push(act!(quad:
                            align(align_x, 0.5): xy(outer_x, text_y):
                            zoomto(percent_visual.outer_w, 18.0):
                            diffuse(life_text_color[0], life_text_color[1], life_text_color[2], percent_visual.alpha):
                            z(94)
                        ));
                                actors.push(act!(quad:
                                    align(align_x, 0.5): xy(inner_x, text_y):
                                    zoomto(percent_visual.inner_w, 16.0):
                                    diffuse(0.0, 0.0, 0.0, percent_visual.alpha):
                                    z(95)
                                ));
                                actors.push(act!(text:
                            font("miso"): settext(life_percent_text):
                            align(align_x, 0.5): xy(text_x, text_y):
                            zoom(1.0):
                            diffuse(life_text_color[0], life_text_color[1], life_text_color[2], percent_visual.alpha):
                            z(96)
                        ));
                            }
                        }
                    }
                }
            }
            match presentation.step_stats_mode {
                GameplayStepStatsMode::Hidden => {}
                GameplayStepStatsMode::Side
                    if centered_single_notefield && !is_wide() =>
                {
                    gameplay_stats::push_centered_single_split_step_stats(
                        actors,
                        step_stats,
                        state,
                        asset_manager,
                        playfield_center_x,
                    );
                }
                GameplayStepStatsMode::Side => gameplay_stats::push_step_stats(
                    actors,
                    step_stats,
                    state,
                    asset_manager,
                    playfield_center_x,
                    player_side,
                ),
                GameplayStepStatsMode::Versus => {
                    gameplay_stats::push_versus_step_stats(
                        actors,
                        step_stats,
                        state,
                        asset_manager,
                        score_counters,
                    );
                }
                GameplayStepStatsMode::Double => {
                    gameplay_stats::push_double_step_stats(
                        actors,
                        step_stats,
                        state,
                        asset_manager,
                        playfield_center_x,
                    );
                }
            }
            gameplay_stats::push_heart_rates(actors, step_stats, state, playfield_center_x);
        }
        ScreenLayer::Score(player) => {
            if player >= state.num_players() {
                return;
            }
            let (value, color, is_golf) = score_value_color(state, player);
            let width = screen_width().clamp(640.0, 854.0);
            let p2 = if play_style.is_versus() {
                player == 1
            } else {
                runtime_player_is_p2
            };
            let profile = &state.profiles()[player];
            if let Some(hud) = &presentation.hud
                && !is_golf
                && !(profile.show_ex_score && profile.show_hard_ex_score)
            {
                (hud.percentage_score)(
                    actors,
                    GameplayScoreView {
                        p2,
                        doubles: play_style.is_double(),
                        numeric_score: state.players()[player].stage_score.score,
                        percent: value,
                        rgba: color,
                        ex: profile.show_ex_score,
                        motion: view.hud_motion,
                    },
                );
                return;
            }
            score_counters[player][0].push(
                actors,
                asset_manager.fonts(),
                ScoreCounterParams {
                    value,
                    color,
                    font: machine_font_key(presentation.machine_font(), FontRole::Numbers),
                    position: [
                        screen_center_x() + if p2 { width / 2.75 } else { -width / 4.3 },
                        56.0,
                    ],
                    align: [1.0, 1.0],
                    text_align: TextAlign::Right,
                    zoom: 0.5,
                    z: 90,
                },
            );
            crate::screens::components::gameplay::golf::push_details(
                actors,
                state,
                player,
                [
                    screen_center_x() + if p2 { width / 2.75 } else { -width / 4.3 },
                    56.0,
                ],
                0.5,
            );
        }
        ScreenLayer::Stage => push_stage_label(actors, state, asset_manager, view.hud_motion),
        ScreenLayer::System => {
            push_system_profile_footer(actors, state, visual_policy, presentation_skeleton);
            if let Some(hud) = &presentation.hud
                && play_style.is_single()
                && state.num_players() == 1
            {
                (hud.unjoined_seat)(actors, !runtime_player_is_p2);
            }
            push_sync_overlay(actors, state);
        }
    }
}

pub(super) fn score_value_color(state: &impl GameplayScreenView, player: usize) -> (f64, [f32; 4], bool) {
    if let Some((score, _)) = crate::screens::components::gameplay::golf::score(state, player) {
        return (
            score.displayed(),
            crate::screens::components::gameplay::golf::COLOR,
            true,
        );
    }
    let profile = &state.profiles()[player];
    let mode = score_display_mode_from_profile(profile.score_display_mode);
    if profile.show_ex_score {
        let data = state.display_scored_ex_score_data(player, player_blue_window_ms(state, player));
        (
            deadsync_gameplay::display_ex_score_percent_for_mode(&data, mode).max(0.0),
            state
                .presentation().judgment_palette(player)
                .color(deadsync_theme::color::JudgmentColorRole::FantasticBlue),
            false,
        )
    } else {
        (
            state.display_gameplay_itg_score_percent(player, mode),
            [1.0; 4],
            false,
        )
    }
}

