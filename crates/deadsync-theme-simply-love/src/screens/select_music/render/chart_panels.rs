use super::super::*;

/// The song and chart panels left of the wheel. `moving` names the preview
/// markers by their index.
pub(in crate::screens::select_music) fn push_chart_panels(
    actors: &mut Vec<Actor>,
    moving: &mut Moving<usize>,
    state: &State,
    asset_manager: &dyn AssetView,
    [immediate_chart_p1, immediate_chart_p2]: [Option<&ChartData>; 2],
    markers: [Option<PreviewMarker>; 2],
) {
    let labels = state.labels.borrow();
    let side = state.session.player_side;
    let play_style = state.session.play_style;
    let solo_side = solo_runtime_side(play_style, side);
    let is_p2_solo = solo_side == profile_data::PlayerSide::P2;
    let is_p2_single = profile_data::is_single_p2_side(play_style, side);
    let is_versus = play_style.is_versus();
    let allow_gs_fetch = allow_gs_fetch_for_selection(state);
    let presentation = state.policy.presentation;
    let music_rate = state.session.music_rate;
    let preferred_idx_p1 = state
        .preferred_difficulty_index
        .min(STANDARD_DIFFICULTY_COUNT.saturating_sub(1));
    let sel_col_p1 = color::difficulty_rgba_with_scheme(
        immediate_chart_p1.map_or(STANDARD_DIFFICULTY_NAMES[preferred_idx_p1], |chart| {
            chart.difficulty.as_str()
        }),
        state.active_color_index,
        presentation.difficulty_color_scheme,
    );

    let preferred_idx_p2 = state
        .p2_preferred_difficulty_index
        .min(STANDARD_DIFFICULTY_COUNT.saturating_sub(1));
    let sel_col_p2 = color::difficulty_rgba_with_scheme(
        immediate_chart_p2.map_or(STANDARD_DIFFICULTY_NAMES[preferred_idx_p2], |chart| {
            chart.difficulty.as_str()
        }),
        state.active_color_index,
        presentation.difficulty_color_scheme,
    );

    // Info Box
    let (box_w, frame_x, frame_y) = if is_wide() {
        (320.0, screen_center_x() - 170.0, screen_center_y() - 55.0)
    } else {
        (310.0, screen_center_x() - 165.0, screen_center_y() - 55.0)
    };
    let entry_opt = state.entries.get(state.selected_index);
    let (artist, bpm, len_text): (Arc<str>, Arc<str>, Arc<str>) = match entry_opt {
        Some(MusicWheelEntry::Song(s)) => {
            let bpm = match immediate_chart_p1.and_then(|c| c.display_bpm.as_ref()) {
                Some(ChartDisplayBpm::Random) => random_bpm_cycle_text(state.session_elapsed),
                _ => {
                    format_bpm_with_rate(s.chart_display_bpm_range(immediate_chart_p1), music_rate)
                }
            };
            (
                cached_str_ref(s.artist.as_str()),
                bpm,
                format_chart_length((song_music_length(s) / music_rate) as i32),
            )
        }
        Some(entry @ MusicWheelEntry::PackHeader { .. }) if entry.is_series_header() => {
            (cached_str_ref(""), cached_str_ref(""), cached_str_ref(""))
        }
        Some(MusicWheelEntry::PackHeader { original_index, .. }) => {
            let total_sec = state
                .pack_total_seconds_by_index
                .get(*original_index)
                .copied()
                .unwrap_or(0.0);
            (
                cached_str_ref(""),
                cached_str_ref(""),
                format_padded_time((total_sec / f64::from(music_rate)) as f32),
            )
        }
        Some(MusicWheelEntry::Random(_)) | None => {
            (cached_str_ref(""), cached_str_ref(""), cached_str_ref(""))
        }
    };

    let info_box_children = state
        .info_box_actor_cache
        .borrow_mut()
        .resolve(box_w, &labels, artist, bpm, len_text);
    actors.push(Actor::SharedFrame {
        align: [0.0, 0.0],
        offset: [frame_x, frame_y],
        size: [SizeSpec::Px(box_w), SizeSpec::Px(50.0)],
        children: info_box_children,
        background: None,
        z: 51,
        tint: [1.0; 4],
        blend: None,
    });

    // Chart Stats & Graph

    let disp_chart_p1 = state
        .displayed_chart_p1
        .as_ref()
        .and_then(|d| d.song.charts.get(d.chart_ix));
    let disp_chart_p2 = state
        .displayed_chart_p2
        .as_ref()
        .and_then(|d| d.song.charts.get(d.chart_ix));

    let cycle_elapsed = state.session_elapsed - state.step_artist_cycle_base;

    let step_artist_expanded = step_artist_expanded(state);
    let step_artist_layout = if step_artist_expanded {
        step_artist_bar::StepArtistBarLayout::Expanded
    } else {
        step_artist_bar::StepArtistBarLayout::Legacy
    };
    let (step_artist, step_artist_lines) = if step_artist_expanded {
        immediate_chart_p1
            .map(step_artist_expanded_text)
            .unwrap_or_else(|| (cached_str_ref(""), 0))
    } else {
        (
            cached_str_ref(
                immediate_chart_p1.map_or("", |c| step_artist_cycle_text(c, cycle_elapsed)),
            ),
            0,
        )
    };
    let (steps, jumps, holds, mines, hands, rolls, meter) =
        chart_panel_stats(immediate_chart_p1, entry_opt);

    let step_artist_p2 =
        cached_str_ref(immediate_chart_p2.map_or("", |c| step_artist_cycle_text(c, cycle_elapsed)));

    let (steps_p2, jumps_p2, holds_p2, mines_p2, hands_p2, rolls_p2, meter_p2) =
        chart_panel_stats(immediate_chart_p2, entry_opt);

    // Step Artist & Steps
    let base_y = 0.5f32.mul_add(-(screen_height() / 28.0), screen_center_y() - 9.0);
    let mut push_step_artist =
        |y_cen: f32,
         x0: f32,
         sel_col: [f32; 4],
         step_artist: Arc<str>,
         line_count: usize,
         layout: step_artist_bar::StepArtistBarLayout| {
            step_artist_bar::push(
                actors,
                step_artist_bar::StepArtistBarParams {
                    x0,
                    center_y: y_cen,
                    layout,
                    expanded_line_count: line_count,
                    accent_color: sel_col,
                    z_base: 120,
                    label_text: labels.steps.clone().into(),
                    label_max_width: 40.0,
                    artist_text: step_artist.into(),
                    artist_x_offset: 75.0,
                    artist_max_width: 124.0,
                    artist_color: [0.0, 0.0, 0.0, 1.0],
                },
            );
        };

    if is_versus {
        let x0_p1 = if is_wide() {
            screen_center_x() - 355.5
        } else {
            screen_center_x() - 345.5
        };
        push_step_artist(
            base_y,
            x0_p1,
            sel_col_p1,
            step_artist,
            0,
            step_artist_bar::StepArtistBarLayout::Legacy,
        );
        push_step_artist(
            base_y + 88.0,
            screen_center_x() - 244.0,
            sel_col_p2,
            step_artist_p2,
            0,
            step_artist_bar::StepArtistBarLayout::Legacy,
        );
    } else {
        let y_cen = if step_artist_expanded {
            screen_center_y() - 18.0 + if is_p2_single { 88.0 } else { 0.0 }
        } else {
            base_y + if is_p2_single { 88.0 } else { 0.0 }
        };
        let step_artist_x0 = if is_p2_single && step_artist_expanded {
            screen_center_x() - 260.0
        } else if is_p2_single {
            screen_center_x() - 244.0
        } else if is_wide() {
            screen_center_x() - 355.5
        } else {
            screen_center_x() - 345.5
        };
        push_step_artist(
            y_cen,
            step_artist_x0,
            sel_col_p1,
            step_artist,
            step_artist_lines,
            step_artist_layout,
        );
    }

    // Density Graph
    let panel_w = chart_panel_width();
    let graph_h = 64.0_f32;
    let graph_body_h = 47.0_f32;
    let chart_info_cx = chart_panel_center_x();
    let graph_left = chart_graph_left();
    let breakdown_style = presentation.breakdown_style;
    let pattern_info_mode = presentation.pattern_info_mode;
    let mut push_breakdown_panel = |out: &mut Vec<Actor>,
                                graph_cy: f32,
                                is_p2_layout: bool,
                                graph_mesh: Option<Arc<[MeshVertex]>>,
                                marker_side: usize,
                                displayed: Option<&DisplayedChart>| {
        let graph_top = graph_cy - 32.0;
        let push_child = |out: &mut Vec<Actor>, actor: Actor| {
            push_flat_breakdown_child(out, actor, graph_left, graph_top, 51);
        };
        push_child(
            out,
            act!(quad: align(0.0, 0.0): xy(0.0, 0.0): setsize(panel_w, graph_h): diffuse(UI_BOX_BG_COLOR[0], UI_BOX_BG_COLOR[1], UI_BOX_BG_COLOR[2], UI_BOX_BG_COLOR[3])),
        );

        if let Some(displayed) = displayed
            && let Some(c) = displayed.song.charts.get(displayed.chart_ix)
        {
            let scaled_peak_nps = if music_rate.is_finite() {
                c.max_nps * f64::from(music_rate)
            } else {
                c.max_nps
            };
            let scaled_matrix_rating = state
                .matrix_rating_cache
                .borrow_mut()
                .resolve(displayed, c, music_rate);
            let peak = cached_chart_info_text(
                presentation.chart_info_peak_nps,
                presentation.chart_info_effective_bpm,
                presentation.chart_info_matrix_rating,
                c.meter,
                scaled_peak_nps,
                scaled_matrix_rating,
            );
            // Match Simply Love's minimization loop (0 -> 3) based on rendered width.
            let bd_text = asset_manager
                .with_fonts(|all_fonts| {
                    asset_manager.with_font("miso", |miso_font| -> Option<Arc<str>> {
                        let text_zoom = 0.8;
                        let max_allowed_logical_width = panel_w / text_zoom;
                        let (detailed_breakdown, partial_breakdown, simple_breakdown) =
                            match breakdown_style {
                                BreakdownStyle::Sl => (
                                    &c.detailed_breakdown,
                                    &c.partial_breakdown,
                                    &c.simple_breakdown,
                                ),
                                BreakdownStyle::Sn => (
                                    &c.sn_detailed_breakdown,
                                    &c.sn_partial_breakdown,
                                    &c.sn_simple_breakdown,
                                ),
                            };
                        let fits = |text: &str| {
                            (font::measure_line_width_logical(miso_font, text, all_fonts) as f32)
                                <= max_allowed_logical_width
                        };

                        if fits(detailed_breakdown) {
                            Some(cached_str_ref(detailed_breakdown))
                        } else if fits(partial_breakdown) {
                            Some(cached_str_ref(partial_breakdown))
                        } else if fits(simple_breakdown) {
                            Some(cached_str_ref(simple_breakdown))
                        } else {
                            Some(cached_total_label_text(c.total_streams))
                        }
                    })
                })
                .flatten()
                .unwrap_or_else(|| match breakdown_style {
                    BreakdownStyle::Sl => cached_str_ref(&c.simple_breakdown),
                    BreakdownStyle::Sn => cached_str_ref(&c.sn_simple_breakdown),
                });

            let peak_x = panel_w * 0.5 + if is_p2_layout { -136.0 } else { 60.0 };
            if let Some(mesh) = graph_mesh
                && !mesh.is_empty()
            {
                push_child(
                    out,
                    Actor::Mesh {
                        align: [0.0, 0.0],
                        offset: [0.0, 0.0],
                        size: [SizeSpec::Px(panel_w), SizeSpec::Px(graph_h)],
                        tint: [1.0; 4],
                        vertices: mesh,
                        vertex_color_encoding: Default::default(),
                        visible: true,
                        blend: BlendMode::Alpha,
                        z: 0,
                    },
                );
            }
            if let Some(marker) = markers[marker_side] {
                moving.next(out, marker_side);
                push_child(
                    out,
                    act!(quad:
                        align(0.0, 0.0):
                        xy(marker.x, 0.0):
                        setsize(marker.width, graph_h):
                        diffuse(1.0, 1.0, 1.0, 1.0):
                        fadeleft(1.0 / 3.0):
                        faderight(1.0 / 3.0):
                        z(1)
                    ),
                );
            }
            let peak_y = if step_artist_expanded { -50.0 } else { -9.0 };
            push_child(
                out,
                act!(text: font("miso"): settext(peak): align(0.0, 0.5): xy(peak_x, peak_y): zoom(0.8): diffuse(1.0, 1.0, 1.0, 1.0): z(2)),
            );
            push_child(
                out,
                act!(quad: align(0.0, 0.0): xy(0.0, graph_body_h): setsize(panel_w, graph_h - graph_body_h): diffuse(0.0, 0.0, 0.0, 0.5): z(2)),
            );
            push_child(
                out,
                act!(text: font("miso"): settext(bd_text): align(0.5, 0.5): xy(panel_w * 0.5, 55.5): zoom(0.8): maxwidth(panel_w): z(2)),
            );
        }
    };

    if presentation.show_breakdown {
        if is_versus {
            if !state.pattern_info.visible[0] {
                push_breakdown_panel(
                    actors,
                    screen_center_y() + 23.0,
                    false,
                    state.current_graph_mesh.clone(),
                    0,
                    state.displayed_chart_p1.as_ref(),
                );
            }
            if !state.pattern_info.visible[1] {
                push_breakdown_panel(
                    actors,
                    screen_center_y() + 111.0,
                    true,
                    state.current_graph_mesh_p2.clone(),
                    1,
                    state.displayed_chart_p2.as_ref(),
                );
            }
        } else {
            let graph_cy = screen_center_y()
                + if step_artist_expanded {
                    if is_p2_single { 150.0 } else { 62.0 }
                } else if is_p2_single {
                    111.0
                } else {
                    23.0
                };
            push_breakdown_panel(
                actors,
                graph_cy,
                is_p2_single,
                state.current_graph_mesh.clone(),
                0,
                state.displayed_chart_p1.as_ref(),
            );
        }
    }

    // Pane Display
    let pane_layout = select_pane::layout();
    let scorebox_cycle_enabled = presentation.scorebox_cycle_enabled;
    let pane_top = pane_layout.pane_top;
    let tz = pane_layout.text_zoom;
    let cols = pane_layout.cols;
    let rows = pane_layout.rows;

    let push_pane = |out: &mut Vec<Actor>,
                     pane_cx: f32,
                     sel_col: [f32; 4],
                     side: profile_data::PlayerSide,
                     steps: Arc<str>,
                     mines: Arc<str>,
                     jumps: Arc<str>,
                     hands: Arc<str>,
                     holds: Arc<str>,
                     rolls: Arc<str>,
                     meter: Arc<str>,
                     chart: Option<&ChartData>| {
        let scorebox_runtime = &state.scoreboxes[profile_data::player_side_index(side)];
        let online_active = scorebox_runtime.online_active;
        let show_rivals = online_active && presentation.show_scorebox && scorebox_cycle_enabled;
        let show_ex_score = scorebox_runtime.show_ex_score;

        let chart_hash = chart.map(|c| c.short_hash.as_str());
        let scorebox_side_idx = profile_data::player_side_index(side);
        let gs_view = state.scorebox_presentation[scorebox_side_idx].view(
            scorebox_runtime.chart_hash.as_deref() == chart_hash,
            allow_gs_fetch && show_rivals,
            state.scorebox_fetch_phase[scorebox_side_idx]
                .within_loading_grace(state.selection_animation_timer),
        );
        select_pane::push_base(
            out,
            select_pane::StatsPaneParams {
                machine_font: state.policy.machine_font,
                pane_cx,
                accent_color: sel_col,
                values: select_pane::StatsValues {
                    steps,
                    mines,
                    jumps,
                    hands,
                    holds,
                    rolls,
                },
                meter: (!show_rivals).then_some(meter),
            },
        );

        if show_rivals {
            // Simply Love PaneDisplay order: Machine/World first, then Player.
            let lines = [
                (
                    Arc::clone(&gs_view.machine_name),
                    Arc::clone(&gs_view.machine_score),
                ),
                (
                    Arc::clone(&gs_view.player_name),
                    Arc::clone(&gs_view.player_score),
                ),
            ];
            for (i, (name, pct)) in lines.into_iter().enumerate() {
                out.push(act!(text: font("miso"): settext(name): align(0.5, 0.5): xy(50.0f32.mul_add(-tz, pane_cx + cols[2]), pane_top + rows[i]): maxwidth(30.0): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
                out.push(act!(text: font("miso"): settext(pct): align(1.0, 0.5): xy(25.0f32.mul_add(tz, pane_cx + cols[2]), pane_top + rows[i]): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
            }
            out.push(act!(text: font("miso"): settext(Arc::clone(&gs_view.mode_label)): align(0.5, 0.5): xy(pane_cx + cols[2] - 15.0, pane_top + rows[2]): maxwidth(90.0): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0): horizalign(center)));
            if gs_view.show_rivals {
                for (i, (name, pct)) in gs_view.rivals.iter().enumerate() {
                    out.push(act!(text: font("miso"): settext(Arc::clone(name)): align(0.5, 0.5): xy(50.0f32.mul_add(tz, pane_cx + cols[2]), pane_top + rows[i]): maxwidth(30.0): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
                    out.push(act!(text: font("miso"): settext(Arc::clone(pct)): align(1.0, 0.5): xy(125.0f32.mul_add(tz, pane_cx + cols[2]), pane_top + rows[i]): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
                }
            }
        } else {
            let lines = [
                (
                    Arc::clone(&gs_view.machine_name),
                    Arc::clone(&gs_view.machine_score),
                ),
                (
                    Arc::clone(&gs_view.player_name),
                    Arc::clone(&gs_view.player_score),
                ),
            ];
            for (i, (name, score)) in lines.into_iter().enumerate() {
                out.push(act!(text: font("miso"): settext(name): align(0.5, 0.5): xy(50.0f32.mul_add(-tz, pane_cx + cols[2]), pane_top + rows[i]): maxwidth(30.0): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
                out.push(act!(text: font("miso"): settext(score): align(1.0, 0.5): xy(25.0f32.mul_add(tz, pane_cx + cols[2]), pane_top + rows[i]): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
            }
            let score_label = if show_ex_score {
                &labels.ex_score
            } else {
                &labels.itg_score
            };
            out.push(act!(text: font("miso"): settext(score_label): align(0.5, 0.5): xy(pane_cx + cols[2] - 15.0, pane_top + rows[2]): maxwidth(90.0): zoom(tz): z(121): diffuse(0.0, 0.0, 0.0, 1.0): horizalign(center)));
        }
    };

    if is_versus {
        push_pane(
            actors,
            screen_width().mul_add(0.25, -5.0),
            sel_col_p1,
            profile_data::PlayerSide::P1,
            steps,
            mines,
            jumps,
            hands,
            holds,
            rolls,
            meter,
            immediate_chart_p1,
        );
        push_pane(
            actors,
            screen_width().mul_add(0.75, 5.0),
            sel_col_p2,
            profile_data::PlayerSide::P2,
            steps_p2,
            mines_p2,
            jumps_p2,
            hands_p2,
            holds_p2,
            rolls_p2,
            meter_p2,
            immediate_chart_p2,
        );
    } else {
        let pane_cx = if is_p2_solo {
            screen_width().mul_add(0.75, 5.0)
        } else {
            screen_width().mul_add(0.25, -5.0)
        };
        push_pane(
            actors,
            pane_cx,
            sel_col_p1,
            solo_side,
            steps,
            mines,
            jumps,
            hands,
            holds,
            rolls,
            meter,
            immediate_chart_p1,
        );
    }

    let single_pattern_y = single_pattern_panel_y(step_artist_expanded, is_p2_single);
    let single_pattern_h = if step_artist_expanded {
        graph_h - 10.0
    } else {
        graph_h
    };
    let pattern_panels = if is_versus {
        [
            state.pattern_info.visible[0].then_some((
                chart_info_cx,
                screen_center_y() + 23.0,
                graph_h,
                disp_chart_p1,
                false,
            )),
            state.pattern_info.visible[1].then_some((
                chart_info_cx,
                screen_center_y() + 111.0,
                graph_h,
                disp_chart_p2,
                false,
            )),
        ]
    } else {
        [
            Some((
                chart_info_cx,
                single_pattern_y,
                single_pattern_h,
                disp_chart_p1,
                step_artist_expanded,
            )),
            None,
        ]
    };
    for (pat_cx, pat_cy, pat_h, disp_chart_p1, step_artist_expanded) in
        pattern_panels.into_iter().flatten()
    {
        actors.push(act!(quad: align(0.5, 0.5): xy(pat_cx, pat_cy): setsize(panel_w, pat_h): z(120): diffuse(UI_BOX_BG_COLOR[0], UI_BOX_BG_COLOR[1], UI_BOX_BG_COLOR[2], UI_BOX_BG_COLOR[3])));
        if show_stamina_panel(pattern_info_mode, disp_chart_p1) {
            let (
                boxes,
                anchors,
                staircases,
                sweeps,
                towers,
                triangles,
                doritos,
                hip_breakers,
                copters,
                spirals,
                mono_value,
                candles_value,
                total_stream,
            ): (
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
            ) = if let Some(c) = disp_chart_p1 {
                (
                    cached_u32_text(c.stamina_counts.boxes),
                    cached_u32_text(c.stamina_counts.anchors),
                    cached_u32_text(c.stamina_counts.staircases),
                    cached_u32_text(c.stamina_counts.sweeps),
                    cached_u32_text(c.stamina_counts.towers),
                    cached_u32_text(c.stamina_counts.triangles),
                    cached_u32_text(c.stamina_counts.doritos),
                    cached_u32_text(c.stamina_counts.hip_breakers),
                    cached_u32_text(c.stamina_counts.copters),
                    cached_u32_text(c.stamina_counts.spirals),
                    cached_stamina_mono_text(c.stamina_counts.mono_percent),
                    cached_stamina_candles_text(c.stamina_counts.candle_percent),
                    cached_stream_total_text(c.total_streams, chart_stream_percent(c)),
                )
            } else {
                (
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_stamina_mono_text(0.0),
                    cached_stamina_candles_text(0.0),
                    cached_stream_total_text(0, 0.0),
                )
            };

            let panel_left = pat_cx - panel_w * 0.5;
            let col_w1 = panel_w / 3.0;
            let col_w2 = panel_w / 3.0;
            let col_w3 = panel_w / 3.0;
            let col1_left = panel_left + 4.0;
            let col2_left = col1_left + col_w1;
            let col3_left = col2_left + col_w2;

            let stamina_row_step = 14.5;
            let stamina_zoom = 0.85;
            let stamina_base_y = pat_cy - 21.75;

            let push_pattern_line = |actors: &mut Vec<Actor>,
                                     col_left: f32,
                                     col_w: f32,
                                     num_right_x: f32,
                                     row: usize,
                                     num: &Arc<str>,
                                     label: &Arc<str>| {
                let y = (row as f32).mul_add(stamina_row_step, stamina_base_y);
                let label_x = num_right_x + 3.0;
                let num_w = (num_right_x - col_left).max(8.0);
                let label_w = (col_left + col_w - label_x - 2.0).max(8.0);
                actors.push(act!(text: font("miso"): settext(num): align(1.0, 0.5): horizalign(right): xy(num_right_x, y): maxwidth(num_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
                actors.push(act!(text: font("miso"): settext(label): align(0.0, 0.5): horizalign(left): xy(label_x, y): maxwidth(label_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
            };

            let num_anchor_frac = 0.31;
            let col1_num_x = col1_left + col_w1 * num_anchor_frac;
            let col2_num_x = col2_left + col_w2 * num_anchor_frac;
            let col3_num_x = col3_left + col_w3 * num_anchor_frac;

            push_pattern_line(
                actors,
                col1_left,
                col_w1,
                col1_num_x,
                0,
                &boxes,
                &labels.boxes,
            );
            push_pattern_line(
                actors,
                col1_left,
                col_w1,
                col1_num_x,
                1,
                &anchors,
                &labels.anchors,
            );
            push_pattern_line(
                actors,
                col1_left,
                col_w1,
                col1_num_x,
                2,
                &staircases,
                &labels.staircases,
            );
            push_pattern_line(
                actors,
                col1_left,
                col_w1,
                col1_num_x,
                3,
                &sweeps,
                &labels.sweeps,
            );

            push_pattern_line(
                actors,
                col2_left,
                col_w2,
                col2_num_x,
                0,
                &triangles,
                &labels.triangles,
            );
            push_pattern_line(
                actors,
                col2_left,
                col_w2,
                col2_num_x,
                1,
                &hip_breakers,
                &labels.hip_breakers,
            );
            push_pattern_line(
                actors,
                col2_left,
                col_w2,
                col2_num_x,
                2,
                &doritos,
                &labels.doritos,
            );
            push_pattern_line(
                actors,
                col2_left,
                col_w2,
                col2_num_x,
                3,
                &towers,
                &labels.towers,
            );

            push_pattern_line(
                actors,
                col3_left,
                col_w3,
                col3_num_x,
                0,
                &spirals,
                &labels.spirals,
            );
            push_pattern_line(
                actors,
                col3_left,
                col_w3,
                col3_num_x,
                1,
                &copters,
                &labels.copters,
            );

            let col3_label_x = col3_num_x + 3.0;
            let col3_num_w = (col3_num_x - col3_left).max(8.0);
            let col3_label_w = (col3_left + col_w3 - col3_label_x - 2.0).max(8.0);
            let relaxed_num_w = col3_num_w * 1.65;

            let mono_y = 2.0f32.mul_add(stamina_row_step, stamina_base_y);
            actors.push(act!(text: font("miso"): settext(mono_value): align(1.0, 0.5): horizalign(right): xy(col3_num_x, mono_y): maxwidth(relaxed_num_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
            actors.push(act!(text: font("miso"): settext(candles_value): align(0.0, 0.5): horizalign(left): xy(col3_label_x, mono_y): maxwidth(col3_label_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));

            let stream_y = 3.0f32.mul_add(stamina_row_step, stamina_base_y);
            actors.push(act!(text: font("miso"): settext(total_stream): align(1.0, 0.5): horizalign(right): xy(col3_num_x, stream_y): maxwidth(relaxed_num_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
            actors.push(act!(text: font("miso"): settext(&labels.total_stream): align(0.0, 0.5): horizalign(left): xy(col3_label_x, stream_y): maxwidth(col3_label_w): zoom(stamina_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
        } else {
            let (cross, foot, side, jack, brack, stream): (
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
                Arc<str>,
            ) = if let Some(c) = disp_chart_p1 {
                (
                    cached_u32_text(c.tech_counts.crossovers),
                    cached_u32_text(c.tech_counts.footswitches),
                    cached_u32_text(c.tech_counts.sideswitches),
                    cached_u32_text(c.tech_counts.jacks),
                    cached_u32_text(c.tech_counts.brackets),
                    if c.total_measures > 0 {
                        cached_tech_stream_text(
                            c.total_streams,
                            c.total_measures,
                            chart_stream_percent(c),
                        )
                    } else {
                        Arc::<str>::from("None (0.0%)")
                    },
                )
            } else {
                (
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_u32_text(0),
                    cached_str_ref("None (0.0%)"),
                )
            };

            let p_v_x = pat_cx - panel_w * 0.5 + if step_artist_expanded { 40.0 } else { 39.0 };
            let p_l_x = pat_cx - panel_w * 0.5 + if step_artist_expanded { 50.0 } else { 48.0 };
            let p_base_y = pat_cy - 18.0;
            let tech_col_spacing = if step_artist_expanded { 150.0 } else { 148.0 };
            let tech_row_step = if step_artist_expanded { 17.0 } else { 19.0 };
            let tech_value_zoom = if step_artist_expanded { 0.7 } else { 0.78 };
            let tech_label_zoom = if step_artist_expanded { 0.8 } else { 0.78 };
            let items: [(Arc<str>, &Arc<str>, u8, u8, Option<f32>); 6] = [
                (cross, &labels.crossovers, 0_u8, 0_u8, None),
                (foot, &labels.footswitches, 1_u8, 0_u8, None),
                (side, &labels.sideswitches, 0_u8, 1_u8, None),
                (jack, &labels.jacks, 1_u8, 1_u8, None),
                (brack, &labels.brackets, 0_u8, 2_u8, None),
                (stream, &labels.total_stream, 1_u8, 2_u8, Some(100.0)),
            ];

            for (val, lbl, c, r, mw) in items {
                let y = f32::from(r).mul_add(tech_row_step, p_base_y);
                let vx = f32::from(c).mul_add(tech_col_spacing, p_v_x);
                let lx = f32::from(c).mul_add(tech_col_spacing, p_l_x);
                match mw {
                    Some(w) => actors.push(act!(text: font("miso"): settext(val): align(1.0, 0.5): horizalign(right): xy(vx, y): maxwidth(w): zoom(tech_value_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0))),
                    None => actors.push(act!(text: font("miso"): settext(val): align(1.0, 0.5): horizalign(right): xy(vx, y): zoom(tech_value_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0))),
                }
                actors.push(act!(text: font("miso"): settext(lbl): align(0.0, 0.5): horizalign(left): xy(lx, y): zoom(tech_label_zoom): z(121): diffuse(1.0, 1.0, 1.0, 1.0)));
            }
        }
    }
}

