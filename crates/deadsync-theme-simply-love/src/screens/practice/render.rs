use super::*;

pub(super) struct PracticeOverlay<'a> {
    pub(super) gameplay: &'a ActiveGameplayStage,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) session: &'a PracticeSession,
    pub(super) presentation: &'a mut PracticePresentation,
}

pub fn push_overlay(
    actors: &mut Vec<Actor>,
    gameplay: &gameplay_screen::State,
    session: &PracticeSession,
    presentation: &mut PracticePresentation,
) {
    push_overlay_for(actors, &gameplay.stage, gameplay.presentation.machine_font(), session, presentation);
}

pub(super) fn push_overlay_for(
    actors: &mut Vec<Actor>,
    gameplay: &ActiveGameplayStage,
    machine_font: deadsync_config::theme::MachineFont,
    session: &PracticeSession,
    presentation: &mut PracticePresentation,
) {
    let mut state = PracticeOverlay { gameplay, machine_font, session, presentation };
    if !session.is_playing() {
        append_edit_markers(&state, actors);
        append_density_graph(&state, actors);
        append_edit_overlay(&mut state, actors);
    }
    if session.menu().is_some() {
        append_main_menu(&mut state, actors);
    }
    // Music-rate changes and other feedback are also visible during playback.
    append_flash_overlay(&state, actors);
}

pub fn practice_view(
    session: &PracticeSession,
    presentation: &PracticePresentation,
) -> gameplay_screen::ActorViewOverride {
    let mut notefield = if session.is_playing() {
        gameplay_screen::NotefieldViewOverride::default()
    } else {
        practice_notefield_view(presentation)
    };
    notefield.hide_display_mods = true;
    gameplay_screen::ActorViewOverride {
        notefield,
        hide_gameplay_hud: true,
        keep_notefield_hud: true,
        ..Default::default()
    }
}

impl<P> PracticeStagePresenter<GameplayLobbySession, P> for PracticePresentation
where
    P: PracticeGameplayHud + deadsync_assets::gameplay_stage::GameplayStagePresenter<
        GameplayLobbySession, View = gameplay_screen::ActorViewOverride,
    >,
{
    fn frame_view(&self, session: &PracticeSession) -> gameplay_screen::ActorViewOverride {
        practice_view(session, self)
    }

    fn append_practice_overlay(
        &mut self,
        actors: &mut Vec<Actor>,
        gameplay: &deadsync_assets::gameplay_stage::GameplayHost<GameplayLobbySession, P>,
        session: &PracticeSession,
    ) {
        push_overlay_for(actors, &gameplay.stage, gameplay.presentation.machine_font(), session, self);
    }
}

pub(super) fn practice_notefield_view(presentation: &PracticePresentation) -> gameplay_screen::NotefieldViewOverride {
    gameplay_screen::NotefieldViewOverride {
        field_zoom: Some(practice_edit_field_zoom()),
        scroll_speed: Some(practice_edit_scroll_speed(presentation)),
        // ITG ScreenEdit uses separate editor options, never the player's scroll mods.
        scroll: Some(ScrollEffects::default()),
        force_center_1player: true,
        receptor_y: Some(practice_edit_cursor_y()),
        edit_beat_bars: true,
        hide_combo: true,
        ..gameplay_screen::NotefieldViewOverride::default()
    }
}

pub(super) fn practice_edit_field_zoom() -> f32 {
    screen_height() / 480.0 * EDIT_FIELD_ZOOM_AT_480P
}

pub(super) fn practice_edit_cursor_y() -> f32 {
    (screen_height() / 480.0 * EDIT_FIELD_HEIGHT_AT_480P).mul_add(-0.5, screen_center_y())
}

pub(super) const fn practice_edit_scroll_speed(presentation: &PracticePresentation) -> ScrollSpeedSetting {
    ScrollSpeedSetting::XMod(EDIT_SCROLL_SPEEDS[presentation.edit_scroll_speed_index])
}

pub(super) fn practice_marker_bar_height() -> f32 {
    ScrollSpeedSetting::ARROW_SPACING * practice_edit_field_zoom()
}

pub(super) fn change_edit_scroll_speed(presentation: &mut PracticePresentation, delta: isize) {
    let last = EDIT_SCROLL_SPEEDS.len() as isize - 1;
    let next = (presentation.edit_scroll_speed_index as isize + delta).clamp(0, last) as usize;
    if next == presentation.edit_scroll_speed_index {
        return;
    }
    presentation.edit_scroll_speed_index = next;
    presentation.flash = Some((i18n::tr("Practice", "FlashZoomChanged"), FLASH_DURATION_SECS));
    presentation.pending_sfx.push(EDIT_MARKER_SOUND);
}

pub(super) fn music_rate_flash_text(
    game: &gameplay_screen::GameplayCoreState,
    key: &str,
    rate: f32,
) -> Arc<str> {
    let bpm_str = effective_bpm_str(game, rate);
    normalize_flash_text(i18n::tr_fmt(
        "Practice",
        key,
        &[("rate", &fmt_music_rate(rate)), ("bpm", &bpm_str)],
    ))
}

pub(super) fn normalize_flash_text(text: Arc<str>) -> Arc<str> {
    if text.contains("\\n") {
        Arc::from(text.replace("\\n", "\n"))
    } else {
        text
    }
}

pub(super) fn effective_bpm_str(game: &gameplay_screen::GameplayCoreState, rate: f32) -> String {
    let song = game.song();
    let chart = game.charts().first().map(std::convert::AsRef::as_ref);
    let is_random = chart
        .is_some_and(|c| matches!(c.display_bpm, Some(deadsync_chart::ChartDisplayBpm::Random)));
    if is_random {
        return "???".to_string();
    }
    let reference_bpm = song
        .chart_display_bpm_range(chart)
        .map(|(_, hi)| hi as f32)
        .unwrap_or(song.max_bpm as f32);
    let reference_bpm = if reference_bpm.is_finite() && reference_bpm > 0.0 {
        reference_bpm
    } else {
        120.0
    };
    let effective_bpm = f64::from(reference_bpm) * f64::from(rate);
    if (effective_bpm - effective_bpm.round()).abs() < 0.05 {
        format!("{}", effective_bpm.round() as i32)
    } else {
        format!("{effective_bpm:.1}")
    }
}

pub(super) fn fmt_music_rate(rate: f32) -> String {
    let scaled = (rate * 100.0).round() as i32;
    let int_part = scaled / 100;
    let frac2 = (scaled % 100).abs();
    if frac2 == 0 {
        format!("{int_part}")
    } else if frac2 % 10 == 0 {
        format!("{}.{}", int_part, frac2 / 10)
    } else {
        format!("{int_part}.{frac2:02}")
    }
}

pub(super) fn append_edit_markers(state: &PracticeOverlay<'_>, actors: &mut Vec<Actor>) {
    let hud = &state.presentation.hud;
    let play_style = hud.play_style;
    let is_p2_single = profile_data::is_single_p2_side(play_style, hud.player_side);

    match play_style {
        profile_data::PlayStyle::Versus
        | profile_data::PlayStyle::PumpVersus
        | profile_data::PlayStyle::Couple
        | profile_data::PlayStyle::PumpCouple
        | profile_data::PlayStyle::Routine
        | profile_data::PlayStyle::PumpRoutine => {
            append_player_markers(state, actors, 0, MarkerPlacement::P1, play_style, false);
            append_player_markers(state, actors, 1, MarkerPlacement::P2, play_style, false);
        }
        profile_data::PlayStyle::Single
        | profile_data::PlayStyle::Double
        | profile_data::PlayStyle::PumpSingle
        | profile_data::PlayStyle::PumpDouble => {
            let placement = if is_p2_single {
                MarkerPlacement::P2
            } else {
                MarkerPlacement::P1
            };
            append_player_markers(state, actors, 0, placement, play_style, true);
        }
    }
}

pub(super) fn append_player_markers(
    state: &PracticeOverlay<'_>,
    actors: &mut Vec<Actor>,
    player_idx: usize,
    placement: MarkerPlacement,
    play_style: profile_data::PlayStyle,
    center_1player_notefield: bool,
) {
    if player_idx >= state.gameplay.num_players() {
        return;
    }

    let col_start = player_idx * state.gameplay.cols_per_player();
    let col_end = (col_start + state.gameplay.cols_per_player())
        .min(state.gameplay.num_cols())
        .min(state.gameplay.notefield_column_scroll_dir_count());
    let num_cols = col_end.saturating_sub(col_start);
    if num_cols == 0 {
        return;
    }

    let profile = &state.gameplay.profiles()[player_idx];
    let offset_sign = match placement {
        MarkerPlacement::P1 => -1.0,
        MarkerPlacement::P2 => 1.0,
    };
    let offset_x = offset_sign * profile.note_field_offset_x.clamp(0, 50) as f32;
    let offset_y = profile.note_field_offset_y.clamp(-50, 50) as f32;
    let clamped_width = screen_width().clamp(640.0, 854.0);
    let centered_one_side =
        state.gameplay.num_players() == 1 && play_style.is_single() && center_1player_notefield;
    let centered_both_sides = state.gameplay.num_players() == 1 && play_style.is_double();
    // Routine's two fields share the centered pads.
    let base_x = if play_style.is_routine() {
        screen_center_x()
    } else if state.gameplay.num_players() == 2 {
        match placement {
            MarkerPlacement::P1 => screen_center_x() - clamped_width * 0.25,
            MarkerPlacement::P2 => screen_center_x() + clamped_width * 0.25,
        }
    } else if centered_one_side || centered_both_sides {
        screen_center_x()
    } else {
        match placement {
            MarkerPlacement::P1 => screen_center_x() - clamped_width * 0.25,
            MarkerPlacement::P2 => screen_center_x() + clamped_width * 0.25,
        }
    };
    let center_x = base_x + offset_x;
    let spacing_mult = if player_idx < state.gameplay.num_players() {
        spacing_multiplier_for_percent(state.gameplay.profiles()[player_idx].spacing_percent)
    } else {
        1.0
    };
    let field_zoom = practice_edit_field_zoom();
    let width = (num_cols as f32 * ScrollSpeedSetting::ARROW_SPACING * spacing_mult * field_zoom)
        .max(ScrollSpeedSetting::ARROW_SPACING);
    let marker_phase = (state.gameplay.total_elapsed_in_screen() * std::f32::consts::PI).sin();
    let marker_shade = marker_phase.mul_add(0.25, 0.75);
    let editor = state.session.editor();
    let cursor_y = marker_y_for_beat(state, player_idx, offset_y, editor.cursor_beat());
    append_field_cursor(
        actors,
        center_x,
        cursor_y,
        width,
        field_zoom,
        editor.snap_index(),
    );

    match (editor.selection_anchor(), editor.selection_end()) {
        (Some(begin), Some(end)) if end > begin => {
            let y1 = marker_y_for_beat(state, player_idx, offset_y, begin);
            let y2 = marker_y_for_beat(state, player_idx, offset_y, end);
            append_marker_area(actors, center_x, y1, y2, width);
        }
        (Some(begin), _) => {
            let y = marker_y_for_beat(state, player_idx, offset_y, begin);
            append_marker_bar(actors, center_x, y, width, marker_shade);
        }
        (None, Some(end)) => {
            let y = marker_y_for_beat(state, player_idx, offset_y, end);
            append_marker_bar(actors, center_x, y, width, marker_shade);
        }
        (None, None) => {}
    }
}

pub(super) fn compile_timing_labels(timing: &TimingSegments) -> Box<[PracticeTimingLabel]> {
    let capacity = timing.scrolls.len()
        + timing.bpms.len()
        + timing.stops.len()
        + timing.delays.len()
        + timing.warps.len()
        + timing.time_signatures.len()
        + timing.speeds.len()
        + timing.fakes.len();
    let mut labels = Vec::with_capacity(capacity);
    let mut push = |text: String, beat, style| {
        labels.push(PracticeTimingLabel {
            text: Arc::from(text),
            beat,
            style,
        });
    };

    // PARITY[ITGmania NoteField::DrawPrimitives]: segment text draw order.
    for seg in &timing.scrolls {
        push(fmt_itg_float(seg.ratio), seg.beat, SCROLL_LABEL_STYLE);
    }
    for &(beat, bpm) in &timing.bpms {
        push(fmt_itg_float(bpm), beat, BPM_LABEL_STYLE);
    }
    for seg in &timing.stops {
        push(fmt_itg_float(seg.duration), seg.beat, STOP_LABEL_STYLE);
    }
    for seg in &timing.delays {
        push(fmt_itg_float(seg.duration), seg.beat, DELAY_LABEL_STYLE);
    }
    for seg in &timing.warps {
        push(fmt_itg_float(seg.length), seg.beat, WARP_LABEL_STYLE);
    }
    for seg in &timing.time_signatures {
        push(
            format!("{}\n--\n{}", seg.numerator, seg.denominator),
            seg.beat,
            TIME_SIG_LABEL_STYLE,
        );
    }
    for seg in &timing.speeds {
        push(timing_speed_label(*seg), seg.beat, SPEED_LABEL_STYLE);
    }
    for seg in &timing.fakes {
        push(fmt_itg_float(seg.length), seg.beat, FAKE_LABEL_STYLE);
    }
    labels.into_boxed_slice()
}

pub(super) fn timing_speed_label(seg: SpeedSegment) -> String {
    let unit = match seg.unit {
        SpeedUnit::Seconds => "S",
        SpeedUnit::Beats => "B",
    };
    format!(
        "{}\n{}\n{}",
        fmt_itg_float(seg.ratio),
        unit,
        fmt_itg_float(seg.delay)
    )
}

pub(super) fn fmt_itg_float(value: f32) -> String {
    format!("{value:.6}")
}

pub(super) fn marker_y_for_beat(state: &PracticeOverlay<'_>, player_idx: usize, offset_y: f32, beat: f32) -> f32 {
    let receptor_y = practice_edit_cursor_y() + offset_y;
    let field_zoom = practice_edit_field_zoom();
    let scroll_speed = practice_edit_scroll_speed(state.presentation);
    let current_beat = state.gameplay.visible_beat(player_idx);
    let travel = practice_edit_beat_travel(
        beat,
        current_beat,
        field_zoom,
        scroll_speed,
        state.gameplay.scroll_reference_bpm(),
        state.gameplay.music_rate(),
    );
    receptor_y + travel
}

pub(super) fn practice_edit_beat_travel(
    beat: f32,
    current_beat: f32,
    field_zoom: f32,
    scroll_speed: ScrollSpeedSetting,
    reference_bpm: f32,
    music_rate: f32,
) -> f32 {
    let player_multiplier = scroll_speed.beat_multiplier(reference_bpm, music_rate);
    (beat - current_beat) * ScrollSpeedSetting::ARROW_SPACING * field_zoom * player_multiplier
}

pub(super) fn append_marker_area(actors: &mut Vec<Actor>, center_x: f32, y1: f32, y2: f32, width: f32) {
    if !y1.is_finite() || !y2.is_finite() {
        return;
    }
    let marker_height = practice_marker_bar_height();
    let top = y1.min(y2).max(-marker_height);
    let bottom = y1.max(y2).min(screen_height() + marker_height);
    if bottom - top <= 1.0 {
        return;
    }
    actors.push(act!(quad:
        align(0.5, 0.0):
        xy(center_x, top):
        zoomto(width, bottom - top):
        diffuse(1.0, 0.0, 0.0, 0.3):
        z(MARKER_Z - 1.0)
    ));
}

pub(super) fn append_marker_bar(actors: &mut Vec<Actor>, center_x: f32, y: f32, width: f32, shade: f32) {
    let marker_height = practice_marker_bar_height();
    if !y.is_finite() || y < -marker_height || y > screen_height() + marker_height {
        return;
    }
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(center_x, y):
        zoomto(width, marker_height):
        diffuse(shade, shade, shade, 0.5):
        z(MARKER_Z)
    ));
}

pub(super) fn append_field_cursor(
    actors: &mut Vec<Actor>,
    center_x: f32,
    y: f32,
    width: f32,
    zoom: f32,
    snap_index: usize,
) {
    let marker_height = practice_marker_bar_height();
    if !y.is_finite() || y < -marker_height || y > screen_height() + marker_height {
        return;
    }
    let side_gap = ScrollSpeedSetting::ARROW_SPACING * 0.5 * zoom;
    let frame = snap_index.min(SNAP_LABELS.len().saturating_sub(1)) as u32;
    append_snap_cursor_heart(
        actors,
        width.mul_add(-0.5, center_x) - side_gap,
        y,
        zoom,
        frame,
    );
    append_snap_cursor_heart(
        actors,
        width.mul_add(0.5, center_x) + side_gap,
        y,
        zoom,
        frame,
    );
}

pub(super) fn append_snap_cursor_heart(actors: &mut Vec<Actor>, x: f32, y: f32, zoom: f32, frame: u32) {
    actors.push(act!(sprite_static(EDIT_FIELD_CURSOR_TEX):
        align(0.5, 0.5):
        xy(x, y):
        zoom(zoom * EDIT_SNAP_CURSOR_ZOOM):
        setstate(frame):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(EDIT_FIELD_CURSOR_Z)
    ));
}

pub(super) fn build_practice_density_graph(gameplay: &ActiveGameplayStage) -> PracticeDensityGraph {
    let chart = gameplay.chart(0);
    let chart_type = chart.map_or("", |chart| chart.chart_type.as_str());
    let notefield_width = practice_style_notefield_width(chart_type, gameplay.cols_per_player());
    let geom = practice_density_geom(
        screen_width(),
        screen_height(),
        notefield_width,
        gameplay.num_players() == 1 && gameplay.cols_per_player() >= 8,
    );
    let first_second = gameplay.music_time_for_beat(0.0).min(0.0);
    let last_second = gameplay.song().precise_last_second();
    let duration = (last_second - first_second).max(0.001);
    let mesh = chart.and_then(|chart| {
        let mut vertices = density::build_density_histogram_mesh(
            &chart.measure_nps_vec,
            chart.max_nps,
            &chart.measure_seconds_vec,
            first_second,
            last_second,
            geom.length,
            geom.thickness,
            0.0,
            geom.length,
            None,
            1.0,
        );
        rotate_practice_density_mesh(&mut vertices, geom.thickness);
        (!vertices.is_empty()).then(|| Arc::from(vertices))
    });
    PracticeDensityGraph {
        mesh,
        geom,
        duration,
    }
}

pub(super) fn practice_style_notefield_width(chart_type: &str, cols_per_player: usize) -> f32 {
    let column_width = if chart_type.starts_with("pump-") {
        50.0
    } else {
        64.0
    };
    cols_per_player as f32 * column_width
}

pub(super) fn practice_density_geom(
    screen_w: f32,
    screen_h: f32,
    notefield_w: f32,
    double: bool,
) -> PracticeDensityGeom {
    // PARITY[Simply Love ScreenPractice overlay.lua]: the horizontal graph is
    // rotated into this strip after applying its 4:3 and double-play offsets.
    let is_4_3 = screen_w / screen_h.max(1.0) <= 1.4;
    let mut length = (screen_h - 100.0).max(1.0);
    let mut thickness = 50.0;
    let mut y = 80.0;
    let mut x_offset = notefield_w / if double { 2.2 } else { 1.3 };
    if is_4_3 {
        thickness = 25.0;
        x_offset = notefield_w / 1.5 - 1.0;
        if double {
            length = (screen_h - 200.0).max(1.0);
            x_offset = notefield_w / 2.7;
            y = 180.0;
        }
    }
    PracticeDensityGeom {
        x: screen_w.mul_add(0.5, x_offset - thickness),
        y,
        length,
        thickness,
    }
}

pub(super) fn rotate_practice_density_mesh(vertices: &mut [MeshVertex], thickness: f32) {
    for vertex in vertices {
        let [along, height] = vertex.pos;
        vertex.pos = [thickness - height, along];
    }
}

pub(super) fn append_density_graph(state: &PracticeOverlay<'_>, actors: &mut Vec<Actor>) {
    let graph = &state.presentation.density_graph;
    if let Some(mesh) = &graph.mesh {
        actors.push(Actor::Mesh {
            align: [0.0, 0.0],
            offset: [graph.geom.x, graph.geom.y],
            size: [
                SizeSpec::Px(graph.geom.thickness),
                SizeSpec::Px(graph.geom.length),
            ],
            tint: [1.0; 4],
            vertices: Arc::clone(mesh),
            vertex_color_encoding: Default::default(),
            visible: true,
            blend: BlendMode::Alpha,
            z: PRACTICE_DENSITY_Z,
        });
    }

    // SL's position line scales the current second across LastSecond-FirstSecond.
    let progress = (state.gameplay.current_music_time_display() / graph.duration).clamp(0.0, 1.0);
    actors.push(act!(quad:
        align(0.0, 0.5):
        xy(graph.geom.x, graph.geom.length.mul_add(progress, graph.geom.y)):
        zoomto(graph.geom.thickness, PRACTICE_DENSITY_LINE_WIDTH):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(PRACTICE_DENSITY_LINE_Z)
    ));
}

pub(super) fn append_edit_overlay(state: &mut PracticeOverlay<'_>, actors: &mut Vec<Actor>) {
    let editor = state.session.editor();
    let source = EditInfoSource {
        cursor_beat: editor.cursor_beat(),
        current_second: state.gameplay.music_time_for_beat(editor.cursor_beat()),
        selection_anchor: editor.selection_anchor(),
        selection_end: editor.selection_end(),
        snap_index: editor.snap_index(),
    };
    state.presentation.edit_text.sync(state.gameplay, source);
    let labels = state.presentation.edit_text
        .labels
        .as_ref()
        .expect("Practice edit labels sync before actor construction");
    let status = &state.presentation.edit_text
        .info
        .as_ref()
        .expect("Practice edit info sync before actor construction")
        .1;
    let pc = practice_player_color(state);
    let header_font = machine_font_key(state.machine_font, FontRole::Header);
    actors.push(act!(text:
        font(header_font):
        settext(&labels.title):
        align(1.0, 0.5):
        xy(screen_width() - 35.0, 10.0):
        zoom(EDIT_HELP_HEADER_ZOOM):
        diffuse(pc[0], pc[1], pc[2], 1.0):
        z(3000)
    ));
    actors.push(act!(quad:
        align(1.0, 0.5):
        xy(screen_width(), 10.0):
        zoomto(30.0, 1.0):
        diffuse(1.0, 1.0, 1.0, 0.75):
        z(2999)
    ));

    append_help_section(
        actors,
        &labels.help_titles[0],
        &labels.help_bodies[0],
        0.0,
        pc,
        header_font,
    );
    append_help_section(
        actors,
        &labels.help_titles[1],
        &labels.help_bodies[1],
        EDIT_HELP_MENU_Y,
        pc,
        header_font,
    );
    append_help_section(
        actors,
        &labels.help_titles[2],
        &labels.help_bodies[2],
        EDIT_HELP_MISC_Y,
        pc,
        header_font,
    );
    actors.push(act!(text:
        font("miso"):
        settext(status):
        align(0.0, 0.0):
        xy(screen_width() - 150.0, 20.0):
        zoom(0.625):
        maxwidth(145.0):
        shadowlength(1.0):
        z(3000)
    ));
}

pub(super) fn append_flash_overlay(state: &PracticeOverlay<'_>, actors: &mut Vec<Actor>) {
    if let Some((text, remaining)) = state.presentation.flash.as_ref() {
        let alpha = remaining.clamp(0.0, 1.0);
        let label = text.clone();
        actors.push(act!(text:
            font("miso"):
            settext(label):
            align(0.5, 0.5):
            xy(screen_width() * 0.5, screen_height() - 80.0):
            zoom(0.9):
            diffuse(1.0, 1.0, 1.0, alpha):
            shadowlength(2.0):
            z(3001)
        ));
    }
}

pub(super) fn practice_player_color(state: &PracticeOverlay<'_>) -> [f32; 4] {
    color::simply_love_rgba(state.gameplay.active_color_index())
}

pub(super) enum PracticeNumber {
    Inline(InlineText),
    Heap(String),
}

impl PracticeNumber {
    pub(super) fn format(args: std::fmt::Arguments<'_>) -> Self {
        InlineText::format(args)
            .map(Self::Inline)
            .unwrap_or_else(|| Self::Heap(args.to_string()))
    }

    pub(super) fn as_str(&self) -> &str {
        match self {
            Self::Inline(text) => text.as_str(),
            Self::Heap(text) => text,
        }
    }
}

pub(super) fn build_edit_info_text_into(out: &mut String, source: EditInfoSource, suffix: &str) {
    let snap = SNAP_LABELS[source.snap_index];
    let cursor_beat = PracticeNumber::format(format_args!("{:.3}", source.cursor_beat));
    let current_second = PracticeNumber::format(format_args!("{:.6}", source.current_second));
    i18n::tr_fmt_into(
        out,
        "Practice",
        "InfoCurrentBeat",
        &[("beat", cursor_beat.as_str())],
    );
    out.push('\n');
    i18n::tr_fmt_into(
        out,
        "Practice",
        "InfoCurrentSecond",
        &[("sec", current_second.as_str())],
    );
    out.push('\n');
    i18n::tr_fmt_into(out, "Practice", "InfoSnapTo", &[("snap", snap)]);
    out.push('\n');
    if push_selection_info(out, source.selection_anchor, source.selection_end) {
        out.push('\n');
    }
    out.push_str(suffix);
}

pub(super) fn build_edit_info_suffix(gameplay: &ActiveGameplayStage) -> String {
    let chart = &gameplay.charts()[0];
    let song = gameplay.song();
    let difficulty = color::difficulty_display_name_for_song(&chart.difficulty, &song.title, true);
    let mut status = String::new();
    i18n::tr_fmt_into(
        &mut status,
        "Practice",
        "InfoDifficulty",
        &[
            ("difficulty", difficulty),
            (
                "meter",
                PracticeNumber::format(format_args!("{}", chart.meter)).as_str(),
            ),
        ],
    );
    status.push_str("\n\n");
    push_info_line(
        &mut status,
        &i18n::tr("Practice", "InfoMainTitle"),
        &song.title,
    );
    push_info_line(
        &mut status,
        &i18n::tr("Practice", "InfoSubtitle"),
        &song.subtitle,
    );
    push_info_line(
        &mut status,
        &i18n::tr("Practice", "InfoDescription"),
        &chart.description,
    );
    push_info_line(
        &mut status,
        &i18n::tr("Practice", "InfoChartName"),
        &chart.chart_name,
    );
    push_info_line(
        &mut status,
        &i18n::tr("Practice", "InfoStepAuthor"),
        &chart.step_artist,
    );
    push_info_line(
        &mut status,
        &i18n::tr("Practice", "InfoChartStyle"),
        &chart.chart_type,
    );
    status.push('\n');
    let totals = gameplay.display_totals_for_player(0);
    let stat_lines: [(&str, PracticeNumber); 8] = [
        (
            "InfoNumSteps",
            PracticeNumber::format(format_args!("{}", chart.stats.total_steps)),
        ),
        (
            "InfoNumJumps",
            PracticeNumber::format(format_args!("{}", chart.stats.jumps)),
        ),
        (
            "InfoNumHands",
            PracticeNumber::format(format_args!("{}", chart.stats.hands)),
        ),
        (
            "InfoNumHolds",
            PracticeNumber::format(format_args!("{}", totals.holds_total)),
        ),
        (
            "InfoNumMines",
            PracticeNumber::format(format_args!("{}", totals.mines_total)),
        ),
        (
            "InfoNumRolls",
            PracticeNumber::format(format_args!("{}", totals.rolls_total)),
        ),
        (
            "InfoNumLifts",
            PracticeNumber::format(format_args!("{}", chart.stats.lifts)),
        ),
        (
            "InfoNumFakes",
            PracticeNumber::format(format_args!("{}", chart.stats.fakes)),
        ),
    ];
    for (idx, (key, count)) in stat_lines.iter().enumerate() {
        if idx > 0 {
            status.push('\n');
        }
        i18n::tr_fmt_into(&mut status, "Practice", key, &[("count", count.as_str())]);
    }
    status
}

pub(super) fn push_selection_info(
    out: &mut String,
    selection_anchor: Option<f32>,
    selection_end: Option<f32>,
) -> bool {
    match (selection_anchor, selection_end) {
        (Some(start), Some(stop)) if stop > start => {
            let start = PracticeNumber::format(format_args!("{start:.3}"));
            let stop = PracticeNumber::format(format_args!("{stop:.3}"));
            i18n::tr_fmt_into(
                out,
                "Practice",
                "InfoSelectionBeatRange",
                &[("start", start.as_str()), ("stop", stop.as_str())],
            );
            true
        }
        (Some(start), None) => {
            let start = PracticeNumber::format(format_args!("{start:.3}"));
            i18n::tr_fmt_into(
                out,
                "Practice",
                "InfoSelectionBeatStart",
                &[("start", start.as_str())],
            );
            true
        }
        (None, Some(stop)) => {
            let stop = PracticeNumber::format(format_args!("{stop:.3}"));
            i18n::tr_fmt_into(
                out,
                "Practice",
                "InfoSelectionBeatEnd",
                &[("stop", stop.as_str())],
            );
            true
        }
        _ => false,
    }
}

pub(super) fn push_info_line(status: &mut String, label: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    status.push_str(label);
    status.push_str(":\n  ");
    push_clipped(status, value, EDIT_INFO_VALUE_CHARS);
    status.push('\n');
}

pub(super) fn push_clipped(status: &mut String, value: &str, max_chars: usize) {
    for (idx, ch) in value.chars().enumerate() {
        if idx == max_chars {
            status.push_str("...");
            return;
        }
        status.push(ch);
    }
}

pub(super) fn append_main_menu(state: &mut PracticeOverlay<'_>, actors: &mut Vec<Actor>) {
    let Some(menu) = state.session.menu() else {
        return;
    };
    let row_count = menu.kind.row_count();
    let selected_color = practice_player_color(state);
    state.presentation.menu_text.sync(menu.kind);
    let labels = state.presentation.menu_text
        .labels
        .as_deref()
        .expect("Practice menu labels sync before actor construction");
    debug_assert_eq!(labels.len(), row_count);
    for (idx, label) in labels.iter().enumerate() {
        append_menu_row(
            actors,
            idx,
            row_count,
            menu.selected == idx,
            label,
            selected_color,
        );
    }
}

pub(super) fn append_menu_row(
    actors: &mut Vec<Actor>,
    idx: usize,
    row_count: usize,
    selected: bool,
    label: &Arc<str>,
    selected_color: [f32; 4],
) {
    let y = menu_row_y(idx, row_count);
    let bg_x = screen_center_x();
    let bg_w = widescale(543.0, 720.0);
    let (bg, fg) = if selected {
        ([0.161, 0.196, 0.22, 0.95], selected_color)
    } else {
        ([0.027, 0.063, 0.086, 0.95], [1.0, 1.0, 1.0, 1.0])
    };
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(bg_x, y):
        zoomto(bg_w, EDIT_MENU_ROW_BG_HEIGHT):
        diffuse(bg[0], bg[1], bg[2], bg[3]):
        z(3100)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(label):
        align(0.0, 0.5):
        xy(screen_center_x() - EDIT_MENU_TITLE_X_OFFSET, y):
        zoom(EDIT_MENU_TEXT_ZOOM):
        diffuse(fg[0], fg[1], fg[2], fg[3]):
        shadowlength(1.0):
        z(3101)
    ));
}

pub(super) fn menu_row_y(idx: usize, row_count: usize) -> f32 {
    if row_count.is_multiple_of(2) {
        EDIT_MENU_ROW_HEIGHT.mul_add(
            0.5,
            EDIT_MENU_ROW_HEIGHT.mul_add(idx as f32 - (row_count / 2) as f32, screen_center_y()),
        )
    } else {
        EDIT_MENU_ROW_HEIGHT.mul_add(idx as f32 - (row_count / 2) as f32, screen_center_y())
    }
}

pub(super) fn append_help_section(
    actors: &mut Vec<Actor>,
    label: &Arc<str>,
    body: &Arc<str>,
    y: f32,
    player_color: [f32; 4],
    header_font: &'static str,
) {
    actors.push(act!(text:
        font(header_font):
        settext(label):
        align(0.0, 0.5):
        xy(35.0, y + 10.0):
        zoom(EDIT_HELP_HEADER_ZOOM):
        diffuse(player_color[0], player_color[1], player_color[2], 1.0):
        z(3000)
    ));
    actors.push(act!(quad:
        align(0.0, 0.5):
        xy(0.0, y + 10.0):
        zoomto(30.0, 1.0):
        diffuse(1.0, 1.0, 1.0, 0.75):
        z(2999)
    ));
    actors.push(act!(text:
        font("miso"):
        settext(body):
        align(0.0, 0.0):
        xy(10.0, y + 20.0):
        zoom(0.55):
        diffuse(1.0, 1.0, 1.0, 1.0):
        shadowlength(1.0):
        z(3000)
    ));
}

