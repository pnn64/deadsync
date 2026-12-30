use super::*;

pub(super) fn cached_last_text<K: Copy + Eq>(
    last: &'static LocalKey<LastTextCell<K>>,
    key: K,
    load: impl FnOnce() -> Arc<str>,
) -> Arc<str> {
    if let Some(text) = last.with(|last| {
        last.borrow()
            .as_ref()
            .filter(|(cached_key, _)| *cached_key == key)
            .map(|(_, text)| Arc::clone(text))
    }) {
        return text;
    }
    let text = load();
    last.with(|last| *last.borrow_mut() = Some((key, Arc::clone(&text))));
    text
}

#[inline(always)]
pub(super) fn music_wheel_hold_spin_speed(configured: u8) -> f32 {
    if configured == 0 {
        MUSIC_WHEEL_HOLD_SPIN_SPEED_DEFAULT
    } else {
        f32::from(configured.max(1))
    }
}

#[inline(always)]
pub(super) fn cached_u32_text(value: u32) -> Arc<str> {
    cached_text(&UINT_TEXT_CACHE, value, TEXT_CACHE_LIMIT, || {
        value.to_string()
    })
}

#[inline(always)]
pub(super) fn cached_total_label_text(total: u32) -> Arc<str> {
    cached_text(&TOTAL_LABEL_CACHE, total, TEXT_CACHE_LIMIT, || {
        format!("{} {}", total, tr("SelectMusic", "TotalLabel"))
    })
}

#[inline(always)]
pub(super) fn cached_str_ref(text: &str) -> Arc<str> {
    cached_shared_str(&STR_REF_CACHE, text, TEXT_CACHE_LIMIT)
}

#[inline(always)]
pub(super) fn chart_matrix_rating_text(meter: u32, matrix_rating_rounded: f64) -> String {
    if meter >= 11 && matrix_rating_rounded > 0.0 {
        tr_fmt(
            "SelectMusic",
            "MrValue",
            &[("value", &format!("{matrix_rating_rounded:.2}"))],
        )
        .to_string()
    } else {
        tr("SelectMusic", "MrNotAvailable").to_string()
    }
}

#[inline(always)]
pub(super) fn cached_chart_info_text(
    show_peak_nps: bool,
    show_effective_bpm: bool,
    show_matrix_rating: bool,
    meter: u32,
    peak_nps: f64,
    matrix_rating: f64,
) -> Arc<str> {
    let peak_nps = if peak_nps.is_finite() {
        peak_nps.max(0.0)
    } else {
        0.0
    };
    let matrix_rating = if matrix_rating.is_finite() {
        matrix_rating.max(0.0)
    } else {
        0.0
    };
    let mut mask = u8::from(show_peak_nps)
        | (u8::from(show_effective_bpm) << 1)
        | (u8::from(show_matrix_rating) << 2);
    if mask == 0 {
        mask = 1;
    }
    let effective_bpm = peak_nps * 15.0;
    let matrix_rating_rounded = (matrix_rating * 100.0).round() / 100.0;
    cached_text(
        &CHART_INFO_CACHE,
        (mask, meter, peak_nps.to_bits(), matrix_rating.to_bits()),
        TEXT_CACHE_LIMIT,
        || match mask {
            0b001 => tr_fmt(
                "SelectMusic",
                "PeakNpsOnly",
                &[("peak_nps", &format!("{peak_nps:.1}"))],
            )
            .to_string(),
            0b010 => tr_fmt(
                "SelectMusic",
                "PeakEbpmOnly",
                &[("effective_bpm", &format!("{effective_bpm:.0}"))],
            )
            .to_string(),
            0b011 => tr_fmt(
                "SelectMusic",
                "PnpsAndEbpm",
                &[
                    ("peak_nps", &format!("{peak_nps:.1}")),
                    ("effective_bpm", &format!("{effective_bpm:.0}")),
                ],
            )
            .to_string(),
            0b100 => chart_matrix_rating_text(meter, matrix_rating_rounded),
            0b101 => {
                let matrix_rating_text = chart_matrix_rating_text(meter, matrix_rating_rounded);
                tr_fmt(
                    "SelectMusic",
                    "PnpsAndMr",
                    &[
                        ("peak_nps", &format!("{peak_nps:.1}")),
                        ("mr", &matrix_rating_text),
                    ],
                )
                .to_string()
            }
            0b110 => {
                let matrix_rating_text = chart_matrix_rating_text(meter, matrix_rating_rounded);
                tr_fmt(
                    "SelectMusic",
                    "EbpmAndMr",
                    &[
                        ("effective_bpm", &format!("{effective_bpm:.0}")),
                        ("mr", &matrix_rating_text),
                    ],
                )
                .to_string()
            }
            _ => {
                let matrix_rating_text = chart_matrix_rating_text(meter, matrix_rating_rounded);
                tr_fmt(
                    "SelectMusic",
                    "PnpsEbpmAndMr",
                    &[
                        ("peak_nps", &format!("{peak_nps:.1}")),
                        ("effective_bpm", &format!("{effective_bpm:.0}")),
                        ("mr", &matrix_rating_text),
                    ],
                )
                .to_string()
            }
        },
    )
}

#[inline(always)]
pub(super) fn cached_stamina_mono_text(percent: f64) -> Arc<str> {
    let percent = if percent.is_finite() { percent } else { 0.0 };
    cached_text(
        &STAMINA_MONO_CACHE,
        percent.to_bits(),
        TEXT_CACHE_LIMIT,
        || {
            tr_fmt(
                "SelectMusic",
                "StaminaMono",
                &[("percent", &format!("{percent:.1}"))],
            )
            .to_string()
        },
    )
}

#[inline(always)]
pub(super) fn cached_stamina_candles_text(percent: f64) -> Arc<str> {
    let percent = if percent.is_finite() { percent } else { 0.0 };
    cached_text(
        &STAMINA_CANDLES_CACHE,
        percent.to_bits(),
        TEXT_CACHE_LIMIT,
        || {
            tr_fmt(
                "SelectMusic",
                "StaminaCandles",
                &[("percent", &format!("{percent:.1}"))],
            )
            .to_string()
        },
    )
}

#[inline(always)]
pub(super) fn cached_stream_total_text(total_streams: u32, stream_percent: f32) -> Arc<str> {
    let stream_percent = if stream_percent.is_finite() {
        stream_percent
    } else {
        0.0
    };
    cached_text(
        &STREAM_TOTAL_CACHE,
        (total_streams, stream_percent.to_bits()),
        TEXT_CACHE_LIMIT,
        || format!("{total_streams} ({stream_percent:.1}%)"),
    )
}

#[inline(always)]
pub(super) fn cached_tech_stream_text(
    total_streams: u32,
    total_measures: usize,
    stream_percent: f32,
) -> Arc<str> {
    let stream_percent = if stream_percent.is_finite() {
        stream_percent
    } else {
        0.0
    };
    cached_text(
        &TECH_STREAM_CACHE,
        (total_streams, total_measures, stream_percent.to_bits()),
        TEXT_CACHE_LIMIT,
        || format!("{total_streams}/{total_measures} ({stream_percent:.1}%)"),
    )
}

#[inline(always)]
pub(super) fn chart_stream_percent(chart: &ChartData) -> f32 {
    if chart.total_measures == 0 {
        return 0.0;
    }
    (chart.total_streams as f32 / chart.total_measures as f32) * 100.0
}

#[inline(always)]
pub(super) fn chart_is_stamina_like(chart: &ChartData) -> bool {
    chart.meter >= AUTO_STAMINA_MIN_METER
        && chart_stream_percent(chart) >= AUTO_STAMINA_MIN_STREAM_PERCENT
        && chart.tech_counts.crossovers <= AUTO_STAMINA_MAX_CROSSOVERS
        && chart.tech_counts.sideswitches <= AUTO_STAMINA_MAX_SIDESWITCHES
}

#[inline(always)]
pub(super) fn show_stamina_panel(mode: SelectMusicPatternInfoMode, chart: Option<&ChartData>) -> bool {
    match mode {
        SelectMusicPatternInfoMode::Tech => false,
        SelectMusicPatternInfoMode::Stamina => true,
        SelectMusicPatternInfoMode::Auto => chart.is_some_and(chart_is_stamina_like),
    }
}

#[inline(always)]
pub(super) const fn chord_bit(dir: PadDir) -> u8 {
    match dir {
        PadDir::Up => CHORD_UP,
        PadDir::Down => CHORD_DOWN,
        _ => 0,
    }
}

#[inline(always)]
pub(super) fn chord_times_are_simultaneous(a: Option<Instant>, b: Option<Instant>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            if a >= b {
                a.duration_since(b) <= CHORD_SIMULTANEOUS_WINDOW
            } else {
                b.duration_since(a) <= CHORD_SIMULTANEOUS_WINDOW
            }
        }
        _ => false,
    }
}

// --- Preview helpers ---
pub(super) fn sec_at_beat(song: &SongData, target_beat: f64) -> f64 {
    if !target_beat.is_finite() || target_beat <= 0.0 {
        return 0.0;
    }
    sec_at_beat_from_bpms(&song.normalized_bpms, target_beat)
}

pub(super) fn beat_at_sec(song: &SongData, target_sec: f64) -> f64 {
    if !target_sec.is_finite() || target_sec <= 0.0 {
        return 0.0;
    }
    beat_at_sec_from_bpms(&song.normalized_bpms, target_sec)
}

#[inline(always)]
pub(super) fn preview_song_sec(state: &State) -> Option<f64> {
    state.currently_playing_preview_start_sec?;
    state.currently_playing_preview_length_sec?;
    let music_sec = state.audio_playback.music_position_seconds;
    if !music_sec.is_finite() {
        return None;
    }
    Some(music_sec)
}

#[inline(always)]
pub(super) fn preview_marker(
    displayed: Option<&DisplayedChart>,
    preview_sec: Option<f64>,
    graph_w: f32,
) -> Option<PreviewMarker> {
    let displayed = displayed?;
    let preview_sec = preview_sec?;
    let chart = displayed.song.charts.get(displayed.chart_ix)?;
    if graph_w <= 0.0 || !preview_sec.is_finite() {
        return None;
    }
    let first_second = chart.first_second;
    let last_second = displayed
        .song
        .precise_last_second()
        .max(first_second + 0.001);
    let (window_w_px, _) = current_window_px();
    let px_per_unit = window_w_px as f32 / screen_width().max(1.0);
    let width = if px_per_unit.is_finite() && px_per_unit > 0.0 {
        3.0 / px_per_unit
    } else {
        3.0
    };
    let max_x = (graph_w - width).max(0.0);
    let x = (((preview_sec as f32 - first_second) / (last_second - first_second)).clamp(0.0, 1.0)
        * max_x)
        .clamp(0.0, max_x);
    Some(PreviewMarker { x, width })
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PreviewMarker {
    pub(super) x: f32,
    pub(super) width: f32,
}

#[inline(always)]
pub(super) fn sl_selection_anim_beat(song: Option<&Arc<SongData>>, state: &State) -> f32 {
    match song {
        Some(song) => preview_song_sec(state).map_or_else(
            || state.session_elapsed * song.max_bpm.max(1.0) as f32 / 60.0,
            |sec| {
                if state
                    .cached_song
                    .as_ref()
                    .is_some_and(|cached| Arc::ptr_eq(cached, song))
                {
                    state.cached_bpm_timeline.beat_at_sec(sec) as f32
                } else {
                    beat_at_sec(song, sec) as f32
                }
            },
        ),
        _ => state.session_elapsed * 2.5, // 150 BPM fallback
    }
}

/// The beat position driving selection-synced animations on this screen (what
/// the bouncing selection arrow follows): the playing preview's musical beat,
/// or steady fallbacks when nothing is previewing. Used by the app to beat-lock
/// SMX pad background animations on song select.
pub fn selection_anim_beat(state: &State) -> f32 {
    sl_selection_anim_beat(focused_song(state), state)
}

pub(super) fn prepare_scorebox_presentation(
    scoreboxes: &[ScoreboxSideView; 2],
) -> [gs_scorebox::SelectMusicScoreboxPresentation; 2] {
    scoreboxes
        .each_ref()
        .map(gs_scorebox::SelectMusicScoreboxPresentation::new)
}

#[inline(always)]
pub fn sync_runtime_view(state: &mut State, view: SelectMusicRuntimeView) {
    let chart_type_changed = view.session.is_some_and(|session| {
        session.play_style.chart_type() != state.session.play_style.chart_type()
    });
    if let Some(session) = view.session {
        state.session = session;
    }
    if let Some(profiles) = view.profiles {
        state.profiles = profiles;
    }
    if let Some(favorites) = view.favorites {
        state.favorites = favorites;
        state.joined_favorites_entries = build_favorites_view_entries(
            &state.group_entries,
            &state.series_entries,
            state.session,
            &state.favorites,
        )
        .into();
        if matches!(state.sort_mode, WheelSortMode::Favorites(_)) {
            let sort_mode = state.sort_mode;
            apply_wheel_sort(state, sort_mode);
        }
    }
    if chart_type_changed {
        // Inline profile selection can change Double to Versus without entering
        // this screen again. Rebuild from the full catalog, not the old filter.
        let song_packs = std::mem::take(&mut state.song_packs);
        refresh_after_reload(state, song_packs);
    }
    if let Some(pad_profiles) = view.pad_profiles {
        state.pad_profiles = pad_profiles;
        rebuild_select_music_menu(state);
    }
    state.audio_playback = view.audio_playback;
    if let Some(lobby) = view.lobby {
        state.lobby_session.sync_runtime_view(lobby);
    }
    if let Some(downloads) = view.downloads {
        state.downloads = downloads;
    }
    if let Some(srpg_shop) = view.srpg_shop {
        state.srpg_shop_snapshot = srpg_shop;
    }
    if let Some(requestline) = view.requestline {
        requests::apply_view(state, requestline);
        rebuild_select_music_menu(state);
    }
    if let Some(mut settings) = view.settings {
        // The mounted screen keeps its theme policy until the next application start.
        settings.policy.interaction.show_random_entries =
            state.policy.interaction.show_random_entries;
        state.arrow_bounce_offset = settings.arrow_bounce_offset;
        state.policy = settings.policy;
        pad_config::set_fsr_enabled(&mut state.pad_config_overlay, state.policy.fsr_profiles);
        state.sync_graph_mode = settings.sync_graph_mode;
        state.sync_graph_orientation = settings.sync_graph_orientation;
        state.sync_graph_origin = settings.sync_graph_origin;
        state.sync_confidence_percent = settings.sync_confidence_percent.min(100);
    }
    if let Some(music_wheel) = view.music_wheel {
        state.music_wheel = music_wheel;
        state.music_wheel_revision += 1;
    }
    if let Some(scoreboxes) = view.scoreboxes {
        let now = state.selection_animation_timer;
        for (phase, (previous, current)) in state
            .scorebox_fetch_phase
            .iter_mut()
            .zip(state.scoreboxes.iter().zip(scoreboxes.iter()))
        {
            *phase = phase.advanced(
                previous.chart_hash.is_some() && previous.chart_hash == current.chart_hash,
                previous.leaderboards.as_ref().map(|snapshot| snapshot.loading),
                current.leaderboards.as_ref().map(|snapshot| snapshot.loading),
                now,
            );
        }
        state.scorebox_presentation = prepare_scorebox_presentation(&scoreboxes);
        state.scoreboxes = scoreboxes;
        for (clock, runtime) in state.scorebox_cycle_clocks.iter_mut().zip(&state.scoreboxes) {
            clock.sync(runtime, now);
        }
    }
    if let Some(leaderboard) = view.leaderboard {
        select_music_menu::sync_leaderboard_overlay(&mut state.leaderboard, leaderboard);
    }
    if let Some(available) = view.unlock_downloads_available {
        state.unlock_downloads_available = available;
    }
    if let Some(ready_dirs) = view.ready_song_reload_dirs {
        state.ready_song_reload_dirs.extend(ready_dirs);
    }
}

pub fn sync_profile_picker(state: &mut State, view: ProfilePickerView) {
    state.profile_picker = view;
}

#[inline(always)]
pub const fn downloads_overlay_visible(state: &State) -> bool {
    matches!(
        state.downloads_overlay,
        select_music_menu::DownloadsOverlayState::Visible(_)
    )
}

#[inline(always)]
pub const fn srpg_shop_overlay_visible(state: &State) -> bool {
    matches!(
        state.srpg_shop_overlay,
        select_music_menu::SrpgShopOverlayState::Visible(_)
    )
}

#[inline(always)]
pub const fn local_profile_ids(state: &State) -> &[Option<Arc<str>>; 2] {
    &state.profiles.local_profile_ids
}

#[inline(always)]
pub const fn pad_profile_menu_visible(state: &State) -> bool {
    state.policy.fsr_profiles && state.select_music_menu.is_visible()
}

#[inline(always)]
pub fn pad_profile_rows(state: &State, pad: usize) -> &[SelectMusicPadProfileView] {
    state
        .pad_profiles
        .get(pad)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

#[inline(always)]
pub(super) fn sl_arrow_bounce01(selection_animation_beat: f32, arrow_bounce_offset: f32) -> f32 {
    let t = (selection_animation_beat + arrow_bounce_offset).rem_euclid(1.0);
    (t * std::f32::consts::PI).sin().clamp(0.0, 1.0)
}

pub(super) fn default_preview_start(song: &SongData, total_len: f64) -> f64 {
    let at_beat_100 = sec_at_beat(song, 100.0);
    if total_len <= 0.0 || at_beat_100 + DEFAULT_PREVIEW_LENGTH <= total_len {
        return at_beat_100;
    }

    let last_beat = beat_at_sec(song, total_len);
    let mut i_beat = (last_beat / 2.0).round();
    if i_beat.is_finite() {
        i_beat -= i_beat % 4.0;
    } else {
        i_beat = 0.0;
    }
    sec_at_beat(song, i_beat)
}

pub(super) fn song_music_length(song: &SongData) -> f32 {
    if song.music_length_seconds.is_finite() && song.music_length_seconds > 0.0 {
        song.music_length_seconds
    } else {
        song.total_length_seconds.max(0) as f32
    }
}

pub(super) fn compute_preview_cut(song: &SongData) -> AudioCut {
    let mut start = f64::from(song.sample_start.unwrap_or(0.0));
    let mut length = f64::from(song.sample_length.unwrap_or(0.0));
    let total_len = f64::from(song_music_length(song));

    if !(length.is_finite() && length > 0.0) {
        start = default_preview_start(song, total_len);
        length = DEFAULT_PREVIEW_LENGTH;
    } else if total_len > 0.0 && (start + length) > total_len {
        start = default_preview_start(song, total_len);
    }

    if !start.is_finite() || start < 0.0 {
        start = 0.0;
    }
    if !length.is_finite() || length <= 0.0 {
        length = DEFAULT_PREVIEW_LENGTH;
    }

    AudioCut {
        start_sec: start,
        length_sec: length,
        fade_out_sec: PREVIEW_FADE_OUT_SECONDS,
        ..Default::default()
    }
}

pub(super) static FALLBACK_BANNER_KEYS: LazyLock<[Arc<str>; 12]> = LazyLock::new(|| {
    std::array::from_fn(|index| Arc::<str>::from(format!("banner{}.png", index + 1)))
});

#[inline(always)]
pub(super) fn fallback_banner_key(active_color_index: i32) -> Arc<str> {
    FALLBACK_BANNER_KEYS[active_color_index.rem_euclid(12) as usize].clone()
}

/// Choose the built-in artwork when the selected wheel item has no loaded banner.
pub fn resolve_wheel_banner(loaded: Option<Arc<str>>, had_path: bool, color_index: i32) -> Arc<str> {
    loaded.unwrap_or_else(|| fallback_banner_key(if had_path { 0 } else { color_index }))
}

/// Install a prepared density graph at the wheel's existing refresh boundary.
pub fn set_density_graph(
    state: &mut State,
    slot: DensityGraphSlot,
    chart: Option<DensityGraphSource>,
) {
    let mesh = build_density_graph_mesh(chart, is_wide());
    match slot {
        DensityGraphSlot::SelectMusicP1 => state.current_graph_mesh = mesh,
        DensityGraphSlot::SelectMusicP2 => state.current_graph_mesh_p2 = mesh,
    }
}

pub(super) fn build_density_graph_mesh(
    chart_opt: Option<DensityGraphSource>,
    wide_screen: bool,
) -> Option<Arc<[MeshVertex]>> {
    let graph_w = if wide_screen { 286.0 } else { 276.0 };
    let graph_h = 64.0;
    chart_opt.and_then(|chart| {
        let verts = crate::screens::components::shared::density::build_density_histogram_mesh(
            &chart.measure_nps_vec,
            chart.max_nps,
            &chart.measure_seconds_vec,
            chart.first_second,
            chart.last_second,
            graph_w,
            graph_h,
            0.0,
            graph_w,
            None,
            1.0,
        );
        (!verts.is_empty()).then(|| Arc::from(verts))
    })
}

// Optimized formatter
pub(super) fn fmt_music_rate(rate: f32) -> Arc<str> {
    let rate = if rate.is_finite() { rate } else { 1.0 };
    cached_text(
        &MUSIC_RATE_FMT_CACHE,
        rate.to_bits(),
        TEXT_CACHE_LIMIT,
        || {
            let scaled = (rate * 100.0).round() as i32;
            if scaled == 100 {
                return "1.0".to_string();
            }
            let int_part = scaled / 100;
            let frac2 = (scaled % 100).abs();
            if frac2 == 0 {
                int_part.to_string()
            } else if frac2 % 10 == 0 {
                format!("{int_part}.{}", frac2 / 10)
            } else {
                format!("{int_part}.{frac2:02}")
            }
        },
    )
}

#[inline(always)]
pub(super) fn cached_music_rate_banner_text(rate: f32) -> Arc<str> {
    let rate = if rate.is_finite() { rate } else { 1.0 };
    cached_text(
        &MUSIC_RATE_BANNER_CACHE,
        rate.to_bits(),
        TEXT_CACHE_LIMIT,
        || {
            let rate_text = fmt_music_rate(rate);
            let mut text = String::with_capacity(rate_text.len() + 12);
            text.push_str(rate_text.as_ref());
            text.push_str(&tr("SelectMusic", "MusicRateSuffix"));
            text
        },
    )
}
