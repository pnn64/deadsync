use super::*;

pub(super) fn push_heart_rates(actors: &mut Vec<Actor>, state: &State) {
    if !is_wide() {
        return;
    }
    let is_versus = state.context.play_style.is_versus();
    let slots = [
        Some((
            if is_versus {
                profile_data::PlayerSide::P1
            } else {
                state.context.player_side
            },
            screen_center_y() + if is_versus { 23.0 } else { 111.0 },
        )),
        is_versus.then_some((profile_data::PlayerSide::P2, screen_center_y() + 111.0)),
    ];
    // Evaluation's panels span the central 610 pixels. Center the pulsing heart
    // and three-digit readout in the left gutter, below the upper breakdown.
    // At 0.8 zoom they extend about 12 pixels left and 51 pixels right of x.
    let panel_left = screen_center_x() - 305.0;
    let x = (panel_left * 0.5 - 20.0).max(12.0);
    for (side, y) in slots.into_iter().flatten() {
        let player_idx = profile_data::player_side_index(side);
        let reading = state.heart_rate_view.players[player_idx];
        if state.context.players[player_idx].joined && reading.configured && reading.connected {
            heart_rate::push(
                actors,
                reading,
                heart_rate::text(reading.bpm),
                state.screen_elapsed,
                x,
                y,
                0.8,
                121,
            );
        }
    }
}

/// Whether the visit is showing its ordinary result and graph selection.
pub fn overview_pane_selected(state: &State) -> bool {
    let mut populated = false;
    for score in state.score_info.iter().flatten() {
        populated = true;
        let side = profile_data::player_side_index(score.side);
        if !matches!(state.active_pane[side], EvalPane::Standard | EvalPane::FaPlus)
            || state.active_pane[side] != state.entry_pane[side]
            || state.active_graph[side]
                != eval_graph_default_for(score.show_fa_plus_pane, score.show_hard_ex_score)
        {
            return false;
        }
    }
    populated
        && (state.context.play_style.is_versus()
            || {
                let other = 1 - profile_data::player_side_index(state.context.player_side);
                state.active_pane[other] == state.entry_pane[other]
            })
}

/// # Panics
///
/// Panics if an internal state invariant is violated.
pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    let policy = &state.context.policy;
    let sl_header_alpha = eval_panes::eval_style_alpha(policy.transparent_panels, 1.0, 0.5);
    let sl_panel_alpha = eval_panes::eval_style_alpha(policy.transparent_panels, 1.0, 0.75);
    actors.reserve(20);

    // 1. Background
    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            alpha_mul: 1.0,
            visual_policy,
        },
    );

    // 2. Top Bar
    actors.push(screen_bar::build(ScreenBarParams {
        visual_policy,
        title: "EVALUATION",
        title_placement: ScreenBarTitlePlacement::Left,
        position: ScreenBarPosition::Top,
        transparent: false,
        fg_color: [1.0; 4],
        left_text: None,
        center_text: None,
        right_text: None,
        left_avatar: None,
        right_avatar: None,
    }));

    // Header timers (zmod parity): session timer + optional cumulative gameplay timer.
    actors.push(timers::build_session(
        &state.session_timer,
        policy.machine_font,
    ));
    if policy.show_gameplay_timer {
        actors.push(timers::build_gameplay(
            &state.gameplay_timer,
            policy.machine_font,
        ));
    }

    let play_style = state.context.play_style;
    let player_side = state.context.player_side;

    let Some((score_index, score_info)) = state
        .score_info
        .iter()
        .enumerate()
        .find_map(|(index, score)| score.as_ref().map(|score| (index, score)))
    else {
        let no_data_text = tr("Evaluation", "NoScoreDataAvailable");
        let no_data_font =
            machine_font_key_for_text(policy.machine_font, FontRole::Header, &no_data_text);
        actors.push(act!(text:
            font(no_data_font):
            settext(no_data_text):
            align(0.5, 0.5): xy(screen_center_x(), screen_center_y()):
            zoom(0.8): horizalign(center):
            z(100)
        ));
        return;
    };
    let result_text = &state.result_text[score_index];

    push_heart_rates(actors, state);

    // --- Lower Stats Pane Background ---
    {
        let pane_height = 180.0;
        let pane_y_top = screen_center_y() + 34.0 - pane_height * 0.5;
        let pane_bg_color = deadlib_present::color::rgba_hex("#1E282F");

        let pane_x_left = screen_center_x() - 305.0;
        if play_style.is_versus() {
            let pane_w = 300.0;
            let pane_x_right = screen_center_x() + 5.0;
            for x in [pane_x_left, pane_x_right] {
                actors.push(act!(quad:
                    align(0.0, 0.0):
                    xy(x, pane_y_top):
                    zoomto(pane_w, pane_height):
                    diffuse(pane_bg_color[0], pane_bg_color[1], pane_bg_color[2], sl_panel_alpha):
                    z(100)
                ));
            }
        } else {
            let pane_w = 300.0_f32.mul_add(2.0, 10.0);
            actors.push(act!(quad:
                align(0.0, 0.0):
                xy(pane_x_left, pane_y_top):
                zoomto(pane_w, pane_height):
                diffuse(pane_bg_color[0], pane_bg_color[1], pane_bg_color[2], sl_panel_alpha):
                z(100)
            ));
        }
    }

    let cy = screen_center_y();

    // --- Title, Banner, and Song Features (Center Column) ---
    {
        // Both center-column frames are clock-free, so cache their built children and
        // emit `SharedFrame` (neutral tint/blend ⇒ identical compose to `Frame`),
        // cloning the cached `Arc` on subsequent frames instead of rebuilding the
        // leaf actors. Immutable song text is already compiled with the result.
        let chrome_key = ChromeCacheKey {
            active_color_index: state.active_color_index,
            translated_titles: policy.translated_titles,
            header_alpha_bits: sl_header_alpha.to_bits(),
        };

        // --- TitleAndBanner Group ---
        let title_hit = {
            let slot = state.chrome_cache.borrow();
            slot.as_ref().is_some_and(|(k, _)| *k == chrome_key)
        };
        let title_children: Arc<[Actor]> = if title_hit {
            Arc::clone(&state.chrome_cache.borrow().as_ref().unwrap().1)
        } else {
            let banner_key = result_text
                .banner_key
                .as_ref()
                .map(Arc::clone)
                .unwrap_or_else(|| {
                    Arc::from(
                        BANNER_FALLBACK_KEYS[state.active_color_index.rem_euclid(12) as usize],
                    )
                });
            let children: Arc<[Actor]> = Arc::from(vec![
                shared_banner::sprite(banner_key, 0.0, 66.0, 418.0, 164.0, 0.7, 0),
                act!(quad: align(0.5, 0.5): xy(0.0, 0.0): setsize(418.0, 25.0): zoom(0.7): diffuse(0.117, 0.157, 0.184, sl_header_alpha): z(1)),
                act!(text: font("miso"): settext(Arc::clone(result_text.full_title(policy.translated_titles))): align(0.5, 0.5): xy(0.0, 0.0): maxwidth(418.0 * 0.7): z(2)),
            ]);
            *state.chrome_cache.borrow_mut() = Some((chrome_key, Arc::clone(&children)));
            children
        };
        actors.push(Actor::SharedFrame {
            align: [0.5, 0.5],
            offset: [screen_center_x(), 46.0],
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            z: 50,
            background: None,
            children: title_children,
            tint: [1.0; 4],
            blend: None,
        });

        // --- SongFeatures Group ---
        let sf_hit = {
            let slot = state.song_features_cache.borrow();
            slot.as_ref().is_some_and(|(k, _)| *k == chrome_key)
        };
        let song_features_children: Arc<[Actor]> = if sf_hit {
            Arc::clone(&state.song_features_cache.borrow().as_ref().unwrap().1)
        } else {
            let (bpm_lo, bpm_hi) = score_info
                .song
                .chart_display_bpm_range(Some(&score_info.chart))
                .unwrap_or((score_info.song.min_bpm, score_info.song.max_bpm));
            let bpm_text = if matches!(
                score_info.chart.display_bpm,
                Some(deadsync_chart::ChartDisplayBpm::Random)
            ) {
                Arc::<str>::from("??? bpm")
            } else {
                cached_bpm_text(bpm_lo, bpm_hi, score_info.music_rate)
            };

            let length_text = {
                // Simply Love uses Song:MusicLengthSeconds() divided by MusicRate
                // for this display, not the chart's last note time.
                let base_seconds = if score_info.song.music_length_seconds.is_finite()
                    && score_info.song.music_length_seconds > 0.0
                {
                    score_info.song.music_length_seconds
                } else {
                    score_info.song.total_length_seconds.max(0) as f32
                };
                let rate = if score_info.music_rate.is_finite() && score_info.music_rate > 0.0 {
                    score_info.music_rate
                } else {
                    1.0
                };
                let adjusted = base_seconds / rate;
                let seconds = adjusted.round() as i32;
                if seconds < 0 {
                    Arc::<str>::from("")
                } else {
                    cached_song_length_text(seconds)
                }
            };

            let children: Arc<[Actor]> = Arc::from(vec![
                act!(quad: align(0.5, 0.5): xy(0.0, 0.0): setsize(418.0, 16.0): zoom(0.7): diffuse(0.117, 0.157, 0.184, sl_header_alpha): z(0) ),
                act!(text: font("miso"): settext(Arc::clone(&result_text.artist)): align(0.0, 0.5): xy(-145.0, 0.0): zoom(0.6): maxwidth(418.0 / 3.5): z(1) ),
                act!(text: font("miso"): settext(bpm_text): align(0.5, 0.5): xy(0.0, 0.0): zoom(0.6): maxwidth(418.0 / 0.875): z(1) ),
                act!(text: font("miso"): settext(length_text): align(1.0, 0.5): xy(145.0, 0.0): zoom(0.6): z(1) ),
            ]);
            *state.song_features_cache.borrow_mut() = Some((chrome_key, Arc::clone(&children)));
            children
        };
        actors.push(Actor::SharedFrame {
            align: [0.5, 0.5],
            offset: [screen_center_x(), 175.0],
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            z: 50,
            background: None,
            children: song_features_children,
            tint: [1.0; 4],
            blend: None,
        });
    }

    // --- Upper Content (Simply Love PerPlayer/Upper) ---
    {
        let style_label = match play_style {
            profile_data::PlayStyle::Double => "Double",
            // Simply Love's StepsType names for the partner styles.
            profile_data::PlayStyle::Couple => "Half Couples",
            profile_data::PlayStyle::Routine => "Couples",
            profile_data::PlayStyle::PumpCouple => "Couple",
            profile_data::PlayStyle::PumpRoutine => "Co-Op",
            profile_data::PlayStyle::Single | profile_data::PlayStyle::Versus => "Single",
            profile_data::PlayStyle::PumpDouble => "Pump Double",
            profile_data::PlayStyle::PumpSingle | profile_data::PlayStyle::PumpVersus => {
                "Pump Single"
            }
        };

        let upper_single = [(0, player_side)];
        let upper_vs = [
            (0, profile_data::PlayerSide::P1),
            (1, profile_data::PlayerSide::P2),
        ];
        let upper_players: &[(usize, profile_data::PlayerSide)] = if play_style.is_versus() {
            &upper_vs
        } else {
            &upper_single
        };

        for &(player_idx, side) in upper_players {
            let Some(si) = state.score_info.get(player_idx).and_then(|s| s.as_ref()) else {
                continue;
            };
            let upper_origin_x = match side {
                profile_data::PlayerSide::P1 => screen_center_x() - 155.0,
                profile_data::PlayerSide::P2 => screen_center_x() + 155.0,
            };
            let dir = if side == profile_data::PlayerSide::P1 {
                -1.0
            } else {
                1.0
            };

            // Record Texts (Simply Love PerPlayer/Upper/RecordTexts.lua)
            let has_recordable_score =
                si.score_valid && !si.disqualified && si.score_percent >= 0.01;
            let machine_record_rank = if has_recordable_score {
                si.machine_record_highlight_rank.filter(|rank| *rank > 0)
            } else {
                None
            };
            let personal_record_rank = if has_recordable_score {
                si.personal_record_highlight_rank.filter(|rank| *rank > 0)
            } else {
                None
            };
            if machine_record_rank.is_some() || personal_record_rank.is_some() {
                let record_color = eval_player_color_rgba(side, state.active_color_index);
                // Simply Love/zmod:
                // RecordTexts frame @ x(-45|95), y(54), zoom(0.225)
                // MachineRecord child @ xy(-110,-18), PersonalRecord @ xy(-110,24)
                // Final world pos = frame + child * frame_zoom.
                let record_frame_x = if side == profile_data::PlayerSide::P1 {
                    upper_origin_x - 45.0
                } else {
                    upper_origin_x + 95.0
                };
                let record_frame_y = 54.0_f32;
                let record_frame_zoom = 0.225_f32;
                let record_x = 110.0f32.mul_add(-record_frame_zoom, record_frame_x);

                if let Some(rank) = machine_record_rank {
                    let mr_text = cached_record_text(true, rank);
                    let mr_font =
                        machine_font_key_for_text(policy.machine_font, FontRole::Header, &mr_text);
                    actors.push(act!(text: font(mr_font):
                        settext(mr_text):
                        align(0.5, 0.5):
                        xy(record_x, 18.0f32.mul_add(-record_frame_zoom, record_frame_y)):
                        zoom(record_frame_zoom): z(101):
                        diffuse(record_color[0], record_color[1], record_color[2], 1.0)
                    ));
                }

                if let Some(rank) = personal_record_rank {
                    let pr_text = cached_record_text(false, rank);
                    let pr_font =
                        machine_font_key_for_text(policy.machine_font, FontRole::Header, &pr_text);
                    actors.push(act!(text: font(pr_font):
                        settext(pr_text):
                        align(0.5, 0.5):
                        xy(record_x, 24.0f32.mul_add(record_frame_zoom, record_frame_y)):
                        zoom(record_frame_zoom): z(101):
                        diffuse(record_color[0], record_color[1], record_color[2], 1.0)
                    ));
                }
            }

            // Letter Grade (Routine shows the shared stats' grade)
            eval_grades::push_actors(
                actors,
                state.routine_shared_grade.unwrap_or(si.grade),
                eval_grades::EvalGradeParams {
                    x: 70.0f32.mul_add(dir, upper_origin_x),
                    y: cy - 134.0,
                    z: 101,
                    zoom: 0.4,
                    elapsed: state.session_elapsed,
                    taunt: eval_grades::grade_star_taunt_from_counts(si.judgment_counts),
                    easter_eggs: policy.machine_easter_eggs,
                },
            );

            // Difficulty Text and Meter Block
            {
                let difficulty_color = color::difficulty_rgba_with_scheme(
                    &si.chart.difficulty,
                    state.active_color_index,
                    policy.difficulty_color_scheme,
                );
                if policy.zmod_rating_box_text {
                    let difficulty_display_name = color::difficulty_display_name_for_song(
                        &si.chart.difficulty,
                        &si.song.title,
                        true,
                    );
                    let box_x = 129.5f32.mul_add(dir, upper_origin_x);
                    actors.push(act!(quad:
                        align(0.5, 0.5):
                        xy(box_x, cy - 76.0):
                        zoomto(40.0, 40.0):
                        z(101):
                        diffuse(difficulty_color[0], difficulty_color[1], difficulty_color[2], 1.0)
                    ));
                    actors.push(act!(text:
                        font(machine_font_key(policy.machine_font, FontRole::Bold)):
                        settext(Arc::clone(&state.result_text[player_idx].meter)):
                        align(0.5, 0.5):
                        xy(box_x, cy - 76.0):
                        zoom(0.55):
                        z(102):
                        diffuse(0.0, 0.0, 0.0, 1.0)
                    ));
                    actors.push(act!(text:
                        font("miso"):
                        settext(style_label):
                        align(0.5, 0.5):
                        xy(box_x, cy - 92.0):
                        zoom(0.5):
                        z(102):
                        diffuse(0.0, 0.0, 0.0, 1.0)
                    ));
                    actors.push(act!(text:
                        font("miso"):
                        settext(difficulty_display_name):
                        align(0.5, 0.5):
                        xy(box_x, cy - 61.0):
                        zoom(0.5):
                        z(102):
                        diffuse(0.0, 0.0, 0.0, 1.0)
                    ));
                } else {
                    let difficulty_display_name =
                        color::difficulty_display_name(&si.chart.difficulty, false);
                    let difficulty_text =
                        cached_difficulty_text(style_label, difficulty_display_name);
                    let text_x = 115.0f32.mul_add(dir, upper_origin_x);
                    let box_x = 134.5f32.mul_add(dir, upper_origin_x);
                    let align_x = if side == profile_data::PlayerSide::P1 {
                        0.0
                    } else {
                        1.0
                    };

                    if side == profile_data::PlayerSide::P1 {
                        actors.push(act!(text: font("miso"): settext(difficulty_text):
                            align(align_x, 0.5): xy(text_x, cy - 65.0): zoom(0.7): z(101):
                            diffuse(1.0, 1.0, 1.0, 1.0)
                        ));
                    } else {
                        actors.push(act!(text: font("miso"): settext(difficulty_text):
                            align(align_x, 0.5): xy(text_x, cy - 65.0): zoom(0.7): z(101):
                            diffuse(1.0, 1.0, 1.0, 1.0): horizalign(right)
                        ));
                    }

                    actors.push(act!(quad:
                        align(0.5, 0.5):
                        xy(box_x, cy - 71.0):
                        zoomto(30.0, 30.0):
                        z(101):
                        diffuse(difficulty_color[0], difficulty_color[1], difficulty_color[2], 1.0)
                    ));
                    actors.push(act!(text:
                        font(machine_font_key(policy.machine_font, FontRole::Bold)):
                        settext(Arc::clone(&state.result_text[player_idx].meter)):
                        align(0.5, 0.5):
                        xy(box_x, cy - 71.0):
                        zoom(0.4):
                        z(102):
                        diffuse(0.0, 0.0, 0.0, 1.0)
                    ));
                }
            }

            // "Nice" easter egg graphic (Simply Love PerPlayer/Upper/nice.lua):
            // when enabled and a `69` shows up anywhere notable in the score,
            // draw nice.png just below the letter grade, matching SL's placement
            // (x = grade x, y = cy - 94, zoom 0.4).
            if policy.machine_nice_sound && state.nice_scores[player_idx] {
                actors.push(act!(sprite("nice.png"):
                    align(0.5, 0.5):
                    xy(70.0f32.mul_add(dir, upper_origin_x), cy - 94.0):
                    zoom(0.4):
                    z(101)
                ));
            }

            let step_artist = &state.step_artist_text[player_idx];

            if policy.zmod_rating_box_text {
                let step_artist_text = &step_artist.joined;
                if !step_artist_text.is_empty() {
                    let line_count = step_artist.len().max(1);
                    let zmod_diff_box_x = 129.5f32.mul_add(dir, upper_origin_x);
                    let x = 21.5f32.mul_add(-dir, zmod_diff_box_x);
                    // DeadSync's bottom-aligned text block does not include
                    // StepMania's trailing BitmapText height, so Arrow Cloud's
                    // raw cy-42/cy-43 anchor must be compensated here.
                    let y_base = if line_count > 2 { cy - 58.0 } else { cy - 59.0 };
                    let align_x = if side == profile_data::PlayerSide::P1 {
                        0.0
                    } else {
                        1.0
                    };
                    let (text_zoom, y_nudge, bg_w, text_h_px) = asset_manager
                        .with_fonts(|all_fonts| {
                            asset_manager.with_font("miso", |miso_font| {
                                let mut max_w = 0.0_f32;
                                for line in step_artist_text.lines() {
                                    let line_w = font::measure_line_width_logical(
                                        miso_font, line, all_fonts,
                                    ) as f32;
                                    if line_w > max_w {
                                        max_w = line_w;
                                    }
                                }

                                let line_spacing = miso_font.line_spacing.max(1) as f32;
                                let text_h = line_spacing * line_count as f32;

                                let mut zoom = if line_count > 2 { 0.6_f32 } else { 0.7_f32 };
                                let mut nudge = 0.0_f32;
                                while max_w * zoom > 120.0 && zoom > 0.45 {
                                    zoom -= 0.05;
                                    nudge -= 1.0;
                                }
                                let bg_w = (max_w + 20.0).max(10.0) * zoom;
                                let text_h_px = text_h * zoom;
                                (zoom, nudge, bg_w, text_h_px)
                            })
                        })
                        .unwrap_or((0.7, 0.0, 24.0, 8.0));
                    let y = y_base + y_nudge;

                    let bg_x = 19.5f32.mul_add(-dir, zmod_diff_box_x);
                    let bg_y = cy - 56.0;
                    let bg_h = (bg_y - y + text_h_px - 3.0).max(1.0);
                    let (fadeleft, faderight) = if side == profile_data::PlayerSide::P1 {
                        (0.0, 0.1)
                    } else {
                        (0.1, 0.0)
                    };
                    actors.push(act!(quad:
                        align(align_x, 1.0): xy(bg_x, bg_y):
                        zoomto(bg_w, bg_h):
                        diffuse(0.0, 0.0, 0.0, 0.7):
                        fadeleft(fadeleft): faderight(faderight):
                        z(102)
                    ));

                    if side == profile_data::PlayerSide::P1 {
                        actors.push(
                            act!(text: font("miso"): settext(Arc::clone(step_artist_text)):
                                align(align_x, 1.0): xy(x, y): zoom(text_zoom): z(103):
                                diffuse(1.0, 1.0, 1.0, 1.0)
                            ),
                        );
                    } else {
                        actors.push(
                            act!(text: font("miso"): settext(Arc::clone(step_artist_text)):
                                align(align_x, 1.0): xy(x, y): zoom(text_zoom): z(103):
                                diffuse(1.0, 1.0, 1.0, 1.0): horizalign(right)
                            ),
                        );
                    }
                }
            } else if let Some(step_artist_text) = step_artist.cycled(state.screen_elapsed) {
                if !step_artist_text.is_empty() {
                    let x = 115.0f32.mul_add(dir, upper_origin_x);
                    let align_x = if side == profile_data::PlayerSide::P1 {
                        0.0
                    } else {
                        1.0
                    };
                    if side == profile_data::PlayerSide::P1 {
                        actors.push(
                            act!(text: font("miso"): settext(Arc::clone(step_artist_text)):
                                align(align_x, 0.5): xy(x, cy - 81.0): zoom(0.7): z(101):
                                diffuse(1.0, 1.0, 1.0, 1.0)
                            ),
                        );
                    } else {
                        actors.push(
                            act!(text: font("miso"): settext(Arc::clone(step_artist_text)):
                                align(align_x, 0.5): xy(x, cy - 81.0): zoom(0.7): z(101):
                                diffuse(1.0, 1.0, 1.0, 1.0): horizalign(right)
                            ),
                        );
                    }
                }
            }

            // Breakdown Text (under grade). Arrow Cloud leaves this empty in
            // course mode; the course breakdown is the lower graph instead.
            if !si.is_course_summary() {
                let breakdown_x = if policy.zmod_rating_box_text {
                    148.0f32.mul_add(dir, upper_origin_x)
                } else {
                    150.0f32.mul_add(dir, upper_origin_x)
                };
                let breakdown_width = if policy.zmod_rating_box_text {
                    let banner_half_w = 418.0 * 0.7 * 0.5;
                    let banner_edge_x = screen_center_x() + banner_half_w * dir;
                    (breakdown_x - banner_edge_x).mul_add(dir, -5.0).max(24.0)
                } else {
                    155.0
                };
                let breakdown_text = {
                    let chart = &si.chart;
                    let (detailed, partial, simple) = match policy.breakdown_style {
                        deadsync_config::theme::BreakdownStyle::Sn => (
                            &chart.sn_detailed_breakdown,
                            &chart.sn_partial_breakdown,
                            &chart.sn_simple_breakdown,
                        ),
                        deadsync_config::theme::BreakdownStyle::Sl => (
                            &chart.detailed_breakdown,
                            &chart.partial_breakdown,
                            &chart.simple_breakdown,
                        ),
                    };
                    asset_manager
                        .with_fonts(|all_fonts| {
                            asset_manager.with_font("miso", |miso_font| -> Option<Arc<str>> {
                                let width_constraint = breakdown_width;
                                let text_zoom = 0.7;
                                let max_allowed_logical_width = width_constraint / text_zoom;

                                let fits = |text: &str| {
                                    let logical_width = font::measure_line_width_logical(
                                        miso_font, text, all_fonts,
                                    )
                                        as f32;
                                    logical_width <= max_allowed_logical_width
                                };

                                if fits(detailed) {
                                    Some(cached_str_ref(detailed))
                                } else if fits(partial) {
                                    Some(cached_str_ref(partial))
                                } else if fits(simple) {
                                    Some(cached_str_ref(simple))
                                } else {
                                    Some(cached_total_label_text(chart.total_streams))
                                }
                            })
                        })
                        .flatten()
                        .unwrap_or_else(|| cached_str_ref(simple))
                };

                if !breakdown_text.trim().is_empty() {
                    let x = breakdown_x;
                    let y = if policy.zmod_rating_box_text {
                        cy - 97.0
                    } else {
                        cy - 95.0
                    };
                    let align_x = if side == profile_data::PlayerSide::P1 {
                        0.0
                    } else {
                        1.0
                    };
                    let align_y = if policy.zmod_rating_box_text {
                        1.0
                    } else {
                        0.5
                    };
                    if policy.zmod_rating_box_text {
                        let (bg_w, bg_h) = asset_manager
                            .with_fonts(|all_fonts| {
                                asset_manager.with_font("miso", |miso_font| {
                                    let text_w = font::measure_line_width_logical(
                                        miso_font,
                                        &breakdown_text,
                                        all_fonts,
                                    ) as f32;
                                    let line_h = miso_font.height.max(1) as f32;
                                    let bg_w = (text_w * 0.7 + 7.0).min(breakdown_width).max(7.0);
                                    let bg_h = (line_h + 4.0).max(4.0) * 0.7;
                                    (bg_w, bg_h)
                                })
                            })
                            .unwrap_or((breakdown_width, 14.0));
                        let bg_x = 150.0f32.mul_add(dir, upper_origin_x);
                        let bg_y = cy - 95.5;
                        let (fadeleft, faderight) = if side == profile_data::PlayerSide::P1 {
                            (0.0, 0.1)
                        } else {
                            (0.1, 0.0)
                        };
                        actors.push(act!(quad:
                            align(align_x, 1.0): xy(bg_x, bg_y):
                            zoomto(bg_w, bg_h):
                            diffuse(0.0, 0.0, 0.0, 0.7):
                            fadeleft(fadeleft): faderight(faderight):
                            z(102)
                        ));
                    }
                    let text_z = if policy.zmod_rating_box_text {
                        103
                    } else {
                        101
                    };
                    if side == profile_data::PlayerSide::P1 {
                        actors.push(act!(text: font("miso"): settext(breakdown_text):
                            align(align_x, align_y): xy(x, y): zoom(0.7):
                            maxwidth(breakdown_width): horizalign(left): z(text_z):
                            diffuse(1.0, 1.0, 1.0, 1.0)
                        ));
                    } else {
                        actors.push(act!(text: font("miso"): settext(breakdown_text):
                            align(align_x, align_y): xy(x, y): zoom(0.7):
                            maxwidth(breakdown_width): horizalign(right): z(text_z):
                            diffuse(1.0, 1.0, 1.0, 1.0)
                        ));
                    }
                }
            }
        }
    }

    if !state.event_overlay_visible {
        let progress_single = [(0, player_side)];
        let progress_vs = [
            (0, profile_data::PlayerSide::P1),
            (1, profile_data::PlayerSide::P2),
        ];
        let progress_players: &[(usize, profile_data::PlayerSide)] = if play_style.is_versus() {
            &progress_vs
        } else {
            &progress_single
        };
        for &(player_idx, side) in progress_players {
            let progress = state.event_progress[player_idx].as_slice();
            if progress.is_empty() {
                continue;
            }
            eval_panes::push_cached_event_progress_boxes(
                actors,
                &mut state.event_actor_cache.borrow_mut(),
                player_idx,
                state.event_progress_revision[player_idx],
                asset_manager,
                side,
                !play_style.is_versus(),
                progress,
            );
        }
    }

    // --- Panes (Simply Love ScreenEvaluation common/Panes) ---
    {
        let double_expanded_controller = if play_style.is_double() {
            state
                .active_pane
                .iter()
                .position(|&pane| pane == EvalPane::Column)
        } else {
            None
        };

        for controller in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
            let controller_idx = profile_data::player_side_index(controller);
            if double_expanded_controller.is_some_and(|idx| idx != controller_idx) {
                continue;
            }
            let player_idx = profile_data::runtime_player_index(play_style, controller);
            let Some(si) = state.score_info.get(player_idx).and_then(|s| s.as_ref()) else {
                continue;
            };
            let timing_text = state.timing_pane_text[player_idx]
                .as_ref()
                .expect("score players have retained timing pane text");
            let pane = if ENABLE_GS_QR_PANE {
                state.active_pane[controller_idx]
            } else if state.active_pane[controller_idx] == EvalPane::QrCode {
                EvalPane::MachineRecords
            } else {
                state.active_pane[controller_idx]
            };

            if pane != EvalPane::Golf
                && let Some(text) = state.percentage_text[player_idx].as_ref()
            {
                eval_panes::push_pane_percentage_display_with_palette(
                    actors,
                    si,
                    text,
                    pane,
                    controller,
                    policy.transparent_panels,
                    policy.machine_font,
                    state.context.players[player_idx].judgment_palette,
                );
            }

            if pane == EvalPane::Golf {
                push_golf_results(actors, si, controller, policy.machine_font);
                continue;
            }
            match pane {
                EvalPane::Golf => unreachable!("golf pane rendered above"),
                EvalPane::Timing => eval_panes::push_timing_pane_with_palette(
                    actors,
                    si,
                    timing_text,
                    state.timing_hist_mesh[player_idx].as_ref(),
                    controller,
                    eval_graphs::TimingHistogramScale::Itg,
                    policy.transparent_panels,
                    policy.machine_font,
                    state.context.players[player_idx].judgment_palette,
                ),
                EvalPane::TimingEx => eval_panes::push_timing_pane_with_palette(
                    actors,
                    si,
                    timing_text,
                    state.timing_hist_mesh_ex[player_idx].as_ref(),
                    controller,
                    eval_graphs::TimingHistogramScale::Ex,
                    policy.transparent_panels,
                    policy.machine_font,
                    state.context.players[player_idx].judgment_palette,
                ),
                EvalPane::TimingHardEx => {
                    eval_panes::push_timing_pane_with_palette(
                        actors,
                        si,
                        timing_text,
                        state.timing_hist_mesh_hard_ex[player_idx].as_ref(),
                        controller,
                        eval_graphs::TimingHistogramScale::HardEx,
                        policy.transparent_panels,
                        policy.machine_font,
                        state.context.players[player_idx].judgment_palette,
                    );
                }
                EvalPane::TimingArrows => {
                    if let Some(text) = state.timing_arrows_text[player_idx].as_ref() {
                        eval_panes::push_timing_arrows_pane(
                            actors,
                            si.noteskin.as_deref().or(state.course_noteskins[player_idx].as_deref()),
                            text,
                            controller,
                            state.screen_elapsed,
                            policy.machine_font,
                        );
                    }
                }
                EvalPane::QrCode => {
                    if let Some(presentation) = state.qr_presentation[player_idx].as_ref() {
                        eval_panes::push_gs_qr_pane(
                            actors,
                            presentation,
                            controller,
                            policy.machine_font,
                        );
                    }
                }
                EvalPane::GrooveStats => eval_panes::push_gs_records_pane(
                    actors,
                    controller,
                    &state.online_records[player_idx],
                ),
                EvalPane::GrooveStatsEx => eval_panes::push_gs_ex_records_pane(
                    actors,
                    controller,
                    &state.online_records[player_idx],
                ),
                EvalPane::Srpg => eval_panes::push_srpg_records_pane(
                    actors,
                    controller,
                    &state.online_records[player_idx],
                ),
                EvalPane::Itl => eval_panes::push_itl_records_pane(
                    actors,
                    controller,
                    &state.online_records[player_idx],
                ),
                EvalPane::ArrowCloud => eval_panes::push_arrowcloud_records_pane(
                    actors,
                    controller,
                    &state.online_records[player_idx],
                ),
                EvalPane::MachineRecords => {
                    if let Some(text) = state.machine_records_text[player_idx].as_ref() {
                        eval_panes::push_machine_records_pane(
                            actors,
                            text,
                            controller,
                            state.active_color_index,
                        );
                    }
                }
                EvalPane::Column => {
                    let pane3_player_side = if play_style.is_versus() {
                        controller
                    } else {
                        player_side
                    };
                    if let Some(presentation) = state.column_presentation[player_idx].as_ref() {
                        eval_panes::push_cached_column_judgments_pane_with_palette(
                            actors,
                            presentation,
                            si,
                            controller,
                            pane3_player_side,
                            asset_manager,
                            state.screen_elapsed,
                            state.active_graph[controller_idx] == EvalGraphPane::Arrow,
                            state.context.players[player_idx].judgment_palette,
                        );
                    }
                }
                EvalPane::Standard | EvalPane::FaPlus | EvalPane::HardEx => {
                    let Some(presentation) = state.stats_presentation[player_idx].as_ref() else {
                        continue;
                    };
                    eval_panes::push_stats_pane_with_palette(
                        actors,
                        presentation,
                        pane,
                        controller,
                        asset_manager,
                        state.screen_elapsed,
                        policy.machine_font,
                        state.context.players[player_idx].judgment_palette,
                    );
                }
                EvalPane::TestInput => {
                    let game = if play_style.is_pump() {
                        GameFlag::Pump
                    } else {
                        GameFlag::Dance
                    };
                    // Centered, uniformly scaled TestInput panel (text on left, pad on right).
                    let pane_ox = crate::screens::components::evaluation::test_input_pane_origin_x(
                        controller,
                    );
                    let panel_scale = 1.0_f32;
                    let (panel_w, panel_h) = test_input::evaluation_panel_size();
                    let panel_w_scaled = panel_w * panel_scale;
                    let panel_h_scaled = panel_h * panel_scale;

                    // Center the panel horizontally in the per-controller pane,
                    // and vertically around screen_center_y + 50 (matches the other panes' visible area).
                    let panel_center_x = pane_ox;
                    let panel_center_y = screen_center_y() + 50.0;
                    let anchor_x = panel_w_scaled.mul_add(-0.5, panel_center_x);
                    let anchor_y = panel_h_scaled.mul_add(-0.5, panel_center_y);

                    let title_font = machine_font_key(policy.machine_font, FontRole::Normal);
                    let body_font = machine_font_key(policy.machine_font, FontRole::Normal);
                    let title = tr("Evaluation", "TestInputTitle");
                    let instructions = tr("Evaluation", "TestInputInstructions");

                    if play_style.is_double() {
                        let pad_scale = 0.75_f32 * panel_scale;
                        let pad_half = test_input::evaluation_pad_half_width(pad_scale);
                        let gap = pad_half + 6.0;
                        test_input::push_evaluation_pad(
                            actors,
                            &state.test_input_state,
                            game,
                            test_input::PlayerSlot::P1,
                            pane_ox - gap,
                            panel_center_y,
                            pad_scale,
                        );
                        test_input::push_evaluation_pad(
                            actors,
                            &state.test_input_state,
                            game,
                            test_input::PlayerSlot::P2,
                            pane_ox + gap,
                            panel_center_y,
                            pad_scale,
                        );
                    } else {
                        let slot = match controller {
                            profile_data::PlayerSide::P1 => test_input::PlayerSlot::P1,
                            profile_data::PlayerSide::P2 => test_input::PlayerSlot::P2,
                        };
                        test_input::push_evaluation_panel(
                            actors,
                            &state.test_input_state,
                            game,
                            slot,
                            anchor_x,
                            anchor_y,
                            panel_scale,
                            title_font,
                            title,
                            body_font,
                            instructions,
                        );
                    }
                }
            }
        }
    }

    // --- Player Modifiers Bar (Simply Love PerPlayer/Lower/PlayerModifiers) ---
    {
        let graph_width = if play_style.is_versus() { 300.0 } else { 610.0 };

        if play_style.is_versus() {
            for (player_idx, center_x) in [
                (0, screen_center_x() - 155.0),
                (1, screen_center_x() + 155.0),
            ] {
                if let Some(presentation) = state.modifiers_presentation[player_idx].as_ref() {
                    eval_panes::push_cached_modifiers_pane(
                        actors,
                        presentation,
                        center_x,
                        graph_width,
                        policy.transparent_panels,
                    );
                }
            }
        } else if let Some(presentation) = state.modifiers_presentation[0].as_ref() {
            eval_panes::push_cached_modifiers_pane(
                actors,
                presentation,
                screen_center_x(),
                graph_width,
                policy.transparent_panels,
            );
        }
    }

    // --- Graphs (density + scatter + life) ---
    {
        let graph_width = if play_style.is_versus() { 300.0 } else { 610.0 };
        let graph_height = 64.0_f32;
        let frame_center_y = screen_center_y() + 124.0;

        let cx = screen_center_x();
        let graph_single = [(0, cx)];
        let graph_vs = [(0, cx - 155.0), (1, cx + 155.0)];
        let graph_players: &[(usize, f32)] = if play_style.is_versus() {
            &graph_vs
        } else {
            &graph_single
        };

        for &(player_idx, frame_center_x) in graph_players {
            let Some(si) = state.score_info.get(player_idx).and_then(|s| s.as_ref()) else {
                continue;
            };

            let graph_controller_idx = if play_style.is_versus() {
                player_idx
            } else if player_side == profile_data::PlayerSide::P1 {
                0
            } else {
                1
            };
            let graph_mode = state.active_graph[graph_controller_idx];
            let shade = policy.shade_scatterplot_judgments;
            let graph_key = GraphCacheKey {
                graph: graph_mode,
                versus: play_style.is_versus(),
                shade,
                panel_alpha_bits: sl_panel_alpha.to_bits(),
                tex_key_hash: fnv1a_str(&state.density_graph_texture_key),
            };
            let cache_hit = {
                let slot = state.graph_cache[player_idx].borrow();
                slot.as_ref().is_some_and(|(k, _, _)| *k == graph_key)
            };
            // Only static graph actors belong in this cache. Materialized tweens
            // would otherwise remain frozen at their initial, transparent state.
            let (graph_children, barely_x) = if cache_hit {
                let cache = state.graph_cache[player_idx].borrow();
                let (_, children, barely_x) = cache.as_ref().expect("graph cache hit");
                (Arc::clone(children), *barely_x)
            } else {
                let record_start = eval_life_record_start(si);
                let barely_x = barely_marker_sample(
                    &si.life_history,
                    record_start,
                    si.graph_last_second,
                    si.grade == score_data::Grade::Failed || si.fail_time.is_some(),
                )
                .and_then(|sample| {
                    let (_, left, step) = graph_display_life_layout(
                        record_start,
                        eval_life_graph_first(si),
                        si.graph_last_second,
                        graph_width,
                    )?;
                    Some((sample as f32).mul_add(step, left))
                });
                let density_mesh = state.density_graph_mesh[player_idx].as_ref();
                let scatter_mesh = match graph_mode {
                    EvalGraphPane::Itg => state.scatter_mesh_itg[player_idx].as_ref(),
                    EvalGraphPane::Ex => state.scatter_mesh_ex[player_idx].as_ref(),
                    EvalGraphPane::HardEx => state.scatter_mesh_hard_ex[player_idx].as_ref(),
                    EvalGraphPane::Arrow => state.scatter_mesh_arrow[player_idx].as_ref(),
                    EvalGraphPane::Quant => state.scatter_mesh_quant[player_idx].as_ref(),
                    EvalGraphPane::FootParity => {
                        state.scatter_mesh_foot_parity[player_idx].as_ref()
                    }
                };
                let scatter_bg_mesh = if shade {
                    match graph_mode {
                        EvalGraphPane::Itg => state.scatter_bg_mesh_itg[player_idx].as_ref(),
                        EvalGraphPane::Ex => state.scatter_bg_mesh_ex[player_idx].as_ref(),
                        EvalGraphPane::HardEx => state.scatter_bg_mesh_hard_ex[player_idx].as_ref(),
                        EvalGraphPane::Arrow | EvalGraphPane::Quant | EvalGraphPane::FootParity => {
                            None
                        }
                    }
                } else {
                    None
                };
                let show_feet_overlay = graph_mode == EvalGraphPane::FootParity;

                let graph_children_vec: Vec<Actor> = vec![
                    act!(quad:
                        align(0.0, 0.0):
                        xy(0.0, 0.0):
                        setsize(graph_width, graph_height):
                        diffuse(16.0/255.0, 21.0/255.0, 25.0/255.0, sl_panel_alpha):
                        z(0)
                    ),
                    {
                        if let Some(mesh) = density_mesh
                            && !mesh.is_empty()
                        {
                            Actor::Mesh {
                                align: [0.0, 1.0],
                                offset: [0.0, graph_height],
                                size: [SizeSpec::Px(graph_width), SizeSpec::Px(graph_height)],
                                tint: [1.0; 4],
                                vertices: mesh.clone(),
                                vertex_color_encoding: Default::default(),
                                visible: true,
                                blend: BlendMode::Alpha,
                                z: 1,
                            }
                        } else if state.density_graph_texture_key != "__white" {
                            act!(sprite(state.density_graph_texture_key.clone()):
                                align(0.0, 1.0):
                                xy(0.0, graph_height):
                                setsize(graph_width, graph_height): z(1)
                            )
                        } else {
                            act!(sprite("__white"): visible(false))
                        }
                    },
                    Actor::Frame {
                        align: [0.0, 0.0],
                        offset: [0.0, 0.0],
                        size: [SizeSpec::Px(graph_width), SizeSpec::Px(graph_height)],
                        background: None,
                        z: 2,
                        children: course_graph_stripe_actors(
                            &si.course_graph_stages,
                            graph_width,
                            graph_height,
                            policy.transparent_panels,
                        ),
                    },
                    {
                        if let Some(mesh) = scatter_bg_mesh
                            && !mesh.is_empty()
                        {
                            Actor::Mesh {
                                align: [0.0, 0.0],
                                offset: [0.0, 0.0],
                                size: [SizeSpec::Px(graph_width), SizeSpec::Px(graph_height)],
                                tint: [1.0; 4],
                                vertices: mesh.clone(),
                                vertex_color_encoding: Default::default(),
                                visible: true,
                                blend: BlendMode::Alpha,
                                z: 2,
                            }
                        } else {
                            act!(sprite("__white"): visible(false))
                        }
                    },
                    act!(quad:
                        align(0.5, 0.5):
                        xy(graph_width / 2.0_f32, graph_height / 2.0_f32):
                        setsize(graph_width, 1.0):
                        diffusealpha(0.1):
                        z(2)
                    ),
                    {
                        if let Some(mesh) = scatter_mesh
                            && !mesh.is_empty()
                        {
                            Actor::Mesh {
                                align: [0.0, 0.0],
                                offset: [0.0, 0.0],
                                size: [SizeSpec::Px(graph_width), SizeSpec::Px(graph_height)],
                                tint: [1.0; 4],
                                vertices: mesh.clone(),
                                vertex_color_encoding: Default::default(),
                                visible: true,
                                blend: BlendMode::Alpha,
                                z: 3,
                            }
                        } else {
                            Actor::Frame {
                                align: [0.0, 0.0],
                                offset: [0.0, 0.0],
                                size: [SizeSpec::Px(graph_width), SizeSpec::Px(graph_height)],
                                background: None,
                                z: 3,
                                children: Vec::new(),
                            }
                        }
                    },
                    {
                        if show_feet_overlay {
                            act!(sprite("feet-diagram.png"):
                                align(0.5, 0.5):
                                xy(graph_width / 2.0_f32, graph_height / 2.0_f32):
                                zoom(0.45):
                                diffusealpha(0.2):
                                z(3)
                            )
                        } else {
                            act!(sprite("__white"): visible(false))
                        }
                    },
                    act!(text:
                        font("miso"):
                        settext(eval_graph_pane_label(graph_mode)):
                        align(0.0, 1.0):
                        xy(3.0, graph_height - 2.0):
                        zoom(0.5):
                        diffuse(1.0, 1.0, 1.0, 0.6):
                        z(6)
                    ),
                    {
                        let first = si.graph_first_second;
                        let last = si.graph_last_second.max(first + 0.001_f32);

                        let life_mesh = state.life_graph_mesh[player_idx].as_ref();
                        let child_capacity = usize::from(life_mesh.is_some())
                            + usize::from(si.fail_time.is_some()) * 4;
                        let mut life_children: Vec<Actor> = Vec::with_capacity(child_capacity);

                        if let Some(life_mesh) = life_mesh {
                            life_children.push(Actor::Mesh {
                                align: [0.0, 0.0],
                                offset: [0.0, 0.0],
                                size: [SizeSpec::Px(graph_width), SizeSpec::Px(graph_height)],
                                tint: [1.0; 4],
                                vertices: Arc::clone(life_mesh),
                                vertex_color_encoding: Default::default(),
                                visible: true,
                                blend: BlendMode::Alpha,
                                z: 4,
                            });
                        }

                        if let Some(fail_time) = si.fail_time {
                            let x = eval_graph_x(fail_time, first, last, graph_width);

                            life_children.push(act!(quad:
                                align(0.5, 0.0): xy(x, 0.0):
                                setsize(1.5, graph_height):
                                diffuse(1.0, 0.0, 0.0, 0.8):
                                z(5)
                            ));

                            let remaining = fail_seconds_remaining(
                                si.song.precise_last_second(),
                                fail_time,
                                si.music_rate,
                            );
                            let stream_progress = state.fail_stream_progress[player_idx];
                            let fail_label = cached_fail_label_text(remaining, stream_progress);
                            let label_lines = if stream_progress.is_some() { 2.0 } else { 1.0 };
                            // SL/zmod/Arrow Cloud Graphs.lua:
                            // width = text_width * 0.65, addx = max(width * 0.8, 10), parent zoom=1.25.
                            let fail_box_scale = 1.25_f32;
                            let (inner_w, outer_w, inner_h, outer_h, addx) = asset_manager
                                .with_fonts(|all_fonts| {
                                    asset_manager.with_font("miso", |miso_font| {
                                        let text_w = fail_label
                                            .lines()
                                            .map(|line| {
                                                font::measure_line_width_logical(
                                                    miso_font, line, all_fonts,
                                                )
                                            })
                                            .max()
                                            .unwrap_or(0)
                                            as f32;
                                        let base_w = (text_w * 0.65).max(1.0);
                                        let base_addx = (base_w * 0.8).max(10.0);
                                        (
                                            base_w * fail_box_scale,
                                            (base_w + 1.0) * fail_box_scale,
                                            10.0 * label_lines * fail_box_scale,
                                            10.0f32.mul_add(label_lines, 1.0) * fail_box_scale,
                                            base_addx * fail_box_scale,
                                        )
                                    })
                                })
                                .unwrap_or((
                                    30.0,
                                    31.25,
                                    10.0 * label_lines * fail_box_scale,
                                    10.0f32.mul_add(label_lines, 1.0) * fail_box_scale,
                                    12.5,
                                ));

                            // SL/zmod/Arrow Cloud place this at GraphHeight-10 (inside the graph),
                            // moving its two-line version up by one unscaled row.
                            let box_center_y = graph_height
                                - 10.0
                                - if stream_progress.is_some() {
                                    10.0 * fail_box_scale
                                } else {
                                    0.0
                                };
                            let box_center_x = x + addx;

                            life_children.push(act!(quad:
                                align(0.5, 0.5): xy(box_center_x, box_center_y):
                                setsize(outer_w, outer_h):
                                diffuse(1.0, 0.0, 0.0, 1.0):
                                z(6)
                            ));
                            life_children.push(act!(quad:
                                align(0.5, 0.5): xy(box_center_x, box_center_y):
                                setsize(inner_w, inner_h):
                                diffuse(0.0, 0.0, 0.0, 1.0):
                                z(7)
                            ));
                            life_children.push(build_fail_label_text(
                                fail_label,
                                box_center_x,
                                box_center_y,
                            ));
                        }

                        Actor::Frame {
                            align: [0.0, 0.0],
                            offset: [0.0, 0.0],
                            size: [SizeSpec::Px(graph_width), SizeSpec::Px(graph_height)],
                            background: None,
                            z: 4,
                            children: life_children,
                        }
                    },
                ];
                let arc: Arc<[Actor]> = Arc::from(graph_children_vec);
                *state.graph_cache[player_idx].borrow_mut() =
                    Some((graph_key, Arc::clone(&arc), barely_x));
                (arc, barely_x)
            };
            let graph_frame = Actor::SharedFrame {
                align: [0.5, 0.0],
                offset: [frame_center_x, frame_center_y],
                size: [SizeSpec::Px(graph_width), SizeSpec::Px(graph_height)],
                z: 101,
                background: None,
                children: graph_children,
                tint: [1.0; 4],
                blend: None,
            };
            actors.push(graph_frame);
            if let Some(x) = barely_x {
                actors.extend(build_barely_marker(
                    [
                        frame_center_x - graph_width / 2.0 + x,
                        frame_center_y + graph_height / 2.0,
                    ],
                    state.screen_elapsed,
                ));
            }
        }
    }

    // --- Disqualified text (Simply Love PerPlayer/Lower/Disqualified) ---
    {
        let label_y = screen_center_y() + 138.0;
        let label_zoom = 0.23_f32;
        let label_single = [(0, screen_center_x())];
        let label_vs = [
            (0, screen_center_x() - 155.0),
            (1, screen_center_x() + 155.0),
        ];
        let label_players: &[(usize, f32)] = if play_style.is_versus() {
            &label_vs
        } else {
            &label_single
        };

        for &(player_idx, center_x) in label_players {
            let Some(si) = state.score_info.get(player_idx).and_then(|s| s.as_ref()) else {
                continue;
            };
            if !si.disqualified {
                continue;
            }

            let dq_text = tr("Evaluation", "DisqualifiedFromRanking");
            let dq_font =
                machine_font_key_for_text(policy.machine_font, FontRole::Header, &dq_text);
            actors.push(act!(text:
                font(dq_font):
                settext(dq_text):
                align(0.5, 0.5):
                xy(center_x, label_y):
                zoom(label_zoom):
                z(103):
                diffuse(1.0, 1.0, 1.0, 0.7)
            ));
        }
    }

    push_submission_overlay(actors, state, asset_manager);

    // --- "DS" text and Pads (top right) ---
    {
        let ds_text_x = screen_width() - widescale(55.0, 62.0);
        let ds_text = "DS";
        let ds_font = machine_font_key_for_text(policy.machine_font, FontRole::Header, ds_text);
        actors.push(act!(text: font(ds_font): settext(ds_text): align(1.0, 0.5): xy(ds_text_x, 15.0): zoom(widescale(0.5, 0.6)): z(121): diffuse(1.0, 1.0, 1.0, 1.0) ));
        actors.extend(mode_pads::build(
            state.context.play_style,
            std::array::from_fn(|idx| state.context.players[idx].joined),
        ));
    }

    // 3. Bottom Bar
    let p1 = &state.context.players[0];
    let p2 = &state.context.players[1];
    let p1_avatar = p1
        .avatar_texture_key
        .as_deref()
        .map(|texture_key| AvatarParams { texture_key });
    let p2_avatar = p2
        .avatar_texture_key
        .as_deref()
        .map(|texture_key| AvatarParams { texture_key });

    // Only guest footers show this label.
    let insert_card =
        ((p1.joined && p1.guest) || (p2.joined && p2.guest)).then(|| tr("Common", "InsertCard"));

    let (p1_footer_text, p1_footer_avatar) = if p1.joined {
        if p1.guest {
            (insert_card.as_deref(), None)
        } else {
            (Some(p1.display_name.as_str()), p1_avatar)
        }
    } else {
        (None, None)
    };
    let (p2_footer_text, p2_footer_avatar) = if p2.joined {
        if p2.guest {
            (insert_card.as_deref(), None)
        } else {
            (Some(p2.display_name.as_str()), p2_avatar)
        }
    } else {
        (None, None)
    };

    let (footer_left, footer_right, left_avatar, right_avatar) = if play_style.is_versus() {
        (
            p1_footer_text,
            p2_footer_text,
            p1_footer_avatar,
            p2_footer_avatar,
        )
    } else {
        match player_side {
            profile_data::PlayerSide::P1 => (p1_footer_text, None, p1_footer_avatar, None),
            profile_data::PlayerSide::P2 => (None, p2_footer_text, None, p2_footer_avatar),
        }
    };
    actors.push(screen_bar::build_no_background(ScreenBarParams {
        visual_policy,
        title: "",
        title_placement: screen_bar::ScreenBarTitlePlacement::Center,
        position: screen_bar::ScreenBarPosition::Bottom,
        transparent: true,
        fg_color: [1.0; 4],
        left_text: footer_left,
        center_text: None,
        right_text: footer_right,
        left_avatar,
        right_avatar,
    }));

    actors.push(act!(text:
        font(machine_font_key(policy.machine_font, FontRole::Numbers)):
        settext(Arc::clone(state.footer_clock.text())):
        align(0.5, 1.0): // align bottom-center of text block
        xy(screen_center_x(), screen_height() - 14.0):
        zoom(0.18):
        horizalign(center):
        z(121) // a bit above the screen bar (z=120)
    ));

    push_visit_overlays(actors, state, asset_manager, true);
}

pub(super) fn push_submission_overlay(actors: &mut Vec<Actor>, state: &State, asset_manager: &dyn AssetView) {
    let play_style = state.context.play_style;
    // Auto-submit UI text (SL/zmod parity with AutoSubmitScore.lua):
    // top PB/WR banner plus bottom submit-status actors.
    // Common Normal/MachineFont Normal @ x(25%/75%), y(screen.h-15), zoom(0.8).
    // In SL/zmod, Common Normal.redir points to Miso/_miso light.
    // When both GrooveStats/BoogieStats and ArrowCloud resolve to submitted/failed,
    // collapse them into one summary line; keep stacked lines for pending/timeouts.
    {
        for side in [profile_data::PlayerSide::P1, profile_data::PlayerSide::P2] {
            if !state.context.players[profile_data::player_side_index(side)].joined {
                continue;
            }
            let player_idx = profile_data::runtime_player_index(play_style, side);
            if state.score_info[player_idx].is_none() {
                continue;
            }
            let presentation = &state.submit_text[player_idx];
            let layout_key = presentation.generation;
            let layout_hit = state.submit_layout_cache[player_idx]
                .borrow()
                .as_ref()
                .is_some_and(|(key, _)| *key == layout_key);
            if !layout_hit {
                let layout = build_submit_layout(asset_manager, presentation);
                *state.submit_layout_cache[player_idx].borrow_mut() = Some((layout_key, layout));
            }
            let layout_slot = state.submit_layout_cache[player_idx].borrow();
            let layout = &layout_slot.as_ref().expect("submit layout was populated").1;

            if let (Some(banner_text), Some(banner_font)) =
                (presentation.record_text.as_ref(), presentation.record_font)
            {
                let x = if side == profile_data::PlayerSide::P1 {
                    screen_center_x() - 225.0
                } else {
                    screen_center_x() + 225.0
                };
                actors.push(act!(sprite("GrooveStats.png"):
                    align(1.0, 0.5):
                    xy(layout.record_width.mul_add(-0.5, x), AUTO_SUBMIT_RECORD_TEXT_Y):
                    zoom(AUTO_SUBMIT_GS_ICON_ZOOM):
                    z(100)
                ));
                actors.push(act!(text:
                    font(banner_font):
                    settext(Arc::clone(banner_text)):
                    align(0.5, 0.5):
                    xy(x, AUTO_SUBMIT_RECORD_TEXT_Y):
                    zoom(AUTO_SUBMIT_RECORD_TEXT_ZOOM):
                    z(121):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    diffuseshift():
                    effectcolor1(1.0, 1.0, 1.0, 1.0):
                    effectcolor2(1.0, 1.0, 0.0, 1.0):
                    effectperiod(AUTO_SUBMIT_RECORD_TEXT_PERIOD)
                ));
            }
            if presentation.cells.is_empty() {
                continue;
            }
            let submit_center_x = if side == profile_data::PlayerSide::P1 {
                screen_width() * 0.25
            } else {
                screen_width() * 0.75
            };
            let base_y = screen_height() - 15.0;
            let frame = ((state.screen_elapsed.max(0.0) * SUBMIT_FOOTER_SPRITE_FPS) as u32)
                % SUBMIT_FOOTER_SPRITE_FRAMES;

            let mut cursor = layout.footer_width.mul_add(-0.5, submit_center_x);
            for frag in &layout.frags {
                match frag {
                    SubmitFrag::Text { text, width } => {
                        actors.push(act!(text:
                            font("miso"):
                            settext(Arc::clone(text)):
                            align(0.0, 0.5):
                            xy(cursor, base_y):
                            zoom(SUBMIT_FOOTER_TEXT_ZOOM):
                            z(121):
                            diffuse(1.0, 1.0, 1.0, 1.0)
                        ));
                        cursor += *width;
                    }
                    SubmitFrag::Sprite {
                        texture_key,
                        animated,
                        tint,
                        scale_y,
                    } => {
                        let icon_frame = if *animated { frame } else { 0 };
                        let [tr, tg, tb, ta] = *tint;
                        let h = SUBMIT_FOOTER_SPRITE_PX * *scale_y;
                        actors.push(act!(sprite_static(*texture_key):
                            align(0.0, 0.5):
                            xy(cursor, base_y):
                            setsize(SUBMIT_FOOTER_SPRITE_PX, h):
                            setstate(icon_frame):
                            z(121):
                            diffuse(tr, tg, tb, ta)
                        ));
                        cursor += SUBMIT_FOOTER_SPRITE_PX;
                    }
                }
            }
        }
    }
}

pub(super) fn push_visit_overlays(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    show_stinger: bool,
) {
    let play_style = state.context.play_style;
    let player_side = state.context.player_side;
    let policy = &state.context.policy;
    if let Some(joined) = state.lobby_session.runtime_view().snapshot.joined_lobby.as_ref() {
        let mut status_scratch = state.lobby_hud_status_scratch.borrow_mut();
        let status_text = evaluation_lobby_status_text_into(state, &mut status_scratch);
        let mut cache = state.lobby_hud_cache.borrow_mut();
        lobby_hud::push_cached_panel(
            actors,
            &mut cache,
            lobby_hud::CachedRenderParams {
                screen_name: "ScreenEvaluationStage",
                joined,
                z: 121,
                show_song_info: false,
                status_text,
                joined_sides: std::array::from_fn(|idx| state.context.players[idx].joined),
                player_side: state.context.player_side,
            },
        );
    }

    // ScreenEvaluationStage in stinger (standard Simply Love visual style).
    if show_stinger {
        actors.extend(build_stage_in_stinger(state));
    }

    if state.event_overlay_visible {
        let progress_single = [(0, player_side)];
        let progress_vs = [
            (0, profile_data::PlayerSide::P1),
            (1, profile_data::PlayerSide::P2),
        ];
        let progress_players: &[(usize, profile_data::PlayerSide)] = if play_style.is_versus() {
            &progress_vs
        } else {
            &progress_single
        };
        // At most one panel per player, held inline.
        let mut panels = deadlib_collection::SmallVec::<[_; 2]>::new();
        for &(player_idx, side) in progress_players {
            let Some((progress, page_idx)) = event_progress_page(
                state.event_progress[player_idx].as_slice(),
                state.event_overlay_page[player_idx],
            ) else {
                continue;
            };
            panels.push((side, progress, page_idx));
        }
        let overlay_song = state
            .score_info
            .iter()
            .flatten()
            .next()
            .map(|si| si.song.as_ref());
        eval_panes::push_cached_event_overlay(
            actors,
            &mut state.event_actor_cache.borrow_mut(),
            state.event_progress_revision,
            state.event_overlay_page,
            asset_manager,
            !play_style.is_versus(),
            overlay_song,
            policy.translated_titles,
            panels.as_slice(),
            policy.machine_font,
        );
    }
    if state.result_dialog_visible {
        push_result_dialog_overlay(actors, state);
    }
}

pub fn get_actors(state: &State, asset_manager: &dyn AssetView) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(20);
    push_actors(
        &mut actors,
        state,
        asset_manager,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    actors
}

pub(super) fn push_golf_results(
    actors: &mut Vec<Actor>,
    si: &ScoreInfo,
    controller: profile_data::PlayerSide,
    machine_font: deadsync_config::theme::MachineFont,
) {
    let Some(score) = si.golf_score else {
        return;
    };
    let x = eval_panes::test_input_pane_origin_x(controller);
    let y = screen_center_y() + 35.0;
    let par_label = tr("Golf", "Par");
    let par_text = format!(
        "{par_label}: {}",
        crate::screens::components::gameplay::golf::format_par(si.golf_par)
    );
    let delta = si.golf_par.map_or_else(
        || tr("Golf", "LowerIsBetter").to_string(),
        |par| format!("{:+.3}", score.displayed() - par),
    );
    let lines = [
        tr("Golf", "ResultsTitle").to_string(),
        format!("{:.2}", score.displayed()),
        par_text,
        delta,
        format!("{}: {}", tr("Golf", "JudgedRows"), score.judged_rows),
    ];
    for (i, line) in lines.into_iter().enumerate() {
        actors.push(act!(text:
            font(machine_font_key(machine_font, FontRole::Normal)):
            settext(line): align(0.5, 0.5): xy(x, y - 70.0 + i as f32 * 34.0):
            zoom(if i == 1 { 1.2 } else { 0.75 }): diffuse(0.2, 0.85, 0.3, 1.0): z(130)
        ));
    }
}
