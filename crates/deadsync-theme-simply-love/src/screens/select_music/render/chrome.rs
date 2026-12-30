use super::super::*;

#[inline(always)]
pub(in crate::screens::select_music) fn reload_progress(reload: &ReloadUiState) -> (usize, usize, f32) {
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

pub(in crate::screens::select_music) fn reload_detail_lines(reload: &ReloadUiState) -> (String, String) {
    (reload.line2.clone(), reload.line3.clone())
}

pub(in crate::screens::select_music) fn push_reload_overlay(actors: &mut Vec<Actor>, reload: &ReloadUiState, active_color_index: i32) {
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
pub(in crate::screens::select_music) fn format_padded_time(seconds: f32) -> Arc<str> {
    let s = if !seconds.is_finite() || seconds < 0.0 {
        0_u64
    } else {
        seconds as u64
    };
    let key = s.min(u64::from(u32::MAX)) as u32;
    cached_last_text(&PADDED_TIME_LAST, key, || format_padded_time_hashed(key))
}

pub(in crate::screens::select_music) fn format_padded_time_hashed(key: u32) -> Arc<str> {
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

pub(in crate::screens::select_music) fn format_chart_length(seconds: i32) -> Arc<str> {
    let key = seconds.max(0);
    cached_last_text(&CHART_LENGTH_LAST, key, || format_chart_length_hashed(key))
}

pub(in crate::screens::select_music) fn format_chart_length_hashed(key: i32) -> Arc<str> {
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


pub(in crate::screens::select_music) fn step_artist_values(chart: &ChartData) -> ([&str; 3], usize) {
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

pub(in crate::screens::select_music) fn step_artist_cycle(elapsed: f32) -> usize {
    (elapsed / STEP_ARTIST_CYCLE_SECONDS).floor().max(0.0) as usize
}

/// Selects the step artist display text for a chart, cycling through non-empty
/// values of [`step_artist`, description, `chart_name`] every 2 seconds, matching
/// Simply Love / `ITGMania` behavior.
pub(in crate::screens::select_music) fn step_artist_cycle_text(chart: &ChartData, cycle_elapsed: f32) -> &str {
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

pub(in crate::screens::select_music) fn step_artist_expanded_text(chart: &ChartData) -> (Arc<str>, usize) {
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

pub(in crate::screens::select_music) fn push_sl_select_music_bg_flash(actors: &mut Vec<Actor>, selection_animation_timer: f32) {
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

pub(in crate::screens::select_music) fn push_sl_select_music_wheel_cascade_mask(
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


pub(in crate::screens::select_music) fn push_folder_stats_overlay(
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
pub(in crate::screens::select_music) const fn solo_runtime_side(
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
pub(in crate::screens::select_music) fn banner_texture_key(state: &State) -> Arc<str> {
    if state.policy.media.show_banners {
        state.current_banner_key.clone()
    } else {
        fallback_banner_key(state.active_color_index)
    }
}

pub(in crate::screens::select_music) fn push_flat_breakdown_child(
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

pub(in crate::screens::select_music) fn push_heart_rates(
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


