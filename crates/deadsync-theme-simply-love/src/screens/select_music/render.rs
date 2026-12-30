use super::*;

#[inline(always)]
pub(super) fn reload_progress(reload: &ReloadUiState) -> (usize, usize, f32) {
    let (done, mut total) = if reload.phase == ContentReloadPhase::ReplayGain {
        (reload.replaygain_done, reload.replaygain_total)
    } else {
        (
            reload.songs_done.saturating_add(reload.courses_done),
            reload.songs_total.saturating_add(reload.courses_total),
        )
    };
    if total < done {
        total = done;
    }
    let mut progress = if total > 0 {
        (done as f32 / total as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if !reload.done && total > 0 && progress >= 1.0 {
        progress = 0.999;
    }
    (done, total, progress)
}

pub(super) fn reload_detail_lines(reload: &ReloadUiState) -> (String, String) {
    (reload.line2.clone(), reload.line3.clone())
}

pub(super) fn push_reload_overlay(actors: &mut Vec<Actor>, reload: &ReloadUiState, active_color_index: i32) {
    let (done, total, progress) = reload_progress(reload);
    let elapsed = reload.phase_started_at.elapsed().as_secs_f32().max(0.0);
    let count_text = if total == 0 {
        String::new()
    } else {
        crate::screens::progress_count_text(done, total)
    };
    let show_speed_row = total > 0;
    let speed_text: Arc<str> = if elapsed > 0.0 && show_speed_row {
        tr_fmt(
            "SelectMusic",
            "LoadingSpeed",
            &[("speed", &format!("{:.1}", done as f32 / elapsed))],
        )
    } else if show_speed_row {
        tr_fmt("SelectMusic", "LoadingSpeed", &[("speed", "0.0")])
    } else {
        Arc::from("")
    };
    let (line2, line3) = reload_detail_lines(reload);
    let fill = color::decorative_rgba(active_color_index);

    let bar_w = widescale(360.0, 520.0);
    let bar_h = RELOAD_BAR_H;
    let bar_cx = screen_center_x();
    let bar_cy = screen_center_y() + 34.0;
    let fill_w = (bar_w - 4.0) * progress.clamp(0.0, 1.0);

    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(0.0, 0.0, 0.0, 0.8):
        z(1450)
    ));
    let phase_label = match reload.phase {
        ContentReloadPhase::Songs => tr("Init", "LoadingSongsText"),
        ContentReloadPhase::Courses => tr("Init", "LoadingCoursesText"),
        ContentReloadPhase::Artwork => tr("Init", "CachingArtworkText"),
        ContentReloadPhase::Noteskins => tr("Init", "CompilingNoteskinsText"),
        ContentReloadPhase::ReplayGain => tr("Init", "AnalyzingLoudnessText"),
    };
    actors.push(act!(text:
        font("miso"):
        settext(if total == 0 { tr("Init", "InitializingText") } else { phase_label }):
        align(0.5, 0.5):
        xy(screen_center_x(), bar_cy - 98.0):
        zoom(1.05):
        horizalign(center):
        z(1451)
    ));
    if !line2.is_empty() {
        actors.push(act!(text:
            font("miso"):
            settext(line2):
            align(0.5, 0.5):
            xy(screen_center_x(), bar_cy - 74.0):
            zoom(0.95):
            maxwidth(screen_width() * 0.9):
            horizalign(center):
            z(1451)
        ));
    }
    if !line3.is_empty() {
        actors.push(act!(text:
            font("miso"):
            settext(line3):
            align(0.5, 0.5):
            xy(screen_center_x(), bar_cy - 50.0):
            zoom(0.95):
            maxwidth(screen_width() * 0.9):
            horizalign(center):
            z(1451)
        ));
    }

    let mut bar_children = Vec::with_capacity(4);
    bar_children.push(act!(quad:
        align(0.5, 0.5):
        xy(bar_w / 2.0, bar_h / 2.0):
        zoomto(bar_w, bar_h):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(0)
    ));
    bar_children.push(act!(quad:
        align(0.5, 0.5):
        xy(bar_w / 2.0, bar_h / 2.0):
        zoomto(bar_w - 4.0, bar_h - 4.0):
        diffuse(0.0, 0.0, 0.0, 1.0):
        z(1)
    ));
    if fill_w > 0.0 {
        bar_children.push(act!(quad:
            align(0.0, 0.5):
            xy(2.0, bar_h / 2.0):
            zoomto(fill_w, bar_h - 4.0):
            diffuse(fill[0], fill[1], fill[2], 1.0):
            z(2)
        ));
    }
    bar_children.push(act!(text:
        font("miso"):
        settext(count_text):
        align(0.5, 0.5):
        xy(bar_w / 2.0, bar_h / 2.0):
        zoom(0.9):
        horizalign(center):
        z(3)
    ));
    actors.push(Actor::Frame {
        align: [0.5, 0.5],
        offset: [bar_cx, bar_cy],
        size: [SizeSpec::Px(bar_w), SizeSpec::Px(bar_h)],
        background: None,
        z: 1451,
        children: bar_children,
    });

    if show_speed_row {
        actors.push(act!(text:
            font("miso"):
            settext(speed_text):
            align(0.5, 0.5):
            xy(screen_center_x(), bar_cy + 36.0):
            zoom(0.9):
            horizalign(center):
            z(1451)
        ));
    }
}


// Fast non-allocating formatters where possible
pub(super) fn format_padded_time(seconds: f32) -> Arc<str> {
    let s = if !seconds.is_finite() || seconds < 0.0 {
        0_u64
    } else {
        seconds as u64
    };
    let key = s.min(u64::from(u32::MAX)) as u32;
    cached_last_text(&PADDED_TIME_LAST, key, || format_padded_time_hashed(key))
}

pub(super) fn format_padded_time_hashed(key: u32) -> Arc<str> {
    cached_text(&PADDED_TIME_CACHE, key, TEXT_CACHE_LIMIT, || {
        let s = u64::from(key);
        let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
        if s < 3600 {
            format!("{m:02}:{sec:02}")
        } else if s < 36000 {
            format!("{h}:{m:02}:{sec:02}")
        } else {
            format!("{h:02}:{m:02}:{sec:02}")
        }
    })
}

pub(super) fn format_chart_length(seconds: i32) -> Arc<str> {
    let key = seconds.max(0);
    cached_last_text(&CHART_LENGTH_LAST, key, || format_chart_length_hashed(key))
}

pub(super) fn format_chart_length_hashed(key: i32) -> Arc<str> {
    cached_text(&CHART_LENGTH_CACHE, key, TEXT_CACHE_LIMIT, || {
        let s = key as u64;
        let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
        if h > 0 {
            format!("{h}:{m:02}:{s:02}")
        } else {
            format!("{m}:{s:02}")
        }
    })
}


pub(super) fn step_artist_values(chart: &ChartData) -> ([&str; 3], usize) {
    let candidates: [&str; 3] = [
        chart.step_artist.as_str(),
        chart.description.as_str(),
        chart.chart_name.as_str(),
    ];
    let mut non_empty = [""; 3];
    let mut count = 0usize;
    for s in candidates {
        if !s.trim().is_empty() && !non_empty[..count].contains(&s) {
            non_empty[count] = s;
            count += 1;
        }
    }
    (non_empty, count)
}

pub(super) fn step_artist_cycle(elapsed: f32) -> usize {
    (elapsed / STEP_ARTIST_CYCLE_SECONDS).floor().max(0.0) as usize
}

/// Selects the step artist display text for a chart, cycling through non-empty
/// values of [`step_artist`, description, `chart_name`] every 2 seconds, matching
/// Simply Love / `ITGMania` behavior.
pub(super) fn step_artist_cycle_text(chart: &ChartData, cycle_elapsed: f32) -> &str {
    let (non_empty, count) = step_artist_values(chart);
    match count {
        0 => "",
        1 => non_empty[0],
        n => {
            let idx = step_artist_cycle(cycle_elapsed) % n;
            non_empty[idx]
        }
    }
}

pub(super) fn step_artist_expanded_text(chart: &ChartData) -> (Arc<str>, usize) {
    let (values, count) = step_artist_values(chart);
    if count == 0 {
        return (cached_str_ref(""), 0);
    }
    let mut text = String::with_capacity(values.iter().take(count).map(|s| s.len() + 1).sum());
    for value in values.iter().take(count) {
        text.push_str(value);
        text.push('\n');
    }
    (cached_str_ref(&text), count)
}

pub(super) fn push_sl_select_music_bg_flash(actors: &mut Vec<Actor>, selection_animation_timer: f32) {
    if selection_animation_timer > SL_BG_FLASH_TOTAL_SECONDS {
        return;
    }
    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(-98):
        sleep(SL_BG_FLASH_SLEEP_SECONDS):
        linear(SL_BG_FLASH_FADE_SECONDS): alpha(0.0):
        linear(0.0): visible(false)
    ));
}

pub(super) fn push_sl_select_music_wheel_cascade_mask(
    actors: &mut Vec<Actor>,
    selection_animation_timer: f32,
) {
    if selection_animation_timer > SL_WHEEL_CASCADE_TOTAL_SECONDS {
        return;
    }
    let n = SL_WHEEL_CASCADE_NUM_VISIBLE_ITEMS;
    let count = SL_WHEEL_CASCADE_ITEM_COUNT;
    actors.reserve(count * 2);

    let slot_spacing = screen_height() / n as f32;
    let item_half_h = slot_spacing * 0.5;
    let x = screen_width().mul_add(0.25, screen_center_x());
    let w = screen_width() * 0.5;

    for i in 1..=count {
        let t_sleep = i as f32 * SL_WHEEL_CASCADE_DELAY_STEP_SECONDS;
        let y_base = slot_spacing * i as f32;

        // upper half mask
        actors.push(act!(quad:
            tweensalt(i):
            align(0.5, 0.5):
            xy(x, SL_WHEEL_CASCADE_ROW_Y_UPPER + y_base):
            zoomto(w, item_half_h):
            diffuse(0.0, 0.0, 0.0, 1.0):
            z(SL_WHEEL_CASCADE_Z):
            cropbottom(0.0):
            sleep(t_sleep):
            linear(SL_WHEEL_CASCADE_REVEAL_SECONDS): cropbottom(1.0): alpha(SL_WHEEL_CASCADE_FINAL_ALPHA):
            linear(0.0): visible(false)
        ));

        // lower half mask
        actors.push(act!(quad:
            tweensalt(i):
            align(0.5, 0.5):
            xy(x, SL_WHEEL_CASCADE_ROW_Y_LOWER + y_base):
            zoomto(w, item_half_h):
            diffuse(0.0, 0.0, 0.0, 1.0):
            z(SL_WHEEL_CASCADE_Z):
            croptop(0.0):
            sleep(t_sleep):
            linear(SL_WHEEL_CASCADE_REVEAL_SECONDS): croptop(1.0): alpha(SL_WHEEL_CASCADE_FINAL_ALPHA):
            linear(0.0): visible(false)
        ));
    }
}


pub(super) fn push_folder_stats_overlay(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    side: profile_data::PlayerSide,
    display_name: &str,
    target_chart_type: &str,
    chart: Option<&ChartData>,
    preferred_difficulty_index: usize,
    is_versus: bool,
) {
    if !state.session.side_joined(side)
        || state.session.side_guest(side)
        || display_name.trim().is_empty()
    {
        return;
    }
    let Some((pack_index, group_name, _)) = selected_group_header_for_folder_stats(state) else {
        return;
    };
    let difficulty = chart
        .map(|c| c.difficulty.as_str())
        .unwrap_or_else(|| folder_stats_preferred_difficulty(preferred_difficulty_index));
    let summary =
        build_folder_stats_summary(state, pack_index, side, target_chart_type, difficulty);

    let not_wide = screen_width() / screen_height().max(1.0) < 16.0 / 9.0;
    let source_w = if not_wide { 314.0 } else { 418.0 };
    let source_h = if not_wide { 123.0 } else { 164.0 };
    let scale = 0.45;
    let frame_w = source_w * scale;
    let frame_h = source_h * scale;
    let x = if is_versus && side == profile_data::PlayerSide::P1 {
        screen_center_x() * 1.305
    } else {
        screen_center_x() * 1.77
    };
    let y = screen_center_y() * 0.3;
    let cx = frame_w * 0.5;
    let cy = frame_h * 0.5;
    let sx = |local_x: f32| local_x.mul_add(scale, cx);
    let sy = |local_y: f32| local_y.mul_add(scale, cy);
    let accent = color::decorative_rgba(state.active_color_index);
    let font_key = machine_font_key(state.policy.machine_font, FontRole::Normal);

    let mut children = Vec::with_capacity(18);
    children.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, cy):
        setsize((source_w + 2.0) * scale, (source_h + 2.0) * scale):
        z(120):
        diffuse(accent[0], accent[1], accent[2], accent[3])
    ));
    children.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, cy):
        setsize(frame_w, frame_h):
        z(121):
        diffuse(0.0, 0.0, 0.0, 1.0)
    ));
    if let Some(key) = state.folder_stats.packs[pack_index]
        .banner_texture_key
        .as_ref()
        && asset_manager.has_texture_key(key)
    {
        children.push(act!(sprite(Arc::clone(key)):
            align(0.5, 0.5):
            xy(cx, cy):
            setsize(frame_w, frame_h):
            z(122)
        ));
    }
    children.push(act!(quad:
        align(0.5, 0.5):
        xy(cx, cy):
        setsize(frame_w, frame_h):
        z(123):
        diffuse(0.0, 0.0, 0.0, 0.8)
    ));

    let folder_zoom = if not_wide { 1.5 } else { 2.0 } * scale;
    let folder_y = if not_wide { -50.0 } else { -60.0 };
    children.push(act!(text:
        font(font_key):
        settext(cached_str_ref(group_name)):
        align(0.5, 0.5):
        xy(cx, sy(folder_y)):
        maxwidth(200.0):
        zoom(folder_zoom):
        z(124):
        diffuse(1.0, 1.0, 1.0, 1.0)
    ));
    children.push(act!(text:
        font(font_key):
        settext(cached_str_ref(display_name)):
        align(0.5, 0.5):
        xy(cx, sy(-20.0)):
        maxwidth(200.0):
        zoom(folder_zoom):
        z(124):
        diffuse(1.0, 1.0, 1.0, 1.0)
    ));

    let total_text = Arc::<str>::from(format!(
        "Total {}: {}/{}",
        score_data::folder_stats_difficulty_label(difficulty),
        summary.passes,
        summary.count_charts
    ));
    children.push(act!(text:
        font(font_key):
        settext(total_text):
        align(0.5, 0.5):
        xy(cx, sy(15.0)):
        zoom((if not_wide { 0.94 } else { 1.25 }) * scale):
        z(124):
        diffuse(1.0, 1.0, 1.0, 1.0)
    ));

    if summary.best_grade > 0 {
        let best_grade = f32::from(summary.best_grade);
        let column_w = if not_wide {
            310.0 / best_grade
        } else {
            400.0 / best_grade
        };
        let grade_y = if not_wide { 45.0 } else { 52.0 };
        let count_dx = if not_wide { 15.0 } else { 20.0 };
        let icon_dx = if not_wide { -15.0 } else { -20.0 };
        let count_zoom = if not_wide { 1.05 } else { 1.4 } * scale;
        let icon_zoom = if not_wide { 0.38 } else { 0.5 } * scale;
        for bucket in 0..score_data::FOLDER_STATS_STAR_BUCKETS {
            let required_grade = (score_data::FOLDER_STATS_STAR_BUCKETS - bucket) as u8;
            if summary.best_grade < required_grade {
                continue;
            }
            let column_ix =
                bucket as f32 - (score_data::FOLDER_STATS_STAR_BUCKETS as f32 - best_grade) + 0.5;
            let base_x = -(column_w * best_grade * 0.5) + column_w * column_ix;
            children.push(act!(text:
                font(font_key):
                settext(cached_u32_text(summary.star_counts[bucket])):
                align(0.5, 0.5):
                xy(sx(base_x + count_dx), sy(grade_y)):
                zoom(count_zoom):
                z(124):
                diffuse(1.0, 1.0, 1.0, 1.0)
            ));
            let mut grade_actor = act!(sprite("grades/grades 1x19.png"):
                align(0.5, 0.5):
                xy(sx(base_x + icon_dx), sy(grade_y)):
                zoom(icon_zoom):
                z(124):
                visible(true)
            );
            if let Actor::Sprite { cell, .. } = &mut grade_actor {
                *cell = Some((bucket as u32, u32::MAX));
            }
            children.push(grade_actor);
        }
    }

    actors.push(Actor::Frame {
        align: [0.0, 0.0],
        offset: [x - frame_w * 0.5, y - frame_h * 0.5],
        size: [SizeSpec::Px(frame_w), SizeSpec::Px(frame_h)],
        background: None,
        z: 118,
        children,
    });
}

#[inline(always)]
pub(super) const fn solo_runtime_side(
    play_style: profile_data::PlayStyle,
    session_side: profile_data::PlayerSide,
) -> profile_data::PlayerSide {
    if profile_data::runtime_player_is_p2(play_style, session_side) {
        profile_data::PlayerSide::P2
    } else {
        profile_data::PlayerSide::P1
    }
}


#[inline(always)]
pub(super) fn banner_texture_key(state: &State) -> Arc<str> {
    if state.policy.media.show_banners {
        state.current_banner_key.clone()
    } else {
        fallback_banner_key(state.active_color_index)
    }
}

pub(super) fn push_flat_breakdown_child(
    out: &mut Vec<Actor>,
    mut actor: Actor,
    parent_x: f32,
    parent_y: f32,
    parent_z: i16,
) {
    match &mut actor {
        Actor::Sprite { offset, z, .. }
        | Actor::Text { offset, z, .. }
        | Actor::Mesh { offset, z, .. } => {
            offset[0] += parent_x;
            offset[1] += parent_y;
            *z = parent_z.saturating_add(*z);
        }
        _ => unreachable!("breakdown panels only contain sprite, text, and mesh children"),
    }
    out.push(actor);
}

pub(super) fn push_heart_rates(
    actors: &mut Vec<Actor>,
    view: heart_rate::HeartRateView,
    elapsed: f32,
    solo_side: profile_data::PlayerSide,
    is_versus: bool,
    chart_info_cx: f32,
    panel_w: f32,
    single_pattern_y: f32,
) {
    if !is_wide() {
        return;
    }
    let slots = [
        Some((
            if is_versus {
                profile_data::PlayerSide::P1
            } else {
                solo_side
            },
            if is_versus {
                screen_center_y() + 23.0
            } else {
                single_pattern_y
            },
        )),
        is_versus.then_some((profile_data::PlayerSide::P2, screen_center_y() + 111.0)),
    ];
    let panel_left = panel_w.mul_add(-0.5, chart_info_cx);
    // The BPM text extends to the right of the heart, so offset the anchor to
    // center the complete three-digit readout within the left gutter.
    let x = (panel_left * 0.5 - 11.0).max(12.0);
    for (side, y) in slots.into_iter().flatten() {
        let reading = view.players[profile_data::player_side_index(side)];
        if reading.configured && reading.connected {
            heart_rate::push(
                actors,
                reading,
                heart_rate::text(reading.bpm),
                elapsed,
                x,
                y,
                0.8,
                121,
            );
        }
    }
}


/// The selected wheel row and its charts. The addresses belong to songs that the
/// panel holds on to.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct PanelSelection {
    pub(super) wheel_content_generation: u64,
    pub(super) entries: (usize, usize),
    pub(super) selected_index: usize,
    pub(super) focused_song: usize,
    pub(super) charts: [usize; 2],
    pub(super) preferred_difficulty: [usize; 2],
}

impl PanelSelection {
    pub(super) fn new(state: &State, charts: [Option<&ChartData>; 2]) -> Self {
        Self {
            wheel_content_generation: state.wheel_content_generation,
            entries: (address(state.entries.as_slice()), state.entries.len()),
            selected_index: state.selected_index,
            focused_song: focused_song(state).map_or(0, |song| address(&**song)),
            charts: charts.map(|chart| chart.map_or(0, address)),
            preferred_difficulty: [
                state.preferred_difficulty_index,
                state.p2_preferred_difficulty_index,
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct HeaderInput {
    pub(super) screen: PanelScreen,
    pub(super) visual_policy: crate::views::SimplyLoveVisualPolicyView,
    pub(super) session: SelectMusicSessionView,
    pub(super) names: [usize; 2],
    pub(super) avatars: [usize; 2],
    pub(super) chip: Option<request_chip::RequestChip>,
    pub(super) active_color_index: i32,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) timers: [Option<u64>; 2],
    pub(super) stage_number: Option<usize>,
    pub(super) banner: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct FolderStatsInput {
    pub(super) screen: PanelScreen,
    pub(super) selection: PanelSelection,
    pub(super) session: SelectMusicSessionView,
    pub(super) names: [usize; 2],
    pub(super) sort_mode: WheelSortMode,
    pub(super) active_color_index: i32,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
}

/// One side of the pane under the chart panels.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct PaneScoresInput {
    pub(super) presentation: u64,
    pub(super) online_active: bool,
    pub(super) show_ex_score: bool,
    pub(super) chart_matches: bool,
    pub(super) within_loading_grace: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct ChartPanelsInput {
    pub(super) screen: PanelScreen,
    pub(super) selection: PanelSelection,
    pub(super) session: SelectMusicSessionView,
    pub(super) presentation: crate::views::SelectMusicPresentationPolicyView,
    pub(super) active_color_index: i32,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) random_bpm_cycle: Option<u32>,
    pub(super) step_artist_cycle: usize,
    pub(super) displayed_charts: [Option<(usize, usize)>; 2],
    pub(super) graphs: [usize; 2],
    pub(super) markers: [bool; 2],
    pub(super) pattern_info: [bool; 2],
    pub(super) allow_gs_fetch: bool,
    pub(super) scores: [PaneScoresInput; 2],
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct WheelInput {
    pub(super) screen: PanelScreen,
    pub(super) selection: PanelSelection,
    pub(super) session: SelectMusicSessionView,
    pub(super) presentation: crate::views::SelectMusicPresentationPolicyView,
    pub(super) policy: crate::views::SelectMusicWheelPolicyView,
    pub(super) song_select_bg_mode: deadsync_config::theme::SelectMusicSongSelectBgMode,
    pub(super) active_color_index: i32,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) chart_cache: (usize, &'static str, usize),
    pub(super) selected_steps: [usize; 2],
    pub(super) offset_from_selection: f32,
    pub(super) sort_mode: WheelSortMode,
    pub(super) runtime_revision: u64,
    pub(super) item_bg_revision: u64,
    pub(super) expanded: [usize; 2],
    pub(super) new_packs: usize,
}

/// The parts of this screen that mostly stand still. Each is composed again only
/// when its input changes.
#[derive(Default)]
pub(super) struct SelectMusicPanels {
    pub(super) header: Panel<HeaderInput, (SelectMusicProfileView, Arc<str>)>,
    pub(super) folder_stats: Panel<FolderStatsInput, (SelectMusicProfileView, Option<Arc<SongData>>)>,
    pub(super) charts: Panel<ChartPanelsInput, ChartPanelsHold, usize>,
    pub(super) wheel: Panel<WheelInput, WheelHold, music_wheel::Pulse>,
}

pub(super) type ChartPanelsHold = (
    Option<Arc<SongData>>,
    [Option<DisplayedChart>; 2],
    [Option<Arc<[MeshVertex]>>; 2],
);
pub(super) type WheelHold = ([Option<Arc<SongData>>; 2], [Option<Arc<str>>; 2]);

pub(super) fn step_artist_expanded(state: &State) -> bool {
    !state.session.play_style.is_versus()
        && matches!(
            state.policy.presentation.step_artist_box_mode,
            deadsync_config::theme::SelectMusicStepArtistBoxMode::Expanded
        )
}

pub(super) fn chart_panel_width() -> f32 {
    if is_wide() { 286.0 } else { 276.0 }
}

pub(super) fn chart_panel_center_x() -> f32 {
    screen_center_x() - 182.0 - if is_wide() { 5.0 } else { 0.0 }
}

pub(super) fn chart_graph_left() -> f32 {
    0.5f32.mul_add(-chart_panel_width(), chart_panel_center_x())
}

pub(super) fn single_pattern_panel_y(step_artist_expanded: bool, is_p2_single: bool) -> f32 {
    screen_center_y()
        + if step_artist_expanded {
            if is_p2_single { 28.0 } else { 120.0 }
        } else if is_p2_single {
            23.0
        } else {
            111.0
        }
}

pub(super) fn steps_list_center() -> [f32; 2] {
    [screen_center_x() - 26.0, screen_center_y() + 67.0]
}

pub(super) fn selected_difficulty_rows(
    state: &State,
) -> (
    [SelectMusicDifficultyRow<'_>; SELECT_MUSIC_DIFFICULTY_ROWS],
    [usize; MAX_PLAYERS],
) {
    let song = match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song),
        _ => None,
    };
    difficulty_rows(state, song)
}

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    stage_number: usize,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    actors.reserve(256);
    state.labels.borrow_mut().sync();
    let side = state.session.player_side;
    let play_style = state.session.play_style;
    let solo_side = solo_runtime_side(play_style, side);
    let is_p2_single = profile_data::is_single_p2_side(play_style, side);
    let is_versus = play_style.is_versus();
    let charts = immediate_selected_charts(state, play_style);
    let screen = PanelScreen::current(asset_manager);
    let selection = PanelSelection::new(state, charts);
    let panels = &mut *state.panels.borrow_mut();

    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            alpha_mul: 1.0,
            visual_policy: visual_policy.music_selection_background(),
        },
    );
    push_sl_select_music_bg_flash(actors, state.selection_animation_timer);

    push_header_panel(
        &mut panels.header,
        actors,
        state,
        asset_manager,
        screen,
        stage_number,
        visual_policy,
    );
    push_cdtitle(actors, state, asset_manager);
    push_music_rate_banner(actors, state.session.music_rate);
    if state.policy.media.show_folder_stats {
        panels.folder_stats.push(
            actors,
            FolderStatsInput {
                screen,
                selection,
                session: state.session,
                names: state
                    .profiles
                    .display_names
                    .each_ref()
                    .map(|name| address(&**name)),
                sort_mode: state.sort_mode,
                active_color_index: state.active_color_index,
                machine_font: state.policy.machine_font,
            },
            || (state.profiles.clone(), focused_song(state).cloned()),
            |actors, _| push_folder_stats(actors, state, asset_manager, charts),
            |(), _| {},
        );
    }
    push_chart_panels_panel(
        &mut panels.charts,
        actors,
        state,
        asset_manager,
        screen,
        selection,
        charts,
    );
    push_heart_rates(
        actors,
        state.heart_rate_view,
        state.session_elapsed,
        solo_side,
        is_versus,
        chart_panel_center_x(),
        chart_panel_width(),
        single_pattern_panel_y(step_artist_expanded(state), is_p2_single),
    );

    let selection_animation_beat = selection_anim_beat(state);
    push_wheel_panel(
        &mut panels.wheel,
        actors,
        state,
        screen,
        selection,
        selection_animation_beat,
    );
    push_sl_select_music_wheel_cascade_mask(actors, state.selection_animation_timer);
    push_scoreboxes(actors, state, charts);
    push_difficulty_arrows(actors, state, selection_animation_beat);

    push_select_music_overlays(actors, state, asset_manager, visual_policy, true, None);
}

pub(super) fn push_header_panel(
    panel: &mut Panel<HeaderInput, (SelectMusicProfileView, Arc<str>)>,
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    screen: PanelScreen,
    stage_number: usize,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    let presentation = state.policy.presentation;
    let profiles = &state.profiles;
    let chip = requests::chip(state);
    let banner = banner_texture_key(state);
    let input = HeaderInput {
        screen,
        visual_policy,
        session: state.session,
        names: profiles
            .display_names
            .each_ref()
            .map(|name| address(&**name)),
        avatars: profiles
            .avatar_texture_keys
            .each_ref()
            .map(|key| key.as_deref().map_or(0, address)),
        chip: chip.map(request_chip::RequestChip::at_rest),
        active_color_index: state.active_color_index,
        machine_font: state.policy.machine_font,
        timers: [
            Some(state.session_timer.second()),
            presentation
                .show_gameplay_timer
                .then(|| state.gameplay_timer.second()),
        ],
        stage_number: presentation.show_stage_display.then_some(stage_number),
        banner: address(&*banner),
    };
    panel.push(
        actors,
        input,
        || (profiles.clone(), Arc::clone(&banner)),
        |actors, _| {
            push_header(
                actors,
                state,
                asset_manager,
                stage_number,
                visual_policy,
                chip,
                &banner,
            );
        },
        |(), _| {},
    );
}

/// The bars, the pending-requests chip, the timers, the pads and the banner.
pub(super) fn push_header(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    stage_number: usize,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
    chip: Option<request_chip::RequestChip>,
    banner: &Arc<str>,
) {
    let labels = state.labels.borrow();
    let presentation = state.policy.presentation;
    let players = std::array::from_fn(|idx| screen_bars::Player {
        joined: state.session.joined[idx],
        guest: state.session.guest[idx],
        display_name: &state.profiles.display_names[idx],
        avatar_texture_key: state.profiles.avatar_texture_keys[idx].as_deref(),
    });
    screen_bars::push(actors, labels.title.as_ref(), players, visual_policy);
    if let Some(chip) = chip {
        screen_bars::push_request_chip(
            actors,
            players,
            chip,
            color::simply_love_rgba(state.active_color_index),
            asset_manager,
        );
    }

    // Timer (zmod parity: optional gameplay timer to the right of session timer).
    actors.push(timers::build_session(
        &state.session_timer,
        state.policy.machine_font,
    ));
    if presentation.show_stage_display {
        actors.push(screen_bars::build_stage_display(
            stage_number,
            state.policy.machine_font,
        ));
    }
    if presentation.show_gameplay_timer {
        actors.push(timers::build_gameplay(
            &state.gameplay_timer,
            state.policy.machine_font,
        ));
    }

    // Pads
    {
        actors.push(mode_pads::build_label("DS", state.policy.machine_font));
        actors.extend(mode_pads::build(
            state.session.play_style,
            state.session.joined,
        ));
    }

    // Banner
    let [banner_zoom, banner_cx, banner_cy] = banner_layout();
    actors.push(shared_banner::sprite(
        Arc::clone(banner),
        banner_cx,
        banner_cy,
        BANNER_NATIVE_WIDTH,
        BANNER_NATIVE_HEIGHT,
        banner_zoom,
        51,
    ));
}

pub(super) fn banner_layout() -> [f32; 3] {
    if is_wide() {
        [0.7655, screen_center_x() - 170.0, 96.0]
    } else {
        [0.75, screen_center_x() - 166.0, 96.0]
    }
}

pub(super) fn push_cdtitle(actors: &mut Vec<Actor>, state: &State, asset_manager: &dyn AssetView) {
    let [banner_zoom, banner_cx, banner_cy] = banner_layout();
    if state.policy.media.show_cdtitles
        && let Some(cdtitle_key) = state.current_cdtitle_key.as_ref()
        && asset_manager.has_texture_key(cdtitle_key)
        && let Some(tex) = deadlib_assets::texture_dims(cdtitle_key)
    {
        let (cols, rows) = deadlib_assets::sprite_sheet_dims(cdtitle_key);
        let cols = cols.max(1);
        let rows = rows.max(1);
        let frame_w = (tex.w.max(1) as f32) / cols as f32;
        let frame_h = (tex.h.max(1) as f32) / rows as f32;
        let dim1 = frame_w.max(frame_h);
        let dim2 = frame_w.min(frame_h).max(1.0);
        let ratio = (dim1 / dim2).max(CDTITLE_RATIO_MIN);
        let to_scale = dim1.max(1.0);
        let cdtitle_x = CDTITLE_OFFSET_X.mul_add(banner_zoom, banner_cx);
        let cdtitle_y = CDTITLE_OFFSET_Y.mul_add(banner_zoom, banner_cy);
        let cdtitle_zoom = (CDTITLE_ZOOM_BASE / to_scale) * ratio * banner_zoom;
        let cdtitle_rot =
            360.0 * (state.cdtitle_spin_elapsed / CDTITLE_SPIN_SECONDS).clamp(0.0, 1.0);
        let total_frames = cols.saturating_mul(rows).max(1);
        let cdtitle_frame = if total_frames > 1 {
            ((state.cdtitle_anim_elapsed / CDTITLE_FRAME_DELAY_SECONDS)
                .floor()
                .max(0.0) as u32)
                % total_frames
        } else {
            0
        };
        actors.push(act!(sprite(cdtitle_key.clone()): align(0.5, 0.5): xy(cdtitle_x, cdtitle_y): zoom(cdtitle_zoom): rotationy(cdtitle_rot): setstate(cdtitle_frame): z(101)));
    }
}

pub(super) fn push_music_rate_banner(actors: &mut Vec<Actor>, music_rate: f32) {
    let [banner_zoom, banner_cx, banner_cy] = banner_layout();
    if (music_rate - 1.0).abs() > 0.001 {
        let text = cached_music_rate_banner_text(music_rate);
        actors.push(act!(quad: align(0.5, 0.5): xy(banner_cx, 75.0f32.mul_add(banner_zoom, banner_cy)): setsize(BANNER_NATIVE_WIDTH * banner_zoom, 14.0 * banner_zoom): z(52): diffuse(0.117, 0.156, 0.184, 0.8)));
        actors.push(act!(text: font("miso"): settext(text): align(0.5, 0.5): xy(banner_cx, 75.0f32.mul_add(banner_zoom, banner_cy)): zoom(0.85 * banner_zoom): shadowlength(1.0): z(53): diffuse(1.0, 1.0, 1.0, 1.0)));
    }
}

pub(super) fn push_folder_stats(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    [immediate_chart_p1, immediate_chart_p2]: [Option<&ChartData>; 2],
) {
    let play_style = state.session.play_style;
    let solo_side = solo_runtime_side(play_style, state.session.player_side);
    let is_versus = play_style.is_versus();
    let target_chart_type = play_style.chart_type();
    if is_versus {
        push_folder_stats_overlay(
            actors,
            state,
            asset_manager,
            profile_data::PlayerSide::P1,
            state.profiles.display_name(profile_data::PlayerSide::P1),
            target_chart_type,
            immediate_chart_p1,
            state.preferred_difficulty_index,
            true,
        );
        push_folder_stats_overlay(
            actors,
            state,
            asset_manager,
            profile_data::PlayerSide::P2,
            state.profiles.display_name(profile_data::PlayerSide::P2),
            target_chart_type,
            immediate_chart_p2,
            state.p2_preferred_difficulty_index,
            true,
        );
    } else {
        push_folder_stats_overlay(
            actors,
            state,
            asset_manager,
            solo_side,
            state.profiles.display_name(solo_side),
            target_chart_type,
            immediate_chart_p1,
            state.preferred_difficulty_index,
            false,
        );
    }
}

/// Places a preview marker built on an earlier frame.
pub(super) fn move_preview_marker(actor: &mut Actor, marker: Option<PreviewMarker>, graph_left: f32) {
    if let (Some(marker), Actor::Sprite { offset, size, .. }) = (marker, actor) {
        offset[0] = marker.x + graph_left;
        size[0] = SizeSpec::Px(marker.width);
    }
}

pub(super) fn push_chart_panels_panel(
    panel: &mut Panel<ChartPanelsInput, ChartPanelsHold, usize>,
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    screen: PanelScreen,
    selection: PanelSelection,
    charts: [Option<&ChartData>; 2],
) {
    let allow_gs_fetch = allow_gs_fetch_for_selection(state);
    let displayed = [
        state.displayed_chart_p1.as_ref(),
        state.displayed_chart_p2.as_ref(),
    ];
    let graphs = [&state.current_graph_mesh, &state.current_graph_mesh_p2];
    let preview_sec = if state.policy.media.show_preview_marker {
        preview_song_sec(state)
    } else {
        None
    };
    let markers = displayed.map(|chart| preview_marker(chart, preview_sec, chart_panel_width()));
    let solo_side = solo_runtime_side(state.session.play_style, state.session.player_side);
    let input = ChartPanelsInput {
        screen,
        selection,
        session: state.session,
        presentation: state.policy.presentation,
        active_color_index: state.active_color_index,
        machine_font: state.policy.machine_font,
        random_bpm_cycle: charts[0]
            .is_some_and(|chart| matches!(chart.display_bpm, Some(ChartDisplayBpm::Random)))
            .then(|| random_bpm_cycle(state.session_elapsed)),
        step_artist_cycle: step_artist_cycle(state.session_elapsed - state.step_artist_cycle_base),
        displayed_charts: displayed
            .map(|chart| chart.map(|chart| (address(&*chart.song), chart.chart_ix))),
        graphs: graphs.map(|graph| graph.as_deref().map_or(0, address)),
        markers: markers.map(|marker| marker.is_some()),
        pattern_info: state.pattern_info.visible,
        allow_gs_fetch,
        scores: std::array::from_fn(|side_index| {
            let runtime = &state.scoreboxes[side_index];
            let chart = if state.session.play_style.is_versus() {
                charts[side_index]
            } else if side_index == profile_data::player_side_index(solo_side) {
                charts[0]
            } else {
                None
            };
            PaneScoresInput {
                presentation: state.scorebox_presentation[side_index].revision(),
                online_active: runtime.online_active,
                show_ex_score: runtime.show_ex_score,
                chart_matches: runtime.chart_hash.as_deref()
                    == chart.map(|chart| chart.short_hash.as_str()),
                within_loading_grace: state.scorebox_fetch_phase[side_index]
                    .within_loading_grace(state.selection_animation_timer),
            }
        }),
    };
    let graph_left = chart_graph_left();
    panel.push(
        actors,
        input,
        || {
            (
                focused_song(state).cloned(),
                displayed.map(Option::<&DisplayedChart>::cloned),
                graphs.map(Clone::clone),
            )
        },
        |actors, moving| {
            push_chart_panels(actors, moving, state, asset_manager, charts, markers);
        },
        |&side, actor| move_preview_marker(actor, markers[side], graph_left),
    );
}

/// The song and chart panels left of the wheel. `moving` names the preview
/// markers by their index.
pub(super) fn push_chart_panels(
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

pub(super) fn push_wheel_panel(
    panel: &mut Panel<WheelInput, WheelHold, music_wheel::Pulse>,
    actors: &mut Vec<Actor>,
    state: &State,
    screen: PanelScreen,
    selection: PanelSelection,
    selection_animation_beat: f32,
) {
    let expanded = [&state.expanded_series_name, &state.expanded_pack_name];
    let input = WheelInput {
        screen,
        selection,
        session: state.session,
        presentation: state.policy.presentation,
        policy: state.policy.wheel,
        song_select_bg_mode: state.policy.media.song_select_bg_mode,
        active_color_index: state.active_color_index,
        machine_font: state.policy.machine_font,
        chart_cache: (
            state.cached_song.as_deref().map_or(0, address),
            state.cached_chart_type,
            state
                .cached_edits
                .as_ref()
                .map_or(0, |edits| edits.indices.len()),
        ),
        selected_steps: [state.selected_steps_index, state.p2_selected_steps_index],
        offset_from_selection: state.wheel_offset_from_selection,
        sort_mode: state.sort_mode,
        runtime_revision: state.music_wheel_revision,
        item_bg_revision: state.wheel_item_bg_revision,
        expanded: expanded.map(|name| name.as_deref().map_or(0, address)),
        // Names only ever leave this set while the screen is open.
        new_packs: state.new_pack_names.len(),
    };
    let clock =
        music_wheel::PulseClock::at(state.selection_animation_timer, selection_animation_beat);
    panel.push(
        actors,
        input,
        || {
            (
                [focused_song(state).cloned(), state.cached_song.clone()],
                expanded.map(Clone::clone),
            )
        },
        |actors, moving| {
            push_steps_and_wheel(actors, moving, state, selection_animation_beat, &clock);
        },
        |pulse, actor| pulse.update(&clock, actor),
    );
}

pub(super) fn push_steps_and_wheel(
    actors: &mut Vec<Actor>,
    moving: &mut Moving<music_wheel::Pulse>,
    state: &State,
    selection_animation_beat: f32,
    clock: &music_wheel::PulseClock,
) {
    let presentation = state.policy.presentation;
    // Steps Display List
    let [lst_cx, lst_cy] = steps_list_center();
    actors.push(act!(quad: align(0.5, 0.5): xy(lst_cx, lst_cy): setsize(32.0, 152.0): z(120): diffuse(UI_BOX_BG_COLOR[0], UI_BOX_BG_COLOR[1], UI_BOX_BG_COLOR[2], UI_BOX_BG_COLOR[3])));

    let (difficulty_rows, _) = selected_difficulty_rows(state);
    for (slot, row) in difficulty_rows.into_iter().enumerate() {
        let y = (slot as i32 - 2) as f32 * 30.0;
        actors.push(act!(quad: align(0.5, 0.5): xy(lst_cx, lst_cy + y): setsize(28.0, 28.0): z(121): diffuse(0.059, 0.059, 0.059, 1.0)));
        if let Some(chart) = row.chart {
            let c = color::difficulty_rgba_with_scheme(
                &chart.difficulty,
                state.active_color_index,
                presentation.difficulty_color_scheme,
            );
            actors.push(act!(text: font(machine_font_key(state.policy.machine_font, FontRole::Header)): settext(cached_u32_text(chart.meter)): align(0.5, 0.5): xy(lst_cx, lst_cy + y): zoom(0.45): z(122): diffuse(c[0], c[1], c[2], 1.0)));
        }
    }

    // Music Wheel
    music_wheel::push_moving(
        actors,
        &music_wheel::MusicWheelParams {
            machine_font: state.policy.machine_font,
            entries: &state.entries,
            selected_index: state.selected_index,
            position_offset_from_selection: state.wheel_offset_from_selection,
            selection_animation_timer: state.selection_animation_timer,
            selection_animation_beat,
            color_pack_headers: matches!(
                state.sort_mode,
                WheelSortMode::Series | WheelSortMode::Group
            ),
            pack_color_indices: Some(&state.pack_color_indices),
            song_box_color: None,
            song_text_color: None,
            song_text_color_overrides: None,
            show_pack_sync: presentation.pack_ini_offsets,
            show_golf_pars: presentation.show_golf_pars,
            show_music_wheel_grades: state.policy.wheel.show_grades,
            show_music_wheel_lamps: state.policy.wheel.show_lamps,
            itl_rank_mode: state.policy.wheel.itl_rank_mode,
            show_itl_points: state.policy.wheel.show_itl_points,
            song_select_bg_mode: state.policy.media.song_select_bg_mode,
            song_select_bg_paths: &state.last_requested_wheel_item_bg_paths,
            song_select_bg_texture_keys: &state.wheel_item_bg_texture_keys,
            expanded_series_name: state.expanded_series_name.as_deref(),
            expanded_pack_name: state.expanded_pack_name.as_deref(),
            new_pack_names: matches!(
                state.sort_mode,
                WheelSortMode::Series | WheelSortMode::Group
            )
            .then_some(&state.new_pack_names),
            default_sync_offset: presentation.default_sync_offset,
            runtime: &state.music_wheel,
        },
        clock,
        moving,
    );
}

pub(super) fn push_scoreboxes(actors: &mut Vec<Actor>, state: &State, charts: [Option<&ChartData>; 2]) {
    let play_style = state.session.play_style;
    let solo_side = solo_runtime_side(play_style, state.session.player_side);
    let is_versus = play_style.is_versus();
    let selected_chart_hashes = charts.map(|chart| chart.map(|chart| chart.short_hash.as_str()));
    let allow_gs_fetch = allow_gs_fetch_for_selection(state);
    let presentation = state.policy.presentation;
    // GrooveStats scorebox placement.
    // Auto keeps the current layout, including pane placement for both-GS versus.
    // StepPane forces the scorebox into the pane area whenever it is shown.
    let scorebox_cycle_enabled = presentation.scorebox_cycle_enabled;
    if presentation.show_scorebox && scorebox_cycle_enabled {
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
        let p1_online = state.scoreboxes
            [profile_data::player_side_index(profile_data::PlayerSide::P1)]
        .online_active;
        let p2_online = state.scoreboxes
            [profile_data::player_side_index(profile_data::PlayerSide::P2)]
        .online_active;
        let both_online_versus = is_versus && p1_online && p2_online;
        let force_step_pane = presentation.scorebox_in_step_pane;
        let use_pane_scorebox =
            both_online_versus || force_step_pane || (is_versus && !is_wide());
        let mut push_scorebox = |side: profile_data::PlayerSide,
                                 center_x: f32,
                                 center_y: f32,
                                 zoom: f32,
                                 z_boost: i16| {
            let chart_hash =
                if allow_gs_fetch && presentation.show_scorebox && scorebox_cycle_enabled {
                    let slot = profile_data::runtime_player_index(play_style, side);
                    selected_chart_hashes[slot]
                } else {
                    None
                };
            let runtime = &state.scoreboxes[profile_data::player_side_index(side)];
            let start = actors.len();
            gs_scorebox::push_select_music_scorebox_actors(
                actors,
                runtime,
                chart_hash,
                presentation.show_scorebox && scorebox_cycle_enabled,
                center_x,
                center_y,
                zoom,
                state.scorebox_cycle_clocks[profile_data::player_side_index(side)]
                    .elapsed_seconds(state.selection_animation_timer),
                gs_scorebox::SelectMusicScoreboxFetch::at(
                    state.scorebox_fetch_phase[profile_data::player_side_index(side)],
                    state.selection_animation_timer,
                ),
            );
            if z_boost != 0 && actors.len() > start {
                let children = actors.split_off(start);
                actors.push(Actor::Frame {
                    align: [0.0, 0.0],
                    offset: [0.0, 0.0],
                    size: [SizeSpec::Fill, SizeSpec::Fill],
                    background: None,
                    z: z_boost,
                    children,
                });
            }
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
                push_scorebox(
                    profile_data::PlayerSide::P1,
                    pane_box_center_x(screen_width().mul_add(0.25, -5.0)),
                    pane_scorebox_center_y,
                    pane_scorebox_zoom,
                    60,
                );
                push_scorebox(
                    profile_data::PlayerSide::P2,
                    pane_box_center_x(screen_width().mul_add(0.75, 5.0)),
                    pane_scorebox_center_y,
                    pane_scorebox_zoom,
                    60,
                );
            } else if solo_side == profile_data::PlayerSide::P2 {
                push_scorebox(
                    profile_data::PlayerSide::P2,
                    pane_box_center_x(screen_width().mul_add(0.75, 5.0)),
                    pane_scorebox_center_y,
                    pane_scorebox_zoom,
                    60,
                );
            } else {
                push_scorebox(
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
                push_scorebox(
                    side,
                    scorebox_center_wheel,
                    scorebox_center_y_above_pane,
                    scorebox_zoom,
                    0,
                );
            }
        } else if solo_side == profile_data::PlayerSide::P2 {
            push_scorebox(
                profile_data::PlayerSide::P2,
                scorebox_center_wheel,
                scorebox_center_y_above_pane,
                scorebox_zoom,
                0,
            );
        } else {
            push_scorebox(
                profile_data::PlayerSide::P1,
                scorebox_center_wheel,
                scorebox_center_y_p1_single,
                scorebox_zoom,
                0,
            );
        }
    }
}

pub(super) fn push_difficulty_arrows(actors: &mut Vec<Actor>, state: &State, selection_animation_beat: f32) {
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

pub(super) fn push_song_delete_prompt(actors: &mut Vec<Actor>, state: &State) {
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
pub(super) fn exit_prompt_choice_zoom(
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
pub(super) fn push_exit_prompt_choice(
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

