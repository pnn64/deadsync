use super::*;

/// One player's judgment counts as a pane lists them.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct JudgmentCounts {
    pub(super) player: usize,
    /// Both Fantastic windows and the other grades when `split`, else six grades.
    pub(super) counts: [u32; 7],
    pub(super) split: bool,
    pub(super) disabled_windows: [bool; 5],
}

pub(super) struct JudgmentRow {
    pub(super) count: u32,
    pub(super) label: usize,
    pub(super) disabled: bool,
    pub(super) dim: [f32; 4],
    pub(super) bright: [f32; 4],
}

impl JudgmentCounts {
    pub(super) fn read(state: &impl GameplayScreenView, player: usize, split: bool) -> Self {
        let counts = if split {
            let blue_window_ms = state
                .presentation()
                .gameplay_stats_text
                .blue_window_ms(player);
            let wc = state.display_window_counts(player, Some(blue_window_ms), blue_window_ms);
            [wc.w0, wc.w1, wc.w2, wc.w3, wc.w4, wc.w5, wc.miss]
        } else {
            let mut counts = [0; 7];
            for (count, grade) in counts.iter_mut().zip(JUDGMENT_ORDER) {
                *count = state.display_judgment_count(player, grade);
            }
            counts
        };
        Self {
            player,
            counts,
            split,
            disabled_windows: state.profiles()[player].timing_windows.disabled_windows(),
        }
    }

    pub(super) const fn rows(&self) -> usize {
        if self.split { 7 } else { 6 }
    }

    pub(super) fn row(&self, palette: &JudgmentPalette, row: usize) -> JudgmentRow {
        // Both Fantastic windows share a label. Without the split, the white
        // window has no row, but its color still has a place in the palette.
        let (label, color) = if self.split {
            (row.saturating_sub(1), row)
        } else {
            (row, if row == 0 { 0 } else { row + 1 })
        };
        let disabled = self
            .disabled_windows
            .get(label)
            .is_some_and(|&disabled| disabled);
        let [dim, bright] = if disabled {
            [DISABLED_WINDOW_RGBA; 2]
        } else {
            [palette.gameplay_dim[color], palette.colors[color]]
        };
        JudgmentRow {
            count: self.counts[row],
            label,
            disabled,
            dim,
            bright,
        }
    }
}

/// Whether the player sees the two Fantastic windows apart.
pub(super) fn shows_fa_split(profile: &profile_data::Profile) -> bool {
    profile.show_fa_plus_window || profile.custom_fantastic_window
}

pub(super) fn shows_blue_window_label(profile: &profile_data::Profile) -> bool {
    profile.custom_fantastic_window
        || (profile.show_fa_plus_window && profile.fa_plus_10ms_blue_window)
}

pub(super) fn count_digits(total_steps: u32) -> usize {
    let total = total_steps as f32;
    if total > 0.0 {
        (total.log10().floor() as usize + 1).max(4)
    } else {
        4
    }
}

/// The song clock as shown, in whole seconds with its display mode.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct SongClock {
    pub(super) total: (u32, u8),
    pub(super) remaining: (u32, u8),
}

impl SongClock {
    pub(super) fn read(state: &impl GameplayScreenView, player: usize) -> Self {
        let time = step_stats_time_display(state, player);
        let remaining_seconds = (time.total_seconds - time.elapsed_seconds).max(0.0);
        Self {
            total: game_time_key(time.total_seconds, time.total_seconds),
            remaining: game_time_key(remaining_seconds, time.total_seconds),
        }
    }
}

/// The live timing rows a player enabled. Bits make every value equal to itself.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct LiveTiming {
    pub(super) player: usize,
    pub(super) mask: profile_data::LiveTimingStatsMask,
    /// Recent and overall milliseconds per row.
    pub(super) values: [[u32; 2]; 3],
}

impl LiveTiming {
    pub(super) fn read(state: &impl GameplayScreenView, player: usize) -> Option<Self> {
        if player >= state.num_players() {
            return None;
        }
        let profile = &state.profiles()[player];
        let mask = profile.live_timing_stats_mask;
        if !profile.live_timing_stats || live_timing_enabled_count(mask) == 0 {
            return None;
        }
        let LiveTimingSnapshot { recent, all } = state.display_live_timing_stats(player);
        Some(Self {
            player,
            mask,
            values: [
                [recent.mean_ms, all.mean_ms],
                [recent.mean_abs_ms, all.mean_abs_ms],
                [recent.max_abs_ms, all.max_abs_ms],
            ]
            .map(|pair| pair.map(f32::to_bits)),
        })
    }
}

/// The part of the pane that only a new description or layout changes.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct PaneArt {
    pub(super) panels: Option<SplitPanels>,
    pub(super) song_banner: Option<StepStatsSpritePlacement>,
    pub(super) pack_banner: Option<StepStatsSpritePlacement>,
    pub(super) info: Option<SongInfo>,
}

/// Dark panels on both sides of a centered notefield.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct SplitPanels {
    pub(super) inner_x: [f32; 2],
    pub(super) center_y: f32,
    pub(super) size: [f32; 2],
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct SongInfo {
    pub(super) player: usize,
    pub(super) description: usize,
    pub(super) show_labels: bool,
    pub(super) zoom: f32,
    pub(super) slide: StepStatsSongInfoSlide,
}

pub(super) fn build_pane_art(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    art: &PaneArt,
) {
    if let Some(panels) = art.panels {
        for (align_x, x) in [1.0, 0.0].into_iter().zip(panels.inner_x) {
            actors.push(act!(quad:
                align(align_x, 0.5):
                xy(x, panels.center_y):
                zoomto(panels.size[0], panels.size[1]):
                diffuse(0.0, 0.0, 0.0, 0.95):
                z(-80)
            ));
        }
    }
    let banners = [
        (art.song_banner, &song.song_banner_key, -50),
        (art.pack_banner, &song.pack_banner_key, -49),
    ];
    for (placement, key, z) in banners {
        if let Some(placement) = placement
            && let Some(key) = key
        {
            actors.push(act!(sprite(key):
                align(0.5, 0.5): xy(placement.x, placement.y):
                setsize(STEP_STATS_BANNER_W, STEP_STATS_BANNER_H):
                zoom(placement.zoom):
                z(z)
            ));
        }
    }
    if let Some(info) = &art.info {
        build_song_info(actors, song, asset_manager, info);
    }
}

pub(super) fn build_song_info(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    info: &SongInfo,
) {
    let text = &song.gameplay_stats_text;
    let zoom = info.zoom;
    let placement = step_stats_theme::song_info_text_placement(info.slide, info.show_labels, zoom);
    let values = fit_song_info_values(
        asset_manager,
        [
            song.song_full_title.as_ref(),
            text.song_artist.as_ref(),
            song.pack_label.as_ref(),
            text.description(info.player, info.description).as_ref(),
        ],
        zoom,
        placement.values_max_width,
    );
    let row_h = 16.0;
    let first_row_y = info.slide.center_y - row_h * 1.5 * zoom;
    let mut push_row = |text: Arc<str>, x: f32, row: usize| {
        let y = (row_h * row as f32).mul_add(zoom, first_row_y);
        actors.push(act!(text:
            font("miso"): settext(text):
            align(0.0, 0.5): xy(x, y):
            zoom(zoom): z(72):
            horizalign(left)
        ));
    };
    if info.show_labels {
        for row in 0..4 {
            push_row(text.step_info(row), placement.labels_x, row);
        }
    }
    for (row, value) in values.into_iter().enumerate() {
        push_row(value, placement.values_x, row);
    }
}

/// What the side pane's layout depends on.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct SidePlaceInput {
    pub(super) screen: [f32; 2],
    pub(super) playfield_center_x: f32,
    pub(super) player_side: profile_data::PlayerSide,
    pub(super) num_players: usize,
    pub(super) notefield_width: Option<f32>,
    pub(super) graph_w: f32,
    pub(super) show_duration: bool,
    pub(super) live_timing_rows: usize,
}

#[derive(Clone, Copy)]
pub(super) struct SidePlace {
    pub(super) view_proj: Mat4,
    pub(super) wide: bool,
    pub(super) layout: StepStatsPaneLayout,
    pub(super) background: StepStatsPaneRect,
    pub(super) graph: StepStatsGraphRect,
    pub(super) info_zoom: f32,
    pub(super) info_slide: StepStatsSongInfoSlide,
    pub(super) song_banner: StepStatsSpritePlacement,
    pub(super) pack_banner: StepStatsSpritePlacement,
    pub(super) counts_x: f32,
    pub(super) totals: StepStatsFramePlacement,
    pub(super) scorebox: StepStatsFramePlacement,
}

impl SidePlace {
    /// Reads the screen size that `input` carries through the current metrics.
    pub(super) fn new(input: SidePlaceInput) -> Self {
        let SidePlaceInput {
            screen: [screen_w, screen_h],
            player_side,
            num_players,
            ..
        } = input;
        let wide = is_wide();
        let layout = step_stats_pane_layout(
            input.playfield_center_x,
            player_side,
            num_players,
            input.notefield_width,
        );
        let graph = step_stats_theme::density_graph_rect(input.graph_w, layout);
        let info_slide = step_stats_theme::song_info_slide(
            layout,
            player_side,
            wide,
            num_players,
            input.show_duration,
            input.live_timing_rows,
            graph.y,
        );
        Self {
            view_proj: step_stats_theme::pane_view_proj(screen_w, screen_h),
            wide,
            layout,
            background: step_stats_theme::pane_rect(layout, screen_h),
            graph,
            info_zoom: step_stats_theme::song_info_text_zoom(layout),
            info_slide,
            song_banner: step_stats_theme::song_banner_placement(
                layout,
                wide,
                player_side,
                num_players,
            ),
            pack_banner: step_stats_theme::pack_banner_placement(info_slide),
            counts_x: step_stats_theme::judgment_count_center_x(
                layout,
                player_side,
                wide,
                num_players,
            ),
            totals: step_stats_theme::holds_mines_rolls_frame(layout, player_side),
            scorebox: step_stats_theme::scorebox_frame(layout, wide, player_side, num_players),
        }
    }
}

pub fn push_step_stats(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    playfield_center_x: f32,
    player_side: profile_data::PlayerSide,
) {
    let screen = [screen_width(), screen_height()];
    if !step_stats_theme::step_stats_aspect_enabled(screen[0], screen[1]) {
        return;
    }
    let mask = step_stats_mask(state, player_side);
    if mask.is_empty() {
        return;
    }
    let song = state.presentation();
    let num_players = state.num_players();
    let player_idx = step_stats_player_idx(state, player_side);
    let profile = &state.profiles()[player_idx];
    let show_duration = mask.contains(profile_data::StepStatisticsMask::SONG_DURATION);
    let show_judgments = mask.contains(profile_data::StepStatisticsMask::JUDGMENT_COUNTER);
    let live_timing_rows = if (show_judgments || show_duration) && profile.live_timing_stats {
        live_timing_enabled_count(profile.live_timing_stats_mask)
    } else {
        0
    };
    let graph_view = state.gameplay.density_graph_view();
    let place = parts.side_place.get(
        SidePlaceInput {
            screen,
            playfield_center_x,
            player_side,
            num_players,
            notefield_width: notefield_width(state),
            graph_w: graph_view.graph_w,
            show_duration,
            live_timing_rows,
        },
        SidePlace::new,
    );
    let layout = place.layout;
    let font = gameplay_font_key(state, FontRole::ScreenEval);

    let background = place.background;
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy((background.left + background.right) * 0.5, (background.top + background.bottom) * 0.5):
        zoomto(background.right - background.left, background.bottom - background.top):
        diffuse(0.0, 0.0, 0.0, 0.95):
        z(-80)
    ));
    parts.pane.push(actors, place.view_proj, |pane| {
        let show_pack_info = mask.pack_info_enabled();
        let art = PaneArt {
            panels: None,
            song_banner: mask
                .contains(profile_data::StepStatisticsMask::SONG_BANNER)
                .then_some(place.song_banner),
            pack_banner: show_pack_info.then_some(place.pack_banner),
            info: show_pack_info.then(|| SongInfo {
                player: player_idx,
                description: song
                    .gameplay_stats_text
                    .description_index(player_idx, state.gameplay.total_elapsed_in_screen()),
                show_labels: !layout.note_field_is_centered,
                zoom: place.info_zoom,
                slide: place.info_slide,
            }),
        };
        parts.art.push(pane, art, |actors, art| {
            build_pane_art(actors, song, asset_manager, art);
        });
        step_stats_gifs::push_step_stats_extra(
            pane,
            state,
            player_idx,
            crate::step_stats_gifs::GifRenderParams {
                player_side,
                wide: place.wide,
                aspect_ratio: screen[0] / screen[1].max(1.0),
                pane_x: layout.sidepane_center_x,
                pane_y: layout.sidepane_center_y,
                banner_data_zoom: layout.banner_data_zoom,
                note_field_is_centered: layout.note_field_is_centered,
            },
        );
        if show_judgments || show_duration {
            let rows = SideRows {
                layout,
                center_x: place.counts_x,
                player_side,
                font,
                total_steps: state.display_totals_for_player(player_idx).total_steps,
                judgments: show_judgments
                    .then(|| JudgmentCounts::read(state, player_idx, shows_fa_split(profile))),
                blue_window_label: shows_blue_window_label(profile),
                clock: show_duration.then(|| SideClock {
                    time: SongClock::read(state, player_idx),
                    is_failing: state.players()[player_idx].is_failing,
                    timing: LiveTiming::read(state, player_idx),
                    timing_frame: place.scorebox,
                }),
            };
            parts.side_rows.push(pane, rows, |actors, rows| {
                build_side_rows(actors, song, asset_manager, rows);
            });
        }
        if mask.contains(profile_data::StepStatisticsMask::STEP_COUNTS) {
            let right_x = match player_side {
                profile_data::PlayerSide::P1 => place.totals.center_x,
                profile_data::PlayerSide::P2 => {
                    100.0f32.mul_add(place.totals.zoom, place.totals.center_x)
                }
            };
            let totals = TotalsPane {
                right_x,
                center_y: place.totals.center_y,
                zoom: place.totals.zoom,
                font,
                counts: step_stats_hmr_counts(state, player_idx),
            };
            parts.totals.push(pane, totals, |actors, totals| {
                build_totals_pane(actors, song, asset_manager, totals);
            });
            if profile.display_scorebox {
                push_scorebox(
                    pane,
                    &mut parts.scorebox,
                    state,
                    player_side,
                    place.scorebox,
                );
            }
        }
    });

    if mask.contains(profile_data::StepStatisticsMask::DENSITY_GRAPH)
        && graph_view.graph_w > 0.0_f32
        && graph_view.graph_h > 0.0_f32
    {
        push_density_graph_at(actors, state, player_idx, place.graph.x, place.graph.y);
    }
    if mask.contains(profile_data::StepStatisticsMask::PEAK_NPS) {
        push_peak_nps_on_graph(
            actors,
            &mut parts.peak_nps,
            state,
            player_idx,
            player_side,
            place.graph,
            place.info_zoom,
        );
    }
}

pub(super) fn step_stats_pane_layout(
    playfield_center_x: f32,
    player_side: profile_data::PlayerSide,
    num_players: usize,
    notefield_width: Option<f32>,
) -> StepStatsPaneLayout {
    step_stats_theme::pane_layout(StepStatsPaneParams {
        screen_w: screen_width(),
        screen_h: screen_height(),
        screen_center_x: screen_center_x(),
        screen_center_y: screen_center_y(),
        playfield_center_x,
        player_side,
        num_players,
        notefield_width,
        wide: is_wide(),
    })
}

pub fn push_heart_rates(
    actors: &mut Vec<Actor>,
    parts: &mut StepStatsParts,
    state: &impl GameplayScreenView,
    playfield_center_x: f32,
) {
    let elapsed = state.gameplay.total_elapsed_in_screen();
    for player_idx in 0..state.num_players() {
        let side = gameplay_screen::runtime_profile_side(state, player_idx);
        let side_idx = profile_data::player_side_index(side);
        let reading = state.presentation().heart_rate_view.players[side_idx];
        if !reading.configured {
            continue;
        }
        let layout = step_stats_pane_layout(
            playfield_center_x,
            side,
            state.num_players(),
            notefield_width(state),
        );
        let x_sign: f32 = if side == profile_data::PlayerSide::P1 {
            1.0
        } else {
            -1.0
        };
        let centered_single_split =
            centered_single_split_geometry(state, playfield_center_x, notefield_width(state));
        let x = centered_single_split.map_or_else(
            || step_stats_theme::pane_anchor_x(layout, x_sign * 94.0 * layout.banner_data_zoom),
            |split| split.right_panel_center_x,
        );
        let y = 37.0f32.mul_add(-layout.banner_data_zoom, layout.sidepane_center_y);
        let view_proj = step_stats_theme::pane_view_proj(screen_width(), screen_height());
        parts.heart_rates[player_idx].push(actors, view_proj, |actors| {
            heart_rate::push(
                actors,
                reading,
                state.presentation().heart_rate_text.get(side_idx),
                elapsed,
                x,
                y,
                layout.banner_data_zoom,
                72,
            );
        });
    }
}

pub(super) fn centered_single_split_geometry(
    state: &impl GameplayScreenView,
    playfield_center_x: f32,
    notefield_width: Option<f32>,
) -> Option<step_stats_theme::CenteredSingleSplitLayout> {
    if state.num_players() != 1 {
        return None;
    }
    step_stats_theme::centered_single_split_layout(
        screen_center_x(),
        screen_center_y(),
        screen_width(),
        screen_height(),
        playfield_center_x,
        notefield_width?,
        state.gameplay.density_graph_view().graph_w,
    )
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct PeakNps {
    pub(super) player: usize,
    /// Changes with the text.
    pub(super) revision: u32,
    pub(super) align_left: bool,
    pub(super) graph: StepStatsGraphRect,
    pub(super) zoom: f32,
}

pub(super) fn push_peak_nps_on_graph(
    actors: &mut Vec<Actor>,
    fragment: &mut Fragment<PeakNps>,
    state: &impl GameplayScreenView,
    player_idx: usize,
    player_side: profile_data::PlayerSide,
    graph: StepStatsGraphRect,
    zoom: f32,
) {
    if player_idx >= state.num_players() {
        return;
    }

    let text = &state.presentation().gameplay_stats_text;
    let input = PeakNps {
        player: player_idx,
        revision: text.peak_nps_revision,
        align_left: player_side == profile_data::PlayerSide::P2,
        graph,
        zoom,
    };
    fragment.push(actors, input, |actors, &PeakNps { align_left, .. }| {
        let peak_nps_text = text.peak_nps(player_idx);
        let x = if align_left {
            graph.x + PEAK_NPS_GRAPH_PAD
        } else {
            graph.x + graph.w - PEAK_NPS_GRAPH_PAD
        };
        let y = graph.y + PEAK_NPS_GRAPH_PAD;
        let max_w = PEAK_NPS_GRAPH_PAD.mul_add(-2.0, graph.w).max(1.0);

        if align_left {
            actors.push(act!(text:
                font("miso"):
                settext(peak_nps_text):
                align(0.0, 0.0):
                xy(x, y):
                zoom(zoom):
                maxwidth(max_w):
                diffuse(1.0, 1.0, 1.0, PEAK_NPS_ALPHA):
                horizalign(left):
                z(200)
            ));
        } else {
            actors.push(act!(text:
                font("miso"):
                settext(peak_nps_text):
                align(1.0, 0.0):
                xy(x, y):
                zoom(zoom):
                maxwidth(max_w):
                diffuse(1.0, 1.0, 1.0, PEAK_NPS_ALPHA):
                horizalign(right):
                z(200)
            ));
        }
    });
}


// --- Statics for Judgment Counter Display ---

pub(super) const JUDGMENT_ORDER: [JudgeGrade; 6] = [
    JudgeGrade::Fantastic,
    JudgeGrade::Excellent,
    JudgeGrade::Great,
    JudgeGrade::Decent,
    JudgeGrade::WayOff,
    JudgeGrade::Miss,
];

pub(super) fn fit_song_info_values(
    asset_manager: &dyn AssetView,
    values: [&str; 4],
    zoom: f32,
    max_width: f32,
) -> [Arc<str>; 4] {
    let mut fitted = values.map(Arc::from);
    asset_manager.with_fonts(|all_fonts| {
        asset_manager.with_font("miso", |miso_font| {
            let measure = |text: &str| {
                font::measure_line_width_logical(miso_font, text, all_fonts) as f32 * zoom
            };
            for (result, value) in fitted.iter_mut().zip(values) {
                *result = Arc::from(truncate_text_to_width(value, max_width, &measure));
            }
        });
    });
    fitted
}

pub(super) fn truncate_text_to_width(text: &str, max_width: f32, measure: &impl Fn(&str) -> f32) -> String {
    if measure(text) <= max_width {
        return text.to_owned();
    }

    const ELLIPSIS: &str = "...";
    if measure(ELLIPSIS) > max_width {
        return String::new();
    }

    let boundaries = text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect::<Vec<_>>();
    let (mut low, mut high) = (0, boundaries.len() - 1);
    while low < high {
        let middle = (low + high + 1) / 2;
        let candidate = format!("{}{}", &text[..boundaries[middle]], ELLIPSIS);
        if measure(&candidate) <= max_width {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    format!("{}{}", &text[..boundaries[low]], ELLIPSIS)
}


/// Achieved and possible holds, mines, and rolls.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct TotalsPane {
    /// Right edge of the numbers.
    pub(super) right_x: f32,
    pub(super) center_y: f32,
    pub(super) zoom: f32,
    pub(super) font: &'static str,
    pub(super) counts: [(u32, u32); 3],
}

pub(super) fn build_totals_pane(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    pane: &TotalsPane,
) {
    const GRAY: [f32; 4] = deadlib_present::color::rgba_hex("#5A6166");
    const WHITE: [f32; 4] = [1.0; 4];
    // Labels are placed by a fixed character width, as Simply Love does.
    const LABEL_CHAR_WIDTH: f32 = 36.0;

    let TotalsPane {
        right_x,
        center_y,
        zoom,
        font,
        counts,
    } = *pane;
    let largest_count = counts
        .iter()
        .map(|&(achieved, total)| achieved.max(total))
        .max()
        .unwrap_or(0);
    let digits_needed = if largest_count == 0 {
        1
    } else {
        (largest_count as f32).log10().floor() as usize + 1
    };
    let digits = digits_needed.clamp(3, 4);
    let row_height = 28.0 * zoom;
    let value_zoom = 0.4 * zoom;
    let [digit_w, slash_w] = asset_manager
        .with_fonts(|all_fonts| {
            asset_manager.with_font(font, |metrics| {
                ['0', '/'].map(|ch| glyph_width_scaled(metrics, all_fonts, ch, value_zoom))
            })
        })
        .unwrap_or_default();
    if digit_w <= 0.0 {
        return;
    }
    let value_char = |text: Arc<str>, x: f32, y: f32, color: [f32; 4]| {
        act!(text:
            font(font): settext(text):
            align(1.0, 0.5): xy(x, y):
            zoom(value_zoom): diffuse(color[0], color[1], color[2], color[3]): z(70)
        )
    };
    actors.reserve(counts.len() * (digits * 2 + 2));
    for (row, (achieved, total)) in counts.into_iter().enumerate() {
        let y = (row as f32 - 1.0).mul_add(row_height, center_y);
        let mut cursor_x = right_x;
        let mut chars = 1;
        // From the right: the total, a slash, then the achieved count.
        for (count, before_slash) in [(total, true), (achieved, false)] {
            let value = padded_num_text(count, digits);
            let value = value.as_str();
            let dim_len = padded_dim_len(value, count, digits);
            for (place, digit) in value.bytes().rev().enumerate() {
                let color = if value.len() - 1 - place < dim_len {
                    GRAY
                } else {
                    WHITE
                };
                let x = (place as f32).mul_add(-digit_w, cursor_x);
                actors.push(value_char(digit_text(digit), x, y, color));
            }
            cursor_x = (value.len() as f32).mul_add(-digit_w, cursor_x);
            if before_slash {
                actors.push(value_char(SLASH_TEXT.clone(), cursor_x, y, GRAY));
                cursor_x -= slash_w;
            }
            chars += value.len();
        }

        let label_width = chars as f32 * (LABEL_CHAR_WIDTH * value_zoom);
        let label_x = 10.0f32.mul_add(-zoom, right_x - label_width);
        actors.push(act!(text:
            font("miso"): settext(song.gameplay_stats_text.holds_mines_rolls(row)):
            align(1.0, 0.5): xy(label_x, y):
            zoom(0.833 * zoom):
            horizalign(right):
            diffuse(WHITE[0], WHITE[1], WHITE[2], WHITE[3]):
            z(70)
        ));
    }
}

pub(super) fn notefield_width(state: &impl GameplayScreenView) -> Option<f32> {
    if state.cols_per_player() == 0 {
        return None;
    }
    // Simply Love GetNotefieldWidth() parity: dance single/versus are 256
    // and double is 512. This is independent of Mini, Spacing, and noteskin
    // render scale, so step-stat panes do not drift with visual modifiers.
    Some(state.cols_per_player() as f32 * 64.0)
}

/// A score box between two crossfades.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct SteadyScorebox {
    pub(super) side: usize,
    pub(super) revision: u64,
    pub(super) pane: usize,
    pub(super) frame: StepStatsFramePlacement,
    /// Logos are sized from texture dimensions.
    pub(super) texture_generation: u64,
}

pub(super) fn push_scorebox(
    actors: &mut Vec<Actor>,
    fragment: &mut Fragment<SteadyScorebox>,
    state: &impl GameplayScreenView,
    player_side: profile_data::PlayerSide,
    frame: StepStatsFramePlacement,
) {
    let side = profile_data::player_side_index(player_side);
    let plan = state.presentation().scorebox_plan(side);
    let elapsed = state.current_music_time_display();
    let StepStatsFramePlacement {
        center_x,
        center_y,
        zoom,
    } = frame;
    let Some(pane) = plan.steady_pane(elapsed) else {
        plan.push_actors(actors, center_x, center_y, zoom, elapsed);
        return;
    };
    let input = SteadyScorebox {
        side,
        revision: plan.revision(),
        pane,
        frame,
        texture_generation: deadlib_assets::texture_registry_generation(),
    };
    fragment.push(actors, input, |actors, _| {
        plan.push_actors(actors, center_x, center_y, zoom, elapsed);
    });
}

/// Judgment counts, clock, and live timing of the side pane.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct SideRows {
    pub(super) layout: StepStatsPaneLayout,
    pub(super) center_x: f32,
    pub(super) player_side: profile_data::PlayerSide,
    pub(super) font: &'static str,
    pub(super) total_steps: u32,
    pub(super) judgments: Option<JudgmentCounts>,
    pub(super) blue_window_label: bool,
    pub(super) clock: Option<SideClock>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct SideClock {
    pub(super) time: SongClock,
    pub(super) is_failing: bool,
    pub(super) timing: Option<LiveTiming>,
    /// Live timing lines up with the edges of the score box.
    pub(super) timing_frame: StepStatsFramePlacement,
}

/// Where the side pane's number column sits.
#[derive(Clone, Copy)]
pub(super) struct SideNumbers {
    pub(super) x: f32,
    pub(super) digit_w: f32,
    pub(super) digits: usize,
}

pub(super) fn build_side_rows(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    rows: &SideRows,
) {
    let text_base_zoom = rows.layout.banner_data_zoom * 0.8;
    let digit_w = asset_manager
        .with_fonts(|all_fonts| {
            asset_manager.with_font(rows.font, |font| {
                glyph_width_scaled(font, all_fonts, '0', text_base_zoom * 0.5)
            })
        })
        .unwrap_or(0.0);
    if digit_w <= 0.0 {
        return;
    }

    const LABEL_X_OFFSET: f32 = 80.0;
    const LABEL_DIGIT_STEP: f32 = 16.0;
    const NUMBER_TO_LABEL_GAP: f32 = 8.0;
    let x_sign = match rows.player_side {
        profile_data::PlayerSide::P1 => 1.0,
        profile_data::PlayerSide::P2 => -1.0,
    };
    let digits = count_digits(rows.total_steps);
    let extra_digits = digits.saturating_sub(4) as f32;
    let digit_local_width = digit_w / text_base_zoom;
    let label_local_x = LABEL_X_OFFSET + (extra_digits * LABEL_DIGIT_STEP);
    let label_x = (x_sign * label_local_x).mul_add(text_base_zoom, rows.center_x);
    let numbers_local_x = LABEL_X_OFFSET - NUMBER_TO_LABEL_GAP + (extra_digits * digit_local_width);
    let numbers = SideNumbers {
        x: (x_sign * numbers_local_x).mul_add(text_base_zoom, rows.center_x),
        digit_w,
        digits,
    };
    if let Some(counts) = &rows.judgments {
        build_side_judgments(actors, song, rows, counts, numbers, label_x, text_base_zoom);
    }
    if let Some(clock) = &rows.clock {
        build_side_clock(actors, song, asset_manager, rows, clock, numbers);
    }
}

pub(super) fn build_side_judgments(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    rows: &SideRows,
    counts: &JudgmentCounts,
    SideNumbers {
        x: numbers_x,
        digit_w,
        digits,
    }: SideNumbers,
    label_x: f32,
    text_base_zoom: f32,
) {
    let font = rows.font;
    let numbers_zoom = text_base_zoom * 0.5;
    let label_zoom = text_base_zoom * 0.833;
    let row_height = if counts.split { 29.0 } else { 35.0 };
    let palette = song.judgment_palette(counts.player);
    for index in 0..counts.rows() {
        let row = counts.row(&palette, index);
        let JudgmentRow { dim, bright, .. } = row;
        let local_y = (index as f32).mul_add(row_height, -280.0);
        let y = rows.layout.sidepane_center_y + (local_y * text_base_zoom);
        let slot = count_text_slot(counts.player, index, false);
        let (dim_text, bright_text) = padded_runs_for_window(row.count, digits, row.disabled, slot);
        let label_y = 1.0f32.mul_add(text_base_zoom, y);
        let sublabel = (rows.blue_window_label && index == 0).then(|| {
            (
                song.gameplay_stats_text.blue_window(counts.player),
                12.0f32.mul_add(text_base_zoom, label_y),
            )
        });
        let label = song.gameplay_stats_text.judgment(row.label);

        if rows.player_side == profile_data::PlayerSide::P1 {
            let dim_x = (bright_text.len() as f32).mul_add(-digit_w, numbers_x);
            if !bright_text.is_empty() {
                actors.push(act!(text:
                    font(font): settext(bright_text):
                    align(1.0, 0.5): xy(numbers_x, y): zoom(numbers_zoom):
                    diffuse(bright[0], bright[1], bright[2], bright[3]): z(71)
                ));
            }
            if !dim_text.is_empty() {
                actors.push(act!(text:
                    font(font): settext(dim_text):
                    align(1.0, 0.5): xy(dim_x, y):
                    zoom(numbers_zoom):
                    diffuse(dim[0], dim[1], dim[2], dim[3]): z(71)
                ));
            }
            actors.push(act!(text:
                font("miso"): settext(label): align(0.0, 0.5):
                xy(label_x, label_y): zoom(label_zoom):
                maxwidth(72.0 * text_base_zoom): horizalign(left):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(71)
            ));
            if let Some((text, y)) = sublabel {
                actors.push(act!(text:
                    font("miso"): settext(text): align(0.0, 0.5):
                    xy(label_x, y): zoom(text_base_zoom * 0.6):
                    maxwidth(72.0 * text_base_zoom): horizalign(left):
                    diffuse(bright[0], bright[1], bright[2], bright[3]):
                    z(71)
                ));
            }
        } else {
            let bright_x = (dim_text.len() as f32).mul_add(digit_w, numbers_x);
            if !dim_text.is_empty() {
                actors.push(act!(text:
                    font(font): settext(dim_text):
                    align(0.0, 0.5): xy(numbers_x, y): zoom(numbers_zoom):
                    diffuse(dim[0], dim[1], dim[2], dim[3]): z(71):
                    horizalign(left)
                ));
            }
            if !bright_text.is_empty() {
                actors.push(act!(text:
                    font(font): settext(bright_text):
                    align(0.0, 0.5): xy(bright_x, y):
                    zoom(numbers_zoom):
                    diffuse(bright[0], bright[1], bright[2], bright[3]): z(71):
                    horizalign(left)
                ));
            }
            actors.push(act!(text:
                font("miso"): settext(label): align(1.0, 0.5):
                xy(label_x, label_y): zoom(label_zoom):
                maxwidth(72.0 * text_base_zoom): horizalign(right):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(71)
            ));
            if let Some((text, y)) = sublabel {
                actors.push(act!(text:
                    font("miso"): settext(text): align(1.0, 0.5):
                    xy(label_x, y): zoom(text_base_zoom * 0.6):
                    maxwidth(72.0 * text_base_zoom): horizalign(right):
                    diffuse(bright[0], bright[1], bright[2], bright[3]):
                    z(71)
                ));
            }
        }
    }
}

pub(super) fn build_side_clock(
    actors: &mut Vec<Actor>,
    song: &GameplayPresentation,
    asset_manager: &dyn AssetView,
    rows: &SideRows,
    clock: &SideClock,
    numbers: SideNumbers,
) {
    let layout = rows.layout;
    let is_p1 = rows.player_side == profile_data::PlayerSide::P1;
    let time_slot = if is_p1 { 0 } else { 2 };
    let text_zoom = layout.banner_data_zoom * 0.833;
    let local_y = -40.0 * layout.banner_data_zoom;
    let numbers_block_width = (numbers.digits as f32) * numbers.digit_w;
    let (time_x, label_dir) = if is_p1 {
        (numbers.x - numbers_block_width + 2.0, 1.0_f32)
    } else {
        (numbers.x + numbers_block_width - 2.0, -1.0_f32)
    };

    // The layout was tuned for "9:59". A wider time pushes its label along.
    let baseline_width = cached_game_time_width_for_key(
        (9 * 60 + 59, 2),
        GAME_TIME_WIDTH_BASELINE_SLOT,
        asset_manager,
    );
    const LABEL_OFFSET: f32 = 29.0;
    let label_gap = (LABEL_OFFSET - baseline_width).max(4.0_f32);

    let y_total = layout.sidepane_center_y + local_y + 13.0;
    let y_remaining = layout.sidepane_center_y + local_y - 7.0;
    let white = [1.0, 1.0, 1.0, 1.0];
    let remaining_color = if clock.is_failing {
        deadlib_present::color::rgba_hex("#ff3030")
    } else {
        white
    };
    let text = &song.gameplay_stats_text;
    let lines = [
        (
            clock.time.total,
            time_slot,
            &text.time_total,
            y_total,
            white,
        ),
        (
            clock.time.remaining,
            time_slot + 1,
            &text.time_remaining,
            y_remaining,
            remaining_color,
        ),
    ];
    for (time, slot, label, y, color) in lines {
        let value = game_time_text(time.0, time.1, slot);
        let label = Arc::clone(label);
        let width = cached_game_time_width_for_key(time, slot, asset_manager);
        let label_offset = if width > baseline_width {
            width + label_gap
        } else {
            LABEL_OFFSET
        };
        let label_x = label_dir.mul_add(label_offset, time_x);
        if is_p1 {
            actors.push(act!(text: font("miso"): settext(value):
                align(0.0, 0.5): horizalign(left):
                xy(time_x, y):
                z(71):
                diffuse(color[0], color[1], color[2], color[3])
            ));
            actors.push(act!(text: font("miso"): settext(label):
                align(0.0, 0.5): horizalign(left):
                xy(label_x, y + 1.0):
                zoom(text_zoom): z(71):
                diffuse(color[0], color[1], color[2], color[3])
            ));
        } else {
            actors.push(act!(text: font("miso"): settext(value):
                align(1.0, 0.5): horizalign(right):
                xy(time_x, y):
                z(71):
                diffuse(color[0], color[1], color[2], color[3])
            ));
            actors.push(act!(text: font("miso"): settext(label):
                align(1.0, 0.5): horizalign(right):
                xy(label_x, y + 1.0):
                zoom(text_zoom): z(71):
                diffuse(color[0], color[1], color[2], color[3])
            ));
        }
    }

    if let Some(timing) = &clock.timing {
        let frame = clock.timing_frame;
        let half_width = crate::scorebox::SCOREBOX_W * frame.zoom * 0.5;
        let placement = step_stats_theme::StepStatsLiveTimingPlacement::unconstrained(
            frame.center_x - half_width,
            frame.center_x + half_width,
            y_remaining,
            20.0,
        );
        build_live_timing(actors, timing, placement, text_zoom);
    }
}

pub(super) fn build_live_timing(
    actors: &mut Vec<Actor>,
    timing: &LiveTiming,
    placement: step_stats_theme::StepStatsLiveTimingPlacement,
    zoom: f32,
) {
    let compact = live_timing_enabled_count(timing.mask) >= 3;
    let row_h = placement.row_height;
    let row_h = if compact { row_h * 0.68 } else { row_h };
    let zoom = if compact { zoom * 0.82 } else { zoom };
    let first_y = if compact {
        placement.first_y - row_h * 0.12
    } else {
        placement.first_y
    };
    let label_max_w = if compact { 150.0 } else { 170.0 } * zoom;
    let label_max_w = placement
        .max_column_width
        .map_or(label_max_w, |width| label_max_w.min(width));
    let mut row = 0usize;

    for (index, label) in LIVE_TIMING_LABELS.iter().enumerate() {
        if !timing.mask.contains(live_timing_stat_mask(index)) {
            continue;
        }

        let y = first_y + row_h * row as f32;
        let slot = timing.player * LIVE_TIMING_LABELS.len() + index;
        let [recent, all] = timing.values[index].map(f32::from_bits);
        let value = live_timing_pair_text_in_slot(recent, all, slot);
        row += 1;

        actors.push(act!(text: font("miso"): settext(label.clone()):
            align(0.0, 0.5): xy(placement.label_x, y):
            zoom(zoom): maxwidth(label_max_w): horizalign(left):
            diffuse(1.0, 1.0, 1.0, 1.0): z(71)
        ));
        if let Some(max_width) = placement.max_column_width {
            actors.push(act!(text: font("miso"): settext(value):
                align(1.0, 0.5): xy(placement.value_x, y):
                zoom(zoom): maxwidth(max_width): horizalign(right):
                diffuse(1.0, 1.0, 1.0, 1.0): z(71)
            ));
        } else {
            actors.push(act!(text: font("miso"): settext(value):
                align(1.0, 0.5): xy(placement.value_x, y):
                zoom(zoom): horizalign(right):
                diffuse(1.0, 1.0, 1.0, 1.0): z(71)
            ));
        }
    }
}
