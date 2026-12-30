use super::*;

/// One player's judgment counts in the column between two notefields.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct VersusRows {
    pub(super) center: [f32; 2],
    pub(super) font: &'static str,
    /// The larger of both players' totals sets the number width.
    pub(super) total_steps: u32,
    pub(super) row_height: f32,
    pub(super) counts: JudgmentCounts,
}

pub(super) fn build_versus_rows(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    rows: &VersusRows,
) {
    let digits = count_digits(rows.total_steps);
    let group_zoom_y = 0.8_f32;
    let group_zoom_x = if digits > 4 {
        0.12f32
            .mul_add(-(digits.saturating_sub(4) as f32), group_zoom_y)
            .max(0.1)
    } else {
        group_zoom_y
    };
    let numbers_zoom = [group_zoom_x * 0.5, group_zoom_y * 0.5];
    let digit_w = asset_manager
        .with_fonts(|all_fonts| {
            asset_manager.with_font(rows.font, |font| {
                glyph_width_scaled(font, all_fonts, '0', numbers_zoom[0])
            })
        })
        .unwrap_or(0.0);
    if digit_w <= 0.0 {
        return;
    }

    // Simply Love (VersusStepStatistics.lua) positions the two TapNoteJudgments actorframes at:
    // P1: x=-64, P2: x=+66 (relative to center). TapNoteJudgments internally uses
    // `PlayerNumber:Reverse()[player]` for halign, which is P1=0 (left), P2=1 (right),
    // so both number blocks extend inward and sit inside the 150px black column.
    let [center_x, center_y] = rows.center;
    let player = rows.counts.player;
    let is_p1 = player == 0;
    let block_w = (digits as f32) * digit_w;
    let bar_left = center_x - 75.0;
    let bar_right = center_x + 75.0;
    let margin = 4.0;
    let anchor_x = if is_p1 {
        (center_x - 64.0).clamp(bar_left + margin, bar_right - margin - block_w)
    } else {
        (center_x + 66.0).clamp(bar_left + margin + block_w, bar_right - margin)
    };
    let group_origin_y = center_y + 100.0;
    let palette = song.judgment_palette(player);
    for index in 0..rows.counts.rows() {
        let row = rows.counts.row(&palette, index);
        let y = (index as f32)
            .mul_add(rows.row_height, -280.0)
            .mul_add(group_zoom_y, group_origin_y);
        let slot = count_text_slot(player, index, !is_p1);
        let (dim_text, bright_text) = padded_runs_for_window(row.count, digits, row.disabled, slot);
        push_versus_count_texts(
            actors,
            rows.font,
            is_p1,
            anchor_x,
            y,
            digit_w,
            numbers_zoom[0],
            numbers_zoom[1],
            dim_text,
            bright_text,
            row.dim,
            row.bright,
            VERSUS_Z,
        );
    }
}

pub(crate) fn push_versus_step_stats(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    score_counters: &mut [[ScoreCounterCache; 2]; MAX_PLAYERS],
) {
    if !is_wide() {
        return;
    }
    // Simply Love shows centered step stats in 2P versus on widescreen, but not on ultrawide
    // (ultrawide already has native per-player side panes).
    let is_ultrawide = screen_width() / screen_height().max(1.0) > (21.0 / 9.0);
    if is_ultrawide {
        return;
    }
    if state.num_players() < 2 {
        return;
    }
    let show_judgments_for: [bool; 2] = [
        state.profiles()[0]
            .step_statistics
            .contains(profile_data::StepStatisticsMask::JUDGMENT_COUNTER),
        state.profiles()[1]
            .step_statistics
            .contains(profile_data::StepStatisticsMask::JUDGMENT_COUNTER),
    ];
    let show_score_for: [bool; 2] = [
        state.profiles()[0].score_position == profile_data::ScorePosition::StepStatistics
            && !state.profiles()[0].step_statistics.is_empty(),
        state.profiles()[1].score_position == profile_data::ScorePosition::StepStatistics
            && !state.profiles()[1].step_statistics.is_empty(),
    ];
    let show_song_banner =
        any_step_stats_enabled(state, profile_data::StepStatisticsMask::SONG_BANNER);
    if !show_judgments_for[0]
        && !show_judgments_for[1]
        && !show_score_for[0]
        && !show_score_for[1]
        && !show_song_banner
    {
        return;
    }

    let center_x = screen_center_x();

    // Keep the background bar below the top HUD (song title/BPM), but let the
    // digits sit above playfield elements if needed.
    let z_bg = 80i16;
    let z_fg = VERSUS_Z;

    if show_judgments_for[0] || show_judgments_for[1] {
        // Center black column behind the counters (SL: VersusStepStatistics.lua).
        actors.push(act!(quad:
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoomto(150.0, screen_height()):
            diffuse(0.0, 0.0, 0.0, 1.0):
            z(z_bg)
        ));
    }

    if show_judgments_for[0] || show_judgments_for[1] {
        let song = state.presentation();
        let total_steps = (0..state.num_players())
            .map(|player| state.display_totals_for_player(player).total_steps)
            .max()
            .unwrap_or(0);
        let shown = parts
            .versus_rows
            .iter_mut()
            .zip(show_judgments_for)
            .enumerate();
        for (player_idx, (fragment, show)) in shown {
            if !show {
                continue;
            }
            let fa_split = shows_fa_split(&state.profiles()[player_idx]);
            let (start, end) = state.note_range_for_player(player_idx);
            let rows = VersusRows {
                center: [center_x, screen_center_y()],
                font: gameplay_font_key(state, FontRole::ScreenEval),
                total_steps,
                row_height: if fa_split { 29.0 } else { 35.0 },
                counts: JudgmentCounts::read(state, player_idx, fa_split && end > start),
            };
            fragment.push(actors, rows, |actors, rows| {
                build_versus_rows(actors, song, asset_manager, rows);
            });
        }
    }

    let score_alphas = gameplay_screen::gameplay_score_leader_alphas(state);
    for (player_idx, show) in show_judgments_for.iter().copied().enumerate() {
        let player_profile = &state.profiles()[player_idx];
        if !show && !show_score_for[player_idx] {
            continue;
        }
        if !player_profile.nps_graph_at_top && !show_score_for[player_idx] {
            continue;
        }

        let score_mode = score_display_mode_from_profile(player_profile.score_display_mode);
        // EX and H.EX share one score snapshot.
        let ex_score = player_profile.show_ex_score.then(|| {
            state.display_scored_ex_score_data(
                player_idx,
                state.presentation().gameplay_stats_text.blue_window_ms(player_idx),
            )
        });
        let (score_value, mut score_color) = if let Some(ex_score) = &ex_score {
            (
                deadsync_gameplay::display_ex_score_percent_for_mode(ex_score, score_mode).max(0.0),
                state
                    .presentation().judgment_palette(player_idx)
                    .color(JudgmentColorRole::FantasticBlue),
            )
        } else {
            let score_percent = state.display_gameplay_itg_score_percent(player_idx, score_mode);
            (score_percent, [1.0, 1.0, 1.0, 1.0])
        };
        let golf = super::golf::score(state, player_idx);
        let score_value = if let Some((score, _)) = golf {
            score_color = super::golf::COLOR;
            score.displayed()
        } else {
            score_value
        };
        score_color[3] *= score_alphas[player_idx];
        let x = center_x + if player_idx == 0 { -7.0 } else { 65.0 };
        score_counters[player_idx][0].push(
            actors,
            asset_manager.fonts(),
            ScoreCounterParams {
                value: score_value,
                font: gameplay_font_key(state, FontRole::Numbers),
                position: [x, screen_center_y() - 150.0],
                align: [1.0, 1.0],
                text_align: TextAlign::Right,
                zoom: 0.25,
                color: score_color,
                z: z_fg,
            },
        );

        super::golf::push_details(
            actors,
            state,
            player_idx,
            [x, screen_center_y() - 150.0],
            0.25,
        );
        if golf.is_none()
            && player_profile.show_hard_ex_score
            && let Some(ex_score) = &ex_score
        {
            let hard_ex_percent =
                deadsync_gameplay::display_hard_ex_score_percent_for_mode(ex_score, score_mode);
            let mut hex = color::HARD_EX_SCORE_RGBA;
            hex[3] *= score_alphas[player_idx];
            let is_p1 = player_idx == 0;
            score_counters[player_idx][1].push(
                actors,
                asset_manager.fonts(),
                ScoreCounterParams {
                    value: hard_ex_percent.max(0.0),
                    font: gameplay_font_key(state, FontRole::Numbers),
                    position: [
                        if is_p1 { x + 1.0 } else { x - 52.0 },
                        screen_center_y() - 154.0,
                    ],
                    align: if is_p1 { [0.0, 0.0] } else { [1.0, 0.0] },
                    text_align: if is_p1 {
                        TextAlign::Left
                    } else {
                        TextAlign::Right
                    },
                    zoom: 0.13,
                    color: hex,
                    z: z_fg,
                },
            );
        }
    }

    if show_song_banner && let Some(key) = &state.presentation().song_banner_key {
        actors.push(act!(sprite(key):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y() + 70.0):
            setsize(418.0, 164.0):
            zoom(0.3):
            z(z_fg)
        ));
    }
}

pub fn push_double_step_stats(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    playfield_center_x: f32,
) {
    push_split_step_stats(
        actors,
        parts,
        state,
        asset_manager,
        playfield_center_x,
        false,
    );
}

pub fn push_centered_single_split_step_stats(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    playfield_center_x: f32,
) {
    push_split_step_stats(
        actors,
        parts,
        state,
        asset_manager,
        playfield_center_x,
        true,
    );
}

/// What the layout of a pane split around the notefield depends on.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct SplitPlaceInput {
    pub(super) screen: [f32; 2],
    pub(super) playfield_center_x: f32,
    pub(super) centered_single: bool,
    pub(super) notefield_width: f32,
    pub(super) graph_w: f32,
}

#[derive(Clone, Copy)]
pub(super) struct SplitPlace {
    pub(super) aspect_ratio: f32,
    /// Set for one centered player instead of a double pane.
    pub(super) single: Option<step_stats_theme::CenteredSingleSplitLayout>,
    pub(super) zoom: f32,
    pub(super) note_field_is_centered: bool,
    pub(super) panels: SplitPanels,
    pub(super) song_banner: StepStatsSpritePlacement,
    pub(super) pack_banner: StepStatsSpritePlacement,
    pub(super) info_slide: Option<StepStatsSongInfoSlide>,
    pub(super) info_zoom: f32,
    pub(super) gif: [f32; 2],
    pub(super) counts: [f32; 2],
    pub(super) totals: StepStatsFramePlacement,
    pub(super) scorebox: StepStatsFramePlacement,
    pub(super) clock: [f32; 2],
    pub(super) graph: StepStatsGraphRect,
    pub(super) peak_nps_zoom: f32,
}

impl SplitPlace {
    /// Reads the screen size that `input` carries through the current metrics.
    pub(super) fn new(input: SplitPlaceInput) -> Option<Self> {
        let SplitPlaceInput {
            screen: [screen_w, screen_h],
            playfield_center_x,
            centered_single,
            notefield_width,
            graph_w,
        } = input;
        let single = if centered_single {
            Some(step_stats_theme::centered_single_split_layout(
                screen_center_x(),
                screen_center_y(),
                screen_w,
                screen_h,
                playfield_center_x,
                notefield_width,
                graph_w,
            )?)
        } else {
            None
        };
        let layout = single.map_or_else(
            || {
                step_stats_theme::double_pane_layout(
                    screen_center_x(),
                    screen_center_y(),
                    screen_w,
                    screen_h,
                    playfield_center_x,
                )
            },
            |split| split.pane,
        );
        let pane_cx = layout.pane_center_x;
        let pane_cy = layout.pane_center_y;
        let zoom = layout.banner_data_zoom;
        let half_notefield = notefield_width * 0.5;
        let sidepane_width = single.map_or_else(
            || step_stats_theme::double_sidepane_width(screen_w, notefield_width),
            |split| split.sidepane_width,
        );
        Some(Self {
            aspect_ratio: screen_w / screen_h.max(1.0),
            single,
            zoom,
            note_field_is_centered: layout.note_field_is_centered,
            // DarkBackground.lua (double): two 200px-wide panels flanking the notefield.
            panels: SplitPanels {
                inner_x: [pane_cx - half_notefield, pane_cx + half_notefield],
                center_y: screen_center_y(),
                size: [single.map_or(200.0, |split| split.sidepane_width), screen_h],
            },
            // Banner.lua (double): xy(GetNotefieldWidth() - 140, -200)
            song_banner: single.map_or_else(
                || step_stats_theme::double_song_banner_placement(layout, notefield_width),
                |split| split.song_banner(),
            ),
            // Banner2.lua (zmod pack banner): static (no animation) at the final position.
            pack_banner: step_stats_theme::double_pack_banner_placement(layout, notefield_width),
            info_slide: single.map(|split| StepStatsSongInfoSlide {
                left: split.graph.x,
                center_y: split.graph.y - 34.0 * zoom,
                width: split.graph.w,
                height: 120.0 * zoom,
                banner_width: 0.0,
            }),
            info_zoom: step_stats_theme::song_info_text_zoom(StepStatsPaneLayout {
                sidepane_center_x: single.map_or(pane_cx, |split| split.right_panel_center_x),
                sidepane_center_y: pane_cy,
                sidepane_width,
                note_field_is_centered: true,
                is_ultrawide: false,
                banner_data_zoom: zoom,
            }),
            gif: [
                single.map_or(pane_cx, |split| split.right_panel_center_x),
                pane_cy,
            ],
            // TapNoteJudgments.lua (double): x(-GetNotefieldWidth() + 75), y(40), zoom(0.8)
            counts: single.map_or_else(
                || {
                    [
                        (-notefield_width + 75.0).mul_add(zoom, pane_cx),
                        40.0f32.mul_add(zoom, pane_cy),
                    ]
                },
                |split| [split.judgment_origin_x(), pane_cy],
            ),
            // HoldsMinesRolls.lua (double): x(-GetNotefieldWidth() + 212), y(-10), zoom(0.8)
            totals: single.map_or_else(
                || step_stats_theme::double_holds_mines_rolls_frame(layout, notefield_width),
                |split| split.holds_mines_rolls_frame(),
            ),
            // Scorebox.lua (double): x(GetNotefieldWidth() - 140), y(-115)
            scorebox: single.map_or_else(
                || step_stats_theme::double_scorebox_frame(layout, notefield_width),
                |split| split.scorebox_frame(),
            ),
            // Time.lua (double): x(-GetNotefieldWidth() + 150), y(75)
            clock: single.map_or_else(
                || {
                    [
                        (-notefield_width + 150.0).mul_add(zoom, pane_cx),
                        75.0f32.mul_add(zoom, pane_cy),
                    ]
                },
                |split| [split.time_base_x(), split.time_base_y()],
            ),
            // DensityGraph.lua (double): graph ActorFrame xy(260, 40), with width
            // calculated as 95% of the side pane in gameplay init.
            graph: single.map_or_else(
                || {
                    step_stats_theme::double_density_graph_rect(
                        layout,
                        screen_w,
                        notefield_width,
                        graph_w,
                    )
                },
                |split| split.graph,
            ),
            peak_nps_zoom: step_stats_theme::song_info_text_zoom(StepStatsPaneLayout {
                sidepane_center_x: pane_cx,
                sidepane_center_y: pane_cy,
                sidepane_width,
                note_field_is_centered: layout.note_field_is_centered,
                is_ultrawide: false,
                banner_data_zoom: zoom,
            }),
        })
    }
}

pub(super) fn push_split_step_stats(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    playfield_center_x: f32,
    centered_single: bool,
) {
    let screen = [screen_width(), screen_height()];
    let is_ultrawide = screen[0] / screen[1].max(1.0) > (21.0 / 9.0);
    if is_ultrawide {
        return;
    }
    if centered_single {
        if is_wide() || state.cols_per_player() > 4 {
            return;
        }
    } else if !is_wide() || state.cols_per_player() <= 4 {
        return;
    }
    let Some(profile) = state.profiles().first() else {
        return;
    };
    let mask = profile.step_statistics;
    if mask.is_empty() {
        return;
    }
    let Some(notefield_width) = notefield_width(state) else {
        return;
    };
    if centered_single && state.num_players() != 1 {
        return;
    }
    let input = SplitPlaceInput {
        screen,
        playfield_center_x,
        centered_single,
        notefield_width,
        graph_w: state.gameplay.density_graph_view().graph_w,
    };
    let Some(place) = parts.split_place.get(input, SplitPlace::new) else {
        return;
    };
    let song = state.presentation();
    let font = gameplay_font_key(state, FontRole::ScreenEval);
    let player_side = gameplay_screen::runtime_profile_side(state, 0);

    let show_pack_info = mask.pack_info_enabled();
    let art = PaneArt {
        panels: Some(place.panels),
        song_banner: mask
            .contains(profile_data::StepStatisticsMask::SONG_BANNER)
            .then_some(place.song_banner),
        pack_banner: (!centered_single && show_pack_info).then_some(place.pack_banner),
        info: place
            .info_slide
            .filter(|_| show_pack_info)
            .map(|slide| SongInfo {
                player: 0,
                description: song
                    .gameplay_stats_text
                    .description_index(0, state.gameplay.total_elapsed_in_screen()),
                show_labels: false,
                zoom: place.info_zoom,
                slide,
            }),
    };
    parts.art.push(actors, art, |actors, art| {
        build_pane_art(actors, song, asset_manager, art);
    });

    step_stats_gifs::push_step_stats_extra(
        actors,
        state,
        0,
        crate::step_stats_gifs::GifRenderParams {
            player_side,
            wide: !centered_single,
            aspect_ratio: place.aspect_ratio,
            pane_x: place.gif[0],
            pane_y: place.gif[1],
            banner_data_zoom: place.zoom,
            note_field_is_centered: place.note_field_is_centered,
        },
    );

    if mask.contains(profile_data::StepStatisticsMask::JUDGMENT_COUNTER) {
        let rows = SplitRows {
            origin: place.counts,
            zoom: 0.8 * place.zoom,
            font,
            total_steps: state.display_totals_for_player(0).total_steps,
            counts: JudgmentCounts::read(state, 0, shows_fa_split(profile)),
            blue_window_label: shows_blue_window_label(profile),
        };
        parts.split_rows.push(actors, rows, |actors, rows| {
            build_split_rows(actors, song, asset_manager, rows);
        });
    }

    if mask.contains(profile_data::StepStatisticsMask::STEP_COUNTS) {
        if profile.display_scorebox {
            push_scorebox(
                actors,
                &mut parts.scorebox,
                state,
                player_side,
                place.scorebox,
            );
        } else {
            let totals = TotalsPane {
                right_x: place.totals.center_x,
                center_y: place.totals.center_y,
                zoom: place.totals.zoom,
                font,
                counts: step_stats_hmr_counts(state, 0),
            };
            parts.totals.push(actors, totals, |actors, totals| {
                build_totals_pane(actors, song, asset_manager, totals);
            });
        }
    }

    if mask.contains(profile_data::StepStatisticsMask::SONG_DURATION) {
        let clock = SplitClock {
            origin: place.clock,
            zoom: place.zoom,
            time: SongClock::read(state, 0),
            timing: LiveTiming::read(state, 0),
            single: place.single,
        };
        parts.split_clock.push(actors, clock, |actors, clock| {
            build_split_clock(actors, song, asset_manager, clock);
        });
    }

    if mask.contains(profile_data::StepStatisticsMask::DENSITY_GRAPH) {
        push_density_graph_at(actors, state, 0, place.graph.x, place.graph.y);
    }

    // Peak NPS text (DensityGraph.lua drives this in SL).
    if mask.contains(profile_data::StepStatisticsMask::PEAK_NPS) {
        push_peak_nps_on_graph(
            actors,
            &mut parts.peak_nps,
            state,
            0,
            player_side,
            place.graph,
            place.peak_nps_zoom,
        );
    }
}

/// Judgment counts left of a centered notefield.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct SplitRows {
    pub(super) origin: [f32; 2],
    pub(super) zoom: f32,
    pub(super) font: &'static str,
    pub(super) total_steps: u32,
    pub(super) counts: JudgmentCounts,
    pub(super) blue_window_label: bool,
}

pub(super) fn build_split_rows(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    rows: &SplitRows,
) {
    let SplitRows {
        origin: [origin_x, origin_y],
        zoom,
        font,
        ..
    } = *rows;
    let numbers_zoom = zoom * 0.5;
    let digit_w = asset_manager
        .with_fonts(|all_fonts| {
            asset_manager.with_font(font, |metrics| {
                glyph_width_scaled(metrics, all_fonts, '0', numbers_zoom)
            })
        })
        .unwrap_or(0.0);
    if digit_w <= 0.0 {
        return;
    }
    let digits = count_digits(rows.total_steps);
    let block_w = digit_w * digits as f32;
    let numbers_x = 1.4f32.mul_add(block_w, origin_x);
    let label_x = (digits.saturating_sub(4) as f32)
        .mul_add(16.0, 80.0)
        .mul_add(zoom, origin_x);
    let row_height = if rows.counts.split { 29.0 } else { 35.0 };
    let palette = song.judgment_palette(rows.counts.player);
    for index in 0..rows.counts.rows() {
        let row = rows.counts.row(&palette, index);
        let JudgmentRow { dim, bright, .. } = row;
        let local_y = (index as f32).mul_add(row_height, -280.0);
        let y = origin_y + (local_y * zoom);
        let label_y = (local_y + 1.0).mul_add(zoom, origin_y);
        let slot = count_text_slot(rows.counts.player, index, false);
        let (dim_text, bright_text) = padded_runs_for_window(row.count, digits, row.disabled, slot);
        let bright_x = (dim_text.len() as f32).mul_add(digit_w, numbers_x);

        if !dim_text.is_empty() {
            actors.push(act!(text:
                font(font): settext(dim_text):
                align(0.0, 0.5): xy(numbers_x, y):
                zoom(numbers_zoom):
                diffuse(dim[0], dim[1], dim[2], dim[3]):
                z(71):
                horizalign(left)
            ));
        }
        if !bright_text.is_empty() {
            actors.push(act!(text:
                font(font): settext(bright_text):
                align(0.0, 0.5): xy(bright_x, y):
                zoom(numbers_zoom):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(71):
                horizalign(left)
            ));
        }

        actors.push(act!(text:
            font("miso"): settext(song.gameplay_stats_text.judgment(row.label)):
            align(1.0, 0.5): horizalign(right):
            xy(label_x, label_y):
            zoom(zoom * 0.833):
            maxwidth(72.0 * zoom):
            diffuse(bright[0], bright[1], bright[2], bright[3]):
            z(71)
        ));

        if rows.blue_window_label && index == 0 {
            let y = 12.0f32.mul_add(zoom, label_y);
            actors.push(act!(text:
                font("miso"): settext(song.gameplay_stats_text.blue_window(rows.counts.player)):
                align(1.0, 0.5): horizalign(right):
                xy(label_x, y):
                zoom(0.6 * zoom):
                maxwidth(72.0 * zoom):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(71)
            ));
        }
    }
}

/// Clock and live timing left of a centered notefield.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct SplitClock {
    pub(super) origin: [f32; 2],
    pub(super) zoom: f32,
    pub(super) time: SongClock,
    pub(super) timing: Option<LiveTiming>,
    pub(super) single: Option<step_stats_theme::CenteredSingleSplitLayout>,
}

pub(super) fn build_split_clock(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    clock: &SplitClock,
) {
    let [base_x, base_y] = clock.origin;
    let zoom = clock.zoom;
    let label_zoom = 0.833 * zoom;
    let SongClock { total, remaining } = clock.time;
    let total_w = cached_game_time_width_for_key(total, 0, asset_manager);

    // Simply Love (Time.lua):
    // label x = 32 + (total_width - 28) == total_width + 4
    let label_x = (total_w + 4.0).mul_add(zoom, base_x);

    let text = &song.gameplay_stats_text;
    let lines = [
        (remaining, 1, &text.time_remaining, base_y),
        (total, 0, &text.time_total, 20.0f32.mul_add(zoom, base_y)),
    ];
    for (time, slot, label, y) in lines {
        actors.push(act!(text:
            font("miso"):
            settext(game_time_text(time.0, time.1, slot)):
            align(-1.2, 0.5):
            xy(base_x, y):
            zoom(zoom):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(71)
        ));
        actors.push(act!(text:
            font("miso"):
            settext(Arc::clone(label)):
            align(1.0, 0.5):
            horizalign(right):
            xy(label_x, 1.0f32.mul_add(zoom, y)):
            zoom(label_zoom):
            diffuse(1.0, 1.0, 1.0, 1.0):
            z(71)
        ));
    }

    if let Some(timing) = &clock.timing {
        let placement =
            step_stats_theme::live_timing_placement(clock.single, label_x, base_y, zoom);
        build_live_timing(actors, timing, placement, label_zoom);
    }
}

