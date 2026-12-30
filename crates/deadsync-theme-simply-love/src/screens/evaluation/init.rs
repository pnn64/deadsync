use super::*;

// Simply Love's Routine panes show the shared percent and grade, with each
// participant's own percent beside its judgments.
pub(super) fn routine_shared_grade(
    score_info: &[Option<ScoreInfo>; MAX_PLAYERS],
    routine_shared_score_percent: Option<f64>,
) -> Option<score_data::Grade> {
    routine_shared_score_percent.map(|percent| {
        let failed = score_info
            .iter()
            .flatten()
            .any(|si| si.grade == score_data::Grade::Failed);
        score_data::stage_stats::routine_result_grade(percent, failed)
    })
}

pub(super) fn percentage_texts(
    score_info: &[Option<ScoreInfo>; MAX_PLAYERS],
    routine_shared_score_percent: Option<f64>,
) -> [Option<eval_panes::PercentageText>; MAX_PLAYERS] {
    std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map(|si| match routine_shared_score_percent {
                Some(percent) => eval_panes::PercentageText::routine(si, percent),
                None => eval_panes::PercentageText::new(si),
            })
    })
}

pub(super) fn stats_presentations(
    score_info: &[Option<ScoreInfo>; MAX_PLAYERS],
    routine_shared_score_percent: Option<f64>,
) -> [Option<eval_panes::StatsPanePresentation>; MAX_PLAYERS] {
    std::array::from_fn(|index| {
        score_info[index].as_ref().map(|si| {
            let presentation = eval_panes::StatsPanePresentation::new(si);
            if routine_shared_score_percent.is_some() {
                presentation.routine(si)
            } else {
                presentation
            }
        })
    })
}

pub fn init(
    stage: EvaluationStageView<Arc<Noteskin>, profile_data::PlayerSide>,
    context: EvaluationContextView,
) -> State {
    let EvaluationStageView {
        score_info,
        stage_number: _,
        routine_shared_score_percent,
        stage_duration_seconds,
        fail_stream_progress,
    } = stage;
    let policy = context.policy;
    let mut density_graph_mesh: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut life_graph_mesh: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut timing_hist_mesh: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut timing_hist_mesh_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut timing_hist_mesh_hard_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut scatter_mesh_itg: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut scatter_mesh_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut scatter_mesh_hard_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut scatter_bg_mesh_itg: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut scatter_bg_mesh_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut scatter_bg_mesh_hard_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut scatter_mesh_arrow: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut scatter_mesh_quant: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut scatter_mesh_foot_parity: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|_| None);
    let mut active_pane: [EvalPane; MAX_PLAYERS] = [EvalPane::Standard; MAX_PLAYERS];
    let mut active_graph: [EvalGraphPane; MAX_PLAYERS] = [EvalGraphPane::Itg; MAX_PLAYERS];
    if score_info.iter().any(Option::is_some) {
        let play_style = context.play_style;
        let graph_width: f32 = if play_style.is_versus() { 300.0 } else { 610.0 };

        for player_idx in 0..MAX_PLAYERS {
            let Some(si) = score_info[player_idx].as_ref() else {
                continue;
            };
            let judgment_palette = context.players[player_idx].judgment_palette;

            density_graph_mesh[player_idx] = {
                const GRAPH_H: f32 = 64.0;
                build_eval_density_graph_mesh(si, graph_width, GRAPH_H)
            };
            life_graph_mesh[player_idx] = build_eval_life_graph_mesh(si, graph_width, 64.0);

            let scoring_scatter =
                eval_graph_default_for(si.show_fa_plus_pane, si.show_hard_ex_score);

            if scoring_scatter == EvalGraphPane::Itg {
                scatter_mesh_itg[player_idx] = {
                    const GRAPH_H: f32 = 64.0;
                    let verts = eval_graphs::build_scatter_mesh_with_palette(
                        &si.scatter,
                        si.graph_first_second,
                        si.graph_last_second,
                        si.fail_time,
                        si.dim_post_fail_scatter,
                        graph_width,
                        GRAPH_H,
                        si.scatter_worst_window_ms,
                        eval_graphs::ScatterPlotScale::Itg,
                        judgment_palette,
                    );
                    (!verts.is_empty()).then(|| Arc::from(verts))
                };
                scatter_bg_mesh_itg[player_idx] = build_eval_scatter_bg_mesh(
                    si,
                    graph_width,
                    EvalGraphPane::Itg,
                    judgment_palette,
                );
            }

            if scoring_scatter == EvalGraphPane::Ex {
                scatter_mesh_ex[player_idx] = {
                    const GRAPH_H: f32 = 64.0;
                    let verts = eval_graphs::build_scatter_mesh_with_palette(
                        &si.scatter,
                        si.graph_first_second,
                        si.graph_last_second,
                        si.fail_time,
                        si.dim_post_fail_scatter,
                        graph_width,
                        GRAPH_H,
                        si.scatter_worst_window_ms,
                        eval_graphs::ScatterPlotScale::Ex,
                        judgment_palette,
                    );
                    (!verts.is_empty()).then(|| Arc::from(verts))
                };
                scatter_bg_mesh_ex[player_idx] = build_eval_scatter_bg_mesh(
                    si,
                    graph_width,
                    EvalGraphPane::Ex,
                    judgment_palette,
                );
            }

            if scoring_scatter == EvalGraphPane::HardEx {
                scatter_mesh_hard_ex[player_idx] = {
                    const GRAPH_H: f32 = 64.0;
                    let verts = eval_graphs::build_scatter_mesh_with_palette(
                        &si.scatter,
                        si.graph_first_second,
                        si.graph_last_second,
                        si.fail_time,
                        si.dim_post_fail_scatter,
                        graph_width,
                        GRAPH_H,
                        si.scatter_worst_window_ms,
                        eval_graphs::ScatterPlotScale::HardEx,
                        judgment_palette,
                    );
                    (!verts.is_empty()).then(|| Arc::from(verts))
                };
                scatter_bg_mesh_hard_ex[player_idx] = build_eval_scatter_bg_mesh(
                    si,
                    graph_width,
                    EvalGraphPane::HardEx,
                    judgment_palette,
                );
            }

            scatter_mesh_arrow[player_idx] = {
                const GRAPH_H: f32 = 64.0;
                let verts = eval_graphs::build_scatter_mesh_with_palette(
                    &si.scatter,
                    si.graph_first_second,
                    si.graph_last_second,
                    si.fail_time,
                    si.dim_post_fail_scatter,
                    graph_width,
                    GRAPH_H,
                    si.scatter_worst_window_ms,
                    eval_graphs::ScatterPlotScale::Arrow,
                    judgment_palette,
                );
                (!verts.is_empty()).then(|| Arc::from(verts))
            };

            scatter_mesh_quant[player_idx] = {
                const GRAPH_H: f32 = 64.0;
                let verts = eval_graphs::build_scatter_mesh_with_palette(
                    &si.scatter,
                    si.graph_first_second,
                    si.graph_last_second,
                    si.fail_time,
                    si.dim_post_fail_scatter,
                    graph_width,
                    GRAPH_H,
                    si.scatter_worst_window_ms,
                    eval_graphs::ScatterPlotScale::Quant,
                    judgment_palette,
                );
                (!verts.is_empty()).then(|| Arc::from(verts))
            };

            scatter_mesh_foot_parity[player_idx] = {
                const GRAPH_H: f32 = 64.0;
                let verts = eval_graphs::build_scatter_mesh_with_palette(
                    &si.scatter,
                    si.graph_first_second,
                    si.graph_last_second,
                    si.fail_time,
                    si.dim_post_fail_scatter,
                    graph_width,
                    GRAPH_H,
                    si.scatter_worst_window_ms,
                    eval_graphs::ScatterPlotScale::FootParity,
                    judgment_palette,
                );
                (!verts.is_empty()).then(|| Arc::from(verts))
            };

            timing_hist_mesh[player_idx] = {
                const PANE_W: f32 = 300.0;
                const PANE_H: f32 = 180.0;
                const TOP_H: f32 = 26.0;
                const BOT_H: f32 = 13.0;

                let graph_h = (PANE_H - TOP_H - BOT_H).max(0.0);
                let verts = eval_graphs::build_offset_histogram_mesh_with_palette(
                    &si.histogram,
                    PANE_W,
                    graph_h,
                    PANE_H,
                    eval_graphs::TimingHistogramScale::Itg,
                    policy.smooth_histogram,
                    judgment_palette,
                );
                (!verts.is_empty()).then(|| Arc::from(verts))
            };

            timing_hist_mesh_ex[player_idx] = {
                const PANE_W: f32 = 300.0;
                const PANE_H: f32 = 180.0;
                const TOP_H: f32 = 26.0;
                const BOT_H: f32 = 13.0;

                let graph_h = (PANE_H - TOP_H - BOT_H).max(0.0);
                let verts = eval_graphs::build_offset_histogram_mesh_with_palette(
                    &si.histogram,
                    PANE_W,
                    graph_h,
                    PANE_H,
                    eval_graphs::TimingHistogramScale::Ex,
                    policy.smooth_histogram,
                    judgment_palette,
                );
                (!verts.is_empty()).then(|| Arc::from(verts))
            };

            timing_hist_mesh_hard_ex[player_idx] = {
                const PANE_W: f32 = 300.0;
                const PANE_H: f32 = 180.0;
                const TOP_H: f32 = 26.0;
                const BOT_H: f32 = 13.0;

                let graph_h = (PANE_H - TOP_H - BOT_H).max(0.0);
                let verts = eval_graphs::build_offset_histogram_mesh_with_palette(
                    &si.histogram,
                    PANE_W,
                    graph_h,
                    PANE_H,
                    eval_graphs::TimingHistogramScale::HardEx,
                    policy.smooth_histogram,
                    judgment_palette,
                );
                (!verts.is_empty()).then(|| Arc::from(verts))
            };
        }

        match play_style {
            profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine => {
                active_pane[0] = score_info[0].as_ref().map_or(EvalPane::Standard, |si| {
                    eval_pane_default_for(si.show_fa_plus_pane)
                });
                active_pane[1] = score_info[1].as_ref().map_or(EvalPane::Standard, |si| {
                    eval_pane_default_for(si.show_fa_plus_pane)
                });
                active_graph[0] = score_info[0].as_ref().map_or(EvalGraphPane::Itg, |si| {
                    eval_graph_default_for(si.show_fa_plus_pane, si.show_hard_ex_score)
                });
                active_graph[1] = score_info[1].as_ref().map_or(EvalGraphPane::Itg, |si| {
                    eval_graph_default_for(si.show_fa_plus_pane, si.show_hard_ex_score)
                });
            }
            profile_data::PlayStyle::Single
            | profile_data::PlayStyle::Double
            | profile_data::PlayStyle::PumpSingle
            | profile_data::PlayStyle::PumpDouble => {
                let joined = context.player_side;
                let primary = score_info[0].as_ref().map_or(EvalPane::Standard, |si| {
                    eval_pane_default_for(si.show_fa_plus_pane)
                });
                let secondary = score_info[0].as_ref().map_or(EvalPane::Timing, |si| {
                    if si.show_fa_plus_pane {
                        EvalPane::TimingEx
                    } else {
                        EvalPane::Timing
                    }
                });
                active_pane = match joined {
                    profile_data::PlayerSide::P1 => [primary, secondary],
                    profile_data::PlayerSide::P2 => [secondary, primary],
                };
                let primary_graph = score_info[0].as_ref().map_or(EvalGraphPane::Itg, |si| {
                    eval_graph_default_for(si.show_fa_plus_pane, si.show_hard_ex_score)
                });
                active_graph = match joined {
                    profile_data::PlayerSide::P1 => [primary_graph, EvalGraphPane::Itg],
                    profile_data::PlayerSide::P2 => [EvalGraphPane::Itg, primary_graph],
                };
            }
        }
    }

    let nice_scores =
        std::array::from_fn(|index| score_info[index].as_ref().is_some_and(score_info_is_nice));
    let result_text = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map_or_else(ResultText::empty, ResultText::from_score)
    });
    let routine_shared_grade = routine_shared_grade(&score_info, routine_shared_score_percent);
    let percentage_text = percentage_texts(&score_info, routine_shared_score_percent);
    let modifiers_presentation = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map(eval_panes::ModifiersPanePresentation::new)
    });
    let column_presentation = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map(eval_panes::ColumnPanePresentation::new)
    });
    let stats_presentation = stats_presentations(&score_info, routine_shared_score_percent);
    let timing_pane_text = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map(eval_panes::TimingPaneText::new)
    });
    let machine_records_text = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map(eval_panes::MachineRecordsPaneText::new)
    });
    let qr_presentation = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map(eval_panes::QrPanePresentation::new)
    });
    let step_artist_text = std::array::from_fn(|index| {
        score_info[index].as_ref().map_or_else(
            || StepArtistText::new("", "", ""),
            StepArtistText::from_score,
        )
    });
    let timing_arrows_text = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .and_then(|score| eval_panes::TimingArrowsText::new(&score.arrow_timing))
    });

    let mut state = State {
        active_color_index: color::DEFAULT_COLOR_INDEX, // This will be overwritten by app
        bg: visual_style_bg::State::new(),
        screen_elapsed: 0.0,
        footer_clock: FooterClock::new(),
        session_elapsed: 0.0,
        gameplay_elapsed: 0.0,
        session_timer: timers::TimerText::default(),
        gameplay_timer: timers::TimerText::default(),
        heart_rate_view: heart_rate::HeartRateView::default(),
        heart_rate_generation: None,
        stage_duration_seconds,
        score_info,
        course_noteskins: [None, None],
        routine_shared_score_percent,
        routine_shared_grade,
        nice_scores,
        result_text,
        percentage_text,
        modifiers_presentation,
        column_presentation,
        stats_presentation,
        timing_pane_text,
        machine_records_text,
        qr_presentation,
        step_artist_text,
        timing_arrows_text,
        context,
        favorites: [false; MAX_PLAYERS],
        fail_stream_progress,
        event_progress: std::array::from_fn(|_| Vec::new()),
        event_progress_revision: [0; MAX_PLAYERS],
        event_actor_cache: RefCell::new(eval_panes::EventActorCache::default()),
        density_graph_mesh,
        life_graph_mesh,
        timing_hist_mesh,
        timing_hist_mesh_ex,
        timing_hist_mesh_hard_ex,
        scatter_mesh_itg,
        scatter_mesh_ex,
        scatter_mesh_hard_ex,
        scatter_bg_mesh_itg,
        scatter_bg_mesh_ex,
        scatter_bg_mesh_hard_ex,
        scatter_mesh_arrow,
        scatter_mesh_quant,
        scatter_mesh_foot_parity,
        density_graph_texture_key: "__white".to_string(),
        return_to_course: false,
        auto_advance_seconds: None,
        allow_online_panes: true,
        event_overlay_visible: false,
        event_overlay_shown: false,
        event_overlay_pending: false,
        result_dialog_visible: false,
        result_dialogs: std::array::from_fn(|_| None),
        sfx_paths: SfxPaths::default(),
        submit_record_sfx_played: false,
        nice_sfx_played: false,
        submit_groovestats_fallback: std::array::from_fn(|_| None),
        submit_arrowcloud_fallback: std::array::from_fn(|_| None),
        submissions: std::array::from_fn(|_| crate::views::EvaluationSubmissionView::default()),
        submit_text: std::array::from_fn(|_| SubmitPresentation::default()),
        leaderboards_requested: [false; MAX_PLAYERS],
        online_records: Default::default(),
        groovestats_service: SimplyLoveGrooveStatsService::default(),
        lobby_session: EvaluationLobbySession::default(),
        lobby_hud_cache: RefCell::new(lobby_hud::LobbyHudCache::default()),
        lobby_hud_status_scratch: RefCell::new(String::new()),
        event_overlay_page: [0; MAX_PLAYERS],
        active_pane,
        entry_pane: active_pane,
        active_graph,
        menu_lr_chord: screen_input::MenuLrChordTracker::default(),
        menu_lr_undo: [0; MAX_PLAYERS],
        favorite_code: crate::screens::favorite_code::FavoriteCodeTracker::default(),
        test_input_state: test_input::State::default(),
        graph_cache: std::array::from_fn(|_| RefCell::new(None)),
        chrome_cache: RefCell::new(None),
        song_features_cache: RefCell::new(None),
        submit_layout_cache: std::array::from_fn(|_| RefCell::new(None)),
    };
    sync_submit_text(&mut state);
    state
}

#[must_use]
pub fn init_from_score_info(
    score_info: impl Into<EvaluationScores<Arc<Noteskin>, profile_data::PlayerSide>>,
    routine_shared_score_percent: Option<f64>,
    stage_duration_seconds: f32,
    context: EvaluationContextView,
) -> State {
    let score_info = score_info.into();
    let mut active_pane: [EvalPane; MAX_PLAYERS] = [EvalPane::Standard; MAX_PLAYERS];
    let mut active_graph: [EvalGraphPane; MAX_PLAYERS] = [EvalGraphPane::Itg; MAX_PLAYERS];
    let play_style = context.play_style;
    match play_style {
        profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
        | profile_data::PlayStyle::Couple
        | profile_data::PlayStyle::PumpCouple
        | profile_data::PlayStyle::Routine
        | profile_data::PlayStyle::PumpRoutine => {
            active_pane[0] = score_info[0].as_ref().map_or(EvalPane::Standard, |si| {
                eval_pane_default_for(si.show_fa_plus_pane)
            });
            active_pane[1] = score_info[1].as_ref().map_or(EvalPane::Standard, |si| {
                eval_pane_default_for(si.show_fa_plus_pane)
            });
            active_graph[0] = score_info[0].as_ref().map_or(EvalGraphPane::Itg, |si| {
                eval_graph_default_for(si.show_fa_plus_pane, si.show_hard_ex_score)
            });
            active_graph[1] = score_info[1].as_ref().map_or(EvalGraphPane::Itg, |si| {
                eval_graph_default_for(si.show_fa_plus_pane, si.show_hard_ex_score)
            });
        }
        profile_data::PlayStyle::Single
        | profile_data::PlayStyle::Double
        | profile_data::PlayStyle::PumpSingle
        | profile_data::PlayStyle::PumpDouble => {
            let joined = context.player_side;
            let primary = score_info[0].as_ref().map_or(EvalPane::Standard, |si| {
                eval_pane_default_for(si.show_fa_plus_pane)
            });
            let secondary = EvalPane::Timing;
            active_pane = match joined {
                profile_data::PlayerSide::P1 => [primary, secondary],
                profile_data::PlayerSide::P2 => [secondary, primary],
            };
            let primary_graph = score_info[0].as_ref().map_or(EvalGraphPane::Itg, |si| {
                eval_graph_default_for(si.show_fa_plus_pane, si.show_hard_ex_score)
            });
            active_graph = match joined {
                profile_data::PlayerSide::P1 => [primary_graph, EvalGraphPane::Itg],
                profile_data::PlayerSide::P2 => [EvalGraphPane::Itg, primary_graph],
            };
        }
    }

    let graph_width = if play_style.is_versus() { 300.0 } else { 610.0 };
    let density_graph_mesh: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_density_graph_mesh(si, graph_width, 64.0)
        });
    let life_graph_mesh: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_life_graph_mesh(si, graph_width, 64.0)
        });
    let scatter_mesh_itg: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_scatter_mesh(
                si,
                graph_width,
                eval_graphs::ScatterPlotScale::Itg,
                context.players[player_idx].judgment_palette,
            )
        });
    let scatter_mesh_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_scatter_mesh(
                si,
                graph_width,
                eval_graphs::ScatterPlotScale::Ex,
                context.players[player_idx].judgment_palette,
            )
        });
    let scatter_mesh_hard_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_scatter_mesh(
                si,
                graph_width,
                eval_graphs::ScatterPlotScale::HardEx,
                context.players[player_idx].judgment_palette,
            )
        });
    let scatter_bg_mesh_itg: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_scatter_bg_mesh(
                si,
                graph_width,
                EvalGraphPane::Itg,
                context.players[player_idx].judgment_palette,
            )
        });
    let scatter_bg_mesh_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_scatter_bg_mesh(
                si,
                graph_width,
                EvalGraphPane::Ex,
                context.players[player_idx].judgment_palette,
            )
        });
    let scatter_bg_mesh_hard_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_scatter_bg_mesh(
                si,
                graph_width,
                EvalGraphPane::HardEx,
                context.players[player_idx].judgment_palette,
            )
        });
    let scatter_mesh_arrow: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_scatter_mesh(
                si,
                graph_width,
                eval_graphs::ScatterPlotScale::Arrow,
                context.players[player_idx].judgment_palette,
            )
        });
    let scatter_mesh_quant: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_scatter_mesh(
                si,
                graph_width,
                eval_graphs::ScatterPlotScale::Quant,
                context.players[player_idx].judgment_palette,
            )
        });
    let scatter_mesh_foot_parity: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_scatter_mesh(
                si,
                graph_width,
                eval_graphs::ScatterPlotScale::FootParity,
                context.players[player_idx].judgment_palette,
            )
        });
    let timing_hist_mesh: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_timing_hist_mesh(
                si,
                eval_graphs::TimingHistogramScale::Itg,
                context.policy.smooth_histogram,
                context.players[player_idx].judgment_palette,
            )
        });
    let timing_hist_mesh_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_timing_hist_mesh(
                si,
                eval_graphs::TimingHistogramScale::Ex,
                context.policy.smooth_histogram,
                context.players[player_idx].judgment_palette,
            )
        });
    let timing_hist_mesh_hard_ex: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] =
        std::array::from_fn(|player_idx| {
            let si = score_info.get(player_idx).and_then(|s| s.as_ref())?;
            build_eval_timing_hist_mesh(
                si,
                eval_graphs::TimingHistogramScale::HardEx,
                context.policy.smooth_histogram,
                context.players[player_idx].judgment_palette,
            )
        });

    let nice_scores =
        std::array::from_fn(|index| score_info[index].as_ref().is_some_and(score_info_is_nice));
    let result_text = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map_or_else(ResultText::empty, ResultText::from_score)
    });
    let routine_shared_grade = routine_shared_grade(&score_info, routine_shared_score_percent);
    let percentage_text = percentage_texts(&score_info, routine_shared_score_percent);
    let modifiers_presentation = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map(eval_panes::ModifiersPanePresentation::new)
    });
    let column_presentation = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map(eval_panes::ColumnPanePresentation::new)
    });
    let stats_presentation = stats_presentations(&score_info, routine_shared_score_percent);
    let timing_pane_text = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map(eval_panes::TimingPaneText::new)
    });
    let machine_records_text = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map(eval_panes::MachineRecordsPaneText::new)
    });
    let qr_presentation = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .map(eval_panes::QrPanePresentation::new)
    });
    let step_artist_text = std::array::from_fn(|index| {
        score_info[index].as_ref().map_or_else(
            || StepArtistText::new("", "", ""),
            StepArtistText::from_score,
        )
    });
    let timing_arrows_text = std::array::from_fn(|index| {
        score_info[index]
            .as_ref()
            .and_then(|score| eval_panes::TimingArrowsText::new(&score.arrow_timing))
    });

    let mut state = State {
        active_color_index: color::DEFAULT_COLOR_INDEX,
        bg: visual_style_bg::State::new(),
        screen_elapsed: 0.0,
        footer_clock: FooterClock::new(),
        session_elapsed: 0.0,
        gameplay_elapsed: 0.0,
        session_timer: timers::TimerText::default(),
        gameplay_timer: timers::TimerText::default(),
        heart_rate_view: heart_rate::HeartRateView::default(),
        heart_rate_generation: None,
        stage_duration_seconds,
        score_info,
        course_noteskins: [None, None],
        routine_shared_score_percent,
        routine_shared_grade,
        nice_scores,
        result_text,
        percentage_text,
        modifiers_presentation,
        column_presentation,
        stats_presentation,
        timing_pane_text,
        machine_records_text,
        qr_presentation,
        step_artist_text,
        timing_arrows_text,
        context,
        favorites: [false; MAX_PLAYERS],
        fail_stream_progress: [None; MAX_PLAYERS],
        event_progress: std::array::from_fn(|_| Vec::new()),
        event_progress_revision: [0; MAX_PLAYERS],
        event_actor_cache: RefCell::new(eval_panes::EventActorCache::default()),
        density_graph_mesh,
        life_graph_mesh,
        timing_hist_mesh,
        timing_hist_mesh_ex,
        timing_hist_mesh_hard_ex,
        scatter_mesh_itg,
        scatter_mesh_ex,
        scatter_mesh_hard_ex,
        scatter_bg_mesh_itg,
        scatter_bg_mesh_ex,
        scatter_bg_mesh_hard_ex,
        scatter_mesh_arrow,
        scatter_mesh_quant,
        scatter_mesh_foot_parity,
        density_graph_texture_key: "__white".to_string(),
        return_to_course: false,
        auto_advance_seconds: None,
        allow_online_panes: true,
        event_overlay_visible: false,
        event_overlay_shown: false,
        event_overlay_pending: false,
        result_dialog_visible: false,
        result_dialogs: std::array::from_fn(|_| None),
        sfx_paths: SfxPaths::default(),
        submit_record_sfx_played: false,
        nice_sfx_played: false,
        submit_groovestats_fallback: std::array::from_fn(|_| None),
        submit_arrowcloud_fallback: std::array::from_fn(|_| None),
        submissions: std::array::from_fn(|_| crate::views::EvaluationSubmissionView::default()),
        submit_text: std::array::from_fn(|_| SubmitPresentation::default()),
        leaderboards_requested: [false; MAX_PLAYERS],
        online_records: Default::default(),
        groovestats_service: SimplyLoveGrooveStatsService::default(),
        lobby_session: EvaluationLobbySession::default(),
        lobby_hud_cache: RefCell::new(lobby_hud::LobbyHudCache::default()),
        lobby_hud_status_scratch: RefCell::new(String::new()),
        event_overlay_page: [0; MAX_PLAYERS],
        active_pane,
        entry_pane: active_pane,
        active_graph,
        menu_lr_chord: screen_input::MenuLrChordTracker::default(),
        menu_lr_undo: [0; MAX_PLAYERS],
        favorite_code: crate::screens::favorite_code::FavoriteCodeTracker::default(),
        test_input_state: test_input::State::default(),
        graph_cache: std::array::from_fn(|_| RefCell::new(None)),
        chrome_cache: RefCell::new(None),
        song_features_cache: RefCell::new(None),
        submit_layout_cache: std::array::from_fn(|_| RefCell::new(None)),
    };
    sync_submit_text(&mut state);
    state
}

