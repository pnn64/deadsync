#[inline(always)]
#[must_use]
pub const fn input_queue_cap(num_cols: usize) -> usize {
    // Pre-size one backlog-warning bucket per 4-panel field so live gameplay
    // does not grow the queue before crossing its first pressure threshold.
    let fields = if num_cols <= 4 {
        1
    } else {
        num_cols.div_ceil(4)
    };
    GAMEPLAY_INPUT_BACKLOG_WARN * fields
}

#[inline(always)]
#[must_use]
pub fn replay_edge_cap(
    num_cols: usize,
    replay_cells: usize,
    replay_mode: bool,
    song_seconds: f32,
) -> usize {
    if replay_mode {
        return 0;
    }
    // Live recording stores physical press/release edges, so reserve two edges
    // per playable note cell, keep a small per-lane floor for early misses, and
    // add a duration budget so a whole-song run does not grow on dense mashing.
    let chart_cap = replay_cells.saturating_mul(2);
    let floor_cap = num_cols.saturating_mul(REPLAY_EDGE_FLOOR_PER_LANE);
    let seconds_cap = replay_seconds_cap(num_cols, song_seconds);
    chart_cap.max(floor_cap).max(seconds_cap)
}

#[inline(always)]
fn replay_seconds_cap(num_cols: usize, song_seconds: f32) -> usize {
    if !song_seconds.is_finite() || song_seconds <= 0.0 {
        return 0;
    }
    (song_seconds.ceil() as usize)
        .saturating_mul(num_cols)
        .saturating_mul(REPLAY_EDGE_RATE_PER_SEC)
}

#[inline(always)]
#[must_use]
pub const fn lane_press_started(pressed: bool, was_down: bool, is_down: bool) -> bool {
    pressed && !was_down && is_down
}

#[inline(always)]
#[must_use]
pub const fn lane_release_finished(pressed: bool, was_down: bool, is_down: bool) -> bool {
    !pressed && was_down && !is_down
}

#[inline(always)]
#[must_use]
pub const fn lane_edge_judges_tap(pressed: bool, slot_was_down: bool) -> bool {
    pressed && !slot_was_down
}

#[inline(always)]
#[must_use]
pub const fn lane_edge_judges_lift(pressed: bool, slot_was_down: bool) -> bool {
    !pressed && slot_was_down
}

#[inline(always)]
#[must_use]
pub const fn active_hold_counts_as_pressed(live_autoplay: bool, lane_pressed: bool) -> bool {
    live_autoplay || lane_pressed
}

#[inline(always)]
#[must_use]
pub const fn counts_for_early_rescore(note_type: NoteType) -> bool {
    matches!(
        note_type,
        NoteType::Tap | NoteType::Lift | NoteType::Hold | NoteType::Roll
    )
}

#[inline(always)]
#[must_use]
pub const fn row_final_grade_hides_note(grade: JudgeGrade) -> bool {
    // deadsync's gameplay ruleset is ITG timing with optional FA+ visual
    // overlays, so match Simply Love ITG's MinTNSToHideNotes=W3 behavior.
    matches!(
        grade,
        JudgeGrade::Fantastic | JudgeGrade::Excellent | JudgeGrade::Great
    )
}

#[inline(always)]
#[must_use]
pub const fn lane_edge_matches_note_type(pressed: bool, note_type: NoteType) -> bool {
    match note_type {
        NoteType::Tap | NoteType::Hold | NoteType::Roll => pressed,
        NoteType::Lift => !pressed,
        NoteType::Fake => pressed,
        NoteType::Mine => false,
    }
}

#[inline(always)]
#[must_use]
pub const fn note_has_displayable_hold(note: &Note) -> bool {
    matches!(note.note_type, NoteType::Hold | NoteType::Roll) && note.hold.is_some()
}

#[inline(always)]
#[must_use]
pub const fn column_cue_is_mine(note: &Note) -> Option<bool> {
    if note.is_fake {
        return None;
    }
    match note.note_type {
        NoteType::Tap | NoteType::Lift | NoteType::Hold | NoteType::Roll => Some(false),
        NoteType::Mine => Some(true),
        NoteType::Fake => None,
    }
}

#[must_use]
pub fn build_column_cues_for_player(
    notes: &[Note],
    note_range: (usize, usize),
    note_time_cache_ns: &[SongTimeNs],
    col_start: usize,
    col_end: usize,
    first_visible_time: f32,
) -> Vec<ColumnCue> {
    let (start, end) = note_range;
    if start >= end || col_start >= col_end {
        return Vec::new();
    }

    let Some(first_eligible) = notes[start..end].iter().position(|note| {
        note.column >= col_start && note.column < col_end && column_cue_is_mine(note).is_some()
    }) else {
        return Vec::new();
    };
    let mut cues = Vec::with_capacity((end - start).min(COLUMN_CUE_INITIAL_CAPACITY));
    let mut prev_time = 0.0_f32;
    let mut i = start + first_eligible;
    while i < end {
        let row = notes[i].row_index;
        let mut row_time = 0.0_f32;
        let mut has_row_time = false;
        let mut emit = false;
        let mut columns = ColumnCueColumns::default();
        while i < end && notes[i].row_index == row {
            let note = &notes[i];
            if note.column >= col_start
                && note.column < col_end
                && let Some(is_mine) = column_cue_is_mine(note)
            {
                if !has_row_time {
                    row_time = song_time_ns_to_seconds(note_time_cache_ns[i]);
                    has_row_time = true;
                    emit = row_time - prev_time >= COLUMN_CUE_MIN_SECONDS || prev_time == 0.0;
                    if !emit {
                        // This row cannot produce a cue. Skip its remaining
                        // columns without repeating eligibility/mask work.
                        i += 1;
                        while i < end && notes[i].row_index == row {
                            i += 1;
                        }
                        break;
                    }
                }
                columns.insert(note.column, is_mine);
            }
            i += 1;
        }
        if has_row_time {
            let duration = row_time - prev_time;
            if emit {
                cues.push(ColumnCue {
                    start_time: prev_time,
                    duration,
                    columns,
                });
            }
            prev_time = row_time;
        }
    }

    if first_visible_time < 0.0
        && let Some(first) = cues.first_mut()
    {
        first.duration -= first_visible_time;
        first.start_time += first_visible_time;
    }
    cues
}

#[inline(always)]
#[must_use]
pub const fn cached_hold_end_time_ns(time_ns: SongTimeNs) -> Option<SongTimeNs> {
    if song_time_ns_invalid(time_ns) {
        None
    } else {
        Some(time_ns)
    }
}

#[inline(always)]
pub fn late_note_resolution_window_ns(timing_profile: &TimingProfile, rate: f32) -> SongTimeNs {
    // Mirror ITG's shared late-resolution window from Player::GetMaxStepDistanceSeconds():
    // late taps, missed hold heads, and avoided mines all wait for the largest
    // relevant gameplay window instead of resolving on their own local window.
    let profile_music_ns = TimingProfileNs::from_profile_scaled(timing_profile, rate);
    profile_music_ns
        .windows_ns
        .into_iter()
        .fold(0, i64::max)
        .max(profile_music_ns.mine_window_ns)
        .max(scaled_song_time_ns(TIMING_WINDOW_SECONDS_HOLD, rate))
        .max(scaled_song_time_ns(TIMING_WINDOW_SECONDS_ROLL, rate))
}

#[inline(always)]
#[must_use]
pub fn max_step_distance_ns(timing_profile: &TimingProfile, rate: f32) -> SongTimeNs {
    late_note_resolution_window_ns(timing_profile, rate)
        .saturating_add(song_time_ns_from_seconds(MAX_INPUT_LATENCY_SECONDS))
}

#[inline(always)]
#[must_use]
pub fn judged_row_lookahead_time_ns(
    current_music_time_ns: SongTimeNs,
    timing_profile: &TimingProfile,
    rate: f32,
) -> SongTimeNs {
    current_music_time_ns.saturating_add(max_step_distance_ns(timing_profile, rate))
}

#[must_use]
pub fn compute_end_times_ns(
    notes: &[Note],
    note_time_cache_ns: &[SongTimeNs],
    hold_end_time_cache_ns: &[SongTimeNs],
    rate: f32,
    audio_end_time_ns: SongTimeNs,
    song_last_second_ns: SongTimeNs,
) -> (SongTimeNs, SongTimeNs) {
    let mut last_judgable_time_ns = 0;
    // Retain the selected chart tail for practice and callers without a resolved
    // Song bound. ScreenGameplay applies its catalog boundary separately; an
    // authored hint still extends this selected-chart fallback.
    let mut last_relevant_time_ns = song_last_second_ns.max(0);
    for (i, note) in notes.iter().enumerate() {
        let start_time_ns = note_time_cache_ns[i];
        if song_time_ns_invalid(start_time_ns) {
            continue;
        }
        let end_time_ns =
            cached_hold_end_time_ns(hold_end_time_cache_ns[i]).unwrap_or(start_time_ns);
        last_relevant_time_ns = last_relevant_time_ns.max(end_time_ns);
        if note.can_be_judged {
            last_judgable_time_ns = last_judgable_time_ns.max(end_time_ns);
        }
    }

    let timing_profile = TimingProfile::default_itg_with_fa_plus();
    let max_step_distance_ns = max_step_distance_ns(&timing_profile, rate);
    (
        last_judgable_time_ns.saturating_add(max_step_distance_ns),
        last_relevant_time_ns
            .saturating_add(max_step_distance_ns)
            .max(audio_end_time_ns),
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GameplayEndTimingState {
    notes_end_time_ns: SongTimeNs,
    music_end_time_ns: SongTimeNs,
    audio_end_time_ns: SongTimeNs,
    song_last_second_ns: SongTimeNs,
    music_fade_timing_ns: Option<[SongTimeNs; 2]>,
    use_song_last_second_for_music_end: bool,
}

impl GameplayEndTimingState {
    #[inline(always)]
    #[must_use]
    pub const fn new(
        notes_end_time_ns: SongTimeNs,
        music_end_time_ns: SongTimeNs,
        audio_end_time_ns: SongTimeNs,
    ) -> Self {
        Self {
            notes_end_time_ns,
            music_end_time_ns,
            audio_end_time_ns,
            song_last_second_ns: 0,
            music_fade_timing_ns: None,
            use_song_last_second_for_music_end: false,
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn notes_end_time_ns(&self) -> SongTimeNs {
        self.notes_end_time_ns
    }

    #[inline(always)]
    #[must_use]
    pub const fn music_end_time_ns(&self) -> SongTimeNs {
        self.music_end_time_ns
    }

    #[inline(always)]
    #[must_use]
    pub const fn audio_end_time_ns(&self) -> SongTimeNs {
        self.audio_end_time_ns
    }

    /// Retain the resolved whole-song bound through rate and player-offset
    /// changes, just as native Song keeps its calculated last second.
    pub const fn with_song_last_second_ns(mut self, seconds: SongTimeNs) -> Self {
        self.song_last_second_ns = seconds;
        self
    }

    #[must_use]
    pub const fn song_last_second_ns(&self) -> SongTimeNs {
        self.song_last_second_ns
    }

    pub const fn set_music_fade_timing_ns(&mut self, fade: SongTimeNs, transition: SongTimeNs) {
        self.music_fade_timing_ns = Some([fade, transition]);
        self.use_song_last_second_for_music_end = true;
    }

    #[must_use]
    pub const fn uses_song_last_second_for_music_end(&self) -> bool {
        self.use_song_last_second_for_music_end
    }

    /// Practice must be able to play the selected Edit past the song's normal
    /// ScreenGameplay boundary. Keep that choice through rate/offset rebuilds.
    pub const fn use_selected_chart_music_end(&mut self) -> bool {
        let changed = self.use_song_last_second_for_music_end;
        self.use_song_last_second_for_music_end = false;
        changed
    }

    /// ScreenGameplay::GetMusicEndTiming aligns the music fade with the
    /// declared transition length; the visual out tween advances separately.
    pub fn apply_music_fade_timing(&self, note_end_ns: SongTimeNs, music_length: f32) -> SongTimeNs {
        let Some([fade, transition]) = self.music_fade_timing_ns else { return note_end_ns; };
        if !music_length.is_finite() || music_length <= 0.0 { return note_end_ns; }
        let note_end = song_time_ns_to_seconds(note_end_ns) as f32;
        let fade = song_time_ns_to_seconds(fade) as f32;
        let transition = song_time_ns_to_seconds(transition) as f32;
        let fade_start = if note_end + transition < music_length {
            note_end + transition - fade
        } else { music_length };
        let end = note_end.max(fade_start.max(note_end) + fade - transition);
        song_time_ns_from_seconds(end).max(note_end_ns)
    }

    #[inline(always)]
    pub const fn set_note_and_music_end_times(
        &mut self,
        notes_end_time_ns: SongTimeNs,
        music_end_time_ns: SongTimeNs,
    ) {
        self.notes_end_time_ns = notes_end_time_ns;
        self.music_end_time_ns = music_end_time_ns;
    }
}

#[inline(always)]
#[must_use]
pub fn song_audio_end_time_ns(song: &SongData) -> SongTimeNs {
    // The scan's integer length can round above the native note endpoint.
    // ScreenGameplay::GetMusicEndTiming starts with Song::GetLastSecond;
    // audio EOF only constrains the later fade calculation, not that bound.
    let chart_end = song.precise_note_last_second_seconds
        .unwrap_or_else(|| song.precise_last_second())
        .max(song.last_second_hint);
    let audio_len = song.music_length_seconds;
    let end_seconds = match (
        chart_end.is_finite() && chart_end > 0.0,
        audio_len.is_finite() && audio_len > 0.0,
    ) {
        (true, true) => chart_end.min(audio_len),
        (true, false) => chart_end,
        (false, true) => audio_len,
        (false, false) => return 0,
    };
    song_time_ns_from_seconds(end_seconds)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaneSearchRows {
    pub current: usize,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LaneSearchMemo {
    time_ns: SongTimeNs,
    rows: LaneSearchRows,
}

#[derive(Clone, Debug)]
struct LaneSearchTimingCache {
    current: BeatInfoCache,
    forward: BeatInfoCache,
    backward: BeatInfoCache,
    memo: Option<LaneSearchMemo>,
}

impl LaneSearchTimingCache {
    fn new(timing: &TimingData) -> Self {
        Self {
            current: BeatInfoCache::new(timing),
            forward: BeatInfoCache::new(timing),
            backward: BeatInfoCache::new(timing),
            memo: None,
        }
    }

    fn reset(&mut self, timing: &TimingData) {
        self.current.reset(timing);
        self.forward.reset(timing);
        self.backward.reset(timing);
        self.memo = None;
    }

    fn rows(&mut self, timing: &TimingData, time_ns: SongTimeNs) -> LaneSearchRows {
        if let Some(memo) = self.memo
            && memo.time_ns == time_ns
        {
            return memo.rows;
        }

        let forward_time_ns = song_time_ns_add_seconds(time_ns, STEP_SEARCH_DISTANCE_SECONDS);
        let backward_time_ns = song_time_ns_add_seconds(time_ns, -STEP_SEARCH_DISTANCE_SECONDS);
        let current_beat = timing
            .get_beat_info_from_time_ns_cached(time_ns, &mut self.current)
            .beat;
        let forward_beat = timing
            .get_beat_info_from_time_ns_cached(forward_time_ns, &mut self.forward)
            .beat;
        let backward_beat = timing
            .get_beat_info_from_time_ns_cached(backward_time_ns, &mut self.backward)
            .beat;
        let rows = lane_search_rows_from_beats(timing, current_beat, forward_beat, backward_beat);
        self.memo = Some(LaneSearchMemo { time_ns, rows });
        rows
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CutoffRowsMemo {
    cutoff_time_bits: u32,
    active_players: usize,
    rows: [usize; MAX_PLAYERS],
    paused: [bool; MAX_PLAYERS],
}

#[derive(Clone, Copy, Debug)]
struct NoteAgingDeadline {
    next_rows: [Option<usize>; MAX_PLAYERS],
    last_seconds: f32,
    through_seconds: f32,
}

#[derive(Clone, Debug)]
struct CrossedRowsTimingCache {
    actual: SongPositionCache,
    shifted: SongPositionCache,
    // Keep the allocation identity even if the caller replaces its timing Arc.
    timing: std::sync::Weak<TimingData>,
    quiet: Option<CrossedRowsDeadline>,
    span: Option<deadsync_rules::timing::NativeSongPositionSpan>,
}

#[derive(Clone, Copy, Debug)]
struct CrossedRowsDeadline {
    next_row: i32,
    stick_bits: u32,
    from_music_seconds: f32,
    through_shifted_seconds: f32,
}

impl CrossedRowsTimingCache {
    fn for_timing(timing: &TimingData) -> Option<Self> {
        timing.supports_exact_song_position_cache().then(|| Self {
            actual: SongPositionCache::new(timing),
            shifted: SongPositionCache::new(timing),
            timing: std::sync::Weak::new(),
            quiet: None,
            span: None,
        })
    }
}

/// Game-thread, song-lifetime caches for monotonic time-to-beat query streams.
///
/// The cache has fixed capacity, allocates nothing, and is warmed when gameplay
/// state is built. Rewinds and timing-offset edits reset every stream together;
/// normal monotonic queries, including each player's notefield search beat, only
/// walk timing events crossed since the last query.
/// There is no eviction or deferred destruction. Exact-timestamp cutoff and input
/// memos stop inserting by replacement and make repeated same-frame work O(1).
/// Runtime counters are deliberately omitted from the hot path. Worst case after a reset is one full
/// uncached-equivalent traversal per stream, outside steady-state gameplay.
#[derive(Clone, Debug)]
pub struct GameplayTimeToBeatCaches {
    song: BeatInfoCache,
    display: BeatInfoCache,
    visible: [BeatInfoCache; MAX_PLAYERS],
    notefield_search: [BeatInfoCache; MAX_PLAYERS],
    cutoff: [SongPositionCache; MAX_PLAYERS],
    crossed_rows: [Option<CrossedRowsTimingCache>; MAX_PLAYERS],
    assist: BeatInfoCache,
    assist_future: BeatInfoCache,
    input: [LaneSearchTimingCache; MAX_PLAYERS],
    cutoff_memo: Option<CutoffRowsMemo>,
    note_aging_deadline: Option<NoteAgingDeadline>,
}

impl GameplayTimeToBeatCaches {
    #[must_use]
    pub fn new(
        timing: &TimingData,
        timing_players: &[&TimingData; MAX_PLAYERS],
    ) -> Self {
        Self {
            song: BeatInfoCache::new(timing),
            display: BeatInfoCache::new(timing),
            visible: std::array::from_fn(|player| BeatInfoCache::new(timing_players[player])),
            notefield_search: std::array::from_fn(|player| {
                BeatInfoCache::new(timing_players[player])
            }),
            cutoff: std::array::from_fn(|player| SongPositionCache::new(timing_players[player])),
            crossed_rows: timing_players.map(CrossedRowsTimingCache::for_timing),
            assist: BeatInfoCache::new(timing),
            assist_future: BeatInfoCache::new(timing),
            input: std::array::from_fn(|player| LaneSearchTimingCache::new(timing_players[player])),
            cutoff_memo: None,
            note_aging_deadline: None,
        }
    }

    pub fn reset(
        &mut self,
        timing: &TimingData,
        timing_players: &[&TimingData; MAX_PLAYERS],
    ) {
        self.song.reset(timing);
        self.display.reset(timing);
        self.assist.reset(timing);
        self.assist_future.reset(timing);
        for (player, timing_player) in timing_players.iter().enumerate() {
            self.visible[player].reset(timing_player);
            self.notefield_search[player].reset(timing_player);
            self.cutoff[player].reset(timing_player);
            self.reset_crossed_rows_timing(player, timing_player);
            self.input[player].reset(timing_player);
        }
        self.cutoff_memo = None;
        self.note_aging_deadline = None;
    }

    fn reset_crossed_rows_timing(&mut self, player: usize, timing: &TimingData) {
        self.crossed_rows[player] = CrossedRowsTimingCache::for_timing(timing);
    }

    #[inline(always)]
    fn crossed_row_when_due(
        &mut self,
        player: usize,
        timing: &Arc<TimingData>,
        music_seconds: f32,
        stick: f32,
        next_row: i32,
    ) -> Option<i32> {
        if let Some(cache) = &self.crossed_rows[player]
            && let Some(deadline) = &cache.quiet
            && std::ptr::eq(cache.timing.as_ptr(), Arc::as_ptr(timing))
            && deadline.next_row == next_row
            && deadline.stick_bits == stick.to_bits()
            && music_seconds >= deadline.from_music_seconds
            && music_seconds - stick <= deadline.through_shifted_seconds
        {
            return None;
        }
        self.find_crossed_row(player, timing, music_seconds, stick, next_row)
    }

    #[inline(never)]
    fn find_crossed_row(
        &mut self,
        player: usize,
        timing: &Arc<TimingData>,
        music_seconds: f32,
        stick: f32,
        next_row: i32,
    ) -> Option<i32> {
        if self.crossed_rows[player]
            .as_ref()
            .is_some_and(|cache| !std::ptr::eq(cache.timing.as_ptr(), Arc::as_ptr(timing)))
        {
            self.crossed_rows[player] =
                CrossedRowsTimingCache::for_timing(timing).map(|mut cache| {
                    cache.timing = Arc::downgrade(timing);
                    cache
                });
        }
        let shifted_seconds = music_seconds - stick;
        let stick_bits = stick.to_bits();
        if let Some(cache) = &mut self.crossed_rows[player] {
            cache.quiet = None;
        }

        // With no shifted clock the span also proves there is no actual delay.
        let projected_row = if stick == 0.0 {
            self.crossed_rows[player]
                .as_ref()
                .and_then(|cache| cache.span.as_ref()?.crossed_row_at(shifted_seconds))
        } else {
            None
        };
        let crossed_row = if let Some(row) = projected_row {
            row
        } else {
            let position = self.crossed_rows_position(player, timing, music_seconds, stick)?;
            if let Some(cache) = &mut self.crossed_rows[player] {
                let position_cache = if shifted_seconds.to_bits() == music_seconds.to_bits() {
                    &cache.actual
                } else {
                    &cache.shifted
                };
                cache.span = timing.native_song_position_span(shifted_seconds, position_cache);
            }
            (position.beat * ROWS_PER_BEAT as f32) as i32
        };
        if crossed_row >= next_row.max(0) {
            return Some(crossed_row);
        }
        if let Some(cache) = &mut self.crossed_rows[player] {
            cache.quiet = cache
                .span
                .and_then(|span| span.crossed_row_quiet_until(shifted_seconds, next_row))
                .map(|through_shifted_seconds| CrossedRowsDeadline {
                    next_row,
                    stick_bits,
                    from_music_seconds: music_seconds,
                    through_shifted_seconds,
                });
        }
        None
    }

    #[inline]
    fn crossed_rows_position(
        &mut self,
        player: usize,
        timing: &TimingData,
        music_seconds: f32,
        pad_stick_seconds: f32,
    ) -> Option<BeatInfo> {
        let cache = &mut self.crossed_rows[player];
        let actual = match cache {
            Some(cache) if music_seconds.is_finite() => {
                timing.get_song_position_cached(music_seconds, &mut cache.actual)
            }
            _ => timing.get_song_position(music_seconds),
        };
        // Native Player blocks crossings during a delay at the actual position.
        if actual.is_in_delay {
            return None;
        }
        let shifted_seconds = music_seconds - pad_stick_seconds;
        if shifted_seconds.to_bits() == music_seconds.to_bits() {
            return Some(actual);
        }
        Some(match cache {
            Some(cache) if shifted_seconds.is_finite() => {
                timing.get_song_position_cached(shifted_seconds, &mut cache.shifted)
            }
            _ => timing.get_song_position(shifted_seconds),
        })
    }

    #[inline(always)]
    pub fn song_info(&mut self, timing: &TimingData, time_ns: SongTimeNs) -> BeatInfo {
        timing.get_beat_info_from_time_ns_cached(time_ns, &mut self.song)
    }

    #[inline(always)]
    pub fn display_info(&mut self, timing: &TimingData, time_ns: SongTimeNs) -> BeatInfo {
        timing.get_beat_info_from_time_ns_cached(time_ns, &mut self.display)
    }

    #[inline(always)]
    pub fn display_beat(&mut self, timing: &TimingData, time_ns: SongTimeNs) -> f32 {
        self.display_info(timing, time_ns).beat
    }

    #[inline(always)]
    pub fn visible_beat(
        &mut self,
        player: usize,
        timing: &TimingData,
        time_ns: SongTimeNs,
    ) -> f32 {
        timing
            .get_beat_info_from_time_ns_cached(time_ns, &mut self.visible[player])
            .beat
    }

    #[inline(always)]
    pub fn notefield_search_info(
        &mut self,
        player: usize,
        timing: &TimingData,
        time_ns: SongTimeNs,
    ) -> BeatInfo {
        timing.get_beat_info_from_time_ns_cached(time_ns, &mut self.notefield_search[player])
    }

    pub fn missed_note_cutoff_rows(
        &mut self,
        timing_profile: &TimingProfile,
        timing_players: &[&TimingData; MAX_PLAYERS],
        music_rate: f32,
        music_time_ns: SongTimeNs,
        num_players: usize,
    ) -> [usize; MAX_PLAYERS] {
        self.missed_note_cutoff_rows_with_distance(
            timing_players,
            max_step_distance_ns(timing_profile, music_rate),
            music_time_ns,
            num_players,
        )
    }

    pub fn missed_note_cutoff_rows_with_distance(
        &mut self,
        timing_players: &[&TimingData; MAX_PLAYERS],
        step_resolution_distance_ns: SongTimeNs,
        music_time_ns: SongTimeNs,
        num_players: usize,
    ) -> [usize; MAX_PLAYERS] {
        self.cutoff_rows_at_seconds(
            timing_players,
            missed_note_cutoff_seconds(music_time_ns, step_resolution_distance_ns),
            num_players,
        )
    }

    fn cutoff_rows_at_seconds(
        &mut self,
        timing_players: &[&TimingData; MAX_PLAYERS],
        cutoff_seconds: f32,
        num_players: usize,
    ) -> [usize; MAX_PLAYERS] {
        let cutoff_time_bits = cutoff_seconds.to_bits();
        let active_players = num_players.min(MAX_PLAYERS);
        if let Some(deadline) = self.note_aging_deadline.take()
            && cutoff_seconds < deadline.last_seconds
        {
            // A rewind can cross a skipped query without crossing the last
            // evaluated timestamp.
            self.cutoff_memo = None;
            for (timing, cache) in timing_players.iter().zip(&mut self.cutoff).take(active_players) {
                timing.reset_song_position_cache_on_rewind(
                    cutoff_seconds,
                    deadline.last_seconds,
                    cache,
                );
            }
        }
        if let Some(memo) = self.cutoff_memo
            && memo.cutoff_time_bits == cutoff_time_bits
            && memo.active_players == active_players
        {
            return memo.rows;
        }

        let mut rows = [0; MAX_PLAYERS];
        let mut paused = [false; MAX_PLAYERS];
        for (player, (timing_player, cache)) in timing_players
            .iter()
            .zip(&mut self.cutoff)
            .take(active_players)
            .enumerate()
        {
            let info = timing_player.get_song_position_cached(cutoff_seconds, cache);
            rows[player] = missed_note_cutoff_row_from_info(timing_player, info);
            paused[player] = info.is_in_delay || info.is_in_freeze;
        }
        self.cutoff_memo = Some(CutoffRowsMemo {
            cutoff_time_bits,
            active_players,
            rows,
            paused,
        });
        rows
    }

    fn note_aging_cutoff_rows_when_due(
        &mut self,
        timing_players: &[&TimingData; MAX_PLAYERS],
        step_resolution_distance_ns: SongTimeNs,
        music_time_ns: SongTimeNs,
        num_players: usize,
        next_rows: [Option<usize>; MAX_PLAYERS],
    ) -> Option<[usize; MAX_PLAYERS]> {
        if next_rows.iter().all(Option::is_none) {
            return None;
        }
        let seconds = missed_note_cutoff_seconds(music_time_ns, step_resolution_distance_ns);
        if let Some(deadline) = &mut self.note_aging_deadline
            && deadline.next_rows == next_rows
            && seconds >= deadline.last_seconds
            && seconds <= deadline.through_seconds
        {
            deadline.last_seconds = seconds;
            return None;
        }

        let rows = self.cutoff_rows_at_seconds(timing_players, seconds, num_players);
        if next_rows
            .into_iter()
            .zip(rows)
            .any(|(next, cutoff)| next.is_some_and(|next| next < cutoff))
        {
            return Some(rows);
        }
        self.schedule_note_aging_deadline(timing_players, seconds, next_rows);
        None
    }

    fn schedule_note_aging_deadline(
        &mut self,
        timing_players: &[&TimingData; MAX_PLAYERS],
        seconds: f32,
        next_rows: [Option<usize>; MAX_PLAYERS],
    ) {
        self.note_aging_deadline = None;
        // A judgment callback can change timing and reset the native cursors.
        let Some(memo) = self
            .cutoff_memo
            .filter(|memo| memo.cutoff_time_bits == seconds.to_bits())
        else {
            return;
        };
        let mut through_seconds = f32::INFINITY;
        for (player, next_row) in next_rows.into_iter().enumerate() {
            let Some(next_row) = next_row else { continue };
            if memo.paused[player] {
                return;
            }
            let Some(deadline) = timing_players[player]
                .note_cutoff_quiet_until(seconds, next_row, &self.cutoff[player])
            else {
                return;
            };
            through_seconds = through_seconds.min(deadline);
        }
        if through_seconds.is_finite() {
            self.note_aging_deadline = Some(NoteAgingDeadline {
                next_rows,
                last_seconds: seconds,
                through_seconds,
            });
        }
    }

    #[inline(always)]
    pub fn assist_row_no_offset(
        &mut self,
        timing: &TimingData,
        global_offset_seconds: f32,
        music_time_ns: SongTimeNs,
    ) -> i32 {
        assist_row_no_offset_cached(
            timing,
            global_offset_seconds,
            music_time_ns,
            &mut self.assist,
        )
    }

    #[inline(always)]
    pub fn assist_future_row(
        &mut self,
        timing: &TimingData,
        global_offset_seconds: f32,
        audio_output_delay_seconds: f32,
        music_time_ns: SongTimeNs,
        slope: f32,
        song_row: i32,
    ) -> i32 {
        let horizon = assist_lookahead_music_horizon_seconds(audio_output_delay_seconds, slope);
        assist_row_no_offset_cached(
            timing,
            global_offset_seconds,
            song_time_ns_add_seconds(music_time_ns, horizon),
            &mut self.assist_future,
        )
        .max(song_row)
    }

    pub fn beat_tick_row_no_offset(
        &mut self,
        timing: &TimingData,
        global_offset_seconds: f32,
        music_time_ns: SongTimeNs,
    ) -> i32 {
        beat_tick_row_no_offset_cached(
            timing,
            global_offset_seconds,
            music_time_ns,
            &mut self.assist,
        )
    }

    pub fn beat_tick_future_row(
        &mut self,
        timing: &TimingData,
        global_offset_seconds: f32,
        audio_output_delay_seconds: f32,
        music_time_ns: SongTimeNs,
        slope: f32,
        song_row: i32,
    ) -> i32 {
        let horizon = assist_lookahead_music_horizon_seconds(audio_output_delay_seconds, slope);

        beat_tick_row_no_offset_cached(
            timing,
            global_offset_seconds,
            song_time_ns_add_seconds(music_time_ns, horizon),
            &mut self.assist_future,
        )
        .max(song_row)
    }

    #[inline(always)]
    pub fn lane_search_rows(
        &mut self,
        player: usize,
        timing: &TimingData,
        time_ns: SongTimeNs,
    ) -> LaneSearchRows {
        self.input[player].rows(timing, time_ns)
    }
}

#[inline(always)]
fn beat_tick_row_no_offset_cached(
    timing: &TimingData,
    global_offset_seconds: f32,
    music_time_ns: SongTimeNs,
    cache: &mut BeatInfoCache,
) -> i32 {
    let target_time_ns = song_time_ns_add_seconds(music_time_ns, -global_offset_seconds);
    let info = timing.get_beat_info_from_time_ns_cached(target_time_ns, cache);
    if !info.beat.is_finite() {
        return -1;
    }

    // Keep fractional-beat measure boundaries (e.g. 3/8). During a delay the
    // displayed beat has arrived, but its tick is still in the future.
    let row = if info.is_in_delay {
        beat_to_note_row(info.beat).saturating_sub(1)
    } else {
        (info.beat * ROWS_PER_BEAT as f32).floor() as i32
    };
    row.max(-1)
}

#[inline(always)]
fn lane_search_rows_from_beats(
    timing: &TimingData,
    current_beat: f32,
    forward_beat: f32,
    backward_beat: f32,
) -> LaneSearchRows {
    let current = timing_row_nearest(timing, current_beat);
    let forward = timing_row_nearest(timing, forward_beat);
    let backward = timing_row_nearest(timing, backward_beat);
    let distance = forward
        .saturating_sub(current)
        .max(current.saturating_sub(backward))
        .saturating_add(ROWS_PER_BEAT.max(1) as usize);
    LaneSearchRows {
        current,
        start: current.saturating_sub(distance),
        end: current.saturating_add(distance),
    }
}

#[inline(always)]
#[must_use]
pub fn lane_search_rows_for_timing(
    timing: &TimingData,
    time_ns: SongTimeNs,
) -> LaneSearchRows {
    let forward_time_ns = song_time_ns_add_seconds(time_ns, STEP_SEARCH_DISTANCE_SECONDS);
    let backward_time_ns = song_time_ns_add_seconds(time_ns, -STEP_SEARCH_DISTANCE_SECONDS);
    lane_search_rows_from_beats(
        timing,
        timing.get_beat_for_time_ns(time_ns),
        timing.get_beat_for_time_ns(forward_time_ns),
        timing.get_beat_for_time_ns(backward_time_ns),
    )
}

#[inline(always)]
fn missed_note_cutoff_row_from_info(timing: &TimingData, beat_info: BeatInfo) -> usize {
    let mut cutoff_note_row = beat_to_note_row(beat_info.beat);
    if beat_info.is_in_freeze && !beat_info.is_in_delay {
        cutoff_note_row = cutoff_note_row.saturating_add(1);
    }
    timing.cutoff_row_for_note_row(cutoff_note_row)
}

#[inline(always)]
fn missed_note_cutoff_seconds(
    music_time_ns: SongTimeNs,
    step_resolution_distance_ns: SongTimeNs,
) -> f32 {
    // Player::UpdateTapNotesMissedOlderThan subtracts in float seconds.
    song_time_ns_to_seconds(music_time_ns) - song_time_ns_to_seconds(step_resolution_distance_ns)
}

#[inline(always)]
#[must_use]
pub fn missed_note_cutoff_row_for_timing(timing: &TimingData, cutoff_time_ns: SongTimeNs) -> usize {
    missed_note_cutoff_row_from_info(
        timing,
        timing.get_song_position(song_time_ns_to_seconds(cutoff_time_ns)),
    )
}

#[inline(always)]
#[must_use]
pub fn missed_note_cutoff_row_for_music_time(
    timing_profile: &TimingProfile,
    timing: &TimingData,
    music_rate: f32,
    music_time_ns: SongTimeNs,
) -> usize {
    let cutoff_seconds = missed_note_cutoff_seconds(
        music_time_ns,
        max_step_distance_ns(timing_profile, music_rate),
    );
    missed_note_cutoff_row_from_info(timing, timing.get_song_position(cutoff_seconds))
}

#[must_use]
pub fn missed_note_cutoff_rows_for_players(
    timing_profile: &TimingProfile,
    timing_players: &[&TimingData; MAX_PLAYERS],
    music_rate: f32,
    music_time_ns: SongTimeNs,
    num_players: usize,
) -> [usize; MAX_PLAYERS] {
    let active_players = num_players.min(MAX_PLAYERS);
    let mut cutoff_rows = [0; MAX_PLAYERS];
    for player in 0..active_players {
        cutoff_rows[player] = missed_note_cutoff_row_for_music_time(
            timing_profile,
            timing_players[player],
            music_rate,
            music_time_ns,
        );
    }
    cutoff_rows
}

#[inline(always)]
#[must_use]
pub fn timing_row_floor(timing: &TimingData, beat: f32) -> usize {
    let Some(mut row) = timing.get_row_for_beat(beat) else {
        return 0;
    };
    if row > 0
        && timing
            .get_beat_for_row(row)
            .is_some_and(|row_beat| row_beat > beat)
    {
        row -= 1;
    }
    row
}

#[inline(always)]
#[must_use]
pub fn assist_row_no_offset_for_timing(
    timing: &TimingData,
    global_offset_seconds: f32,
    music_time_ns: SongTimeNs,
) -> i32 {
    // ITG parity: assist clap/metronome uses no global-offset timing.
    // TimingData::get_beat_for_time_ns() applies global offset internally, so
    // feed (time - offset) to cancel it out.
    let beat_no_offset = timing.get_beat_for_time_ns(song_time_ns_add_seconds(
        music_time_ns,
        -global_offset_seconds,
    ));
    timing_row_floor(timing, beat_no_offset).min(i32::MAX as usize) as i32
}

#[inline(always)]
fn assist_row_no_offset_cached(
    timing: &TimingData,
    global_offset_seconds: f32,
    music_time_ns: SongTimeNs,
    cache: &mut BeatInfoCache,
) -> i32 {
    let target_time_ns = song_time_ns_add_seconds(music_time_ns, -global_offset_seconds);
    let beat_no_offset = timing
        .get_beat_info_from_time_ns_cached(target_time_ns, cache)
        .beat;
    timing_row_floor(timing, beat_no_offset).min(i32::MAX as usize) as i32
}

#[inline(always)]
#[must_use]
pub fn recent_step_tracks(
    pressed_since_ns: &[Option<SongTimeNs>; MAX_COLS],
    start: usize,
    end: usize,
    event_music_time_ns: SongTimeNs,
) -> usize {
    if song_time_ns_invalid(event_music_time_ns) {
        return 0;
    }
    let jump_window_ns = song_time_ns_from_seconds(STEP_CAL_JUMP_WINDOW_S);
    pressed_since_ns[start..end]
        .iter()
        .filter(|pressed_at| {
            pressed_at.is_some_and(|pressed_at_ns| {
                let age_ns = event_music_time_ns.saturating_sub(pressed_at_ns);
                age_ns >= 0 && age_ns < jump_window_ns
            })
        })
        .count()
}

#[inline(always)]
#[must_use]
pub fn recent_step_calories(
    pressed_since_ns: &[Option<SongTimeNs>; MAX_COLS],
    start: usize,
    end: usize,
    event_music_time_ns: SongTimeNs,
    weight_pounds: i32,
) -> f32 {
    if song_time_ns_invalid(event_music_time_ns) {
        return 0.0;
    }
    let tracks = recent_step_tracks(pressed_since_ns, start, end, event_music_time_ns);
    judgment::step_calories(weight_pounds, tracks)
}

#[inline(always)]
#[must_use]
pub fn stage_music_cut(lead_in_seconds: f32) -> GameplayMusicCut {
    GameplayMusicCut {
        start_sec: f64::from(-lead_in_seconds.max(0.0)),
        length_sec: f64::INFINITY,
        ..Default::default()
    }
}

#[inline(always)]
#[must_use]
pub fn visible_notefield_time_ns(
    music_time_ns: SongTimeNs,
    visual_delay_seconds: f32,
) -> SongTimeNs {
    song_time_ns_add_seconds(music_time_ns, -visual_delay_seconds)
}

#[inline(always)]
#[must_use]
pub fn music_time_from_stream_position(
    stream_position_seconds: f32,
    lead_in_seconds: f32,
    rate: f32,
) -> f32 {
    let rate = if rate.is_finite() && rate > 0.0 {
        rate
    } else {
        1.0
    };
    let lead_in = lead_in_seconds.max(0.0);
    // Both clock paths report source music time. Hardware calibration belongs
    // to the rate-scaled note timing, including before an audio map is ready.
    (stream_position_seconds - lead_in) * rate
}

#[inline(always)]
#[must_use]
pub fn assist_clap_cursor_for_row(rows: &[usize], row: i32) -> usize {
    if row < 0 {
        0
    } else {
        rows.partition_point(|&r| r <= row as usize)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssistClapScheduleUpdate {
    pub cursor: usize,
    pub last_crossed_row: i32,
    pub schedule_start: usize,
    pub schedule_end: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameplayAssistClapState {
    pub rows: Vec<usize>,
    cursor: usize,
    last_crossed_row: i32,
    sfx_generation_seen: u64,
    reanchor_when_enabled: bool,
}

impl GameplayAssistClapState {
    #[inline(always)]
    #[must_use]
    pub const fn new(rows: Vec<usize>) -> Self {
        Self {
            rows,
            cursor: 0,
            last_crossed_row: -1,
            sfx_generation_seen: 0,
            reanchor_when_enabled: false,
        }
    }

    #[inline(always)]
    pub fn reset_for_row(&mut self, row: i32) {
        self.cursor = assist_clap_cursor_for_row(&self.rows, row);
        self.last_crossed_row = row;
        self.reanchor_when_enabled = false;
    }

    #[inline(always)]
    pub const fn note_sfx_generation(&mut self, sfx_generation: u64) -> bool {
        let timeline_reset = self.sfx_generation_seen != sfx_generation;
        if timeline_reset {
            self.sfx_generation_seen = sfx_generation;
        }
        timeline_reset
    }

    #[inline(always)]
    pub const fn note_disabled(&mut self, sfx_generation: u64) {
        self.note_sfx_generation(sfx_generation);
        self.reanchor_when_enabled = true;
    }

    #[inline(always)]
    pub const fn begin_enabled_update(&mut self, sfx_generation: u64) -> bool {
        let generation_changed = self.note_sfx_generation(sfx_generation);
        let reanchor = self.reanchor_when_enabled;
        self.reanchor_when_enabled = false;
        generation_changed || reanchor
    }

    #[inline(always)]
    pub fn schedule_update(
        &mut self,
        song_row: i32,
        future_row: i32,
        assist_enabled: bool,
        timeline_reset: bool,
    ) -> AssistClapScheduleUpdate {
        let update = assist_clap_schedule_update(
            &self.rows,
            self.cursor,
            self.last_crossed_row,
            song_row,
            future_row,
            assist_enabled,
            timeline_reset,
        );
        self.cursor = update.cursor;
        self.last_crossed_row = update.last_crossed_row;
        update
    }
}

#[must_use]
pub fn assist_clap_schedule_update(
    rows: &[usize],
    cursor: usize,
    last_crossed_row: i32,
    song_row: i32,
    future_row: i32,
    assist_enabled: bool,
    timeline_reset: bool,
) -> AssistClapScheduleUpdate {
    let song_row = song_row.max(-1);
    if !assist_enabled {
        return AssistClapScheduleUpdate {
            cursor: assist_clap_cursor_for_row(rows, song_row),
            last_crossed_row: song_row,
            schedule_start: 0,
            schedule_end: 0,
        };
    }

    let mut cursor = if timeline_reset {
        assist_clap_cursor_for_row(rows, song_row)
    } else {
        cursor.min(rows.len())
    };
    let last_crossed_row = if timeline_reset {
        song_row
    } else {
        song_row.max(last_crossed_row)
    };
    let schedule_start = cursor;
    while cursor < rows.len() {
        let clap_row = rows[cursor];
        if clap_row as i64 > i64::from(future_row) {
            break;
        }
        cursor += 1;
    }

    AssistClapScheduleUpdate {
        cursor,
        last_crossed_row,
        schedule_start,
        schedule_end: cursor,
    }
}

#[inline(always)]
#[must_use]
pub fn assist_clap_music_seconds_for_row(timing: &TimingData, row: usize) -> Option<f64> {
    let beat = timing.get_beat_for_row(row)?;
    Some(timing.get_time_for_beat_no_offset_ns(beat) as f64 * 1.0e-9)
}

#[inline]
fn note_row_count(notes: &[Note], note_range: (usize, usize)) -> usize {
    let end = note_range.1.min(notes.len());
    let start = note_range.0.min(end);
    if start >= end {
        return 0;
    }
    let Some(first) = notes.get(start) else {
        return 0;
    };
    let mut rows = 1usize;
    let mut previous = first.row_index;
    for note in &notes[start + 1..end] {
        if note.row_index != previous {
            rows = rows.saturating_add(1);
            previous = note.row_index;
        }
    }
    rows
}

const NOTE_STATS_CAP_SAMPLE: usize = 256;

fn note_stats_capacity(notes: &[Note], note_range: (usize, usize)) -> usize {
    let end = note_range.1.min(notes.len());
    let start = note_range.0.min(end);
    let note_count = end - start;
    if note_count == 0 {
        return 0;
    }
    let sample_end = start.saturating_add(NOTE_STATS_CAP_SAMPLE).min(end);
    let sample_len = sample_end - start;
    let sample_rows = note_row_count(notes, (start, sample_end));
    note_count
        .saturating_mul(sample_rows)
        .div_ceil(sample_len)
        .max(sample_rows)
}

fn build_assist_clap_rows_with_capacity(
    notes: &[Note],
    note_range: (usize, usize),
    row_capacity: usize,
) -> Vec<usize> {
    let (start, end) = note_range;
    if start >= end {
        return Vec::new();
    }

    let end = end.min(notes.len());
    let mut rows = Vec::with_capacity(row_capacity.min(end.saturating_sub(start)));
    let mut i = start.min(end);
    while i < end {
        let row = notes[i].row_index;
        let mut has_clap = false;
        while i < end && notes[i].row_index == row {
            let note = &notes[i];
            if note.can_be_judged
                && !note.is_fake
                && matches!(
                    note.note_type,
                    NoteType::Tap | NoteType::Lift | NoteType::Hold | NoteType::Roll
                )
            {
                has_clap = true;
            }
            i += 1;
        }
        if has_clap {
            rows.push(row);
        }
    }
    rows
}

#[must_use]
pub fn build_assist_clap_rows(notes: &[Note], note_range: (usize, usize)) -> Vec<usize> {
    build_assist_clap_rows_with_capacity(notes, note_range, note_row_count(notes, note_range))
}

#[must_use]
pub fn build_beat_tick_rows(timing: &TimingData, last_beat: f32) -> Vec<usize> {
    if !last_beat.is_finite() || last_beat < 0.0 {
        return Vec::new();
    }

    let max_row = (last_beat * ROWS_PER_BEAT as f32).floor() as i32;
    let default_signature = [deadsync_rules::timing::default_time_signature()];
    let signatures = timing.time_signature_segments();
    let signatures = if signatures.is_empty() { &default_signature } else { signatures };
    let mut rows = Vec::new();
    let mut last_tick_time_ns = None;
    let mut time_cache = BeatTimeCache::new(timing);
    let cached_times = timing.supports_row_time_cache();
    for (index, signature) in signatures.iter().enumerate() {
        let start = i64::from(beat_to_note_row(signature.beat));
        let end = signatures.get(index + 1)
            .map_or(i64::from(max_row) + 1, |next| i64::from(beat_to_note_row(next.beat)))
            .min(i64::from(max_row) + 1);
        let rows_per_measure = signature.note_rows_per_measure();
        let mut row = start.max(0);
        while row < end {
            let row_in_measure = (row - start) % rows_per_measure;
            let remainder = row_in_measure % i64::from(ROWS_PER_BEAT);
            if remainder == 0 {
                let beat = note_row_to_beat(row as i32);
                if !timing.is_warp_at_beat(beat) {
                    let tick_time_ns = if cached_times {
                        timing.get_time_for_beat_no_offset_ns_cached(beat, &mut time_cache)
                    } else {
                        timing.get_time_for_beat_no_offset_ns(beat)
                    };
                    if last_tick_time_ns.is_none_or(|previous| tick_time_ns > previous) {
                        rows.push(row as usize);
                        last_tick_time_ns = Some(tick_time_ns);
                    }
                }
            }
            // Native NoteRowToMeasureAndBeat counts quarter-note beats within
            // each measure, restarting at every measure/signature boundary.
            row += (i64::from(ROWS_PER_BEAT) - remainder)
                .min(rows_per_measure - row_in_measure);
        }
    }
    rows
}

#[must_use]
pub fn beat_tick_sfx_for_row(timing: &TimingData, row: usize) -> &'static str {
    let row = row.min(i32::MAX as usize) as i32;
    let signatures = timing.time_signature_segments();
    let index = signatures.partition_point(|signature| beat_to_note_row(signature.beat) <= row);
    let default_signature = deadsync_rules::timing::default_time_signature();
    let signature = if index == 0 { &default_signature } else { &signatures[index - 1] };
    let row_in_measure = (i64::from(row) - i64::from(beat_to_note_row(signature.beat)))
        % signature.note_rows_per_measure();
    if row_in_measure == 0 { MEASURE_TICK_SFX_PATH } else { BEAT_TICK_SFX_PATH }
}

#[inline(always)]
#[must_use]
pub fn beat_tick_music_seconds_for_row(
    timing: &TimingData,
    row: usize,
) -> Option<f64> {
    let row = i32::try_from(row).ok()?;
    let beat = note_row_to_beat(row);

    Some(timing.get_time_for_beat_no_offset_ns(beat) as f64 * 1.0e-9)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameplayTimeBounds {
    pub first_judgable_second: f32,
    pub notes_end_time_ns: SongTimeNs,
    pub music_end_time_ns: SongTimeNs,
}

#[must_use]
pub fn compute_gameplay_time_bounds_ns(
    notes: &[Note],
    note_time_cache_ns: &[SongTimeNs],
    hold_end_time_cache_ns: &[SongTimeNs],
    rate: f32,
    audio_end_time_ns: SongTimeNs,
    song_last_second_ns: SongTimeNs,
) -> GameplayTimeBounds {
    let mut first_judgable_second: Option<f32> = None;
    let mut last_judgable_time_ns = 0;
    let mut last_relevant_time_ns = song_last_second_ns.max(0);
    for (index, note) in notes.iter().enumerate() {
        let start_time_ns = note_time_cache_ns[index];
        if note.can_be_judged {
            let second = song_time_ns_to_seconds(start_time_ns);
            first_judgable_second = Some(first_judgable_second.map_or(second, |old| old.min(second)));
        }
        if song_time_ns_invalid(start_time_ns) {
            continue;
        }
        let end_time_ns =
            cached_hold_end_time_ns(hold_end_time_cache_ns[index]).unwrap_or(start_time_ns);
        last_relevant_time_ns = last_relevant_time_ns.max(end_time_ns);
        if note.can_be_judged {
            last_judgable_time_ns = last_judgable_time_ns.max(end_time_ns);
        }
    }

    let timing_profile = TimingProfile::default_itg_with_fa_plus();
    let resolution_distance_ns = max_step_distance_ns(&timing_profile, rate);
    GameplayTimeBounds {
        first_judgable_second: first_judgable_second.unwrap_or(0.0),
        notes_end_time_ns: last_judgable_time_ns.saturating_add(resolution_distance_ns),
        music_end_time_ns: last_relevant_time_ns
            .saturating_add(resolution_distance_ns)
            .max(audio_end_time_ns),
    }
}

#[inline(always)]
#[must_use]
pub fn assist_lookahead_music_horizon_seconds(delay_seconds: f32, slope: f32) -> f32 {
    let horizon_real = (delay_seconds + ASSIST_TICK_LOOKAHEAD_MARGIN_SECONDS).max(0.0);
    let slope = if slope.is_finite() && slope > 0.0 {
        slope
    } else {
        1.0
    };
    horizon_real * slope
}

/// Highest assist row whose no-offset music time falls within the look-ahead
/// horizon ahead of the audible position.
#[inline(always)]
#[must_use]
pub fn assist_lookahead_future_row(
    timing: &TimingData,
    global_offset_seconds: f32,
    audio_output_delay_seconds: f32,
    music_time_ns: SongTimeNs,
    slope: f32,
    song_row: i32,
) -> i32 {
    let music_horizon = assist_lookahead_music_horizon_seconds(audio_output_delay_seconds, slope);
    let future_time = song_time_ns_add_seconds(music_time_ns, music_horizon);
    assist_row_no_offset_for_timing(timing, global_offset_seconds, future_time).max(song_row)
}

#[must_use]
pub fn build_note_count_stats(notes: &[Note], note_range: (usize, usize)) -> Vec<NoteCountStat> {
    let (start, end) = note_range;
    let mut cursor = start.min(notes.len());
    let end = end.min(notes.len());
    let mut count = 0usize;
    let mut stats = Vec::with_capacity(note_stats_capacity(notes, (cursor, end)));

    while cursor < end {
        let row_index = notes[cursor].row_index;
        let beat = notes[cursor].beat;
        let notes_lower = count;
        while cursor < end && notes[cursor].row_index == row_index {
            count = count.saturating_add(1);
            cursor += 1;
        }
        stats.push(NoteCountStat {
            beat,
            notes_lower,
            notes_upper: count,
        });
    }

    stats
}

fn build_note_count_stats_for_players(
    notes: &[Note],
    note_ranges: &[(usize, usize); MAX_PLAYERS],
    num_players: usize,
) -> [Vec<NoteCountStat>; MAX_PLAYERS] {
    let players = num_players.min(MAX_PLAYERS);
    std::array::from_fn(|player| {
        if player < players {
            build_note_count_stats(notes, note_ranges[player])
        } else {
            Vec::new()
        }
    })
}

#[cfg(test)]
mod beat_tick_tests {
    use super::*;
    use deadsync_rules::timing::WarpSegment;

    #[test]
    fn beat_ticks_follow_the_musical_grid_and_bpm_changes() {
        let segments = TimingSegments {
            bpms: vec![(0.0, 120.0), (4.0, 240.0)],
            ..Default::default()
        };

        let timing = TimingData::from_segments(
            0.0, 0.0, &segments, &[]
        );

        let rows = build_beat_tick_rows(&timing, 6.0);

        assert_eq!(
            rows,
            vec![0, 48, 96, 144, 192, 240, 288]
        );

        // Beat 5 should occur 0.25 seconds after beat 4.
        let time = beat_tick_music_seconds_for_row(&timing, 240)
            .expect("valid beat tick row");

        assert!((time - 2.25).abs() < 0.000001);
    }

    #[test]
    fn beat_ticks_skip_warped_beats() {
        let segments = TimingSegments {
            bpms: vec![(0.0, 120.0)],
            warps: vec![WarpSegment {
                beat: 4.0,
                length: 4.0,
            }],
            ..Default::default()
        };

        let timing = TimingData::from_segments(
            0.0, 0.0, &segments, &[]
        );

        let rows = build_beat_tick_rows(&timing, 9.0);

        assert_eq!(
            rows,
            vec![0, 48, 96, 144, 384, 432]
        );
    }
}
