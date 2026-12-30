use super::*;

pub(super) fn format_len(seconds: i32) -> String {
    let s = seconds.max(0) as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[inline(always)]
pub(super) fn format_bpm_value(bpm: f64) -> String {
    if !bpm.is_finite() || bpm <= 0.0 {
        return "?".to_string();
    }
    let rounded = bpm.round();
    if (bpm - rounded).abs() < 0.05 {
        format!("{}", rounded as i32)
    } else {
        format!("{bpm:.1}")
    }
}

pub(super) fn format_bpm_range(min_bpm: Option<f64>, max_bpm: Option<f64>) -> String {
    let (Some(min_bpm), Some(max_bpm)) = (min_bpm, max_bpm) else {
        return "?".to_string();
    };
    let lo = min_bpm.min(max_bpm);
    let hi = min_bpm.max(max_bpm);
    let lo_txt = format_bpm_value(lo);
    let hi_txt = format_bpm_value(hi);
    if (hi - lo).abs() < 0.05 {
        lo_txt
    } else {
        format!("{lo_txt}-{hi_txt}")
    }
}

#[inline(always)]
pub(super) fn course_selection_anim_beat(state: &State) -> f32 {
    // Keep course wheel pulse speed aligned with SelectMusic fallback (150 BPM).
    state.session_elapsed * 2.5
}

#[inline(always)]
pub(super) fn course_arrow_bounce01(selection_beat: f32, global_offset_seconds: f32) -> f32 {
    // Match SelectMusic arrow timing: effectperiod(1) + effectoffset(-10*GlobalOffsetSeconds).
    let effect_offset = -10.0 * global_offset_seconds;
    let t = (selection_beat + effect_offset).rem_euclid(1.0);
    (t * std::f32::consts::PI).sin().clamp(0.0, 1.0)
}

#[inline(always)]
pub(super) fn course_tracklist_scroll(
    entry_count: usize,
    visible_rows: usize,
    elapsed: f32,
) -> (usize, f32, usize) {
    if entry_count == 0
        || visible_rows == 0
        || entry_count <= COURSE_TRACKLIST_SCROLL_MIN_ENTRIES
        || entry_count <= visible_rows
    {
        return (0, 0.0, 0);
    }
    let max_start = entry_count - visible_rows;
    let step = COURSE_TRACKLIST_SCROLL_STEP_SECONDS.max(1e-3);
    let pause = COURSE_TRACKLIST_SCROLL_END_PAUSE_SECONDS.max(0.0);
    let sweep = max_start as f32 * step;
    let cycle = pause + sweep + pause + sweep;
    if cycle <= f32::EPSILON {
        return (0, 0.0, 0);
    }

    let mut t = elapsed.max(0.0).rem_euclid(cycle);
    let pos = if t < pause {
        0.0
    } else {
        t -= pause;
        if t < sweep {
            t / step
        } else {
            t -= sweep;
            if t < pause {
                max_start as f32
            } else {
                t -= pause;
                (max_start as f32 - t / step).max(0.0)
            }
        }
    }
    .clamp(0.0, max_start as f32);

    let start = pos.floor() as usize;
    let frac = pos - start as f32;
    let focus = pos.round().clamp(0.0, max_start as f32) as usize;
    (start, frac, focus)
}

pub(super) fn sl_select_music_bg_flash() -> Actor {
    act!(quad:
        align(0.0, 0.0):
        xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(-98):
        sleep(0.6):
        linear(0.5): alpha(0.0):
        linear(0.0): visible(false)
    )
}

pub fn music_wheel_runtime_request(state: &State) -> MusicWheelRuntimeRequest<'_> {
    MusicWheelRuntimeRequest {
        read_scores: true,
        rank_source: MusicWheelRankSource::None,
        score_mode: deadsync_config::theme::SelectMusicWheelScoreMode::None,
        score_type: deadsync_config::theme::SelectMusicWheelScoreType::Itg,
        show_failed_scores: false,
        sides: Default::default(),
        slots: music_wheel::runtime_slot_requests(
            &state.entries,
            state.selected_index,
            [None, None],
            [0, 0],
            state.context.play_style,
            None,
            music_wheel::WheelSlotOptions::default(),
        ),
    }
}

/// Compact identity for every field used by the Select Course wheel and score
/// requests. Content rebuilds receive a process-wide revision so replacing a
/// screen state cannot collide with the previous state's token.
pub use deadsync_theme::select_music::SelectCourseRuntimeToken;

#[inline(always)]
pub const fn runtime_token(state: &State) -> SelectCourseRuntimeToken {
    SelectCourseRuntimeToken {
        content_generation: state.wheel_content_generation,
        selected_index: state.selected_index,
    }
}

#[inline(always)]
pub fn score_runtime_request(state: &State) -> SelectCourseScoreRequest<'_> {
    let course_hash = selected_course_meta(state).map(|meta| meta.score_hash.as_str());
    SelectCourseScoreRequest { course_hash }
}

#[inline(always)]
pub fn sync_context(state: &mut State, context: SelectCourseContextView) {
    let course_filter_changed = state.context.policy.show_random_courses
        != context.policy.show_random_courses
        || state.context.policy.show_most_played_courses != context.policy.show_most_played_courses;
    let music_rate_changed = state.context.music_rate.to_bits() != context.music_rate.to_bits();
    state.context = context;
    if course_filter_changed {
        rebuild_displayed_entries(state);
    } else if music_rate_changed {
        rebuild_course_summary(state);
    }
}

#[inline(always)]
pub fn sync_runtime_view(state: &mut State, view: SelectCourseRuntimeView) {
    if let Some(players) = view.players {
        state.players = players;
        state.view_revision += 1;
    }
    if let Some(music_wheel) = view.music_wheel {
        state.music_wheel = music_wheel;
        state.view_revision += 1;
    }
    if let Some(score) = view.score
        && score != state.score_view
    {
        state.score_text = CourseScoreText::new(&score);
        state.score_view = score;
        state.view_revision += 1;
    }
}

/// Borrow the active wheel window, selected rating, and prepared records.
pub fn select_course_view<'a>(
    state: &'a State,
    loaded_banner: Option<&'a Arc<str>>,
) -> SelectCourseView<'a> {
    let rows = super::select_music::select_wheel_rows(
        &state.entries,
        state.selected_index,
        state.music_wheel.translated_titles,
        |_| false,
    );
    let item = selected_course_meta(state).map(|meta| {
        let rating = selected_course_rating(state, meta);
        let entries = rating.map_or(&[][..], |rating| rating.entries.as_slice());
        let (start, _, _) = course_tracklist_scroll(
            entries.len(),
            SELECT_COURSE_TRACK_ROWS,
            state.session_elapsed,
        );
        let summary = &state.summary_text;
        SelectCourseItem {
            title: &meta.name,
            author: &meta.scripter,
            description: &summary.description,
            songs: &summary.songs,
            bpm: &summary.bpm,
            length: &summary.length,
            rating: rating.map(|rating| rating.course_stepchart_label.as_str()),
            can_change_rating: selected_course_has_multiple_ratings(state),
            rating_focused: matches!(state.three_key_focus, ThreeKeyFocus::Rating),
            tracks: std::array::from_fn(|slot| {
                entries.get(start + slot).map(|entry| SelectCourseTrack {
                    number: start + slot + 1,
                    title: &entry.title,
                    banner_title: &entry.banner_title,
                    subtitle: &entry.subtitle,
                    artist: &entry.artist,
                    meter: &entry.meter_text,
                    difficulty: &entry.difficulty,
                })
            }),
            machine_record: state.score_view.machine_score_percent.map(|_| {
                [
                    state.score_text.machine_name.as_ref(),
                    state.score_text.machine_score.as_ref(),
                ]
            }),
            player_record: state.score_view.player_score_percent.map(|_| {
                [
                    state.score_text.player_name.as_ref(),
                    state.score_text.player_score.as_ref(),
                ]
            }),
        }
    });
    SelectCourseView {
        session_style: deadsync_theme::select_music::SessionStyleView {
            double: state.context.play_style.is_double(),
            versus: state.context.play_style.is_versus(),
            primary_side: profile_data::player_side_index(state.context.player_side),
        },
        rows,
        wheel_offset: state.wheel_offset_from_selection,
        selection_beat: course_selection_anim_beat(state),
        item,
        banner_texture: loaded_banner
            .filter(|key| key.as_ref() == state.current_banner_key.as_ref()),
        player_names: state
            .players
            .each_ref()
            .map(|player| player.joined.then_some(player.display_name.as_str())),
        music_rate: state.context.music_rate,
        prompt: match state.launch_prompt {
            StageLaunchPrompt::Hidden => SelectMusicPrompt::Hidden,
            StageLaunchPrompt::OfferOptions => SelectMusicPrompt::OfferOptions,
            StageLaunchPrompt::EnteringOptions => SelectMusicPrompt::EnteringOptions,
        },
    }
}

/// What all panels of this screen depend on.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct CourseScreenInput {
    pub(super) screen: PanelScreen,
    pub(super) visual_policy: crate::views::SimplyLoveVisualPolicyView,
    pub(super) context: SelectCourseContextView,
    pub(super) labels: u64,
    pub(super) view_revision: u64,
    pub(super) active_color_index: i32,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct HeaderInput {
    pub(super) screen: CourseScreenInput,
    pub(super) second: u64,
    pub(super) show_ex_score: bool,
}

/// The selected course and rating. The panels hold on to the course.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct RatingInput {
    pub(super) screen: CourseScreenInput,
    pub(super) course: usize,
    pub(super) rating_index: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct WheelInput {
    pub(super) screen: CourseScreenInput,
    pub(super) content_generation: u64,
    pub(super) entries: (usize, usize),
    pub(super) selected_index: usize,
    pub(super) offset_from_selection: f32,
}

/// The parts of this screen that mostly stand still. Each is composed again only
/// when its input changes.
#[derive(Default)]
pub(super) struct SelectCoursePanels {
    pub(super) header: Panel<HeaderInput>,
    pub(super) info: Panel<(RatingInput, usize), (Option<Arc<CourseMeta>>, Arc<str>)>,
    pub(super) tracks: Panel<(RatingInput, usize, f32), Option<Arc<CourseMeta>>>,
    pub(super) ratings: Panel<(RatingInput, usize), Option<Arc<CourseMeta>>>,
    pub(super) wheel: Panel<WheelInput, (), music_wheel::Pulse>,
}

/// The selected course as the panels draw it.
#[derive(Clone, Copy)]
pub(super) struct CourseView<'a> {
    pub(super) state: &'a State,
    pub(super) visual_policy: crate::views::SimplyLoveVisualPolicyView,
    pub(super) meta: Option<&'a CourseMeta>,
    pub(super) rating: Option<&'a CourseRatingMeta>,
    pub(super) is_p2_single: bool,
}

impl CourseView<'_> {
    pub(super) fn difficulty_color(&self) -> Option<[f32; 4]> {
        self.rating.map(|rating| {
            color::difficulty_rgba_with_scheme(
                rating.course_difficulty_name.as_str(),
                self.state.active_color_index,
                self.state.context.policy.difficulty_color_scheme,
            )
        })
    }

    /// The songs of the selected rating.
    pub(super) fn tracks(&self) -> &[CourseSongEntry] {
        self.rating.map_or(&[], |rating| &rating.entries)
    }
}

/// Where the track list and the rating column next to it go.
pub(super) struct TrackPanel {
    pub(super) rating_box_cx: f32,
    pub(super) rating_box_cy: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) cx: f32,
    pub(super) cy: f32,
    pub(super) top: f32,
    pub(super) bottom: f32,
}

impl TrackPanel {
    pub(super) fn current() -> Self {
        let panel_w = if is_wide() { 286.0 } else { 276.0 };
        let rating_box_cx = screen_center_x() - 26.0;
        let rating_box_cy = screen_center_y() + 67.0;
        let rating_box_left = COURSE_TRACKLIST_RATING_BOX_W.mul_add(-0.5, rating_box_cx);
        let rating_box_top = COURSE_TRACKLIST_RATING_BOX_H.mul_add(-0.5, rating_box_cy);
        let rating_box_bottom = COURSE_TRACKLIST_RATING_BOX_H.mul_add(0.5, rating_box_cy);
        let panel_right = rating_box_left - 2.0;
        let panel_h = rating_box_bottom - rating_box_top;
        Self {
            rating_box_cx,
            rating_box_cy,
            w: panel_w,
            h: panel_h,
            cx: panel_right - panel_w * 0.5,
            cy: rating_box_top + panel_h * 0.5,
            top: rating_box_top,
            bottom: rating_box_bottom,
        }
    }
}

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    push_actors_for_screen(actors, state, PanelScreen::current(asset_manager), visual_policy);
}

pub(super) fn push_actors_for_screen(
    actors: &mut Vec<Actor>,
    state: &State,
    screen: PanelScreen,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    actors.reserve(256);
    let meta = selected_course_meta(state);
    let view = CourseView {
        state,
        visual_policy,
        meta,
        rating: meta.and_then(|meta| selected_course_rating(state, meta)),
        is_p2_single: profile_data::is_single_p2_side(
            state.context.play_style,
            state.context.player_side,
        ),
    };
    let screen = CourseScreenInput {
        screen,
        visual_policy,
        context: state.context,
        labels: state.labels.revision,
        view_revision: state.view_revision,
        active_color_index: state.active_color_index,
    };
    let rating = RatingInput {
        screen,
        course: meta.map_or(0, address),
        rating_index: selected_course_rating_index(state),
    };
    let hold_course = || state.course_selection.meta.clone();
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
    actors.push(sl_select_music_bg_flash());
    panels.header.push(
        actors,
        HeaderInput {
            screen,
            second: state.session_timer.second(),
            show_ex_score: state.score_view.mode_show_ex_score,
        },
        || (),
        |actors, _| push_header(actors, state, visual_policy),
        |(), _| {},
    );
    panels.info.push(
        actors,
        (rating, address(&*state.current_banner_key)),
        || (hold_course(), Arc::clone(&state.current_banner_key)),
        |actors, _| push_course_info(actors, view),
        |(), _| {},
    );

    let tracks = view.tracks().len();
    let (first_track, scrolled, _) =
        course_tracklist_scroll(tracks, visible_track_rows(tracks), state.session_elapsed);
    panels.tracks.push(
        actors,
        (rating, first_track, scrolled),
        hold_course,
        |actors, _| push_tracks(actors, view, first_track, scrolled),
        |(), _| {},
    );

    let selection_animation_beat = course_selection_anim_beat(state);
    let step_artist = ((state.session_elapsed / 2.0).floor() as usize) % tracks.max(1);
    let bounce = course_arrow_bounce01(
        selection_animation_beat,
        state.context.policy.global_offset_seconds,
    );
    panels.ratings.push(
        actors,
        (rating, step_artist),
        hold_course,
        |actors, moving| push_ratings(actors, moving, view, step_artist, bounce),
        |(), arrow| {
            if let Actor::Sprite { offset, .. } = arrow {
                offset[0] = rating_arrow_x(view.is_p2_single, bounce);
            }
        },
    );

    let clock =
        music_wheel::PulseClock::at(state.selection_animation_timer, selection_animation_beat);
    panels.wheel.push(
        actors,
        WheelInput {
            screen,
            content_generation: state.wheel_content_generation,
            entries: (address(state.entries.as_slice()), state.entries.len()),
            selected_index: state.selected_index,
            offset_from_selection: state.wheel_offset_from_selection,
        },
        || (),
        |actors, moving| push_wheel(actors, moving, state, visual_policy, &clock),
        |pulse, actor| pulse.update(&clock, actor),
    );

    // Match ScreenSelectMusic out-prompt visual treatment.
    if state.launch_prompt != StageLaunchPrompt::Hidden {
        actors.push(act!(quad:
            align(0.0, 0.0): xy(0.0, 0.0):
            zoomto(screen_width(), screen_height()):
            diffuse(0.0, 0.0, 0.0, 0.0):
            cropbottom(1.0):
            fadebottom(0.5):
            z(1400):
            linear(TRANSITION_OUT_DURATION): cropbottom(-0.5): alpha(1.0)
        ));

        match state.launch_prompt {
            StageLaunchPrompt::OfferOptions => {
                actors.push(act!(text:
                    font(machine_font_key(visual_policy.machine_font, FontRole::Header)):
                    settext(Arc::clone(&state.labels.options_prompt)):
                    align(0.5, 0.5):
                    xy(screen_center_x(), screen_center_y()):
                    zoom(0.75):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(1401)
                ));
            }
            StageLaunchPrompt::EnteringOptions => {
                actors.push(act!(text:
                    font(machine_font_key(visual_policy.machine_font, FontRole::Header)):
                    settext(Arc::clone(&state.labels.options_prompt)):
                    align(0.5, 0.5):
                    xy(screen_center_x(), screen_center_y()):
                    zoom(0.75):
                    diffuse(1.0, 1.0, 1.0, 1.0):
                    z(1401):
                    linear(ENTERING_OPTIONS_FADE_OUT_SECONDS): alpha(0.0)
                ));
                actors.push(act!(text:
                    font(machine_font_key(visual_policy.machine_font, FontRole::Header)):
                    settext(Arc::clone(&state.labels.entering_options)):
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
            StageLaunchPrompt::Hidden => {}
        }
    }

    push_exit_prompt(actors, state, visual_policy);
}

pub(super) fn push_header(
    actors: &mut Vec<Actor>,
    state: &State,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    screen_bars::push(
        actors,
        state.labels.title.as_ref(),
        std::array::from_fn(|idx| screen_bars::Player {
            joined: state.players[idx].joined,
            guest: state.players[idx].guest,
            display_name: &state.players[idx].display_name,
            avatar_texture_key: state.players[idx].avatar_texture_key.as_deref(),
        }),
        visual_policy,
    );
    actors.push(timers::build_session(
        &state.session_timer,
        visual_policy.machine_font,
    ));

    actors.push(mode_pads::build_label(
        default_scorebox_mode_text(state.score_view.mode_show_ex_score),
        visual_policy.machine_font,
    ));
    actors.extend(mode_pads::build(
        state.context.play_style,
        state.context.joined,
    ));
}

/// The banner, the stats pane, and the box with the length and BPM.
pub(super) fn push_course_info(actors: &mut Vec<Actor>, view: CourseView<'_>) {
    let CourseView {
        state,
        visual_policy,
        rating: selected_rating,
        is_p2_single,
        ..
    } = view;
    let selected_diff_col = view.difficulty_color();
    let (banner_zoom, banner_cx, banner_cy) = if is_wide() {
        (0.7655, screen_center_x() - 170.0, 96.0)
    } else {
        (0.75, screen_center_x() - 166.0, 96.0)
    };
    actors.push(shared_banner::sprite(
        state.current_banner_key.clone(),
        banner_cx,
        banner_cy,
        BANNER_NATIVE_WIDTH,
        BANNER_NATIVE_HEIGHT,
        banner_zoom,
        51,
    ));

    let songs_label = Arc::clone(&state.labels.songs);
    let songs_value = Arc::clone(&state.summary_text.songs);
    let bpm_text = Arc::clone(&state.summary_text.bpm);
    let len_text = Arc::clone(&state.summary_text.length);

    let (stats_text, meter_text) = selected_rating.map_or_else(
        || (CourseStatsText::unknown(), unknown_text()),
        |rating| {
            (
                rating.stats_text.clone(),
                Arc::clone(&rating.course_meter_text),
            )
        },
    );

    let pane_sel_col =
        selected_diff_col.unwrap_or_else(|| color::simply_love_rgba(state.active_color_index));
    let pane_cx = if is_p2_single {
        screen_width().mul_add(0.75, 5.0)
    } else {
        screen_width().mul_add(0.25, -5.0)
    };
    select_pane::push_base(
        actors,
        select_pane::StatsPaneParams {
            machine_font: visual_policy.machine_font,
            pane_cx,
            accent_color: pane_sel_col,
            values: select_pane::StatsValues {
                steps: stats_text.steps,
                mines: stats_text.mines,
                jumps: stats_text.jumps,
                hands: stats_text.hands,
                holds: stats_text.holds,
                rolls: stats_text.rolls,
            },
            meter: Some(meter_text),
        },
    );
    let pane_layout = select_pane::layout();
    let lines = [
        (
            Arc::clone(&state.score_text.machine_name),
            Arc::clone(&state.score_text.machine_score),
        ),
        (
            Arc::clone(&state.score_text.player_name),
            Arc::clone(&state.score_text.player_score),
        ),
    ];
    for (i, (name, pct)) in lines.into_iter().enumerate() {
        actors.push(act!(text: font("miso"): settext(name): align(0.5, 0.5): xy(50.0f32.mul_add(-pane_layout.text_zoom, pane_cx + pane_layout.cols[2]), pane_layout.pane_top + pane_layout.rows[i]): maxwidth(30.0): zoom(pane_layout.text_zoom): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
        actors.push(act!(text: font("miso"): settext(pct): align(1.0, 0.5): xy(25.0f32.mul_add(pane_layout.text_zoom, pane_cx + pane_layout.cols[2]), pane_layout.pane_top + pane_layout.rows[i]): zoom(pane_layout.text_zoom): z(121): diffuse(0.0, 0.0, 0.0, 1.0)));
    }

    let (box_w, frame_x, frame_y) = if is_wide() {
        (320.0, screen_center_x() - 170.0, screen_center_y() - 55.0)
    } else {
        (310.0, screen_center_x() - 165.0, screen_center_y() - 55.0)
    };
    actors.push(Actor::Frame {
        align: [0.0, 0.0],
        offset: [frame_x, frame_y],
        size: [SizeSpec::Px(box_w), SizeSpec::Px(50.0)],
        background: None,
        z: 51,
        children: vec![
            act!(quad:
                setsize(box_w, 50.0):
                diffuse(UI_BOX_BG_COLOR[0], UI_BOX_BG_COLOR[1], UI_BOX_BG_COLOR[2], UI_BOX_BG_COLOR[3])
            ),
            Actor::Frame {
                align: [0.0, 0.0],
                offset: [-110.0, -6.0],
                size: [SizeSpec::Fill, SizeSpec::Fill],
                background: None,
                z: 0,
                children: vec![
                    act!(text: font("miso"): settext(songs_label): align(1.0, 0.0): y(-11.0): maxwidth(56.0): diffuse(0.5, 0.5, 0.5, 1.0): z(52)),
                    act!(text: font("miso"): settext(songs_value): align(0.0, 0.0): xy(5.0, -11.0): maxwidth(box_w - 60.0): zoomtoheight(15.0): diffuse(1.0, 1.0, 1.0, 1.0): z(52)),
                    act!(text: font("miso"): settext(Arc::clone(&state.labels.bpm)): align(1.0, 0.0): y(10.0): diffuse(0.5, 0.5, 0.5, 1.0): z(52)),
                    act!(text: font("miso"): settext(bpm_text): align(0.0, 0.0): xy(5.0, 10.0): zoomtoheight(15.0): diffuse(1.0, 1.0, 1.0, 1.0): z(52)),
                    act!(text: font("miso"): settext(Arc::clone(&state.labels.length)): align(1.0, 0.0): xy(box_w - 130.0, 10.0): diffuse(0.5, 0.5, 0.5, 1.0): z(52)),
                    act!(text: font("miso"): settext(len_text): align(0.0, 0.0): xy(box_w - 125.0, 10.0): zoomtoheight(15.0): diffuse(1.0, 1.0, 1.0, 1.0): z(52)),
                ],
            },
        ],
    });

    let panel = TrackPanel::current();
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(panel.cx, panel.cy):
        setsize(panel.w, panel.h):
        z(120):
        diffuse(UI_BOX_BG_COLOR[0], UI_BOX_BG_COLOR[1], UI_BOX_BG_COLOR[2], UI_BOX_BG_COLOR[3])
    ));
}

pub(super) fn visible_track_rows(tracks: usize) -> usize {
    tracks.clamp(1, COURSE_TRACKLIST_TARGET_VISIBLE_ROWS)
}

/// The songs of the course, scrolled `frac` of a row past row `start_idx`.
pub(super) fn push_tracks(actors: &mut Vec<Actor>, view: CourseView<'_>, start_idx: usize, frac: f32) {
    let state = view.state;
    let TrackPanel {
        w: panel_w,
        h: panel_h,
        cx: panel_cx,
        top: panel_top,
        bottom: panel_bottom,
        ..
    } = TrackPanel::current();
    let list_left_x = panel_cx - panel_w * 0.5 + 10.0;
    let list_title_x = list_left_x + 38.0;
    let list_start_y = panel_top + 8.0 + COURSE_TRACKLIST_TEXT_Y_OFFSET;
    let list_right_pad = 14.0;
    let list_clip = Some([panel_cx - panel_w * 0.5, panel_top, panel_w, panel_h]);
    if let Some(rating) = view.rating
        && !rating.entries.is_empty()
    {
        let row_spacing = COURSE_TRACKLIST_ROW_SPACING;
        let rows_to_draw = visible_track_rows(rating.entries.len()) + 2;
        let title_maxwidth = (panel_w - (list_title_x - list_left_x) - list_right_pad).max(40.0);
        for row in 0..rows_to_draw {
            let idx = start_idx + row;
            if idx >= rating.entries.len() {
                break;
            }
            let entry = &rating.entries[idx];
            let y = frac.mul_add(
                -row_spacing,
                (row as f32).mul_add(row_spacing, list_start_y),
            );
            if y > panel_bottom + row_spacing {
                break;
            }
            let diff_color = color::difficulty_rgba_with_scheme(
                &entry.difficulty,
                state.active_color_index,
                state.context.policy.difficulty_color_scheme,
            );
            let mut meter_actor = act!(text:
                font("miso"):
                settext(Arc::clone(&entry.meter_text)):
                align(0.0, 0.0):
                xy(list_left_x, y):
                zoomtoheight(COURSE_TRACKLIST_TEXT_HEIGHT):
                maxwidth(34.0):
                z(121):
                diffuse(diff_color[0], diff_color[1], diff_color[2], 1.0)
            );
            if let Actor::Text { clip, .. } = &mut meter_actor {
                *clip = list_clip;
            }
            actors.push(meter_actor);

            let mut title_actor = act!(text:
                font("miso"):
                settext(Arc::clone(&entry.title)):
                align(0.0, 0.0):
                xy(list_title_x, y):
                zoomtoheight(COURSE_TRACKLIST_TEXT_HEIGHT):
                maxwidth(title_maxwidth):
                z(121):
                diffuse(1.0, 1.0, 1.0, 1.0)
            );
            if let Actor::Text { clip, .. } = &mut title_actor {
                *clip = list_clip;
            }
            actors.push(title_actor);
        }
    } else {
        let mut no_course_actor = act!(text:
            font("miso"):
            settext(Arc::clone(&state.labels.select_hint)):
            align(0.0, 0.0):
            xy(list_left_x, list_start_y):
            zoom(0.72):
            maxwidth(panel_w - 16.0):
            z(121):
            diffuse(1.0, 1.0, 1.0, 1.0)
        );
        if let Actor::Text { clip, .. } = &mut no_course_actor {
            *clip = list_clip;
        }
        actors.push(no_course_actor);
    }
}

pub(super) fn rating_arrow_x(is_p2_single: bool, bounce: f32) -> f32 {
    let rating_box_cx = TrackPanel::current().rating_box_cx;
    let (arrow_x0, arrow_dx) = if is_p2_single {
        (rating_box_cx + 8.0, 3.0 * bounce)
    } else {
        (rating_box_cx - 27.0, -3.0 * bounce)
    };
    arrow_x0 + arrow_dx
}

/// The ratings of the course with the arrow at the selected one, a step artist,
/// and the description.
pub(super) fn push_ratings(
    actors: &mut Vec<Actor>,
    moving: &mut Moving<()>,
    view: CourseView<'_>,
    step_artist: usize,
    bounce: f32,
) {
    let CourseView {
        state,
        visual_policy,
        meta: selected_meta,
        rating: selected_rating,
        is_p2_single,
    } = view;
    let TrackPanel {
        rating_box_cx,
        rating_box_cy,
        w: panel_w,
        h: panel_h,
        cx: panel_cx,
        cy: panel_cy,
        ..
    } = TrackPanel::current();
    let selected_rating_index = selected_course_rating_index(state);
    let selected_diff_col = view.difficulty_color();
    let desc_text = Arc::clone(&state.summary_text.description);
    let (step_idx_text, step_artist_text, step_artist_col) = match selected_rating {
        Some(rating) if !rating.entries.is_empty() => {
            let entry = &rating.entries[step_artist];
            (
                Arc::clone(&entry.index_text),
                Arc::clone(&entry.step_artist),
                selected_diff_col.unwrap_or([0.5, 0.5, 0.5, 1.0]),
            )
        }
        Some(_) => (
            missing_step_index_text(),
            Arc::clone(&state.labels.step_artist),
            selected_diff_col.unwrap_or([0.5, 0.5, 0.5, 1.0]),
        ),
        _ => (
            missing_step_index_text(),
            Arc::clone(&state.labels.step_artist),
            [0.5, 0.5, 0.5, 1.0],
        ),
    };
    let has_desc = !desc_text.trim().is_empty();
    actors.push(act!(quad:
        align(0.5, 0.5):
        xy(rating_box_cx, rating_box_cy):
        setsize(COURSE_TRACKLIST_RATING_BOX_W, COURSE_TRACKLIST_RATING_BOX_H):
        z(120):
        diffuse(UI_BOX_BG_COLOR[0], UI_BOX_BG_COLOR[1], UI_BOX_BG_COLOR[2], UI_BOX_BG_COLOR[3])
    ));
    let rating_len = selected_meta.map_or(0, |meta| meta.ratings.len());
    let rating_top_index = if rating_len > COURSE_RATING_VISIBLE_SLOTS {
        selected_rating_index
            .saturating_sub(COURSE_RATING_VISIBLE_SLOTS - 1)
            .min(rating_len - COURSE_RATING_VISIBLE_SLOTS)
    } else {
        0
    };
    if let Some(meta) = selected_meta {
        for slot in 0..COURSE_RATING_VISIBLE_SLOTS {
            let y = ((slot as i32 - 2) as f32).mul_add(30.0, rating_box_cy);
            actors.push(act!(quad:
                align(0.5, 0.5):
                xy(rating_box_cx, y):
                setsize(28.0, 28.0):
                z(121):
                diffuse(0.059, 0.059, 0.059, 1.0)
            ));
            let idx = rating_top_index + slot;
            if idx >= meta.ratings.len() {
                continue;
            }
            if let Some(rating) = meta.ratings[idx].as_ref() {
                let color = color::difficulty_rgba_with_scheme(
                    rating.course_difficulty_name.as_str(),
                    state.active_color_index,
                    state.context.policy.difficulty_color_scheme,
                );
                actors.push(act!(text:
                    font(machine_font_key(visual_policy.machine_font, FontRole::Header)):
                    settext(Arc::clone(&rating.course_meter_text)):
                    align(0.5, 0.5):
                    xy(rating_box_cx, y):
                    zoom(0.45):
                    z(122):
                    diffuse(color[0], color[1], color[2], 1.0)
                ));
            }
        }
    }
    if rating_len > 0 {
        let selected_slot = (selected_rating_index.saturating_sub(rating_top_index))
            .min(COURSE_RATING_VISIBLE_SLOTS - 1);
        let arrow_y = ((selected_slot as i32 - 2) as f32).mul_add(30.0, rating_box_cy) + 1.0;
        let arrow_rot = if is_p2_single { 180.0 } else { 0.0 };
        moving.next(actors, ());
        actors.push(act!(sprite("meter_arrow.png"):
            align(0.0, 0.5):
            xy(rating_arrow_x(is_p2_single, bounce), arrow_y):
            rotationz(arrow_rot):
            zoom(0.575):
            z(122)
        ));
    }

    let step_artist_x0 = if is_p2_single {
        screen_center_x() - 244.0
    } else if is_wide() {
        screen_center_x() - 355.5
    } else {
        screen_center_x() - 345.5
    };
    let step_artist_y = 0.5f32.mul_add(-(screen_height() / 28.0), screen_center_y() - 9.0);
    step_artist_bar::push(
        actors,
        step_artist_bar::StepArtistBarParams {
            x0: step_artist_x0,
            center_y: step_artist_y,
            layout: step_artist_bar::StepArtistBarLayout::Legacy,
            expanded_line_count: 0,
            accent_color: step_artist_col,
            z_base: 122,
            label_text: step_idx_text.into(),
            label_max_width: 22.0,
            artist_text: step_artist_text.into(),
            artist_x_offset: 60.0,
            artist_max_width: 138.0,
            artist_color: [
                UI_BOX_BG_COLOR[0],
                UI_BOX_BG_COLOR[1],
                UI_BOX_BG_COLOR[2],
                1.0,
            ],
        },
    );

    if has_desc {
        actors.push(act!(quad:
            align(0.5, 0.5):
            xy(panel_cx, panel_cy + panel_h * 0.5 - 9.0):
            setsize(panel_w, 16.0):
            z(122):
            diffuse(0.0, 0.0, 0.0, 0.5)
        ));
        actors.push(act!(text:
            font("miso"):
            settext(desc_text):
            align(0.5, 0.5):
            xy(panel_cx, panel_cy + panel_h * 0.5 - 9.0):
            zoom(0.72):
            maxwidth(panel_w - 8.0):
            z(123):
            diffuse(1.0, 1.0, 1.0, 1.0)
        ));
    }
}

/// The wheel, and the prompt that covers the ratings while no course is selected.
pub(super) fn push_wheel(
    actors: &mut Vec<Actor>,
    moving: &mut Moving<music_wheel::Pulse>,
    state: &State,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
    clock: &music_wheel::PulseClock,
) {
    music_wheel::push_moving(
        actors,
        &music_wheel::MusicWheelParams {
            machine_font: visual_policy.machine_font,
            entries: &state.entries,
            selected_index: state.selected_index,
            position_offset_from_selection: state.wheel_offset_from_selection,
            selection_animation_timer: state.selection_animation_timer,
            selection_animation_beat: course_selection_anim_beat(state),
            color_pack_headers: true,
            pack_color_indices: None,
            song_box_color: None,
            song_text_color: Some(COURSE_WHEEL_SONG_TEXT_COLOR),
            song_text_color_overrides: Some(&state.course_text_color_overrides),
            show_pack_sync: false,
            show_golf_pars: false,
            show_music_wheel_grades: true,
            show_music_wheel_lamps: true,
            itl_rank_mode: deadsync_config::theme::SelectMusicItlRankMode::None,
            show_itl_points: false,
            song_select_bg_mode: deadsync_config::theme::SelectMusicSongSelectBgMode::Off,
            song_select_bg_paths: &[],
            song_select_bg_texture_keys: &[],
            expanded_series_name: None,
            expanded_pack_name: None,
            new_pack_names: None,
            default_sync_offset: deadsync_config::theme::DefaultSyncOffset::Null,
            runtime: &state.music_wheel,
        },
        clock,
        moving,
    );

    if !matches!(
        state.entries.get(state.selected_index),
        Some(MusicWheelEntry::Song(_))
    ) {
        actors.push(act!(text:
            font("miso"):
            settext(Arc::clone(&state.labels.pick_prompt)):
            align(0.5, 0.5):
            xy(screen_center_x() - 26.0, screen_center_y() + 67.0):
            zoom(0.8):
            z(122):
            diffuse(1.0, 1.0, 1.0, 0.8)
        ));
    }
}

/// The existing confirmation remains available over alternate course layouts.
pub fn push_exit_prompt(
    actors: &mut Vec<Actor>,
    state: &State,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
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
            settext(Arc::clone(&state.labels.exit_prompt)):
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
        let no_label = Arc::clone(&state.labels.no);
        let yes_label = Arc::clone(&state.labels.yes);
        let no_info = Arc::clone(&state.labels.keep_playing);
        let yes_info = Arc::clone(&state.labels.finished);
        push_exit_prompt_choice(
            actors,
            cx - SL_EXIT_PROMPT_CHOICE_X_OFFSET,
            SL_EXIT_PROMPT_CHOICE_Y,
            no_label,
            no_info,
            active_choice == 0,
            zoom_no,
            p2_color,
            choices_alpha,
            1502,
            visual_policy.machine_font,
        );
        push_exit_prompt_choice(
            actors,
            cx + SL_EXIT_PROMPT_CHOICE_X_OFFSET,
            SL_EXIT_PROMPT_CHOICE_Y,
            yes_label,
            yes_info,
            active_choice == 1,
            zoom_yes,
            p2_color,
            choices_alpha,
            1502,
            visual_policy.machine_font,
        );
    }
}

pub fn get_actors(state: &State, asset_manager: &dyn AssetView) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(256);
    push_actors(
        &mut actors,
        state,
        asset_manager,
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
    pub(super) fn lerp(a: f32, b: f32, t: f32) -> f32 {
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
