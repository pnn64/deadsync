use super::*;

#[inline(always)]
pub(super) fn course_group_name(path: &Path) -> String {
    path.parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| tr("SelectCourse", "CoursesGroup").to_string())
}

#[inline(always)]
pub fn course_title(name: &str) -> std::borrow::Cow<'_, str> {
    if name.is_empty() {
        tr("SelectCourse", "UntitledCourse").to_string().into()
    } else {
        std::borrow::Cow::Borrowed(name)
    }
}

pub fn course_stepchart_label(difficulty_name: &str, meter: Option<u32>) -> String {
    let idx = standard_difficulty_index(difficulty_name).unwrap_or(2);
    let display = color::DISPLAY_DIFFICULTY_NAMES[idx];
    if let Some(meter) = meter {
        format!("{display} {meter}")
    } else {
        display.to_string()
    }
}

#[inline(always)]
pub(super) fn chart_step_artist(chart: &ChartData) -> String {
    if chart.difficulty.eq_ignore_ascii_case("edit") && !chart.description.trim().is_empty() {
        chart.description.clone()
    } else if !chart.step_artist.trim().is_empty() {
        chart.step_artist.clone()
    } else {
        tr("SelectCourse", "UnknownStepArtist").to_string()
    }
}

pub(super) fn make_course_song(meta: &CourseMeta) -> SongData {
    let default_artist = meta.scripter.trim().is_empty().then(|| tr("SelectCourse", "CourseScripter"));
    course_song_stub(
        &meta.path, &meta.name, default_artist.as_deref().unwrap_or(&meta.scripter), meta.banner_path.as_deref(),
        meta.min_bpm, meta.max_bpm, meta.total_length_seconds,
    )
}

pub(super) fn build_init_data(
    catalog: &PreparedCourseCatalog,
    translated_titles: bool,
) -> InitData {
    let mut grouped: HashMap<String, Vec<Arc<CourseMeta>>> = HashMap::new();
    let mut course_meta_by_path = HashMap::with_capacity(catalog.courses().len());
    for prepared in catalog.courses() {
        let ratings: Vec<_> = prepared.ratings().iter().zip(COURSE_RATING_ORDER).map(|(rating, difficulty)| {
            let rating = rating.as_ref()?;
            let entries: Vec<_> = rating.charts().enumerate().map(|(index, (song, chart))| {
                CourseSongEntry::new(
                    song.display_full_title(translated_titles),
                    chart.difficulty.to_ascii_lowercase(),
                    chart.meter,
                    index,
                    chart_step_artist(chart),
                ).with_banner(song, translated_titles)
            }).collect();
            let course_difficulty_name = course::difficulty_label(difficulty).to_owned();
            let course_meter = rating.course_meter;
            let course_stepchart_label = course_stepchart_label(&course_difficulty_name, course_meter);
            let course_meter_text = course_meter.map_or_else(unknown_text, |meter| Arc::from(meter.to_string()));
            let entry_count_text = Arc::from(entries.len().to_string());
            let stats_text = CourseStatsText::new(&rating.totals, rating.rated_entry_count > 0);
            Some(CourseRatingMeta {
                course_difficulty: difficulty,
                entries,
                stats_text,
                course_difficulty_name,
                course_stepchart_label,
                course_meter_text,
                entry_count_text,
                min_bpm: rating.min_bpm,
                max_bpm: rating.max_bpm,
                total_length_seconds: rating.total_length_seconds,
            })
        }).collect();
        let default_rating_index = prepared.default_rating_index();
        let default_rating = ratings[default_rating_index]
            .as_ref().expect("every course retains at least one rating");
        let meta = Arc::new(CourseMeta {
            path: prepared.path().to_path_buf(),
            score_hash: prepared.score_hash().to_owned(),
            name: course_title(prepared.name()).into_owned(),
            scripter: prepared.scripter().to_owned(),
            description: Arc::from(prepared.description()),
            banner_path: prepared.banner_path().map(Path::to_path_buf),
            default_rating_index,
            min_bpm: default_rating.min_bpm,
            max_bpm: default_rating.max_bpm,
            total_length_seconds: default_rating.total_length_seconds,
            ratings,
            has_random_entries: prepared.has_random_entries(),
            has_most_played_entries: prepared.has_most_played_entries(),
        });
        grouped.entry(course_group_name(&meta.path)).or_default().push(meta.clone());
        course_meta_by_path.insert(meta.path.clone(), meta);
    }

    let mut all_courses: Vec<Arc<CourseMeta>> = grouped.into_values().flatten().collect();
    all_courses.sort_by_cached_key(|c| c.name.to_ascii_lowercase());

    let mut all_entries = Vec::with_capacity(all_courses.len());
    let mut course_text_color_overrides = HashMap::with_capacity(all_courses.len());
    for meta in all_courses {
        let song_stub = Arc::new(make_course_song(&meta));
        if meta.has_random_entries {
            course_text_color_overrides.insert(
                Arc::as_ptr(&song_stub) as usize,
                COURSE_WHEEL_RANDOM_TEXT_COLOR,
            );
        }
        all_entries.push(MusicWheelEntry::Song(song_stub));
    }

    InitData {
        all_entries,
        course_meta_by_path,
        course_text_color_overrides,
    }
}

pub(super) fn rebuild_displayed_entries(state: &mut State) {
    state.wheel_content_generation = WHEEL_CONTENT_GENERATION.fetch_add(1, Ordering::Relaxed);
    let selected_path = match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song.simfile_path.clone()),
        _ => None,
    };
    state.entries.clear();
    state.entries.reserve(state.all_entries.len());
    for entry in &state.all_entries {
        let include = match entry {
            MusicWheelEntry::Song(song) => state
                .course_meta_by_path
                .get(&song.simfile_path)
                .is_none_or(|meta| {
                    (state.context.policy.show_random_courses || !meta.has_random_entries)
                        && (state.context.policy.show_most_played_courses
                            || !meta.has_most_played_entries)
                }),
            MusicWheelEntry::PackHeader { .. } => true,
            MusicWheelEntry::Random(_) => false,
        };
        if include {
            state.entries.push(entry.clone());
        }
    }
    if state.entries.is_empty() {
        state.selected_index = 0;
        state.prev_selected_index = 0;
        state.wheel_offset_from_selection = 0.0;
        state.time_since_selection_change = 0.0;
        state.last_requested_banner_source = None;
        state.banner_high_quality_requested = false;
        state.last_rating_nav_dir_p1 = None;
        state.last_rating_nav_time_p1 = None;
        state.last_rating_nav_dir_p2 = None;
        state.last_rating_nav_time_p2 = None;
        sync_course_selection(state);
        return;
    }
    if let Some(path) = selected_path
        && let Some(index) = state.entries.iter().position(
            |entry| matches!(entry, MusicWheelEntry::Song(song) if song.simfile_path == path),
        )
    {
        state.selected_index = index;
    }
    state.selected_index = state
        .selected_index
        .min(state.entries.len().saturating_sub(1));
    state.prev_selected_index = state.selected_index;
    state.wheel_offset_from_selection = 0.0;
    state.time_since_selection_change = 0.0;
    state.last_requested_banner_source = None;
    state.banner_high_quality_requested = false;
    state.last_rating_nav_dir_p1 = None;
    state.last_rating_nav_time_p1 = None;
    state.last_rating_nav_dir_p2 = None;
    state.last_rating_nav_time_p2 = None;
    sync_course_selection(state);
}

pub(super) fn selected_course_meta(state: &State) -> Option<&CourseMeta> {
    state.course_selection.meta.as_deref()
}

pub(super) fn course_selection_matches(state: &State) -> bool {
    match (
        state.entries.get(state.selected_index),
        selected_course_meta(state),
    ) {
        (Some(MusicWheelEntry::Song(song)), Some(meta)) => song.simfile_path == meta.path,
        (Some(MusicWheelEntry::PackHeader { .. }) | None, None) => true,
        _ => false,
    }
}

pub(super) fn stored_rating_index(state: &State, meta: &CourseMeta) -> usize {
    let len = meta.ratings.len();
    if len == 0 {
        return 0;
    }
    let preferred = state
        .selected_rating_index_by_path
        .get(meta.path.as_path())
        .copied()
        .unwrap_or(meta.default_rating_index)
        .min(len.saturating_sub(1));
    nearest_filled_slot(&meta.ratings, preferred).unwrap_or(preferred)
}

pub(super) fn sync_course_selection(state: &mut State) {
    let meta = state
        .entries
        .get(state.selected_index)
        .and_then(|entry| match entry {
            MusicWheelEntry::Song(song) => state.course_meta_by_path.get(&song.simfile_path),
            MusicWheelEntry::PackHeader { .. } | MusicWheelEntry::Random(_) => None,
        })
        .cloned();
    let rating_index = meta
        .as_deref()
        .map_or(0, |meta| stored_rating_index(state, meta));
    if let Some(meta) = meta.as_deref() {
        state
            .selected_rating_index_by_path
            .insert(meta.path.clone(), rating_index);
    }
    state.course_selection = CourseSelection { meta, rating_index };
    rebuild_course_summary(state);
}

pub fn restore_selection_for_course(
    state: &mut State,
    course_path: &Path,
    course_difficulty_name: Option<&str>,
) -> bool {
    let Some(index) = state.entries.iter().position(
        |entry| matches!(entry, MusicWheelEntry::Song(song) if song.simfile_path == course_path),
    ) else {
        return false;
    };
    state.selected_index = index;
    state.prev_selected_index = index;
    state.wheel_offset_from_selection = 0.0;
    state.time_since_selection_change = 0.0;
    sync_course_selection(state);

    if let Some(meta) = selected_course_meta(state) {
        let idx = course_difficulty_name
            .and_then(|diff_name| {
                meta.ratings.iter().position(|slot| {
                    slot.as_ref().is_some_and(|rating| {
                        rating
                            .course_difficulty_name
                            .eq_ignore_ascii_case(diff_name)
                    })
                })
            })
            .unwrap_or_else(|| selected_course_rating_index(state));
        set_selected_course_rating_index(state, idx);
    }

    state.last_rating_nav_dir_p1 = None;
    state.last_rating_nav_time_p1 = None;
    state.last_rating_nav_dir_p2 = None;
    state.last_rating_nav_time_p2 = None;
    true
}

#[inline(always)]
pub(super) const fn selected_course_rating_index(state: &State) -> usize {
    state.course_selection.rating_index
}

#[inline(always)]
pub(super) fn selected_course_rating<'a>(state: &State, meta: &'a CourseMeta) -> Option<&'a CourseRatingMeta> {
    meta.ratings
        .get(selected_course_rating_index(state))
        .and_then(Option::as_ref)
}

pub(super) fn rebuild_course_summary(state: &mut State) {
    let Some(meta) = selected_course_meta(state) else {
        state.summary_text = CourseSummaryText::empty();
        return;
    };
    let rating = selected_course_rating(state, meta);
    let min_bpm = rating.and_then(|rating| rating.min_bpm).or(meta.min_bpm);
    let max_bpm = rating.and_then(|rating| rating.max_bpm).or(meta.max_bpm);
    let length_seconds = rating
        .map(|rating| rating.total_length_seconds.max(0))
        .filter(|seconds| *seconds > 0)
        .unwrap_or_else(|| meta.total_length_seconds.max(0));
    let songs = rating.map_or_else(zero_count_text, |rating| {
        Arc::clone(&rating.entry_count_text)
    });
    let summary = CourseSummaryText::selected(
        songs,
        min_bpm,
        max_bpm,
        length_seconds,
        state.context.music_rate,
        Arc::clone(&meta.description),
    );
    state.summary_text = summary;
}

#[inline(always)]
pub(super) fn set_selected_course_rating_index(state: &mut State, idx: usize) {
    let Some(meta) = selected_course_meta(state) else {
        rebuild_course_summary(state);
        return;
    };
    if meta.ratings.is_empty() {
        rebuild_course_summary(state);
        return;
    }
    let preferred = idx.min(meta.ratings.len().saturating_sub(1));
    let selected = nearest_filled_slot(&meta.ratings, preferred).unwrap_or(preferred);
    if selected == state.course_selection.rating_index {
        return;
    }
    let path = meta.path.clone();
    state.selected_rating_index_by_path.insert(path, selected);
    state.course_selection.rating_index = selected;
    rebuild_course_summary(state);
}

/// Whether the selected rating contains stages that can start a course.
pub fn has_selected_course(state: &State) -> bool {
    selected_course_choice(state).is_some_and(|choice| state.catalog.can_start(choice))
}

pub fn selected_course_choice(state: &State) -> Option<CourseChoice<'_>> {
    let meta = selected_course_meta(state)?;
    let rating = selected_course_rating(state, meta)?;
    Some(CourseChoice { path: &meta.path, difficulty: rating.course_difficulty })
}

pub fn course_catalog(state: &State) -> &PreparedCourseCatalog {
    &state.catalog
}

/// Game startup data and the legacy course presentation.
pub fn selected_course_start(state: &State) -> Option<(CourseSessionPlan, CoursePresentationView)> {
    let plan = state.catalog.selected_plan(selected_course_choice(state)?)?;
    Some((plan, selected_course_presentation(state)?))
}

pub fn selected_course_start_with_cycles(
    state: &State,
) -> Option<(CourseSessionPlan, CoursePresentationView, Option<EndlessCourseSource>)> {
    let start = state.catalog.start(selected_course_choice(state)?)?;
    Some((start.plan, selected_course_presentation(state)?, start.endless_source))
}

pub(super) fn selected_course_presentation(state: &State) -> Option<CoursePresentationView> {
    let meta = selected_course_meta(state)?;
    let rating = selected_course_rating(state, meta)?;
    Some(CoursePresentationView {
        name: meta.name.clone(),
        banner_path: meta.banner_path.clone(),
        song_stub: Arc::new(make_course_song(meta)),
        course_stepchart_label: rating.course_stepchart_label.clone(),
    })
}

pub fn selected_course_cycle(state: &State) -> Option<CourseCyclePlan> {
    state.catalog.selected_cycle(selected_course_choice(state)?)
}

pub fn selected_course_plan(state: &State) -> Option<SelectedCoursePlan> {
    let (plan, presentation) = selected_course_start(state)?;
    Some(SelectedCoursePlan::from_parts(plan, presentation))
}

/// Fresh Endless stages without allocating course presentation metadata.
pub fn reroll_selected_endless_cycle(state: &State) -> Option<CourseCyclePlan> {
    state.catalog.reroll_cycle(selected_course_choice(state)?)
}

pub fn reroll_selected_endless_plan(state: &State) -> Option<SelectedCoursePlan> {
    let plan = state.catalog.reroll_plan(selected_course_choice(state)?)?;
    Some(SelectedCoursePlan::from_parts(plan, selected_course_presentation(state)?))
}

#[inline(always)]
pub(super) fn selected_banner_path(state: &State) -> Option<&Path> {
    match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => song.banner_path.as_deref(),
        Some(MusicWheelEntry::PackHeader { banner_path, .. }) => banner_path.as_deref(),
        Some(MusicWheelEntry::Random(_)) | None => None,
    }
}

#[inline(always)]
pub(super) fn selected_banner_source(state: &State) -> Option<BannerSource> {
    match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) if song.banner_path.is_some() => {
            Some(BannerSource::Song(song.clone()))
        }
        Some(MusicWheelEntry::PackHeader {
            banner_path: Some(path),
            ..
        }) => Some(BannerSource::Shared(path.clone())),
        _ => None,
    }
}

pub(super) fn restore_last_course(state: &mut State, init_view: &SelectCoursePresentationInitView) {
    let Some(path) = init_view.last_course_path.as_deref() else {
        return;
    };
    restore_selection_for_course(state, path, init_view.last_course_difficulty.as_deref());
}

/// Synchronizes the shell-owned session time and its retained presentation.
pub fn sync_session_elapsed(state: &mut State, session_elapsed: f32) {
    state.session_elapsed = session_elapsed;
    state.session_timer.sync(session_elapsed);
}

#[must_use]
pub fn init(init_view: SelectCourseInitView) -> State {
    let catalog = PreparedCourseCatalog::new(
        init_view.courses,
        &init_view.song_packs,
        &init_view.played_chart_counts,
        &init_view.chart_grades,
        init_view.context.play_style.chart_type(),
    );
    init_prepared(catalog, SelectCoursePresentationInitView {
        translated_titles: init_view.translated_titles,
        last_course_path: init_view.last_course_path,
        last_course_difficulty: init_view.last_course_difficulty,
        context: init_view.context,
    })
}

pub fn init_prepared(catalog: PreparedCourseCatalog, init_view: SelectCoursePresentationInitView) -> State {
    let init = build_init_data(&catalog, init_view.translated_titles);
    let score_view = SelectCourseScoreView::default();
    let score_text = CourseScoreText::new(&score_view);
    let mut state = State {
        entries: Vec::new(),
        selected_index: 0,
        active_color_index: color::DEFAULT_COLOR_INDEX,
        selection_animation_timer: 0.0,
        wheel_offset_from_selection: 0.0,
        current_banner_key: Arc::<str>::from("banner1.png"),
        session_elapsed: 0.0,
        session_timer: timers::TimerText::default(),
        context: init_view.context,
        players: Default::default(),
        music_wheel: MusicWheelRuntimeView::default(),
        score_view,
        score_text,
        summary_text: CourseSummaryText::empty(),
        course_selection: CourseSelection::default(),
        labels: SelectCourseLabels::load(),
        wheel_content_generation: 0,
        view_revision: 0,
        panels: RefCell::default(),
        all_entries: init.all_entries,
        course_meta_by_path: init.course_meta_by_path,
        course_text_color_overrides: init.course_text_color_overrides,
        catalog: Arc::new(catalog),
        bg: visual_style_bg::State::new(),
        nav_key_held_direction: None,
        nav_key_held_since: None,
        last_requested_banner_source: None,
        banner_high_quality_requested: false,
        prev_selected_index: 0,
        time_since_selection_change: 0.0,
        launch_prompt: StageLaunchPrompt::Hidden,
        exit_prompt: ExitPromptState::None,
        selected_rating_index_by_path: HashMap::new(),
        last_rating_nav_dir_p1: None,
        last_rating_nav_time_p1: None,
        last_rating_nav_dir_p2: None,
        last_rating_nav_time_p2: None,
        menu_lr_chord: screen_input::MenuLrChordTracker::default(),
        menu_lr_undo: 0,
        three_key_focus: ThreeKeyFocus::Wheel,
    };
    rebuild_displayed_entries(&mut state);
    restore_last_course(&mut state, &init_view);
    state
}

